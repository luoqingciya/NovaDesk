use crate::TransportError;
use novadesk_protocol::pb;
use std::cmp::Reverse;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

const MAX_DIRECT_FRAME_LEN: usize = 16 * 1024 * 1024;

pub(crate) async fn write_framed<W: AsyncWrite + Unpin>(
    stream: &mut W,
    data: &[u8],
) -> Result<(), TransportError> {
    if data.len() > MAX_DIRECT_FRAME_LEN {
        return Err(TransportError::DirectFailed(format!(
            "frame length {} exceeds maximum {MAX_DIRECT_FRAME_LEN}",
            data.len()
        )));
    }
    let len = u32::try_from(data.len())
        .map_err(|_| TransportError::DirectFailed("frame length overflow".to_string()))?;
    stream
        .write_all(&len.to_be_bytes())
        .await
        .map_err(map_tcp_io_err)?;
    stream.write_all(data).await.map_err(map_tcp_io_err)?;
    stream.flush().await.map_err(map_tcp_io_err)
}

pub(crate) async fn read_framed<R: AsyncRead + Unpin>(
    stream: &mut R,
) -> Result<Vec<u8>, TransportError> {
    let mut len_buf = [0u8; 4];
    stream
        .read_exact(&mut len_buf)
        .await
        .map_err(map_tcp_io_err)?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_DIRECT_FRAME_LEN {
        return Err(TransportError::DirectFailed(format!(
            "invalid direct frame length: {len}"
        )));
    }
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf).await.map_err(map_tcp_io_err)?;
    Ok(buf)
}

fn map_tcp_io_err(err: std::io::Error) -> TransportError {
    match err.kind() {
        ErrorKind::UnexpectedEof
        | ErrorKind::ConnectionReset
        | ErrorKind::BrokenPipe
        | ErrorKind::ConnectionAborted => TransportError::Closed,
        _ => TransportError::DirectFailed(err.to_string()),
    }
}

/// Discovers the primary outbound LAN IP without transmitting any packets by querying
/// a UDP socket's route selection.
pub fn discover_local_lan_ip() -> Option<IpAddr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    for target in ["192.0.2.1:80", "8.8.8.8:80"] {
        if sock.connect(target).is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip();
                if !ip.is_unspecified() {
                    return Some(ip);
                }
            }
        }
    }
    None
}

pub struct DirectListener {
    listener: TcpListener,
    local_addr: SocketAddr,
}

impl DirectListener {
    pub async fn bind(addr: SocketAddr) -> Result<Self, TransportError> {
        let listener = TcpListener::bind(addr)
            .await
            .map_err(|e| TransportError::DirectFailed(format!("bind failed: {e}")))?;
        let local_addr = listener
            .local_addr()
            .map_err(|e| TransportError::DirectFailed(format!("local_addr failed: {e}")))?;
        Ok(Self {
            listener,
            local_addr,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn candidates(&self) -> Vec<pb::DirectCandidate> {
        let port = u32::from(self.local_addr.port());
        let ip = if self.local_addr.ip().is_unspecified() {
            discover_local_lan_ip()
                .filter(|candidate| !candidate.is_loopback())
                .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
        } else {
            self.local_addr.ip()
        };
        vec![pb::DirectCandidate {
            ip: ip.to_string(),
            port,
            transport: "tcp".to_string(),
            kind: pb::CandidateKind::Host as i32,
            priority: 100,
        }]
    }

    pub async fn accept(&self) -> Result<(TcpStream, SocketAddr), TransportError> {
        let (stream, addr) = self
            .listener
            .accept()
            .await
            .map_err(|e| TransportError::DirectFailed(format!("accept failed: {e}")))?;
        let _ = stream.set_nodelay(true);
        Ok((stream, addr))
    }

    pub async fn accept_with_timeout(
        &self,
        timeout: Duration,
    ) -> Result<(TcpStream, SocketAddr), TransportError> {
        tokio::time::timeout(timeout, self.accept())
            .await
            .map_err(|_| TransportError::Timeout)?
    }
}

/// Races direct TCP connection attempts against advertised candidates in descending priority order.
pub async fn connect_direct_candidates(
    candidates: &[pb::DirectCandidate],
    timeout: Duration,
) -> Result<(TcpStream, SocketAddr), TransportError> {
    let mut parsed: Vec<(Reverse<u32>, SocketAddr)> = candidates
        .iter()
        .filter(|c| c.transport == "tcp")
        .filter_map(|c| {
            let ip: IpAddr = c.ip.parse().ok()?;
            let port = u16::try_from(c.port).ok().filter(|&p| p > 0)?;
            Some((Reverse(c.priority), SocketAddr::new(ip, port)))
        })
        .collect();
    parsed.sort_by_key(|(prio, _)| *prio);

    if parsed.is_empty() {
        return Err(TransportError::DirectFailed(
            "no_direct_candidates".to_string(),
        ));
    }

    let mut set = JoinSet::new();
    for (_, addr) in parsed {
        set.spawn(async move {
            let stream = TcpStream::connect(addr)
                .await
                .map_err(|e| format!("{addr}: {e}"))?;
            let _ = stream.set_nodelay(true);
            Ok::<(TcpStream, SocketAddr), String>((stream, addr))
        });
    }

    let race = async {
        let mut last_err = "no reachable candidate".to_string();
        while let Some(res) = set.join_next().await {
            match res {
                Ok(Ok(conn)) => {
                    set.abort_all();
                    return Ok(conn);
                }
                Ok(Err(err)) => {
                    last_err = err;
                }
                Err(join_err) => {
                    last_err = join_err.to_string();
                }
            }
        }
        Err(TransportError::DirectFailed(last_err))
    };

    tokio::time::timeout(timeout, race)
        .await
        .map_err(|_| TransportError::DirectFailed("direct_timeout".to_string()))?
}

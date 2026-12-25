use crate::TransportError;
use novadesk_protocol::pb;
use std::cmp::Reverse;
use std::collections::HashSet;
use std::io::{ErrorKind, IoSlice};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

const MAX_DIRECT_FRAME_LEN: usize = 16 * 1024 * 1024;
const INLINE_FRAME_LIMIT: usize = 4096;

fn configure_tcp_socket(stream: &TcpStream) {
    let _ = stream.set_nodelay(true);
    let sock_ref = socket2::SockRef::from(stream);
    let keepalive = socket2::TcpKeepalive::new()
        .with_time(Duration::from_secs(10))
        .with_interval(Duration::from_secs(3));
    let _ = sock_ref.set_tcp_keepalive(&keepalive);
}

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
    let len_buf = len.to_be_bytes();
    if data.len() <= INLINE_FRAME_LIMIT {
        let mut combined = [0u8; 4 + INLINE_FRAME_LIMIT];
        combined[..4].copy_from_slice(&len_buf);
        combined[4..4 + data.len()].copy_from_slice(data);
        stream
            .write_all(&combined[..4 + data.len()])
            .await
            .map_err(map_tcp_io_err)?;
    } else {
        let mut hdr_off = 0usize;
        let mut body_off = 0usize;
        while hdr_off < len_buf.len() || body_off < data.len() {
            let written = if hdr_off < len_buf.len() {
                let slices = [
                    IoSlice::new(&len_buf[hdr_off..]),
                    IoSlice::new(&data[body_off..]),
                ];
                stream
                    .write_vectored(&slices)
                    .await
                    .map_err(map_tcp_io_err)?
            } else {
                stream
                    .write(&data[body_off..])
                    .await
                    .map_err(map_tcp_io_err)?
            };
            if written == 0 {
                return Err(TransportError::Closed);
            }
            if hdr_off < len_buf.len() {
                let take_hdr = written.min(len_buf.len() - hdr_off);
                hdr_off += take_hdr;
                body_off += written - take_hdr;
            } else {
                body_off += written;
            }
        }
    }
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

/// Returns true if an IPv6 address is in the Global Unicast `2000::/3` range.
pub fn is_global_unicast_v6(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xe000) == 0x2000
}

/// Returns true if an IPv6 address is a Unique Local Address (`fc00::/7`).
pub fn is_ula_v6(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xfe00) == 0xfc00
}

fn is_link_local_v6(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xffc0) == 0xfe80
}

/// Discovers routable local IPv4 LAN/VPN addresses without transmitting packets
/// by querying kernel route selection.
pub fn discover_local_lan_ips(extra_probe: Option<SocketAddr>) -> Vec<IpAddr> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut targets: Vec<SocketAddr> = vec![
        "192.0.2.1:80".parse().unwrap(),
        "8.8.8.8:80".parse().unwrap(),
    ];
    if let Some(extra) = extra_probe {
        if extra.is_ipv4() {
            targets.insert(0, extra);
        }
    }
    for target in targets {
        let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
            continue;
        };
        if sock.connect(target).is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip();
                if !ip.is_unspecified() && !ip.is_loopback() && seen.insert(ip) {
                    found.push(ip);
                }
            }
        }
    }
    found
}

/// Discovers the primary outbound IPv4 LAN IP without transmitting packets.
pub fn discover_local_lan_ip() -> Option<IpAddr> {
    discover_local_lan_ips(None).into_iter().next()
}

/// Discovers routable local IPv6 addresses (Global Unicast `2000::/3` and ULA `fc00::/7`)
/// without transmitting packets by querying kernel route selection.
pub fn discover_local_ipv6_ips(extra_probe: Option<SocketAddr>) -> Vec<IpAddr> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();

    let mut targets: Vec<SocketAddr> = vec![
        "[2001:4860:4860::8888]:80".parse().unwrap(),
        "[2606:4700:4700::1111]:80".parse().unwrap(),
        "[fd00::1]:80".parse().unwrap(),
    ];
    if let Some(extra) = extra_probe {
        if extra.is_ipv6() {
            targets.insert(0, extra);
        }
    }

    for target in targets {
        let Ok(sock) = UdpSocket::bind("[::]:0") else {
            continue;
        };
        if sock.connect(target).is_ok() {
            if let Ok(local) = sock.local_addr() {
                if let IpAddr::V6(v6) = local.ip() {
                    if !v6.is_unspecified()
                        && !v6.is_loopback()
                        && !v6.is_multicast()
                        && !is_link_local_v6(v6)
                        && v6.to_ipv4_mapped().is_none()
                    {
                        let ip = IpAddr::V6(v6);
                        if seen.insert(ip) {
                            found.push(ip);
                        }
                    }
                }
            }
        }
    }

    // Prefer 2000::/3 Global Unicast over ULA
    found.sort_by_key(|ip| match ip {
        IpAddr::V6(v6) if is_global_unicast_v6(*v6) => 0u8,
        IpAddr::V6(v6) if is_ula_v6(*v6) => 1u8,
        _ => 2u8,
    });
    found
}

fn bind_v6_only_tcp_listener(addr: SocketAddr) -> Option<(TcpListener, SocketAddr)> {
    let sock = socket2::Socket::new(
        socket2::Domain::IPV6,
        socket2::Type::STREAM,
        Some(socket2::Protocol::TCP),
    )
    .ok()?;
    let _ = sock.set_only_v6(true);
    sock.set_nonblocking(true).ok()?;
    sock.bind(&addr.into()).ok()?;
    sock.listen(128).ok()?;
    let std_ln: std::net::TcpListener = sock.into();
    let tokio_ln = TcpListener::from_std(std_ln).ok()?;
    let local_addr = tokio_ln.local_addr().ok()?;
    Some((tokio_ln, local_addr))
}

pub(crate) fn bind_v6_only_udp_socket(addr: SocketAddr) -> Option<tokio::net::UdpSocket> {
    let sock = socket2::Socket::new(
        socket2::Domain::IPV6,
        socket2::Type::DGRAM,
        Some(socket2::Protocol::UDP),
    )
    .ok()?;
    let _ = sock.set_only_v6(true);
    sock.set_nonblocking(true).ok()?;
    sock.bind(&addr.into()).ok()?;
    let std_udp: UdpSocket = sock.into();
    tokio::net::UdpSocket::from_std(std_udp).ok()
}

pub struct DirectListener {
    listener: TcpListener,
    local_addr: SocketAddr,
    secondary_v6: Option<(TcpListener, SocketAddr)>,
}

impl DirectListener {
    pub async fn bind(addr: SocketAddr) -> Result<Self, TransportError> {
        let listener = TcpListener::bind(addr)
            .await
            .map_err(|e| TransportError::DirectFailed(format!("bind failed: {e}")))?;
        let local_addr = listener
            .local_addr()
            .map_err(|e| TransportError::DirectFailed(format!("local_addr failed: {e}")))?;

        let secondary_v6 = if addr.ip().is_unspecified() && addr.is_ipv4() {
            bind_v6_only_tcp_listener(SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0))
        } else {
            None
        };

        Ok(Self {
            listener,
            local_addr,
            secondary_v6,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn v6_local_addr(&self) -> Option<SocketAddr> {
        self.secondary_v6.as_ref().map(|(_, addr)| *addr)
    }

    pub fn candidates(&self) -> Vec<pb::DirectCandidate> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();

        // IPv6 candidates on secondary dual-stack listener
        if let Some((_, v6_addr)) = &self.secondary_v6 {
            let v6_port = u32::from(v6_addr.port());
            for ip in discover_local_ipv6_ips(None) {
                let prio = match ip {
                    IpAddr::V6(v6) if is_global_unicast_v6(v6) => 140,
                    _ => 110,
                };
                if seen.insert((ip.to_string(), v6_port)) {
                    out.push(pb::DirectCandidate {
                        ip: ip.to_string(),
                        port: v6_port,
                        transport: "tcp".to_string(),
                        kind: pb::CandidateKind::Host as i32,
                        priority: prio,
                    });
                }
            }
        }

        // Primary socket candidates (IPv4 LAN/VPN or explicit bind address such as [::1] / 127.0.0.1)
        let port = u32::from(self.local_addr.port());
        let primary_ips: Vec<IpAddr> = if self.local_addr.ip().is_unspecified() {
            if self.local_addr.is_ipv6() {
                vec![discover_local_ipv6_ips(None)
                    .into_iter()
                    .next()
                    .unwrap_or(IpAddr::V6(Ipv6Addr::LOCALHOST))]
            } else {
                let v4s = discover_local_lan_ips(None);
                if v4s.is_empty() {
                    vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]
                } else {
                    v4s
                }
            }
        } else {
            vec![self.local_addr.ip()]
        };
        for primary_ip in primary_ips {
            let primary_prio = match primary_ip {
                IpAddr::V6(v6) if is_global_unicast_v6(v6) => 140,
                IpAddr::V6(_) => 135,
                IpAddr::V4(_) => 120,
            };
            if seen.insert((primary_ip.to_string(), port)) {
                out.push(pb::DirectCandidate {
                    ip: primary_ip.to_string(),
                    port,
                    transport: "tcp".to_string(),
                    kind: pb::CandidateKind::Host as i32,
                    priority: primary_prio,
                });
            }
        }

        out.sort_by_key(|c| Reverse(c.priority));
        out.truncate(16);
        out
    }

    pub async fn accept(&self) -> Result<(TcpStream, SocketAddr), TransportError> {
        let (stream, addr) = match &self.secondary_v6 {
            Some((v6_ln, _)) => {
                tokio::select! {
                    res = self.listener.accept() => {
                        res.map_err(|e| TransportError::DirectFailed(format!("accept failed: {e}")))?
                    }
                    res = v6_ln.accept() => {
                        res.map_err(|e| TransportError::DirectFailed(format!("accept v6 failed: {e}")))?
                    }
                }
            }
            None => self
                .listener
                .accept()
                .await
                .map_err(|e| TransportError::DirectFailed(format!("accept failed: {e}")))?,
        };
        configure_tcp_socket(&stream);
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
            configure_tcp_socket(&stream);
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

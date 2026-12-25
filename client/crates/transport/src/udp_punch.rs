use crate::TransportError;
use novadesk_domain::SessionRole;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

const PUNCH_MAGIC: &[u8; 4] = b"NDHP";
const PUNCH_PKT_LEN: usize = 14;
const DATA_MAGIC: &[u8; 4] = b"NDUD";
const DATA_HEADER_LEN: usize = 22;
const MAX_CHUNK_PAYLOAD: usize = 1180;
const MAX_UDP_FRAME_LEN: usize = 16 * 1024 * 1024;
const SEND_WINDOW_CHUNKS: usize = 160;
const REORDER_WINDOW_CHUNKS: usize = 320;
const MIN_CWND_CHUNKS: usize = 16;
const MAX_RTX_PER_TICK: usize = 16;
const MAX_FAST_RTX_PER_ACK: usize = 4;
const PACING_BURST_CHUNKS: usize = 16;
const PACING_MIN_SRTT_MS: f64 = 8.0;
const UDP_SOCKET_BUF_BYTES: usize = 2 * 1024 * 1024;
const MAX_RECV_BATCH: usize = 16;
const CAP_EXPRESS: u8 = 0x01;

pub(crate) fn is_transient_udp_err(err: &std::io::Error) -> bool {
    if matches!(
        err.kind(),
        std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::HostUnreachable
            | std::io::ErrorKind::NetworkUnreachable
            | std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::Interrupted
    ) {
        return true;
    }
    #[cfg(windows)]
    {
        // WSAECONNRESET (10054), WSAENETRESET (10052), WSAEHOSTUNREACH (10065), WSAENETUNREACH (10051)
        if matches!(err.raw_os_error(), Some(10054 | 10052 | 10065 | 10051)) {
            return true;
        }
    }
    false
}

fn tune_udp_socket(socket: &UdpSocket) {
    let sock_ref = socket2::SockRef::from(socket);
    let _ = sock_ref.set_recv_buffer_size(UDP_SOCKET_BUF_BYTES);
    let _ = sock_ref.set_send_buffer_size(UDP_SOCKET_BUF_BYTES);
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        const SIO_UDP_CONNRESET: u32 = 0x9800_000C;
        #[link(name = "ws2_32")]
        extern "system" {
            fn WSAIoctl(
                s: usize,
                dw_io_control_code: u32,
                lpv_in_buffer: *const u8,
                cb_in_buffer: u32,
                lpv_out_buffer: *mut u8,
                cb_out_buffer: u32,
                lpcb_bytes_returned: *mut u32,
                lp_overlapped: *mut std::ffi::c_void,
                lp_completion_routine: *mut std::ffi::c_void,
            ) -> i32;
        }
        let mut new_behavior: i32 = 0;
        let mut bytes_returned: u32 = 0;
        unsafe {
            let _ = WSAIoctl(
                socket.as_raw_socket() as usize,
                SIO_UDP_CONNRESET,
                (&mut new_behavior as *mut i32).cast::<u8>(),
                std::mem::size_of::<i32>() as u32,
                std::ptr::null_mut(),
                0,
                &mut bytes_returned,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
        }
    }
}

const PKT_DATA: u8 = 1;
const PKT_ACK: u8 = 2;
const PKT_PING: u8 = 3;
const PKT_CLOSE: u8 = 4;
const PKT_EXPRESS: u8 = 5;
const PKT_EXPRESS_ACK: u8 = 6;

fn session_punch_tag(session_id: &str) -> [u8; 8] {
    let mut hasher = Sha256::new();
    hasher.update(b"novadesk-punch-v1:");
    hasher.update(session_id.as_bytes());
    let digest = hasher.finalize();
    let mut tag = [0u8; 8];
    tag.copy_from_slice(&digest[..8]);
    tag
}

fn role_byte(role: SessionRole) -> u8 {
    match role {
        SessionRole::Controller => 1,
        SessionRole::Host => 2,
    }
}

fn build_punch_packet(tag: &[u8; 8], role: SessionRole, ack: bool) -> [u8; PUNCH_PKT_LEN] {
    let mut pkt = [0u8; PUNCH_PKT_LEN];
    pkt[0..4].copy_from_slice(PUNCH_MAGIC);
    pkt[4..12].copy_from_slice(tag);
    pkt[12] = role_byte(role);
    pkt[13] = u8::from(ack);
    pkt
}

/// Performs symmetric UDP NAT hole punching on an already-bound `UdpSocket`.
/// Works across Full Cone, Restricted Cone, and Port-Restricted Cone NATs,
/// learning the true source address of the peer if the NAT remaps ports.
pub async fn punch_udp_socket(
    socket: Arc<UdpSocket>,
    session_id: &str,
    role: SessionRole,
    peer_candidates: &[SocketAddr],
    timeout: Duration,
) -> Result<SocketAddr, TransportError> {
    tune_udp_socket(&socket);
    let local_is_v6 = socket
        .local_addr()
        .map_err(|e| TransportError::DirectFailed(format!("udp local_addr failed: {e}")))?
        .is_ipv6();
    let targets: Vec<SocketAddr> = peer_candidates
        .iter()
        .copied()
        .filter(|addr| addr.is_ipv6() == local_is_v6)
        .collect();
    if targets.is_empty() {
        return Err(TransportError::DirectFailed(
            "no_matching_udp_candidates".to_string(),
        ));
    }

    let tag = session_punch_tag(session_id);
    let expected_peer_role = match role {
        SessionRole::Controller => 2u8,
        SessionRole::Host => 1u8,
    };

    let deadline = Instant::now() + timeout;
    let mut probe_interval = tokio::time::interval(Duration::from_millis(40));
    probe_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let mut learned_peer: Option<SocketAddr> = None;
    let mut recv_buf = [0u8; 2048];

    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(TransportError::DirectFailed(
                "udp_hole_punch_timeout".to_string(),
            ));
        }

        tokio::select! {
            _ = probe_interval.tick() => {
                let pkt = build_punch_packet(&tag, role, learned_peer.is_some());
                if let Some(peer) = learned_peer {
                    let _ = socket.send_to(&pkt, peer).await;
                }
                for target in &targets {
                    let _ = socket.send_to(&pkt, *target).await;
                }
            }
            recv_res = tokio::time::timeout(remaining, socket.recv_from(&mut recv_buf)) => {
                match recv_res {
                    Ok(Ok((n, from_addr))) => {
                        if n >= PUNCH_PKT_LEN
                            && &recv_buf[..4] == PUNCH_MAGIC
                            && recv_buf[4..12] == tag
                            && recv_buf[12] == expected_peer_role
                        {
                            learned_peer = Some(from_addr);
                            let ack_pkt = build_punch_packet(&tag, role, true);
                            let _ = socket.send_to(&ack_pkt, from_addr).await;
                            if recv_buf[13] == 1 {
                                let _ = socket.send_to(&ack_pkt, from_addr).await;
                                let _ = socket.send_to(&ack_pkt, from_addr).await;
                                return Ok(from_addr);
                            }
                        } else if n >= DATA_HEADER_LEN && &recv_buf[..4] == DATA_MAGIC {
                            // Peer already completed punching and sent its first DATA/PING packet.
                            if learned_peer == Some(from_addr) || targets.contains(&from_addr) {
                                return Ok(from_addr);
                            }
                        }
                    }
                    Ok(Err(e)) if is_transient_udp_err(&e) => continue,
                    Ok(Err(e)) => {
                        return Err(TransportError::DirectFailed(format!("udp punch recv failed: {e}")));
                    }
                    Err(_) => {
                        return Err(TransportError::DirectFailed("udp_hole_punch_timeout".to_string()));
                    }
                }
            }
        }
    }
}

struct InFlightChunk {
    bytes: Vec<u8>,
    first_sent: Instant,
    last_sent: Instant,
    retransmitted: bool,
    rtx_count: u8,
}

fn encode_chunk_packet(
    pkt_type: u8,
    seq: u32,
    ack: u32,
    sack_bits: u64,
    payload: &[u8],
) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(DATA_HEADER_LEN + payload.len());
    pkt.extend_from_slice(DATA_MAGIC);
    pkt.push(pkt_type);
    pkt.push(CAP_EXPRESS);
    pkt.extend_from_slice(&seq.to_be_bytes());
    pkt.extend_from_slice(&ack.to_be_bytes());
    pkt.extend_from_slice(&sack_bits.to_be_bytes());
    pkt.extend_from_slice(payload);
    pkt
}

struct PumpGuard(JoinHandle<()>);

impl Drop for PumpGuard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Reliable ordered frame transport over a hole-punched `UdpSocket`, with a
/// negotiated non-HOL express lane for latency-sensitive small frames (Input/Control).
pub struct UdpFrameChannel {
    tx_app: mpsc::Sender<Vec<u8>>,
    tx_prio: mpsc::Sender<Vec<u8>>,
    rx_app: mpsc::Receiver<Vec<u8>>,
    prefetched: Option<Vec<u8>>,
    pump_task: Arc<PumpGuard>,
}

pub struct UdpFrameWriter {
    tx_app: mpsc::Sender<Vec<u8>>,
    tx_prio: mpsc::Sender<Vec<u8>>,
    pump_task: Arc<PumpGuard>,
}

pub struct UdpFrameReader {
    rx_app: mpsc::Receiver<Vec<u8>>,
    prefetched: Option<Vec<u8>>,
    _pump_task: Arc<PumpGuard>,
}

impl UdpFrameChannel {
    pub fn new(
        socket: Arc<UdpSocket>,
        peer_addr: SocketAddr,
        session_id: &str,
        role: SessionRole,
    ) -> Self {
        tune_udp_socket(&socket);
        let (tx_in, rx_in) = mpsc::channel::<Vec<u8>>(1);
        let (tx_prio, rx_prio) = mpsc::channel::<Vec<u8>>(32);
        let (tx_out, rx_out) = mpsc::channel::<Vec<u8>>(64);
        let tag = session_punch_tag(session_id);
        let pump_task = Arc::new(PumpGuard(tokio::spawn(run_udp_arq_pump_with_priority(
            socket,
            peer_addr,
            tag,
            role,
            rx_in,
            rx_prio,
            tx_out,
            Duration::from_secs(15),
        ))));
        Self {
            tx_app: tx_in,
            tx_prio,
            rx_app: rx_out,
            prefetched: None,
            pump_task,
        }
    }

    /// Waits until the first complete frame is buffered locally without consuming it.
    pub async fn peek_ready(&mut self) -> Result<(), TransportError> {
        if self.prefetched.is_some() {
            return Ok(());
        }
        let frame = self.rx_app.recv().await.ok_or(TransportError::Closed)?;
        self.prefetched = Some(frame);
        Ok(())
    }

    pub async fn send_binary(&mut self, data: Vec<u8>) -> Result<(), TransportError> {
        if data.is_empty() || data.len() > MAX_UDP_FRAME_LEN {
            return Err(TransportError::DirectFailed(format!(
                "invalid udp frame length: {}",
                data.len()
            )));
        }
        self.tx_app
            .send(data)
            .await
            .map_err(|_| TransportError::Closed)
    }

    pub async fn send_priority_binary(&mut self, data: Vec<u8>) -> Result<(), TransportError> {
        if data.is_empty() || data.len() > MAX_UDP_FRAME_LEN {
            return Err(TransportError::DirectFailed(format!(
                "invalid udp frame length: {}",
                data.len()
            )));
        }
        self.tx_prio
            .send(data)
            .await
            .map_err(|_| TransportError::Closed)
    }

    pub async fn recv_binary(&mut self) -> Result<Vec<u8>, TransportError> {
        if let Some(frame) = self.prefetched.take() {
            return Ok(frame);
        }
        self.rx_app.recv().await.ok_or(TransportError::Closed)
    }

    pub async fn close(self) -> Result<(), TransportError> {
        drop(self.tx_app);
        drop(self.tx_prio);
        // Allow pump a tiny grace period to emit PKT_CLOSE cleanly
        tokio::time::sleep(Duration::from_millis(20)).await;
        self.pump_task.0.abort();
        Ok(())
    }

    pub fn split(self) -> (UdpFrameWriter, UdpFrameReader) {
        (
            UdpFrameWriter {
                tx_app: self.tx_app,
                tx_prio: self.tx_prio,
                pump_task: Arc::clone(&self.pump_task),
            },
            UdpFrameReader {
                rx_app: self.rx_app,
                prefetched: self.prefetched,
                _pump_task: self.pump_task,
            },
        )
    }
}

impl UdpFrameWriter {
    pub async fn send_binary(&mut self, data: Vec<u8>) -> Result<(), TransportError> {
        if data.is_empty() || data.len() > MAX_UDP_FRAME_LEN {
            return Err(TransportError::DirectFailed(format!(
                "invalid udp frame length: {}",
                data.len()
            )));
        }
        self.tx_app
            .send(data)
            .await
            .map_err(|_| TransportError::Closed)
    }

    pub async fn send_priority_binary(&mut self, data: Vec<u8>) -> Result<(), TransportError> {
        if data.is_empty() || data.len() > MAX_UDP_FRAME_LEN {
            return Err(TransportError::DirectFailed(format!(
                "invalid udp frame length: {}",
                data.len()
            )));
        }
        self.tx_prio
            .send(data)
            .await
            .map_err(|_| TransportError::Closed)
    }

    pub async fn close(self) -> Result<(), TransportError> {
        drop(self.tx_app);
        drop(self.tx_prio);
        tokio::time::sleep(Duration::from_millis(20)).await;
        self.pump_task.0.abort();
        Ok(())
    }
}

impl UdpFrameReader {
    pub async fn recv_binary(&mut self) -> Result<Vec<u8>, TransportError> {
        if let Some(frame) = self.prefetched.take() {
            return Ok(frame);
        }
        self.rx_app.recv().await.ok_or(TransportError::Closed)
    }
}

#[cfg(test)]
async fn run_udp_arq_pump(
    socket: Arc<UdpSocket>,
    peer_addr: SocketAddr,
    punch_tag: [u8; 8],
    role: SessionRole,
    rx_in: mpsc::Receiver<Vec<u8>>,
    tx_out: mpsc::Sender<Vec<u8>>,
    inactivity_timeout: Duration,
) {
    let (_tx_prio, rx_prio) = mpsc::channel::<Vec<u8>>(1);
    run_udp_arq_pump_with_priority(
        socket,
        peer_addr,
        punch_tag,
        role,
        rx_in,
        rx_prio,
        tx_out,
        inactivity_timeout,
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
async fn run_udp_arq_pump_with_priority(
    socket: Arc<UdpSocket>,
    peer_addr: SocketAddr,
    punch_tag: [u8; 8],
    role: SessionRole,
    mut rx_in: mpsc::Receiver<Vec<u8>>,
    mut rx_prio: mpsc::Receiver<Vec<u8>>,
    tx_out: mpsc::Sender<Vec<u8>>,
    inactivity_timeout: Duration,
) {
    let mut tx_queue: VecDeque<Vec<u8>> = VecDeque::new();
    let mut tx_inflight: BTreeMap<u32, InFlightChunk> = BTreeMap::new();
    let mut next_tx_seq: u32 = 1;

    // Non-HOL ordered express lane state (for single-datagram Input/Control frames)
    let mut peer_supports_express = false;
    let mut express_inflight: BTreeMap<u32, InFlightChunk> = BTreeMap::new();
    let mut next_express_seq: u32 = 1;
    let mut express_rx_acked: u32 = 0;
    let mut express_rx_ooo: BTreeMap<u32, Vec<u8>> = BTreeMap::new();

    let mut rx_acked: u32 = 0;
    let mut rx_ooo: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
    let mut rx_stream_buf: Vec<u8> = Vec::new();
    let mut rx_unacked_count: u32 = 0;
    let mut pending_out: VecDeque<Vec<u8>> = VecDeque::new();

    let mut app_tx_closed = false;
    let mut prio_tx_closed = false;
    let mut last_peer_activity = Instant::now();
    let mut last_ping_sent = Instant::now();
    let mut last_ack_sent = Instant::now();
    let mut next_pace_at = Instant::now();
    let mut srtt_ms: Option<f64> = None;
    let mut rttvar_ms: f64 = 15.0;
    let mut cwnd: usize = 64;
    let mut ssthresh: usize = SEND_WINDOW_CHUNKS;
    let mut cwnd_ack_acc: usize = 0;
    let mut last_cwnd_drop = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);
    let mut recv_buf = [0u8; 2048];
    let expected_peer_role = match role {
        SessionRole::Controller => 2u8,
        SessionRole::Host => 1u8,
    };

    let mut tick = tokio::time::interval(Duration::from_millis(5));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        // Flush queued chunks up to dynamic congestion window. Only pace bursts on
        // WAN links (srtt >= 8ms) so sub-ms timer sleeps never stall LAN/Windows frames.
        let now_flush = Instant::now();
        let wan_pacing = srtt_ms.is_some_and(|srtt| srtt >= PACING_MIN_SRTT_MS);
        if !tx_queue.is_empty()
            && tx_inflight.len() < cwnd
            && (!wan_pacing || now_flush >= next_pace_at)
        {
            let burst_limit = if wan_pacing {
                PACING_BURST_CHUNKS
            } else {
                cwnd
            };
            let mut burst_sent = 0usize;
            while tx_inflight.len() < cwnd && burst_sent < burst_limit {
                let Some(payload) = tx_queue.pop_front() else {
                    break;
                };
                let seq = next_tx_seq;
                next_tx_seq = next_tx_seq.wrapping_add(1).max(1);
                let sack = build_sack_bits(rx_acked, &rx_ooo);
                let pkt = encode_chunk_packet(PKT_DATA, seq, rx_acked, sack, &payload);
                let now = Instant::now();
                let _ = socket.send_to(&pkt, peer_addr).await;
                tx_inflight.insert(
                    seq,
                    InFlightChunk {
                        bytes: pkt,
                        first_sent: now,
                        last_sent: now,
                        retransmitted: false,
                        rtx_count: 0,
                    },
                );
                last_ack_sent = now;
                rx_unacked_count = 0;
                burst_sent += 1;
            }
            if wan_pacing && !tx_queue.is_empty() {
                let bursts_per_rtt = (cwnd as f64 / PACING_BURST_CHUNKS as f64).max(2.0);
                let srtt = srtt_ms.unwrap_or(20.0);
                let pace_us = ((srtt * 1000.0) / bursts_per_rtt).clamp(1000.0, 25_000.0) as u64;
                next_pace_at = Instant::now() + Duration::from_micros(pace_us);
            }
        }

        if app_tx_closed
            && prio_tx_closed
            && tx_queue.is_empty()
            && tx_inflight.is_empty()
            && express_inflight.is_empty()
        {
            let close_pkt = encode_chunk_packet(
                PKT_CLOSE,
                0,
                rx_acked,
                build_sack_bits(rx_acked, &rx_ooo),
                &[],
            );
            let _ = socket.send_to(&close_pkt, peer_addr).await;
            let _ = socket.send_to(&close_pkt, peer_addr).await;
            break;
        }

        let rto = srtt_ms
            .map(|srtt| Duration::from_millis((srtt + 4.0 * rttvar_ms).clamp(25.0, 2000.0) as u64))
            .unwrap_or(Duration::from_millis(65));
        let fast_rtx = srtt_ms
            .map(|srtt| Duration::from_millis((srtt * 0.75).clamp(15.0, 200.0) as u64))
            .unwrap_or(Duration::from_millis(20));
        let need_pace_wake = wan_pacing
            && !tx_queue.is_empty()
            && tx_inflight.len() < cwnd
            && Instant::now() < next_pace_at;
        // Bound internal chunk queue to half the congestion window to prevent bufferbloat.
        let tx_queue_cap = (cwnd / 2).max(8);

        tokio::select! {
            biased;
            permit = tx_out.reserve(), if !pending_out.is_empty() => {
                match permit {
                    Ok(p) => {
                        if let Some(frame) = pending_out.pop_front() {
                            p.send(frame);
                        }
                        if pending_out.len() < 64
                            && drain_complete_frames(&mut rx_stream_buf, &tx_out, &mut pending_out).is_none()
                        {
                            return;
                        }
                    }
                    Err(_) => break,
                }
            }
            maybe_prio = rx_prio.recv(), if !prio_tx_closed => {
                match maybe_prio {
                    Some(frame) => {
                        if peer_supports_express && frame.len() <= MAX_CHUNK_PAYLOAD {
                            let seq = next_express_seq;
                            next_express_seq = next_express_seq.wrapping_add(1).max(1);
                            let pkt = encode_chunk_packet(
                                PKT_EXPRESS,
                                seq,
                                rx_acked,
                                build_sack_bits(rx_acked, &rx_ooo),
                                &frame,
                            );
                            let now = Instant::now();
                            let _ = socket.send_to(&pkt, peer_addr).await;
                            express_inflight.insert(
                                seq,
                                InFlightChunk {
                                    bytes: pkt,
                                    first_sent: now,
                                    last_sent: now,
                                    retransmitted: false,
                                    rtx_count: 0,
                                },
                            );
                        } else {
                            let frame_len = u32::try_from(frame.len()).unwrap_or(0);
                            let mut encoded = Vec::with_capacity(4 + frame.len());
                            encoded.extend_from_slice(&frame_len.to_be_bytes());
                            encoded.extend_from_slice(&frame);
                            for piece in encoded.chunks(MAX_CHUNK_PAYLOAD) {
                                tx_queue.push_back(piece.to_vec());
                            }
                        }
                    }
                    None => {
                        prio_tx_closed = true;
                    }
                }
            }
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(next_pace_at)), if need_pace_wake => {}
            _ = tick.tick() => {
                let now = Instant::now();
                // A working return path can deliver pings forever even when
                // every outgoing data packet is lost. Bound the oldest gap.
                let stalled = tx_inflight.first_key_value().is_some_and(|(_, chunk)|
                    now.duration_since(chunk.first_sent) >= inactivity_timeout)
                    || express_inflight.first_key_value().is_some_and(|(_, chunk)|
                        now.duration_since(chunk.first_sent) >= inactivity_timeout);
                if stalled || now.duration_since(last_peer_activity) >= inactivity_timeout {
                    break;
                }
                // Express priority frames retransmit aggressively independent of video cwnd,
                // scaling gracefully on high-RTT WAN links.
                let express_rto = srtt_ms
                    .map(|srtt| Duration::from_millis((srtt + 2.0 * rttvar_ms).clamp(15.0, 1000.0) as u64))
                    .unwrap_or(Duration::from_millis(35));
                let mut express_rtx_sent = 0usize;
                for chunk in express_inflight.values_mut() {
                    if express_rtx_sent >= MAX_RTX_PER_TICK {
                        break;
                    }
                    let chunk_rto = express_rto
                        .saturating_mul(1u32 << chunk.rtx_count.min(3))
                        .min(Duration::from_millis(2000));
                    if now.duration_since(chunk.last_sent) >= chunk_rto {
                        let _ = socket.send_to(&chunk.bytes, peer_addr).await;
                        chunk.last_sent = now;
                        chunk.retransmitted = true;
                        chunk.rtx_count = chunk.rtx_count.saturating_add(1);
                        express_rtx_sent += 1;
                    }
                }
                let mut rtx_sent = 0usize;
                for chunk in tx_inflight.values_mut() {
                    if rtx_sent >= MAX_RTX_PER_TICK {
                        break;
                    }
                    let chunk_rto = rto
                        .saturating_mul(1u32 << chunk.rtx_count.min(4))
                        .min(Duration::from_millis(4000));
                    if now.duration_since(chunk.last_sent) >= chunk_rto {
                        let _ = socket.send_to(&chunk.bytes, peer_addr).await;
                        chunk.last_sent = now;
                        chunk.retransmitted = true;
                        chunk.rtx_count = chunk.rtx_count.saturating_add(1);
                        rtx_sent += 1;
                    }
                }
                if rtx_sent > 0 && now.duration_since(last_cwnd_drop) >= rto {
                    ssthresh = (cwnd * 3 / 4).max(MIN_CWND_CHUNKS);
                    cwnd = ssthresh;
                    cwnd_ack_acc = 0;
                    last_cwnd_drop = now;
                }
                if rx_unacked_count > 0 && now.duration_since(last_ack_sent) >= Duration::from_millis(5) {
                    let sack = build_sack_bits(rx_acked, &rx_ooo);
                    let ack_pkt = encode_chunk_packet(PKT_ACK, 0, rx_acked, sack, &[]);
                    let _ = socket.send_to(&ack_pkt, peer_addr).await;
                    last_ack_sent = now;
                    rx_unacked_count = 0;
                }
                if now.duration_since(last_ping_sent) >= Duration::from_secs(2) {
                    let sack = build_sack_bits(rx_acked, &rx_ooo);
                    let ping_pkt = encode_chunk_packet(PKT_PING, 0, rx_acked, sack, &[]);
                    let _ = socket.send_to(&ping_pkt, peer_addr).await;
                    last_ping_sent = now;
                }
            }
            maybe_frame = rx_in.recv(), if !app_tx_closed && tx_queue.len() < tx_queue_cap => {
                match maybe_frame {
                    Some(frame) => {
                        let frame_len = u32::try_from(frame.len()).unwrap_or(0);
                        let mut encoded = Vec::with_capacity(4 + frame.len());
                        encoded.extend_from_slice(&frame_len.to_be_bytes());
                        encoded.extend_from_slice(&frame);
                        for piece in encoded.chunks(MAX_CHUNK_PAYLOAD) {
                            tx_queue.push_back(piece.to_vec());
                        }
                    }
                    None => {
                        app_tx_closed = true;
                    }
                }
            }
            recv_res = socket.recv_from(&mut recv_buf) => {
                let (first_n, first_from) = match recv_res {
                    Ok(pair) => pair,
                    Err(e) if is_transient_udp_err(&e) => continue,
                    Err(_) => break,
                };
                let mut cur_pkt = Some((first_n, first_from));
                let mut batch_count = 0usize;
                let mut batch_needs_ack = false;
                let mut peer_closed = false;

                while let Some((n, from)) = cur_pkt.take() {
                    batch_count += 1;
                    if from == peer_addr {
                        if n >= PUNCH_PKT_LEN
                            && &recv_buf[..4] == PUNCH_MAGIC
                            && recv_buf[4..12] == punch_tag
                            && recv_buf[12] == expected_peer_role
                        {
                            if recv_buf[13] == 0 {
                                let ack_pkt = build_punch_packet(&punch_tag, role, true);
                                let _ = socket.send_to(&ack_pkt, peer_addr).await;
                            }
                            last_peer_activity = Instant::now();
                        } else if n >= DATA_HEADER_LEN && &recv_buf[..4] == DATA_MAGIC {
                            let now = Instant::now();
                            last_peer_activity = now;
                            let pkt_type = recv_buf[4];
                            if (recv_buf[5] & CAP_EXPRESS) != 0 {
                                peer_supports_express = true;
                            }
                            let seq = u32::from_be_bytes(recv_buf[6..10].try_into().unwrap());
                            let peer_ack = u32::from_be_bytes(recv_buf[10..14].try_into().unwrap());
                            let peer_sack = u64::from_be_bytes(recv_buf[14..22].try_into().unwrap());

                            if pkt_type == PKT_EXPRESS_ACK {
                                if let Some(chunk) = express_inflight.remove(&seq) {
                                    if !chunk.retransmitted {
                                        let sample_ms =
                                            now.duration_since(chunk.first_sent).as_secs_f64() * 1000.0;
                                        match srtt_ms {
                                            None => {
                                                srtt_ms = Some(sample_ms);
                                                rttvar_ms = (sample_ms * 0.5).max(5.0);
                                            }
                                            Some(srtt) => {
                                                let diff = (srtt - sample_ms).abs();
                                                rttvar_ms = 0.75 * rttvar_ms + 0.25 * diff;
                                                srtt_ms = Some(0.875 * srtt + 0.125 * sample_ms);
                                            }
                                        }
                                    }
                                }
                            } else {
                                let ack_outcome = apply_ack(
                                    &mut tx_inflight,
                                    peer_ack,
                                    peer_sack,
                                    &socket,
                                    peer_addr,
                                    fast_rtx,
                                    now,
                                )
                                .await;
                                if let Some(sample_ms) = ack_outcome.rtt_sample_ms {
                                    match srtt_ms {
                                        None => {
                                            srtt_ms = Some(sample_ms);
                                            rttvar_ms = (sample_ms * 0.5).max(5.0);
                                        }
                                        Some(srtt) => {
                                            let diff = (srtt - sample_ms).abs();
                                            rttvar_ms = 0.75 * rttvar_ms + 0.25 * diff;
                                            srtt_ms = Some(0.875 * srtt + 0.125 * sample_ms);
                                        }
                                    }
                                    if ack_outcome.acked_count > 0 && !ack_outcome.fast_retx_sent {
                                        if cwnd < ssthresh {
                                            cwnd = (cwnd + ack_outcome.acked_count.min(2))
                                                .min(SEND_WINDOW_CHUNKS);
                                        } else {
                                            cwnd_ack_acc += ack_outcome.acked_count;
                                            if cwnd_ack_acc >= cwnd {
                                                cwnd = (cwnd + 1).min(SEND_WINDOW_CHUNKS);
                                                cwnd_ack_acc = 0;
                                            }
                                        }
                                    }
                                }
                                if ack_outcome.fast_retx_sent
                                    && now.duration_since(last_cwnd_drop) >= rto
                                {
                                    ssthresh = (cwnd * 7 / 8).max(MIN_CWND_CHUNKS);
                                    cwnd = ssthresh;
                                    cwnd_ack_acc = 0;
                                    last_cwnd_drop = now;
                                }

                                match pkt_type {
                                    PKT_CLOSE => {
                                        peer_closed = true;
                                        break;
                                    }
                                    PKT_ACK | PKT_PING => {}
                                    PKT_EXPRESS => {
                                        let ack_pkt = encode_chunk_packet(
                                            PKT_EXPRESS_ACK,
                                            seq,
                                            rx_acked,
                                            build_sack_bits(rx_acked, &rx_ooo),
                                            &[],
                                        );
                                        let _ = socket.send_to(&ack_pkt, peer_addr).await;
                                        let payload = &recv_buf[DATA_HEADER_LEN..n];
                                        if seq > express_rx_acked
                                            && usize::try_from(seq - express_rx_acked)
                                                .unwrap_or(usize::MAX)
                                                <= 128
                                        {
                                            express_rx_ooo
                                                .entry(seq)
                                                .or_insert_with(|| payload.to_vec());
                                            while let Some(ordered) =
                                                express_rx_ooo.remove(&(express_rx_acked + 1))
                                            {
                                                express_rx_acked += 1;
                                                if !ordered.is_empty()
                                                    && !enqueue_out(
                                                        &tx_out,
                                                        &mut pending_out,
                                                        ordered,
                                                    )
                                                {
                                                    return;
                                                }
                                            }
                                        }
                                    }
                                    PKT_DATA => {
                                        let payload = &recv_buf[DATA_HEADER_LEN..n];
                                        let gap_detected = seq > rx_acked + 1;
                                        let mut delivered = 0usize;
                                        if pending_out.len() < 128
                                            && seq > rx_acked
                                            && usize::try_from(seq - rx_acked)
                                                .unwrap_or(usize::MAX)
                                                <= REORDER_WINDOW_CHUNKS
                                        {
                                            rx_ooo.entry(seq).or_insert_with(|| payload.to_vec());
                                            while let Some(chunk) = rx_ooo.remove(&(rx_acked + 1)) {
                                                rx_acked += 1;
                                                rx_stream_buf.extend_from_slice(&chunk);
                                            }
                                            let Some(count) = drain_complete_frames(
                                                &mut rx_stream_buf,
                                                &tx_out,
                                                &mut pending_out,
                                            ) else {
                                                return;
                                            };
                                            delivered = count;
                                        }
                                        rx_unacked_count += 1;
                                        if delivered > 0 || gap_detected || rx_unacked_count >= 2 {
                                            batch_needs_ack = true;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }

                    if batch_count < MAX_RECV_BATCH {
                        if let Ok(next) = socket.try_recv_from(&mut recv_buf) {
                            cur_pkt = Some(next);
                        }
                    }
                }

                if peer_closed {
                    break;
                }
                if batch_needs_ack {
                    let sack = build_sack_bits(rx_acked, &rx_ooo);
                    let ack_pkt = encode_chunk_packet(PKT_ACK, 0, rx_acked, sack, &[]);
                    let _ = socket.send_to(&ack_pkt, peer_addr).await;
                    last_ack_sent = Instant::now();
                    rx_unacked_count = 0;
                }
            }
        }
    }
}

fn enqueue_out(
    tx_out: &mpsc::Sender<Vec<u8>>,
    pending_out: &mut VecDeque<Vec<u8>>,
    frame: Vec<u8>,
) -> bool {
    if pending_out.is_empty() {
        match tx_out.try_send(frame) {
            Ok(()) => return true,
            Err(mpsc::error::TrySendError::Full(f)) => {
                pending_out.push_back(f);
                return true;
            }
            Err(mpsc::error::TrySendError::Closed(_)) => return false,
        }
    }
    if tx_out.is_closed() {
        return false;
    }
    pending_out.push_back(frame);
    true
}

fn build_sack_bits(rx_acked: u32, rx_ooo: &BTreeMap<u32, Vec<u8>>) -> u64 {
    let mut bits = 0u64;
    for &seq in rx_ooo.keys() {
        if let Some(diff) = seq.checked_sub(rx_acked) {
            if (1..=64).contains(&diff) {
                bits |= 1u64 << (diff - 1);
            }
        }
    }
    bits
}

struct AckOutcome {
    rtt_sample_ms: Option<f64>,
    acked_count: usize,
    fast_retx_sent: bool,
}

async fn apply_ack(
    inflight: &mut BTreeMap<u32, InFlightChunk>,
    peer_ack: u32,
    peer_sack: u64,
    socket: &UdpSocket,
    peer_addr: SocketAddr,
    fast_rtx: Duration,
    now: Instant,
) -> AckOutcome {
    let mut rtt_sample_ms = None;
    let mut acked_count = 0usize;
    inflight.retain(|&seq, chunk| {
        if seq <= peer_ack {
            acked_count += 1;
            if !chunk.retransmitted {
                rtt_sample_ms = Some(now.duration_since(chunk.first_sent).as_secs_f64() * 1000.0);
            }
            return false;
        }
        let diff = seq - peer_ack;
        if (1..=64).contains(&diff) && (peer_sack & (1u64 << (diff - 1))) != 0 {
            acked_count += 1;
            return false;
        }
        true
    });

    // Fast retransmit up to MAX_FAST_RTX_PER_ACK missing holes that have at least 2 higher
    // chunks SACKed so multi-packet Wi-Fi micro-bursts recover in 1 RTT instead of N RTTs.
    let mut fast_retx_sent = false;
    if peer_sack.count_ones() >= 2 {
        let max_sacked_diff = 64 - peer_sack.leading_zeros();
        let max_sacked_seq = peer_ack.saturating_add(max_sacked_diff);
        let mut rtx_burst = 0usize;
        for (&seq, chunk) in inflight.iter_mut() {
            if seq >= max_sacked_seq || rtx_burst >= MAX_FAST_RTX_PER_ACK {
                break;
            }
            let diff = seq.saturating_sub(peer_ack);
            if diff == 0 || diff >= 64 {
                continue;
            }
            let sacked_ahead = (peer_sack >> diff).count_ones();
            if sacked_ahead >= 2 && now.duration_since(chunk.last_sent) >= fast_rtx {
                let _ = socket.send_to(&chunk.bytes, peer_addr).await;
                chunk.last_sent = now;
                chunk.retransmitted = true;
                chunk.rtx_count = chunk.rtx_count.saturating_add(1);
                fast_retx_sent = true;
                rtx_burst += 1;
            }
        }
    }
    AckOutcome {
        rtt_sample_ms,
        acked_count,
        fast_retx_sent,
    }
}

fn drain_complete_frames(
    stream_buf: &mut Vec<u8>,
    tx_out: &mpsc::Sender<Vec<u8>>,
    pending_out: &mut VecDeque<Vec<u8>>,
) -> Option<usize> {
    let mut delivered = 0usize;
    while pending_out.len() < 128 {
        if stream_buf.len() < 4 {
            return Some(delivered);
        }
        let len = u32::from_be_bytes(stream_buf[..4].try_into().unwrap()) as usize;
        if len == 0 || len > MAX_UDP_FRAME_LEN {
            return None;
        }
        if stream_buf.len() < 4 + len {
            return Some(delivered);
        }
        let frame = stream_buf[4..4 + len].to_vec();
        stream_buf.drain(..4 + len);
        if !enqueue_out(tx_out, pending_out, frame) {
            return None;
        }
        delivered += 1;
    }
    Some(delivered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn punch_and_fragmented_large_frame_round_trip() {
        let s_ctrl = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let s_host = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let a_ctrl = s_ctrl.local_addr().unwrap();
        let a_host = s_host.local_addr().unwrap();
        let host_targets = [a_host];
        let ctrl_targets = [a_ctrl];

        let (ctrl_res, host_res) = tokio::join!(
            punch_udp_socket(
                Arc::clone(&s_ctrl),
                "sess-punch-1",
                SessionRole::Controller,
                &host_targets,
                Duration::from_secs(2),
            ),
            punch_udp_socket(
                Arc::clone(&s_host),
                "sess-punch-1",
                SessionRole::Host,
                &ctrl_targets,
                Duration::from_secs(2),
            ),
        );
        let peer_for_ctrl = ctrl_res.unwrap();
        let peer_for_host = host_res.unwrap();
        assert_eq!(peer_for_ctrl, a_host);
        assert_eq!(peer_for_host, a_ctrl);

        let mut ch_ctrl = UdpFrameChannel::new(
            s_ctrl,
            peer_for_ctrl,
            "sess-punch-1",
            SessionRole::Controller,
        );
        let mut ch_host =
            UdpFrameChannel::new(s_host, peer_for_host, "sess-punch-1", SessionRole::Host);

        let large_payload: Vec<u8> = (0..150_000).map(|i| (i % 251) as u8).collect();
        let large_clone = large_payload.clone();

        let send_task = tokio::spawn(async move {
            ch_ctrl.send_binary(vec![1, 2, 3, 4]).await.unwrap();
            ch_ctrl.send_binary(large_clone).await.unwrap();
            ch_ctrl
        });

        ch_host.peek_ready().await.unwrap();
        assert_eq!(ch_host.recv_binary().await.unwrap(), vec![1, 2, 3, 4]);
        assert_eq!(ch_host.recv_binary().await.unwrap(), large_payload);
        let ch_ctrl = send_task.await.unwrap();
        let _ = ch_ctrl.close().await;
        let _ = ch_host.close().await;
    }

    #[tokio::test]
    async fn arq_recovers_from_packet_loss() {
        // Proxy dropping every 6th DATA packet in both directions to verify SACK recovery
        let a = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let p_a = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let p_b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());

        let addr_a = a.local_addr().unwrap();
        let addr_pa = p_a.local_addr().unwrap();
        let addr_pb = p_b.local_addr().unwrap();
        let addr_b = b.local_addr().unwrap();

        let pa_clone = Arc::clone(&p_a);
        let pb_clone = Arc::clone(&p_b);
        let fwd_ab = tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            let mut count = 0u32;
            while let Ok((n, _)) = pa_clone.recv_from(&mut buf).await {
                count += 1;
                if count.is_multiple_of(6) {
                    continue;
                }
                let _ = pb_clone.send_to(&buf[..n], addr_b).await;
            }
        });
        let fwd_ba = tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            let mut count = 0u32;
            while let Ok((n, _)) = p_b.recv_from(&mut buf).await {
                count += 1;
                if count.is_multiple_of(7) {
                    continue;
                }
                let _ = p_a.send_to(&buf[..n], addr_a).await;
            }
        });

        let mut ch_a = UdpFrameChannel::new(a, addr_pa, "sess-loss", SessionRole::Controller);
        let mut ch_b = UdpFrameChannel::new(b, addr_pb, "sess-loss", SessionRole::Host);

        let frames: Vec<Vec<u8>> = (0..12).map(|i| vec![i as u8; 4000]).collect();
        for f in &frames {
            ch_a.send_binary(f.clone()).await.unwrap();
        }
        for expected in frames {
            let got = tokio::time::timeout(Duration::from_secs(4), ch_b.recv_binary())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(got, expected);
        }

        fwd_ab.abort();
        fwd_ba.abort();
        let _ = ch_a.close().await;
        let _ = ch_b.close().await;
    }

    #[tokio::test]
    async fn return_path_pings_cannot_keep_unacknowledged_data_alive() {
        let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let peer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let dest = socket.local_addr().unwrap();
        let (tx, input) = mpsc::channel(1);
        let (output, mut rx) = mpsc::channel(1);
        let pump = tokio::spawn(run_udp_arq_pump(
            socket,
            peer.local_addr().unwrap(),
            [0; 8],
            SessionRole::Host,
            input,
            output,
            Duration::from_millis(400),
        ));
        tx.send(vec![1; 1024]).await.unwrap();
        let ping = encode_chunk_packet(PKT_PING, 0, 0, 0, &[]);
        let mut received = 0;
        let mut buf = [0; 2048];
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(30)) => {
                        peer.send_to(&ping,dest).await.unwrap();
                    }
                    packet = peer.recv_from(&mut buf) => {
                        packet.unwrap();
                        received += 1;
                        peer.send_to(&ping,dest).await.unwrap();
                    }
                    frame = rx.recv() => {
                        assert!(frame.is_none());
                        break;
                    }
                }
            }
        })
        .await
        .expect("retransmission did not terminate");
        pump.await.unwrap();
        assert!(received >= 2);
        assert!(tx.is_closed());
    }

    #[tokio::test]
    async fn duplex_recovers_from_blackout_delay_duplicates_and_reordering() {
        let a = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let proxy = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let addr_a = a.local_addr().unwrap();
        let addr_b = b.local_addr().unwrap();
        let via = proxy.local_addr().unwrap();
        let forward = tokio::spawn(async move {
            let mut pending = tokio::task::JoinSet::new();
            let mut buf = [0; 2048];
            let mut count = 0usize;
            let start = Instant::now();
            loop {
                let (n, from) = proxy.recv_from(&mut buf).await.unwrap();
                count += 1;
                if start.elapsed() < Duration::from_millis(300) || count.is_multiple_of(9) {
                    continue;
                }
                let target = if from == addr_a { addr_b } else { addr_a };
                let bytes = buf[..n].to_vec();
                let out = Arc::clone(&proxy);
                while pending.try_join_next().is_some() {}
                pending.spawn(async move {
                    let delay = if count.is_multiple_of(5) { 110 } else { 45 };
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                    out.send_to(&bytes, target).await.unwrap();
                    if count.is_multiple_of(13) {
                        out.send_to(&bytes, target).await.unwrap();
                    }
                });
            }
        });
        let mut left = UdpFrameChannel::new(a, via, "duplex", SessionRole::Controller);
        let mut right = UdpFrameChannel::new(b, via, "duplex", SessionRole::Host);
        // Cross several send windows and verify exact frame boundaries in both directions.
        tokio::time::timeout(Duration::from_secs(10), async {
            for i in 0..16u8 {
                left.send_binary(vec![i; 4096]).await.unwrap();
                right.send_binary(vec![255 - i; 16384]).await.unwrap();
            }
            for i in 0..16u8 {
                let (incoming, outgoing) = tokio::join!(left.recv_binary(), right.recv_binary());
                assert!(incoming.unwrap() == vec![255 - i; 16384]);
                assert!(outgoing.unwrap() == vec![i; 4096]);
            }
        })
        .await
        .expect("duplex stalled");
        forward.abort();
        let _ = tokio::join!(left.close(), right.close());
    }

    #[tokio::test]
    async fn small_frame_receives_immediate_ack_without_delayed_ack_wait() {
        let sender = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let receiver = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let sender_addr = sender.local_addr().unwrap();
        let receiver_addr = receiver.local_addr().unwrap();

        let (tx_in, rx_in) = mpsc::channel(4);
        let (tx_out, mut rx_out) = mpsc::channel(4);
        let pump = tokio::spawn(run_udp_arq_pump(
            receiver,
            sender_addr,
            [0; 8],
            SessionRole::Host,
            rx_in,
            tx_out,
            Duration::from_secs(5),
        ));

        let started = Instant::now();
        let pkt = encode_chunk_packet(PKT_DATA, 1, 0, 0, &[0, 0, 0, 4, 1, 2, 3, 4]);
        sender.send_to(&pkt, receiver_addr).await.unwrap();
        assert_eq!(rx_out.recv().await.unwrap(), vec![1, 2, 3, 4]);

        let mut buf = [0u8; 64];
        let (n, _) = tokio::time::timeout(Duration::from_millis(200), sender.recv_from(&mut buf))
            .await
            .expect("expected immediate ACK")
            .unwrap();
        assert!(n >= DATA_HEADER_LEN && buf[4] == PKT_ACK);
        assert_eq!(u32::from_be_bytes(buf[10..14].try_into().unwrap()), 1);
        assert!(started.elapsed() < Duration::from_millis(50));

        drop(tx_in);
        pump.abort();
    }

    #[tokio::test]
    async fn arq_survives_heavy_loss_and_jitter_without_stalling() {
        let a = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let proxy = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let addr_a = a.local_addr().unwrap();
        let addr_b = b.local_addr().unwrap();
        let via = proxy.local_addr().unwrap();

        let forward = tokio::spawn(async move {
            let mut pending = tokio::task::JoinSet::new();
            let mut buf = [0u8; 2048];
            let mut count = 0usize;
            while let Ok((n, from)) = proxy.recv_from(&mut buf).await {
                count += 1;
                // Drop 20% of packets (every 5th packet).
                if count.is_multiple_of(5) {
                    continue;
                }
                let target = if from == addr_a { addr_b } else { addr_a };
                let bytes = buf[..n].to_vec();
                let out = Arc::clone(&proxy);
                while pending.try_join_next().is_some() {}
                pending.spawn(async move {
                    let delay = if count.is_multiple_of(7) { 40 } else { 8 };
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                    let _ = out.send_to(&bytes, target).await;
                });
            }
        });

        let mut ch_a = UdpFrameChannel::new(a, via, "heavy-loss", SessionRole::Controller);
        let mut ch_b = UdpFrameChannel::new(b, via, "heavy-loss", SessionRole::Host);
        let frames: Vec<Vec<u8>> = (0..10u8).map(|i| vec![i; 6000]).collect();

        tokio::time::timeout(Duration::from_secs(10), async {
            for f in &frames {
                ch_a.send_binary(f.clone()).await.unwrap();
            }
            for expected in frames {
                assert_eq!(ch_b.recv_binary().await.unwrap(), expected);
            }
        })
        .await
        .expect("heavy-loss ARQ stalled");

        forward.abort();
        let _ = tokio::join!(ch_a.close(), ch_b.close());
    }

    #[tokio::test]
    async fn multi_hole_burst_loss_fast_retransmits_in_one_ack() {
        let sender = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let receiver = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let recv_addr = receiver.local_addr().unwrap();

        let old = Instant::now() - Duration::from_millis(50);
        let mut inflight = BTreeMap::new();
        for seq in 2..=6u32 {
            let bytes = encode_chunk_packet(PKT_DATA, seq, 0, 0, &[seq as u8; 32]);
            inflight.insert(
                seq,
                InFlightChunk {
                    bytes,
                    first_sent: old,
                    last_sent: old,
                    retransmitted: false,
                    rtx_count: 0,
                },
            );
        }
        // Peer ACKed seq 1 and SACKed seq 5 and seq 6 (bits 3 and 4 -> seq 2,3,4 are missing holes).
        let sack = (1u64 << 3) | (1u64 << 4);
        let outcome = apply_ack(
            &mut inflight,
            1,
            sack,
            &sender,
            recv_addr,
            Duration::from_millis(10),
            Instant::now(),
        )
        .await;
        assert!(outcome.fast_retx_sent);
        assert_eq!(outcome.acked_count, 2); // seq 5 and seq 6 SACKed

        let mut got_seqs = Vec::new();
        let mut buf = [0u8; 256];
        for _ in 0..3 {
            let (n, _) =
                tokio::time::timeout(Duration::from_millis(200), receiver.recv_from(&mut buf))
                    .await
                    .expect("expected all 3 holes to fast-retransmit")
                    .unwrap();
            assert!(n >= DATA_HEADER_LEN);
            got_seqs.push(u32::from_be_bytes(buf[6..10].try_into().unwrap()));
        }
        assert_eq!(got_seqs, vec![2, 3, 4]);
    }
}

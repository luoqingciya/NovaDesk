use super::wire::{
    build_punch_packet, encode_chunk_packet, encode_control_packet, is_transient_udp_err,
    CAP_EXPRESS, DATA_HEADER_LEN, DATA_MAGIC, MAX_CHUNK_PAYLOAD, MAX_FAST_RTX_PER_ACK,
    MAX_PENDING_OUT, MAX_RECV_BATCH, MAX_RTX_PER_TICK, MAX_UDP_FRAME_LEN, MIN_CWND_CHUNKS,
    PACING_BURST_CHUNKS, PACING_MIN_SRTT_MS, PKT_ACK, PKT_CLOSE, PKT_DATA, PKT_EXPRESS,
    PKT_EXPRESS_ACK, PKT_PING, PUNCH_MAGIC, PUNCH_PKT_LEN, REORDER_WINDOW_CHUNKS,
    SEND_WINDOW_CHUNKS,
};
use novadesk_domain::SessionRole;
use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, Notify};

pub(crate) struct InFlightChunk {
    pub(crate) bytes: Vec<u8>,
    pub(crate) first_sent: Instant,
    pub(crate) last_sent: Instant,
    pub(crate) retransmitted: bool,
    pub(crate) rtx_count: u8,
}

struct RttEstimator {
    srtt_ms: Option<f64>,
    rttvar_ms: f64,
}

impl RttEstimator {
    fn new() -> Self {
        Self {
            srtt_ms: None,
            rttvar_ms: 15.0,
        }
    }

    fn record_sample(&mut self, sample_ms: f64) {
        match self.srtt_ms {
            None => {
                self.srtt_ms = Some(sample_ms);
                self.rttvar_ms = (sample_ms * 0.5).max(5.0);
            }
            Some(srtt) => {
                let diff = (srtt - sample_ms).abs();
                self.rttvar_ms = 0.75 * self.rttvar_ms + 0.25 * diff;
                self.srtt_ms = Some(0.875 * srtt + 0.125 * sample_ms);
            }
        }
    }

    fn rto(&self) -> Duration {
        self.srtt_ms
            .map(|srtt| {
                Duration::from_millis((srtt + 4.0 * self.rttvar_ms).clamp(25.0, 2000.0) as u64)
            })
            .unwrap_or(Duration::from_millis(65))
    }

    fn fast_rtx(&self) -> Duration {
        self.srtt_ms
            .map(|srtt| Duration::from_millis((srtt * 0.75).clamp(15.0, 200.0) as u64))
            .unwrap_or(Duration::from_millis(20))
    }

    fn express_rto(&self) -> Duration {
        self.srtt_ms
            .map(|srtt| {
                Duration::from_millis((srtt + 2.0 * self.rttvar_ms).clamp(15.0, 1000.0) as u64)
            })
            .unwrap_or(Duration::from_millis(35))
    }

    fn wan_pacing(&self) -> bool {
        self.srtt_ms.is_some_and(|srtt| srtt >= PACING_MIN_SRTT_MS)
    }

    fn srtt_or_default(&self) -> f64 {
        self.srtt_ms.unwrap_or(20.0)
    }
}

struct CongestionWindow {
    cwnd: usize,
    ssthresh: usize,
    ack_acc: usize,
    last_drop: Instant,
    next_pace_at: Instant,
}

impl CongestionWindow {
    fn new(now: Instant) -> Self {
        Self {
            cwnd: 64,
            ssthresh: SEND_WINDOW_CHUNKS,
            ack_acc: 0,
            last_drop: now.checked_sub(Duration::from_secs(1)).unwrap_or(now),
            next_pace_at: now,
        }
    }

    fn queue_cap(&self) -> usize {
        (self.cwnd / 2).max(8)
    }

    fn on_ack(&mut self, acked_count: usize) {
        if self.cwnd < self.ssthresh {
            self.cwnd = (self.cwnd + acked_count.min(2)).min(SEND_WINDOW_CHUNKS);
        } else {
            self.ack_acc += acked_count;
            if self.ack_acc >= self.cwnd {
                self.cwnd = (self.cwnd + 1).min(SEND_WINDOW_CHUNKS);
                self.ack_acc = 0;
            }
        }
    }

    fn on_loss(&mut self, now: Instant, rto: Duration, num: usize, den: usize) {
        if now.duration_since(self.last_drop) >= rto {
            self.ssthresh = (self.cwnd * num / den).max(MIN_CWND_CHUNKS);
            self.cwnd = self.ssthresh;
            self.ack_acc = 0;
            self.last_drop = now;
        }
    }

    fn schedule_next_pace(&mut self, srtt_ms: f64, now: Instant) {
        let bursts_per_rtt = (self.cwnd as f64 / PACING_BURST_CHUNKS as f64).max(2.0);
        let pace_us = ((srtt_ms * 1000.0) / bursts_per_rtt).clamp(1000.0, 25_000.0) as u64;
        self.next_pace_at = now + Duration::from_micros(pace_us);
    }
}

struct QueuedFrame {
    data: Vec<u8>,
    offset: usize,
}

/// Queues whole outbound frames and slices each chunk directly into its final wire packet,
/// cutting TX payload copies from 3 down to 1 and avoiding N intermediate chunk Vecs.
struct TxFrameQueue {
    frames: VecDeque<QueuedFrame>,
    pending_chunks: usize,
}

impl TxFrameQueue {
    fn new() -> Self {
        Self {
            frames: VecDeque::new(),
            pending_chunks: 0,
        }
    }

    fn is_empty(&self) -> bool {
        self.pending_chunks == 0
    }

    fn chunk_len(&self) -> usize {
        self.pending_chunks
    }

    fn push_frame(&mut self, data: Vec<u8>) {
        let total = 4 + data.len();
        self.pending_chunks += total.div_ceil(MAX_CHUNK_PAYLOAD);
        self.frames.push_back(QueuedFrame { data, offset: 0 });
    }

    fn pop_chunk_packet(&mut self, seq: u32, ack: u32, sack_bits: u64) -> Option<Vec<u8>> {
        let front = self.frames.front_mut()?;
        let total = 4 + front.data.len();
        let take = (total - front.offset).min(MAX_CHUNK_PAYLOAD);

        let header = encode_control_packet(PKT_DATA, seq, ack, sack_bits);
        let mut pkt = Vec::with_capacity(DATA_HEADER_LEN + take);
        pkt.extend_from_slice(&header);

        if front.offset < 4 {
            let len_bytes = u32::try_from(front.data.len()).unwrap_or(0).to_be_bytes();
            let hdr_take = (4 - front.offset).min(take);
            pkt.extend_from_slice(&len_bytes[front.offset..front.offset + hdr_take]);
            let data_take = take - hdr_take;
            if data_take > 0 {
                pkt.extend_from_slice(&front.data[..data_take]);
            }
        } else {
            let data_off = front.offset - 4;
            pkt.extend_from_slice(&front.data[data_off..data_off + take]);
        }

        front.offset += take;
        self.pending_chunks -= 1;
        if front.offset >= total {
            self.frames.pop_front();
        }
        Some(pkt)
    }
}

struct RxReassembler {
    rx_acked: u32,
    rx_ooo: BTreeMap<u32, Vec<u8>>,
    stream_buf: Vec<u8>,
    stream_head: usize,
}

impl RxReassembler {
    fn new() -> Self {
        Self {
            rx_acked: 0,
            rx_ooo: BTreeMap::new(),
            stream_buf: Vec::new(),
            stream_head: 0,
        }
    }

    fn build_sack_bits(&self) -> u64 {
        let mut bits = 0u64;
        let lo = self.rx_acked.saturating_add(1);
        let hi = self.rx_acked.saturating_add(64);
        for (&seq, _) in self.rx_ooo.range(lo..=hi) {
            let diff = seq - self.rx_acked;
            bits |= 1u64 << (diff - 1);
        }
        bits
    }

    fn ingest_chunk(
        &mut self,
        seq: u32,
        payload: &[u8],
        tx_out: &mpsc::Sender<Vec<u8>>,
        pending_out: &mut VecDeque<Vec<u8>>,
    ) -> Option<usize> {
        if pending_out.len() >= MAX_PENDING_OUT
            || seq <= self.rx_acked
            || usize::try_from(seq - self.rx_acked).unwrap_or(usize::MAX) > REORDER_WINDOW_CHUNKS
        {
            return Some(0);
        }

        // Fast path for in-order chunks: bypasses BTreeMap and avoids payload.to_vec().
        if seq == self.rx_acked + 1 {
            self.rx_acked += 1;
            self.stream_buf.extend_from_slice(payload);
            while let Some(chunk) = self.rx_ooo.remove(&(self.rx_acked + 1)) {
                self.rx_acked += 1;
                self.stream_buf.extend_from_slice(&chunk);
            }
            return self.drain_complete_frames(tx_out, pending_out);
        }

        self.rx_ooo.entry(seq).or_insert_with(|| payload.to_vec());
        Some(0)
    }

    fn drain_complete_frames(
        &mut self,
        tx_out: &mpsc::Sender<Vec<u8>>,
        pending_out: &mut VecDeque<Vec<u8>>,
    ) -> Option<usize> {
        let mut delivered = 0usize;
        while pending_out.len() < MAX_PENDING_OUT {
            let avail = self.stream_buf.len() - self.stream_head;
            if avail < 4 {
                break;
            }
            let len = u32::from_be_bytes(
                self.stream_buf[self.stream_head..self.stream_head + 4]
                    .try_into()
                    .unwrap(),
            ) as usize;
            if len == 0 || len > MAX_UDP_FRAME_LEN {
                return None;
            }
            if avail < 4 + len {
                break;
            }
            let frame_start = self.stream_head + 4;
            let frame = self.stream_buf[frame_start..frame_start + len].to_vec();
            self.stream_head = frame_start + len;
            if !enqueue_out(tx_out, pending_out, frame) {
                return None;
            }
            delivered += 1;
        }
        if self.stream_head == self.stream_buf.len() {
            self.stream_buf.clear();
            self.stream_head = 0;
        } else if self.stream_head >= 65536 {
            let rem = self.stream_buf.len() - self.stream_head;
            self.stream_buf.copy_within(self.stream_head.., 0);
            self.stream_buf.truncate(rem);
            self.stream_head = 0;
        }
        Some(delivered)
    }
}

pub(crate) struct AckOutcome {
    pub(crate) rtt_sample_ms: Option<f64>,
    pub(crate) acked_count: usize,
    pub(crate) fast_retx_sent: bool,
}

pub(crate) async fn apply_ack(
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

    // Pop cumulatively acknowledged chunks from the front in O(popped).
    while let Some(entry) = inflight.first_entry() {
        if *entry.key() <= peer_ack {
            let chunk = entry.remove();
            acked_count += 1;
            if !chunk.retransmitted {
                rtt_sample_ms = Some(now.duration_since(chunk.first_sent).as_secs_f64() * 1000.0);
            }
        } else {
            break;
        }
    }

    // Remove SACKed chunks by probing set bits in O(popcount(SACK)).
    let mut sack_mask = peer_sack;
    while sack_mask != 0 {
        let tz = sack_mask.trailing_zeros();
        sack_mask &= sack_mask - 1;
        let seq = peer_ack.saturating_add(tz + 1);
        if inflight.remove(&seq).is_some() {
            acked_count += 1;
        }
    }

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

async fn retransmit_inflight(
    inflight: &mut BTreeMap<u32, InFlightChunk>,
    base_rto: Duration,
    max_shift: u8,
    max_backoff: Duration,
    now: Instant,
    socket: &UdpSocket,
    peer_addr: SocketAddr,
) -> usize {
    let mut sent = 0usize;
    for chunk in inflight.values_mut() {
        if sent >= MAX_RTX_PER_TICK {
            break;
        }
        let chunk_rto = base_rto
            .saturating_mul(1u32 << chunk.rtx_count.min(max_shift))
            .min(max_backoff);
        if now.duration_since(chunk.last_sent) >= chunk_rto {
            let _ = socket.send_to(&chunk.bytes, peer_addr).await;
            chunk.last_sent = now;
            chunk.retransmitted = true;
            chunk.rtx_count = chunk.rtx_count.saturating_add(1);
            sent += 1;
        }
    }
    sent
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

struct ArqPump {
    socket: Arc<UdpSocket>,
    peer_addr: SocketAddr,
    punch_tag: [u8; 8],
    role: SessionRole,
    expected_peer_role: u8,
    inactivity_timeout: Duration,
    close_done: Arc<Notify>,

    tx_queue: TxFrameQueue,
    tx_inflight: BTreeMap<u32, InFlightChunk>,
    next_tx_seq: u32,

    peer_supports_express: bool,
    express_inflight: BTreeMap<u32, InFlightChunk>,
    next_express_seq: u32,
    express_rx_acked: u32,
    express_rx_ooo: BTreeMap<u32, Vec<u8>>,

    rx: RxReassembler,
    rx_unacked_count: u32,
    pending_out: VecDeque<Vec<u8>>,

    app_tx_closed: bool,
    prio_tx_closed: bool,
    last_peer_activity: Instant,
    last_ping_sent: Instant,
    last_ack_sent: Instant,
    rtt: RttEstimator,
    cc: CongestionWindow,
}

impl ArqPump {
    fn new(
        socket: Arc<UdpSocket>,
        peer_addr: SocketAddr,
        punch_tag: [u8; 8],
        role: SessionRole,
        inactivity_timeout: Duration,
        close_done: Arc<Notify>,
    ) -> Self {
        let now = Instant::now();
        let expected_peer_role = match role {
            SessionRole::Controller => 2u8,
            SessionRole::Host => 1u8,
        };
        Self {
            socket,
            peer_addr,
            punch_tag,
            role,
            expected_peer_role,
            inactivity_timeout,
            close_done,
            tx_queue: TxFrameQueue::new(),
            tx_inflight: BTreeMap::new(),
            next_tx_seq: 1,
            peer_supports_express: false,
            express_inflight: BTreeMap::new(),
            next_express_seq: 1,
            express_rx_acked: 0,
            express_rx_ooo: BTreeMap::new(),
            rx: RxReassembler::new(),
            rx_unacked_count: 0,
            pending_out: VecDeque::new(),
            app_tx_closed: false,
            prio_tx_closed: false,
            last_peer_activity: now,
            last_ping_sent: now,
            last_ack_sent: now,
            rtt: RttEstimator::new(),
            cc: CongestionWindow::new(now),
        }
    }

    async fn flush_tx(&mut self) {
        let now_flush = Instant::now();
        let wan_pacing = self.rtt.wan_pacing();
        if self.tx_queue.is_empty()
            || self.tx_inflight.len() >= self.cc.cwnd
            || (wan_pacing && now_flush < self.cc.next_pace_at)
        {
            return;
        }
        let burst_limit = if wan_pacing {
            PACING_BURST_CHUNKS
        } else {
            self.cc.cwnd
        };
        let mut burst_sent = 0usize;
        while self.tx_inflight.len() < self.cc.cwnd && burst_sent < burst_limit {
            let seq = self.next_tx_seq;
            let sack = self.rx.build_sack_bits();
            let Some(pkt) = self.tx_queue.pop_chunk_packet(seq, self.rx.rx_acked, sack) else {
                break;
            };
            self.next_tx_seq = self.next_tx_seq.wrapping_add(1).max(1);
            let now = Instant::now();
            let _ = self.socket.send_to(&pkt, self.peer_addr).await;
            self.tx_inflight.insert(
                seq,
                InFlightChunk {
                    bytes: pkt,
                    first_sent: now,
                    last_sent: now,
                    retransmitted: false,
                    rtx_count: 0,
                },
            );
            self.last_ack_sent = now;
            self.rx_unacked_count = 0;
            burst_sent += 1;
        }
        if wan_pacing && !self.tx_queue.is_empty() {
            self.cc
                .schedule_next_pace(self.rtt.srtt_or_default(), Instant::now());
        }
    }

    async fn send_priority_frame(&mut self, frame: Vec<u8>) {
        if self.peer_supports_express && frame.len() <= MAX_CHUNK_PAYLOAD {
            let seq = self.next_express_seq;
            self.next_express_seq = self.next_express_seq.wrapping_add(1).max(1);
            let pkt = encode_chunk_packet(
                PKT_EXPRESS,
                seq,
                self.rx.rx_acked,
                self.rx.build_sack_bits(),
                &frame,
            );
            let now = Instant::now();
            let _ = self.socket.send_to(&pkt, self.peer_addr).await;
            self.express_inflight.insert(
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
            self.tx_queue.push_frame(frame);
        }
    }

    /// Returns `false` if the session has timed out and the pump must exit.
    async fn on_tick(&mut self, rto: Duration) -> bool {
        let now = Instant::now();
        // A working return path can deliver pings forever even when every outgoing
        // data packet is lost. Bound the oldest unacknowledged chunk.
        let stalled = self
            .tx_inflight
            .first_key_value()
            .is_some_and(|(_, chunk)| {
                now.duration_since(chunk.first_sent) >= self.inactivity_timeout
            })
            || self
                .express_inflight
                .first_key_value()
                .is_some_and(|(_, chunk)| {
                    now.duration_since(chunk.first_sent) >= self.inactivity_timeout
                });
        if stalled || now.duration_since(self.last_peer_activity) >= self.inactivity_timeout {
            return false;
        }

        // Express priority frames retransmit aggressively independent of video cwnd.
        let _ = retransmit_inflight(
            &mut self.express_inflight,
            self.rtt.express_rto(),
            3,
            Duration::from_millis(2000),
            now,
            &self.socket,
            self.peer_addr,
        )
        .await;

        let rtx_sent = retransmit_inflight(
            &mut self.tx_inflight,
            rto,
            4,
            Duration::from_millis(4000),
            now,
            &self.socket,
            self.peer_addr,
        )
        .await;
        if rtx_sent > 0 {
            self.cc.on_loss(now, rto, 3, 4);
        }

        if self.rx_unacked_count > 0
            && now.duration_since(self.last_ack_sent) >= Duration::from_millis(5)
        {
            let ack_pkt =
                encode_control_packet(PKT_ACK, 0, self.rx.rx_acked, self.rx.build_sack_bits());
            let _ = self.socket.send_to(&ack_pkt, self.peer_addr).await;
            self.last_ack_sent = now;
            self.rx_unacked_count = 0;
        }
        if now.duration_since(self.last_ping_sent) >= Duration::from_secs(2) {
            let ping_pkt =
                encode_control_packet(PKT_PING, 0, self.rx.rx_acked, self.rx.build_sack_bits());
            let _ = self.socket.send_to(&ping_pkt, self.peer_addr).await;
            self.last_ping_sent = now;
        }
        true
    }

    /// Returns `false` if the peer closed or the downstream receiver dropped.
    async fn handle_rx_batch(
        &mut self,
        first: (usize, SocketAddr),
        recv_buf: &mut [u8; 2048],
        tx_out: &mpsc::Sender<Vec<u8>>,
        rto: Duration,
        fast_rtx: Duration,
    ) -> bool {
        let mut cur_pkt = Some(first);
        let mut batch_count = 0usize;
        let mut batch_needs_ack = false;
        let mut peer_closed = false;

        while let Some((n, from)) = cur_pkt.take() {
            batch_count += 1;
            if from == self.peer_addr {
                if n >= PUNCH_PKT_LEN
                    && &recv_buf[..4] == PUNCH_MAGIC
                    && recv_buf[4..12] == self.punch_tag
                    && recv_buf[12] == self.expected_peer_role
                {
                    if recv_buf[13] == 0 {
                        let ack_pkt = build_punch_packet(&self.punch_tag, self.role, true);
                        let _ = self.socket.send_to(&ack_pkt, self.peer_addr).await;
                    }
                    self.last_peer_activity = Instant::now();
                } else if n >= DATA_HEADER_LEN && &recv_buf[..4] == DATA_MAGIC {
                    let now = Instant::now();
                    self.last_peer_activity = now;
                    let pkt_type = recv_buf[4];
                    if (recv_buf[5] & CAP_EXPRESS) != 0 {
                        self.peer_supports_express = true;
                    }
                    let seq = u32::from_be_bytes(recv_buf[6..10].try_into().unwrap());
                    let peer_ack = u32::from_be_bytes(recv_buf[10..14].try_into().unwrap());
                    let peer_sack = u64::from_be_bytes(recv_buf[14..22].try_into().unwrap());

                    if pkt_type == PKT_EXPRESS_ACK {
                        if let Some(chunk) = self.express_inflight.remove(&seq) {
                            if !chunk.retransmitted {
                                let sample_ms =
                                    now.duration_since(chunk.first_sent).as_secs_f64() * 1000.0;
                                self.rtt.record_sample(sample_ms);
                            }
                        }
                    } else {
                        let ack_outcome = apply_ack(
                            &mut self.tx_inflight,
                            peer_ack,
                            peer_sack,
                            &self.socket,
                            self.peer_addr,
                            fast_rtx,
                            now,
                        )
                        .await;
                        if let Some(sample_ms) = ack_outcome.rtt_sample_ms {
                            self.rtt.record_sample(sample_ms);
                            if ack_outcome.acked_count > 0 && !ack_outcome.fast_retx_sent {
                                self.cc.on_ack(ack_outcome.acked_count);
                            }
                        }
                        if ack_outcome.fast_retx_sent {
                            self.cc.on_loss(now, rto, 7, 8);
                        }

                        match pkt_type {
                            PKT_CLOSE => {
                                peer_closed = true;
                                break;
                            }
                            PKT_ACK | PKT_PING => {}
                            PKT_EXPRESS => {
                                let ack_pkt = encode_control_packet(
                                    PKT_EXPRESS_ACK,
                                    seq,
                                    self.rx.rx_acked,
                                    self.rx.build_sack_bits(),
                                );
                                let _ = self.socket.send_to(&ack_pkt, self.peer_addr).await;
                                let payload = &recv_buf[DATA_HEADER_LEN..n];
                                if seq > self.express_rx_acked
                                    && usize::try_from(seq - self.express_rx_acked)
                                        .unwrap_or(usize::MAX)
                                        <= 128
                                {
                                    if seq == self.express_rx_acked + 1 {
                                        self.express_rx_acked += 1;
                                        if !payload.is_empty()
                                            && !enqueue_out(
                                                tx_out,
                                                &mut self.pending_out,
                                                payload.to_vec(),
                                            )
                                        {
                                            return false;
                                        }
                                    } else {
                                        self.express_rx_ooo
                                            .entry(seq)
                                            .or_insert_with(|| payload.to_vec());
                                    }
                                    while let Some(ordered) =
                                        self.express_rx_ooo.remove(&(self.express_rx_acked + 1))
                                    {
                                        self.express_rx_acked += 1;
                                        if !ordered.is_empty()
                                            && !enqueue_out(tx_out, &mut self.pending_out, ordered)
                                        {
                                            return false;
                                        }
                                    }
                                }
                            }
                            PKT_DATA => {
                                let payload = &recv_buf[DATA_HEADER_LEN..n];
                                let gap_detected = seq > self.rx.rx_acked + 1;
                                let Some(delivered) = self.rx.ingest_chunk(
                                    seq,
                                    payload,
                                    tx_out,
                                    &mut self.pending_out,
                                ) else {
                                    return false;
                                };
                                self.rx_unacked_count += 1;
                                if delivered > 0 || gap_detected || self.rx_unacked_count >= 2 {
                                    batch_needs_ack = true;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }

            if batch_count < MAX_RECV_BATCH {
                if let Ok(next) = self.socket.try_recv_from(recv_buf) {
                    cur_pkt = Some(next);
                }
            }
        }

        if peer_closed {
            return false;
        }
        if batch_needs_ack {
            let ack_pkt =
                encode_control_packet(PKT_ACK, 0, self.rx.rx_acked, self.rx.build_sack_bits());
            let _ = self.socket.send_to(&ack_pkt, self.peer_addr).await;
            self.last_ack_sent = Instant::now();
            self.rx_unacked_count = 0;
        }
        true
    }
}

#[cfg(test)]
pub(crate) async fn run_udp_arq_pump(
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
        Arc::new(Notify::new()),
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_udp_arq_pump_with_priority(
    socket: Arc<UdpSocket>,
    peer_addr: SocketAddr,
    punch_tag: [u8; 8],
    role: SessionRole,
    mut rx_in: mpsc::Receiver<Vec<u8>>,
    mut rx_prio: mpsc::Receiver<Vec<u8>>,
    tx_out: mpsc::Sender<Vec<u8>>,
    inactivity_timeout: Duration,
    close_done: Arc<Notify>,
) {
    let mut pump = ArqPump::new(
        socket,
        peer_addr,
        punch_tag,
        role,
        inactivity_timeout,
        close_done,
    );
    let mut recv_buf = [0u8; 2048];
    let mut tick = tokio::time::interval(Duration::from_millis(5));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        pump.flush_tx().await;

        if pump.app_tx_closed
            && pump.prio_tx_closed
            && pump.tx_queue.is_empty()
            && pump.tx_inflight.is_empty()
            && pump.express_inflight.is_empty()
        {
            let close_pkt =
                encode_control_packet(PKT_CLOSE, 0, pump.rx.rx_acked, pump.rx.build_sack_bits());
            let _ = pump.socket.send_to(&close_pkt, pump.peer_addr).await;
            let _ = pump.socket.send_to(&close_pkt, pump.peer_addr).await;
            pump.close_done.notify_waiters();
            break;
        }

        let rto = pump.rtt.rto();
        let fast_rtx = pump.rtt.fast_rtx();
        let need_pace_wake = pump.rtt.wan_pacing()
            && !pump.tx_queue.is_empty()
            && pump.tx_inflight.len() < pump.cc.cwnd
            && Instant::now() < pump.cc.next_pace_at;
        let tx_queue_cap = pump.cc.queue_cap();

        tokio::select! {
            biased;
            permit = tx_out.reserve(), if !pump.pending_out.is_empty() => {
                match permit {
                    Ok(p) => {
                        if let Some(frame) = pump.pending_out.pop_front() {
                            p.send(frame);
                        }
                        if pump.pending_out.len() < MAX_PENDING_OUT / 2
                            && pump.rx.drain_complete_frames(&tx_out, &mut pump.pending_out).is_none()
                        {
                            return;
                        }
                    }
                    Err(_) => break,
                }
            }
            maybe_prio = rx_prio.recv(), if !pump.prio_tx_closed => {
                match maybe_prio {
                    Some(frame) => pump.send_priority_frame(frame).await,
                    None => pump.prio_tx_closed = true,
                }
            }
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(pump.cc.next_pace_at)), if need_pace_wake => {}
            _ = tick.tick() => {
                if !pump.on_tick(rto).await {
                    break;
                }
            }
            maybe_frame = rx_in.recv(), if !pump.app_tx_closed && pump.tx_queue.chunk_len() < tx_queue_cap => {
                match maybe_frame {
                    Some(frame) => pump.tx_queue.push_frame(frame),
                    None => pump.app_tx_closed = true,
                }
            }
            recv_res = pump.socket.recv_from(&mut recv_buf) => {
                let first = match recv_res {
                    Ok(pair) => pair,
                    Err(e) if is_transient_udp_err(&e) => continue,
                    Err(_) => break,
                };
                if !pump.handle_rx_batch(first, &mut recv_buf, &tx_out, rto, fast_rtx).await {
                    break;
                }
            }
        }
    }
    pump.close_done.notify_waiters();
}

use crate::TransportError;
use novadesk_domain::SessionRole;
use sha2::{Digest, Sha256};
use tokio::net::UdpSocket;

pub(crate) const PUNCH_MAGIC: &[u8; 4] = b"NDHP";
pub(crate) const PUNCH_PKT_LEN: usize = 14;
pub(crate) const DATA_MAGIC: &[u8; 4] = b"NDUD";
pub(crate) const DATA_HEADER_LEN: usize = 22;
pub(crate) const MAX_CHUNK_PAYLOAD: usize = 1180;
pub(crate) const MAX_UDP_FRAME_LEN: usize = 16 * 1024 * 1024;
pub(crate) const SEND_WINDOW_CHUNKS: usize = 160;
pub(crate) const REORDER_WINDOW_CHUNKS: usize = 320;
pub(crate) const MIN_CWND_CHUNKS: usize = 16;
pub(crate) const MAX_RTX_PER_TICK: usize = 16;
pub(crate) const MAX_FAST_RTX_PER_ACK: usize = 4;
pub(crate) const PACING_BURST_CHUNKS: usize = 16;
pub(crate) const PACING_MIN_SRTT_MS: f64 = 8.0;
pub(crate) const UDP_SOCKET_BUF_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const MAX_RECV_BATCH: usize = 16;
pub(crate) const CAP_EXPRESS: u8 = 0x01;
pub(crate) const RX_APP_CHANNEL_CAP: usize = 16;
pub(crate) const MAX_PENDING_OUT: usize = 32;

pub(crate) const PKT_DATA: u8 = 1;
pub(crate) const PKT_ACK: u8 = 2;
pub(crate) const PKT_PING: u8 = 3;
pub(crate) const PKT_CLOSE: u8 = 4;
pub(crate) const PKT_EXPRESS: u8 = 5;
pub(crate) const PKT_EXPRESS_ACK: u8 = 6;

pub(crate) fn validate_frame_len(data: &[u8]) -> Result<(), TransportError> {
    if data.is_empty() || data.len() > MAX_UDP_FRAME_LEN {
        return Err(TransportError::DirectFailed(format!(
            "invalid udp frame length: {}",
            data.len()
        )));
    }
    Ok(())
}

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

pub(crate) fn tune_udp_socket(socket: &UdpSocket) {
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

pub(crate) fn session_punch_tag(session_id: &str) -> [u8; 8] {
    let mut hasher = Sha256::new();
    hasher.update(b"novadesk-punch-v1:");
    hasher.update(session_id.as_bytes());
    let digest = hasher.finalize();
    let mut tag = [0u8; 8];
    tag.copy_from_slice(&digest[..8]);
    tag
}

pub(crate) fn role_byte(role: SessionRole) -> u8 {
    match role {
        SessionRole::Controller => 1,
        SessionRole::Host => 2,
    }
}

pub(crate) fn build_punch_packet(
    tag: &[u8; 8],
    role: SessionRole,
    ack: bool,
) -> [u8; PUNCH_PKT_LEN] {
    let mut pkt = [0u8; PUNCH_PKT_LEN];
    pkt[0..4].copy_from_slice(PUNCH_MAGIC);
    pkt[4..12].copy_from_slice(tag);
    pkt[12] = role_byte(role);
    pkt[13] = u8::from(ack);
    pkt
}

#[inline]
pub(crate) fn encode_control_packet(
    pkt_type: u8,
    seq: u32,
    ack: u32,
    sack_bits: u64,
) -> [u8; DATA_HEADER_LEN] {
    let mut pkt = [0u8; DATA_HEADER_LEN];
    pkt[0..4].copy_from_slice(DATA_MAGIC);
    pkt[4] = pkt_type;
    pkt[5] = CAP_EXPRESS;
    pkt[6..10].copy_from_slice(&seq.to_be_bytes());
    pkt[10..14].copy_from_slice(&ack.to_be_bytes());
    pkt[14..22].copy_from_slice(&sack_bits.to_be_bytes());
    pkt
}

pub(crate) fn encode_chunk_packet(
    pkt_type: u8,
    seq: u32,
    ack: u32,
    sack_bits: u64,
    payload: &[u8],
) -> Vec<u8> {
    let header = encode_control_packet(pkt_type, seq, ack, sack_bits);
    let mut pkt = Vec::with_capacity(DATA_HEADER_LEN + payload.len());
    pkt.extend_from_slice(&header);
    pkt.extend_from_slice(payload);
    pkt
}

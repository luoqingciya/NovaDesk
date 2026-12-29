use super::wire::{
    build_punch_packet, is_transient_udp_err, session_punch_tag, tune_udp_socket, DATA_HEADER_LEN,
    DATA_MAGIC, PUNCH_MAGIC, PUNCH_PKT_LEN,
};
use crate::TransportError;
use novadesk_domain::SessionRole;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;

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

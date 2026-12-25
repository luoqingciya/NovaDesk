use crate::TransportError;
use rand_core::{OsRng, RngCore};
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::task::JoinSet;

const STUN_HEADER_LEN: usize = 20;
const STUN_MAGIC_COOKIE: u32 = 0x2112_A442;
const STUN_MSG_BINDING_REQ: u16 = 0x0001;
const STUN_MSG_BINDING_RESP: u16 = 0x0101;
const STUN_ATTR_MAPPED_ADDR: u16 = 0x0001;
const STUN_ATTR_XOR_MAPPED_ADDR: u16 = 0x0020;

/// Builds a 20-byte RFC 5389 STUN Binding Request with the given 12-byte transaction ID.
pub fn build_binding_request(tx_id: [u8; 12]) -> [u8; STUN_HEADER_LEN] {
    let mut buf = [0u8; STUN_HEADER_LEN];
    buf[0..2].copy_from_slice(&STUN_MSG_BINDING_REQ.to_be_bytes());
    buf[2..4].copy_from_slice(&0u16.to_be_bytes());
    buf[4..8].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
    buf[8..20].copy_from_slice(&tx_id);
    buf
}

/// Parses an RFC 5389 STUN Binding Success Response, preferring `XOR-MAPPED-ADDRESS`
/// and falling back to `MAPPED-ADDRESS`.
pub fn parse_binding_response(packet: &[u8], expected_tx_id: &[u8; 12]) -> Option<SocketAddr> {
    if packet.len() < STUN_HEADER_LEN {
        return None;
    }
    let msg_type = u16::from_be_bytes([packet[0], packet[1]]);
    let msg_len = usize::from(u16::from_be_bytes([packet[2], packet[3]]));
    let cookie = u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]]);
    if msg_type != STUN_MSG_BINDING_RESP || cookie != STUN_MAGIC_COOKIE {
        return None;
    }
    if &packet[8..20] != expected_tx_id {
        return None;
    }
    if STUN_HEADER_LEN + msg_len > packet.len() {
        return None;
    }

    let attrs = &packet[STUN_HEADER_LEN..STUN_HEADER_LEN + msg_len];
    let mut offset = 0usize;
    let mut mapped_fallback: Option<SocketAddr> = None;

    while offset + 4 <= attrs.len() {
        let attr_type = u16::from_be_bytes([attrs[offset], attrs[offset + 1]]);
        let attr_len = usize::from(u16::from_be_bytes([attrs[offset + 2], attrs[offset + 3]]));
        offset += 4;
        if offset + attr_len > attrs.len() {
            break;
        }
        let val = &attrs[offset..offset + attr_len];
        match attr_type {
            STUN_ATTR_XOR_MAPPED_ADDR => {
                if let Some(addr) = parse_addr_attr(val, true, expected_tx_id) {
                    return Some(addr);
                }
            }
            STUN_ATTR_MAPPED_ADDR if mapped_fallback.is_none() => {
                mapped_fallback = parse_addr_attr(val, false, expected_tx_id);
            }
            _ => {}
        }
        let padded = (attr_len + 3) & !3;
        offset = offset.saturating_add(padded);
    }

    mapped_fallback
}

fn parse_addr_attr(val: &[u8], xor: bool, tx_id: &[u8; 12]) -> Option<SocketAddr> {
    if val.len() < 4 {
        return None;
    }
    let family = val[1];
    let raw_port = u16::from_be_bytes([val[2], val[3]]);
    let port = if xor {
        raw_port ^ ((STUN_MAGIC_COOKIE >> 16) as u16)
    } else {
        raw_port
    };
    let cookie_bytes = STUN_MAGIC_COOKIE.to_be_bytes();

    match family {
        0x01 if val.len() >= 8 => {
            let mut octets = [val[4], val[5], val[6], val[7]];
            if xor {
                for i in 0..4 {
                    octets[i] ^= cookie_bytes[i];
                }
            }
            Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(octets)), port))
        }
        0x02 if val.len() >= 20 => {
            let mut octets = [0u8; 16];
            octets.copy_from_slice(&val[4..20]);
            if xor {
                let mut mask = [0u8; 16];
                mask[0..4].copy_from_slice(&cookie_bytes);
                mask[4..16].copy_from_slice(tx_id);
                for i in 0..16 {
                    octets[i] ^= mask[i];
                }
            }
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(octets)), port))
        }
        _ => None,
    }
}

/// Discovers the socket's external/reflexive address via a STUN Binding Request
/// using the already-bound UDP socket so NAT mappings apply to this local port.
pub async fn discover_reflexive_addr(
    socket: &UdpSocket,
    stun_server: &str,
    timeout: Duration,
) -> Result<SocketAddr, TransportError> {
    let deadline = Instant::now() + timeout;
    let local_is_v6 = socket
        .local_addr()
        .map_err(|e| TransportError::DirectFailed(format!("stun local_addr failed: {e}")))?
        .is_ipv6();

    let dns_rem = deadline.saturating_duration_since(Instant::now());
    if dns_rem.is_zero() {
        return Err(TransportError::Timeout);
    }
    let resolved: Vec<SocketAddr> =
        tokio::time::timeout(dns_rem, tokio::net::lookup_host(stun_server))
            .await
            .map_err(|_| TransportError::Timeout)?
            .map_err(|e| TransportError::DirectFailed(format!("stun dns lookup failed: {e}")))?
            .filter(|addr| addr.is_ipv6() == local_is_v6)
            .collect();

    let target = *resolved
        .first()
        .ok_or_else(|| TransportError::DirectFailed(format!("no matching AF for {stun_server}")))?;

    let mut tx_id = [0u8; 12];
    OsRng.fill_bytes(&mut tx_id);
    let req = build_binding_request(tx_id);

    let retransmit_step = (timeout / 3).max(Duration::from_millis(80));
    let mut recv_buf = [0u8; 1500];

    while Instant::now() < deadline {
        socket
            .send_to(&req, target)
            .await
            .map_err(|e| TransportError::DirectFailed(format!("stun send failed: {e}")))?;

        let step_deadline = (Instant::now() + retransmit_step).min(deadline);
        loop {
            let rem = step_deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                break;
            }
            match tokio::time::timeout(rem, socket.recv_from(&mut recv_buf)).await {
                Ok(Ok((n, _from))) => {
                    if let Some(mapped) = parse_binding_response(&recv_buf[..n], &tx_id) {
                        return Ok(mapped);
                    }
                }
                Ok(Err(e)) if crate::udp_punch::is_transient_udp_err(&e) => continue,
                Ok(Err(e)) => {
                    return Err(TransportError::DirectFailed(format!(
                        "stun recv failed: {e}"
                    )));
                }
                Err(_) => break,
            }
        }
    }

    Err(TransportError::Timeout)
}

/// Probes all STUN servers concurrently on the same bound socket and returns
/// the first valid reflexive address before `timeout` expires.
/// Sends probes immediately as each DNS lookup resolves without blocking on slow/dead entries.
pub async fn discover_reflexive_from_any(
    socket: &UdpSocket,
    stun_servers: &[String],
    timeout: Duration,
) -> Option<SocketAddr> {
    if stun_servers.is_empty() || timeout.is_zero() {
        return None;
    }
    let local_is_v6 = socket.local_addr().ok()?.is_ipv6();
    let deadline = Instant::now() + timeout;

    let mut resolve_set = JoinSet::new();
    for server in stun_servers {
        let srv = server.clone();
        resolve_set.spawn(async move {
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return None;
            }
            tokio::time::timeout(rem, tokio::net::lookup_host(srv))
                .await
                .ok()?
                .ok()
                .map(|iter| {
                    iter.filter(|addr| addr.is_ipv6() == local_is_v6)
                        .collect::<Vec<_>>()
                })
        });
    }

    let mut seen = HashSet::new();
    let mut targets: Vec<(SocketAddr, [u8; 12], [u8; STUN_HEADER_LEN])> = Vec::new();
    let mut retransmit = tokio::time::interval(Duration::from_millis(120));
    retransmit.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut recv_buf = [0u8; 1500];

    loop {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            break;
        }
        if resolve_set.is_empty() && targets.is_empty() {
            break;
        }
        tokio::select! {
            resolved = resolve_set.join_next(), if !resolve_set.is_empty() => {
                if let Some(Ok(Some(addrs))) = resolved {
                    for addr in addrs {
                        if seen.insert(addr) {
                            let mut tx_id = [0u8; 12];
                            OsRng.fill_bytes(&mut tx_id);
                            let req = build_binding_request(tx_id);
                            let _ = socket.send_to(&req, addr).await;
                            targets.push((addr, tx_id, req));
                        }
                    }
                }
            }
            _ = retransmit.tick(), if !targets.is_empty() => {
                for (addr, _, req) in &targets {
                    let _ = socket.send_to(req, *addr).await;
                }
            }
            recv_res = tokio::time::timeout(rem, socket.recv_from(&mut recv_buf)), if !targets.is_empty() => {
                match recv_res {
                    Ok(Ok((n, from))) => {
                        for (addr, tx_id, _) in &targets {
                            if *addr == from {
                                if let Some(mapped) = parse_binding_response(&recv_buf[..n], tx_id) {
                                    if !mapped.ip().is_unspecified() && mapped.port() > 0 {
                                        return Some(mapped);
                                    }
                                }
                            }
                        }
                    }
                    Ok(Err(e)) if crate::udp_punch::is_transient_udp_err(&e) => continue,
                    Ok(Err(_)) => return None,
                    Err(_) => break,
                }
            }
            _ = tokio::time::sleep(rem), if targets.is_empty() => {
                break;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_xor_response(tx_id: [u8; 12], addr: SocketAddr) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&STUN_MSG_BINDING_RESP.to_be_bytes());
        let attr_len: u16 = match addr {
            SocketAddr::V4(_) => 12,
            SocketAddr::V6(_) => 24,
        };
        out.extend_from_slice(&attr_len.to_be_bytes());
        out.extend_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
        out.extend_from_slice(&tx_id);

        out.extend_from_slice(&STUN_ATTR_XOR_MAPPED_ADDR.to_be_bytes());
        let body_len = attr_len - 4;
        out.extend_from_slice(&body_len.to_be_bytes());
        out.push(0);
        let xport = addr.port() ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
        let cookie = STUN_MAGIC_COOKIE.to_be_bytes();
        match addr {
            SocketAddr::V4(v4) => {
                out.push(0x01);
                out.extend_from_slice(&xport.to_be_bytes());
                let ip = v4.ip().octets();
                for i in 0..4 {
                    out.push(ip[i] ^ cookie[i]);
                }
            }
            SocketAddr::V6(v6) => {
                out.push(0x02);
                out.extend_from_slice(&xport.to_be_bytes());
                let mut mask = [0u8; 16];
                mask[0..4].copy_from_slice(&cookie);
                mask[4..16].copy_from_slice(&tx_id);
                let ip = v6.ip().octets();
                for i in 0..16 {
                    out.push(ip[i] ^ mask[i]);
                }
            }
        }
        out
    }

    #[test]
    fn parses_ipv4_and_ipv6_xor_mapped_addresses() {
        let tx = [9u8; 12];
        let v4: SocketAddr = "203.0.113.55:41234".parse().unwrap();
        let pkt4 = encode_xor_response(tx, v4);
        assert_eq!(parse_binding_response(&pkt4, &tx), Some(v4));

        let v6: SocketAddr = "[2001:db8:cafe::77]:51820".parse().unwrap();
        let pkt6 = encode_xor_response(tx, v6);
        assert_eq!(parse_binding_response(&pkt6, &tx), Some(v6));

        let wrong_tx = [1u8; 12];
        assert_eq!(parse_binding_response(&pkt6, &wrong_tx), None);
    }

    #[tokio::test]
    async fn live_udp_stun_round_trip() {
        let srv = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let srv_addr = srv.local_addr().unwrap();

        let srv_task = tokio::spawn(async move {
            let mut buf = [0u8; 256];
            let (n, peer) = srv.recv_from(&mut buf).await.unwrap();
            assert_eq!(n, STUN_HEADER_LEN);
            let tx: [u8; 12] = buf[8..20].try_into().unwrap();
            let resp = encode_xor_response(tx, peer);
            srv.send_to(&resp, peer).await.unwrap();
        });

        let cli = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let cli_addr = cli.local_addr().unwrap();
        let observed = discover_reflexive_addr(&cli, &srv_addr.to_string(), Duration::from_secs(1))
            .await
            .unwrap();
        assert_eq!(observed, cli_addr);
        srv_task.await.unwrap();
    }

    #[tokio::test]
    async fn parallel_stun_bypasses_blackhole_primary_server() {
        let blackhole = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let blackhole_addr = blackhole.local_addr().unwrap();

        let good_srv = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let good_addr = good_srv.local_addr().unwrap();
        let srv_task = tokio::spawn(async move {
            let mut buf = [0u8; 256];
            let (n, peer) = good_srv.recv_from(&mut buf).await.unwrap();
            assert_eq!(n, STUN_HEADER_LEN);
            let tx: [u8; 12] = buf[8..20].try_into().unwrap();
            let resp = encode_xor_response(tx, peer);
            good_srv.send_to(&resp, peer).await.unwrap();
        });

        let cli = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let cli_addr = cli.local_addr().unwrap();
        let started = Instant::now();
        let observed = discover_reflexive_from_any(
            &cli,
            &[blackhole_addr.to_string(), good_addr.to_string()],
            Duration::from_millis(500),
        )
        .await;
        assert_eq!(observed, Some(cli_addr));
        assert!(started.elapsed() < Duration::from_millis(200));
        srv_task.await.unwrap();
    }
}

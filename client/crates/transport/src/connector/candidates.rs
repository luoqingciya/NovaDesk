use crate::direct::{
    bind_v6_only_udp_socket, discover_local_ipv6_ips, discover_local_lan_ips, is_global_unicast_v6,
};
use crate::stun::discover_reflexive_from_any;
use crate::udp_punch::punch_udp_socket;
use crate::TransportError;
use novadesk_domain::SessionRole;
use novadesk_protocol::pb;
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::task::JoinSet;

pub(crate) struct UdpPunchBundle {
    pub(crate) v4_socket: Option<Arc<UdpSocket>>,
    pub(crate) v6_socket: Option<Arc<UdpSocket>>,
    pub(crate) candidates: Vec<pb::DirectCandidate>,
}

fn push_candidate(
    candidates: &mut Vec<pb::DirectCandidate>,
    seen: &mut HashSet<(String, u32)>,
    ip: IpAddr,
    port: u32,
    kind: pb::CandidateKind,
    priority: u32,
) {
    let ip_str = ip.to_string();
    if seen.insert((ip_str.clone(), port)) {
        candidates.push(pb::DirectCandidate {
            ip: ip_str,
            port,
            transport: "udp".to_string(),
            kind: kind as i32,
            priority,
        });
    }
}

pub(crate) async fn gather_udp_punch_bundle(
    hint_bind_ip: IpAddr,
    stun_servers: &[String],
    stun_timeout: Duration,
) -> UdpPunchBundle {
    let bind_v4: Option<SocketAddr> = match hint_bind_ip {
        IpAddr::V4(ip) => Some(SocketAddr::new(IpAddr::V4(ip), 0)),
        IpAddr::V6(_) => None,
    };
    let bind_v6: Option<SocketAddr> = match hint_bind_ip {
        IpAddr::V4(ip) if ip.is_unspecified() => {
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0))
        }
        IpAddr::V6(ip) => Some(SocketAddr::new(IpAddr::V6(ip), 0)),
        IpAddr::V4(_) => None,
    };

    let v4_socket = match bind_v4 {
        Some(addr) => UdpSocket::bind(addr).await.ok().map(Arc::new),
        None => None,
    };
    let v6_socket = match bind_v6 {
        Some(addr) => bind_v6_only_udp_socket(addr).map(Arc::new),
        None => None,
    };

    let (stun_v4, stun_v6) = tokio::join!(
        async {
            match &v4_socket {
                Some(sock) => discover_reflexive_from_any(sock, stun_servers, stun_timeout).await,
                None => None,
            }
        },
        async {
            match &v6_socket {
                Some(sock) => discover_reflexive_from_any(sock, stun_servers, stun_timeout).await,
                None => None,
            }
        }
    );

    let mut candidates = Vec::new();
    let mut seen = HashSet::new();

    if let Some(sock) = &v6_socket {
        if let Ok(local_addr) = sock.local_addr() {
            let port = u32::from(local_addr.port());
            if local_addr.ip().is_unspecified() {
                for ip in discover_local_ipv6_ips(stun_v6) {
                    let prio = match ip {
                        IpAddr::V6(v6) if is_global_unicast_v6(v6) => 135,
                        _ => 110,
                    };
                    push_candidate(
                        &mut candidates,
                        &mut seen,
                        ip,
                        port,
                        pb::CandidateKind::Host,
                        prio,
                    );
                }
            } else {
                push_candidate(
                    &mut candidates,
                    &mut seen,
                    local_addr.ip(),
                    port,
                    pb::CandidateKind::Host,
                    135,
                );
            }
            if let Some(ref_addr) = stun_v6 {
                push_candidate(
                    &mut candidates,
                    &mut seen,
                    ref_addr.ip(),
                    u32::from(ref_addr.port()),
                    pb::CandidateKind::Reflexive,
                    130,
                );
            }
        }
    }

    if let Some(sock) = &v4_socket {
        if let Ok(local_addr) = sock.local_addr() {
            let port = u32::from(local_addr.port());
            let host_ips: Vec<IpAddr> = if local_addr.ip().is_unspecified() {
                let v4s = discover_local_lan_ips(stun_v4);
                if v4s.is_empty() {
                    vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]
                } else {
                    v4s
                }
            } else {
                vec![local_addr.ip()]
            };
            for host_ip in host_ips {
                push_candidate(
                    &mut candidates,
                    &mut seen,
                    host_ip,
                    port,
                    pb::CandidateKind::Host,
                    115,
                );
            }
            if let Some(ref_addr) = stun_v4 {
                push_candidate(
                    &mut candidates,
                    &mut seen,
                    ref_addr.ip(),
                    u32::from(ref_addr.port()),
                    pb::CandidateKind::Reflexive,
                    105,
                );
            }
        }
    }

    UdpPunchBundle {
        v4_socket,
        v6_socket,
        candidates,
    }
}

pub(crate) fn parse_udp_candidate_addrs(candidates: &[pb::DirectCandidate]) -> Vec<SocketAddr> {
    candidates
        .iter()
        .filter(|c| c.transport == "udp")
        .filter_map(|c| {
            let ip: IpAddr = c.ip.parse().ok()?;
            let port = u16::try_from(c.port).ok().filter(|&p| p > 0)?;
            Some(SocketAddr::new(ip, port))
        })
        .collect()
}

pub(crate) async fn race_udp_punch_sockets(
    v4_socket: Option<Arc<UdpSocket>>,
    v6_socket: Option<Arc<UdpSocket>>,
    session_id: String,
    role: SessionRole,
    peer_addrs: Vec<SocketAddr>,
    timeout: Duration,
) -> Result<(Arc<UdpSocket>, SocketAddr), TransportError> {
    let mut set = JoinSet::new();

    if let Some(sock) = v6_socket {
        let targets: Vec<SocketAddr> = peer_addrs.iter().copied().filter(|a| a.is_ipv6()).collect();
        if !targets.is_empty() {
            let sid = session_id.clone();
            set.spawn(async move {
                let peer =
                    punch_udp_socket(Arc::clone(&sock), &sid, role, &targets, timeout).await?;
                Ok::<(Arc<UdpSocket>, SocketAddr), TransportError>((sock, peer))
            });
        }
    }

    if let Some(sock) = v4_socket {
        let targets: Vec<SocketAddr> = peer_addrs.iter().copied().filter(|a| a.is_ipv4()).collect();
        if !targets.is_empty() {
            let sid = session_id.clone();
            set.spawn(async move {
                let peer =
                    punch_udp_socket(Arc::clone(&sock), &sid, role, &targets, timeout).await?;
                Ok::<(Arc<UdpSocket>, SocketAddr), TransportError>((sock, peer))
            });
        }
    }

    if set.is_empty() {
        return Err(TransportError::DirectFailed(
            "no_matching_udp_candidates".to_string(),
        ));
    }

    let mut last_err = TransportError::DirectFailed("udp_hole_punch_timeout".to_string());
    while let Some(res) = set.join_next().await {
        match res {
            Ok(Ok(win)) => {
                set.abort_all();
                return Ok(win);
            }
            Ok(Err(e)) => last_err = e,
            Err(e) => last_err = TransportError::DirectFailed(e.to_string()),
        }
    }
    Err(last_err)
}

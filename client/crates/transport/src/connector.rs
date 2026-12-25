use crate::direct::{
    bind_v6_only_udp_socket, connect_direct_candidates, discover_local_ipv6_ips,
    discover_local_lan_ips, is_global_unicast_v6, DirectListener,
};
use crate::e2e_channel::{EncryptedSessionChannel, PeerEndpoint, PeerIdentityStore};
use crate::identity::DeviceKeypair;
use crate::relay_client::RelayClient;
use crate::signaling::SignalingClient;
use crate::stun::discover_reflexive_from_any;
use crate::udp_punch::{punch_udp_socket, UdpFrameChannel};
use crate::TransportError;
use novadesk_domain::{ConnectionStatus, EndReason, SessionRole};
use novadesk_protocol::pb;
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::{TcpStream, UdpSocket};
use tokio::task::JoinSet;

#[derive(Debug, Clone)]
pub struct ConnectPolicy {
    pub direct_enabled: bool,
    pub tcp_direct_enabled: bool,
    pub hole_punch_enabled: bool,
    pub stun_servers: Vec<String>,
    pub direct_timeout: Duration,
    pub relay_timeout: Duration,
    pub handshake_timeout: Duration,
}

impl Default for ConnectPolicy {
    fn default() -> Self {
        Self {
            direct_enabled: true,
            tcp_direct_enabled: true,
            hole_punch_enabled: true,
            stun_servers: Vec::new(),
            direct_timeout: Duration::from_millis(2500),
            relay_timeout: Duration::from_secs(5),
            handshake_timeout: Duration::from_secs(5),
        }
    }
}

pub struct EstablishedSession {
    pub channel: EncryptedSessionChannel,
    pub status: ConnectionStatus,
}

struct UdpPunchBundle {
    v4_socket: Option<Arc<UdpSocket>>,
    v6_socket: Option<Arc<UdpSocket>>,
    candidates: Vec<pb::DirectCandidate>,
}

async fn gather_udp_punch_bundle(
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
                    if seen.insert((ip.to_string(), port)) {
                        candidates.push(pb::DirectCandidate {
                            ip: ip.to_string(),
                            port,
                            transport: "udp".to_string(),
                            kind: pb::CandidateKind::Host as i32,
                            priority: prio,
                        });
                    }
                }
            } else if seen.insert((local_addr.ip().to_string(), port)) {
                candidates.push(pb::DirectCandidate {
                    ip: local_addr.ip().to_string(),
                    port,
                    transport: "udp".to_string(),
                    kind: pb::CandidateKind::Host as i32,
                    priority: 135,
                });
            }
            if let Some(ref_addr) = stun_v6 {
                let r_port = u32::from(ref_addr.port());
                if seen.insert((ref_addr.ip().to_string(), r_port)) {
                    candidates.push(pb::DirectCandidate {
                        ip: ref_addr.ip().to_string(),
                        port: r_port,
                        transport: "udp".to_string(),
                        kind: pb::CandidateKind::Reflexive as i32,
                        priority: 130,
                    });
                }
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
                if seen.insert((host_ip.to_string(), port)) {
                    candidates.push(pb::DirectCandidate {
                        ip: host_ip.to_string(),
                        port,
                        transport: "udp".to_string(),
                        kind: pb::CandidateKind::Host as i32,
                        priority: 115,
                    });
                }
            }
            if let Some(ref_addr) = stun_v4 {
                let r_port = u32::from(ref_addr.port());
                if seen.insert((ref_addr.ip().to_string(), r_port)) {
                    candidates.push(pb::DirectCandidate {
                        ip: ref_addr.ip().to_string(),
                        port: r_port,
                        transport: "udp".to_string(),
                        kind: pb::CandidateKind::Reflexive as i32,
                        priority: 105,
                    });
                }
            }
        }
    }

    UdpPunchBundle {
        v4_socket,
        v6_socket,
        candidates,
    }
}

fn parse_udp_candidate_addrs(candidates: &[pb::DirectCandidate]) -> Vec<SocketAddr> {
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

async fn race_udp_punch_sockets(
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

enum HostIncomingTransport {
    Tcp(TcpStream, SocketAddr),
    Udp(UdpFrameChannel, SocketAddr),
}

pub struct SessionConnector;

impl SessionConnector {
    #[allow(clippy::too_many_arguments)]
    pub async fn connect_as_host(
        signaling: &mut SignalingClient,
        grant: &pb::RelayGrant,
        bind_addr: SocketAddr,
        advertised_override: Option<Vec<pb::DirectCandidate>>,
        local_keypair: &DeviceKeypair,
        peer: PeerEndpoint<'_>,
        identity_store: &mut PeerIdentityStore,
        policy: &ConnectPolicy,
    ) -> Result<EstablishedSession, TransportError> {
        let direct_reason = if policy.direct_enabled {
            let override_has_udp = advertised_override
                .as_ref()
                .is_some_and(|cands| cands.iter().any(|c| c.transport == "udp"));
            let udp_enabled =
                policy.hole_punch_enabled && (advertised_override.is_none() || override_has_udp);

            let mut listener_opt = if policy.tcp_direct_enabled {
                match DirectListener::bind(bind_addr).await {
                    Ok(ln) => Some(ln),
                    Err(err) => {
                        if !udp_enabled {
                            signaling
                                .send_candidate_offer(&grant.session_id, Vec::new(), 0)
                                .await?;
                            return connect_via_relay(
                                signaling,
                                grant,
                                "host",
                                SessionRole::Host,
                                local_keypair,
                                peer,
                                identity_store,
                                policy,
                                err.to_string(),
                            )
                            .await;
                        }
                        None
                    }
                }
            } else {
                None
            };

            let stun_timeout = Duration::from_millis(450).min(policy.direct_timeout / 3);
            let mut udp_bundle = if udp_enabled {
                Some(
                    gather_udp_punch_bundle(bind_addr.ip(), &policy.stun_servers, stun_timeout)
                        .await,
                )
            } else {
                None
            };

            let candidates = if let Some(override_cands) = advertised_override {
                override_cands
            } else {
                let mut combined = listener_opt
                    .as_ref()
                    .map(|ln| ln.candidates())
                    .unwrap_or_default();
                if let Some(bundle) = &udp_bundle {
                    combined.extend(bundle.candidates.iter().cloned());
                }
                combined.sort_by_key(|c| std::cmp::Reverse(c.priority));
                combined.truncate(16);
                combined
            };

            let timeout_ms = u32::try_from(policy.direct_timeout.as_millis()).unwrap_or(u32::MAX);
            signaling
                .send_candidate_offer(&grant.session_id, candidates, timeout_ms)
                .await?;

            let deadline = Instant::now() + policy.direct_timeout;
            let sleep = tokio::time::sleep(policy.direct_timeout);
            tokio::pin!(sleep);

            let mut ready_transports: JoinSet<Result<HostIncomingTransport, TransportError>> =
                JoinSet::new();
            let mut udp_punch_started = false;

            let won_transport = loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break Err("direct_timeout".to_string());
                }
                tokio::select! {
                    accept_res = async {
                        match &listener_opt {
                            Some(ln) => ln.accept().await,
                            None => std::future::pending().await,
                        }
                    } => {
                        match accept_res {
                            Ok((tcp, peer_addr)) => {
                                ready_transports.spawn(async move {
                                    // Wait until Controller actually transmits NDK1 on TCP so we never
                                    // split-brain if Controller picked UDP over TCP.
                                    let mut peek_buf = [0u8; 1];
                                    match tokio::time::timeout(remaining, tcp.peek(&mut peek_buf)).await {
                                        Ok(Ok(n)) if n > 0 => Ok(HostIncomingTransport::Tcp(tcp, peer_addr)),
                                        Ok(Ok(_)) => Err(TransportError::Closed),
                                        Ok(Err(e)) => Err(TransportError::DirectFailed(e.to_string())),
                                        Err(_) => Err(TransportError::Timeout),
                                    }
                                });
                            }
                            Err(err) => {
                                listener_opt = None;
                                if !udp_enabled && ready_transports.is_empty() {
                                    break Err(err.to_string());
                                }
                            }
                        }
                    }
                    ready_res = ready_transports.join_next(), if !ready_transports.is_empty() => {
                        match ready_res {
                            Some(Ok(Ok(transport))) => {
                                ready_transports.abort_all();
                                break Ok(transport);
                            }
                            _ => continue,
                        }
                    }
                    sig_res = signaling.recv_envelope(remaining) => {
                        match sig_res {
                            Ok(env) => match env.payload {
                                Some(pb::envelope::Payload::CandidateOffer(offer))
                                    if offer.session_id == grant.session_id =>
                                {
                                    if offer.candidates.is_empty() {
                                        break Err("peer_requested_relay".to_string());
                                    }
                                    if !udp_punch_started {
                                        let peer_udp_addrs = parse_udp_candidate_addrs(&offer.candidates);
                                        if !peer_udp_addrs.is_empty() {
                                            if let Some(bundle) = udp_bundle.take() {
                                                udp_punch_started = true;
                                                let sid = grant.session_id.clone();
                                                ready_transports.spawn(async move {
                                                    let (sock, peer_addr) = race_udp_punch_sockets(
                                                        bundle.v4_socket,
                                                        bundle.v6_socket,
                                                        sid.clone(),
                                                        SessionRole::Host,
                                                        peer_udp_addrs,
                                                        remaining,
                                                    ).await?;
                                                    let mut ch = UdpFrameChannel::new(
                                                        sock,
                                                        peer_addr,
                                                        &sid,
                                                        SessionRole::Host,
                                                    );
                                                    tokio::time::timeout(remaining, ch.peek_ready())
                                                        .await
                                                        .map_err(|_| TransportError::Timeout)??;
                                                    Ok(HostIncomingTransport::Udp(ch, peer_addr))
                                                });
                                            }
                                        }
                                    }
                                }
                                Some(pb::envelope::Payload::SessionEnd(_)) => {
                                    ready_transports.abort_all();
                                    return Err(TransportError::Closed);
                                }
                                _ => continue,
                            },
                            Err(TransportError::Timeout) => {
                                break Err("direct_timeout".to_string());
                            }
                            Err(TransportError::Closed) => {
                                ready_transports.abort_all();
                                return Err(TransportError::Closed);
                            }
                            Err(err @ TransportError::WebSocket(_)) => {
                                ready_transports.abort_all();
                                return Err(err);
                            }
                            Err(_) => continue,
                        }
                    }
                    _ = &mut sleep => {
                        break Err("direct_timeout".to_string());
                    }
                }
            };

            ready_transports.abort_all();
            match won_transport {
                Ok(HostIncomingTransport::Tcp(tcp, peer_addr)) => {
                    let remaining = deadline
                        .saturating_duration_since(Instant::now())
                        .max(Duration::from_millis(500).min(policy.handshake_timeout))
                        .min(policy.handshake_timeout);
                    let started = Instant::now();
                    let endpoint_label = peer_addr.to_string();
                    match EncryptedSessionChannel::establish_over_tcp(
                        tcp,
                        endpoint_label.clone(),
                        &grant.session_id,
                        SessionRole::Host,
                        local_keypair,
                        peer,
                        identity_store,
                        remaining,
                    )
                    .await
                    {
                        Ok(channel) => {
                            let rtt_ms =
                                started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
                            let sas = channel.short_auth_code().to_string();
                            return Ok(EstablishedSession {
                                status: ConnectionStatus::direct(
                                    endpoint_label,
                                    Some(rtt_ms),
                                    Some(sas),
                                ),
                                channel,
                            });
                        }
                        Err(err @ TransportError::PeerIdentityMismatch { .. }) => {
                            let _ = signaling
                                .send_session_end(
                                    &grant.session_id,
                                    EndReason::ProtocolError,
                                    "peer_identity_mismatch",
                                )
                                .await;
                            return Err(err);
                        }
                        Err(err) => err.to_string(),
                    }
                }
                Ok(HostIncomingTransport::Udp(udp, peer_addr)) => {
                    let remaining = deadline
                        .saturating_duration_since(Instant::now())
                        .max(Duration::from_millis(500).min(policy.handshake_timeout))
                        .min(policy.handshake_timeout);
                    let started = Instant::now();
                    let endpoint_label = format!("p2p-udp://{peer_addr}");
                    match EncryptedSessionChannel::establish_over_udp(
                        udp,
                        endpoint_label.clone(),
                        &grant.session_id,
                        SessionRole::Host,
                        local_keypair,
                        peer,
                        identity_store,
                        remaining,
                    )
                    .await
                    {
                        Ok(channel) => {
                            let rtt_ms =
                                started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
                            let sas = channel.short_auth_code().to_string();
                            return Ok(EstablishedSession {
                                status: ConnectionStatus::direct(
                                    endpoint_label,
                                    Some(rtt_ms),
                                    Some(sas),
                                ),
                                channel,
                            });
                        }
                        Err(err @ TransportError::PeerIdentityMismatch { .. }) => {
                            let _ = signaling
                                .send_session_end(
                                    &grant.session_id,
                                    EndReason::ProtocolError,
                                    "peer_identity_mismatch",
                                )
                                .await;
                            return Err(err);
                        }
                        Err(err) => err.to_string(),
                    }
                }
                Err(reason) => reason,
            }
        } else {
            signaling
                .send_candidate_offer(&grant.session_id, Vec::new(), 0)
                .await?;
            "direct_disabled".to_string()
        };

        connect_via_relay(
            signaling,
            grant,
            "host",
            SessionRole::Host,
            local_keypair,
            peer,
            identity_store,
            policy,
            direct_reason,
        )
        .await
    }

    pub async fn connect_as_controller(
        signaling: &mut SignalingClient,
        grant: &pb::RelayGrant,
        local_keypair: &DeviceKeypair,
        peer: PeerEndpoint<'_>,
        identity_store: &mut PeerIdentityStore,
        policy: &ConnectPolicy,
    ) -> Result<EstablishedSession, TransportError> {
        let offer_wait = policy.direct_timeout.max(Duration::from_secs(2));
        let stun_timeout = Duration::from_millis(450).min(policy.direct_timeout / 3);
        let gather_udp = policy.direct_enabled && policy.hole_punch_enabled;

        let (udp_bundle_opt, offer_res) = tokio::join!(
            async {
                if gather_udp {
                    Some(
                        gather_udp_punch_bundle(
                            IpAddr::V4(Ipv4Addr::UNSPECIFIED),
                            &policy.stun_servers,
                            stun_timeout,
                        )
                        .await,
                    )
                } else {
                    None
                }
            },
            async {
                let deadline = Instant::now() + offer_wait;
                loop {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break Ok(None);
                    }
                    match signaling.recv_envelope(remaining).await {
                        Ok(env) => match env.payload {
                            Some(pb::envelope::Payload::CandidateOffer(offer))
                                if offer.session_id == grant.session_id =>
                            {
                                break Ok(Some(offer));
                            }
                            Some(pb::envelope::Payload::SessionEnd(_)) => {
                                break Err(TransportError::Closed);
                            }
                            _ => continue,
                        },
                        Err(TransportError::Timeout) => break Ok(None),
                        Err(TransportError::Closed) => break Err(TransportError::Closed),
                        Err(err @ TransportError::WebSocket(_)) => break Err(err),
                        Err(_) => continue,
                    }
                }
            }
        );

        let offer = offer_res?;

        let direct_reason = match offer {
            Some(offer) if policy.direct_enabled && !offer.candidates.is_empty() => {
                let effective_timeout = if offer.direct_timeout_ms > 0 {
                    policy
                        .direct_timeout
                        .min(Duration::from_millis(u64::from(offer.direct_timeout_ms)))
                } else {
                    policy.direct_timeout
                };
                let direct_deadline = Instant::now() + effective_timeout;

                let tcp_candidates: Vec<pb::DirectCandidate> = if policy.tcp_direct_enabled {
                    offer
                        .candidates
                        .iter()
                        .filter(|c| c.transport == "tcp")
                        .cloned()
                        .collect()
                } else {
                    Vec::new()
                };
                let udp_addrs = parse_udp_candidate_addrs(&offer.candidates);

                if !udp_addrs.is_empty() && policy.hole_punch_enabled {
                    if let Some(bundle) = &udp_bundle_opt {
                        if !bundle.candidates.is_empty() {
                            let timeout_ms =
                                u32::try_from(effective_timeout.as_millis()).unwrap_or(u32::MAX);
                            let _ = signaling
                                .send_candidate_offer(
                                    &grant.session_id,
                                    bundle.candidates.clone(),
                                    timeout_ms,
                                )
                                .await;
                        }
                    }
                }

                let mut race_set: JoinSet<Result<HostIncomingTransport, TransportError>> =
                    JoinSet::new();

                if !tcp_candidates.is_empty() {
                    race_set.spawn(async move {
                        let (tcp, peer_addr) =
                            connect_direct_candidates(&tcp_candidates, effective_timeout).await?;
                        Ok(HostIncomingTransport::Tcp(tcp, peer_addr))
                    });
                }

                if !udp_addrs.is_empty() && policy.hole_punch_enabled {
                    if let Some(bundle) = udp_bundle_opt {
                        let sid = grant.session_id.clone();
                        race_set.spawn(async move {
                            let (sock, peer_addr) = race_udp_punch_sockets(
                                bundle.v4_socket,
                                bundle.v6_socket,
                                sid.clone(),
                                SessionRole::Controller,
                                udp_addrs,
                                effective_timeout,
                            )
                            .await?;
                            let ch = UdpFrameChannel::new(
                                sock,
                                peer_addr,
                                &sid,
                                SessionRole::Controller,
                            );
                            Ok(HostIncomingTransport::Udp(ch, peer_addr))
                        });
                    }
                }

                let mut winner: Result<HostIncomingTransport, String> =
                    Err("no_direct_candidates".to_string());
                while let Some(res) = race_set.join_next().await {
                    match res {
                        Ok(Ok(conn)) => {
                            race_set.abort_all();
                            winner = Ok(conn);
                            break;
                        }
                        Ok(Err(e)) => {
                            winner = Err(e.to_string());
                        }
                        Err(e) => {
                            winner = Err(e.to_string());
                        }
                    }
                }

                let started = Instant::now();
                match winner {
                    Ok(HostIncomingTransport::Tcp(tcp, peer_addr)) => {
                        let remaining = direct_deadline
                            .saturating_duration_since(Instant::now())
                            .max(Duration::from_millis(400).min(effective_timeout))
                            .min(policy.handshake_timeout);
                        let endpoint_label = peer_addr.to_string();
                        match EncryptedSessionChannel::establish_over_tcp(
                            tcp,
                            endpoint_label.clone(),
                            &grant.session_id,
                            SessionRole::Controller,
                            local_keypair,
                            peer,
                            identity_store,
                            remaining,
                        )
                        .await
                        {
                            Ok(channel) => {
                                let rtt_ms =
                                    started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
                                let sas = channel.short_auth_code().to_string();
                                return Ok(EstablishedSession {
                                    status: ConnectionStatus::direct(
                                        endpoint_label,
                                        Some(rtt_ms),
                                        Some(sas),
                                    ),
                                    channel,
                                });
                            }
                            Err(err @ TransportError::PeerIdentityMismatch { .. }) => {
                                let _ = signaling
                                    .send_session_end(
                                        &grant.session_id,
                                        EndReason::ProtocolError,
                                        "peer_identity_mismatch",
                                    )
                                    .await;
                                return Err(err);
                            }
                            Err(err) => {
                                let _ = signaling
                                    .send_candidate_offer(&grant.session_id, Vec::new(), 0)
                                    .await;
                                err.to_string()
                            }
                        }
                    }
                    Ok(HostIncomingTransport::Udp(udp, peer_addr)) => {
                        let remaining = direct_deadline
                            .saturating_duration_since(Instant::now())
                            .max(Duration::from_millis(400).min(effective_timeout))
                            .min(policy.handshake_timeout);
                        let endpoint_label = format!("p2p-udp://{peer_addr}");
                        match EncryptedSessionChannel::establish_over_udp(
                            udp,
                            endpoint_label.clone(),
                            &grant.session_id,
                            SessionRole::Controller,
                            local_keypair,
                            peer,
                            identity_store,
                            remaining,
                        )
                        .await
                        {
                            Ok(channel) => {
                                let rtt_ms =
                                    started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
                                let sas = channel.short_auth_code().to_string();
                                return Ok(EstablishedSession {
                                    status: ConnectionStatus::direct(
                                        endpoint_label,
                                        Some(rtt_ms),
                                        Some(sas),
                                    ),
                                    channel,
                                });
                            }
                            Err(err @ TransportError::PeerIdentityMismatch { .. }) => {
                                let _ = signaling
                                    .send_session_end(
                                        &grant.session_id,
                                        EndReason::ProtocolError,
                                        "peer_identity_mismatch",
                                    )
                                    .await;
                                return Err(err);
                            }
                            Err(err) => {
                                let _ = signaling
                                    .send_candidate_offer(&grant.session_id, Vec::new(), 0)
                                    .await;
                                err.to_string()
                            }
                        }
                    }
                    Err(err_reason) => {
                        let _ = signaling
                            .send_candidate_offer(&grant.session_id, Vec::new(), 0)
                            .await;
                        err_reason
                    }
                }
            }
            Some(_) => {
                let reason = if !policy.direct_enabled {
                    "direct_disabled"
                } else {
                    "no_direct_candidates"
                };
                let _ = signaling
                    .send_candidate_offer(&grant.session_id, Vec::new(), 0)
                    .await;
                reason.to_string()
            }
            None => "candidate_offer_timeout".to_string(),
        };

        connect_via_relay(
            signaling,
            grant,
            "controller",
            SessionRole::Controller,
            local_keypair,
            peer,
            identity_store,
            policy,
            direct_reason,
        )
        .await
    }
}

#[allow(clippy::too_many_arguments)]
async fn connect_via_relay(
    signaling: &mut SignalingClient,
    grant: &pb::RelayGrant,
    role_str: &str,
    role: SessionRole,
    local_keypair: &DeviceKeypair,
    peer: PeerEndpoint<'_>,
    identity_store: &mut PeerIdentityStore,
    policy: &ConnectPolicy,
    direct_reason: String,
) -> Result<EstablishedSession, TransportError> {
    let local_id = signaling
        .device_id()
        .ok_or(TransportError::NotRegistered)?
        .as_str()
        .to_string();
    let started = Instant::now();
    let ws = match RelayClient::connect_and_pair(
        &grant.relay_url,
        &grant.session_id,
        &local_id,
        role_str,
        &grant.voucher,
        policy.relay_timeout,
    )
    .await
    {
        Ok(ws) => ws,
        Err(err) => {
            let _ = signaling
                .send_session_end(
                    &grant.session_id,
                    EndReason::Timeout,
                    "direct_and_relay_failed",
                )
                .await;
            return Err(TransportError::ConnectionFailed {
                direct_reason,
                relay_reason: err.to_string(),
            });
        }
    };

    match EncryptedSessionChannel::establish_over_ws(
        ws,
        grant.relay_url.clone(),
        &grant.session_id,
        role,
        local_keypair,
        peer,
        identity_store,
        policy.handshake_timeout,
    )
    .await
    {
        Ok(channel) => {
            let rtt_ms = started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
            let sas = channel.short_auth_code().to_string();
            Ok(EstablishedSession {
                status: ConnectionStatus::relay(
                    grant.relay_url.clone(),
                    Some(direct_reason),
                    Some(rtt_ms),
                    Some(sas),
                ),
                channel,
            })
        }
        Err(err @ TransportError::PeerIdentityMismatch { .. }) => {
            let _ = signaling
                .send_session_end(
                    &grant.session_id,
                    EndReason::ProtocolError,
                    "peer_identity_mismatch",
                )
                .await;
            Err(err)
        }
        Err(err) => {
            let _ = signaling
                .send_session_end(
                    &grant.session_id,
                    EndReason::Timeout,
                    "direct_and_relay_failed",
                )
                .await;
            Err(TransportError::ConnectionFailed {
                direct_reason,
                relay_reason: err.to_string(),
            })
        }
    }
}

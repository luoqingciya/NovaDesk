use super::candidates::{
    gather_udp_punch_bundle, parse_udp_candidate_addrs, race_udp_punch_sockets,
};
use super::{
    connect_via_relay, finish_direct_handshake, ConnectPolicy, DirectHandshakeOutcome,
    DirectTransport, EstablishedSession, SessionConnector,
};
use crate::direct::DirectListener;
use crate::e2e_channel::{PeerEndpoint, PeerIdentityStore};
use crate::identity::DeviceKeypair;
use crate::signaling::SignalingClient;
use crate::udp_punch::UdpFrameChannel;
use crate::TransportError;
use novadesk_domain::SessionRole;
use novadesk_protocol::pb;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::task::JoinSet;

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

            let mut ready_transports: JoinSet<Result<DirectTransport, TransportError>> =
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
                                        Ok(Ok(n)) if n > 0 => Ok(DirectTransport::Tcp(tcp, peer_addr)),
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
                                                    Ok(DirectTransport::Udp(ch, peer_addr))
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
                Ok(transport) => {
                    let remaining = deadline
                        .saturating_duration_since(Instant::now())
                        .max(Duration::from_millis(500).min(policy.handshake_timeout))
                        .min(policy.handshake_timeout);
                    match finish_direct_handshake(
                        transport,
                        signaling,
                        &grant.session_id,
                        SessionRole::Host,
                        local_keypair,
                        peer,
                        identity_store,
                        remaining,
                        false,
                    )
                    .await?
                    {
                        DirectHandshakeOutcome::Established(session) => return Ok(*session),
                        DirectHandshakeOutcome::Fallback(reason) => reason,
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
}

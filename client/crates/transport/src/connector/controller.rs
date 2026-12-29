use super::candidates::{
    gather_udp_punch_bundle, parse_udp_candidate_addrs, race_udp_punch_sockets,
};
use super::{
    connect_via_relay, finish_direct_handshake, ConnectPolicy, DirectHandshakeOutcome,
    DirectTransport, EstablishedSession, SessionConnector,
};
use crate::direct::connect_direct_candidates;
use crate::e2e_channel::{PeerEndpoint, PeerIdentityStore};
use crate::identity::DeviceKeypair;
use crate::signaling::SignalingClient;
use crate::udp_punch::UdpFrameChannel;
use crate::TransportError;
use novadesk_domain::SessionRole;
use novadesk_protocol::pb;
use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;

impl SessionConnector {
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

                let mut race_set: JoinSet<Result<DirectTransport, TransportError>> = JoinSet::new();

                if !tcp_candidates.is_empty() {
                    race_set.spawn(async move {
                        let (tcp, peer_addr) =
                            connect_direct_candidates(&tcp_candidates, effective_timeout).await?;
                        Ok(DirectTransport::Tcp(tcp, peer_addr))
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
                            Ok(DirectTransport::Udp(ch, peer_addr))
                        });
                    }
                }

                let mut winner: Result<DirectTransport, String> =
                    Err("no_direct_candidates".to_string());
                while let Some(res) = race_set.join_next().await {
                    match res {
                        Ok(Ok(conn)) => {
                            race_set.abort_all();
                            winner = Ok(conn);
                            break;
                        }
                        Ok(Err(e)) => winner = Err(e.to_string()),
                        Err(e) => winner = Err(e.to_string()),
                    }
                }

                match winner {
                    Ok(transport) => {
                        let remaining = direct_deadline
                            .saturating_duration_since(Instant::now())
                            .max(Duration::from_millis(400).min(effective_timeout))
                            .min(policy.handshake_timeout);
                        match finish_direct_handshake(
                            transport,
                            signaling,
                            &grant.session_id,
                            SessionRole::Controller,
                            local_keypair,
                            peer,
                            identity_store,
                            remaining,
                            true,
                        )
                        .await?
                        {
                            DirectHandshakeOutcome::Established(session) => return Ok(*session),
                            DirectHandshakeOutcome::Fallback(reason) => reason,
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

use crate::direct::{connect_direct_candidates, DirectListener};
use crate::e2e_channel::{EncryptedSessionChannel, PeerEndpoint, PeerIdentityStore};
use crate::identity::DeviceKeypair;
use crate::relay_client::RelayClient;
use crate::signaling::SignalingClient;
use crate::TransportError;
use novadesk_domain::{ConnectionStatus, EndReason, SessionRole};
use novadesk_protocol::pb;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct ConnectPolicy {
    pub direct_enabled: bool,
    pub direct_timeout: Duration,
    pub relay_timeout: Duration,
    pub handshake_timeout: Duration,
}

impl Default for ConnectPolicy {
    fn default() -> Self {
        Self {
            direct_enabled: true,
            direct_timeout: Duration::from_secs(2),
            relay_timeout: Duration::from_secs(5),
            handshake_timeout: Duration::from_secs(5),
        }
    }
}

pub struct EstablishedSession {
    pub channel: EncryptedSessionChannel,
    pub status: ConnectionStatus,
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
            match DirectListener::bind(bind_addr).await {
                Ok(listener) => {
                    let candidates = advertised_override.unwrap_or_else(|| listener.candidates());
                    let timeout_ms =
                        u32::try_from(policy.direct_timeout.as_millis()).unwrap_or(u32::MAX);
                    signaling
                        .send_candidate_offer(&grant.session_id, candidates, timeout_ms)
                        .await?;

                    let deadline = Instant::now() + policy.direct_timeout;
                    let sleep = tokio::time::sleep(policy.direct_timeout);
                    tokio::pin!(sleep);

                    loop {
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            break "direct_timeout".to_string();
                        }
                        tokio::select! {
                            accept_res = listener.accept() => {
                                match accept_res {
                                    Ok((tcp, peer_addr)) => {
                                        let hs_timeout = policy.handshake_timeout.min(remaining.max(Duration::from_millis(50)));
                                        let started = Instant::now();
                                        match EncryptedSessionChannel::establish_over_tcp(
                                            tcp,
                                            peer_addr.to_string(),
                                            &grant.session_id,
                                            SessionRole::Host,
                                            local_keypair,
                                            peer,
                                            identity_store,
                                            hs_timeout,
                                        ).await {
                                            Ok(channel) => {
                                                let rtt_ms = started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
                                                let sas = channel.short_auth_code().to_string();
                                                return Ok(EstablishedSession {
                                                    status: ConnectionStatus::direct(
                                                        peer_addr.to_string(),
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
                                                break err.to_string();
                                            }
                                        }
                                    }
                                    Err(err) => {
                                        break err.to_string();
                                    }
                                }
                            }
                            sig_res = signaling.recv_envelope(remaining) => {
                                match sig_res {
                                    Ok(env) => match env.payload {
                                        Some(pb::envelope::Payload::CandidateOffer(offer))
                                            if offer.session_id == grant.session_id
                                                && offer.candidates.is_empty() =>
                                        {
                                            break "peer_requested_relay".to_string();
                                        }
                                        Some(pb::envelope::Payload::SessionEnd(_)) => {
                                            return Err(TransportError::Closed);
                                        }
                                        _ => continue,
                                    },
                                    Err(TransportError::Timeout) => {
                                        break "direct_timeout".to_string();
                                    }
                                    Err(TransportError::Closed) => {
                                        return Err(TransportError::Closed);
                                    }
                                    Err(_) => continue,
                                }
                            }
                            _ = &mut sleep => {
                                break "direct_timeout".to_string();
                            }
                        }
                    }
                }
                Err(err) => {
                    signaling
                        .send_candidate_offer(&grant.session_id, Vec::new(), 0)
                        .await?;
                    err.to_string()
                }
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
        let deadline = Instant::now() + offer_wait;
        let offer = loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break None;
            }
            match signaling.recv_envelope(remaining).await {
                Ok(env) => match env.payload {
                    Some(pb::envelope::Payload::CandidateOffer(offer))
                        if offer.session_id == grant.session_id =>
                    {
                        break Some(offer);
                    }
                    Some(pb::envelope::Payload::SessionEnd(_)) => {
                        return Err(TransportError::Closed);
                    }
                    _ => continue,
                },
                Err(TransportError::Timeout) => break None,
                Err(TransportError::Closed) => return Err(TransportError::Closed),
                Err(_) => continue,
            }
        };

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
                let started = Instant::now();
                match connect_direct_candidates(&offer.candidates, effective_timeout).await {
                    Ok((tcp, peer_addr)) => {
                        let remaining = direct_deadline
                            .saturating_duration_since(Instant::now())
                            .min(policy.handshake_timeout)
                            .max(Duration::from_millis(50));
                        match EncryptedSessionChannel::establish_over_tcp(
                            tcp,
                            peer_addr.to_string(),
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
                                        peer_addr.to_string(),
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
                    Err(err) => {
                        let _ = signaling
                            .send_candidate_offer(&grant.session_id, Vec::new(), 0)
                            .await;
                        err.to_string()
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

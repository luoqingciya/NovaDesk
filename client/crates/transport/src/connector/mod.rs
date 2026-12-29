mod candidates;
mod controller;
mod host;

use crate::e2e_channel::{EncryptedSessionChannel, PeerEndpoint, PeerIdentityStore};
use crate::identity::DeviceKeypair;
use crate::relay_client::RelayClient;
use crate::signaling::SignalingClient;
use crate::udp_punch::UdpFrameChannel;
use crate::TransportError;
use novadesk_domain::{ConnectionStatus, EndReason, SessionRole};
use novadesk_protocol::pb;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;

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

pub(crate) enum DirectTransport {
    Tcp(TcpStream, SocketAddr),
    Udp(UdpFrameChannel, SocketAddr),
}

pub struct SessionConnector;

pub(crate) enum DirectHandshakeOutcome {
    Established(Box<EstablishedSession>),
    Fallback(String),
}

/// Runs the E2E handshake over a winning TCP or UDP direct transport, centralizing
/// identity-mismatch signaling and `ConnectionStatus::direct` construction.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn finish_direct_handshake(
    transport: DirectTransport,
    signaling: &mut SignalingClient,
    session_id: &str,
    role: SessionRole,
    local_keypair: &DeviceKeypair,
    peer: PeerEndpoint<'_>,
    identity_store: &mut PeerIdentityStore,
    timeout: Duration,
    notify_relay_on_failure: bool,
) -> Result<DirectHandshakeOutcome, TransportError> {
    let started = Instant::now();
    let (endpoint_label, res) = match transport {
        DirectTransport::Tcp(tcp, peer_addr) => {
            let label = peer_addr.to_string();
            let res = EncryptedSessionChannel::establish_over_tcp(
                tcp,
                label.clone(),
                session_id,
                role,
                local_keypair,
                peer,
                identity_store,
                timeout,
            )
            .await;
            (label, res)
        }
        DirectTransport::Udp(udp, peer_addr) => {
            let label = format!("p2p-udp://{peer_addr}");
            let res = EncryptedSessionChannel::establish_over_udp(
                udp,
                label.clone(),
                session_id,
                role,
                local_keypair,
                peer,
                identity_store,
                timeout,
            )
            .await;
            (label, res)
        }
    };

    match res {
        Ok(channel) => {
            let rtt_ms = started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
            let sas = channel.short_auth_code().to_string();
            Ok(DirectHandshakeOutcome::Established(Box::new(
                EstablishedSession {
                    status: ConnectionStatus::direct(endpoint_label, Some(rtt_ms), Some(sas)),
                    channel,
                },
            )))
        }
        Err(err @ TransportError::PeerIdentityMismatch { .. }) => {
            let _ = signaling
                .send_session_end(
                    session_id,
                    EndReason::ProtocolError,
                    "peer_identity_mismatch",
                )
                .await;
            Err(err)
        }
        Err(err) => {
            if notify_relay_on_failure {
                let _ = signaling
                    .send_candidate_offer(session_id, Vec::new(), 0)
                    .await;
            }
            Ok(DirectHandshakeOutcome::Fallback(err.to_string()))
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn connect_via_relay(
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

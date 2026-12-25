use crate::identity::DeviceKeypair;
use crate::TransportError;
use futures_util::{SinkExt, StreamExt};
use novadesk_domain::{CallDecision, DeviceCapabilities, DeviceId, EndReason, SessionScope};
use novadesk_protocol::{
    decode_and_validate_envelope, encode_envelope, pb, to_pb_capabilities, to_pb_decision,
    to_pb_end_reason, to_pb_scope, PROTOCOL_VERSION_V1,
};
use rand_core::{OsRng, RngCore};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    connect_async_with_config, tungstenite::Message, MaybeTlsStream, WebSocketStream,
};

pub type WsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub struct SignalingClient {
    ws: WsStream,
    device_id: Option<DeviceId>,
    keypair: DeviceKeypair,
    lease_ttl_seconds: u32,
    msg_seq: AtomicU64,
    heartbeat_deadline: Option<tokio::time::Instant>,
}

impl SignalingClient {
    pub async fn connect_raw(url: &str, keypair: DeviceKeypair) -> Result<Self, TransportError> {
        crate::ensure_tls_provider();
        let (ws, _) = tokio::time::timeout(
            Duration::from_secs(10),
            connect_async_with_config(url, None, true),
        )
        .await
        .map_err(|_| TransportError::Timeout)?
        .map_err(|e| TransportError::WebSocket(e.to_string()))?;
        Ok(Self {
            ws,
            device_id: None,
            keypair,
            lease_ttl_seconds: 0,
            heartbeat_deadline: None,
            // Deduplication is keyed by device and survives desktop restarts.
            msg_seq: AtomicU64::new(OsRng.next_u64()),
        })
    }

    pub async fn connect_and_register(
        url: &str,
        device_id: DeviceId,
        capabilities: DeviceCapabilities,
        keypair: DeviceKeypair,
    ) -> Result<Self, TransportError> {
        let mut client = Self::connect_raw(url, keypair).await?;
        let hello = client.build_envelope(pb::envelope::Payload::Hello(pb::Hello {
            min_protocol_version: PROTOCOL_VERSION_V1,
            max_protocol_version: PROTOCOL_VERSION_V1,
            client_version: "0.1.0-m1".to_string(),
        }));
        client.send_raw_envelope(&hello).await?;

        let ack_env = client.recv_envelope(Duration::from_secs(5)).await?;
        let nonce = match ack_env.payload {
            Some(pb::envelope::Payload::HelloAck(ack)) if ack.accepted => ack.challenge_nonce,
            Some(pb::envelope::Payload::HelloAck(_)) => {
                return Err(TransportError::RegistrationRejected(
                    "hello_rejected".to_string(),
                ))
            }
            _ => {
                return Err(TransportError::UnexpectedResponse(
                    "expected HelloAck".to_string(),
                ))
            }
        };

        let sig = client.keypair.sign_register(device_id.as_str(), &nonce);
        let reg = client.build_envelope(pb::envelope::Payload::RegisterRequest(
            pb::RegisterRequest {
                device_id: device_id.as_str().to_string(),
                public_key: client.keypair.public_key_bytes(),
                capabilities: Some(to_pb_capabilities(&capabilities)),
                nonce,
                proof_signature: sig,
            },
        ));
        client.send_raw_envelope(&reg).await?;

        let reg_env = client.recv_envelope(Duration::from_secs(5)).await?;
        match reg_env.payload {
            Some(pb::envelope::Payload::RegisterResponse(resp))
                if resp.accepted && resp.lease_ttl_seconds > 0 =>
            {
                client.device_id = Some(device_id);
                client.lease_ttl_seconds = resp.lease_ttl_seconds;
                Ok(client)
            }
            Some(pb::envelope::Payload::RegisterResponse(resp)) => {
                Err(TransportError::RegistrationRejected(resp.error_code))
            }
            Some(pb::envelope::Payload::ErrorNotice(err)) => {
                Err(TransportError::RegistrationRejected(err.code))
            }
            _ => Err(TransportError::UnexpectedResponse(
                "expected RegisterResponse".to_string(),
            )),
        }
    }

    pub fn lease_ttl_seconds(&self) -> u32 {
        self.lease_ttl_seconds
    }

    pub fn device_id(&self) -> Option<&DeviceId> {
        self.device_id.as_ref()
    }

    pub fn public_key_bytes(&self) -> Vec<u8> {
        self.keypair.public_key_bytes()
    }

    pub fn next_message_id(&self, prefix: &str) -> String {
        let seq = self.msg_seq.fetch_add(1, Ordering::Relaxed);
        let dev = self
            .device_id
            .as_ref()
            .map(DeviceId::as_str)
            .unwrap_or("anon");
        format!("{prefix}-{dev}-{seq}")
    }

    pub fn build_envelope(&self, payload: pb::envelope::Payload) -> pb::Envelope {
        self.build_envelope_with_id(self.next_message_id("msg"), payload)
    }

    pub fn build_envelope_with_id(
        &self,
        message_id: String,
        payload: pb::envelope::Payload,
    ) -> pb::Envelope {
        pb::Envelope {
            protocol_version: PROTOCOL_VERSION_V1,
            message_id,
            timestamp_ms: now_ms(),
            payload: Some(payload),
        }
    }

    pub async fn send_raw_envelope(&mut self, env: &pb::Envelope) -> Result<(), TransportError> {
        let bytes = encode_envelope(env);
        tokio::time::timeout(
            Duration::from_secs(5),
            self.ws.send(Message::Binary(bytes.into())),
        )
        .await
        .map_err(|_| TransportError::Timeout)?
        .map_err(crate::e2e_channel::map_ws_error)
    }

    pub async fn heartbeat(&mut self) -> Result<pb::HeartbeatResponse, TransportError> {
        let dev = self
            .device_id
            .as_ref()
            .ok_or(TransportError::NotRegistered)?
            .as_str()
            .to_string();
        let env = self.build_envelope(pb::envelope::Payload::HeartbeatRequest(
            pb::HeartbeatRequest { device_id: dev },
        ));
        self.send_raw_envelope(&env).await?;
        let resp = self.recv_envelope(Duration::from_secs(5)).await?;
        match resp.payload {
            Some(pb::envelope::Payload::HeartbeatResponse(hb)) => Ok(hb),
            Some(pb::envelope::Payload::ErrorNotice(err)) => Err(TransportError::ServerError {
                code: err.code,
                detail: err.detail,
            }),
            _ => Err(TransportError::UnexpectedResponse(
                "expected HeartbeatResponse".to_string(),
            )),
        }
    }

    /// Sends a HeartbeatRequest without waiting for the response so concurrent
    /// incoming signaling frames (e.g., CallRequest, SessionEnd) are handled cleanly
    /// by the main receiver loop.
    pub async fn send_heartbeat(&mut self) -> Result<(), TransportError> {
        let dev = self
            .device_id
            .as_ref()
            .ok_or(TransportError::NotRegistered)?
            .as_str()
            .to_string();
        let env = self.build_envelope(pb::envelope::Payload::HeartbeatRequest(
            pb::HeartbeatRequest { device_id: dev },
        ));
        self.send_raw_envelope(&env).await?;
        // A second send must never extend an unanswered heartbeat's deadline.
        let grace = self.heartbeat_interval() * 2;
        self.heartbeat_deadline
            .get_or_insert_with(|| tokio::time::Instant::now() + grace);
        Ok(())
    }

    pub fn heartbeat_interval(&self) -> Duration {
        Duration::from_secs(u64::from(self.lease_ttl_seconds.clamp(1, 30))) / 3
    }

    pub async fn send_call(
        &mut self,
        session_id: &str,
        callee: &DeviceId,
        requested_scope: SessionScope,
        ttl: Duration,
    ) -> Result<(), TransportError> {
        self.send_call_with_proof(session_id, callee, requested_scope, ttl, Vec::new())
            .await
    }

    pub async fn send_call_with_proof(
        &mut self,
        session_id: &str,
        callee: &DeviceId,
        requested_scope: SessionScope,
        ttl: Duration,
        access_password_proof: Vec<u8>,
    ) -> Result<(), TransportError> {
        let msg_id = self.next_message_id("call");
        self.send_call_with_id_and_proof(
            msg_id,
            session_id,
            callee,
            requested_scope,
            ttl,
            access_password_proof,
        )
        .await
    }

    pub async fn send_call_with_id(
        &mut self,
        message_id: String,
        session_id: &str,
        callee: &DeviceId,
        requested_scope: SessionScope,
        ttl: Duration,
    ) -> Result<(), TransportError> {
        self.send_call_with_id_and_proof(
            message_id,
            session_id,
            callee,
            requested_scope,
            ttl,
            Vec::new(),
        )
        .await
    }

    pub async fn send_call_with_id_and_proof(
        &mut self,
        message_id: String,
        session_id: &str,
        callee: &DeviceId,
        requested_scope: SessionScope,
        ttl: Duration,
        access_password_proof: Vec<u8>,
    ) -> Result<(), TransportError> {
        let caller = self
            .device_id
            .as_ref()
            .ok_or(TransportError::NotRegistered)?
            .as_str()
            .to_string();
        let expires_at_ms = now_ms() + ttl.as_millis() as i64;
        let env = self.build_envelope_with_id(
            message_id,
            pb::envelope::Payload::CallRequest(pb::CallRequest {
                session_id: session_id.to_string(),
                caller_device_id: caller,
                callee_device_id: callee.as_str().to_string(),
                requested_scope: to_pb_scope(requested_scope),
                expires_at_ms,
                caller_public_key: self.keypair.public_key_bytes(),
                access_password_proof,
            }),
        );
        self.send_raw_envelope(&env).await
    }

    pub async fn send_call_response(
        &mut self,
        session_id: &str,
        decision: CallDecision,
        granted_scope: Option<SessionScope>,
        reason: &str,
    ) -> Result<(), TransportError> {
        let granted = match granted_scope {
            Some(s) => to_pb_scope(s),
            None => pb::SessionScope::Unspecified as i32,
        };
        let env = self.build_envelope(pb::envelope::Payload::CallResponse(pb::CallResponse {
            session_id: session_id.to_string(),
            decision: to_pb_decision(decision),
            granted_scope: granted,
            reason: reason.to_string(),
            callee_public_key: Vec::new(),
        }));
        self.send_raw_envelope(&env).await
    }

    pub async fn send_session_end(
        &mut self,
        session_id: &str,
        reason: EndReason,
        detail: &str,
    ) -> Result<(), TransportError> {
        let env = self.build_envelope(pb::envelope::Payload::SessionEnd(pb::SessionEnd {
            session_id: session_id.to_string(),
            reason: to_pb_end_reason(reason),
            detail: detail.to_string(),
        }));
        self.send_raw_envelope(&env).await
    }

    pub async fn send_candidate_offer(
        &mut self,
        session_id: &str,
        candidates: Vec<pb::DirectCandidate>,
        direct_timeout_ms: u32,
    ) -> Result<(), TransportError> {
        let sender = self
            .device_id
            .as_ref()
            .ok_or(TransportError::NotRegistered)?
            .as_str()
            .to_string();
        let env = self.build_envelope(pb::envelope::Payload::CandidateOffer(pb::CandidateOffer {
            session_id: session_id.to_string(),
            sender_device_id: sender,
            candidates,
            direct_timeout_ms,
        }));
        self.send_raw_envelope(&env).await
    }

    pub async fn next_envelope(&mut self) -> Result<pb::Envelope, TransportError> {
        // Keep the deadline across cancelled reads in the actor's select loop.
        let env = if let Some(deadline) = self.heartbeat_deadline {
            if tokio::time::Instant::now() >= deadline {
                return Err(TransportError::Timeout);
            }
            tokio::time::timeout_at(deadline, self.read_frame())
                .await
                .map_err(|_| TransportError::Timeout)??
        } else {
            self.read_frame().await?
        };
        if let Some(pb::envelope::Payload::HeartbeatResponse(hb)) = &env.payload {
            if hb.lease_ttl_seconds == 0 {
                return Err(TransportError::UnexpectedResponse(
                    "empty heartbeat lease".into(),
                ));
            }
            self.heartbeat_deadline = None;
        }
        Ok(env)
    }

    async fn read_frame(&mut self) -> Result<pb::Envelope, TransportError> {
        while let Some(item) = self.ws.next().await {
            let msg = item.map_err(crate::e2e_channel::map_ws_error)?;
            match msg {
                Message::Binary(data) => {
                    return decode_and_validate_envelope(&data).map_err(TransportError::from);
                }
                Message::Close(_) => return Err(TransportError::Closed),
                Message::Ping(_) | Message::Pong(_) => continue,
                Message::Text(_) | Message::Frame(_) => continue,
            }
        }
        Err(TransportError::Closed)
    }

    pub async fn recv_envelope(
        &mut self,
        timeout: Duration,
    ) -> Result<pb::Envelope, TransportError> {
        tokio::time::timeout(timeout, self.next_envelope())
            .await
            .map_err(|_| TransportError::Timeout)?
    }

    pub async fn close(mut self) -> Result<(), TransportError> {
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            WebSocketStream::close(&mut self.ws, None),
        )
        .await;
        Ok(())
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;

    async fn pair() -> (SignalingClient, WebSocketStream<TcpStream>) {
        let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", socket.local_addr().unwrap());
        let (client, server) = tokio::join!(
            SignalingClient::connect_raw(&url, DeviceKeypair::generate()),
            async {
                accept_async(socket.accept().await.unwrap().0)
                    .await
                    .unwrap()
            }
        );
        let mut client = client.unwrap();
        client.device_id = Some(DeviceId::new("123456789").unwrap());
        client.lease_ttl_seconds = 1;
        (client, server)
    }

    #[tokio::test]
    async fn silent_server_times_out_despite_repeated_sends_and_cancelled_reads() {
        let (mut client, mut server) = pair().await;
        client.send_heartbeat().await.unwrap();
        let first = client.heartbeat_deadline.unwrap();
        assert!(matches!(
            client.recv_envelope(Duration::from_millis(10)).await,
            Err(TransportError::Timeout)
        ));
        client.send_heartbeat().await.unwrap();
        assert_eq!(client.heartbeat_deadline, Some(first));
        server.send(Message::Ping(vec![1].into())).await.unwrap();
        let result = tokio::time::timeout(Duration::from_secs(2), client.next_envelope())
            .await
            .unwrap();
        assert!(matches!(result, Err(TransportError::Timeout)));
    }

    #[tokio::test]
    async fn only_a_lease_acknowledgement_clears_the_timeout() {
        let (mut client, mut server) = pair().await;
        client.lease_ttl_seconds = 60;
        assert_eq!(client.heartbeat_interval(), Duration::from_secs(10));
        client.send_heartbeat().await.unwrap();
        for ttl in [1, 0] {
            let env = client.build_envelope(pb::envelope::Payload::HeartbeatResponse(
                pb::HeartbeatResponse {
                    lease_ttl_seconds: ttl,
                    server_time_ms: 1,
                },
            ));
            server
                .send(Message::Binary(encode_envelope(&env).into()))
                .await
                .unwrap();
            assert_eq!(client.next_envelope().await.is_ok(), ttl > 0);
            if ttl > 0 {
                assert!(client.heartbeat_deadline.is_none());
                client.send_heartbeat().await.unwrap();
            }
        }
        assert!(client.heartbeat_deadline.is_some());
    }
}

use crate::signaling::WsStream;
use crate::TransportError;
use futures_util::{SinkExt, StreamExt};
use novadesk_protocol::{decode_and_validate_envelope, encode_envelope, pb, PROTOCOL_VERSION_V1};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio_tungstenite::{connect_async_with_config, tungstenite::Message};

pub struct RelayClient;

impl RelayClient {
    /// Connects to `/ws/relay/v1`, authenticates with a single-use signed voucher,
    /// and waits until both controller and host are paired.
    pub async fn connect_and_pair(
        relay_url: &str,
        session_id: &str,
        device_id: &str,
        role: &str,
        voucher: &str,
        timeout: Duration,
    ) -> Result<WsStream, TransportError> {
        crate::ensure_tls_provider();
        let deadline = Instant::now() + timeout;
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err(TransportError::Timeout);
        }
        // Match direct TCP: small input packets must not wait for a prior ACK.
        let (mut ws, _) =
            tokio::time::timeout(rem, connect_async_with_config(relay_url, None, true))
                .await
                .map_err(|_| TransportError::Timeout)?
                .map_err(|e| TransportError::WebSocket(e.to_string()))?;

        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;

        let auth = pb::Envelope {
            protocol_version: PROTOCOL_VERSION_V1,
            message_id: format!("rauth-{device_id}"),
            timestamp_ms: now_ms,
            payload: Some(pb::envelope::Payload::RelayAuthRequest(
                pb::RelayAuthRequest {
                    session_id: session_id.to_string(),
                    device_id: device_id.to_string(),
                    role: role.to_string(),
                    voucher: voucher.to_string(),
                },
            )),
        };
        let raw = encode_envelope(&auth);
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err(TransportError::Timeout);
        }
        tokio::time::timeout(rem, ws.send(Message::Binary(raw.into())))
            .await
            .map_err(|_| TransportError::Timeout)?
            .map_err(|e| TransportError::WebSocket(e.to_string()))?;

        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err(TransportError::Timeout);
        }
        let resp_env = tokio::time::timeout(rem, async {
            while let Some(item) = ws.next().await {
                let msg = item.map_err(|e| TransportError::WebSocket(e.to_string()))?;
                match msg {
                    Message::Binary(data) => {
                        return decode_and_validate_envelope(&data).map_err(TransportError::from);
                    }
                    Message::Close(_) => return Err(TransportError::Closed),
                    Message::Ping(_) | Message::Pong(_) => continue,
                    _ => continue,
                }
            }
            Err(TransportError::Closed)
        })
        .await
        .map_err(|_| TransportError::Timeout)??;

        match resp_env.payload {
            Some(pb::envelope::Payload::RelayAuthResponse(resp))
                if resp.accepted && resp.paired =>
            {
                Ok(ws)
            }
            Some(pb::envelope::Payload::RelayAuthResponse(resp)) => {
                Err(TransportError::RelayAuthRejected {
                    code: resp.error_code,
                    detail: resp.detail,
                })
            }
            _ => Err(TransportError::UnexpectedResponse(
                "expected RelayAuthResponse".to_string(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn connect_and_pair_times_out_against_silent_tcp_blackhole() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let accept_task = tokio::spawn(async move {
            let _accepted = listener.accept().await;
            tokio::time::sleep(Duration::from_secs(2)).await;
        });

        let started = Instant::now();
        let url = format!("ws://{addr}/ws/relay/v1");
        let res = RelayClient::connect_and_pair(
            &url,
            "sess-timeout",
            "123456789",
            "controller",
            "tok",
            Duration::from_millis(180),
        )
        .await;
        assert!(matches!(res, Err(TransportError::Timeout)));
        assert!(started.elapsed() < Duration::from_millis(600));
        accept_task.abort();
    }
}

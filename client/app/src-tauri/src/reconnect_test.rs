use super::*;
use futures_util::{SinkExt, StreamExt};
use novadesk_protocol::{decode_and_validate_envelope, encode_envelope, pb, pb::envelope::Payload};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::{accept_async, tungstenite::Message};

#[tokio::test]
async fn silent_hub_forces_offline_then_registration_with_same_identity() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let app = Arc::new(AppState::new());
    app.inner.lock().unwrap().config.signal_url =
        format!("ws://{}", listener.local_addr().unwrap());
    let (_tx, rx) = mpsc::unbounded_channel();
    let actor = tokio::spawn(app.clone().run_actor(rx));
    let scenario = async {
        let mut original = None;
        for attempt in 0..2 {
            let mut socket = accept_async(listener.accept().await.unwrap().0)
                .await
                .unwrap();
            let responses = [
                Payload::HelloAck(pb::HelloAck {
                    accepted: true,
                    selected_protocol_version: 1,
                    challenge_nonce: format!("nonce-{attempt}"),
                    ..Default::default()
                }),
                Payload::RegisterResponse(pb::RegisterResponse {
                    accepted: true,
                    lease_ttl_seconds: 1,
                    ..Default::default()
                }),
            ];
            for response in responses {
                let bytes = socket.next().await.unwrap().unwrap().into_data();
                let mut env = decode_and_validate_envelope(&bytes).unwrap();
                if let Some(Payload::RegisterRequest(request)) = env.payload {
                    let identity = (request.device_id, request.public_key);
                    if attempt == 0 {
                        original = Some(identity);
                    } else {
                        assert_eq!(original.as_ref(), Some(&identity));
                    }
                }
                env.payload = Some(response);
                socket
                    .send(Message::Binary(encode_envelope(&env).into()))
                    .await
                    .unwrap();
            }
            let bytes = socket.next().await.unwrap().unwrap().into_data();
            assert!(matches!(
                decode_and_validate_envelope(&bytes).unwrap().payload,
                Some(Payload::HeartbeatRequest(_))
            ));
            assert!(app.get_snapshot_sync().unwrap().online);
            if attempt == 0 {
                // Keep the socket open but deliberately never renew the lease.
                while app.get_snapshot_sync().unwrap().online {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert!(matches!(
                    app.inner.lock().unwrap().signal_state,
                    SignalConnectionState::Disconnected
                ));
            }
        }
        assert!(original.is_some());
    };
    let result = tokio::time::timeout(Duration::from_secs(10), scenario).await;
    actor.abort();
    result.expect("desktop did not recover from silent signaling server");
}

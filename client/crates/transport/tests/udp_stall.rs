//! Exercise the production timeout over real loopback sockets without
//! shortening the timer or changing the machine's network configuration.
use novadesk_domain::SessionRole;
use novadesk_transport::{TransportError, UdpFrameChannel};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::time::{timeout, Instant};

#[tokio::test]
#[ignore = "runs for the full 15-second production UDP timeout"]
async fn data_blackhole_closes_despite_healthy_reverse_traffic() {
    let a = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let proxy = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let via = proxy.local_addr().unwrap();
    let source = a.local_addr().unwrap();
    let destination = b.local_addr().unwrap();
    let forward = tokio::spawn(async move {
        let mut buf = [0; 2048];
        while let Ok((n, from)) = proxy.recv_from(&mut buf).await {
            // Drop large host packets only. Control traffic and ACKs still pass.
            if from == source && n > 512 {
                continue;
            }
            let to = if from == source { destination } else { source };
            proxy.send_to(&buf[..n], to).await.unwrap();
        }
    });
    let mut host = UdpFrameChannel::new(a, via, "stall", SessionRole::Host);
    let mut controller = UdpFrameChannel::new(b, via, "stall", SessionRole::Controller);
    let start = Instant::now();
    host.send_binary(vec![1; 1024]).await.unwrap();
    let mut received = 0;
    let mut last_received = start;
    timeout(Duration::from_secs(20), async {
        let mut interval = tokio::time::interval(Duration::from_millis(500));
        loop {
            tokio::select! {
                _ = interval.tick() => controller.send_binary(vec![42]).await.unwrap(),
                frame = host.recv_binary() => match frame {
                    Ok(data) => {
                        assert_eq!(data, [42]);
                        received += 1;
                        last_received = Instant::now();
                    }
                    Err(TransportError::Closed) => break,
                    Err(other) => panic!("unexpected error: {other}"),
                }
            }
        }
    })
    .await
    .expect("host never stopped retransmitting");
    assert!(start.elapsed() >= Duration::from_secs(15));
    assert!(received >= 20 && last_received.elapsed() < Duration::from_secs(2));
    forward.abort();
    let _ = tokio::join!(host.close(), controller.close());
}

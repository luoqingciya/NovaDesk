use novadesk_domain::SessionRole;
use novadesk_transport::udp_punch::UdpFrameChannel;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;

#[tokio::test]
async fn express_priority_frames_bypass_stalled_video_chunks_without_hol_blocking() {
    let a = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let proxy = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let addr_a = a.local_addr().unwrap();
    let addr_b = b.local_addr().unwrap();
    let via = proxy.local_addr().unwrap();

    // Proxy intentionally stalls DATA chunks from A->B for 180ms after the warmup frame,
    // while forwarding EXPRESS (pkt_type == 5) and ACKs immediately to prove zero HOL blocking.
    let forward = tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        let mut data_seen = 0usize;
        while let Ok((n, from)) = proxy.recv_from(&mut buf).await {
            let target = if from == addr_a { addr_b } else { addr_a };
            let bytes = buf[..n].to_vec();
            let is_video_data =
                from == addr_a && n >= 22 && &bytes[..4] == b"NDUD" && bytes[4] == 1;
            if is_video_data {
                data_seen += 1;
                // Delay the first chunk of the large video frame by 180ms to create an HOL stall
                if data_seen == 2 {
                    let out = Arc::clone(&proxy);
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(180)).await;
                        let _ = out.send_to(&bytes, target).await;
                    });
                    continue;
                }
            }
            let _ = proxy.send_to(&bytes, target).await;
        }
    });

    let mut ch_a = UdpFrameChannel::new(a, via, "sess-hol-bench", SessionRole::Controller);
    let mut ch_b = UdpFrameChannel::new(b, via, "sess-hol-bench", SessionRole::Host);

    // Warmup exchange so both sides observe CAP_EXPRESS capability
    ch_a.send_binary(b"warmup".to_vec()).await.unwrap();
    assert_eq!(ch_b.recv_binary().await.unwrap(), b"warmup");
    ch_b.send_binary(b"ack-warmup".to_vec()).await.unwrap();
    assert_eq!(ch_a.recv_binary().await.unwrap(), b"ack-warmup");

    // Enqueue a large 48 KB video frame whose first chunk will be stalled 180ms,
    // followed immediately by 10 Express input events.
    let large_video = vec![0xAB; 48 * 1024];
    ch_a.send_binary(large_video.clone()).await.unwrap();

    let started = Instant::now();
    let mut latencies_ms = Vec::new();
    for i in 0u8..10 {
        let t0 = Instant::now();
        let payload = vec![0xE0, i, 1, 2, 3, 4];
        ch_a.send_priority_binary(payload.clone()).await.unwrap();
        let got = tokio::time::timeout(Duration::from_millis(120), ch_b.recv_binary())
            .await
            .expect("express frame must arrive BEFORE stalled 180ms video chunk!")
            .unwrap();
        assert_eq!(got, payload);
        latencies_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
    }

    // All 10 express input frames must have arrived well under the 180ms video stall!
    assert!(
        started.elapsed() < Duration::from_millis(150),
        "express lane suffered HOL blocking: elapsed={:?}",
        started.elapsed()
    );

    // The stalled video frame must still arrive intact afterwards.
    let got_video = tokio::time::timeout(Duration::from_secs(2), ch_b.recv_binary())
        .await
        .expect("video frame did not arrive")
        .unwrap();
    assert_eq!(got_video, large_video);

    forward.abort();
    let _ = tokio::join!(ch_a.close(), ch_b.close());
}

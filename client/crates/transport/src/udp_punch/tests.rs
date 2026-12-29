use super::arq::{apply_ack, run_udp_arq_pump, InFlightChunk};
use super::wire::{encode_chunk_packet, DATA_HEADER_LEN, PKT_ACK, PKT_DATA, PKT_PING};
use super::{punch_udp_socket, UdpFrameChannel};
use novadesk_domain::SessionRole;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

#[tokio::test]
async fn punch_and_fragmented_large_frame_round_trip() {
    let s_ctrl = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let s_host = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let a_ctrl = s_ctrl.local_addr().unwrap();
    let a_host = s_host.local_addr().unwrap();
    let host_targets = [a_host];
    let ctrl_targets = [a_ctrl];

    let (ctrl_res, host_res) = tokio::join!(
        punch_udp_socket(
            Arc::clone(&s_ctrl),
            "sess-punch-1",
            SessionRole::Controller,
            &host_targets,
            Duration::from_secs(2),
        ),
        punch_udp_socket(
            Arc::clone(&s_host),
            "sess-punch-1",
            SessionRole::Host,
            &ctrl_targets,
            Duration::from_secs(2),
        ),
    );
    let peer_for_ctrl = ctrl_res.unwrap();
    let peer_for_host = host_res.unwrap();
    assert_eq!(peer_for_ctrl, a_host);
    assert_eq!(peer_for_host, a_ctrl);

    let mut ch_ctrl = UdpFrameChannel::new(
        s_ctrl,
        peer_for_ctrl,
        "sess-punch-1",
        SessionRole::Controller,
    );
    let mut ch_host =
        UdpFrameChannel::new(s_host, peer_for_host, "sess-punch-1", SessionRole::Host);

    let large_payload: Vec<u8> = (0..150_000).map(|i| (i % 251) as u8).collect();
    let large_clone = large_payload.clone();

    let send_task = tokio::spawn(async move {
        ch_ctrl.send_binary(vec![1, 2, 3, 4]).await.unwrap();
        ch_ctrl.send_binary(large_clone).await.unwrap();
        ch_ctrl
    });

    ch_host.peek_ready().await.unwrap();
    assert_eq!(ch_host.recv_binary().await.unwrap(), vec![1, 2, 3, 4]);
    assert_eq!(ch_host.recv_binary().await.unwrap(), large_payload);
    let ch_ctrl = send_task.await.unwrap();
    let _ = ch_ctrl.close().await;
    let _ = ch_host.close().await;
}

#[tokio::test]
async fn arq_recovers_from_packet_loss() {
    // Proxy dropping every 6th DATA packet in both directions to verify SACK recovery
    let a = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let p_a = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let p_b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());

    let addr_a = a.local_addr().unwrap();
    let addr_pa = p_a.local_addr().unwrap();
    let addr_pb = p_b.local_addr().unwrap();
    let addr_b = b.local_addr().unwrap();

    let pa_clone = Arc::clone(&p_a);
    let pb_clone = Arc::clone(&p_b);
    let fwd_ab = tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        let mut count = 0u32;
        while let Ok((n, _)) = pa_clone.recv_from(&mut buf).await {
            count += 1;
            if count.is_multiple_of(6) {
                continue;
            }
            let _ = pb_clone.send_to(&buf[..n], addr_b).await;
        }
    });
    let fwd_ba = tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        let mut count = 0u32;
        while let Ok((n, _)) = p_b.recv_from(&mut buf).await {
            count += 1;
            if count.is_multiple_of(7) {
                continue;
            }
            let _ = p_a.send_to(&buf[..n], addr_a).await;
        }
    });

    let mut ch_a = UdpFrameChannel::new(a, addr_pa, "sess-loss", SessionRole::Controller);
    let mut ch_b = UdpFrameChannel::new(b, addr_pb, "sess-loss", SessionRole::Host);

    let frames: Vec<Vec<u8>> = (0..12).map(|i| vec![i as u8; 4000]).collect();
    for f in &frames {
        ch_a.send_binary(f.clone()).await.unwrap();
    }
    for expected in frames {
        let got = tokio::time::timeout(Duration::from_secs(4), ch_b.recv_binary())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(got, expected);
    }

    fwd_ab.abort();
    fwd_ba.abort();
    let _ = ch_a.close().await;
    let _ = ch_b.close().await;
}

#[tokio::test]
async fn return_path_pings_cannot_keep_unacknowledged_data_alive() {
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let peer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let dest = socket.local_addr().unwrap();
    let (tx, input) = mpsc::channel(1);
    let (output, mut rx) = mpsc::channel(1);
    let pump = tokio::spawn(run_udp_arq_pump(
        socket,
        peer.local_addr().unwrap(),
        [0; 8],
        SessionRole::Host,
        input,
        output,
        Duration::from_millis(400),
    ));
    tx.send(vec![1; 1024]).await.unwrap();
    let ping = encode_chunk_packet(PKT_PING, 0, 0, 0, &[]);
    let mut received = 0;
    let mut buf = [0; 2048];
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(30)) => {
                    peer.send_to(&ping, dest).await.unwrap();
                }
                packet = peer.recv_from(&mut buf) => {
                    packet.unwrap();
                    received += 1;
                    peer.send_to(&ping, dest).await.unwrap();
                }
                frame = rx.recv() => {
                    assert!(frame.is_none());
                    break;
                }
            }
        }
    })
    .await
    .expect("retransmission did not terminate");
    pump.await.unwrap();
    assert!(received >= 2);
    assert!(tx.is_closed());
}

#[tokio::test]
async fn duplex_recovers_from_blackout_delay_duplicates_and_reordering() {
    let a = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let proxy = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let addr_a = a.local_addr().unwrap();
    let addr_b = b.local_addr().unwrap();
    let via = proxy.local_addr().unwrap();
    let forward = tokio::spawn(async move {
        let mut pending = tokio::task::JoinSet::new();
        let mut buf = [0; 2048];
        let mut count = 0usize;
        let start = Instant::now();
        loop {
            let (n, from) = proxy.recv_from(&mut buf).await.unwrap();
            count += 1;
            if start.elapsed() < Duration::from_millis(300) || count.is_multiple_of(9) {
                continue;
            }
            let target = if from == addr_a { addr_b } else { addr_a };
            let bytes = buf[..n].to_vec();
            let out = Arc::clone(&proxy);
            while pending.try_join_next().is_some() {}
            pending.spawn(async move {
                let delay = if count.is_multiple_of(5) { 110 } else { 45 };
                tokio::time::sleep(Duration::from_millis(delay)).await;
                out.send_to(&bytes, target).await.unwrap();
                if count.is_multiple_of(13) {
                    out.send_to(&bytes, target).await.unwrap();
                }
            });
        }
    });
    let mut left = UdpFrameChannel::new(a, via, "duplex", SessionRole::Controller);
    let mut right = UdpFrameChannel::new(b, via, "duplex", SessionRole::Host);
    tokio::time::timeout(Duration::from_secs(10), async {
        for i in 0..16u8 {
            left.send_binary(vec![i; 4096]).await.unwrap();
            right.send_binary(vec![255 - i; 16384]).await.unwrap();
        }
        for i in 0..16u8 {
            let (incoming, outgoing) = tokio::join!(left.recv_binary(), right.recv_binary());
            assert!(incoming.unwrap() == vec![255 - i; 16384]);
            assert!(outgoing.unwrap() == vec![i; 4096]);
        }
    })
    .await
    .expect("duplex stalled");
    forward.abort();
    let _ = tokio::join!(left.close(), right.close());
}

#[tokio::test]
async fn small_frame_receives_immediate_ack_without_delayed_ack_wait() {
    let sender = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let receiver = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let sender_addr = sender.local_addr().unwrap();
    let receiver_addr = receiver.local_addr().unwrap();

    let (tx_in, rx_in) = mpsc::channel(4);
    let (tx_out, mut rx_out) = mpsc::channel(4);
    let pump = tokio::spawn(run_udp_arq_pump(
        receiver,
        sender_addr,
        [0; 8],
        SessionRole::Host,
        rx_in,
        tx_out,
        Duration::from_secs(5),
    ));

    let started = Instant::now();
    let pkt = encode_chunk_packet(PKT_DATA, 1, 0, 0, &[0, 0, 0, 4, 1, 2, 3, 4]);
    sender.send_to(&pkt, receiver_addr).await.unwrap();
    assert_eq!(rx_out.recv().await.unwrap(), vec![1, 2, 3, 4]);

    let mut buf = [0u8; 64];
    let (n, _) = tokio::time::timeout(Duration::from_millis(200), sender.recv_from(&mut buf))
        .await
        .expect("expected immediate ACK")
        .unwrap();
    assert!(n >= DATA_HEADER_LEN && buf[4] == PKT_ACK);
    assert_eq!(u32::from_be_bytes(buf[10..14].try_into().unwrap()), 1);
    assert!(started.elapsed() < Duration::from_millis(50));

    drop(tx_in);
    pump.abort();
}

#[tokio::test]
async fn arq_survives_heavy_loss_and_jitter_without_stalling() {
    let a = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let proxy = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let addr_a = a.local_addr().unwrap();
    let addr_b = b.local_addr().unwrap();
    let via = proxy.local_addr().unwrap();

    let forward = tokio::spawn(async move {
        let mut pending = tokio::task::JoinSet::new();
        let mut buf = [0u8; 2048];
        let mut count = 0usize;
        while let Ok((n, from)) = proxy.recv_from(&mut buf).await {
            count += 1;
            if count.is_multiple_of(5) {
                continue;
            }
            let target = if from == addr_a { addr_b } else { addr_a };
            let bytes = buf[..n].to_vec();
            let out = Arc::clone(&proxy);
            while pending.try_join_next().is_some() {}
            pending.spawn(async move {
                let delay = if count.is_multiple_of(7) { 40 } else { 8 };
                tokio::time::sleep(Duration::from_millis(delay)).await;
                let _ = out.send_to(&bytes, target).await;
            });
        }
    });

    let mut ch_a = UdpFrameChannel::new(a, via, "heavy-loss", SessionRole::Controller);
    let mut ch_b = UdpFrameChannel::new(b, via, "heavy-loss", SessionRole::Host);
    let frames: Vec<Vec<u8>> = (0..10u8).map(|i| vec![i; 6000]).collect();

    tokio::time::timeout(Duration::from_secs(10), async {
        for f in &frames {
            ch_a.send_binary(f.clone()).await.unwrap();
        }
        for expected in frames {
            assert_eq!(ch_b.recv_binary().await.unwrap(), expected);
        }
    })
    .await
    .expect("heavy-loss ARQ stalled");

    forward.abort();
    let _ = tokio::join!(ch_a.close(), ch_b.close());
}

#[tokio::test]
async fn multi_hole_burst_loss_fast_retransmits_in_one_ack() {
    let sender = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let receiver = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let recv_addr = receiver.local_addr().unwrap();

    let old = Instant::now() - Duration::from_millis(50);
    let mut inflight = BTreeMap::new();
    for seq in 2..=6u32 {
        let bytes = encode_chunk_packet(PKT_DATA, seq, 0, 0, &[seq as u8; 32]);
        inflight.insert(
            seq,
            InFlightChunk {
                bytes,
                first_sent: old,
                last_sent: old,
                retransmitted: false,
                rtx_count: 0,
            },
        );
    }
    let sack = (1u64 << 3) | (1u64 << 4);
    let outcome = apply_ack(
        &mut inflight,
        1,
        sack,
        &sender,
        recv_addr,
        Duration::from_millis(10),
        Instant::now(),
    )
    .await;
    assert!(outcome.fast_retx_sent);
    assert_eq!(outcome.acked_count, 2);

    let mut got_seqs = Vec::new();
    let mut buf = [0u8; 256];
    for _ in 0..3 {
        let (n, _) = tokio::time::timeout(Duration::from_millis(200), receiver.recv_from(&mut buf))
            .await
            .expect("expected all 3 holes to fast-retransmit")
            .unwrap();
        assert!(n >= DATA_HEADER_LEN);
        got_seqs.push(u32::from_be_bytes(buf[6..10].try_into().unwrap()));
    }
    assert_eq!(got_seqs, vec![2, 3, 4]);
}

#[tokio::test]
async fn express_lane_delivers_immediately_while_data_lane_is_congested() {
    // Drop only DATA packets after initial handshake so the ordered data queue fills up,
    // while PKT_EXPRESS packets still pass through and must arrive with low latency.
    let a = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let b = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let proxy = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let addr_a = a.local_addr().unwrap();
    let addr_b = b.local_addr().unwrap();
    let via = proxy.local_addr().unwrap();

    let drop_data = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let drop_flag = Arc::clone(&drop_data);
    let forward = tokio::spawn(async move {
        let mut buf = [0u8; 2048];
        while let Ok((n, from)) = proxy.recv_from(&mut buf).await {
            let target = if from == addr_a { addr_b } else { addr_a };
            if drop_flag.load(std::sync::atomic::Ordering::Relaxed)
                && n >= DATA_HEADER_LEN
                && buf[4] == PKT_DATA
            {
                continue;
            }
            let _ = proxy.send_to(&buf[..n], target).await;
        }
    });

    let ch_a = UdpFrameChannel::new(a, via, "express-hol", SessionRole::Controller);
    let mut ch_b = UdpFrameChannel::new(b, via, "express-hol", SessionRole::Host);
    let (mut writer, mut reader) = ch_a.split();
    let slot = writer.data_slot();

    // Warm up CAP_EXPRESS negotiation in both directions before blocking DATA chunks.
    let permit = slot.reserve().await.unwrap();
    permit.send(b"warmup".to_vec()).unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), ch_b.recv_binary())
            .await
            .unwrap()
            .unwrap(),
        b"warmup"
    );
    ch_b.send_binary(b"warmup-ack".to_vec()).await.unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), reader.recv_binary())
            .await
            .unwrap()
            .unwrap(),
        b"warmup-ack"
    );

    // Block all subsequent DATA chunks and saturate the data lane.
    drop_data.store(true, std::sync::atomic::Ordering::Relaxed);
    let p1 = slot.reserve().await.unwrap();
    p1.send(vec![0xaa; 120_000]).unwrap();
    let p2 = slot.reserve().await.unwrap();
    p2.send(vec![0xbb; 120_000]).unwrap();

    // Even while `slot.reserve()` is now blocked by congestion, priority send succeeds immediately!
    let started = Instant::now();
    writer
        .send_priority_binary(b"mouse-click".to_vec())
        .await
        .unwrap();
    let got = tokio::time::timeout(Duration::from_millis(300), ch_b.recv_binary())
        .await
        .expect("express frame stalled behind congested data lane")
        .unwrap();
    assert_eq!(got, b"mouse-click");
    assert!(started.elapsed() < Duration::from_millis(150));

    forward.abort();
    let _ = tokio::join!(writer.close(), ch_b.close());
}

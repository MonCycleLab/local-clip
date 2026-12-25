//! Integration test: two Nodes in the same process discover each other over
//! mDNS, complete the PSK handshake, and propagate a text clip from A to B.
//!
//! Marked `#[ignore]` because it depends on the local network supporting
//! multicast — not all CI environments do. Run explicitly with:
//!   `cargo test --test two_node -- --ignored --nocapture`
//!
//! On a runner without multicast (macos-latest in CI) set
//! `LOCALCLIP_TEST_LOOPBACK=1` and add `--features test-support`: the nodes
//! then skip mDNS and A dials B at 127.0.0.1 (plan §9 TC).

use std::time::{Duration, Instant};

use localclip_core::{ClipPayload, Node, NodeConfig, NodeEvent};
use tokio::time::timeout;

/// How long discovery + connect, and delivery of the clip, may each take.
/// Real mDNS on a CI runner is sometimes slow (a Windows run once needed more
/// than 10 s), so this is generous; the actual times are printed.
const WAIT: Duration = Duration::from_secs(30);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn two_nodes_propagate_a_text_clip() {
    let code = "427315";
    let loopback = std::env::var("LOCALCLIP_TEST_LOOPBACK").as_deref() == Ok("1");
    #[cfg(feature = "test-support")]
    if loopback {
        localclip_core::node::test_support_disable_mdns();
    }
    #[cfg(not(feature = "test-support"))]
    assert!(!loopback, "LOCALCLIP_TEST_LOOPBACK=1 needs --features test-support");

    let mode = if loopback { "loopback" } else { "mdns" };
    let t0 = Instant::now();
    let (node_a, mut events_a) = Node::start(NodeConfig {
        device_id: "alpha-aaaaaaaa".into(),
        device_name: "alpha".into(),
        group_code: code.into(),
        listen_port: 0,
        blocked_device_ids: Vec::new(),
        platform: Some("cli".into()),
        app_version: "test".into(),
        paused: false,
        dial_all: false,
        discovery: localclip_core::DiscoveryMode::Builtin,
    })
    .await
    .expect("start A");

    let (node_b, mut events_b) = Node::start(NodeConfig {
        device_id: "bravo-bbbbbbbb".into(),
        device_name: "bravo".into(),
        group_code: code.into(),
        listen_port: 0,
        blocked_device_ids: Vec::new(),
        platform: Some("cli".into()),
        app_version: "test".into(),
        paused: false,
        dial_all: false,
        discovery: localclip_core::DiscoveryMode::Builtin,
    })
    .await
    .expect("start B");

    #[cfg(feature = "test-support")]
    if loopback {
        dial_loopback(&node_a, node_b.listen_port());
    }

    // Wait until A sees B online (v2 Hello carries the platform).
    let wait_for_peer = async {
        loop {
            match events_a.recv().await {
                Some(NodeEvent::PeerOnline(p)) => break p,
                Some(other) => eprintln!("[two_node] A event while discovering: {other:?}"),
                None => panic!("A's event channel closed"),
            }
        }
    };
    let peer = timeout(WAIT, wait_for_peer)
        .await
        .unwrap_or_else(|_| panic!("A should see B online within {WAIT:?} ({mode})"));
    eprintln!("[two_node] {mode}: A saw B online after {:?}", t0.elapsed());
    assert_eq!(peer.device_id, "bravo-bbbbbbbb");
    assert_eq!(peer.platform, "cli");

    // Drain B's PeerOnline event(s) so the ClipReceived isn't shadowed by them.
    let b_online = timeout(Duration::from_secs(5), async {
        loop {
            if let Some(NodeEvent::PeerOnline(_)) = events_b.recv().await {
                break;
            }
        }
    })
    .await;
    match b_online {
        Ok(()) => eprintln!("[two_node] {mode}: B saw A online after {:?}", t0.elapsed()),
        Err(_) => eprintln!("[two_node] {mode}: B did not report A online within 5 s more"),
    }

    // B broadcasts; A should receive.
    let t_send = Instant::now();
    node_b.broadcast_text("hello from bravo".into()).await.expect("broadcast");

    let received = timeout(WAIT, async {
        loop {
            match events_a.recv().await {
                Some(NodeEvent::ClipReceived {
                    payload: ClipPayload::Text { text },
                    ..
                }) => return text,
                // Going offline right after coming online is the duplicate-
                // connection race of plan D36; fail on it instead of waiting.
                Some(NodeEvent::PeerOffline { device_id }) => {
                    panic!("[two_node] {mode}: A saw {device_id} go offline after it came online")
                }
                Some(other) => eprintln!("[two_node] A event while waiting for the clip: {other:?}"),
                None => panic!("event channel closed"),
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("A should receive the clip within {WAIT:?} ({mode})"));
    eprintln!("[two_node] {mode}: A received the clip {:?} after the broadcast", t_send.elapsed());

    assert_eq!(received, "hello from bravo");

    // Paused A neither applies nor emits B's clips.
    node_a.set_paused(true);
    node_b.broadcast_text("while paused".into()).await.expect("broadcast");
    let leaked = timeout(Duration::from_secs(2), async {
        loop {
            match events_a.recv().await {
                Some(NodeEvent::ClipReceived { .. }) => return true,
                Some(_) => continue,
                None => return false,
            }
        }
    })
    .await;
    assert!(!matches!(leaked, Ok(true)), "paused node applied a clip");

    // A clean shutdown closes the session: B sees A go offline well before
    // the 15 s heartbeat timeout.
    node_a.shutdown().await.expect("shutdown A");
    timeout(Duration::from_secs(5), async {
        loop {
            match events_b.recv().await {
                Some(NodeEvent::PeerOffline { device_id }) if device_id == "alpha-aaaaaaaa" => break,
                Some(_) => continue,
                None => panic!("B's event channel closed"),
            }
        }
    })
    .await
    .expect("B should see A offline within 5s of A's shutdown");
    node_b.shutdown().await.expect("shutdown B");
}

#[cfg(feature = "test-support")]
fn dial_loopback(a: &Node, b_port: u16) {
    a.add_static_peer(std::net::SocketAddr::from(([127, 0, 0, 1], b_port)));
}

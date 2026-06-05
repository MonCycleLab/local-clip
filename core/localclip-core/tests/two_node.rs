//! Integration test: two Nodes in the same process discover each other over
//! mDNS, complete the PSK handshake, and propagate a text clip from A to B.
//!
//! Marked `#[ignore]` because it depends on the local network supporting
//! multicast — not all CI environments do. Run explicitly with:
//!   `cargo test --test two_node -- --ignored --nocapture`

use std::time::Duration;

use localclip_core::{ClipPayload, Node, NodeConfig, NodeEvent};
use tokio::time::timeout;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn two_nodes_propagate_a_text_clip() {
    let code = "427315";

    let (_node_a, mut events_a) = Node::start(NodeConfig {
        device_id: "alpha-aaaaaaaa".into(),
        device_name: "alpha".into(),
        group_code: code.into(),
        listen_port: 0,
        blocked_device_ids: Vec::new(),
    })
    .await
    .expect("start A");

    let (node_b, mut events_b) = Node::start(NodeConfig {
        device_id: "bravo-bbbbbbbb".into(),
        device_name: "bravo".into(),
        group_code: code.into(),
        listen_port: 0,
        blocked_device_ids: Vec::new(),
    })
    .await
    .expect("start B");

    // Wait until A sees B online.
    let wait_for_peer = async {
        loop {
            if let Some(NodeEvent::PeerOnline(_)) = events_a.recv().await {
                break;
            }
        }
    };
    timeout(Duration::from_secs(15), wait_for_peer)
        .await
        .expect("A should see B online within 15s");

    // Drain B's PeerOnline event(s) so the ClipReceived isn't shadowed by them.
    let _ = timeout(Duration::from_secs(5), async {
        loop {
            if let Some(NodeEvent::PeerOnline(_)) = events_b.recv().await {
                break;
            }
        }
    })
    .await;

    // B broadcasts; A should receive.
    node_b.broadcast_text("hello from bravo".into()).await;

    let received = timeout(Duration::from_secs(10), async {
        loop {
            match events_a.recv().await {
                Some(NodeEvent::ClipReceived {
                    payload: ClipPayload::Text { text },
                    ..
                }) => return text,
                Some(_) => continue,
                None => panic!("event channel closed"),
            }
        }
    })
    .await
    .expect("A should receive the clip within 10s");

    assert_eq!(received, "hello from bravo");
}

//! The v0.5.0 C ABI end to end (plan §4.7): two nodes over loopback, driven
//! only through `lc_*` functions. Needs `--features test-support`
//! (`lc_node_add_test_peer`).

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::time::{Duration, Instant};

use crate::*;

fn c(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// Take ownership of a returned string and parse it.
fn take(p: *mut c_char) -> serde_json::Value {
    assert!(!p.is_null(), "NULL string");
    let s = unsafe { CStr::from_ptr(p) }.to_str().unwrap().to_string();
    lc_string_free(p);
    serde_json::from_str(&s).unwrap_or_else(|e| panic!("{e}: {s}"))
}

fn start(id: &str, code: &str) -> *mut LcNode {
    let cfg = serde_json::json!({ "device_id": id, "name": id, "code": code, "platform": "ios", "app_version": "test" });
    let n = lc_node_start_v2(c(&cfg.to_string()).as_ptr());
    assert!(!n.is_null());
    n
}

/// Poll events until `pred` matches one (10 s).
fn wait_event(n: *mut LcNode, pred: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let p = lc_node_poll_event(n);
        if p.is_null() {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        let v = take(p);
        if pred(&v) {
            return v;
        }
    }
    panic!("event not seen within 10 s");
}

#[test]
fn start_v2_rejects_bad_config_and_decide_reports_bad_input() {
    assert!(lc_node_start_v2(c("{}").as_ptr()).is_null());
    assert!(lc_node_start_v2(c("not json").as_ptr()).is_null());
    assert!(lc_node_start_v2(std::ptr::null()).is_null());
    assert_eq!(take(lc_sync_decide(c("{}").as_ptr()))["error"], "input");
}

#[test]
fn decide_over_json() {
    let input = serde_json::json!({
        "state": { "local_marker_handled": 1, "joined_marker": 1 },
        "local": { "state": "unchanged" },
        "remote": [],
        "live": [],
        "online_peers": 0,
        "now_ms": 1000
    });
    let out = take(lc_sync_decide(c(&input.to_string()).as_ptr()));
    assert_eq!(out["decision"], "no_peers", "{out}");
}

#[test]
fn two_nodes_pull_fetch_apply_and_broadcast() {
    let code = "604213";
    let a = start("ffi-a", code);
    let b = start("ffi-b", code);
    let port_a = lc_node_listen_port(a);
    assert_eq!(lc_node_add_test_peer(b, c(&format!("127.0.0.1:{port_a}")).as_ptr()), 1);
    assert_eq!(lc_node_add_test_peer(b, c("not an address").as_ptr()), 0);
    wait_event(b, |v| v["type"] == "peer_online" && v["device_id"] == "ffi-a");
    wait_event(a, |v| v["type"] == "peer_online" && v["device_id"] == "ffi-b");

    // A copies something; B pulls, fetches and applies it.
    lc_node_set_latest_local_text(a, c("hello from a").as_ptr());
    let pull = take(lc_node_foreground_pull(b, c(r#"["ffi-a"]"#).as_ptr(), 5000));
    let cand = &pull["candidates"][0];
    assert_eq!((cand["from"].as_str(), cand["kind"].as_str(), cand["fetchable"].as_bool()), (Some("ffi-a"), Some("text"), Some(true)), "{pull}");
    let seq = cand["source_seq"].as_u64().unwrap();
    let fetched = take(lc_node_fetch_latest(b, c("ffi-a").as_ptr(), c("ffi-a").as_ptr(), seq, 5000));
    assert_eq!(fetched["result"], "ok", "{fetched}");
    assert_eq!(fetched["payload"]["text"], "hello from a");
    let meta = serde_json::json!({ "source": "ffi-a", "source_instance": cand["source_instance"], "source_seq": seq, "age_ms": 0 });
    // Unknown content and bad JSON change nothing (B has no current clip).
    let unknown = serde_json::json!({ "source": "ffi-a", "source_seq": seq + 100 });
    lc_node_set_latest_applied(b, c(&unknown.to_string()).as_ptr());
    lc_node_set_latest_applied(b, c("nope").as_ptr());
    let empty = take(lc_node_foreground_pull(a, c(r#"["ffi-b"]"#).as_ptr(), 3000));
    assert!(empty["candidates"].as_array().unwrap().is_empty(), "{empty}");
    lc_node_set_latest_applied(b, c(&meta.to_string()).as_ptr());

    // B's current clip is now A's copy (relayed with the original source).
    let back = take(lc_node_foreground_pull(a, c(r#"["ffi-b"]"#).as_ptr(), 5000));
    assert_eq!(back["candidates"][0]["source"], "ffi-a", "{back}");

    // Broadcast: report JSON; the receiver's event carries the new fields
    // and can be applied by metadata.
    let report = take(lc_node_broadcast_text_v2(b, c("live from b").as_ptr(), 0));
    assert_eq!(report["written"], 1, "{report}");
    let evt = wait_event(a, |v| v["type"] == "clip_received_text");
    assert_eq!((evt["text"].as_str(), evt["sensitive"].as_bool()), (Some("live from b"), Some(false)), "{evt}");
    assert_eq!(evt["source_instance"].as_str().map(str::len), Some(16));
    let meta = serde_json::json!({ "source": "ffi-b", "source_instance": evt["source_instance"], "source_seq": evt["seq"], "age_ms": 0 });
    lc_node_set_latest_applied(a, c(&meta.to_string()).as_ptr());
    let relayed = take(lc_node_foreground_pull(b, c(r#"["ffi-a"]"#).as_ptr(), 3000));
    assert_eq!((relayed["candidates"][0]["source"].as_str(), relayed["candidates"][0]["source_seq"].as_u64()), (Some("ffi-b"), evt["seq"].as_u64()), "{relayed}");

    // Images and sensitive sends.
    let png = [0x89u8, b'P', b'N', b'G', 1, 2, 3];
    let report = take(lc_node_broadcast_image_v2(b, c("png").as_ptr(), 1, 1, png.as_ptr(), png.len(), 1));
    assert_eq!(report["written"], 1, "{report}");
    let evt = wait_event(a, |v| v["type"] == "clip_received_image");
    assert_eq!(evt["sensitive"], true);
    lc_node_set_latest_local_image(a, c("png").as_ptr(), 1, 1, png.as_ptr(), png.len());

    lc_node_invalidate_latest(a);
    let none = take(lc_node_foreground_pull(b, c(r#"["ffi-a"]"#).as_ptr(), 3000));
    assert!(none["candidates"].as_array().unwrap().is_empty(), "{none}");

    // Advertisement for external discovery.
    let ad = take(lc_node_advertisement(a));
    assert_eq!((ad["instance_name"].as_str(), ad["service_type"].as_str(), ad["port"].as_u64()), (Some("ffi-a"), Some("_localclip._tcp"), Some(port_a as u64)));
    assert_eq!(lc_node_external_peer_found(a, c("{}").as_ptr()), 0);

    lc_node_free(a);
    lc_node_free(b);
}

#[test]
fn external_discovery_through_the_c_abi() {
    let code = "604214";
    let b = start("ffi-ext-b", code);
    let cfg = serde_json::json!({ "device_id": "ffi-ext-a", "name": "a", "code": code, "discovery": "external", "dial_all": true });
    let a = lc_node_start_v2(c(&cfg.to_string()).as_ptr());
    assert!(!a.is_null());
    let ad = take(lc_node_advertisement(b));
    let txt: serde_json::Map<String, serde_json::Value> =
        ad["txt"].as_array().unwrap().iter().map(|kv| (kv[0].as_str().unwrap().to_string(), kv[1].clone())).collect();
    let found = serde_json::json!({ "txt": txt, "addrs": ["127.0.0.1"], "port": ad["port"] });
    assert_eq!(lc_node_external_peer_found(a, c(&found.to_string()).as_ptr()), 1);
    wait_event(a, |v| v["type"] == "peer_online" && v["device_id"] == "ffi-ext-b");
    lc_node_external_peer_lost(a, c("ffi-ext-b").as_ptr());
    lc_node_free(a);
    lc_node_free(b);
}

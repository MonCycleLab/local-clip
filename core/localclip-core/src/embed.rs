//! Helpers shared by the FFI embedders (C ABI for Swift, JNI for Kotlin).
//!
//! Both bridges deliver events to their host as JSON strings and report peers
//! as a JSON array. Centralizing the encoding here keeps the two bridges in
//! lockstep as the protocol evolves.

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;

use crate::node::{NodeEvent, PeerInfo};
use crate::protocol::ClipPayload;

#[derive(Serialize)]
struct PeerJson<'a> {
    device_id: &'a str,
    device_name: &'a str,
    online: bool,
    platform: &'a str,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum EventJson<'a> {
    PeerOnline {
        device_id: &'a str,
        device_name: &'a str,
        platform: &'a str,
    },
    PeerOffline {
        device_id: &'a str,
    },
    PeerIncompatible {
        device_id: Option<&'a str>,
        device_name: Option<&'a str>,
        version: u32,
    },
    PeerIncompatibleGone {
        device_id: &'a str,
    },
    /// A clip whose payload kind this build doesn't know (never emitted by
    /// the node today; kept so the encoding stays total).
    ClipReceivedUnknown {
        from: &'a str,
        from_name: &'a str,
        timestamp_ms: u64,
        seq: u64,
        content_hash: &'a str,
        /// Source instance of this copy (empty from v0.4.0 peers).
        source_instance: &'a str,
        /// One-off sensitive send: write it, don't keep or list it.
        sensitive: bool,
    },
    ClipReceivedText {
        from: &'a str,
        from_name: &'a str,
        timestamp_ms: u64,
        seq: u64,
        content_hash: &'a str,
        /// Source instance of this copy (empty from v0.4.0 peers).
        source_instance: &'a str,
        /// One-off sensitive send: write it, don't keep or list it.
        sensitive: bool,
        text: &'a str,
    },
    ClipReceivedImage {
        from: &'a str,
        from_name: &'a str,
        timestamp_ms: u64,
        seq: u64,
        content_hash: &'a str,
        /// Source instance of this copy (empty from v0.4.0 peers).
        source_instance: &'a str,
        /// One-off sensitive send: write it, don't keep or list it.
        sensitive: bool,
        format: &'a str,
        width: u32,
        height: u32,
        /// base64-encoded image bytes.
        data_b64: String,
    },
    LatestReadRequested {
        req_id: u64,
        hash: &'a str,
    },
    DiscoveryDenied,
}

/// Encode a [`NodeEvent`] as a JSON string for delivery to a host runtime.
pub fn event_to_json(evt: &NodeEvent) -> String {
    let json = match evt {
        NodeEvent::PeerOnline(p) => EventJson::PeerOnline {
            device_id: &p.device_id,
            device_name: &p.device_name,
            platform: &p.platform,
        },
        NodeEvent::PeerOffline { device_id } => EventJson::PeerOffline { device_id },
        NodeEvent::PeerIncompatible { device_id, device_name, version } => EventJson::PeerIncompatible {
            device_id: device_id.as_deref(),
            device_name: device_name.as_deref(),
            version: *version,
        },
        NodeEvent::PeerIncompatibleGone { device_id } => EventJson::PeerIncompatibleGone { device_id },
        NodeEvent::ClipReceived {
            from,
            from_name,
            timestamp_ms,
            seq,
            content_hash,
            payload,
            source_instance,
            sensitive,
        } => match payload {
            ClipPayload::Text { text } => EventJson::ClipReceivedText {
                from,
                from_name,
                timestamp_ms: *timestamp_ms,
                seq: *seq,
                content_hash,
                source_instance,
                sensitive: *sensitive,
                text,
            },
            ClipPayload::Image {
                format,
                width,
                height,
                data,
            } => EventJson::ClipReceivedImage {
                from,
                from_name,
                timestamp_ms: *timestamp_ms,
                seq: *seq,
                content_hash,
                source_instance,
                sensitive: *sensitive,
                format,
                width: *width,
                height: *height,
                data_b64: STANDARD.encode(data),
            },
            ClipPayload::Unknown => EventJson::ClipReceivedUnknown {
                from,
                from_name,
                timestamp_ms: *timestamp_ms,
                seq: *seq,
                content_hash,
                source_instance,
                sensitive: *sensitive,
            },
        },
        NodeEvent::LatestReadRequested { req_id, hash } => EventJson::LatestReadRequested { req_id: *req_id, hash },
        NodeEvent::DiscoveryDenied => EventJson::DiscoveryDenied,
    };
    serde_json::to_string(&json).unwrap_or_default()
}

/// Encode a peer snapshot as a JSON array string.
pub fn peers_to_json(peers: &[PeerInfo]) -> String {
    let arr: Vec<PeerJson> = peers
        .iter()
        .map(|p| PeerJson {
            device_id: &p.device_id,
            device_name: &p.device_name,
            online: p.online,
            platform: &p.platform,
        })
        .collect();
    serde_json::to_string(&arr).unwrap_or_else(|_| "[]".to_string())
}

// ---- v0.5.0 bridge (plan §4.7) ---------------------------------------------
//
// Everything the C ABI and the JNI layer need beyond plain node calls lives
// here, so both stay thin wrappers that only convert strings and buffers.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use tokio::sync::mpsc;

use crate::discovery::{DiscoveryMode, ExternalPeer};
use crate::latest::{AppliedMeta, FetchResult};
use crate::node::{BroadcastError, Node, NodeConfig};
use crate::sync::{self, DecideInput};

/// `lc_node_start_v2` / `nativeStartV2` configuration JSON. Only
/// `device_id`, `name` and `code` are required.
#[derive(Debug, Clone, Deserialize)]
pub struct StartConfig {
    pub device_id: String,
    pub name: String,
    pub code: String,
    /// 0 picks an ephemeral port.
    #[serde(default)]
    pub port: u16,
    /// Defaults to the build target's platform.
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub app_version: String,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub dial_all: bool,
    /// Kicked device ids.
    #[serde(default)]
    pub blocked: Vec<String>,
    /// `"builtin"` (default) or `"external"` (plan §4.6 fallback).
    #[serde(default)]
    pub discovery: DiscoveryMode,
}

impl StartConfig {
    pub fn into_node_config(self) -> NodeConfig {
        NodeConfig {
            device_id: self.device_id,
            device_name: self.name,
            group_code: self.code,
            listen_port: self.port,
            blocked_device_ids: self.blocked,
            platform: self.platform,
            app_version: self.app_version,
            paused: self.paused,
            dial_all: self.dial_all,
            discovery: self.discovery,
            #[cfg(test)]
            test_no_mdns: false,
        }
    }
}

/// How many received / fetched payloads the bridge keeps for
/// [`Bridge::set_latest_applied`] (the host passes only metadata).
const RECENT_MAX: usize = 2;

struct Recent {
    source: String,
    source_seq: u64,
    payload: ClipPayload,
}

/// A running node plus the state the host bridges need: the event queue the
/// host polls, and the last few remote payloads so the host can report
/// "written to the clipboard" with metadata only.
pub struct Bridge {
    node: Arc<Node>,
    events: Mutex<mpsc::UnboundedReceiver<NodeEvent>>,
    recent: Mutex<VecDeque<Recent>>,
}

fn error_json(error: &str, detail: impl std::fmt::Display) -> String {
    serde_json::json!({ "error": error, "detail": detail.to_string() }).to_string()
}

impl Bridge {
    pub fn new(node: Arc<Node>, events: mpsc::UnboundedReceiver<NodeEvent>) -> Self {
        Self { node, events: Mutex::new(events), recent: Mutex::new(VecDeque::new()) }
    }

    /// Parse the configuration JSON and start a node.
    pub async fn start(config_json: &str) -> Result<Self, String> {
        let cfg: StartConfig = serde_json::from_str(config_json).map_err(|e| format!("config: {e}"))?;
        let (node, events) = Node::start(cfg.into_node_config()).await.map_err(|e| e.to_string())?;
        Ok(Self::new(node, events))
    }

    pub fn node(&self) -> &Arc<Node> {
        &self.node
    }

    fn remember(&self, source: &str, source_seq: u64, payload: &ClipPayload) {
        if matches!(payload, ClipPayload::Unknown) {
            return;
        }
        let mut recent = self.recent.lock().unwrap();
        recent.retain(|r| !(r.source == source && r.source_seq == source_seq));
        recent.push_back(Recent { source: source.to_string(), source_seq, payload: payload.clone() });
        while recent.len() > RECENT_MAX {
            recent.pop_front();
        }
    }

    /// Next queued event as JSON ([`event_to_json`]), or `None`.
    /// Non-sensitive received clips are remembered for
    /// [`Bridge::set_latest_applied`].
    pub fn poll_event(&self) -> Option<String> {
        let evt = self.events.lock().unwrap().try_recv().ok()?;
        if let NodeEvent::ClipReceived { from, seq, payload, sensitive: false, .. } = &evt {
            self.remember(from, *seq, payload);
        }
        Some(event_to_json(&evt))
    }

    /// The host wrote remote content to the clipboard. `meta_json` is an
    /// [`AppliedMeta`]; the payload is the one received (event) or fetched
    /// ([`Bridge::fetch_latest`]) with that `source` and `source_seq`.
    /// False if the JSON is invalid or no such payload is remembered.
    pub fn set_latest_applied(&self, meta_json: &str) -> bool {
        let Ok(meta) = serde_json::from_str::<AppliedMeta>(meta_json) else {
            tracing::warn!("set_latest_applied: invalid meta JSON");
            return false;
        };
        let payload = {
            let recent = self.recent.lock().unwrap();
            recent.iter().find(|r| r.source == meta.source && r.source_seq == meta.source_seq).map(|r| r.payload.clone())
        };
        match payload {
            Some(p) => {
                self.node.set_latest_applied(meta, p);
                true
            }
            None => {
                tracing::warn!("set_latest_applied: content not remembered (received or fetched too long ago)");
                false
            }
        }
    }

    /// Blocking foreground pull. `known_json` is a JSON array of device ids
    /// (invalid → empty). Returns a [`crate::PullResult`] JSON.
    pub async fn foreground_pull(&self, known_json: &str, deadline_ms: u32) -> String {
        let known: Vec<String> = serde_json::from_str(known_json).unwrap_or_default();
        let deadline = Instant::now() + Duration::from_millis(deadline_ms as u64);
        let res = self.node.foreground_pull(&known, deadline).await;
        serde_json::to_string(&res).unwrap_or_default()
    }

    /// Blocking fetch of one clip. Returns a [`FetchResult`] JSON (image
    /// data base64). A successful fetch is remembered for
    /// [`Bridge::set_latest_applied`].
    pub async fn fetch_latest(&self, from: &str, source: &str, source_seq: u64, timeout_ms: u32) -> String {
        let res = self.node.fetch_latest(from, source, source_seq, Duration::from_millis(timeout_ms as u64)).await;
        if let FetchResult::Ok { payload } = &res {
            self.remember(source, source_seq, payload);
        }
        serde_json::to_string(&res).unwrap_or_default()
    }

    /// Broadcast and return a [`crate::SendReport`] JSON, or
    /// `{"error":"too_large","bytes":..,"limit":..}`.
    pub async fn broadcast_v2(&self, payload: ClipPayload, sensitive: bool) -> String {
        let res = match payload {
            ClipPayload::Text { text } => self.node.broadcast_text_v2(text, sensitive).await,
            ClipPayload::Image { format, width, height, data } => {
                self.node.broadcast_image_v2(format, width, height, data, sensitive).await
            }
            ClipPayload::Unknown => return error_json("unknown_payload", ""),
        };
        match res {
            Ok(report) => serde_json::to_string(&report).unwrap_or_default(),
            Err(BroadcastError::TooLarge { bytes, limit }) => {
                serde_json::json!({ "error": "too_large", "bytes": bytes, "limit": limit }).to_string()
            }
        }
    }

    /// [`DiscoveryMode::External`]: `json` is an [`ExternalPeer`]. False if
    /// it doesn't parse.
    pub fn external_peer_found(&self, json: &str) -> bool {
        match serde_json::from_str::<ExternalPeer>(json) {
            Ok(p) => {
                self.node.external_peer_found(p);
                true
            }
            Err(_) => false,
        }
    }

    /// What the host advertises in external mode, as JSON
    /// (`instance_name`, `service_type`, `port`, `txt`: `[[key, value], ..]`).
    pub fn advertisement_json(&self) -> String {
        serde_json::to_string(&self.node.advertisement()).unwrap_or_default()
    }
}

/// [`sync::decide`] over JSON: [`DecideInput`] in, [`sync::Decision`] out, or
/// `{"error":"input","detail":..}`.
pub fn decide_json(input_json: &str) -> String {
    match serde_json::from_str::<DecideInput>(input_json) {
        Ok(input) => serde_json::to_string(&sync::decide(&input)).unwrap_or_default(),
        Err(e) => error_json("input", e),
    }
}

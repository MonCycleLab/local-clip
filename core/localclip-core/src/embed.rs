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
    },
    ClipReceivedText {
        from: &'a str,
        from_name: &'a str,
        timestamp_ms: u64,
        seq: u64,
        content_hash: &'a str,
        text: &'a str,
    },
    ClipReceivedImage {
        from: &'a str,
        from_name: &'a str,
        timestamp_ms: u64,
        seq: u64,
        content_hash: &'a str,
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
            ..
        } => match payload {
            ClipPayload::Text { text } => EventJson::ClipReceivedText {
                from,
                from_name,
                timestamp_ms: *timestamp_ms,
                seq: *seq,
                content_hash,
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

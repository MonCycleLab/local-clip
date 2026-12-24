use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::crypto;

/// Application protocol version. Must match exactly; there is no v1
/// compatibility (docs/06-protocol-spec.md). Optional features inside v2 are
/// negotiated through `Hello.capabilities` instead of bumping this.
pub const PROTOCOL_VERSION: u32 = 2;

/// `Hello.channel` for the control connection (clipboard sync, heartbeats).
/// `"data"` is reserved for the future file channel and rejected for now.
pub const CHANNEL_CONTROL: &str = "control";

pub type DeviceId = String;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Message {
    /// Sent immediately after the encrypted handshake completes. Lets the peer
    /// see who's on the other end and double-checks group membership.
    Hello {
        protocol_version: u32,
        device_id: DeviceId,
        device_name: String,
        /// Hex-encoded group fingerprint. Authentication is already provided by
        /// the PSK-derived session key; this field is a defense-in-depth check.
        group_fingerprint: String,
        /// `macos` / `windows` / `linux` / `android` / `ios` / `cli`.
        #[serde(default)]
        platform: String,
        /// Display / logging only; never used for compatibility decisions.
        #[serde(default)]
        app_version: String,
        /// Connection purpose. Only [`CHANNEL_CONTROL`] is accepted for now.
        #[serde(default)]
        channel: String,
        /// Optional features (reserved: `"latest"`, `"files"`). Empty for now.
        #[serde(default)]
        capabilities: Vec<String>,
        /// Random per `Node::start`. A new value from an already-connected
        /// device means it restarted and the old session is dead.
        #[serde(default)]
        instance_id: String,
    },
    /// A clipboard change originating from `source` at `timestamp_ms`.
    ClipUpdate {
        source: DeviceId,
        seq: u64,
        timestamp_ms: u64,
        /// Hex-encoded SHA-256 of the payload bytes. Used for deduplication and
        /// loopback suppression.
        content_hash: String,
        payload: ClipPayload,
    },
    /// Application-level heartbeat. Lets a peer detect a silently-dead
    /// connection (e.g. Wi-Fi dropped without a TCP FIN) within a bounded time.
    Ping,
    /// Any message type this build does not know (sent by a newer v2 peer).
    /// Read loops log and ignore it instead of dropping the connection.
    #[serde(other)]
    Unknown,
}

/// Maximum raw image size we'll put on the wire. Sized to cover full-screen
/// Retina screenshots without chunking. Base64 inflates by ~33%, so 32 MiB of
/// image becomes ~43 MiB on the wire, kept under the transport frame cap.
/// Larger images are dropped by the embedder with a log. (Chunked transfer is
/// a deliberate future optimization, not needed for clipboard-sized images.)
pub const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClipPayload {
    Text {
        text: String,
    },
    Image {
        /// Lowercase format tag, e.g. "png". Images are normalized to PNG on
        /// the sender so every peer agrees on the bytes (and thus the hash).
        format: String,
        width: u32,
        height: u32,
        #[serde(with = "b64")]
        data: Vec<u8>,
    },
    /// A payload kind this build does not know. The whole `ClipUpdate` is
    /// ignored (not written to the clipboard, not remembered for loopback).
    #[serde(other)]
    Unknown,
}

impl ClipPayload {
    /// The canonical bytes used for content hashing / dedup.
    pub fn raw_bytes(&self) -> Vec<u8> {
        match self {
            ClipPayload::Text { text } => text.as_bytes().to_vec(),
            ClipPayload::Image { data, .. } => data.clone(),
            ClipPayload::Unknown => Vec::new(),
        }
    }
}

/// serde helper: encode `Vec<u8>` as a base64 string in JSON instead of the
/// default (and hugely wasteful) array-of-numbers representation.
mod b64 {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        STANDARD.decode(s.as_bytes()).map_err(serde::de::Error::custom)
    }
}

/// Tracks recently-seen content hashes so we don't:
///   (a) re-broadcast something we just received from another peer, and
///   (b) re-process a clip that arrived via two different peers in a mesh.
///
/// Entries auto-expire after `ttl`.
pub struct LoopbackGuard {
    seen: VecDeque<(Instant, [u8; 32])>,
    ttl: Duration,
    capacity: usize,
}

impl LoopbackGuard {
    pub fn new() -> Self {
        Self::with_params(Duration::from_secs(30), 256)
    }

    pub fn with_params(ttl: Duration, capacity: usize) -> Self {
        Self {
            seen: VecDeque::with_capacity(capacity),
            ttl,
            capacity,
        }
    }

    fn evict(&mut self) {
        let cutoff = Instant::now().checked_sub(self.ttl);
        if let Some(cutoff) = cutoff {
            while let Some((t, _)) = self.seen.front() {
                if *t < cutoff {
                    self.seen.pop_front();
                } else {
                    break;
                }
            }
        }
        while self.seen.len() > self.capacity {
            self.seen.pop_front();
        }
    }

    /// Record that we just processed (sent or received) this content hash.
    pub fn remember(&mut self, hash: [u8; 32]) {
        self.evict();
        self.seen.push_back((Instant::now(), hash));
    }

    /// Returns true if this hash was processed recently.
    pub fn was_recent(&mut self, hash: &[u8; 32]) -> bool {
        self.evict();
        self.seen.iter().any(|(_, h)| h == hash)
    }
}

impl Default for LoopbackGuard {
    fn default() -> Self {
        Self::new()
    }
}

/// Construct a [`Message::ClipUpdate`] for a piece of text clipboard content,
/// computing the content hash and current timestamp.
pub fn make_text_update(source: &DeviceId, seq: u64, text: String) -> Message {
    let hash = crypto::content_hash(text.as_bytes());
    Message::ClipUpdate {
        source: source.clone(),
        seq,
        timestamp_ms: unix_ms(),
        content_hash: hex::encode(hash),
        payload: ClipPayload::Text { text },
    }
}

/// Construct a [`Message::ClipUpdate`] for an image (raw bytes already encoded
/// in `format`, e.g. PNG), computing the content hash and timestamp.
pub fn make_image_update(
    source: &DeviceId,
    seq: u64,
    format: String,
    width: u32,
    height: u32,
    data: Vec<u8>,
) -> Message {
    let hash = crypto::content_hash(&data);
    Message::ClipUpdate {
        source: source.clone(),
        seq,
        timestamp_ms: unix_ms(),
        content_hash: hex::encode(hash),
        payload: ClipPayload::Image {
            format,
            width,
            height,
            data,
        },
    }
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_guard_remembers_then_expires() {
        let mut g = LoopbackGuard::with_params(Duration::from_millis(50), 16);
        let h = [9u8; 32];
        assert!(!g.was_recent(&h));
        g.remember(h);
        assert!(g.was_recent(&h));
        std::thread::sleep(Duration::from_millis(80));
        assert!(!g.was_recent(&h));
    }

    #[test]
    fn loopback_guard_enforces_capacity() {
        let mut g = LoopbackGuard::with_params(Duration::from_secs(60), 2);
        let h1 = [1u8; 32];
        let h2 = [2u8; 32];
        let h3 = [3u8; 32];
        g.remember(h1);
        g.remember(h2);
        g.remember(h3);
        assert!(!g.was_recent(&h1));
        assert!(g.was_recent(&h2));
        assert!(g.was_recent(&h3));
    }

    #[test]
    fn message_roundtrips_through_json() {
        let m = make_text_update(&"device-a".to_string(), 1, "hello".into());
        let s = serde_json::to_string(&m).unwrap();
        let back: Message = serde_json::from_str(&s).unwrap();
        match back {
            Message::ClipUpdate { source, payload, .. } => {
                assert_eq!(source, "device-a");
                match payload {
                    ClipPayload::Text { text } => assert_eq!(text, "hello"),
                    _ => panic!("wrong payload variant"),
                }
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn unknown_message_type_parses_as_unknown() {
        let m: Message = serde_json::from_str(r#"{"type":"LatestRequest","extra":1}"#).unwrap();
        assert!(matches!(m, Message::Unknown));
    }

    #[test]
    fn unknown_payload_kind_parses_as_unknown() {
        let s = r#"{"type":"ClipUpdate","source":"a","seq":1,"timestamp_ms":2,"content_hash":"00","payload":{"kind":"file","name":"x.pdf"}}"#;
        match serde_json::from_str::<Message>(s).unwrap() {
            Message::ClipUpdate { payload: ClipPayload::Unknown, .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn v1_hello_parses_with_defaults() {
        let s = r#"{"type":"Hello","protocol_version":1,"device_id":"d","device_name":"n","group_fingerprint":"ff"}"#;
        match serde_json::from_str::<Message>(s).unwrap() {
            Message::Hello { protocol_version, channel, instance_id, capabilities, .. } => {
                assert_eq!(protocol_version, 1);
                assert!(channel.is_empty() && instance_id.is_empty() && capabilities.is_empty());
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn image_message_roundtrips_and_uses_base64() {
        let bytes = vec![0u8, 1, 2, 250, 251, 255];
        let m = make_image_update(&"device-a".to_string(), 7, "png".into(), 4, 3, bytes.clone());
        let s = serde_json::to_string(&m).unwrap();
        // Base64 of the bytes, not a JSON array of numbers.
        assert!(s.contains("\"data\":\""));
        assert!(!s.contains("[0,1,2"));

        let back: Message = serde_json::from_str(&s).unwrap();
        match back {
            Message::ClipUpdate { payload, content_hash, .. } => {
                match payload {
                    ClipPayload::Image { format, width, height, data } => {
                        assert_eq!(format, "png");
                        assert_eq!(width, 4);
                        assert_eq!(height, 3);
                        assert_eq!(data, bytes);
                    }
                    _ => panic!("wrong payload variant"),
                }
                // Hash is over the raw bytes.
                assert_eq!(content_hash, hex::encode(crypto::content_hash(&bytes)));
            }
            _ => panic!("wrong variant"),
        }
    }
}

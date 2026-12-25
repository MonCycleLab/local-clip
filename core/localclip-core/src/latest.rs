//! "Fetch the latest clip" (v0.5.0 plan §3, §4.1–§4.4): the node's record of
//! its current clip, and the types the foreground pull / fetch / send APIs
//! return.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::crypto;
use crate::node::PeerInfo;
use crate::protocol::{ClipPayload, DeviceId, LatestSummary};

/// Content up to this size stays in memory to answer `LatestFetch`
/// (plan §3.3). Larger content keeps metadata only.
pub const LATEST_INLINE_MAX: usize = 16 * 1024 * 1024;
/// How long the host gets to answer [`crate::NodeEvent::LatestReadRequested`]
/// before the fetch is answered `unavailable` (plan §4.1).
pub const HOST_READ_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a v2 broadcast waits for frames to reach the sockets before
/// counting them as `queued_only` (plan §4.4).
pub const SEND_REPORT_WAIT: Duration = Duration::from_secs(2);

/// How the current clip's content can be provided to a `LatestFetch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FetchMode {
    /// In memory ([`LatestEntry::payload`]).
    Inline,
    /// Over [`LATEST_INLINE_MAX`] on a desktop: the host re-reads its
    /// clipboard on request.
    HostRead,
    /// Over [`LATEST_INLINE_MAX`] on a phone: not fetchable (a phone reading
    /// its clipboard for someone else may raise the paste prompt).
    None,
}

/// The current clip ("当前这一条", plan §3.3 / §4.1).
#[derive(Debug, Clone)]
pub(crate) struct LatestEntry {
    pub source: DeviceId,
    pub source_instance: String,
    pub source_seq: u64,
    /// Hex SHA-256 of the payload bytes.
    pub hash: String,
    pub kind: &'static str,
    pub bytes: u64,
    /// `Some` iff `fetch == Inline`.
    pub payload: Option<Arc<ClipPayload>>,
    /// Original copy time on this device's monotonic clock (plan §3.2).
    pub copied_at: Instant,
    pub fetch: FetchMode,
}

impl LatestEntry {
    /// `large` is the mode used when the content is over
    /// [`LATEST_INLINE_MAX`].
    pub fn new(
        source: DeviceId,
        source_instance: String,
        source_seq: u64,
        payload: ClipPayload,
        copied_at: Instant,
        large: FetchMode,
    ) -> Self {
        let bytes = payload.raw_len();
        let hash = hex::encode(payload_hash(&payload));
        let kind = payload.kind();
        let (payload, fetch) =
            if bytes <= LATEST_INLINE_MAX { (Some(Arc::new(payload)), FetchMode::Inline) } else { (None, large) };
        Self { source, source_instance, source_seq, hash, kind, bytes: bytes as u64, payload, copied_at, fetch }
    }

    pub fn same_version(&self, source: &str, source_seq: u64) -> bool {
        self.source == source && self.source_seq == source_seq
    }

    pub fn summary(&self, now: Instant) -> LatestSummary {
        LatestSummary {
            source: self.source.clone(),
            source_seq: self.source_seq,
            source_instance: self.source_instance.clone(),
            content_hash: self.hash.clone(),
            kind: self.kind.to_string(),
            bytes: self.bytes,
            age_ms: Some(now.saturating_duration_since(self.copied_at).as_millis() as u64),
            fetchable: self.fetch != FetchMode::None,
        }
    }
}

/// SHA-256 of the payload bytes (the `content_hash` of a `ClipUpdate`).
pub(crate) fn payload_hash(p: &ClipPayload) -> [u8; 32] {
    match p {
        ClipPayload::Text { text } => crypto::content_hash(text.as_bytes()),
        ClipPayload::Image { data, .. } => crypto::content_hash(data),
        ClipPayload::Unknown => crypto::content_hash(&[]),
    }
}

/// Where remote content written to the local clipboard came from
/// ([`crate::Node::set_latest_applied`]). Keeps the original copy's identity
/// and age, so a third device sees the original copy, not a relay (§3.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedMeta {
    pub source: DeviceId,
    #[serde(default)]
    pub source_instance: String,
    pub source_seq: u64,
    /// Milliseconds between the original copy and now: 0 for a live
    /// `ClipUpdate` applied right away; for a fetched clip, now minus the
    /// candidate's `copied_at_ms`.
    #[serde(default)]
    pub age_ms: u64,
}

/// One answer collected by [`crate::Node::foreground_pull`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LatestCandidate {
    /// The device that answered (ask it for the content).
    pub from: DeviceId,
    pub from_name: String,
    #[serde(flatten)]
    pub summary: LatestSummary,
    /// The original copy time converted to this device's wall clock:
    /// receive time − `age_ms` − round trip / 2 (plan §3.2). `None` when the
    /// answerer didn't know the age.
    pub copied_at_ms: Option<u64>,
    pub rtt_ms: u64,
}

/// Result of [`crate::Node::foreground_pull`] (plan §4.2). Metadata only.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PullResult {
    /// Peers online at the end of the pull.
    pub online: Vec<PeerInfo>,
    /// Answers that named a current clip.
    pub candidates: Vec<LatestCandidate>,
    /// Online peers that don't announce `latest` (v0.4.0).
    pub without_latest: usize,
    /// Known devices that didn't answer before the deadline.
    pub missing_known: Vec<DeviceId>,
}

/// Result of [`crate::Node::fetch_latest`].
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum FetchResult {
    Ok { payload: ClipPayload },
    /// The answerer's current clip changed since the summary.
    Gone,
    TooLarge,
    Unavailable,
    /// No answer within the timeout.
    Timeout,
    /// Not connected to that device (or it doesn't announce `latest`).
    NotConnected,
}

/// Result of a v2 broadcast (plan §4.4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct SendReport {
    /// Sessions whose socket accepted the frame within [`SEND_REPORT_WAIT`].
    pub written: usize,
    /// Still queued when the wait ended.
    pub queued_only: usize,
    /// Write failed, or the session ended / the frame was dropped first.
    pub failed: usize,
    /// Sensitive sends only: online peers without the `sensitive` capability.
    pub skipped_no_cap: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_up_to_16_mib_metadata_only_above() {
        let at_limit = ClipPayload::Image { format: "png".into(), width: 1, height: 1, data: vec![0; LATEST_INLINE_MAX] };
        let e = LatestEntry::new("a".into(), "i".into(), 1, at_limit, Instant::now(), FetchMode::HostRead);
        assert_eq!(e.fetch, FetchMode::Inline);
        assert!(e.payload.is_some());

        let over = ClipPayload::Image { format: "png".into(), width: 1, height: 1, data: vec![0; LATEST_INLINE_MAX + 1] };
        let desktop = LatestEntry::new("a".into(), "i".into(), 2, over.clone(), Instant::now(), FetchMode::HostRead);
        assert_eq!(desktop.fetch, FetchMode::HostRead);
        assert!(desktop.payload.is_none());
        assert!(desktop.summary(Instant::now()).fetchable);
        assert_eq!(desktop.bytes, (LATEST_INLINE_MAX + 1) as u64);

        let phone = LatestEntry::new("a".into(), "i".into(), 3, over, Instant::now(), FetchMode::None);
        assert!(phone.payload.is_none());
        assert!(!phone.summary(Instant::now()).fetchable);
    }

    #[test]
    fn summary_reports_age_from_original_copy() {
        let copied = Instant::now();
        let e = LatestEntry::new(
            "src".into(),
            "inst".into(),
            9,
            ClipPayload::Text { text: "hello".into() },
            copied,
            FetchMode::None,
        );
        let s = e.summary(copied + Duration::from_millis(4200));
        assert_eq!(s.age_ms, Some(4200));
        assert_eq!(s.kind, "text");
        assert_eq!(s.bytes, 5);
        assert_eq!(s.content_hash, hex::encode(crypto::content_hash(b"hello")));
        assert_eq!((s.source.as_str(), s.source_seq, s.source_instance.as_str()), ("src", 9, "inst"));
        assert!(e.same_version("src", 9) && !e.same_version("src", 8));
    }
}

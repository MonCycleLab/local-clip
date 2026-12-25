//! "The current clip" (v0.5.0 plan §3.3, §8): what this desktop tells the
//! core it is holding, so phones can pull it.
//!
//! - A local copy (not sensitive, not our own write read back) →
//!   `set_latest_local`, whether or not anyone is online.
//! - Received content written to the clipboard (not sensitive) →
//!   `set_latest_applied` with the original source and version.
//! - Pause → `invalidate_latest` (in `RealOps::set_paused`); a group switch
//!   starts a new node, whose store is empty.
//! - A fetch of a clip over the in-memory limit → read the clipboard now,
//!   answer only if its normalized hash is still the one recorded.

use std::sync::Mutex;

use localclip_core::latest::AppliedMeta;
use localclip_core::{crypto, ClipPayload, Node};

use crate::clip::Content;

/// The core calls this module makes (a fake records them in tests).
pub trait LatestSink {
    fn set_local(&self, payload: ClipPayload);
    fn set_applied(&self, meta: AppliedMeta, payload: ClipPayload);
    fn answer_read(&self, req_id: u64, payload: Option<ClipPayload>);
}

impl LatestSink for Node {
    fn set_local(&self, payload: ClipPayload) {
        self.set_latest_local(payload);
    }
    fn set_applied(&self, meta: AppliedMeta, payload: ClipPayload) {
        self.set_latest_applied(meta, payload);
    }
    fn answer_read(&self, req_id: u64, payload: Option<ClipPayload>) {
        self.answer_latest_read(req_id, payload);
    }
}

/// What was last recorded: the core's hash (of the payload bytes) and the
/// host's normalized hash (§6.1) of the same clip.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    core_hash: String,
    norm_hash: String,
}

fn core_hash(payload: &ClipPayload) -> String {
    match payload {
        ClipPayload::Text { text } => hex::encode(crypto::content_hash(text.as_bytes())),
        ClipPayload::Image { data, .. } => hex::encode(crypto::content_hash(data)),
        ClipPayload::Unknown => String::new(),
    }
}

/// A received clip as the node event carries it.
pub struct Received<'a> {
    pub from: &'a str,
    pub source_instance: &'a str,
    pub seq: u64,
    pub sensitive: bool,
    pub payload: &'a ClipPayload,
}

#[derive(Debug, Default)]
pub struct Current {
    mark: Mutex<Option<Mark>>,
}

impl Current {
    /// The user's copy (already filtered: not sensitive, not our own
    /// write). `payload` is what goes on the wire (images as PNG).
    pub fn local(&self, sink: &dyn LatestSink, payload: ClipPayload, norm_hash: &str) {
        if matches!(payload, ClipPayload::Unknown) {
            return;
        }
        let mark = Mark { core_hash: core_hash(&payload), norm_hash: norm_hash.to_string() };
        sink.set_local(payload);
        *self.mark.lock().unwrap() = Some(mark);
    }

    /// Received content was written to the clipboard (`norm_hash`: what was
    /// written). Sensitive content never becomes the current clip.
    pub fn applied(&self, sink: &dyn LatestSink, r: Received<'_>, norm_hash: &str) {
        if r.sensitive || matches!(r.payload, ClipPayload::Unknown) {
            return;
        }
        let meta = AppliedMeta {
            source: r.from.to_string(),
            source_instance: r.source_instance.to_string(),
            source_seq: r.seq,
            age_ms: 0,
        };
        let mark = Mark { core_hash: core_hash(r.payload), norm_hash: norm_hash.to_string() };
        sink.set_applied(meta, r.payload.clone());
        *self.mark.lock().unwrap() = Some(mark);
    }

    /// Forget the mark: pause, or a new node (whose store starts empty).
    pub fn reset(&self) {
        *self.mark.lock().unwrap() = None;
    }

    /// `LatestReadRequested`: answer with the clipboard content if it still
    /// is the recorded clip. `allowed`: the clipboard may be read now (macOS
    /// permission granted); `read` reads it (sensitive content → `None`).
    pub fn read_requested(
        &self,
        sink: &dyn LatestSink,
        req_id: u64,
        hash: &str,
        allowed: bool,
        read: impl FnOnce() -> Option<Content>,
    ) {
        let mark = self.mark.lock().unwrap().clone();
        let answer = (|| {
            let mark = mark.filter(|m| m.core_hash == hash)?;
            if !allowed {
                return None;
            }
            let content = read()?;
            if content.hash() != mark.norm_hash {
                return None;
            }
            match content {
                Content::Text(text) => Some(ClipPayload::Text { text }),
                Content::Image { width, height, rgba } => {
                    let data = crate::clip::encode_png_fast(width, height, &rgba).ok()?;
                    Some(ClipPayload::Image { format: "png".into(), width, height, data })
                }
            }
        })();
        sink.answer_read(req_id, answer);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    pub(crate) enum Call {
        Local(String),
        Applied(AppliedMeta, String),
        Answer(u64, Option<String>),
    }

    #[derive(Default)]
    pub(crate) struct Fake(pub Mutex<Vec<Call>>);

    fn describe(p: &ClipPayload) -> String {
        match p {
            ClipPayload::Text { text } => format!("text:{text}"),
            ClipPayload::Image { width, height, .. } => format!("image:{width}x{height}"),
            ClipPayload::Unknown => "unknown".into(),
        }
    }

    impl LatestSink for Fake {
        fn set_local(&self, p: ClipPayload) {
            self.0.lock().unwrap().push(Call::Local(describe(&p)));
        }
        fn set_applied(&self, m: AppliedMeta, p: ClipPayload) {
            self.0.lock().unwrap().push(Call::Applied(m, describe(&p)));
        }
        fn answer_read(&self, id: u64, p: Option<ClipPayload>) {
            self.0.lock().unwrap().push(Call::Answer(id, p.as_ref().map(describe)));
        }
    }

    fn text(t: &str) -> ClipPayload {
        ClipPayload::Text { text: t.into() }
    }

    #[test]
    fn local_and_applied_record_the_clip() {
        let (cur, fake) = (Current::default(), Fake::default());
        cur.local(&fake, text("a"), &crate::clip::text_hash("a"));
        let p = text("b");
        let r = Received { from: "phone", source_instance: "inst", seq: 7, sensitive: false, payload: &p };
        cur.applied(&fake, r, &crate::clip::text_hash("b"));
        let meta = AppliedMeta { source: "phone".into(), source_instance: "inst".into(), source_seq: 7, age_ms: 0 };
        assert_eq!(*fake.0.lock().unwrap(), vec![Call::Local("text:a".into()), Call::Applied(meta, "text:b".into())]);
    }

    #[test]
    fn sensitive_received_content_is_not_recorded() {
        let (cur, fake) = (Current::default(), Fake::default());
        let p = text("secret");
        cur.applied(&fake, Received { from: "p", source_instance: "", seq: 1, sensitive: true, payload: &p }, "h");
        assert!(fake.0.lock().unwrap().is_empty());
        // Nothing recorded, so a read request is refused without reading.
        cur.read_requested(&fake, 1, &core_hash(&p), true, || panic!("must not read"));
        assert_eq!(fake.0.lock().unwrap().last(), Some(&Call::Answer(1, None)));
    }

    #[test]
    fn read_request_answers_only_the_same_clip() {
        let (cur, fake) = (Current::default(), Fake::default());
        let rgba = vec![10u8; 4 * 4 * 4];
        let img = Content::Image { width: 4, height: 4, rgba: rgba.clone() };
        let png = crate::clip::encode_png(4, 4, rgba).unwrap();
        let payload = ClipPayload::Image { format: "png".into(), width: 4, height: 4, data: png };
        let h = core_hash(&payload);
        cur.local(&fake, payload, &img.hash());

        cur.read_requested(&fake, 1, &h, true, || Some(img.clone()));
        cur.read_requested(&fake, 2, &h, true, || Some(Content::Text("changed".into())));
        cur.read_requested(&fake, 3, &h, false, || panic!("not allowed: must not read"));
        cur.read_requested(&fake, 4, "other-hash", true, || panic!("other clip: must not read"));
        cur.read_requested(&fake, 5, &h, true, || None);
        let calls = fake.0.lock().unwrap();
        assert_eq!(
            calls[1..],
            [
                Call::Answer(1, Some("image:4x4".into())),
                Call::Answer(2, None),
                Call::Answer(3, None),
                Call::Answer(4, None),
                Call::Answer(5, None),
            ]
        );
    }

    #[test]
    fn reset_forgets_the_clip() {
        let (cur, fake) = (Current::default(), Fake::default());
        let p = text("a");
        cur.local(&fake, p.clone(), &crate::clip::text_hash("a"));
        cur.reset();
        cur.read_requested(&fake, 9, &core_hash(&p), true, || panic!("must not read"));
        assert_eq!(fake.0.lock().unwrap()[1..], [Call::Answer(9, None)]);
    }

    /// v0.5.0 §8 end to end in one process: a real desktop node driven by
    /// [`Current`], a node acting as a phone dialing it over loopback. The
    /// phone pulls and fetches the desktop's copy; then an image over the
    /// 16 MiB in-memory limit goes through the clipboard read (here a fake
    /// read returning the same image).
    #[tokio::test(flavor = "multi_thread")]
    async fn phone_pulls_and_fetches_the_desktop_clip() {
        use localclip_core::{FetchResult, NodeConfig, NodeEvent};
        use std::time::{Duration, Instant};
        let cfg = |id: &str, platform: &str| NodeConfig {
            device_id: id.into(),
            device_name: id.into(),
            group_code: "385190".into(),
            listen_port: 0,
            blocked_device_ids: vec![],
            platform: Some(platform.into()),
            app_version: "test".into(),
            paused: false,
            dial_all: platform == "ios",
            discovery: localclip_core::DiscoveryMode::Builtin,
        };
        let (desk, mut desk_events) = Node::start(cfg("desk-e2e", "macos")).await.unwrap();
        let (phone, _pe) = Node::start(cfg("phone-e2e", "ios")).await.unwrap();
        phone.add_static_peer(([127, 0, 0, 1], desk.listen_port()).into());
        let cur = Current::default();

        // Small text: inline.
        cur.local(&*desk, text("copied on the desktop"), &crate::clip::text_hash("copied on the desktop"));
        let known = vec!["desk-e2e".to_string()];
        let pull = phone.foreground_pull(&known, Instant::now() + Duration::from_secs(10)).await;
        let c = pull.candidates.first().unwrap_or_else(|| panic!("no candidate: {pull:?}"));
        assert_eq!((c.summary.source.as_str(), c.summary.fetchable), ("desk-e2e", true));
        match phone.fetch_latest("desk-e2e", "desk-e2e", c.summary.source_seq, Duration::from_secs(5)).await {
            FetchResult::Ok { payload: ClipPayload::Text { text } } => assert_eq!(text, "copied on the desktop"),
            other => panic!("unexpected {other:?}"),
        }

        // Over 16 MiB: the desktop reads the clipboard to answer.
        let (w, h) = (2100u32, 2100u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        let mut x: u32 = 12345;
        for b in rgba.iter_mut() {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            *b = (x >> 16) as u8;
        }
        let img = Content::Image { width: w, height: h, rgba: rgba.clone() };
        let png = crate::clip::encode_png(w, h, rgba).unwrap();
        assert!(png.len() > localclip_core::latest::LATEST_INLINE_MAX, "test image must exceed the inline limit");
        cur.local(&*desk, ClipPayload::Image { format: "png".into(), width: w, height: h, data: png }, &img.hash());
        let pull = phone.foreground_pull(&known, Instant::now() + Duration::from_secs(10)).await;
        let c = pull.candidates.first().expect("image candidate").clone();
        assert_eq!((c.summary.kind.as_str(), c.summary.fetchable), ("image", true));
        let fetch = {
            let phone = phone.clone();
            tokio::spawn(async move {
                phone.fetch_latest("desk-e2e", "desk-e2e", c.summary.source_seq, Duration::from_secs(10)).await
            })
        };
        loop {
            match tokio::time::timeout(Duration::from_secs(10), desk_events.recv()).await {
                Ok(Some(NodeEvent::LatestReadRequested { req_id, hash })) => {
                    let t = Instant::now();
                    cur.read_requested(&*desk, req_id, &hash, true, || Some(img.clone()));
                    eprintln!("answer took {:?}", t.elapsed());
                    break;
                }
                Ok(Some(_)) => continue,
                other => panic!("no read request: {other:?}"),
            }
        }
        match fetch.await.unwrap() {
            FetchResult::Ok { payload: ClipPayload::Image { width, height, .. } } => assert_eq!((width, height), (w, h)),
            other => panic!("unexpected {:?}", std::mem::discriminant(&other)),
        }
        phone.shutdown().await.unwrap();
        desk.shutdown().await.unwrap();
    }
}

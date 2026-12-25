use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rand::{rngs::OsRng, RngCore};
use thiserror::Error;
use tokio::net::{TcpListener, TcpStream};
use serde::Serialize;
use tokio::sync::{mpsc, oneshot, watch, Mutex, Notify, RwLock};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::crypto::{self, GroupFingerprint, Psk};
use crate::discovery::{
    self, Advertisement, DiscoveryBackend, DiscoveryEvent, DiscoveryMode, ExternalPeer, LocalIdentity,
};
use crate::latest::{
    self, AppliedMeta, FetchMode, FetchResult, LatestCandidate, LatestEntry, PullResult, SendReport,
    HOST_READ_TIMEOUT, SEND_REPORT_WAIT,
};
use crate::protocol::{self, ClipPayload, DeviceId, FetchStatus, LatestSummary, LoopbackGuard, Message};
use crate::transport;

/// How often the writer task emits a heartbeat ping.
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);
/// `test-support` only: nodes started after [`test_support_disable_mdns`]
/// skip mDNS entirely and only use [`Node::add_static_peer`].
#[cfg(feature = "test-support")]
static TEST_NO_MDNS: AtomicBool = AtomicBool::new(false);

/// `test-support` only (never in release builds): nodes started from now on
/// in this process don't use mDNS. With loopback `--peer` dialing this keeps
/// one connection per pair, as on a runner without multicast.
#[cfg(feature = "test-support")]
pub fn test_support_disable_mdns() {
    TEST_NO_MDNS.store(true, Ordering::SeqCst);
}

/// Re-confirm incompatible devices' mDNS records every this many sweeps (15 s).
const INCOMPATIBLE_VERIFY_EVERY: u32 = 3;
/// If no message (including pings) arrives within this window, treat the
/// connection as dead and mark the peer offline.
const PEER_TIMEOUT: Duration = Duration::from_secs(15);
/// How often the reconnect sweep retries dialing known-but-disconnected peers.
const RECONNECT_INTERVAL: Duration = Duration::from_secs(5);
/// Bound on the nonce exchange, both ways. A peer that accepts (or connects)
/// and then says nothing would otherwise hold the dial slot, or an inbound
/// task, until the socket dies. A timeout counts as a failed dial.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// At most one "wrong handshake version" log line per remote IP per window.
const VERSION_MISMATCH_LOG_WINDOW: Duration = Duration::from_secs(60);
/// Upper bound for the waiting steps of [`Node::shutdown`] (plan §4.1).
const SHUTDOWN_WAIT: Duration = Duration::from_secs(3);
/// Extra grace after aborting tasks that ignored cancellation.
const ABORT_GRACE: Duration = Duration::from_secs(1);
/// Upper bound for [`Node::block_device`] waiting on the session to end.
const BLOCK_WAIT: Duration = Duration::from_secs(3);

/// What the embedder (CLI / GUI) needs to provide.
#[derive(Debug, Clone)]
pub struct NodeConfig {
    pub device_id: DeviceId,
    pub device_name: String,
    pub group_code: String,
    /// 0 = pick an ephemeral port.
    pub listen_port: u16,
    /// Device IDs to refuse syncing with (persisted "kicked" devices).
    pub blocked_device_ids: Vec<DeviceId>,
    /// Advertised platform (TXT `os`, `Hello.platform`). `None` picks it from
    /// the build target; the CLI passes `Some("cli")`.
    pub platform: Option<String>,
    /// Host app version, sent in `Hello` for display and logs only.
    pub app_version: String,
    /// Start paused (sync switch off): online, but nothing sent or applied.
    pub paused: bool,
    /// Dial every discovered same-group peer, whatever the device-id order
    /// (phones, v0.5.0 plan §4.3 / M12). Desktops leave it off.
    pub dial_all: bool,
    /// Built-in discovery (`dns_sd` on iOS, `mdns-sd` elsewhere) or results
    /// handed in by the host (plan §4.6 fallback).
    pub discovery: DiscoveryMode,
    /// Unit tests only: skip mDNS. Many daemons on one machine flood each
    /// other and make timing-based tests flaky; fake-peer tests don't need it.
    #[cfg(test)]
    pub(crate) test_no_mdns: bool,
}

/// Platform string for the current build target.
pub fn default_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "android") {
        "android"
    } else if cfg!(target_os = "ios") {
        "ios"
    } else {
        "linux"
    }
}

/// Information about a peer currently known to us.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PeerInfo {
    pub device_id: DeviceId,
    pub device_name: String,
    pub online: bool,
    /// From the peer's `Hello.platform` (may be empty).
    pub platform: String,
}

/// Events the [`Node`] emits to the embedder.
#[derive(Debug, Clone)]
pub enum NodeEvent {
    PeerOnline(PeerInfo),
    PeerOffline { device_id: DeviceId },
    /// A device of our group runs an incompatible protocol version. It is not
    /// synced with; the UI shows it with "Needs update". Emitted once per
    /// device until [`NodeEvent::PeerIncompatibleGone`].
    PeerIncompatible {
        device_id: Option<DeviceId>,
        device_name: Option<String>,
        version: u32,
    },
    /// A device previously reported as incompatible went away or came back
    /// compatible.
    PeerIncompatibleGone { device_id: DeviceId },
    /// A clipboard update arrived from a peer. The embedder should write this
    /// to the local clipboard.
    ClipReceived {
        from: DeviceId,
        from_name: String,
        /// Sender's clock; log only, never compare with the local clock (D25).
        timestamp_ms: u64,
        seq: u64,
        /// Hex SHA-256 of the payload bytes, as sent by the peer.
        content_hash: String,
        payload: ClipPayload,
        /// The source's `instance_id` for this copy (empty from v0.4.0).
        source_instance: String,
        /// One-off manual send of sensitive content (plan §5.5): write it,
        /// but don't store it, list it, log it or pass it on.
        sensitive: bool,
    },
    /// The system refused discovery (iOS local network permission denied,
    /// plan §4.6). Peers can't be found until the user allows it.
    DiscoveryDenied,
    /// A peer fetches the current clip, which is over the in-memory limit
    /// (plan §3.3 / §4.1): read the clipboard, check it still is the clip
    /// with this normalized hash, then call [`Node::answer_latest_read`]
    /// with `req_id` within 2 s.
    LatestReadRequested {
        req_id: u64,
        /// Hex content hash recorded for the current clip.
        hash: String,
    },
}

/// Why a broadcast was refused.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum BroadcastError {
    /// Images: `bytes` is the encoded image size and `limit` is
    /// [`protocol::MAX_IMAGE_BYTES`]. Text: `bytes` is the encrypted frame
    /// size it would need and `limit` is [`transport::MAX_FRAME_BYTES`].
    #[error("content too large to sync ({bytes} bytes, limit {limit})")]
    TooLarge { bytes: usize, limit: usize },
}

/// [`Node::shutdown`] could not confirm that everything stopped.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ShutdownError {
    #[error("mDNS did not stop cleanly: {0}")]
    Mdns(String),
    #[error("{0} background task(s) did not stop")]
    TasksStuck(usize),
}

/// Per-peer state held by the node.
struct PeerSlot {
    info: PeerInfo,
    /// Outgoing sender to the peer's writer task. `None` once the peer
    /// disconnects.
    outbox: Option<mpsc::UnboundedSender<Outgoing>>,
    /// The peer's `Hello.capabilities`.
    capabilities: Vec<String>,
    /// Identifies the run_peer_session that owns this slot. Stale sessions
    /// (e.g. dropped duplicate connections) must not touch a slot whose id has
    /// moved on, otherwise their cleanup wipes the live session's outbox.
    session_id: u64,
    /// The peer's `Hello.instance_id` for this session (plan D25).
    instance_id: String,
    /// The connection's id, equal on both ends (plan D36).
    conn_id: [u8; 32],
    /// Cancels this session's reader and writer (replacement by a newer
    /// session, or a kick).
    cancel: CancellationToken,
    /// Closes (sender dropped) once the session's reader and writer are done.
    done: watch::Receiver<()>,
}

/// A message queued for a peer's writer. `ack`, if set, learns whether the
/// frame reached the socket (v2 broadcasts, plan §4.4); dropping it unsent
/// means it didn't.
struct Outgoing {
    msg: Message,
    ack: Option<oneshot::Sender<bool>>,
}

impl Outgoing {
    fn plain(msg: Message) -> Self {
        Self { msg, ack: None }
    }
}

/// An outstanding `LatestRequest` / `LatestFetch` we sent.
struct Pending {
    /// Only an answer from this peer counts.
    peer: DeviceId,
    sent_at: Instant,
    tx: PendingTx,
}

enum PendingTx {
    /// For a foreground pull: (peer, item, round trip).
    Reply(mpsc::UnboundedSender<(DeviceId, Option<LatestSummary>, Duration)>),
    Content(oneshot::Sender<(FetchStatus, Option<ClipPayload>)>),
}

fn has_cap(caps: &[String], cap: &str) -> bool {
    caps.iter().any(|c| c == cap)
}

/// A same-group device that speaks another protocol version.
#[derive(Debug, Clone, PartialEq)]
struct IncompatiblePeer {
    device_name: Option<String>,
    version: u32,
}

/// Addresses at which a peer was last seen advertising over mDNS.
#[derive(Debug, Clone)]
struct PeerAddr {
    addrs: Vec<IpAddr>,
    port: u16,
}

/// The handle the embedder owns. Background tasks (listener, mDNS
/// discovery, reconnect sweep, dials, one session per peer) hold the shared
/// [`Inner`], not this handle, so dropping the last `Node` without calling
/// [`Node::shutdown`] still cancels everything (best effort, no waiting).
pub struct Node {
    pub device_id: DeviceId,
    pub device_name: String,
    inner: Arc<Inner>,
}

struct Inner {
    device_id: DeviceId,
    device_name: String,
    platform: String,
    app_version: String,
    /// Random per `start`, sent as `Hello.instance_id` (plan D25).
    instance_id: String,
    psk: Psk,
    group_fp: GroupFingerprint,
    listen_port: u16,

    seq: AtomicU64,
    loopback: Mutex<LoopbackGuard>,
    peers: RwLock<HashMap<DeviceId, PeerSlot>>,
    /// Last-known address per discovered peer, used by the reconnect sweep so
    /// we keep retrying even if mDNS doesn't re-resolve.
    discovered: RwLock<HashMap<DeviceId, PeerAddr>>,
    /// Device IDs we refuse to sync with ("kicked").
    blocklist: RwLock<HashSet<DeviceId>>,
    /// Same-group devices on another protocol version, tracked from
    /// discovery records / rejected Hellos (plan §4.4).
    incompatible: RwLock<HashMap<DeviceId, IncompatiblePeer>>,
    /// Last "wrong handshake version" log time per remote IP.
    version_mismatch_log: std::sync::Mutex<HashMap<IpAddr, Instant>>,
    /// Monotonic id handed to each peer session so duplicate-connection
    /// cleanup can tell whether it still owns the slot.
    next_session_id: AtomicU64,
    /// Peers with a dial task running, from `maybe_dial` until the dial and
    /// the session it opened end (plan D36 ①). Removed by [`DialGuard`].
    dialing: std::sync::Mutex<HashSet<DeviceId>>,
    /// Sync switch off: nothing is sent, received clips are dropped.
    paused: AtomicBool,
    /// [`NodeConfig::dial_all`].
    dial_all: bool,
    /// How the current clip is offered when over the in-memory limit:
    /// re-read by the host (desktop) or not at all (phone), plan §3.3.
    large_latest: FetchMode,
    /// The current clip (plan §3.3). `None` until the host reports one.
    latest: std::sync::Mutex<Option<LatestEntry>>,
    /// Hash and seq of the last local broadcast, so `set_latest_local` and
    /// the broadcast of the same copy share one seq whatever their order.
    last_local_sent: std::sync::Mutex<Option<(String, u64)>>,
    /// Our outstanding latest requests by `req_id`.
    pending: std::sync::Mutex<HashMap<u64, Pending>>,
    next_req_id: AtomicU64,
    /// Host reads in progress for `LatestFetch` ([`NodeEvent::LatestReadRequested`]).
    host_reads: std::sync::Mutex<HashMap<u64, oneshot::Sender<Option<ClipPayload>>>>,
    next_read_id: AtomicU64,
    /// Woken whenever a session registers (foreground pull asks new peers).
    peers_changed: Notify,
    /// `test-support` only: loopback peers dialed by address, skipping mDNS
    /// (CI runners without multicast). Value: a dial/session is running.
    #[cfg(feature = "test-support")]
    static_peers: std::sync::Mutex<HashMap<SocketAddr, bool>>,

    /// Cancels every background task (shutdown / drop).
    cancel: CancellationToken,
    /// Every background task. `None` once shutdown has taken it.
    tasks: std::sync::Mutex<Option<JoinSet<()>>>,
    /// mDNS daemon, registration and browse thread. `None` after shutdown.
    discovery: std::sync::Mutex<Option<Box<dyn DiscoveryBackend>>>,
    /// Who we are on the network (filtering, our TXT record).
    identity: LocalIdentity,
    /// [`DiscoveryMode::External`] only: feeds host results into the
    /// discovery loop.
    external_tx: Option<mpsc::UnboundedSender<DiscoveryEvent>>,
    /// Event channel to the embedder; dropped (closing the channel) at the
    /// end of shutdown so no event of this node arrives afterwards.
    events_tx: std::sync::Mutex<Option<mpsc::UnboundedSender<NodeEvent>>>,
    shut_down: AtomicBool,
    /// Unit tests only: received clips dropped because of the pause.
    #[cfg(test)]
    paused_drops: AtomicU64,
}

impl Node {
    /// Start the node. Spawns background tasks; returns an Arc to the node
    /// plus the event receiver. A failed start leaves nothing running.
    pub async fn start(
        cfg: NodeConfig,
    ) -> anyhow::Result<(Arc<Self>, mpsc::UnboundedReceiver<NodeEvent>)> {
        let psk = crypto::derive_psk(&cfg.group_code)?;
        let group_fp = crypto::group_fingerprint(&psk);

        // Try the requested (persisted) port first so the address peers
        // remember stays valid across restarts; fall back to an ephemeral port
        // if it's taken.
        let listener = match TcpListener::bind(("0.0.0.0", cfg.listen_port)).await {
            Ok(l) => l,
            Err(e) if cfg.listen_port != 0 => {
                warn!(port = cfg.listen_port, error = %e, "preferred port unavailable; using ephemeral");
                TcpListener::bind(("0.0.0.0", 0)).await?
            }
            Err(e) => return Err(e.into()),
        };
        let actual_port = listener.local_addr()?.port();
        let platform = cfg.platform.clone().unwrap_or_else(|| default_platform().to_string());

        // Start discovery before spawning anything, so a failure here leaves
        // no half-started tasks (the listener is simply dropped).
        #[allow(unused_mut)]
        let mut use_mdns = true;
        #[cfg(test)]
        {
            use_mdns &= !cfg.test_no_mdns;
        }
        #[cfg(feature = "test-support")]
        {
            use_mdns &= !TEST_NO_MDNS.load(Ordering::SeqCst);
        }
        let identity = LocalIdentity::new(&cfg.device_id, &cfg.device_name, &platform, &group_fp, actual_port);
        let mut external_tx = None;
        let (discovery_handle, mut discovery_rx) = match cfg.discovery {
            DiscoveryMode::Builtin if use_mdns => {
                let (h, rx) = discovery::start_builtin(identity.clone())?;
                (Some(h), rx)
            }
            DiscoveryMode::Builtin => (None, mpsc::unbounded_channel().1),
            DiscoveryMode::External => {
                let (tx, rx) = mpsc::unbounded_channel();
                external_tx = Some(tx);
                (Some(Box::new(discovery::ExternalBackend) as Box<dyn DiscoveryBackend>), rx)
            }
        };

        let (events_tx, events_rx) = mpsc::unbounded_channel();
        let is_phone = platform == "ios" || platform == "android";
        let mut instance = [0u8; 8];
        OsRng.fill_bytes(&mut instance);

        let inner = Arc::new(Inner {
            device_id: cfg.device_id.clone(),
            device_name: cfg.device_name.clone(),
            platform,
            app_version: cfg.app_version.clone(),
            instance_id: hex::encode(instance),
            psk,
            group_fp,
            listen_port: actual_port,
            seq: AtomicU64::new(unix_ms_seq_start()),
            loopback: Mutex::new(LoopbackGuard::new()),
            peers: RwLock::new(HashMap::new()),
            discovered: RwLock::new(HashMap::new()),
            blocklist: RwLock::new(cfg.blocked_device_ids.iter().cloned().collect()),
            incompatible: RwLock::new(HashMap::new()),
            version_mismatch_log: std::sync::Mutex::new(HashMap::new()),
            next_session_id: AtomicU64::new(1),
            dialing: std::sync::Mutex::new(HashSet::new()),
            paused: AtomicBool::new(cfg.paused),
            dial_all: cfg.dial_all,
            large_latest: if is_phone {
                FetchMode::None
            } else {
                FetchMode::HostRead
            },
            latest: std::sync::Mutex::new(None),
            last_local_sent: std::sync::Mutex::new(None),
            pending: std::sync::Mutex::new(HashMap::new()),
            next_req_id: AtomicU64::new(1),
            host_reads: std::sync::Mutex::new(HashMap::new()),
            next_read_id: AtomicU64::new(1),
            peers_changed: Notify::new(),
            cancel: CancellationToken::new(),
            tasks: std::sync::Mutex::new(Some(JoinSet::new())),
            discovery: std::sync::Mutex::new(discovery_handle),
            identity,
            external_tx,
            events_tx: std::sync::Mutex::new(Some(events_tx)),
            shut_down: AtomicBool::new(false),
            #[cfg(feature = "test-support")]
            static_peers: std::sync::Mutex::new(HashMap::new()),
            #[cfg(test)]
            paused_drops: AtomicU64::new(0),
        });

        info!(
            device_id = %inner.device_id,
            device_name = %inner.device_name,
            port = actual_port,
            // Never the group fingerprint, not even part of it: it is a
            // public function of the 6-digit code, so it narrows the code
            // down. The random instance id tells node runs apart instead.
            instance = %inner.instance_id,
            paused = cfg.paused,
            "node starting"
        );

        // Accept loop. The listener lives inside this task, so cancelling
        // it closes the socket and frees the port.
        {
            let node = inner.clone();
            inner.spawn(async move {
                loop {
                    match listener.accept().await {
                        Ok((stream, peer_addr)) => {
                            debug!(%peer_addr, "incoming connection");
                            let n = node.clone();
                            node.spawn(async move {
                                if let Err(e) = n.handle_inbound(stream, peer_addr).await {
                                    warn!(error = %e, "inbound connection failed");
                                }
                            });
                        }
                        Err(e) => {
                            warn!(error = %e, "accept failed");
                        }
                    }
                }
            });
        }

        // Discovery events.
        {
            let node = inner.clone();
            inner.spawn(async move {
                while let Some(evt) = discovery_rx.recv().await {
                    match evt {
                        DiscoveryEvent::Found(peer) => {
                            debug!(?peer, "discovery: peer found");
                            // Found only carries same-version peers: if this
                            // device was flagged incompatible, it upgraded.
                            node.clear_incompatible(&peer.device_id).await;
                            // Remember all addresses so the reconnect sweep can keep
                            // retrying even if mDNS doesn't re-resolve.
                            let addr = PeerAddr { addrs: peer.addrs, port: peer.port };
                            node.discovered
                                .write()
                                .await
                                .insert(peer.device_id.clone(), addr.clone());
                            node.clone().maybe_dial(peer.device_id, addr).await;
                        }
                        DiscoveryEvent::Lost { device_id } => {
                            // mdns-sd fires this whenever its record cache
                            // expires, which happens constantly even when the
                            // peer is still up and reachable. The authoritative
                            // liveness signal is our app-level heartbeat. So
                            // ignore Lost: keep the discovered address (so the
                            // reconnect sweep can still dial) and let the
                            // heartbeat timeout (or TCP EOF) decide offline.
                            debug!(%device_id, "discovery: mdns service removed (ignored; heartbeat is authoritative)");
                            // The upgrade notice, however, follows the record.
                            node.clear_incompatible(&device_id).await;
                        }
                        DiscoveryEvent::Denied => {
                            warn!("discovery: denied by the system (local network permission)");
                            node.emit(NodeEvent::DiscoveryDenied);
                        }
                        DiscoveryEvent::Incompatible { device_id, device_name, version } => {
                            debug!(%device_id, version, "discovery: incompatible protocol version; not dialing");
                            node.discovered.write().await.remove(&device_id);
                            node.note_incompatible(device_id, Some(device_name), version).await;
                        }
                    }
                }
            });
        }

        // Reconnect sweep: periodically redial known peers we aren't connected
        // to. This is what makes the mesh self-heal after a transient drop or a
        // failed initial dial (e.g. the wrong network interface answered first).
        {
            let node = inner.clone();
            inner.spawn(async move {
                let mut tick = tokio::time::interval(RECONNECT_INTERVAL);
                tick.tick().await; // consume the immediate first tick
                let mut n: u32 = 0;
                loop {
                    tick.tick().await;
                    n = n.wrapping_add(1);
                    // Incompatible devices are never connected, so nothing but
                    // their mDNS record says they're still around. Re-confirm
                    // it now and then, so the upgrade notice goes away soon
                    // after such a device leaves (§3.1).
                    if n % INCOMPATIBLE_VERIFY_EVERY == 0 {
                        let ids: Vec<DeviceId> = node.incompatible.read().await.keys().cloned().collect();
                        if let Some(d) = node.discovery.lock().unwrap().as_ref() {
                            for id in &ids {
                                d.verify(id);
                            }
                        }
                    }
                    let candidates: Vec<(DeviceId, PeerAddr)> = {
                        let discovered = node.discovered.read().await;
                        let peers = node.peers.read().await;
                        discovered
                            .iter()
                            .filter(|(id, _)| {
                                // Only redial peers we have no live connection to.
                                peers.get(*id).map(|s| s.outbox.is_none()).unwrap_or(true)
                            })
                            .map(|(id, a)| (id.clone(), a.clone()))
                            .collect()
                    };
                    for (id, a) in candidates {
                        node.clone().maybe_dial(id, a).await;
                    }
                    #[cfg(feature = "test-support")]
                    node.clone().dial_static_peers();
                }
            });
        }

        let node = Arc::new(Node {
            device_id: cfg.device_id,
            device_name: cfg.device_name,
            inner,
        });
        Ok((node, events_rx))
    }

    /// Broadcast a clipboard text update originating locally.
    /// `Ok(())` without sending when paused or when the same content was just
    /// seen (loopback suppression).
    pub async fn broadcast_text(&self, text: String) -> Result<(), BroadcastError> {
        self.inner.broadcast_text(text).await
    }

    /// Broadcast an image clipboard update originating locally. `data` should
    /// already be encoded in `format` (e.g. PNG bytes). Over
    /// [`protocol::MAX_IMAGE_BYTES`] returns [`BroadcastError::TooLarge`].
    pub async fn broadcast_image(
        &self,
        format: String,
        width: u32,
        height: u32,
        data: Vec<u8>,
    ) -> Result<(), BroadcastError> {
        self.inner.broadcast_image(format, width, height, data).await
    }

    /// Like [`Node::broadcast_text`], but waits up to 2 s for the frames to
    /// reach the sockets and reports per-session results (plan §4.4).
    /// `sensitive`: one-off manual send of sensitive content (plan §5.5),
    /// only to peers announcing `sensitive`; it never becomes the current
    /// clip. All zeros when paused or suppressed as a loopback.
    pub async fn broadcast_text_v2(&self, text: String, sensitive: bool) -> Result<SendReport, BroadcastError> {
        self.inner.broadcast(ClipPayload::Text { text }, sensitive, true).await
    }

    /// Image counterpart of [`Node::broadcast_text_v2`].
    pub async fn broadcast_image_v2(
        &self,
        format: String,
        width: u32,
        height: u32,
        data: Vec<u8>,
        sensitive: bool,
    ) -> Result<SendReport, BroadcastError> {
        self.inner.broadcast(ClipPayload::Image { format, width, height, data }, sensitive, true).await
    }

    /// The host saw a local copy (plan §4.1): make it the current clip, with
    /// this device as source and now as the copy time. Call it for every
    /// local copy, also with nobody online. Not for sensitive content, the
    /// host's own writes or read-backs of applied content (D27).
    pub fn set_latest_local(&self, payload: ClipPayload) {
        if matches!(payload, ClipPayload::Unknown) {
            return;
        }
        let inner = &self.inner;
        let hash = hex::encode(latest::payload_hash(&payload));
        let seq = inner.local_seq_for(&hash);
        let mut cur = inner.latest.lock().unwrap();
        if let Some(e) = cur.as_ref() {
            if e.source == inner.device_id && e.source_instance == inner.instance_id && e.source_seq == seq {
                return; // already the current clip; keep its copy time
            }
        }
        *cur = Some(LatestEntry::new(
            inner.device_id.clone(),
            inner.instance_id.clone(),
            seq,
            payload,
            Instant::now(),
            inner.large_latest,
        ));
    }

    /// Remote content was written to the local clipboard (plan §4.1): make it
    /// the current clip, keeping the original source, version and copy time.
    /// Not for sensitive content.
    pub fn set_latest_applied(&self, meta: AppliedMeta, payload: ClipPayload) {
        if matches!(payload, ClipPayload::Unknown) {
            return;
        }
        let now = Instant::now();
        let copied_at = now.checked_sub(Duration::from_millis(meta.age_ms)).unwrap_or(now);
        *self.inner.latest.lock().unwrap() = Some(LatestEntry::new(
            meta.source,
            meta.source_instance,
            meta.source_seq,
            payload,
            copied_at,
            self.inner.large_latest,
        ));
    }

    /// Forget the current clip (group switch, pause; plan §4.1).
    pub fn invalidate_latest(&self) {
        *self.inner.latest.lock().unwrap() = None;
    }

    /// Answer a [`NodeEvent::LatestReadRequested`]: `Some` with the clipboard
    /// content if it still is that clip, `None` if not or unreadable.
    pub fn answer_latest_read(&self, req_id: u64, payload: Option<ClipPayload>) {
        if let Some(tx) = self.inner.host_reads.lock().unwrap().remove(&req_id) {
            let _ = tx.send(payload);
        }
    }

    /// One foreground pull (plan §4.2). Every peer announcing `latest` gets
    /// a `LatestRequest` as soon as it is online, including peers that come
    /// online during the pull. Ends when every device in `known` answered
    /// (online v0.4.0 devices count as answered), or, with `known` empty,
    /// at the first answer; at the latest at `deadline`. Metadata only.
    pub async fn foreground_pull(&self, known: &[DeviceId], deadline: Instant) -> PullResult {
        self.inner.foreground_pull(known, deadline).await
    }

    /// Fetch the content of the clip `(source, source_seq)` from `from`,
    /// waiting at most `timeout` (plan §4.2). The answerer replies `gone` if
    /// its current clip changed meanwhile.
    pub async fn fetch_latest(&self, from: &str, source: &str, source_seq: u64, timeout: Duration) -> FetchResult {
        self.inner.fetch_latest(from, source, source_seq, timeout).await
    }

    /// [`DiscoveryMode::External`]: the host found a `_localclip._tcp`
    /// service. It goes through the same filtering (own record, group,
    /// version) and handling as built-in discovery. Ignored in built-in mode.
    pub fn external_peer_found(&self, peer: ExternalPeer) {
        let Some(tx) = &self.inner.external_tx else { return };
        let txt = |k: &str| peer.txt.get(k).cloned();
        if let Some(evt) = discovery::classify(&self.inner.identity, &txt, peer.addrs.clone(), peer.port) {
            let _ = tx.send(evt);
        }
    }

    /// [`DiscoveryMode::External`]: the host lost the service of `device_id`.
    pub fn external_peer_lost(&self, device_id: &str) {
        if let Some(tx) = &self.inner.external_tx {
            let _ = tx.send(DiscoveryEvent::Lost { device_id: device_id.to_string() });
        }
    }

    /// What a host-side advertiser registers in [`DiscoveryMode::External`].
    pub fn advertisement(&self) -> Advertisement {
        let me = &self.inner.identity;
        Advertisement {
            instance_name: me.device_id.clone(),
            service_type: discovery::SERVICE_TYPE_DNSSD.to_string(),
            port: me.listen_port,
            txt: me.txt(),
        }
    }

    /// Pause / resume syncing (plan §4.2). While paused the node stays online
    /// and keeps heart-beating, but sends nothing (queued clips included) and
    /// drops received clips. Resuming does not replay anything.
    pub fn set_paused(&self, paused: bool) {
        self.inner.paused.store(paused, Ordering::SeqCst);
        info!(paused, "sync paused state changed");
    }

    pub fn is_paused(&self) -> bool {
        self.inner.paused.load(Ordering::SeqCst)
    }

    /// Kick a device: refuse future connections, stop dialing it and close
    /// any live session. Returns only after that session's reader and writer
    /// have ended and its outbox is dropped, so nothing more is sent to or
    /// applied from it afterwards.
    pub async fn block_device(&self, device_id: &str) {
        self.inner.block_device(device_id).await
    }

    /// `test-support` only (never in release builds): dial `addr` directly
    /// now and on every reconnect sweep, without mDNS. For CI runners where
    /// multicast discovery doesn't work (plan §9 TC).
    #[cfg(feature = "test-support")]
    pub fn add_static_peer(&self, addr: SocketAddr) {
        self.inner.static_peers.lock().unwrap().insert(addr, false);
        self.inner.clone().dial_static_peers();
    }

    /// Reverse [`Node::block_device`]. The peer may reconnect on the next sweep.
    pub async fn unblock_device(&self, device_id: &str) {
        self.inner.blocklist.write().await.remove(device_id);
        info!(%device_id, "device unblocked");
    }

    /// The TCP port we're actually listening on (may differ from the requested
    /// port if it was taken). The host should persist this and reuse it.
    pub fn listen_port(&self) -> u16 {
        self.inner.listen_port
    }

    /// Snapshot of all currently-known peers (online or offline).
    pub async fn peers(&self) -> Vec<PeerInfo> {
        self.inner
            .peers
            .read()
            .await
            .values()
            .map(|p| p.info.clone())
            .collect()
    }

    /// Stop the node (plan §4.1): cancel every task, close the listener,
    /// unregister the mDNS service and stop the daemon, join the browse
    /// thread, wait for all tasks, then close the event channel.
    ///
    /// On `Ok` the port is free, the mDNS registration is gone and no further
    /// event of this node will be delivered. On `Err` the host must treat the
    /// node as not cleanly stopped (and abandon a group switch). Idempotent.
    pub async fn shutdown(&self) -> Result<(), ShutdownError> {
        self.inner.shutdown().await
    }
}

impl Drop for Node {
    /// Fallback for hosts that drop the node without `shutdown`: cancel and
    /// abort everything immediately, don't wait.
    fn drop(&mut self) {
        if self.inner.shut_down.swap(true, Ordering::SeqCst) {
            return;
        }
        self.inner.cancel.cancel();
        if let Some(mut tasks) = self.inner.tasks.lock().unwrap().take() {
            tasks.abort_all();
        }
        drop(self.inner.discovery.lock().unwrap().take());
        self.inner.events_tx.lock().unwrap().take();
    }
}

impl Inner {
    /// Spawn a tracked background task that ends when the node is cancelled.
    /// After shutdown has started, the future is dropped instead.
    fn spawn<F>(&self, fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let mut guard = self.tasks.lock().unwrap();
        let Some(tasks) = guard.as_mut() else { return };
        // Reap finished tasks so short-lived dials don't accumulate.
        while tasks.try_join_next().is_some() {}
        let cancel = self.cancel.clone();
        tasks.spawn(async move {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {}
                _ = fut => {}
            }
        });
    }

    fn emit(&self, evt: NodeEvent) {
        if let Some(tx) = self.events_tx.lock().unwrap().as_ref() {
            let _ = tx.send(evt);
        }
    }

    fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    async fn shutdown(&self) -> Result<(), ShutdownError> {
        if self.shut_down.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        info!("node shutting down");
        // 1–2. Cancel every task; the accept task drops the listener.
        self.cancel.cancel();
        let deadline = tokio::time::Instant::now() + SHUTDOWN_WAIT;

        // 3–5. mDNS: unregister (with receipt), stop daemon, join browse thread.
        let mut result = Ok(());
        let handle = self.discovery.lock().unwrap().take();
        if let Some(handle) = handle {
            if let Err(e) = handle.shutdown(deadline).await {
                warn!(error = %e, "mDNS shutdown incomplete");
                result = Err(ShutdownError::Mdns(e));
            }
        }

        // 6. Wait for all tasks; abort stragglers after the deadline.
        let tasks = self.tasks.lock().unwrap().take();
        if let Some(mut tasks) = tasks {
            loop {
                match tokio::time::timeout_at(deadline, tasks.join_next()).await {
                    Ok(Some(_)) => continue,
                    Ok(None) => break,
                    Err(_) => {
                        warn!(remaining = tasks.len(), "tasks still running after shutdown deadline; aborting");
                        tasks.abort_all();
                        let grace = tokio::time::Instant::now() + ABORT_GRACE;
                        while let Ok(Some(_)) = tokio::time::timeout_at(grace, tasks.join_next()).await {}
                        if !tasks.is_empty() && result.is_ok() {
                            result = Err(ShutdownError::TasksStuck(tasks.len()));
                        }
                        break;
                    }
                }
            }
        }

        // 7. Close the event channel and forget peers.
        self.events_tx.lock().unwrap().take();
        self.peers.write().await.clear();
        match &result {
            Ok(()) => info!("node stopped"),
            Err(e) => warn!(error = %e, "node stop could not be confirmed"),
        }
        result
    }

    /// Dial a peer if we're the designated initiator (smaller device_id), the
    /// peer isn't blocked, and we don't already have a live connection.
    async fn maybe_dial(self: Arc<Self>, peer_id: DeviceId, addr: PeerAddr) {
        // Tie-break: only the lexicographically smaller id initiates, so we
        // don't form two crossed connections. Phones (`dial_all`) always
        // dial; a crossed duplicate is resolved by the D36 rule (plan §4.3).
        if peer_id == self.device_id || (!self.dial_all && self.device_id >= peer_id) {
            return;
        }
        if self.blocklist.read().await.contains(&peer_id) {
            return;
        }
        if let Some(slot) = self.peers.read().await.get(&peer_id) {
            if slot.outbox.is_some() {
                return; // already connected
            }
        }
        // One dial task per peer (plan D36 ①): a second Found or a reconnect
        // sweep while the first dial is still connecting or waiting for the
        // Hello must not open a second connection.
        if !self.dialing.lock().unwrap().insert(peer_id.clone()) {
            return;
        }
        let guard = DialGuard { node: self.clone(), peer_id: peer_id.clone() };
        let node = self.clone();
        self.spawn(async move {
            let _guard = guard;
            if let Err(e) = node.dial_any(&peer_id, &addr).await {
                debug!(error = %e, %peer_id, "all dial attempts failed (will retry)");
            }
        });
    }

    /// Try each advertised address until one connects and completes a session.
    /// Skips IPv6 link-local addresses (fe80::), which need a scope id we don't
    /// have and would just fail slowly.
    async fn dial_any(self: Arc<Self>, peer_id: &str, addr: &PeerAddr) -> anyhow::Result<()> {
        let mut candidates: Vec<&IpAddr> = addr
            .addrs
            .iter()
            .filter(|ip| match ip {
                IpAddr::V6(v6) => !v6.is_unicast_link_local() && !v6.is_loopback(),
                IpAddr::V4(_) => true,
            })
            .collect();
        // Prefer IPv4 first — most LANs route it without surprises.
        candidates.sort_by_key(|ip| matches!(ip, IpAddr::V6(_)));

        if candidates.is_empty() {
            anyhow::bail!("no routable addresses for {peer_id}");
        }
        let mut last_err: Option<anyhow::Error> = None;
        for ip in candidates {
            // Bail early if a parallel attempt already connected us.
            if let Some(slot) = self.peers.read().await.get(peer_id) {
                if slot.outbox.is_some() {
                    return Ok(());
                }
            }
            match self.clone().dial(&ip.to_string(), addr.port).await {
                Ok(()) => return Ok(()),
                Err(e) => {
                    debug!(error = %e, %peer_id, %ip, "dial attempt failed");
                    last_err = Some(e);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("no addresses tried")))
    }

    async fn broadcast_text(&self, text: String) -> Result<(), BroadcastError> {
        self.broadcast(ClipPayload::Text { text }, false, false).await.map(|_| ())
    }

    async fn broadcast_image(
        &self,
        format: String,
        width: u32,
        height: u32,
        data: Vec<u8>,
    ) -> Result<(), BroadcastError> {
        self.broadcast(ClipPayload::Image { format, width, height, data }, false, false).await.map(|_| ())
    }

    /// Send a local clip to every online peer. `wait`: collect a
    /// [`SendReport`] (up to [`SEND_REPORT_WAIT`]); otherwise fire and forget
    /// and return an empty report.
    async fn broadcast(&self, payload: ClipPayload, sensitive: bool, wait: bool) -> Result<SendReport, BroadcastError> {
        if let ClipPayload::Image { data, .. } = &payload {
            if data.len() > protocol::MAX_IMAGE_BYTES {
                warn!(bytes = data.len(), "image exceeds size cap; not broadcasting");
                return Err(BroadcastError::TooLarge { bytes: data.len(), limit: protocol::MAX_IMAGE_BYTES });
            }
        }
        if self.is_paused() {
            debug!("paused; not broadcasting");
            return Ok(SendReport::default());
        }
        let hash = latest::payload_hash(&payload);
        let hash_hex = hex::encode(hash);
        // A sensitive send is not a copy anyone can fetch later: own seq.
        let seq = if sensitive { self.seq.fetch_add(1, Ordering::Relaxed) } else { self.local_seq_for(&hash_hex) };
        let is_text = matches!(payload, ClipPayload::Text { .. });
        let msg = Message::ClipUpdate {
            source: self.device_id.clone(),
            seq,
            timestamp_ms: protocol::unix_ms(),
            content_hash: hash_hex.clone(),
            payload,
            sensitive,
            source_instance: self.instance_id.clone(),
        };
        if is_text {
            // Text has no size cap of its own; the frame cap applies. Refuse
            // up front instead of failing (and dropping the session) in the writer.
            let frame = json_len(&msg).saturating_add(transport::FRAME_OVERHEAD);
            if frame > transport::MAX_FRAME_BYTES {
                warn!(frame_bytes = frame, "text exceeds frame cap; not broadcasting");
                return Err(BroadcastError::TooLarge { bytes: frame, limit: transport::MAX_FRAME_BYTES });
            }
        }
        {
            let mut guard = self.loopback.lock().await;
            if guard.was_recent(&hash) {
                debug!("suppressing duplicate / loopback");
                return Ok(SendReport::default());
            }
            guard.remember(hash);
        }
        if !sensitive {
            *self.last_local_sent.lock().unwrap() = Some((hash_hex, seq));
        }
        Ok(self.send_to_all(msg, sensitive, wait).await)
    }

    /// Seq for a local copy with this content hash: the one already used by
    /// the current clip or the last broadcast of the same copy, else a new one.
    fn local_seq_for(&self, hash: &str) -> u64 {
        if let Some(e) = self.latest.lock().unwrap().as_ref() {
            if e.source == self.device_id && e.source_instance == self.instance_id && e.hash == hash {
                return e.source_seq;
            }
        }
        if let Some((h, seq)) = self.last_local_sent.lock().unwrap().as_ref() {
            if h == hash {
                return *seq;
            }
        }
        self.seq.fetch_add(1, Ordering::Relaxed)
    }

    async fn block_device(&self, device_id: &str) {
        // Blocklist first: a session registering concurrently re-checks it
        // under the peers lock, so it can't slip in after this point.
        self.blocklist.write().await.insert(device_id.to_string());
        // Keep the discovered address: the blocklist check in `maybe_dial`
        // prevents dialing while blocked, and retaining it lets us reconnect
        // immediately after `unblock_device` without waiting for mDNS.
        let slot = self.peers.write().await.remove(device_id);
        if let Some(slot) = slot {
            let was_online = slot.info.online;
            slot.cancel.cancel();
            drop(slot.outbox);
            let mut done = slot.done;
            let wait = async { while done.changed().await.is_ok() {} };
            if tokio::time::timeout(BLOCK_WAIT, wait).await.is_err() {
                warn!(%device_id, "kicked session did not end in time");
            }
            if was_online {
                self.emit(NodeEvent::PeerOffline { device_id: device_id.to_string() });
            }
        }
        info!(%device_id, "device blocked (kicked)");
    }

    async fn send_to_all(&self, msg: Message, sensitive_only: bool, wait: bool) -> SendReport {
        let mut report = SendReport::default();
        let mut acks = Vec::new();
        {
            let peers = self.peers.read().await;
            for slot in peers.values() {
                let Some(tx) = &slot.outbox else { continue };
                if sensitive_only && !has_cap(&slot.capabilities, protocol::CAP_SENSITIVE) {
                    report.skipped_no_cap += 1;
                    continue;
                }
                let (ack, rx) = if wait {
                    let (a, r) = oneshot::channel();
                    (Some(a), Some(r))
                } else {
                    (None, None)
                };
                if tx.send(Outgoing { msg: msg.clone(), ack }).is_err() {
                    report.failed += 1;
                    continue;
                }
                acks.extend(rx);
            }
        }
        let deadline = tokio::time::Instant::now() + SEND_REPORT_WAIT;
        for rx in acks {
            match tokio::time::timeout_at(deadline, rx).await {
                Ok(Ok(true)) => report.written += 1,
                Ok(_) => report.failed += 1,
                Err(_) => report.queued_only += 1,
            }
        }
        report
    }

    /// Our current clip as a `LatestReply` item; `None` while paused.
    fn current_summary(&self) -> Option<LatestSummary> {
        if self.is_paused() {
            return None;
        }
        self.latest.lock().unwrap().as_ref().map(|e| e.summary(Instant::now()))
    }

    /// Answer a peer's `LatestFetch` on `out` (plan §3.1 / §3.3).
    fn answer_fetch(
        self: &Arc<Self>,
        req_id: u64,
        source: DeviceId,
        source_seq: u64,
        out: mpsc::UnboundedSender<Outgoing>,
    ) {
        let reply = move |result: FetchStatus, payload: Option<ClipPayload>| {
            let _ = out.send(Outgoing::plain(Message::LatestContent { req_id, result, payload }));
        };
        if self.is_paused() {
            return reply(FetchStatus::Unavailable, None);
        }
        let entry = self.latest.lock().unwrap().clone();
        let Some(entry) = entry.filter(|e| e.same_version(&source, source_seq)) else {
            return reply(FetchStatus::Gone, None);
        };
        match entry.fetch {
            FetchMode::Inline => {
                let payload = entry.payload.as_deref().cloned();
                reply(FetchStatus::Ok, payload)
            }
            FetchMode::None => reply(FetchStatus::Unavailable, None),
            FetchMode::HostRead => {
                let read_id = self.next_read_id.fetch_add(1, Ordering::Relaxed);
                let (tx, rx) = oneshot::channel();
                self.host_reads.lock().unwrap().insert(read_id, tx);
                self.emit(NodeEvent::LatestReadRequested { req_id: read_id, hash: entry.hash.clone() });
                let node = self.clone();
                self.spawn(async move {
                    let got = tokio::time::timeout(HOST_READ_TIMEOUT, rx).await;
                    node.host_reads.lock().unwrap().remove(&read_id);
                    match got {
                        Ok(Ok(Some(payload))) => {
                            let still = node
                                .latest
                                .lock()
                                .unwrap()
                                .as_ref()
                                .is_some_and(|e| e.same_version(&source, source_seq));
                            if !still {
                                reply(FetchStatus::Gone, None)
                            } else if payload.raw_len() > protocol::MAX_IMAGE_BYTES {
                                reply(FetchStatus::TooLarge, None)
                            } else {
                                reply(FetchStatus::Ok, Some(payload))
                            }
                        }
                        _ => reply(FetchStatus::Unavailable, None),
                    }
                });
            }
        }
    }

    /// Hand an answer to the request that is waiting for it. Answers with an
    /// unknown `req_id`, from another peer or of the wrong kind are dropped.
    fn resolve_pending(&self, from: &str, req_id: u64, answer: Result<Option<LatestSummary>, (FetchStatus, Option<ClipPayload>)>) {
        let mut pending = self.pending.lock().unwrap();
        let matches = match (pending.get(&req_id), &answer) {
            (Some(p), Ok(_)) => p.peer == from && matches!(p.tx, PendingTx::Reply(_)),
            (Some(p), Err(_)) => p.peer == from && matches!(p.tx, PendingTx::Content(_)),
            (None, _) => false,
        };
        if !matches {
            debug!(%from, req_id, "dropping unmatched latest answer");
            return;
        }
        let p = pending.remove(&req_id).expect("checked above");
        match (p.tx, answer) {
            (PendingTx::Reply(tx), Ok(item)) => {
                let _ = tx.send((from.to_string(), item, p.sent_at.elapsed()));
            }
            (PendingTx::Content(tx), Err(content)) => {
                let _ = tx.send(content);
            }
            _ => unreachable!(),
        }
    }

    async fn foreground_pull(&self, known: &[DeviceId], deadline: Instant) -> PullResult {
        let deadline = tokio::time::Instant::from_std(deadline);
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut asked: HashSet<u64> = HashSet::new(); // session ids
        let mut no_cap: HashSet<DeviceId> = HashSet::new();
        let mut answered: HashSet<DeviceId> = HashSet::new();
        let mut req_ids = Vec::new();
        let mut candidates = Vec::new();
        loop {
            // Arm the wakeup before looking, so a session registering right
            // after the snapshot is not missed.
            let notified = self.peers_changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let peers = self.peers.read().await;
                for (id, slot) in peers.iter() {
                    let Some(out) = &slot.outbox else { continue };
                    if !has_cap(&slot.capabilities, protocol::CAP_LATEST) {
                        no_cap.insert(id.clone());
                        continue;
                    }
                    if !asked.insert(slot.session_id) {
                        continue;
                    }
                    let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
                    self.pending.lock().unwrap().insert(
                        req_id,
                        Pending { peer: id.clone(), sent_at: Instant::now(), tx: PendingTx::Reply(tx.clone()) },
                    );
                    req_ids.push(req_id);
                    let _ = out.send(Outgoing::plain(Message::LatestRequest { req_id }));
                }
            }
            let done = if known.is_empty() {
                !answered.is_empty()
            } else {
                known.iter().all(|k| answered.contains(k) || no_cap.contains(k))
            };
            if done {
                break;
            }
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => break,
                _ = &mut notified => {}
                Some((from, item, rtt)) = rx.recv() => {
                    answered.insert(from.clone());
                    if let Some(summary) = item {
                        let from_name = self
                            .peers
                            .read()
                            .await
                            .get(&from)
                            .map(|p| p.info.device_name.clone())
                            .unwrap_or_default();
                        let rtt_ms = rtt.as_millis() as u64;
                        let copied_at_ms = summary
                            .age_ms
                            .map(|age| protocol::unix_ms().saturating_sub(age).saturating_sub(rtt_ms / 2));
                        candidates.push(LatestCandidate { from, from_name, summary, copied_at_ms, rtt_ms });
                    }
                }
            }
        }
        {
            let mut pending = self.pending.lock().unwrap();
            for id in &req_ids {
                pending.remove(id);
            }
        }
        let peers = self.peers.read().await;
        let online: Vec<PeerInfo> =
            peers.values().filter(|p| p.outbox.is_some()).map(|p| p.info.clone()).collect();
        let without_latest = peers
            .values()
            .filter(|p| p.outbox.is_some() && !has_cap(&p.capabilities, protocol::CAP_LATEST))
            .count();
        let missing_known =
            known.iter().filter(|k| !answered.contains(*k) && !no_cap.contains(*k)).cloned().collect();
        PullResult { online, candidates, without_latest, missing_known }
    }

    async fn fetch_latest(&self, from: &str, source: &str, source_seq: u64, timeout: Duration) -> FetchResult {
        let out = {
            let peers = self.peers.read().await;
            match peers.get(from) {
                Some(slot) if has_cap(&slot.capabilities, protocol::CAP_LATEST) => slot.outbox.clone(),
                _ => None,
            }
        };
        let Some(out) = out else { return FetchResult::NotConnected };
        let req_id = self.next_req_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap()
            .insert(req_id, Pending { peer: from.to_string(), sent_at: Instant::now(), tx: PendingTx::Content(tx) });
        let msg = Message::LatestFetch { req_id, source: source.to_string(), source_seq };
        if out.send(Outgoing::plain(msg)).is_err() {
            self.pending.lock().unwrap().remove(&req_id);
            return FetchResult::NotConnected;
        }
        let got = tokio::time::timeout(timeout, rx).await;
        self.pending.lock().unwrap().remove(&req_id);
        match got {
            Ok(Ok((FetchStatus::Ok, Some(payload)))) => FetchResult::Ok { payload },
            Ok(Ok((FetchStatus::Ok, None))) | Ok(Ok((FetchStatus::Unavailable, _))) => FetchResult::Unavailable,
            Ok(Ok((FetchStatus::Gone, _))) => FetchResult::Gone,
            Ok(Ok((FetchStatus::TooLarge, _))) => FetchResult::TooLarge,
            // The session ended (its pending requests were dropped).
            Ok(Err(_)) => FetchResult::NotConnected,
            Err(_) => FetchResult::Timeout,
        }
    }

    async fn dial(self: Arc<Self>, host: &str, port: u16) -> anyhow::Result<()> {
        // Bound the connect so a black-holed address fails fast and we move on
        // to the next candidate instead of hanging on the OS default (~75s).
        let stream = tokio::time::timeout(
            Duration::from_secs(3),
            TcpStream::connect((host, port)),
        )
        .await
        .map_err(|_| anyhow::anyhow!("connect timed out"))??;
        let enc = tokio::time::timeout(HANDSHAKE_TIMEOUT, transport::handshake(stream, &self.psk))
            .await
            .map_err(|_| anyhow::anyhow!("handshake timed out"))??;
        self.run_peer_session(enc).await
    }

    #[cfg(feature = "test-support")]
    fn dial_static_peers(self: Arc<Self>) {
        let idle: Vec<SocketAddr> = {
            let mut map = self.static_peers.lock().unwrap();
            map.iter_mut()
                .filter(|(_, busy)| !**busy)
                .map(|(a, busy)| {
                    *busy = true;
                    *a
                })
                .collect()
        };
        for addr in idle {
            let node = self.clone();
            self.spawn(async move {
                if let Err(e) = node.clone().dial(&addr.ip().to_string(), addr.port()).await {
                    info!(%addr, error = %e, "static peer: dial/session ended");
                }
                if let Some(busy) = node.static_peers.lock().unwrap().get_mut(&addr) {
                    *busy = false;
                }
            });
        }
    }

    async fn handle_inbound(self: Arc<Self>, stream: TcpStream, peer_addr: SocketAddr) -> anyhow::Result<()> {
        let handshake = tokio::time::timeout(HANDSHAKE_TIMEOUT, transport::handshake(stream, &self.psk));
        let Ok(result) = handshake.await else {
            anyhow::bail!("inbound handshake timed out");
        };
        let enc = match result {
            Ok(enc) => enc,
            Err(transport::TransportError::VersionMismatch(theirs, ours)) => {
                // Usually a v1 device of some group dialing us. We don't know
                // its name yet, so no event; just a rate-limited log line.
                if self.should_log_version_mismatch(peer_addr.ip()) {
                    warn!(peer_ip = %peer_addr.ip(), theirs, ours, "inbound handshake version mismatch; closing");
                }
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        };
        self.run_peer_session(enc).await
    }

    fn should_log_version_mismatch(&self, ip: IpAddr) -> bool {
        let mut log = self.version_mismatch_log.lock().unwrap();
        let now = Instant::now();
        log.retain(|_, t| now.duration_since(*t) < VERSION_MISMATCH_LOG_WINDOW);
        if log.contains_key(&ip) {
            return false;
        }
        log.insert(ip, now);
        true
    }

    /// Record an incompatible same-group device; emits `PeerIncompatible`
    /// only when it is new (or its name/version changed).
    async fn note_incompatible(&self, device_id: DeviceId, device_name: Option<String>, version: u32) {
        let entry = IncompatiblePeer { device_name: device_name.clone(), version };
        let changed = {
            let mut map = self.incompatible.write().await;
            map.insert(device_id.clone(), entry.clone()).as_ref() != Some(&entry)
        };
        if changed {
            self.emit(NodeEvent::PeerIncompatible {
                device_id: Some(device_id),
                device_name,
                version,
            });
        }
    }

    async fn clear_incompatible(&self, device_id: &str) {
        let removed = self.incompatible.write().await.remove(device_id).is_some();
        if removed {
            self.emit(NodeEvent::PeerIncompatibleGone {
                device_id: device_id.to_string(),
            });
        }
    }

    /// Drive a freshly-handshaked connection: exchange Hellos, then loop
    /// reading messages and writing outbound messages until the connection
    /// drops, the session is cancelled, or the node shuts down.
    async fn run_peer_session(
        self: Arc<Self>,
        stream: crate::transport::EncryptedStream,
    ) -> anyhow::Result<()> {
        let conn_id = stream.conn_id();
        let (mut reader, mut writer) = stream.split();

        // Send our Hello first. Both peers do the same dance; sends complete
        // to the kernel buffer immediately so this doesn't deadlock.
        let our_hello = Message::Hello {
            protocol_version: protocol::PROTOCOL_VERSION,
            device_id: self.device_id.clone(),
            device_name: self.device_name.clone(),
            group_fingerprint: crypto::fingerprint_hex(&self.group_fp),
            platform: self.platform.clone(),
            app_version: self.app_version.clone(),
            channel: protocol::CHANNEL_CONTROL.to_string(),
            capabilities: protocol::OUR_CAPABILITIES.iter().map(|c| c.to_string()).collect(),
            instance_id: self.instance_id.clone(),
        };
        writer.send(&our_hello).await?;

        // Expect their Hello.
        let their_hello = tokio::time::timeout(PEER_TIMEOUT, reader.recv())
            .await
            .map_err(|_| anyhow::anyhow!("timed out waiting for Hello"))??;
        let (peer_id, peer_name, peer_platform, peer_version, peer_channel, peer_instance, peer_caps) = match their_hello {
            Message::Hello {
                protocol_version,
                device_id,
                device_name,
                group_fingerprint,
                platform,
                channel,
                instance_id,
                capabilities,
                ..
            } => {
                let ours = crypto::fingerprint_hex(&self.group_fp);
                if group_fingerprint != ours {
                    anyhow::bail!("peer group fingerprint mismatch");
                }
                (device_id, device_name, platform, protocol_version, channel, instance_id, capabilities)
            }
            _ => anyhow::bail!("expected Hello, got something else"),
        };

        if peer_id == self.device_id {
            anyhow::bail!("connected to ourselves; closing");
        }

        // Refuse blocked ("kicked") devices.
        if self.blocklist.read().await.contains(&peer_id) {
            debug!(%peer_id, "refusing blocked device");
            return Ok(());
        }

        // v2 gate: exact protocol version and the control channel only.
        if peer_version != protocol::PROTOCOL_VERSION || peer_channel != protocol::CHANNEL_CONTROL {
            warn!(%peer_id, peer_version, channel = %peer_channel, "incompatible Hello; closing");
            self.note_incompatible(peer_id, Some(peer_name), peer_version).await;
            return Ok(());
        }
        self.clear_incompatible(&peer_id).await;

        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Outgoing>();
        // Answers to the peer's latest requests go out on this session.
        let reply_tx = out_tx.clone();
        let (_done_tx, done_rx) = watch::channel(());
        let info = PeerInfo {
            device_id: peer_id.clone(),
            device_name: peer_name.clone(),
            online: true,
            platform: peer_platform,
        };
        let session_id = self.next_session_id.fetch_add(1, Ordering::Relaxed);
        let cancel = self.cancel.child_token();
        let replaced = {
            let mut peers = self.peers.write().await;
            // Re-check under the peers lock so a concurrent block_device
            // (which updates the blocklist before taking this lock) can't be
            // overtaken by this session registering itself.
            if self.blocklist.read().await.contains(&peer_id) {
                debug!(%peer_id, "refusing blocked device");
                return Ok(());
            }
            let mut replaced = false;
            let mut info_changed = false;
            if let Some(existing) = peers.get(&peer_id) {
                if existing.outbox.is_some() {
                    if !peer_instance.is_empty() && existing.instance_id == peer_instance {
                        // Two connections to the same peer instance. Both ends
                        // keep the one with the smaller conn_id, whatever
                        // order they completed in (plan D36 ③).
                        if conn_id >= existing.conn_id {
                            debug!(%peer_id, "duplicate connection (same instance, larger conn_id); dropping new one");
                            return Ok(());
                        }
                        debug!(%peer_id, "duplicate connection (same instance, smaller conn_id); replacing existing one");
                    } else {
                        // The peer restarted (new instance): the old session is
                        // a dead link waiting for its heartbeat timeout.
                        info!(%peer_id, "peer reconnected with a new instance; replacing stale session");
                    }
                    // Replace without flapping offline/online (plan D25).
                    existing.cancel.cancel();
                    replaced = true;
                    // A restarted peer may come back renamed (or, in theory,
                    // on another platform); the UI must hear about it.
                    info_changed = existing.info.device_name != info.device_name
                        || existing.info.platform != info.platform;
                }
            }
            peers.insert(
                peer_id.clone(),
                PeerSlot {
                    info: info.clone(),
                    outbox: Some(out_tx),
                    capabilities: peer_caps,
                    session_id,
                    instance_id: peer_instance,
                    conn_id,
                    cancel: cancel.clone(),
                    done: done_rx,
                },
            );
            (replaced, info_changed)
        };
        let (replaced, info_changed) = replaced;
        if !replaced || info_changed {
            self.emit(NodeEvent::PeerOnline(info));
        }
        self.peers_changed.notify_waiters();

        // Writer: drains the outbox and emits periodic heartbeats so the peer
        // can detect a silently-dead link. Clips are re-checked against the
        // pause flag right before sending, so queued clips don't leak out
        // after a pause (plan §4.2). Reader and writer run inside this one
        // tracked task, so shutdown and kicks can wait for both.
        let writer_cancel = cancel.clone();
        let writer_node = self.clone();
        let writer_fut = async move {
            let mut ping = tokio::time::interval(HEARTBEAT_INTERVAL);
            ping.tick().await; // consume the immediate first tick
            loop {
                // `biased`: a pending kick/shutdown wins over queued messages.
                let Outgoing { msg, ack } = tokio::select! {
                    biased;
                    _ = writer_cancel.cancelled() => break,
                    msg = out_rx.recv() => match msg {
                        Some(m) => m,
                        None => break,
                    },
                    _ = ping.tick() => Outgoing::plain(Message::Ping),
                };
                if matches!(msg, Message::ClipUpdate { .. }) && writer_node.is_paused() {
                    debug!("paused; dropping queued clip");
                    continue;
                }
                // A large frame can take a while; a kick or shutdown cuts it.
                let sent = tokio::select! {
                    biased;
                    _ = writer_cancel.cancelled() => break,
                    r = writer.send(&msg) => r,
                };

                if let Some(ack) = ack {
                    let _ = ack.send(sent.is_ok());
                }
                if let Err(e) = sent {
                    warn!(error = %e, "send failed; closing writer");
                    break;
                }
            }
        };

        let reader_fut = async {
            let read_result: Result<(), anyhow::Error> = loop {
                // If this peer got kicked while connected, drop the link. The check
                // runs at least every heartbeat interval (pings keep the loop awake).
                if self.blocklist.read().await.contains(&peer_id) {
                    break Err(anyhow::anyhow!("peer was blocked"));
                }
                let recv = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => break Err(anyhow::anyhow!("session cancelled")),
                    r = tokio::time::timeout(PEER_TIMEOUT, reader.recv()) => r,
                };
                let msg = match recv {
                    Ok(m) => m,
                    Err(_) => break Err(anyhow::anyhow!("peer timed out (no heartbeat)")),
                };
                match msg {
                    Ok(Message::Ping) => {
                        // Liveness only; nothing to do.
                    }
                    Ok(Message::ClipUpdate { payload: ClipPayload::Unknown, .. }) => {
                        debug!(%peer_id, "ignoring clip update with unknown payload kind");
                    }
                    Ok(Message::ClipUpdate {
                        source,
                        seq,
                        timestamp_ms,
                        content_hash,
                        payload,
                        sensitive,
                        source_instance,
                    }) => {
                        if self.is_paused() {
                            debug!(%peer_id, "paused; dropping received clip");
                            #[cfg(test)]
                            self.paused_drops.fetch_add(1, Ordering::SeqCst);
                            continue;
                        }
                        if cancel.is_cancelled() || self.blocklist.read().await.contains(&peer_id) {
                            break Err(anyhow::anyhow!("peer was blocked"));
                        }
                        let hash_bytes = match hex::decode(&content_hash) {
                            Ok(b) if b.len() == 32 => {
                                let mut a = [0u8; 32];
                                a.copy_from_slice(&b);
                                a
                            }
                            _ => {
                                warn!("clip update with malformed content hash");
                                continue;
                            }
                        };
                        {
                            let mut guard = self.loopback.lock().await;
                            if guard.was_recent(&hash_bytes) {
                                debug!("ignoring loopback");
                                continue;
                            }
                            guard.remember(hash_bytes);
                        }
                        self.emit(NodeEvent::ClipReceived {
                            from: source,
                            from_name: peer_name.clone(),
                            timestamp_ms,
                            seq,
                            content_hash,
                            payload,
                            source_instance,
                            sensitive,
                        });
                    }
                    Ok(Message::LatestRequest { req_id }) => {
                        let item = self.current_summary();
                        let _ = reply_tx.send(Outgoing::plain(Message::LatestReply { req_id, item }));
                    }
                    Ok(Message::LatestFetch { req_id, source, source_seq }) => {
                        self.answer_fetch(req_id, source, source_seq, reply_tx.clone());
                    }
                    Ok(Message::LatestReply { req_id, item }) => {
                        self.resolve_pending(&peer_id, req_id, Ok(item));
                    }
                    Ok(Message::LatestContent { req_id, result, payload }) => {
                        self.resolve_pending(&peer_id, req_id, Err((result, payload)));
                    }
                    Ok(Message::Hello { .. }) => {
                        // Unexpected mid-session; ignore.
                    }
                    Ok(Message::Unknown) => {
                        // A newer v2 peer's message type; forward compatible (§3.4).
                        debug!(%peer_id, "ignoring unknown message type");
                    }
                    Err(e) => break Err(e.into()),
                }
            };
            if let Err(e) = read_result {
                debug!(error = %e, %peer_id, session_id, "peer reader closed");
            }
            // Stop the writer too; the session is done only when both are.
            cancel.cancel();
        };

        tokio::join!(writer_fut, reader_fut);
        // Only mark offline if the slot is still OURS. A later session may
        // have replaced us; in that case it owns the connection now and we
        // must not touch its outbox.
        self.mark_peer_offline_if_session_matches(&peer_id, session_id).await;
        Ok(())
    }

    /// Cleanup called by a peer session when its connection closes. Avoids
    /// the duplicate-connection race where an obsolete session's exit wipes
    /// the live session's outbox.
    async fn mark_peer_offline_if_session_matches(&self, device_id: &str, session_id: u64) {
        let mut peers = self.peers.write().await;
        if let Some(slot) = peers.get_mut(device_id) {
            if slot.session_id != session_id {
                return; // someone else owns the slot now
            }
            // Requests waiting on this peer won't be answered.
            self.pending.lock().unwrap().retain(|_, p| p.peer != device_id);
            if slot.info.online {
                slot.info.online = false;
                slot.outbox = None;
                self.emit(NodeEvent::PeerOffline {
                    device_id: device_id.to_string(),
                });
            }
        }
    }
}

/// Holds a peer in [`Inner::dialing`] while its dial task runs. Dropping it
/// (dial and session ended, failed, cancelled or aborted at shutdown) frees
/// the peer for the next `maybe_dial`.
struct DialGuard {
    node: Arc<Inner>,
    peer_id: DeviceId,
}

impl Drop for DialGuard {
    fn drop(&mut self) {
        self.node.dialing.lock().unwrap().remove(&self.peer_id);
    }
}

/// Serialized JSON length without building the buffer (a large text would
/// otherwise cost a second copy of itself just to be measured).
fn json_len(msg: &Message) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 += buf.len();
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut c = Count(0);
    match serde_json::to_writer(&mut c, msg) {
        Ok(()) => c.0,
        Err(_) => usize::MAX,
    }
}

fn unix_ms_seq_start() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{EncryptedReader, EncryptedWriter};
    use tokio::net::TcpListener;

    const NODE_ID: &str = "aaa-node";
    const FAKE_ID: &str = "zzz-fake";

    fn test_cfg(code: &str) -> NodeConfig {
        NodeConfig {
            // Unique per test: many nodes advertising the same mDNS instance
            // name in parallel tests would conflict.
            device_id: format!("{NODE_ID}-{code}"),
            device_name: "node".into(),
            group_code: code.into(),
            listen_port: 0,
            blocked_device_ids: Vec::new(),
            platform: Some("cli".into()),
            app_version: "test".into(),
            paused: false,
            dial_all: false,
            discovery: DiscoveryMode::Builtin,
            test_no_mdns: true,
        }
    }

    /// Same, with mDNS (lifecycle tests check its shutdown).
    fn test_cfg_mdns(code: &str) -> NodeConfig {
        NodeConfig { test_no_mdns: false, ..test_cfg(code) }
    }

    async fn wait_until(mut cond: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !cond() {
            assert!(std::time::Instant::now() < deadline, "condition not reached within 10s");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn fp_hex(code: &str) -> String {
        crypto::fingerprint_hex(&crypto::group_fingerprint(&crypto::derive_psk(code).unwrap()))
    }

    fn hello(code: &str, version: u32, channel: &str, instance: &str) -> Message {
        Message::Hello {
            protocol_version: version,
            device_id: FAKE_ID.into(),
            device_name: "fake".into(),
            group_fingerprint: fp_hex(code),
            platform: "cli".into(),
            app_version: "test".into(),
            channel: channel.into(),
            capabilities: Vec::new(),
            instance_id: instance.into(),
        }
    }

    /// Connect a fake peer straight to the node's port (no mDNS), send our
    /// Hello and read the node's Hello.
    async fn fake_peer(node: &Node, code: &str, hello_msg: Message) -> (EncryptedReader, EncryptedWriter) {
        let stream = TcpStream::connect(("127.0.0.1", node.listen_port())).await.unwrap();
        stream.set_nodelay(true).unwrap();
        let psk = crypto::derive_psk(code).unwrap();
        let (mut r, mut w) = transport::handshake(stream, &psk).await.unwrap().split();
        w.send(&hello_msg).await.unwrap();
        match tokio::time::timeout(Duration::from_secs(10), r.recv()).await {
            Ok(Ok(Message::Hello { protocol_version, channel, instance_id, .. })) => {
                assert_eq!(protocol_version, protocol::PROTOCOL_VERSION);
                assert_eq!(channel, protocol::CHANNEL_CONTROL);
                assert_eq!(instance_id.len(), 16);
            }
            other => panic!("expected node Hello, got {other:?}"),
        }
        (r, w)
    }

    /// Next non-Ping message, or Err when the connection closes / times out.
    async fn recv_non_ping(r: &mut EncryptedReader, within: Duration) -> Result<Message, String> {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            match tokio::time::timeout_at(deadline, r.recv()).await {
                Err(_) => return Err("timeout".into()),
                Ok(Err(e)) => return Err(format!("closed: {e}")),
                Ok(Ok(Message::Ping)) => continue,
                Ok(Ok(m)) => return Ok(m),
            }
        }
    }

    async fn expect_closed(r: &mut EncryptedReader) {
        match recv_non_ping(r, Duration::from_secs(10)).await {
            Err(e) if e.starts_with("closed") => {}
            other => panic!("expected the node to close the connection, got {other:?}"),
        }
    }

    async fn next_event(rx: &mut mpsc::UnboundedReceiver<NodeEvent>, within: Duration) -> Option<NodeEvent> {
        tokio::time::timeout(within, rx.recv()).await.ok().flatten()
    }

    #[tokio::test]
    async fn hello_with_wrong_version_is_rejected_and_reported() {
        let code = "610001";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (mut r, _w) = fake_peer(&node, code, hello(code, 1, "", "")).await;
        expect_closed(&mut r).await;
        match next_event(&mut rx, Duration::from_secs(2)).await {
            Some(NodeEvent::PeerIncompatible { device_id, device_name, version }) => {
                assert_eq!(device_id.as_deref(), Some(FAKE_ID));
                assert_eq!(device_name.as_deref(), Some("fake"));
                assert_eq!(version, 1);
            }
            other => panic!("expected PeerIncompatible, got {other:?}"),
        }
        assert!(node.peers().await.is_empty());
    }

    #[tokio::test]
    async fn hello_on_data_channel_is_rejected() {
        let code = "610002";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (mut r, _w) = fake_peer(&node, code, hello(code, 2, "data", "i1")).await;
        expect_closed(&mut r).await;
        assert!(matches!(
            next_event(&mut rx, Duration::from_secs(2)).await,
            Some(NodeEvent::PeerIncompatible { version: 2, .. })
        ));
        assert!(node.peers().await.is_empty());
    }

    #[tokio::test]
    async fn incompatible_is_reported_once_and_cleared_by_valid_hello() {
        let code = "610003";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        for _ in 0..2 {
            let (mut r, _w) = fake_peer(&node, code, hello(code, 1, "", "")).await;
            expect_closed(&mut r).await;
        }
        assert!(matches!(next_event(&mut rx, Duration::from_secs(2)).await, Some(NodeEvent::PeerIncompatible { .. })));
        let (_r, _w) = fake_peer(&node, code, hello(code, 2, "control", "i1")).await;
        match next_event(&mut rx, Duration::from_secs(2)).await {
            Some(NodeEvent::PeerIncompatibleGone { device_id }) => assert_eq!(device_id, FAKE_ID),
            other => panic!("expected PeerIncompatibleGone (no second PeerIncompatible), got {other:?}"),
        }
        assert!(matches!(next_event(&mut rx, Duration::from_secs(10)).await, Some(NodeEvent::PeerOnline(_))));
    }

    #[tokio::test]
    async fn unknown_messages_do_not_break_the_session() {
        let code = "610004";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (_r, mut w) = fake_peer(&node, code, hello(code, 2, "control", "i1")).await;
        match next_event(&mut rx, Duration::from_secs(2)).await {
            Some(NodeEvent::PeerOnline(p)) => {
                assert_eq!(p.device_id, FAKE_ID);
                assert_eq!(p.platform, "cli");
            }
            other => panic!("expected PeerOnline, got {other:?}"),
        }
        w.send_raw_json(br#"{"type":"FileOffer","name":"a.pdf"}"#).await.unwrap();
        w.send_raw_json(
            br#"{"type":"ClipUpdate","source":"zzz-fake","seq":1,"timestamp_ms":1,"content_hash":"00","payload":{"kind":"file","name":"a.pdf"}}"#,
        )
        .await
        .unwrap();
        w.send(&protocol::make_text_update(&FAKE_ID.to_string(), 2, "after unknown".into())).await.unwrap();
        match next_event(&mut rx, Duration::from_secs(2)).await {
            Some(NodeEvent::ClipReceived { payload: ClipPayload::Text { text }, .. }) => assert_eq!(text, "after unknown"),
            other => panic!("expected ClipReceived after unknown messages, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn new_instance_replaces_stale_session_without_flapping() {
        let code = "610005";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (mut r1, _w1) = fake_peer(&node, code, hello(code, 2, "control", "instance-a")).await;
        assert!(matches!(next_event(&mut rx, Duration::from_secs(10)).await, Some(NodeEvent::PeerOnline(_))));

        // The peer "restarted": a new connection with a new instance id while
        // the old session is still considered live.
        let (mut r2, _w2) = fake_peer(&node, code, hello(code, 2, "control", "instance-b")).await;
        expect_closed(&mut r1).await;
        // No offline/online flap.
        assert!(next_event(&mut rx, Duration::from_millis(800)).await.is_none());
        let peers = node.peers().await;
        assert_eq!(peers.len(), 1);
        assert!(peers[0].online);

        node.broadcast_text("to the new session".into()).await.unwrap();
        match recv_non_ping(&mut r2, Duration::from_secs(10)).await {
            Ok(Message::ClipUpdate { payload: ClipPayload::Text { text }, .. }) => assert_eq!(text, "to the new session"),
            other => panic!("expected the clip on the new session, got {other:?}"),
        }
    }

    /// D25 replacement stays silent only while the peer looks the same: a
    /// peer that restarts under a new name (or platform) gets one PeerOnline
    /// carrying the new info, still without a PeerOffline in between.
    #[tokio::test]
    async fn new_instance_with_new_name_emits_peer_online_once() {
        let code = "610011";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (mut r1, _w1) = fake_peer(&node, code, hello(code, 2, "control", "instance-a")).await;
        assert!(matches!(next_event(&mut rx, Duration::from_secs(10)).await, Some(NodeEvent::PeerOnline(_))));

        let Message::Hello { protocol_version, device_id, group_fingerprint, app_version, channel, capabilities, .. } =
            hello(code, 2, "control", "instance-b")
        else {
            unreachable!()
        };
        let renamed = Message::Hello {
            protocol_version,
            device_id,
            device_name: "fake renamed".into(),
            group_fingerprint,
            platform: "windows".into(),
            app_version,
            channel,
            capabilities,
            instance_id: "instance-b".into(),
        };
        let (_r2, _w2) = fake_peer(&node, code, renamed).await;
        expect_closed(&mut r1).await;
        match next_event(&mut rx, Duration::from_secs(10)).await {
            Some(NodeEvent::PeerOnline(p)) => {
                assert_eq!(p.device_name, "fake renamed");
                assert_eq!(p.platform, "windows");
            }
            other => panic!("expected PeerOnline with the new name, got {other:?}"),
        }
        assert!(next_event(&mut rx, Duration::from_millis(800)).await.is_none());
        let peers = node.peers().await;
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].device_name, "fake renamed");
    }

    /// Like `fake_peer`, but the fake side's handshake nonce is chosen, so
    /// the test decides which connection has the smaller `conn_id`: an
    /// all-zero nonce sorts first (conn_id = 00…00 ‖ node nonce), an all-0xff
    /// nonce sorts last (conn_id = node nonce ‖ ff…ff).
    async fn fake_peer_with_nonce(
        node: &Node,
        code: &str,
        hello_msg: Message,
        nonce: [u8; 16],
    ) -> (EncryptedReader, EncryptedWriter, [u8; 32]) {
        let stream = TcpStream::connect(("127.0.0.1", node.listen_port())).await.unwrap();
        stream.set_nodelay(true).unwrap();
        let psk = crypto::derive_psk(code).unwrap();
        let enc = transport::handshake_with_nonce(stream, &psk, nonce).await.unwrap();
        let conn_id = enc.conn_id();
        let (mut r, mut w) = enc.split();
        w.send(&hello_msg).await.unwrap();
        match tokio::time::timeout(Duration::from_secs(10), r.recv()).await {
            Ok(Ok(Message::Hello { .. })) => {}
            other => panic!("expected node Hello, got {other:?}"),
        }
        (r, w, conn_id)
    }

    /// Plan D36 ③: two connections from one peer instance. Whichever order
    /// they arrive in, the node keeps the one with the smaller conn_id, emits
    /// PeerOnline once and no PeerOffline, and later clips go on the kept
    /// one. The other end of the same two connections sees the opposite
    /// order, so this is what makes both ends keep the same connection.
    async fn same_instance_keeps_smaller_conn_id(code: &str, smaller_first: bool) {
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (small_nonce, large_nonce) = ([0u8; 16], [0xffu8; 16]);
        let (first, second) =
            if smaller_first { (small_nonce, large_nonce) } else { (large_nonce, small_nonce) };
        let h = hello(code, 2, "control", "instance-a");
        let (r1, _w1, id1) = fake_peer_with_nonce(&node, code, h.clone(), first).await;
        assert!(matches!(next_event(&mut rx, Duration::from_secs(10)).await, Some(NodeEvent::PeerOnline(_))));
        let (r2, _w2, id2) = fake_peer_with_nonce(&node, code, h, second).await;
        assert_eq!(id1 < id2, smaller_first, "test setup: nonce choice must order the conn_ids");

        let (mut kept, mut dropped) = if smaller_first { (r1, r2) } else { (r2, r1) };
        expect_closed(&mut dropped).await;
        // No offline/online flap, and still exactly one live peer.
        assert!(next_event(&mut rx, Duration::from_millis(800)).await.is_none());
        let peers = node.peers().await;
        assert_eq!(peers.len(), 1);
        assert!(peers[0].online);

        node.broadcast_text("on the smaller conn_id".into()).await.unwrap();
        match recv_non_ping(&mut kept, Duration::from_secs(10)).await {
            Ok(Message::ClipUpdate { payload: ClipPayload::Text { text }, .. }) => assert_eq!(text, "on the smaller conn_id"),
            other => panic!("expected the clip on the connection with the smaller conn_id, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn same_instance_duplicate_smaller_first_keeps_first() {
        same_instance_keeps_smaller_conn_id("610006", true).await;
    }

    #[tokio::test]
    async fn same_instance_duplicate_smaller_second_replaces_first() {
        same_instance_keeps_smaller_conn_id("610008", false).await;
    }

    /// Plan D36 ①: a second `maybe_dial` while the first dial is still
    /// waiting for the peer's Hello opens no second connection; once that
    /// dial and its session end, the peer can be dialed again.
    #[tokio::test]
    async fn maybe_dial_runs_one_dial_per_peer() {
        let code = "610009";
        let (node, _rx) = Node::start(test_cfg(code)).await.unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let addr = PeerAddr { addrs: vec!["127.0.0.1".parse().unwrap()], port };
        // FAKE_ID sorts after the node's id, so the node is the dialer.
        assert!(node.inner.device_id.as_str() < FAKE_ID);

        node.inner.clone().maybe_dial(FAKE_ID.into(), addr.clone()).await;
        node.inner.clone().maybe_dial(FAKE_ID.into(), addr.clone()).await;
        // Accept the first connection but never send a Hello, so the first
        // dial stays in progress.
        let (held, _) = tokio::time::timeout(Duration::from_secs(10), listener.accept()).await.unwrap().unwrap();
        node.inner.clone().maybe_dial(FAKE_ID.into(), addr.clone()).await;
        assert!(
            tokio::time::timeout(Duration::from_millis(800), listener.accept()).await.is_err(),
            "a second connection was dialed while the first was in progress"
        );

        // Closing it ends the dial; the guard frees the peer.
        drop(held);
        wait_until(|| !node.inner.dialing.lock().unwrap().contains(FAKE_ID)).await;
        node.inner.clone().maybe_dial(FAKE_ID.into(), addr).await;
        assert!(
            tokio::time::timeout(Duration::from_secs(10), listener.accept()).await.is_ok(),
            "no new dial after the first one ended"
        );
    }

    /// A peer that accepts the TCP connection and never answers the
    /// handshake: after HANDSHAKE_TIMEOUT the dial counts as failed, the
    /// dial slot is freed and the next sweep dials again.
    #[tokio::test]
    async fn silent_handshake_times_out_and_frees_dial_slot() {
        let (node, _rx) = Node::start(test_cfg("610012")).await.unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let addr = PeerAddr { addrs: vec!["127.0.0.1".parse().unwrap()], port };
        assert!(node.inner.device_id.as_str() < FAKE_ID);

        node.inner.clone().maybe_dial(FAKE_ID.into(), addr.clone()).await;
        let (_held, _) = tokio::time::timeout(Duration::from_secs(10), listener.accept()).await.unwrap().unwrap();
        let accepted = std::time::Instant::now();
        // The socket stays open: only the timeout can end this dial.
        tokio::time::sleep(HANDSHAKE_TIMEOUT - Duration::from_secs(1)).await;
        assert!(node.inner.dialing.lock().unwrap().contains(FAKE_ID), "dial ended before the timeout");
        wait_until(|| !node.inner.dialing.lock().unwrap().contains(FAKE_ID)).await;
        let elapsed = accepted.elapsed();
        assert!(elapsed < HANDSHAKE_TIMEOUT + Duration::from_secs(2), "dial slot freed only after {elapsed:?}");

        node.inner.clone().maybe_dial(FAKE_ID.into(), addr).await;
        assert!(
            tokio::time::timeout(Duration::from_secs(10), listener.accept()).await.is_ok(),
            "no new dial after the handshake timed out"
        );
    }

    #[tokio::test]
    async fn version_mismatch_log_is_rate_limited_per_ip() {
        let (node, _rx) = Node::start(test_cfg("610007")).await.unwrap();
        let a: IpAddr = "192.0.2.1".parse().unwrap();
        let b: IpAddr = "192.0.2.2".parse().unwrap();
        assert!(node.inner.should_log_version_mismatch(a));
        assert!(!node.inner.should_log_version_mismatch(a));
        assert!(node.inner.should_log_version_mismatch(b));
    }

    // ---- T2: lifecycle, pause, kick, size limits ----

    fn clip_from_fake(text: &str, seq: u64) -> Message {
        protocol::make_text_update(&FAKE_ID.to_string(), seq, text.into())
    }

    async fn expect_no_clip(r: &mut EncryptedReader, within: Duration) {
        match recv_non_ping(r, within).await {
            Err(e) if e == "timeout" => {}
            other => panic!("expected nothing to arrive, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn restart_rebinds_same_port_with_active_session() {
        let code = "620001";
        let mut port = 0u16;
        for round in 0..3 {
            let mut cfg = test_cfg_mdns(code);
            cfg.listen_port = port;
            let (node, mut rx) = Node::start(cfg).await.unwrap();
            if round == 0 {
                port = node.listen_port();
            } else {
                assert_eq!(node.listen_port(), port, "round {round}: must rebind the same port");
            }
            let (mut r, _w) = fake_peer(&node, code, hello(code, 2, "control", "i")).await;
            assert!(matches!(next_event(&mut rx, Duration::from_secs(10)).await, Some(NodeEvent::PeerOnline(_))));

            let t = std::time::Instant::now();
            node.shutdown().await.expect("clean shutdown");
            assert!(t.elapsed() < Duration::from_millis(4500), "shutdown took {:?}", t.elapsed());
            node.shutdown().await.expect("idempotent");

            // Session closed, listener gone, event channel closed.
            expect_closed(&mut r).await;
            assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err(), "listener must be closed");
            assert!(tokio::time::timeout(Duration::from_secs(1), rx.recv()).await.unwrap().is_none());
            // A stopped node sends nothing (and doesn't fail).
            node.broadcast_text("after shutdown".into()).await.unwrap();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn restart_into_new_group_rejects_old_group() {
        let (old, _rx_old) = Node::start(test_cfg_mdns("620011")).await.unwrap();
        let port = old.listen_port();
        old.shutdown().await.unwrap();
        let mut cfg = test_cfg_mdns("620012");
        cfg.listen_port = port;
        let (node, mut rx) = Node::start(cfg).await.unwrap();
        assert_eq!(node.listen_port(), port);
        // A peer still on the old code: the handshake completes (nonces are
        // public) but nothing decrypts, so the node closes it.
        let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let psk = crypto::derive_psk("620011").unwrap();
        let (mut r, mut w) = transport::handshake(stream, &psk).await.unwrap().split();
        let _ = w.send(&hello("620011", 2, "control", "i")).await;
        assert!(r.recv().await.is_err(), "old-group peer must not get a readable Hello");
        assert!(next_event(&mut rx, Duration::from_millis(800)).await.is_none());
        node.shutdown().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn dropping_without_shutdown_frees_the_port() {
        let (node, _rx) = Node::start(test_cfg_mdns("620021")).await.unwrap();
        let port = node.listen_port();
        drop(node);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut cfg = test_cfg_mdns("620021");
        cfg.listen_port = port;
        let (node, _rx) = Node::start(cfg).await.unwrap();
        assert_eq!(node.listen_port(), port);
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn paused_node_neither_sends_nor_applies() {
        let code = "620031";
        let mut cfg = test_cfg(code);
        cfg.paused = true;
        let (node, mut rx) = Node::start(cfg).await.unwrap();
        assert!(node.is_paused());
        let (mut r, mut w) = fake_peer(&node, code, hello(code, 2, "control", "i")).await;
        assert!(matches!(next_event(&mut rx, Duration::from_secs(10)).await, Some(NodeEvent::PeerOnline(_))));

        node.broadcast_text("while paused".into()).await.unwrap();
        expect_no_clip(&mut r, Duration::from_millis(800)).await;
        w.send(&clip_from_fake("incoming while paused", 1)).await.unwrap();
        // Deterministic: wait until the reader has actually dropped it.
        wait_until(|| node.inner.paused_drops.load(Ordering::SeqCst) == 1).await;
        assert!(next_event(&mut rx, Duration::from_millis(200)).await.is_none());

        node.set_paused(false);
        node.broadcast_text("resumed".into()).await.unwrap();
        match recv_non_ping(&mut r, Duration::from_secs(10)).await {
            Ok(Message::ClipUpdate { payload: ClipPayload::Text { text }, .. }) => assert_eq!(text, "resumed"),
            other => panic!("expected the clip after resume, got {other:?}"),
        }
        w.send(&clip_from_fake("incoming after resume", 42)).await.unwrap();
        match next_event(&mut rx, Duration::from_secs(2)).await {
            Some(NodeEvent::ClipReceived { seq, content_hash, payload: ClipPayload::Text { text }, .. }) => {
                assert_eq!(text, "incoming after resume");
                assert_eq!(seq, 42);
                assert_eq!(content_hash, hex::encode(crypto::content_hash(text.as_bytes())));
            }
            other => panic!("expected ClipReceived after resume, got {other:?}"),
        }
        node.shutdown().await.unwrap();
    }

    // current_thread: the writer can't run between the broadcast and the
    // pause, so the clip is deterministically still queued when paused.
    #[tokio::test(flavor = "current_thread")]
    async fn queued_clip_is_not_sent_after_pause() {
        let code = "620041";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (mut r, _w) = fake_peer(&node, code, hello(code, 2, "control", "i")).await;
        assert!(matches!(next_event(&mut rx, Duration::from_secs(10)).await, Some(NodeEvent::PeerOnline(_))));

        node.broadcast_image("png".into(), 1, 1, vec![7u8; 4 * 1024 * 1024]).await.unwrap();
        node.set_paused(true);
        expect_no_clip(&mut r, Duration::from_millis(1500)).await;

        node.set_paused(false);
        node.broadcast_text("after resume".into()).await.unwrap();
        match recv_non_ping(&mut r, Duration::from_secs(10)).await {
            Ok(Message::ClipUpdate { payload: ClipPayload::Text { text }, .. }) => assert_eq!(text, "after resume"),
            other => panic!("expected only the post-resume clip, got {other:?}"),
        }
        node.shutdown().await.unwrap();
    }

    #[tokio::test(flavor = "current_thread")]
    async fn kick_ends_session_before_returning_and_drops_queued_clip() {
        let code = "620051";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (mut r, _w) = fake_peer(&node, code, hello(code, 2, "control", "i")).await;
        assert!(matches!(next_event(&mut rx, Duration::from_secs(10)).await, Some(NodeEvent::PeerOnline(_))));

        node.broadcast_image("png".into(), 1, 1, vec![9u8; 4 * 1024 * 1024]).await.unwrap();
        node.block_device(FAKE_ID).await;
        assert!(node.peers().await.is_empty());
        match next_event(&mut rx, Duration::from_secs(1)).await {
            Some(NodeEvent::PeerOffline { device_id }) => assert_eq!(device_id, FAKE_ID),
            other => panic!("expected PeerOffline, got {other:?}"),
        }
        expect_closed(&mut r).await;

        // Reconnects from the kicked device are refused.
        let (mut r2, _w2) = fake_peer(&node, code, hello(code, 2, "control", "j")).await;
        expect_closed(&mut r2).await;
        assert!(next_event(&mut rx, Duration::from_millis(500)).await.is_none());
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn oversized_content_is_refused() {
        let (node, _rx) = Node::start(test_cfg("620061")).await.unwrap();
        let big = vec![0u8; protocol::MAX_IMAGE_BYTES + 1];
        assert_eq!(
            node.broadcast_image("png".into(), 1, 1, big).await,
            Err(BroadcastError::TooLarge { bytes: protocol::MAX_IMAGE_BYTES + 1, limit: protocol::MAX_IMAGE_BYTES })
        );
        let text = "a".repeat(transport::MAX_FRAME_BYTES);
        match node.broadcast_text(text).await {
            Err(BroadcastError::TooLarge { bytes, limit }) => {
                assert_eq!(limit, transport::MAX_FRAME_BYTES);
                assert!(bytes > limit);
            }
            other => panic!("expected TooLarge for text, got {other:?}"),
        }
        node.shutdown().await.unwrap();
    }


    // ---- v0.5.0 T1: latest, foreground pull, fetch, SendReport, dial_all ----

    fn hello_caps(code: &str, instance: &str, caps: &[&str]) -> Message {
        let Message::Hello { protocol_version, device_id, device_name, group_fingerprint, platform, app_version, channel, .. } =
            hello(code, 2, "control", instance)
        else {
            unreachable!()
        };
        Message::Hello {
            protocol_version,
            device_id,
            device_name,
            group_fingerprint,
            platform,
            app_version,
            channel,
            capabilities: caps.iter().map(|c| c.to_string()).collect(),
            instance_id: instance.into(),
        }
    }

    const BOTH_CAPS: &[&str] = &[protocol::CAP_LATEST, protocol::CAP_SENSITIVE];

    async fn online_fake(node: &Node, rx: &mut mpsc::UnboundedReceiver<NodeEvent>, code: &str, caps: &[&str]) -> (EncryptedReader, EncryptedWriter) {
        let (r, w) = fake_peer(node, code, hello_caps(code, "fake-inst", caps)).await;
        assert!(matches!(next_event(rx, Duration::from_secs(10)).await, Some(NodeEvent::PeerOnline(_))));
        (r, w)
    }

    async fn ask_latest(r: &mut EncryptedReader, w: &mut EncryptedWriter, req_id: u64) -> Option<LatestSummary> {
        w.send(&Message::LatestRequest { req_id }).await.unwrap();
        match recv_non_ping(r, Duration::from_secs(10)).await {
            Ok(Message::LatestReply { req_id: got, item }) => {
                assert_eq!(got, req_id);
                item
            }
            other => panic!("expected LatestReply, got {other:?}"),
        }
    }

    async fn fetch_from_node(
        r: &mut EncryptedReader,
        w: &mut EncryptedWriter,
        req_id: u64,
        source: &str,
        source_seq: u64,
        within: Duration,
    ) -> (FetchStatus, Option<ClipPayload>) {
        w.send(&Message::LatestFetch { req_id, source: source.into(), source_seq }).await.unwrap();
        match recv_non_ping(r, within).await {
            Ok(Message::LatestContent { req_id: got, result, payload }) => {
                assert_eq!(got, req_id);
                (result, payload)
            }
            other => panic!("expected LatestContent, got {other:?}"),
        }
    }

    fn text(t: &str) -> ClipPayload {
        ClipPayload::Text { text: t.into() }
    }

    #[tokio::test]
    async fn hello_announces_latest_and_sensitive() {
        let code = "630001";
        let (node, _rx) = Node::start(test_cfg(code)).await.unwrap();
        let stream = TcpStream::connect(("127.0.0.1", node.listen_port())).await.unwrap();
        let psk = crypto::derive_psk(code).unwrap();
        let (mut r, mut w) = transport::handshake(stream, &psk).await.unwrap().split();
        w.send(&hello(code, 2, "control", "i")).await.unwrap();
        match r.recv().await.unwrap() {
            Message::Hello { capabilities, .. } => assert_eq!(capabilities, vec!["latest", "sensitive"]),
            other => panic!("expected Hello, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn latest_reply_names_current_clip_null_when_none_paused_or_invalidated() {
        let code = "630002";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (mut r, mut w) = online_fake(&node, &mut rx, code, BOTH_CAPS).await;

        assert_eq!(ask_latest(&mut r, &mut w, 1).await, None, "no copy observed yet");

        node.set_latest_local(text("hello"));
        tokio::time::sleep(Duration::from_millis(120)).await;
        let item = ask_latest(&mut r, &mut w, 2).await.expect("current clip");
        assert_eq!(item.source, node.device_id);
        assert_eq!(item.source_instance, node.inner.instance_id);
        assert_eq!(item.content_hash, hex::encode(crypto::content_hash(b"hello")));
        assert_eq!((item.kind.as_str(), item.bytes, item.fetchable), ("text", 5, true));
        let age = item.age_ms.unwrap();
        assert!((100..5000).contains(&age), "age_ms {age}");

        node.set_paused(true);
        assert_eq!(ask_latest(&mut r, &mut w, 3).await, None, "paused node answers null");
        node.set_paused(false);
        assert!(ask_latest(&mut r, &mut w, 4).await.is_some());
        node.invalidate_latest();
        assert_eq!(ask_latest(&mut r, &mut w, 5).await, None);
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn local_copy_and_its_broadcast_share_one_version() {
        let code = "630003";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (mut r, mut w) = online_fake(&node, &mut rx, code, BOTH_CAPS).await;

        // Desktop order: record, then send.
        node.set_latest_local(text("one"));
        let report = node.broadcast_text_v2("one".into(), false).await.unwrap();
        assert_eq!(report, SendReport { written: 1, ..Default::default() });
        let (seq1, inst) = match recv_non_ping(&mut r, Duration::from_secs(10)).await {
            Ok(Message::ClipUpdate { seq, source_instance, sensitive, .. }) => {
                assert!(!sensitive);
                (seq, source_instance)
            }
            other => panic!("expected ClipUpdate, got {other:?}"),
        };
        let item = ask_latest(&mut r, &mut w, 1).await.unwrap();
        assert_eq!((item.source_seq, item.source_instance.as_str()), (seq1, inst.as_str()));

        // Phone order: send, then record.
        node.broadcast_text_v2("two".into(), false).await.unwrap();
        let seq2 = match recv_non_ping(&mut r, Duration::from_secs(10)).await {
            Ok(Message::ClipUpdate { seq, .. }) => seq,
            other => panic!("expected ClipUpdate, got {other:?}"),
        };
        node.set_latest_local(text("two"));
        let item = ask_latest(&mut r, &mut w, 2).await.unwrap();
        assert_eq!(item.source_seq, seq2);
        assert_ne!(seq1, seq2);
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn fetch_returns_only_the_named_version() {
        let code = "630004";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (mut r, mut w) = online_fake(&node, &mut rx, code, BOTH_CAPS).await;
        node.set_latest_local(text("first"));
        let item = ask_latest(&mut r, &mut w, 1).await.unwrap();

        let (status, payload) = fetch_from_node(&mut r, &mut w, 2, &item.source, item.source_seq, Duration::from_secs(5)).await;
        assert_eq!(status, FetchStatus::Ok);
        assert!(matches!(payload, Some(ClipPayload::Text { text }) if text == "first"));

        node.set_latest_local(text("second"));
        let (status, payload) = fetch_from_node(&mut r, &mut w, 3, &item.source, item.source_seq, Duration::from_secs(5)).await;
        assert_eq!(status, FetchStatus::Gone, "a newer copy replaced it");
        assert!(payload.is_none());

        node.set_paused(true);
        let now = ask_latest(&mut r, &mut w, 4).await;
        assert!(now.is_none());
        let (status, _) = fetch_from_node(&mut r, &mut w, 5, &item.source, item.source_seq + 1, Duration::from_secs(5)).await;
        assert_ne!(status, FetchStatus::Ok);
        node.shutdown().await.unwrap();
    }

    fn big_image() -> ClipPayload {
        ClipPayload::Image { format: "png".into(), width: 1, height: 1, data: vec![5u8; latest::LATEST_INLINE_MAX + 1] }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn large_clip_is_read_by_the_host_on_fetch() {
        let code = "630005";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap(); // platform "cli": desktop rules
        let (mut r, mut w) = online_fake(&node, &mut rx, code, BOTH_CAPS).await;
        node.set_latest_local(big_image());
        assert!(node.inner.latest.lock().unwrap().as_ref().unwrap().payload.is_none(), "over 16 MiB: metadata only");
        let item = ask_latest(&mut r, &mut w, 1).await.unwrap();
        assert!(item.fetchable);
        assert_eq!(item.bytes, (latest::LATEST_INLINE_MAX + 1) as u64);

        // Host answers the read: content goes out.
        w.send(&Message::LatestFetch { req_id: 2, source: item.source.clone(), source_seq: item.source_seq }).await.unwrap();
        let read_id = match next_event(&mut rx, Duration::from_secs(5)).await {
            Some(NodeEvent::LatestReadRequested { req_id, hash }) => {
                assert_eq!(hash, item.content_hash);
                req_id
            }
            other => panic!("expected LatestReadRequested, got {other:?}"),
        };
        node.answer_latest_read(read_id, Some(big_image()));
        match recv_non_ping(&mut r, Duration::from_secs(20)).await {
            Ok(Message::LatestContent { req_id: 2, result: FetchStatus::Ok, payload: Some(ClipPayload::Image { data, .. }) }) => {
                assert_eq!(data.len(), latest::LATEST_INLINE_MAX + 1)
            }
            other => panic!("expected ok content, got {:?}", other.map(|m| format!("{m:?}").chars().take(120).collect::<String>())),
        }

        // Host never answers: unavailable after the 2 s limit.
        let t = std::time::Instant::now();
        let (status, _) = fetch_from_node(&mut r, &mut w, 3, &item.source, item.source_seq, Duration::from_secs(10)).await;
        assert_eq!(status, FetchStatus::Unavailable);
        assert!(t.elapsed() >= HOST_READ_TIMEOUT - Duration::from_millis(100), "answered after {:?}", t.elapsed());
        assert!(matches!(next_event(&mut rx, Duration::from_secs(1)).await, Some(NodeEvent::LatestReadRequested { .. })));
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn phone_does_not_offer_large_clips() {
        let code = "630006";
        let mut cfg = test_cfg(code);
        cfg.platform = Some("ios".into());
        let (node, mut rx) = Node::start(cfg).await.unwrap();
        let (mut r, mut w) = online_fake(&node, &mut rx, code, BOTH_CAPS).await;
        node.set_latest_local(big_image());
        let item = ask_latest(&mut r, &mut w, 1).await.unwrap();
        assert!(!item.fetchable);
        let (status, _) = fetch_from_node(&mut r, &mut w, 2, &item.source, item.source_seq, Duration::from_secs(5)).await;
        assert_eq!(status, FetchStatus::Unavailable);
        assert!(next_event(&mut rx, Duration::from_millis(300)).await.is_none(), "a phone never asks its host to read");
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn applied_clip_keeps_original_source_and_age() {
        let code = "630007";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (mut r, mut w) = online_fake(&node, &mut rx, code, BOTH_CAPS).await;
        node.set_latest_applied(
            AppliedMeta { source: "far-away".into(), source_instance: "abcd".into(), source_seq: 77, age_ms: 9000 },
            text("relayed"),
        );
        let item = ask_latest(&mut r, &mut w, 1).await.unwrap();
        assert_eq!((item.source.as_str(), item.source_instance.as_str(), item.source_seq), ("far-away", "abcd", 77));
        let age = item.age_ms.unwrap();
        assert!((9000..14000).contains(&age), "age must count from the original copy, got {age}");
        let (status, payload) = fetch_from_node(&mut r, &mut w, 2, "far-away", 77, Duration::from_secs(5)).await;
        assert_eq!(status, FetchStatus::Ok);
        assert!(matches!(payload, Some(ClipPayload::Text { text }) if text == "relayed"));
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn sensitive_send_goes_only_to_capable_peers_and_is_not_the_current_clip() {
        let code = "630008";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (mut r, mut w) = online_fake(&node, &mut rx, code, &[protocol::CAP_LATEST]).await;
        node.set_latest_local(text("normal"));
        let report = node.broadcast_text_v2("secret".into(), true).await.unwrap();
        assert_eq!(report, SendReport { skipped_no_cap: 1, ..Default::default() });
        expect_no_clip(&mut r, Duration::from_millis(500)).await;
        let item = ask_latest(&mut r, &mut w, 1).await.unwrap();
        assert_eq!(item.content_hash, hex::encode(crypto::content_hash(b"normal")));
        node.shutdown().await.unwrap();

        let code = "630009";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (mut r, _w) = online_fake(&node, &mut rx, code, BOTH_CAPS).await;
        let report = node.broadcast_text_v2("secret".into(), true).await.unwrap();
        assert_eq!(report, SendReport { written: 1, ..Default::default() });
        match recv_non_ping(&mut r, Duration::from_secs(10)).await {
            Ok(Message::ClipUpdate { sensitive, payload: ClipPayload::Text { text }, .. }) => {
                assert!(sensitive);
                assert_eq!(text, "secret");
            }
            other => panic!("expected the sensitive clip, got {other:?}"),
        }
        assert!(node.inner.latest.lock().unwrap().is_none());
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn send_report_is_empty_without_peers_or_when_paused() {
        let (node, _rx) = Node::start(test_cfg("630010")).await.unwrap();
        assert_eq!(node.broadcast_text_v2("nobody".into(), false).await.unwrap(), SendReport::default());
        node.set_paused(true);
        assert_eq!(node.broadcast_image_v2("png".into(), 1, 1, vec![1, 2], false).await.unwrap(), SendReport::default());
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn received_clip_carries_sensitive_and_source_instance() {
        let code = "630011";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (_r, mut w) = online_fake(&node, &mut rx, code, BOTH_CAPS).await;
        let mut m = clip_from_fake("pw", 3);
        if let Message::ClipUpdate { sensitive, source_instance, .. } = &mut m {
            *sensitive = true;
            *source_instance = "fake-inst".into();
        }
        w.send(&m).await.unwrap();
        match next_event(&mut rx, Duration::from_secs(5)).await {
            Some(NodeEvent::ClipReceived { sensitive, source_instance, seq, .. }) => {
                assert!(sensitive);
                assert_eq!(source_instance, "fake-inst");
                assert_eq!(seq, 3);
            }
            other => panic!("expected ClipReceived, got {other:?}"),
        }
        node.shutdown().await.unwrap();
    }

    /// Answers LatestRequest with `item` and LatestFetch with `content`,
    /// after `delay`, until the connection closes.
    fn spawn_responder(
        mut r: EncryptedReader,
        mut w: EncryptedWriter,
        item: Option<LatestSummary>,
        content: Option<ClipPayload>,
        delay: Duration,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            while let Ok(m) = r.recv().await {
                let reply = match m {
                    Message::LatestRequest { req_id } => Message::LatestReply { req_id, item: item.clone() },
                    Message::LatestFetch { req_id, .. } => Message::LatestContent {
                        req_id,
                        result: if content.is_some() { FetchStatus::Ok } else { FetchStatus::Gone },
                        payload: content.clone(),
                    },
                    _ => continue,
                };
                tokio::time::sleep(delay).await;
                if w.send(&reply).await.is_err() {
                    break;
                }
            }
        })
    }

    fn summary(age_ms: Option<u64>) -> LatestSummary {
        LatestSummary {
            source: FAKE_ID.into(),
            source_seq: 41,
            source_instance: "fake-inst".into(),
            content_hash: hex::encode(crypto::content_hash(b"from fake")),
            kind: "text".into(),
            bytes: 9,
            age_ms,
            fetchable: true,
        }
    }

    #[tokio::test]
    async fn foreground_pull_ends_when_known_devices_answered() {
        let code = "630012";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (r, w) = online_fake(&node, &mut rx, code, BOTH_CAPS).await;
        let _resp = spawn_responder(r, w, Some(summary(Some(3000))), None, Duration::ZERO);
        let t = std::time::Instant::now();
        let before = protocol::unix_ms();
        let res = node.foreground_pull(&[FAKE_ID.to_string()], Instant::now() + Duration::from_secs(2)).await;
        assert!(t.elapsed() < Duration::from_secs(1), "should not wait for the deadline ({:?})", t.elapsed());
        assert_eq!(res.online.len(), 1);
        assert_eq!(res.without_latest, 0);
        assert!(res.missing_known.is_empty());
        assert_eq!(res.candidates.len(), 1);
        let c = &res.candidates[0];
        assert_eq!(c.from, FAKE_ID);
        assert_eq!(c.from_name, "fake");
        assert_eq!(c.summary, summary(Some(3000)));
        let copied = c.copied_at_ms.unwrap();
        assert!(copied <= before - 3000 + 1000 && copied + 5000 >= before - 3000, "copied_at_ms {copied} vs now {before}");
        assert!(node.inner.pending.lock().unwrap().is_empty());
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn foreground_pull_waits_for_missing_known_until_deadline() {
        let code = "630013";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (r, w) = online_fake(&node, &mut rx, code, BOTH_CAPS).await;
        let _resp = spawn_responder(r, w, None, None, Duration::ZERO);
        let t = std::time::Instant::now();
        let res = node
            .foreground_pull(&[FAKE_ID.to_string(), "offline-dev".to_string()], Instant::now() + Duration::from_millis(700))
            .await;
        let el = t.elapsed();
        assert!(el >= Duration::from_millis(650) && el < Duration::from_millis(1500), "took {el:?}");
        assert_eq!(res.missing_known, vec!["offline-dev".to_string()]);
        assert!(res.candidates.is_empty(), "a null answer is no candidate");
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn foreground_pull_counts_v040_peers_and_does_not_wait_for_them() {
        let code = "630014";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (_r, _w) = online_fake(&node, &mut rx, code, &[]).await;
        let t = std::time::Instant::now();
        let res = node.foreground_pull(&[FAKE_ID.to_string()], Instant::now() + Duration::from_secs(2)).await;
        assert!(t.elapsed() < Duration::from_millis(500));
        assert_eq!((res.without_latest, res.online.len(), res.candidates.len()), (1, 1, 0));
        assert!(res.missing_known.is_empty());
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn foreground_pull_with_no_known_devices_and_no_peers_ends_at_deadline() {
        let (node, _rx) = Node::start(test_cfg("630015")).await.unwrap();
        let t = std::time::Instant::now();
        let res = node.foreground_pull(&[], Instant::now() + Duration::from_millis(400)).await;
        assert!(t.elapsed() >= Duration::from_millis(350));
        assert!(res.online.is_empty() && res.candidates.is_empty() && res.missing_known.is_empty());
        node.shutdown().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn foreground_pull_asks_peers_that_come_online_during_the_pull() {
        let code = "630016";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let node2 = node.clone();
        let pull = tokio::spawn(async move {
            let t = std::time::Instant::now();
            let res = node2.foreground_pull(&[], Instant::now() + Duration::from_secs(3)).await;
            (res, t.elapsed())
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        let (r, w) = online_fake(&node, &mut rx, code, BOTH_CAPS).await;
        let _resp = spawn_responder(r, w, Some(summary(None)), None, Duration::from_millis(50));
        let (res, el) = pull.await.unwrap();
        assert!(el < Duration::from_secs(2), "the first answer should end the pull ({el:?})");
        assert_eq!(res.candidates.len(), 1);
        assert_eq!(res.candidates[0].copied_at_ms, None, "no age, no time");
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn fetch_latest_gets_content_and_reports_failures() {
        let code = "630017";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        assert!(matches!(
            node.fetch_latest(FAKE_ID, FAKE_ID, 41, Duration::from_secs(1)).await,
            FetchResult::NotConnected
        ));
        let (r, w) = online_fake(&node, &mut rx, code, BOTH_CAPS).await;
        let resp = spawn_responder(r, w, Some(summary(Some(1))), Some(text("from fake")), Duration::ZERO);
        match node.fetch_latest(FAKE_ID, FAKE_ID, 41, Duration::from_secs(5)).await {
            FetchResult::Ok { payload: ClipPayload::Text { text } } => assert_eq!(text, "from fake"),
            other => panic!("expected content, got {other:?}"),
        }
        resp.abort();
        node.shutdown().await.unwrap();

        // A peer that never answers: timeout; answers with a stale req_id are dropped.
        let code = "630018";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (mut r, mut w) = online_fake(&node, &mut rx, code, BOTH_CAPS).await;
        let fetch = {
            let node = node.clone();
            tokio::spawn(async move { node.fetch_latest(FAKE_ID, FAKE_ID, 41, Duration::from_millis(800)).await })
        };
        match recv_non_ping(&mut r, Duration::from_secs(5)).await {
            Ok(Message::LatestFetch { req_id, source, source_seq }) => {
                assert_eq!((source.as_str(), source_seq), (FAKE_ID, 41));
                let wrong = Message::LatestContent { req_id: req_id + 1000, result: FetchStatus::Ok, payload: Some(text("x")) };
                w.send(&wrong).await.unwrap();
            }
            other => panic!("expected LatestFetch, got {other:?}"),
        }
        assert!(matches!(fetch.await.unwrap(), FetchResult::Timeout));
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn fetch_latest_ends_when_the_session_drops() {
        let code = "630019";
        let (node, mut rx) = Node::start(test_cfg(code)).await.unwrap();
        let (mut r, w) = online_fake(&node, &mut rx, code, BOTH_CAPS).await;
        let fetch = {
            let node = node.clone();
            tokio::spawn(async move { node.fetch_latest(FAKE_ID, FAKE_ID, 41, Duration::from_secs(10)).await })
        };
        assert!(matches!(recv_non_ping(&mut r, Duration::from_secs(5)).await, Ok(Message::LatestFetch { .. })));
        let t = std::time::Instant::now();
        drop((r, w));
        assert!(matches!(fetch.await.unwrap(), FetchResult::NotConnected));
        assert!(t.elapsed() < Duration::from_secs(5));
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn dial_all_dials_peers_whatever_the_id_order() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let addr = PeerAddr { addrs: vec!["127.0.0.1".parse().unwrap()], port };
        for dial_all in [false, true] {
            let mut cfg = test_cfg(if dial_all { "630021" } else { "630020" });
            cfg.device_id = "zzzz-phone".into(); // sorts after FAKE_ID
            cfg.dial_all = dial_all;
            assert!(cfg.device_id.as_str() > FAKE_ID);
            let (node, _rx) = Node::start(cfg).await.unwrap();
            node.inner.clone().maybe_dial(FAKE_ID.into(), addr.clone()).await;
            let accepted = tokio::time::timeout(Duration::from_millis(800), listener.accept()).await.is_ok();
            assert_eq!(accepted, dial_all, "dial_all={dial_all}");
            node.shutdown().await.unwrap();
        }
    }

    /// External discovery (plan §4.6 fallback): host-reported records go
    /// through the same classify + dial path as built-in discovery; built-in
    /// nodes ignore them.
    #[tokio::test]
    async fn external_discovery_filters_and_dials() {
        let code = "731904";
        let (b, _eb) = Node::start(NodeConfig { device_id: "ext-b".into(), ..test_cfg(code) }).await.unwrap();
        let (a, mut ea) = Node::start(NodeConfig {
            device_id: "ext-a".into(),
            discovery: DiscoveryMode::External,
            dial_all: true,
            ..test_cfg(code)
        })
        .await
        .unwrap();
        let ad = b.advertisement();
        assert_eq!((ad.instance_name.as_str(), ad.service_type.as_str(), ad.port), ("ext-b", "_localclip._tcp", b.listen_port()));
        let txt = |edit: &dyn Fn(&mut HashMap<String, String>)| {
            let mut t: HashMap<String, String> = ad.txt.iter().cloned().collect();
            edit(&mut t);
            t
        };
        let lo: Vec<std::net::IpAddr> = vec!["127.0.0.1".parse().unwrap()];
        let peer = |t| ExternalPeer { txt: t, addrs: lo.clone(), port: ad.port };

        // Another group, and our own record: ignored.
        a.external_peer_found(peer(txt(&|t| {
            t.insert("gfp".into(), "ffffffffffffffff".into());
        })));
        a.external_peer_found(peer(a.advertisement().txt.into_iter().collect()));
        // Another version: reported, not dialed.
        a.external_peer_found(peer(txt(&|t| {
            t.insert("v".into(), "1".into());
        })));
        match tokio::time::timeout(Duration::from_secs(5), ea.recv()).await {
            Ok(Some(NodeEvent::PeerIncompatible { device_id, version, .. })) => {
                assert_eq!((device_id.as_deref(), version), (Some("ext-b"), 1))
            }
            other => panic!("expected PeerIncompatible, got {other:?}"),
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(a.peers().await.is_empty());

        // The right record: online. (Lost is ignored like mdns Lost; it
        // clears the upgrade notice.)
        a.external_peer_found(peer(txt(&|_| {})));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            match tokio::time::timeout_at(deadline, ea.recv()).await {
                Ok(Some(NodeEvent::PeerOnline(p))) => {
                    assert_eq!(p.device_id, "ext-b");
                    break;
                }
                Ok(Some(_)) => continue,
                other => panic!("expected PeerOnline, got {other:?}"),
            }
        }
        a.external_peer_lost("ext-b");

        // A built-in node ignores host records.
        let (c, _ec) = Node::start(NodeConfig { device_id: "ext-c".into(), dial_all: true, ..test_cfg(code) }).await.unwrap();
        c.external_peer_found(peer(txt(&|_| {})));
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(c.peers().await.is_empty());

        for n in [a, b, c] {
            n.shutdown().await.unwrap();
        }
    }
}

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rand::{rngs::OsRng, RngCore};
use thiserror::Error;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch, Mutex, RwLock};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::crypto::{self, GroupFingerprint, Psk};
use crate::discovery::{self, DiscoveryEvent, DiscoveryHandle};
use crate::protocol::{self, ClipPayload, DeviceId, LoopbackGuard, Message};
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
#[derive(Debug, Clone)]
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
    outbox: Option<mpsc::UnboundedSender<Message>>,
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
    /// `test-support` only: loopback peers dialed by address, skipping mDNS
    /// (CI runners without multicast). Value: a dial/session is running.
    #[cfg(feature = "test-support")]
    static_peers: std::sync::Mutex<HashMap<SocketAddr, bool>>,

    /// Cancels every background task (shutdown / drop).
    cancel: CancellationToken,
    /// Every background task. `None` once shutdown has taken it.
    tasks: std::sync::Mutex<Option<JoinSet<()>>>,
    /// mDNS daemon, registration and browse thread. `None` after shutdown.
    discovery: std::sync::Mutex<Option<DiscoveryHandle>>,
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

        // Start mDNS before spawning anything, so a failure here leaves no
        // half-started tasks (the listener is simply dropped).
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
        let (discovery_handle, mut discovery_rx) = if use_mdns {
            let (h, rx) = discovery::start(
                &cfg.device_id,
                &cfg.device_name,
                &platform,
                &group_fp,
                actual_port,
            )?;
            (Some(h), rx)
        } else {
            (None, mpsc::unbounded_channel().1)
        };

        let (events_tx, events_rx) = mpsc::unbounded_channel();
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
            cancel: CancellationToken::new(),
            tasks: std::sync::Mutex::new(Some(JoinSet::new())),
            discovery: std::sync::Mutex::new(discovery_handle),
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
        // don't form two crossed connections.
        if self.device_id >= peer_id {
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
        if self.is_paused() {
            debug!("paused; not broadcasting text");
            return Ok(());
        }
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let msg = protocol::make_text_update(&self.device_id, seq, text);
        // Text has no size cap of its own; the frame cap applies. Refuse up
        // front instead of failing (and dropping the session) in the writer.
        let frame = json_len(&msg).saturating_add(transport::FRAME_OVERHEAD);
        if frame > transport::MAX_FRAME_BYTES {
            warn!(frame_bytes = frame, "text exceeds frame cap; not broadcasting");
            return Err(BroadcastError::TooLarge { bytes: frame, limit: transport::MAX_FRAME_BYTES });
        }
        let Message::ClipUpdate { content_hash, .. } = &msg else { unreachable!() };
        let mut hash = [0u8; 32];
        hash.copy_from_slice(&hex::decode(content_hash).expect("own hash is hex"));
        {
            let mut guard = self.loopback.lock().await;
            if guard.was_recent(&hash) {
                debug!("suppressing duplicate / loopback");
                return Ok(());
            }
            guard.remember(hash);
        }
        self.send_to_all(&msg).await;
        Ok(())
    }

    async fn broadcast_image(
        &self,
        format: String,
        width: u32,
        height: u32,
        data: Vec<u8>,
    ) -> Result<(), BroadcastError> {
        if data.len() > protocol::MAX_IMAGE_BYTES {
            warn!(bytes = data.len(), "image exceeds size cap; not broadcasting");
            return Err(BroadcastError::TooLarge { bytes: data.len(), limit: protocol::MAX_IMAGE_BYTES });
        }
        if self.is_paused() {
            debug!("paused; not broadcasting image");
            return Ok(());
        }
        let hash = crypto::content_hash(&data);
        {
            let mut guard = self.loopback.lock().await;
            if guard.was_recent(&hash) {
                debug!("suppressing duplicate / loopback image");
                return Ok(());
            }
            guard.remember(hash);
        }
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let msg = protocol::make_image_update(&self.device_id, seq, format, width, height, data);
        self.send_to_all(&msg).await;
        Ok(())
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

    async fn send_to_all(&self, msg: &Message) {
        let peers = self.peers.read().await;
        for (_, slot) in peers.iter() {
            if let Some(tx) = &slot.outbox {
                let _ = tx.send(msg.clone());
            }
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
            capabilities: Vec::new(),
            instance_id: self.instance_id.clone(),
        };
        writer.send(&our_hello).await?;

        // Expect their Hello.
        let their_hello = tokio::time::timeout(PEER_TIMEOUT, reader.recv())
            .await
            .map_err(|_| anyhow::anyhow!("timed out waiting for Hello"))??;
        let (peer_id, peer_name, peer_platform, peer_version, peer_channel, peer_instance) = match their_hello {
            Message::Hello {
                protocol_version,
                device_id,
                device_name,
                group_fingerprint,
                platform,
                channel,
                instance_id,
                ..
            } => {
                let ours = crypto::fingerprint_hex(&self.group_fp);
                if group_fingerprint != ours {
                    anyhow::bail!("peer group fingerprint mismatch");
                }
                (device_id, device_name, platform, protocol_version, channel, instance_id)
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

        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Message>();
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
                let msg = tokio::select! {
                    biased;
                    _ = writer_cancel.cancelled() => break,
                    msg = out_rx.recv() => match msg {
                        Some(m) => m,
                        None => break,
                    },
                    _ = ping.tick() => Message::Ping,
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
                        });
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
        w.send_raw_json(br#"{"type":"LatestRequest","want":"text"}"#).await.unwrap();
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
}

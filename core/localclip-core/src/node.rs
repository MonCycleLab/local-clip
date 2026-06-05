use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex, RwLock};
use tracing::{debug, info, warn};

use crate::crypto::{self, GroupFingerprint, Psk};
use crate::discovery::{self, DiscoveryEvent};
use crate::protocol::{self, ClipPayload, DeviceId, LoopbackGuard, Message};
use crate::transport;

/// How often the writer task emits a heartbeat ping.
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);
/// If no message (including pings) arrives within this window, treat the
/// connection as dead and mark the peer offline.
const PEER_TIMEOUT: Duration = Duration::from_secs(15);
/// How often the reconnect sweep retries dialing known-but-disconnected peers.
const RECONNECT_INTERVAL: Duration = Duration::from_secs(5);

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
}

/// Information about a peer currently known to us.
#[derive(Debug, Clone)]
pub struct PeerInfo {
    pub device_id: DeviceId,
    pub device_name: String,
    pub online: bool,
}

/// Events the [`Node`] emits to the embedder.
#[derive(Debug, Clone)]
pub enum NodeEvent {
    PeerOnline(PeerInfo),
    PeerOffline { device_id: DeviceId },
    /// A clipboard update arrived from a peer. The embedder should write this
    /// to the local clipboard.
    ClipReceived {
        from: DeviceId,
        from_name: String,
        timestamp_ms: u64,
        payload: ClipPayload,
    },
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
}

/// Addresses at which a peer was last seen advertising over mDNS.
#[derive(Debug, Clone)]
struct PeerAddr {
    addrs: Vec<IpAddr>,
    port: u16,
}

/// The main object the embedder owns. Spawns background tasks for the listener,
/// mDNS discovery, the reconnect sweep, and one read+write pair per connected
/// peer.
pub struct Node {
    pub device_id: DeviceId,
    pub device_name: String,
    psk: Psk,
    group_fp: GroupFingerprint,
    listen_port: u16,

    seq: AtomicU64,
    loopback: Arc<Mutex<LoopbackGuard>>,
    peers: Arc<RwLock<HashMap<DeviceId, PeerSlot>>>,
    /// Last-known address per discovered peer, used by the reconnect sweep so
    /// we keep retrying even if mDNS doesn't re-resolve.
    discovered: Arc<RwLock<HashMap<DeviceId, PeerAddr>>>,
    /// Device IDs we refuse to sync with ("kicked").
    blocklist: Arc<RwLock<HashSet<DeviceId>>>,
    /// Monotonic id handed to each peer session so duplicate-connection
    /// cleanup can tell whether it still owns the slot.
    next_session_id: AtomicU64,
    events_tx: mpsc::UnboundedSender<NodeEvent>,
}

impl Node {
    /// Start the node. Spawns background tasks; returns an Arc to the node
    /// plus the event receiver.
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

        let (events_tx, events_rx) = mpsc::unbounded_channel();

        let node = Arc::new(Self {
            device_id: cfg.device_id.clone(),
            device_name: cfg.device_name.clone(),
            psk,
            group_fp,
            listen_port: actual_port,
            seq: AtomicU64::new(unix_ms_seq_start()),
            loopback: Arc::new(Mutex::new(LoopbackGuard::new())),
            peers: Arc::new(RwLock::new(HashMap::new())),
            discovered: Arc::new(RwLock::new(HashMap::new())),
            blocklist: Arc::new(RwLock::new(cfg.blocked_device_ids.iter().cloned().collect())),
            next_session_id: AtomicU64::new(1),
            events_tx,
        });

        info!(
            device_id = %node.device_id,
            device_name = %node.device_name,
            port = actual_port,
            group_fp = %crypto::fingerprint_hex(&group_fp),
            "node starting"
        );

        // Start the accept loop.
        {
            let node = node.clone();
            tokio::spawn(async move {
                loop {
                    match listener.accept().await {
                        Ok((stream, peer_addr)) => {
                            debug!(%peer_addr, "incoming connection");
                            let node = node.clone();
                            tokio::spawn(async move {
                                if let Err(e) = node.handle_inbound(stream).await {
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

        // Start mDNS discovery.
        let (_daemon, mut discovery_rx) = discovery::start(
            &node.device_id,
            &node.device_name,
            &node.group_fp,
            node.listen_port,
        )?;
        // Keep the daemon alive for the process lifetime by leaking it.
        // (Dropping it would unregister our service.) Acceptable for our use.
        Box::leak(Box::new(_daemon));

        {
            let node = node.clone();
            tokio::spawn(async move {
                while let Some(evt) = discovery_rx.recv().await {
                    match evt {
                        DiscoveryEvent::Found(peer) => {
                            debug!(?peer, "discovery: peer found");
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
                        }
                    }
                }
            });
        }

        // Reconnect sweep: periodically redial known peers we aren't connected
        // to. This is what makes the mesh self-heal after a transient drop or a
        // failed initial dial (e.g. the wrong network interface answered first).
        {
            let node = node.clone();
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(RECONNECT_INTERVAL);
                tick.tick().await; // consume the immediate first tick
                loop {
                    tick.tick().await;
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
                }
            });
        }

        Ok((node, events_rx))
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
        let node = self.clone();
        tokio::spawn(async move {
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

    /// Broadcast a clipboard text update originating locally.
    /// No-op if the same content was just seen (loopback suppression).
    pub async fn broadcast_text(&self, text: String) {
        let hash = crypto::content_hash(text.as_bytes());
        {
            let mut guard = self.loopback.lock().await;
            if guard.was_recent(&hash) {
                debug!("suppressing duplicate / loopback");
                return;
            }
            guard.remember(hash);
        }
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let msg = protocol::make_text_update(&self.device_id, seq, text);
        self.send_to_all(&msg).await;
    }

    /// Broadcast an image clipboard update originating locally. `data` should
    /// already be encoded in `format` (e.g. PNG bytes). No-op for loopback or
    /// oversized images.
    pub async fn broadcast_image(&self, format: String, width: u32, height: u32, data: Vec<u8>) {
        if data.len() > protocol::MAX_IMAGE_BYTES {
            warn!(bytes = data.len(), "image exceeds size cap; not broadcasting");
            return;
        }
        let hash = crypto::content_hash(&data);
        {
            let mut guard = self.loopback.lock().await;
            if guard.was_recent(&hash) {
                debug!("suppressing duplicate / loopback image");
                return;
            }
            guard.remember(hash);
        }
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let msg = protocol::make_image_update(&self.device_id, seq, format, width, height, data);
        self.send_to_all(&msg).await;
    }

    /// Kick a device: refuse future connections, drop any live one, and stop
    /// dialing it. The reader loop notices the blocklist within a heartbeat
    /// interval and closes the connection; we also mute it immediately.
    pub async fn block_device(&self, device_id: &str) {
        self.blocklist.write().await.insert(device_id.to_string());
        // Keep the discovered address: the blocklist check in `maybe_dial`
        // prevents dialing while blocked, and retaining it lets us reconnect
        // immediately after `unblock_device` without waiting for mDNS.
        self.mark_peer_offline(device_id).await;
        // Forget the slot entirely so it disappears from peers() snapshots.
        self.peers.write().await.remove(device_id);
        info!(%device_id, "device blocked (kicked)");
    }

    /// Reverse [`block_device`]. The peer may reconnect on the next sweep.
    pub async fn unblock_device(&self, device_id: &str) {
        self.blocklist.write().await.remove(device_id);
        info!(%device_id, "device unblocked");
    }

    /// The TCP port we're actually listening on (may differ from the requested
    /// port if it was taken). The host should persist this and reuse it.
    pub fn listen_port(&self) -> u16 {
        self.listen_port
    }

    /// Snapshot of all currently-known peers (online or offline).
    pub async fn peers(&self) -> Vec<PeerInfo> {
        self.peers
            .read()
            .await
            .values()
            .map(|p| p.info.clone())
            .collect()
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
        let enc = transport::handshake(stream, &self.psk).await?;
        self.run_peer_session(enc).await
    }

    async fn handle_inbound(self: Arc<Self>, stream: TcpStream) -> anyhow::Result<()> {
        let enc = transport::handshake(stream, &self.psk).await?;
        self.run_peer_session(enc).await
    }

    /// Drive a freshly-handshaked connection: exchange Hellos, then loop
    /// reading messages and writing outbound messages until the connection
    /// drops.
    async fn run_peer_session(
        self: Arc<Self>,
        stream: crate::transport::EncryptedStream,
    ) -> anyhow::Result<()> {
        let (mut reader, mut writer) = stream.split();

        // Send our Hello first. Both peers do the same dance; sends complete
        // to the kernel buffer immediately so this doesn't deadlock.
        let our_hello = Message::Hello {
            protocol_version: protocol::PROTOCOL_VERSION,
            device_id: self.device_id.clone(),
            device_name: self.device_name.clone(),
            group_fingerprint: crypto::fingerprint_hex(&self.group_fp),
        };
        writer.send(&our_hello).await?;

        // Expect their Hello.
        let their_hello = reader.recv().await?;
        let (peer_id, peer_name) = match their_hello {
            Message::Hello {
                device_id,
                device_name,
                group_fingerprint,
                ..
            } => {
                let ours = crypto::fingerprint_hex(&self.group_fp);
                if group_fingerprint != ours {
                    anyhow::bail!("peer group fingerprint mismatch");
                }
                (device_id, device_name)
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

        // De-dupe: if we already have a live connection to this peer (e.g. both
        // sides raced past tie-break), keep the existing one and close this.
        {
            let peers = self.peers.read().await;
            if let Some(existing) = peers.get(&peer_id) {
                if existing.outbox.is_some() {
                    debug!(%peer_id, "duplicate connection; dropping new one");
                    return Ok(());
                }
            }
        }

        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Message>();
        let info = PeerInfo {
            device_id: peer_id.clone(),
            device_name: peer_name.clone(),
            online: true,
        };
        let session_id = self.next_session_id.fetch_add(1, Ordering::Relaxed);
        {
            let mut peers = self.peers.write().await;
            peers.insert(
                peer_id.clone(),
                PeerSlot {
                    info: info.clone(),
                    outbox: Some(out_tx),
                    session_id,
                },
            );
        }
        let _ = self.events_tx.send(NodeEvent::PeerOnline(info));

        // Writer task drains the outbox and emits periodic heartbeats so the
        // peer can detect a silently-dead link.
        let writer_task = tokio::spawn(async move {
            let mut ping = tokio::time::interval(HEARTBEAT_INTERVAL);
            ping.tick().await; // consume the immediate first tick
            loop {
                tokio::select! {
                    msg = out_rx.recv() => match msg {
                        Some(m) => {
                            if let Err(e) = writer.send(&m).await {
                                warn!(error = %e, "send failed; closing writer");
                                break;
                            }
                        }
                        None => break,
                    },
                    _ = ping.tick() => {
                        if writer.send(&Message::Ping).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });

        let read_result: Result<(), anyhow::Error> = loop {
            // If this peer got kicked while connected, drop the link. The check
            // runs at least every heartbeat interval (pings keep the loop awake).
            if self.blocklist.read().await.contains(&peer_id) {
                break Err(anyhow::anyhow!("peer was blocked"));
            }
            let recv = tokio::time::timeout(PEER_TIMEOUT, reader.recv()).await;
            let msg = match recv {
                Ok(m) => m,
                Err(_) => break Err(anyhow::anyhow!("peer timed out (no heartbeat)")),
            };
            match msg {
                Ok(Message::Ping) => {
                    // Liveness only; nothing to do.
                }
                Ok(Message::ClipUpdate {
                    source,
                    timestamp_ms,
                    content_hash,
                    payload,
                    ..
                }) => {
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
                    let _ = self.events_tx.send(NodeEvent::ClipReceived {
                        from: source,
                        from_name: peer_name.clone(),
                        timestamp_ms,
                        payload,
                    });
                }
                Ok(Message::Hello { .. }) => {
                    // Unexpected mid-session; ignore.
                }
                Err(e) => break Err(e.into()),
            }
        };

        if let Err(e) = read_result {
            debug!(error = %e, %peer_id, session_id, "peer reader closed");
        }
        writer_task.abort();
        // Only mark offline if the slot is still OURS. A later session may
        // have replaced us; in that case it owns the connection now and we
        // must not touch its outbox.
        self.mark_peer_offline_if_session_matches(&peer_id, session_id).await;
        Ok(())
    }

    /// Mark offline regardless of who currently owns the slot. Used by the
    /// kick path, where we explicitly want to drop the peer.
    async fn mark_peer_offline(&self, device_id: &str) {
        let mut peers = self.peers.write().await;
        if let Some(slot) = peers.get_mut(device_id) {
            if slot.info.online {
                slot.info.online = false;
                slot.outbox = None;
                let _ = self.events_tx.send(NodeEvent::PeerOffline {
                    device_id: device_id.to_string(),
                });
            }
        }
    }

    /// Cleanup variant called by a peer session when its TCP closes. Avoids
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
                let _ = self.events_tx.send(NodeEvent::PeerOffline {
                    device_id: device_id.to_string(),
                });
            }
        }
    }
}

fn unix_ms_seq_start() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

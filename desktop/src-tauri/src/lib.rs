//! Desktop app backend (macOS and Windows), plan §5.
//!
//! - [`group::Group`] owns membership and the node lifecycle (§5.4, §5.7).
//! - [`Controller`] adds what the panel shows: online peers, the UiState
//!   snapshot pushed as `localclip://state` (§5.6), and the Tauri commands.
//! - The clipboard listener ([`watch`]) is created once at startup and hands
//!   content to whatever node is current (§5.7); [`clip`] does the reads,
//!   writes and the host-side loopback guard (§6.1), [`perm`] the macOS
//!   permission state (§6.2), [`recent`] the last 3 clips (§7.1).
//! - [`panel`] is the tray and the on-demand panel window (§5.2, §5.3).

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};
use std::sync::{Arc, Mutex as StdMutex};

use localclip_core::node::BroadcastError;
use localclip_core::{ClipPayload, Node, NodeConfig, NodeEvent};
use once_cell::sync::OnceCell;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;
use tracing::{info, warn};

mod clip;
mod current;
mod group;
mod netmon;
mod panel;
mod perm;
mod recent;
mod secret;
mod store;
mod watch;

use group::{BoxFuture, Events, Group, GroupError, NodeOps, Phase, Run, Started};

// ---- Persistent runtime -------------------------------------------------

fn runtime() -> &'static Runtime {
    static RT: OnceCell<Runtime> = OnceCell::new();
    RT.get_or_init(|| Runtime::new().expect("failed to create tokio runtime"))
}

// ---- Real node layer ----------------------------------------------------

pub struct RealOps;

impl NodeOps for RealOps {
    type Handle = Arc<Node>;
    fn start(&self, cfg: NodeConfig) -> BoxFuture<'_, anyhow::Result<(Arc<Node>, Events)>> {
        Box::pin(async move { Ok(Node::start(cfg).await?) })
    }
    fn stop<'a>(&'a self, h: &'a Arc<Node>) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(async move { Ok(h.shutdown().await?) })
    }
    fn block<'a>(&'a self, h: &'a Arc<Node>, id: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move { h.block_device(id).await })
    }
    fn set_paused(&self, h: &Arc<Node>, paused: bool) {
        h.set_paused(paused);
        if paused {
            // Paused: nothing is offered as the current clip (plan §8).
            h.invalidate_latest();
        }
    }
}

// ---- UiState (§5.6; fields filled by later steps stay at their defaults) --

#[derive(Debug, Clone, Serialize)]
pub struct DeviceUi {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub is_self: bool,
    pub needs_update: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SelfDevice {
    pub id: String,
    pub name: String,
    pub platform: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UiState {
    pub phase: Phase,
    pub status: &'static str,
    pub app_version: String,
    pub device: SelfDevice,
    /// Only while joined, for display.
    pub group_code: Option<String>,
    pub devices: Vec<DeviceUi>,
    pub syncing_count: usize,
    pub incompatible_notice: Option<String>,
    pub recent: Vec<recent::RecentItem>,
    pub clipboard_permission: perm::Perm,
    /// Primary button of the permission notice: "allow" (read once to get
    /// the system prompt) or "open_settings"; null when there's no notice.
    pub clipboard_action: Option<&'static str>,
    /// Secondary "Try again" next to "Open System Settings": the read after
    /// "Allow access" stayed blocked, and another read (same as Allow access)
    /// may still clear it.
    pub clipboard_retry: bool,
    pub autostart: bool,
    pub banner: Option<group::Banner>,
    /// Transient notice (§7.2). Stays until dismissed or 5 minutes old, so a
    /// panel opened later still shows it.
    pub toast: Option<Toast>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Toast {
    pub id: u64,
    pub kind: &'static str,
    pub message: String,
}

/// A toast shown when the panel next opens is only worth it this long.
const TOAST_TTL: Duration = Duration::from_secs(5 * 60);

/// The panel notice for devices of our group that run an older protocol
/// (§7.3); several are merged into one line.
fn incompatible_notice(names: &[String]) -> Option<String> {
    match names {
        [] => None,
        [one] => Some(format!("{one} is running an older LocalClip. Update it to sync.")),
        many => Some(format!("{} devices are running an older LocalClip. Update them to sync.", many.len())),
    }
}

/// Peers of the current node, tagged with its generation so a stopped
/// node's late events are ignored.
#[derive(Debug, Default)]
struct Peers {
    generation: u64,
    /// id -> (name, platform)
    online: HashMap<String, (String, String)>,
    /// Same group, older protocol (§7.3): id (or name if the id is unknown)
    /// -> name.
    incompatible: BTreeMap<String, String>,
}

impl Peers {
    fn reset(&mut self, generation: u64) {
        *self = Peers { generation, ..Default::default() };
    }
}

// ---- Controller -----------------------------------------------------------

/// Tauri-managed singleton.
pub struct Controller {
    inner: Arc<ControllerInner>,
}

struct ControllerInner {
    group: Group<RealOps>,
    peers: StdMutex<Peers>,
    toast: StdMutex<Option<(Toast, Instant)>>,
    /// Clipboard reads/writes and the host-side loopback guard (§6.1).
    host: clip::Host,
    /// What the node offers as the current clip (v0.5.0 §8).
    current: current::Current,
    /// Last 3 clips, and the group they belong to (cleared on a switch).
    recent: StdMutex<(Option<String>, recent::Recent)>,
    perm: StdMutex<perm::PermState>,
    /// Push a fresh snapshot to the panel.
    changed: mpsc::UnboundedSender<()>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl ControllerInner {
    async fn current_node(&self) -> Option<Arc<Node>> {
        self.group.with_node(|n| n.clone()).await
    }

    fn snapshot_state(&self) -> UiState {
        let g = self.group.snapshot();
        let perm = *self.perm.lock().unwrap();
        let st = self.group.store.get();
        let platform = localclip_core::node::default_platform().to_string();
        let mut devices = vec![DeviceUi {
            id: st.device_id.clone(),
            name: st.device_name.clone(),
            platform: platform.clone(),
            is_self: true,
            needs_update: false,
        }];
        let (mut peers, old): (Vec<DeviceUi>, Vec<DeviceUi>) = {
            let p = self.peers.lock().unwrap();
            if p.generation == g.generation && !g.no_network {
                let online = p.online.iter().map(|(id, (name, platform))| DeviceUi {
                    id: id.clone(),
                    name: name.clone(),
                    platform: platform.clone(),
                    is_self: false,
                    needs_update: false,
                });
                let old = p.incompatible.iter().map(|(id, name)| DeviceUi {
                    id: id.clone(),
                    name: name.clone(),
                    platform: String::new(), // a v1 device doesn't say
                    is_self: false,
                    needs_update: true,
                });
                (online.collect(), old.collect())
            } else {
                (Vec::new(), Vec::new())
            }
        };
        peers.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        let n_peers = peers.len();
        let notice = incompatible_notice(&old.iter().map(|d| d.name.clone()).collect::<Vec<_>>());
        devices.extend(peers);
        devices.extend(old);
        let joined = g.phase == Phase::Joined;
        let toast = {
            let mut t = self.toast.lock().unwrap();
            if t.as_ref().is_some_and(|(_, at)| at.elapsed() > TOAST_TTL) {
                *t = None;
            }
            t.as_ref().map(|(toast, _)| toast.clone())
        };
        let status = match g.run {
            Run::Starting => "starting",
            Run::Error => "error",
            _ if g.no_network => "no_network",
            _ if !joined => "waiting_for_devices",
            _ if st.paused => "paused",
            _ if n_peers > 0 => "syncing",
            _ => "waiting_for_devices",
        };
        UiState {
            phase: g.phase,
            status,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            device: SelfDevice { id: st.device_id, name: st.device_name, platform },
            group_code: if joined { g.code } else { None },
            devices,
            syncing_count: if joined { 1 + n_peers } else { 0 },
            incompatible_notice: if joined { notice } else { None },
            recent: self.recent.lock().unwrap().1.items(),
            clipboard_permission: perm.perm,
            clipboard_action: perm.action(),
            clipboard_retry: perm.can_retry(),
            autostart: st.autostart,
            banner: g.banner,
            toast,
        }
    }

    fn show_toast(&self, kind: &'static str, message: String) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        *self.toast.lock().unwrap() = Some((Toast { id, kind, message }, Instant::now()));
        let _ = self.changed.send(());
    }

    fn handle_event(self: &Arc<Self>, generation: u64, evt: NodeEvent) -> bool {
        match evt {
            NodeEvent::PeerOnline(p) => {
                let mut o = self.peers.lock().unwrap();
                if o.generation != generation {
                    return false;
                }
                o.incompatible.remove(&p.device_id);
                o.online.insert(p.device_id, (p.device_name, p.platform));
                true
            }
            NodeEvent::PeerOffline { device_id } => {
                let mut o = self.peers.lock().unwrap();
                o.generation == generation && o.online.remove(&device_id).is_some()
            }
            NodeEvent::PeerIncompatible { device_id, device_name, version } => {
                let mut o = self.peers.lock().unwrap();
                if o.generation != generation {
                    return false;
                }
                let name = device_name.clone().unwrap_or_else(|| "A device".to_string());
                let key = device_id.or(device_name).unwrap_or_else(|| "unknown".to_string());
                info!(device = %key, version, "device in this group needs an update");
                o.incompatible.insert(key, name);
                true
            }
            NodeEvent::PeerIncompatibleGone { device_id } => {
                let mut o = self.peers.lock().unwrap();
                o.generation == generation && o.incompatible.remove(&device_id).is_some()
            }
            // A phone fetches a current clip over the in-memory limit: read
            // the clipboard now, off the event loop (plan §8).
            NodeEvent::LatestReadRequested { req_id, hash } => {
                let Some(node) = self.group.try_with_node(|n| n.clone()) else { return false };
                let perm = self.perm.lock().unwrap().perm;
                let allowed = matches!(perm, perm::Perm::Ok | perm::Perm::NotApplicable);
                let inner = self.clone();
                runtime().spawn_blocking(move || {
                    inner.current.read_requested(&*node, req_id, &hash, allowed, || inner.host.read_now());
                });
                false
            }
            NodeEvent::DiscoveryDenied => false,
            NodeEvent::ClipReceived { from, from_name, payload, seq, source_instance, sensitive, .. } => {
                let platform = {
                    let o = self.peers.lock().unwrap();
                    if o.generation != generation {
                        return false;
                    }
                    o.online.get(&from).map(|p| p.1.clone()).unwrap_or_default()
                };
                // Last check right before touching the clipboard (§4.2): an
                // event queued before a pause or a kick must not land.
                let st = self.group.store.get();
                if st.paused || st.blocked_ids().contains(&from) {
                    return false;
                }
                let source = recent::Source { name: from_name.clone(), platform, is_self: false };
                let node = self.group.try_with_node(|n| n.clone());
                // Received content written: it becomes the current clip
                // (not if sensitive, §5.5).
                let applied = |norm_hash: &str| {
                    if let Some(n) = &node {
                        let r = current::Received {
                            from: &from,
                            source_instance: &source_instance,
                            seq,
                            sensitive,
                            payload: &payload,
                        };
                        self.current.applied(&**n, r, norm_hash);
                    }
                };
                let added = match &payload {
                    ClipPayload::Text { text } => match self.host.write_text_marked(text, sensitive) {
                        Ok(()) => {
                            let hash = clip::text_hash(text);
                            applied(&hash);
                            Some(recent::text_item(hash, text, source, now_ms()))
                        }
                        Err(e) => {
                            warn!(error = %e, "couldn't write received text to the clipboard");
                            self.show_toast("error", format!("Couldn't paste content from {from_name}"));
                            None
                        }
                    },
                    ClipPayload::Image { data, .. } => match self.host.write_png_marked(data, sensitive) {
                        Ok((clip::Content::Image { width, height, rgba }, hash)) => {
                            applied(&hash);
                            Some(recent::image_item(hash, width, height, &rgba, data.clone(), source, now_ms()))
                        }
                        Ok(_) => None,
                        Err(e) => {
                            warn!(error = %e, bytes = data.len(), "couldn't write received image to the clipboard");
                            self.show_toast("error", format!("Couldn't paste content from {from_name}"));
                            None
                        }
                    },
                    ClipPayload::Unknown => None,
                };
                match added {
                    // Sensitive content is written but not listed (§5.5).
                    Some(_) if sensitive => false,
                    Some((item, original)) => {
                        self.add_recent(item, original);
                        true
                    }
                    None => false,
                }
            }
        }
    }

    fn add_recent(&self, item: recent::RecentItem, original: recent::Original) {
        let code = self.group.snapshot().code;
        let mut r = self.recent.lock().unwrap();
        if r.0 != code {
            return; // the group changed meanwhile
        }
        r.1.add(item, original);
    }

    /// The listener should read the clipboard: joined, running, not paused.
    fn wants_local(&self) -> bool {
        let g = self.group.snapshot();
        g.phase == Phase::Joined && g.run == Run::Running && !self.group.store.get().paused
    }

    /// Query `accessBehavior` and step the permission state with `step`;
    /// pushes a snapshot when it changed. Returns the new state.
    fn refresh_perm(&self, step: impl FnOnce(perm::PermState, perm::Access) -> perm::PermState) -> perm::PermState {
        let Some(access) = perm::query() else {
            return *self.perm.lock().unwrap();
        };
        let (before, after) = {
            let mut p = self.perm.lock().unwrap();
            let before = *p;
            *p = step(before, access);
            (before, *p)
        };
        if before.perm != after.perm || before.prompted != after.prompted {
            info!(from = ?before.perm, to = ?after.perm, "clipboard permission changed");
            let _ = self.changed.send(());
        }
        after
    }

    /// A local clipboard change: read it (unless it's our own write coming
    /// back) and send it through the current node. Runs on the listener
    /// thread. Returns whether the read was slow (D37).
    fn local_changed(self: &Arc<Self>) -> bool {
        let (local, stat) = self.host.take_local();
        let slow = stat.is_some_and(|s| s.slow());
        if let Some(st) = stat {
            tracing::debug!(elapsed_ms = st.elapsed.as_millis() as u64, bytes = st.bytes, slow, "clipboard read");
        }
        // Sensitive content and our own writes read back are neither sent
        // nor made the current clip (M14, D27).
        if let clip::Local::Copy(content, hash) = local {
            self.send_local(content, hash);
        }
        slow
    }

    fn send_local(self: &Arc<Self>, content: clip::Content, hash: String) {
        let Some(node) = self.group.try_with_node(|n| n.clone()) else {
            return; // no node, or a switch is running: dropped (§5.7)
        };
        let st = self.group.store.get();
        let source = recent::Source {
            name: st.device_name,
            platform: localclip_core::node::default_platform().to_string(),
            is_self: true,
        };
        let inner = self.clone();
        match content {
            clip::Content::Text(text) => {
                // The current clip, whether or not anyone is online (§8).
                self.current.local(&*node, ClipPayload::Text { text: text.clone() }, &hash);
                runtime().spawn(async move {
                    match node.broadcast_text(text.clone()).await {
                        Ok(()) => {
                            let (item, original) = recent::text_item(hash, &text, source, now_ms());
                            inner.add_recent(item, original);
                            let _ = inner.changed.send(());
                        }
                        Err(e) => warn!(error = %e, "text not sent"),
                    }
                });
            }
            clip::Content::Image { width, height, rgba } => {
                // Always PNG on the wire (§6.1).
                let png = match clip::encode_png(width, height, rgba.clone()) {
                    Ok(p) => p,
                    Err(e) => {
                        warn!(error = %e, "encode-to-png failed");
                        return;
                    }
                };
                self.current.local(
                    &*node,
                    ClipPayload::Image { format: "png".into(), width, height, data: png.clone() },
                    &hash,
                );
                runtime().spawn(async move {
                    match node.broadcast_image("png".into(), width, height, png.clone()).await {
                        Ok(()) => {
                            let (item, original) =
                                recent::image_item(hash, width, height, &rgba, png, source, now_ms());
                            inner.add_recent(item, original);
                            let _ = inner.changed.send(());
                        }
                        Err(e @ BroadcastError::TooLarge { .. }) => {
                            warn!(error = %e, "image not sent");
                            inner.show_toast("warning", "Image too large to sync (max 32 MB).".to_string());
                        }
                    }
                });
            }
        }
    }
}

fn push_state(app: &AppHandle, inner: &ControllerInner) {
    // Only while the panel exists (§5.6).
    if app.get_webview_window(panel::PANEL).is_some() {
        let _ = app.emit("localclip://state", inner.snapshot_state());
    }
}

/// Build the controller and its background tasks: state pushes, one event
/// pump per started node, and the (single) clipboard listener.
fn build_controller(app: &AppHandle) -> anyhow::Result<Controller> {
    let dir = app.path().app_config_dir()?;
    let store = store::Store::load(&dir)?;
    let secret = secret::platform_store(dir);
    let (change_tx, mut change_rx) = mpsc::unbounded_channel::<()>();
    let changed = change_tx.clone();
    let (started_tx, mut started_rx) = mpsc::unbounded_channel::<Started>();
    let group = Group::new(
        store,
        secret,
        RealOps,
        env!("CARGO_PKG_VERSION").to_string(),
        Box::new(move || {
            let _ = change_tx.send(());
        }),
        Box::new(move |s| {
            let _ = started_tx.send(s);
        }),
    );
    let inner = Arc::new(ControllerInner {
        group,
        peers: StdMutex::new(Peers::default()),
        toast: StdMutex::new(None),
        host: clip::Host::default(),
        current: current::Current::default(),
        recent: StdMutex::new((None, recent::Recent::default())),
        perm: StdMutex::new(perm::initial()),
        changed,
    });
    #[cfg(debug_assertions)]
    perm::init_fake_from_env();

    {
        let (inner, app) = (inner.clone(), app.clone());
        runtime().spawn(async move {
            while change_rx.recv().await.is_some() {
                push_state(&app, &inner);
            }
        });
    }
    {
        let (inner, app) = (inner.clone(), app.clone());
        runtime().spawn(async move {
            while let Some(Started { generation, mut events }) = started_rx.recv().await {
                inner.peers.lock().unwrap().reset(generation);
                // A new node starts with no current clip.
                inner.current.reset();
                {
                    // New or other group: the recent list starts empty (§5.7
                    // step 4, D17). A restart in the same group keeps it.
                    let code = inner.group.snapshot().code;
                    let mut r = inner.recent.lock().unwrap();
                    if r.0 != code {
                        r.0 = code;
                        r.1.clear();
                    }
                }
                if let Some(node) = inner.current_node().await {
                    inner.group.remember_port(node.listen_port());
                }
                let (inner, app) = (inner.clone(), app.clone());
                runtime().spawn(async move {
                    while let Some(evt) = events.recv().await {
                        if inner.handle_event(generation, evt) {
                            push_state(&app, &inner);
                        }
                    }
                });
            }
        });
    }
    watch::spawn(inner.clone());
    spawn_netmon(inner.clone());
    {
        let inner = inner.clone();
        runtime().spawn(async move {
            inner.group.startup().await;
            // Debug builds only (like LOCALCLIP_FAKE_ACCESS_BEHAVIOR, §6.2):
            // create a group without clicking, for local verification. Not
            // compiled into release builds.
            #[cfg(debug_assertions)]
            if std::env::var("LOCALCLIP_DEBUG_CREATE_GROUP").as_deref() == Ok("1")
                && inner.group.snapshot().phase == Phase::Empty
            {
                if let Err(e) = inner.group.create_group().await {
                    warn!(error = %e, "debug create_group failed");
                }
            }
            // Same, joining a given code (e.g. one a CLI peer generated).
            #[cfg(debug_assertions)]
            if let Ok(code) = std::env::var("LOCALCLIP_DEBUG_JOIN_CODE") {
                if let Err(e) = inner.group.join_group(&code).await {
                    warn!(error = %e, "debug join_group failed");
                }
            }
        });
    }
    #[cfg(debug_assertions)]
    if std::env::var("LOCALCLIP_DEBUG_STDIN").as_deref() == Ok("1") {
        debug_stdin(inner.clone());
    }
    Ok(Controller { inner })
}

/// Debug builds only: drive the controller from stdin for local checks
/// without clicking (`kick <id>`, `new-group`, `pause`, `resume`,
/// `access <value>`, `read-delay <ms>`, `allow`, `state`). `allow` is the
/// "Allow access" button. `state` prints the UiState with the group
/// code blanked. Not compiled into release builds.
#[cfg(debug_assertions)]
fn debug_stdin(inner: Arc<ControllerInner>) {
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            let (cmd, arg) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
            let inner = inner.clone();
            let res: Result<(), String> = runtime().block_on(async move {
                match cmd {
                    "kick" => {
                        inner.group.stop_syncing(arg).await.map_err(code_of)?;
                        inner.peers.lock().unwrap().online.remove(arg);
                    }
                    "new-group" => inner.group.create_group().await.map_err(code_of)?,
                    "pause" => inner.group.set_paused(true).await.map_err(code_of)?,
                    "resume" => inner.group.set_paused(false).await.map_err(code_of)?,
                    "access" => {
                        *perm::FAKE.lock().unwrap() = perm::Access::parse(arg);
                        inner.refresh_perm(perm::on_query);
                    }
                    "read-delay" => {
                        let ms = arg.parse::<u64>().map_err(|_| "expected milliseconds".to_string())?;
                        perm::FAKE_READ_DELAY_MS.store(ms, std::sync::atomic::Ordering::Relaxed);
                    }
                    "allow" => inner.allow_clipboard_access(),
                    "state" => {
                        let mut v = serde_json::to_value(inner.snapshot_state()).unwrap();
                        v["group_code"] = serde_json::Value::Null;
                        for r in v["recent"].as_array_mut().into_iter().flatten() {
                            r["thumb_data_url"] = serde_json::Value::Null;
                        }
                        println!("STATE {v}");
                    }
                    _ => return Err(format!("unknown command {cmd}")),
                }
                Ok(())
            });
            println!("DEBUG {cmd} -> {res:?}");
        }
    });
}

// ---- Network monitor (§7.4) ---------------------------------------------

fn spawn_netmon(inner: Arc<ControllerInner>) {
    runtime().spawn(async move {
        let mut m = netmon::Monitor::default();
        let mut last: Option<Vec<String>> = None;
        loop {
            let sample = tokio::task::spawn_blocking(netmon::sample).await.ok().flatten();
            let sig = match sample {
                Some(ifs) => Some(netmon::signature(&ifs, netmon::OS)),
                None => {
                    warn!("network interface sample failed; keeping the last state");
                    None
                }
            };
            if sig.is_some() && sig != last {
                tracing::debug!(target: "netmon", signature = ?sig, "usable LAN changed");
                last = sig.clone();
            }
            match m.step(sig, Instant::now()) {
                netmon::Action::None => {}
                netmon::Action::Down => {
                    inner.group.network_down().await;
                    let generation = inner.group.snapshot().generation;
                    inner.peers.lock().unwrap().reset(generation);
                    let _ = inner.changed.send(());
                }
                netmon::Action::Restart => inner.group.network_up().await,
            }
            tokio::time::sleep(netmon::SAMPLE).await;
        }
    });
}

// ---- Tauri commands (§5.5) --------------------------------------------

fn code_of(e: GroupError) -> String {
    e.to_string()
}

#[tauri::command]
fn get_state(ctrl: State<'_, Controller>) -> UiState {
    // The panel just opened: query the permission now (§6.2).
    ctrl.inner.refresh_perm(perm::on_query);
    ctrl.inner.snapshot_state()
}

#[tauri::command]
async fn create_group(ctrl: State<'_, Controller>) -> Result<(), String> {
    ctrl.inner.group.create_group().await.map_err(code_of)
}

#[tauri::command]
async fn join_group(code: String, ctrl: State<'_, Controller>) -> Result<(), String> {
    ctrl.inner.group.join_group(&code).await.map_err(code_of)
}

#[tauri::command]
async fn start_new_group(ctrl: State<'_, Controller>) -> Result<(), String> {
    ctrl.inner.group.create_group().await.map_err(code_of)
}

#[tauri::command]
async fn retry_start(ctrl: State<'_, Controller>) -> Result<(), String> {
    ctrl.inner.group.retry_start().await.map_err(code_of)
}

#[tauri::command]
async fn rename_device(name: String, ctrl: State<'_, Controller>) -> Result<(), String> {
    ctrl.inner.group.rename(&name).await.map_err(code_of)
}

#[tauri::command]
async fn stop_syncing(device_id: String, ctrl: State<'_, Controller>, app: AppHandle) -> Result<(), String> {
    ctrl.inner.group.stop_syncing(&device_id).await.map_err(code_of)?;
    ctrl.inner.peers.lock().unwrap().online.remove(&device_id);
    push_state(&app, &ctrl.inner);
    Ok(())
}

/// Rust writes the clipboard and arms loopback suppression, so the code
/// isn't synced as a fresh copy (§5.5).
#[tauri::command]
fn copy_group_code(ctrl: State<'_, Controller>) {
    if let Some(code) = ctrl.inner.group.snapshot().code {
        if let Err(e) = ctrl.inner.host.write_text(&code) {
            warn!(error = %e, "couldn't copy the group code");
        }
    }
}

#[tauri::command]
fn dismiss_toast(id: u64, ctrl: State<'_, Controller>) {
    let mut t = ctrl.inner.toast.lock().unwrap();
    if t.as_ref().is_some_and(|(toast, _)| toast.id == id) {
        *t = None;
    }
}

/// Sync switch (D11): off = paused. Persisted before it takes effect.
#[tauri::command]
async fn set_sync_enabled(enabled: bool, ctrl: State<'_, Controller>) -> Result<(), String> {
    ctrl.inner.group.set_paused(!enabled).await.map_err(code_of)?;
    if !enabled {
        ctrl.inner.current.reset();
    }
    Ok(())
}

/// Write a recent item back to this machine's clipboard only (D10): the
/// guard is armed, nothing is broadcast.
#[tauri::command]
fn recopy(item_id: String, ctrl: State<'_, Controller>) -> Result<(), String> {
    let original = ctrl.inner.recent.lock().unwrap().1.original(&item_id).cloned();
    let res = match original {
        Some(recent::Original::Text(t)) => ctrl.inner.host.write_text(&t),
        Some(recent::Original::Png(p)) => ctrl.inner.host.write_png(&p).map(|_| ()),
        None => return Err("item_unavailable".into()),
    };
    res.map_err(|e| {
        warn!(error = %e, "copy again failed");
        "item_unavailable".to_string()
    })
}

/// "Allow access" (§6.2): read the clipboard once so the system asks (and
/// lists LocalClip in Settings), then follow whatever `accessBehavior` says.
/// What's read is not sent: only later copies are.
#[tauri::command]
fn allow_clipboard_access(ctrl: State<'_, Controller>) {
    ctrl.inner.allow_clipboard_access();
}

impl ControllerInner {
    /// The read behind "Allow access", timed like background reads (D37).
    fn allow_clipboard_access(&self) {
        let slow = clip::pooled(|| match clip::open() {
            Ok(mut cb) => clip::read_timed(&mut cb).1.slow(),
            Err(e) => {
                warn!(error = %e, "could not open clipboard");
                false
            }
        });
        self.refresh_perm(|s, a| perm::after_user_read(s, a, slow));
    }
}

/// macOS: Privacy & Security → Paste from Other Apps (§6.3).
#[tauri::command]
fn open_clipboard_privacy_settings(app: AppHandle) {
    #[cfg(target_os = "macos")]
    {
        use tauri_plugin_opener::OpenerExt;
        let url = "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Pasteboard";
        if let Err(e) = app.opener().open_url(url, None::<&str>) {
            warn!(error = %e, "couldn't open System Settings");
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

/// Debug builds only (§6.2): change the simulated `accessBehavior` while
/// running ("" clears it). Not compiled into release builds.
#[cfg(debug_assertions)]
#[tauri::command]
fn debug_set_access_behavior(value: String, ctrl: State<'_, Controller>) -> Result<(), String> {
    *perm::FAKE.lock().unwrap() = match value.as_str() {
        "" => None,
        v => Some(perm::Access::parse(v).ok_or("unknown value")?),
    };
    ctrl.inner.refresh_perm(perm::on_query);
    Ok(())
}

// ---- Quit ---------------------------------------------------------------

/// The only real exit (panel power button, tray menu): leave the group
/// cleanly, then let the process go (plan §5.2).
pub(crate) fn quit(app: &AppHandle) {
    if panel::QUITTING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    info!("quit requested");
    let app = app.clone();
    runtime().spawn(async move {
        if let Some(ctrl) = app.try_state::<Controller>() {
            ctrl.inner.group.shutdown().await;
        }
        app.exit(0);
    });
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    quit(&app);
}

#[tauri::command]
fn set_panel_height(height: f64, app: AppHandle) {
    panel::set_height(&app, height);
}

/// Launch at login (§5.2, §5.5): the autostart plugin first, then persist.
#[tauri::command]
fn set_autostart(enabled: bool, app: AppHandle, ctrl: State<'_, Controller>) -> Result<(), String> {
    use tauri_plugin_autostart::ManagerExt;
    let al = app.autolaunch();
    let res = if enabled { al.enable() } else { al.disable() };
    if let Err(e) = res {
        warn!(error = %e, enabled, "autostart change failed");
        return Err("autostart_failed".into());
    }
    ctrl.inner.group.store.update(|s| s.autostart = enabled).map_err(|_| "autostart_failed".to_string())?;
    let _ = ctrl.inner.changed.send(());
    Ok(())
}

/// The project page in the system browser; the app itself sends nothing.
#[tauri::command]
fn open_source_page(app: AppHandle) {
    use tauri_plugin_opener::OpenerExt;
    if let Err(e) = app.opener().open_url("https://github.com/MonCycleLab/local-clip", None::<&str>) {
        warn!(error = %e, "couldn't open the source page");
    }
}

#[tauri::command]
fn hide_panel(app: AppHandle) {
    panel::hide_panel(&app);
}

// ---- Logging ------------------------------------------------------------

/// `RUST_LOG` (or `default`), with mdns_sd held at `warn` unless RUST_LOG
/// names it: at debug it prints TXT records, which carry the group
/// fingerprint, and that must never reach a log (D31).
pub(crate) fn log_filter(default: &str) -> tracing_subscriber::EnvFilter {
    let env = std::env::var("RUST_LOG").unwrap_or_default();
    let spec = if env.trim().is_empty() { default.to_string() } else { env };
    let mut f = tracing_subscriber::EnvFilter::try_new(&spec)
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(default));
    if !spec.contains("mdns_sd") {
        f = f.add_directive("mdns_sd=warn".parse().expect("static directive"));
    }
    f
}

// ---- Entry point --------------------------------------------------------

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(log_filter("info"))
        .with_target(false)
        .try_init();

    let autostarted = std::env::args().any(|a| a == "--autostart");

    let app = tauri::Builder::default()
        // Must be first: a second launch just brings up the running panel.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            panel::show_panel(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .plugin(tauri_plugin_positioner::init())
        .plugin(tauri_plugin_opener::init())
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            panel::setup_tray(app.handle())?;

            let ctrl = build_controller(app.handle())?;
            app.manage(ctrl);

            // Launched at login: stay in the tray. Launched by the user: show
            // the panel so they see the app started.
            if !autostarted {
                panel::show_panel(app.handle());
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            create_group,
            join_group,
            start_new_group,
            retry_start,
            rename_device,
            stop_syncing,
            copy_group_code,
            set_sync_enabled,
            dismiss_toast,
            recopy,
            allow_clipboard_access,
            open_clipboard_privacy_settings,
            #[cfg(debug_assertions)]
            debug_set_access_behavior,
            quit_app,
            hide_panel,
            set_panel_height,
            set_autostart,
            open_source_page,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(|_app, ev| {
        if let tauri::RunEvent::ExitRequested { code, api, .. } = ev {
            // Destroying the last window asks to exit; only Quit may.
            if code.is_none() && !panel::QUITTING.load(std::sync::atomic::Ordering::SeqCst) {
                api.prevent_exit();
            }
        }
    });
}

#[cfg(test)]
mod log_tests {
    use super::*;
    use crate::secret::MemorySecret;
    use std::io::Write;

    static LOGS: StdMutex<Vec<u8>> = StdMutex::new(Vec::new());

    struct Capture;
    impl Write for Capture {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            LOGS.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// D31 / acceptance 9: run a real node through create, restart, kick and
    /// shutdown with everything of ours at trace (mdns_sd at its default
    /// warn) and check the logs hold neither the code nor any 6-character
    /// piece of its fingerprint.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn logs_never_contain_code_or_fingerprint() {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(log_filter("trace"))
            .with_writer(|| Capture)
            .with_ansi(false)
            .try_init();
        let dir = std::env::temp_dir().join(format!("lc-logs-{}", store::random_group_id()));
        let secret = std::sync::Arc::new(MemorySecret::default());
        let g = Group::new(
            store::Store::load(&dir).unwrap(),
            Box::new(secret.clone()),
            RealOps,
            "test".into(),
            Box::new(|| {}),
            Box::new(|_| {}),
        );
        g.startup().await;
        g.create_group().await.unwrap();
        g.rename("Log Test").await.unwrap();
        g.stop_syncing("someone").await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        g.shutdown().await;
        let code = g.snapshot().code.unwrap();
        let fp = group::fp_of(&code);
        let logs = String::from_utf8_lossy(&LOGS.lock().unwrap()).to_string();
        assert!(logs.contains("starting node"), "capture works");
        assert!(!logs.contains(&code), "logs contain the group code");
        for w in fp.as_bytes().windows(6) {
            let piece = std::str::from_utf8(w).unwrap();
            assert!(!logs.contains(piece), "logs contain a gfp fragment");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod ui_tests {
    use super::*;

    #[test]
    fn incompatible_notice_merges() {
        assert_eq!(incompatible_notice(&[]), None);
        assert_eq!(
            incompatible_notice(&["Old PC".into()]).as_deref(),
            Some("Old PC is running an older LocalClip. Update it to sync.")
        );
        assert_eq!(
            incompatible_notice(&["A".into(), "B".into()]).as_deref(),
            Some("2 devices are running an older LocalClip. Update them to sync.")
        );
    }
}

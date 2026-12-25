//! Group membership and node lifecycle: startup, and the serial switch of
//! plan §5.7 (create group, join group, start a new group), plus restart
//! (rename), retry and soft kick. Generic over [`NodeOps`] and
//! [`SecretStore`] so every step can be failure-injected in unit tests.
//!
//! One switch lock serialises all of it; a second request while a switch
//! runs gets `busy`. Neither the group code nor any part of its fingerprint
//! goes into a log line (the fingerprint is a public function of the code,
//! so it narrows the code down); the core logs a random instance id.

use std::future::Future;
use std::pin::Pin;

use localclip_core::{crypto, NodeConfig, NodeEvent};
use serde::Serialize;
use tokio::sync::mpsc::UnboundedReceiver;
use tracing::{error, info, warn};

use crate::secret::SecretStore;
use crate::store::{Blocked, Store};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type Events = UnboundedReceiver<NodeEvent>;

/// Starting / stopping / kicking through a running node.
pub trait NodeOps: Send + Sync + 'static {
    type Handle: Send + Sync + 'static;
    fn start(&self, cfg: NodeConfig) -> BoxFuture<'_, anyhow::Result<(Self::Handle, Events)>>;
    fn stop<'a>(&'a self, h: &'a Self::Handle) -> BoxFuture<'a, anyhow::Result<()>>;
    fn block<'a>(&'a self, h: &'a Self::Handle, device_id: &'a str) -> BoxFuture<'a, ()>;
    fn set_paused(&self, h: &Self::Handle, paused: bool);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Empty,
    Joined,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run {
    /// No node and none wanted (Empty phase).
    Idle,
    /// A switch or restart is in progress.
    Starting,
    Running,
    /// Node failed to start or to stop; banner says which.
    Error,
    /// No usable LAN (§7.4): no node; it starts when the network is back.
    NoNetwork,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Banner {
    pub kind: &'static str,
    pub code: &'static str,
    pub message: &'static str,
}

const BANNER_SECRET_UNREADABLE: Banner = Banner {
    kind: "error",
    code: "secret_unreadable",
    message: "Couldn't read your saved group. Enter the code again.",
};
const BANNER_START_FAILED: Banner = Banner {
    kind: "error",
    code: "node_start_failed",
    message: "Couldn't start sync. Retry",
};

/// Command errors; `code()` is what the frontend gets (§5.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum GroupError {
    #[error("invalid_code")]
    InvalidCode,
    #[error("already_in_group")]
    AlreadyInGroup,
    #[error("busy")]
    Busy,
    #[error("secret_store_failed")]
    SecretStoreFailed,
    #[error("node_stop_failed")]
    NodeStopFailed,
    #[error("node_start_failed")]
    NodeStartFailed,
    #[error("persist_failed")]
    PersistFailed,
    #[error("invalid_name")]
    InvalidName,
    #[error("not_in_group")]
    NotInGroup,
}

/// What the UI needs from here.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub phase: Phase,
    pub run: Run,
    pub code: Option<String>,
    pub banner: Option<Banner>,
    /// Bumped on every node start; events from older nodes are stale.
    pub generation: u64,
    pub no_network: bool,
}

struct Inner<H> {
    phase: Phase,
    run: Run,
    code: Option<String>,
    group_id: Option<String>,
    node: Option<H>,
    banner: Option<Banner>,
    generation: u64,
    no_network: bool,
}

/// A node just started: pump its events, tagged with `generation`.
pub struct Started {
    pub generation: u64,
    pub events: Events,
}

pub struct Group<N: NodeOps> {
    pub store: Store,
    secret: Box<dyn SecretStore>,
    ops: N,
    platform: Option<String>,
    app_version: String,
    inner: tokio::sync::Mutex<Inner<N::Handle>>,
    /// Snapshot readable while a switch holds the lock.
    snap: std::sync::Mutex<Snapshot>,
    on_change: Box<dyn Fn() + Send + Sync>,
    on_started: Box<dyn Fn(Started) + Send + Sync>,
}

pub fn valid_code(code: &str) -> bool {
    code.len() == 6 && code.chars().all(|c| c.is_ascii_digit())
}

/// What the secret store holds (D31): the code plus the random group id
/// that `state.json` refers to.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SecretRecord {
    pub v: u32,
    pub code: String,
    pub group_id: String,
}

impl SecretRecord {
    pub fn new(code: &str, group_id: &str) -> Self {
        SecretRecord { v: 1, code: code.to_string(), group_id: group_id.to_string() }
    }
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("serialisable")
    }
    /// Malformed JSON, missing fields, wrong version or a code that isn't 6
    /// digits all count as "can't read the code".
    pub fn parse(raw: &str) -> Option<Self> {
        let r: SecretRecord = serde_json::from_str(raw).ok()?;
        (r.v == 1 && valid_code(&r.code) && !r.group_id.is_empty()).then_some(r)
    }
}

/// First 4 characters of the random group id, to tell groups apart in logs
/// (never anything derived from the code, D31).
fn gid4(group_id: &str) -> &str {
    &group_id[..group_id.len().min(4)]
}

#[cfg(test)]
pub fn fp_of(code: &str) -> String {
    crypto::fingerprint_hex(&crypto::group_fingerprint(
        &crypto::derive_psk(code).expect("valid code"),
    ))
}

impl<N: NodeOps> Group<N> {
    pub fn new(
        store: Store,
        secret: Box<dyn SecretStore>,
        ops: N,
        app_version: String,
        on_change: Box<dyn Fn() + Send + Sync>,
        on_started: Box<dyn Fn(Started) + Send + Sync>,
    ) -> Self {
        Group {
            store,
            secret,
            ops,
            platform: None,
            app_version,
            inner: tokio::sync::Mutex::new(Inner {
                phase: Phase::Empty,
                run: Run::Idle,
                code: None,
                group_id: None,
                node: None,
                banner: None,
                generation: 0,
                no_network: false,
            }),
            snap: std::sync::Mutex::new(Snapshot {
                phase: Phase::Empty,
                run: Run::Idle,
                code: None,
                banner: None,
                generation: 0,
                no_network: false,
            }),
            on_change,
            on_started,
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snap.lock().unwrap().clone()
    }

    fn publish(&self, i: &Inner<N::Handle>) {
        *self.snap.lock().unwrap() = Snapshot {
            phase: i.phase,
            run: i.run,
            code: i.code.clone(),
            banner: i.banner.clone(),
            generation: i.generation,
            no_network: i.no_network,
        };
        (self.on_change)();
    }

    /// Run `f` on the running node, if any (doesn't wait for a switch).
    pub async fn with_node<R>(&self, f: impl FnOnce(&N::Handle) -> R) -> Option<R> {
        let i = self.inner.lock().await;
        i.node.as_ref().map(f)
    }

    /// Like [`Self::with_node`] but `None` while a switch holds the lock:
    /// clipboard content during a switch is dropped, not queued (§5.7).
    pub fn try_with_node<R>(&self, f: impl FnOnce(&N::Handle) -> R) -> Option<R> {
        let i = self.inner.try_lock().ok()?;
        i.node.as_ref().map(f)
    }

    /// App start: read state + secret, check consistency, start the node.
    pub async fn startup(&self) {
        let mut i = self.inner.lock().await;
        let st = self.store.get();
        if !st.has_group {
            i.phase = Phase::Empty;
            i.run = Run::Idle;
            self.publish(&i);
            return;
        }
        let rec = match self.secret.get() {
            Ok(Some(raw)) => match SecretRecord::parse(&raw) {
                Some(r) => r,
                None => {
                    error!("saved group record is malformed; asking the user to enter the code again");
                    return self.unreadable(&mut i);
                }
            },
            Ok(None) => {
                error!("saved group code is missing from the secret store; asking the user to enter it again");
                return self.unreadable(&mut i);
            }
            Err(e) => {
                error!(error = %e, "couldn't read the saved group code; asking the user to enter it again");
                return self.unreadable(&mut i);
            }
        };
        // The secret is written before the state: if their group ids differ,
        // a switch was cut off in between. The secret wins; the old
        // blocklist is void.
        if rec.group_id != st.group_id {
            warn!(group = gid4(&rec.group_id), "state group_id out of date; following the secret");
            let gid = rec.group_id.clone();
            if let Err(e) = self.store.update(|s| {
                s.group_id = gid.clone();
                s.blocked = Blocked { group_id: gid, ids: Vec::new() };
            }) {
                warn!(error = %e, "couldn't repair state.json; continuing");
            }
        }
        let code = rec.code;
        i.group_id = Some(rec.group_id);
        i.phase = Phase::Joined;
        i.code = Some(code.clone());
        self.start_locked(&mut i, &code).await;
    }

    fn unreadable(&self, i: &mut Inner<N::Handle>) {
        // Never generate a replacement code (D7).
        i.phase = Phase::Empty;
        i.run = Run::Idle;
        i.banner = Some(BANNER_SECRET_UNREADABLE);
        self.publish(i);
    }

    async fn start_locked(&self, i: &mut Inner<N::Handle>, code: &str) -> bool {
        if i.no_network {
            // Committed; the node starts when the network is back.
            i.run = Run::NoNetwork;
            self.publish(i);
            return true;
        }
        i.run = Run::Starting;
        self.publish(i);
        let st = self.store.get();
        let cfg = NodeConfig {
            device_id: st.device_id.clone(),
            device_name: st.device_name.clone(),
            group_code: code.to_string(),
            listen_port: st.port,
            blocked_device_ids: st.blocked_ids(),
            platform: self.platform.clone(),
            app_version: self.app_version.clone(),
            paused: st.paused,
            dial_all: false,
            discovery: localclip_core::DiscoveryMode::Builtin,
        };
        info!(device = %st.device_id, group = gid4(&st.group_id), "starting node");
        match self.ops.start(cfg).await {
            Ok((h, events)) => {
                i.node = Some(h);
                i.generation += 1;
                i.run = Run::Running;
                if i.banner == Some(BANNER_START_FAILED) {
                    i.banner = None;
                }
                (self.on_started)(Started { generation: i.generation, events });
                self.publish(i);
                true
            }
            Err(e) => {
                error!(error = %e, "node start failed");
                i.run = Run::Error;
                i.banner = Some(BANNER_START_FAILED);
                self.publish(i);
                false
            }
        }
    }

    /// Remember the port the node actually bound (best effort).
    pub fn remember_port(&self, port: u16) {
        if port != 0 && self.store.get().port != port {
            if let Err(e) = self.store.update(|s| s.port = port) {
                warn!(error = %e, "couldn't save the listen port");
            }
        }
    }

    pub async fn create_group(&self) -> Result<(), GroupError> {
        self.switch(crypto::generate_group_code(), false).await
    }

    pub async fn join_group(&self, code: &str) -> Result<(), GroupError> {
        let code = crypto::normalize_group_code(code);
        self.switch(code, true).await
    }

    /// The §5.7 sequence.
    async fn switch(&self, new: String, check_same: bool) -> Result<(), GroupError> {
        if !valid_code(&new) {
            return Err(GroupError::InvalidCode);
        }
        let mut i = self.inner.try_lock().map_err(|_| GroupError::Busy)?;
        if check_same && i.phase == Phase::Joined && i.code.as_deref() == Some(new.as_str()) {
            return Err(GroupError::AlreadyInGroup);
        }
        let old = if i.phase == Phase::Joined {
            i.code.clone().zip(i.group_id.clone())
        } else {
            None
        };
        let prev_run = i.run;
        i.run = Run::Starting;
        self.publish(&i);

        // 1. Stop the old node. If it won't stop, nothing changes.
        if let Some(h) = i.node.take() {
            if let Err(e) = self.ops.stop(&h).await {
                error!(error = %e, "old node didn't stop; switch abandoned");
                i.node = Some(h);
                i.run = prev_run;
                self.publish(&i);
                return Err(GroupError::NodeStopFailed);
            }
        }

        // 2. New secret: the code and a fresh random group id (D31).
        let gid = crate::store::random_group_id();
        if let Err(e) = self.secret.set(&SecretRecord::new(&new, &gid).to_json()) {
            error!(error = %e, "couldn't store the new group code; back to the old group");
            self.back_to(&mut i, old.as_ref().map(|o| o.0.as_str())).await;
            return Err(GroupError::SecretStoreFailed);
        }

        // 3. State, atomically: in a group, the same group id, empty blocklist.
        let gid2 = gid.clone();
        if let Err(e) = self.store.update(|s| {
            s.has_group = true;
            s.group_id = gid2.clone();
            s.blocked = Blocked { group_id: gid2, ids: Vec::new() };
        }) {
            error!(error = %e, "couldn't save state.json; restoring the old group code");
            let restored = match &old {
                Some((c, g)) => self.secret.set(&SecretRecord::new(c, g).to_json()),
                None => self.secret.delete(),
            };
            if let Err(e) = restored {
                error!(error = %e, "couldn't restore the old group code either");
            }
            self.back_to(&mut i, old.as_ref().map(|o| o.0.as_str())).await;
            return Err(GroupError::PersistFailed);
        }

        // 4. Committed. Start the new node; if that fails, stay in the new
        //    group with an error banner and let the user retry.
        info!(group = gid4(&gid), "switched group");
        i.phase = Phase::Joined;
        i.code = Some(new.clone());
        i.group_id = Some(gid);
        i.banner = None;
        if self.start_locked(&mut i, &new).await {
            Ok(())
        } else {
            Err(GroupError::NodeStartFailed)
        }
    }

    /// Undo a failed switch: restart the old group (or stay Empty).
    async fn back_to(&self, i: &mut Inner<N::Handle>, old: Option<&str>) {
        match old {
            Some(c) => {
                self.start_locked(i, c).await;
            }
            None => {
                i.run = Run::Idle;
                self.publish(i);
            }
        }
    }

    /// Restart in place (rename, network change): §5.7 steps 1 and 4.
    async fn restart_locked(&self, i: &mut Inner<N::Handle>) -> Result<(), GroupError> {
        if let Some(h) = i.node.take() {
            if let Err(e) = self.ops.stop(&h).await {
                error!(error = %e, "node didn't stop; restart abandoned");
                i.node = Some(h);
                self.publish(i);
                return Err(GroupError::NodeStopFailed);
            }
        }
        let Some(code) = i.code.clone() else {
            return Ok(());
        };
        if self.start_locked(i, &code).await {
            Ok(())
        } else {
            Err(GroupError::NodeStartFailed)
        }
    }

    pub async fn rename(&self, name: &str) -> Result<(), GroupError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 64 {
            return Err(GroupError::InvalidName);
        }
        let mut i = self.inner.try_lock().map_err(|_| GroupError::Busy)?;
        if self.store.get().device_name == name {
            return Ok(());
        }
        self.store
            .update(|s| s.device_name = name.to_string())
            .map_err(|_| GroupError::PersistFailed)?;
        if i.phase == Phase::Joined {
            self.restart_locked(&mut i).await
        } else {
            self.publish(&i);
            Ok(())
        }
    }

    pub async fn retry_start(&self) -> Result<(), GroupError> {
        let mut i = self.inner.try_lock().map_err(|_| GroupError::Busy)?;
        if i.phase != Phase::Joined {
            return Err(GroupError::NotInGroup);
        }
        if i.node.is_some() {
            return Ok(());
        }
        let code = i.code.clone().expect("joined has a code");
        if self.start_locked(&mut i, &code).await {
            Ok(())
        } else {
            Err(GroupError::NodeStartFailed)
        }
    }

    /// Soft kick (D16): persist first; only then block on the node.
    pub async fn stop_syncing(&self, device_id: &str) -> Result<(), GroupError> {
        let i = self.inner.lock().await;
        if i.phase != Phase::Joined {
            return Err(GroupError::NotInGroup);
        }
        let id = device_id.to_string();
        self.store
            .update(|s| {
                if s.blocked.group_id != s.group_id {
                    s.blocked = Blocked { group_id: s.group_id.clone(), ids: Vec::new() };
                }
                if !s.blocked.ids.contains(&id) {
                    s.blocked.ids.push(id.clone());
                }
            })
            .map_err(|_| GroupError::PersistFailed)?;
        if let Some(h) = &i.node {
            self.ops.block(h, device_id).await;
        }
        Ok(())
    }

    /// Sync on/off (D11): persist first; only then pause or resume the node.
    /// The node stays online either way.
    pub async fn set_paused(&self, paused: bool) -> Result<(), GroupError> {
        let i = self.inner.try_lock().map_err(|_| GroupError::Busy)?;
        if self.store.get().paused != paused {
            self.store.update(|s| s.paused = paused).map_err(|_| GroupError::PersistFailed)?;
        }
        if let Some(h) = &i.node {
            self.ops.set_paused(h, paused);
        }
        info!(paused, "sync paused state changed");
        self.publish(&i);
        Ok(())
    }

    /// No usable LAN (§7.4): stop the node now. Waits for a running switch.
    pub async fn network_down(&self) {
        let mut i = self.inner.lock().await;
        i.no_network = true;
        if let Some(h) = i.node.take() {
            if let Err(e) = self.ops.stop(&h).await {
                // Keep it; the restart when the network is back stops it.
                error!(error = %e, "node didn't stop on network loss");
                i.node = Some(h);
            }
        }
        if i.phase == Phase::Joined && i.run != Run::Error {
            i.run = Run::NoNetwork;
        }
        info!("no usable network");
        self.publish(&i);
    }

    /// The network is back or changed (after the debounce): restart the node
    /// in place, §5.7 steps 1 and 4.
    pub async fn network_up(&self) {
        let mut i = self.inner.lock().await;
        i.no_network = false;
        info!("network changed; restarting node");
        if i.phase == Phase::Joined {
            if let Err(e) = self.restart_locked(&mut i).await {
                warn!(error = %e, "restart after network change failed");
            }
        } else {
            self.publish(&i);
        }
    }

    /// Quit: stop the node (errors logged; we're leaving anyway).
    pub async fn shutdown(&self) {
        let mut i = self.inner.lock().await;
        if let Some(h) = i.node.take() {
            if let Err(e) = self.ops.stop(&h).await {
                warn!(error = %e, "node shutdown on quit");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secret::MemorySecret;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    /// Fake node layer: records starts (by code) and blocks; can fail.
    #[derive(Default)]
    struct FakeOps {
        next: AtomicU64,
        started: Mutex<Vec<(u64, String, Vec<String>)>>,
        stopped: Mutex<Vec<u64>>,
        blocked: Mutex<Vec<(u64, String)>>,
        paused: Mutex<Vec<(u64, bool)>>,
        start_paused: Mutex<Vec<bool>>,
        fail_start: AtomicBool,
        fail_stop: AtomicBool,
        /// When set, `start` waits for it (to hold the switch lock).
        gate: Mutex<Option<Arc<tokio::sync::Notify>>>,
    }

    impl NodeOps for Arc<FakeOps> {
        type Handle = u64;
        fn start(&self, cfg: NodeConfig) -> BoxFuture<'_, anyhow::Result<(u64, Events)>> {
            Box::pin(async move {
                let gate = self.gate.lock().unwrap().clone();
                if let Some(g) = gate {
                    g.notified().await;
                }
                if self.fail_start.load(Ordering::SeqCst) {
                    anyhow::bail!("injected: start failed");
                }
                let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
                self.started.lock().unwrap().push((id, cfg.group_code, cfg.blocked_device_ids));
                self.start_paused.lock().unwrap().push(cfg.paused);
                Ok((id, tokio::sync::mpsc::unbounded_channel().1))
            })
        }
        fn stop<'a>(&'a self, h: &'a u64) -> BoxFuture<'a, anyhow::Result<()>> {
            Box::pin(async move {
                if self.fail_stop.load(Ordering::SeqCst) {
                    anyhow::bail!("injected: stop failed");
                }
                self.stopped.lock().unwrap().push(*h);
                Ok(())
            })
        }
        fn block<'a>(&'a self, h: &'a u64, id: &'a str) -> BoxFuture<'a, ()> {
            Box::pin(async move {
                self.blocked.lock().unwrap().push((*h, id.to_string()));
            })
        }
        fn set_paused(&self, h: &u64, paused: bool) {
            self.paused.lock().unwrap().push((*h, paused));
        }
    }

    struct Rig {
        g: Group<Arc<FakeOps>>,
        ops: Arc<FakeOps>,
        secret: Arc<MemorySecret>,
        fail_write: Arc<AtomicBool>,
        dir: std::path::PathBuf,
    }

    fn rig_in(dir: std::path::PathBuf, secret: Arc<MemorySecret>) -> Rig {
        let mut store = Store::load(&dir).unwrap();
        let fail_write = Arc::new(AtomicBool::new(false));
        let fw = fail_write.clone();
        store.set_writer(Arc::new(move |p: &Path, b: &[u8]| {
            if fw.load(Ordering::SeqCst) {
                return Err(std::io::Error::other("injected: write failed"));
            }
            crate::store::write_atomic(p, b)
        }));
        let ops = Arc::new(FakeOps::default());
        let g = Group::new(
            store,
            Box::new(secret.clone()),
            ops.clone(),
            "test".into(),
            Box::new(|| {}),
            Box::new(|_| {}),
        );
        Rig { g, ops, secret, fail_write, dir }
    }

    fn rig(tag: &str) -> Rig {
        let dir = std::env::temp_dir().join(format!("lc-group-{tag}-{}-{}", std::process::id(), rand_tag()));
        rig_in(dir, Arc::new(MemorySecret::default()))
    }

    fn rand_tag() -> String {
        use rand::RngCore;
        let mut b = [0u8; 4];
        rand::rngs::OsRng.fill_bytes(&mut b);
        hex::encode(b)
    }

    fn state_raw(r: &Rig) -> String {
        std::fs::read_to_string(r.dir.join("state.json")).unwrap()
    }

    fn secret_rec(r: &Rig) -> Option<SecretRecord> {
        let raw = r.secret.value.lock().unwrap().clone()?;
        Some(SecretRecord::parse(&raw).expect("well-formed secret record"))
    }

    /// The code in the secret store.
    fn secret(r: &Rig) -> Option<String> {
        secret_rec(r).map(|rec| rec.code)
    }

    /// Rig already joined to `code`, node running.
    async fn joined(tag: &str, code: &str) -> Rig {
        let r = rig(tag);
        r.g.join_group(code).await.unwrap();
        r
    }

    #[tokio::test]
    async fn first_start_is_empty_and_makes_no_code() {
        let r = rig("empty");
        r.g.startup().await;
        let s = r.g.snapshot();
        assert_eq!((s.phase, s.run, s.code, s.banner), (Phase::Empty, Run::Idle, None, None));
        assert!(r.ops.started.lock().unwrap().is_empty());
        assert_eq!(secret(&r), None);
    }

    #[tokio::test]
    async fn create_group_stores_code_only_in_secret() {
        let r = rig("create");
        r.g.startup().await;
        r.g.create_group().await.unwrap();
        let code = secret(&r).expect("code in secret store");
        assert!(valid_code(&code));
        let st = r.g.store.get();
        assert!(st.has_group);
        let rec = secret_rec(&r).unwrap();
        assert_eq!(st.group_id, rec.group_id);
        assert_eq!(st.group_id.len(), 16);
        assert_eq!(st.blocked.group_id, st.group_id);
        // D31: nothing in state.json is the code or derived from it.
        let raw = state_raw(&r);
        let fp = fp_of(&code);
        assert!(!raw.contains(&code), "state.json contains the code");
        assert!(!raw.contains("group_code") && !raw.contains("group_fp") && !raw.contains("gfp"));
        for w in fp.as_bytes().windows(6) {
            assert!(!raw.contains(std::str::from_utf8(w).unwrap()), "state.json has a gfp fragment");
        }
        let s = r.g.snapshot();
        assert_eq!((s.phase, s.run), (Phase::Joined, Run::Running));
        assert_eq!(r.ops.started.lock().unwrap()[0].1, code);
    }

    #[tokio::test]
    async fn restart_reads_secret_and_rejoins() {
        let r = joined("rejoin", "314159").await;
        let r2 = rig_in(r.dir.clone(), r.secret.clone());
        r2.g.startup().await;
        let s = r2.g.snapshot();
        assert_eq!((s.phase, s.run, s.code.as_deref()), (Phase::Joined, Run::Running, Some("314159")));
    }

    #[tokio::test]
    async fn missing_unreadable_or_malformed_secret_shows_banner_never_new_code() {
        let bad: [(Option<&str>, bool); 5] = [
            (None, false),                                   // entry missing
            (None, true),                                    // read error
            (Some("271828"), false),                         // pre-D31 plain code
            (Some(r#"{"v":1,"code":"271828"}"#), false),     // missing group_id
            (Some(r#"{"v":1,"code":"2718","group_id":"ab"}"#), false), // bad code
        ];
        for (raw, fail) in bad {
            let r = joined("unread", "271828").await;
            *r.secret.value.lock().unwrap() = raw.map(str::to_string);
            r.secret.fail_get.store(fail, Ordering::SeqCst);
            let r2 = rig_in(r.dir.clone(), r.secret.clone());
            r2.g.startup().await;
            let s = r2.g.snapshot();
            assert_eq!(s.phase, Phase::Empty);
            assert_eq!(s.banner, Some(BANNER_SECRET_UNREADABLE));
            assert!(r2.ops.started.lock().unwrap().is_empty());
            assert_eq!(r2.secret.value.lock().unwrap().as_deref(), raw, "secret was rewritten");
            assert!(r2.g.store.get().has_group, "state left as is for the user to re-enter");
        }
    }

    #[tokio::test]
    async fn group_id_mismatch_follows_secret_and_drops_blocklist() {
        let r = joined("gid", "111111").await;
        r.g.stop_syncing("peer-x").await.unwrap();
        // Simulate a switch cut off after the secret write (step 2 done,
        // step 3 not): secret has the new record, state the old group id.
        *r.secret.value.lock().unwrap() =
            Some(SecretRecord::new("222222", "00112233aabbccdd").to_json());
        let r2 = rig_in(r.dir.clone(), r.secret.clone());
        r2.g.startup().await;
        let st = r2.g.store.get();
        assert_eq!(st.group_id, "00112233aabbccdd");
        assert!(st.blocked_ids().is_empty());
        let started = r2.ops.started.lock().unwrap();
        assert_eq!(started[0].1, "222222");
        assert!(started[0].2.is_empty());
    }

    #[tokio::test]
    async fn join_validation() {
        let r = joined("valid", "123456").await;
        assert_eq!(r.g.join_group("12345").await, Err(GroupError::InvalidCode));
        assert_eq!(r.g.join_group("1234567").await, Err(GroupError::InvalidCode));
        assert_eq!(r.g.join_group("123 456").await, Err(GroupError::AlreadyInGroup));
        assert_eq!(r.ops.started.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn step1_stop_fails_keeps_old_group_untouched() {
        let r = joined("s1", "100001").await;
        let before = state_raw(&r);
        r.ops.fail_stop.store(true, Ordering::SeqCst);
        assert_eq!(r.g.join_group("200002").await, Err(GroupError::NodeStopFailed));
        assert_eq!(secret(&r).as_deref(), Some("100001"));
        assert_eq!(state_raw(&r), before);
        let s = r.g.snapshot();
        assert_eq!((s.code.as_deref(), s.run), (Some("100001"), Run::Running));
        assert!(r.g.with_node(|h| *h).await.is_some(), "old node kept");
    }

    #[tokio::test]
    async fn step2_secret_fails_restarts_old_group() {
        let r = joined("s2", "100001").await;
        let before = state_raw(&r);
        r.secret.fail_set.store(true, Ordering::SeqCst);
        assert_eq!(r.g.join_group("200002").await, Err(GroupError::SecretStoreFailed));
        assert_eq!(secret(&r).as_deref(), Some("100001"));
        assert_eq!(state_raw(&r), before);
        let started = r.ops.started.lock().unwrap();
        assert_eq!(started.iter().map(|s| s.1.as_str()).collect::<Vec<_>>(), ["100001", "100001"]);
        assert_eq!(r.g.snapshot().run, Run::Running);
    }

    #[tokio::test]
    async fn step3_persist_fails_restores_secret_and_old_group() {
        let r = joined("s3", "100001").await;
        let before = state_raw(&r);
        r.fail_write.store(true, Ordering::SeqCst);
        assert_eq!(r.g.join_group("200002").await, Err(GroupError::PersistFailed));
        assert_eq!(secret(&r).as_deref(), Some("100001"), "secret restored");
        assert_eq!(secret_rec(&r).unwrap().group_id, r.g.store.get().group_id, "with the old group id");
        assert_eq!(state_raw(&r), before);
        assert_eq!(r.ops.started.lock().unwrap().last().unwrap().1, "100001");
        assert_eq!(r.g.snapshot().code.as_deref(), Some("100001"));
    }

    #[tokio::test]
    async fn step3_persist_fails_from_empty_stays_empty_without_secret() {
        let r = rig("s3e");
        r.g.startup().await;
        r.fail_write.store(true, Ordering::SeqCst);
        assert_eq!(r.g.join_group("300003").await, Err(GroupError::PersistFailed));
        assert_eq!(secret(&r), None);
        let s = r.g.snapshot();
        assert_eq!((s.phase, s.run), (Phase::Empty, Run::Idle));
        assert!(r.ops.started.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn step4_start_fails_keeps_new_group_and_retry_recovers() {
        let r = joined("s4", "100001").await;
        r.g.stop_syncing("peer-old").await.unwrap();
        r.ops.fail_start.store(true, Ordering::SeqCst);
        assert_eq!(r.g.join_group("200002").await, Err(GroupError::NodeStartFailed));
        assert_eq!(secret(&r).as_deref(), Some("200002"), "new group committed");
        let st = r.g.store.get();
        assert_eq!(st.group_id, secret_rec(&r).unwrap().group_id);
        assert!(st.blocked.ids.is_empty(), "blocklist cleared on switch");
        let s = r.g.snapshot();
        assert_eq!((s.phase, s.run, s.banner), (Phase::Joined, Run::Error, Some(BANNER_START_FAILED)));
        r.ops.fail_start.store(false, Ordering::SeqCst);
        r.g.retry_start().await.unwrap();
        let s = r.g.snapshot();
        assert_eq!((s.run, s.banner), (Run::Running, None));
        assert_eq!(r.ops.started.lock().unwrap().last().unwrap().1, "200002");
    }

    #[tokio::test]
    async fn second_switch_while_one_runs_is_busy() {
        let r = Arc::new(rig("busy"));
        r.g.startup().await;
        let gate = Arc::new(tokio::sync::Notify::new());
        *r.ops.gate.lock().unwrap() = Some(gate.clone());
        let r1 = r.clone();
        let first = tokio::spawn(async move { r1.g.join_group("400004").await });
        while r.g.snapshot().run != Run::Starting {
            tokio::task::yield_now().await;
        }
        assert_eq!(r.g.join_group("500005").await, Err(GroupError::Busy));
        assert_eq!(r.g.create_group().await, Err(GroupError::Busy));
        assert_eq!(r.g.rename("x").await, Err(GroupError::Busy));
        gate.notify_one();
        first.await.unwrap().unwrap();
        assert_eq!(secret(&r).as_deref(), Some("400004"));
    }

    #[tokio::test]
    async fn rename_persists_then_restarts() {
        let r = joined("rename", "100001").await;
        assert_eq!(r.g.rename("  ").await, Err(GroupError::InvalidName));
        r.g.rename("Desk").await.unwrap();
        assert_eq!(r.g.store.get().device_name, "Desk");
        assert_eq!(r.ops.started.lock().unwrap().len(), 2);
        assert_eq!(r.ops.stopped.lock().unwrap().len(), 1);
        r.fail_write.store(true, Ordering::SeqCst);
        assert_eq!(r.g.rename("Other").await, Err(GroupError::PersistFailed));
        assert_eq!(r.ops.started.lock().unwrap().len(), 2, "no restart when not saved");
    }

    #[tokio::test]
    async fn stop_syncing_persists_before_blocking() {
        let r = joined("kick", "100001").await;
        r.fail_write.store(true, Ordering::SeqCst);
        assert_eq!(r.g.stop_syncing("peer-a").await, Err(GroupError::PersistFailed));
        assert!(r.ops.blocked.lock().unwrap().is_empty(), "blocked without persisting");
        r.fail_write.store(false, Ordering::SeqCst);
        r.g.stop_syncing("peer-a").await.unwrap();
        assert_eq!(r.g.store.get().blocked_ids(), vec!["peer-a".to_string()]);
        assert_eq!(r.ops.blocked.lock().unwrap().len(), 1);
        // Survives a restart: the next node starts with it.
        r.g.rename("Desk").await.unwrap();
        assert_eq!(r.ops.started.lock().unwrap().last().unwrap().2, vec!["peer-a".to_string()]);
    }

    #[tokio::test]
    async fn pause_persists_before_the_node_and_survives_restart() {
        let r = joined("pause", "100001").await;
        r.fail_write.store(true, Ordering::SeqCst);
        assert_eq!(r.g.set_paused(true).await, Err(GroupError::PersistFailed));
        assert!(r.ops.paused.lock().unwrap().is_empty(), "paused without persisting");
        assert!(!r.g.store.get().paused);
        r.fail_write.store(false, Ordering::SeqCst);
        r.g.set_paused(true).await.unwrap();
        assert!(r.g.store.get().paused);
        assert_eq!(*r.ops.paused.lock().unwrap(), vec![(1, true)]);
        // Next node starts paused; the switch keeps it.
        r.g.join_group("200002").await.unwrap();
        assert_eq!(*r.ops.start_paused.lock().unwrap(), vec![false, true]);
        r.g.set_paused(false).await.unwrap();
        assert_eq!(r.ops.paused.lock().unwrap().last(), Some(&(2, false)));
        assert!(!r.g.store.get().paused);
    }

    #[tokio::test]
    async fn try_with_node_is_none_during_a_switch() {
        let r = Arc::new(joined("trynode", "100001").await);
        assert_eq!(r.g.try_with_node(|h| *h), Some(1));
        let gate = Arc::new(tokio::sync::Notify::new());
        *r.ops.gate.lock().unwrap() = Some(gate.clone());
        let r1 = r.clone();
        let sw = tokio::spawn(async move { r1.g.join_group("200002").await });
        while r.g.snapshot().run != Run::Starting {
            tokio::task::yield_now().await;
        }
        assert_eq!(r.g.try_with_node(|h| *h), None);
        assert_eq!(r.g.set_paused(true).await, Err(GroupError::Busy));
        gate.notify_one();
        sw.await.unwrap().unwrap();
        assert_eq!(r.g.try_with_node(|h| *h), Some(2));
    }

    #[tokio::test]
    async fn network_down_stops_node_and_up_restarts_it() {
        let r = joined("net", "100001").await;
        r.g.network_down().await;
        assert_eq!(*r.ops.stopped.lock().unwrap(), vec![1]);
        let s = r.g.snapshot();
        assert_eq!((s.run, s.no_network), (Run::NoNetwork, true));
        assert!(r.g.with_node(|h| *h).await.is_none());
        // Switching while offline commits but doesn't start a node.
        r.g.join_group("200002").await.unwrap();
        assert_eq!(r.ops.started.lock().unwrap().len(), 1);
        assert_eq!((r.g.snapshot().run, secret(&r).as_deref()), (Run::NoNetwork, Some("200002")));
        r.g.network_up().await;
        let s = r.g.snapshot();
        assert_eq!((s.run, s.no_network), (Run::Running, false));
        assert_eq!(r.ops.started.lock().unwrap().last().unwrap().1, "200002");
        // A change while online restarts in place.
        r.g.network_up().await;
        assert_eq!(r.ops.started.lock().unwrap().len(), 3);
        assert_eq!(r.ops.stopped.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn network_events_in_empty_start_nothing() {
        let r = rig("netempty");
        r.g.startup().await;
        r.g.network_down().await;
        assert_eq!((r.g.snapshot().run, r.g.snapshot().no_network), (Run::Idle, true));
        r.g.network_up().await;
        assert!(r.ops.started.lock().unwrap().is_empty());
    }
}

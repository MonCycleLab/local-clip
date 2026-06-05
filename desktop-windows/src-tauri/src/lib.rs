//! Tauri backend for the Windows desktop app.
//!
//! Architecture mirrors the macOS SwiftUI app:
//!   - One process-wide controller owns the shared Rust core node + state.
//!   - The Svelte frontend talks to it via `#[tauri::command]` calls.
//!   - Native events from the core flow to the frontend via `app.emit(...)`.
//!
//! Clipboard read/write is done through `arboard` so the very same code path
//! runs on this Mac (dev preview, talks NSPasteboard) and on Windows (ships
//! talks Win32 clipboard). A future pass can replace the polling loop with
//! Win32 `AddClipboardFormatListener` for sub-frame-rate latency — `arboard`
//! polling at 400 ms is more than fast enough for clipboard work.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex as StdMutex};

use arboard::{Clipboard, ImageData};
use clipboard_master::{CallbackResult, ClipboardHandler, Master};
use localclip_core::{crypto, ClipPayload, Node, NodeConfig, NodeEvent};
use once_cell::sync::OnceCell;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::runtime::Runtime;
use tokio::sync::Mutex;
use tracing::{info, warn};

mod store;
use store::Store;

// ---- Persistent runtime + handle ----------------------------------------

fn runtime() -> &'static Runtime {
    static RT: OnceCell<Runtime> = OnceCell::new();
    RT.get_or_init(|| Runtime::new().expect("failed to create tokio runtime"))
}

/// What the Svelte UI sees. Kept aligned with the Mac/Android equivalents so
/// the frontends stay near-identical visually.
#[derive(Debug, Clone, Serialize)]
pub struct UiState {
    pub device_id: String,
    pub device_name: String,
    pub group_code: String,
    pub peers: Vec<PeerUi>,
    pub last_received: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PeerUi {
    pub device_id: String,
    pub device_name: String,
    pub online: bool,
}

/// Tauri-managed singleton.
pub struct Controller {
    inner: Arc<ControllerInner>,
}

struct ControllerInner {
    store: Store,
    node: Mutex<Option<Arc<Node>>>,
    /// Currently-connected peers only — no persisted offline ghosts. Matches
    /// the simplified Mac/Android model so all three screens agree.
    online: Mutex<HashMap<String, String>>,
    last_received: Mutex<Option<String>>,
    /// True right after we wrote a received clip to the local clipboard, so
    /// the next observed change isn't re-broadcast. Belt-and-suspenders next
    /// to the core's content-hash LoopbackGuard.
    suppress_next: StdMutex<bool>,
}

impl Controller {
    fn new(store: Store) -> Self {
        Self {
            inner: Arc::new(ControllerInner {
                store,
                node: Mutex::new(None),
                online: Mutex::new(HashMap::new()),
                last_received: Mutex::new(None),
                suppress_next: StdMutex::new(false),
            }),
        }
    }

    fn spawn(&self, app: AppHandle) {
        let inner = self.inner.clone();
        runtime().spawn(async move {
            if let Err(e) = inner.start_node(app.clone()).await {
                warn!(error = %e, "failed to start node");
            }
        });
    }
}

impl ControllerInner {
    async fn start_node(self: Arc<Self>, app: AppHandle) -> anyhow::Result<()> {
        let (device_id, device_name, code, port) = self.store.snapshot();
        let blocked = self.store.blocked();
        let cfg = NodeConfig {
            device_id: device_id.clone(),
            device_name: device_name.clone(),
            group_code: code.clone(),
            listen_port: port,
            blocked_device_ids: blocked,
        };
        info!("[localclip] device={device_name} id={device_id} code={code}");
        let (node, mut events) = Node::start(cfg).await?;
        let actual_port = node.listen_port();
        self.store.set_port(actual_port);
        *self.node.lock().await = Some(node.clone());

        // Push an initial UI state so the page renders something even before
        // the first peer connects.
        push_state(&app, &self).await;

        // Event pump.
        let inner = self.clone();
        let app2 = app.clone();
        runtime().spawn(async move {
            while let Some(evt) = events.recv().await {
                inner.handle_event(&app2, evt).await;
            }
        });

        // Native clipboard listener: AddClipboardFormatListener on Windows,
        // NSPasteboard observation on macOS. Runs in its own thread.
        spawn_clipboard_listener(self.clone());

        Ok(())
    }

    async fn handle_event(self: &Arc<Self>, app: &AppHandle, evt: NodeEvent) {
        match evt {
            NodeEvent::PeerOnline(p) => {
                self.online
                    .lock()
                    .await
                    .insert(p.device_id.clone(), p.device_name.clone());
                push_state(app, self).await;
            }
            NodeEvent::PeerOffline { device_id } => {
                self.online.lock().await.remove(&device_id);
                push_state(app, self).await;
            }
            NodeEvent::ClipReceived { payload, from_name, .. } => match payload {
                ClipPayload::Text { text } => {
                    *self.last_received.lock().await = Some(text.clone());
                    write_text_to_clipboard(self, &text);
                    push_state(app, self).await;
                }
                ClipPayload::Image { width, height, data, .. } => {
                    let summary = format!("[image {width}×{height} from {from_name}]");
                    *self.last_received.lock().await = Some(summary);
                    write_image_to_clipboard(self, &data);
                    push_state(app, self).await;
                }
            },
        }
    }

    async fn snapshot_state(&self) -> UiState {
        let online = self.online.lock().await;
        let mut peers: Vec<PeerUi> = online
            .iter()
            .map(|(id, name)| PeerUi {
                device_id: id.clone(),
                device_name: name.clone(),
                online: true,
            })
            .collect();
        peers.sort_by(|a, b| a.device_name.to_lowercase().cmp(&b.device_name.to_lowercase()));
        UiState {
            device_id: self.store.device_id(),
            device_name: self.store.device_name(),
            group_code: self.store.group_code(),
            peers,
            last_received: self.last_received.lock().await.clone(),
        }
    }
}

async fn push_state(app: &AppHandle, inner: &Arc<ControllerInner>) {
    let state = inner.snapshot_state().await;
    let _ = app.emit("localclip://state", state);
}

// ---- Clipboard read/write -----------------------------------------------

fn make_clipboard() -> Option<Clipboard> {
    Clipboard::new()
        .map_err(|e| warn!(error = %e, "could not open clipboard"))
        .ok()
}

fn write_text_to_clipboard(inner: &Arc<ControllerInner>, text: &str) {
    *inner.suppress_next.lock().unwrap() = true;
    let Some(mut cb) = make_clipboard() else { return };
    if let Err(e) = cb.set_text(text) {
        warn!(error = %e, "set_text failed");
    }
}

fn write_image_to_clipboard(inner: &Arc<ControllerInner>, png: &[u8]) {
    // Decode received PNG bytes -> RGBA8 for the platform clipboard. Force
    // the PNG decoder explicitly so we don't depend on whatever format the
    // sender named (we only ever broadcast PNG anyway).
    let head: Vec<String> = png.iter().take(8).map(|b| format!("{b:02x}")).collect();
    tracing::debug!(bytes = png.len(), head = %head.join(" "), "decoding received image");
    let reader = match image::ImageReader::with_format(
        std::io::Cursor::new(png),
        image::ImageFormat::Png,
    )
    .decode()
    {
        Ok(i) => i.to_rgba8(),
        Err(e) => {
            warn!(error = %e, bytes = png.len(), "image decode failed");
            return;
        }
    };
    let (w, h) = (reader.width() as usize, reader.height() as usize);
    // Only flip the suppress flag if we actually wrote something — otherwise
    // a decode failure leaves the flag armed and eats the user's next copy.
    let Some(mut cb) = make_clipboard() else { return };
    let data = ImageData {
        width: w,
        height: h,
        bytes: Cow::Owned(reader.into_raw()),
    };
    match cb.set_image(data) {
        Ok(()) => {
            *inner.suppress_next.lock().unwrap() = true;
        }
        Err(e) => warn!(error = %e, "set_image failed"),
    }
}

/// Reads the platform clipboard right now and broadcasts whatever it carries
/// (text first, then image). Called every time the native listener fires.
fn read_and_broadcast(inner: &Arc<ControllerInner>) {
    // Loopback suppression: if we just wrote a received clip, skip the very
    // next change. The core's content-hash LoopbackGuard catches edges this
    // flag would miss.
    {
        let mut s = inner.suppress_next.lock().unwrap();
        if *s {
            *s = false;
            return;
        }
    }
    let Some(mut cb) = make_clipboard() else { return };

    // Prefer text, mirroring the macOS / Android policy.
    if let Ok(text) = cb.get_text() {
        if !text.is_empty() {
            let inner = inner.clone();
            runtime().spawn(async move {
                if let Some(node) = inner.node.lock().await.clone() {
                    node.broadcast_text(text).await;
                }
            });
            return;
        }
    }
    if let Ok(img) = cb.get_image() {
        // Re-encode RGBA -> PNG for transport (every peer agrees on bytes,
        // and the macOS / Android sides already speak PNG).
        let buf = match image::RgbaImage::from_raw(
            img.width as u32,
            img.height as u32,
            img.bytes.into_owned(),
        ) {
            Some(b) => b,
            None => {
                warn!("clipboard image had unexpected buffer size");
                return;
            }
        };
        let mut png = Vec::new();
        if let Err(e) = image::DynamicImage::ImageRgba8(buf.clone())
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        {
            warn!(error = %e, "encode-to-png failed");
            return;
        }
        let (w, h) = (buf.width(), buf.height());
        let inner = inner.clone();
        runtime().spawn(async move {
            if let Some(node) = inner.node.lock().await.clone() {
                node.broadcast_image("png".into(), w, h, png).await;
            }
        });
    }
}

/// Glue between the platform clipboard listener (`clipboard-master`) and our
/// controller. The handler is owned by a background thread that calls
/// `on_clipboard_change` every time the OS reports a clipboard change —
/// AddClipboardFormatListener on Windows, NSPasteboard observation on macOS.
struct ClipHandler {
    inner: Arc<ControllerInner>,
}
impl ClipboardHandler for ClipHandler {
    fn on_clipboard_change(&mut self) -> CallbackResult {
        read_and_broadcast(&self.inner);
        CallbackResult::Next
    }
    fn on_clipboard_error(&mut self, error: std::io::Error) -> CallbackResult {
        warn!(error = %error, "clipboard listener error");
        CallbackResult::Next
    }
}

fn spawn_clipboard_listener(inner: Arc<ControllerInner>) {
    std::thread::spawn(move || {
        let handler = ClipHandler { inner };
        match Master::new(handler) {
            Ok(mut master) => {
                if let Err(e) = master.run() {
                    warn!(error = %e, "clipboard master ended");
                }
            }
            Err(e) => warn!(error = %e, "failed to create clipboard master"),
        }
    });
}

// ---- Tauri commands -----------------------------------------------------

#[tauri::command]
async fn get_state(ctrl: State<'_, Controller>) -> Result<UiState, String> {
    Ok(ctrl.inner.snapshot_state().await)
}

#[tauri::command]
async fn join_group(code: String, ctrl: State<'_, Controller>, app: AppHandle) -> Result<(), String> {
    let normalized: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    if normalized.len() != 6 {
        return Err("group code must be 6 digits".into());
    }
    if normalized == ctrl.inner.store.group_code() {
        return Ok(());
    }
    ctrl.inner.store.set_group_code(&normalized);
    ctrl.inner.online.lock().await.clear();
    restart_node(&ctrl.inner, app).await
}

#[tauri::command]
async fn new_group(ctrl: State<'_, Controller>, app: AppHandle) -> Result<(), String> {
    let fresh = crypto::generate_group_code();
    ctrl.inner.store.set_group_code(&fresh);
    ctrl.inner.online.lock().await.clear();
    restart_node(&ctrl.inner, app).await
}

#[tauri::command]
async fn rename_device(name: String, ctrl: State<'_, Controller>, app: AppHandle) -> Result<(), String> {
    let trimmed = name.trim().to_string();
    if trimmed.is_empty() || trimmed == ctrl.inner.store.device_name() {
        return Ok(());
    }
    ctrl.inner.store.set_device_name(&trimmed);
    restart_node(&ctrl.inner, app).await
}

#[tauri::command]
async fn kick(device_id: String, ctrl: State<'_, Controller>, app: AppHandle) -> Result<(), String> {
    ctrl.inner.store.add_blocked(&device_id);
    if let Some(node) = ctrl.inner.node.lock().await.as_ref() {
        node.block_device(&device_id).await;
    }
    ctrl.inner.online.lock().await.remove(&device_id);
    push_state(&app, &ctrl.inner).await;
    Ok(())
}

async fn restart_node(inner: &Arc<ControllerInner>, app: AppHandle) -> Result<(), String> {
    *inner.node.lock().await = None;
    inner
        .clone()
        .start_node(app)
        .await
        .map_err(|e| e.to_string())
}

// ---- Entry point --------------------------------------------------------

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_target(false)
        .try_init();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let store = Store::load(app.handle())?;
            let ctrl = Controller::new(store);
            ctrl.spawn(app.handle().clone());
            app.manage(ctrl);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            join_group,
            new_group,
            rename_device,
            kick,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

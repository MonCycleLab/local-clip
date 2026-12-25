//! C ABI for embedding LocalClip's core in non-Rust hosts (Swift on macOS/iOS,
//! Kotlin on Android, etc.).
//!
//! Design choices:
//!
//! * Events are JSON strings. Hosts deserialize on their side. This keeps the
//!   ABI small and stable across protocol versions.
//! * Hosts pull events with `lc_node_poll_event` from a timer/run-loop rather
//!   than register a callback. Callbacks into the host would need careful
//!   thread-safety from inside the tokio runtime — a pull queue avoids that.
//! * All returned C strings must be freed with `lc_string_free`.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::sync::Arc;

use once_cell::sync::OnceCell;
use tokio::runtime::Runtime;
use localclip_core::embed::Bridge;
use localclip_core::{crypto, ClipPayload, Node, NodeConfig};

/// Shared multi-thread tokio runtime that owns all async tasks for the
/// process. Created lazily on first use.
fn runtime() -> &'static Runtime {
    static RT: OnceCell<Runtime> = OnceCell::new();
    RT.get_or_init(|| {
        Runtime::new().expect("failed to create tokio runtime")
    })
}

/// Initialize logging. Safe to call multiple times; subsequent calls no-op.
#[no_mangle]
pub extern "C" fn lc_init_logging() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| "info".into()),
            )
            .with_target(false)
            .try_init();
    });
}

/// Opaque handle returned by `lc_node_start`. The host treats it as a pointer.
pub struct LcNode {
    bridge: Bridge,
}

impl LcNode {
    fn inner(&self) -> &Arc<Node> {
        self.bridge.node()
    }
}

/// Generate a fresh random group code. Caller must free with `lc_string_free`.
#[no_mangle]
pub extern "C" fn lc_generate_group_code() -> *mut c_char {
    let code = crypto::generate_group_code();
    CString::new(code).expect("no NUL in code").into_raw()
}

/// Start a node. Returns NULL on failure. All inputs are borrowed C strings
/// (the FFI does not retain them past this call).
///
/// * `port`: 0 means "pick an ephemeral port".
#[no_mangle]
pub extern "C" fn lc_node_start(
    device_id: *const c_char,
    device_name: *const c_char,
    group_code: *const c_char,
    port: u16,
) -> *mut LcNode {
    let result = (|| -> anyhow::Result<*mut LcNode> {
        let did = c_str_to_string(device_id)?;
        let name = c_str_to_string(device_name)?;
        let code = c_str_to_string(group_code)?;

        let cfg = NodeConfig {
            device_id: did,
            device_name: name,
            group_code: code,
            listen_port: port,
            // The host re-applies its persisted blocklist via lc_node_block_device
            // right after start.
            blocked_device_ids: Vec::new(),
            // Platform comes from the build target; the C/JNI ABI has no
            // app-version input, so it is left empty (display-only field).
            platform: None,
            app_version: String::new(),
            paused: false,
            dial_all: false,
            discovery: localclip_core::DiscoveryMode::Builtin,
        };

        let (node, events) = runtime().block_on(Node::start(cfg))?;
        let handle = Box::new(LcNode { bridge: Bridge::new(node, events) });
        Ok(Box::into_raw(handle))
    })();
    result.unwrap_or(std::ptr::null_mut())
}

/// Stop and free a node handle. Blocks until the node has shut down (port
/// released, mDNS service unregistered, background tasks ended; bounded to a
/// few seconds), then frees it.
#[no_mangle]
pub extern "C" fn lc_node_free(node: *mut LcNode) {
    if node.is_null() {
        return;
    }
    let handle = unsafe { Box::from_raw(node) };
    if let Err(e) = runtime().block_on(handle.inner().shutdown()) {
        tracing::warn!(error = %e, "node shutdown incomplete");
    }
    drop(handle);
}

/// Broadcast a piece of text as a clipboard update from this device.
#[no_mangle]
pub extern "C" fn lc_node_broadcast_text(node: *mut LcNode, text: *const c_char) {
    if node.is_null() {
        return;
    }
    let node = unsafe { &*node };
    let Ok(text) = c_str_to_string(text) else { return };
    let inner = node.inner().clone();
    runtime().spawn(async move {
        if let Err(e) = inner.broadcast_text(text).await {
            tracing::warn!(error = %e, "text not broadcast");
        }
    });
}

/// Broadcast an image as a clipboard update.
///
/// `format` is a NUL-terminated tag like "png". `data`/`data_len` carry the
/// raw image bytes (may contain NUL, hence the explicit length). The FFI
/// copies the bytes before returning, so the caller may free them immediately.
#[no_mangle]
pub extern "C" fn lc_node_broadcast_image(
    node: *mut LcNode,
    format: *const c_char,
    width: u32,
    height: u32,
    data: *const u8,
    data_len: usize,
) {
    if node.is_null() || data.is_null() {
        return;
    }
    let node = unsafe { &*node };
    let format = c_str_to_string(format).unwrap_or_else(|_| "png".to_string());
    let bytes = unsafe { std::slice::from_raw_parts(data, data_len) }.to_vec();
    let inner = node.inner().clone();
    runtime().spawn(async move {
        if let Err(e) = inner.broadcast_image(format, width, height, bytes).await {
            tracing::warn!(error = %e, "image not broadcast");
        }
    });
}

/// The TCP port the node is actually listening on. The host should persist
/// this and pass it back as `port` on the next start for stable reconnects.
#[no_mangle]
pub extern "C" fn lc_node_listen_port(node: *mut LcNode) -> u16 {
    if node.is_null() {
        return 0;
    }
    let node = unsafe { &*node };
    node.inner().listen_port()
}

/// Kick a device: refuse/drop its connection and stop syncing with it.
#[no_mangle]
pub extern "C" fn lc_node_block_device(node: *mut LcNode, device_id: *const c_char) {
    if node.is_null() {
        return;
    }
    let node = unsafe { &*node };
    let Ok(id) = c_str_to_string(device_id) else { return };
    let inner = node.inner().clone();
    runtime().spawn(async move {
        inner.block_device(&id).await;
    });
}

/// Reverse [`lc_node_block_device`].
#[no_mangle]
pub extern "C" fn lc_node_unblock_device(node: *mut LcNode, device_id: *const c_char) {
    if node.is_null() {
        return;
    }
    let node = unsafe { &*node };
    let Ok(id) = c_str_to_string(device_id) else { return };
    let inner = node.inner().clone();
    runtime().spawn(async move {
        inner.unblock_device(&id).await;
    });
}

/// Poll for the next pending event.
///
/// Returns a JSON string (caller frees with `lc_string_free`) or NULL when no
/// events are queued. Host should call this periodically from a timer.
///
/// JSON envelope:
/// ```json
/// {"type":"peer_online","device_id":"...","device_name":"..."}
/// {"type":"peer_offline","device_id":"..."}
/// {"type":"clip_received_text","from":"...","from_name":"...","timestamp_ms":...,"text":"..."}
/// {"type":"clip_received_image","from":"...","from_name":"...","timestamp_ms":...,"format":"png","width":..,"height":..,"data_b64":"..."}
/// ```
#[no_mangle]
pub extern "C" fn lc_node_poll_event(node: *mut LcNode) -> *mut c_char {
    if node.is_null() {
        return std::ptr::null_mut();
    }
    let node = unsafe { &*node };
    match node.bridge.poll_event() {
        Some(json) => into_c(json),
        None => std::ptr::null_mut(),
    }
}

/// Snapshot of currently known peers. Returns a JSON array string (caller
/// frees with `lc_string_free`).
#[no_mangle]
pub extern "C" fn lc_node_peers_json(node: *mut LcNode) -> *mut c_char {
    if node.is_null() {
        return std::ptr::null_mut();
    }
    let node = unsafe { &*node };
    let peers = runtime().block_on(node.inner().peers());
    let json = localclip_core::embed::peers_to_json(&peers);
    CString::new(json).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

// ---- v0.5.0 (plan §4.7; header: add only) ---------------------------------

/// Borrow the handle, or `None` for NULL.
fn handle<'a>(node: *mut LcNode) -> Option<&'a LcNode> {
    if node.is_null() {
        None
    } else {
        Some(unsafe { &*node })
    }
}

fn into_c(s: String) -> *mut c_char {
    CString::new(s).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// Copy `data[..len]` (NULL → empty).
fn bytes(data: *const u8, len: usize) -> Vec<u8> {
    if data.is_null() || len == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(data, len) }.to_vec()
    }
}

fn image(format: *const c_char, width: u32, height: u32, data: *const u8, len: usize) -> ClipPayload {
    ClipPayload::Image {
        format: c_str_to_string(format).unwrap_or_else(|_| "png".to_string()),
        width,
        height,
        data: bytes(data, len),
    }
}

/// Start a node from a configuration JSON (`embed::StartConfig`: device_id,
/// name, code, port, platform, app_version, paused, dial_all, blocked,
/// discovery). Returns NULL on failure.
#[no_mangle]
pub extern "C" fn lc_node_start_v2(config_json: *const c_char) -> *mut LcNode {
    let Ok(cfg) = c_str_to_string(config_json) else { return std::ptr::null_mut() };
    match runtime().block_on(Bridge::start(&cfg)) {
        Ok(bridge) => Box::into_raw(Box::new(LcNode { bridge })),
        Err(e) => {
            tracing::warn!(error = %e, "lc_node_start_v2 failed");
            std::ptr::null_mut()
        }
    }
}

/// A local copy: make it the current clip (call for every local copy, also
/// with nobody online; not for sensitive content).
#[no_mangle]
pub extern "C" fn lc_node_set_latest_local_text(node: *mut LcNode, text: *const c_char) {
    let (Some(n), Ok(text)) = (handle(node), c_str_to_string(text)) else { return };
    n.inner().set_latest_local(ClipPayload::Text { text });
}

/// Image counterpart of [`lc_node_set_latest_local_text`] (bytes copied).
#[no_mangle]
pub extern "C" fn lc_node_set_latest_local_image(
    node: *mut LcNode,
    format: *const c_char,
    width: u32,
    height: u32,
    data: *const u8,
    data_len: usize,
) {
    let Some(n) = handle(node) else { return };
    n.inner().set_latest_local(image(format, width, height, data, data_len));
}

/// Remote content was written to the clipboard. `meta_json`: source,
/// source_instance, source_seq, age_ms. The content is the one received or
/// fetched with that source and source_seq. Bad JSON or content no longer
/// remembered: logged, nothing changes.
#[no_mangle]
pub extern "C" fn lc_node_set_latest_applied(node: *mut LcNode, meta_json: *const c_char) {
    let (Some(n), Ok(meta)) = (handle(node), c_str_to_string(meta_json)) else { return };
    n.bridge.set_latest_applied(&meta);
}

/// Forget the current clip (group switch, pause).
#[no_mangle]
pub extern "C" fn lc_node_invalidate_latest(node: *mut LcNode) {
    if let Some(n) = handle(node) {
        n.inner().invalidate_latest();
    }
}

/// Blocking: foreground pull. `known_json` is a JSON array of device ids.
/// Returns PullResult JSON (metadata only); free with lc_string_free.
#[no_mangle]
pub extern "C" fn lc_node_foreground_pull(node: *mut LcNode, known_json: *const c_char, deadline_ms: u32) -> *mut c_char {
    let Some(n) = handle(node) else { return std::ptr::null_mut() };
    let known = c_str_to_string(known_json).unwrap_or_default();
    into_c(runtime().block_on(n.bridge.foreground_pull(&known, deadline_ms)))
}

/// Blocking: fetch the content of one clip. Returns FetchResult JSON
/// (`result` + `payload`, image data base64); free with lc_string_free.
#[no_mangle]
pub extern "C" fn lc_node_fetch_latest(
    node: *mut LcNode,
    from: *const c_char,
    source: *const c_char,
    source_seq: u64,
    timeout_ms: u32,
) -> *mut c_char {
    let (Some(n), Ok(from), Ok(source)) = (handle(node), c_str_to_string(from), c_str_to_string(source)) else {
        return std::ptr::null_mut();
    };
    into_c(runtime().block_on(n.bridge.fetch_latest(&from, &source, source_seq, timeout_ms)))
}

/// Pure: DecideInput JSON → Decision JSON (or `{"error":..}`); free with
/// lc_string_free.
#[no_mangle]
pub extern "C" fn lc_sync_decide(input_json: *const c_char) -> *mut c_char {
    let input = c_str_to_string(input_json).unwrap_or_default();
    into_c(localclip_core::embed::decide_json(&input))
}

/// Blocking (up to about 2 s): broadcast and return SendReport JSON, or
/// `{"error":"too_large",..}`. sensitive = 1: one-off sensitive send.
#[no_mangle]
pub extern "C" fn lc_node_broadcast_text_v2(node: *mut LcNode, text: *const c_char, sensitive: i32) -> *mut c_char {
    let (Some(n), Ok(text)) = (handle(node), c_str_to_string(text)) else { return std::ptr::null_mut() };
    into_c(runtime().block_on(n.bridge.broadcast_v2(ClipPayload::Text { text }, sensitive != 0)))
}

/// Image counterpart of [`lc_node_broadcast_text_v2`] (bytes copied).
#[no_mangle]
pub extern "C" fn lc_node_broadcast_image_v2(
    node: *mut LcNode,
    format: *const c_char,
    width: u32,
    height: u32,
    data: *const u8,
    data_len: usize,
    sensitive: i32,
) -> *mut c_char {
    let Some(n) = handle(node) else { return std::ptr::null_mut() };
    into_c(runtime().block_on(n.bridge.broadcast_v2(image(format, width, height, data, data_len), sensitive != 0)))
}

/// Discovery "external" (plan §4.6 fallback): the host found a service.
/// `json`: `{"txt":{..},"addrs":["ip",..],"port":n}`. Returns 1 if parsed.
#[no_mangle]
pub extern "C" fn lc_node_external_peer_found(node: *mut LcNode, json: *const c_char) -> i32 {
    let (Some(n), Ok(json)) = (handle(node), c_str_to_string(json)) else { return 0 };
    n.bridge.external_peer_found(&json) as i32
}

/// Discovery "external": the host lost the service of `device_id`.
#[no_mangle]
pub extern "C" fn lc_node_external_peer_lost(node: *mut LcNode, device_id: *const c_char) {
    let (Some(n), Ok(id)) = (handle(node), c_str_to_string(device_id)) else { return };
    n.inner().external_peer_lost(&id);
}

/// Discovery "external": what the host should advertise, as JSON
/// (instance_name, service_type, port, txt as [[key, value], ..]).
#[no_mangle]
pub extern "C" fn lc_node_advertisement(node: *mut LcNode) -> *mut c_char {
    match handle(node) {
        Some(n) => into_c(n.bridge.advertisement_json()),
        None => std::ptr::null_mut(),
    }
}

/// Test builds only (`test-support`; never in release libraries): dial
/// `addr` ("ip:port") directly, without discovery. Returns 1 if parsed.
#[cfg(feature = "test-support")]
#[no_mangle]
pub extern "C" fn lc_node_add_test_peer(node: *mut LcNode, addr: *const c_char) -> i32 {
    let (Some(n), Ok(addr)) = (handle(node), c_str_to_string(addr)) else { return 0 };
    let Ok(addr) = addr.parse() else { return 0 };
    let _rt = runtime().enter();
    n.inner().add_static_peer(addr);
    1
}

/// Free a string returned by any `lc_*` function.
#[no_mangle]
pub extern "C" fn lc_string_free(s: *mut c_char) {
    if s.is_null() {
        return;
    }
    unsafe {
        drop(CString::from_raw(s));
    }
}

fn c_str_to_string(s: *const c_char) -> anyhow::Result<String> {
    if s.is_null() {
        anyhow::bail!("null string");
    }
    let cstr = unsafe { CStr::from_ptr(s) };
    Ok(cstr.to_str()?.to_string())
}

#[cfg(all(test, feature = "test-support"))]
mod tests_v2;

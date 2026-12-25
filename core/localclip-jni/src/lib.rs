//! JNI bridge for embedding LocalClip's core in an Android (Kotlin) app.
//!
//! Mirrors the C-ABI design in `localclip-ffi`: events are delivered as JSON
//! strings that the host pulls from a timer, and a node handle is passed back
//! and forth as a `jlong`. Event/peer JSON encoding is shared via
//! `localclip_core::embed`.
//!
//! Kotlin side declares matching `external` functions on a class named
//! `com.localclip.android.NativeBridge`.

use std::sync::Arc;

use jni::objects::{JByteArray, JClass, JString};
use jni::sys::{jint, jlong, jstring};
use jni::JNIEnv;
use once_cell::sync::OnceCell;
use tokio::runtime::Runtime;
use tokio::sync::{mpsc, Mutex};

use localclip_core::{crypto, embed, Node, NodeConfig, NodeEvent};

fn runtime() -> &'static Runtime {
    static RT: OnceCell<Runtime> = OnceCell::new();
    RT.get_or_init(|| Runtime::new().expect("failed to create tokio runtime"))
}

/// Boxed node handle handed to Kotlin as a `jlong`.
struct JniNode {
    inner: Arc<Node>,
    events: Mutex<mpsc::UnboundedReceiver<NodeEvent>>,
}

// ---- helpers -------------------------------------------------------------

fn jstring_to_string(env: &mut JNIEnv, s: &JString) -> Option<String> {
    if s.is_null() {
        return None;
    }
    env.get_string(s).ok().map(|js| js.into())
}

unsafe fn handle_ref<'a>(handle: jlong) -> Option<&'a JniNode> {
    if handle == 0 {
        None
    } else {
        Some(&*(handle as *const JniNode))
    }
}

fn empty_jstring(env: &JNIEnv) -> jstring {
    env.new_string("").map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

// ---- exported functions --------------------------------------------------

#[no_mangle]
pub extern "system" fn Java_com_localclip_android_NativeBridge_nativeInitLogging(
    _env: JNIEnv,
    _class: JClass,
) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let builder = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_target(false)
            .with_max_level(tracing::Level::DEBUG);
        // On Android, route to logcat; elsewhere (host test builds) to stderr.
        #[cfg(target_os = "android")]
        let _ = builder.with_writer(logcat::MakeLogcat).try_init();
        #[cfg(not(target_os = "android"))]
        let _ = builder.try_init();
    });
}

#[no_mangle]
pub extern "system" fn Java_com_localclip_android_NativeBridge_nativeGenerateGroupCode(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    env.new_string(crypto::generate_group_code())
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_com_localclip_android_NativeBridge_nativeStart(
    mut env: JNIEnv,
    _class: JClass,
    device_id: JString,
    device_name: JString,
    group_code: JString,
    port: jint,
) -> jlong {
    let (Some(device_id), Some(device_name), Some(group_code)) = (
        jstring_to_string(&mut env, &device_id),
        jstring_to_string(&mut env, &device_name),
        jstring_to_string(&mut env, &group_code),
    ) else {
        return 0;
    };

    let cfg = NodeConfig {
        device_id,
        device_name,
        group_code,
        listen_port: port as u16,
        blocked_device_ids: Vec::new(),
        // Platform comes from the build target; the C/JNI ABI has no
        // app-version input, so it is left empty (display-only field).
        platform: None,
        app_version: String::new(),
        paused: false,
        dial_all: false,
        discovery: localclip_core::DiscoveryMode::Builtin,
    };

    match runtime().block_on(Node::start(cfg)) {
        Ok((node, events)) => {
            let handle = Box::new(JniNode {
                inner: node,
                events: Mutex::new(events),
            });
            Box::into_raw(handle) as jlong
        }
        Err(e) => {
            tracing::error!(error = %e, "nativeStart failed");
            0
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_com_localclip_android_NativeBridge_nativeListenPort(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jint {
    match unsafe { handle_ref(handle) } {
        Some(n) => n.inner.listen_port() as jint,
        None => 0,
    }
}

#[no_mangle]
pub extern "system" fn Java_com_localclip_android_NativeBridge_nativeBroadcastText(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    text: JString,
) {
    let Some(node) = (unsafe { handle_ref(handle) }) else { return };
    let Some(text) = jstring_to_string(&mut env, &text) else { return };
    let inner = node.inner.clone();
    runtime().spawn(async move {
        if let Err(e) = inner.broadcast_text(text).await {
            tracing::warn!(error = %e, "text not broadcast");
        }
    });
}

#[no_mangle]
pub extern "system" fn Java_com_localclip_android_NativeBridge_nativeBroadcastImage(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    format: JString,
    width: jint,
    height: jint,
    data: JByteArray,
) {
    let Some(node) = (unsafe { handle_ref(handle) }) else { return };
    let format = jstring_to_string(&mut env, &format).unwrap_or_else(|| "png".to_string());
    let Ok(bytes) = env.convert_byte_array(&data) else { return };
    let inner = node.inner.clone();
    runtime().spawn(async move {
        if let Err(e) = inner
            .broadcast_image(format, width as u32, height as u32, bytes)
            .await
        {
            tracing::warn!(error = %e, "image not broadcast");
        }
    });
}

#[no_mangle]
pub extern "system" fn Java_com_localclip_android_NativeBridge_nativePollEvent(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    let Some(node) = (unsafe { handle_ref(handle) }) else {
        return std::ptr::null_mut();
    };
    let evt = runtime().block_on(async {
        let mut rx = node.events.lock().await;
        rx.try_recv().ok()
    });
    match evt {
        Some(e) => env
            .new_string(embed::event_to_json(&e))
            .map(|s| s.into_raw())
            .unwrap_or(std::ptr::null_mut()),
        None => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_localclip_android_NativeBridge_nativePeersJson(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jstring {
    let Some(node) = (unsafe { handle_ref(handle) }) else {
        return empty_jstring(&env);
    };
    let peers = runtime().block_on(node.inner.peers());
    env.new_string(embed::peers_to_json(&peers))
        .map(|s| s.into_raw())
        .unwrap_or_else(|_| empty_jstring(&env))
}

#[no_mangle]
pub extern "system" fn Java_com_localclip_android_NativeBridge_nativeBlockDevice(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    device_id: JString,
) {
    let Some(node) = (unsafe { handle_ref(handle) }) else { return };
    let Some(id) = jstring_to_string(&mut env, &device_id) else { return };
    let inner = node.inner.clone();
    runtime().spawn(async move { inner.block_device(&id).await });
}

#[no_mangle]
pub extern "system" fn Java_com_localclip_android_NativeBridge_nativeUnblockDevice(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    device_id: JString,
) {
    let Some(node) = (unsafe { handle_ref(handle) }) else { return };
    let Some(id) = jstring_to_string(&mut env, &device_id) else { return };
    let inner = node.inner.clone();
    runtime().spawn(async move { inner.unblock_device(&id).await });
}

#[no_mangle]
pub extern "system" fn Java_com_localclip_android_NativeBridge_nativeFree(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    if handle != 0 {
        // Stop the node (port, mDNS, tasks; bounded to a few seconds) before
        // freeing the handle.
        let node = unsafe { Box::from_raw(handle as *mut JniNode) };
        if let Err(e) = runtime().block_on(node.inner.shutdown()) {
            tracing::warn!(error = %e, "node shutdown incomplete");
        }
        drop(node);
    }
}

/// Routes `tracing` output to Android logcat (tag "LocalClip").
#[cfg(target_os = "android")]
mod logcat {
    use std::ffi::CString;
    use std::io::Write;
    use std::os::raw::{c_char, c_int};
    use tracing_subscriber::fmt::MakeWriter;

    extern "C" {
        fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }
    const ANDROID_LOG_INFO: c_int = 4;

    pub struct LogcatWriter;
    impl Write for LogcatWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if let Ok(s) = std::str::from_utf8(buf) {
                let trimmed = s.trim_end();
                if !trimmed.is_empty() {
                    if let (Ok(tag), Ok(msg)) =
                        (CString::new("LocalClip"), CString::new(trimmed))
                    {
                        unsafe { __android_log_write(ANDROID_LOG_INFO, tag.as_ptr(), msg.as_ptr()) };
                    }
                }
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    pub struct MakeLogcat;
    impl<'a> MakeWriter<'a> for MakeLogcat {
        type Writer = LogcatWriter;
        fn make_writer(&'a self) -> Self::Writer {
            LogcatWriter
        }
    }
}

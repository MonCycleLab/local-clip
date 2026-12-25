//! Clipboard change listeners (plan §6.1, D12). Started once at app start;
//! each change goes to [`crate::ControllerInner::local_changed`], which hands
//! it to whatever node is current.
//!
//! - macOS: poll `NSPasteboard.changeCount` every 300 ms on its own thread.
//!   Contents are read only when the permission state allows it (§6.2);
//!   `accessBehavior` is queried every 2 s and right before each read.
//! - Windows: `clipboard-master` (AddClipboardFormatListener).
//!
//! While paused, or with no node, a change is noticed but nothing is read
//! (so resuming never sends what was copied during the pause).

use std::sync::Arc;

use crate::ControllerInner;

#[cfg(target_os = "macos")]
pub fn spawn(inner: Arc<ControllerInner>) {
    use std::time::{Duration, Instant};

    use objc2_app_kit::NSPasteboard;

    const POLL: Duration = Duration::from_millis(300);
    const QUERY: Duration = Duration::from_secs(2);

    std::thread::Builder::new()
        .name("clipboard-poll".into())
        .spawn(move || {
            let pb = NSPasteboard::generalPasteboard();
            let mut last = pb.changeCount();
            let mut queried = Instant::now();
            inner.refresh_perm(crate::perm::on_query);
            loop {
                std::thread::sleep(POLL);
                if queried.elapsed() >= QUERY {
                    queried = Instant::now();
                    inner.refresh_perm(crate::perm::on_query);
                }
                let count = pb.changeCount();
                if count == last {
                    continue;
                }
                last = count;
                if !inner.wants_local() {
                    continue;
                }
                if !inner.refresh_perm(crate::perm::on_query).may_read() {
                    continue;
                }
                let slow = inner.local_changed();
                inner.refresh_perm(|s, a| crate::perm::after_read(s, a, slow));
            }
        })
        .expect("spawn clipboard poll thread");
}

#[cfg(windows)]
pub fn spawn(inner: Arc<ControllerInner>) {
    use clipboard_master::{CallbackResult, ClipboardHandler, Master};
    use tracing::warn;

    struct Handler(Arc<ControllerInner>);
    impl ClipboardHandler for Handler {
        fn on_clipboard_change(&mut self) -> CallbackResult {
            if self.0.wants_local() {
                let _ = self.0.local_changed();
            }
            CallbackResult::Next
        }
        fn on_clipboard_error(&mut self, error: std::io::Error) -> CallbackResult {
            warn!(error = %error, "clipboard listener error");
            CallbackResult::Next
        }
    }

    std::thread::spawn(move || match Master::new(Handler(inner)) {
        Ok(mut master) => {
            if let Err(e) = master.run() {
                warn!(error = %e, "clipboard listener ended");
            }
        }
        Err(e) => warn!(error = %e, "failed to create clipboard listener"),
    });
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn spawn(_inner: Arc<ControllerInner>) {
    tracing::warn!("no clipboard listener on this platform");
}

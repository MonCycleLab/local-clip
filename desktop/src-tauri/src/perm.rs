//! macOS clipboard read permission (plan §6.2). The state machine is a pure
//! function so every `accessBehavior` value and transition is unit-tested;
//! T0 found that a fresh install is already `alwaysAllow`, so the other
//! branches can't be reached on a real 27.3 system.

use serde::Serialize;

/// `NSPasteboard.accessBehavior` (macOS 15.4+).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Default,
    Ask,
    AlwaysAllow,
    AlwaysDeny,
}

impl Access {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "default" => Some(Access::Default),
            "ask" => Some(Access::Ask),
            "alwaysAllow" => Some(Access::AlwaysAllow),
            "alwaysDeny" => Some(Access::AlwaysDeny),
            _ => None,
        }
    }
}

/// `UiState.clipboard_permission`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Perm {
    Ok,
    NeedsAllow,
    Denied,
    NotApplicable,
}

/// Consecutive slow reads that ended still at `default` before we stop
/// reading in the background: the system is holding each read for the user
/// (D37). Fast reads at `default` never count, so a system that reports
/// `default` but doesn't ask keeps syncing.
pub const SLOW_READS_LIMIT: u8 = 2;
/// A read the system held this long was waiting for the user (D37).
pub const PROMPT_READ_MS: u64 = 1000;
/// Larger reads may just be slow (some apps only produce the data when it's
/// read), so they never count as held by the system.
pub const SLOW_READ_MAX_BYTES: usize = 1024 * 1024;

/// Whether one read counts as held by the system: it took at least
/// [`PROMPT_READ_MS`], timed from the first call that fetches contents to
/// the end of the read, and returned at most [`SLOW_READ_MAX_BYTES`].
pub fn is_slow_read(elapsed: std::time::Duration, bytes: usize) -> bool {
    elapsed >= std::time::Duration::from_millis(PROMPT_READ_MS) && bytes <= SLOW_READ_MAX_BYTES
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermState {
    pub perm: Perm,
    /// Consecutive slow reads after which `accessBehavior` was still `default`.
    pub slow_reads: u8,
    /// The user pressed "Allow access" and we're still not `ok`: the button
    /// becomes "Open System Settings" (LocalClip is in the list by now).
    pub prompted: bool,
}

impl PermState {
    pub const fn ok() -> Self {
        PermState { perm: Perm::Ok, slow_reads: 0, prompted: false }
    }
    pub const fn not_applicable() -> Self {
        PermState { perm: Perm::NotApplicable, slow_reads: 0, prompted: false }
    }

    /// Background reads are allowed only in `ok` (or where there's no
    /// permission at all).
    pub fn may_read(&self) -> bool {
        matches!(self.perm, Perm::Ok | Perm::NotApplicable)
    }

    /// "Try again" under "Open System Settings": only once "Allow access"
    /// has been pressed and we're still in needs_allow. Pressing it runs the
    /// same read and [`after_user_read`] again.
    pub fn can_retry(&self) -> bool {
        self.perm == Perm::NeedsAllow && self.prompted
    }

    /// Which primary button the notice shows.
    pub fn action(&self) -> Option<&'static str> {
        match self.perm {
            Perm::NeedsAllow if !self.prompted => Some("allow"),
            Perm::NeedsAllow | Perm::Denied => Some("open_settings"),
            _ => None,
        }
    }
}

/// A query (every 2 s, before each read, when the panel opens).
pub fn on_query(s: PermState, access: Access) -> PermState {
    if s.perm == Perm::NotApplicable {
        return s;
    }
    let perm = match access {
        Access::AlwaysAllow => Perm::Ok,
        // Stays in needs_allow: reading again could bring the dialog back,
        // so only the user's click (or alwaysAllow) ends it.
        Access::Default if s.slow_reads >= SLOW_READS_LIMIT => Perm::NeedsAllow,
        Access::Default => Perm::Ok,
        Access::Ask => Perm::NeedsAllow,
        Access::AlwaysDeny => Perm::Denied,
    };
    PermState {
        perm,
        slow_reads: if access == Access::Default { s.slow_reads } else { 0 },
        prompted: s.prompted && perm != Perm::Ok,
    }
}

/// The query right after a background read of the contents; `slow` is
/// [`is_slow_read`] for that read. Only slow reads still at `default` count,
/// and a fast one resets the count.
pub fn after_read(s: PermState, access: Access, slow: bool) -> PermState {
    let slow_reads = if access == Access::Default && slow {
        s.slow_reads.saturating_add(1)
    } else {
        0
    };
    on_query(PermState { slow_reads, ..s }, access)
}

/// The query after the read the user started with "Allow access" (timed the
/// same way). We don't assume what the system dialog did:
/// - `alwaysAllow`, or `default` and fast (the system didn't hold it): `ok`,
///   background reads resume;
/// - `default` and slow (the system asks every time, e.g. "allow once"):
///   stays `needs_allow`, and the button turns into "Open System Settings",
///   where LocalClip is listed by now;
/// - anything else follows the state table, with the Settings button if
///   it's still not `ok`.
pub fn after_user_read(s: PermState, access: Access, slow: bool) -> PermState {
    let n = if access == Access::Default && slow {
        PermState { perm: Perm::NeedsAllow, slow_reads: s.slow_reads.max(SLOW_READS_LIMIT), prompted: true }
    } else {
        after_read(s, access, slow)
    };
    PermState { prompted: n.perm != Perm::Ok, ..n }
}

// ---- Query ---------------------------------------------------------------

/// Starting state: `ok` on macOS (below 15.4 it never changes), no
/// permission at all elsewhere.
pub fn initial() -> PermState {
    if cfg!(target_os = "macos") {
        PermState::ok()
    } else {
        PermState::not_applicable()
    }
}

/// Debug builds only: `LOCALCLIP_FAKE_ACCESS_BEHAVIOR` (and the debug
/// command of the same name) replaces what the system reports, to exercise
/// the states T0 couldn't reach (§6.2). Not compiled into release builds.
#[cfg(debug_assertions)]
pub static FAKE: std::sync::Mutex<Option<Access>> = std::sync::Mutex::new(None);

/// Debug builds only: `LOCALCLIP_FAKE_READ_DELAY_MS` (and the debug stdin
/// command `read-delay`) sleeps this long at the start of every timed
/// clipboard read, standing in for a system dialog waiting for the user
/// (D37). Not compiled into release builds.
#[cfg(debug_assertions)]
pub static FAKE_READ_DELAY_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(debug_assertions)]
pub fn init_fake_from_env() {
    if let Ok(v) = std::env::var("LOCALCLIP_FAKE_ACCESS_BEHAVIOR") {
        match Access::parse(&v) {
            Some(a) => *FAKE.lock().unwrap() = Some(a),
            None => tracing::warn!(value = %v, "unknown LOCALCLIP_FAKE_ACCESS_BEHAVIOR"),
        }
    }
    if let Ok(v) = std::env::var("LOCALCLIP_FAKE_READ_DELAY_MS") {
        match v.parse::<u64>() {
            Ok(ms) => FAKE_READ_DELAY_MS.store(ms, std::sync::atomic::Ordering::Relaxed),
            Err(_) => tracing::warn!(value = %v, "unknown LOCALCLIP_FAKE_READ_DELAY_MS"),
        }
    }
}

/// `None` = nothing to apply (not macOS, or below 15.4).
pub fn query() -> Option<Access> {
    #[cfg(debug_assertions)]
    if let Some(a) = *FAKE.lock().unwrap() {
        return Some(a);
    }
    #[cfg(target_os = "macos")]
    return query_system();
    #[cfg(not(target_os = "macos"))]
    None
}

// ---- macOS probe --------------------------------------------------------

/// `None` below macOS 15.4, where there's no such setting (state stays `ok`).
#[cfg(target_os = "macos")]
pub fn query_system() -> Option<Access> {
    use objc2_app_kit::{NSPasteboard, NSPasteboardAccessBehavior as B};
    use objc2_foundation::{NSOperatingSystemVersion, NSProcessInfo};
    let v = NSOperatingSystemVersion { majorVersion: 15, minorVersion: 4, patchVersion: 0 };
    if !NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(v) {
        return None;
    }
    let b = NSPasteboard::generalPasteboard().accessBehavior();
    Some(match b {
        B::AlwaysAllow => Access::AlwaysAllow,
        B::Ask => Access::Ask,
        B::AlwaysDeny => Access::AlwaysDeny,
        _ => Access::Default,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use Access::*;

    #[test]
    fn each_access_value_maps_to_its_state() {
        let s = PermState::ok();
        assert_eq!(on_query(s, AlwaysAllow).perm, Perm::Ok);
        assert_eq!(on_query(s, Default).perm, Perm::Ok); // D26
        assert_eq!(on_query(s, Ask).perm, Perm::NeedsAllow);
        assert_eq!(on_query(s, AlwaysDeny).perm, Perm::Denied);
        assert!(on_query(s, Default).may_read());
        assert!(!on_query(s, Ask).may_read());
        assert!(!on_query(s, AlwaysDeny).may_read());
        assert_eq!(on_query(s, Ask).action(), Some("allow"));
        assert_eq!(on_query(s, AlwaysDeny).action(), Some("open_settings"));
        assert_eq!(on_query(s, AlwaysAllow).action(), None);
    }

    const FAST: bool = false;
    const SLOW: bool = true;

    #[test]
    fn default_with_fast_reads_keeps_reading() {
        // A system that reports default but doesn't ask (D37).
        let mut s = PermState::ok();
        for _ in 0..20 {
            s = after_read(s, Default, FAST);
            assert_eq!(s, PermState::ok());
            s = on_query(s, Default);
            assert!(s.may_read());
        }
    }

    #[test]
    fn two_slow_reads_at_default_stop_background_reads() {
        let s = after_read(PermState::ok(), Default, SLOW);
        assert_eq!(s.perm, Perm::Ok);
        let s = after_read(s, Default, SLOW);
        assert_eq!(s.perm, Perm::NeedsAllow);
        assert!(!s.may_read());
        assert_eq!(s.action(), Some("allow"));
        // Periodic queries don't bring it back while it's still default.
        assert_eq!(on_query(s, Default).perm, Perm::NeedsAllow);
        assert_eq!(on_query(on_query(s, Default), Default).perm, Perm::NeedsAllow);
        // alwaysAllow does, and resets the count.
        let s = on_query(s, AlwaysAllow);
        assert_eq!(s, PermState::ok());
        assert_eq!(after_read(s, Default, SLOW).perm, Perm::Ok);
    }

    #[test]
    fn slow_fast_slow_does_not_trip() {
        let mut s = PermState::ok();
        for slow in [SLOW, FAST, SLOW, FAST, SLOW] {
            s = after_read(s, Default, slow);
            assert_eq!(s.perm, Perm::Ok);
        }
        // A slow read that ends at another value resets the count too.
        let s = after_read(after_read(PermState::ok(), Default, SLOW), AlwaysAllow, SLOW);
        assert_eq!(s.slow_reads, 0);
        assert_eq!(after_read(s, Default, SLOW).perm, Perm::Ok);
    }

    #[test]
    fn large_slow_reads_never_count() {
        let big = SLOW_READ_MAX_BYTES + 1;
        let slow = is_slow_read(Duration::from_secs(5), big);
        assert!(!slow);
        let mut s = PermState::ok();
        for _ in 0..5 {
            s = after_read(s, Default, slow);
        }
        assert_eq!(s, PermState::ok());
    }

    #[test]
    fn slow_read_boundaries() {
        let ms = Duration::from_millis;
        assert!(!is_slow_read(ms(PROMPT_READ_MS - 1), 0));
        assert!(is_slow_read(ms(PROMPT_READ_MS), 0));
        assert!(is_slow_read(ms(PROMPT_READ_MS), SLOW_READ_MAX_BYTES));
        assert!(!is_slow_read(ms(PROMPT_READ_MS), SLOW_READ_MAX_BYTES + 1));
        assert!(!is_slow_read(ms(0), 10));
        assert!(is_slow_read(Duration::from_secs(60), 10));
    }

    #[test]
    fn allow_access_from_slow_default_guard() {
        let stuck = after_read(after_read(PermState::ok(), Default, SLOW), Default, SLOW);
        assert_eq!(stuck.action(), Some("allow"));
        // Fast and still default: the system didn't hold it, back to ok and
        // background reads resume.
        let s = after_user_read(stuck, Default, FAST);
        assert_eq!(s, PermState::ok());
        assert!(after_read(s, Default, FAST).may_read());
        // Slow and still default: the system asks every time.
        let s = after_user_read(stuck, Default, SLOW);
        assert_eq!((s.perm, s.action()), (Perm::NeedsAllow, Some("open_settings")));
        assert_eq!(on_query(s, Default).action(), Some("open_settings"));
        assert_eq!(on_query(s, AlwaysAllow), PermState::ok());
        // alwaysAllow after the click.
        assert_eq!(after_user_read(stuck, AlwaysAllow, SLOW), PermState::ok());
        assert_eq!(after_user_read(stuck, AlwaysAllow, FAST), PermState::ok());
        // Denied in the dialog.
        let s = after_user_read(stuck, AlwaysDeny, SLOW);
        assert_eq!((s.perm, s.action()), (Perm::Denied, Some("open_settings")));
    }

    #[test]
    fn revoke_and_restore_without_restart() {
        let s = on_query(PermState::ok(), AlwaysDeny);
        assert!(!s.may_read());
        let s = on_query(s, AlwaysAllow);
        assert!(s.may_read());
        let s = on_query(s, Ask);
        assert_eq!(s.perm, Perm::NeedsAllow);
        let s = on_query(s, AlwaysAllow);
        assert_eq!(s.perm, Perm::Ok);
    }

    #[test]
    fn allow_access_flow() {
        let asked = on_query(PermState::ok(), Ask);
        assert_eq!(asked.action(), Some("allow"));
        for slow in [FAST, SLOW] {
            // Allowed in the dialog: back to normal.
            assert_eq!(after_user_read(asked, AlwaysAllow, slow), PermState::ok());
            // "Allow once" / dismissed: still ask, button becomes Settings.
            let s = after_user_read(asked, Ask, slow);
            assert_eq!((s.perm, s.action()), (Perm::NeedsAllow, Some("open_settings")));
            // Denied in the dialog.
            let s = after_user_read(asked, AlwaysDeny, slow);
            assert_eq!((s.perm, s.action()), (Perm::Denied, Some("open_settings")));
            // Later allowed in Settings: prompted is cleared.
            assert_eq!(on_query(s, AlwaysAllow), PermState::ok());
        }
    }

    /// R2: after Allow access left us at Open System Settings, "Try again"
    /// runs after_user_read once more; a fast read at default (no dialog this
    /// time) recovers without a restart.
    #[test]
    fn try_again_after_open_settings() {
        let stuck = after_read(after_read(PermState::ok(), Default, SLOW), Default, SLOW);
        assert!(!stuck.can_retry(), "no Try again before Allow access");
        let s = after_user_read(stuck, Default, SLOW);
        assert_eq!(s.action(), Some("open_settings"));
        assert!(s.can_retry());
        // Still slow: stays, Try again still offered.
        let again = after_user_read(s, Default, SLOW);
        assert_eq!((again.action(), again.can_retry()), (Some("open_settings"), true));
        // Fast this time: back to ok and background reads.
        let ok = after_user_read(again, Default, FAST);
        assert_eq!(ok, PermState::ok());
        assert!(!ok.can_retry());
        // From ask: Try again follows whatever is found.
        let s = after_user_read(on_query(PermState::ok(), Ask), Ask, FAST);
        assert!(s.can_retry());
        assert_eq!(after_user_read(s, AlwaysAllow, FAST), PermState::ok());
        // Denied shows only Open System Settings.
        assert!(!after_user_read(s, AlwaysDeny, FAST).can_retry());
        assert!(!on_query(PermState::ok(), AlwaysDeny).can_retry());
    }

    #[test]
    fn ask_and_deny_ignore_read_speed() {
        for slow in [FAST, SLOW] {
            let s = after_read(PermState::ok(), Ask, slow);
            assert_eq!((s.perm, s.may_read()), (Perm::NeedsAllow, false));
            let s = after_read(PermState::ok(), AlwaysDeny, slow);
            assert_eq!((s.perm, s.may_read()), (Perm::Denied, false));
            assert_eq!(s.slow_reads, 0);
        }
    }

    #[test]
    fn not_applicable_never_changes() {
        let s = PermState::not_applicable();
        assert_eq!(on_query(s, AlwaysDeny), s);
        assert!(s.may_read());
        assert_eq!(s.action(), None);
    }

    /// CI data probe (T13): prints `accessBehavior` and how long a text read
    /// takes on this system, nothing of the contents. Writes a short text
    /// first so there is something to read, and puts the runner's previous
    /// text back afterwards. Runs on the macOS 15 / 26 runners; never fails
    /// over the values. An unbundled test binary, so only indicative.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn access_probe_prints_behavior_and_read_time() {
        let version = objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersionString();
        println!("PROBE os={version}");
        println!("PROBE accessBehavior={:?}", query_system());
        let cb = crate::clip::open();
        let Ok(mut cb) = cb else {
            println!("PROBE read=SKIPPED (no usable clipboard: {})", cb.err().unwrap_or_default());
            return;
        };
        // Printed before anything is read, so a read the system holds (or
        // that hangs until the step timeout) still shows how far it got.
        println!("PROBE read_start");
        let start = std::time::Instant::now();
        let previous = cb.get_text().ok();
        println!("PROBE read_previous_ms={}", start.elapsed().as_millis());
        println!("PROBE accessBehavior_after_first_read={:?}", query_system());
        if let Err(e) = cb.set_text("localclip probe") {
            println!("PROBE write error={e}");
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        let start = std::time::Instant::now();
        let text = cb.get_text();
        let elapsed = start.elapsed();
        match text {
            Ok(t) => println!("PROBE read_text_ms={} bytes={}", elapsed.as_millis(), t.len()),
            Err(e) => println!("PROBE read_text_ms={} error={e}", elapsed.as_millis()),
        }
        println!("PROBE accessBehavior_after_read={:?}", query_system());
        match previous {
            Some(t) => {
                let _ = cb.set_text(t);
            }
            None => {
                let _ = cb.clear();
            }
        }
    }

    #[test]
    fn parse_names() {
        assert_eq!(Access::parse("default"), Some(Default));
        assert_eq!(Access::parse("ask"), Some(Ask));
        assert_eq!(Access::parse("alwaysAllow"), Some(AlwaysAllow));
        assert_eq!(Access::parse("alwaysDeny"), Some(AlwaysDeny));
        assert_eq!(Access::parse("nope"), None);
    }
}

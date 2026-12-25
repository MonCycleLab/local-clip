//! Tray icon and the on-demand panel window (plan §5.2, §5.3, D9, D29).
//!
//! - The panel is created when opened and hidden when it loses focus or the
//!   tray is clicked again; 60 s after hiding it is destroyed, so an idle app
//!   holds no WebView. All UI state lives in Rust, nothing is lost.
//! - No private API and no transparent window: macOS gets the system's
//!   rounded corners and shadow from a titled window whose title bar is
//!   overlaid and whose traffic lights are hidden (public AppKit API);
//!   Windows gets them from an undecorated window with `shadow(true)`.
//! - Tauri asks to exit when the last window goes away; that is refused
//!   unless Quit set [`QUITTING`].

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Theme, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_positioner::{Position, WindowExt};
use tracing::{info, warn};

pub const PANEL: &str = "panel";
const PANEL_WIDTH: f64 = 360.0;
const PANEL_HEIGHT: f64 = 664.0;
/// Hidden this long without being reopened -> destroyed (plan §5.3).
const DESTROY_AFTER_HIDDEN: Duration = Duration::from_secs(60);

/// Set by Quit before `app.exit(0)`; any other exit request is refused.
pub static QUITTING: AtomicBool = AtomicBool::new(false);
/// Bumped on every show/hide; a pending destroy only fires if unchanged.
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// Whether the panel was visible when the left button went down on the
/// tray icon. Clicking the tray while the panel is open first takes focus
/// away (Windows hides it on blur) and only then delivers the button-up, so
/// the button-up decides from what was on screen at button-down.
static VISIBLE_AT_DOWN: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayAction {
    Show,
    Hide,
    Nothing,
}

/// What a tray left-button-up does. `at_down` is the visibility recorded at
/// button-down (`None` if no down was seen: fall back to `now`).
fn tray_click(at_down: Option<bool>, now: bool) -> TrayAction {
    match (at_down.unwrap_or(now), now) {
        (true, true) => TrayAction::Hide,
        (true, false) => TrayAction::Nothing, // already hidden by the blur
        (false, false) => TrayAction::Show,
        (false, true) => TrayAction::Nothing,
    }
}

/// Opaque panel background per theme, so a new window doesn't flash white
/// before the page paints. Matches the panel surface in tokens (T8).
fn background(theme: Theme) -> tauri::window::Color {
    match theme {
        Theme::Dark => tauri::window::Color(0x1c, 0x1c, 0x1e, 0xff),
        _ => tauri::window::Color(0xff, 0xff, 0xff, 0xff),
    }
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open LocalClip", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit LocalClip", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;
    let builder = TrayIconBuilder::with_id("main")
        .tooltip("LocalClip")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "open" => show_panel(app),
            "quit" => crate::quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            tauri_plugin_positioner::on_tray_event(tray.app_handle(), &ev);
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state, .. } = ev {
                let app = tray.app_handle();
                match button_state {
                    MouseButtonState::Down => *VISIBLE_AT_DOWN.lock().unwrap() = Some(panel_visible(app)),
                    MouseButtonState::Up => {
                        let at_down = VISIBLE_AT_DOWN.lock().unwrap().take();
                        match tray_click(at_down, panel_visible(app)) {
                            TrayAction::Show => show_panel(app),
                            TrayAction::Hide => hide_panel(app),
                            TrayAction::Nothing => {}
                        }
                    }
                }
            }
        });
    // macOS: monochrome template image (adapts to light/dark menu bar).
    // The design's `Logo/Symbol Mono` export replaces the app icon in T8.
    let icon = app.default_window_icon().cloned().expect("bundle icon");
    #[cfg(target_os = "macos")]
    let builder = builder.icon_templated(icon);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.icon(icon);
    builder.build(app)?;
    Ok(())
}

fn panel_visible(app: &AppHandle) -> bool {
    app.get_webview_window(PANEL)
        .map(|w| w.is_visible().unwrap_or(false))
        .unwrap_or(false)
}

pub fn show_panel(app: &AppHandle) {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    if let Some(w) = app.get_webview_window(PANEL) {
        place_and_show(&w);
        return;
    }
    if let Err(e) = create_panel(app) {
        warn!(error = %e, "panel create failed");
    }
}

pub fn hide_panel(app: &AppHandle) {
    let Some(w) = app.get_webview_window(PANEL) else { return };
    let _ = w.hide();
    tracing::debug!("panel hidden");
    let gen = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(DESTROY_AFTER_HIDDEN);
        if GENERATION.load(Ordering::SeqCst) != gen {
            return; // reopened (or hidden again) since
        }
        let a = app.clone();
        let _ = app.run_on_main_thread(move || {
            if GENERATION.load(Ordering::SeqCst) == gen {
                if let Some(w) = a.get_webview_window(PANEL) {
                    if !w.is_visible().unwrap_or(false) {
                        let _ = w.destroy();
                        info!("panel destroyed after 60 s hidden");
                    }
                }
            }
        });
    });
}

fn create_panel(app: &AppHandle) -> tauri::Result<()> {
    let builder = WebviewWindowBuilder::new(app, PANEL, WebviewUrl::default())
        .title("LocalClip")
        .inner_size(PANEL_WIDTH, PANEL_HEIGHT)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        // Shown below, after the background color is set (no white flash).
        .visible(false);
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.decorations(false).shadow(true);

    let w = builder.build()?;
    let theme = w.theme().unwrap_or(Theme::Light);
    let _ = w.set_background_color(Some(background(theme)));
    #[cfg(target_os = "macos")]
    plain_panel_chrome(&w);
    place_and_show(&w);

    w.on_window_event({
        let app = app.clone();
        move |ev| match ev {
            WindowEvent::Focused(false) => {
                if panel_visible(&app) {
                    hide_panel(&app);
                }
            }
            WindowEvent::ThemeChanged(t) => {
                if let Some(w) = app.get_webview_window(PANEL) {
                    let _ = w.set_background_color(Some(background(*t)));
                }
            }
            _ => {}
        }
    });
    info!("panel created");
    Ok(())
}

/// The panel's height follows its content (§5.3): the frontend reports it.
/// On Windows the panel sits above the tray, so it's placed again to keep
/// its bottom edge there.
pub fn set_height(app: &AppHandle, height: f64) {
    let Some(w) = app.get_webview_window(PANEL) else { return };
    let h = height.clamp(200.0, 900.0).round();
    if let Ok(cur) = w.inner_size() {
        let scale = w.scale_factor().unwrap_or(1.0);
        if (cur.height as f64 / scale - h).abs() < 1.0 {
            return;
        }
    }
    let _ = w.set_size(tauri::LogicalSize::new(PANEL_WIDTH, h));
    #[cfg(not(target_os = "macos"))]
    if w.move_window(Position::TrayBottomRight).is_err() {
        let _ = w.move_window(Position::BottomRight);
    }
}

fn place_and_show(w: &WebviewWindow) {
    // Under the tray icon on macOS, above it at the right on Windows. Before
    // the first tray click the positioner doesn't know the tray rect yet
    // (e.g. opened at launch or by a second instance): fall back to a corner.
    #[cfg(target_os = "macos")]
    let (at_tray, fallback) = (Position::TrayCenter, Position::TopRight);
    #[cfg(not(target_os = "macos"))]
    let (at_tray, fallback) = (Position::TrayBottomRight, Position::BottomRight);
    if w.move_window(at_tray).is_err() {
        let _ = w.move_window(fallback);
    }
    let _ = w.show();
    let _ = w.set_focus();
    tracing::debug!("panel shown");
}

/// Hide the close / minimize / zoom buttons and make the window immovable,
/// so the overlaid title-bar strip (top ~28 px) can't be taken as a drag
/// region and swallow clicks on the panel's top-bar buttons. The panel is
/// placed at the tray anyway. `standardWindowButton`, `setHidden` and
/// `setMovable` are public AppKit API (D29).
#[cfg(target_os = "macos")]
fn plain_panel_chrome(w: &WebviewWindow) {
    use objc2_app_kit::{NSWindow, NSWindowButton};
    let Ok(ptr) = w.ns_window() else { return };
    let addr = ptr as usize; // raw pointers aren't Send
    let _ = w.run_on_main_thread(move || {
        // SAFETY: Tauri hands out the live NSWindow of this webview window
        // (it outlives this call); we only touch it on the main thread.
        let ns: &NSWindow = unsafe { &*(addr as *const NSWindow) };
        for b in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            if let Some(btn) = ns.standardWindowButton(b) {
                btn.setHidden(true);
            }
        }
        ns.setMovable(false);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_click_decides_from_button_down() {
        use TrayAction::*;
        // Open at button-down: close it, or leave it closed if the blur
        // already hid it (Windows) — never reopen.
        assert_eq!(tray_click(Some(true), true), Hide);
        assert_eq!(tray_click(Some(true), false), Nothing);
        // Closed at button-down: open.
        assert_eq!(tray_click(Some(false), false), Show);
        assert_eq!(tray_click(Some(false), true), Nothing);
        // No button-down seen: plain toggle.
        assert_eq!(tray_click(None, true), Hide);
        assert_eq!(tray_click(None, false), Show);
    }
}

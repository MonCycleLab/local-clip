//! Clipboard content, its normalized hash, and the host-side loopback guard
//! (plan §6.1, D27).
//!
//! The host hashes what the clipboard *means*, not how it's encoded: a
//! received PNG is decoded to RGBA, written, read back by the listener and
//! re-encoded, and none of that keeps the bytes stable. So:
//! - text: SHA-256 of the UTF-8 with `\r\n` folded to `\n`;
//! - image: SHA-256 of `width (u32 LE) + height (u32 LE) + RGBA8`, with the
//!   RGB of fully transparent pixels zeroed.
//!
//! The core's `content_hash` (PNG bytes) and LoopbackGuard are unchanged.

use std::borrow::Cow;
use std::io::Cursor;
use std::time::{Duration, Instant};

use arboard::{Clipboard, ImageData};
use sha2::{Digest, Sha256};

/// After writing an image, the next same-size image read within this window
/// is treated as our own write even if its pixels changed (premultiplied
/// alpha and similar), §6.1 fallback.
pub const IMAGE_FALLBACK: Duration = Duration::from_millis(1500);

/// What one clipboard read produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Text(String),
    Image { width: u32, height: u32, rgba: Vec<u8> },
}

impl Content {
    pub fn hash(&self) -> String {
        match self {
            Content::Text(t) => text_hash(t),
            Content::Image { width, height, rgba } => image_hash(*width, *height, rgba),
        }
    }
}

pub fn text_hash(text: &str) -> String {
    hex::encode(Sha256::digest(text.replace("\r\n", "\n").as_bytes()))
}

pub fn image_hash(width: u32, height: u32, rgba: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(width.to_le_bytes());
    h.update(height.to_le_bytes());
    // Same bytes as hashing pixel by pixel, fed in 64 KiB blocks (one
    // update per pixel made a 17 MB image take most of a second).
    let mut buf = Vec::with_capacity(64 * 1024);
    for block in rgba.chunks(64 * 1024) {
        buf.clear();
        buf.extend_from_slice(block);
        for px in buf.chunks_exact_mut(4) {
            if px[3] == 0 {
                px.copy_from_slice(&[0, 0, 0, 0]);
            }
        }
        h.update(&buf);
    }
    hex::encode(h.finalize())
}

/// Why a read was skipped (debug log only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    SameHash,
    ImageFallback,
}

/// Remembers what the host just wrote, so the listener can tell our own
/// write from the user's next copy. Replaces v0.3's "skip the next change
/// whatever it is", which ate the user's copy when a write failed or they
/// copied right after one.
#[derive(Debug, Default)]
pub struct WriteGuard {
    hash: Option<String>,
    image: Option<(u32, u32, Instant)>,
}

impl WriteGuard {
    pub fn wrote_text(&mut self, hash: String) {
        self.hash = Some(hash);
        self.image = None;
    }

    pub fn wrote_image(&mut self, hash: String, width: u32, height: u32, now: Instant) {
        self.hash = Some(hash);
        self.image = Some((width, height, now));
    }

    /// Decide on a fresh read. The written hash stays armed while reads keep
    /// matching it (one write can raise more than one change notification);
    /// the first read that differs disarms it. The image fallback is spent by
    /// the next image read, whatever its size.
    pub fn check(&mut self, read: &Content, read_hash: &str, now: Instant) -> Option<Skip> {
        let fallback = match (read, self.image) {
            (Content::Image { width, height, .. }, Some((w, h, at))) => {
                self.image = None;
                *width == w && *height == h && now.saturating_duration_since(at) <= IMAGE_FALLBACK
            }
            _ => false,
        };
        if self.hash.as_deref() == Some(read_hash) {
            return Some(Skip::SameHash);
        }
        self.hash = None;
        fallback.then_some(Skip::ImageFallback)
    }
}

// ---- Sensitive content (v0.5.0 M14) ------------------------------------

/// Pasteboard types macOS password managers set on content that clipboard
/// tools must not record (nspasteboard.org conventions).
pub const MAC_SENSITIVE_TYPES: [&str; 2] = ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType"];

/// Does the clipboard carry a "sensitive / don't record" marker? Reads only
/// the list of types (no content, no paste prompt). `Err` when the markers
/// couldn't be read; callers treat that as sensitive (plan §5.5).
#[cfg(target_os = "macos")]
pub fn sensitive_marker() -> Result<bool, String> {
    use objc2_app_kit::NSPasteboard;
    let pb = NSPasteboard::generalPasteboard();
    let Some(types) = pb.types() else { return Ok(false) };
    Ok(types.iter().any(|t| MAC_SENSITIVE_TYPES.contains(&t.to_string().as_str())))
}

/// Windows: `ExcludeClipboardContentFromMonitorProcessing` present, or
/// `CanIncludeInClipboardHistory` set to 0.
#[cfg(windows)]
pub fn sensitive_marker() -> Result<bool, String> {
    win_marker::sensitive()
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn sensitive_marker() -> Result<bool, String> {
    Ok(false)
}

#[cfg(windows)]
mod win_marker {
    use windows::core::w;
    use windows::Win32::Foundation::{HGLOBAL, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

    pub fn sensitive() -> Result<bool, String> {
        // SAFETY: plain Win32 clipboard calls; the clipboard is opened and
        // closed here, the global memory only read while locked.
        unsafe {
            let exclude = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
            if exclude != 0 && IsClipboardFormatAvailable(exclude).is_ok() {
                return Ok(true);
            }
            let history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
            if history == 0 || IsClipboardFormatAvailable(history).is_err() {
                return Ok(false);
            }
            let mut opened = false;
            for _ in 0..10 {
                if OpenClipboard(HWND::default()).is_ok() {
                    opened = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            if !opened {
                return Err("clipboard busy".into());
            }
            let value = (|| {
                let h = GetClipboardData(history).map_err(|e| e.to_string())?;
                let g = HGLOBAL(h.0);
                let p = GlobalLock(g) as *const u8;
                if p.is_null() {
                    return Err("GlobalLock failed".to_string());
                }
                let n = GlobalSize(g).min(4);
                let mut b = [0u8; 4];
                std::ptr::copy_nonoverlapping(p, b.as_mut_ptr(), n);
                let _ = GlobalUnlock(g);
                Ok(n == 4 && u32::from_le_bytes(b) == 0)
            })();
            let _ = CloseClipboard();
            value
        }
    }
}

/// What a local clipboard change amounts to (pure part of
/// [`Host::take_local`], testable without a clipboard).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Local {
    /// The user's copy: send it and make it the current clip.
    Copy(Content, String),
    /// Marked sensitive (or markers unreadable): not read, not sent.
    Sensitive,
    /// Our own write read back (D27): nothing to do, the current clip is
    /// already right.
    OwnWrite,
    /// Empty or unreadable.
    Nothing,
}

impl Local {
    #[cfg(test)]
    pub fn into_copy(self) -> Option<(Content, String)> {
        match self {
            Local::Copy(c, h) => Some((c, h)),
            _ => None,
        }
    }
}

/// Decide on a change. The content is read (`read`) only when no sensitive
/// marker is set; `own_write` is the [`WriteGuard`] check, called after the
/// read (so the guard isn't locked during a slow read).
pub fn classify_local(
    marker: Result<bool, String>,
    read: impl FnOnce() -> Option<Content>,
    own_write: impl FnOnce(&Content, &str) -> Option<Skip>,
) -> Local {
    if !matches!(marker, Ok(false)) {
        return Local::Sensitive;
    }
    let Some(content) = read() else { return Local::Nothing };
    let hash = content.hash();
    if let Some(why) = own_write(&content, &hash) {
        tracing::debug!(?why, "skipped our own clipboard write");
        return Local::OwnWrite;
    }
    Local::Copy(content, hash)
}

// ---- Platform clipboard (arboard) --------------------------------------

/// macOS: run clipboard work inside its own autorelease pool. Our clipboard
/// calls run on threads that never drain one (tokio workers, the poll
/// thread), so arboard's autoreleased NSImage / TIFF data would pile up:
/// about 70 MB per received 31 MiB image (T10, acceptance 12).
#[cfg(target_os = "macos")]
pub fn pooled<T>(f: impl FnOnce() -> T) -> T {
    objc2::rc::autoreleasepool(|_| f())
}

#[cfg(not(target_os = "macos"))]
pub fn pooled<T>(f: impl FnOnce() -> T) -> T {
    f()
}

pub fn open() -> Result<Clipboard, String> {
    Clipboard::new().map_err(|e| e.to_string())
}

/// How a [`read_timed`] went, for the `default` guard (D37).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadStat {
    /// From the first call that fetches contents to the end of the read.
    pub elapsed: Duration,
    /// Bytes read (UTF-8 text, or RGBA); 0 when nothing was read.
    pub bytes: usize,
}

impl ReadStat {
    pub fn slow(&self) -> bool {
        crate::perm::is_slow_read(self.elapsed, self.bytes)
    }
}

/// [`read`], timed. In debug builds `LOCALCLIP_FAKE_READ_DELAY_MS` sleeps
/// inside the timed part, standing in for a system dialog.
pub fn read_timed(cb: &mut Clipboard) -> (Option<Content>, ReadStat) {
    let start = Instant::now();
    #[cfg(debug_assertions)]
    {
        let ms = crate::perm::FAKE_READ_DELAY_MS.load(std::sync::atomic::Ordering::Relaxed);
        if ms > 0 {
            std::thread::sleep(Duration::from_millis(ms));
        }
    }
    let content = read(cb);
    let bytes = match &content {
        Some(Content::Text(t)) => t.len(),
        Some(Content::Image { rgba, .. }) => rgba.len(),
        None => 0,
    };
    (content, ReadStat { elapsed: start.elapsed(), bytes })
}

/// Text first, then image (v0.3 order). `None` when the clipboard holds
/// neither (or can't be read).
pub fn read(cb: &mut Clipboard) -> Option<Content> {
    if let Ok(text) = cb.get_text() {
        if !text.is_empty() {
            return Some(Content::Text(text));
        }
    }
    let img = cb.get_image().ok()?;
    let (width, height) = (img.width as u32, img.height as u32);
    let rgba = img.bytes.into_owned();
    if rgba.len() != width as usize * height as usize * 4 {
        tracing::warn!("clipboard image had unexpected buffer size");
        return None;
    }
    Some(Content::Image { width, height, rgba })
}

pub fn write_text(cb: &mut Clipboard, text: &str) -> Result<(), String> {
    cb.set_text(text).map_err(|e| e.to_string())
}

pub fn write_image(cb: &mut Clipboard, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    cb.set_image(image_data(width, height, rgba)).map_err(|e| e.to_string())
}

fn image_data(width: u32, height: u32, rgba: &[u8]) -> ImageData<'_> {
    ImageData { width: width as usize, height: height as usize, bytes: Cow::Borrowed(rgba) }
}

/// A builder that marks the write sensitive (plan §5.5): macOS
/// `org.nspasteboard.ConcealedType`, Windows
/// `ExcludeClipboardContentFromMonitorProcessing`, so clipboard history
/// tools skip it.
fn sensitive_set(cb: &mut Clipboard) -> arboard::Set<'_> {
    #[cfg(target_os = "macos")]
    {
        use arboard::SetExtApple;
        cb.set().exclude_from_history()
    }
    #[cfg(windows)]
    {
        use arboard::SetExtWindows;
        cb.set().exclude_from_monitoring()
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        cb.set()
    }
}

pub fn write_text_marked(cb: &mut Clipboard, text: &str, sensitive: bool) -> Result<(), String> {
    if !sensitive {
        return write_text(cb, text);
    }
    sensitive_set(cb).text(text).map_err(|e| e.to_string())
}

pub fn write_image_marked(cb: &mut Clipboard, width: u32, height: u32, rgba: &[u8], sensitive: bool) -> Result<(), String> {
    if !sensitive {
        return write_image(cb, width, height, rgba);
    }
    sensitive_set(cb).image(image_data(width, height, rgba)).map_err(|e| e.to_string())
}

/// The host's clipboard side: writes arm the [`WriteGuard`] first (so a
/// listener read racing the write is still recognised), and local reads go
/// through it.
#[derive(Debug, Default)]
pub struct Host {
    guard: std::sync::Mutex<WriteGuard>,
}

impl Host {
    pub fn write_text(&self, text: &str) -> Result<(), String> {
        self.write_text_marked(text, false)
    }

    /// `sensitive`: add the platform's "don't record" marker (§5.5).
    pub fn write_text_marked(&self, text: &str, sensitive: bool) -> Result<(), String> {
        self.guard.lock().unwrap().wrote_text(text_hash(text));
        pooled(|| write_text_marked(&mut open()?, text, sensitive))
    }

    /// Decode a received PNG and write it. Returns what was written and its
    /// normalized hash (for the recent list).
    pub fn write_png(&self, png: &[u8]) -> Result<(Content, String), String> {
        self.write_png_marked(png, false)
    }

    pub fn write_png_marked(&self, png: &[u8], sensitive: bool) -> Result<(Content, String), String> {
        let (width, height, rgba) = decode_png(png)?;
        let hash = image_hash(width, height, &rgba);
        pooled(|| {
            let mut cb = open()?;
            self.guard.lock().unwrap().wrote_image(hash.clone(), width, height, Instant::now());
            write_image_marked(&mut cb, width, height, &rgba, sensitive)
        })?;
        Ok((Content::Image { width, height, rgba }, hash))
    }

    /// Read the clipboard after a change ([`classify_local`]): sensitive
    /// markers first, content only without them. The [`ReadStat`] is `None`
    /// when nothing was read (sensitive, or the clipboard couldn't be opened).
    pub fn take_local(&self) -> (Local, Option<ReadStat>) {
        let mut stat = None;
        let local = pooled(|| {
            classify_local(
                sensitive_marker(),
                || match open() {
                    Ok(mut cb) => {
                        let (c, st) = read_timed(&mut cb);
                        stat = Some(st);
                        c
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "could not open clipboard");
                        None
                    }
                },
                |c, h| self.guard.lock().unwrap().check(c, h, Instant::now()),
            )
        });
        if local == Local::Sensitive {
            tracing::debug!("skipped sensitive clipboard content (not read, not sent)");
        }
        (local, stat)
    }

    /// Read the clipboard now for a large-clip fetch (plan §8): the content
    /// if it carries no sensitive marker.
    pub fn read_now(&self) -> Option<Content> {
        pooled(|| {
            if !matches!(sensitive_marker(), Ok(false)) {
                return None;
            }
            read(&mut open().ok()?)
        })
    }
}

/// Received bytes are always PNG (that's all we broadcast); force the decoder.
pub fn decode_png(png: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let img = image::ImageReader::with_format(Cursor::new(png), image::ImageFormat::Png)
        .decode()
        .map_err(|e| e.to_string())?
        .to_rgba8();
    Ok((img.width(), img.height(), img.into_raw()))
}

/// PNG with fast compression: for answering a large-clip fetch within the
/// core's 2 s host-read limit (plan §8), where speed beats size.
pub fn encode_png_fast(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let mut png = Vec::new();
    PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::NoFilter)
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|e| e.to_string())?;
    Ok(png)
}

pub fn encode_png(width: u32, height: u32, rgba: Vec<u8>) -> Result<Vec<u8>, String> {
    let buf = image::RgbaImage::from_raw(width, height, rgba).ok_or("bad image buffer size")?;
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(buf)
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Content {
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&f(x, y));
            }
        }
        Content::Image { width: w, height: h, rgba }
    }

    #[test]
    fn text_hash_folds_crlf() {
        assert_eq!(text_hash("a\r\nb\r\n"), text_hash("a\nb\n"));
        assert_ne!(text_hash("a\nb"), text_hash("a\n\nb"));
        assert_ne!(text_hash("a\rb"), text_hash("a\nb"));
    }

    #[test]
    fn image_hash_blocks_equal_pixel_by_pixel() {
        // The original per-pixel definition, over an image spanning several
        // 64 KiB blocks with transparent pixels on and across boundaries.
        let (w, h) = (300u32, 200u32);
        let c = img(w, h, |x, y| [(x * 7) as u8, (y * 3) as u8, (x ^ y) as u8, if (x + y) % 5 == 0 { 0 } else { 200 }]);
        let Content::Image { rgba, .. } = &c else { unreachable!() };
        let mut r = Sha256::new();
        r.update(w.to_le_bytes());
        r.update(h.to_le_bytes());
        for px in rgba.chunks(4) {
            r.update(if px[3] == 0 { &[0u8, 0, 0, 0][..] } else { px });
        }
        assert_eq!(image_hash(w, h, rgba), hex::encode(r.finalize()));
    }

    #[test]
    fn image_hash_ignores_rgb_of_transparent_pixels_and_png_bytes() {
        let a = img(3, 2, |x, _| if x == 0 { [9, 9, 9, 0] } else { [1, 2, 3, 255] });
        let b = img(3, 2, |x, _| if x == 0 { [0, 7, 0, 0] } else { [1, 2, 3, 255] });
        assert_eq!(a.hash(), b.hash());
        // Same pixels, different shape: different hash.
        let c = img(2, 3, |_, y| if y == 0 { [9, 9, 9, 0] } else { [1, 2, 3, 255] });
        assert_ne!(a.hash(), c.hash());
        // Changing a visible pixel changes the hash.
        let d = img(3, 2, |x, _| if x == 0 { [9, 9, 9, 0] } else { [1, 2, 4, 255] });
        assert_ne!(a.hash(), d.hash());
        // PNG encoding doesn't matter: encode, decode, same hash.
        let Content::Image { width, height, rgba } = a.clone() else { unreachable!() };
        let (w, h, back) = decode_png(&encode_png(width, height, rgba).unwrap()).unwrap();
        assert_eq!(image_hash(w, h, &back), a.hash());
    }

    #[test]
    fn guard_skips_own_write_until_something_else_is_read() {
        let t0 = Instant::now();
        let mut g = WriteGuard::default();
        let ours = Content::Text("from peer".into());
        g.wrote_text(ours.hash());
        // One write may notify twice: both skipped.
        assert_eq!(g.check(&ours, &ours.hash(), t0), Some(Skip::SameHash));
        assert_eq!(g.check(&ours, &ours.hash(), t0), Some(Skip::SameHash));
        // The user copies something else: synced, and the guard is spent.
        let user = Content::Text("mine".into());
        assert_eq!(g.check(&user, &user.hash(), t0), None);
        assert_eq!(g.check(&ours, &ours.hash(), t0), None);
    }

    #[test]
    fn failed_write_does_not_eat_the_next_copy() {
        // v0.3 bug: the flag was armed, the write failed, the user's next
        // copy was swallowed. With a hash, a different copy always goes out.
        let mut g = WriteGuard::default();
        g.wrote_text(text_hash("never landed"));
        let user = Content::Text("user copy".into());
        assert_eq!(g.check(&user, &user.hash(), Instant::now()), None);
    }

    #[test]
    fn image_fallback_same_size_within_window_only() {
        let t0 = Instant::now();
        let written = img(4, 4, |_, _| [10, 20, 30, 128]);
        // Pixels changed in the round trip (say, premultiplied).
        let changed = img(4, 4, |_, _| [5, 10, 15, 128]);

        let mut g = WriteGuard::default();
        g.wrote_image(written.hash(), 4, 4, t0);
        let at = t0 + Duration::from_millis(1400);
        assert_eq!(g.check(&changed, &changed.hash(), at), Some(Skip::ImageFallback));
        // Spent: the next same-size image is the user's.
        assert_eq!(g.check(&changed, &changed.hash(), at), None);

        // Too late.
        let mut g = WriteGuard::default();
        g.wrote_image(written.hash(), 4, 4, t0);
        let late = t0 + Duration::from_millis(1600);
        assert_eq!(g.check(&changed, &changed.hash(), late), None);

        // Different size.
        let mut g = WriteGuard::default();
        g.wrote_image(written.hash(), 4, 4, t0);
        let other = img(4, 5, |_, _| [5, 10, 15, 128]);
        assert_eq!(g.check(&other, &other.hash(), t0), None);

        // A text read in between doesn't spend it.
        let mut g = WriteGuard::default();
        g.wrote_image(written.hash(), 4, 4, t0);
        let text = Content::Text("x".into());
        assert_eq!(g.check(&text, &text.hash(), t0), None);
        assert_eq!(g.check(&changed, &changed.hash(), t0), Some(Skip::ImageFallback));
    }

    /// v0.5.0 §8 / D27: our own write read back is `OwnWrite` (so it never
    /// becomes the current clip or goes out); the user's next copy is a
    /// `Copy`. Sensitive markers (or unreadable markers) stop the read.
    #[test]
    fn local_change_classification() {
        let mut g = WriteGuard::default();
        let t0 = Instant::now();
        let received = Content::Text("from the phone".into());
        g.wrote_text(received.hash());
        let mut check = |c: &Content, h: &str| g.check(c, h, t0);
        assert_eq!(classify_local(Ok(false), || Some(received.clone()), &mut check), Local::OwnWrite);
        let copy = Content::Text("user copy".into());
        assert_eq!(classify_local(Ok(false), || Some(copy.clone()), &mut check), Local::Copy(copy.clone(), copy.hash()));
        assert_eq!(classify_local(Ok(false), || None, &mut check), Local::Nothing);
        let never = || -> Option<Content> { panic!("sensitive content must not be read") };
        assert_eq!(classify_local(Ok(true), never, &mut check), Local::Sensitive);
        assert_eq!(classify_local(Err("busy".into()), never, &mut check), Local::Sensitive);
    }

    /// The runner has no usable clipboard (CI greps this marker to report
    /// a skip instead of a pass or a failure).
    pub(crate) fn available<T>(r: Result<T, String>) -> T {
        r.unwrap_or_else(|e| panic!("CLIPBOARD_UNAVAILABLE: {e}"))
    }

    /// Real-clipboard tests share one system clipboard.
    pub(crate) static REAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Restores the user's text clipboard after a real-clipboard test.
    pub(crate) struct Saved(Option<String>);
    impl Saved {
        pub(crate) fn take(cb: &mut Clipboard) -> Self {
            Saved(cb.get_text().ok())
        }
    }
    impl Drop for Saved {
        fn drop(&mut self) {
            if let (Some(t), Ok(mut cb)) = (self.0.take(), open()) {
                let _ = cb.set_text(t);
            }
        }
    }

    /// D27 / §6.1: write through the real clipboard, read back, same hash.
    /// Opaque screenshot-like image, an image with semi-transparent and fully
    /// transparent pixels, and CRLF text. Real clipboard, so opt-in:
    /// `cargo test -- --ignored clipboard_round_trip`.
    #[test]
    #[ignore]
    fn clipboard_round_trip_keeps_normalized_hash() {
        let _serial = REAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut cb = available(open());
        let _saved = Saved::take(&mut cb);

        let opaque = img(64, 40, |x, y| [(x * 4) as u8, (y * 6) as u8, ((x + y) * 2) as u8, 255]);
        let alpha = img(33, 17, |x, y| match (x + y) % 3 {
            0 => [200, 100, 50, 0],
            1 => [200, 100, 50, 128],
            _ => [12, 34, 56, 255],
        });
        for (name, c) in [("opaque", &opaque), ("semi-transparent", &alpha)] {
            let Content::Image { width, height, rgba } = c else { unreachable!() };
            // As received: PNG on the wire, decoded, then written.
            let png = encode_png(*width, *height, rgba.clone()).unwrap();
            let (w, h, px) = decode_png(&png).unwrap();
            available(write_image(&mut cb, w, h, &px));
            std::thread::sleep(Duration::from_millis(200));
            let back = read(&mut cb).expect("image back");
            match &back {
                Content::Image { width, height, .. } => assert_eq!((*width, *height), (w, h), "{name}"),
                other => panic!("{name}: expected an image, got {other:?}"),
            }
            assert_eq!(back.hash(), c.hash(), "{name}: normalized hash changed in the round trip");
        }

        write_text(&mut cb, "line 1\r\nline 2\n").unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let back = read(&mut cb).expect("text back");
        assert_eq!(back.hash(), text_hash("line 1\nline 2\n"));
    }

    /// §6.1: two hosts on one clipboard. A's user copies an image, A reads it
    /// and sends the PNG; B writes it, then B's listener reads it back and
    /// must not send it again. Also: B's next real copy still goes out.
    /// `cargo test -- --ignored clipboard_`.
    #[test]
    #[ignore]
    fn clipboard_received_image_is_not_rebroadcast() {
        let _serial = REAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut cb = available(open());
        let _saved = Saved::take(&mut cb);
        let (a, b) = (Host::default(), Host::default());

        for (name, user) in [
            ("opaque", img(80, 50, |x, y| [(x * 3) as u8, (y * 5) as u8, 90, 255])),
            ("semi-transparent", img(31, 19, |x, y| [(x * 8) as u8, (y * 13) as u8, 7, ((x + y) * 11 % 256) as u8])),
        ] {
            let Content::Image { width, height, rgba } = &user else { unreachable!() };
            available(write_image(&mut cb, *width, *height, rgba));
            std::thread::sleep(Duration::from_millis(200));
            let (sent, _) = a.take_local().0.into_copy().unwrap_or_else(|| panic!("{name}: A sees the user's copy"));
            let Content::Image { width, height, rgba } = sent else { panic!("{name}: A read an image") };
            let png = encode_png(width, height, rgba).unwrap();

            b.write_png(&png).unwrap();
            std::thread::sleep(Duration::from_millis(200));
            assert!(b.take_local().0.into_copy().is_none(), "{name}: B would send the received image back");
        }

        // B's own copy afterwards is synced.
        write_text(&mut cb, "typed on B").unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(b.take_local().0.into_copy().map(|c| c.0), Some(Content::Text("typed on B".into())));
    }

    /// v0.5.0 M14 / §5.5 on the real clipboard: a write marked sensitive is
    /// detected as sensitive and never read as a local copy; a plain write
    /// is not. `cargo test -- --ignored clipboard_`.
    #[test]
    #[ignore]
    fn clipboard_sensitive_marker_round_trip() {
        let _serial = REAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut cb = available(open());
        let _saved = Saved::take(&mut cb);
        let host = Host::default();

        available(write_text_marked(&mut cb, "marked secret", true));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(sensitive_marker(), Ok(true), "marker written but not detected");
        assert_eq!(host.take_local().0, Local::Sensitive);
        assert_eq!(host.read_now(), None, "sensitive content read for a fetch");

        write_text(&mut cb, "plain copy").unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(sensitive_marker(), Ok(false), "plain write detected as sensitive");
        assert_eq!(host.take_local().0.into_copy().map(|c| c.0), Some(Content::Text("plain copy".into())));
    }

    /// D37 / T13 simulation on a real clipboard (CI runners only; the
    /// `clipboard_` step runs it): the watcher's read → after_read loop with
    /// a simulated `default` and `LOCALCLIP_FAKE_READ_DELAY_MS`'s delay.
    /// ① no delay: 20 copies, all read, never needs_allow; ② 1500 ms: the
    /// second copy stops background reads; ③ delay back to 0 and the "Allow
    /// access" read: ok again and later copies are read.
    #[test]
    #[ignore]
    fn clipboard_default_guard_simulation() {
        use crate::perm::{self, Access, Perm, PermState, FAKE_READ_DELAY_MS};
        use std::sync::atomic::Ordering;
        let _serial = REAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut cb = available(open());
        let _saved = Saved::take(&mut cb);
        let host = Host::default();
        struct ResetDelay;
        impl Drop for ResetDelay {
            fn drop(&mut self) {
                FAKE_READ_DELAY_MS.store(0, Ordering::Relaxed);
            }
        }
        let _reset = ResetDelay;

        // One copy as the watcher sees it; `true` when it was read and sent.
        let copy = |s: &mut PermState, n: usize| -> bool {
            write_text(&mut open().unwrap(), &format!("simulated copy {n}")).unwrap();
            std::thread::sleep(Duration::from_millis(50));
            *s = perm::on_query(*s, Access::Default);
            if !s.may_read() {
                return false;
            }
            let (taken, stat) = host.take_local();
            let slow = stat.expect("clipboard opened").slow();
            *s = perm::after_read(*s, Access::Default, slow);
            taken.into_copy().is_some()
        };

        let mut s = PermState::ok();
        FAKE_READ_DELAY_MS.store(0, Ordering::Relaxed);
        for n in 0..20 {
            assert!(copy(&mut s, n), "copy {n} at default without delay was not read");
            assert_eq!(s.perm, Perm::Ok);
        }

        FAKE_READ_DELAY_MS.store(1500, Ordering::Relaxed);
        let sent: Vec<bool> = (20..24).map(|n| copy(&mut s, n)).collect();
        assert_eq!(sent, [true, true, false, false], "background reads must stop after the second slow read");
        assert_eq!((s.perm, s.action()), (Perm::NeedsAllow, Some("allow")));

        FAKE_READ_DELAY_MS.store(0, Ordering::Relaxed);
        let (_, stat) = read_timed(&mut cb);
        s = perm::after_user_read(s, Access::Default, stat.slow());
        assert_eq!(s, PermState::ok(), "a fast read after Allow access restores ok");
        for n in 24..27 {
            assert!(copy(&mut s, n), "copy {n} after Allow access was not read");
        }
    }
}

//! The last 3 clips (plan §7.1, D10, D19). Memory only, never on disk.
//!
//! - Deduplicated by the normalized content hash (D27): a clip already in the
//!   list moves to the front with the new time and source.
//! - The originals kept for "copy again" (full text, image PNG) share one
//!   16 MiB budget. An item over the budget on its own keeps no original;
//!   when the total is over, originals go oldest first. The entry itself
//!   stays, with its preview or thumbnail, and `recopy_available = false`.

use std::collections::VecDeque;
use std::io::Cursor;

use base64::Engine;
use serde::Serialize;

pub const MAX_ITEMS: usize = 3;
/// Shared by text and images (D19).
pub const RECOPY_BUDGET: usize = 16 * 1024 * 1024;
pub const PREVIEW_CHARS: usize = 200;
/// Thumbnails: longest side, in pixels (§5.6).
pub const THUMB_SIDE: u32 = 96;

/// What "copy again" writes back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Original {
    Text(String),
    Png(Vec<u8>),
}

impl Original {
    fn len(&self) -> usize {
        match self {
            Original::Text(t) => t.len(),
            Original::Png(p) => p.len(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Source {
    pub name: String,
    pub platform: String,
    pub is_self: bool,
}

/// One entry as the panel gets it (`RecentItem`, §5.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecentItem {
    pub id: String,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_preview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumb_data_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<usize>,
    pub source: Source,
    /// Local time of the copy or of the received write (D25).
    pub at_ms: u64,
    pub recopy_available: bool,
}

#[derive(Debug, Clone)]
struct Entry {
    item: RecentItem,
    original: Option<Original>,
}

#[derive(Debug, Default)]
pub struct Recent {
    entries: VecDeque<Entry>,
}

/// Text entry: the preview is the first 200 characters.
pub fn text_item(hash: String, text: &str, source: Source, at_ms: u64) -> (RecentItem, Original) {
    let item = RecentItem {
        id: hash,
        kind: "text",
        text_preview: Some(text.chars().take(PREVIEW_CHARS).collect()),
        thumb_data_url: None,
        width: None,
        height: None,
        bytes: Some(text.len()),
        source,
        at_ms,
        recopy_available: false,
    };
    (item, Original::Text(text.to_string()))
}

/// Image entry: `rgba` makes the thumbnail, `png` is what "copy again" uses.
pub fn image_item(
    hash: String,
    width: u32,
    height: u32,
    rgba: &[u8],
    png: Vec<u8>,
    source: Source,
    at_ms: u64,
) -> (RecentItem, Original) {
    let item = RecentItem {
        id: hash,
        kind: "image",
        text_preview: None,
        thumb_data_url: thumbnail(width, height, rgba),
        width: Some(width),
        height: Some(height),
        bytes: Some(png.len()),
        source,
        at_ms,
        recopy_available: false,
    };
    (item, Original::Png(png))
}

/// PNG data URL, longest side [`THUMB_SIDE`] (smaller images as they are).
pub fn thumbnail(width: u32, height: u32, rgba: &[u8]) -> Option<String> {
    let img = image::RgbaImage::from_raw(width, height, rgba.to_vec())?;
    let img = image::DynamicImage::ImageRgba8(img);
    let img = if width.max(height) > THUMB_SIDE {
        img.thumbnail(THUMB_SIDE, THUMB_SIDE)
    } else {
        img
    };
    let mut png = Vec::new();
    img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png)))
}

impl Recent {
    /// Add (or move to the front) a clip. Keeps at most [`MAX_ITEMS`].
    pub fn add(&mut self, item: RecentItem, original: Original) {
        self.entries.retain(|e| e.item.id != item.id);
        let original = (original.len() <= RECOPY_BUDGET).then_some(original);
        self.entries.push_front(Entry { item, original });
        self.entries.truncate(MAX_ITEMS);
        // Over budget: drop originals, oldest first (never the newest one,
        // which already fits on its own).
        let mut total: usize = self.entries.iter().filter_map(|e| e.original.as_ref()).map(Original::len).sum();
        for e in self.entries.iter_mut().rev() {
            if total <= RECOPY_BUDGET {
                break;
            }
            if let Some(o) = e.original.take() {
                total -= o.len();
            }
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn original(&self, id: &str) -> Option<&Original> {
        self.entries.iter().find(|e| e.item.id == id)?.original.as_ref()
    }

    /// Newest first.
    pub fn items(&self) -> Vec<RecentItem> {
        self.entries
            .iter()
            .map(|e| RecentItem { recopy_available: e.original.is_some(), ..e.item.clone() })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me() -> Source {
        Source { name: "Mac".into(), platform: "macos".into(), is_self: true }
    }
    fn peer() -> Source {
        Source { name: "PC".into(), platform: "windows".into(), is_self: false }
    }
    fn text(r: &mut Recent, id: &str, t: &str, src: Source, at: u64) {
        let (item, o) = text_item(id.into(), t, src, at);
        r.add(item, o);
    }
    fn ids(r: &Recent) -> Vec<String> {
        r.items().into_iter().map(|i| i.id).collect()
    }

    #[test]
    fn newest_first_and_at_most_three() {
        let mut r = Recent::default();
        for (i, id) in ["a", "b", "c", "d"].iter().enumerate() {
            text(&mut r, id, id, me(), i as u64);
        }
        assert_eq!(ids(&r), ["d", "c", "b"]);
        assert!(r.original("a").is_none());
    }

    #[test]
    fn same_hash_moves_to_front_with_new_time_and_source() {
        let mut r = Recent::default();
        text(&mut r, "a", "x", me(), 1);
        text(&mut r, "b", "y", me(), 2);
        text(&mut r, "a", "x", peer(), 3);
        let items = r.items();
        assert_eq!(ids(&r), ["a", "b"]);
        assert_eq!((items[0].at_ms, items[0].source.is_self), (3, false));
    }

    #[test]
    fn preview_is_200_chars_and_original_is_full() {
        let mut r = Recent::default();
        let long: String = "é".repeat(500);
        text(&mut r, "t", &long, me(), 1);
        let item = &r.items()[0];
        assert_eq!(item.text_preview.as_ref().unwrap().chars().count(), 200);
        assert_eq!(item.bytes, Some(1000));
        assert!(item.recopy_available);
        assert_eq!(r.original("t"), Some(&Original::Text(long)));
    }

    #[test]
    fn item_over_budget_keeps_entry_without_original() {
        let mut r = Recent::default();
        let big = "x".repeat(RECOPY_BUDGET + 1);
        text(&mut r, "big", &big, me(), 1);
        let item = &r.items()[0];
        assert!(!item.recopy_available);
        assert_eq!(item.text_preview.as_ref().unwrap().len(), 200);
        assert!(r.original("big").is_none());
        // Exactly the budget still fits.
        text(&mut r, "fit", &"y".repeat(RECOPY_BUDGET), me(), 2);
        assert!(r.items()[0].recopy_available);
    }

    #[test]
    fn total_over_budget_drops_oldest_originals_first() {
        let mut r = Recent::default();
        let six = 6 * 1024 * 1024;
        let png = |n| Original::Png(vec![0; n]);
        for (i, id) in ["a", "b", "c"].iter().enumerate() {
            let (item, _) = image_item(id.to_string(), 1, 1, &[0, 0, 0, 255], vec![], me(), i as u64);
            r.add(item, png(six));
        }
        // 18 MiB > 16: the oldest ("a") loses its original.
        let flags: Vec<_> = r.items().iter().map(|i| (i.id.clone(), i.recopy_available)).collect();
        assert_eq!(flags, [("c".into(), true), ("b".into(), true), ("a".into(), false)]);
        // A 10 MiB one: c (6) + new (10) = 16 fits, b goes.
        let (item, _) = text_item("d".into(), "z", me(), 9);
        r.add(item, png(10 * 1024 * 1024));
        let flags: Vec<_> = r.items().iter().map(|i| (i.id.clone(), i.recopy_available)).collect();
        assert_eq!(flags, [("d".into(), true), ("c".into(), true), ("b".into(), false)]);
    }

    #[test]
    fn thumbnail_longest_side_96() {
        let (w, h) = (300u32, 150u32);
        let rgba = vec![200u8; (w * h * 4) as usize];
        let url = thumbnail(w, h, &rgba).unwrap();
        let b64 = url.strip_prefix("data:image/png;base64,").unwrap();
        let png = base64::engine::general_purpose::STANDARD.decode(b64).unwrap();
        let img = image::load_from_memory(&png).unwrap();
        assert_eq!((img.width(), img.height()), (96, 48));
        // Small images are not upscaled.
        let url = thumbnail(10, 5, &vec![1u8; 200]).unwrap();
        let png = base64::engine::general_purpose::STANDARD
            .decode(url.strip_prefix("data:image/png;base64,").unwrap())
            .unwrap();
        assert_eq!(image::load_from_memory(&png).unwrap().width(), 10);
    }

    #[test]
    fn clear_empties() {
        let mut r = Recent::default();
        text(&mut r, "a", "x", me(), 1);
        r.clear();
        assert!(r.items().is_empty());
    }
}

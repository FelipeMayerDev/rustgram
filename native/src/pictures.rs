//! Pictures inside messages: photo thumbnails, video and GIF preview frames,
//! static stickers and round videos, laid out like the WebView build (single
//! pictures keep their shape, albums form a grid), plus the full-window viewer.
//!
//! Memory: a thumbnail is fetched only when its row is created on screen,
//! decoded straight to the size it is drawn at, and kept in a small cache
//! with a byte budget. Leaving the chat drops them all.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rustgram_core::chats;
use rustgram_core::store::chats::MessageRow;
use rustgram_core::tr;
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};

use crate::{App, AppWindow, MediaCell, format, run, tg, ui, with_app};

/// Decoded thumbnails kept at once. A screen shows a dozen at most; the rest
/// is the margin the list creates above and below.
const THUMB_BUDGET: usize = 24 * 1024 * 1024;
/// Tallest a single picture is drawn, in logical pixels.
const MAX_HEIGHT: f32 = 420.0;
/// Widest a single picture is drawn (the bubble may shrink it further).
const MAX_WIDTH: f32 = 420.0;
/// Narrow pictures are not drawn thinner than this (unless smaller already).
const MIN_WIDTH: f32 = 160.0;
const STICKER_SIDE: f32 = 168.0;
const ROUND_SIDE: f32 = 240.0;
/// How much wider than the natural layout a channel post can be drawn
/// (the widest bubble is 520 px): thumbnails are decoded for that size.
const WIDE_SCALE: f32 = 520.0 / 420.0;
/// Gap between album cells (historyGroupSkip).
const GAP: f32 = 4.0;
/// Album width (historyGroupWidthMax = maxMediaSize) and the narrowest
/// cell (historyGroupWidthMin = minPhotoSize).
const ALBUM_MAX: f64 = 430.0;
const ALBUM_MIN: f64 = 100.0;
/// A channel post's album, drawn at the full column width.
const WIDE_ALBUM: f64 = 520.0;
/// Corner radius of pictures, as in the WebView build.
pub const RADIUS: f32 = 12.0;

// Cell states, mirrored in app.slint.
const WAITING: i32 = 0;
const LOADING: i32 = 1;
pub(crate) const READY: i32 = 2;
const FAILED: i32 = 3;
const ASK: i32 = 4;

/// Decoded thumbnails of the open chat and what is being fetched.
#[derive(Default)]
pub struct Thumbs {
    images: HashMap<i32, (Image, usize)>,
    /// Least recently used first.
    order: VecDeque<i32>,
    bytes: usize,
    loading: HashSet<i32>,
    failed: HashSet<i32>,
    /// Clicked "Показать" while automatic loading is off.
    asked: HashSet<i32>,
}

impl Thumbs {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Stores a picture and returns the IDs pushed out of the budget.
    fn insert(&mut self, id: i32, image: Image, bytes: usize) -> Vec<i32> {
        self.images.insert(id, (image, bytes));
        self.order.retain(|&known| known != id);
        self.order.push_back(id);
        self.bytes += bytes;
        let mut evicted = Vec::new();
        while self.bytes > THUMB_BUDGET && self.order.len() > 1 {
            let Some(old) = self.order.pop_front() else { break };
            if let Some((_, size)) = self.images.remove(&old) {
                self.bytes -= size;
            }
            evicted.push(old);
        }
        evicted
    }
}

/// Small decoded dialog previews, keyed by chat and its latest message.
#[derive(Default)]
pub struct DialogThumbs {
    images: HashMap<(i64, i32), Image>,
    order: VecDeque<(i64, i32)>,
    waiting: HashSet<(i64, i32)>,
}

impl DialogThumbs {
    pub fn image(&self, peer: i64, id: i32) -> (Image, bool) {
        self.images.get(&(peer, id)).map(|image| (image.clone(), true)).unwrap_or_default()
    }

    fn insert(&mut self, key: (i64, i32), image: Image) {
        self.images.insert(key, image);
        self.order.push_back(key);
        if self.order.len() > 120 && let Some(old) = self.order.pop_front() {
            self.images.remove(&old);
        }
    }
}

fn dialog_thumbnail(index: i32, message_id: i32) {
    let Some(Some((peer, epoch))) = with_app(|app| {
        let peer = *app.shown.get(usize::try_from(index).ok()?)?;
        let row = app.dialog(peer)?;
        if !app.settings.autoload_images || row.last_id != message_id || !row.details.last_has_image {
            return None;
        }
        let key = (peer, message_id);
        if app.dialog_thumbs.images.contains_key(&key) || !app.dialog_thumbs.waiting.insert(key) {
            return None;
        }
        Some((peer, app.dialogs_epoch))
    }) else { return };
    run(async move {
        let path = chats::message_image(tg(), peer, message_id).await.ok()?;
        tokio::task::spawn_blocking(move || {
            let image = open_image(path).ok()?;
            Some(image.resize_to_fill(48, 48, image::imageops::FilterType::Triangle).to_rgba8())
        }).await.ok().flatten()
    }, move |result| {
        with_app(|app| {
            if app.dialogs_epoch != epoch { return; }
            let key = (peer, message_id);
            let Some(pixels) = result else {
                // Suppress retries for this current last message.
                app.dialog_thumbs.waiting.retain(|&(id, msg)| id != peer || msg == message_id);
                return;
            };
            app.dialog_thumbs.waiting.remove(&key);
            let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(pixels.as_raw(), 48, 48);
            let image = Image::from_rgba8(buffer);
            app.dialog_thumbs.insert(key, image.clone());
            if app.settings.autoload_images
                && let Some(index) = app.shown.iter().position(|id| *id == peer)
                && let Some(mut row) = app.dialog_model.row_data(index)
                && row.last_id == message_id && row.wants_thumbnail
            {
                row.thumbnail = image;
                row.has_thumbnail = true;
                row.wants_thumbnail = false;
                app.dialog_model.set_row_data(index, row);
            }
        });
    });
}

/// The full-window viewer's state.
pub struct Viewer {
    /// A video playing in the viewer, and the timer that pulls its frames.
    player: Option<(Box<dyn crate::video::Player>, slint::Timer)>,
    pub id: i32,
    /// Bumped on every open and close, so late downloads are dropped.
    token: u64,
    restore_windowed: bool,
    /// The downloaded original, once there.
    file: Option<PathBuf>,
    /// Where tr!("Save") put it.
    saved: Option<PathBuf>,
}

static VIEWER_TOKEN: AtomicU64 = AtomicU64::new(0);

/// A message with a picture to draw.
pub fn has_picture(m: &MessageRow) -> bool {
    m.web.is_none() && (m.image_w > 0 && m.image_h > 0
        || m.playable && matches!(m.kind.as_str(), "gif" | "video" | "round"))
}

pub fn has_web_picture(m: &MessageRow) -> bool {
    m.image_w > 0 && m.image_h > 0 && m.web.is_some()
}

pub fn is_video_preview(m: &MessageRow) -> bool {
    m.web.as_ref().is_some_and(|web| {
        let host = web.url.split_once("://").map_or("", |(_, rest)| {
            rest.split('/').next().unwrap_or_default()
        });
        web.video || matches!(host, "youtube.com" | "www.youtube.com" | "m.youtube.com" | "youtu.be")
    })
}

fn picture_size(m: &MessageRow) -> (i32, i32) {
    if m.image_w > 0 && m.image_h > 0 {
        (m.image_w, m.image_h)
    } else if m.kind == "gif" {
        (240, 180)
    } else {
        (320, 180)
    }
}

/// Where a picture goes inside the media box, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellBox {
    pub id: i32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Rounded corners: top-left, top-right, bottom-left, bottom-right.
    pub corners: [bool; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub w: f32,
    pub h: f32,
    pub cells: Vec<CellBox>,
    pub sticker: bool,
    pub round: bool,
}

/// Lays out the pictures of one bubble: a single picture at its own shape
/// (capped), several as an album grid.
/// `wide`: a channel post, drawn at the full width of the column.
pub fn layout(parts: &[&MessageRow], wide: bool) -> Option<Layout> {
    let pictures: Vec<&MessageRow> = parts.iter().copied().filter(|m| has_picture(m)).collect();
    let first = *pictures.first()?;
    if pictures.len() == 1 {
        let (w, h) = picture_size(first);
        let (w0, h0) = (w as f32, h as f32);
        let (w, h, sticker, round) = match first.kind.as_str() {
            "sticker" => {
                let k = (STICKER_SIDE / w0).min(STICKER_SIDE / h0);
                (w0 * k, h0 * k, true, false)
            }
            "round" => (ROUND_SIDE, ROUND_SIDE, false, true),
            // Full width, at most square: a tall picture is cropped.
            _ if wide => (MAX_WIDTH, (MAX_WIDTH * h0 / w0).min(MAX_WIDTH).round(), false, false),
            _ => {
                let fitted = w0.min(MAX_HEIGHT * w0 / h0).min(MAX_WIDTH);
                let w = fitted.max(MIN_WIDTH.min(w0)).round();
                // A very tall picture is cropped rather than drawn as a sliver.
                let h = (w * h0 / w0).min(MAX_HEIGHT * 1.3).round();
                (w, h, false, false)
            }
        };
        let rounded = !sticker;
        return Some(Layout {
            w,
            h,
            cells: vec![CellBox { id: first.id, x: 0.0, y: 0.0, w, h, corners: [rounded; 4] }],
            sticker,
            round,
        });
    }

    let sizes: Vec<(f64, f64)> = pictures.iter().map(|m| {
        let (w, h) = picture_size(m);
        (f64::from(w), f64::from(h))
    }).collect();
    let max_width = if wide { WIDE_ALBUM } else { ALBUM_MAX };
    let rects = group_layout(&sizes, max_width, ALBUM_MIN, f64::from(GAP));
    let cells: Vec<CellBox> = pictures
        .iter()
        .zip(&rects)
        .map(|(picture, r)| CellBox { id: picture.id, x: r.x as f32, y: r.y as f32, w: r.w as f32, h: r.h as f32, corners: r.corners })
        .collect();
    let w = rects.iter().map(|r| r.x + r.w).fold(0.0, f64::max) as f32;
    let h = rects.iter().map(|r| r.y + r.h).fold(0.0, f64::max) as f32;
    Some(Layout { w, h, cells, sticker: false, round: false })
}

/// One cell of an album: its box and which of its corners are the album's.
#[derive(Clone, Copy, Debug, PartialEq)]
struct GroupRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    corners: [bool; 4],
}

/// Telegram Desktop's album layout (Ui::LayoutMediaGroup in
/// ui/grouped_layout.cpp), ported as is: hand-made layouts for 2-4 pictures
/// by their proportions, an optimiser over row splits for more.
fn group_layout(sizes: &[(f64, f64)], max_w: f64, min_w: f64, sp: f64) -> Vec<GroupRect> {
    let n = sizes.len();
    if n == 0 {
        return Vec::new();
    }
    let r: Vec<f64> = sizes.iter().map(|&(w, h)| (w / h).clamp(0.25, 4.0)).collect();
    let prop: Vec<char> = r.iter().map(|&q| if q > 1.2 { 'w' } else if q < 0.8 { 'n' } else { 'q' }).collect();
    let avg = r.iter().sum::<f64>() / n as f64 + 1.0 / n as f64;
    let max_h = max_w;
    let rect = |x: f64, y: f64, w: f64, h: f64, t: bool, l: bool, b: bool, rt: bool| GroupRect {
        x,
        y,
        w,
        h,
        corners: [t && l, t && rt, b && l, b && rt],
    };
    let round = |v: f64| v.round();
    if n == 1 {
        return vec![rect(0.0, 0.0, max_w, (sizes[0].1 * max_w / sizes[0].0).floor(), true, true, true, true)];
    }
    if n >= 5 || r.iter().any(|&q| q > 2.0) {
        return complex_layout(&r, avg, max_w, min_w, sp);
    }
    let pr: String = prop.iter().collect();
    match n {
        2 if pr == "ww" && avg > 1.4 && r[1] - r[0] < 0.2 => {
            let h = round((max_w / r[0]).min((max_w / r[1]).min((max_h - sp) / 2.0)));
            vec![rect(0.0, 0.0, max_w, h, true, true, false, true), rect(0.0, h + sp, max_w, h, false, true, true, true)]
        }
        2 if pr == "ww" || pr == "qq" => {
            let w = ((max_w - sp) / 2.0).floor();
            let h = round((w / r[0]).min((w / r[1]).min(max_h)));
            vec![rect(0.0, 0.0, w, h, true, true, true, false), rect(w + sp, 0.0, w, h, true, false, true, true)]
        }
        2 => {
            let minimal = round(min_w * 1.5);
            let second = round((0.4 * (max_w - sp)).max((max_w - sp) / r[0] / (1.0 / r[0] + 1.0 / r[1]))).min(max_w - sp - minimal);
            let first = max_w - second - sp;
            let h = max_h.min(round((first / r[0]).min(second / r[1])));
            vec![rect(0.0, 0.0, first, h, true, true, true, false), rect(first + sp, 0.0, second, h, true, false, true, true)]
        }
        3 if prop[0] == 'n' => {
            let first_h = max_h;
            let third_h = round(((max_h - sp) / 2.0).min(r[1] * (max_w - sp) / (r[2] + r[1])));
            let second_h = first_h - third_h - sp;
            let right_w = min_w.max(round(((max_w - sp) / 2.0).min((third_h * r[2]).min(second_h * r[1]))));
            let left_w = round(first_h * r[0]).min(max_w - sp - right_w);
            vec![
                rect(0.0, 0.0, left_w, first_h, true, true, true, false),
                rect(left_w + sp, 0.0, right_w, second_h, true, false, false, true),
                rect(left_w + sp, second_h + sp, right_w, third_h, false, false, true, true),
            ]
        }
        3 => {
            let first_h = round((max_w / r[0]).min((max_h - sp) * 0.66));
            let second_w = ((max_w - sp) / 2.0).floor();
            let second_h = (max_h - first_h - sp).min(round((second_w / r[1]).min(second_w / r[2])));
            let third_w = max_w - second_w - sp;
            vec![
                rect(0.0, 0.0, max_w, first_h, true, true, false, true),
                rect(0.0, first_h + sp, second_w, second_h, false, true, true, false),
                rect(second_w + sp, first_h + sp, third_w, second_h, false, false, true, true),
            ]
        }
        _ if prop[0] == 'w' => {
            let h0 = round((max_w / r[0]).min((max_h - sp) * 0.66));
            let h = round((max_w - 2.0 * sp) / (r[1] + r[2] + r[3]));
            let w0 = min_w.max(round(((max_w - 2.0 * sp) * 0.4).min(h * r[1])));
            let w2 = round(min_w.max((max_w - 2.0 * sp) * 0.33).max(h * r[3]))
                .min(max_w - w0 - 2.0 * sp - min_w);
            let w1 = max_w - w0 - w2 - 2.0 * sp;
            let h1 = (max_h - h0 - sp).min(h);
            vec![
                rect(0.0, 0.0, max_w, h0, true, true, false, true),
                rect(0.0, h0 + sp, w0, h1, false, true, true, false),
                rect(w0 + sp, h0 + sp, w1, h1, false, false, true, false),
                rect(w0 + sp + w1 + sp, h0 + sp, w2, h1, false, false, true, true),
            ]
        }
        _ => {
            let h = max_h;
            let w0 = round((h * r[0]).min((max_w - sp) * 0.6));
            let w = round((max_h - 2.0 * sp) / (1.0 / r[1] + 1.0 / r[2] + 1.0 / r[3]));
            let h0 = round(w / r[1]);
            let h1 = round(w / r[2]);
            let h2 = h - h0 - h1 - 2.0 * sp;
            let w1 = min_w.max((max_w - w0 - sp).min(w));
            vec![
                rect(0.0, 0.0, w0, h, true, true, true, false),
                rect(w0 + sp, 0.0, w1, h0, true, false, false, true),
                rect(w0 + sp, h0 + sp, w1, h1, false, false, false, true),
                rect(w0 + sp, h0 + h1 + 2.0 * sp, w1, h2, false, false, true, true),
            ]
        }
    }
}

/// ComplexLayouter: tries every split into 2-4 rows of at most 3 (or 4)
/// pictures and keeps the one whose height is closest to 4/3 of the width.
fn complex_layout(ratios: &[f64], avg: f64, max_w: f64, min_w: f64, sp: f64) -> Vec<GroupRect> {
    let r: Vec<f64> = ratios.iter().map(|&q| if avg > 1.1 { q.clamp(1.0, 2.75) } else { q.clamp(0.6667, 1.0) }).collect();
    let n = r.len();
    let max_h = (max_w * 4.0 / 3.0).floor();
    let line_h = |offset: usize, count: usize| (max_w - (count - 1) as f64 * sp) / r[offset..offset + count].iter().sum::<f64>();
    let mut attempts: Vec<Vec<usize>> = Vec::new();
    for a in 1..n {
        if a <= 3 && n - a <= 3 {
            attempts.push(vec![a, n - a]);
        }
    }
    for a in 1..n.saturating_sub(1) {
        for b in 1..n - a {
            let c = n - a - b;
            if a <= 3 && b <= if avg < 0.85 { 4 } else { 3 } && c <= 3 {
                attempts.push(vec![a, b, c]);
            }
        }
    }
    for a in 1..n.saturating_sub(1) {
        for b in 1..n - a {
            for c in 1..n - a - b {
                let d = n - a - b - c;
                if a <= 3 && b <= 3 && c <= 3 && d <= 3 {
                    attempts.push(vec![a, b, c, d]);
                }
            }
        }
    }
    let heights = |counts: &[usize]| -> Vec<f64> {
        let mut offset = 0;
        counts
            .iter()
            .map(|&c| {
                let h = line_h(offset, c);
                offset += c;
                h
            })
            .collect()
    };
    let score = |counts: &Vec<usize>| {
        let hs = heights(counts);
        let total = hs.iter().sum::<f64>() + sp * (counts.len() - 1) as f64;
        let bad1 = if hs.iter().cloned().fold(f64::MAX, f64::min) < min_w { 1.5 } else { 1.0 };
        let bad2 = if counts.windows(2).any(|w| w[0] > w[1]) { 1.5 } else { 1.0 };
        (total - max_h).abs() * bad1 * bad2
    };
    let best = attempts.iter().min_by(|a, b| score(a).total_cmp(&score(b))).cloned().unwrap_or_else(|| vec![n]);
    let hs = heights(&best);
    let rows = best.len();
    let mut out = Vec::with_capacity(n);
    let (mut index, mut y) = (0, 0.0);
    for (row, (&cols, &lh)) in best.iter().zip(&hs).enumerate() {
        let h = lh.round();
        let mut x = 0.0;
        for col in 0..cols {
            let w = if col == cols - 1 { max_w - x } else { (r[index] * lh).round() };
            let (t, b, l, rt) = (row == 0, row == rows - 1, col == 0, col == cols - 1);
            out.push(GroupRect { x, y, w, h, corners: [t && l, t && rt, b && l, b && rt] });
            x += w + sp;
            index += 1;
        }
        y += h + sp;
    }
    out
}

/// "1:05", "12:00:31".
pub fn duration(seconds: i32) -> String {
    let s = seconds.max(0);
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

impl App {
    /// Rows of `messages[index]`'s album (just `index` for a lone message).
    pub fn album(&self, index: usize) -> Range<usize> {
        let Some(group) = self.messages.get(index).and_then(|m| m.grouped_id.as_ref()) else {
            return index..index + 1;
        };
        let same = |i: usize| self.messages[i].grouped_id.as_ref() == Some(group);
        let mut start = index;
        while start > 0 && same(start - 1) {
            start -= 1;
        }
        let mut end = index + 1;
        while end < self.messages.len() && same(end) {
            end += 1;
        }
        start..end
    }

    /// The cells of a bubble, with whatever of their pictures is ready.
    pub fn media_cells(&self, layout: &Layout) -> ModelRc<MediaCell> {
        let cells: Vec<MediaCell> = layout
            .cells
            .iter()
            .map(|cell| {
                let m = self.messages.iter().find(|m| m.id == cell.id);
                let kind = m.map_or("", |m| m.kind.as_str());
                let (image, state) = self.picture_state(cell.id);
                let badge = match (kind, m.map_or(0, |m| m.duration)) {
                    ("gif", _) => "GIF".to_owned(),
                    ("video" | "round", d) if d > 0 => duration(d),
                    _ => String::new(),
                };
                MediaCell {
                    id: cell.id,
                    x: cell.x,
                    y: cell.y,
                    w: cell.w,
                    h: cell.h,
                    image,
                    state,
                    badge: badge.into(),
                    autoplay: m.is_some_and(|m| self.settings.autoload_images
                        && (m.kind != "gif" || self.settings.autoplay_gifs)
                        && crate::gifs::autoplay(m)),
                    play: matches!(kind, "video" | "gif" | "round") && state != ASK,
                    tl: cell.corners[0],
                    tr: cell.corners[1],
                    bl: cell.corners[2],
                    br: cell.corners[3],
                }
            })
            .collect();
        ModelRc::new(VecModel::from(cells))
    }

    pub fn picture_state(&self, id: i32) -> (Image, i32) {
        match self.thumbs.images.get(&id) {
            Some((image, _)) => (image.clone(), READY),
            None if self.thumbs.failed.contains(&id) => (Image::default(), FAILED),
            None if self.thumbs.loading.contains(&id) => (Image::default(), LOADING),
            None if !self.settings.autoload_images && !self.thumbs.asked.contains(&id) => {
                (Image::default(), ASK)
            }
            None => (Image::default(), WAITING),
        }
    }

    pub(crate) fn refresh_picture(&self, id: i32) {
        let Some(index) = self.messages.iter().position(|m| m.id == id) else { return };
        let head = self.album(index).start;
        let Some(mut item) = self.message_model.row_data(head) else { return };
        let (image, state) = self.picture_state(id);
        if has_web_picture(&self.messages[index]) {
            item.web_image = image;
            item.web_image_state = state;
            self.message_model.set_row_data(head, item);
        } else if let Some(cells) = item.cells.as_any().downcast_ref::<VecModel<MediaCell>>()
            && let Some(at) = cells.iter().position(|cell| cell.id == id)
            && let Some(mut cell) = cells.row_data(at)
        {
            if crate::gifs::has_frame(self, id) {
                return;
            }
            cell.image = image;
            cell.state = state;
            cell.play = matches!(self.messages[index].kind.as_str(), "video" | "gif" | "round") && state != ASK;
            cells.set_row_data(at, cell);
        }
    }

    /// Redraws the bubble that shows message `id`.
    fn refresh_message(&self, id: i32) {
        if let Some(index) = self.messages.iter().position(|m| m.id == id) {
            self.refresh_row(index);
        }
    }

    /// Rebuilds every row, e.g. after "Загружать картинки сами" changed.
    pub fn refresh_all_rows(&self) {
        for index in 0..self.messages.len() {
            self.refresh_row(index);
        }
    }
}

pub fn wire(window: &AppWindow) {
    window.on_want_dialog_thumbnail(|index, id| {
        slint::Timer::single_shot(Duration::ZERO, move || dialog_thumbnail(index, id));
    });
    // Cells ask from their `init`, which may run while a model is being
    // changed: the request waits for the next turn of the event loop.
    let weak = window.as_weak();
    window.on_want_picture(move |id| {
        let Some(window) = weak.upgrade() else { return };
        let generation = window.get_history_generation();
        let weak = weak.clone();
        slint::Timer::single_shot(Duration::ZERO, move || {
            if weak.upgrade().is_some_and(|window| window.get_history_generation() == generation) {
                request(id);
            }
        });
    });
    window.on_open_picture(|id| {
        slint::Timer::single_shot(Duration::ZERO, move || open(id));
    });
    window.on_viewer_close(close_viewer);
    window.on_viewer_step(step_viewer);
    window.on_viewer_pick(open);
    window.on_viewer_save(save);
    window.on_viewer_menu(|x, y| viewer_menu(x, y));
    window.on_viewer_toggle_play(|| {
        with_player(|player| if player.is_paused() { player.play() } else { player.pause() });
    });
    window.on_viewer_seek(|share| {
        with_player(|player| {
            let duration = player.duration();
            if duration > 0.0 {
                player.seek(duration * share.clamp(0.0, 1.0) as f64);
            }
        });
    });
    window.on_viewer_toggle_mute(|| {
        let Some(window) = ui() else { return };
        let muted = !window.get_viewer_muted();
        window.set_viewer_muted(muted);
        with_player(|player| player.set_muted(muted));
    });
}

/// Right click in the viewer: the same dark menu as elsewhere.
fn viewer_menu(x: f32, y: f32) {
    let Some(Some((id, has_file, saved, caption, video))) = with_app(|app| {
        let viewer = app.viewer.as_ref()?;
        let m = app.messages.iter().find(|m| m.id == viewer.id)?;
        Some((viewer.id, viewer.file.is_some(), viewer.saved.is_some(), !m.text.is_empty(), viewer.player.is_some()))
    }) else {
        return;
    };
    let mut items = Vec::new();
    if has_file {
        // A video copies the frame on screen.
        items.push(if video {
            crate::context_menu::entry("copy-frame", &tr!("Copy Frame"), crate::context_menu::COPY)
        } else {
            crate::context_menu::entry("copy-image", &tr!("Copy Image"), crate::context_menu::COPY)
        });
        items.push(if saved {
            crate::context_menu::entry("save", &tr!("Show in Folder"), crate::context_menu::SAVE)
        } else {
            crate::context_menu::entry("save", &tr!("Save"), crate::context_menu::SAVE)
        });
    }
    items.push(crate::context_menu::entry("forward", &tr!("Forward"), crate::context_menu::FORWARD));
    if caption {
        items.push(crate::context_menu::entry("copy", &tr!("Copy Caption"), crate::context_menu::COPY));
    }
    crate::context_menu::show(items, crate::context_menu::MenuTarget::Viewer(id), x, y);
}

pub fn viewer_action(id: i32, name: &str) {
    match name {
        "copy-frame" => {
            let frame = ui().map(|window| window.get_viewer_image()).and_then(|image| image.to_rgba8());
            if let Some(frame) = frame {
                copy_pixels(frame.width(), frame.height(), frame.as_bytes().to_vec());
            }
        }
        "copy-image" => {
            let file = with_app(|app| app.viewer.as_ref().and_then(|v| v.file.clone())).flatten();
            if let Some(file) = file {
                copy_image(file);
            }
        }
        "save" => save(),
        "forward" => {
            close_viewer();
            crate::messages::message_action(id, "forward".into());
        }
        "copy" => crate::messages::message_action(id, "copy".into()),
        _ => {}
    }
}

/// Puts RGBA pixels on the clipboard.
fn copy_pixels(width: u32, height: u32, rgba: Vec<u8>) {
    run(
        async move {
            tokio::task::spawn_blocking(move || {
                arboard::Clipboard::new()
                    .ok()?
                    .set_image(arboard::ImageData {
                        width: width as usize,
                        height: height as usize,
                        bytes: rgba.into(),
                    })
                    .ok()
            })
            .await
            .ok()
            .flatten()
        },
        |done| {
            crate::menus::toast(if done.is_some() { tr!("Frame copied") } else { tr!("Could not copy the frame") });
        },
    );
}

/// Puts the full picture on the clipboard.
pub fn copy_image(file: PathBuf) {
    run(
        async move {
            tokio::task::spawn_blocking(move || {
                let picture = crate::pictures::open_image(&file).ok()?.to_rgba8();
                let mut clipboard = arboard::Clipboard::new().ok()?;
                clipboard
                    .set_image(arboard::ImageData {
                        width: picture.width() as usize,
                        height: picture.height() as usize,
                        bytes: picture.into_raw().into(),
                    })
                    .ok()
            })
            .await
            .ok()
            .flatten()
        },
        |done| {
            crate::menus::toast(if done.is_some() {
                tr!("Image copied")
            } else {
                tr!("Could not copy the image")
            });
        },
    );
}

/// "Копировать картинку" in a message's menu: the original is fetched first.
pub fn copy_message_image(id: i32) {
    let Some(peer) = with_app(|app| app.chat).flatten() else { return };
    crate::menus::toast(tr!("Copying…"));
    run(async move { chats::message_file(tg(), peer, id, |_| {}).await }, |path| match path {
        Ok(path) => copy_image(PathBuf::from(path)),
        Err(_) => crate::menus::toast(tr!("Could not copy the image")),
    });
}

/// What to fetch for a cell: its size in device pixels and how to shape it.
struct Job {
    peer: i64,
    generation: u64,
    px_w: u32,
    px_h: u32,
    corners: [bool; 4],
    radius: f32,
    sticker: bool,
    round: bool,
}

fn request(id: i32) {
    let Some(Some(job)) = with_app(|app| {
        if app.thumbs.images.contains_key(&id)
            || app.thumbs.loading.contains(&id)
            || app.thumbs.failed.contains(&id)
        {
            return None;
        }
        if !app.settings.autoload_images && !app.thumbs.asked.contains(&id) {
            return None;
        }
        let peer = app.chat?;
        let index = app.messages.iter().position(|m| m.id == id)?;
        if app.messages[index].image_w <= 0 || app.messages[index].image_h <= 0 {
            return None;
        }
        let mut scale = app.ui.upgrade().map_or(1.0, |ui| ui.window().scale_factor());
        let (w, h, corners, sticker, round) = if has_web_picture(&app.messages[index]) {
            if is_video_preview(&app.messages[index]) {
                (520.0, 292.5, [true; 4], false, false)
            } else {
                (88.0, 88.0, [true; 4], false, false)
            }
        } else {
            let range = app.album(index);
            let parts: Vec<&MessageRow> = app.messages[range].iter().collect();
            let wide = app.chat_kind() == "channel";
            let layout = layout(&parts, wide)?;
            let cell = layout.cells.iter().find(|c| c.id == id)?;
            if wide && !layout.sticker && !layout.round {
                scale *= WIDE_SCALE;
            }
            (cell.w, cell.h, cell.corners, layout.sticker, layout.round)
        };
        app.thumbs.loading.insert(id);
        Some(Job {
            peer,
            generation: app.generation,
            px_w: (w * scale).ceil().max(1.0) as u32,
            px_h: (h * scale).ceil().max(1.0) as u32,
            corners,
            radius: RADIUS * scale,
            sticker,
            round,
        })
    }) else {
        return;
    };
    let generation = job.generation;
    run(
        async move {
            let path = chats::message_image(tg(), job.peer, id).await.ok()?;
            tokio::task::spawn_blocking(move || {
                let pixels = shape(Path::new(&path), &job)?;
                let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                    pixels.as_raw(), pixels.width(), pixels.height(),
                );
                Some((buffer, pixels.as_raw().len()))
            }).await.ok().flatten()
        },
        move |pixels| {
            with_app(|app| {
                if app.generation != generation {
                    return;
                }
                app.thumbs.loading.remove(&id);
                match pixels {
                    Some((buffer, bytes)) => {
                        let evicted = app.thumbs.insert(id, Image::from_rgba8(buffer), bytes);
                        for old in evicted {
                            app.refresh_picture(old);
                        }
                    }
                    None => {
                        app.thumbs.failed.insert(id);
                    }
                }
                app.refresh_picture(id);
                if let Some(viewer) = &app.viewer {
                    app.show_viewer_navigation(viewer.id);
                }
            });
        },
    );
}

/// Decodes a downloaded picture straight to its drawn size and bakes the
/// rounded corners into the alpha channel (the software renderer does not
/// clip images to rounded rectangles).
fn shape(path: &Path, job: &Job) -> Option<image::RgbaImage> {
    let picture = crate::pictures::open_image(path).ok()?;
    let filter = image::imageops::FilterType::Triangle;
    if job.sticker {
        // Keep the whole sticker, centred in its box.
        let small = picture.resize(job.px_w, job.px_h, filter).to_rgba8();
        let mut canvas = image::RgbaImage::new(job.px_w, job.px_h);
        let x = (job.px_w.saturating_sub(small.width())) / 2;
        let y = (job.px_h.saturating_sub(small.height())) / 2;
        image::imageops::overlay(&mut canvas, &small, x.into(), y.into());
        return Some(canvas);
    }
    let mut pixels = picture.resize_to_fill(job.px_w, job.px_h, filter).to_rgba8();
    if job.round {
        return Some(crate::circle(pixels));
    }
    round_corners(&mut pixels, job.radius, job.corners);
    Some(pixels)
}

/// Fades the chosen corners out to a quarter circle of `radius` pixels.
fn round_corners(pixels: &mut image::RgbaImage, radius: f32, corners: [bool; 4]) {
    let (w, h) = (pixels.width() as f32, pixels.height() as f32);
    let r = radius.min(w / 2.0).min(h / 2.0);
    if r <= 0.0 {
        return;
    }
    let reach = r.ceil() as u32;
    let centres = [(r, r), (w - r, r), (r, h - r), (w - r, h - r)];
    for (corner, &(cx, cy)) in centres.iter().enumerate() {
        if !corners[corner] {
            continue;
        }
        let xs = if corner % 2 == 0 { 0..reach } else { (pixels.width() - reach)..pixels.width() };
        let ys = if corner < 2 { 0..reach } else { (pixels.height() - reach)..pixels.height() };
        for y in ys.clone() {
            for x in xs.clone() {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                // Only the part beyond the centre, towards the corner, fades.
                let outward = (corner % 2 == 0 && dx < 0.0 || corner % 2 == 1 && dx > 0.0)
                    && (corner < 2 && dy < 0.0 || corner >= 2 && dy > 0.0);
                if !outward {
                    continue;
                }
                let coverage = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
                let pixel = pixels.get_pixel_mut(x, y);
                pixel.0[3] = (pixel.0[3] as f32 * coverage).round() as u8;
            }
        }
    }
}

// ---- Viewer -------------------------------------------------------------

fn open(id: i32) {
    let Some(Some((peer, row))) = with_app(|app| {
        let peer = app.chat?;
        let row = app.messages.iter().find(|m| m.id == id)?.clone();
        Some((peer, row))
    }) else {
        return;
    };

    // Automatic loading off: the first click only loads the thumbnail.
    let asked = with_app(|app| {
        if app.viewer.is_some() || app.settings.autoload_images || app.thumbs.asked.contains(&id) {
            return false;
        }
        app.thumbs.asked.insert(id);
        app.refresh_message(id);
        true
    })
    .unwrap_or(false);
    if asked {
        return;
    }

    match row.kind.as_str() {
        // A sticker is already shown whole.
        "sticker" => {}
        "video" | "gif" | "round" => {
            if row.playable {
                show(id, peer, row.file_size, Shown::Player);
            } else {
                crate::menus::toast(tr!("This video format is not supported yet"));
            }
        }
        "photo" | "document" if row.playable => show(id, peer, row.file_size, Shown::Original),
        // A file with a preview, or a self-destructing photo: the preview is
        // all there is to show.
        _ => show(id, peer, 0, Shown::Thumbnail),
    }
}

fn step_viewer(direction: i32) {
    let id = with_app(|app| {
        let viewer = app.viewer.as_ref()?;
        let ids = app.viewer_ids();
        let index = ids.iter().position(|id| *id == viewer.id)?;
        let next = index.checked_add_signed(direction.signum() as isize)?;
        ids.get(next).copied()
    }).flatten();
    if let Some(id) = id {
        open(id);
    }
}

impl App {
    fn viewer_ids(&self) -> Vec<i32> {
        self.messages.iter().filter(|row| has_picture(row) && row.kind != "sticker")
            .map(|row| row.id).collect()
    }

    fn show_viewer_navigation(&self, id: i32) {
        let Some(ui) = self.ui.upgrade() else { return };
        let ids = self.viewer_ids();
        let index = ids.iter().position(|value| *value == id);
        ui.set_viewer_previous(index.is_some_and(|i| i > 0));
        ui.set_viewer_next(index.is_some_and(|i| i + 1 < ids.len()));
        ui.set_viewer_position(index.filter(|_| ids.len() > 1)
            .map(|i| tr!("{} of {}", i + 1, ids.len())).unwrap_or_default().into());
        let Some(index) = self.messages.iter().position(|row| row.id == id) else { return };
        let album = self.album(index);
        let caption = self.messages[album.clone()].iter()
            .find(|row| !row.text.trim().is_empty())
            .map(|row| rustgram_core::store::chats::mask_spoilers(&row.text, &row.entities))
            .unwrap_or_default();
        ui.set_viewer_caption(caption.as_ref().into());
        let thumbnails = if album.len() > 1 {
            self.messages[album].iter().filter(|row| has_picture(row)).map(|row| {
                let (image, state) = self.picture_state(row.id);
                crate::ViewerThumb { id: row.id, image, ready: state == READY, current: row.id == id }
            }).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        ui.set_viewer_thumbs(ModelRc::new(VecModel::from(thumbnails)));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Shown {
    /// The full photo, downloaded on open.
    Original,
    /// The cached preview only.
    Thumbnail,
    /// A video: downloaded, then handed to the system player.
    Player,
}

/// Viewer margins in logical pixels, including captions, album controls and
/// the playback bar.
const VIEWER_SIDE: f32 = 28.0;
const VIEWER_BOTTOM: f32 = 176.0;
const VIEWER_BOTTOM_VIDEO: f32 = 184.0;

/// The size a picture is drawn at, in device pixels, from the window's size
/// in device pixels and its scale factor.
fn viewer_box(window: (u32, u32), scale: f32, video: bool) -> (u32, u32) {
    let bottom = if video { VIEWER_BOTTOM_VIDEO } else { VIEWER_BOTTOM };
    let width = (window.0 as f32 - 2.0 * VIEWER_SIDE * scale).round().max(1.0) as u32;
    let height = (window.1 as f32 - bottom * scale).round().max(1.0) as u32;
    (width, height)
}

fn show(id: i32, peer: i64, size: i64, shown: Shown) {
    let token = VIEWER_TOKEN.fetch_add(1, Ordering::Relaxed) + 1;
    let Some(window) = ui() else { return };
    // The box the picture is drawn in, in device pixels: decoding to exactly
    // this leaves the renderer nothing to rescale, which made it soft.
    let scale = window.window().scale_factor();
    let restore_windowed = with_app(|app| app.viewer.as_ref().map(|viewer| viewer.restore_windowed))
        .flatten().unwrap_or_else(|| !window.window().is_fullscreen());
    window.window().set_fullscreen(true);
    let monitor_size = window.window().with_winit_window(|win| win.current_monitor().map(|monitor| monitor.size()))
        .flatten().map(|size| (size.width, size.height)).unwrap_or_else(|| {
            let size = window.window().size();
            (size.width, size.height)
        });
    let (max_w, max_h) = viewer_box(monitor_size, scale, shown == Shown::Player);
    let thumbnails = with_app(|app| {
        app.viewer = Some(Viewer { id, token, restore_windowed, file: None, saved: None, player: None });
        app.show_viewer_navigation(id);
        app.messages.iter().position(|row| row.id == id).map(|index| {
            app.messages[app.album(index)].iter().filter(|row| has_picture(row))
                .map(|row| row.id).collect::<Vec<_>>()
        }).unwrap_or_default()
    }).unwrap_or_default();
    for message_id in thumbnails {
        request(message_id);
    }
    window.set_viewer_image(Image::default());
    window.set_viewer_has_image(false);
    window.set_viewer_image_width(0.0);
    window.set_viewer_image_height(0.0);
    window.set_viewer_status(tr!("Loading…").into());
    window.set_viewer_save_text(SharedString::new());
    window.set_viewer_video(false);
    window.set_viewer_open(true);
    window.invoke_focus_keys();
    drop(window);

    let progress_total = size.max(0) as u64;
    let last = Arc::new(AtomicU64::new(0));
    run(
        async move {
            let path = match shown {
                Shown::Thumbnail => chats::message_image(tg(), peer, id).await,
                Shown::Original | Shown::Player => {
                    chats::message_file(tg(), peer, id, move |bytes| {
                        // A few updates a second are plenty.
                        let step = (progress_total / 50).max(64 * 1024);
                        if bytes.saturating_sub(last.load(Ordering::Relaxed)) < step {
                            return;
                        }
                        last.store(bytes, Ordering::Relaxed);
                        let _ = slint::invoke_from_event_loop(move || {
                            if current(token) {
                                if let Some(ui) = ui() {
                                    ui.set_viewer_status(progress_text(bytes, progress_total).into());
                                }
                            }
                        });
                    })
                    .await
                }
            }
            .map(PathBuf::from)
            .map_err(|err| format::error(&err))?;
            if shown == Shown::Player {
                return Ok((path, None));
            }
            let (w, h) = (max_w, max_h);
            let decode = path.clone();
            let pixels = tokio::task::spawn_blocking(move || {
                let picture = crate::pictures::open_image(&decode).ok()?;
                // Never larger than the window: a 4K original costs 30 MB.
                let picture = if picture.width() > w || picture.height() > h {
                    picture.resize(w, h, image::imageops::FilterType::Triangle)
                } else {
                    picture
                };
                Some(picture.to_rgba8())
            })
            .await
            .ok()
            .flatten()
            .ok_or_else(|| tr!("Could not open the image").to_owned())?;
            Ok((path, Some(pixels)))
        },
        move |result: Result<(PathBuf, Option<image::RgbaImage>), String>| {
            if !current(token) {
                return;
            }
            let Some(window) = ui() else { return };
            match result {
                Ok((path, None)) => {
                    // Played here when the system has an engine for it,
                    // otherwise in the system player.
                    if !play_here(&path, max_w, max_h) {
                        open_external(&path);
                        close_viewer();
                    }
                }
                Ok((path, Some(pixels))) => {
                    let (pixels_w, pixels_h) = (pixels.width(), pixels.height());
                    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                        pixels.as_raw(),
                        pixels_w,
                        pixels_h,
                    );
                    window.set_viewer_image(Image::from_rgba8(buffer));
                    // Logical px: the image is drawn at exactly this size, so
                    // a picture smaller than the window is not blown up (which
                    // made a 1276 px screenshot a pixelated mess on 1080p).
                    window.set_viewer_image_width(pixels_w as f32 / scale);
                    window.set_viewer_image_height(pixels_h as f32 / scale);
                    window.set_viewer_has_image(true);
                    window.set_viewer_status(SharedString::new());
                    if shown == Shown::Original {
                        window.set_viewer_save_text(tr!("Save").into());
                    }
                    with_app(|app| {
                        if let Some(viewer) = app.viewer.as_mut() {
                            viewer.file = Some(path);
                        }
                    });
                }
                Err(text) => window.set_viewer_status(text.into()),
            }
        },
    );
}

fn current(token: u64) -> bool {
    with_app(|app| app.viewer.as_ref().is_some_and(|v| v.token == token)).unwrap_or(false)
}

fn progress_text(done: u64, total: u64) -> String {
    if total > 0 {
        tr!("{} of {}", crate::menus::format_size(done), crate::menus::format_size(total))
    } else {
        tr!("Loading… {}", crate::menus::format_size(done))
    }
}

/// Starts `path` in the viewer. False when no engine can play it.
fn play_here(path: &Path, max_w: u32, max_h: u32) -> bool {
    let Some(Some(looped)) = with_app(|app| {
        let id = app.viewer.as_ref()?.id;
        Some(app.messages.iter().find(|m| m.id == id).is_some_and(|m| m.kind == "gif"))
    }) else {
        return false;
    };
    let options = crate::video::Options {
        autoplay: true,
        looped,
        muted: looped,
        max_width: max_w,
        max_height: max_h,
        audio_only: false,
    };
    let player = match crate::video::open(path, options) {
        Ok(player) => player,
        Err(_) => return false,
    };
    let fallback = path.to_path_buf();
    let timer = slint::Timer::default();
    // About once per display frame; a frame is copied only when a new one
    // was decoded.
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(15), move || tick(&fallback));
    with_app(|app| {
        if let Some(viewer) = app.viewer.as_mut() {
            viewer.player = Some((player, timer));
            viewer.file = Some(path.to_path_buf());
        }
    });
    if let Some(window) = ui() {
        window.set_viewer_status(SharedString::new());
        window.set_viewer_video(true);
        window.set_viewer_save_text(tr!("Save").into());
        window.set_viewer_muted(looped);
    }
    true
}

/// Pulls the newest frame and the playback state into the viewer.
fn tick(path: &Path) {
    let state = with_app(|app| {
        let (player, _) = app.viewer.as_mut()?.player.as_mut()?;
        if let Some(error) = player.error() {
            return Some(Err(error));
        }
        let frame = player.frame();
        Some(Ok((frame, player.position(), player.duration(), player.is_paused())))
    })
    .flatten();
    let Some(window) = ui() else { return };
    match state {
        Some(Ok((frame, position, duration, paused))) => {
            if let Some(frame) = frame {
                let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                    &frame.rgba,
                    frame.width,
                    frame.height,
                );
                window.set_viewer_image(Image::from_rgba8(buffer));
                window.set_viewer_has_image(true);
            }
            window.set_viewer_playing(!paused);
            window.set_viewer_progress(if duration > 0.0 { (position / duration) as f32 } else { 0.0 });
            window.set_viewer_time(format!("{} / {}", duration_text(position), duration_text(duration)).into());
        }
        // The system cannot decode it after all: hand it to the system player.
        Some(Err(_)) => {
            open_external(path);
            close_viewer();
        }
        None => {}
    }
}

fn duration_text(seconds: f64) -> String {
    duration(seconds.max(0.0).floor() as i32)
}

fn with_player(f: impl FnOnce(&mut Box<dyn crate::video::Player>)) {
    with_app(|app| {
        if let Some((player, _)) = app.viewer.as_mut().and_then(|v| v.player.as_mut()) {
            f(player);
        }
    });
}

pub fn close_viewer() {
    // Dropping the player stops the sound and frees the decoder.
    let was_windowed = with_app(|app| app.viewer.take().is_some_and(|viewer| viewer.restore_windowed))
        .unwrap_or(false);
    if let Some(ui) = ui() {
        if was_windowed {
            ui.window().set_fullscreen(false);
        }
        ui.set_viewer_open(false);
        ui.set_viewer_thumbs(Default::default());
        ui.set_viewer_video(false);
        // The decoded original is the biggest thing the app holds: drop it.
        ui.set_viewer_image(Image::default());
        ui.set_viewer_has_image(false);
    }
}

/// tr!("Save") copies the original to Downloads; then the button shows it in
/// the folder.
fn save() {
    let Some(Some((file, saved, id))) = with_app(|app| {
        let viewer = app.viewer.as_ref()?;
        Some((viewer.file.clone()?, viewer.saved.clone(), viewer.id))
    }) else {
        return;
    };
    if let Some(saved) = saved {
        reveal(&saved);
        return;
    }
    let Some(dir) = dirs::download_dir() else {
        crate::menus::toast(tr!("There is no Downloads folder"));
        return;
    };
    let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("jpg").to_owned();
    let target = free_name(&dir, &format!("rustgram_{id}"), &ext);
    match std::fs::copy(&file, &target) {
        Ok(_) => {
            with_app(|app| {
                if let Some(viewer) = app.viewer.as_mut() {
                    viewer.saved = Some(target.clone());
                }
            });
            if let Some(ui) = ui() {
                ui.set_viewer_save_text(tr!("Show in Folder").into());
            }
        }
        Err(_) => crate::menus::toast(tr!("Could not save")),
    }
}

/// `dir/stem.ext`, or `dir/stem (2).ext` and so on when taken.
/// A picture from the media cache (opened first when the passcode sealed it).
pub fn open_image(path: impl AsRef<Path>) -> image::ImageResult<image::DynamicImage> {
    let bytes = rustgram_core::vault::read_media(path.as_ref()).map_err(image::ImageError::IoError)?;
    image::load_from_memory(&bytes)
}

fn free_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{stem} ({n}).{ext}")))
        .find(|path| !path.exists())
        .unwrap_or(first)
}

fn open_external(path: &Path) {
    #[cfg(windows)]
    let result = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let result = std::process::Command::new("xdg-open").arg(path).spawn();
    if result.is_err() {
        crate::menus::toast(tr!("Could not open the player"));
    }
}

fn reveal(path: &Path) {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .spawn();
    #[cfg(not(windows))]
    if let Some(dir) = path.parent() {
        open_external(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustgram_core::store::chats::SendState;

    fn row(id: i32, kind: &str, w: i32, h: i32) -> MessageRow {
        MessageRow {
            id,
            peer_id: 1,
            sender_id: None,
            sender_name: String::new(),
            sender_photo: None,
            unread_mention: false,
            media_unread: false,
            sender_rank: String::new(),
            date: 0,
            text: String::new(),
            kind: kind.into(),
            sticker_emoji: String::new(),
            special_media: None,
            outgoing: false,
            protected: false,
            expires: false,
            edited: false,
            send_state: SendState::Sent,
            image_w: w,
            image_h: h,
            file_name: String::new(),
            file_size: 0,
            playable: true,
            duration: 0,
            waveform: Vec::new(),
            track: String::new(),
            buttons: Vec::new(),
            poll: None,
            comments: 0,
            views: 0,
            grouped_id: None,
            reactions: Vec::new(),
            reply_to_id: None,
            entities: Vec::new(),
            web: None,
            forward_from: String::new(),
            forward_id: 0,
        }
    }

    #[test]
    fn single_pictures_keep_their_shape_within_limits() {
        let wide = row(1, "photo", 800, 400);
        let l = layout(&[&wide], false).unwrap();
        assert_eq!((l.w, l.h), (420.0, 210.0));

        let tall = row(2, "photo", 600, 1200);
        let l = layout(&[&tall], false).unwrap();
        // In a channel: full width, cropped to a square.
        let l2 = layout(&[&tall], true).unwrap();
        assert_eq!((l2.w, l2.h), (420.0, 420.0));
        assert_eq!((l.w, l.h), (210.0, 420.0));

        // Very narrow: not thinner than 160, cropped in height.
        let sliver = row(3, "photo", 100, 2000);
        let l = layout(&[&sliver], false).unwrap();
        assert_eq!(l.w, 100.0);

        let sticker = row(4, "sticker", 512, 256);
        let l = layout(&[&sticker], true).unwrap();
        assert!(l.sticker && l.w == 168.0 && l.h == 84.0);
        assert_eq!(l.cells[0].corners, [false; 4]);
    }

    #[test]
    fn albums_fill_whole_rows() {
        let parts: Vec<MessageRow> = (1..=5).map(|i| row(i, "photo", 800, 600)).collect();
        let refs: Vec<&MessageRow> = parts.iter().collect();
        let l = layout(&refs, false).unwrap();
        assert_eq!(l.w, ALBUM_MAX as f32);
        assert_eq!(l.cells.len(), 5);
        for cell in &l.cells {
            let row_end = l.cells.iter().filter(|other| other.y == cell.y)
                .map(|other| other.x + other.w).fold(0.0, f32::max);
            assert_eq!(row_end, l.w);
        }
        assert!(l.cells[0].corners[0]);
        assert!(l.cells[4].corners[3]);

        let pair: Vec<MessageRow> = (1..=2).map(|i| row(i, "photo", 800, 600)).collect();
        let refs: Vec<&MessageRow> = pair.iter().collect();
        let l = layout(&refs, false).unwrap();
        // Similar landscapes stack; their middle edges remain square.
        assert_eq!(l.w, ALBUM_MAX as f32);
        assert_eq!(l.cells[1].x, 0.0);
        assert_eq!(l.cells[1].corners, [false, false, true, true]);

        let extremes = group_layout(&[(100.0, 1.0), (1.0, 4000.0), (1.0, 5000.0), (1.0, 6000.0)],
            ALBUM_MAX, ALBUM_MIN, f64::from(GAP));
        assert!(extremes.iter().all(|cell| cell.w > 0.0 && cell.h > 0.0));
    }

    #[test]
    fn durations_read_like_telegram() {
        assert_eq!(duration(65), "1:05");
        assert_eq!(duration(3601), "1:00:01");
    }

    #[test]
    fn the_picture_box_follows_the_viewer_margins() {
        // Bounds leave space around the image for the viewer controls.
        assert_eq!(viewer_box((1000, 800), 1.0, false), (944, 624));
        // The playback controls use a little more space.
        assert_eq!(viewer_box((1000, 800), 1.0, true), (944, 616));
        // Retina: the margins are logical, the window is in device pixels.
        assert_eq!(viewer_box((2000, 1600), 2.0, false), (1888, 1248));
        // Never smaller than a pixel, however small the window.
        assert_eq!(viewer_box((10, 10), 2.0, true), (1, 1));
    }
}

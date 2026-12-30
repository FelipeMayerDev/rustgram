use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Condvar;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, ColorImage, Context, Rect, Sense, TextureHandle, TextureOptions, Ui, pos2, vec2,
};
use image::{AnimationDecoder, ImageDecoder};
use rustgram_core::store::chats::MessageRow;

use crate::{appearance, color_image, icons, theme, video};

use std::sync::{Arc, Mutex};

type GifFrames = Arc<[(Arc<ColorImage>, Duration)]>;
const GIF_BUDGET: usize = 24 * 1024 * 1024;
/// GIFs below this eager threshold keep directly indexed frames. Longer loops
/// switch to the bounded streaming worker instead of silently truncating.
const GIF_EAGER_FRAMES: usize = 240;
/// Files bigger than this skip the eager decode and stream straight away;
/// they would exceed the frame cap or the byte budget anyway.
const GIF_EAGER_MAX_FILE: u64 = 4 * 1024 * 1024;
const GIF_STREAM_RING: usize = 2;
/// Global cap for decoded GIF frames waiting to be uploaded across windows.
const GIF_STREAM_BUFFER_BUDGET: usize = 4 * 1024 * 1024;
/// A GIF decoder can allocate up to its 64 MiB per-image decode limit.
const GIF_STREAM_WORKER_LIMIT: usize = 2;
const GIF_FRAME_MAX_SIDE: u32 = 480;
const GIF_FRAME_MAX_HEIGHT: u32 = 350;
static GIF_STREAM_BUFFERED_BYTES: AtomicUsize = AtomicUsize::new(0);
static GIF_STREAM_SLOTS: std::sync::LazyLock<(Mutex<GifStreamSlots>, Condvar)> =
    std::sync::LazyLock::new(|| (Mutex::new(GifStreamSlots::default()), Condvar::new()));

#[derive(PartialEq)]
struct GifKey(PathBuf, u64, std::time::SystemTime);

#[derive(Default)]
struct GifCache {
    entries: std::collections::VecDeque<(GifKey, GifFrames, usize)>,
    bytes: usize,
    generation: u64,
}

static GIF_CACHE: std::sync::LazyLock<Mutex<GifCache>> = std::sync::LazyLock::new(Default::default);

pub fn clear_gifs() {
    let mut cache = GIF_CACHE.lock().unwrap();
    *cache = GifCache { generation: cache.generation.wrapping_add(1), ..Default::default() };
}

impl GifCache {
    fn get(&mut self, key: &GifKey) -> Option<GifFrames> {
        let index = self.entries.iter().position(|entry| &entry.0 == key)?;
        let entry = self.entries.remove(index)?;
        let frames = entry.1.clone();
        self.entries.push_front(entry);
        Some(frames)
    }

    fn insert(&mut self, key: GifKey, frames: GifFrames, bytes: usize) {
        if bytes > GIF_BUDGET || self.get(&key).is_some() {
            return;
        }
        while self.bytes + bytes > GIF_BUDGET || self.entries.len() >= 8 {
            self.bytes -= self.entries.pop_back().unwrap().2;
        }
        self.bytes += bytes;
        self.entries.push_front((key, frames, bytes));
    }
}

pub enum Clip {
    Gif(GifFrames),
    GifStream(PathBuf),
    Video(PathBuf),
}

pub fn prepare(path: PathBuf) -> Result<Clip, String> {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_none_or(|ext| !ext.eq_ignore_ascii_case("gif"))
    {
        return Ok(Clip::Video(path));
    }
    let file = std::fs::File::open(&path).map_err(|error| error.to_string())?;
    let key = file.metadata().ok().and_then(|meta| {
        Some(GifKey(path.clone(), meta.len(), meta.modified().ok()?))
    });
    let generation = {
        let mut cache = GIF_CACHE.lock().unwrap();
        if let Some(hit) = key.as_ref().and_then(|key| cache.get(key)) {
            return Ok(Clip::Gif(hit));
        }
        cache.generation
    };
    // Stream-class file: eagerly decoding up to 240 frames only to discard
    // them stalls the first frame behind seconds of CPU.
    if key.as_ref().is_none_or(|key| key.1 > GIF_EAGER_MAX_FILE) {
        return Ok(Clip::GifStream(path));
    }
    // Do not park a preparation-pool thread behind GIFs that are already
    // playing. If both bounded decoder slots are busy, stream this GIF later.
    let Some(_permit) = GifStreamPermit::acquire() else {
        return Ok(Clip::GifStream(path));
    };
    let mut decoder = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(file))
        .map_err(|error| error.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    decoder
        .set_limits(limits)
        .map_err(|error| error.to_string())?;
    let mut frames = Vec::new();
    let mut bytes = 0usize;
    for (index, frame) in decoder.into_frames().enumerate() {
        if index >= GIF_EAGER_FRAMES {
            return Ok(Clip::GifStream(path));
        }
        let frame = frame.map_err(|error| error.to_string())?;
        let elapsed = Duration::from(frame.delay()).max(Duration::from_millis(20));
        let image = image::DynamicImage::ImageRgba8(frame.into_buffer())
            .thumbnail(GIF_FRAME_MAX_SIDE, GIF_FRAME_MAX_HEIGHT)
            .into_rgba8();
        let frame_bytes = image.as_raw().len();
        if bytes.saturating_add(frame_bytes) > GIF_BUDGET {
            return Ok(Clip::GifStream(path));
        }
        bytes += frame_bytes;
        frames.push((Arc::new(color_image(image)), elapsed));
    }
    if frames.is_empty() {
        return Err("GIF sem quadros utilizáveis".into());
    }
    let frames: GifFrames = frames.into();
    if let Some(key) = key {
        let mut cache = GIF_CACHE.lock().unwrap();
        if cache.generation == generation {
            cache.insert(key, frames.clone(), bytes);
        }
    }
    Ok(Clip::Gif(frames))
}

struct GifStreamFrame {
    image: Arc<ColorImage>,
    bytes: usize,
}

struct GifStreamWorker {
    stop: AtomicBool,
    paused: AtomicBool,
    frames: Mutex<VecDeque<GifStreamFrame>>,
    error: Mutex<Option<String>>,
}

#[derive(Default)]
struct GifStreamSlots {
    active: usize,
    next_ticket: u64,
    waiters: VecDeque<u64>,
}

struct GifStreamPermit;

impl GifStreamPermit {
    fn acquire() -> Option<Self> {
        let (slots, _) = &*GIF_STREAM_SLOTS;
        let mut slots = slots.lock().unwrap();
        if slots.active >= GIF_STREAM_WORKER_LIMIT || !slots.waiters.is_empty() {
            return None;
        }
        slots.active += 1;
        Some(Self)
    }

    fn acquire_for_worker(stop: &AtomicBool) -> Option<Self> {
        let (slots, available) = &*GIF_STREAM_SLOTS;
        let mut slots = slots.lock().unwrap();
        let ticket = slots.next_ticket;
        slots.next_ticket = slots.next_ticket.wrapping_add(1);
        slots.waiters.push_back(ticket);
        loop {
            if stop.load(Ordering::Relaxed) {
                slots.waiters.retain(|waiting| *waiting != ticket);
                available.notify_all();
                return None;
            }
            if slots.active < GIF_STREAM_WORKER_LIMIT
                && slots.waiters.front() == Some(&ticket)
            {
                slots.waiters.pop_front();
                slots.active += 1;
                return Some(Self);
            }
            let (next, _) = available
                .wait_timeout(slots, Duration::from_millis(20))
                .unwrap();
            slots = next;
        }
    }
}

impl Drop for GifStreamPermit {
    fn drop(&mut self) {
        let (slots, available) = &*GIF_STREAM_SLOTS;
        slots.lock().unwrap().active -= 1;
        available.notify_all();
    }
}

fn reserve_gif_stream_bytes(bytes: usize) -> bool {
    let mut used = GIF_STREAM_BUFFERED_BYTES.load(Ordering::Relaxed);
    loop {
        let Some(next) = used.checked_add(bytes) else {
            return false;
        };
        if next > GIF_STREAM_BUFFER_BUDGET {
            return false;
        }
        match GIF_STREAM_BUFFERED_BYTES.compare_exchange_weak(
            used,
            next,
            Ordering::AcqRel,
            Ordering::Relaxed,
        ) {
            Ok(_) => return true,
            Err(now) => used = now,
        }
    }
}

fn release_gif_stream_bytes(bytes: usize) {
    if bytes > 0 {
        GIF_STREAM_BUFFERED_BYTES.fetch_sub(bytes, Ordering::AcqRel);
    }
}

impl Drop for GifStreamWorker {
    fn drop(&mut self) {
        let frames = self.frames.get_mut().unwrap_or_else(|error| error.into_inner());
        release_gif_stream_bytes(frames.iter().map(|frame| frame.bytes).sum());
    }
}

/// Decode one complete GIF cycle. The callback owns each downscaled frame as
/// soon as it is ready, so the decoder never retains the complete animation.
fn decode_gif_pass(
    path: &Path,
    mut push: impl FnMut(Arc<ColorImage>, Duration) -> Result<(), String>,
) -> Result<usize, String> {
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut decoder = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(file))
        .map_err(|error| error.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    decoder
        .set_limits(limits)
        .map_err(|error| error.to_string())?;
    let mut count = 0usize;
    for frame in decoder.into_frames() {
        let frame = frame.map_err(|error| error.to_string())?;
        let delay = Duration::from(frame.delay()).max(Duration::from_millis(20));
        let image = image::DynamicImage::ImageRgba8(frame.into_buffer())
            .thumbnail(GIF_FRAME_MAX_SIDE, GIF_FRAME_MAX_HEIGHT)
            .into_rgba8();
        push(Arc::new(color_image(image)), delay)?;
        count += 1;
    }
    if count == 0 {
        return Err("GIF sem quadros utilizáveis".into());
    }
    Ok(count)
}

fn wait_gif_delay(worker: &GifStreamWorker, delay: Duration) -> bool {
    let mut remaining = delay;
    while !remaining.is_zero() {
        if worker.stop.load(Ordering::Relaxed) {
            return false;
        }
        if worker.paused.load(Ordering::Relaxed) {
            return false;
        }
        let started = Instant::now();
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
        if !worker.paused.load(Ordering::Relaxed) {
            remaining = remaining.saturating_sub(started.elapsed());
        }
    }
    !worker.stop.load(Ordering::Relaxed)
}

fn run_gif_stream(
    path: PathBuf,
    ctx: Context,
    worker: Arc<GifStreamWorker>,
) {
    while !worker.stop.load(Ordering::Relaxed) {
        if worker.paused.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        // A full finite pass is the decoder's memory lifetime. Hand the
        // bounded slot to the next queued GIF between passes for fairness.
        let Some(_permit) = GifStreamPermit::acquire_for_worker(&worker.stop) else {
            break;
        };
        // While the download is running the data lives under the `.part`
        // name; after the rename the final path takes over.
        let partial = path.with_extension("part");
        let reading_partial = partial.is_file();
        let pass = if reading_partial {
            partial.clone()
        } else {
            path.clone()
        };
        let result = decode_gif_pass(&pass, |image, delay| {
            if worker.stop.load(Ordering::Relaxed) {
                return Err("GIF playback stopped".into());
            }
            let bytes = image.pixels.len().saturating_mul(4);
            let mut frames = worker.frames.lock().unwrap();
            while frames.len() >= GIF_STREAM_RING {
                if let Some(frame) = frames.pop_front() {
                    release_gif_stream_bytes(frame.bytes);
                }
            }
            if reserve_gif_stream_bytes(bytes) {
                frames.push_back(GifStreamFrame { image, bytes });
            }
            drop(frames);
            ctx.request_repaint();
            if wait_gif_delay(&worker, delay) {
                Ok(())
            } else {
                Err("GIF playback stopped".into())
            }
        });
        if worker.stop.load(Ordering::Relaxed) {
            break;
        }
        if worker.paused.load(Ordering::Relaxed) {
            // Pausing aborts this decoder pass so it does not reserve one of
            // the two large decode buffers while the user is away.
            drop(_permit);
            continue;
        }
        if let Err(error) = result {
            if error == "GIF playback stopped" {
                continue;
            }
            // A truncated tail means the download has not reached that
            // point yet; retry until the file is complete.
            if reading_partial || partial.is_file() {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            *worker.error.lock().unwrap() = Some(error);
            ctx.request_repaint();
            break;
        }
    }
}

pub struct Playback {
    pub texture: Option<TextureHandle>,
    source: Source,
    rate: f64,
    /// GIF animation switch; video and audio track their own player.
    gif_paused: bool,
    muted: bool,
    volume: f32,
    _source_file: Option<tempfile::NamedTempFile>,
}

/// tdesktop voice-message speeds, separate from video.
pub const VOICE_SPEEDS: [f64; 5] = [1.0, 1.5, 2.0, 2.5, 3.0];

/// One entry of the music queue: the chat message that carries the audio
/// file. Voice messages never enter the queue (they keep their own player).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Track {
    pub peer: i64,
    pub id: i32,
}

impl Track {
    pub fn new(peer: i64, id: i32) -> Self {
        Self { peer, id }
    }

    pub fn key(self) -> (i64, i32) {
        (self.peer, self.id)
    }
}

/// Cached display details of a queued audio message so the mini-player keeps
/// showing title, performer and peer accent even when scrolled away or in
/// another chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackMeta {
    pub title: String,
    pub performer: String,
    pub duration: i32,
    pub accent_id: i64,
}

/// Splits Telegram's `"performer — title"` track tag into `(title, performer)`,
/// falling back to `file_name` and then `"Áudio"`.
pub fn split_track_metadata(track: &str, file_name: &str) -> (String, String) {
    let trimmed = track.trim();
    if let Some((performer, title)) = trimmed.split_once(" — ") {
        let performer = performer.trim();
        let title = title.trim();
        if !title.is_empty() && !performer.is_empty() {
            return (title.to_owned(), performer.to_owned());
        }
        if !title.is_empty() {
            return (title.to_owned(), String::new());
        }
        if !performer.is_empty() {
            return (performer.to_owned(), String::new());
        }
    }
    if !trimmed.is_empty() {
        return (trimmed.to_owned(), String::new());
    }
    let file_name = file_name.trim();
    if !file_name.is_empty() {
        return (file_name.to_owned(), String::new());
    }
    ("Áudio".to_owned(), String::new())
}

/// Local cached audio file for `(peer, id)`, reusing the core cache layout.
pub fn audio_file_path(cache_root: Option<&Path>, key: (i64, i32)) -> Option<PathBuf> {
    let dir = cache_root?.join("files");
    ["ogg", "mp3", "m4a", "wav"].into_iter()
        .map(|ext| dir.join(format!("{}_{}.{ext}", key.0, key.1)))
        .find(|path| path.is_file())
}

/// tdesktop-style playback queue over a chat's audio documents, in the order
/// history lists them. Starting a track queues the chat's audio files and
/// finishing a track advances automatically.
#[derive(Default)]
pub struct MusicQueue {
    tracks: Vec<Track>,
    position: Option<usize>,
    meta: HashMap<(i64, i32), TrackMeta>,
    /// True while the currently playing track's bubble is visible in the open
    /// chat's viewport; the mini-player docks whenever this is false.
    playing_visible: bool,
}

impl MusicQueue {
    /// Builds the queue from `tracks` (ordered as listed in chat history) and
    /// positions playback on `current`. Duplicates are ignored; if `current`
    /// is not in `tracks`, it is placed at the front.
    pub fn start(&mut self, current: Track, tracks: Vec<Track>) {
        self.tracks.clear();
        for track in tracks {
            if !self.tracks.contains(&track) {
                self.tracks.push(track);
            }
        }
        if let Some(index) = self.tracks.iter().position(|track| *track == current) {
            self.position = Some(index);
        } else {
            self.tracks.insert(0, current);
            self.position = Some(0);
        }
    }

    /// Syncs the queue when starting playback of `key`:
    /// - Audio document (`kind == "audio"`): collects all playable audio
    ///   documents in `history` in listed order and sets `key` as current.
    /// - Voice message (`kind == "voice"`): clears the music queue so voice
    ///   notes keep their own separate behavior.
    /// - Key not in the currently open `history` (e.g. stepping from the
    ///   mini-player while viewing another chat): leaves the existing queue
    ///   intact.
    pub fn sync_chat(
        &mut self,
        key: (i64, i32),
        history: &[MessageRow],
        cache_root: Option<&Path>,
    ) {
        let Some(row) = history.iter().find(|row| (row.peer_id, row.id) == key) else {
            return;
        };
        if row.kind != "audio" {
            self.clear();
            return;
        }
        let mut tracks = Vec::new();
        for item in history {
            if item.kind != "audio" || !item.playable {
                continue;
            }
            let item_key = (item.peer_id, item.id);
            if item_key != key && audio_file_path(cache_root, item_key).is_none() {
                continue;
            }
            tracks.push(Track::new(item.peer_id, item.id));
            let (title, performer) = split_track_metadata(&item.track, &item.file_name);
            self.meta.insert(
                item_key,
                TrackMeta {
                    title,
                    performer,
                    duration: item.duration,
                    accent_id: item.sender_id.unwrap_or(item.peer_id),
                },
            );
        }
        self.start(Track::new(key.0, key.1), tracks);
    }

    pub fn current(&self) -> Option<Track> {
        self.tracks.get(self.position?).copied()
    }

    /// The 1-based queue spot of `key`, when it is the current track.
    pub fn state(&self, key: (i64, i32)) -> Option<(usize, usize)> {
        self.current()
            .filter(|track| track.key() == key)
            .map(|_| (self.position.unwrap_or(0) + 1, self.tracks.len()))
    }

    pub fn meta(&self, key: (i64, i32)) -> Option<&TrackMeta> {
        self.meta.get(&key)
    }

    pub fn duration(&self, key: (i64, i32)) -> Option<f64> {
        self.meta
            .get(&key)
            .map(|meta| f64::from(meta.duration.max(0)))
            .filter(|duration| *duration > 0.0)
    }

    /// Auto-advance on finish: moves to the next track only when `key` is
    /// the one that just ended.
    pub fn advance_if_current(&mut self, key: (i64, i32)) -> Option<Track> {
        self.state(key)?;
        self.next()
    }

    /// Steps forward (`delta > 0`) or backward (`delta < 0`).
    pub fn step(&mut self, delta: i32) -> Option<Track> {
        if delta > 0 {
            self.next()
        } else if delta < 0 {
            self.previous()
        } else {
            None
        }
    }

    /// Steps forward; `None` at the end of the queue.
    pub fn next(&mut self) -> Option<Track> {
        let position = self.position?;
        let track = self.tracks.get(position + 1).copied()?;
        self.position = Some(position + 1);
        Some(track)
    }

    /// Steps back; `None` at the first track.
    pub fn previous(&mut self) -> Option<Track> {
        let position = self.position?;
        let track = position
            .checked_sub(1)
            .and_then(|index| self.tracks.get(index))
            .copied()?;
        self.position = Some(position - 1);
        Some(track)
    }

    pub fn clear(&mut self) {
        self.tracks.clear();
        self.position = None;
        self.meta.clear();
        self.playing_visible = false;
    }

    /// Updates whether the currently playing music message is visible in the
    /// open chat's viewport, requesting a repaint when visibility changes so
    /// the docked mini-player appears or hides cleanly.
    pub fn update_visibility(
        &mut self,
        ctx: &Context,
        playing: Option<(i64, i32)>,
        visible_rows: &[MessageRow],
    ) {
        let visible = playing.is_some_and(|key| {
            self.state(key).is_some()
                && visible_rows.iter().any(|row| (row.peer_id, row.id) == key)
        });
        if self.playing_visible != visible {
            self.playing_visible = visible;
            ctx.request_repaint();
        }
    }

    pub fn should_show_mini_player(&self, playing: Option<(i64, i32)>) -> bool {
        playing.is_some_and(|key| self.state(key).is_some()) && !self.playing_visible
    }
}

/// Interactive step buttons painted inside an active music bubble.
pub fn step_controls(
    ui: &mut Ui,
    key: (i64, i32),
    output: &crate::bubble::PaintOutput,
) -> Option<i32> {
    if output.audio_prev_rect.is_some_and(|rect| {
        ui.interact(rect, ui.scope_id().with((key, "audio-prev")), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Faixa anterior")
            .clicked()
    }) {
        return Some(-1);
    }
    if output.audio_next_rect.is_some_and(|rect| {
        ui.interact(rect, ui.scope_id().with((key, "audio-next")), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Próxima faixa")
            .clicked()
    }) {
        return Some(1);
    }
    None
}

/// Actions emitted by the docked music mini-player bar.
pub enum MiniPlayerAction {
    Toggle((i64, i32)),
    Step(i32),
    Seek((i64, i32), f64),
    Jump((i64, i32)),
    Close,
    /// Visual v2 top player: new playback speed / volume (0.0..=1.0).
    Speed(f64),
    Volume(f32),
}

/// Visual v2 shows the top player whenever playback is active (playing or
/// paused, not closed), regardless of scroll; Classic keeps the docked
/// mini-player that only appears once the playing bubble scrolls away.
pub fn top_player_visible(is_v2: bool, active: bool, classic_mini_player: bool) -> bool {
    active && (is_v2 || classic_mini_player)
}

const TOP_PLAYER_HEIGHT: f32 = 48.0;

/// Telegram Web A style AudioPlayer pill, laid out in normal flow right below
/// the v2 header (same column width, `PINNED_GAP` above) so the history below
/// naturally starts under it.
#[allow(clippy::too_many_arguments)]
pub fn show_top_player_v2(
    ui: &mut Ui,
    key: (i64, i32),
    player: &Playback,
    title: &str,
    subtitle: &str,
    fallback_duration: f64,
    queue: Option<(usize, usize)>,
    speed: f64,
) -> Option<MiniPlayerAction> {
    let colors = theme::current(ui.ctx()).colors;
    let v2 = crate::visual_v2::WebV2Metrics::from_theme(&theme::current(ui.ctx()));
    let gap = crate::visual_v2::WebV2Metrics::PINNED_GAP;
    let (band, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), gap + TOP_PLAYER_HEIGHT),
        egui::Sense::hover(),
    );
    let col = crate::visual_v2::v2_chat_column_rect(band, &v2);
    let rect = Rect::from_min_size(
        pos2(col.left(), band.top() + gap),
        vec2(col.width(), TOP_PLAYER_HEIGHT),
    );
    let radius = v2.pinned_radius.round() as u8;
    crate::visual_v2::soft_shadow_rect(ui.painter(), rect, radius, 32, 8.0, 1.0);
    crate::visual_v2::paint_glass(ui.painter(), rect, v2.pinned_radius);

    let mut action = None;
    let is_playing = !player.is_paused();
    let duration = {
        let live = player.duration();
        if live > 0.0 { live } else { fallback_duration }
    };
    let position = player.position().clamp(0.0, duration.max(0.0));
    let cy = rect.center().y;
    let mut left = rect.left() + 10.0;

    if let Some((pos, total)) = queue.filter(|(_, total)| *total > 1) {
        let r = Rect::from_center_size(pos2(left + 13.0, cy), vec2(26.0, 26.0));
        let resp = icons::button(
            ui, r, "top-player-prev", icons::Icon::SkipPrevious, colors.menu_icon_fg,
            colors.window_fg, colors.dialogs_bg_over, None, pos > 1,
        );
        if resp.on_hover_text("Faixa anterior").clicked() {
            action = Some(MiniPlayerAction::Step(-1));
        }
        left += 28.0;
        let _ = total;
    }
    let play = Rect::from_center_size(pos2(left + 16.0, cy), vec2(32.0, 32.0));
    let play_resp = ui.interact(play, ui.scope_id().with("top-player-toggle"), Sense::click());
    ui.painter().circle_filled(
        play.center(),
        16.0,
        if play_resp.hovered() { colors.window_active_text_fg } else { colors.window_bg_active },
    );
    icons::draw(
        ui.painter(),
        play.center(),
        if is_playing { icons::Icon::Pause } else { icons::Icon::Play },
        14.0,
        Color32::WHITE,
    );
    if play_resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if is_playing { "Pausar" } else { "Reproduzir" })
        .clicked()
    {
        action = Some(MiniPlayerAction::Toggle(key));
    }
    left += 36.0;
    if let Some((pos, total)) = queue.filter(|(_, total)| *total > 1) {
        let r = Rect::from_center_size(pos2(left + 13.0, cy), vec2(26.0, 26.0));
        let resp = icons::button(
            ui, r, "top-player-next", icons::Icon::SkipNext, colors.menu_icon_fg,
            colors.window_fg, colors.dialogs_bg_over, None, pos < total,
        );
        if resp.on_hover_text("Próxima faixa").clicked() {
            action = Some(MiniPlayerAction::Step(1));
        }
        left += 28.0;
    }

    // Right cluster, laid out right to left: close, speed (voice), volume, time.
    let close = Rect::from_center_size(pos2(rect.right() - 22.0, cy), vec2(28.0, 28.0));
    let resp = icons::button(
        ui, close, "top-player-close", icons::Icon::Close, colors.menu_icon_fg,
        colors.window_fg, colors.dialogs_bg_over, None, true,
    );
    if resp.on_hover_text("Fechar player").clicked() {
        action = Some(MiniPlayerAction::Close);
    }
    let mut right = close.left() - 4.0;

    if queue.is_none() {
        let r = Rect::from_center_size(pos2(right - 20.0, cy), vec2(40.0, 24.0));
        let resp = ui
            .interact(r, ui.scope_id().with("top-player-speed"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Velocidade");
        if resp.hovered() {
            ui.painter().rect_filled(r, 12.0, colors.dialogs_bg_over);
        }
        ui.painter().text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            format!("{speed}×"),
            appearance::themed_font(ui.ctx(), appearance::STYLE_CAPTION),
            colors.window_fg,
        );
        if resp.clicked() {
            let next = [1.0, 1.5, 2.0]
                .into_iter()
                .find(|rate| *rate > speed + f64::EPSILON)
                .unwrap_or(1.0);
            action = Some(MiniPlayerAction::Speed(next));
        }
        right = r.left() - 4.0;
    }

    let volume = player.volume();
    let icon = Rect::from_center_size(pos2(right - 14.0, cy), vec2(28.0, 28.0));
    let slider = Rect::from_min_size(pos2(icon.left() - 68.0, cy - 9.0), vec2(64.0, 18.0));
    let hover_zone = Rect::from_min_max(slider.min, icon.max);
    let resp = icons::button(
        ui,
        icon,
        "top-player-volume",
        if volume <= 0.0 { icons::Icon::VolumeMuted } else { icons::Icon::Volume },
        colors.menu_icon_fg,
        colors.window_fg,
        colors.dialogs_bg_over,
        None,
        true,
    );
    if resp.on_hover_text("Volume").clicked() {
        action = Some(MiniPlayerAction::Volume(if volume > 0.0 { 0.0 } else { 1.0 }));
    }
    right = icon.left() - 4.0;
    if ui.rect_contains_pointer(hover_zone) {
        let sresp = ui.interact(
            slider,
            ui.scope_id().with("top-player-volume-slider"),
            Sense::click_and_drag(),
        );
        if (sresp.clicked() || sresp.dragged())
            && let Some(pointer) = sresp.interact_pointer_pos()
        {
            let level = ((pointer.x - slider.left()) / slider.width().max(1.0)).clamp(0.0, 1.0);
            action = Some(MiniPlayerAction::Volume(level));
        }
        let rail = Rect::from_center_size(slider.center(), vec2(slider.width(), 4.0));
        ui.painter().rect_filled(rail, 2.0, colors.history_scroll_bar_bg);
        ui.painter().rect_filled(
            Rect::from_min_size(rail.min, vec2(rail.width() * volume, 4.0)),
            2.0,
            colors.window_active_text_fg,
        );
        right = slider.left() - 4.0;
    }

    let time = format!("{} / {}", format_playback_time(position), format_playback_time(duration));
    let galley = ui.painter().layout_no_wrap(
        time,
        appearance::themed_font(ui.ctx(), appearance::STYLE_CAPTION),
        colors.dialogs_text_fg,
    );
    let time_w = galley.size().x;
    ui.painter().galley(
        pos2(right - time_w, cy - galley.size().y * 0.5),
        galley,
        colors.dialogs_text_fg,
    );
    right -= time_w + 10.0;

    let text_left = left + 6.0;
    let text_w = (right - text_left).max(0.0);
    if text_w > 24.0 {
        let text_rect = Rect::from_min_max(
            pos2(text_left, rect.top() + 4.0),
            pos2(right, rect.bottom() - 4.0),
        );
        let jump = ui
            .interact(text_rect, ui.scope_id().with(("top-player-jump", key)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Ir para a mensagem");
        if jump.clicked() {
            action = Some(MiniPlayerAction::Jump(key));
        }
        for (text, y, style, color) in [
            (title, rect.top() + 7.0, appearance::STYLE_BODY_STRONG, colors.window_fg),
            (subtitle, rect.top() + 26.0, appearance::STYLE_CAPTION, colors.dialogs_text_fg),
        ] {
            let mut job = egui::text::LayoutJob::simple(
                text.to_owned(),
                appearance::themed_font(ui.ctx(), style),
                color,
                text_w,
            );
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            let galley = ui.painter().layout_job(job);
            ui.painter()
                .with_clip_rect(text_rect)
                .galley(pos2(text_left, y), galley, color);
        }
    }
    action
}

fn format_playback_time(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

/// Renders the tdesktop-style mini-player bar docked at the bottom of the
/// history area while a queued audio track is active and scrolled out of view.
pub fn show_mini_player(
    ui: &mut Ui,
    queue: &MusicQueue,
    playing: Option<((i64, i32), &Playback)>,
    cover: Option<&TextureHandle>,
) -> Option<MiniPlayerAction> {
    let (key, player) = playing?;
    if !queue.should_show_mini_player(Some(key)) {
        return None;
    }
    let (pos, total) = queue.state(key)?;
    let meta = queue.meta(key);
    let title = meta.map_or("Áudio", |meta| meta.title.as_str());
    let performer = meta.map_or("", |meta| meta.performer.as_str());
    let accent_id = meta.map_or(key.0, |meta| meta.accent_id);
    let fallback_duration = meta.map_or(0.0, |meta| f64::from(meta.duration.max(0)));
    let duration = {
        let live = player.duration();
        if live > 0.0 { live } else { fallback_duration }
    };
    let position = player.position().clamp(0.0, duration.max(0.0));
    let fraction = if duration > 0.0 {
        (position / duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let is_playing = !player.is_paused();

    let current_theme = theme::current(ui.ctx());
    let colors = current_theme.colors;
    let accent = appearance::peer_name_color(&colors, accent_id);
    let mut action = None;

    const BAR_HEIGHT: f32 = 50.0;
    const PROGRESS_H: f32 = 3.0;
    const COVER: f32 = 34.0;

    egui::Panel::bottom("music-mini-player")
        .exact_size(BAR_HEIGHT)
        .frame(egui::Frame::NONE.fill(colors.window_bg))
        .show(ui, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter();

            // Subtle top/bottom dividers and full-width progress bar along the top edge.
            painter.hline(
                rect.x_range(),
                rect.top() + 0.5,
                egui::Stroke::new(1.0, colors.border),
            );
            painter.hline(
                rect.x_range(),
                rect.bottom() - 0.5,
                egui::Stroke::new(1.0, colors.border),
            );
            let bar_rect =
                Rect::from_min_size(rect.left_top(), vec2(rect.width(), PROGRESS_H));
            painter.rect_filled(bar_rect, 0.0, colors.msg_waveform_in_inactive_fg);
            if fraction > 0.0 {
                painter.rect_filled(
                    Rect::from_min_size(
                        bar_rect.min,
                        vec2(bar_rect.width() * fraction, PROGRESS_H),
                    ),
                    0.0,
                    colors.window_active_text_fg,
                );
            }
            let seek_hit = Rect::from_min_size(rect.left_top(), vec2(rect.width(), 10.0));
            let seek_resp = ui.interact(
                seek_hit,
                ui.scope_id().with(("mini-player-seek", key)),
                Sense::click_and_drag(),
            );
            if (seek_resp.clicked() || seek_resp.dragged())
                && let Some(pointer) = seek_resp.interact_pointer_pos()
            {
                let target =
                    ((pointer.x - bar_rect.left()) / bar_rect.width().max(1.0)).clamp(0.0, 1.0);
                action = Some(MiniPlayerAction::Seek(key, f64::from(target)));
            }

            let center_y = rect.top() + PROGRESS_H + (BAR_HEIGHT - PROGRESS_H) * 0.5;
            let mut left_x = rect.left() + 12.0;

            // Cover art thumbnail (or peer-color fallback tile).
            let cover_rect = Rect::from_center_size(
                pos2(left_x + COVER * 0.5, center_y),
                vec2(COVER, COVER),
            );
            match cover {
                Some(texture) => {
                    let size = texture.size_vec2();
                    let scale = (cover_rect.width() / size.x).max(cover_rect.height() / size.y);
                    let visible = cover_rect.size() / (size * scale);
                    let uv = Rect::from_center_size(pos2(0.5, 0.5), visible);
                    egui::Image::new((texture.id(), cover_rect.size()))
                        .uv(uv)
                        .corner_radius(6.0)
                        .paint_at(ui, cover_rect);
                }
                None => {
                    ui.painter()
                        .rect_filled(cover_rect, 6.0, accent.gamma_multiply(0.55));
                    icons::draw(
                        ui.painter(),
                        cover_rect.center(),
                        icons::Icon::Audio,
                        16.0,
                        Color32::WHITE,
                    );
                }
            }
            left_x += COVER + 8.0;

            // Previous / Play-Pause / Next controls.
            if total > 1 {
                let prev_rect =
                    Rect::from_center_size(pos2(left_x + 13.0, center_y), vec2(26.0, 26.0));
                let prev_resp = icons::button(
                    ui,
                    prev_rect,
                    "mini-player-prev",
                    icons::Icon::SkipPrevious,
                    colors.menu_icon_fg,
                    colors.window_fg,
                    colors.dialogs_bg_over,
                    None,
                    pos > 1,
                );
                if prev_resp.on_hover_text("Faixa anterior").clicked() {
                    action = Some(MiniPlayerAction::Step(-1));
                }
                left_x += 28.0;
            }

            let play_rect =
                Rect::from_center_size(pos2(left_x + 15.0, center_y), vec2(30.0, 30.0));
            let play_resp = ui.interact(
                play_rect,
                ui.scope_id().with("mini-player-toggle"),
                Sense::click(),
            );
            ui.painter().circle_filled(
                play_rect.center(),
                15.0,
                if play_resp.hovered() {
                    colors.window_active_text_fg
                } else {
                    colors.window_bg_active
                },
            );
            icons::draw(
                ui.painter(),
                play_rect.center(),
                if is_playing {
                    icons::Icon::Pause
                } else {
                    icons::Icon::Play
                },
                14.0,
                Color32::WHITE,
            );
            if play_resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(if is_playing { "Pausar" } else { "Reproduzir" })
                .clicked()
            {
                action = Some(MiniPlayerAction::Toggle(key));
            }
            left_x += 34.0;

            if total > 1 {
                let next_rect =
                    Rect::from_center_size(pos2(left_x + 13.0, center_y), vec2(26.0, 26.0));
                let next_resp = icons::button(
                    ui,
                    next_rect,
                    "mini-player-next",
                    icons::Icon::SkipNext,
                    colors.menu_icon_fg,
                    colors.window_fg,
                    colors.dialogs_bg_over,
                    None,
                    pos < total,
                );
                if next_resp.on_hover_text("Próxima faixa").clicked() {
                    action = Some(MiniPlayerAction::Step(1));
                }
                left_x += 28.0;
            }

            // Right cluster: Close button + subtle queue position indicator.
            let close_rect = Rect::from_center_size(
                pos2(rect.right() - 24.0, center_y),
                vec2(28.0, 28.0),
            );
            let close_resp = icons::button(
                ui,
                close_rect,
                "mini-player-close",
                icons::Icon::Close,
                colors.menu_icon_fg,
                colors.window_fg,
                colors.dialogs_bg_over,
                None,
                true,
            );
            if close_resp.on_hover_text("Fechar player").clicked() {
                action = Some(MiniPlayerAction::Close);
            }
            let mut right_x = close_rect.left() - 8.0;

            if total > 1 {
                let badge = format!("{pos}/{total}");
                let galley = ui.painter().layout_no_wrap(
                    badge,
                    appearance::themed_font(ui.ctx(), appearance::STYLE_CAPTION),
                    colors.dialogs_text_fg,
                );
                let badge_w = galley.size().x;
                ui.painter().galley(
                    pos2(right_x - badge_w, center_y - galley.size().y * 0.5),
                    galley,
                    colors.dialogs_text_fg,
                );
                right_x -= badge_w + 12.0;
            }

            // Middle: track title + performer/time (clicking jumps to message).
            let text_left = left_x + 8.0;
            let text_width = (right_x - text_left).max(0.0);
            if text_width > 24.0 {
                let text_rect = Rect::from_min_max(
                    pos2(text_left, rect.top() + PROGRESS_H + 3.0),
                    pos2(right_x, rect.bottom() - 3.0),
                );
                let jump_resp = ui.interact(
                    text_rect,
                    ui.scope_id().with(("mini-player-jump", key)),
                    Sense::click(),
                );
                if jump_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Ir para a mensagem")
                    .clicked()
                {
                    action = Some(MiniPlayerAction::Jump(key));
                }

                let mut title_job = egui::text::LayoutJob::simple(
                    title.to_owned(),
                    appearance::themed_font(ui.ctx(), appearance::STYLE_BODY_STRONG),
                    colors.window_fg,
                    text_width,
                );
                title_job.wrap.max_rows = 1;
                title_job.wrap.break_anywhere = true;
                let title_galley = ui.painter().layout_job(title_job);
                ui.painter()
                    .with_clip_rect(text_rect)
                    .galley(pos2(text_left, rect.top() + 8.0), title_galley, colors.window_fg);

                let time_label = format!(
                    "{} / {}",
                    format_playback_time(position),
                    format_playback_time(duration)
                );
                let subtitle = if performer.is_empty() {
                    time_label
                } else {
                    format!("{performer} · {time_label}")
                };
                let mut sub_job = egui::text::LayoutJob::simple(
                    subtitle,
                    appearance::themed_font(ui.ctx(), appearance::STYLE_CAPTION),
                    colors.dialogs_text_fg,
                    text_width,
                );
                sub_job.wrap.max_rows = 1;
                sub_job.wrap.break_anywhere = true;
                let sub_galley = ui.painter().layout_job(sub_job);
                ui.painter().with_clip_rect(text_rect).galley(
                    pos2(text_left, rect.top() + 27.0),
                    sub_galley,
                    colors.dialogs_text_fg,
                );
            }
        });

    action
}

/// Enriches the `--fixture-audio-playback` chat with a multi-track music queue
/// (one with album cover art, two with peer-color fallback tiles) alongside the
/// separate voice message. Setting `RUSTGRAM_MUSIC_FIXTURE=mini-player` appends
/// conversation messages below the tracks so the playing track starts scrolled
/// out of view with the mini-player docked at the bottom.
pub fn enhance_audio_fixture(history: &mut Vec<MessageRow>, audio_sample_len: usize) {
    let Some(base) = history.iter().find(|row| row.kind == "audio").cloned() else {
        return;
    };
    let peer = base.peer_id;
    let base_date = base.date;
    if let Some(first_audio) = history.iter_mut().find(|row| row.kind == "audio") {
        first_audio.text.clear();
        first_audio.file_name = "clair-de-lune.wav".into();
        first_audio.track = "Claude Debussy — Clair de Lune".into();
        first_audio.duration = 4;
        first_audio.file_size = audio_sample_len as i64;
        first_audio.playable = true;
    }

    let mut second = base.clone();
    second.id = 3;
    second.date = base_date + 45;
    second.text.clear();
    second.file_name = "gymnopedie.wav".into();
    second.track = "Erik Satie — Gymnopédie No. 1".into();
    second.image_w = 320;
    second.image_h = 320;
    second.duration = 4;
    second.file_size = audio_sample_len as i64;
    second.playable = true;
    history.push(second);

    let mut third = base;
    third.id = 4;
    third.date = base_date + 90;
    third.outgoing = true;
    third.sender_id = Some(-71);
    third.sender_name = "Você".into();
    third.text.clear();
    third.file_name = "pavane.wav".into();
    third.track = "Maurice Ravel — Pavane".into();
    third.image_w = 0;
    third.image_h = 0;
    third.duration = 4;
    third.file_size = audio_sample_len as i64;
    third.playable = true;
    history.push(third);

    if std::env::var("RUSTGRAM_MUSIC_FIXTURE").ok().as_deref() == Some("mini-player") {
        let lines = [
            "Curti bastante essa seleção para trabalhar hoje.",
            "A transição entre Debussy e Satie ficou bem suave.",
            "Vou deixar tocando em segundo plano enquanto reviso as notas.",
            "Se puder, manda também a gravação ao vivo da última sessão.",
            "Combinado! Já separei os arquivos aqui na pasta do estúdio.",
            "O timbre do piano nessa faixa 2 está ótimo.",
            "Testando o player recolhido enquanto leio o resto da conversa.",
            "Perfeito — dá para pausar, trocar de faixa e voltar para a mensagem.",
            "Mais tarde a gente fecha a playlist da semana.",
            "Fechado, vou continuar acompanhando por aqui.",
            "Ainda tenho duas faixas de piano para adicionar depois do almoço.",
            "Se quiser ouvir em 1.5x também funciona direto no card.",
            "Legal que as mensagens de voz continuam separadas da fila de músicas.",
            "Exatamente, voz nunca entra na playlist automática.",
            "Vou subir as capas das próximas faixas assim que terminar o corte.",
            "Ótimo, já vi a miniatura quadrada no card da segunda faixa.",
            "E quando não tem capa ele usa o bloco colorido com o ícone de música.",
            "Tudo certo então, seguimos com essa fila!",
        ];
        for (offset, text) in lines.iter().enumerate() {
            let mut row = history[0].clone();
            row.id = 5 + offset as i32;
            row.peer_id = peer;
            row.date = base_date + 150 + (offset as i64) * 35;
            row.kind = "text".into();
            row.text = (*text).into();
            row.outgoing = offset % 2 == 1;
            row.sender_id = Some(if row.outgoing { -71 } else { -84 });
            row.sender_name = if row.outgoing { "Você" } else { "Marina" }.into();
            row.file_name.clear();
            row.track.clear();
            row.waveform.clear();
            row.file_size = 0;
            row.playable = false;
            row.duration = 0;
            row.image_w = 0;
            row.image_h = 0;
            history.push(row);
        }
    }
}

/// Writes the bundled WAV sample for every playable audio/voice row in the
/// audio playback fixture.
pub fn seed_audio_fixture_files(files_dir: &Path, audio_sample: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(files_dir)?;
    for id in 1..=4 {
        std::fs::write(files_dir.join(format!("-82_{id}.wav")), audio_sample)?;
    }
    Ok(())
}

/// Loads the fixture album cover art texture and optionally starts track 2
/// (`(-82, 3)`) when `RUSTGRAM_MUSIC_FIXTURE` is set (`"bubble"` or
/// `"mini-player"`) for deterministic visual inspection.
pub fn finish_audio_fixture(
    ctx: &Context,
    history: &[MessageRow],
    cache_root: Option<&Path>,
    audio_speed: f64,
    music_queue: &mut MusicQueue,
    audio_playing: &mut Option<((i64, i32), Playback)>,
) -> Option<((i64, i32), TextureHandle)> {
    let cover = image::load_from_memory(crate::JPEG).ok().map(|img| {
        let texture = ctx.load_texture(
            "capa do álbum sintético",
            color_image(img.to_rgba8()),
            TextureOptions::LINEAR,
        );
        ((-82, 3), texture)
    });
    let mode = std::env::var("RUSTGRAM_MUSIC_FIXTURE").ok();
    if matches!(mode.as_deref(), Some("bubble" | "mini-player")) {
        let key = (-82, 3);
        music_queue.sync_chat(key, history, cache_root);
        if let Some(path) = audio_file_path(cache_root, key)
            && let Ok(mut player) = Playback::open_audio(path, 0.0)
        {
            player.set_rate(audio_speed);
            player.set_muted(true);
            *audio_playing = Some((key, player));
        }
    }
    cover
}

enum Source {
    Gif {
        frames: GifFrames,
        next: Instant,
        index: usize,
    },
    GifStream {
        path: PathBuf,
        worker: Option<Arc<GifStreamWorker>>,
    },
    Video(Box<dyn video::Player>),
    Audio(Box<dyn video::Player>),
    AudioOutput(crate::audio_output::Engine),
}

impl Playback {
    pub fn open(clip: Clip, muted: bool) -> Result<Self, String> {
        Self::open_with_looping(clip, muted, false)
    }

    /// Opens an inline clip, optionally looping video files that Telegram
    /// labels as GIFs (those are commonly MP4s). Actual GIF files always loop.
    pub fn open_with_looping(
        clip: Clip,
        muted: bool,
        looped: bool,
    ) -> Result<Self, String> {
        Self::open_sized(clip, muted, looped, 2560, 1440)
    }

    /// Opens a small, silent looping clip for inline GIF autoplay.
    pub fn open_inline_gif(clip: Clip) -> Result<Self, String> {
        Self::open_sized(clip, true, true, 640, 640)
    }

    fn open_sized(
        clip: Clip,
        muted: bool,
        looped: bool,
        max_width: u32,
        max_height: u32,
    ) -> Result<Self, String> {
        let source = match clip {
            Clip::Gif(frames) => Source::Gif {
                frames,
                next: Instant::now(),
                index: 0,
            },
            Clip::GifStream(path) => Source::GifStream { path, worker: None },
            Clip::Video(path) => Source::Video(video::open(
                Path::new(&path),
                video::Options {
                    autoplay: true,
                    looped,
                    muted,
                    max_width,
                    max_height,
                    audio_only: false,
                },
            )?),
        };
        Ok(Self {
            source,
            texture: None,
            rate: 1.0,
            gif_paused: false,
            muted,
            volume: 1.0,
            _source_file: None,
        })
    }

    /// Opens a local audio file through the same GStreamer playbin backend
    /// used for video. Audio stays audible and has no video frame surface.
    pub fn open_audio(path: PathBuf, start: f64) -> Result<Self, String> {
        let mut cached = std::fs::File::open(&path).map_err(|error| error.to_string())?;
        let mut marker = [0; 4];
        let sealed = cached.read_exact(&mut marker).is_ok() && &marker == b"OXM1";
        let source_file = if sealed {
            let bytes = rustgram_core::vault::read_media(Path::new(&path))
                .map_err(|error| error.to_string())?;
            let extension = path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("wav");
            let mut temp = tempfile::Builder::new()
                .suffix(&format!(".{extension}"))
                .tempfile()
                .map_err(|error| error.to_string())?;
            temp.write_all(&bytes).map_err(|error| error.to_string())?;
            Some(temp)
        } else {
            None
        };
        let playback_path = source_file
            .as_ref()
            .map_or(path.as_path(), tempfile::NamedTempFile::path);
        #[cfg(not(target_os = "windows"))]
        let mut player = video::open(
            playback_path,
            video::Options {
                autoplay: true,
                looped: false,
                muted: false,
                max_width: 2,
                max_height: 2,
                audio_only: true,
            },
        )?;
        #[cfg(not(target_os = "windows"))]
        if start > 0.0 {
            player.seek(start);
        }
        #[cfg(target_os = "windows")]
        let player = crate::audio_output::Engine::start(playback_path.to_owned(), start, false);
        Ok(Self {
            #[cfg(not(target_os = "windows"))]
            source: Source::Audio(player),
            #[cfg(target_os = "windows")]
            source: Source::AudioOutput(player),
            texture: None,
            rate: 1.0,
            gif_paused: false,
            muted: false,
            volume: 1.0,
            _source_file: source_file,
        })
    }

    pub fn is_paused(&self) -> bool {
        match &self.source {
            Source::Gif { .. } | Source::GifStream { .. } => self.gif_paused,
            Source::Video(player) | Source::Audio(player) => player.is_paused(),
            Source::AudioOutput(player) => player.is_paused(),
        }
    }

    /// Sets the paused state idempotently (no-op if already in `paused`).
    pub fn set_paused(&mut self, paused: bool) {
        if self.is_paused() != paused {
            self.toggle();
        }
    }

    pub fn toggle(&mut self) {
        match &mut self.source {
            Source::Gif { next, .. } => {
                self.gif_paused = !self.gif_paused;
                *next = Instant::now();
            }
            Source::GifStream { worker, .. } => {
                self.gif_paused = !self.gif_paused;
                if let Some(worker) = worker {
                    worker.paused.store(self.gif_paused, Ordering::Relaxed);
                }
            }
            Source::Video(player) | Source::Audio(player) => {
                if player.is_paused() {
                    player.play();
                } else {
                    player.pause();
                }
            }
            Source::AudioOutput(player) => player.set_paused(!player.is_paused()),
        }
    }

    /// Seeks to the start and plays (loop / replay after the end).
    pub fn restart(&mut self) {
        if let Source::Video(player) | Source::Audio(player) = &mut self.source {
            player.seek(0.0);
            player.play();
        } else if let Source::AudioOutput(player) = &mut self.source {
            player.seek(0.0);
            player.set_paused(false);
        }
    }

    pub fn position(&self) -> f64 {
        match &self.source {
            Source::Gif { .. } | Source::GifStream { .. } => 0.0,
            Source::Video(player) | Source::Audio(player) => player.position(),
            Source::AudioOutput(player) => player.position(),
        }
    }

    pub fn duration(&self) -> f64 {
        match &self.source {
            Source::Gif { .. } | Source::GifStream { .. } => 0.0,
            Source::Video(player) | Source::Audio(player) => player.duration(),
            Source::AudioOutput(player) => player.duration(),
        }
    }

    pub fn seek(&mut self, seconds: f64) {
        if let Source::Video(player) | Source::Audio(player) = &mut self.source {
            player.seek(seconds);
        } else if let Source::AudioOutput(player) = &mut self.source {
            player.seek(seconds);
        }
    }

    pub fn set_rate(&mut self, rate: f64) {
        // GStreamer playbin takes up to 4×; tdesktop's voice list tops at 3×.
        let rate = rate.clamp(0.5, 4.0);
        self.rate = rate;
        if let Source::Video(player) | Source::Audio(player) = &mut self.source {
            player.set_rate(rate);
        } else if let Source::AudioOutput(player) = &mut self.source {
            player.set_rate(rate);
        }
    }

    /// Muting silences the player without losing the level.
    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        self.set_volume(self.volume);
    }

    pub fn volume(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume }
    }

    /// 0.0..=1.0.
    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        if let Source::Video(player) | Source::Audio(player) = &mut self.source {
            player.set_muted(self.muted);
            player.set_volume(self.volume);
        } else if let Source::AudioOutput(player) = &mut self.source {
            player.set_volume(if self.muted { 0.0 } else { self.volume });
        }
    }

    pub fn ended(&self) -> bool {
        match &self.source {
            Source::Video(player) | Source::Audio(player) => player.ended(),
            Source::AudioOutput(player) => player.finished(),
            Source::Gif { .. } | Source::GifStream { .. } => false,
        }
    }

    pub fn tick(&mut self, ctx: &Context) -> Result<(), String> {
        self.tick_with_visual(ctx, true)
    }

    /// Advances playback state. When `visual_active` is false (e.g. window is
    /// minimized or hidden to tray), audio playback stays uninterrupted without
    /// scheduling visual progress-bar repaints, and visual-only GIF/video frame
    /// pumping pauses without requesting repaints.
    pub fn tick_with_visual(&mut self, ctx: &Context, visual_active: bool) -> Result<(), String> {
        let image = match &mut self.source {
            Source::Gif {
                frames,
                next,
                index,
            } => {
                if self.gif_paused || !visual_active {
                    return Ok(());
                }
                let now = Instant::now();
                if now < *next {
                    ctx.request_repaint_after(*next - now);
                    return Ok(());
                }
                let (image, delay) = &frames[*index];
                *next = now + *delay;
                *index = (*index + 1) % frames.len();
                ctx.request_repaint_after(*delay);
                Some(egui::ImageData::Color(image.clone()))
            }
            Source::GifStream { path, worker } => {
                if !visual_active {
                    if let Some(worker) = worker {
                        worker.paused.store(true, Ordering::Relaxed);
                    }
                    return Ok(());
                }
                if worker.is_none() {
                    let started = Arc::new(GifStreamWorker {
                        stop: AtomicBool::new(false),
                        paused: AtomicBool::new(self.gif_paused),
                        frames: Mutex::new(VecDeque::with_capacity(GIF_STREAM_RING)),
                        error: Mutex::new(None),
                    });
                    let thread_worker = started.clone();
                    let thread_path = path.clone();
                    let thread_ctx = ctx.clone();
                    std::thread::Builder::new()
                        .name("gif-playback".into())
                        .spawn(move || {
                            run_gif_stream(thread_path, thread_ctx, thread_worker)
                        })
                        .map_err(|error| error.to_string())?;
                    *worker = Some(started);
                }
                let worker = worker.as_ref().expect("GIF worker initialized");
                worker.paused.store(self.gif_paused, Ordering::Relaxed);
                if let Some(error) = worker.error.lock().unwrap().take() {
                    return Err(error);
                }
                if self.gif_paused {
                    return Ok(());
                }
                ctx.request_repaint_after(Duration::from_millis(33));
                let mut frames = worker.frames.lock().unwrap();
                let frame = frames.pop_back();
                for discarded in frames.drain(..) {
                    release_gif_stream_bytes(discarded.bytes);
                }
                frame.map(|frame| {
                    release_gif_stream_bytes(frame.bytes);
                    egui::ImageData::Color(frame.image)
                })
            }
            Source::Video(player) => {
                if let Some(error) = player.error() {
                    return Err(error);
                }
                if !visual_active {
                    return Ok(());
                }
                let frame = player.frame();
                if !player.is_paused() && !player.ended() {
                    ctx.request_repaint_after(Duration::from_millis(33));
                }
                frame.map(|frame| {
                    ColorImage::from_rgba_unmultiplied(
                        [frame.width as usize, frame.height as usize],
                        &frame.rgba,
                    ).into()
                })
            }
            Source::Audio(player) => {
                if let Some(error) = player.error() {
                    return Err(error);
                }
                if visual_active && !player.is_paused() && !player.ended() {
                    ctx.request_repaint_after(Duration::from_millis(80));
                }
                None
            }
            Source::AudioOutput(player) => {
                if player.failed() {
                    return Err("Não foi possível reproduzir o áudio.".into());
                }
                if visual_active && !player.is_paused() && !player.finished() {
                    ctx.request_repaint_after(Duration::from_millis(80));
                }
                None
            }
        };
        if let Some(image) = image {
            if let Some(texture) = &mut self.texture {
                texture.set(image, TextureOptions::LINEAR);
            } else {
                self.texture = Some(ctx.load_texture("mídia da conversa", image, TextureOptions::LINEAR));
            }
        }
        Ok(())
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        if let Source::GifStream { worker: Some(worker), .. } = &self.source {
            worker.stop.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn top_player_visibility_rule() {
        use super::top_player_visible;
        // v2: shown whenever active, scroll position irrelevant.
        assert!(top_player_visible(true, true, false));
        assert!(!top_player_visible(true, false, true));
        // Classic: follows the mini-player rule only.
        assert!(!top_player_visible(false, true, false));
        assert!(top_player_visible(false, true, true));
    }

    use super::*;

    /// Serializes the tests that consume the two global GIF decoder slots:
    /// running them in parallel made `prepare` flip to streaming (and the
    /// fairness test's `acquire` fail) nondeterministically.
    fn gif_slot_lock() -> std::sync::MutexGuard<'static, ()> {
        static GIF_SLOT_TESTS: Mutex<()> = Mutex::new(());
        GIF_SLOT_TESTS.lock().unwrap_or_else(|error| error.into_inner())
    }

    #[test]
    fn prepare_streams_oversized_gifs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.gif");
        std::fs::write(&path, vec![0u8; GIF_EAGER_MAX_FILE as usize + 1]).unwrap();
        assert!(matches!(prepare(path), Ok(Clip::GifStream(_))));
    }

    /// A gif downloaded into the `.part` file animates from the partial data
    /// and survives the rename to the final path without a decode error.
    #[test]
    fn gif_stream_plays_from_partial_download() {
        let _slots = gif_slot_lock();
        let full =
            std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/motion.gif"))
                .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("7_8.gif");
        let partial = path.with_extension("part");
        std::fs::write(&partial, &full[..full.len() / 2]).unwrap();
        let worker = Arc::new(GifStreamWorker {
            stop: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            frames: Mutex::new(VecDeque::new()),
            error: Mutex::new(None),
        });
        std::thread::spawn({
            let worker = worker.clone();
            let thread_path = path.clone();
            move || run_gif_stream(thread_path, egui::Context::default(), worker)
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while worker.frames.lock().unwrap().is_empty() {
            assert!(
                Instant::now() < deadline,
                "no frame decoded from the partial gif"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        // The download finishes: the partial file becomes the final one and
        // playback continues on the complete data.
        std::fs::rename(&partial, &path).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(worker.error.lock().unwrap().is_none());
        worker.stop.store(true, Ordering::Relaxed);
        let stopped_by = Instant::now() + Duration::from_secs(5);
        while Arc::strong_count(&worker) > 1 {
            assert!(Instant::now() < stopped_by, "stream worker did not stop");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn sample_row(peer: i64, id: i32, kind: &str, track: &str, playable: bool) -> MessageRow {
        MessageRow {
            id,
            peer_id: peer,
            sender_id: Some(-84),
            sender_name: "Marina".into(),
            sender_photo: None,
            unread_mention: false,
            media_unread: false,
            sender_rank: String::new(),
            date: 1_797_000_000 + i64::from(id),
            text: String::new(),
            kind: kind.into(),
            sticker_emoji: String::new(),
            special_media: None,
            outgoing: false,
            protected: false,
            expires: false,
            edited: false,
            send_state: Default::default(),
            image_w: 0,
            image_h: 0,
            file_name: format!("track-{id}.wav"),
            file_size: 1024,
            playable,
            duration: 120,
            waveform: Vec::new(),
            track: track.into(),
            grouped_id: None,
            reactions: Vec::new(),
            reply_to_id: None,
            comments: 0,
            views: 0,
            forward_from: String::new(),
            forward_id: 0,
            entities: Vec::new(),
            web: None,
            buttons: Vec::new(),
            poll: None,
        }
    }

    #[test]
    fn mini_player_docks_above_composer_panel_inside_central_panel() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("sample.wav");
        std::fs::write(&path, include_bytes!("../fixtures/history-audio.wav")).unwrap();
        let mut playback = Playback::open_audio(path, 0.0).unwrap();
        playback.set_muted(true);

        let mut queue = MusicQueue::default();
        queue.start(Track::new(-82, 3), vec![Track::new(-82, 2), Track::new(-82, 3), Track::new(-82, 4)]);
        queue.meta.insert(
            (-82, 3),
            TrackMeta {
                title: "Gymnopédie No. 1".into(),
                performer: "Erik Satie".into(),
                duration: 4,
                accent_id: -84,
            },
        );
        assert!(queue.should_show_mini_player(Some((-82, 3))));

        let ctx = Context::default();
        let theme = crate::theme::DEFAULT_THEME;
        appearance::apply_theme(&ctx, theme);
        let mut after_composer = Rect::NOTHING;
        let mut after_mini = Rect::NOTHING;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 700.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let _ = egui::Panel::bottom("composer").exact_size(72.0).show(ui, |_ui| {});
                after_composer = ui.available_rect_before_wrap();
                let _ = show_mini_player(ui, &queue, Some(((-82, 3), &playback)), None);
                after_mini = ui.available_rect_before_wrap();
            });
        });
        out.textures_delta.clear();
        assert!(after_mini.bottom() < after_composer.bottom() - 40.0);
    }

    #[test]
    fn opens_real_wav_audio_and_tracks_playback_state() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("sample.wav");
        std::fs::write(&path, include_bytes!("../fixtures/history-audio.wav")).unwrap();
        let mut playback = Playback::open_audio(path, 0.0).unwrap();
        playback.set_muted(true);
        for rate in VOICE_SPEEDS {
            playback.set_rate(rate);
            assert_eq!(playback.rate, rate, "voice speed {rate}× should be accepted");
        }
        assert!(!playback.is_paused());
        assert!(!playback.ended());
        std::thread::sleep(Duration::from_millis(250));
        let ctx = Context::default();
        assert!(playback.tick(&ctx).is_ok());
        assert!(!playback.ended());
        playback.toggle();
        assert!(playback.is_paused());
    }

    /// ponytail-probe: at 2x the reported position must advance about twice
    /// as fast as the clock. DELETE after diagnosis.
    #[test]
    fn probe_position_rate_at_2x() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("sample.wav");
        std::fs::write(&path, include_bytes!("../fixtures/history-audio.wav")).unwrap();
        let mut playback = Playback::open_audio(path, 0.0).unwrap();
        playback.set_muted(true);
        std::thread::sleep(Duration::from_millis(300));
        let ctx = Context::default();
        let _ = playback.tick(&ctx);
        let start = playback.position();
        let wall = std::time::Instant::now();
        playback.set_rate(2.0);
        std::thread::sleep(Duration::from_millis(1200));
        let _ = playback.tick(&ctx);
        let advanced = playback.position() - start;
        let seconds = wall.elapsed().as_secs_f64();
        println!("PROBE advanced={advanced:.2}s over {seconds:.2}s wall");
        // On this machine the test may run without an output device; the
        // assertion only makes sense when something actually played.
        if playback.position() > 0.0 || advanced > 0.0 {
            assert!(advanced > seconds * 1.4, "advanced {advanced} in {seconds}");
        }
    }

    #[test]
    fn gif_cache_evicts_least_recently_used_by_bytes() {
        let mut cache = super::GifCache::default();
        let key = |id| super::GifKey("test.gif".into(), id, std::time::UNIX_EPOCH);
        for id in [1, 2] {
            cache.insert(key(id), vec![].into(), super::GIF_BUDGET / 2);
        }
        assert!(cache.get(&key(1)).is_some());
        cache.insert(key(3), vec![].into(), 1);
        assert!(cache.get(&key(2)).is_none());
        assert!(cache.get(&key(1)).is_some());
        assert!(cache.bytes <= super::GIF_BUDGET);
    }

    #[test]
    fn audio_lookup_ignores_non_audio_files() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("files");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("1_2.mp4"), []).unwrap();
        assert!(super::audio_file_path(Some(root.path()), (1, 2)).is_none());
        let voice = dir.join("1_2.ogg");
        std::fs::write(&voice, []).unwrap();
        assert_eq!(super::audio_file_path(Some(root.path()), (1, 2)), Some(voice));
    }

    #[test]
    fn prepares_real_gif_frames_for_muted_playback() {
        let _slots = gif_slot_lock();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("motion.gif");
        std::fs::write(&path, crate::GIF).unwrap();
        let Clip::Gif(frames) = prepare(path.clone()).unwrap() else {
            panic!("expected decoded GIF frames");
        };
        let Clip::Gif(reopened) = prepare(path.clone()).unwrap() else { panic!() };
        assert!(std::sync::Arc::ptr_eq(&frames, &reopened));
        std::fs::write(&path, b"changed").unwrap();
        assert!(prepare(path).is_err());
        assert!(frames.len() > 1);
        assert!(frames[0].0.pixels != frames[1].0.pixels, "fixture frames should visibly differ");
        assert!(frames.iter().all(|(image, delay)| {
            image.size[0] <= 480 && image.size[1] <= 350 && *delay >= Duration::from_millis(20)
        }));
    }

    fn write_numbered_gif(path: &Path, count: usize, size: (u32, u32)) {
        let file = std::fs::File::create(path).unwrap();
        let frames = (0..count).map(|index| {
            let color = image::Rgba([index as u8, (index >> 8) as u8, 80, 255]);
            let frame = image::RgbaImage::from_pixel(size.0, size.1, color);
            image::Frame::from_parts(
                frame,
                0,
                0,
                image::Delay::from_numer_denom_ms(20, 1),
            )
        });
        image::codecs::gif::GifEncoder::new(file)
            .encode_frames(frames)
            .unwrap();
    }

    #[test]
    fn long_gif_stream_preserves_the_complete_cycle_with_bounded_buffers() {
        let _slots = gif_slot_lock();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("long.gif");
        write_numbered_gif(&path, super::GIF_EAGER_FRAMES + 9, (2, 2));

        let Clip::GifStream(stream_path) = prepare(path).unwrap() else {
            panic!("a long GIF should use the bounded streaming source");
        };
        let mut seen = 0;
        let mut last_red = 0;
        let count = super::decode_gif_pass(&stream_path, |image, _| {
            seen += 1;
            last_red = image.pixels[0].r();
            Ok(())
        })
        .unwrap();

        assert_eq!(count, super::GIF_EAGER_FRAMES + 9);
        assert_eq!(seen, count);
        assert_eq!(last_red, (count - 1) as u8);
        assert_eq!(super::GIF_STREAM_RING, 2);
    }

    #[test]
    fn gif_over_the_decoded_memory_budget_streams_instead_of_truncating() {
        let _slots = gif_slot_lock();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("large.gif");
        write_numbered_gif(&path, 40, (480, 350));

        let Clip::GifStream(stream_path) = prepare(path).unwrap() else {
            panic!("GIFs that exceed the frame budget should stream");
        };
        let count = decode_gif_pass(&stream_path, |_, _| Ok(())).unwrap();
        assert_eq!(count, 40, "the memory budget must not truncate the cycle");
    }

    #[test]
    fn dropping_a_gif_stream_stops_its_worker() {
        let worker = Arc::new(GifStreamWorker {
            stop: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            frames: Mutex::new(VecDeque::new()),
            error: Mutex::new(None),
        });
        let playback = Playback {
            texture: None,
            source: Source::GifStream {
                path: PathBuf::new(),
                worker: Some(worker.clone()),
            },
            rate: 1.0,
            gif_paused: false,
            muted: true,
            volume: 1.0,
            _source_file: None,
        };

        drop(playback);
        assert!(worker.stop.load(Ordering::Relaxed));
    }

    #[test]
    fn gif_stream_buffers_and_decoders_have_global_limits() {
        assert!(reserve_gif_stream_bytes(GIF_STREAM_BUFFER_BUDGET));
        assert!(!reserve_gif_stream_bytes(1));
        release_gif_stream_bytes(GIF_STREAM_BUFFER_BUDGET);
        assert_eq!(GIF_STREAM_BUFFERED_BYTES.load(Ordering::Relaxed), 0);

        assert_eq!(GIF_STREAM_WORKER_LIMIT, 2);
    }

    #[test]
    fn gif_stream_decoder_slots_are_fair_between_visible_workers() {
        let _slots = gif_slot_lock();
        use std::sync::mpsc;

        let first_slot = GifStreamPermit::acquire().expect("first slot should be free");
        let second_slot = GifStreamPermit::acquire().expect("second slot should be free");
        let (sender, receiver) = mpsc::channel();
        let mut workers = Vec::new();
        for index in 0..3 {
            let sender = sender.clone();
            workers.push(std::thread::spawn(move || {
                let stop = AtomicBool::new(false);
                let _permit = GifStreamPermit::acquire_for_worker(&stop).unwrap();
                sender.send(index).unwrap();
            }));
            let expected_waiters = index + 1;
            let deadline = Instant::now() + Duration::from_secs(1);
            loop {
                let (slots, _) = &*GIF_STREAM_SLOTS;
                if slots.lock().unwrap().waiters.len() >= expected_waiters {
                    break;
                }
                assert!(Instant::now() < deadline, "worker did not join the queue");
                std::thread::yield_now();
            }
        }
        drop(sender);
        // Open slots one at a time and verify FIFO progress. Each acquiring
        // worker releases its slot immediately after reporting its turn.
        drop(first_slot);
        assert_eq!(receiver.recv_timeout(Duration::from_secs(1)).unwrap(), 0);
        drop(second_slot);
        assert_eq!(receiver.recv_timeout(Duration::from_secs(1)).unwrap(), 1);
        assert_eq!(receiver.recv_timeout(Duration::from_secs(1)).unwrap(), 2);
        for worker in workers {
            worker.join().unwrap();
        }
    }

    #[test]
    fn gif_playback_advances_frames_and_requests_the_next_repaint() {
        let _slots = gif_slot_lock();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("motion.gif");
        std::fs::write(&path, crate::GIF).unwrap();
        let Clip::Gif(frames) = prepare(path).unwrap() else {
            panic!("expected decoded GIF frames");
        };
        let first_delay = frames[0].1;
        let mut playback = Playback::open(Clip::Gif(frames), true).unwrap();
        let ctx = Context::default();

        let mut first = ctx.run_ui(egui::RawInput::default(), |ui| {
            playback.tick(ui.ctx()).unwrap();
        });
        assert!(first.viewport_output[&egui::ViewportId::ROOT].repaint_delay <= first_delay);
        first.textures_delta.clear();
        let Source::Gif { index, next, .. } = &mut playback.source else {
            panic!("expected GIF playback source");
        };
        assert_eq!(*index, 1);
        *next = Instant::now() - Duration::from_millis(1);

        let mut second = ctx.run_ui(egui::RawInput::default(), |ui| {
            playback.tick(ui.ctx()).unwrap();
        });
        second.textures_delta.clear();
        let Source::Gif { index, .. } = &playback.source else {
            panic!("expected GIF playback source");
        };
        assert_eq!(*index, 2);
    }

    #[test]
    fn mp4_gif_fixture_loops_and_updates_its_texture() {
        use std::hash::{Hash, Hasher};

        // Written out, so the test binary also runs on another machine.
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("motion.mp4");
        std::fs::write(&path, include_bytes!("../fixtures/motion.mp4")).unwrap();
        let Ok(mut playback) = Playback::open_with_looping(Clip::Video(path), true, true) else {
            // GStreamer is optional in downstream builds and runtime codecs
            // vary by machine; this fixture runs when an MP4 decoder exists.
            return;
        };
        let ctx = Context::default();
        let started = Instant::now();
        let mut frame_hashes = std::collections::HashSet::new();

        while started.elapsed() < Duration::from_secs(3) {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                playback.tick(ui.ctx()).unwrap();
            });
            for delta in output.textures_delta.set.values().flatten() {
                let egui::ImageData::Color(image) = &delta.image;
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                image.pixels.hash(&mut hasher);
                frame_hashes.insert(hasher.finish());
            }
            output.textures_delta.clear();

            if started.elapsed() >= Duration::from_millis(2300) {
                assert!(!playback.ended(), "MP4-backed GIF should loop past its end");
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        assert!(started.elapsed() >= Duration::from_millis(2300));
        assert!(frame_hashes.len() > 1, "MP4 fixture should paint changing frames");
    }

    #[test]
    fn toggles_gif_pause_and_keeps_voice_speeds_above_two() {
        let _slots = gif_slot_lock();
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("motion.gif");
        std::fs::write(&path, crate::GIF).unwrap();
        let mut playback = Playback::open(prepare(path).unwrap(), true).unwrap();
        playback.toggle();
        assert!(playback.is_paused());
        playback.toggle();
        assert!(!playback.is_paused());
        playback.set_rate(VOICE_SPEEDS[4]);
        assert_eq!(playback.rate, 3.0);
        playback.set_volume(2.0);
        assert_eq!(playback.volume, 1.0);
        playback.set_muted(true);
        assert!(playback.muted);
    }

    #[test]
    fn music_queue_preserves_listed_order_and_steps_both_ways() {
        let mut queue = MusicQueue::default();
        let listed = vec![
            Track::new(-82, 2),
            Track::new(-82, 3),
            Track::new(-82, 4),
            Track::new(-82, 3), // duplicate ignored
        ];
        queue.start(Track::new(-82, 3), listed);
        // Starting on the middle track preserves listed order so prev/next work.
        assert_eq!(queue.current(), Some(Track::new(-82, 3)));
        assert_eq!(queue.state((-82, 3)), Some((2, 3)));
        assert_eq!(queue.state((-82, 2)), None);
        assert_eq!(queue.step(-1), Some(Track::new(-82, 2)));
        assert_eq!(queue.state((-82, 2)), Some((1, 3)));
        assert_eq!(queue.previous(), None);
        assert_eq!(queue.step(1), Some(Track::new(-82, 3)));
        assert_eq!(queue.next(), Some(Track::new(-82, 4)));
        assert_eq!(queue.next(), None);
        // Foreign key never advances the queue.
        assert_eq!(queue.advance_if_current((-82, 2)), None);
        assert_eq!(queue.advance_if_current((-82, 4)), None);
        queue.clear();
        assert_eq!(queue.current(), None);
    }

    #[test]
    fn sync_chat_queues_only_audio_and_clears_on_voice() {
        let root = tempfile::tempdir().unwrap();
        let files = root.path().join("files");
        std::fs::create_dir_all(&files).unwrap();
        for id in [1, 2, 3, 4] {
            std::fs::write(files.join(format!("-82_{id}.wav")), b"RIFF").unwrap();
        }
        let history = vec![
            sample_row(-82, 1, "voice", "", true),
            sample_row(-82, 2, "audio", "Debussy — Clair de Lune", true),
            sample_row(-82, 3, "audio", "Satie — Gymnopédie No. 1", true),
            sample_row(-82, 4, "text", "", false),
        ];

        let mut queue = MusicQueue::default();
        queue.sync_chat((-82, 2), &history, Some(root.path()));
        assert_eq!(queue.state((-82, 2)), Some((1, 2)));
        assert_eq!(
            queue.meta((-82, 2)),
            Some(&TrackMeta {
                title: "Clair de Lune".into(),
                performer: "Debussy".into(),
                duration: 120,
                accent_id: -84,
            })
        );
        assert_eq!(queue.advance_if_current((-82, 1)), None);
        assert_eq!(queue.advance_if_current((-82, 2)), Some(Track::new(-82, 3)));
        assert_eq!(queue.state((-82, 3)), Some((2, 2)));

        // Starting a voice message clears the music queue instead of queueing it.
        queue.sync_chat((-82, 1), &history, Some(root.path()));
        assert_eq!(queue.current(), None);
        assert!(!queue.should_show_mini_player(Some((-82, 1))));
    }

    #[test]
    fn mini_player_visibility_tracks_scrolled_away_music() {
        let ctx = Context::default();
        let history = vec![
            sample_row(-82, 2, "audio", "Debussy — Clair de Lune", true),
            sample_row(-82, 3, "text", "", false),
        ];
        let mut queue = MusicQueue::default();
        let key = Some((-82, 2));
        queue.start(Track::new(-82, 2), vec![Track::new(-82, 2)]);
        queue.update_visibility(&ctx, key, &history);
        assert!(!queue.should_show_mini_player(key));

        queue.update_visibility(&ctx, key, &history[1..]);
        assert!(queue.should_show_mini_player(key));

        // Scrolling back hides the dock. A matching id in another chat does not.
        queue.update_visibility(&ctx, key, &history[..1]);
        assert!(!queue.should_show_mini_player(key));
        queue.update_visibility(&ctx, key, &[sample_row(-83, 2, "audio", "", true)]);
        assert!(queue.should_show_mini_player(key));

        // Nothing playing -> mini-player hidden.
        assert!(!queue.should_show_mini_player(None));
    }

    #[test]
    fn splits_performer_and_title_tags_with_fallbacks() {
        assert_eq!(
            split_track_metadata("Erik Satie — Gymnopédie No. 1", "a.mp3"),
            ("Gymnopédie No. 1".into(), "Erik Satie".into())
        );
        assert_eq!(
            split_track_metadata("Solo Track", "a.mp3"),
            ("Solo Track".into(), String::new())
        );
        assert_eq!(
            split_track_metadata("", "demo.wav"),
            ("demo.wav".into(), String::new())
        );
        assert_eq!(
            split_track_metadata("  ", ""),
            ("Áudio".into(), String::new())
        );
    }

    #[test]
    fn audio_bubble_uses_cover_slot_and_step_rects_while_voice_stays_separate() {
        let ctx = Context::default();
        let theme = crate::theme::DEFAULT_THEME;
        appearance::apply_theme(&ctx, theme);
        let mut audio_row = sample_row(-82, 3, "audio", "Erik Satie — Gymnopédie No. 1", true);
        audio_row.image_w = 320;
        audio_row.image_h = 320;
        let mut voice_row = sample_row(-82, 1, "voice", "", true);
        voice_row.waveform = vec![0x42, 0xA1, 0x5C, 0xE3];

        let mut audio_media = -1.0;
        let mut middle_prev = false;
        let mut middle_next = false;
        let mut first_prev = false;
        let mut first_next = false;
        let mut voice_prev = true;
        let mut voice_next = true;

        let rows = [audio_row.clone(), voice_row.clone()];
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(520.0, 400.0));
            let audio_bubble = crate::bubble::Bubble::measure(
                ui,
                &rows,
                0,
                430.0,
                true,
                false,
                false,
                theme,
                1.0,
                false,
                None,
                None,
                &Default::default(),
            );
            audio_media = audio_bubble.media;
            let middle = audio_bubble.paint(
                ui,
                area,
                0.0,
                &rows[0],
                None,
                None,
                0,
                0.0,
                theme,
                crate::bubble::AudioDisplay {
                    available: true,
                    playing: true,
                    position: 10.0,
                    duration: 120.0,
                    queue: Some((2, 3)),
                },
                None,
                None,
                false,
                false,
            );
            middle_prev = middle.audio_prev_rect.is_some();
            middle_next = middle.audio_next_rect.is_some();

            let first = audio_bubble.paint(
                ui,
                area,
                0.0,
                &rows[0],
                None,
                None,
                0,
                0.0,
                theme,
                crate::bubble::AudioDisplay {
                    available: true,
                    playing: true,
                    position: 10.0,
                    duration: 120.0,
                    queue: Some((1, 3)),
                },
                None,
                None,
                false,
                false,
            );
            first_prev = first.audio_prev_rect.is_some();
            first_next = first.audio_next_rect.is_some();

            let voice_bubble = crate::bubble::Bubble::measure(
                ui,
                &rows,
                1,
                430.0,
                true,
                false,
                false,
                theme,
                1.0,
                false,
                None,
                None,
                &Default::default(),
            );
            let voice_out = voice_bubble.paint(
                ui,
                area,
                0.0,
                &rows[1],
                None,
                None,
                0,
                0.0,
                theme,
                crate::bubble::AudioDisplay {
                    available: true,
                    playing: true,
                    position: 1.0,
                    duration: 4.0,
                    queue: None,
                },
                None,
                None,
                false,
                false,
            );
            let play = voice_out.audio_play_rect.expect("voice play button");
            let seek = voice_out.audio_seek_rect.expect("horizontal waveform");
            assert!(seek.left() >= play.right());
            assert!(seek.width() > play.width());
            assert!(voice_out.audio_speed_rect.is_some());
            voice_prev = voice_out.audio_prev_rect.is_some();
            voice_next = voice_out.audio_next_rect.is_some();
        });
        output.textures_delta.clear();

        assert_eq!(audio_media, 0.0, "audio thumbnail should render in cover slot, not a full photo box");
        assert!(middle_prev && middle_next);
        assert!(!first_prev && first_next);
        assert!(!voice_prev && !voice_next);
    }

    #[test]
    fn audio_playback_stays_unpaused_without_ui_repaints_while_visually_suspended() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("sample.wav");
        std::fs::write(&path, include_bytes!("../fixtures/history-audio.wav")).unwrap();
        let mut playback = Playback::open_audio(path, 0.0).unwrap();
        playback.set_muted(true);

        let ctx = Context::default();
        // egui emits an immediate repaint for a newly created context. Drain
        // that bootstrap frame so this assertion measures only playback.
        for _ in 0..2 {
            let mut bootstrap = ctx.run_ui(egui::RawInput::default(), |_| {});
            bootstrap.textures_delta.clear();
        }
        let out_hidden = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(playback.tick_with_visual(ui.ctx(), false).is_ok());
        });
        let mut out_hidden = out_hidden;
        out_hidden.textures_delta.clear();
        assert!(!playback.is_paused(), "visual suspension must never pause audio");
        let hidden_delay = out_hidden
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|vp| vp.repaint_delay)
            .unwrap_or(Duration::MAX);
        assert_eq!(
            hidden_delay,
            Duration::MAX,
            "hidden audio tick must not schedule 80ms visual progress repaints"
        );

        let out_visible = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(playback.tick_with_visual(ui.ctx(), true).is_ok());
        });
        let mut out_visible = out_visible;
        out_visible.textures_delta.clear();
        let visible_delay = out_visible
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|vp| vp.repaint_delay)
            .unwrap_or(Duration::MAX);
        assert!(
            visible_delay <= Duration::from_millis(100),
            "visible audio playback resumes progress updates promptly: {visible_delay:?}"
        );
    }

    #[test]
    fn gif_playback_suspends_and_resumes_cleanly_on_visual_toggle() {
        let _slots = gif_slot_lock();
        let gif_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/motion.gif");
        let clip = prepare(gif_path).expect("prepare motion.gif");
        let mut playback = Playback::open_inline_gif(clip).expect("open inline gif");
        let ctx = Context::default();
        for _ in 0..2 {
            let mut bootstrap = ctx.run_ui(egui::RawInput::default(), |_| {});
            bootstrap.textures_delta.clear();
        }

        // Visually suspended: no frame upload and no repaint scheduled.
        let mut out_suspended = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(playback.tick_with_visual(ui.ctx(), false).is_ok());
        });
        out_suspended.textures_delta.clear();
        assert!(playback.texture.is_none());
        let suspended_delay = out_suspended
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|vp| vp.repaint_delay)
            .unwrap_or(Duration::MAX);
        assert_eq!(suspended_delay, Duration::MAX);

        // Resumed: uploads first frame and schedules animation.
        let mut out_resumed = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert!(playback.tick_with_visual(ui.ctx(), true).is_ok());
        });
        out_resumed.textures_delta.clear();
        assert!(playback.texture.is_some());
        let resumed_delay = out_resumed
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|vp| vp.repaint_delay)
            .unwrap_or(Duration::MAX);
        assert!(resumed_delay < Duration::from_secs(1));

        // Idempotent pause/resume helper.
        playback.set_paused(true);
        playback.set_paused(true);
        assert!(playback.is_paused());
        playback.set_paused(false);
        playback.set_paused(false);
        assert!(!playback.is_paused());
    }
}

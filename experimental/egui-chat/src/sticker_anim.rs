//! Animated (Lottie `.tgs`) and video (webm/VP9) sticker and custom-emoji
//! playback for the egui front end.
//!
//! tdesktop renders tgs stickers with rlottie and decodes webm stickers
//! in-process with libav; this module does the same under the performance
//! contract agreed for the feature:
//!
//! 1. Frames are rendered by background worker threads (one per animating
//!    sticker); the UI thread only uploads ready frames as egui textures.
//! 2. Each sticker declares its framerate; playback follows it capped at
//!    30 fps. Ready frames wait in a small per-sticker ring so the UI never
//!    blocks on a render, and a per-sticker LRU keeps up to 64 decoded
//!    frames or 16 MiB (whichever fills first) so loop passes replay from
//!    the cache instead of re-rendering.
//! 3. At most [`ACTIVE_LIMIT`] workers run at once. A one-slot round
//!    robin promotes visible waiters without bursts of worker creation; any
//!    sticker whose fetch, parse or render fails keeps the static preview.
//!    The first failure is logged once, then things fail quietly.
//! 4. Small tiles ([`looped`]: picker stickers, standard and custom emoji)
//!    do not hold a worker while they play. It renders the whole loop once,
//!    stores it ([`Loop`]) and exits, so every visible tile plays at once
//!    from memory, and again at once when its window reopens.
//!
//! Custom emoji ride the same machinery ([`emoji_frame`]): one document id,
//! one player; a still emoji is a loop of one frame. Entities with no
//! document — or whose fetch, parse or render fails — keep the alt glyph,
//! never blank.
//!
//! Frame identity rides in [`MessageRow`] (`peer_id` + `id`) for history
//! bubbles and in `ComposerMedia::id` for the sticker panel, so the render
//! call sites stay call-site swaps. `RUSTGRAM_STICKER_PERF=1` prints rolling
//! render/upload timings; `RUSTGRAM_STICKER_FIXTURE_TGS=<file>` (Lottie) and
//! `RUSTGRAM_STICKER_FIXTURE_WEBM=<file>` (video stickers) animate the
//! fixture stickers from local files without a connection.

use std::collections::HashMap;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use rustgram_core::actions::ComposerMedia;
use rustgram_core::store::chats::MessageRow;
use rustgram_core::tg::Telegram;

/// Stickers animating at the same time; beyond this the static preview stays.
const ACTIVE_LIMIT: usize = 6;
/// A visible sticker gets a worker slot for this long before the scheduler
/// offers it to the next visible waiter.
const ACTIVE_SLICE: Duration = Duration::from_secs(1);
const VISIBLE_GRACE: Duration = Duration::from_millis(250);
/// Playback never exceeds 30 fps even when the sticker declares more.
const FPS_CAP: f64 = 30.0;
/// Rendered frames awaiting upload per sticker; the oldest is dropped first.
const FRAME_RING: usize = 3;
/// Decoded frames kept per sticker for loop replay: the LRU holds at most
/// this many frames...
const FRAME_CACHE_FRAMES: usize = 64;
/// ...or this many bytes (16 MiB), whichever fills first. At the 220 px
/// bubble size (~194 KB/frame) the 64-frame cap binds; at the 512 px max
/// (1 MiB/frame) the byte cap does.
const FRAME_CACHE_BYTES: usize = 16 * 1024 * 1024;
/// A small tile's frames cost a fraction of a sticker's, so its [`Loop`] may
/// hold this many...
const FRAME_CACHE_FRAMES_INLINE: usize = 256;
/// ...within this many bytes; longer or larger loops drop to a lower rate.
const LOOP_BYTES: usize = 2 * 1024 * 1024;
/// All loops together stay within what [`ACTIVE_LIMIT`] frame LRUs may hold.
/// Unseen loops leave first; past it, further tiles keep their static picture.
const LOOPS_BYTES: usize = ACTIVE_LIMIT * FRAME_CACHE_BYTES;
/// Longest side of a loop's frames, in physical pixels.
const LOOP_SIDE: u32 = 96;
/// How long an unseen loop stays ready for its window to reopen.
const LOOP_KEEP: Duration = Duration::from_secs(300);
/// A sticker nobody has painted for this long stops animating.
const IDLE_SHUTDOWN: Duration = Duration::from_secs(10);
/// Longest side we ever render at, in physical pixels.
const MAX_RENDER_SIDE: u32 = 512;
/// Longest side of a history sticker in points (`bubble.rs` clamps to 220).
const BUBBLE_SIDE: f32 = 220.0;

/// Where a sticker's animation file comes from.
enum Source {
    /// A sticker message: the full `.tgs`/`.webm` comes from
    /// `chats::message_file`, the existing fetch/cache path
    /// (`files/{peer}_{id}.{tgs|webm}`).
    Message(i64, i32),
    /// A panel sticker: `actions::composer_sticker_animation_file`
    /// (`picker/{document}.{tgs|webm}`).
    Panel(i64, Arc<ComposerMedia>),
    /// A custom-emoji document: `chats::custom_emoji_file`
    /// (`emoji/{document}.{tgs|webp}`).
    Emoji(i64),
    /// A local file for fixtures, bypassing fetches.
    Fixture(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Key {
    Message(i64, i32),
    Panel(i64),
    Emoji(i64),
    StandardEmoji(i64),
    Fixture(u8),
    Single(i64, i32, i64),
}

fn key_is_emoji(key: Key) -> bool {
    matches!(key, Key::Emoji(_) | Key::StandardEmoji(_) | Key::Single(..))
}

/// Small tiles, played from a prerendered [`Loop`]. History stickers and
/// standalone emoji are few and large, and keep streaming from a worker.
fn looped(key: Key) -> bool {
    !matches!(key, Key::Message(..) | Key::Single(..))
}

/// Stops workers belonging to categories currently disabled by smart power
/// saving (or all workers while the window is hidden/minimized), keeping their
/// last uploaded static frame so visuals freeze cleanly and resume on return.
pub fn apply_power_policy(allow_stickers: bool, allow_emoji: bool) {
    if allow_stickers && allow_emoji {
        return;
    }
    let Some(lock) = MANAGER.get() else {
        return;
    };
    let Ok(mut manager) = lock.lock() else {
        return;
    };
    let now = Instant::now();
    for player in manager.players.values_mut() {
        let allowed = if key_is_emoji(player.key) {
            allow_emoji
        } else {
            allow_stickers
        };
        if !allowed {
            if let Some(worker) = player.worker.take() {
                worker.stop.store(true, Ordering::Relaxed);
                // A resize cut short starts over on resume.
                player.rendered_at = (0, 0);
            }
            player.active_since = None;
            player.demoted_until = None;
            player.waiting_since = player.replay.is_none().then_some(now);
        }
    }
}

/// Number of background sticker/emoji render workers currently running.
pub fn active_worker_count() -> usize {
    let Some(lock) = MANAGER.get() else {
        return 0;
    };
    let Ok(manager) = lock.lock() else {
        return 0;
    };
    manager
        .players
        .values()
        .filter(|player| player.worker.is_some())
        .count()
}

fn paused_texture(key: Key) -> Option<TextureHandle> {
    let lock = MANAGER.get()?;
    let mut manager = lock.lock().ok()?;
    let player = manager.players.get_mut(&key)?;
    if let Some(worker) = player.worker.take() {
        worker.stop.store(true, Ordering::Relaxed);
        player.rendered_at = (0, 0);
    }
    player.active_since = None;
    player.demoted_until = None;
    player.waiting_since = player.replay.is_none().then(Instant::now);
    player.texture.as_ref().map(|(texture, _)| texture.clone())
}

/// What the UI thread knows about one animating sticker.
struct Player {
    key: Key,
    source: Source,
    /// Fetch in flight (the worker spawns when the path comes back).
    fetching: bool,
    /// Give up: static preview from here on.
    failed: bool,
    /// Set while a demoted sticker waits for an active slot.
    demoted_until: Option<Instant>,
    /// Time it entered the visible waiting queue, for stable round-robin order.
    waiting_since: Option<Instant>,
    /// Start time of the current worker lease, for fair slot rotation.
    active_since: Option<Instant>,
    /// Worker side, present while a worker thread renders.
    worker: Option<Arc<Worker>>,
    /// Last uploaded frame texture and its number.
    texture: Option<(TextureHandle, usize)>,
    /// The whole animation, for [`looped`] keys once their worker is through.
    replay: Option<Loop>,
    /// Render resolution the worker was spawned for, in physical pixels.
    rendered_at: (u32, u32),
    last_seen: Instant,
}

/// A prerendered animation, played by the UI thread without a worker.
struct Loop {
    /// Never empty, all of one size.
    frames: Vec<Arc<ColorImage>>,
    /// Frames per second, at most [`FPS_CAP`].
    rate: f64,
    /// [`shared_tick`] of the first frame.
    start: u64,
}

impl Loop {
    fn bytes(&self) -> usize {
        self.frames.len() * self.frames[0].pixels.len() * 4
    }
}

/// The [`FPS_CAP`] tick all loops advance on, and the time left in it. A
/// shared beat keeps a full grid at one repaint per tick.
fn shared_tick(now: Instant) -> (u64, Duration) {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let elapsed = now.saturating_duration_since(*EPOCH.get_or_init(|| now)).as_secs_f64();
    let tick = (elapsed * FPS_CAP).floor();
    // The margin keeps a wake-up from landing just short of the boundary.
    (tick as u64, Duration::from_secs_f64(((tick + 1.0) / FPS_CAP - elapsed).max(0.0) + 0.001))
}

/// How many frames of an animation a [`Loop`] keeps, and their rate: the
/// source's up to [`FPS_CAP`], lower when the whole loop would not fit.
fn loop_plan(fps: f64, total: usize, size: (u32, u32)) -> (usize, f64) {
    let limit = (LOOP_BYTES / (size.0 * size.1 * 4) as usize).clamp(1, FRAME_CACHE_FRAMES_INLINE);
    let seconds = total.max(1) as f64 / fps;
    let count = ((seconds * fps.min(FPS_CAP)).round() as usize).clamp(1, limit);
    (count, count as f64 / seconds)
}

/// Shared between the UI thread and one worker thread.
struct Worker {
    stop: AtomicBool,
    /// Set when the worker produced its only frame (a still custom emoji)
    /// and is about to exit; the UI thread then releases the active slot.
    done: AtomicBool,
    frames: Mutex<VecDeque<Frame>>,
}

/// One rendered frame waiting for the UI thread.
struct Frame {
    number: usize,
    image: Arc<ColorImage>,
    render_ms: f64,
}

/// Decoded frames kept for loop replay, per player: an LRU bounded to
/// `max_frames` entries or [`FRAME_CACHE_BYTES`] bytes, whichever fills
/// first. Hits move to the back; eviction always takes the front. Lives on
/// the worker thread only, so there is no locking.
struct FrameCache {
    max_frames: usize,
    entries: VecDeque<(usize, Arc<ColorImage>)>,
    bytes: usize,
}

impl FrameCache {
    fn new(max_frames: usize) -> Self {
        Self {
            max_frames,
            entries: VecDeque::new(),
            bytes: 0,
        }
    }

    fn get(&mut self, number: usize) -> Option<Arc<ColorImage>> {
        let at = self.entries.iter().position(|(key, _)| *key == number)?;
        let (_, image) = self.entries.remove(at).unwrap();
        self.entries.push_back((number, image.clone()));
        Some(image)
    }

    fn put(&mut self, number: usize, image: impl Into<Arc<ColorImage>>) {
        let image = image.into();
        let frame_bytes = image.pixels.len() * 4;
        // Bigger than the whole budget: not worth ever keeping.
        if frame_bytes > FRAME_CACHE_BYTES {
            return;
        }
        while self.bytes + frame_bytes > FRAME_CACHE_BYTES
            || self.entries.len() >= self.max_frames
        {
            let (_, evicted) = self.entries.pop_front().unwrap();
            self.bytes -= evicted.pixels.len() * 4;
        }
        self.bytes += frame_bytes;
        self.entries.push_back((number, image));
    }

    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Rolling render/upload averages across all players. Standalone so the UI
/// thread never re-enters the manager lock to record them. Millisecond sums
/// are kept as integer microseconds so `fetch_add` stays exact.
struct Perf {
    samples: AtomicU32,
    render_us: AtomicU64,
    upload_us: AtomicU64,
    cache_hits: AtomicU64,
    /// UI frame periods sampled by the sticker call sites, for the perf log.
    ui_us: AtomicU64,
    ui_samples: AtomicU32,
}

static PERF: Perf = Perf {
    samples: AtomicU32::new(0),
    render_us: AtomicU64::new(0),
    upload_us: AtomicU64::new(0),
    cache_hits: AtomicU64::new(0),
    ui_us: AtomicU64::new(0),
    ui_samples: AtomicU32::new(0),
};

impl Perf {
    fn add(&self, render_ms: f64, upload_ms: f64) {
        self.samples.fetch_add(1, Ordering::Relaxed);
        self.render_us
            .fetch_add((render_ms * 1000.0).round() as u64, Ordering::Relaxed);
        self.upload_us
            .fetch_add((upload_ms * 1000.0).round() as u64, Ordering::Relaxed);
    }

    fn add_ui_frame(&self, period_ms: f32) {
        self.ui_us
            .fetch_add((period_ms * 1000.0).round() as u64, Ordering::Relaxed);
        self.ui_samples.fetch_add(1, Ordering::Relaxed);
    }

    fn ui_ms(&self) -> f64 {
        self.ui_us.load(Ordering::Relaxed) as f64
            / self.ui_samples.load(Ordering::Relaxed).max(1) as f64
            / 1000.0
    }

    fn totals(&self) -> (u32, f64, f64) {
        let samples = self.samples.load(Ordering::Relaxed) as f64;
        let render = self.render_us.load(Ordering::Relaxed) as f64 / samples.max(1.0) / 1000.0;
        let upload = self.upload_us.load(Ordering::Relaxed) as f64 / samples.max(1.0) / 1000.0;
        (samples as u32, render, upload)
    }
}

struct Manager {
    telegram: Option<Arc<Telegram>>,
    io: Option<tokio::runtime::Handle>,
    players: HashMap<Key, Player>,
    standard: HashMap<String, Arc<ComposerMedia>>,
    pack_pending: bool,
    retry_pack: Option<Instant>,
    /// Telegram asked to wait: no new fetches before this.
    flood_until: Option<Instant>,
    last_rotation: Instant,
    /// This pass of this window and the waiter [`sweep`] admitted in it: a grid
    /// asks once per tile, and each sweep goes over every sticker seen lately.
    admitted: Option<((egui::ViewportId, u64), Option<Key>)>,
}

static MANAGER: OnceLock<Mutex<Manager>> = OnceLock::new();
/// The first failure explains the static fallback; later ones stay quiet.
static FALLOUT_LOGGED: AtomicBool = AtomicBool::new(false);
/// Rolling per-second averages, printed while `RUSTGRAM_STICKER_PERF` is set.
static PERF_LOG: AtomicBool = AtomicBool::new(false);
static LAST_PERF_LOG: OnceLock<Mutex<(Instant, u32, u64)>> = OnceLock::new();

fn manager() -> &'static Mutex<Manager> {
    MANAGER.get_or_init(|| {
        PERF_LOG.store(
            std::env::var_os("RUSTGRAM_STICKER_PERF").is_some(),
            Ordering::Relaxed,
        );
        Mutex::new(Manager {
            telegram: None,
            io: None,
            players: HashMap::new(),
            standard: HashMap::new(),
            pack_pending: false,
            retry_pack: None,
            flood_until: None,
            last_rotation: Instant::now(),
            admitted: None,
        })
    })
}

/// Hands the manager the handles it needs to fetch sticker files. Called
/// once by the request worker as it connects; animation also works without
/// it whenever a fixture file is configured.
pub fn init(telegram: Arc<Telegram>, io: tokio::runtime::Handle) {
    let mut manager = manager().lock().unwrap();
    manager.telegram = Some(telegram);
    manager.io = Some(io);
    // Document access hashes belong to the account that fetched the pack.
    manager.standard.clear();
    manager.retry_pack = None;
}

#[cfg(test)]
thread_local! {
    /// The fixture file for one test's UI thread; the environment is shared.
    pub static TEST_FIXTURE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// The demo file animates fixture stickers when one is configured.
fn fixture_file() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(path) = TEST_FIXTURE.with_borrow(Clone::clone) {
        return Some(path);
    }
    let path = PathBuf::from(std::env::var_os("RUSTGRAM_STICKER_FIXTURE_TGS")?);
    path.is_file().then_some(path)
}

/// Same fixture trick for video stickers: a local `.webm` animates the
/// fixture stickers without a connection.
fn webm_fixture_file() -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os("RUSTGRAM_STICKER_FIXTURE_WEBM")?);
    path.is_file().then_some(path)
}

/// The animated frame for a sticker message bubble, or `None` to keep the
/// static preview (or the placeholder while the first frames render).
pub fn bubble_frame(ctx: &Context, area: egui::Rect, row: &MessageRow) -> Option<TextureHandle> {
    if row.kind != "sticker" {
        return None;
    }
    let key = Key::Message(row.peer_id, row.id);
    if !crate::power::stickers_allowed(ctx) {
        return paused_texture(key);
    }
    let source = if let Some(path) = fixture_file() {
        // Fixture rows carry no real document: animate the configured file.
        Source::Fixture(path)
    } else if let Some(path) = webm_fixture_file() {
        Source::Fixture(path)
    } else if row.playable || is_tgs(&row.file_name) || is_webm(&row.file_name) {
        // `playable` is core's `.tgs`/`.webm` flag for stickers, whether or not
        // Telegram sent a file name.
        Source::Message(row.peer_id, row.id)
    } else {
        // Static stickers (webp) and anything else keep their preview.
        return None;
    };
    let side = area.width().min(area.height()).min(BUBBLE_SIDE);
    frame(ctx, key, source, side)
}

/// The animated frame for a sticker panel tile, else `fallback` — the static
/// preview keeps showing until animation is up, and for stickers that turn
/// out to be static.
pub fn panel_frame(
    ctx: &Context,
    media: &Arc<ComposerMedia>,
    side: f32,
    fallback: Option<TextureHandle>,
) -> Option<TextureHandle> {
    let key = Key::Panel(media.id);
    if !crate::power::stickers_allowed(ctx) {
        return paused_texture(key).or(fallback);
    }
    let source = fixture_file()
        .or_else(webm_fixture_file)
        .map_or_else(|| Source::Panel(media.id, media.clone()), Source::Fixture);
    frame(ctx, key, source, side).or(fallback)
}

/// The animated frame for one offline fixture panel tile. With both
/// fixtures configured the tiles alternate (even Lottie, odd webm) so one
/// panel shows both engines animating side by side.
pub fn fixture_frame(
    ctx: &Context,
    index: usize,
    fallback: Option<TextureHandle>,
) -> Option<TextureHandle> {
    let key = Key::Fixture(index as u8);
    if !crate::power::stickers_allowed(ctx) {
        return paused_texture(key).or(fallback);
    }
    let webm = webm_fixture_file();
    let path = match (fixture_file(), webm) {
        (Some(tgs), Some(webm)) => {
            if index % 2 == 0 {
                tgs
            } else {
                webm
            }
        }
        (Some(tgs), None) => tgs,
        (None, Some(webm)) => webm,
        (None, None) => return fallback,
    };
    frame(ctx, key, Source::Fixture(path), 58.0).or(fallback)
}

/// The animated frame for an inline custom-emoji entity, sized to the text
/// line it sits on (`side` in points). `None` keeps the entity's alt glyph:
/// the fallback is never blank, on the way up or on failure.
pub fn emoji_frame(ctx: &Context, document_id: i64, side: f32) -> Option<TextureHandle> {
    if document_id <= 0 {
        return None;
    }
    let key = Key::Emoji(document_id);
    if !crate::power::emoji_allowed(ctx) {
        return paused_texture(key);
    }
    let source = fixture_file().map_or(Source::Emoji(document_id), Source::Fixture);
    frame(ctx, key, source, side)
}

fn standard_emoji(ctx: &Context, text: &str) -> Option<Arc<ComposerMedia>> {
    let mut state = manager().lock().unwrap();
    if !state.standard.is_empty() {
        return state.standard.get(&text.replace('\u{fe0f}', "")).cloned();
    }
    if state.pack_pending || state.retry_pack.is_some_and(|at| Instant::now() < at) {
        return None;
    }
    let telegram = state.telegram.clone()?;
    let io = state.io.clone()?;
    state.pack_pending = true;
    let ctx = ctx.clone();
    io.spawn(async move {
        let entries = rustgram_core::actions::animated_emoji_pack(&telegram).await;
        let mut state = manager().lock().unwrap();
        state.pack_pending = false;
        let mut retry = 30u32;
        match entries {
            Ok(entries) => {
                for (emoji, document) in entries {
                    state.standard.insert(emoji.replace('\u{fe0f}', ""), Arc::new(document));
                }
            }
            Err(error) => retry = retry.max(error.wait_seconds.unwrap_or(0)),
        }
        state.retry_pack = Some(Instant::now() + Duration::from_secs(retry.into()));
        drop(state);
        ctx.request_repaint();
    });
    None
}

/// Loads the standard emoji's animation index ahead of the first picker.
pub fn prefetch_standard_emoji(ctx: &Context) {
    if crate::power::emoji_allowed(ctx) && crate::power::runtime_policy(ctx).allow_prefetch {
        standard_emoji(ctx, "");
    }
}

/// The animated frame for a standard emoji in a picker, or `None` to keep its
/// glyph (Telegram animates only part of them).
pub fn picker_emoji(ctx: &Context, text: &str) -> Option<TextureHandle> {
    if !crate::power::emoji_allowed(ctx) {
        return None;
    }
    let (id, source) = if let Some(path) = fixture_file() {
        use std::hash::{Hash, Hasher};
        let mut hash = std::hash::DefaultHasher::new();
        text.hash(&mut hash);
        (hash.finish() as i64, Source::Fixture(path))
    } else {
        let media = standard_emoji(ctx, text)?;
        (media.id, Source::Panel(media.id, media))
    };
    frame(ctx, Key::StandardEmoji(id), source, 30.0)
}

pub fn single_frame(ctx: &Context, row: &MessageRow, custom: Option<i64>, side: f32, replay: bool) -> Option<TextureHandle> {
    if !crate::power::emoji_allowed(ctx) {
        return custom.and_then(|id| paused_texture(Key::Single(row.peer_id, row.id, id)));
    }
    let (id, source) = if let Some(id) = custom {
        (id, Source::Emoji(id))
    } else {
        let media = standard_emoji(ctx, &row.text)?;
        (media.id, Source::Panel(media.id, media))
    };
    let key = Key::Single(row.peer_id, row.id, id);
    if replay {
        let mut state = manager().lock().unwrap();
        if let Some(player) = state.players.get_mut(&key)
            && !player.fetching
        {
            if let Some(worker) = player.worker.take() {
                worker.stop.store(true, Ordering::Relaxed);
            }
            player.rendered_at = (0, 0);
            player.demoted_until = None;
            player.failed = false;
        }
    }
    frame(ctx, key, source, side)
}

fn finished_once(key: Key, elapsed: f64, fps: f64, total: usize) -> bool {
    matches!(key, Key::Single(..)) && elapsed * fps >= total.max(1) as f64
}

#[test]
fn only_standalone_emoji_stop_at_the_end() {
    let key = Key::Single(1, 2, 3);
    assert!(!finished_once(key, 0.99, 60.0, 60));
    assert!(finished_once(key, 1.0, 60.0, 60));
    assert!(!finished_once(Key::Panel(3), 2.0, 60.0, 60));
}

fn is_tgs(file_name: &str) -> bool {
    std::path::Path::new(file_name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("tgs"))
}

fn is_webm(file_name: &str) -> bool {
    std::path::Path::new(file_name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("webm"))
}

/// Registers interest, uploads any freshly rendered frame and returns the
/// latest texture. The whole path is lock-and-upload; nothing renders here.
fn frame(ctx: &Context, key: Key, source: Source, side: f32) -> Option<TextureHandle> {
    let ppp = ctx.pixels_per_point();
    let mut wanted = render_size(side, ppp);
    if looped(key) {
        wanted = (wanted.0.min(LOOP_SIDE), wanted.1.min(LOOP_SIDE));
    }
    let now = Instant::now();
    if PERF_LOG.load(Ordering::Relaxed) {
        PERF.add_ui_frame(ctx.input(|input| input.stable_dt) * 1000.0);
    }

    let mut texture = None;
    let mut repaint_after = None;
    let mut animating = false;
    {
        let mut manager = manager().lock().unwrap();
        if let Some(player) = manager.players.get_mut(&key) {
            player.last_seen = now;
            // Stays on its preview (most stickers are still pictures): no need
            // to go through the scheduler for it.
            if player.failed {
                return None;
            }
            if let Some((texture, wait)) = play_loop(ctx, player, wanted, now) {
                drop(manager);
                if let Some(wait) = wait {
                    ctx.request_repaint_after(wait);
                }
                return Some(texture);
            }
        } else {
            manager.admitted = None;
            manager.players.insert(
                key,
                Player {
                    key,
                    source,
                    fetching: false,
                    failed: false,
                    demoted_until: None,
                    waiting_since: Some(now),
                    active_since: None,
                    worker: None,
                    texture: None,
                    replay: None,
                    rendered_at: (0, 0),
                    last_seen: now,
                },
            );
        }
        let pass = (ctx.viewport_id(), ctx.cumulative_pass_nr());
        let admitted = match manager.admitted {
            Some((swept, admitted)) if swept == pass => admitted,
            _ => sweep(&mut manager, now),
        };
        // A start takes a slot: the next tile needs a new answer.
        manager.admitted = (admitted != Some(key)).then_some((pass, admitted));
        let telegram = manager.telegram.clone();
        let io = manager.io.clone();
        let occupied_slots = manager
            .players
            .values()
            .filter(|player| player.worker.is_some() || player.fetching)
            .count();
        let player = manager.players.get_mut(&key).unwrap();
        if !player.failed {
            if occupied_slots < ACTIVE_LIMIT
                && (player.worker.is_some()
                    || player.fetching
                    || player.waiting_since.is_none()
                    || admitted == Some(key))
            {
                start_if_needed(player, wanted, ctx.clone(), telegram, io);
            }
            collect(ctx, player, &mut texture, &mut repaint_after);
            animating = player.worker.is_some();
        }
    }
    if PERF_LOG.load(Ordering::Relaxed) {
        log_perf();
    }
    // Playback paces repaints only while a worker is alive: a still frame
    // that already settled (a static emoji) leaves the UI's own cadence.
    if let Some(after) = repaint_after.or_else(|| {
        (texture.is_some() && animating).then(|| Duration::from_secs_f64(1.0 / FPS_CAP))
    }) {
        ctx.request_repaint_after(after);
    }
    texture
}

/// The current frame of a ready loop and the time until the next one, if it
/// moves. `None` without a loop rendered for about this size.
fn play_loop(
    ctx: &Context,
    player: &mut Player,
    wanted: (u32, u32),
    now: Instant,
) -> Option<(TextureHandle, Option<Duration>)> {
    let replay = player.replay.as_ref()?;
    if resized(replay.frames[0].size[0] as u32, wanted.0) {
        return None;
    }
    let (tick, wait) = shared_tick(now);
    let elapsed = tick.saturating_sub(replay.start) as f64 / FPS_CAP;
    // The nudge keeps a whole number of frames from rounding down.
    let number = (elapsed * replay.rate + 1e-6) as usize % replay.frames.len();
    let image = &replay.frames[number];
    match &mut player.texture {
        Some((_, shown)) if *shown == number => {}
        Some((texture, shown)) if texture.size() == image.size => {
            texture.set_partial([0, 0], image.clone(), TextureOptions::LINEAR);
            *shown = number;
        }
        texture => {
            let name = format!("sticker anim {:?}", player.key);
            *texture = Some((ctx.load_texture(name, image.clone(), TextureOptions::LINEAR), number));
        }
    }
    let texture = player.texture.as_ref()?.0.clone();
    Some((texture, (replay.frames.len() > 1).then_some(wait)))
}

/// Whether the size moved by a whole step and deserves new renders.
fn resized(rendered: u32, wanted: u32) -> bool {
    rendered.abs_diff(wanted) as f32 / wanted.max(1) as f32 >= 0.25
}

/// Retires idle stickers, enforces the worker budget and rotates one slot to
/// the oldest visible waiter at a time.
// Keep retiring invisible players even when the last panel or chat closed.
pub fn retire_idle() {
    sweep(&mut manager().lock().unwrap(), Instant::now());
}

fn sweep(manager: &mut Manager, now: Instant) -> Option<Key> {
    let stale: Vec<Key> = manager
        .players
        .iter()
        .filter(|(_, player)| {
            let keep = if player.replay.is_some() { LOOP_KEEP } else { IDLE_SHUTDOWN };
            now.duration_since(player.last_seen) > keep
        })
        .map(|(key, _)| *key)
        .collect();
    for key in stale {
        if let Some(player) = manager.players.remove(&key)
            && let Some(worker) = player.worker
        {
            worker.stop.store(true, Ordering::Relaxed);
        }
    }
    let mut loops: Vec<(Key, Instant, usize)> = manager
        .players
        .iter()
        .filter_map(|(key, player)| Some((*key, player.last_seen, player.replay.as_ref()?.bytes())))
        .collect();
    loops.sort_unstable_by_key(|(_, seen, _)| *seen);
    let mut loop_bytes: usize = loops.iter().map(|(_, _, bytes)| bytes).sum();
    for (key, seen, bytes) in loops {
        if loop_bytes <= LOOPS_BYTES || now.duration_since(seen) <= VISIBLE_GRACE {
            break;
        }
        manager.players.remove(&key);
        loop_bytes -= bytes;
    }
    let mut active: Vec<(Key, Instant)> = manager
        .players
        .iter()
        .filter(|(_, player)| player.worker.is_some())
        .map(|(key, player)| (*key, player.active_since.unwrap_or(player.last_seen)))
        .collect();
    active.sort_by_key(|(_, since)| *since);
    while active.len() > ACTIVE_LIMIT {
        let (key, _) = active.remove(0);
        demote(manager, key, now);
    }
    if manager.flood_until.is_some_and(|until| now < until) {
        return None;
    }
    let waiter = manager
        .players
        .iter()
        .filter(|(_, player)| {
            player.worker.is_none()
                && !player.fetching
                && !player.failed
                && player.waiting_since.is_some()
                && player.demoted_until.is_none_or(|until| now >= until)
                && now.duration_since(player.last_seen) <= VISIBLE_GRACE
                && !(looped(player.key) && loop_bytes >= LOOPS_BYTES)
        })
        // A loop needs its worker only briefly, a streaming sticker for good.
        .min_by_key(|(_, player)| (!looped(player.key), player.waiting_since))
        .map(|(key, _)| *key);
    let occupied = manager
        .players
        .values()
        .filter(|player| player.worker.is_some() || player.fetching)
        .count();
    if occupied < ACTIVE_LIMIT {
        if occupied + 1 == ACTIVE_LIMIT {
            manager.last_rotation = now;
        }
        return waiter;
    }
    let Some(waiter) = waiter else { return None };
    // A window opening over animated history takes up to half of its workers
    // right away, instead of one per slice.
    let preempt = looped(waiter)
        && manager
            .players
            .values()
            .filter(|player| looped(player.key) && (player.worker.is_some() || player.fetching))
            .count()
            < ACTIVE_LIMIT / 2;
    if occupied != ACTIVE_LIMIT
        || (!preempt && now.duration_since(manager.last_rotation) < ACTIVE_SLICE)
    {
        return None;
    }
    // Loops finish by themselves; only streaming workers rotate.
    let Some((oldest, _)) = active.iter().find(|(key, _)| !looped(*key)).copied() else {
        return None;
    };
    demote(manager, oldest, now);
    manager.last_rotation = now;
    // A new row may be the waiter on this same frame, so its next call gets
    // the free slot immediately; the old row waits one slice before re-entry.
    if let Some(player) = manager.players.get_mut(&waiter) {
        player.waiting_since.get_or_insert(now);
    }
    Some(waiter)
}

fn demote(manager: &mut Manager, key: Key, now: Instant) {
    let Some(player) = manager.players.get_mut(&key) else {
        return;
    };
    if let Some(worker) = player.worker.take() {
        worker.stop.store(true, Ordering::Relaxed);
    }
    player.active_since = None;
    player.waiting_since = Some(now);
    player.demoted_until = Some(now + ACTIVE_SLICE);
}

/// Kicks off the fetch (or the worker straight away for fixtures), respawns
/// the worker when the display size moved enough to deserve new renders and
/// restarts demoted stickers once their cooldown passes.
fn start_if_needed(
    player: &mut Player,
    wanted: (u32, u32),
    ctx: Context,
    telegram: Option<Arc<Telegram>>,
    io: Option<tokio::runtime::Handle>,
) {
    if player.fetching || player.failed {
        return;
    }
    if let Some(until) = player.demoted_until {
        if Instant::now() < until {
            return;
        }
        player.demoted_until = None;
    }
    let settled_texture = player.texture.is_some() && player.waiting_since.is_none();
    if player.worker.is_some() || settled_texture {
        if !resized(player.rendered_at.0, wanted.0) {
            return;
        }
        if let Some(worker) = player.worker.take() {
            worker.stop.store(true, Ordering::Relaxed);
        }
        player.active_since = None;
        player.waiting_since.get_or_insert_with(Instant::now);
    }
    player.rendered_at = wanted;
    let key = player.key;
    let task = match &player.source {
        Source::Fixture(path) => {
            let path = path.clone();
            let worker = Arc::new(Worker {
                stop: AtomicBool::new(false),
                done: AtomicBool::new(false),
                frames: Mutex::new(VecDeque::with_capacity(FRAME_RING)),
            });
            player.waiting_since = None;
            player.demoted_until = None;
            player.worker = Some(worker.clone());
            player.active_since = Some(Instant::now());
            let spawned = std::thread::Builder::new()
                .name(format!("sticker-anim-{key:?}"))
                .spawn(move || run_worker(key, path, wanted, ctx, worker));
            if let Err(error) = spawned {
                log_once(&format!(
                    "sticker_anim: {key:?} worker spawn failed: {error}; staying on the static preview"
                ));
                mark_failed(player);
            }
            return;
        }
        Source::Message(peer, id) => (Some((*peer, *id)), None, None),
        Source::Panel(_, media) => (None, Some(media.clone()), None),
        Source::Emoji(document_id) => (None, None, Some(*document_id)),
    };
    let Some(telegram) = telegram else {
        // Not connected yet: the static preview stays; this retries once the
        // request worker hands over its handles.
        return;
    };
    let Some(io) = io else {
        return;
    };
    player.fetching = true;
    player.waiting_since = None;
    player.demoted_until = None;
    player.active_since = None;
    let (message, panel, emoji) = task;
    io.spawn(async move {
        let outcome = if let Some((peer, id)) = message {
            rustgram_core::chats::message_file(&telegram, peer, id, |_| {})
                .await
                .map(PathBuf::from)
        } else if let Some(media) = panel {
            // Animated stickers only: the Lottie `.tgs` for animated ones,
            // the full `.webm` for video stickers; static ones error and
            // keep their preview picture.
            rustgram_core::actions::composer_sticker_animation_file(&telegram, &media)
                .await
                .map(PathBuf::from)
        } else if let Some(document_id) = emoji {
            rustgram_core::chats::custom_emoji_file(&telegram, document_id)
                .await
                .map(PathBuf::from)
        } else {
            unreachable!()
        };
        match outcome {
            Ok(path) => spawn_worker(key, path, wanted, ctx),
            Err(error) if error.wait_seconds.is_some() => {
                // Every waiter holds off; this one retries afterwards.
                let wait = Duration::from_secs(error.wait_seconds.unwrap_or(0).into());
                let mut manager = manager().lock().unwrap();
                manager.flood_until = Some(Instant::now() + wait);
                if let Some(player) = manager.players.get_mut(&key) {
                    player.fetching = false;
                    player.waiting_since = Some(Instant::now());
                }
                drop(manager);
                ctx.request_repaint_after(wait);
            }
            Err(error) => fail(&ctx, key, &format!("fetch failed: {}", error.message)),
        }
    });
}

/// Spawns the per-sticker render worker once the sticker file is on disk.
/// The worker is registered before the thread starts, so no frame races
/// the registration.
fn spawn_worker(key: Key, path: PathBuf, size: (u32, u32), ctx: Context) {
    let allowed = if key_is_emoji(key) {
        crate::power::emoji_allowed(&ctx)
    } else {
        crate::power::stickers_allowed(&ctx)
    };
    if !allowed {
        let mut manager = manager().lock().unwrap();
        if let Some(player) = manager.players.get_mut(&key) {
            player.fetching = false;
            player.active_since = None;
            player.waiting_since = Some(Instant::now());
        }
        return;
    }
    let worker = Arc::new(Worker {
        stop: AtomicBool::new(false),
        done: AtomicBool::new(false),
        frames: Mutex::new(VecDeque::with_capacity(FRAME_RING)),
    });
    let mut manager = manager().lock().unwrap();
    let Some(player) = manager.players.get_mut(&key) else {
        // The sticker went away while fetching; nothing to animate.
        return;
    };
    player.fetching = false;
    player.waiting_since = None;
    player.demoted_until = None;
    player.active_since = Some(Instant::now());
    player.worker = Some(worker.clone());
    drop(manager);
    let thread_ctx = ctx.clone();
    if let Err(error) = std::thread::Builder::new()
        .name(format!("sticker-anim-{key:?}"))
        .spawn(move || run_worker(key, path, size, thread_ctx, worker))
    {
        fail(&ctx, key, &format!("worker spawn failed: {error}"));
    }
}

fn fail(ctx: &Context, key: Key, message: &str) {
    log_once(&format!(
        "sticker_anim: {key:?} {message}; staying on the static preview"
    ));
    let mut manager = manager().lock().unwrap();
    if let Some(player) = manager.players.get_mut(&key) {
        mark_failed(player);
    }
    drop(manager);
    // The slot is free: a waiting tile takes it on the next pass.
    ctx.request_repaint();
}

/// Leaves the player on its preview and releases any scheduler slot after a
/// fetch, decode, render, or worker-start failure.
fn mark_failed(player: &mut Player) {
    player.fetching = false;
    player.failed = true;
    player.worker = None;
    player.active_since = None;
    player.waiting_since = None;
}

fn log_once(message: &str) {
    if !FALLOUT_LOGGED.swap(true, Ordering::Relaxed) {
        eprintln!("{message}");
    }
}

/// Drains the worker's ring into egui textures, keeping the newest. A still
/// emoji's worker signals `done` after its single frame: the active slot is
/// released while the settled texture keeps painting.
fn collect(
    ctx: &Context,
    player: &mut Player,
    texture: &mut Option<TextureHandle>,
    repaint_after: &mut Option<Duration>,
) {
    let Some(worker) = player.worker.clone() else {
        *texture = player.texture.as_ref().map(|(texture, _)| texture.clone());
        return;
    };
    {
        let mut ring = worker.frames.lock().unwrap();
        if let Some(frame) = ring.pop_back() {
            ring.clear();
            let started = Instant::now();
            let handle = ctx.load_texture(
                format!("sticker anim {:?} #{}", player.key, frame.number),
                egui::ImageData::Color(frame.image),
                TextureOptions::LINEAR,
            );
            let upload = started.elapsed().as_secs_f64() * 1000.0;
            PERF.add(frame.render_ms, upload);
            player.texture = Some((handle, frame.number));
            // Stay on the playback pace: the cap, not the declared framerate.
            *repaint_after = Some(Duration::from_secs_f64(1.0 / FPS_CAP));
        }
    }
    if worker.done.load(Ordering::Acquire) {
        player.worker = None;
        player.active_since = None;
        player.waiting_since = None;
    }
    *texture = player.texture.as_ref().map(|(texture, _)| texture.clone());
}

// Sample the source timeline at a bounded rate without stretching its duration.
fn playback_sample(elapsed: f64, fps: f64, total: usize) -> (usize, f64) {
    let rate = fps.min(FPS_CAP);
    let tick = (elapsed * rate).floor();
    let number = (tick * (fps / rate)) as usize % total.max(1);
    (number, (tick + 1.0) / rate)
}

#[test]
fn playback_preserves_source_duration() {
    assert_eq!(playback_sample(0.5, 60.0, 60), (30, 16.0 / 30.0));
    assert_eq!(playback_sample(1.0, 60.0, 60).0, 0);
    assert_eq!(playback_sample(0.51, 24.0, 24), (12, 13.0 / 24.0));
    assert_eq!(playback_sample(0.5, 50.0, 50).0, 25);
}

/// Renders frames on its own thread until stopped. `Animation` is `!Send`,
/// so it is parsed and dropped here and never crosses threads — same for
/// the webm decoder, which is created and used only inside this thread.
/// A custom emoji that turns out to be a still picture instead of a Lottie
/// file decodes into one frame and the worker settles on it and exits.
fn run_worker(
    key: Key,
    path: PathBuf,
    size: (u32, u32),
    ctx: Context,
    worker: Arc<Worker>,
) {
    // Sealed cache files go through the vault, like every other media read.
    let bytes = match rustgram_core::vault::read_media(&path) {
        Ok(bytes) => bytes,
        Err(error) => return fail(&ctx, key, format!("read failed: {error}").as_str()),
    };
    // Video stickers: a webm container, decoded by libav on this thread.
    if crate::webm_decode::is_webm(&bytes) {
        return run_webm_worker(key, bytes, size, ctx, worker);
    }
    let json = match gunzip(&bytes) {
        Ok(json) => json,
        // Not gzipped Lottie: a still emoji is its own picture.
        Err(_) => {
            return match still_frame(&bytes, size) {
                Some(image) if looped(key) => {
                    finish_loop(&ctx, key, &worker, vec![Arc::new(image)], 1.0);
                }
                Some(image) => {
                    let mut ring = worker.frames.lock().unwrap();
                    if ring.len() >= FRAME_RING {
                        ring.pop_front();
                    }
                    ring.push_back(Frame {
                        number: 0,
                        image: Arc::new(image),
                        render_ms: 0.0,
                    });
                    drop(ring);
                    worker.done.store(true, Ordering::Relaxed);
                    ctx.request_repaint();
                }
                None => fail(&ctx, key, "neither a Lottie file nor a decodable picture"),
            };
        }
    };
    #[cfg(not(feature = "lottie"))]
    {
        let _ = (&json, size, &worker);
        fail(&ctx, key, "built without rlottie (lottie feature off)");
    }
    #[cfg(feature = "lottie")]
    {
        let fps = head_framerate(&json).unwrap_or(FPS_CAP);
        let mut animation = match parse_lottie(json) {
            Some(animation) => animation,
            None => return fail(&ctx, key, "rlottie could not parse the sticker"),
        };
        let total = animation.totalframe().max(1);
        let mut surface = rlottie::Surface::new(rlottie::Size {
            width: size.0 as usize,
            height: size.1 as usize,
        });
        if looped(key) {
            return render_loop(&ctx, key, &worker, loop_plan(fps, total, size), fps, |number| {
                animation.render(number.min(total - 1), &mut surface);
                Ok(Some(to_color_image(&surface, size)))
            });
        }
        let started = Instant::now();
        let mut last = None;
        let mut cache = FrameCache::new(FRAME_CACHE_FRAMES);
        while !worker.stop.load(Ordering::Relaxed)
            && manager().lock().unwrap().players.contains_key(&key)
        {
            let elapsed = started.elapsed().as_secs_f64();
            if last.is_some() && finished_once(key, elapsed, fps, total) {
                worker.done.store(true, Ordering::Release);
                ctx.request_repaint();
                break;
            }
            let (number, deadline) = playback_sample(elapsed, fps, total);
            if last != Some(number) {
                // Loop passes replay from the LRU once a frame is cached; only
                // misses pay a rlottie render.
                let (image, render_ms) = if let Some(image) = cache.get(number) {
                    PERF.cache_hits.fetch_add(1, Ordering::Relaxed);
                    (image, 0.0)
                } else {
                    let started_frame = Instant::now();
                    animation.render(number, &mut surface);
                    let image = to_color_image(&surface, size);
                    let render_ms = started_frame.elapsed().as_secs_f64() * 1000.0;
                    let image = Arc::new(image);
                    cache.put(number, image.clone());
                    (image, render_ms)
                };
                let mut ring = worker.frames.lock().unwrap();
                if ring.len() >= FRAME_RING {
                    ring.pop_front();
                }
                ring.push_back(Frame { number, image, render_ms });
                drop(ring);
                last = Some(number);
                ctx.request_repaint();
            }
            // Sleep to the next declared frame boundary, waking early enough to
            // check `stop`.
            let next = Duration::try_from_secs_f64(deadline).unwrap_or(Duration::MAX);
            let wait = next.saturating_sub(started.elapsed());
            std::thread::sleep(wait.min(Duration::from_millis(20)).max(Duration::from_millis(2)));
        }
    }
}

/// Renders a whole loop as fast as the worker can and hands it to the player.
fn render_loop(
    ctx: &Context,
    key: Key,
    worker: &Arc<Worker>,
    (count, rate): (usize, f64),
    fps: f64,
    mut render: impl FnMut(usize) -> Result<Option<ColorImage>, String>,
) {
    let mut frames = Vec::with_capacity(count);
    for index in 0..count {
        if worker.stop.load(Ordering::Relaxed) {
            return;
        }
        let started = Instant::now();
        match render((index as f64 * fps / rate + 1e-6) as usize) {
            Ok(Some(image)) => frames.push(Arc::new(image)),
            Ok(None) => break,
            Err(error) => return fail(ctx, key, &error),
        }
        PERF.add(started.elapsed().as_secs_f64() * 1000.0, 0.0);
    }
    if frames.is_empty() {
        return fail(ctx, key, "no frames");
    }
    finish_loop(ctx, key, worker, frames, rate);
}

/// Stores a rendered loop and frees its worker slot, painted or not.
fn finish_loop(ctx: &Context, key: Key, worker: &Arc<Worker>, frames: Vec<Arc<ColorImage>>, rate: f64) {
    let mut manager = manager().lock().unwrap();
    if let Some(player) = manager.players.get_mut(&key)
        && player.worker.as_ref().is_some_and(|current| Arc::ptr_eq(current, worker))
    {
        player.worker = None;
        player.active_since = None;
        player.waiting_since = None;
        // Any texture so far belongs to the previous render.
        player.texture = None;
        player.replay = Some(Loop { frames, rate, start: shared_tick(Instant::now()).0 });
    }
    drop(manager);
    ctx.request_repaint();
}

/// Decodes and paces a video sticker: same worker shape as the Lottie
/// loop, but frames come from the libav pull decoder and the loop position
/// is a frame index the decoder seeks to (rewinds included). The LRU fills
/// on the first pass, so later loop passes replay from cache and rarely
/// touch the decoder.
fn run_webm_worker(
    key: Key,
    bytes: Vec<u8>,
    size: (u32, u32),
    ctx: Context,
    worker: Arc<Worker>,
) {
    let mut decoder = match crate::webm_decode::StickerDecoder::open(bytes, size.0, size.1) {
        Ok(decoder) => decoder,
        Err(error) => return fail(&ctx, key, &error),
    };
    let fps = if decoder.fps() > 0.0 {
        decoder.fps()
    } else {
        FPS_CAP
    };
    if looped(key) {
        let plan = loop_plan(fps, decoder.frames(), size);
        return render_loop(&ctx, key, &worker, plan, fps, |number| {
            let image = decoder.frame_at(number)?;
            // The frame count is an estimate until the first pass ends; past
            // the real end this was already the next pass.
            Ok((!decoder.counted() || number < decoder.frames()).then_some(image))
        });
    }
    let started = Instant::now();
    let mut last = None;
    let mut cache = FrameCache::new(FRAME_CACHE_FRAMES);
    while !worker.stop.load(Ordering::Relaxed)
        && manager().lock().unwrap().players.contains_key(&key)
    {
        let elapsed = started.elapsed().as_secs_f64();
        if last.is_some() && finished_once(key, elapsed, fps, decoder.frames()) {
            worker.done.store(true, Ordering::Release);
            ctx.request_repaint();
            break;
        }
        let (number, deadline) = playback_sample(elapsed, fps, decoder.frames());
        if last != Some(number) {
            let (image, render_ms) = if let Some(image) = cache.get(number) {
                PERF.cache_hits.fetch_add(1, Ordering::Relaxed);
                (image, 0.0)
            } else {
                let started_frame = Instant::now();
                let image = match decoder.frame_at(number) {
                    Ok(image) => image,
                    // A mid-loop decode failure puts the sticker back on
                    // its static preview; nothing blocks, nothing panics.
                    Err(error) => return fail(&ctx, key, &error),
                };
                let render_ms = started_frame.elapsed().as_secs_f64() * 1000.0;
                let image = Arc::new(image);
                cache.put(number, image.clone());
                (image, render_ms)
            };
            let mut ring = worker.frames.lock().unwrap();
            if ring.len() >= FRAME_RING {
                ring.pop_front();
            }
            ring.push_back(Frame { number, image, render_ms });
            drop(ring);
            last = Some(number);
            ctx.request_repaint();
        }
        // Sleep to the next frame boundary, waking early enough to check
        // `stop` (identical pacing to the Lottie loop).
        let next = Duration::try_from_secs_f64(deadline).unwrap_or(Duration::MAX);
        let wait = next.saturating_sub(started.elapsed());
        std::thread::sleep(wait.min(Duration::from_millis(20)).max(Duration::from_millis(2)));
    }
}

/// rlottie reuses the model it parsed under the same cache key, so the key
/// must tell the animations apart.
#[cfg(feature = "lottie")]
fn parse_lottie(json: String) -> Option<rlottie::Animation> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    json.hash(&mut hasher);
    rlottie::Animation::from_data(json, hasher.finish().to_string(), "")
}

/// Gunzips a `.tgs` payload into its Lottie JSON.
fn gunzip(bytes: &[u8]) -> Result<String, String> {
    let mut decoder = flate2::read::GzDecoder::new(bytes);
    let mut json = String::new();
    std::io::Read::read_to_string(&mut decoder, &mut json)
        .map_err(|error| format!("gunzip failed: {error}"))?;
    Ok(json)
}

/// Decodes a still custom emoji (a `.webp` document) into one frame at
/// `size`, the way the UI thread would show a downloaded picture.
fn still_frame(bytes: &[u8], size: (u32, u32)) -> Option<ColorImage> {
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let scaled = image::imageops::thumbnail(&image, size.0, size.1);
    Some(crate::color_image(scaled))
}

/// Declared framerate from the Lottie header, without an `Animation`.
fn head_framerate(json: &str) -> Option<f64> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    value.get("fr")?.as_f64().filter(|fr| *fr > 0.0)
}

fn render_size(side: f32, ppp: f32) -> (u32, u32) {
    let physical = (side * ppp).round().clamp(16.0, MAX_RENDER_SIDE as f32) as u32;
    let physical = physical + (physical % 2);
    (physical, physical)
}

/// rlottie hands out premultiplied BGRA; egui wants premultiplied RGBA.
#[cfg(feature = "lottie")]
fn to_color_image(surface: &rlottie::Surface, size: (u32, u32)) -> ColorImage {
    let data = surface.data();
    let mut pixels = Vec::with_capacity(data.len() * 4);
    for pixel in data {
        pixels.push(pixel.r);
        pixels.push(pixel.g);
        pixels.push(pixel.b);
        pixels.push(pixel.a);
    }
    ColorImage::from_rgba_premultiplied([size.0 as usize, size.1 as usize], &pixels)
}

/// Rolling per-second averages, printed while `RUSTGRAM_STICKER_PERF` is set.
fn log_perf() {
    let last = LAST_PERF_LOG.get_or_init(|| Mutex::new((Instant::now(), 0u32, 0u64)));
    let mut last = last.lock().unwrap();
    let (since, last_samples, last_hits) = *last;
    if since.elapsed() < Duration::from_secs(1) {
        return;
    }
    let (samples, render, upload) = PERF.totals();
    let hits = PERF.cache_hits.load(Ordering::Relaxed);
    *last = (Instant::now(), samples, hits);
    if samples > last_samples {
        let players = manager().lock().unwrap().players.len();
        eprintln!(
            "sticker_anim: render {render:.2} ms/frame, upload {upload:.2} ms/frame, {} frames/s ({} from cache), ui frame {:.1} ms, {players} players",
            samples - last_samples,
            (hits - last_hits) as u32,
            PERF.ui_ms(),
        );
    }
}

/// Aggregates the collected numbers for tests and diagnostics.
pub fn perf_totals() -> (u32, f64, f64) {
    PERF.totals()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use egui::Color32;

    #[test]
    fn visible_waiters_take_one_worker_slot_in_stable_round_robin_order() {
        let now = Instant::now();
        let make_player = |key: Key, active_since, waiting_since| Player {
            key,
            source: Source::Fixture(PathBuf::new()),
            fetching: false,
            failed: false,
            demoted_until: None,
            waiting_since,
            active_since,
            worker: active_since.map(|_| {
                Arc::new(Worker {
                    stop: AtomicBool::new(false),
                    done: AtomicBool::new(false),
                    frames: Mutex::new(VecDeque::new()),
                })
            }),
            texture: None,
            replay: None,
            rendered_at: (64, 64),
            last_seen: now,
        };
        let mut players = HashMap::new();
        for offset in 0..ACTIVE_LIMIT {
            players.insert(
                Key::Message(0, offset as i32),
                make_player(
                    Key::Message(0, offset as i32),
                    Some(now - Duration::from_millis((ACTIVE_LIMIT - offset) as u64)),
                    None,
                ),
            );
        }
        players.insert(
            Key::Message(0, 20),
            make_player(
                Key::Message(0, 20),
                None,
                Some(now - Duration::from_secs(2)),
            ),
        );
        players.insert(
            Key::Message(0, 21),
            make_player(
                Key::Message(0, 21),
                None,
                Some(now - Duration::from_secs(1)),
            ),
        );
        let mut manager = Manager {
            telegram: None,
            io: None,
            players,
            standard: HashMap::new(),
            pack_pending: false,
            retry_pack: None,
            flood_until: None,
            last_rotation: now - ACTIVE_SLICE,
            admitted: None,
        };

        assert_eq!(sweep(&mut manager, now), Some(Key::Message(0, 20)));
        assert!(manager.players[&Key::Message(0, 0)].worker.is_none());
        assert!(manager.players[&Key::Message(0, 20)].worker.is_none());
        manager.players.get_mut(&Key::Message(0, 20)).unwrap().worker = Some(Arc::new(Worker {
            stop: AtomicBool::new(false),
            done: AtomicBool::new(false),
            frames: Mutex::new(VecDeque::new()),
        }));
        {
            let promoted = manager.players.get_mut(&Key::Message(0, 20)).unwrap();
            promoted.active_since = Some(now);
            promoted.waiting_since = None;
        }

        let later = now + ACTIVE_SLICE;
        for player in manager.players.values_mut() {
            player.last_seen = later;
        }
        assert_eq!(sweep(&mut manager, later), Some(Key::Message(0, 21)));
        assert!(manager.players[&Key::Message(0, 1)].worker.is_none());
        assert!(manager.players[&Key::Message(0, 20)].worker.is_some());
        manager.players.get_mut(&Key::Message(0, 21)).unwrap().worker = Some(Arc::new(Worker {
            stop: AtomicBool::new(false),
            done: AtomicBool::new(false),
            frames: Mutex::new(VecDeque::new()),
        }));
        {
            let promoted = manager.players.get_mut(&Key::Message(0, 21)).unwrap();
            promoted.active_since = Some(later);
            promoted.waiting_since = None;
        }
        assert_eq!(
            manager
                .players
                .values()
                .filter(|player| player.worker.is_some())
                .count(),
            ACTIVE_LIMIT
        );
    }

    const LOTTIE: &str = r##"{
      "v": "5.7.4", "fr": 60, "ip": 0, "op": 120, "w": 256, "h": 256, "nm": "t",
      "layers": [
        {
          "ddd": 0, "ind": 1, "ty": 4, "nm": "ball", "ip": 0, "op": 120, "st": 0,
          "ks": {
            "o": {"a": 0, "k": 100},
            "p": {"a": 1, "k": [
              {"t": 0, "s": [128, 60], "e": [128, 196], "i": {"x": 0.5, "y": 1}, "o": {"x": 0.5, "y": 0}},
              {"t": 60, "s": [128, 196], "e": [128, 60], "i": {"x": 0.5, "y": 1}, "o": {"x": 0.5, "y": 0}},
              {"t": 120, "s": [128, 60]}
            ]},
            "a": {"a": 0, "k": [0, 0]},
            "s": {"a": 0, "k": [100, 100]}
          },
          "shapes": [
            {
              "ty": "gr", "nm": "g",
              "it": [
                {"ty": "el", "p": {"a": 0, "k": [0, 0]}, "s": {"a": 0, "k": [120, 120]}},
                {"ty": "fl", "c": {"a": 0, "k": [0.2, 0.6, 0.9, 1]}, "o": {"a": 0, "k": 100}},
                {"ty": "tr", "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]}, "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": 0}, "o": {"a": 0, "k": 100}}
              ]
            }
          ]
        }
      ]
    }"##;

    /// Empties the picker's cache, as in a fresh process. Other tests' keys
    /// stay: the manager is shared.
    pub(crate) fn forget_players() {
        manager()
            .lock()
            .unwrap()
            .players
            .retain(|key, _| !matches!(key, Key::Panel(_) | Key::StandardEmoji(_)));
    }

    pub(crate) fn tgs_bytes() -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut encoder, LOTTIE.as_bytes()).unwrap();
        encoder.finish().unwrap()
    }

    #[cfg(feature = "lottie")]
    #[test]
    fn two_animations_do_not_share_one_model() {
        let short = gunzip(&tgs_bytes()).unwrap();
        let long = short.replacen("\"op\": 120", "\"op\": 240", 1);
        assert_ne!(short, long);
        let frames = |json: &str| parse_lottie(json.to_owned()).expect("parse").totalframe();
        let first = frames(&short);
        assert_ne!(frames(&long), first);
        assert_eq!(frames(&short), first);
    }

    #[test]
    fn gunzips_declared_framerate() {
        let decoded = gunzip(&tgs_bytes()).unwrap();
        assert_eq!(head_framerate(&decoded), Some(60.0));
        assert!(head_framerate("{\"op\": 90}").is_none());
    }

    #[test]
    fn playback_wakes_at_the_fps_cap_not_the_declared_rate() {
        let ctx = Context::default();
        let worker = Arc::new(Worker {
            stop: AtomicBool::new(false),
            done: AtomicBool::new(false),
            frames: Mutex::new((0..FRAME_RING + 2)
                .map(|number| Frame {
                    number,
                    image: ColorImage::new([4, 4], vec![Color32::WHITE; 16]).into(),
                    render_ms: 1.0,
                })
                .collect()),
        });
        let mut player = Player {
            key: Key::Fixture(0),
            source: Source::Fixture(PathBuf::new()),
            fetching: false,
            failed: false,
            demoted_until: None,
            waiting_since: None,
            active_since: Some(Instant::now()),
            worker: Some(worker),
            texture: None,
            replay: None,
            rendered_at: (64, 64),
            last_seen: Instant::now(),
        };
        let mut texture = None;
        let mut repaint = None;
        collect(&ctx, &mut player, &mut texture, &mut repaint);
        // Only the newest frame needs uploading.
        assert_eq!(player.texture.as_ref().unwrap().1, FRAME_RING + 1);
        assert!(texture.is_some());
        // The wake-up matches the cap, not the sticker's 60 fps.
        assert_eq!(repaint, Some(Duration::from_secs_f64(1.0 / FPS_CAP)));
    }

    #[test]
    fn a_finished_still_worker_releases_its_active_slot() {
        let ctx = Context::default();
        let worker = Arc::new(Worker {
            stop: AtomicBool::new(false),
            done: AtomicBool::new(true),
            frames: Mutex::new((0..2)
                .map(|number| Frame {
                    number,
                    image: ColorImage::new([4, 4], vec![Color32::WHITE; 16]).into(),
                    render_ms: 1.0,
                })
                .collect()),
        });
        let mut player = Player {
            key: Key::Emoji(1001),
            source: Source::Emoji(1001),
            fetching: false,
            failed: false,
            demoted_until: None,
            waiting_since: None,
            active_since: Some(Instant::now()),
            worker: Some(worker),
            texture: None,
            replay: None,
            rendered_at: (32, 32),
            last_seen: Instant::now(),
        };
        let mut texture = None;
        let mut repaint = None;
        collect(&ctx, &mut player, &mut texture, &mut repaint);
        // The newest frame stays visible while the worker goes away: no
        // active slot is held and the settled texture keeps painting.
        assert!(player.worker.is_none());
        assert!(player.texture.is_some());
        assert!(texture.is_some());
        player.source = Source::Fixture(PathBuf::new());
        start_if_needed(&mut player, (32, 32), ctx, None, None);
        assert!(player.worker.is_none());
    }

    #[test]
    fn worker_start_failure_releases_the_active_slot_and_keeps_preview_state() {
        let now = Instant::now();
        let mut player = Player {
            key: Key::Fixture(0),
            source: Source::Fixture(PathBuf::new()),
            fetching: false,
            failed: false,
            demoted_until: None,
            waiting_since: None,
            active_since: Some(now),
            worker: Some(Arc::new(Worker {
                stop: AtomicBool::new(false),
                done: AtomicBool::new(false),
                frames: Mutex::new(VecDeque::new()),
            })),
            texture: None,
            replay: None,
            rendered_at: (64, 64),
            last_seen: now,
        };

        mark_failed(&mut player);

        assert!(player.failed);
        assert!(!player.fetching);
        assert!(player.worker.is_none());
        assert!(player.active_since.is_none());
        assert!(player.waiting_since.is_none());
    }

    #[test]
    fn decodes_a_still_emoji_into_one_frame() {
        let image = image::RgbaImage::from_pixel(48, 48, image::Rgba([10, 200, 30, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let frame = still_frame(&png, (32, 32)).expect("a picture decodes");
        assert_eq!(frame.size, [32, 32]);
        let painted = frame.pixels.iter().filter(|pixel| pixel.a() > 0).count();
        assert!(painted > 0, "the thumbnail must keep the picture");
        // Not a gzipped payload: the Lottie path would refuse it.
        assert!(gunzip(&png).is_err());
    }

    #[test]
    fn rejects_emoji_without_a_document() {
        let ctx = Context::default();
        assert!(emoji_frame(&ctx, 0, 24.0).is_none());
        assert!(emoji_frame(&ctx, -7, 24.0).is_none());
    }

    /// A shape with more cells than rlottie's 16 KiB pool makes its rasterizer
    /// `longjmp` out and split the shape, which ended the process on Windows.
    #[cfg(feature = "lottie")]
    #[test]
    fn renders_a_shape_that_overflows_the_raster_pool() {
        let points: Vec<_> = (0..400)
            .map(|i| if i % 2 == 0 { format!("[{},2]", i % 200) } else { format!("[{},198]", (i * 7) % 200) })
            .collect();
        let zeros = vec!["[0,0]"; points.len()].join(",");
        let json = format!(
            r#"{{"v":"5.5.2","fr":30,"ip":0,"op":30,"w":200,"h":200,"layers":[{{"ty":4,"ip":0,"op":30,"st":0,"ks":{{}},"shapes":[{{"ty":"gr","it":[{{"ty":"sh","ks":{{"a":0,"k":{{"c":true,"v":[{}],"i":[{zeros}],"o":[{zeros}]}}}}}},{{"ty":"fl","c":{{"a":0,"k":[1,0,0,1]}},"o":{{"a":0,"k":100}}}},{{"ty":"tr"}}]}}]}}]}}"#,
            points.join(",")
        );
        let mut animation = rlottie::Animation::from_data(json, "overflow", "").expect("parse");
        let mut surface = rlottie::Surface::new(rlottie::Size { width: 200, height: 200 });
        animation.render(0, &mut surface);
        assert!(surface.data().iter().any(|pixel| pixel.a > 0), "nothing was drawn");
    }

    #[cfg(feature = "lottie")]
    #[test]
    fn renders_lottie_frames_as_premultiplied_pixels() {
        let json = gunzip(&tgs_bytes()).unwrap();
        let mut animation = rlottie::Animation::from_data(json, "t", "").expect("parse");
        let size = (64, 64);
        let mut surface = rlottie::Surface::new(rlottie::Size {
            width: size.0 as usize,
            height: size.1 as usize,
        });
        // The ball crosses the middle of the viewport at the halfway frame.
        let total = animation.totalframe();
        animation.render(total / 2, &mut surface);
        let image = to_color_image(&surface, size);
        assert_eq!(image.size, [64, 64]);
        let painted = image.pixels.iter().filter(|pixel| pixel.a() == 255).count();
        assert!(painted > 100, "expected a painted ball, got {painted}");
        // Opaque blue: premultiplied equals plain values at full alpha. The
        // ball sits at (32, 49) here: its keyframe midpoint (128, 196) on the
        // 256 px canvas, quartered by the 64 px render, radius 15 px.
        let ball = image.pixels[49 * 64 + 32];
        assert_eq!(ball.a(), 255, "ball center must be opaque");
        assert_eq!(ball.r(), 51);
        assert_eq!(ball.g(), 153);
        assert!(ball.b() >= 228);
    }

    #[test]
    fn render_size_stays_bounded_and_even() {
        assert_eq!(render_size(58.0, 1.0), (58, 58));
        assert_eq!(render_size(220.0, 1.0), (220, 220));
        assert_eq!(render_size(220.0, 2.0), (440, 440));
        assert_eq!(render_size(220.0, 8.0), (512, 512));
        assert_eq!(render_size(0.0, 1.0), (16, 16));
    }

    #[test]
    fn perf_totals_average_the_samples() {
        let perf = Perf {
            samples: AtomicU32::new(0),
            render_us: AtomicU64::new(0),
            upload_us: AtomicU64::new(0),
            cache_hits: AtomicU64::new(0),
            ui_us: AtomicU64::new(0),
            ui_samples: AtomicU32::new(0),
        };
        perf.add(2.0, 4.0);
        perf.add(4.0, 8.0);
        let (samples, render, upload) = perf.totals();
        assert_eq!(samples, 2);
        assert_eq!(render, 3.0);
        assert_eq!(upload, 6.0);
        perf.add_ui_frame(16.0);
        perf.add_ui_frame(8.0);
        assert_eq!(perf.ui_ms(), 12.0);
    }

    #[test]
    fn frame_cache_evicts_lru_and_honors_both_bounds() {
        let frame_at = |tint: u8| ColorImage::new([4, 4], vec![Color32::from_gray(tint); 16]);
        let mut cache = FrameCache::new(FRAME_CACHE_FRAMES);
        // Fill to the frame cap: a hit keeps a frame alive past its turn.
        for number in 0..FRAME_CACHE_FRAMES {
            cache.put(number, frame_at(number as u8));
        }
        assert_eq!(cache.len(), FRAME_CACHE_FRAMES);
        // Touching frame 0 makes it the most recent, so 1 evicts first.
        let first = cache.get(0).unwrap();
        assert!(Arc::ptr_eq(&first, &cache.get(0).unwrap()));
        cache.put(FRAME_CACHE_FRAMES, frame_at(0));
        assert!(cache.get(0).is_some(), "recently used frame must survive");
        assert!(cache.get(1).is_none(), "untouched frame must evict first");
        // A frame larger than the whole byte budget never enters the cache.
        let huge = ColorImage::new(
            [(FRAME_CACHE_BYTES / 4 + 1) as usize, 1],
            vec![Color32::WHITE; FRAME_CACHE_BYTES / 4 + 1],
        );
        cache.put(999, huge);
        assert!(cache.get(999).is_none());
        // The byte bound: 1 MiB frames cap the cache at 16 entries.
        let mut big = FrameCache::new(FRAME_CACHE_FRAMES);
        let mib = ColorImage::new([512, 512], vec![Color32::WHITE; 512 * 512]);
        for number in 0..24 {
            big.put(number, mib.clone());
        }
        assert_eq!(big.len(), FRAME_CACHE_BYTES / (512 * 512 * 4));
    }

    #[test]
    fn inline_emoji_cache_holds_whole_small_loops() {
        let frame_at = |tint: u8| ColorImage::new([4, 4], vec![Color32::from_gray(tint); 16]);
        let mut cache = FrameCache::new(FRAME_CACHE_FRAMES_INLINE);
        // A long inline loop (a 5 s animation at 60 fps) fits entirely.
        for number in 0..FRAME_CACHE_FRAMES_INLINE {
            cache.put(number, frame_at(number as u8));
        }
        assert_eq!(cache.len(), FRAME_CACHE_FRAMES_INLINE);
        assert!(cache.get(0).is_some());
        assert!(cache.get(FRAME_CACHE_FRAMES_INLINE - 1).is_some());
        // The shared byte budget still rules over big frames.
        let mib = ColorImage::new([512, 512], vec![Color32::WHITE; 512 * 512]);
        for number in 0..24 {
            cache.put(number, mib.clone());
        }
        assert_eq!(cache.len(), FRAME_CACHE_BYTES / (512 * 512 * 4));
    }

    #[test]
    fn a_loop_keeps_its_duration_within_the_byte_budget() {
        // Telegram's longest emoji and sticker, 3 s, at the source's pace.
        assert_eq!(loop_plan(60.0, 180, (64, 64)), (90, 30.0));
        assert_eq!(loop_plan(24.0, 48, (64, 64)), (48, 24.0));
        // Larger frames lower the rate; the loop still lasts 3 s.
        let (count, rate) = loop_plan(60.0, 180, (LOOP_SIDE, LOOP_SIDE));
        assert!(count * (LOOP_SIDE * LOOP_SIDE * 4) as usize <= LOOP_BYTES);
        assert!((15.0..30.0).contains(&rate) && (count as f64 / rate - 3.0).abs() < 1e-9);
        assert_eq!(loop_plan(30.0, 1, (64, 64)).0, 1);
    }

    #[test]
    fn opening_a_window_takes_half_of_the_streaming_workers_at_once() {
        let now = Instant::now();
        let player = |key, worker: bool| Player {
            key,
            source: Source::Fixture(PathBuf::new()),
            fetching: false,
            failed: false,
            demoted_until: None,
            waiting_since: (!worker).then_some(now),
            active_since: worker.then_some(now),
            worker: worker.then(|| {
                Arc::new(Worker {
                    stop: AtomicBool::new(false),
                    done: AtomicBool::new(false),
                    frames: Mutex::new(VecDeque::new()),
                })
            }),
            texture: None,
            replay: None,
            rendered_at: (64, 64),
            last_seen: now,
        };
        let mut manager = Manager {
            telegram: None,
            io: None,
            players: HashMap::new(),
            standard: HashMap::new(),
            pack_pending: false,
            retry_pack: None,
            flood_until: None,
            last_rotation: now,
            admitted: None,
        };
        for id in 0..ACTIVE_LIMIT as i32 {
            let key = Key::Message(0, id);
            manager.players.insert(key, player(key, true));
        }
        for id in 0..20 {
            manager.players.insert(Key::Panel(id), player(Key::Panel(id), false));
        }
        let mut started = 0;
        while let Some(key) = sweep(&mut manager, now) {
            assert!(looped(key));
            manager.players.insert(key, player(key, true));
            started += 1;
        }
        assert_eq!(started, ACTIVE_LIMIT / 2);
        // A flood wait holds every waiter back.
        manager.players.retain(|key, _| *key == Key::Panel(0));
        manager.players.insert(Key::Panel(0), player(Key::Panel(0), false));
        assert_eq!(sweep(&mut manager, now), Some(Key::Panel(0)));
        manager.flood_until = Some(now + Duration::from_secs(5));
        assert_eq!(sweep(&mut manager, now), None);
    }

    #[test]
    fn power_policy_stops_sticker_and_emoji_workers_granularly() {
        let now = Instant::now();
        let sticker_key = Key::Message(990_001, 1);
        let emoji_key = Key::Emoji(990_002);
        let sticker_worker = Arc::new(Worker {
            stop: AtomicBool::new(false),
            done: AtomicBool::new(false),
            frames: Mutex::new(VecDeque::new()),
        });
        let emoji_worker = Arc::new(Worker {
            stop: AtomicBool::new(false),
            done: AtomicBool::new(false),
            frames: Mutex::new(VecDeque::new()),
        });
        {
            let mut mgr = manager().lock().unwrap();
            mgr.players.insert(
                sticker_key,
                Player {
                    key: sticker_key,
                    source: Source::Message(990_001, 1),
                    fetching: false,
                    failed: false,
                    demoted_until: None,
                    waiting_since: None,
                    active_since: Some(now),
                    worker: Some(sticker_worker.clone()),
                    texture: None,
                    replay: None,
                    rendered_at: (64, 64),
                    last_seen: now,
                },
            );
            mgr.players.insert(
                emoji_key,
                Player {
                    key: emoji_key,
                    source: Source::Emoji(990_002),
                    fetching: false,
                    failed: false,
                    demoted_until: None,
                    waiting_since: None,
                    active_since: Some(now),
                    worker: Some(emoji_worker.clone()),
                    texture: None,
                    replay: None,
                    rendered_at: (32, 32),
                    last_seen: now,
                },
            );
        }

        // Disabling stickers stops only sticker workers; emoji keeps running.
        apply_power_policy(false, true);
        assert!(sticker_worker.stop.load(Ordering::Relaxed));
        assert!(!emoji_worker.stop.load(Ordering::Relaxed));

        // Disabling emoji (or suspending) stops emoji workers too.
        apply_power_policy(false, false);
        assert!(emoji_worker.stop.load(Ordering::Relaxed));

        // Clean up test keys from the shared manager.
        let mut mgr = manager().lock().unwrap();
        mgr.players.remove(&sticker_key);
        mgr.players.remove(&emoji_key);
    }

    #[test]
    fn disabled_stickers_and_emoji_request_no_repaints() {
        let ctx = Context::default();
        let mut settings = crate::power::PowerSavingSettings::default();
        settings.stickers = false;
        settings.emoji = false;
        crate::power::sync_context(
            &ctx,
            &settings,
            crate::power::WindowState::Active,
            false,
            false,
        );
        let row = MessageRow {
            id: 42,
            peer_id: 77,
            sender_id: None,
            sender_name: String::new(),
            sender_photo: None,
            unread_mention: false,
            media_unread: false,
            sender_rank: String::new(),
            date: 0,
            text: "🔥".into(),
            kind: "sticker".into(),
            sticker_emoji: "🔥".into(),
            special_media: None,
            outgoing: false,
            protected: false,
            expires: false,
            edited: false,
            send_state: Default::default(),
            image_w: 128,
            image_h: 128,
            file_name: "demo.tgs".into(),
            file_size: 1024,
            playable: true,
            duration: 0,
            waveform: Vec::new(),
            track: String::new(),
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
        };
        for _ in 0..2 {
            let mut bootstrap = ctx.run_ui(egui::RawInput::default(), |_| {});
            bootstrap.textures_delta.clear();
        }
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let area = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(128.0, 128.0));
            assert!(bubble_frame(ui.ctx(), area, &row).is_none());
            assert!(emoji_frame(ui.ctx(), 990_003, 24.0).is_none());
            assert!(picker_emoji(ui.ctx(), "🔥").is_none());
        });
        out.textures_delta.clear();
        let delay = out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|vp| vp.repaint_delay)
            .unwrap_or(Duration::MAX);
        assert_eq!(delay, Duration::MAX);
    }
}

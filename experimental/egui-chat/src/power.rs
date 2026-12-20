//! Smart power saving: granular media/animation/prefetch controls, hidden or
//! minimized visual suspension with clean resume, configurable texture budget,
//! and opt-in repaint diagnostics without any idle timer.

use std::collections::VecDeque;

use eframe::egui;
use serde::{Deserialize, Serialize};

/// Default decoded-texture cache budget in MiB (matches historical 128 MiB cap).
pub const DEFAULT_TEXTURE_BUDGET_MB: u32 = 128;
pub const MIN_TEXTURE_BUDGET_MB: u32 = 16;
pub const MAX_TEXTURE_BUDGET_MB: u32 = 1024;
pub const TEXTURE_BUDGET_PRESETS_MB: [u32; 5] = [32, 64, 128, 256, 512];

const MAX_TRANSITION_LOG: usize = 16;

fn default_true() -> bool {
    true
}

fn default_texture_budget_mb() -> u32 {
    DEFAULT_TEXTURE_BUDGET_MB
}

/// Persisted smart power-saving preferences.
///
/// By default, all visual categories remain enabled while the window is
/// visible, and visual work is automatically suspended while the window is
/// minimized or hidden to the system tray. Turning [`Self::enabled`] on acts as
/// a master override that pauses all six categories at once without erasing
/// individual choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct PowerSavingSettings {
    /// Master switch: when true, pauses GIFs, video autoplay, animated
    /// stickers, animated emoji, UI effects and background prefetching.
    pub enabled: bool,
    /// Suspend visual work automatically while the window is minimized or
    /// hidden to tray, and resume cleanly when visible again.
    #[serde(default = "default_true")]
    pub suspend_when_hidden: bool,
    /// Granular toggle for inline and picker animated GIFs.
    #[serde(default = "default_true")]
    pub gifs: bool,
    /// Granular toggle for inline video and round-video autoplay.
    #[serde(default = "default_true")]
    pub videos: bool,
    /// Granular toggle for animated `.tgs`/`.webm` stickers in chats & panels.
    #[serde(default = "default_true")]
    pub stickers: bool,
    /// Granular toggle for animated custom/standalone/hover emoji.
    #[serde(default = "default_true")]
    pub emoji: bool,
    /// Granular toggle for UI transitions, ripples, fades and spoiler shimmer.
    #[serde(default = "default_true")]
    pub effects: bool,
    /// Granular toggle for background history, thumbnail and clip prefetching.
    #[serde(default = "default_true")]
    pub prefetch: bool,
    /// Configurable decoded-texture cache budget in MiB (`16..=1024`).
    #[serde(default = "default_texture_budget_mb")]
    pub texture_budget_mb: u32,
    /// Opt-in repaint diagnostics panel; never schedules an idle repaint timer.
    pub repaint_diagnostics: bool,
}

impl Default for PowerSavingSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            suspend_when_hidden: true,
            gifs: true,
            videos: true,
            stickers: true,
            emoji: true,
            effects: true,
            prefetch: true,
            texture_budget_mb: DEFAULT_TEXTURE_BUDGET_MB,
            repaint_diagnostics: false,
        }
    }
}

/// High-level viewport visibility/focus state driving smart power saving.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WindowState {
    /// Window is visible and focused.
    #[default]
    Active,
    /// Window is visible on screen, but another window holds focus.
    Unfocused,
    /// Window is minimized or hidden to tray: visual work can be suspended.
    Suspended,
}

impl WindowState {
    pub fn from_viewport(focused: bool, minimized: bool, hidden: bool) -> Self {
        if minimized || hidden {
            Self::Suspended
        } else if focused {
            Self::Active
        } else {
            Self::Unfocused
        }
    }

    pub fn is_suspended(self) -> bool {
        matches!(self, Self::Suspended)
    }

    pub fn is_visible(self) -> bool {
        !self.is_suspended()
    }

    pub fn label(self, english: bool) -> &'static str {
        match (self, english) {
            (Self::Active, false) => "Ativa",
            (Self::Unfocused, false) => "Sem foco (visível)",
            (Self::Suspended, false) => "Suspensa (oculta/minimizada)",
            (Self::Active, true) => "Active",
            (Self::Unfocused, true) => "Unfocused (visible)",
            (Self::Suspended, true) => "Suspended (hidden/minimized)",
        }
    }
}

/// Core real-time services that MUST NOT be interrupted by focus loss or
/// hidden/minimized visual suspension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackgroundServices {
    pub audio: bool,
    pub calls: bool,
    pub messages: bool,
    pub presence: bool,
    pub notifications: bool,
}

impl BackgroundServices {
    pub const ALL_ACTIVE: Self = Self {
        audio: true,
        calls: true,
        messages: true,
        presence: true,
        notifications: true,
    };
}

impl PowerSavingSettings {
    pub fn normalized(mut self) -> Self {
        self.texture_budget_mb = self
            .texture_budget_mb
            .clamp(MIN_TEXTURE_BUDGET_MB, MAX_TEXTURE_BUDGET_MB);
        self
    }

    pub fn is_visually_suspended(&self, state: WindowState) -> bool {
        self.suspend_when_hidden && state.is_suspended()
    }

    pub fn allows_gifs(&self, state: WindowState) -> bool {
        !self.enabled && !self.is_visually_suspended(state) && self.gifs
    }

    pub fn allows_videos(&self, state: WindowState) -> bool {
        !self.enabled && !self.is_visually_suspended(state) && self.videos
    }

    pub fn allows_stickers(&self, state: WindowState) -> bool {
        !self.enabled && !self.is_visually_suspended(state) && self.stickers
    }

    pub fn allows_emoji(&self, state: WindowState) -> bool {
        !self.enabled && !self.is_visually_suspended(state) && self.emoji
    }

    pub fn allows_effects(&self, state: WindowState) -> bool {
        !self.enabled && !self.is_visually_suspended(state) && self.effects
    }

    pub fn allows_prefetch(&self, state: WindowState) -> bool {
        !self.enabled && !self.is_visually_suspended(state) && self.prefetch
    }

    /// Relative-timestamp idle refresh is disabled while visually suspended or
    /// when master power saving is enabled.
    pub fn allows_idle_timestamp_timer(&self, state: WindowState) -> bool {
        !self.enabled && !self.is_visually_suspended(state)
    }

    /// Main decoded-picture texture budget in bytes.
    pub fn texture_budget_bytes(&self) -> usize {
        let mb = self
            .texture_budget_mb
            .clamp(MIN_TEXTURE_BUDGET_MB, MAX_TEXTURE_BUDGET_MB) as usize;
        mb * 1024 * 1024
    }

    /// Proportional budget for chat-list preview thumbnails.
    pub fn preview_budget_bytes(&self) -> usize {
        (self.texture_budget_bytes() / 4).max(8 * 1024 * 1024)
    }

    /// Real-time background services stay active regardless of focus or
    /// visibility state.
    pub fn background_services(&self, _state: WindowState) -> BackgroundServices {
        BackgroundServices::ALL_ACTIVE
    }
}

/// Per-`egui::Context` runtime snapshot so helper modules (`motion`,
/// `appearance`, `bubble`, `sticker_anim`, `notifications`) can query active
/// power-saving decisions without global cross-test interference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimePolicy {
    pub state: WindowState,
    pub minimized: bool,
    pub hidden: bool,
    pub visually_suspended: bool,
    pub allow_gifs: bool,
    pub allow_videos: bool,
    pub allow_stickers: bool,
    pub allow_emoji: bool,
    pub allow_effects: bool,
    pub allow_prefetch: bool,
}

impl Default for RuntimePolicy {
    fn default() -> Self {
        Self {
            state: WindowState::Active,
            minimized: false,
            hidden: false,
            visually_suspended: false,
            allow_gifs: true,
            allow_videos: true,
            allow_stickers: true,
            allow_emoji: true,
            allow_effects: true,
            allow_prefetch: true,
        }
    }
}

impl RuntimePolicy {
    pub fn from_settings(
        settings: &PowerSavingSettings,
        state: WindowState,
        minimized: bool,
        hidden: bool,
    ) -> Self {
        Self {
            state,
            minimized,
            hidden,
            visually_suspended: settings.is_visually_suspended(state),
            allow_gifs: settings.allows_gifs(state),
            allow_videos: settings.allows_videos(state),
            allow_stickers: settings.allows_stickers(state),
            allow_emoji: settings.allows_emoji(state),
            allow_effects: settings.allows_effects(state),
            allow_prefetch: settings.allows_prefetch(state),
        }
    }
}

fn runtime_policy_id() -> egui::Id {
    egui::Id::new("rustgram-power-runtime-policy")
}

/// Publishes the effective runtime policy onto `ctx` for the current frame.
pub fn sync_context(
    ctx: &egui::Context,
    settings: &PowerSavingSettings,
    state: WindowState,
    minimized: bool,
    hidden: bool,
) -> RuntimePolicy {
    let policy = RuntimePolicy::from_settings(settings, state, minimized, hidden);
    ctx.data_mut(|data| data.insert_temp(runtime_policy_id(), policy));
    policy
}

pub fn runtime_policy(ctx: &egui::Context) -> RuntimePolicy {
    ctx.data(|data| data.get_temp::<RuntimePolicy>(runtime_policy_id()))
        .unwrap_or_default()
}

pub fn effects_allowed(ctx: &egui::Context) -> bool {
    runtime_policy(ctx).allow_effects
}

pub fn gifs_allowed(ctx: &egui::Context) -> bool {
    runtime_policy(ctx).allow_gifs
}

pub fn stickers_allowed(ctx: &egui::Context) -> bool {
    runtime_policy(ctx).allow_stickers
}

pub fn emoji_allowed(ctx: &egui::Context) -> bool {
    runtime_policy(ctx).allow_emoji
}

pub fn is_visually_suspended(ctx: &egui::Context) -> bool {
    runtime_policy(ctx).visually_suspended
}

/// True when the window is minimized or hidden to tray (not looking at the chat).
pub fn is_window_obscured(ctx: &egui::Context) -> bool {
    let policy = runtime_policy(ctx);
    policy.minimized || policy.hidden
}

/// Categorized cause of a frame or repaint request for optional diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum RepaintReason {
    UserInput = 0,
    LiveEventBatch = 1,
    AudioPlayback = 2,
    GifAnimation = 3,
    VideoPlayback = 4,
    StickerAnimation = 5,
    EmojiAnimation = 6,
    UiEffect = 7,
    Prefetch = 8,
    WindowResume = 9,
    TimestampRefresh = 10,
    Other = 11,
}

impl RepaintReason {
    pub const COUNT: usize = 12;
    pub const ALL: [Self; Self::COUNT] = [
        Self::UserInput,
        Self::LiveEventBatch,
        Self::AudioPlayback,
        Self::GifAnimation,
        Self::VideoPlayback,
        Self::StickerAnimation,
        Self::EmojiAnimation,
        Self::UiEffect,
        Self::Prefetch,
        Self::WindowResume,
        Self::TimestampRefresh,
        Self::Other,
    ];

    pub fn label(self, english: bool) -> &'static str {
        match (self, english) {
            (Self::UserInput, false) => "Entrada do usuário",
            (Self::LiveEventBatch, false) => "Lote de eventos ao vivo",
            (Self::AudioPlayback, false) => "Reprodução de áudio",
            (Self::GifAnimation, false) => "Animação de GIF",
            (Self::VideoPlayback, false) => "Reprodução de vídeo",
            (Self::StickerAnimation, false) => "Stickers animados",
            (Self::EmojiAnimation, false) => "Emoji animados",
            (Self::UiEffect, false) => "Efeitos de interface",
            (Self::Prefetch, false) => "Pré-carregamento",
            (Self::WindowResume, false) => "Retomada da janela",
            (Self::TimestampRefresh, false) => "Atualização de horários",
            (Self::Other, false) => "Outros",
            (Self::UserInput, true) => "User input",
            (Self::LiveEventBatch, true) => "Live event batch",
            (Self::AudioPlayback, true) => "Audio playback",
            (Self::GifAnimation, true) => "GIF animation",
            (Self::VideoPlayback, true) => "Video playback",
            (Self::StickerAnimation, true) => "Animated stickers",
            (Self::EmojiAnimation, true) => "Animated emoji",
            (Self::UiEffect, true) => "UI effects",
            (Self::Prefetch, true) => "Prefetching",
            (Self::WindowResume, true) => "Window resume",
            (Self::TimestampRefresh, true) => "Timestamp refresh",
            (Self::Other, true) => "Other",
        }
    }
}

/// Optional, zero-idle-timer repaint diagnostics recorder.
///
/// Recording and inspecting diagnostics never calls `request_repaint` or
/// `request_repaint_after`, so enabling diagnostics adds zero background wakeups.
#[derive(Clone, Debug, Default)]
pub struct RepaintDiagnostics {
    enabled: bool,
    frames: u64,
    by_reason: [u64; RepaintReason::COUNT],
    last_reason: Option<RepaintReason>,
    event_batches: u64,
    batched_events: u64,
    suspended_skips: u64,
    transitions: VecDeque<(WindowState, WindowState)>,
}

impl RepaintDiagnostics {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            ..Default::default()
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn record_frame(&mut self, has_user_input: bool) {
        if !self.enabled {
            return;
        }
        self.frames = self.frames.saturating_add(1);
        if has_user_input {
            self.record_reason(RepaintReason::UserInput);
        }
    }

    pub fn record_reason(&mut self, reason: RepaintReason) {
        if !self.enabled {
            return;
        }
        let slot = &mut self.by_reason[reason as usize];
        *slot = slot.saturating_add(1);
        self.last_reason = Some(reason);
    }

    pub fn record_event_batch(&mut self, event_count: usize) {
        if !self.enabled || event_count == 0 {
            return;
        }
        self.event_batches = self.event_batches.saturating_add(1);
        self.batched_events = self.batched_events.saturating_add(event_count as u64);
        self.record_reason(RepaintReason::LiveEventBatch);
    }

    pub fn record_suspended_skip(&mut self) {
        if !self.enabled {
            return;
        }
        self.suspended_skips = self.suspended_skips.saturating_add(1);
    }

    pub fn record_transition(&mut self, from: WindowState, to: WindowState) {
        if !self.enabled || from == to {
            return;
        }
        if self.transitions.len() >= MAX_TRANSITION_LOG {
            self.transitions.pop_front();
        }
        self.transitions.push_back((from, to));
    }

    pub fn reset(&mut self) {
        self.frames = 0;
        self.by_reason = [0; RepaintReason::COUNT];
        self.last_reason = None;
        self.event_batches = 0;
        self.batched_events = 0;
        self.suspended_skips = 0;
        self.transitions.clear();
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn count(&self, reason: RepaintReason) -> u64 {
        self.by_reason[reason as usize]
    }

    pub fn last_reason(&self) -> Option<RepaintReason> {
        self.last_reason
    }

    pub fn event_batches(&self) -> u64 {
        self.event_batches
    }

    pub fn batched_events(&self) -> u64 {
        self.batched_events
    }

    pub fn suspended_skips(&self) -> u64 {
        self.suspended_skips
    }

    pub fn transitions(&self) -> &VecDeque<(WindowState, WindowState)> {
        &self.transitions
    }

    pub fn total_reasons(&self) -> u64 {
        self.by_reason.iter().copied().sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_preserve_active_visuals_and_suspend_when_hidden() {
        let settings = PowerSavingSettings::default();
        assert!(!settings.enabled);
        assert!(settings.suspend_when_hidden);
        assert_eq!(settings.texture_budget_mb, DEFAULT_TEXTURE_BUDGET_MB);
        assert!(!settings.repaint_diagnostics);

        assert!(settings.allows_gifs(WindowState::Active));
        assert!(settings.allows_videos(WindowState::Active));
        assert!(settings.allows_stickers(WindowState::Active));
        assert!(settings.allows_emoji(WindowState::Active));
        assert!(settings.allows_effects(WindowState::Active));
        assert!(settings.allows_prefetch(WindowState::Active));

        // Hidden / minimized suspends all unnecessary visual work & prefetch.
        assert!(!settings.allows_gifs(WindowState::Suspended));
        assert!(!settings.allows_videos(WindowState::Suspended));
        assert!(!settings.allows_stickers(WindowState::Suspended));
        assert!(!settings.allows_emoji(WindowState::Suspended));
        assert!(!settings.allows_effects(WindowState::Suspended));
        assert!(!settings.allows_prefetch(WindowState::Suspended));
        assert!(!settings.allows_idle_timestamp_timer(WindowState::Suspended));
    }

    #[test]
    fn granular_toggles_and_master_override_work_independently() {
        let mut settings = PowerSavingSettings::default();
        settings.gifs = false;
        settings.stickers = false;
        settings.prefetch = false;

        assert!(!settings.allows_gifs(WindowState::Active));
        assert!(settings.allows_videos(WindowState::Active));
        assert!(!settings.allows_stickers(WindowState::Active));
        assert!(settings.allows_emoji(WindowState::Active));
        assert!(settings.allows_effects(WindowState::Active));
        assert!(!settings.allows_prefetch(WindowState::Active));

        // Master switch overrides everything off without erasing granular flags.
        settings.enabled = true;
        assert!(!settings.allows_videos(WindowState::Active));
        assert!(!settings.allows_emoji(WindowState::Active));
        assert!(!settings.allows_effects(WindowState::Active));
        assert!(!settings.allows_idle_timestamp_timer(WindowState::Active));

        // Disabling master restores granular choices cleanly.
        settings.enabled = false;
        assert!(!settings.allows_gifs(WindowState::Active));
        assert!(settings.allows_videos(WindowState::Active));
        assert!(settings.allows_emoji(WindowState::Active));
        assert!(settings.allows_effects(WindowState::Active));
    }

    #[test]
    fn focus_loss_and_suspension_never_disable_background_services() {
        let settings = PowerSavingSettings {
            enabled: true,
            suspend_when_hidden: true,
            ..Default::default()
        };
        for state in [
            WindowState::Active,
            WindowState::Unfocused,
            WindowState::Suspended,
        ] {
            let services = settings.background_services(state);
            assert_eq!(services, BackgroundServices::ALL_ACTIVE);
            assert!(services.audio);
            assert!(services.calls);
            assert!(services.messages);
            assert!(services.presence);
            assert!(services.notifications);
        }
    }

    #[test]
    fn viewport_transitions_classify_active_unfocused_and_suspended() {
        assert_eq!(WindowState::from_viewport(true, false, false), WindowState::Active);
        assert_eq!(WindowState::from_viewport(false, false, false), WindowState::Unfocused);
        assert_eq!(WindowState::from_viewport(false, true, false), WindowState::Suspended);
        assert_eq!(WindowState::from_viewport(true, true, false), WindowState::Suspended);
        assert_eq!(WindowState::from_viewport(false, false, true), WindowState::Suspended);
        assert_eq!(WindowState::from_viewport(true, false, true), WindowState::Suspended);
    }

    #[test]
    fn texture_budget_clamps_and_scales_preview_budget() {
        let low = PowerSavingSettings {
            texture_budget_mb: 1,
            ..Default::default()
        };
        assert_eq!(low.texture_budget_bytes(), 16 * 1024 * 1024);
        assert_eq!(low.preview_budget_bytes(), 8 * 1024 * 1024);

        let mid = PowerSavingSettings {
            texture_budget_mb: 64,
            ..Default::default()
        };
        assert_eq!(mid.texture_budget_bytes(), 64 * 1024 * 1024);
        assert_eq!(mid.preview_budget_bytes(), 16 * 1024 * 1024);

        let high = PowerSavingSettings {
            texture_budget_mb: 9999,
            ..Default::default()
        };
        assert_eq!(high.texture_budget_bytes(), 1024 * 1024 * 1024);
        assert_eq!(high.preview_budget_bytes(), 256 * 1024 * 1024);
    }

    #[test]
    fn context_policy_is_isolated_and_syncs_cleanly() {
        let ctx_a = egui::Context::default();
        let ctx_b = egui::Context::default();
        let mut settings = PowerSavingSettings::default();
        settings.effects = false;
        settings.emoji = false;

        sync_context(&ctx_a, &settings, WindowState::Active, false, false);
        assert!(!effects_allowed(&ctx_a));
        assert!(!emoji_allowed(&ctx_a));
        assert!(stickers_allowed(&ctx_a));
        assert!(!is_window_obscured(&ctx_a));

        // Unconfigured context stays at defaults without interference.
        assert!(effects_allowed(&ctx_b));
        assert!(emoji_allowed(&ctx_b));

        // Suspending marks window obscured and disables visuals.
        sync_context(&ctx_a, &PowerSavingSettings::default(), WindowState::Suspended, true, false);
        assert!(is_visually_suspended(&ctx_a));
        assert!(is_window_obscured(&ctx_a));
        assert!(!gifs_allowed(&ctx_a));
        assert!(!effects_allowed(&ctx_a));
    }

    #[test]
    fn repaint_diagnostics_records_only_when_enabled_and_never_schedules_timers() {
        let mut diag = RepaintDiagnostics::new(false);
        diag.record_frame(true);
        diag.record_event_batch(4);
        diag.record_transition(WindowState::Active, WindowState::Suspended);
        assert_eq!(diag.frames(), 0);
        assert_eq!(diag.event_batches(), 0);
        assert!(diag.transitions().is_empty());

        diag.set_enabled(true);
        diag.record_frame(true);
        diag.record_event_batch(5);
        diag.record_suspended_skip();
        diag.record_transition(WindowState::Active, WindowState::Suspended);
        diag.record_transition(WindowState::Suspended, WindowState::Active);

        assert_eq!(diag.frames(), 1);
        assert_eq!(diag.count(RepaintReason::UserInput), 1);
        assert_eq!(diag.count(RepaintReason::LiveEventBatch), 1);
        assert_eq!(diag.event_batches(), 1);
        assert_eq!(diag.batched_events(), 5);
        assert_eq!(diag.suspended_skips(), 1);
        assert_eq!(diag.transitions().len(), 2);
        assert_eq!(diag.last_reason(), Some(RepaintReason::LiveEventBatch));

        diag.reset();
        assert_eq!(diag.frames(), 0);
        assert_eq!(diag.total_reasons(), 0);
        assert_eq!(diag.event_batches(), 0);
        assert_eq!(diag.batched_events(), 0);
        assert!(diag.transitions().is_empty());
    }

    #[test]
    fn legacy_json_deserializes_with_safe_defaults() {
        let parsed: PowerSavingSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, PowerSavingSettings::default());
    }
}

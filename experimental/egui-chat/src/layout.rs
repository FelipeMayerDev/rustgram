use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

pub const MIN_DIALOG_WIDTH: f32 = 260.0;
pub const MIN_HISTORY_WIDTH: f32 = 380.0;
pub const MIN_INFO_WIDTH: f32 = 292.0;
pub const PREFERENCES_KEY: &str = "telegram-layout-preferences";

/// Preferences saved before the light theme existed must keep restoring dark.
fn default_night_mode() -> bool {
    true
}

fn default_send_on_enter() -> bool {
    true
}

/// Saved preferences predating the per-event toggles keep them enabled.
fn default_true() -> bool {
    true
}

/// Reads an alignment choice, treating an invalid value as missing so it
/// cannot make the whole preferences file unreadable.
fn lenient_bool<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<bool>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Value {
        Valid(Option<bool>),
        Invalid(serde::de::IgnoredAny),
    }
    Ok(match Value::deserialize(deserializer)? {
        Value::Valid(value) => value,
        Value::Invalid(_) => None,
    })
}

fn lenient_bool_or<'de, const DEFAULT: bool, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<bool, D::Error> {
    Ok(lenient_bool(deserializer)?.unwrap_or(DEFAULT))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoLockDuration {
    #[default]
    Never,
    OneMinute,
    FiveMinutes,
    OneHour,
}

impl AutoLockDuration {
    pub const OPTIONS: [Self; 4] = [
        Self::Never,
        Self::OneMinute,
        Self::FiveMinutes,
        Self::OneHour,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Never => "Never",
            Self::OneMinute => "1 minute",
            Self::FiveMinutes => "5 minutes",
            Self::OneHour => "1 hour",
        }
    }

    pub fn duration(self) -> Option<std::time::Duration> {
        match self {
            Self::Never => None,
            Self::OneMinute => Some(std::time::Duration::from_secs(60)),
            Self::FiveMinutes => Some(std::time::Duration::from_secs(5 * 60)),
            Self::OneHour => Some(std::time::Duration::from_secs(60 * 60)),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageTextSize {
    Small,
    #[default]
    Normal,
    Large,
    Huge,
}

impl MessageTextSize {
    pub const OPTIONS: [Self; 4] = [Self::Small, Self::Normal, Self::Large, Self::Huge];

    pub fn label(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::Normal => "Normal",
            Self::Large => "Large",
            Self::Huge => "Huge",
        }
    }

    pub fn scale(self, theme_message_size: f32) -> f32 {
        let preferred_size = match self {
            Self::Small => 12.0,
            Self::Normal => 13.0,
            Self::Large => 16.0,
            Self::Huge => 18.0,
        };
        preferred_size / theme_message_size.max(1.0)
    }
}

/// Eframe restores the saved window position on Linux, but cannot clamp it to a monitor.
/// Move an off-screen X11 window onto its current monitor before the first frame is shown.
#[cfg(target_os = "linux")]
pub fn restore_visible_window(ctx: &eframe::egui::Context, frame: &eframe::Frame) {
    let Some(window) = frame.winit_window() else {
        return;
    };
    let Some(monitor) = window.current_monitor() else {
        return;
    };
    let Ok(position) = window.outer_position() else {
        // Wayland does not expose window positions; let the compositor place it.
        return;
    };

    let window_size = window.outer_size();
    let monitor_position = monitor.position();
    let monitor_size = monitor.size();
    if monitor_size.width == 0 || monitor_size.height == 0 {
        return;
    }

    let left = i64::from(position.x);
    let top = i64::from(position.y);
    let right = left + i64::from(window_size.width);
    let bottom = top + i64::from(window_size.height);
    let monitor_left = i64::from(monitor_position.x);
    let monitor_top = i64::from(monitor_position.y);
    let monitor_right = monitor_left + i64::from(monitor_size.width);
    let monitor_bottom = monitor_top + i64::from(monitor_size.height);
    let visible_width = (right.min(monitor_right) - left.max(monitor_left)).max(0);
    let visible_height = (bottom.min(monitor_bottom) - top.max(monitor_top)).max(0);
    let minimum_visible_width = i64::from(window_size.width.min(96));
    let minimum_visible_height = i64::from(window_size.height.min(48));
    if visible_width >= minimum_visible_width && visible_height >= minimum_visible_height {
        return;
    }

    let centered_x = monitor_left
        + (i64::from(monitor_size.width) - i64::from(window_size.width)).max(0) / 2;
    let centered_y = monitor_top
        + (i64::from(monitor_size.height) - i64::from(window_size.height)).max(0) / 2;
    let points_per_pixel = (window.scale_factor() as f32 * ctx.zoom_factor()).max(f32::EPSILON);
    ctx.send_viewport_cmd(eframe::egui::ViewportCommand::OuterPosition(eframe::egui::pos2(
        centered_x as f32 / points_per_pixel,
        centered_y as f32 / points_per_pixel,
    )));
}

#[cfg(not(target_os = "linux"))]
pub fn restore_visible_window(_ctx: &eframe::egui::Context, _frame: &eframe::Frame) {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnMode {
    Small,
    Medium,
    Big,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Columns {
    pub mode: ColumnMode,
    pub dialogs: bool,
    pub history: bool,
    pub info: bool,
}

impl Columns {
    pub fn for_width(width: f32, info_open: bool, info_width: f32, has_peer: bool) -> Self {
        let two_columns = MIN_DIALOG_WIDTH + MIN_HISTORY_WIDTH;
        let three_columns = two_columns + info_width.max(MIN_INFO_WIDTH);

        if width < two_columns {
            Self {
                mode: ColumnMode::Small,
                dialogs: !has_peer,
                history: has_peer,
                info: false,
            }
        } else if info_open && width >= three_columns {
            Self {
                mode: ColumnMode::Big,
                dialogs: true,
                history: true,
                info: true,
            }
        } else {
            Self {
                mode: ColumnMode::Medium,
                dialogs: true,
                history: true,
                info: false,
            }
        }
    }
}

/// tdesktop "Data and Storage" auto-download policy: which media types are
/// fetched without a click, plus a shared size cap.
///
/// Defaults follow tdesktop: photos and voices on, videos on up to 30 MB,
/// files off. `limit_mb` is decimal MB; 0 means no limit.
///
/// FOLLOW-UP (gap M wiring): media downloads today only happen when a row
/// renders (bubble thumbnail `Request::Image`, voice playback
/// `Request::Audio`). A global prefetch pass over newly loaded history
/// pages should call [`AutoDownloadSettings::allows`] with the row kind and
/// media size before issuing those requests, so media arrives without
/// waiting for its bubble to be visible.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct AutoDownloadSettings {
    pub photos: bool,
    pub voices: bool,
    /// Covers "video", "gif" and "round" rows.
    pub videos: bool,
    /// Covers "file" and "document" rows.
    pub files: bool,
    /// Shared size cap in MB; 0 means no limit.
    pub limit_mb: u32,
}

impl Default for AutoDownloadSettings {
    fn default() -> Self {
        Self {
            photos: true,
            voices: true,
            videos: true,
            files: false,
            limit_mb: 30,
        }
    }
}

impl AutoDownloadSettings {
    /// Whether media of `kind` (a `MessageRow.kind` string) sized `bytes`
    /// passes the policy. Stickers, links and unknown kinds are always
    /// allowed.
    pub fn allows(&self, kind: &str, bytes: u64) -> bool {
        let enabled = match kind {
            "photo" => self.photos,
            "video" | "gif" | "round" => self.videos,
            "voice" | "audio" => self.voices,
            "file" | "document" => self.files,
            _ => true,
        };
        enabled && (self.limit_mb == 0 || bytes <= u64::from(self.limit_mb) * 1_000_000)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Preferences {
    /// Empty follows the system locale; supported explicit choices are `en` and `pt-BR`.
    #[serde(default)]
    pub language: String,
    pub info_open: bool,
    /// The emoji button opens the picker as a side column, not a popup.
    pub picker_docked: bool,
    pub picker_open: bool,
    pub message_text_size: MessageTextSize,
    pub large_emoji: bool,
    pub wallpaper_pattern: bool,
    /// Index into `appearance`'s built-in background list; 0 is the Telegram pattern.
    pub wallpaper_index: u8,
    /// Background from Telegram's gallery, over the built-in ones.
    pub telegram_wallpaper: Option<rustgram_core::wallpapers::Wallpaper>,
    /// Last background Telegram gave for each chat that has one.
    pub chat_backgrounds: std::collections::HashMap<i64, rustgram_core::wallpapers::ChatBackground>,
    /// True while the night palette is active; false selects the light theme.
    /// Defaults to night so pre-light-theme preferences stay dark.
    #[serde(default = "default_night_mode")]
    pub night_mode: bool,
    /// Use the Omarchy desktop palette instead of the default Rustgram theme.
    #[serde(default)]
    pub follow_omarchy: bool,
    #[serde(default)]
    pub high_contrast: bool,
    /// Per conversation local palette override; keys are Telegram peer IDs.
    #[serde(default)]
    pub chat_theme_modes: BTreeMap<i64, bool>,
    /// Selected Telegram theme catalog entry for each conversation, applied locally.
    #[serde(default)]
    pub chat_telegram_theme_ids: BTreeMap<i64, String>,
    /// Selected account theme catalog entry, applied locally across conversations.
    #[serde(default)]
    pub account_telegram_theme_id: Option<String>,
    /// Follow GNOME's event-driven color-scheme setting where supported.
    #[serde(default)]
    pub follow_system_theme: bool,
    /// True while Visual v2 (Telegram Web K `rounded-sections` mode) is active;
    /// false preserves Classic v1 (`tdesktop` 7.3.2 layout and palette).
    #[serde(default)]
    pub visual_v2: bool,
    /// Send with Enter instead of Ctrl+Enter in the message composer.
    #[serde(default = "default_send_on_enter")]
    pub send_on_enter: bool,
    /// Align incoming private-chat messages to the left (legacy preferences default to tdesktop).
    #[serde(default = "default_true", deserialize_with = "lenient_bool_or::<true, _>")]
    pub incoming_messages_left: bool,
    /// Align the account's own private-chat messages to the left; the normal right alignment is false.
    #[serde(default, deserialize_with = "lenient_bool_or::<false, _>")]
    pub outgoing_messages_left: bool,
    /// The same two choices for groups and channels. Preferences saved before
    /// they existed have `None`, which follows the private-chat values.
    #[serde(default, deserialize_with = "lenient_bool")]
    pub group_incoming_messages_left: Option<bool>,
    #[serde(default, deserialize_with = "lenient_bool")]
    pub group_outgoing_messages_left: Option<bool>,
    /// Most recently used emoji from the composer picker, newest first.
    /// tdesktop keeps the recents list at roughly 18 entries.
    pub emoji_recents: Vec<String>,
    /// Selected emoji skin tone: 0 is the default yellow, 1-5 the Unicode tone levels.
    pub emoji_skin_tone: u8,
    pub interface_scale: Option<u32>,
    pub proxies: Vec<rustgram_core::proxy::ProxyConfig>,
    pub desktop_notifications: bool,
    /// Per-event alerts, as in tdesktop's notifications settings.
    #[serde(default = "default_true")]
    pub notification_private_chats: bool,
    #[serde(default = "default_true")]
    pub notification_groups: bool,
    #[serde(default = "default_true")]
    pub notification_channels: bool,
    #[serde(default = "default_true")]
    pub notification_sound: bool,
    pub notification_sender: bool,
    pub message_preview: bool,
    pub include_muted_chats: bool,
    pub mute_all: bool,
    pub autostart: bool,
    /// Send no automatic read receipts.
    #[serde(default)]
    pub ghost_mode: bool,
    /// Keep a local copy of messages other people delete.
    #[serde(default)]
    pub keep_deleted_messages: bool,
    /// Estimate when people who hide their last seen time were active.
    #[serde(default)]
    pub estimate_activity: bool,
    pub shortcut_bindings: BTreeMap<
        crate::shortcuts::ShortcutAction,
        crate::shortcuts::ShortcutBinding,
    >,
    pub auto_lock_duration: AutoLockDuration,
    pub auto_download: AutoDownloadSettings,
    #[serde(default)]
    pub power_saving: crate::power::PowerSavingSettings,
    #[serde(default)]
    pub mcp_policy: crate::cache_chat::mcp::McpPolicy,
    pub check_updates: bool,
    /// The version whose update card was closed.
    pub dismissed_update: String,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: String::new(),
            info_open: false,
            picker_docked: false,
            picker_open: false,
            message_text_size: MessageTextSize::Normal,
            large_emoji: false,
            // tdesktop ships with the doodle-pattern wallpaper on.
            wallpaper_pattern: true,
            wallpaper_index: 0,
            telegram_wallpaper: None,
            chat_backgrounds: Default::default(),
            night_mode: true,
            follow_omarchy: false,
            high_contrast: false,
            chat_theme_modes: BTreeMap::new(),
            chat_telegram_theme_ids: BTreeMap::new(),
            account_telegram_theme_id: None,
            follow_system_theme: false,
            visual_v2: false,
            send_on_enter: true,
            incoming_messages_left: true,
            outgoing_messages_left: false,
            group_incoming_messages_left: None,
            group_outgoing_messages_left: None,
            emoji_recents: Vec::new(),
            emoji_skin_tone: 0,
            interface_scale: None,
            proxies: Vec::new(),
            desktop_notifications: true,
            notification_private_chats: true,
            notification_groups: true,
            notification_channels: true,
            notification_sound: true,
            notification_sender: true,
            message_preview: true,
            include_muted_chats: false,
            mute_all: false,
            autostart: false,
            ghost_mode: false,
            keep_deleted_messages: false,
            estimate_activity: false,
            shortcut_bindings: BTreeMap::new(),
            auto_lock_duration: AutoLockDuration::Never,
            auto_download: AutoDownloadSettings::default(),
            power_saving: crate::power::PowerSavingSettings::default(),
            mcp_policy: crate::cache_chat::mcp::McpPolicy::default(),
            check_updates: true,
            dismissed_update: String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_preferences_deserialize_with_visual_v2_false_and_night_true() {
        let parsed: Preferences = serde_json::from_str(r#"{"info_open":true}"#).unwrap();
        assert!(parsed.info_open);
        assert!(parsed.night_mode);
        assert!(!parsed.visual_v2);
        assert!(parsed.send_on_enter);
        assert!(parsed.language.is_empty());
        assert!(parsed.incoming_messages_left);
        assert!(!parsed.outgoing_messages_left);
    }

    #[test]
    fn preferences_round_trip_visual_v2() {
        let prefs = Preferences {
            visual_v2: true,
            ..Default::default()
        };
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: Preferences = serde_json::from_str(&json).unwrap();
        assert!(restored.visual_v2);
    }

    #[test]
    fn preferences_round_trip_enter_to_send_choice() {
        let prefs = Preferences {
            send_on_enter: true,
            ..Default::default()
        };
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: Preferences = serde_json::from_str(&json).unwrap();
        assert!(restored.send_on_enter);
    }

    #[test]
    fn message_alignment_preferences_round_trip_independently() {
        let prefs = Preferences {
            incoming_messages_left: false,
            outgoing_messages_left: true,
            ..Default::default()
        };
        let restored: Preferences = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert!(!restored.incoming_messages_left);
        assert!(restored.outgoing_messages_left);
    }

    #[test]
    fn invalid_or_missing_alignment_keeps_the_other_preferences() {
        let json = r#"{"large_emoji":true,"incoming_messages_left":"x","outgoing_messages_left":3,
            "group_incoming_messages_left":[1],"group_outgoing_messages_left":{"a":"b"}}"#;
        let ron = r#"(large_emoji:true,incoming_messages_left:"x",outgoing_messages_left:3,group_incoming_messages_left:[1],group_outgoing_messages_left:Some("b"))"#;
        struct Ron(&'static str);
        impl eframe::Storage for Ron {
            fn get_string(&self, _: &str) -> Option<String> { Some(self.0.to_owned()) }
            fn set_string(&mut self, _: &str, _: String) {}
            fn remove_string(&mut self, _: &str) {}
            fn flush(&mut self) {}
        }
        let missing = r#"(large_emoji:true)"#;
        for parsed in [
            serde_json::from_str::<Preferences>(json).unwrap(),
            eframe::get_value(&Ron(ron), PREFERENCES_KEY).unwrap(),
            eframe::get_value(&Ron(missing), PREFERENCES_KEY).unwrap(),
        ] {
            assert!(parsed.large_emoji);
            assert!(parsed.incoming_messages_left);
            assert!(!parsed.outgoing_messages_left);
            assert_eq!(parsed.group_incoming_messages_left, None);
            assert_eq!(parsed.group_outgoing_messages_left, None);
        }
    }

    #[test]
    fn preferences_round_trip_selected_language() {
        let prefs = Preferences {
            language: "pt-BR".to_owned(),
            ..Default::default()
        };
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: Preferences = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.language, "pt-BR");
    }

    #[test]
    fn per_chat_theme_choice_round_trips_independently() {
        let prefs = Preferences {
            chat_theme_modes: BTreeMap::from([(17, false), (23, true)]),
            chat_telegram_theme_ids: BTreeMap::from([(17, "chat:🌙".to_owned())]),
            account_telegram_theme_id: Some("account:midnight".to_owned()),
            ..Default::default()
        };
        let restored: Preferences = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert_eq!(restored.chat_theme_modes, BTreeMap::from([(17, false), (23, true)]));
        assert_eq!(restored.chat_telegram_theme_ids, BTreeMap::from([(17, "chat:🌙".to_owned())]));
        assert_eq!(restored.account_telegram_theme_id.as_deref(), Some("account:midnight"));
    }

    #[test]
    fn auto_download_defaults_follow_tdesktop() {
        let parsed: Preferences = serde_json::from_str(r#"{"info_open":true}"#).unwrap();
        let auto = parsed.auto_download;
        assert!(auto.photos);
        assert!(auto.voices);
        assert!(auto.videos);
        assert!(!auto.files);
        assert_eq!(auto.limit_mb, 30);
        assert_eq!(
            parsed.power_saving,
            crate::power::PowerSavingSettings::default()
        );
    }

    #[test]
    fn preferences_round_trip_power_saving_settings() {
        let mut power_saving = crate::power::PowerSavingSettings::default();
        power_saving.enabled = true;
        power_saving.gifs = false;
        power_saving.videos = false;
        power_saving.stickers = false;
        power_saving.emoji = false;
        power_saving.effects = false;
        power_saving.prefetch = false;
        power_saving.texture_budget_mb = 64;
        power_saving.repaint_diagnostics = true;
        let prefs = Preferences {
            power_saving,
            ..Default::default()
        };
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: Preferences = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.power_saving, power_saving);
    }

    #[test]
    fn auto_download_allows_filters_by_kind_and_size() {
        let auto = AutoDownloadSettings::default();
        // Files off, everything else on within the 30 MB cap.
        assert!(auto.allows("photo", 100));
        assert!(auto.allows("voice", 100));
        assert!(auto.allows("video", 30_000_000));
        assert!(!auto.allows("video", 30_000_001));
        assert!(!auto.allows("file", 1));
        // Disabled type blocks regardless of size; unknown kinds pass.
        assert!(!AutoDownloadSettings {
            videos: false,
            ..auto
        }
        .allows("gif", 1));
        assert!(auto.allows("sticker", 1));
    }

    #[test]
    fn legacy_preferences_deserialize_mcp_policy_as_deny_all() {
        let parsed: Preferences = serde_json::from_str(r#"{"info_open":true}"#).unwrap();
        assert_eq!(parsed.mcp_policy, crate::cache_chat::mcp::McpPolicy::deny_all());
        assert_eq!(
            parsed.mcp_policy.scope,
            crate::cache_chat::mcp::McpScope::Restricted
        );
        assert!(!parsed.mcp_policy.allow_read);
        assert!(!parsed.mcp_policy.allow_write);
        assert!(parsed.mcp_policy.allowed_folders.is_empty());
        assert!(parsed.mcp_policy.allowed_chats.is_empty());
        assert!(parsed.mcp_policy.allowed_tools.is_empty());
    }

    #[test]
    fn preferences_round_trip_granular_mcp_policy() {
        let mut policy = crate::cache_chat::mcp::McpPolicy::deny_all();
        policy.scope = crate::cache_chat::mcp::McpScope::Restricted;
        policy.allow_read = true;
        policy.allow_write = false;
        policy.allowed_folders.insert(2);
        policy.allowed_chats.insert(101);
        policy.allowed_tools.insert("list_chats".to_owned());
        policy.allowed_tools.insert("get_messages".to_owned());
        let prefs = Preferences {
            mcp_policy: policy.clone(),
            ..Default::default()
        };
        let json = serde_json::to_string(&prefs).unwrap();
        let restored: Preferences = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.mcp_policy, policy);
    }

    #[test]
    fn auto_download_zero_limit_means_no_limit() {
        let auto = AutoDownloadSettings {
            limit_mb: 0,
            ..AutoDownloadSettings::default()
        };
        assert!(auto.allows("video", u64::MAX));
    }
}

/// eframe rewrites `app.ron` in place (truncate, then write), so a kill or
/// power loss mid-save leaves it unreadable and every preference (interface
/// scale included) silently resets. The live app also keeps its preferences
/// in this file, written atomically (temp + rename), and reads it whenever
/// `app.ron` has none.
fn preferences_backup_path() -> Option<std::path::PathBuf> {
    dirs::data_dir().map(|dir| dir.join("app.rustgram.egui.live").join("preferences.json"))
}

pub fn save_preferences_backup(preferences: &Preferences) {
    let Some(path) = preferences_backup_path() else {
        return;
    };
    let Ok(json) = serde_json::to_vec(preferences) else {
        return;
    };
    let temp = path.with_extension("json.tmp");
    if std::fs::write(&temp, json).is_ok() {
        let _ = std::fs::rename(&temp, &path);
    }
}

pub fn load_preferences_backup() -> Option<Preferences> {
    serde_json::from_slice(&std::fs::read(preferences_backup_path()?).ok()?).ok()
}

#[test]
fn preferences_backup_round_trips_through_json() {
    let mut preferences = Preferences { interface_scale: Some(75), ..Default::default() };
    preferences.shortcut_bindings.insert(
        crate::shortcuts::ShortcutAction::GlobalSearch,
        crate::shortcuts::ShortcutBinding::new("K", true, false, false),
    );
    let json = serde_json::to_vec(&preferences).expect("serialize");
    let back: Preferences = serde_json::from_slice(&json).expect("deserialize");
    assert_eq!(back.interface_scale, Some(75));
    assert_eq!(back.shortcut_bindings.len(), 1);
}

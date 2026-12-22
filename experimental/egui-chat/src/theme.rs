use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{Color32, Context, Id};
use serde::{Deserialize, Deserializer, de};

pub const INTERFACE_SCALES: [u32; 12] = [75, 85, 93, 100, 112, 125, 150, 175, 200, 225, 250, 300];

/// Chat background tile size in points (360 px asset @2x).
pub const WALLPAPER_TILE: f32 = 180.0;

/// Separator between an action label and its shortcut in tooltip hints.
pub const SHORTCUT_HINT_SEPARATOR: &str = " · ";

/// Unread badge pill height and corner radius in points.
pub const BADGE_HEIGHT: f32 = 19.0;
pub const BADGE_CORNER_RADIUS: u8 = 9;

/// Hover circle radius for round icon buttons in points.
pub const ICON_BUTTON_HOVER_RADIUS: f32 = 18.0;

/// Pill-shaped round button height and corner radius in points.
pub const ROUND_BUTTON_MIN_HEIGHT: f32 = 34.0;
pub const ROUND_BUTTON_CORNER_RADIUS: u8 = 17;

fn user_interface_scale_id() -> Id {
    Id::unique("rustgram-user-interface-scale")
}

fn classic_night_theme_id() -> Id {
    Id::unique("rustgram-classic-night-theme")
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub colors: Palette,
    pub metrics: Metrics,
    pub typography: Typography,
    pub tooltip: TooltipStyle,
    pub photo_menu: PhotoMenuStyle,
    pub sidebar_icons: SidebarIconsStyle,
}

impl Default for Theme {
    fn default() -> Self {
        DEFAULT_THEME
    }
}

/// Palette in tdesktop role names. Per-field hex docs record the Telegram Desktop 7.3.2 Night
/// reference (`night.tdesktop-theme`); [`DEFAULT_THEME`] recolors the accent and muted roles
/// after the app icon: blue acts (links, buttons, selection, outgoing bubbles), orange signals
/// (unread counters, active line). Fields without an `st::` role are marked egui-only.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Palette {
    /// #17212B — = dialogsBg, boxBg, menuBg, historyComposeAreaBg, lightButtonBg.
    #[serde(deserialize_with = "color")]
    pub window_bg: Color32,
    /// #0E1621 — egui-only: no st:: role (pixel-measured).
    #[serde(deserialize_with = "color")]
    pub history_bg: Color32,
    /// #2E343C — handle as measured on screen; source value is #7F84897A (historyScrollBarBg).
    #[serde(deserialize_with = "color")]
    pub history_scroll_bar_bg: Color32,
    /// #0E1621 — egui-only: track equals historyBg.
    #[serde(deserialize_with = "color")]
    pub history_scroll_bg: Color32,
    /// #242F3D — = filterInputActiveBg.
    #[serde(deserialize_with = "color")]
    pub filter_input_inactive_bg: Color32,
    /// #202B36 — row hover; windowBgOver is #232E3C.
    #[serde(deserialize_with = "color")]
    pub dialogs_bg_over: Color32,
    /// #2B5278.
    #[serde(deserialize_with = "color")]
    pub dialogs_bg_active: Color32,
    /// #0A121B — egui-only: pixel-measured.
    #[serde(deserialize_with = "color")]
    pub border: Color32,
    /// #000000 — windowShadowFg; the 1px column separator, drawn translucent.
    #[serde(deserialize_with = "color")]
    pub window_shadow_fg: Color32,
    /// #111A24 — egui-only: pixel-measured.
    #[serde(deserialize_with = "color")]
    pub divider: Color32,
    /// #F5F5F5 — = dialogsNameFg, historyTextInFg.
    #[serde(deserialize_with = "color")]
    pub window_fg: Color32,
    /// #E4ECF2.
    #[serde(deserialize_with = "color")]
    pub history_text_out_fg: Color32,
    /// #7F91A4 — list preview; windowSubTextFg is #708499.
    #[serde(deserialize_with = "color")]
    pub dialogs_text_fg: Color32,
    /// #8696A8.
    #[serde(deserialize_with = "color")]
    pub dialogs_date_fg: Color32,
    /// #6D7F8F.
    #[serde(deserialize_with = "color")]
    pub msg_in_date_fg: Color32,
    /// #7DA8D3.
    #[serde(deserialize_with = "color")]
    pub msg_out_date_fg: Color32,
    /// #6AB3F3.
    #[serde(deserialize_with = "color")]
    pub window_active_text_fg: Color32,
    /// #5288C1 — = historySendIconFg, msgServiceFg.
    #[serde(deserialize_with = "color")]
    pub window_bg_active: Color32,
    /// #2F6EA5.
    #[serde(deserialize_with = "color")]
    pub active_button_bg: Color32,
    /// #EC3942.
    #[serde(deserialize_with = "color")]
    pub attention_button_fg: Color32,
    /// #E1A53F — thin full-width bar shown while connecting.
    #[serde(deserialize_with = "color")]
    pub connecting_bar_bg: Color32,
    /// #202B36 — = dialogsBgOver; the bar's updating variant.
    #[serde(deserialize_with = "color")]
    pub updating_bar_bg: Color32,
    /// #FF525D.
    #[serde(deserialize_with = "color")]
    pub dialogs_draft_fg: Color32,
    /// #182533.
    #[serde(deserialize_with = "color")]
    pub msg_in_bg: Color32,
    /// #2B5278.
    #[serde(deserialize_with = "color")]
    pub msg_out_bg: Color32,
    /// #2E70A5.
    #[serde(deserialize_with = "color")]
    pub msg_in_bg_selected: Color32,
    /// #213245 — egui-only: no palette role in 7.3.2.
    #[serde(deserialize_with = "color")]
    pub reply_in_bg: Color32,
    /// #325E87 — egui-only: no palette role in 7.3.2.
    #[serde(deserialize_with = "color")]
    pub reply_out_bg: Color32,
    /// #429BDB — also the mention color: no `mentionBg` in tdesktop.
    #[serde(deserialize_with = "color")]
    pub msg_in_reply_bar_color: Color32,
    /// #65B9F4.
    #[serde(deserialize_with = "color")]
    pub msg_out_reply_bar_color: Color32,
    /// #70BAF5.
    #[serde(deserialize_with = "color")]
    pub history_link_in_fg: Color32,
    /// #83CAFF.
    #[serde(deserialize_with = "color")]
    pub history_link_out_fg: Color32,
    /// #5A8CB7.
    #[serde(deserialize_with = "color")]
    pub msg_in_mono_fg: Color32,
    /// #AED1F3.
    #[serde(deserialize_with = "color")]
    pub msg_out_mono_fg: Color32,
    /// #0E162190 — egui-only.
    #[serde(deserialize_with = "color")]
    pub code_in_bg: Color32,
    /// #142B4290 — egui-only.
    #[serde(deserialize_with = "color")]
    pub code_out_bg: Color32,
    /// #364B61 — egui-only.
    #[serde(deserialize_with = "color")]
    pub spoiler_in_bg: Color32,
    /// #4976A2 — egui-only.
    #[serde(deserialize_with = "color")]
    pub spoiler_out_bg: Color32,
    /// #213040D5.
    #[serde(deserialize_with = "color")]
    pub msg_service_bg: Color32,
    /// #4082BC.
    #[serde(deserialize_with = "color")]
    pub dialogs_unread_bg: Color32,
    /// Translucent gray unread pill — mentions use `dialogs_unread_bg`.
    #[serde(deserialize_with = "color")]
    pub dialogs_unread_bg_soft: Color32,
    /// tdesktop `dialogsUnreadBgMuted`: gray pill behind muted counters.
    #[serde(deserialize_with = "color")]
    pub dialogs_unread_bg_muted: Color32,
    /// #1D2B3A — egui-only.
    #[serde(deserialize_with = "color")]
    pub fab_bg: Color32,
    /// #243446 — egui-only.
    #[serde(deserialize_with = "color")]
    pub fab_hover: Color32,
    /// #ADB4BA — egui-only.
    #[serde(deserialize_with = "color")]
    pub fab_fg: Color32,
    /// #0E1621 — egui-only.
    #[serde(deserialize_with = "color")]
    pub rail_bg: Color32,
    /// #25303E — egui-only.
    #[serde(deserialize_with = "color")]
    pub rail_active: Color32,
    /// #768C9E — egui-only.
    #[serde(deserialize_with = "color")]
    pub rail_fg: Color32,
    /// #6C7883.
    #[serde(deserialize_with = "color")]
    pub menu_icon_fg: Color32,
    /// #DCDCDC.
    #[serde(deserialize_with = "color")]
    pub menu_icon_fg_over: Color32,
    /// #6BBFFF — egui-only.
    #[serde(deserialize_with = "color")]
    pub sent_tick: Color32,
    /// #73B9F5 — egui-only.
    #[serde(deserialize_with = "color")]
    pub list_sender: Color32,
    /// #FFFFFF.
    #[serde(deserialize_with = "color")]
    pub window_fg_active: Color32,
    /// #E9E8E8.
    #[serde(deserialize_with = "color")]
    pub window_bold_fg: Color32,
    /// #708499.
    #[serde(deserialize_with = "color")]
    pub window_sub_text_fg: Color32,
    /// #232E3C — = menu itemBgOver.
    #[serde(deserialize_with = "color")]
    pub window_bg_over: Color32,
    /// #24303D.
    #[serde(deserialize_with = "color")]
    pub window_bg_ripple: Color32,
    /// #25313D.
    #[serde(deserialize_with = "color")]
    pub dialogs_ripple_bg: Color32,
    /// #F5F5F5.
    #[serde(deserialize_with = "color")]
    pub dialogs_name_fg: Color32,
    /// #A9CAF0.
    #[serde(deserialize_with = "color")]
    pub dialogs_draft_fg_active: Color32,
    /// #FFFFFF.
    #[serde(deserialize_with = "color")]
    pub dialogs_unread_fg: Color32,
    /// #6AB3F3.
    #[serde(deserialize_with = "color")]
    pub dialogs_verified_icon_bg: Color32,
    /// #17212B.
    #[serde(deserialize_with = "color")]
    pub dialogs_verified_icon_fg: Color32,
    /// #6C7883.
    #[serde(deserialize_with = "color")]
    pub dialogs_menu_icon_fg: Color32,
    /// #DCDCDC.
    #[serde(deserialize_with = "color")]
    pub dialogs_menu_icon_fg_over: Color32,
    /// #242F3D.
    #[serde(deserialize_with = "color")]
    pub filter_input_active_bg: Color32,
    /// #6D7883.
    #[serde(deserialize_with = "color")]
    pub placeholder_fg: Color32,
    /// #4F5B67.
    #[serde(deserialize_with = "color")]
    pub placeholder_fg_active: Color32,
    /// #17212B.
    #[serde(deserialize_with = "color")]
    pub menu_bg: Color32,
    /// #FFFFFF.
    #[serde(deserialize_with = "color")]
    pub menu_bg_over: Color32,
    /// #1F2934.
    #[serde(deserialize_with = "color")]
    pub menu_bg_ripple: Color32,
    /// #232E3C.
    #[serde(deserialize_with = "color")]
    pub menu_item_bg_over: Color32,
    /// #232F39.
    #[serde(deserialize_with = "color")]
    pub menu_separator_fg: Color32,
    /// #000000B2.
    #[serde(deserialize_with = "color")]
    pub toast_bg: Color32,
    /// #FFFFFF — = windowFgActive.
    #[serde(deserialize_with = "color")]
    pub toast_fg: Color32,
    /// #576673.
    #[serde(deserialize_with = "color")]
    pub title_button_fg: Color32,
    /// #242F3D.
    #[serde(deserialize_with = "color")]
    pub title_button_bg_active: Color32,
    /// #E92539.
    #[serde(deserialize_with = "color")]
    pub title_button_close_bg_over: Color32,
    /// #313C49.
    #[serde(deserialize_with = "color")]
    pub input_border_fg: Color32,
    /// #6396CB.
    #[serde(deserialize_with = "color")]
    pub active_line_fg: Color32,
    /// #2E70A5.
    #[serde(deserialize_with = "color")]
    pub msg_out_bg_selected: Color32,
    /// #6A9CC5 — palette value.
    #[serde(deserialize_with = "color")]
    pub msg_in_date_fg_selected: Color32,
    /// #56B2A6 — palette value.
    #[serde(deserialize_with = "color")]
    pub msg_out_date_fg_selected: Color32,
    /// #71BAFA.
    #[serde(deserialize_with = "color")]
    pub msg_in_service_fg: Color32,
    /// #90CAFF.
    #[serde(deserialize_with = "color")]
    pub msg_out_service_fg: Color32,
    /// #F5F5F5 — = windowFg.
    #[serde(deserialize_with = "color")]
    pub history_text_in_fg: Color32,
    /// #2E7AB4.
    #[serde(deserialize_with = "color")]
    pub msg_service_bg_selected: Color32,
    /// #3585D44C.
    #[serde(deserialize_with = "color")]
    pub msg_select_overlay: Color32,
    /// #00000054.
    #[serde(deserialize_with = "color")]
    pub msg_date_img_bg: Color32,
    /// #1C4A7187.
    #[serde(deserialize_with = "color")]
    pub msg_date_img_bg_selected: Color32,
    /// #FFFFFFF2.
    #[serde(deserialize_with = "color")]
    pub msg_date_img_fg: Color32,
    /// #64686CBC.
    #[serde(deserialize_with = "color")]
    pub history_scroll_bar_bg_over: Color32,
    /// #5A5D616B.
    #[serde(deserialize_with = "color")]
    pub history_scroll_bg_over: Color32,
    /// #00000053 — default scroll area handle.
    #[serde(deserialize_with = "color")]
    pub scroll_bar_bg: Color32,
    /// #0000001A — default scroll area track.
    #[serde(deserialize_with = "color")]
    pub scroll_bg: Color32,
    /// #3476AB.
    #[serde(deserialize_with = "color")]
    pub active_button_bg_over: Color32,
    /// #3B7CB1.
    #[serde(deserialize_with = "color")]
    pub active_button_bg_ripple: Color32,
    /// #FFFFFF.
    #[serde(deserialize_with = "color")]
    pub active_button_fg: Color32,
    /// #FFFFFF.
    #[serde(deserialize_with = "color")]
    pub active_button_fg_over: Color32,
    /// #9ABFE7.
    #[serde(deserialize_with = "color")]
    pub active_button_secondary_fg: Color32,
    /// #17212B.
    #[serde(deserialize_with = "color")]
    pub light_button_bg: Color32,
    /// #1D2A39.
    #[serde(deserialize_with = "color")]
    pub light_button_bg_over: Color32,
    /// #223143.
    #[serde(deserialize_with = "color")]
    pub light_button_bg_ripple: Color32,
    /// #6AB2F2.
    #[serde(deserialize_with = "color")]
    pub light_button_fg: Color32,
    /// #592A2A64.
    #[serde(deserialize_with = "color")]
    pub attention_button_bg_over: Color32,
    /// #68323264.
    #[serde(deserialize_with = "color")]
    pub attention_button_bg_ripple: Color32,
    /// #4A81BC.
    #[serde(deserialize_with = "color")]
    pub slider_bg_active: Color32,
    /// #364554.
    #[serde(deserialize_with = "color")]
    pub slider_bg_inactive: Color32,
    /// #4F6276.
    #[serde(deserialize_with = "color")]
    pub checkbox_fg: Color32,
    /// Peer colors, the 7-bucket order `peer_color_index` uses (red, orange, purple, green, sea, blue, pink).
    #[serde(deserialize_with = "color_array")]
    pub peer_name_fg: [Color32; 7],
    #[serde(deserialize_with = "color_array")]
    pub peer_userpic_bg: [Color32; 7],
    #[serde(deserialize_with = "color_array")]
    pub peer_userpic_bg2: [Color32; 7],
    /// Unicode skin-tone swatches for the emoji picker tone row, levels 1-5
    /// (#FADCBC, #EAC285, #D2A26E, #BB9167, #96674A); egui-only, no palette role.
    #[serde(deserialize_with = "color_array")]
    pub emoji_skin_tones: [Color32; 5],
    /// #FFCC4D — emoji picker default (tone-free) swatch; egui-only.
    #[serde(deserialize_with = "color")]
    pub emoji_tone_default: Color32,
    /// #000000F0 — full-window scrim behind the media viewer lightbox; egui-only.
    #[serde(deserialize_with = "color")]
    pub media_viewer_scrim: Color32,
    /// #00000066 — translucent band behind the lightbox top/bottom controls; egui-only.
    #[serde(deserialize_with = "color")]
    pub media_viewer_bar_bg: Color32,
    /// #17212B — `topBarBg`; the message-selection bar background.
    #[serde(deserialize_with = "color")]
    pub selection_bar_bg: Color32,
    /// #F5F5F5 — `topBarFg`; the "N of M selected" count label.
    #[serde(deserialize_with = "color")]
    pub selection_bar_fg: Color32,
    /// #EC3942 — `msgServiceBadFg`; the failed-send "!" mark.
    #[serde(deserialize_with = "color")]
    pub send_failed_fg: Color32,
    /// #3585D44C — translucent tint behind search matches in bubbles and list
    /// rows; egui-only, no st:: role.
    #[serde(deserialize_with = "color")]
    pub search_highlight_bg: Color32,
    /// #3585D4 — solid accent behind the active search match; egui-only.
    #[serde(deserialize_with = "color")]
    pub search_highlight_active_bg: Color32,
    /// #6AB3F3 — `msgWaveformInActive`; played bars of the round voice bubble.
    #[serde(deserialize_with = "color")]
    pub msg_waveform_in_active_fg: Color32,
    /// #3B5E84 — `msgWaveformInInactive`; pending bars of the round voice bubble.
    #[serde(deserialize_with = "color")]
    pub msg_waveform_in_inactive_fg: Color32,
    /// #83CAFF — `msgWaveformOutActive`; played bars of the round voice bubble.
    #[serde(deserialize_with = "color")]
    pub msg_waveform_out_active_fg: Color32,
    /// #E4ECF24C — translucent `msgWaveformOutInactive`; pending bars over the
    /// outgoing bubble fill.
    #[serde(deserialize_with = "color")]
    pub msg_waveform_out_inactive_fg: Color32,
    /// #0000004D — `windowShadowFg` pre-diluted for the column separators and
    /// the header bottom shadow; egui-only. Chosen translucent on purpose: a
    /// solid `windowShadowFg` black would read as a hard border on the light
    /// theme's white columns, so both themes can share this one value.
    #[serde(deserialize_with = "color")]
    pub shell_shadow_fg: Color32,
    /// Translucent scrim over pattern wallpapers, keeping bubbles readable
    /// over the tiled shapes; egui-only. Replaces the former
    /// `history_bg.gamma_multiply(0.30)`, which derived the veil from
    /// `history_bg` and turned gray on the day theme's white background.
    /// The night value is exactly what that path rendered (#0E1621 × 0.30,
    /// alpha #4D) so night pixels don't shift; day washes with its own
    /// pale blue history surface.
    #[serde(deserialize_with = "color")]
    pub wallpaper_scrim_fg: Color32,
    /// Black scrim behind the open navigation drawer; egui-only (`layerBg`).
    /// Night keeps the alpha this drawer always rendered (164/255); day takes
    /// the canonical 50 % (#0000007F).
    #[serde(deserialize_with = "color")]
    pub drawer_scrim_fg: Color32,
    /// Placeholder tile behind not-yet-loaded shared-media thumbnails in the
    /// info panel; egui-only. Night reuses the selected-row blue the grid
    /// always painted; day needs a muted gray — the loud selected-row blue
    /// (#4388F5) reads as a full-width selection on white.
    #[serde(deserialize_with = "color")]
    pub shared_media_placeholder_bg: Color32,
    /// #17212B — historyUnreadBarBg: "Mensagens não lidas" history bar.
    #[serde(deserialize_with = "color")]
    pub history_unread_bar_bg: Color32,
    /// #0A121B — historyUnreadBarBorder: its 1px top/bottom lines.
    #[serde(deserialize_with = "color")]
    pub history_unread_bar_border: Color32,
    /// #6AB3F3 — historyUnreadBarFg: its centered label.
    #[serde(deserialize_with = "color")]
    pub history_unread_bar_fg: Color32,
}

impl Default for Palette {
    fn default() -> Self {
        DEFAULT_THEME.colors
    }
}

/// Canonical Telegram Desktop 7.3.2 layout metrics (100% base units).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Metrics {
    pub top_bar_height: f32,
    pub composer_height: f32,
    pub dialog_row_height: f32,
    pub dialog_avatar: f32,
    pub dialog_avatar_left: f32,
    pub dialog_avatar_top: f32,
    pub dialog_name_left: f32,
    pub dialog_name_top: f32,
    pub dialog_preview_top: f32,
    pub dialog_date_top: f32,
    pub dialog_right_padding: f32,
    pub dialog_badge_top: f32,
    pub search_height: f32,
    pub search_radius: f32,
    pub bubble_max_width: f32,
    pub bubble_radius_large: f32,
    pub bubble_radius_small: f32,
    pub bubble_pad_x: f32,
    pub bubble_pad_y: f32,
    pub bubble_gap_grouped: f32,
    pub bubble_gap: f32,
    pub chat_avatar: f32,
    pub sidebar_default_width: f32,
    pub info_panel_width: f32,
    /// Maps Telegram Desktop style pixels to the reference logical point size.
    pub style_scale: f32,
    /// User-facing Telegram Desktop scale percentage.
    pub interface_scale: u32,
    /// Full history scrollbar width when hovered, in logical points.
    pub history_scrollbar_width: f32,
    /// Narrow overlay width while the history is hovered; egui choice.
    pub history_scrollbar_idle_width: f32,
    /// `defaultActiveButton` height.
    pub menu_row_height: f32,
    /// `defaultPopupMenu.radius`.
    pub popup_radius: f32,
    /// `roundRadiusSmall`.
    pub round_radius_small: f32,
    /// `buttonRadius`.
    pub button_radius: f32,
}

impl Default for Metrics {
    fn default() -> Self {
        DEFAULT_THEME.metrics
    }
}

impl Theme {
    /// Everything `st::`-derived (metrics and type sizes) multiplied to logical points at
    /// `interface_scale`, where 150 % is the reference the `style_scale` was measured at.
    /// Consumers wanting point-resolved tokens call this; the app itself zooms via `scale_factor`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn scaled(mut self, interface_scale: u32) -> Self {
        let k = self.scale_factor(interface_scale);
        let m = &mut self.metrics;
        for v in [
            &mut m.top_bar_height,
            &mut m.composer_height,
            &mut m.dialog_row_height,
            &mut m.dialog_avatar,
            &mut m.dialog_avatar_left,
            &mut m.dialog_avatar_top,
            &mut m.dialog_name_left,
            &mut m.dialog_name_top,
            &mut m.dialog_preview_top,
            &mut m.dialog_date_top,
            &mut m.dialog_right_padding,
            &mut m.dialog_badge_top,
            &mut m.search_height,
            &mut m.search_radius,
            &mut m.bubble_max_width,
            &mut m.bubble_radius_large,
            &mut m.bubble_radius_small,
            &mut m.bubble_pad_x,
            &mut m.bubble_pad_y,
            &mut m.bubble_gap_grouped,
            &mut m.bubble_gap,
            &mut m.chat_avatar,
            &mut m.sidebar_default_width,
            &mut m.info_panel_width,
            &mut m.history_scrollbar_width,
            &mut m.history_scrollbar_idle_width,
            &mut m.menu_row_height,
            &mut m.popup_radius,
            &mut m.round_radius_small,
            &mut m.button_radius,
        ] {
            *v *= k;
        }
        let t = &mut self.typography;
        for v in [
            &mut t.small,
            &mut t.body,
            &mut t.button,
            &mut t.menu,
            &mut t.heading,
            &mut t.title,
            &mut t.dialog_name,
            &mut t.dialog_preview,
            &mut t.dialog_date,
            &mut t.message,
            &mut t.sender_name,
            &mut t.reply,
            &mut t.caption,
            &mut t.metadata,
            &mut t.badge,
            &mut t.tiny,
            &mut t.monospace,
        ] {
            *v *= k;
        }
        self
    }

    /// Zoom that matches tdesktop's slider: 150 % renders every design pixel
    /// (st:: values, Web K CSS px) at 1.5 logical points, exactly like
    /// tdesktop multiplies its style values by the same percentage.
    pub fn scale_factor(&self, interface_scale: u32) -> f32 {
        interface_scale as f32 / 100.0
    }
}

/// Open Sans sizes from Telegram Desktop's shared and dialog style sheets.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Typography {
    pub small: f32,
    pub body: f32,
    pub button: f32,
    pub menu: f32,
    pub heading: f32,
    pub title: f32,
    pub dialog_name: f32,
    pub dialog_preview: f32,
    pub dialog_date: f32,
    pub message: f32,
    pub sender_name: f32,
    pub reply: f32,
    pub caption: f32,
    pub metadata: f32,
    pub badge: f32,
    pub tiny: f32,
    pub monospace: f32,
}

impl Default for Typography {
    fn default() -> Self {
        DEFAULT_THEME.typography
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TooltipStyle {
    #[serde(deserialize_with = "color")]
    pub background: Color32,
    #[serde(deserialize_with = "color")]
    pub border: Color32,
    pub corner_radius: u8,
    pub delay_ms: u32,
}

impl Default for TooltipStyle {
    fn default() -> Self {
        DEFAULT_THEME.tooltip
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PhotoMenuStyle {
    #[serde(deserialize_with = "color")]
    pub background: Color32,
    #[serde(deserialize_with = "color")]
    pub border: Color32,
    #[serde(deserialize_with = "color")]
    pub hover: Color32,
    #[serde(deserialize_with = "color")]
    pub text: Color32,
    #[serde(deserialize_with = "color")]
    pub muted: Color32,
    /// Base tint for message-menu action glyphs; distinct from muted helper text.
    #[serde(deserialize_with = "color")]
    pub icon: Color32,
    #[serde(deserialize_with = "color")]
    pub accent: Color32,
    #[serde(deserialize_with = "color")]
    pub danger: Color32,
    #[serde(deserialize_with = "color")]
    pub reactions_fill: Color32,
    pub width: f32,
    /// Compact width used by the classic V1 message context menu.
    pub compact_width: f32,
    pub row_height: f32,
    pub reaction_size: f32,
    pub corner_radius: u8,
    pub row_radius: u8,
    pub padding: i8,
}

impl Default for PhotoMenuStyle {
    fn default() -> Self {
        DEFAULT_THEME.photo_menu
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SidebarIconsStyle {
    #[serde(deserialize_with = "color")]
    pub archive_avatar: Color32,
    #[serde(deserialize_with = "color")]
    pub saved_avatar_top: Color32,
    #[serde(deserialize_with = "color")]
    pub saved_avatar_bottom: Color32,
    #[serde(deserialize_with = "color")]
    pub glyph: Color32,
    pub special_avatar_radius: f32,
}

impl Default for SidebarIconsStyle {
    fn default() -> Self {
        DEFAULT_THEME.sidebar_icons
    }
}

pub const DEFAULT_THEME: Theme = Theme {
    colors: Palette {
        window_bg: Color32::from_rgb(0x17, 0x21, 0x2B),
        // Measured from the reference tdesktop install (near-black wallpaper).
        history_bg: Color32::from_rgb(0x03, 0x03, 0x05),
        history_scroll_bar_bg: Color32::from_rgb(0x2E, 0x34, 0x3C),
        history_scroll_bg: Color32::from_rgb(0x0E, 0x16, 0x21),
        filter_input_inactive_bg: Color32::from_rgb(0x24, 0x2F, 0x3D),
        dialogs_bg_over: Color32::from_rgb(0x20, 0x2B, 0x36),
        dialogs_bg_active: Color32::from_rgb(0x1D, 0x56, 0x84),
        border: Color32::from_rgb(0x0A, 0x12, 0x1B),
        window_shadow_fg: Color32::BLACK,
        divider: Color32::from_rgb(0x11, 0x1A, 0x24),
        window_fg: Color32::from_rgb(0xF5, 0xF5, 0xF5),
        history_text_out_fg: Color32::from_rgb(0xE4, 0xEC, 0xF2),
        dialogs_text_fg: Color32::from_rgb(0x87, 0x99, 0xAB),
        dialogs_date_fg: Color32::from_rgb(0x87, 0x99, 0xAB),
        msg_in_date_fg: Color32::from_rgb(0x84, 0x96, 0xA6),
        msg_out_date_fg: Color32::from_rgb(0xA9, 0xCD, 0xEB),
        window_active_text_fg: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        window_bg_active: Color32::from_rgb(0x19, 0x76, 0xB3),
        active_button_bg: Color32::from_rgb(0x19, 0x76, 0xB3),
        attention_button_fg: Color32::from_rgb(0xEC, 0x39, 0x42),
        connecting_bar_bg: Color32::from_rgb(0xE1, 0xA5, 0x3F),
        updating_bar_bg: Color32::from_rgb(0x20, 0x2B, 0x36),
        dialogs_draft_fg: Color32::from_rgb(0xFF, 0x52, 0x5D),
        msg_in_bg: Color32::from_rgb(0x18, 0x25, 0x33),
        msg_out_bg: Color32::from_rgb(0x1D, 0x56, 0x84),
        msg_in_bg_selected: Color32::from_rgb(0x25, 0x6C, 0xA3),
        reply_in_bg: Color32::from_rgb(0x21, 0x32, 0x45),
        reply_out_bg: Color32::from_rgb(0x28, 0x63, 0x8F),
        msg_in_reply_bar_color: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        msg_out_reply_bar_color: Color32::from_rgb(0x8C, 0xCD, 0xF8),
        history_link_in_fg: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        history_link_out_fg: Color32::from_rgb(0xA5, 0xD8, 0xFB),
        msg_in_mono_fg: Color32::from_rgb(0x82, 0xB4, 0xDC),
        msg_out_mono_fg: Color32::from_rgb(0xCF, 0xE6, 0xF8),
        code_in_bg: Color32::from_rgba_unmultiplied_const(0x0E, 0x16, 0x21, 0x90),
        code_out_bg: Color32::from_rgba_unmultiplied_const(0x14, 0x2B, 0x42, 0x90),
        spoiler_in_bg: Color32::from_rgb(0x36, 0x4B, 0x61),
        spoiler_out_bg: Color32::from_rgb(0x49, 0x76, 0xA2),
        msg_service_bg: Color32::from_rgba_unmultiplied_const(0x21, 0x30, 0x40, 0xD5),
        dialogs_unread_bg: Color32::from_rgb(0xC8, 0x44, 0x0F),
        dialogs_unread_bg_soft: Color32::from_rgba_unmultiplied_const(0x70, 0x75, 0x79, 0x66),
        dialogs_unread_bg_muted: Color32::from_rgb(0x3E, 0x54, 0x6A),
        fab_bg: Color32::from_rgb(0x1D, 0x2B, 0x3A),
        fab_hover: Color32::from_rgb(0x24, 0x34, 0x46),
        fab_fg: Color32::from_rgb(0xAD, 0xB4, 0xBA),
        rail_bg: Color32::from_rgb(0x0E, 0x16, 0x21),
        rail_active: Color32::from_rgb(0x25, 0x30, 0x3E),
        rail_fg: Color32::from_rgb(0x76, 0x8C, 0x9E),
        menu_icon_fg: Color32::from_rgb(0x6C, 0x78, 0x83),
        menu_icon_fg_over: Color32::from_rgb(0xDC, 0xDC, 0xDC),
        sent_tick: Color32::from_rgb(0x6B, 0xC0, 0xF7),
        list_sender: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        window_fg_active: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        window_bold_fg: Color32::from_rgb(0xE9, 0xE8, 0xE8),
        window_sub_text_fg: Color32::from_rgb(0x87, 0x99, 0xAB),
        window_bg_over: Color32::from_rgb(0x23, 0x2E, 0x3C),
        window_bg_ripple: Color32::from_rgb(0x24, 0x30, 0x3D),
        dialogs_ripple_bg: Color32::from_rgb(0x25, 0x31, 0x3D),
        dialogs_name_fg: Color32::from_rgb(0xF5, 0xF5, 0xF5),
        dialogs_draft_fg_active: Color32::from_rgb(0xA9, 0xCA, 0xF0),
        dialogs_unread_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        dialogs_verified_icon_bg: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        dialogs_verified_icon_fg: Color32::from_rgb(0x17, 0x21, 0x2B),
        dialogs_menu_icon_fg: Color32::from_rgb(0x6C, 0x78, 0x83),
        dialogs_menu_icon_fg_over: Color32::from_rgb(0xDC, 0xDC, 0xDC),
        filter_input_active_bg: Color32::from_rgb(0x24, 0x2F, 0x3D),
        placeholder_fg: Color32::from_rgb(0x8E, 0x9C, 0xAA),
        placeholder_fg_active: Color32::from_rgb(0x8E, 0x9C, 0xAA),
        menu_bg: Color32::from_rgb(0x17, 0x21, 0x2B),
        menu_bg_over: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        menu_bg_ripple: Color32::from_rgb(0x1F, 0x29, 0x34),
        menu_item_bg_over: Color32::from_rgb(0x23, 0x2E, 0x3C),
        menu_separator_fg: Color32::from_rgb(0x23, 0x2F, 0x39),
        toast_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0xB2),
        toast_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        title_button_fg: Color32::from_rgb(0x57, 0x66, 0x73),
        title_button_bg_active: Color32::from_rgb(0x24, 0x2F, 0x3D),
        title_button_close_bg_over: Color32::from_rgb(0xE9, 0x25, 0x39),
        input_border_fg: Color32::from_rgb(0x31, 0x3C, 0x49),
        active_line_fg: Color32::from_rgb(0xFF, 0x7A, 0x45),
        msg_out_bg_selected: Color32::from_rgb(0x25, 0x6C, 0xA3),
        msg_in_date_fg_selected: Color32::from_rgb(0x6A, 0x9C, 0xC5),
        msg_out_date_fg_selected: Color32::from_rgb(0x56, 0xB2, 0xA6),
        msg_in_service_fg: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        msg_out_service_fg: Color32::from_rgb(0xA5, 0xD8, 0xFB),
        history_text_in_fg: Color32::from_rgb(0xF5, 0xF5, 0xF5),
        msg_service_bg_selected: Color32::from_rgb(0x2E, 0x7A, 0xB4),
        msg_select_overlay: Color32::from_rgba_unmultiplied_const(0x35, 0x85, 0xD4, 0x4C),
        msg_date_img_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x54),
        msg_date_img_bg_selected: Color32::from_rgba_unmultiplied_const(0x1C, 0x4A, 0x71, 0x87),
        msg_date_img_fg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0xF2),
        history_scroll_bar_bg_over: Color32::from_rgba_unmultiplied_const(0x64, 0x68, 0x6C, 0xBC),
        history_scroll_bg_over: Color32::from_rgba_unmultiplied_const(0x5A, 0x5D, 0x61, 0x6B),
        scroll_bar_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x53),
        scroll_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x1A),
        active_button_bg_over: Color32::from_rgb(0x20, 0x83, 0xC4),
        active_button_bg_ripple: Color32::from_rgb(0x2A, 0x8F, 0xD0),
        active_button_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        active_button_fg_over: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        active_button_secondary_fg: Color32::from_rgb(0x9A, 0xBF, 0xE7),
        light_button_bg: Color32::from_rgb(0x17, 0x21, 0x2B),
        light_button_bg_over: Color32::from_rgb(0x1D, 0x2A, 0x39),
        light_button_bg_ripple: Color32::from_rgb(0x22, 0x31, 0x43),
        light_button_fg: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        attention_button_bg_over: Color32::from_rgba_unmultiplied_const(0x59, 0x2A, 0x2A, 0x64),
        attention_button_bg_ripple: Color32::from_rgba_unmultiplied_const(0x68, 0x32, 0x32, 0x64),
        slider_bg_active: Color32::from_rgb(0x19, 0x76, 0xB3),
        slider_bg_inactive: Color32::from_rgb(0x36, 0x45, 0x54),
        checkbox_fg: Color32::from_rgb(0x4F, 0x62, 0x76),
        peer_name_fg: [
            Color32::from_rgb(0xFB, 0x61, 0x69),
            Color32::from_rgb(0xFA, 0xA3, 0x57),
            Color32::from_rgb(0xB4, 0x8B, 0xF2),
            Color32::from_rgb(0x85, 0xDE, 0x85),
            Color32::from_rgb(0x62, 0xD4, 0xE3),
            Color32::from_rgb(0x65, 0xBD, 0xF3),
            Color32::from_rgb(0xFF, 0x56, 0x94),
        ],
        peer_userpic_bg: [
            Color32::from_rgb(0xFF, 0x84, 0x5E),
            Color32::from_rgb(0xFE, 0xBB, 0x5B),
            Color32::from_rgb(0xB6, 0x94, 0xF9),
            Color32::from_rgb(0x9A, 0xD1, 0x64),
            Color32::from_rgb(0x5B, 0xCB, 0xE3),
            Color32::from_rgb(0x5C, 0xAF, 0xFA),
            Color32::from_rgb(0xFF, 0x8A, 0xAC),
        ],
        peer_userpic_bg2: [
            Color32::from_rgb(0xD4, 0x52, 0x46),
            Color32::from_rgb(0xF6, 0x81, 0x36),
            Color32::from_rgb(0x6C, 0x61, 0xDF),
            Color32::from_rgb(0x46, 0xBA, 0x43),
            Color32::from_rgb(0x35, 0x9A, 0xD4),
            Color32::from_rgb(0x40, 0x8A, 0xCF),
            Color32::from_rgb(0xD9, 0x55, 0x74),
        ],
        emoji_skin_tones: [
            Color32::from_rgb(0xFA, 0xDC, 0xBC),
            Color32::from_rgb(0xEA, 0xC2, 0x85),
            Color32::from_rgb(0xD2, 0xA2, 0x6E),
            Color32::from_rgb(0xBB, 0x91, 0x67),
            Color32::from_rgb(0x96, 0x67, 0x4A),
        ],
        emoji_tone_default: Color32::from_rgb(0xFF, 0xCC, 0x4D),
        media_viewer_scrim: Color32::from_rgba_unmultiplied_const(0x22, 0x22, 0x22, 0xEB),
        media_viewer_bar_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x66),
        selection_bar_bg: Color32::from_rgb(0x17, 0x21, 0x2B),
        selection_bar_fg: Color32::from_rgb(0xF5, 0xF5, 0xF5),
        send_failed_fg: Color32::from_rgb(0xEC, 0x39, 0x42),
        search_highlight_bg: Color32::from_rgba_unmultiplied_const(0x35, 0x85, 0xD4, 0x4C),
        search_highlight_active_bg: Color32::from_rgb(0xC8, 0x44, 0x0F),
        msg_waveform_in_active_fg: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        msg_waveform_in_inactive_fg: Color32::from_rgb(0x3B, 0x5E, 0x84),
        msg_waveform_out_active_fg: Color32::from_rgb(0xA5, 0xD8, 0xFB),
        msg_waveform_out_inactive_fg: Color32::from_rgba_unmultiplied_const(0xE4, 0xEC, 0xF2, 0x4C),
        shell_shadow_fg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x4D),
        wallpaper_scrim_fg: Color32::from_rgba_unmultiplied_const(0x04, 0x07, 0x0A, 0x4D),
        drawer_scrim_fg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0xA4),
        shared_media_placeholder_bg: Color32::from_rgb(0x21, 0x32, 0x45),
        history_unread_bar_bg: Color32::from_rgb(0x17, 0x21, 0x2B),
        history_unread_bar_border: Color32::from_rgb(0x0A, 0x12, 0x1B),
        history_unread_bar_fg: Color32::from_rgb(0xFF, 0x94, 0x68),
    },
    metrics: Metrics {
        top_bar_height: 54.0,
        composer_height: 46.0,
        dialog_row_height: 62.0,
        dialog_avatar: 46.0,
        dialog_avatar_left: 10.0,
        dialog_avatar_top: 8.0,
        dialog_name_left: 68.0,
        dialog_name_top: 10.0,
        dialog_preview_top: 34.0,
        dialog_date_top: 12.0,
        dialog_right_padding: 10.0,
        dialog_badge_top: 42.0,
        search_height: 35.0,
        search_radius: 18.0,
        bubble_max_width: 430.0,
        bubble_radius_large: 16.0,
        bubble_radius_small: 6.0,
        bubble_pad_x: 11.0,
        bubble_pad_y: 8.0,
        bubble_gap_grouped: 2.5,
        bubble_gap: 8.0,
        chat_avatar: 33.0,
        sidebar_default_width: 473.0,
        info_panel_width: 322.0,
        history_scrollbar_width: 10.0,
        style_scale: 0.74,
        interface_scale: 150,
        history_scrollbar_idle_width: 3.0,
        menu_row_height: 34.0,
        popup_radius: 8.0,
        round_radius_small: 3.0,
        button_radius: 4.0,
    },
    typography: Typography {
        small: 12.0,
        body: 13.0,
        button: 13.0,
        menu: 13.0,
        heading: 15.0,
        title: 16.0,
        dialog_name: 13.0,
        dialog_preview: 13.0,
        dialog_date: 13.0,
        message: 13.0,
        sender_name: 13.0,
        reply: 12.0,
        caption: 12.5,
        metadata: 13.0,
        badge: 12.0,
        tiny: 9.0,
        monospace: 12.5,
    },
    tooltip: TooltipStyle {
        background: Color32::from_rgb(0x17, 0x21, 0x2B),
        border: Color32::from_rgb(0x11, 0x1A, 0x24),
        corner_radius: 4,
        delay_ms: 600,
    },
    photo_menu: PhotoMenuStyle {
        background: Color32::from_rgb(0x17, 0x21, 0x2B),
        border: Color32::from_rgb(0x0F, 0x19, 0x23),
        hover: Color32::from_rgb(0x20, 0x2B, 0x36),
        text: Color32::from_rgb(0xF5, 0xF5, 0xF5),
        muted: Color32::from_rgb(0x8E, 0x9C, 0xAA),
        icon: Color32::from_rgb(0xB9, 0xC4, 0xCE),
        accent: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        danger: Color32::from_rgb(0xEC, 0x39, 0x42),
        reactions_fill: Color32::from_rgb(0x24, 0x2F, 0x3D),
        width: 248.0,
        compact_width: 218.0,
        row_height: 34.0,
        reaction_size: 29.0,
        corner_radius: 10,
        row_radius: 6,
        padding: 5,
    },
    sidebar_icons: SidebarIconsStyle {
        archive_avatar: Color32::from_rgb(0x3E, 0x54, 0x6A),
        saved_avatar_top: Color32::from_rgb(0x21, 0x96, 0xDB),
        saved_avatar_bottom: Color32::from_rgb(0xE8, 0x57, 0x1F),
        glyph: Color32::WHITE,
        special_avatar_radius: 23.0,
    },
};

/// Brand day theme: Telegram Desktop 7.3.2 day surfaces with the app icon's
/// blue and orange, for every role above. Metrics and typography are shared with the night theme.
pub const LIGHT_THEME: Theme = Theme {
    colors: Palette {
        window_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        history_bg: Color32::from_rgb(0xDC, 0xE7, 0xF0),
        history_scroll_bar_bg: Color32::from_rgba_unmultiplied_const(0x42, 0x59, 0x7D, 0x7A),
        history_scroll_bg: Color32::from_rgba_unmultiplied_const(0x42, 0x59, 0x7D, 0x4C),
        filter_input_inactive_bg: Color32::from_rgb(0xF2, 0xF4, 0xF5),
        dialogs_bg_over: Color32::from_rgb(0xF1, 0xF1, 0xF1),
        dialogs_bg_active: Color32::from_rgb(0x18, 0x77, 0xB5),
        border: Color32::from_rgb(0xDB, 0xDB, 0xDB),
        window_shadow_fg: Color32::BLACK,
        divider: Color32::from_rgb(0xEB, 0xEB, 0xEB),
        window_fg: Color32::from_rgb(0x00, 0x00, 0x00),
        history_text_out_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        dialogs_text_fg: Color32::from_rgb(0x62, 0x6D, 0x78),
        dialogs_date_fg: Color32::from_rgb(0x62, 0x6D, 0x78),
        msg_in_date_fg: Color32::from_rgb(0x62, 0x6D, 0x78),
        msg_out_date_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        window_active_text_fg: Color32::from_rgb(0x18, 0x77, 0xB5),
        window_bg_active: Color32::from_rgb(0x18, 0x77, 0xB5),
        active_button_bg: Color32::from_rgb(0x18, 0x77, 0xB5),
        attention_button_fg: Color32::from_rgb(0xD1, 0x4E, 0x4E),
        connecting_bar_bg: Color32::from_rgb(0xE1, 0xA5, 0x3F),
        updating_bar_bg: Color32::from_rgb(0xF1, 0xF1, 0xF1),
        dialogs_draft_fg: Color32::from_rgb(0xDD, 0x4B, 0x39),
        msg_in_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        msg_out_bg: Color32::from_rgb(0x18, 0x77, 0xB5),
        msg_in_bg_selected: Color32::from_rgb(0xCB, 0xE3, 0xF4),
        reply_in_bg: Color32::from_rgb(0xEF, 0xF3, 0xF6),
        reply_out_bg: Color32::from_rgb(0x14, 0x6A, 0xA3),
        msg_in_reply_bar_color: Color32::from_rgb(0x18, 0x77, 0xB5),
        msg_out_reply_bar_color: Color32::from_rgb(0xB9, 0xDD, 0xF6),
        history_link_in_fg: Color32::from_rgb(0x18, 0x77, 0xB5),
        history_link_out_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        msg_in_mono_fg: Color32::from_rgb(0x4E, 0x73, 0x91),
        msg_out_mono_fg: Color32::WHITE,
        code_in_bg: Color32::from_rgba_unmultiplied_const(0xED, 0xF2, 0xF7, 0xE6),
        code_out_bg: Color32::from_rgba_unmultiplied_const(0x1E, 0x5B, 0x96, 0xB8),
        spoiler_in_bg: Color32::from_rgb(0xDD, 0xE3, 0xE9),
        spoiler_out_bg: Color32::from_rgb(0x2E, 0x6B, 0xA9),
        msg_service_bg: Color32::from_rgba_unmultiplied_const(0x36, 0x54, 0x6F, 0xCC),
        dialogs_unread_bg: Color32::from_rgb(0xC8, 0x44, 0x0F),
        dialogs_unread_bg_soft: Color32::from_rgba_unmultiplied_const(0x70, 0x75, 0x79, 0x33),
        dialogs_unread_bg_muted: Color32::from_rgb(0x6C, 0x78, 0x83),
        fab_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        fab_hover: Color32::from_rgb(0xF1, 0xF3, 0xF5),
        fab_fg: Color32::from_rgb(0x74, 0x80, 0x8B),
        rail_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        rail_active: Color32::from_rgb(0xEF, 0xF3, 0xF6),
        rail_fg: Color32::from_rgb(0x8A, 0x99, 0xA8),
        menu_icon_fg: Color32::from_rgb(0x74, 0x80, 0x8B),
        menu_icon_fg_over: Color32::from_rgb(0x8A, 0x8A, 0x8A),
        sent_tick: Color32::from_rgb(0x18, 0x77, 0xB5),
        list_sender: Color32::from_rgb(0x18, 0x77, 0xB5),
        window_fg_active: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        window_bold_fg: Color32::from_rgb(0x22, 0x22, 0x22),
        window_sub_text_fg: Color32::from_rgb(0x62, 0x6D, 0x78),
        window_bg_over: Color32::from_rgb(0xF1, 0xF1, 0xF1),
        window_bg_ripple: Color32::from_rgb(0xE5, 0xE5, 0xE5),
        dialogs_ripple_bg: Color32::from_rgb(0xE5, 0xE5, 0xE5),
        dialogs_name_fg: Color32::from_rgb(0x22, 0x22, 0x22),
        dialogs_draft_fg_active: Color32::from_rgb(0xC6, 0xE1, 0xF7),
        dialogs_unread_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        dialogs_verified_icon_bg: Color32::from_rgb(0x18, 0x77, 0xB5),
        dialogs_verified_icon_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        dialogs_menu_icon_fg: Color32::from_rgb(0x74, 0x80, 0x8B),
        dialogs_menu_icon_fg_over: Color32::from_rgb(0x8A, 0x8A, 0x8A),
        filter_input_active_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        placeholder_fg: Color32::from_rgb(0x62, 0x6D, 0x78),
        placeholder_fg_active: Color32::from_rgb(0x62, 0x6D, 0x78),
        menu_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        menu_bg_over: Color32::from_rgb(0xF1, 0xF1, 0xF1),
        menu_bg_ripple: Color32::from_rgb(0xE5, 0xE5, 0xE5),
        menu_item_bg_over: Color32::from_rgb(0xF1, 0xF1, 0xF1),
        menu_separator_fg: Color32::from_rgb(0xF1, 0xF1, 0xF1),
        toast_bg: Color32::from_rgba_unmultiplied_const(0x2C, 0x30, 0x33, 0xE5),
        toast_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        title_button_fg: Color32::from_rgb(0xAB, 0xAB, 0xAB),
        title_button_bg_active: Color32::from_rgb(0xF1, 0xF1, 0xF1),
        title_button_close_bg_over: Color32::from_rgb(0xE8, 0x11, 0x23),
        input_border_fg: Color32::from_rgb(0xE0, 0xE0, 0xE0),
        active_line_fg: Color32::from_rgb(0xE4, 0x53, 0x1A),
        msg_out_bg_selected: Color32::from_rgb(0x11, 0x5C, 0x8F),
        msg_in_date_fg_selected: Color32::from_rgb(0x6A, 0x9C, 0xC5),
        msg_out_date_fg_selected: Color32::from_rgb(0xCF, 0xE6, 0xFB),
        msg_in_service_fg: Color32::from_rgb(0x18, 0x77, 0xB5),
        msg_out_service_fg: Color32::from_rgb(0xE8, 0xF4, 0xFD),
        history_text_in_fg: Color32::from_rgb(0x00, 0x00, 0x00),
        msg_service_bg_selected: Color32::from_rgba_unmultiplied_const(0x7A, 0x97, 0xB2, 0xA2),
        msg_select_overlay: Color32::from_rgba_unmultiplied_const(0x35, 0x8C, 0xD4, 0x4C),
        msg_date_img_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x54),
        msg_date_img_bg_selected: Color32::from_rgba_unmultiplied_const(0x1C, 0x4A, 0x71, 0x87),
        msg_date_img_fg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0xF2),
        history_scroll_bar_bg_over: Color32::from_rgba_unmultiplied_const(0x42, 0x59, 0x7D, 0xBC),
        history_scroll_bg_over: Color32::from_rgba_unmultiplied_const(0x42, 0x59, 0x7D, 0x6B),
        scroll_bar_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x53),
        scroll_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x1A),
        active_button_bg_over: Color32::from_rgb(0x14, 0x69, 0xA2),
        active_button_bg_ripple: Color32::from_rgb(0x11, 0x5C, 0x8F),
        active_button_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        active_button_fg_over: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        active_button_secondary_fg: Color32::from_rgb(0xCC, 0xE9, 0xFF),
        light_button_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        light_button_bg_over: Color32::from_rgb(0xE3, 0xF1, 0xFA),
        light_button_bg_ripple: Color32::from_rgb(0xC9, 0xE4, 0xF6),
        light_button_fg: Color32::from_rgb(0x18, 0x77, 0xB5),
        attention_button_bg_over: Color32::from_rgba_unmultiplied_const(0xFC, 0xDF, 0xDE, 0xFF),
        attention_button_bg_ripple: Color32::from_rgba_unmultiplied_const(0xF4, 0xC3, 0xC2, 0xFF),
        slider_bg_active: Color32::from_rgb(0x18, 0x77, 0xB5),
        slider_bg_inactive: Color32::from_rgb(0xE1, 0xEA, 0xEF),
        checkbox_fg: Color32::from_rgb(0xB3, 0xB3, 0xB3),
        // tdesktop day `historyPeer*NameFg` (red, orange, purple, green, sea,
        // blue, pink); the blue bucket follows the windowActiveTextFg family.
        peer_name_fg: [
            Color32::from_rgb(0xC0, 0x3D, 0x33),
            Color32::from_rgb(0xCE, 0x67, 0x1B),
            Color32::from_rgb(0x85, 0x44, 0xD6),
            Color32::from_rgb(0x4F, 0xAD, 0x2D),
            Color32::from_rgb(0x29, 0x96, 0xAD),
            Color32::from_rgb(0x3D, 0x8E, 0xE7),
            Color32::from_rgb(0xCD, 0x40, 0x73),
        ],
        peer_userpic_bg: DEFAULT_THEME.colors.peer_userpic_bg,
        peer_userpic_bg2: DEFAULT_THEME.colors.peer_userpic_bg2,
        emoji_skin_tones: DEFAULT_THEME.colors.emoji_skin_tones,
        emoji_tone_default: DEFAULT_THEME.colors.emoji_tone_default,
        media_viewer_scrim: DEFAULT_THEME.colors.media_viewer_scrim,
        media_viewer_bar_bg: DEFAULT_THEME.colors.media_viewer_bar_bg,
        selection_bar_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        selection_bar_fg: Color32::from_rgb(0x00, 0x00, 0x00),
        send_failed_fg: Color32::from_rgb(0xDC, 0x40, 0x48),
        // tdesktop day in-page match highlight (`searchedTextMatchBg`).
        search_highlight_bg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFC, 0x66, 0x9E),
        search_highlight_active_bg: Color32::from_rgb(0xF5, 0xAB, 0x5C),
        // Day voice waveforms: played bars take the accent family on white and
        // lighten on the blue outgoing bubble; pending bars fade translucent.
        msg_waveform_in_active_fg: Color32::from_rgb(0x18, 0x77, 0xB5),
        msg_waveform_in_inactive_fg: Color32::from_rgb(0xD4, 0xDE, 0xE6),
        msg_waveform_out_active_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        msg_waveform_out_inactive_fg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0x4D),
        // Shared translucent shadow: see the field docs on the night palette.
        shell_shadow_fg: DEFAULT_THEME.colors.shell_shadow_fg,
        // Day wallpaper veil: a light wash of the history surface.
        wallpaper_scrim_fg: Color32::from_rgba_unmultiplied_const(0xDC, 0xE7, 0xF0, 0x40),
        // tdesktop day `layerBg`: 50 % black behind the open drawer.
        drawer_scrim_fg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x7F),
        // Muted placeholder tile: the day row-hover gray, not the loud
        // selected-row blue (see the field doc).
        shared_media_placeholder_bg: Color32::from_rgb(0xF1, 0xF1, 0xF1),
        history_unread_bar_bg: Color32::from_rgb(0xFC, 0xFB, 0xFA),
        history_unread_bar_border: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x18),
        history_unread_bar_fg: Color32::from_rgb(0xB8, 0x3C, 0x0B),
    },
    metrics: DEFAULT_THEME.metrics,
    typography: DEFAULT_THEME.typography,
    tooltip: TooltipStyle {
        background: Color32::from_rgb(0xEE, 0xF2, 0xF5),
        border: Color32::from_rgb(0xC9, 0xD1, 0xDB),
        corner_radius: 4,
        delay_ms: 600,
    },
    photo_menu: PhotoMenuStyle {
        background: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        border: Color32::from_rgb(0xEA, 0xEA, 0xEA),
        hover: Color32::from_rgb(0xF1, 0xF1, 0xF1),
        text: Color32::from_rgb(0x00, 0x00, 0x00),
        muted: Color32::from_rgb(0x62, 0x6D, 0x78),
        icon: Color32::from_rgb(0x80, 0x88, 0x90),
        accent: Color32::from_rgb(0x18, 0x77, 0xB5),
        danger: Color32::from_rgb(0xD1, 0x4E, 0x4E),
        reactions_fill: Color32::from_rgb(0xF2, 0xF4, 0xF5),
        width: 248.0,
        compact_width: 218.0,
        row_height: 34.0,
        reaction_size: 29.0,
        corner_radius: 10,
        row_radius: 6,
        padding: 5,
    },
    sidebar_icons: SidebarIconsStyle {
        archive_avatar: Color32::from_rgb(0xBB, 0xBB, 0xBB),
        saved_avatar_top: Color32::from_rgb(0x21, 0x96, 0xDB),
        saved_avatar_bottom: Color32::from_rgb(0xE8, 0x57, 0x1F),
        glyph: Color32::WHITE,
        special_avatar_radius: 23.0,
    },
};

fn color<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Color32, D::Error> {
    let value = String::deserialize(deserializer)?;
    Color32::from_hex(&value)
        .map_err(|_| de::Error::custom(format!("cor hexadecimal inválida: {value}")))
}

fn color_array<'de, D: Deserializer<'de>, const N: usize>(
    deserializer: D,
) -> Result<[Color32; N], D::Error> {
    let values = <Vec<String>>::deserialize(deserializer)?;
    if values.len() != N {
        return Err(de::Error::invalid_length(
            values.len(),
            &format!("um array de {N} cores").as_str(),
        ));
    }
    let mut out = [Color32::TRANSPARENT; N];
    for (slot, value) in out.iter_mut().zip(values) {
        *slot = Color32::from_hex(&value)
            .map_err(|_| de::Error::custom(format!("cor hexadecimal inválida: {value}")))?;
    }
    Ok(out)
}

pub fn current(ctx: &Context) -> Theme {
    ctx.data(|data| data.get_temp(Id::NULL))
        .unwrap_or(DEFAULT_THEME)
}

/// Raises foreground contrast for users who need stronger text separation.
pub fn high_contrast(mut theme: Theme) -> Theme {
    let c = &mut theme.colors;
    c.window_fg = ensure_contrast(c.window_fg, c.window_bg, 7.0);
    c.window_bold_fg = ensure_contrast(c.window_bold_fg, c.window_bg, 7.0);
    c.dialogs_name_fg = ensure_contrast(c.dialogs_name_fg, c.window_bg, 7.0);
    c.dialogs_text_fg = ensure_contrast(c.dialogs_text_fg, c.window_bg, 7.0);
    c.dialogs_date_fg = ensure_contrast(c.dialogs_date_fg, c.window_bg, 7.0);
    c.window_sub_text_fg = ensure_contrast(c.window_sub_text_fg, c.window_bg, 7.0);
    c.history_text_in_fg = ensure_contrast(c.history_text_in_fg, c.msg_in_bg, 7.0);
    c.history_text_out_fg = ensure_contrast(c.history_text_out_fg, c.msg_out_bg, 7.0);
    c.history_link_in_fg = ensure_contrast(c.history_link_in_fg, c.msg_in_bg, 4.5);
    c.history_link_out_fg = ensure_contrast(c.history_link_out_fg, c.msg_out_bg, 4.5);
    c.window_active_text_fg = ensure_contrast(c.window_active_text_fg, c.window_bg, 4.5);
    theme
}

/// WCAG contrast ratio between two opaque colors.
fn contrast(a: Color32, b: Color32) -> f32 {
    fn luminance(c: Color32) -> f32 {
        let channel = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
    }
    let (hi, lo) = { let (a, b) = (luminance(a), luminance(b)); if a >= b { (a, b) } else { (b, a) } };
    (hi + 0.05) / (lo + 0.05)
}

pub(crate) fn ensure_contrast(fg: Color32, bg: Color32, minimum: f32) -> Color32 {
    if contrast(fg, bg) >= minimum { return fg; }
    let black = Color32::from_rgb(0x10, 0x10, 0x10);
    let white = Color32::WHITE;
    let target = if contrast(black, bg) >= contrast(white, bg) { black } else { white };
    for step in 1..=10 {
        let candidate = fg.lerp_to_gamma(target, step as f32 / 10.0);
        if contrast(candidate, bg) >= minimum { return candidate; }
    }
    target
}

pub fn update(ctx: &Context, f: impl FnOnce(&mut Theme)) {
    let mut theme = current(ctx);
    f(&mut theme);
    ctx.data_mut(|data| {
        data.insert_temp(Id::NULL, theme);
    });
}

pub fn set_user_interface_scale(ctx: &Context, scale: u32) {
    if !INTERFACE_SCALES.contains(&scale) {
        return;
    }
    ctx.data_mut(|data| data.insert_temp(user_interface_scale_id(), scale));
    let mut theme = current(ctx);
    theme.metrics.interface_scale = scale;
    ctx.data_mut(|data| {
        data.insert_temp(Id::NULL, theme);
    });
    apply(ctx, theme);
}

fn night_mode_id() -> Id {
    Id::unique("rustgram-night-mode")
}

fn visual_v2_id() -> Id {
    Id::unique("rustgram-visual-v2")
}

/// True while the night palette is active. The app ships dark-first, so a
/// cold context (fixtures, tests) reads as night.
pub fn night(ctx: &Context) -> bool {
    ctx.data(|data| data.get_temp::<bool>(night_mode_id()))
        .unwrap_or(true)
}

/// True while Visual v2 (Telegram Web K `rounded-sections`) is active.
/// Defaults to `false` so Classic v1 remains the cold-context default.
pub fn is_visual_v2(ctx: &Context) -> bool {
    ctx.data(|data| data.get_temp::<bool>(visual_v2_id()))
        .unwrap_or(false)
}

/// Resolves the canonical theme for `(night, visual_v2)` before user scale overrides.
pub fn resolve_theme(night: bool, visual_v2: bool) -> Theme {
    match (visual_v2, night) {
        (false, true) => DEFAULT_THEME,
        (false, false) => LIGHT_THEME,
        (true, true) => crate::visual_v2::WEB_V2_NIGHT_THEME,
        (true, false) => crate::visual_v2::WEB_V2_DAY_THEME,
    }
}

/// Replaces Classic's night-only colors with the light palette while keeping
/// dimensions and timing customizations from `theme.json`.
fn apply_light_palette(theme: &mut Theme) {
    theme.colors = LIGHT_THEME.colors;
    theme.tooltip.background = LIGHT_THEME.tooltip.background;
    theme.tooltip.border = LIGHT_THEME.tooltip.border;

    theme.photo_menu.background = LIGHT_THEME.photo_menu.background;
    theme.photo_menu.border = LIGHT_THEME.photo_menu.border;
    theme.photo_menu.hover = LIGHT_THEME.photo_menu.hover;
    theme.photo_menu.text = LIGHT_THEME.photo_menu.text;
    theme.photo_menu.muted = LIGHT_THEME.photo_menu.muted;
    theme.photo_menu.accent = LIGHT_THEME.photo_menu.accent;
    theme.photo_menu.danger = LIGHT_THEME.photo_menu.danger;
    theme.photo_menu.reactions_fill = LIGHT_THEME.photo_menu.reactions_fill;

    theme.sidebar_icons.archive_avatar = LIGHT_THEME.sidebar_icons.archive_avatar;
    theme.sidebar_icons.saved_avatar_top = LIGHT_THEME.sidebar_icons.saved_avatar_top;
    theme.sidebar_icons.saved_avatar_bottom = LIGHT_THEME.sidebar_icons.saved_avatar_bottom;
    theme.sidebar_icons.glyph = LIGHT_THEME.sidebar_icons.glyph;
}

/// Hot-swaps between Classic v1 (`false`) and Visual v2 (`true`), preserving
/// the active night/day mode and user interface scale preference.
pub fn set_visual_v2(ctx: &Context, enabled: bool) {
    ctx.data_mut(|data| data.insert_temp(visual_v2_id(), enabled));
    let mut theme = resolve_theme(night(ctx), enabled);
    if let Some(scale) = ctx.data(|data| data.get_temp::<u32>(user_interface_scale_id())) {
        theme.metrics.interface_scale = scale;
    }
    ctx.data_mut(|data| {
        data.insert_temp(Id::NULL, theme);
    });
    apply(ctx, theme);
}

/// Hot-swaps the palette between the night and day themes. Both `visual_v2`
/// and the user interface scale preference are carried over.
pub fn set_night(ctx: &Context, night_mode: bool) {
    let visual_v2 = is_visual_v2(ctx);
    let previous = current(ctx);
    if !visual_v2 && night(ctx) {
        ctx.data_mut(|data| data.insert_temp(classic_night_theme_id(), previous));
    }
    ctx.data_mut(|data| data.insert_temp(night_mode_id(), night_mode));
    let mut theme = resolve_theme(night_mode, visual_v2);
    if !visual_v2 {
        if night_mode {
            if let Some(classic_night) =
                ctx.data(|data| data.get_temp::<Theme>(classic_night_theme_id()))
            {
                theme = classic_night;
            }
        } else {
            // `theme.json` customizes Classic's night tokens. Carry its shared
            // geometry and typography through the light palette, then restore
            // the full custom theme when night mode is enabled again.
            theme.metrics = previous.metrics;
            theme.typography = previous.typography;
            theme.tooltip = previous.tooltip;
            theme.photo_menu = previous.photo_menu;
            theme.sidebar_icons = previous.sidebar_icons;
            apply_light_palette(&mut theme);
        }
    }
    if let Some(scale) = ctx.data(|data| data.get_temp::<u32>(user_interface_scale_id())) {
        theme.metrics.interface_scale = scale;
    }
    ctx.data_mut(|data| {
        data.insert_temp(Id::NULL, theme);
    });
    apply(ctx, theme);
}

/// Applies `theme` through `appearance` and re-derives the egui-only visual
/// leftovers: `apply_theme` pins the `Visuals::dark()` baseline, so stock
/// widgets (cursor, hyperlink, untouched strokes) need the matching baseline
/// when the light palette is active.
pub fn apply(ctx: &Context, theme: Theme) {
    crate::appearance::apply_theme(ctx, theme);
    let night = night(ctx);
    ctx.all_styles_mut(|style| {
        let base = if night {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        let visuals = &mut style.visuals;
        visuals.dark_mode = night;
        // egui tunes glyph anti-aliasing per baseline: `TwoCoverageMinusCoverageSq`
        // sharpens white-on-black text, `Off` keeps black-on-white crisp.
        visuals.text_options.color_transfer_function = if night {
            egui::epaint::FontColorTransferFunction::DARK_MODE_DEFAULT
        } else {
            egui::epaint::FontColorTransferFunction::LIGHT_MODE_DEFAULT
        };
        visuals.text_cursor.stroke = base.text_cursor.stroke;
        visuals.hyperlink_color = theme.colors.window_active_text_fg;
        visuals.code_bg_color = theme.colors.code_in_bg;
        visuals.warn_fg_color = theme.colors.connecting_bar_bg;
        visuals.error_fg_color = theme.colors.send_failed_fg;
        visuals.widgets.noninteractive.bg_fill = base.widgets.noninteractive.bg_fill;
        visuals.widgets.noninteractive.fg_stroke = base.widgets.noninteractive.fg_stroke;
        visuals.widgets.inactive.fg_stroke = base.widgets.inactive.fg_stroke;
        visuals.widgets.hovered.fg_stroke = base.widgets.hovered.fg_stroke;
        // egui paints every `strong()` label with the pressed-widget color.
        visuals.widgets.active.fg_stroke.color = theme.colors.window_fg;
        visuals.widgets.open.bg_fill = base.widgets.open.bg_fill;
        visuals.widgets.open.weak_bg_fill = base.widgets.open.weak_bg_fill;
        visuals.widgets.open.fg_stroke = base.widgets.open.fg_stroke;
    });
}

const POLL_INTERVAL: Duration = Duration::from_millis(250);

pub struct Watcher {
    path: PathBuf,
    next_check: Instant,
    observed: Option<Result<String, io::ErrorKind>>,
}

impl Watcher {
    pub fn new() -> Self {
        Self {
            path: std::env::var_os("RUSTGRAM_EGUI_THEME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("theme.json")),
            next_check: Instant::now(),
            observed: None,
        }
    }

    pub fn poll(&mut self, ctx: &Context) {
        if is_visual_v2(ctx) {
            // `theme.json` holds Classic v1 tdesktop tokens; don't clobber an
            // active Visual v2 session during `--dev`.
            return;
        }
        let now = Instant::now();
        if now < self.next_check {
            ctx.request_repaint_after(self.next_check - now);
            return;
        }
        self.next_check = now + POLL_INTERVAL;
        ctx.request_repaint_after(POLL_INTERVAL);

        let observed = std::fs::read_to_string(&self.path).map_err(|error| error.kind());
        if self.observed.as_ref() == Some(&observed) {
            return;
        }
        let theme = match &observed {
            Ok(contents) => serde_json::from_str::<Theme>(contents)
                .map_err(|error| error.to_string())
                .and_then(Theme::validate),
            Err(error) => Err(io::Error::from(*error).to_string()),
        };
        self.observed = Some(observed);
        match theme {
            Ok(mut theme) => {
                // Keep a copy of the file's complete Classic theme so a later
                // light-to-night toggle can restore its custom night palette.
                ctx.data_mut(|data| {
                    data.insert_temp(classic_night_theme_id(), theme);
                });
                if let Some(scale) =
                    ctx.data(|data| data.get_temp::<u32>(user_interface_scale_id()))
                {
                    theme.metrics.interface_scale = scale;
                }
                // theme.json carries the night palette; hot reloads keep the
                // active mode by re-deriving the visual halves from the
                // matching const. Color edits in the file only apply while
                // night mode is on.
                if !night(ctx) {
                    apply_light_palette(&mut theme);
                }
                ctx.data_mut(|data| {
                    data.insert_temp(Id::NULL, theme);
                });
                apply(ctx, theme);
            }
            Err(error) => eprintln!(
                "Tema do Rustgram ({}) ignorado. {error}",
                self.path.display()
            ),
        }
    }

    /// Forces the next development poll to reload the file after another theme
    /// source temporarily owned the live context.
    pub fn force_reload(&mut self) {
        self.observed = None;
        self.next_check = Instant::now();
    }
}

impl Theme {
    pub(crate) fn validate(self) -> Result<Self, String> {
        let photo_menu = self.photo_menu;
        let metrics = self.metrics;
        for (name, value) in [
            ("photo_menu.width", photo_menu.width),
            ("photo_menu.compact_width", photo_menu.compact_width),
            ("photo_menu.row_height", photo_menu.row_height),
            ("photo_menu.reaction_size", photo_menu.reaction_size),
            (
                "sidebar_icons.special_avatar_radius",
                self.sidebar_icons.special_avatar_radius,
            ),
            ("metrics.top_bar_height", metrics.top_bar_height),
            ("metrics.composer_height", metrics.composer_height),
            ("metrics.dialog_row_height", metrics.dialog_row_height),
            ("metrics.dialog_avatar", metrics.dialog_avatar),
            ("metrics.dialog_avatar_left", metrics.dialog_avatar_left),
            ("metrics.dialog_avatar_top", metrics.dialog_avatar_top),
            ("metrics.dialog_name_left", metrics.dialog_name_left),
            ("metrics.dialog_name_top", metrics.dialog_name_top),
            ("metrics.dialog_preview_top", metrics.dialog_preview_top),
            ("metrics.dialog_date_top", metrics.dialog_date_top),
            ("metrics.dialog_right_padding", metrics.dialog_right_padding),
            ("metrics.dialog_badge_top", metrics.dialog_badge_top),
            ("metrics.bubble_max_width", metrics.bubble_max_width),
            ("metrics.chat_avatar", metrics.chat_avatar),
            ("metrics.style_scale", metrics.style_scale),
            ("metrics.menu_row_height", metrics.menu_row_height),
            ("metrics.popup_radius", metrics.popup_radius),
            ("metrics.round_radius_small", metrics.round_radius_small),
            ("metrics.button_radius", metrics.button_radius),
            ("typography.small", self.typography.small),
            ("typography.body", self.typography.body),
            ("typography.button", self.typography.button),
            ("typography.menu", self.typography.menu),
            ("typography.heading", self.typography.heading),
            ("typography.title", self.typography.title),
            ("typography.dialog_name", self.typography.dialog_name),
            ("typography.dialog_preview", self.typography.dialog_preview),
            ("typography.dialog_date", self.typography.dialog_date),
            ("typography.message", self.typography.message),
            ("typography.sender_name", self.typography.sender_name),
            ("typography.reply", self.typography.reply),
            ("typography.caption", self.typography.caption),
            ("typography.metadata", self.typography.metadata),
            ("typography.badge", self.typography.badge),
            ("typography.tiny", self.typography.tiny),
            ("typography.monospace", self.typography.monospace),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return Err(format!("{name} deve ser um número positivo."));
            }
        }
        if !INTERFACE_SCALES.contains(&metrics.interface_scale) {
            return Err(
                "metrics.interface_scale deve usar uma escala suportada entre 75 e 300%.".into(),
            );
        }
        if photo_menu.padding < 0
            || photo_menu.width <= f32::from(photo_menu.padding) * 2.0
            || photo_menu.compact_width <= f32::from(photo_menu.padding) * 2.0
        {
            return Err("photo_menu.padding deve caber nas larguras do menu.".into());
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_reloads_and_keeps_the_previous_theme_during_invalid_saves() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("theme.json");
        let ctx = Context::default();
        assert_eq!(current(&ctx).photo_menu.row_height, 34.0);

        let mut theme = serde_json::json!({
            "photo_menu": {
                "background": "#17212b", "border": "#0f1923", "hover": "#202b36",
                "text": "#f5f5f5", "muted": "#7f91a4", "accent": "#6ab3f3",
                "danger": "#f59397", "reactions_fill": "#242f3d", "width": 258.0,
                "row_height": 46.0, "reaction_size": 29.0, "corner_radius": 12,
                "row_radius": 7, "padding": 5
            },
            "sidebar_icons": {
                "archive_avatar": "#3e546a", "saved_avatar_top": "#6ab3f3",
                "saved_avatar_bottom": "#4082bc", "glyph": "#ffffff",
                "special_avatar_radius": 23.0
            }
        });
        std::fs::write(&path, theme.to_string()).unwrap();
        let mut watcher = Watcher {
            path: path.clone(),
            next_check: Instant::now(),
            observed: None,
        };
        watcher.poll(&ctx);
        assert_eq!(current(&ctx).photo_menu.row_height, 46.0);

        std::fs::write(&path, "{").unwrap();
        watcher.next_check = Instant::now();
        watcher.poll(&ctx);
        assert_eq!(current(&ctx).photo_menu.row_height, 46.0);

        theme["photo_menu"]["row_height"] = 39.0.into();
        let replacement = dir.path().join("replacement.json");
        std::fs::write(&replacement, theme.to_string()).unwrap();
        std::fs::rename(replacement, &path).unwrap();
        watcher.next_check = Instant::now();
        watcher.poll(&ctx);
        assert_eq!(current(&ctx).photo_menu.row_height, 39.0);
    }

    #[test]
    fn watcher_keeps_light_palette_and_restores_custom_night_theme() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("theme.json");
        std::fs::write(
            &path,
            serde_json::json!({
                "colors": {"windowBg": "#0c2238"},
                "metrics": {"dialog_row_height": 61.0},
                "typography": {"message": 19.0},
                "tooltip": {
                    "background": "#010203", "border": "#040506",
                    "corner_radius": 8, "delay_ms": 900
                },
                "photo_menu": {
                    "background": "#112233", "width": 277.0, "row_height": 48.0
                },
                "sidebar_icons": {"glyph": "#111111", "special_avatar_radius": 26.0}
            })
            .to_string(),
        )
        .unwrap();

        let ctx = Context::default();
        set_night(&ctx, false);
        let mut watcher = Watcher {
            path,
            next_check: Instant::now(),
            observed: None,
        };
        watcher.poll(&ctx);

        let light = current(&ctx);
        assert!(!night(&ctx));
        assert_eq!(light.colors.window_bg, LIGHT_THEME.colors.window_bg);
        assert_eq!(light.metrics.dialog_row_height, 61.0);
        assert_eq!(light.typography.message, 19.0);
        assert_eq!(light.tooltip.background, LIGHT_THEME.tooltip.background);
        assert_eq!(light.tooltip.delay_ms, 900);
        assert_eq!(light.photo_menu.background, LIGHT_THEME.photo_menu.background);
        assert_eq!(light.photo_menu.width, 277.0);
        assert_eq!(light.sidebar_icons.glyph, LIGHT_THEME.sidebar_icons.glyph);
        assert_eq!(light.sidebar_icons.special_avatar_radius, 26.0);

        set_night(&ctx, true);
        let dark = current(&ctx);
        assert!(night(&ctx));
        assert_eq!(dark.colors.window_bg, Color32::from_rgb(12, 34, 56));
        assert_eq!(dark.metrics.dialog_row_height, 61.0);
        assert_eq!(dark.typography.message, 19.0);
        assert_eq!(dark.tooltip.background, Color32::from_rgb(1, 2, 3));
        assert_eq!(dark.photo_menu.background, Color32::from_rgb(17, 34, 51));
        assert_eq!(dark.sidebar_icons.glyph, Color32::from_rgb(17, 17, 17));
    }

    #[test]
    fn partial_theme_json_fills_tdesktop_defaults() {
        let parsed: Theme = serde_json::from_str(r#"{"metrics":{"interface_scale":75}}"#).unwrap();
        assert_eq!(parsed.metrics.interface_scale, 75);
        assert_eq!(parsed.metrics.top_bar_height, 54.0);
        assert_eq!(parsed.colors.window_bg, Color32::from_rgb(0x17, 0x21, 0x2B));
        assert_eq!(parsed.photo_menu.compact_width, 218.0);
        assert_eq!(parsed.photo_menu.icon, DEFAULT_THEME.photo_menu.icon);
    }

    #[test]
    fn scaled_multiplies_metrics_and_type_by_the_interface_scale() {
        let base = DEFAULT_THEME;
        let same = base.scaled(150);
        assert_eq!(same.metrics.dialog_row_height, 62.0 * 1.5);
        assert_eq!(same.typography.body, 13.0 * 1.5);
        let half = base.scaled(75);
        assert!((half.metrics.top_bar_height - base.metrics.top_bar_height * 0.75).abs() < 1e-5);
    }

    #[test]
    fn bundled_theme_json_is_valid_and_matches_defaults() {
        let parsed: Theme = serde_json::from_str(include_str!("../theme.json")).unwrap();
        parsed.validate().unwrap();
    }

    #[test]
    fn light_theme_swaps_the_palette_and_keeps_the_metrics() {
        assert_eq!(LIGHT_THEME.metrics, DEFAULT_THEME.metrics);
        assert_eq!(LIGHT_THEME.typography, DEFAULT_THEME.typography);
        assert_ne!(LIGHT_THEME.colors.window_bg, DEFAULT_THEME.colors.window_bg);
        assert_eq!(
            LIGHT_THEME.colors.window_bg,
            Color32::from_rgb(0xFF, 0xFF, 0xFF)
        );
        assert_eq!(
            LIGHT_THEME.colors.msg_out_bg,
            Color32::from_rgb(0x18, 0x77, 0xB5)
        );
        LIGHT_THEME.validate().unwrap();
    }

    #[test]
    fn set_night_hot_swaps_the_palette_and_keeps_the_scale() {
        let ctx = Context::default();
        assert!(night(&ctx));
        set_night(&ctx, false);
        assert!(!night(&ctx));
        assert_eq!(current(&ctx).colors.window_bg, LIGHT_THEME.colors.window_bg);
        assert_eq!(current(&ctx).colors.msg_out_bg, LIGHT_THEME.colors.msg_out_bg);
        set_user_interface_scale(&ctx, 200);
        assert_eq!(current(&ctx).colors.window_bg, LIGHT_THEME.colors.window_bg);
        assert_eq!(current(&ctx).metrics.interface_scale, 200);
        set_night(&ctx, true);
        assert_eq!(current(&ctx).colors.window_bg, DEFAULT_THEME.colors.window_bg);
        assert_eq!(current(&ctx).metrics.interface_scale, 200);
    }

    #[test]
    fn visual_v2_defaults_to_false_and_preserves_classic_theme() {
        let ctx = Context::default();
        assert!(!is_visual_v2(&ctx));
        assert!(night(&ctx));
        assert_eq!(current(&ctx), DEFAULT_THEME);
        assert_eq!(resolve_theme(true, false), DEFAULT_THEME);
        assert_eq!(resolve_theme(false, false), LIGHT_THEME);

        crate::visual_v2::WEB_V2_NIGHT_THEME.validate().unwrap();
        crate::visual_v2::WEB_V2_DAY_THEME.validate().unwrap();
    }

    #[test]
    fn set_visual_v2_hot_swaps_night_and_day_themes() {
        let ctx = Context::default();
        set_visual_v2(&ctx, true);
        assert!(is_visual_v2(&ctx));
        assert_eq!(current(&ctx), crate::visual_v2::WEB_V2_NIGHT_THEME);
        assert_eq!(
            current(&ctx).colors.window_bg,
            Color32::from_rgb(0x21, 0x21, 0x21)
        );
        assert_eq!(
            current(&ctx).colors.msg_out_bg,
            Color32::from_rgb(0x1D, 0x5C, 0x8C)
        );

        set_night(&ctx, false);
        assert!(is_visual_v2(&ctx));
        assert!(!night(&ctx));
        assert_eq!(current(&ctx), crate::visual_v2::WEB_V2_DAY_THEME);

        set_visual_v2(&ctx, false);
        assert!(!is_visual_v2(&ctx));
        assert_eq!(current(&ctx), LIGHT_THEME);

        set_night(&ctx, true);
        set_visual_v2(&ctx, true);
        assert_eq!(current(&ctx), crate::visual_v2::WEB_V2_NIGHT_THEME);
        set_visual_v2(&ctx, false);
        assert_eq!(current(&ctx), DEFAULT_THEME);
    }

    #[test]
    fn set_night_preserves_visual_v2_and_interface_scale() {
        let ctx = Context::default();
        set_user_interface_scale(&ctx, 175);
        set_visual_v2(&ctx, true);
        assert!(is_visual_v2(&ctx));
        assert_eq!(current(&ctx).metrics.interface_scale, 175);
        assert_eq!(
            current(&ctx).colors.history_bg,
            crate::visual_v2::WEB_V2_NIGHT_THEME.colors.history_bg
        );

        set_night(&ctx, false);
        assert!(is_visual_v2(&ctx));
        assert!(!night(&ctx));
        assert_eq!(
            current(&ctx).colors.history_bg,
            crate::visual_v2::WEB_V2_DAY_THEME.colors.history_bg
        );
        assert_eq!(
            current(&ctx).colors.msg_out_bg,
            crate::visual_v2::WEB_V2_DAY_THEME.colors.msg_out_bg
        );
        assert_eq!(current(&ctx).metrics.interface_scale, 175);

        set_night(&ctx, true);
        assert!(is_visual_v2(&ctx));
        assert!(night(&ctx));
        assert_eq!(
            current(&ctx).colors.window_bg,
            crate::visual_v2::WEB_V2_NIGHT_THEME.colors.window_bg
        );
        assert_eq!(current(&ctx).metrics.interface_scale, 175);
    }

    #[test]
    fn night_toggle_preserves_custom_classic_theme_tokens() {
        let ctx = Context::default();
        let mut custom = DEFAULT_THEME;
        custom.colors.window_bg = Color32::from_rgb(12, 34, 56);
        custom.metrics.dialog_row_height = 61.0;
        custom.typography.message = 19.0;
        update(&ctx, |theme| *theme = custom);

        set_night(&ctx, false);
        let light = current(&ctx);
        assert_eq!(light.colors.window_bg, LIGHT_THEME.colors.window_bg);
        assert_eq!(light.metrics.dialog_row_height, 61.0);
        assert_eq!(light.typography.message, 19.0);

        set_night(&ctx, true);
        let restored = current(&ctx);
        assert_eq!(restored.colors.window_bg, Color32::from_rgb(12, 34, 56));
        assert_eq!(restored.metrics.dialog_row_height, 61.0);
        assert_eq!(restored.typography.message, 19.0);
    }

    #[test]
    fn strong_labels_stay_readable_in_every_theme() {
        let ctx = Context::default();
        for visual_v2 in [false, true] {
            set_visual_v2(&ctx, visual_v2);
            for night in [false, true] {
                for theme in [resolve_theme(night, visual_v2), crate::telegram_palettes::resolve(night, visual_v2)] {
                    set_night(&ctx, night);
                    apply(&ctx, theme);
                    let strong = ctx.global_style().visuals.strong_text_color();
                    assert!(contrast(strong, theme.colors.window_bg) >= 7.0, "night={night} v2={visual_v2}: {strong:?}");
                }
            }
        }
    }

    #[test]
    fn brand_themes_keep_text_readable_without_high_contrast() {
        for (name, theme) in [
            ("v1 night", DEFAULT_THEME),
            ("v1 day", LIGHT_THEME),
            ("v2 night", crate::visual_v2::WEB_V2_NIGHT_THEME),
            ("v2 day", crate::visual_v2::WEB_V2_DAY_THEME),
        ] {
            let c = theme.colors;
            for (role, fg, bg, minimum) in [
                ("text", c.window_fg, c.window_bg, 7.0),
                ("preview", c.dialogs_text_fg, c.window_bg, 4.5),
                ("sub text", c.window_sub_text_fg, c.window_bg, 4.5),
                ("placeholder", c.placeholder_fg, c.filter_input_inactive_bg, 4.5),
                ("accent text", c.window_active_text_fg, c.window_bg, 4.5),
                ("incoming text", c.history_text_in_fg, c.msg_in_bg, 7.0),
                ("incoming date", over(c.msg_in_date_fg, c.msg_in_bg), c.msg_in_bg, 4.5),
                ("incoming link", c.history_link_in_fg, c.msg_in_bg, 4.5),
                ("outgoing text", c.history_text_out_fg, c.msg_out_bg, 4.5),
                ("outgoing date", over(c.msg_out_date_fg, c.msg_out_bg), c.msg_out_bg, 4.5),
                ("outgoing link", c.history_link_out_fg, c.msg_out_bg, 4.5),
                ("active row", c.window_fg_active, c.dialogs_bg_active, 4.5),
                ("button", c.active_button_fg, c.active_button_bg, 4.5),
                ("button hover", c.active_button_fg_over, c.active_button_bg_over, 4.0),
                ("unread badge", c.dialogs_unread_fg, c.dialogs_unread_bg, 4.5),
                ("active line", c.active_line_fg, c.window_bg, 3.0),
                ("saved glyph, blue end", theme.sidebar_icons.glyph, theme.sidebar_icons.saved_avatar_top, 3.0),
                ("saved glyph, orange end", theme.sidebar_icons.glyph, theme.sidebar_icons.saved_avatar_bottom, 3.0),
            ] {
                let ratio = contrast(fg, bg);
                assert!(ratio >= minimum, "{name}: {role} is {ratio:.2}:1, needs {minimum}:1");
            }
        }
    }

    /// Flattens a translucent (premultiplied) foreground onto an opaque surface.
    fn over(fg: Color32, bg: Color32) -> Color32 {
        bg.blend(fg)
    }

    #[test]
    fn high_contrast_tokens_meet_text_contrast_targets() {
        for mut theme in [DEFAULT_THEME, LIGHT_THEME, crate::visual_v2::WEB_V2_NIGHT_THEME,
            crate::visual_v2::WEB_V2_DAY_THEME]
        {
            theme.colors.window_fg = Color32::from_rgb(120, 120, 120);
            theme.colors.dialogs_text_fg = Color32::from_rgb(120, 120, 120);
            let high = high_contrast(theme);
            assert!(ensure_contrast(high.colors.window_fg, high.colors.window_bg, 7.0)
                == high.colors.window_fg);
            assert!(ensure_contrast(high.colors.dialogs_text_fg, high.colors.window_bg, 7.0)
                == high.colors.dialogs_text_fg);
            assert!(ensure_contrast(high.colors.history_text_in_fg, high.colors.msg_in_bg, 7.0)
                == high.colors.history_text_in_fg);
        }
    }
}

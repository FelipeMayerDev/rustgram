//! Telegram's own palettes, offered in Settings. Only the roles that differ
//! from the Rustgram theme are listed; sizes are shared.
//! V1 follows Telegram Desktop 7.3.2, V2 follows Telegram Web.

use eframe::egui::Color32;

use crate::theme::*;
use crate::visual_v2::{WEB_V2_DAY_THEME, WEB_V2_NIGHT_THEME};

pub fn resolve(night: bool, visual_v2: bool) -> Theme {
    match (visual_v2, night) {
        (false, true) => CLASSIC_NIGHT,
        (false, false) => CLASSIC_DAY,
        (true, true) => WEB_NIGHT,
        (true, false) => WEB_DAY,
    }
}

const CLASSIC_NIGHT: Theme = Theme {
    colors: Palette {
        dialogs_bg_active: Color32::from_rgb(0x2B, 0x52, 0x78),
        dialogs_text_fg: Color32::from_rgb(0x7F, 0x91, 0xA4),
        dialogs_date_fg: Color32::from_rgb(0x86, 0x96, 0xA8),
        msg_in_date_fg: Color32::from_rgb(0x6D, 0x7F, 0x8F),
        msg_out_date_fg: Color32::from_rgb(0x7D, 0xA8, 0xD3),
        window_active_text_fg: Color32::from_rgb(0x6A, 0xB3, 0xF3),
        window_bg_active: Color32::from_rgb(0x52, 0x88, 0xC1),
        active_button_bg: Color32::from_rgb(0x2F, 0x6E, 0xA5),
        msg_out_bg: Color32::from_rgb(0x2B, 0x52, 0x78),
        msg_in_bg_selected: Color32::from_rgb(0x2E, 0x70, 0xA5),
        reply_out_bg: Color32::from_rgb(0x32, 0x5E, 0x87),
        msg_in_reply_bar_color: Color32::from_rgb(0x42, 0x9B, 0xDB),
        msg_out_reply_bar_color: Color32::from_rgb(0x65, 0xB9, 0xF4),
        history_link_in_fg: Color32::from_rgb(0x70, 0xBA, 0xF5),
        history_link_out_fg: Color32::from_rgb(0x83, 0xCA, 0xFF),
        msg_in_mono_fg: Color32::from_rgb(0x5A, 0x8C, 0xB7),
        msg_out_mono_fg: Color32::from_rgb(0xAE, 0xD1, 0xF3),
        dialogs_unread_bg: Color32::from_rgb(0x40, 0x82, 0xBC),
        sent_tick: Color32::from_rgb(0x6B, 0xBF, 0xFF),
        list_sender: Color32::from_rgb(0x73, 0xB9, 0xF5),
        window_sub_text_fg: Color32::from_rgb(0x70, 0x84, 0x99),
        dialogs_verified_icon_bg: Color32::from_rgb(0x6A, 0xB3, 0xF3),
        placeholder_fg: Color32::from_rgb(0x6D, 0x78, 0x83),
        placeholder_fg_active: Color32::from_rgb(0x4F, 0x5B, 0x67),
        active_line_fg: Color32::from_rgb(0x63, 0x96, 0xCB),
        msg_out_bg_selected: Color32::from_rgb(0x2E, 0x70, 0xA5),
        msg_in_service_fg: Color32::from_rgb(0x71, 0xBA, 0xFA),
        msg_out_service_fg: Color32::from_rgb(0x90, 0xCA, 0xFF),
        active_button_bg_over: Color32::from_rgb(0x34, 0x76, 0xAB),
        active_button_bg_ripple: Color32::from_rgb(0x3B, 0x7C, 0xB1),
        light_button_fg: Color32::from_rgb(0x6A, 0xB2, 0xF2),
        slider_bg_active: Color32::from_rgb(0x4A, 0x81, 0xBC),
        search_highlight_active_bg: Color32::from_rgb(0x35, 0x85, 0xD4),
        msg_waveform_in_active_fg: Color32::from_rgb(0x6A, 0xB3, 0xF3),
        msg_waveform_out_active_fg: Color32::from_rgb(0x83, 0xCA, 0xFF),
        shared_media_placeholder_bg: Color32::from_rgb(0x2B, 0x52, 0x78),
        history_unread_bar_fg: Color32::from_rgb(0x6A, 0xB3, 0xF3),
        ..DEFAULT_THEME.colors
    },
    photo_menu: PhotoMenuStyle {
        muted: Color32::from_rgb(0x6C, 0x78, 0x83),
        accent: Color32::from_rgb(0x6A, 0xB3, 0xF3),
        ..DEFAULT_THEME.photo_menu
    },
    sidebar_icons: SidebarIconsStyle {
        saved_avatar_top: Color32::from_rgb(0x6A, 0xB3, 0xF3),
        saved_avatar_bottom: Color32::from_rgb(0x40, 0x82, 0xBC),
        ..DEFAULT_THEME.sidebar_icons
    },
    ..DEFAULT_THEME
};

const CLASSIC_DAY: Theme = Theme {
    colors: Palette {
        history_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        dialogs_bg_active: Color32::from_rgb(0x43, 0x88, 0xF5),
        dialogs_text_fg: Color32::from_rgb(0x99, 0x99, 0x99),
        dialogs_date_fg: Color32::from_rgb(0x99, 0x99, 0x99),
        msg_in_date_fg: Color32::from_rgb(0xA0, 0xAC, 0xB6),
        window_active_text_fg: Color32::from_rgb(0x3D, 0x8E, 0xE7),
        window_bg_active: Color32::from_rgb(0x42, 0x9A, 0xED),
        active_button_bg: Color32::from_rgb(0x42, 0x9A, 0xED),
        msg_out_bg: Color32::from_rgb(0x3E, 0x8E, 0xE7),
        msg_in_bg_selected: Color32::from_rgb(0xC2, 0xDC, 0xF2),
        reply_out_bg: Color32::from_rgb(0x4B, 0x97, 0xE8),
        msg_in_reply_bar_color: Color32::from_rgb(0x37, 0xA1, 0xDE),
        msg_out_reply_bar_color: Color32::from_rgb(0x8F, 0xC2, 0xF5),
        history_link_in_fg: Color32::from_rgb(0x3D, 0x8E, 0xE7),
        msg_out_mono_fg: Color32::from_rgb(0xD6, 0xE9, 0xFC),
        msg_service_bg: Color32::from_rgba_unmultiplied_const(0x4A, 0x6E, 0x92, 0x99),
        dialogs_unread_bg: Color32::from_rgb(0x42, 0x9A, 0xED),
        dialogs_unread_bg_muted: Color32::from_rgb(0xBB, 0xBB, 0xBB),
        fab_fg: Color32::from_rgb(0x99, 0x99, 0x99),
        menu_icon_fg: Color32::from_rgb(0x99, 0x99, 0x99),
        sent_tick: Color32::from_rgb(0x42, 0x9A, 0xED),
        list_sender: Color32::from_rgb(0x3D, 0x8E, 0xE7),
        window_sub_text_fg: Color32::from_rgb(0x99, 0x99, 0x99),
        dialogs_verified_icon_bg: Color32::from_rgb(0x42, 0x9A, 0xED),
        dialogs_menu_icon_fg: Color32::from_rgb(0x99, 0x99, 0x99),
        placeholder_fg: Color32::from_rgb(0x99, 0x99, 0x99),
        placeholder_fg_active: Color32::from_rgb(0xAA, 0xAA, 0xAA),
        active_line_fg: Color32::from_rgb(0x37, 0xA1, 0xDE),
        msg_out_bg_selected: Color32::from_rgb(0x34, 0x77, 0xCB),
        msg_in_service_fg: Color32::from_rgb(0x3D, 0x8E, 0xE7),
        msg_out_service_fg: Color32::from_rgb(0xD8, 0xEA, 0xFC),
        active_button_bg_over: Color32::from_rgb(0x3A, 0x9E, 0xEB),
        active_button_bg_ripple: Color32::from_rgb(0x1F, 0x87, 0xDB),
        light_button_fg: Color32::from_rgb(0x3D, 0x8E, 0xE7),
        slider_bg_active: Color32::from_rgb(0x42, 0x9A, 0xED),
        msg_waveform_in_active_fg: Color32::from_rgb(0x42, 0x9A, 0xED),
        msg_waveform_out_active_fg: Color32::from_rgb(0xD6, 0xE9, 0xFC),
        wallpaper_scrim_fg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x2E),
        history_unread_bar_fg: Color32::from_rgb(0x53, 0x8B, 0xB4),
        ..LIGHT_THEME.colors
    },
    photo_menu: PhotoMenuStyle {
        muted: Color32::from_rgb(0x99, 0x99, 0x99),
        accent: Color32::from_rgb(0x3D, 0x8E, 0xE7),
        ..LIGHT_THEME.photo_menu
    },
    sidebar_icons: SidebarIconsStyle {
        saved_avatar_top: Color32::from_rgb(0x4A, 0xA6, 0xEF),
        saved_avatar_bottom: Color32::from_rgb(0x2F, 0x86, 0xD8),
        ..LIGHT_THEME.sidebar_icons
    },
    ..LIGHT_THEME
};

const WEB_NIGHT: Theme = Theme {
    colors: Palette {
        dialogs_bg_active: Color32::from_rgb(0x87, 0x74, 0xE1),
        msg_out_date_fg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0xA6),
        window_active_text_fg: Color32::from_rgb(0x87, 0x74, 0xE1),
        window_bg_active: Color32::from_rgb(0x87, 0x74, 0xE1),
        active_button_bg: Color32::from_rgb(0x87, 0x74, 0xE1),
        msg_out_bg: Color32::from_rgb(0x76, 0x6A, 0xC8),
        msg_in_bg_selected: Color32::from_rgb(0x29, 0x27, 0x30),
        reply_in_bg: Color32::from_rgb(0x29, 0x27, 0x30),
        msg_in_reply_bar_color: Color32::from_rgb(0x87, 0x74, 0xE1),
        history_link_in_fg: Color32::from_rgb(0x87, 0x74, 0xE1),
        msg_in_mono_fg: Color32::from_rgb(0xB2, 0xA6, 0xEB),
        spoiler_out_bg: Color32::from_rgb(0x6A, 0x5A, 0xC2),
        dialogs_unread_bg: Color32::from_rgb(0x87, 0x74, 0xE1),
        fab_bg: Color32::from_rgb(0x87, 0x74, 0xE1),
        fab_hover: Color32::from_rgb(0x93, 0x82, 0xE6),
        rail_active: Color32::from_rgb(0x29, 0x27, 0x30),
        sent_tick: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        list_sender: Color32::from_rgb(0x87, 0x74, 0xE1),
        dialogs_verified_icon_bg: Color32::from_rgb(0x87, 0x74, 0xE1),
        dialogs_menu_icon_fg: Color32::from_rgb(0x70, 0x75, 0x79),
        placeholder_fg: Color32::from_rgb(0x70, 0x75, 0x79),
        active_line_fg: Color32::from_rgb(0x87, 0x74, 0xE1),
        msg_out_bg_selected: Color32::from_rgb(0x77, 0x65, 0xCE),
        msg_in_service_fg: Color32::from_rgb(0x87, 0x74, 0xE1),
        msg_service_bg_selected: Color32::from_rgba_unmultiplied_const(0x87, 0x74, 0xE1, 0x80),
        msg_select_overlay: Color32::from_rgba_unmultiplied_const(0x77, 0x30, 0x90, 0x66),
        msg_date_img_bg_selected: Color32::from_rgba_unmultiplied_const(0x77, 0x30, 0x90, 0x87),
        active_button_bg_over: Color32::from_rgb(0x93, 0x82, 0xE6),
        active_button_bg_ripple: Color32::from_rgb(0x77, 0x65, 0xCE),
        light_button_bg_over: Color32::from_rgb(0x29, 0x27, 0x30),
        light_button_bg_ripple: Color32::from_rgb(0x32, 0x2F, 0x3D),
        light_button_fg: Color32::from_rgb(0x87, 0x74, 0xE1),
        slider_bg_active: Color32::from_rgb(0x87, 0x74, 0xE1),
        search_highlight_bg: Color32::from_rgba_unmultiplied_const(0x77, 0x30, 0x90, 0x66),
        search_highlight_active_bg: Color32::from_rgb(0x87, 0x74, 0xE1),
        msg_waveform_in_active_fg: Color32::from_rgb(0x87, 0x74, 0xE1),
        history_unread_bar_fg: Color32::from_rgb(0x87, 0x74, 0xE1),
        ..WEB_V2_NIGHT_THEME.colors
    },
    photo_menu: PhotoMenuStyle {
        muted: Color32::from_rgb(0x70, 0x75, 0x79),
        icon: Color32::from_rgb(0x70, 0x75, 0x79),
        accent: Color32::from_rgb(0x87, 0x74, 0xE1),
        ..WEB_V2_NIGHT_THEME.photo_menu
    },
    sidebar_icons: SidebarIconsStyle {
        saved_avatar_top: Color32::from_rgb(0xB2, 0xA6, 0xEB),
        saved_avatar_bottom: Color32::from_rgb(0x87, 0x74, 0xE1),
        ..WEB_V2_NIGHT_THEME.sidebar_icons
    },
    ..WEB_V2_NIGHT_THEME
};

const WEB_DAY: Theme = Theme {
    colors: Palette {
        history_bg: Color32::from_rgb(0xDC, 0xE6, 0xD5),
        history_scroll_bg: Color32::from_rgb(0xDC, 0xE6, 0xD5),
        dialogs_bg_active: Color32::from_rgb(0x33, 0x90, 0xEC),
        dialogs_text_fg: Color32::from_rgb(0x70, 0x75, 0x79),
        dialogs_date_fg: Color32::from_rgb(0x70, 0x75, 0x79),
        msg_in_date_fg: Color32::from_rgb(0x70, 0x75, 0x79),
        msg_out_date_fg: Color32::from_rgb(0x4F, 0xAE, 0x4E),
        window_active_text_fg: Color32::from_rgb(0x33, 0x90, 0xEC),
        window_bg_active: Color32::from_rgb(0x33, 0x90, 0xEC),
        active_button_bg: Color32::from_rgb(0x33, 0x90, 0xEC),
        msg_out_bg: Color32::from_rgb(0xEE, 0xFF, 0xDE),
        msg_in_bg_selected: Color32::from_rgba_unmultiplied_const(0x33, 0x90, 0xEC, 0x26),
        reply_in_bg: Color32::from_rgba_unmultiplied_const(0x33, 0x90, 0xEC, 0x1A),
        reply_out_bg: Color32::from_rgba_unmultiplied_const(0x4F, 0xAE, 0x4E, 0x1A),
        msg_in_reply_bar_color: Color32::from_rgb(0x33, 0x90, 0xEC),
        msg_out_reply_bar_color: Color32::from_rgb(0x4F, 0xAE, 0x4E),
        history_link_in_fg: Color32::from_rgb(0x33, 0x90, 0xEC),
        history_link_out_fg: Color32::from_rgb(0x33, 0x90, 0xEC),
        msg_in_mono_fg: Color32::from_rgb(0x33, 0x90, 0xEC),
        msg_out_mono_fg: Color32::from_rgb(0x35, 0x88, 0x34),
        code_out_bg: Color32::from_rgba_unmultiplied_const(0x4F, 0xAE, 0x4E, 0x1F),
        spoiler_out_bg: Color32::from_rgb(0xC5, 0xE5, 0xB5),
        msg_service_bg: Color32::from_rgba_unmultiplied_const(0x4A, 0x95, 0x45, 0x99),
        dialogs_unread_bg: Color32::from_rgb(0x33, 0x90, 0xEC),
        fab_bg: Color32::from_rgb(0x33, 0x90, 0xEC),
        fab_hover: Color32::from_rgb(0x2B, 0x82, 0xD9),
        sent_tick: Color32::from_rgb(0x4F, 0xAE, 0x4E),
        list_sender: Color32::from_rgb(0x33, 0x90, 0xEC),
        window_sub_text_fg: Color32::from_rgb(0x70, 0x75, 0x79),
        dialogs_verified_icon_bg: Color32::from_rgb(0x33, 0x90, 0xEC),
        placeholder_fg: Color32::from_rgb(0x70, 0x75, 0x79),
        placeholder_fg_active: Color32::from_rgb(0x99, 0x99, 0x99),
        active_line_fg: Color32::from_rgb(0x33, 0x90, 0xEC),
        msg_out_bg_selected: Color32::from_rgb(0xD4, 0xF0, 0xC2),
        msg_out_date_fg_selected: Color32::from_rgb(0x4F, 0xAE, 0x4E),
        msg_in_service_fg: Color32::from_rgb(0x33, 0x90, 0xEC),
        msg_out_service_fg: Color32::from_rgb(0x4F, 0xAE, 0x4E),
        msg_select_overlay: Color32::from_rgba_unmultiplied_const(0x33, 0x90, 0xEC, 0x26),
        msg_date_img_bg_selected: Color32::from_rgba_unmultiplied_const(0x33, 0x90, 0xEC, 0x70),
        active_button_bg_over: Color32::from_rgb(0x2B, 0x82, 0xD9),
        active_button_bg_ripple: Color32::from_rgb(0x22, 0x74, 0xC7),
        light_button_bg_over: Color32::from_rgba_unmultiplied_const(0x33, 0x90, 0xEC, 0x14),
        light_button_bg_ripple: Color32::from_rgba_unmultiplied_const(0x33, 0x90, 0xEC, 0x24),
        light_button_fg: Color32::from_rgb(0x33, 0x90, 0xEC),
        slider_bg_active: Color32::from_rgb(0x33, 0x90, 0xEC),
        msg_waveform_in_active_fg: Color32::from_rgb(0x33, 0x90, 0xEC),
        msg_waveform_out_active_fg: Color32::from_rgb(0x4F, 0xAE, 0x4E),
        msg_waveform_out_inactive_fg: Color32::from_rgba_unmultiplied_const(0x4F, 0xAE, 0x4E, 0x59),
        wallpaper_scrim_fg: Color32::from_rgba_unmultiplied_const(0xDC, 0xE6, 0xD5, 0x66),
        history_unread_bar_fg: Color32::from_rgb(0x33, 0x90, 0xEC),
        ..WEB_V2_DAY_THEME.colors
    },
    photo_menu: PhotoMenuStyle {
        muted: Color32::from_rgb(0x70, 0x75, 0x79),
        accent: Color32::from_rgb(0x33, 0x90, 0xEC),
        ..WEB_V2_DAY_THEME.photo_menu
    },
    sidebar_icons: SidebarIconsStyle {
        saved_avatar_top: Color32::from_rgb(0xB2, 0xA6, 0xEB),
        saved_avatar_bottom: Color32::from_rgb(0x87, 0x74, 0xE1),
        ..WEB_V2_DAY_THEME.sidebar_icons
    },
    ..WEB_V2_DAY_THEME
};

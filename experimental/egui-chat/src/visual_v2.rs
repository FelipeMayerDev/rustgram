//! Visual v2 foundation: Telegram Web K (`body.rounded-sections`) Night and Day
//! themes, layout geometry tokens, and reusable floating-panel painter primitives.
//!
//! Classic v1 (`visual_v2 = false`) remains untouched and is the default.

#![allow(dead_code)]

use eframe::egui::{
    self, Color32, CornerRadius, FontId, Frame, Margin, Painter, Pos2, Rect, Response, Sense, Ui,
    Vec2, pos2, vec2,
};

use crate::theme::{
    DEFAULT_THEME, Metrics, Palette, PhotoMenuStyle, SidebarIconsStyle, Theme, TooltipStyle,
    Typography,
};

/// Web K `--green-color` in Night mode (`#5CC85E`).
pub const WEB_V2_NIGHT_GREEN: Color32 = Color32::from_rgb(0x5C, 0xC8, 0x5E);
/// Web K outgoing time / reply accent green in Day mode (`#4FAE4E`).
pub const WEB_V2_DAY_GREEN: Color32 = Color32::from_rgb(0x4F, 0xAE, 0x4E);
/// Web K `--light-primary-color` in Night mode (`rgba(135, 116, 225, 0.08)`).
pub const WEB_V2_NIGHT_LIGHT_PRIMARY: Color32 =
    Color32::from_rgba_unmultiplied_const(0x87, 0x74, 0xE1, 0x14);
/// Web K `--light-filled-primary-color` in Night mode (`#292730`).
pub const WEB_V2_NIGHT_LIGHT_FILLED_PRIMARY: Color32 = Color32::from_rgb(0x29, 0x27, 0x30);
/// Web K Archive avatar top gradient stop (`#5CAFFA`).
pub const WEB_V2_ARCHIVE_AVATAR_TOP: Color32 = Color32::from_rgb(0x5C, 0xAF, 0xFA);
/// Web K Archive avatar bottom gradient stop (`#408ACF`).
pub const WEB_V2_ARCHIVE_AVATAR_BOTTOM: Color32 = Color32::from_rgb(0x40, 0x8A, 0xCF);
/// Web A Archived Chats avatar (flat grey sampled between its `#B8C1CA`→`#848990` gradient).
pub const WEB_A_ARCHIVE_AVATAR: Color32 = Color32::from_rgb(0x9A, 0xA1, 0xAA);
/// Web A left column glass fill sampled over the wallpaper (opaque: no backdrop blur in egui).
pub const WEB_A_NIGHT_SIDEBAR_FILL: Color32 = Color32::from_rgb(0x1A, 0x18, 0x1A);
/// Web A left column corner radius (`41.168px` squircle, rounded).
pub const WEB_A_SIDEBAR_RADIUS: u8 = 41;
/// Web A row selected/hover pill radius (`27.44px`).
pub const WEB_A_ROW_RADIUS: u8 = 27;
/// Web A search pill fill (`rgba(170,170,170,.12)`) and placeholder (`rgba(170,170,170,.5)`).
pub const WEB_A_SEARCH_FILL: Color32 = Color32::from_rgba_premultiplied(20, 20, 20, 31);
pub const WEB_A_SEARCH_PLACEHOLDER: Color32 = Color32::from_rgba_premultiplied(85, 85, 85, 128);

/// Exact 7-bucket peer avatar top stops measured from Telegram Web K
/// (Red, Orange, Violet, Green, Cyan, Blue, Pink).
pub const WEB_V2_PEER_USERPIC_BG: [Color32; 7] = [
    Color32::from_rgb(0xFF, 0x84, 0x5E), // Red
    Color32::from_rgb(0xFE, 0xBB, 0x5B), // Orange
    Color32::from_rgb(0xB6, 0x94, 0xF9), // Violet
    Color32::from_rgb(0x9A, 0xD1, 0x64), // Green
    Color32::from_rgb(0x53, 0xED, 0xD6), // Cyan
    Color32::from_rgb(0x5C, 0xAF, 0xFA), // Blue
    Color32::from_rgb(0xFF, 0x8A, 0xAC), // Pink
];

/// Exact 7-bucket peer avatar bottom stops measured from Telegram Web K
/// (Red, Orange, Violet, Green, Cyan, Blue, Pink).
pub const WEB_V2_PEER_USERPIC_BG2: [Color32; 7] = [
    Color32::from_rgb(0xD4, 0x52, 0x46), // Red
    Color32::from_rgb(0xF6, 0x81, 0x36), // Orange
    Color32::from_rgb(0x6C, 0x61, 0xDF), // Violet
    Color32::from_rgb(0x46, 0xBA, 0x43), // Green
    Color32::from_rgb(0x28, 0xC9, 0xB7), // Cyan
    Color32::from_rgb(0x40, 0x8A, 0xCF), // Blue
    Color32::from_rgb(0xD9, 0x55, 0x74), // Pink
];

/// Geometric constants measured from Telegram Web K (`body.rounded-sections`, CSS px @100%).
///
/// Values live in the same unzoomed egui logical coordinate space as [`Theme::metrics`] and
/// [`Theme::typography`]: `appearance::apply_theme` sets
/// `ctx.set_zoom_factor(theme.scale_factor(theme.metrics.interface_scale))`, which uniformly
/// scales all logical points (including `Rect`s, radii, and fonts) to screen pixels without
/// double-multiplying widget dimensions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WebV2Metrics {
    pub page_padding: f32,
    pub column_radius: f32,
    pub sidebar_width: f32,
    pub sidebar_header_height: f32,
    pub search_height: f32,
    pub search_radius: f32,
    pub row_height: f32,
    pub row_radius: f32,
    pub row_inset_x: f32,
    pub avatar_dialog: f32,
    pub avatar_topbar: f32,
    pub avatar_bubble: f32,
    pub topbar_height: f32,
    pub topbar_radius: f32,
    pub pinned_radius: f32,
    pub chat_max_width: f32,
    pub composer_height: f32,
    pub composer_radius: f32,
    pub composer_btn_size: f32,
    pub go_down_size: f32,
    pub fab_size: f32,
    pub bubble_radius_large: f32,
    pub bubble_radius_small: f32,
    pub date_pill_height: f32,
    pub date_pill_radius: f32,
    pub menu_width: f32,
    pub menu_radius: f32,
    pub menu_row_height: f32,
    pub menu_row_radius: f32,
    pub section_card_radius: f32,
    pub action_card_radius: f32,
    pub tab_pill_height: f32,
    pub emoji_popup_size: Vec2,
    pub emoji_popup_radius: f32,
    pub info_panel_width: f32,
}

impl WebV2Metrics {
    pub const SIDEBAR_MIN_WIDTH: f32 = 260.0;
    pub const SIDEBAR_MAX_WIDTH: f32 = 600.0;
    pub const HEADER_BTN_SIZE: f32 = 40.0;
    pub const PINNED_GAP: f32 = 8.0;
    pub const GO_DOWN_GAP: f32 = 8.0;
    pub const COMPOSER_BTN_INSET: f32 = 4.0;
    pub const BADGE_HEIGHT: f32 = 20.0;
    pub const BADGE_RADIUS: f32 = 10.0;
    pub const REACTIONS_BAR_HEIGHT: f32 = 40.0;
    pub const REACTIONS_BAR_RADIUS: f32 = 20.0;
    pub const EMOJI_TABS_HEIGHT: f32 = 49.0;
    pub const EMOJI_SEARCH_HEIGHT: f32 = 38.0;
    pub const EMOJI_SEARCH_RADIUS: f32 = 16.0;
    pub const INFO_HEADER_HEIGHT: f32 = 56.0;

    /// Canonical 100% Web K (`body.rounded-sections`) metrics in egui logical units.
    pub const DEFAULT: Self = Self {
        page_padding: 16.0,
        column_radius: 24.0,
        sidebar_width: 446.0,
        sidebar_header_height: 72.0,
        search_height: 43.0,
        search_radius: 22.0,
        row_height: 72.0,
        row_radius: 27.0,
        row_inset_x: 8.0,
        avatar_dialog: 54.0,
        avatar_topbar: 40.0,
        avatar_bubble: 34.0,
        topbar_height: 48.0,
        topbar_radius: 32.0,
        pinned_radius: 16.0,
        chat_max_width: 760.0,
        composer_height: 48.0,
        composer_radius: 24.0,
        composer_btn_size: 40.0,
        go_down_size: 48.0,
        fab_size: 48.0,
        bubble_radius_large: 15.0,
        bubble_radius_small: 6.0,
        date_pill_height: 25.0,
        date_pill_radius: 13.0,
        menu_width: 212.0,
        menu_radius: 16.0,
        menu_row_height: 32.0,
        menu_row_radius: 12.0,
        section_card_radius: 24.0,
        action_card_radius: 16.0,
        tab_pill_height: 48.0,
        emoji_popup_size: vec2(382.0, 420.0),
        emoji_popup_radius: 20.0,
        info_panel_width: 360.0,
    };

    /// Resolves Web K metrics in the active `egui` logical coordinate space for `theme`.
    ///
    /// Because `appearance::apply_theme` sets `ctx.zoom_factor()` to
    /// `theme.scale_factor(theme.metrics.interface_scale)`, widgets in `egui` consume 100%
    /// base logical units directly (matching `Theme.metrics` and `Theme.typography` without
    /// double-scaling). Call [`Self::scaled`] only when computing post-zoom physical/OS points.
    pub fn from_theme(_theme: &Theme) -> Self {
        Self::DEFAULT
    }

    /// Multiplies every metric by `factor` (analogous to [`Theme::scaled`]).
    pub fn scaled(mut self, factor: f32) -> Self {
        for value in [
            &mut self.page_padding,
            &mut self.column_radius,
            &mut self.sidebar_width,
            &mut self.sidebar_header_height,
            &mut self.search_height,
            &mut self.search_radius,
            &mut self.row_height,
            &mut self.row_radius,
            &mut self.row_inset_x,
            &mut self.avatar_dialog,
            &mut self.avatar_topbar,
            &mut self.avatar_bubble,
            &mut self.topbar_height,
            &mut self.topbar_radius,
            &mut self.pinned_radius,
            &mut self.chat_max_width,
            &mut self.composer_height,
            &mut self.composer_radius,
            &mut self.composer_btn_size,
            &mut self.go_down_size,
            &mut self.fab_size,
            &mut self.bubble_radius_large,
            &mut self.bubble_radius_small,
            &mut self.date_pill_height,
            &mut self.date_pill_radius,
            &mut self.menu_width,
            &mut self.menu_radius,
            &mut self.menu_row_height,
            &mut self.menu_row_radius,
            &mut self.section_card_radius,
            &mut self.action_card_radius,
            &mut self.tab_pill_height,
            &mut self.emoji_popup_radius,
            &mut self.info_panel_width,
        ] {
            *value *= factor;
        }
        self.emoji_popup_size *= factor;
        self
    }
}

impl Default for WebV2Metrics {
    fn default() -> Self {
        Self::DEFAULT
    }
}

const WEB_V2_THEME_METRICS: Metrics = Metrics {
    top_bar_height: 48.0,
    composer_height: 48.0,
    dialog_row_height: 72.0,
    dialog_avatar: 54.0,
    dialog_avatar_left: 9.0,
    dialog_avatar_top: 9.0,
    dialog_name_left: 75.0,
    dialog_name_top: 13.0,
    dialog_preview_top: 39.0,
    dialog_date_top: 15.0,
    dialog_right_padding: 12.0,
    dialog_badge_top: 46.0,
    search_height: 44.0,
    search_radius: 22.0,
    bubble_max_width: 480.0,
    bubble_radius_large: 15.0,
    bubble_radius_small: 6.0,
    bubble_pad_x: 8.0,
    bubble_pad_y: 5.5,
    bubble_gap_grouped: 2.5,
    bubble_gap: 8.0,
    chat_avatar: 34.0,
    sidebar_default_width: 320.0,
    info_panel_width: 360.0,
    history_scrollbar_width: 5.0,
    style_scale: 0.74,
    interface_scale: 100,
    history_scrollbar_idle_width: 2.0,
    menu_row_height: 32.0,
    popup_radius: 16.0,
    round_radius_small: 5.0,
    button_radius: 12.0,
};

const WEB_V2_TYPOGRAPHY: Typography = Typography {
    small: 12.0,
    body: 14.0,
    button: 14.0,
    menu: 14.0,
    heading: 16.0,
    title: 16.0,
    dialog_name: 16.0,
    dialog_preview: 16.0,
    dialog_date: 12.0,
    message: 16.0,
    sender_name: 14.0,
    reply: 13.0,
    caption: 14.0,
    metadata: 12.0,
    badge: 12.0,
    tiny: 10.0,
    monospace: 13.5,
};

/// Telegram Web K (`body.rounded-sections`, `html.night`) dark theme tokens.
/// Brand wallpaper tint stops (`y` fraction of window height, color): the app
/// icon's blue at the top, through mauve, to its orange at the bottom.
pub fn wallpaper_gradient(night: bool) -> &'static [(f32, Color32)] {
    const NIGHT: [(f32, Color32); 4] = [
        (0.0, Color32::from_rgb(0x2A, 0x6C, 0x96)),
        (0.45, Color32::from_rgb(0x5E, 0x4A, 0x78)),
        (0.75, Color32::from_rgb(0x8A, 0x44, 0x53)),
        (1.0, Color32::from_rgb(0x8F, 0x44, 0x20)),
    ];
    const DAY: [(f32, Color32); 3] = [
        (0.0, Color32::from_rgb(0xCF, 0xE6, 0xF7)),
        (0.5, Color32::from_rgb(0xE6, 0xDC, 0xEC)),
        (1.0, Color32::from_rgb(0xFB, 0xE1, 0xD3)),
    ];
    if night { &NIGHT } else { &DAY }
}

/// Rect of the full-window v2 shell wallpaper, stored each frame by
/// `draw_v2_shell_wallpaper` (absent for custom/solid wallpapers).
pub fn wallpaper_area_id() -> egui::Id {
    egui::Id::new("rustgram-v2-wallpaper-area")
}

/// Web A glass fill (`rgba(33,33,33,.73)` night / `rgba(255,255,255,.733)` day).
pub fn glass_fill(night: bool) -> Color32 {
    if night {
        Color32::from_rgba_unmultiplied(24, 24, 24, 184)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 187)
    }
}

/// Wallpaper UV of a screen position: tiles of `WALLPAPER_TILE` from the area's
/// top-left, exactly like the sharp wallpaper in `draw_v2_shell_wallpaper`.
pub fn wallpaper_uv(pos: Pos2, area: Rect) -> Pos2 {
    ((pos - area.min) / crate::theme::WALLPAPER_TILE).to_pos2()
}

/// Left/right edge points of a rounded rect, one pair per row, top to bottom.
/// Rows sit at every corner-arc step and at each extra `ys` inside the rect, so
/// a gradient sampled per row stays piecewise exact.
pub fn rounded_rows(rect: Rect, radius: f32, ys: &[f32]) -> Vec<(Pos2, Pos2)> {
    const STEPS: usize = 8;
    let r = radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    let inset = |y: f32| {
        let d = (r - (y - rect.top())).max(r - (rect.bottom() - y)).max(0.0);
        r - (r * r - d * d).max(0.0).sqrt()
    };
    let mut rows: Vec<f32> = ys
        .iter()
        .copied()
        .filter(|y| *y > rect.top() && *y < rect.bottom())
        .collect();
    for i in 0..=STEPS {
        let dy = r * (1.0 - (i as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2).cos());
        rows.extend([rect.top() + dy, rect.bottom() - dy]);
    }
    rows.sort_by(f32::total_cmp);
    rows.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
    rows.into_iter()
        .map(|y| (pos2(rect.left() + inset(y), y), pos2(rect.right() - inset(y), y)))
        .collect()
}

fn gradient_at(stops: &[(f32, Color32)], f: f32) -> Color32 {
    let f = f.clamp(0.0, 1.0);
    for w in stops.windows(2) {
        if f <= w[1].0 {
            let t = ((f - w[0].0) / (w[1].0 - w[0].0).max(1e-6)).clamp(0.0, 1.0);
            return w[0].1.lerp_to_gamma(w[1].1, t);
        }
    }
    stops.last().map_or(Color32::TRANSPARENT, |s| s.1)
}

/// Shapes for a Web A "frosted glass" surface. egui has no backdrop filter, so
/// this repaints the shell wallpaper (gradient + PRE-BLURRED doodle mask, same
/// tile/origin as the sharp one) inside the rounded rect, then the glass fill.
/// ponytail: only the wallpaper is blurred; messages scrolling under the
/// header/composer stay sharp behind the glass. Upgrade: render-to-texture blur.
pub fn glass_shapes(ctx: &egui::Context, rect: Rect, radius: f32) -> Vec<egui::Shape> {
    glass_layers(ctx, rect, radius, glass_fill(crate::theme::night(ctx)))
}

/// Opaque, like tdesktop's popup menus: a see-through menu let the message
/// text underneath bleed into its items.
pub fn menu_glass_shapes(ctx: &egui::Context, rect: Rect, radius: f32) -> Vec<egui::Shape> {
    let surface = crate::theme::current(ctx).photo_menu.background.to_opaque();
    vec![egui::Shape::rect_filled(rect, radius.clamp(0.0, 255.0).round() as u8, surface)]
}

fn glass_layers(ctx: &egui::Context, rect: Rect, radius: f32, fill: Color32) -> Vec<egui::Shape> {
    let night = crate::theme::night(ctx);
    let r = radius.clamp(0.0, 255.0).round() as u8;
    let mut out = Vec::new();
    if let Some(under) = ctx.data(|d| d.get_temp::<crate::chat_background::GlassBackground>(crate::chat_background::GlassBackground::id())) {
        out.push(egui::epaint::RectShape::filled(rect, r, Color32::WHITE).with_texture(under.texture, under.uv(rect)).into());
    } else if let Some(area) = ctx.data(|d| d.get_temp::<Rect>(wallpaper_area_id()))
        && rect.is_positive()
        && area.is_positive()
    {
        let stops = wallpaper_gradient(night);
        let ys: Vec<f32> = stops.iter().map(|(y, _)| area.top() + y * area.height()).collect();
        let rows = rounded_rows(rect.shrink(0.5), (radius - 0.5).max(0.0), &ys);
        let mesh_of = |tex: egui::TextureId, textured: bool, tint: &dyn Fn(Color32) -> Color32| {
            let mut mesh = egui::Mesh::with_texture(tex);
            for (i, (l, rt)) in rows.iter().enumerate() {
                let c = tint(gradient_at(stops, (l.y - area.top()) / area.height()));
                for p in [*l, *rt] {
                    let uv = if textured { wallpaper_uv(p, area) } else { egui::epaint::WHITE_UV };
                    mesh.vertices.push(egui::epaint::Vertex { pos: p, uv, color: c });
                }
                if i > 0 {
                    let b = (i as u32 - 1) * 2;
                    mesh.indices.extend([b, b + 1, b + 3, b, b + 3, b + 2]);
                }
            }
            egui::Shape::mesh(mesh)
        };
        let blurred = crate::appearance::wallpaper_glass_texture(ctx).id();
        if night {
            out.push(egui::Shape::rect_filled(rect, r, crate::theme::current(ctx).colors.history_bg));
            out.push(mesh_of(blurred, true, &|c| c.gamma_multiply(0.6)));
        } else {
            out.push(mesh_of(egui::TextureId::default(), false, &|c| c));
            out.push(mesh_of(blurred, true, &|_| Color32::from_rgba_unmultiplied(0x14, 0x3C, 0x1E, 0x33)));
        }
    }
    out.push(egui::Shape::rect_filled(rect, r, fill));
    out
}

pub fn paint_glass(painter: &Painter, rect: Rect, radius: f32) {
    painter.extend(glass_shapes(painter.ctx(), rect, radius));
}

/// Wrapping (tileable) separable box blur of a w*h alpha plane, run 3x to
/// approximate a gaussian. Wrapping keeps the repeat texture seamless.
pub fn blur_alpha_wrapping(alpha: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
    let mut cur: Vec<f32> = alpha.iter().map(|a| f32::from(*a)).collect();
    let mut tmp = cur.clone();
    let n = (2 * radius + 1) as f32;
    for _ in 0..3 {
        for horizontal in [true, false] {
            let (len, lines) = if horizontal { (w, h) } else { (h, w) };
            let at = |line: usize, i: usize| if horizontal { line * w + i } else { i * w + line };
            let back = |i: usize| (i + len - radius % len) % len;
            for line in 0..lines {
                let mut sum = 0.0;
                for k in 0..=2 * radius {
                    sum += cur[at(line, back(k))];
                }
                for i in 0..len {
                    tmp[at(line, i)] = sum / n;
                    sum += cur[at(line, (i + radius + 1) % len)] - cur[at(line, back(i))];
                }
            }
            std::mem::swap(&mut cur, &mut tmp);
        }
    }
    cur.iter().map(|v| v.round().clamp(0.0, 255.0) as u8).collect()
}

pub const WEB_V2_NIGHT_THEME: Theme = Theme {
    colors: Palette {
        window_bg: Color32::from_rgb(0x21, 0x21, 0x21),
        history_bg: Color32::from_rgb(0x00, 0x00, 0x00),
        history_scroll_bar_bg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0x33),
        history_scroll_bg: Color32::from_rgb(0x00, 0x00, 0x00),
        filter_input_inactive_bg: Color32::from_rgb(0x18, 0x18, 0x18),
        dialogs_bg_over: Color32::from_rgb(0x2C, 0x2C, 0x2C),
        dialogs_bg_active: Color32::from_rgb(0x19, 0x76, 0xB3),
        border: Color32::from_rgb(0x30, 0x30, 0x30),
        window_shadow_fg: Color32::BLACK,
        divider: Color32::from_rgb(0x18, 0x18, 0x18),
        window_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        history_text_out_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        dialogs_text_fg: Color32::from_rgb(0xAA, 0xAA, 0xAA),
        dialogs_date_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        msg_in_date_fg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0x80),
        msg_out_date_fg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0xC0),
        window_active_text_fg: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        window_bg_active: Color32::from_rgb(0x19, 0x76, 0xB3),
        active_button_bg: Color32::from_rgb(0x19, 0x76, 0xB3),
        attention_button_fg: Color32::from_rgb(0xFF, 0x59, 0x5A),
        connecting_bar_bg: Color32::from_rgb(0xE1, 0xA5, 0x3F),
        updating_bar_bg: Color32::from_rgb(0x2C, 0x2C, 0x2C),
        dialogs_draft_fg: Color32::from_rgb(0xFF, 0x59, 0x5A),
        msg_in_bg: Color32::from_rgb(0x21, 0x21, 0x21),
        msg_out_bg: Color32::from_rgb(0x1D, 0x5C, 0x8C),
        msg_in_bg_selected: Color32::from_rgb(0x24, 0x30, 0x3A),
        reply_in_bg: Color32::from_rgb(0x28, 0x33, 0x3C),
        reply_out_bg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0x1A),
        msg_in_reply_bar_color: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        msg_out_reply_bar_color: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        history_link_in_fg: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        history_link_out_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        msg_in_mono_fg: Color32::from_rgb(0x8C, 0xCD, 0xF8),
        msg_out_mono_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        code_in_bg: Color32::from_rgba_unmultiplied_const(0x0F, 0x0F, 0x0F, 0x90),
        code_out_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x33),
        spoiler_in_bg: Color32::from_rgb(0x37, 0x3E, 0x4E),
        spoiler_out_bg: Color32::from_rgb(0x2B, 0x72, 0x9F),
        msg_service_bg: Color32::from_rgba_unmultiplied_const(0x2A, 0x2A, 0x2A, 0xCC),
        dialogs_unread_bg: Color32::from_rgb(0xC8, 0x44, 0x0F),
        dialogs_unread_bg_soft: Color32::from_rgba_unmultiplied_const(0x70, 0x75, 0x79, 0x66),
        dialogs_unread_bg_muted: Color32::from_rgb(0x3E, 0x54, 0x6A),
        fab_bg: Color32::from_rgb(0x19, 0x76, 0xB3),
        fab_hover: Color32::from_rgb(0x20, 0x83, 0xC4),
        fab_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        rail_bg: Color32::from_rgb(0x0F, 0x0F, 0x0F),
        rail_active: Color32::from_rgb(0x24, 0x30, 0x3A),
        rail_fg: Color32::from_rgb(0xAA, 0xAA, 0xAA),
        menu_icon_fg: Color32::from_rgb(0xAA, 0xAA, 0xAA),
        menu_icon_fg_over: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        sent_tick: Color32::from_rgb(0x6B, 0xC0, 0xF7),
        list_sender: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        window_fg_active: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        window_bold_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        window_sub_text_fg: Color32::from_rgb(0xAA, 0xAA, 0xAA),
        window_bg_over: Color32::from_rgb(0x2C, 0x2C, 0x2C),
        window_bg_ripple: Color32::from_rgb(0x33, 0x33, 0x33),
        dialogs_ripple_bg: Color32::from_rgb(0x33, 0x33, 0x33),
        dialogs_name_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        dialogs_draft_fg_active: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        dialogs_unread_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        dialogs_verified_icon_bg: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        dialogs_verified_icon_fg: Color32::from_rgb(0x21, 0x21, 0x21),
        dialogs_menu_icon_fg: Color32::from_rgb(0x96, 0x9C, 0xA1),
        dialogs_menu_icon_fg_over: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        filter_input_active_bg: Color32::from_rgb(0x18, 0x18, 0x18),
        placeholder_fg: Color32::from_rgb(0x96, 0x9C, 0xA1),
        placeholder_fg_active: Color32::from_rgb(0xAA, 0xAA, 0xAA),
        menu_bg: Color32::from_rgba_unmultiplied_const(0x21, 0x21, 0x21, 0xEB),
        menu_bg_over: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        menu_bg_ripple: Color32::from_rgb(0x33, 0x33, 0x33),
        menu_item_bg_over: Color32::from_rgb(0x2C, 0x2C, 0x2C),
        menu_separator_fg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0x0F),
        toast_bg: Color32::from_rgba_unmultiplied_const(0x21, 0x21, 0x21, 0xEB),
        toast_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        title_button_fg: Color32::from_rgb(0x70, 0x75, 0x79),
        title_button_bg_active: Color32::from_rgb(0x2C, 0x2C, 0x2C),
        title_button_close_bg_over: Color32::from_rgb(0xFF, 0x59, 0x5A),
        input_border_fg: Color32::from_rgb(0x2C, 0x2C, 0x2C),
        active_line_fg: Color32::from_rgb(0xFF, 0x7A, 0x45),
        msg_out_bg_selected: Color32::from_rgb(0x25, 0x6C, 0xA3),
        msg_in_date_fg_selected: Color32::from_rgb(0xAA, 0xAA, 0xAA),
        msg_out_date_fg_selected: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0xCC),
        msg_in_service_fg: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        msg_out_service_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        history_text_in_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        msg_service_bg_selected: Color32::from_rgba_unmultiplied_const(0x19, 0x76, 0xB3, 0xAA),
        msg_select_overlay: Color32::from_rgba_unmultiplied_const(0x2E, 0x9B, 0xE0, 0x4D),
        msg_date_img_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x59),
        msg_date_img_bg_selected: Color32::from_rgba_unmultiplied_const(0x1D, 0x5C, 0x8C, 0x99),
        msg_date_img_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        history_scroll_bar_bg_over: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0x59),
        history_scroll_bg_over: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0x14),
        scroll_bar_bg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0x33),
        scroll_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x00),
        active_button_bg_over: Color32::from_rgb(0x20, 0x83, 0xC4),
        active_button_bg_ripple: Color32::from_rgb(0x2A, 0x8F, 0xD0),
        active_button_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        active_button_fg_over: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        active_button_secondary_fg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0xCC),
        light_button_bg: Color32::from_rgb(0x21, 0x21, 0x21),
        light_button_bg_over: Color32::from_rgb(0x24, 0x30, 0x3A),
        light_button_bg_ripple: Color32::from_rgb(0x2B, 0x3A, 0x47),
        light_button_fg: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        attention_button_bg_over: Color32::from_rgba_unmultiplied_const(0xFF, 0x59, 0x5A, 0x1F),
        attention_button_bg_ripple: Color32::from_rgba_unmultiplied_const(0xFF, 0x59, 0x5A, 0x33),
        slider_bg_active: Color32::from_rgb(0x19, 0x76, 0xB3),
        slider_bg_inactive: Color32::from_rgb(0x70, 0x75, 0x79),
        checkbox_fg: Color32::from_rgb(0x70, 0x75, 0x79),
        peer_name_fg: WEB_V2_PEER_USERPIC_BG,
        peer_userpic_bg: WEB_V2_PEER_USERPIC_BG,
        peer_userpic_bg2: WEB_V2_PEER_USERPIC_BG2,
        emoji_skin_tones: DEFAULT_THEME.colors.emoji_skin_tones,
        emoji_tone_default: DEFAULT_THEME.colors.emoji_tone_default,
        media_viewer_scrim: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0xF0),
        media_viewer_bar_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x66),
        selection_bar_bg: Color32::from_rgb(0x21, 0x21, 0x21),
        selection_bar_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        send_failed_fg: Color32::from_rgb(0xFF, 0x59, 0x5A),
        search_highlight_bg: Color32::from_rgba_unmultiplied_const(0x2E, 0x9B, 0xE0, 0x4D),
        search_highlight_active_bg: Color32::from_rgb(0xC8, 0x44, 0x0F),
        msg_waveform_in_active_fg: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        msg_waveform_in_inactive_fg: Color32::from_rgb(0x70, 0x75, 0x79),
        msg_waveform_out_active_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        msg_waveform_out_inactive_fg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0x66),
        shell_shadow_fg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x3D),
        wallpaper_scrim_fg: Color32::from_rgba_unmultiplied_const(0x0F, 0x0F, 0x0F, 0x7A),
        drawer_scrim_fg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x80),
        shared_media_placeholder_bg: Color32::from_rgb(0x2C, 0x2C, 0x2C),
        history_unread_bar_bg: Color32::from_rgb(0x21, 0x21, 0x21),
        history_unread_bar_border: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x40),
        history_unread_bar_fg: Color32::from_rgb(0xFF, 0x94, 0x68),
    },
    metrics: WEB_V2_THEME_METRICS,
    typography: WEB_V2_TYPOGRAPHY,
    tooltip: TooltipStyle {
        background: Color32::from_rgba_unmultiplied_const(0x21, 0x21, 0x21, 0xEB),
        border: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0x0F),
        corner_radius: 10,
        delay_ms: 500,
    },
    photo_menu: PhotoMenuStyle {
        background: Color32::from_rgba_unmultiplied_const(0x21, 0x21, 0x21, 0xEB),
        border: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0x0F),
        hover: Color32::from_rgb(0x2C, 0x2C, 0x2C),
        text: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        muted: Color32::from_rgb(0x96, 0x9C, 0xA1),
        icon: Color32::from_rgb(0x96, 0x9C, 0xA1),
        accent: Color32::from_rgb(0x5B, 0xB8, 0xF5),
        danger: Color32::from_rgb(0xFF, 0x59, 0x5A),
        reactions_fill: Color32::from_rgb(0x21, 0x21, 0x21),
        width: 212.0,
        compact_width: 212.0,
        row_height: 32.0,
        reaction_size: 32.0,
        corner_radius: 16,
        row_radius: 12,
        padding: 4,
    },
    sidebar_icons: SidebarIconsStyle {
        archive_avatar: WEB_A_ARCHIVE_AVATAR,
        saved_avatar_top: Color32::from_rgb(0x21, 0x96, 0xDB),
        saved_avatar_bottom: Color32::from_rgb(0xE8, 0x57, 0x1F),
        glyph: Color32::WHITE,
        special_avatar_radius: 27.0,
    },
};

/// Telegram Web K (`body.rounded-sections`) day / light theme tokens.
pub const WEB_V2_DAY_THEME: Theme = Theme {
    colors: Palette {
        window_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        history_bg: Color32::from_rgb(0xE4, 0xED, 0xF5),
        history_scroll_bar_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x33),
        history_scroll_bg: Color32::from_rgb(0xE4, 0xED, 0xF5),
        filter_input_inactive_bg: Color32::from_rgb(0xF4, 0xF4, 0xF5),
        dialogs_bg_over: Color32::from_rgb(0xF4, 0xF4, 0xF5),
        dialogs_bg_active: Color32::from_rgb(0x18, 0x77, 0xB5),
        border: Color32::from_rgb(0xDF, 0xE1, 0xE5),
        window_shadow_fg: Color32::BLACK,
        divider: Color32::from_rgb(0xDF, 0xE1, 0xE5),
        window_fg: Color32::from_rgb(0x00, 0x00, 0x00),
        history_text_out_fg: Color32::from_rgb(0x00, 0x00, 0x00),
        dialogs_text_fg: Color32::from_rgb(0x62, 0x6D, 0x78),
        dialogs_date_fg: Color32::from_rgb(0x62, 0x6D, 0x78),
        msg_in_date_fg: Color32::from_rgb(0x62, 0x6D, 0x78),
        msg_out_date_fg: Color32::from_rgb(0x2A, 0x6A, 0x96),
        window_active_text_fg: Color32::from_rgb(0x18, 0x77, 0xB5),
        window_bg_active: Color32::from_rgb(0x18, 0x77, 0xB5),
        active_button_bg: Color32::from_rgb(0x18, 0x77, 0xB5),
        attention_button_fg: Color32::from_rgb(0xDF, 0x3F, 0x40),
        connecting_bar_bg: Color32::from_rgb(0xE1, 0xA5, 0x3F),
        updating_bar_bg: Color32::from_rgb(0xF4, 0xF4, 0xF5),
        dialogs_draft_fg: Color32::from_rgb(0xDF, 0x3F, 0x40),
        msg_in_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        msg_out_bg: Color32::from_rgb(0xDC, 0xEF, 0xFC),
        msg_in_bg_selected: Color32::from_rgba_unmultiplied_const(0x18, 0x77, 0xB5, 0x26),
        reply_in_bg: Color32::from_rgba_unmultiplied_const(0x18, 0x77, 0xB5, 0x1A),
        reply_out_bg: Color32::from_rgba_unmultiplied_const(0x18, 0x77, 0xB5, 0x1A),
        msg_in_reply_bar_color: Color32::from_rgb(0x18, 0x77, 0xB5),
        msg_out_reply_bar_color: Color32::from_rgb(0x18, 0x77, 0xB5),
        history_link_in_fg: Color32::from_rgb(0x18, 0x77, 0xB5),
        history_link_out_fg: Color32::from_rgb(0x0F, 0x65, 0x9E),
        msg_in_mono_fg: Color32::from_rgb(0x0F, 0x65, 0x9E),
        msg_out_mono_fg: Color32::from_rgb(0x0F, 0x5D, 0x92),
        code_in_bg: Color32::from_rgba_unmultiplied_const(0xF4, 0xF4, 0xF5, 0xE6),
        code_out_bg: Color32::from_rgba_unmultiplied_const(0x18, 0x77, 0xB5, 0x1F),
        spoiler_in_bg: Color32::from_rgb(0xDD, 0xE3, 0xE9),
        spoiler_out_bg: Color32::from_rgb(0xB3, 0xD6, 0xEE),
        msg_service_bg: Color32::from_rgba_unmultiplied_const(0x36, 0x54, 0x6F, 0xCC),
        dialogs_unread_bg: Color32::from_rgb(0xC8, 0x44, 0x0F),
        dialogs_unread_bg_soft: Color32::from_rgba_unmultiplied_const(0x70, 0x75, 0x79, 0x33),
        dialogs_unread_bg_muted: Color32::from_rgb(0xBB, 0xBB, 0xBB),
        fab_bg: Color32::from_rgb(0x18, 0x77, 0xB5),
        fab_hover: Color32::from_rgb(0x14, 0x69, 0xA2),
        fab_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        rail_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        rail_active: Color32::from_rgb(0xF4, 0xF4, 0xF5),
        rail_fg: Color32::from_rgb(0x70, 0x75, 0x79),
        menu_icon_fg: Color32::from_rgb(0x70, 0x75, 0x79),
        menu_icon_fg_over: Color32::from_rgb(0x00, 0x00, 0x00),
        sent_tick: Color32::from_rgb(0x18, 0x77, 0xB5),
        list_sender: Color32::from_rgb(0x18, 0x77, 0xB5),
        window_fg_active: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        window_bold_fg: Color32::from_rgb(0x00, 0x00, 0x00),
        window_sub_text_fg: Color32::from_rgb(0x62, 0x6D, 0x78),
        window_bg_over: Color32::from_rgb(0xF4, 0xF4, 0xF5),
        window_bg_ripple: Color32::from_rgb(0xE8, 0xE8, 0xEA),
        dialogs_ripple_bg: Color32::from_rgb(0xE8, 0xE8, 0xEA),
        dialogs_name_fg: Color32::from_rgb(0x00, 0x00, 0x00),
        dialogs_draft_fg_active: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        dialogs_unread_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        dialogs_verified_icon_bg: Color32::from_rgb(0x18, 0x77, 0xB5),
        dialogs_verified_icon_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        dialogs_menu_icon_fg: Color32::from_rgb(0x70, 0x75, 0x79),
        dialogs_menu_icon_fg_over: Color32::from_rgb(0x00, 0x00, 0x00),
        filter_input_active_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        placeholder_fg: Color32::from_rgb(0x62, 0x6D, 0x78),
        placeholder_fg_active: Color32::from_rgb(0x62, 0x6D, 0x78),
        menu_bg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0xF0),
        menu_bg_over: Color32::from_rgb(0xF4, 0xF4, 0xF5),
        menu_bg_ripple: Color32::from_rgb(0xE8, 0xE8, 0xEA),
        menu_item_bg_over: Color32::from_rgb(0xF4, 0xF4, 0xF5),
        menu_separator_fg: Color32::from_rgb(0xDF, 0xE1, 0xE5),
        toast_bg: Color32::from_rgba_unmultiplied_const(0x21, 0x21, 0x21, 0xE5),
        toast_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        title_button_fg: Color32::from_rgb(0x70, 0x75, 0x79),
        title_button_bg_active: Color32::from_rgb(0xF4, 0xF4, 0xF5),
        title_button_close_bg_over: Color32::from_rgb(0xDF, 0x3F, 0x40),
        input_border_fg: Color32::from_rgb(0xDF, 0xE1, 0xE5),
        active_line_fg: Color32::from_rgb(0xE4, 0x53, 0x1A),
        msg_out_bg_selected: Color32::from_rgb(0xC3, 0xE1, 0xF6),
        msg_in_date_fg_selected: Color32::from_rgb(0x70, 0x75, 0x79),
        msg_out_date_fg_selected: Color32::from_rgb(0x2A, 0x6A, 0x96),
        msg_in_service_fg: Color32::from_rgb(0x18, 0x77, 0xB5),
        msg_out_service_fg: Color32::from_rgb(0x0F, 0x65, 0x9E),
        history_text_in_fg: Color32::from_rgb(0x00, 0x00, 0x00),
        msg_service_bg_selected: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x52),
        msg_select_overlay: Color32::from_rgba_unmultiplied_const(0x18, 0x77, 0xB5, 0x26),
        msg_date_img_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x59),
        msg_date_img_bg_selected: Color32::from_rgba_unmultiplied_const(0x18, 0x77, 0xB5, 0x70),
        msg_date_img_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        history_scroll_bar_bg_over: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x59),
        history_scroll_bg_over: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x14),
        scroll_bar_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x33),
        scroll_bg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x00),
        active_button_bg_over: Color32::from_rgb(0x14, 0x69, 0xA2),
        active_button_bg_ripple: Color32::from_rgb(0x11, 0x5C, 0x8F),
        active_button_fg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        active_button_fg_over: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        active_button_secondary_fg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0xD9),
        light_button_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        light_button_bg_over: Color32::from_rgba_unmultiplied_const(0x18, 0x77, 0xB5, 0x14),
        light_button_bg_ripple: Color32::from_rgba_unmultiplied_const(0x18, 0x77, 0xB5, 0x24),
        light_button_fg: Color32::from_rgb(0x18, 0x77, 0xB5),
        attention_button_bg_over: Color32::from_rgba_unmultiplied_const(0xDF, 0x3F, 0x40, 0x14),
        attention_button_bg_ripple: Color32::from_rgba_unmultiplied_const(0xDF, 0x3F, 0x40, 0x24),
        slider_bg_active: Color32::from_rgb(0x18, 0x77, 0xB5),
        slider_bg_inactive: Color32::from_rgb(0xC4, 0xC9, 0xCC),
        checkbox_fg: Color32::from_rgb(0x70, 0x75, 0x79),
        peer_name_fg: [
            Color32::from_rgb(0xC0, 0x3D, 0x33),
            Color32::from_rgb(0xCE, 0x67, 0x1B),
            Color32::from_rgb(0x85, 0x44, 0xD6),
            Color32::from_rgb(0x4F, 0xAD, 0x2D),
            Color32::from_rgb(0x29, 0x96, 0xAD),
            Color32::from_rgb(0x33, 0x90, 0xEC),
            Color32::from_rgb(0xCD, 0x40, 0x73),
        ],
        peer_userpic_bg: WEB_V2_PEER_USERPIC_BG,
        peer_userpic_bg2: WEB_V2_PEER_USERPIC_BG2,
        emoji_skin_tones: DEFAULT_THEME.colors.emoji_skin_tones,
        emoji_tone_default: DEFAULT_THEME.colors.emoji_tone_default,
        media_viewer_scrim: DEFAULT_THEME.colors.media_viewer_scrim,
        media_viewer_bar_bg: DEFAULT_THEME.colors.media_viewer_bar_bg,
        selection_bar_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
        selection_bar_fg: Color32::from_rgb(0x00, 0x00, 0x00),
        send_failed_fg: Color32::from_rgb(0xDF, 0x3F, 0x40),
        search_highlight_bg: Color32::from_rgba_unmultiplied_const(0xFF, 0xFC, 0x66, 0x9E),
        search_highlight_active_bg: Color32::from_rgb(0xF5, 0xAB, 0x5C),
        msg_waveform_in_active_fg: Color32::from_rgb(0x18, 0x77, 0xB5),
        msg_waveform_in_inactive_fg: Color32::from_rgb(0xDF, 0xE1, 0xE5),
        msg_waveform_out_active_fg: Color32::from_rgb(0x18, 0x77, 0xB5),
        msg_waveform_out_inactive_fg: Color32::from_rgba_unmultiplied_const(0x18, 0x77, 0xB5, 0x59),
        shell_shadow_fg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x26),
        wallpaper_scrim_fg: Color32::from_rgba_unmultiplied_const(0xE4, 0xED, 0xF5, 0x66),
        drawer_scrim_fg: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x66),
        shared_media_placeholder_bg: Color32::from_rgb(0xF4, 0xF4, 0xF5),
        history_unread_bar_bg: Color32::from_rgb(0xFC, 0xFB, 0xFA),
        history_unread_bar_border: Color32::from_rgba_unmultiplied_const(0x00, 0x00, 0x00, 0x18),
        history_unread_bar_fg: Color32::from_rgb(0xB8, 0x3C, 0x0B),
    },
    metrics: WEB_V2_THEME_METRICS,
    typography: WEB_V2_TYPOGRAPHY,
    tooltip: TooltipStyle {
        background: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0xF0),
        border: Color32::from_rgb(0xDF, 0xE1, 0xE5),
        corner_radius: 10,
        delay_ms: 500,
    },
    photo_menu: PhotoMenuStyle {
        background: Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0xF0),
        border: Color32::from_rgb(0xDF, 0xE1, 0xE5),
        hover: Color32::from_rgb(0xF4, 0xF4, 0xF5),
        text: Color32::from_rgb(0x00, 0x00, 0x00),
        muted: Color32::from_rgb(0x62, 0x6D, 0x78),
        icon: Color32::from_rgb(0x70, 0x75, 0x79),
        accent: Color32::from_rgb(0x18, 0x77, 0xB5),
        danger: Color32::from_rgb(0xDF, 0x3F, 0x40),
        reactions_fill: Color32::from_rgb(0xF4, 0xF4, 0xF5),
        width: 212.0,
        compact_width: 212.0,
        row_height: 32.0,
        reaction_size: 32.0,
        corner_radius: 16,
        row_radius: 12,
        padding: 4,
    },
    sidebar_icons: SidebarIconsStyle {
        archive_avatar: WEB_A_ARCHIVE_AVATAR,
        saved_avatar_top: Color32::from_rgb(0x21, 0x96, 0xDB),
        saved_avatar_bottom: Color32::from_rgb(0xE8, 0x57, 0x1F),
        glyph: Color32::WHITE,
        special_avatar_radius: 27.0,
    },
};

/// Centers the Visual v2 chat column (topbar, pinned bar, bubbles, composer pill) horizontally
/// inside `available` up to `metrics.chat_max_width`, preserving `metrics.page_padding` clearance
/// on both left and right when `available` is narrower.
pub fn v2_chat_column_rect(available: Rect, metrics: &WebV2Metrics) -> Rect {
    let max_inner_width = (available.width() - 2.0 * metrics.page_padding).max(0.0);
    let width = max_inner_width.min(metrics.chat_max_width.max(0.0));
    let left = available.center().x - width * 0.5;
    Rect::from_min_size(pos2(left, available.top()), vec2(width, available.height().max(0.0)))
}

/// Draws a subtle multi-step translucent drop shadow behind `rect` (compatible with egui 0.37).
///
/// Layer alphas are weighted so their cumulative opacity at `rect`'s perimeter approaches `alpha`
/// while feathering smoothly outward across `spread` points and shifting vertically by `offset_y`.
pub fn soft_shadow_rect(
    painter: &Painter,
    rect: Rect,
    radius: impl Into<CornerRadius>,
    alpha: u8,
    spread: f32,
    offset_y: f32,
) {
    if alpha == 0 || !rect.is_positive() {
        return;
    }
    let base: CornerRadius = radius.into();
    let shifted = rect.translate(vec2(0.0, offset_y));
    let spread = spread.max(0.0);
    if spread <= f32::EPSILON {
        painter.rect_filled(shifted, base, Color32::from_black_alpha(alpha));
        return;
    }

    // Four concentric steps from outermost (softest) to innermost, summing to `alpha`.
    const STEPS: [(f32, f32); 4] = [(1.00, 0.13), (0.75, 0.20), (0.50, 0.27), (0.25, 0.40)];
    for (fraction, weight) in STEPS {
        let expand = spread * fraction;
        let step_alpha = (f32::from(alpha) * weight).round().clamp(1.0, 255.0) as u8;
        let expanded_radius = CornerRadius {
            nw: (f32::from(base.nw) + expand).round().clamp(0.0, 255.0) as u8,
            ne: (f32::from(base.ne) + expand).round().clamp(0.0, 255.0) as u8,
            sw: (f32::from(base.sw) + expand).round().clamp(0.0, 255.0) as u8,
            se: (f32::from(base.se) + expand).round().clamp(0.0, 255.0) as u8,
        };
        painter.rect_filled(
            shifted.expand(expand),
            expanded_radius,
            Color32::from_black_alpha(step_alpha),
        );
    }
}

/// Frame for a floating Web K surface island (`#column-left`, floating topbar, composer pill,
/// `#column-right` info panel, or popup card) filled with `--surface-color` (`colors.window_bg`).
pub fn floating_card_frame(colors: &Palette, radius: u8) -> Frame {
    Frame::new()
        .fill(colors.window_bg)
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(Margin::same(0))
}

/// Frame for a Settings or Info rounded section card (`radius = 24`) resting on the secondary
/// `--background-color` base (`#181818` Night / `#F4F4F5` Day).
pub fn section_card_frame(colors: &Palette, radius: u8) -> Frame {
    Frame::new()
        .fill(colors.window_bg)
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(Margin::same(16))
}

/// Draws a centered pill-shaped badge (e.g. `20px` unread counter or date/status chip) at `center`.
///
/// Single-character labels keep at least a circular `height × height` footprint; wider text expands
/// horizontally with proportional capsule padding.
pub fn pill_badge(
    painter: &Painter,
    center: Pos2,
    text: &str,
    font: FontId,
    bg: Color32,
    fg: Color32,
    height: f32,
) {
    if text.is_empty() || height <= 0.0 {
        return;
    }
    let galley = painter.layout_no_wrap(text.to_owned(), font, fg);
    let pad_x = (height * 0.60).max(10.0);
    let width = (galley.size().x + pad_x).max(height);
    let rect = Rect::from_center_size(center, vec2(width, height));
    let radius = (height * 0.5).round().clamp(0.0, 255.0) as u8;
    painter.rect_filled(rect, CornerRadius::same(radius), bg);
    painter.galley(
        pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg,
    );
}

/// Sidebar unread badge colors, tdesktop-style: translucent gray pill for
/// unread counts, accent pill for unread mentions, faded without background
/// when the chat is muted. The active row inverts fg and bg.
pub fn dialog_badge_style(
    active: bool,
    muted: bool,
    mention: bool,
    colors: &Palette,
) -> (Color32, Color32) {
    if active {
        return (colors.window_fg_active, colors.dialogs_bg_active);
    }
    if muted {
        return (Color32::TRANSPARENT, colors.dialogs_text_fg);
    }
    if mention {
        return (colors.dialogs_unread_bg, colors.dialogs_unread_fg);
    }
    (colors.dialogs_unread_bg_soft, colors.dialogs_unread_fg)
}

/// Interactive Telegram Web K pill toggle switch with smooth thumb animation.
pub fn v2_toggle_switch(
    ui: &mut Ui,
    checked: &mut bool,
    accent: Color32,
    off_bg: Color32,
) -> Response {
    let desired_size = vec2(42.0, 24.0);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, Sense::click());
    if response.clicked() {
        *checked = !*checked;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), *checked, "")
    });

    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *checked);
        let track_color = off_bg.lerp_to_gamma(accent, how_on);
        let radius = (rect.height() * 0.5).round().clamp(0.0, 255.0) as u8;
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(radius), track_color);

        if response.hovered() {
            painter.rect_filled(
                rect,
                CornerRadius::same(radius),
                Color32::from_white_alpha(18),
            );
        }

        let inset = 3.0;
        let thumb_radius = (rect.height() * 0.5 - inset).max(4.0);
        let left_x = rect.left() + inset + thumb_radius;
        let right_x = rect.right() - inset - thumb_radius;
        let thumb_x = egui::lerp(left_x..=right_x, how_on);
        let thumb_center = pos2(thumb_x, rect.center().y);

        // Subtle thumb drop shadow + crisp white knob.
        painter.circle_filled(
            thumb_center + vec2(0.0, 1.0),
            thumb_radius,
            Color32::from_black_alpha(48),
        );
        painter.circle_filled(thumb_center, thumb_radius, Color32::WHITE);
    }

    response
}

#[cfg(test)]
mod tests {
    #[test]
    fn dialog_badge_styles_match_tdesktop_states() {
        let colors = WEB_V2_NIGHT_THEME.colors;
        // Unread: translucent gray pill, regular unread foreground.
        let (bg, fg) = dialog_badge_style(false, false, false, &colors);
        assert_eq!(bg, colors.dialogs_unread_bg_soft);
        assert_ne!(bg.a(), 255, "unread pill must be translucent");
        assert_eq!(fg, colors.dialogs_unread_fg);
        // Mention: accent pill, distinct from the unread gray.
        let (mention_bg, mention_fg) = dialog_badge_style(false, false, true, &colors);
        assert_eq!(mention_bg, colors.dialogs_unread_bg);
        assert_eq!(
            mention_bg,
            Color32::from_rgb(0xC8, 0x44, 0x0F),
            "mention pill must use the brand orange"
        );
        assert_ne!(mention_bg, bg);
        assert_eq!(mention_fg, colors.dialogs_unread_fg);
        // Muted: no pill at all, faded secondary text — counts and mentions alike.
        assert_eq!(
            dialog_badge_style(false, true, false, &colors),
            (Color32::TRANSPARENT, colors.dialogs_text_fg)
        );
        assert_eq!(
            dialog_badge_style(false, true, true, &colors),
            (Color32::TRANSPARENT, colors.dialogs_text_fg)
        );
        // The active row keeps the inverted treatment regardless of state.
        assert_eq!(
            dialog_badge_style(true, true, false, &colors),
            (colors.window_fg_active, colors.dialogs_bg_active)
        );
    }

    #[test]
    fn blur_spreads_a_pixel_and_keeps_alpha_mass() {
        let (w, h) = (24, 24);
        let mut a = vec![0u8; w * h];
        a[12 * w + 12] = 255;
        let b = blur_alpha_wrapping(&a, w, h, 2);
        assert!(b[12 * w + 12] < 255 && b[12 * w + 13] > 0 && b[13 * w + 11] > 0);
        // Mass check on a blocky pattern (a single pixel rounds away its tails).
        let blocks: Vec<u8> = (0..w * h)
            .map(|i| if (i % w / 6 + i / w / 6) % 2 == 0 { 200 } else { 0 })
            .collect();
        let sum = |v: &[u8]| v.iter().map(|x| u32::from(*x)).sum::<u32>() as f32;
        let ratio = sum(&blur_alpha_wrapping(&blocks, w, h, 3)) / sum(&blocks);
        assert!((ratio - 1.0).abs() < 0.01, "{ratio}");
    }

    #[test]
    fn rounded_rows_stay_inside_and_uv_matches_wallpaper_tiles() {
        let rect = Rect::from_min_max(pos2(40.0, 30.0), pos2(240.0, 330.0));
        let area = Rect::from_min_max(pos2(10.0, 5.0), pos2(1010.0, 705.0));
        let rows = rounded_rows(rect, 24.0, &[100.0, 200.0, 5.0, 900.0]);
        assert!(rows.windows(2).all(|w| w[0].0.y < w[1].0.y));
        assert!(rows.iter().any(|r| r.0.y == 100.0) && rows.iter().any(|r| r.0.y == 200.0));
        assert!(rows.iter().all(|(l, r)| rect.contains(*l) && rect.contains(*r) && l.x < r.x));
        assert!(rows[0].0.x > rect.left() + 20.0 && rows[rows.len() / 2].0.x == rect.left());
        let t = crate::theme::WALLPAPER_TILE;
        assert_eq!(wallpaper_uv(area.min, area), pos2(0.0, 0.0));
        let uv = wallpaper_uv(pos2(10.0 + t, 5.0 + 2.0 * t), area);
        assert!((uv.x - 1.0).abs() < 1e-5 && (uv.y - 2.0).abs() < 1e-5);
        // Same mapping as the sharp wallpaper: uv.right = width / TILE.
        assert!((wallpaper_uv(area.max, area).x - area.width() / t).abs() < 1e-4);
    }

    #[test]
    fn wallpaper_gradient_spans_full_height_in_order() {
        for night in [true, false] {
            let g = wallpaper_gradient(night);
            assert_eq!(g.first().unwrap().0, 0.0);
            assert_eq!(g.last().unwrap().0, 1.0);
            assert!(g.windows(2).all(|w| w[0].0 < w[1].0));
        }
    }

    use super::*;

    #[test]
    fn web_v2_metrics_match_web_k_rounded_sections_spec() {
        let m = WebV2Metrics::from_theme(&WEB_V2_NIGHT_THEME);
        assert_eq!(m.page_padding, 16.0);
        assert_eq!(m.column_radius, 24.0);
        assert_eq!(m.sidebar_width, 446.0);
        assert_eq!(m.sidebar_header_height, 72.0);
        assert_eq!(m.search_height, 43.0);
        assert_eq!(m.search_radius, 22.0);
        assert_eq!(m.row_height, 72.0);
        assert_eq!(m.row_radius, 27.0);
        assert_eq!(m.row_inset_x, 8.0);
        assert_eq!(m.avatar_dialog, 54.0);
        assert_eq!(m.avatar_topbar, 40.0);
        assert_eq!(m.avatar_bubble, 34.0);
        assert_eq!(m.topbar_height, 48.0);
        assert_eq!(m.topbar_radius, 32.0);
        assert_eq!(m.pinned_radius, 16.0);
        assert_eq!(m.chat_max_width, 760.0);
        assert_eq!(m.composer_height, 48.0);
        assert_eq!(m.composer_radius, 24.0);
        assert_eq!(m.composer_btn_size, 40.0);
        assert_eq!(m.go_down_size, 48.0);
        assert_eq!(m.fab_size, 48.0);
        assert_eq!(m.bubble_radius_large, 15.0);
        assert_eq!(m.bubble_radius_small, 6.0);
        assert_eq!(m.date_pill_height, 25.0);
        assert_eq!(m.date_pill_radius, 13.0);
        assert_eq!(m.menu_width, 212.0);
        assert_eq!(m.menu_radius, 16.0);
        assert_eq!(m.menu_row_height, 32.0);
        assert_eq!(m.menu_row_radius, 12.0);
        assert_eq!(m.section_card_radius, 24.0);
        assert_eq!(m.action_card_radius, 16.0);
        assert_eq!(m.tab_pill_height, 48.0);
        assert_eq!(m.emoji_popup_size, vec2(382.0, 420.0));
        assert_eq!(m.emoji_popup_radius, 20.0);
        assert_eq!(m.info_panel_width, 360.0);
    }

    #[test]
    fn v2_chat_column_rect_centers_wide_viewports_and_pads_narrow_ones() {
        let m = WebV2Metrics::DEFAULT;
        let wide = Rect::from_min_size(pos2(352.0, 0.0), vec2(1000.0, 760.0));
        let centered = v2_chat_column_rect(wide, &m);
        assert_eq!(centered.width(), 760.0);
        assert!((centered.center().x - wide.center().x).abs() < 1e-4);
        assert_eq!(centered.height(), 760.0);

        let narrow = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 760.0));
        let clamped = v2_chat_column_rect(narrow, &m);
        assert_eq!(clamped.left(), 16.0);
        assert_eq!(clamped.right(), 484.0);
        assert_eq!(clamped.width(), 468.0);
    }

    #[test]
    fn web_v2_themes_carry_brand_key_tokens() {
        assert_eq!(
            WEB_V2_NIGHT_THEME.colors.history_bg,
            Color32::from_rgb(0x00, 0x00, 0x00)
        );
        assert_eq!(
            WEB_V2_NIGHT_THEME.colors.window_bg,
            Color32::from_rgb(0x21, 0x21, 0x21)
        );
        assert_eq!(
            WEB_V2_NIGHT_THEME.colors.filter_input_inactive_bg,
            Color32::from_rgb(0x18, 0x18, 0x18)
        );
        assert_eq!(
            WEB_V2_NIGHT_THEME.colors.msg_out_bg,
            Color32::from_rgb(0x1D, 0x5C, 0x8C)
        );
        assert_eq!(
            WEB_V2_NIGHT_THEME.sidebar_icons.saved_avatar_top,
            Color32::from_rgb(0x21, 0x96, 0xDB)
        );
        assert_eq!(
            WEB_V2_NIGHT_THEME.sidebar_icons.saved_avatar_bottom,
            Color32::from_rgb(0xE8, 0x57, 0x1F)
        );

        assert_eq!(
            WEB_V2_DAY_THEME.colors.history_bg,
            Color32::from_rgb(0xE4, 0xED, 0xF5)
        );
        assert_eq!(
            WEB_V2_DAY_THEME.colors.window_bg,
            Color32::from_rgb(0xFF, 0xFF, 0xFF)
        );
        assert_eq!(
            WEB_V2_DAY_THEME.colors.window_active_text_fg,
            Color32::from_rgb(0x18, 0x77, 0xB5)
        );
        assert_eq!(
            WEB_V2_DAY_THEME.colors.msg_out_bg,
            Color32::from_rgb(0xDC, 0xEF, 0xFC)
        );
        assert_eq!(
            WEB_V2_DAY_THEME.colors.msg_out_date_fg,
            Color32::from_rgb(0x2A, 0x6A, 0x96)
        );
    }

    #[test]
    fn primitives_render_and_toggle_without_panicking() {
        let ctx = egui::Context::default();
        let mut checked = false;
        let mut switch_center = Pos2::ZERO;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let colors = &WEB_V2_NIGHT_THEME.colors;
            let rect = Rect::from_min_size(pos2(24.0, 24.0), vec2(200.0, 80.0));
            soft_shadow_rect(ui.painter(), rect, 24, 60, 4.0, 1.0);
            floating_card_frame(colors, 24).show(ui, |ui| {
                section_card_frame(colors, 24).show(ui, |ui| {
                    let resp = v2_toggle_switch(
                        ui,
                        &mut checked,
                        colors.window_active_text_fg,
                        colors.slider_bg_inactive,
                    );
                    switch_center = resp.rect.center();
                });
            });
            pill_badge(
                ui.painter(),
                pos2(100.0, 140.0),
                "12",
                FontId::proportional(12.0),
                colors.dialogs_unread_bg,
                colors.dialogs_unread_fg,
                20.0,
            );
        });
        output.textures_delta.clear();
        assert!(!checked);

        // Simulate a click on the toggle switch and verify it flips `checked` to true.
        let click_input = egui::RawInput {
            events: vec![
                egui::Event::PointerMoved(switch_center),
                egui::Event::PointerButton {
                    pos: switch_center,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: switch_center,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let mut output = ctx.run_ui(click_input, |ui| {
            let colors = &WEB_V2_NIGHT_THEME.colors;
            floating_card_frame(colors, 24).show(ui, |ui| {
                section_card_frame(colors, 24).show(ui, |ui| {
                    let _ = v2_toggle_switch(
                        ui,
                        &mut checked,
                        colors.window_active_text_fg,
                        colors.slider_bg_inactive,
                    );
                });
            });
        });
        output.textures_delta.clear();
        assert!(checked);
    }
}

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, ColorImage, Context, CornerRadius, FontFamily, FontId, Painter, Pos2,
    Rect, Response, Shape, Stroke, TextStyle, TextureHandle, TextureOptions, Ui, pos2, vec2,
};

use crate::theme::{self, Palette, Theme};
pub use crate::icons::Icon;

pub const STRONG: &str = "Rustgram Semibold";
pub const STYLE_SMALL: &str = "Rustgram Small";
pub const STYLE_BODY: &str = "Rustgram Body";
pub const STYLE_BODY_STRONG: &str = "Rustgram Body Semibold";
pub const STYLE_BUTTON: &str = "Rustgram Button";
pub const STYLE_MENU: &str = "Rustgram Menu";
pub const STYLE_HEADING: &str = "Rustgram Heading";
pub const STYLE_TITLE: &str = "Rustgram Title";
pub const STYLE_DIALOG_NAME: &str = "Rustgram Dialog Name";
pub const STYLE_DIALOG_NAME_STRONG: &str = "Rustgram Dialog Name Semibold";
pub const STYLE_DIALOG_PREVIEW: &str = "Rustgram Dialog Preview";
pub const STYLE_DIALOG_DATE: &str = "Rustgram Dialog Date";
pub const STYLE_MESSAGE: &str = "Rustgram Message";
pub const STYLE_MESSAGE_STRONG: &str = "Rustgram Message Semibold";
pub const STYLE_SENDER_NAME: &str = "Rustgram Sender Name";
pub const STYLE_REPLY_NAME: &str = "Rustgram Reply Name";
pub const STYLE_REPLY_TEXT: &str = "Rustgram Reply Text";
pub const STYLE_CAPTION: &str = "Rustgram Caption";
pub const STYLE_CAPTION_STRONG: &str = "Rustgram Caption Semibold";
pub const STYLE_METADATA: &str = "Rustgram Metadata";
pub const STYLE_BADGE: &str = "Rustgram Badge";
pub const STYLE_TINY: &str = "Rustgram Tiny";
pub const STYLE_MONOSPACE: &str = "Rustgram Monospace";

pub fn configure(ctx: &Context, fonts: &mut egui::FontDefinitions) {
    for (name, bytes) in [
        (
            "Rustgram Regular",
            include_bytes!("../../../native/fonts/OpenSans-Regular.ttf").as_slice(),
        ),
        (
            STRONG,
            include_bytes!("../../../native/fonts/OpenSans-SemiBold.ttf").as_slice(),
        ),
    ] {
        fonts
            .font_data
            .insert(name.to_owned(), egui::FontData::from_static(bytes).into());
    }
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "Rustgram Regular".into());
    // Colour emoji (Web K look): needs epaint's `color_fonts`. Second in line, so
    // text stays Open Sans and only emoji fall through. The Windows package
    // carries Noto (`bundled-emoji`), so emoji look the same as on Linux; a plain
    // Windows build has the system's Segoe.
    #[cfg(feature = "bundled-emoji")]
    let emoji = Some(egui::FontData::from_static(include_bytes!(env!("RUSTGRAM_EMOJI_FONT"))));
    #[cfg(not(feature = "bundled-emoji"))]
    let emoji = [
        "/usr/share/fonts/noto/NotoColorEmoji.ttf",
        "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
        "/usr/share/fonts/google-noto-color-emoji-fonts/Noto-COLRv1.ttf",
        r"C:\Windows\Fonts\seguiemj.ttf",
    ]
    .into_iter()
    .find_map(|path| std::fs::read(path).ok())
    .map(egui::FontData::from_owned);
    if let Some(emoji) = emoji {
        fonts.font_data.insert("Rustgram Color Emoji".into(), emoji.into());
        fonts.families.entry(FontFamily::Proportional).or_default().insert(1, "Rustgram Color Emoji".into());
    }
    let mut bold = fonts.families[&FontFamily::Proportional].clone();
    bold.insert(0, STRONG.into());
    fonts.families.insert(FontFamily::Name(STRONG.into()), bold);

    apply_theme(ctx, theme::current(ctx));
}

/// Shows the pointing hand over whatever a click acts on, at the end of each
/// pass, unless a widget chose another cursor. `Sense::click()` marks a
/// control; surfaces that only catch clicks (popup backgrounds, scrims, the
/// message line) use the unfocusable `Sense::CLICK`, and sliders also drag.
pub fn point_at_clickable(ctx: &Context) {
    if ctx.output(|output| output.cursor_icon) != egui::CursorIcon::Default {
        return;
    }
    let hovered: Vec<_> =
        ctx.viewport(|viewport| viewport.interact_widgets.hovered.iter().copied().collect());
    let control = |id| {
        ctx.read_response(id).is_some_and(|response| {
            response.enabled() && response.sense == egui::Sense::click()
        })
    };
    if hovered.into_iter().any(control) {
        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

#[test]
fn the_hand_shows_over_controls_only() {
    let cursor = |sense: egui::Sense| {
        let ctx = Context::default();
        ctx.on_end_pass("cursor", std::sync::Arc::new(|ui| point_at_clickable(ui.ctx())));
        let mut icon = egui::CursorIcon::Default;
        for _ in 0..3 {
            let events = vec![egui::Event::PointerMoved(pos2(20.0, 20.0))];
            let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                ui.interact(Rect::from_min_size(pos2(0.0, 0.0), vec2(50.0, 50.0)), egui::Id::unique("area"), sense);
            });
            output.textures_delta.clear();
            icon = output.platform_output.cursor_icon;
        }
        icon
    };
    assert_eq!(cursor(egui::Sense::click()), egui::CursorIcon::PointingHand);
    assert_eq!(cursor(egui::Sense::CLICK), egui::CursorIcon::Default);
    assert_eq!(cursor(egui::Sense::click_and_drag()), egui::CursorIcon::Default);
    assert_eq!(cursor(egui::Sense::hover()), egui::CursorIcon::Default);
}

pub fn apply_theme(ctx: &Context, theme: Theme) {
    ctx.set_zoom_factor(theme.scale_factor(theme.metrics.interface_scale));
    ctx.all_styles_mut(|style| {
        let colors = theme.colors;
        let typography = theme.typography;
        style.interaction.tooltip_delay = theme.tooltip.delay_ms as f32 / 1000.0;
        let mut visuals = egui::Visuals::dark();
        visuals.window_fill = colors.window_bg;
        visuals.panel_fill = colors.window_bg;
        visuals.extreme_bg_color = colors.filter_input_inactive_bg;
        visuals.faint_bg_color = colors.dialogs_bg_over;
        visuals.override_text_color = Some(colors.window_fg);
        let popup_radius = (theme.metrics.popup_radius * theme.metrics.style_scale).round() as u8;
        visuals.window_corner_radius = CornerRadius::same(popup_radius);
        visuals.menu_corner_radius = CornerRadius::same(popup_radius);
        visuals.window_stroke = Stroke::new(1.0, colors.border);
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, colors.border);
        visuals.widgets.inactive.bg_fill = colors.filter_input_inactive_bg;
        visuals.widgets.inactive.weak_bg_fill = colors.filter_input_inactive_bg;
        visuals.widgets.inactive.bg_stroke = Stroke::NONE;
        visuals.widgets.hovered.bg_fill = colors.dialogs_bg_over;
        visuals.widgets.hovered.weak_bg_fill = colors.dialogs_bg_over;
        visuals.widgets.hovered.bg_stroke = Stroke::NONE;
        visuals.widgets.active.bg_fill = colors.msg_out_bg;
        visuals.widgets.active.weak_bg_fill = colors.msg_out_bg;
        visuals.widgets.active.bg_stroke = Stroke::NONE;
        visuals.selection.bg_fill = colors.msg_in_bg_selected;
        visuals.selection.stroke = Stroke::new(1.0, colors.window_active_text_fg);
        style.visuals = visuals;

        // Canonical tdesktop 7.3.2 typography sizes (fsize=13, boxFontSize=14).
        style.text_styles.insert(TextStyle::Small, FontId::proportional(typography.small));
        style.text_styles.insert(TextStyle::Body, FontId::proportional(typography.body));
        style.text_styles.insert(TextStyle::Button, strong(typography.button));
        style.text_styles.insert(TextStyle::Heading, strong(typography.heading));
        style.text_styles.insert(TextStyle::Monospace, FontId::monospace(typography.monospace));

        // Named styles let each chat surface use the matching theme.json token.
        for (name, font) in [
            (STYLE_SMALL, FontId::proportional(typography.small)),
            (STYLE_BODY, FontId::proportional(typography.body)),
            (STYLE_BODY_STRONG, strong(typography.body)),
            (STYLE_BUTTON, strong(typography.button)),
            (STYLE_MENU, FontId::proportional(typography.menu)),
            (STYLE_HEADING, strong(typography.heading)),
            (STYLE_TITLE, strong(typography.title)),
            (STYLE_DIALOG_NAME, strong(typography.dialog_name)),
            (STYLE_DIALOG_NAME_STRONG, strong(typography.dialog_name)),
            (STYLE_DIALOG_PREVIEW, FontId::proportional(typography.dialog_preview)),
            (STYLE_DIALOG_DATE, FontId::proportional(typography.dialog_date)),
            (STYLE_MESSAGE, FontId::proportional(typography.message)),
            (STYLE_MESSAGE_STRONG, strong(typography.message)),
            (STYLE_SENDER_NAME, strong(typography.sender_name)),
            (STYLE_REPLY_NAME, strong(typography.reply)),
            (STYLE_REPLY_TEXT, FontId::proportional(typography.reply)),
            (STYLE_CAPTION, FontId::proportional(typography.caption)),
            (STYLE_CAPTION_STRONG, strong(typography.caption)),
            (STYLE_METADATA, FontId::proportional(typography.metadata)),
            (STYLE_BADGE, strong(typography.badge)),
            (STYLE_TINY, strong(typography.tiny)),
            (STYLE_MONOSPACE, FontId::monospace(typography.monospace)),
        ] {
            style
                .text_styles
                .insert(TextStyle::Name(name.into()), font);
        }

        // One scrollbar everywhere: a thin translucent handle over the content, no rail.
        let mut scroll = egui::style::ScrollStyle::floating();
        scroll.bar_width = theme.metrics.history_scrollbar_width;
        scroll.floating_width = theme.metrics.history_scrollbar_idle_width;
        scroll.floating_allocated_width = 0.0;
        scroll.bar_inner_margin = 2.0;
        scroll.bar_outer_margin = 2.0;
        scroll.handle_min_length = 28.0;
        // Text color keeps the handle visible on any theme.
        scroll.foreground_color = true;
        scroll.interact_handle_opacity = 0.55;
        scroll.active_background_opacity = 0.0;
        scroll.interact_background_opacity = 0.0;
        style.spacing.scroll = scroll;
        // Round caps like tdesktop come for free: epaint clamps the corner
        // radius to half the bar width, so the handle bends fully.
    });
    install_scrollbar_idle_hide(ctx);
}

/// tdesktop's `defaultScrollArea`: the bar shows while scrolling and is gone
/// about a second after the last scroll. egui keeps the rail visible for as
/// long as the pointer hovers the area, so the hover-driven opacities are
/// retimed here at the end of every pass from the last scroll activity.
const SCROLLBAR_HIDE_AFTER: Duration = Duration::from_millis(1000);
/// Fade speeds in seconds: a quick fade-in, a slower fade-out.
const SCROLLBAR_FADE_IN: f32 = 0.12;
const SCROLLBAR_FADE_OUT: f32 = 0.30;
/// Handle opacity while the area scrolls.
const SCROLLBAR_HANDLE_OPACITY: f32 = 0.35;

struct ScrollbarIdleState {
    fade: f32,
    last_tick: Option<Instant>,
}

static SCROLLBAR_IDLE_STATE: Mutex<Option<ScrollbarIdleState>> = Mutex::new(None);
static SCROLLBAR_IDLE_INSTALLED: AtomicBool = AtomicBool::new(false);

fn install_scrollbar_idle_hide(ctx: &Context) {
    if SCROLLBAR_IDLE_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let callback: std::sync::Arc<dyn Fn(&mut Ui) + Send + Sync> =
        std::sync::Arc::new(|ui: &mut Ui| {
            let ctx = ui.ctx().clone();
            let scrolling = ctx.input(|input| {
                input.time_since_last_scroll() <= SCROLLBAR_HIDE_AFTER.as_secs_f32()
            }) || ctx.dragged_id().is_some();
            let now = Instant::now();
            let Ok(mut slot) = SCROLLBAR_IDLE_STATE.lock() else {
                return;
            };
            let state = slot.get_or_insert(ScrollbarIdleState {
                fade: 0.0,
                last_tick: None,
            });
            let target = if scrolling { 1.0 } else { 0.0 };
            let effects_on = crate::power::effects_allowed(&ctx);
            if !effects_on {
                state.fade = target;
                state.last_tick = Some(now);
            } else {
                let dt = state
                    .last_tick
                    .map_or(0.0, |tick| now.duration_since(tick).as_secs_f32());
                state.last_tick = Some(now);
                let speed = dt / if scrolling { SCROLLBAR_FADE_IN } else { SCROLLBAR_FADE_OUT };
                state.fade = if state.fade < target {
                    (state.fade + speed).min(target)
                } else {
                    (state.fade - speed).max(target)
                };
            }
            let fade = state.fade;
            ctx.all_styles_mut(|style| {
                style.spacing.scroll.active_handle_opacity = SCROLLBAR_HANDLE_OPACITY * fade;
            });
            if effects_on && fade != target {
                // Keep fading while nothing else repaints the window.
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        });
    ctx.on_end_pass("scrollbar-idle-hide", callback);
}

pub fn on_hover_text(response: Response, text: impl Into<egui::WidgetText>) -> Response {
    let text = text.into();
    let ctx = &response.ctx;
    let description = text.text();
    if ctx.has_accesskit_node(response.id) {
        ctx.accesskit_node_builder(response.id, |node| {
            if node.description().is_none() {
                node.set_description(description);
            }
            if node.role() != egui::Role::Label
                && node.labelled_by().is_empty()
                && node.label().is_none_or(str::is_empty)
            {
                node.set_label(description);
            }
        });
    }

    let style = theme::current(ctx).tooltip;
    let frame = egui::Frame::popup(&ctx.global_style())
        .fill(style.background)
        .stroke(Stroke::new(1.0, style.border))
        .corner_radius(CornerRadius::same(style.corner_radius));
    let mut tooltip = egui::Tooltip::for_enabled(&response);
    tooltip.popup = tooltip.popup.frame(frame);
    tooltip.show(|ui| {
        ui.set_max_width(ui.spacing().tooltip_width);
        ui.add(egui::Label::new(text));
    });
    response
}

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(STRONG.into()))
}

pub fn themed_font(ctx: &Context, name: &str) -> FontId {
    TextStyle::Name(name.into()).resolve(&ctx.style_of(ctx.theme()))
}

/// One built-in chat background: either a tiled pattern PNG or a solid tone.
struct Wallpaper {
    name: &'static str,
    png: Option<&'static [u8]>,
    solid: Option<Color32>,
}

/// tdesktop Settings → Chat background default list: the classic Telegram
/// pattern, muted solid tones, then tiled patterns. Index is persisted.
const WALLPAPERS: [Wallpaper; 8] = [
    Wallpaper {
        name: "Padrão do Telegram",
        png: Some(include_bytes!("../assets/pattern.png")),
        solid: None,
    },
    Wallpaper {
        name: "Azul-noite",
        png: None,
        solid: Some(Color32::from_rgb(0x10, 0x1C, 0x2B)),
    },
    Wallpaper {
        name: "Verde",
        png: None,
        solid: Some(Color32::from_rgb(0x12, 0x29, 0x1F)),
    },
    Wallpaper {
        name: "Vinho",
        png: None,
        solid: Some(Color32::from_rgb(0x2A, 0x16, 0x20)),
    },
    Wallpaper {
        name: "Grafite",
        png: None,
        solid: Some(Color32::from_rgb(0x1B, 0x1D, 0x21)),
    },
    Wallpaper {
        name: "Pontos",
        png: Some(include_bytes!("../assets/pattern-dots.png")),
        solid: None,
    },
    Wallpaper {
        name: "Diagonais",
        png: Some(include_bytes!("../assets/pattern-diagonals.png")),
        solid: None,
    },
    Wallpaper {
        name: "Círculos",
        png: Some(include_bytes!("../assets/pattern-circles.png")),
        solid: None,
    },
];

pub fn wallpaper_names() -> impl Iterator<Item = &'static str> {
    WALLPAPERS.iter().map(|wallpaper| wallpaper.name)
}

/// The flat tone of the background at `index`; `None` for patterns.
pub fn wallpaper_tone(index: u8) -> Option<Color32> {
    WALLPAPERS.get(index as usize).and_then(|wallpaper| wallpaper.solid)
}

/// Loads the background at `index` as a 1×1 (solid) or 360×360 (pattern) texture.
pub fn wallpaper_texture(ctx: &Context, index: u8) -> TextureHandle {
    let wallpaper = &WALLPAPERS[(index as usize).min(WALLPAPERS.len() - 1)];
    let size = [wallpaper.png.map_or(1, |_| 360); 2];
    let image = match wallpaper.png {
        Some(png) => {
            let image = image::load_from_memory(png)
                .expect("bundled Rustgram wallpaper")
                .into_rgba8();
            ColorImage::from_rgba_unmultiplied(size, image.as_raw())
        }
        None => ColorImage::new(size, vec![wallpaper.solid.unwrap_or_default()]),
    };
    ctx.load_texture(
        format!("Rustgram wallpaper {}", index),
        image,
        TextureOptions::LINEAR_REPEAT,
    )
}

/// The pattern at `index` as a full-strength alpha mask (the default doodle peaks
/// at alpha 17), so Web A's gradient tint shows at its sampled colors. Cached in ctx.
pub fn wallpaper_mask_texture(ctx: &Context, index: u8) -> TextureHandle {
    let id = eframe::egui::Id::new(("rustgram-wallpaper-mask", index));
    if let Some(texture) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return texture;
    }
    let image = wallpaper_mask_image(index);
    let texture = ctx.load_texture(
        format!("Rustgram wallpaper mask {index}"),
        ColorImage::from_rgba_unmultiplied([360, 360], image.as_raw()),
        TextureOptions::LINEAR_REPEAT,
    );
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    texture
}

fn wallpaper_mask_image(index: u8) -> image::RgbaImage {
    let png = WALLPAPERS[index as usize].png.expect("only patterns have a mask");
    let mut image = image::load_from_memory(png)
        .expect("bundled Rustgram wallpaper")
        .into_rgba8();
    let max_alpha = image.pixels().map(|p| p.0[3]).max().unwrap_or(0).max(1) as u32;
    for p in image.pixels_mut() {
        p.0 = [255, 255, 255, (p.0[3] as u32 * 255 / max_alpha) as u8];
    }
    image
}

/// `wallpaper_mask_texture` pre-blurred once (the glass surfaces' stand-in for
/// `backdrop-filter: blur`). Cached in ctx.
pub fn wallpaper_glass_texture(ctx: &Context) -> TextureHandle {
    let id = eframe::egui::Id::new("rustgram-wallpaper-glass");
    if let Some(texture) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return texture;
    }
    let alpha: Vec<u8> = wallpaper_mask_image(0).pixels().map(|p| p.0[3]).collect();
    // 360px tile drawn at WALLPAPER_TILE (180) points: radius 12 texels = 6pt.
    let blurred = crate::visual_v2::blur_alpha_wrapping(&alpha, 360, 360, 12);
    let rgba: Vec<u8> = blurred.iter().flat_map(|a| [255, 255, 255, *a]).collect();
    let texture = ctx.load_texture(
        "Rustgram wallpaper glass",
        ColorImage::from_rgba_unmultiplied([360, 360], &rgba),
        TextureOptions::LINEAR_REPEAT,
    );
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    texture
}

/// Draws the history background: solid tones always, patterns only while the
/// wallpaper toggle is on, dimmed by the theme's translucent scrim so bubbles
/// stay readable over the tiled shapes.
pub fn wallpaper(ui: &Ui, texture: Option<&TextureHandle>, pattern: bool) {
    let theme = theme::current(ui.ctx());
    let area = ui.max_rect();
    let painter = ui.painter();
    painter.rect_filled(area, 0, theme.colors.history_bg);
    let Some(texture) = texture else {
        return;
    };
    let (uv, pattern) = if texture.size_vec2() == vec2(1.0, 1.0) {
        (Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), false)
    } else if pattern {
        let tiles = area.size() / theme::WALLPAPER_TILE;
        (Rect::from_min_max(Pos2::ZERO, Pos2::ZERO + tiles), true)
    } else {
        return;
    };
    painter.image(texture.id(), area, uv, Color32::WHITE);
    if pattern {
        painter.rect_filled(area, 0, theme.colors.wallpaper_scrim_fg);
    }
}

/// Peer name color (`historyPeer*NameFg`) from the theme's 7-bucket table.
pub fn peer_name_color(colors: &Palette, id: i64) -> Color32 {
    colors.peer_name_fg[peer_color_index(id)]
}

/// Peer 2-stop userpic gradient (`historyPeer*UserpicBg`/`Bg2`).
pub fn peer_avatar_gradient(colors: &Palette, id: i64) -> (Color32, Color32) {
    let index = peer_color_index(id);
    (colors.peer_userpic_bg[index], colors.peer_userpic_bg2[index])
}

fn peer_color_index(id: i64) -> usize {
    let raw = if id < -1_000_000_000_000 {
        id.unsigned_abs() - 1_000_000_000_000
    } else {
        id.unsigned_abs()
    };
    (raw % 7) as usize
}

pub fn draw_initials_avatar(p: &Painter, center: Pos2, radius: f32, peer_id: i64, title: &str) {
    let (top, bottom) = peer_avatar_gradient(&theme::current(p.ctx()).colors, peer_id);
    draw_avatar_gradient(p, center, radius, top, bottom);
    let initial: String = title
        .split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect();
    if !initial.is_empty() {
        p.text(
            center,
            Align2::CENTER_CENTER,
            initial,
            strong((radius * 0.72).clamp(10.0, 28.0)),
            Color32::WHITE,
        );
    }
}

pub enum FolderAvatar {
    Archived,
    Saved,
}

pub fn draw_folder_avatar(p: &Painter, center: Pos2, folder: FolderAvatar) {
    let style = theme::current(p.ctx()).sidebar_icons;
    let radius = style.special_avatar_radius;
    let scale = radius / 23.0;
    let point = |x, y| center + vec2(x, y) * scale;

    match folder {
        FolderAvatar::Archived => {
            p.circle_filled(center, radius, style.archive_avatar);
            p.rect_filled(
                Rect::from_center_size(point(0.0, 2.0), vec2(20.0, 16.0) * scale),
                2.5 * scale,
                style.glyph,
            );
            p.add(Shape::line(
                vec![
                    point(-9.3, -5.0),
                    point(-6.6, -9.5),
                    point(6.6, -9.5),
                    point(9.3, -5.0),
                ],
                Stroke::new(1.5 * scale, style.glyph),
            ));
            p.rect_filled(
                Rect::from_center_size(point(0.0, -1.0), vec2(3.7, 4.6) * scale),
                0,
                style.archive_avatar,
            );
            p.add(Shape::convex_polygon(
                vec![point(-4.6, 0.6), point(4.6, 0.6), point(0.0, 6.0)],
                style.archive_avatar,
                Stroke::NONE,
            ));
        }
        FolderAvatar::Saved => {
            draw_avatar_gradient(
                p,
                center,
                radius,
                style.saved_avatar_top,
                style.saved_avatar_bottom,
            );
            p.add(Shape::closed_line(
                vec![
                    point(-6.7, -8.2),
                    point(6.7, -8.2),
                    point(6.7, 8.2),
                    point(0.0, 4.8),
                    point(-6.7, 8.2),
                ],
                Stroke::new(2.5 * scale, style.glyph),
            ));
        }
    }
}

pub fn draw_avatar_gradient(
    p: &Painter,
    center: Pos2,
    radius: f32,
    top: Color32,
    bottom: Color32,
) {
    const SEGMENTS: u32 = 40;
    let feather = 0.5 / p.pixels_per_point();
    // Mixed in linear light: the brand's blue-to-orange passes through mauve, not gray.
    let mix = |t| Color32::from(egui::lerp(egui::Rgba::from(top)..=egui::Rgba::from(bottom), t));
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, mix(0.5));
    for segment in 0..SEGMENTS {
        let angle = std::f32::consts::TAU * segment as f32 / SEGMENTS as f32;
        let direction = vec2(angle.cos(), angle.sin());
        let color = mix((direction.y + 1.0) / 2.0);
        mesh.colored_vertex(center + direction * (radius - feather), color);
        mesh.colored_vertex(
            center + direction * (radius + feather),
            Color32::TRANSPARENT,
        );
    }
    for segment in 0..SEGMENTS {
        let inner = 1 + 2 * segment;
        let next_inner = 1 + 2 * ((segment + 1) % SEGMENTS);
        mesh.add_triangle(0, inner, next_inner);
        mesh.add_triangle(inner, inner + 1, next_inner);
        mesh.add_triangle(next_inner, inner + 1, next_inner + 1);
    }
    p.add(Shape::mesh(mesh));
}

pub fn draw_verified_badge(p: &Painter, center: Pos2, bg: Color32, check: Color32) {
    p.circle_filled(center, 6.5, bg);
    p.add(Shape::line(
        vec![
            center + vec2(-3.1, 0.2),
            center + vec2(-0.8, 2.5),
            center + vec2(3.4, -2.3),
        ],
        Stroke::new(1.5, check),
    ));
}

pub fn draw_checkmarks(p: &Painter, right_center: Pos2, read: bool, color: Color32) {
    let stroke = Stroke::new(1.35, color);
    let draw_one = |dx: f32| {
        p.add(Shape::line(
            vec![
                right_center + vec2(dx - 8.5, 0.4),
                right_center + vec2(dx - 5.6, 3.2),
                right_center + vec2(dx - 0.8, -3.2),
            ],
            stroke,
        ));
    };
    draw_one(0.0);
    if read {
        p.add(Shape::line(
            vec![
                right_center + vec2(-4.5, 2.0),
                right_center + vec2(-3.2, 3.2),
                right_center + vec2(1.8, -3.2),
            ],
            stroke,
        ));
    }
}

/// Web A `icon-check` / `icon-double-check`: every check is the same 11x7 px
/// glyph; the read icon repeats it 5.5 px to the right so two checks stay
/// distinct (16.5 px total). `right_center` is the right end of the icon.
pub const V2_CHECK_W: f32 = 11.0;
pub const V2_CHECK_STEP: f32 = 5.5;

pub fn v2_checkmark_points(right_center: Pos2, dx: f32) -> Vec<Pos2> {
    let x = right_center.x + dx - V2_CHECK_W;
    vec![
        pos2(x, right_center.y + 0.4),
        pos2(x + 3.4, right_center.y + 3.6),
        pos2(x + V2_CHECK_W, right_center.y - 3.4),
    ]
}

/// Makes the window wait for the graphics card before it is shown. Without it
/// Windows (seen with NVIDIA) shows frames still black or half drawn, which
/// flickers whenever something moves. Goes over everything, so it runs last.
pub fn finish_drawing(ctx: &egui::Context) {
    use eframe::{egui_glow::CallbackFn, glow::HasContext};
    let layer = egui::LayerId::new(egui::Order::Debug, egui::Id::unique("finish-drawing"));
    ctx.layer_painter(layer).add(egui::PaintCallback {
        rect: ctx.content_rect(),
        // SAFETY: only waits; the painter holds the current context.
        callback: std::sync::Arc::new(CallbackFn::new(|_, painter| unsafe { painter.gl().finish() })),
    });
}

#[cfg(test)]
#[test]
fn v2_double_check_has_two_separate_checks() {
    let right = pos2(100.0, 50.0);
    let second = v2_checkmark_points(right, 0.0);
    let first = v2_checkmark_points(right, -V2_CHECK_STEP);
    assert_eq!(second[2].x - second[0].x, first[2].x - first[0].x);
    assert_eq!(second[0].x - first[0].x, V2_CHECK_STEP);
    assert_eq!(second[2].x, right.x);
    assert_eq!(second[2].x - first[0].x, V2_CHECK_W + V2_CHECK_STEP);
    // The first check's tip clears the second check's short leg.
    assert!(first[2].x > second[1].x);
}

pub fn draw_checkmarks_v2(p: &Painter, right_center: Pos2, read: bool, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    if read {
        p.add(Shape::line(v2_checkmark_points(right_center, -V2_CHECK_STEP), stroke));
    }
    p.add(Shape::line(v2_checkmark_points(right_center, 0.0), stroke));
}

/// tdesktop sends a small clock instead of ticks while a message is pending:
/// the `Sending` state of `HistoryView`'s send-status icons.
pub fn draw_send_clock(p: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.35, color);
    p.circle_stroke(center, 4.9, stroke);
    // Hands from the center: twelve o'clock and roughly four past ten.
    p.add(Shape::line(
        vec![center + vec2(0.0, 0.6), center + vec2(0.0, -2.9)],
        stroke,
    ));
    p.add(Shape::line(
        vec![center + vec2(0.0, 0.6), center + vec2(2.1, 0.4)],
        stroke,
    ));
}

/// tdesktop marks a message the session refused with a red "!" badge where
/// the ticks would sit. Returns the badge rect, so callers can wire the
/// retry click to it.
pub fn draw_send_failed(p: &Painter, center: Pos2, bg: Color32) -> Rect {
    let radius = 5.5;
    p.circle_filled(center, radius, bg);
    let white = Color32::WHITE;
    p.add(Shape::line(
        vec![center + vec2(0.0, -2.6), center + vec2(0.0, 0.9)],
        Stroke::new(1.5, white),
    ));
    p.circle_filled(center + vec2(0.0, 2.9), 0.9, white);
    Rect::from_center_size(center, vec2(radius * 2.0, radius * 2.0))
}

/// Smooth curved Telegram-style bubble tail at bottom-left (`right == false`) or bottom-right.
pub fn draw_bubble_tail(p: &Painter, rect: Rect, right: bool, color: Color32) {
    let dir = if right { 1.0 } else { -1.0 };
    let edge = if right { rect.right() } else { rect.left() };
    let bottom = rect.bottom();
    p.add(Shape::convex_polygon(
        vec![
            pos2(edge - dir * 8.0, bottom),
            pos2(edge - dir * 1.0, bottom - 11.5),
            pos2(edge + dir * 1.0, bottom - 6.0),
            pos2(edge + dir * 3.5, bottom - 2.0),
            pos2(edge + dir * 6.5, bottom),
        ],
        color,
        Stroke::NONE,
    ));
}

pub fn icon_button(
    ui: &mut Ui,
    rect: Rect,
    id: &'static str,
    icon: Icon,
    color: Color32,
    enabled: bool,
) -> Response {
    let theme = theme::current(ui.ctx());
    crate::icons::button(
        ui,
        rect,
        id,
        icon,
        color,
        theme.colors.menu_icon_fg_over,
        theme.colors.dialogs_bg_over,
        None,
        enabled,
    )
}

pub fn icon_button_active(
    ui: &mut Ui,
    rect: Rect,
    id: &'static str,
    icon: Icon,
    active: bool,
) -> Response {
    let theme = theme::current(ui.ctx());
    let color = if active {
        theme.colors.window_active_text_fg
    } else {
        theme.colors.menu_icon_fg
    };
    let hover = if active {
        theme.colors.window_active_text_fg
    } else {
        theme.colors.menu_icon_fg_over
    };
    let active_bg = active.then_some(theme.colors.filter_input_inactive_bg);
    crate::icons::button(
        ui,
        rect,
        id,
        icon,
        color,
        hover,
        theme.colors.dialogs_bg_over,
        active_bg,
        true,
    )
}

pub fn app_icon(ui: &mut eframe::egui::Ui, size: f32) {
    let texture = app_icon_texture(ui.ctx());
    ui.image((texture.id(), eframe::egui::Vec2::splat(size)));
}

/// Paints Rustgram's own icon where a menu row has its glyph.
pub fn draw_app_icon(painter: &eframe::egui::Painter, center: eframe::egui::Pos2, size: f32, opacity: f32) {
    use eframe::egui::{Color32, Rect, Vec2, pos2};
    painter.image(
        app_icon_texture(painter.ctx()).id(),
        Rect::from_center_size(center, Vec2::splat(size)),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE.gamma_multiply(opacity),
    );
}

fn app_icon_texture(ctx: &eframe::egui::Context) -> TextureHandle {
    let id = eframe::egui::Id::new("rustgram-app-icon");
    ctx.data(|d| d.get_temp::<TextureHandle>(id)).unwrap_or_else(|| {
        // Shrunk once here: drawn far below its size, the full icon would alias.
        let rgba = image::load_from_memory(crate::APP_ICON)
            .expect("invalid Rustgram icon")
            .thumbnail(256, 256)
            .into_rgba8();
        let image = ColorImage::from_rgba_unmultiplied(
            [rgba.width() as usize, rgba.height() as usize],
            rgba.as_raw(),
        );
        let options = TextureOptions { mipmap_mode: Some(eframe::egui::TextureFilter::Linear), ..TextureOptions::LINEAR };
        let texture = ctx.load_texture("Rustgram", image, options);
        ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
        texture
    })
}

#[cfg(test)]
mod finish_drawing_tests {
    use super::*;

    #[test]
    fn the_wait_comes_after_everything_drawn() {
        let ctx = egui::Context::default();
        ctx.on_end_pass("finish", std::sync::Arc::new(|ui| finish_drawing(ui.ctx())));
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.label("a");
                egui::Area::new(egui::Id::unique("top")).order(egui::Order::Tooltip).show(ui.ctx(), |ui| ui.label("b"));
            });
            output.textures_delta.clear();
            let primitives = ctx.tessellate(output.shapes, 1.0);
            let waits = primitives.iter().filter(|p| matches!(p.primitive, egui::epaint::Primitive::Callback(_))).count();
            assert!(waits == 1 && matches!(primitives.last().unwrap().primitive, egui::epaint::Primitive::Callback(_)));
        }
    }
}

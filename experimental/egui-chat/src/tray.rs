//! System tray for the connected egui client.
//!
//! Fixtures and cache-only runs never construct a `Controller`, so they cannot
//! create an OS tray icon or invoke one of its actions.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
#[cfg(target_os = "linux")]
use std::time::Duration;

use egui::epaint::text::{Fonts, LayoutJob};
use egui::{Align2, Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke, pos2, vec2};
use resvg::tiny_skia;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

const ICON: &[u8] = include_bytes!("../../../native/icons/128x128@2x.png");
const BADGE_FONT: &[u8] = include_bytes!("../../../native/fonts/OpenSans-SemiBold.ttf");
// One pending wake is enough: sync reads the latest values on the GTK thread.
#[cfg(target_os = "linux")]
static TRAY_WAKE: OnceLock<tokio::sync::mpsc::Sender<()>> = OnceLock::new();

pub(crate) fn request_sync() {
    #[cfg(target_os = "linux")]
    if let Some(tx) = TRAY_WAKE.get() {
        let _ = tx.try_send(());
    }
}

/// Base logical tray icon pixel dimension at 1.0x display scale.
const BASE_ICON_SIZE: u32 = 64;
const MIN_ICON_SIZE: u32 = 32;
const MAX_ICON_SIZE: u32 = 256;
const MIN_DISPLAY_SCALE: f32 = 0.5;
const MAX_DISPLAY_SCALE: f32 = 4.0;
/// High-contrast Telegram red for the unread badge (`#E03131`, >4.8:1 vs white).
const BADGE_BG_RGBA: [u8; 4] = [224, 49, 49, 255];
const BADGE_BG_COLOR: Color32 =
    Color32::from_rgb(BADGE_BG_RGBA[0], BADGE_BG_RGBA[1], BADGE_BG_RGBA[2]);
/// The unread total the chat list shows; the tray thread reads it.
static UNREAD: AtomicU64 = AtomicU64::new(0);
/// The monitor display scale factor (`f32::to_bits`), updated from egui/winit.
static DISPLAY_SCALE_BITS: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());

#[derive(Clone, Copy, Debug)]
pub enum Action {
    Open,
    ToggleNotifications,
    MarkAllRead,
    Lock,
    Quit,
}

/// Feeds the tray the same unread total the chat list and title use.
pub fn set_unread(count: u64) {
    if UNREAD.swap(count, Ordering::Relaxed) != count {
        request_sync();
    }
}

fn unread() -> u32 {
    UNREAD.load(Ordering::Relaxed).min(u32::MAX as u64) as u32
}

fn sanitize_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale.clamp(MIN_DISPLAY_SCALE, MAX_DISPLAY_SCALE)
    } else {
        1.0
    }
}

/// Feeds the tray the monitor's physical-to-logical scale factor.
pub fn set_display_scale(scale: f32) {
    let bits = sanitize_scale(scale).to_bits();
    if DISPLAY_SCALE_BITS.swap(bits, Ordering::Relaxed) != bits {
        request_sync();
    }
}

fn display_scale() -> f32 {
    sanitize_scale(f32::from_bits(DISPLAY_SCALE_BITS.load(Ordering::Relaxed)))
}

/// Queries the real output scale factor from egui/winit, ignoring app-level zoom.
fn context_display_scale(ctx: &egui::Context) -> f32 {
    let scale = ctx
        .native_pixels_per_point()
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .unwrap_or_else(|| ctx.pixels_per_point());
    sanitize_scale(scale)
}

/// Pixel dimension for the tray icon at a given display scale factor.
///
/// At 1.0x this yields 64x64; at 1.6x it yields 102x102 (~1.6x larger); at 2.0x
/// it yields 128x128, clamped to `[MIN_ICON_SIZE, MAX_ICON_SIZE]`.
fn icon_size_for_scale(scale: f32) -> u32 {
    let scale = sanitize_scale(scale);
    ((BASE_ICON_SIZE as f32) * scale)
        .round()
        .clamp(MIN_ICON_SIZE as f32, MAX_ICON_SIZE as f32) as u32
}

/// The tray tooltip; the AppIndicator backend on Linux ignores tooltips, so
/// the count also goes on the icon badge and its label.
fn tooltip_text(unread: u32) -> String {
    match unread {
        0 => "Rustgram".to_owned(),
        1 => "Rustgram — 1 não lida".to_owned(),
        n => format!("Rustgram — {n} não lidas"),
    }
}

/// The compact text drawn on the icon badge.
///
/// Keeps up to three characters (`1`..`999`, and `1k+` for `1000+`, following
/// tdesktop's compact k-suffix habit so glyphs remain large and legible).
fn badge_text(unread: u32) -> String {
    match unread {
        0 => String::new(),
        n if n >= 1000 => "1k+".to_owned(),
        n => n.to_string(),
    }
}

/// The decoded high-resolution tray icon, once; scaled/badged variants render over copies.
fn base_icon() -> Option<&'static image::RgbaImage> {
    static BASE: OnceLock<Option<image::RgbaImage>> = OnceLock::new();
    BASE.get_or_init(|| {
        image::load_from_memory(ICON)
            .ok()
            .map(|image| image.into_rgba8())
    })
    .as_ref()
}

fn tray_icon(image: image::RgbaImage) -> Option<Icon> {
    let (width, height) = image.dimensions();
    Icon::from_rgba(image.into_raw(), width, height).ok()
}

/// Renders the tray icon RGBA image at `size x size` pixels, painting the unread
/// badge when `unread > 0`.
fn render_tray_image(unread: u32, size: u32) -> Option<image::RgbaImage> {
    let base = base_icon()?;
    let size = size.clamp(MIN_ICON_SIZE, MAX_ICON_SIZE);
    let mut image = if base.width() == size && base.height() == size {
        base.clone()
    } else {
        image::imageops::resize(base, size, size, image::imageops::FilterType::Lanczos3)
    };
    if unread > 0 {
        paint_badge(&mut image, unread);
    }
    Some(image)
}

/// The icon with (or without) an unread badge at the given pixel size.
fn render_tray_icon(unread: u32, size: u32) -> Option<Icon> {
    render_tray_image(unread, size).and_then(tray_icon)
}

/// Private font rasterizer for tray badge numerals, using the bundled SemiBold font.
fn badge_fonts() -> &'static Mutex<Fonts> {
    static FONTS: OnceLock<Mutex<Fonts>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let mut definitions = FontDefinitions::empty();
        definitions.font_data.insert(
            "rustgram-tray-badge".to_owned(),
            FontData::from_static(BADGE_FONT).into(),
        );
        definitions
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .push("rustgram-tray-badge".to_owned());
        let options = egui::epaint::TextOptions {
            max_texture_side: 1024,
            ..Default::default()
        };
        Mutex::new(Fonts::new(options, definitions))
    })
}

struct AlphaMask {
    width: u32,
    height: u32,
    alpha: Vec<u8>,
}

/// Rasterize `text` at `font_px` into a tight ink-cropped alpha mask.
fn rasterize_badge_text(text: &str, font_px: f32) -> Option<AlphaMask> {
    let mut fonts = badge_fonts().lock().ok()?;
    let job = LayoutJob::simple_singleline(
        text.to_owned(),
        FontId::proportional(font_px),
        Color32::WHITE,
    );
    let galley = fonts.layout_uncached(1.0, Arc::new(job));
    let row = galley.rows.first()?;
    let atlas = fonts.texture_atlas().image();
    let atlas_w = atlas.size[0];
    let atlas_h = atlas.size[1];

    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;

    for glyph in &row.glyphs {
        let uv = glyph.uv_rect;
        if uv.is_nothing() {
            continue;
        }
        let gx = (glyph.pos.x + uv.offset.x).round() as i32;
        let gy = (glyph.pos.y + uv.offset.y).round() as i32;
        let u0 = usize::from(uv.min[0]).min(atlas_w);
        let v0 = usize::from(uv.min[1]).min(atlas_h);
        let u1 = usize::from(uv.max[0]).min(atlas_w);
        let v1 = usize::from(uv.max[1]).min(atlas_h);
        for v in v0..v1 {
            let row_offset = v * atlas_w;
            for u in u0..u1 {
                if atlas.pixels[row_offset + u].a() > 0 {
                    let px = gx + (u - u0) as i32;
                    let py = gy + (v - v0) as i32;
                    min_x = min_x.min(px);
                    min_y = min_y.min(py);
                    max_x = max_x.max(px + 1);
                    max_y = max_y.max(py + 1);
                }
            }
        }
    }

    if min_x >= max_x || min_y >= max_y {
        return None;
    }

    let width = (max_x - min_x) as u32;
    let height = (max_y - min_y) as u32;
    let mut alpha = vec![0u8; (width * height) as usize];

    for glyph in &row.glyphs {
        let uv = glyph.uv_rect;
        if uv.is_nothing() {
            continue;
        }
        let gx = (glyph.pos.x + uv.offset.x).round() as i32;
        let gy = (glyph.pos.y + uv.offset.y).round() as i32;
        let u0 = usize::from(uv.min[0]).min(atlas_w);
        let v0 = usize::from(uv.min[1]).min(atlas_h);
        let u1 = usize::from(uv.max[0]).min(atlas_w);
        let v1 = usize::from(uv.max[1]).min(atlas_h);
        for v in v0..v1 {
            let row_offset = v * atlas_w;
            for u in u0..u1 {
                let src = atlas.pixels[row_offset + u].a();
                if src == 0 {
                    continue;
                }
                let px = gx + (u - u0) as i32 - min_x;
                let py = gy + (v - v0) as i32 - min_y;
                if px >= 0 && py >= 0 && (px as u32) < width && (py as u32) < height {
                    let idx = (py as u32 * width + px as u32) as usize;
                    // Blend overlapping glyph bounds with Porter-Duff over on alpha.
                    let dst = alpha[idx] as u16;
                    let s = src as u16;
                    alpha[idx] = (s + dst * (255 - s) / 255).min(255) as u8;
                }
            }
        }
    }

    Some(AlphaMask {
        width,
        height,
        alpha,
    })
}

/// Soft radial dilation to reinforce SemiBold strokes into crisp bold weight
/// so digits survive aggressive downscaling in compact HiDPI system panels.
fn embolden_mask(mask: AlphaMask, radius: f32) -> AlphaMask {
    if radius <= 0.1 {
        return mask;
    }
    let pad = radius.ceil() as i32;
    let out_w = mask.width + (pad * 2) as u32;
    let out_h = mask.height + (pad * 2) as u32;
    let mut out = vec![0u8; (out_w * out_h) as usize];

    let mut kernel = Vec::new();
    for dy in -pad..=pad {
        for dx in -pad..=pad {
            let dist = ((dx * dx + dy * dy) as f32).sqrt();
            let weight = (radius + 0.5 - dist).clamp(0.0, 1.0);
            if weight > 0.0 {
                kernel.push((dx, dy, weight));
            }
        }
    }

    let src_w = mask.width as i32;
    let src_h = mask.height as i32;
    for oy in 0..out_h as i32 {
        for ox in 0..out_w as i32 {
            let sx_base = ox - pad;
            let sy_base = oy - pad;
            let mut best = 0.0_f32;
            for &(dx, dy, weight) in &kernel {
                let sx = sx_base - dx;
                let sy = sy_base - dy;
                if sx >= 0 && sy >= 0 && sx < src_w && sy < src_h {
                    let a = mask.alpha[(sy * src_w + sx) as usize] as f32;
                    best = best.max(a * weight);
                }
            }
            out[(oy as u32 * out_w + ox as u32) as usize] = best.round().clamp(0.0, 255.0) as u8;
        }
    }

    AlphaMask {
        width: out_w,
        height: out_h,
        alpha: out,
    }
}

/// Build an anti-aliased stadium (circle when width == height, rounded pill otherwise).
fn pill_path(left: f32, top: f32, width: f32, height: f32) -> Option<tiny_skia::Path> {
    let right = left + width;
    let bottom = top + height;
    let radius = (height * 0.5).min(width * 0.5);
    let cy = (top + bottom) * 0.5;
    let k = 0.552_284_8 * radius;
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(left + radius, top);
    if right - radius > left + radius {
        pb.line_to(right - radius, top);
    }
    pb.cubic_to(right - radius + k, top, right, cy - k, right, cy);
    pb.cubic_to(right, cy + k, right - radius + k, bottom, right - radius, bottom);
    if right - radius > left + radius {
        pb.line_to(left + radius, bottom);
    }
    pb.cubic_to(left + radius - k, bottom, left, cy + k, left, cy);
    pb.cubic_to(left, cy - k, left + radius - k, top, left + radius, top);
    pb.close();
    pb.finish()
}

/// Composite a premultiplied `tiny_skia::Pixmap` over a straight-alpha `RgbaImage`.
fn composite_premul_over(dst: &mut image::RgbaImage, src: &tiny_skia::Pixmap) {
    let data = src.data();
    let width = dst.width().min(src.width());
    let height = dst.height().min(src.height());
    let src_w = src.width() as usize;
    for y in 0..height {
        for x in 0..width {
            let idx = (y as usize * src_w + x as usize) * 4;
            let sa = data[idx + 3];
            if sa == 0 {
                continue;
            }
            if sa == 255 {
                dst.put_pixel(x, y, image::Rgba([data[idx], data[idx + 1], data[idx + 2], 255]));
                continue;
            }
            let bg = dst.get_pixel(x, y).0;
            let fa = sa as f32 / 255.0;
            let ba = bg[3] as f32 / 255.0;
            let inv_fa = 1.0 - fa;
            let out_a = fa + ba * inv_fa;
            if out_a <= 0.0 {
                continue;
            }
            let blend = |fp: u8, bc: u8| -> u8 {
                let c = (fp as f32 / 255.0) + (bc as f32 / 255.0) * ba * inv_fa;
                ((c / out_a) * 255.0).round().clamp(0.0, 255.0) as u8
            };
            dst.put_pixel(
                x,
                y,
                image::Rgba([
                    blend(data[idx], bg[0]),
                    blend(data[idx + 1], bg[1]),
                    blend(data[idx + 2], bg[2]),
                    (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
                ]),
            );
        }
    }
}

/// Composite a pure white alpha mask onto a straight-alpha `RgbaImage` at `(left, top)`.
fn composite_white_mask(dst: &mut image::RgbaImage, mask: &AlphaMask, left: i32, top: i32) {
    let dst_w = dst.width() as i32;
    let dst_h = dst.height() as i32;
    for my in 0..mask.height as i32 {
        let dy = top + my;
        if dy < 0 || dy >= dst_h {
            continue;
        }
        for mx in 0..mask.width as i32 {
            let dx = left + mx;
            if dx < 0 || dx >= dst_w {
                continue;
            }
            let a = mask.alpha[(my as u32 * mask.width + mx as u32) as usize];
            if a == 0 {
                continue;
            }
            if a == 255 {
                dst.put_pixel(dx as u32, dy as u32, image::Rgba([255, 255, 255, 255]));
                continue;
            }
            let bg = dst.get_pixel(dx as u32, dy as u32).0;
            let fa = a as f32 / 255.0;
            let ba = bg[3] as f32 / 255.0;
            let inv_fa = 1.0 - fa;
            let out_a = fa + ba * inv_fa;
            if out_a <= 0.0 {
                continue;
            }
            let blend = |bc: u8| -> u8 {
                let c = fa + (bc as f32 / 255.0) * ba * inv_fa;
                ((c / out_a) * 255.0).round().clamp(0.0, 255.0) as u8
            };
            dst.put_pixel(
                dx as u32,
                dy as u32,
                image::Rgba([
                    blend(bg[0]),
                    blend(bg[1]),
                    blend(bg[2]),
                    (out_a * 255.0).round().clamp(0.0, 255.0) as u8,
                ]),
            );
        }
    }
}

/// Paint a high-contrast, display-scaled unread badge over the bottom-right corner
/// of `image`. All dimensions scale proportionally to the image size so the count
/// stays bold and legible at both 1x and HiDPI panel sizes.
fn paint_badge(image: &mut image::RgbaImage, unread: u32) {
    let text = badge_text(unread);
    if text.is_empty() {
        return;
    }
    let width = image.width();
    let height = image.height();
    let size = width.min(height) as f32;
    if size < 16.0 {
        return;
    }

    let margin = (size * 0.02).max(1.0);
    let badge_h = (size * 0.62).clamp(16.0, size - 2.0 * margin);
    let max_badge_w = (size - 2.0 * margin).max(badge_h);
    let h_pad = (size * 0.09).max(3.0);
    let v_pad = (badge_h * 0.14).max(2.0);
    let max_text_w = (max_badge_w - 2.0 * h_pad).max(8.0);
    let max_text_h = (badge_h - 2.0 * v_pad).max(8.0);
    // Proportional font size with a readable floor; scaled down only if multi-digit
    // ink exceeds the pill width.
    let min_font_px = (size * 0.34).max(12.0);
    let target_font_px = (badge_h * 0.96).max(min_font_px);
    let embolden_radius = (size * 0.011).clamp(0.5, 1.6);

    let mut mask = rasterize_badge_text(&text, target_font_px)
        .map(|m| embolden_mask(m, embolden_radius));

    if let Some(ref m) = mask {
        let fit_x = max_text_w / m.width.max(1) as f32;
        let fit_y = max_text_h / m.height.max(1) as f32;
        let shrink = fit_x.min(fit_y);
        if shrink < 1.0 {
            let adjusted_px = (target_font_px * shrink).max(min_font_px);
            let adjusted_radius = (embolden_radius * shrink).clamp(0.4, embolden_radius);
            mask = rasterize_badge_text(&text, adjusted_px)
                .map(|m| embolden_mask(m, adjusted_radius));
        }
    }

    let text_w = mask.as_ref().map_or(0.0, |m| m.width as f32);
    let badge_w = (text_w + 2.0 * h_pad).clamp(badge_h, max_badge_w);
    let badge_left = (width as f32 - margin - badge_w).max(margin);
    let badge_top = (height as f32 - margin - badge_h).max(margin);

    if let Some(mut pixmap) = tiny_skia::Pixmap::new(width, height)
        && let Some(path) = pill_path(badge_left, badge_top, badge_w, badge_h)
    {
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(
            BADGE_BG_RGBA[0],
            BADGE_BG_RGBA[1],
            BADGE_BG_RGBA[2],
            BADGE_BG_RGBA[3],
        );
        paint.anti_alias = true;
        pixmap.fill_path(
            &path,
            &paint,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
        composite_premul_over(image, &pixmap);
    }

    if let Some(mask) = mask {
        let center_x = badge_left + badge_w * 0.5;
        let center_y = badge_top + badge_h * 0.5;
        let text_left = (center_x - mask.width as f32 * 0.5).round() as i32;
        let text_top = (center_y - mask.height as f32 * 0.5).round() as i32;
        composite_white_mask(image, &mask, text_left, text_top);
    }
}

fn mute_label(muted: bool) -> &'static str {
    if muted {
        "Turn On All Notifications"
    } else {
        "Turn Off All Notifications"
    }
}

/// Draw an inert, synthetic representation of the tray menu for screenshots.
pub fn preview(ui: &mut egui::Ui) {
    let background = Color32::from_rgb(15, 25, 36);
    let accent = Color32::from_rgb(103, 193, 245);
    let bounds = ui.max_rect();
    {
        let painter = ui.painter();
        painter.rect_filled(bounds, 0.0, background);
        painter.circle_filled(
            pos2(bounds.left() + 116.0, bounds.top() + 112.0),
            182.0,
            Color32::from_rgb(20, 39, 54),
        );
        painter.circle_stroke(
            pos2(bounds.left() + 116.0, bounds.top() + 112.0),
            182.0,
            Stroke::new(1.0, Color32::from_rgb(32, 58, 76)),
        );
        painter.text(
            pos2(bounds.left() + 72.0, bounds.top() + 72.0),
            Align2::LEFT_CENTER,
            "RUSTGRAM",
            FontId::proportional(13.0),
            accent,
        );
        painter.text(
            pos2(bounds.left() + 72.0, bounds.top() + 132.0),
            Align2::LEFT_CENTER,
            "System tray",
            FontId::proportional(32.0),
            Color32::from_rgb(236, 242, 247),
        );
        painter.text(
            pos2(bounds.left() + 72.0, bounds.top() + 174.0),
            Align2::LEFT_CENTER,
            "Keep Rustgram available while the window is hidden.",
            FontId::proportional(15.0),
            Color32::from_rgb(151, 171, 188),
        );
        painter.line_segment(
            [
                pos2(bounds.left() + 72.0, bounds.bottom() - 70.0),
                pos2(bounds.left() + 240.0, bounds.bottom() - 70.0),
            ],
            Stroke::new(1.0, Color32::from_rgb(42, 59, 73)),
        );
        painter.text(
            pos2(bounds.left() + 72.0, bounds.bottom() - 44.0),
            Align2::LEFT_CENTER,
            "CONNECTED MODE  ·  MENU PREVIEW",
            FontId::proportional(11.0),
            Color32::from_rgb(132, 153, 170),
        );
    }

    let ctx = ui.ctx().clone();
    egui::Area::new(egui::Id::unique("tray-menu-preview"))
        .anchor(Align2::RIGHT_BOTTOM, vec2(-44.0, -38.0))
        .interactable(false)
        .show(&ctx, |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgb(29, 40, 52))
                .stroke(Stroke::new(1.0, Color32::from_rgb(59, 76, 91)))
                .corner_radius(12.0)
                .inner_margin(12.0)
                .show(ui, |ui| {
                    ui.set_min_width(304.0);
                    ui.horizontal(|ui| {
                        egui::Frame::new()
                            .fill(Color32::from_rgb(38, 110, 149))
                            .corner_radius(7.0)
                            .inner_margin(6.0)
                            .show(ui, |ui| {
                                ui.label(egui::RichText::new("O").strong().color(Color32::WHITE));
                            });
                        ui.vertical(|ui| {
                            ui.label(
                                egui::RichText::new("Rustgram")
                                    .strong()
                                    .color(Color32::from_rgb(232, 239, 245)),
                            );
                            ui.label(
                                egui::RichText::new("SYSTEM TRAY")
                                    .small()
                                    .color(Color32::from_rgb(132, 153, 170)),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(egui::RichText::new("PREVIEW").small().color(accent));
                        });
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    preview_row(ui, "↗", "Open Rustgram", accent);
                    preview_row(
                        ui,
                        "◖",
                        mute_label(crate::notifications::mute_all()),
                        accent,
                    );
                    preview_row(ui, "✓", "Mark All Read", accent);
                    preview_row(ui, "▣", "Lock", accent);
                    ui.add_space(4.0);
                    ui.separator();
                    preview_row(ui, "×", "Quit", accent);
                    ui.add_space(5.0);
                    ui.separator();
                    badge_preview_row(ui, 3);
                    ui.add_space(5.0);
                    ui.label(
                        egui::RichText::new("Preview only · actions are disabled")
                            .small()
                            .color(Color32::from_rgb(132, 153, 170)),
                    );
                });
        });
}

fn preview_row(ui: &mut egui::Ui, icon: &str, label: &str, accent: Color32) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 34.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, Color32::from_rgb(34, 47, 60));
    painter.text(
        pos2(rect.left() + 21.0, rect.center().y),
        Align2::CENTER_CENTER,
        icon,
        FontId::proportional(16.0),
        accent,
    );
    painter.text(
        pos2(rect.left() + 43.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(14.0),
        Color32::from_rgb(224, 232, 239),
    );
}

/// What the icon looks like with unread chats: the badge and its tooltip.
fn badge_preview_row(ui: &mut egui::Ui, unread: u32) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 30.0), egui::Sense::hover());
    let painter = ui.painter();
    let center = pos2(rect.left() + 21.0, rect.center().y);
    painter.circle_filled(center, 13.0, BADGE_BG_COLOR);
    painter.text(
        center,
        Align2::CENTER_CENTER,
        badge_text(unread),
        FontId::proportional(12.0),
        Color32::WHITE,
    );
    painter.text(
        pos2(rect.left() + 43.0, rect.center().y),
        Align2::LEFT_CENTER,
        format!("{} não lidas · tooltip: {}", unread, tooltip_text(unread)),
        FontId::proportional(12.0),
        Color32::from_rgb(224, 232, 239),
    );
}

struct SystemTray {
    icon: TrayIcon,
    mute: MenuItem,
    muted: bool,
    shown: u32,
    shown_size: u32,
}

impl SystemTray {
    fn new() -> Option<Self> {
        let initial_unread = unread();
        let initial_size = icon_size_for_scale(display_scale());
        let initial_icon = render_tray_icon(initial_unread, initial_size)?;
        let muted = crate::notifications::mute_all();
        let open = MenuItem::with_id("open", "Open Rustgram", true, None);
        let mute = MenuItem::with_id("mute", mute_label(muted), true, None);
        let mark_all_read = MenuItem::with_id("markall", "Mark All Read", true, None);
        let lock = MenuItem::with_id("lock", "Lock", true, None);
        let quit = MenuItem::with_id("quit", "Quit", true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &open,
            &mute,
            &mark_all_read,
            &lock,
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .ok()?;
        let mut builder = TrayIconBuilder::new()
            .with_icon(initial_icon)
            .with_tooltip(tooltip_text(initial_unread))
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false);
        if initial_unread > 0 {
            builder = builder.with_title(initial_unread.to_string());
        }
        let icon = builder.build().ok()?;
        Some(Self {
            icon,
            mute,
            muted,
            shown: initial_unread,
            shown_size: initial_size,
        })
    }

    fn sync(&mut self) {
        let muted = crate::notifications::mute_all();
        if muted != self.muted {
            self.muted = muted;
            self.mute.set_text(mute_label(muted));
        }
        let unread = unread();
        let size = icon_size_for_scale(display_scale());
        let unread_changed = unread != self.shown;
        let size_changed = size != self.shown_size;
        if unread_changed || size_changed {
            self.shown = unread;
            self.shown_size = size;
            if unread_changed {
                let _ = self.icon.set_tooltip(Some(tooltip_text(unread)));
                // The label shows the count on panels that render one; Linux
                // AppIndicator ignores tooltips entirely.
                self.icon
                    .set_title((unread > 0).then(|| unread.to_string()));
            }
            if let Some(icon) = render_tray_icon(unread, size) {
                let _ = self.icon.set_icon(Some(icon));
            }
        }
    }
}

pub struct Controller {
    available: bool,
    actions: Receiver<Action>,
    ctx: egui::Context,
    #[cfg(not(target_os = "linux"))]
    tray: Option<SystemTray>,
}

impl Controller {
    /// Create the tray after eframe's native event loop has started.
    pub fn new(ctx: &egui::Context) -> Self {
        set_display_scale(context_display_scale(ctx));
        let (sender, actions) = mpsc::channel();

        #[cfg(target_os = "linux")]
        let available = {
            let (ready_tx, ready_rx) = mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("egui-tray".into())
                .stack_size(2 * 1024 * 1024)
                .spawn(move || {
                    if gtk::init().is_err() {
                        let _ = ready_tx.send(false);
                        return;
                    }
                    let Some(mut tray) = SystemTray::new() else {
                        let _ = ready_tx.send(false);
                        return;
                    };
                    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
                    let _ = TRAY_WAKE.set(tx);
                    gtk::glib::MainContext::default().spawn_local(async move {
                        tray.sync();
                        while rx.recv().await.is_some() {
                            tray.sync();
                        }
                    });
                    let _ = ready_tx.send(true);
                    gtk::main();
                });
            spawned.is_ok()
                && ready_rx
                    .recv_timeout(Duration::from_secs(3))
                    .unwrap_or(false)
        };

        #[cfg(not(target_os = "linux"))]
        let tray = SystemTray::new();
        #[cfg(not(target_os = "linux"))]
        let available = tray.is_some();

        if available {
            install_event_handlers(ctx.clone(), sender);
        }

        Self {
            available,
            actions,
            ctx: ctx.clone(),
            #[cfg(not(target_os = "linux"))]
            tray,
        }
    }

    pub fn available(&self) -> bool {
        self.available
    }

    /// Drain actions delivered by tray-icon's event handlers, keep the monitor
    /// scale factor synced for dynamic tray regeneration, and keep the current
    /// notification label visible in the menu.
    pub fn drain(&mut self) -> Vec<Action> {
        set_display_scale(context_display_scale(&self.ctx));
        #[cfg(not(target_os = "linux"))]
        if let Some(tray) = &mut self.tray {
            tray.sync();
        }
        self.actions.try_iter().collect()
    }
}

fn install_event_handlers(ctx: egui::Context, sender: Sender<Action>) {
    let menu_sender = sender.clone();
    let menu_ctx = ctx.clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let action = match event.id.as_ref() {
            "open" => Some(Action::Open),
            "mute" => Some(Action::ToggleNotifications),
            "markall" => Some(Action::MarkAllRead),
            "lock" => Some(Action::Lock),
            "quit" => Some(Action::Quit),
            _ => None,
        };
        if let Some(action) = action {
            let _ = menu_sender.send(action);
            menu_ctx.request_repaint();
        }
    }));
    TrayIconEvent::set_event_handler(Some(move |event| {
        if matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        ) {
            let _ = sender.send(Action::Open);
            ctx.request_repaint();
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_follows_unread() {
        assert_eq!(tooltip_text(0), "Rustgram");
        assert_eq!(tooltip_text(1), "Rustgram — 1 não lida");
        assert_eq!(tooltip_text(3), "Rustgram — 3 não lidas");
        assert_eq!(tooltip_text(120), "Rustgram — 120 não lidas");
    }

    #[test]
    fn badge_text_formats_counts_through_thousands() {
        assert_eq!(badge_text(0), "");
        assert_eq!(badge_text(1), "1");
        assert_eq!(badge_text(10), "10");
        assert_eq!(badge_text(99), "99");
        assert_eq!(badge_text(100), "100");
        assert_eq!(badge_text(999), "999");
        assert_eq!(badge_text(1000), "1k+");
        assert_eq!(badge_text(4250), "1k+");
    }

    #[test]
    fn icon_size_tracks_display_scale() {
        assert_eq!(icon_size_for_scale(1.0), 64);
        assert_eq!(icon_size_for_scale(1.25), 80);
        assert_eq!(icon_size_for_scale(1.6), 102);
        assert_eq!(icon_size_for_scale(2.0), 128);
        assert_eq!(icon_size_for_scale(3.0), 192);
        assert_eq!(icon_size_for_scale(4.0), 256);
        assert_eq!(icon_size_for_scale(0.0), 64);
        assert_eq!(icon_size_for_scale(-2.0), 64);
        assert_eq!(icon_size_for_scale(f32::NAN), 64);
        assert_eq!(icon_size_for_scale(10.0), 256);
    }

    #[test]
    fn unread_round_trips_to_the_tray_thread() {
        set_unread(12);
        assert_eq!(unread(), 12);
        set_unread(u64::MAX);
        assert_eq!(unread(), u32::MAX);
        set_unread(0);
        assert_eq!(unread(), 0);
    }

    #[test]
    fn display_scale_round_trips_to_the_tray_thread() {
        set_display_scale(1.6);
        assert!((display_scale() - 1.6).abs() < 1e-6);
        set_display_scale(2.0);
        assert!((display_scale() - 2.0).abs() < 1e-6);
        set_display_scale(f32::NAN);
        assert!((display_scale() - 1.0).abs() < 1e-6);
        set_display_scale(1.0);
    }

    #[test]
    fn badge_paints_scaled_high_contrast_counts() {
        let Some(_) = base_icon() else {
            return;
        };

        let size_1x = icon_size_for_scale(1.0);
        let size_hidpi = icon_size_for_scale(1.6);
        assert_eq!(size_1x, 64);
        assert_eq!(size_hidpi, 102);

        // Plain icon has no badge pixels and matches the scaled size.
        let plain = render_tray_image(0, size_hidpi).expect("plain icon renders");
        assert_eq!(plain.dimensions(), (size_hidpi, size_hidpi));
        assert!(!plain.pixels().any(|p| p.0 == BADGE_BG_RGBA));

        // Verify 1, 10, 100, and 1000+ unread counts at both 1.0x and 1.6x.
        for scale in [1.0_f32, 1.6_f32] {
            let size = icon_size_for_scale(scale);
            for count in [1_u32, 10, 100, 1000] {
                let image = render_tray_image(count, size).expect("badged icon renders");
                assert_eq!(image.dimensions(), (size, size));

                let mut red_pixels = 0_usize;
                let mut white_min_y = size;
                let mut white_max_y = 0_u32;
                let badge_region_top = size / 3;
                for y in badge_region_top..size {
                    for x in 0..size {
                        let px = image.get_pixel(x, y).0;
                        if px == BADGE_BG_RGBA {
                            red_pixels += 1;
                        }
                        if px == [255, 255, 255, 255] {
                            // Only count pure-white glyph pixels surrounded by the badge area.
                            let near_badge = (x.saturating_sub(4)..=(x + 4).min(size - 1))
                                .any(|nx| image.get_pixel(nx, y).0 == BADGE_BG_RGBA);
                            if near_badge {
                                white_min_y = white_min_y.min(y);
                                white_max_y = white_max_y.max(y);
                            }
                        }
                    }
                }
                assert!(
                    red_pixels > (size as usize * size as usize) / 8,
                    "badge background should be prominent for count={count} at size={size}, got {red_pixels}"
                );
                assert!(
                    white_max_y > white_min_y,
                    "white glyph pixels should render for count={count} at size={size}"
                );
                let ink_h = white_max_y - white_min_y + 1;
                assert!(
                    ink_h as f32 >= size as f32 * 0.25,
                    "glyph height {ink_h}px should be at least 25% of icon {size}px for count={count}"
                );
                assert!(render_tray_icon(count, size).is_some());
            }
        }
    }
}

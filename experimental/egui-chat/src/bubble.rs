use std::sync::Arc;

use chrono::{Local, NaiveDate};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, Galley, Pos2, Rect, Shape, Stroke, TextFormat,
    TextureHandle, Ui, pos2, text::CCursor, text::LayoutJob, vec2,
};
use rustgram_core::store::chats::{self, DialogRow, InlineButton, MessageRow, SpecialMediaDetails};

use crate::appearance;
use crate::theme::{self, Theme};
use crate::rich_text::{self, EmojiSpan, LinkSpan};
use crate::visual_v2::{WebV2Metrics, v2_chat_column_rect};
use crate::{appearance::Icon, icons};

pub const UNREAD_DIVIDER_HEIGHT: f32 = 32.0;
/// Space between the divider and the first unread message.
const UNREAD_DIVIDER_GAP: f32 = 8.0;

/// Visual v2 (Telegram Web K) bubble drop shadow `rgba(16, 35, 47, 0.15)`.
const V2_BUBBLE_SHADOW_RGB: (u8, u8, u8) = (16, 16, 16);
const V2_BUBBLE_SHADOW_ALPHA: u8 = 156;
const V2_BUBBLE_SHADOW_OFFSET_Y: f32 = 1.0;
const V2_BUBBLE_SHADOW_SPREAD: f32 = 2.0;

/// Visual v2 (Telegram Web K) reply quote box & date pill geometry.
const V2_REPLY_RADIUS: u8 = 4;
const V2_REPLY_BAR_WIDTH: f32 = 2.0;
const V2_DATE_PILL_PAD_X: f32 = 10.0;
const V2_DATE_PILL_PAD_Y: f32 = 4.5;
const V2_DATE_PILL_CENTER_Y: f32 = 25.0;
const V2_DATE_PILL_SLOT_HEIGHT: f32 = 50.0;
const V1_DATE_PILL_CENTER_Y: f32 = 22.0;
const V1_DATE_PILL_SLOT_HEIGHT: f32 = 44.0;
/// Narrowest quote still painted beside a bare sticker, as in tdesktop
/// (half its minimum message width plus padding); below it they stack.
const STICKER_SIDE_REPLY_MIN_W: f32 = 90.0;
const SIDE_REPLY_GAP: f32 = 6.0;

/// Returns the centered chat bubble column (`max-width: 696px`) when Visual v2 is active,
/// or the full `history` rect untouched in Classic v1.
pub fn bubble_column_rect(history: Rect, visual_v2: bool, theme: Theme) -> Rect {
    if visual_v2 {
        v2_chat_column_rect(history, &WebV2Metrics::from_theme(&theme))
    } else {
        history
    }
}

/// Active horizontal width available to the history bubble column for bubble width sizing.
pub fn history_column_width(available_width: f32, visual_v2: bool, theme: Theme) -> f32 {
    if visual_v2 {
        let v2 = WebV2Metrics::from_theme(&theme);
        (available_width - 2.0 * v2.page_padding)
            .max(0.0)
            .min(v2.chat_max_width)
    } else {
        available_width
    }
}

/// Vertical center offset from the top of the history viewport for the sticky / inline date pill.
pub fn date_pill_center_offset(visual_v2: bool) -> f32 {
    if visual_v2 {
        V2_DATE_PILL_CENTER_Y
    } else {
        V1_DATE_PILL_CENTER_Y
    }
}

/// Computes the bubble's four corner radii for Visual v2 (Web K: `15px` large, `5px` grouped,
/// `0px` on the tail corner when a curved Web K tail is drawn) vs Classic v1 (`16px` / `6px`).
/// Caption-less albums lose the bubble frame in Visual v2 only.
fn album_frameless(is_v2: bool, caption_free: bool) -> bool {
    is_v2 && caption_free
}

fn album_caption_index(rows: &[MessageRow], start: usize, end: usize) -> usize {
    (start..end)
        .find(|index| !rows[*index].text.is_empty())
        .unwrap_or(start)
}

fn bubble_corners(
    left_aligned: bool,
    attached_top: bool,
    tail: bool,
    standalone_media: bool,
    visual_v2: bool,
    theme: Theme,
) -> CornerRadius {
    if visual_v2 {
        let v2 = WebV2Metrics::from_theme(&theme);
        let r_lg = v2.bubble_radius_large.round() as u8;
        let r_sm = v2.bubble_radius_small.round() as u8;
        // Web A: no SVG tail, the tail corner is just the small radius.
        let _ = (tail, standalone_media);
        let bottom_side = r_sm;
        if left_aligned {
            CornerRadius {
                nw: if attached_top { r_sm } else { r_lg },
                ne: r_lg,
                sw: bottom_side,
                se: r_lg,
            }
        } else {
            CornerRadius {
                nw: r_lg,
                ne: if attached_top { r_sm } else { r_lg },
                sw: r_lg,
                se: bottom_side,
            }
        }
    } else {
        let r_lg = theme.metrics.bubble_radius_large.round() as u8;
        let r_sm = theme.metrics.bubble_radius_small.round() as u8;
        let corners = if left_aligned {
            CornerRadius {
                nw: if attached_top { r_sm } else { r_lg },
                ne: r_lg,
                sw: r_sm,
                se: r_lg,
            }
        } else {
            CornerRadius {
                nw: r_lg,
                ne: if attached_top { r_sm } else { r_lg },
                sw: r_lg,
                se: r_sm,
            }
        };
        // Non-grouped standalone bubble uses full large radius on non-tail bottom corner too.
        if !attached_top && tail {
            if left_aligned {
                CornerRadius { nw: r_lg, ne: r_lg, sw: r_sm, se: r_lg }
            } else {
                CornerRadius { nw: r_lg, ne: r_lg, sw: r_lg, se: r_sm }
            }
        } else {
            corners
        }
    }
}

const FORWARD_PREFIX: &str = "Encaminhada de ";
/// Side of the original author's photo in the "Encaminhada de" line.
const FORWARD_AVATAR: f32 = 18.0;

fn sender_avatar_size(visual_v2: bool, theme: Theme) -> f32 {
    if visual_v2 {
        WebV2Metrics::from_theme(&theme).avatar_bubble
    } else {
        theme.metrics.chat_avatar
    }
}

fn bubble_horizontal_x(
    column: Rect,
    bubble_width: f32,
    left_aligned: bool,
    group: bool,
    visual_v2: bool,
    theme: Theme,
) -> f32 {
    let avatar_size = sender_avatar_size(visual_v2, theme);
    let (avatar_space, edge_inset) = if visual_v2 {
        (if group { avatar_size + 20.0 } else { 12.0 }, 12.0)
    } else {
        (if group { avatar_size + 22.0 } else { 14.0 }, 14.0)
    };
    if left_aligned {
        column.left() + avatar_space
    } else {
        (column.right() - bubble_width - edge_inset).max(column.left() + edge_inset)
    }
}

fn sender_avatar_rect(
    column: Rect,
    bubble_bottom: f32,
    left_aligned: bool,
    visual_v2: bool,
    theme: Theme,
) -> Rect {
    let size = sender_avatar_size(visual_v2, theme);
    let av_r = size * 0.5;
    let left_inset = if visual_v2 { 10.0 } else { 12.0 };
    let x = if left_aligned {
        column.left() + left_inset + av_r
    } else {
        column.right() - left_inset - av_r
    };
    let center = pos2(x, bubble_bottom - av_r);
    Rect::from_center_size(center, vec2(size, size))
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ReplyBoxStyle {
    radius: u8,
    bar_width: f32,
    bar_radius: CornerRadius,
    bg: Color32,
    bar_color: Color32,
    text_color: Color32,
}

fn reply_box_style(
    outgoing: bool,
    reply_color: Color32,
    visual_v2: bool,
    colors: theme::Palette,
) -> ReplyBoxStyle {
    let bg = if outgoing { colors.reply_out_bg } else { colors.reply_in_bg };
    if visual_v2 {
        ReplyBoxStyle {
            radius: V2_REPLY_RADIUS,
            bar_width: V2_REPLY_BAR_WIDTH,
            bar_radius: CornerRadius {
                nw: V2_REPLY_RADIUS,
                sw: V2_REPLY_RADIUS,
                ne: 0,
                se: 0,
            },
            bg,
            bar_color: reply_color,
            text_color: if outgoing {
                colors.history_text_out_fg
            } else {
                colors.history_text_in_fg
            },
        }
    } else {
        ReplyBoxStyle {
            radius: 5,
            bar_width: 2.5,
            bar_radius: CornerRadius::same(2),
            bg,
            bar_color: reply_color,
            text_color: colors.window_fg,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct DatePillGeometry {
    size: egui::Vec2,
    radius: u8,
    bg: Color32,
    fg: Color32,
}

fn date_pill_geometry(
    text_size: egui::Vec2,
    visual_v2: bool,
    theme: Theme,
) -> DatePillGeometry {
    if visual_v2 {
        let v2 = WebV2Metrics::from_theme(&theme);
        DatePillGeometry {
            size: vec2(
                text_size.x + V2_DATE_PILL_PAD_X * 2.0,
                (text_size.y + V2_DATE_PILL_PAD_Y * 2.0).max(v2.date_pill_height),
            ),
            radius: v2.date_pill_radius.round() as u8,
            bg: theme.colors.msg_service_bg,
            fg: theme.colors.window_fg_active,
        }
    } else {
        DatePillGeometry {
            size: vec2((text_size.x + 22.0).max(60.0), 23.0),
            radius: 12,
            bg: theme.colors.msg_service_bg,
            fg: theme.colors.window_fg_active,
        }
    }
}

/// Dark pill over the bottom-right corner of `area` (Web A: 20 px high, 7 px
/// side padding, 6 px from the corner) wide enough for the whole meta.
fn media_time_pill_rect(area: Rect, meta: egui::Vec2, ticks_w: f32, views_w: f32, comments_w: f32) -> Rect {
    let size = vec2(meta.x + ticks_w + views_w + comments_w + 14.0, (meta.y + 5.0).max(20.0));
    Rect::from_min_size(area.right_bottom() - size - vec2(6.0, 6.0), size)
}

fn sticker_size(row: &MessageRow, limit: f32) -> egui::Vec2 {
    let side = limit.min(220.0);
    if row.image_w > 0 && row.image_h > 0 {
        let size = vec2(row.image_w as f32, row.image_h as f32);
        return size * (side / size.x.max(size.y));
    }
    vec2(side, side)
}

/// Stickers and round videos sit on the wallpaper, never inside a bubble.
fn transparent_media(row: &MessageRow) -> bool {
    row.text.is_empty() && (row.kind == "sticker"
        || (row.kind == "round" && (row.playable || (row.image_w > 0 && row.image_h > 0))))
}

/// Width kept for the bare media itself, gap to the quote included.
fn bare_media_reserve(row: &MessageRow, limit: f32) -> f32 {
    SIDE_REPLY_GAP
        + if row.kind == "round" { ROUND_VIDEO_SIDE } else { sticker_size(row, limit).x }
}

/// Reserve the transparent sticker canvas at one side and leave room for
/// auxiliary content such as a reply quote, sender name, or reactions.
fn v1_bare_sticker_width(content_width: f32, reserve: f32, limit: f32) -> f32 {
    (content_width + reserve).min(limit).ceil()
}

fn v1_bare_sticker_height(sender: f32, reply: f32, media: f32, reactions: f32) -> f32 {
    sender
        + reply
        + if reply > 0.0 { 10.0 } else { 0.0 }
        + media
        + if media > 0.0 { 4.0 } else { 0.0 }
        + reactions
}

fn v1_sticker_reply_text_width(
    quote_width: f32,
    has_thumb: bool,
    sticker_thumb: bool,
) -> (f32, bool) {
    let with_thumb = (quote_width - 16.0 - if has_thumb { 48.0 } else { 0.0 }).max(40.0);
    if sticker_thumb && with_thumb < 72.0 {
        ((quote_width - 16.0).max(40.0), false)
    } else {
        (with_thumb, has_thumb)
    }
}

fn reaction_layout(reactions: &[(String, String, f32, bool)], available_width: f32) -> (usize, f32) {
    let mut x = 0.0;
    let mut rows = 1usize;
    for (_, _, width, _) in reactions {
        if x > 0.0 && x + width > available_width {
            rows += 1;
            x = *width + 5.0;
        } else {
            x += *width + 5.0;
        }
    }
    (rows, (x - 5.0).max(0.0))
}

/// Width reserved for the Web A tick icon (16.5 px double check) plus its gap.
const V2_TICKS_W: f32 = 19.0;

fn media_time_overlay_bg(visual_v2: bool, colors: theme::Palette) -> Color32 {
    if visual_v2 {
        colors.msg_date_img_bg
    } else {
        Color32::from_rgba_unmultiplied(0, 0, 0, 128)
    }
}

/// Full-row selection highlight band spanning the entire history viewport width behind a
/// selected bubble in Visual v2 (`rgba(46, 155, 224, 0.30)` in Night).
fn v2_selection_row_rect(history: Rect, bubble: Rect, buttons_height: f32) -> Rect {
    Rect::from_min_max(
        pos2(history.left(), bubble.top() - 2.0),
        pos2(history.right(), bubble.bottom() + buttons_height + 2.0),
    )
}

/// Samples the smooth concave Telegram Web K bubble tail curve anchored flush with the `0px`
/// bottom corner of `rect` (`right == true` for outgoing, `false` for incoming).
fn v2_bubble_tail_points(rect: Rect, right: bool) -> Vec<Pos2> {
    let dir = if right { 1.0 } else { -1.0 };
    let edge = if right { rect.right() } else { rect.left() };
    let bottom = rect.bottom();
    let pt = |dx: f32, dy: f32| pos2(edge + dir * dx, bottom + dy);

    let p0 = pt(0.0, -17.0);
    let p1 = pt(0.25, -9.2);
    let p2 = pt(3.2, -3.0);
    let p3 = pt(8.8, -1.1);

    const STEPS: usize = 12;
    let mut curve = Vec::with_capacity(STEPS + 4);
    for i in 0..=STEPS {
        let t = i as f32 / STEPS as f32;
        let u = 1.0 - t;
        let x = u * u * u * p0.x
            + 3.0 * u * u * t * p1.x
            + 3.0 * u * t * t * p2.x
            + t * t * t * p3.x;
        let y = u * u * u * p0.y
            + 3.0 * u * u * t * p1.y
            + 3.0 * u * t * t * p2.y
            + t * t * t * p3.y;
        curve.push(pos2(x, y));
    }
    // Softly rounded tip meeting the flat bottom edge.
    curve.push(pt(9.15, -0.55));
    curve.push(pt(8.95, -0.15));
    curve.push(pt(8.35, 0.0));
    curve
}

/// Paints the concave Telegram Web K curved bubble tail as an anti-aliased triangulated mesh.
///
/// The tail region is star-shaped from `origin = (edge - dir, bottom)`, so fanning triangles
/// from `origin` to each sampled Bezier point renders the true concave curve without overlap,
/// plus a 0.5-pixel outer feather strip for crisp edges at any DPI.
#[allow(dead_code)] // Web K curved tail; Web A draws none.
fn paint_v2_bubble_tail(p: &egui::Painter, rect: Rect, right: bool, color: Color32) {
    if color.a() == 0 || !rect.is_positive() {
        return;
    }
    let dir = if right { 1.0 } else { -1.0 };
    let edge = if right { rect.right() } else { rect.left() };
    let bottom = rect.bottom();
    let origin = pos2(edge - dir * 1.0, bottom);
    let curve = v2_bubble_tail_points(rect, right);

    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(origin, color);
    // 1px interior overlap along the bubble side edge prevents any subpixel seam.
    let seam_top = pos2(edge - dir * 1.0, bottom - 17.0);
    mesh.colored_vertex(seam_top, color);
    for &point in &curve {
        mesh.colored_vertex(point, color);
    }

    let first_curve = 1u32;
    let total_perimeter = 1 + curve.len() as u32;
    for idx in first_curve..total_perimeter {
        mesh.add_triangle(0, idx, idx + 1);
    }

    // Soft half-pixel AA feather along the outer concave edge.
    let feather = 0.5 / p.pixels_per_point().max(1.0);
    let curve_start = 2u32;
    let feather_start = mesh.vertices.len() as u32;
    for (i, &point) in curve.iter().enumerate() {
        let prev = if i > 0 { curve[i - 1] } else { point };
        let next = if i + 1 < curve.len() { curve[i + 1] } else { point };
        let tangent = next - prev;
        let normal = if right {
            vec2(tangent.y, -tangent.x)
        } else {
            vec2(-tangent.y, tangent.x)
        };
        let len = normal.length();
        let offset = if len > f32::EPSILON {
            normal * (feather / len)
        } else {
            vec2(0.0, 0.0)
        };
        mesh.colored_vertex(point + offset, Color32::TRANSPARENT);
    }
    for i in 0..curve.len().saturating_sub(1) as u32 {
        let a = curve_start + i;
        let b = curve_start + i + 1;
        let fa = feather_start + i;
        let fb = feather_start + i + 1;
        mesh.add_triangle(a, b, fa);
        mesh.add_triangle(b, fb, fa);
    }

    p.add(Shape::mesh(mesh));
}

/// Paints the subtle Telegram Web K bubble drop shadow (`0 1px 2px rgba(16, 35, 47, 0.15)`).
fn paint_v2_bubble_shadow(
    p: &egui::Painter,
    rect: Rect,
    corners: CornerRadius,
    tail_right: Option<bool>,
) {
    if !rect.is_positive() {
        return;
    }
    let shifted = rect.translate(vec2(0.0, V2_BUBBLE_SHADOW_OFFSET_Y));
    let (r, g, b) = V2_BUBBLE_SHADOW_RGB;
    let base_alpha = f32::from(V2_BUBBLE_SHADOW_ALPHA);
    const STEPS: [(f32, f32); 3] = [(1.0, 0.22), (0.55, 0.34), (0.15, 0.44)];
    for (fraction, weight) in STEPS {
        let expand = V2_BUBBLE_SHADOW_SPREAD * fraction;
        let alpha = (base_alpha * weight).round().clamp(1.0, 255.0) as u8;
        let color = Color32::from_rgba_unmultiplied(r, g, b, alpha);
        let expanded = CornerRadius {
            nw: (f32::from(corners.nw) + expand).round().clamp(0.0, 255.0) as u8,
            ne: (f32::from(corners.ne) + expand).round().clamp(0.0, 255.0) as u8,
            sw: if corners.sw == 0 {
                0
            } else {
                (f32::from(corners.sw) + expand).round().clamp(0.0, 255.0) as u8
            },
            se: if corners.se == 0 {
                0
            } else {
                (f32::from(corners.se) + expand).round().clamp(0.0, 255.0) as u8
            },
        };
        p.rect_filled(shifted.expand(expand), expanded, color);
    }
    let _ = tail_right;
}

/// tdesktop large link preview (classic): the photo sits inside the preview
/// block under the site/title/description lines — bar + gap on its left, a
/// small margin on its right — clamped to a landscape-friendly height band.
/// Web A (v2) keeps the photo above the lines (`PREVIEW_FLOAT_*` sizes its
/// caption allowance).
const PREVIEW_BLOCK_INSET: f32 = 15.0;
const PREVIEW_PHOTO_GAP: f32 = 6.0;
const PREVIEW_MEDIA_MIN_H: f32 = 120.0;
/// Web K caps photo/video media at roughly 420x480 (v2 only).
const V2_MEDIA_MAX_W: f32 = 420.0;
const V2_MEDIA_MAX_H: f32 = 480.0;
const V2_MEDIA_MIN_W: f32 = 120.0;
const V1_MEDIA_MAX_H: f32 = 360.0;

/// Width of a standalone v2 media bubble: fit `ratio` (w/h) in 420x480.
fn v2_media_width(ratio: f32, limit: f32) -> f32 {
    let w = V2_MEDIA_MAX_W.min(V2_MEDIA_MAX_H * ratio);
    w.max(V2_MEDIA_MIN_W).min(limit).floor()
}

/// Fit a classic photo or GIF inside its width and height limits without
/// changing its source aspect ratio.
fn v1_aspect_media_size(ratio: f32, max_width: f32, max_height: f32) -> egui::Vec2 {
    let ratio = if ratio.is_finite() && ratio > 0.0 {
        ratio
    } else {
        16.0 / 9.0
    };
    let width = max_width.min(max_height * ratio).max(0.0);
    vec2(width, width / ratio)
}
/// tdesktop `maxMediaSize` / `minPhotoSize`.
const TD_MAX_MEDIA: f32 = 430.0;
const TD_MIN_PHOTO: f32 = 100.0;

fn media_dims(row: &MessageRow) -> egui::Vec2 {
    if row.image_w > 0 && row.image_h > 0 {
        vec2(row.image_w as f32, row.image_h as f32)
    } else {
        vec2(16.0, 9.0) * 30.0
    }
}

/// Qt-style `DownscaledSize`: shrink (never grow) to fit `max`.
fn downscaled(size: egui::Vec2, max: egui::Vec2) -> egui::Vec2 {
    let scale = (max.x / size.x).min(max.y / size.y).min(1.0);
    size * scale
}

/// tdesktop `Photo`/`Gif::countCurrentSize` width for media in a bubble:
/// the scaled thumbnail, widened to the caption/name, capped at the limit.
fn tdesktop_bubble_media_width(row: &MessageRow, limit: f32, textual: f32) -> f32 {
    let max = limit.min(TD_MAX_MEDIA);
    let scaled = downscaled(media_dims(row), vec2(max, TD_MAX_MEDIA));
    scaled.x.max(TD_MIN_PHOTO.min(max)).max(textual.min(TD_MAX_MEDIA)).min(limit).ceil()
}

/// Height for media spanning `width`, with tdesktop's
/// `adjustHeightForLessCrop` (up to 4/3 taller to crop less).
fn tdesktop_bubble_media_height(row: &MessageRow, width: f32) -> f32 {
    let dims = media_dims(row);
    let scaled = downscaled(dims, vec2(width.min(TD_MAX_MEDIA), TD_MAX_MEDIA));
    let height = scaled.y.max(TD_MIN_PHOTO);
    height.max((width * dims.y / dims.x).min(height * 4.0 / 3.0)).round()
}

const PREVIEW_MEDIA_MAX_H: f32 = 480.0;
const PREVIEW_FLOAT_PAD_Y: f32 = 4.0;
/// Gap between the photo top edge and the floating caption box.
const PREVIEW_FLOAT_MARGIN: f32 = 4.0;

#[derive(Clone)]
pub struct Bubble {
    pub width: f32,
    pub height: f32,
    service_icon: Option<Icon>,
    pub buttons_height: f32,
    service: Option<Arc<Galley>>,
    forward: Option<Arc<Galley>>,
    sender: Option<Arc<Galley>>,
    rank: Option<Arc<Galley>>,
    rank_color: Color32,
    reply_name: Option<Arc<Galley>>,
    reply_text: Option<Arc<Galley>>,
    reply_color: Color32,
    reply_thumb_sticker: bool,
    sticker_reply_stacked: bool,
    body: Option<Arc<Galley>>,
    document_card: Option<DocumentCard>,
    special_media_card: Option<SpecialMediaCard>,
    reply_thumb: bool,
    poll_card: Option<PollCard>,
    pub links: Vec<LinkSpan>,
    marks: Vec<(usize, usize, &'static str)>,
    /// Custom-emoji entities in the body: job byte ranges of the alt glyphs
    /// and the document each animates (`paint` swaps textures over them).
    emoji: Vec<EmojiSpan>,
    /// Job byte ranges of search matches in the body, with the active flag.
    search_marks: Vec<(usize, usize, bool)>,
    spoiler_hidden: bool,
    pub has_spoiler: bool,
    preview: Vec<Arc<Galley>>,
    /// tdesktop's large layout: the preview carries a picture, so the media
    /// fills the block and the message text floats over its top edge.
    preview_large: bool,
    comments: Option<Arc<Galley>>,
    /// Channel-post view counter text, laid out next to the eye glyph in the
    /// meta line (tdesktop's views count).
    views: Option<Arc<Galley>>,
    voice_message: Option<VoiceMessage>,
    reactions: Vec<(String, String, f32, bool)>, // (emoji, display, pill_width, mine)
    meta: Arc<Galley>,
    pub media: f32,
    media_width: f32,
    standalone_media: bool,
    /// Web A: caption-less single media inside a bubble with a reply/sender
    /// header carries its time as a pill over the media instead of a meta row.
    overlay_time: bool,
    pub day: Option<String>,
    unread_divider: bool,
    attached_top: bool,
    pub tail: bool,
    pub avatar: bool,
    pub left_aligned: bool,
    pub group: bool,
    pub pad_x: f32,
    pub pad_y: f32,
    pub gap_below: f32,
    album: Option<AlbumLayout>,
    hidden: bool,
    visual_v2: bool,
    large_emoji: bool,
}

#[derive(Clone)]
struct AlbumLayout {
    cells: Vec<AlbumCell>,
    caption_index: usize,
    /// Messages beyond the four visible cells; the last cell carries
    /// tdesktop's "+N" overflow tile.
    overflow: Option<usize>,
    overflow_text: Option<Arc<Galley>>,
}

#[derive(Clone)]
struct AlbumCell {
    offset: egui::Vec2,
    size: egui::Vec2,
    corners: CornerRadius,
}

#[derive(Clone)]
pub struct PaintOutput {
    pub bounds: Rect,
    pub media_rect: Option<Rect>,
    pub video_controls_rect: Option<Rect>,
    pub reply_rect: Option<Rect>,
    /// Where the forwarded message's author photo goes, over the initials.
    pub forward_avatar_rect: Option<Rect>,
    /// Screen rect of the "↩ N" replies chip, when present (opens the
    /// discussion group or jumps to the replied-to message).
    pub comments_chip: Option<Rect>,
    pub reactions: Vec<(Rect, String)>,
    pub buttons: Vec<(Rect, InlineButton)>,
    pub body_rect: Option<Rect>,
    pub links: Vec<(Rect, String)>,
    /// Screen rect of the contact card's "Adicionar contato" action.
    pub add_contact_rect: Option<Rect>,
    pub media_cells: Vec<(Rect, i32)>,
    pub audio_play_rect: Option<Rect>,
    pub audio_seek_rect: Option<Rect>,
    pub audio_speed_rect: Option<Rect>,
    /// Previous-track control of the music card (`kind == "audio"` only).
    pub audio_prev_rect: Option<Rect>,
    /// Next-track control of the music card (`kind == "audio"` only).
    pub audio_next_rect: Option<Rect>,
    /// Copy button of each code block, with the code it copies.
    pub copy_code: Vec<(Rect, String)>,
    /// Selection-mode checkbox of the bubble, while a selection is active.
    pub selection_checkbox: Option<Rect>,
    /// Screen rect of the failed-send "!" badge; clicking it retries the send.
    pub retry_rect: Option<Rect>,
    /// The poll answer positions to vote, set for the frame the user clicks
    /// an option (an empty list retracts the vote).
    pub poll_vote: Option<Vec<usize>>,
}

#[derive(Clone, Copy, Default)]
pub struct AudioDisplay {
    pub available: bool,
    pub playing: bool,
    pub position: f64,
    pub duration: f64,
    /// Music queue spot while this message is the one playing: the 1-based
    /// position and the queue total. `None` outside the music card.
    pub queue: Option<(usize, usize)>,
}

/// The active in-chat search term, passed to [`Bubble::measure`] so matches
/// inside the body text are highlighted, as in tdesktop.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchHighlight {
    pub query: String,
    /// The message holding the active match, with its occurrence ordinal
    /// within that message; that occurrence gets the stronger highlight.
    pub active: Option<(i32, usize)>,
}

/// Byte ranges of case-insensitive `query` occurrences in `text`, left to
/// right, non-overlapping.
pub fn search_match_ranges(text: &str, query: &str) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    let needle: Vec<char> = query.chars().map(fold_char).collect();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut ranges = Vec::new();
    let mut at = 0;
    'scan: while at + needle.len() <= chars.len() {
        for (offset, fold) in needle.iter().enumerate() {
            if fold_char(chars[at + offset].1) != *fold {
                at += 1;
                continue 'scan;
            }
        }
        let start = chars[at].0;
        let end = chars
            .get(at + needle.len())
            .map_or(text.len(), |&(byte, _)| byte);
        ranges.push((start, end));
        at += needle.len();
    }
    ranges
}

/// Simple case folding: the first character of the lowercase form.
fn fold_char(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

#[derive(Clone)]
struct VoiceMessage {
    duration: i32,
    title: Option<Arc<Galley>>,
    waveform: Vec<u8>,
    classic_voice: bool,
    /// Bytes, shown next to the duration while unplayed, as tdesktop does.
    file_size: i64,
    /// Not listened to yet: tdesktop's dot after the duration.
    media_unread: bool,
}

#[derive(Clone)]
struct DocumentCard {
    file_name: Arc<Galley>,
    details: Arc<Galley>,
    width: f32,
    icon_color: Color32,
    /// Already in ~/Downloads/Rustgram: the circle shows the file glyph and a
    /// click opens it, as tdesktop does after a download.
    saved: bool,
}

/// tdesktop's file circle (`msgFileOutBg`-like blue), white glyph on top.
const DOCUMENT_CIRCLE_BG: Color32 = Color32::from_rgb(0x4C, 0x9C, 0xE2);

/// Where a document lands once downloaded (`Request::DownloadDocument` saves
/// to ~/Downloads/Rustgram); `Some` only when that file exists with the
/// message's size, so a same-named stranger does not count.
pub(crate) fn saved_document_path(file_name: &str, size: i64) -> Option<std::path::PathBuf> {
    if file_name.is_empty() {
        return None;
    }
    let path = dirs::download_dir()?.join("Rustgram").join(file_name);
    let len = std::fs::metadata(&path).ok()?.len();
    (size <= 0 || len == size as u64).then_some(path)
}

impl DocumentCard {
    const HEIGHT: f32 = 48.0;

    fn measure(ui: &Ui, row: &MessageRow, width: f32, theme: Theme) -> Self {
        let file_name = if row.file_name.is_empty() {
            "Arquivo"
        } else {
            row.file_name.as_str()
        };
        let extension = std::path::Path::new(file_name)
            .extension()
            .and_then(|extension| extension.to_str())
            .filter(|extension| !extension.is_empty());
        let is_v2 = theme::is_visual_v2(ui.ctx());
        let name_font = appearance::themed_font(ui.ctx(), appearance::STYLE_BODY_STRONG);
        let name_color = if is_v2 && row.outgoing {
            theme.colors.history_text_out_fg
        } else {
            theme.colors.window_fg
        };
        let text_width = (width - 52.0).max(28.0);
        let full_name = ui
            .painter()
            .layout_no_wrap(file_name.to_owned(), name_font.clone(), name_color);
        let file_name = if full_name.size().x <= text_width {
            full_name
        } else {
            let chars = file_name.chars().collect::<Vec<_>>();
            let mut shortened = ui
                .painter()
                .layout_no_wrap("…".to_owned(), name_font.clone(), name_color);
            for length in (0..chars.len()).rev() {
                let mut candidate = chars[..length].iter().collect::<String>();
                candidate.push('…');
                let galley = ui
                    .painter()
                    .layout_no_wrap(candidate, name_font.clone(), name_color);
                if galley.size().x <= text_width {
                    shortened = galley;
                    break;
                }
            }
            shortened
        };

        let file_type = extension
            .map(str::to_ascii_uppercase)
            .unwrap_or_else(|| "ARQUIVO".to_owned());
        // tdesktop shows just the size under the name.
        let details = if row.file_size > 0 && !is_v2 {
            rich_text::format_file_size(row.file_size)
        } else if row.file_size > 0 {
            format!("{file_type} · {}", rich_text::format_file_size(row.file_size))
        } else {
            file_type
        };
        let details = ui.painter().layout_no_wrap(
            details,
            appearance::themed_font(ui.ctx(), appearance::STYLE_CAPTION),
            if is_v2 && row.outgoing {
                theme.colors.msg_out_date_fg
            } else {
                theme.colors.dialogs_text_fg
            },
        );
        let icon_color = match extension.map(str::to_ascii_lowercase).as_deref() {
            Some("pdf") => Color32::from_rgb(0xE5, 0x6B, 0x6F),
            Some("doc" | "docx" | "odt" | "rtf") => Color32::from_rgb(0x61, 0xA9, 0xEF),
            Some("xls" | "xlsx" | "csv" | "ods") => Color32::from_rgb(0x51, 0xB7, 0x83),
            Some("ppt" | "pptx") => Color32::from_rgb(0xEF, 0x9A, 0x56),
            Some("zip" | "rar" | "7z" | "tar" | "gz") => {
                Color32::from_rgb(0xB2, 0x85, 0xE6)
            }
            _ => theme.colors.window_active_text_fg,
        };

        Self {
            file_name,
            details,
            width,
            icon_color,
            saved: saved_document_path(&row.file_name, row.file_size).is_some(),
        }
    }
}

#[derive(Clone)]
struct PollCard {
    heading: Arc<Galley>,
    question: Arc<Galley>,
    options: Vec<PollOptionCard>,
    width: f32,
    height: f32,
    /// tdesktop interaction model: closed polls and quizzes render
    /// read-only, regular polls vote straight away on a click, and
    /// multiple-choice ones collect checkboxes behind a submit button.
    multiple_choice: bool,
    /// A click may cast or re-cast a vote (Telegram's `revotingDisabled`
    /// blocks a second vote).
    votable: bool,
    submit: Option<Arc<Galley>>,
    footer: Option<Arc<Galley>>,
}

#[derive(Clone)]
struct PollOptionCard {
    label: Arc<Galley>,
    result: Option<Arc<Galley>>,
    percent: Option<Arc<Galley>>,
    fraction: Option<f32>,
    chosen: bool,
    correct: bool,
    height: f32,
    /// Width the bar needs to reach past the row text, so a small share
    /// still tints the whole line (see the paint code).
    text_cover: f32,
}

impl PollCard {
    fn measure(ui: &Ui, poll: &chats::PollData, available: f32, theme: Theme) -> Self {
        let width = available.min(360.0).max(120.0);
        let content_width = (width - 24.0).max(72.0);
        let voted = poll
            .options
            .iter()
            .any(|option| option.result.as_ref().is_some_and(|result| result.chosen));
        let votable = !poll.closed && (!voted || !poll.revoting_disabled);
        let heading = ui.painter().layout_no_wrap(
            match (poll.quiz, poll.closed) {
                (true, true) => "QUIZ ENCERRADO",
                (true, false) => "QUIZ",
                (false, true) => "ENQUETE ENCERRADA",
                (false, false) => "ENQUETE",
            }
            .to_owned(),
            appearance::themed_font(ui.ctx(), appearance::STYLE_CAPTION_STRONG),
            theme.colors.window_active_text_fg,
        );
        let question = ui.painter().layout(
            poll.question.clone(),
            appearance::themed_font(ui.ctx(), appearance::STYLE_BODY_STRONG),
            theme.colors.window_fg,
            content_width,
        );
        let options = poll
            .options
            .iter()
            .map(|option| {
                let label = ui.painter().layout(
                    option.text.clone(),
                    appearance::themed_font(ui.ctx(), appearance::STYLE_BODY),
                    Color32::PLACEHOLDER,
                    if votable { content_width - 26.0 } else { content_width }.max(40.0),
                );
                let meaningful_result = option.result.as_ref().filter(|result| {
                    result.voters.is_some() || result.chosen || result.correct
                });
                // Result galleys stay in the placeholder color: paint tints
                // them white once the share bar covers the line.
                let (result, percent, fraction) = meaningful_result
                    .map(|result| {
                        let mut parts = Vec::new();
                        if let Some(voters) = result.voters {
                            parts.push(format!(
                                "{} votos",
                                rich_text::format_compact_count(voters)
                            ));
                        }
                        if result.chosen {
                            parts.push("Sua resposta".to_owned());
                        }
                        if result.correct {
                            parts.push("Correta".to_owned());
                        }
                        let line = (!parts.is_empty()).then(|| {
                            ui.painter().layout_no_wrap(
                                parts.join(" · "),
                                appearance::themed_font(ui.ctx(), appearance::STYLE_CAPTION),
                                Color32::PLACEHOLDER,
                            )
                        });
                        let percent = result
                            .voters
                            .zip(poll.total_voters)
                            .filter(|(_, total)| *total > 0)
                            .map(|(voters, total)| {
                                let percent = ((i64::from(voters.max(0)) * 100
                                    + i64::from(total) / 2)
                                    / i64::from(total))
                                    .clamp(0, 100);
                                ui.painter().layout_no_wrap(
                                    format!("{percent}%"),
                                    appearance::themed_font(
                                        ui.ctx(),
                                        appearance::STYLE_CAPTION_STRONG,
                                    ),
                                    Color32::PLACEHOLDER,
                                )
                            });
                        let fraction = result.voters.zip(poll.total_voters).and_then(
                            |(voters, total)| {
                                (total > 0).then(|| {
                                    (voters.max(0) as f32 / total as f32).clamp(0.0, 1.0)
                                })
                            },
                        );
                        (line, percent, fraction)
                    })
                    .unwrap_or((None, None, None));
                let pad = if fraction.is_some() { 5.0 } else { 0.0 };
                let content_height = label
                    .size()
                    .y
                    .max(if votable { 18.0 } else { 0.0 })
                    + result.as_ref().map_or(0.0, |result| 4.0 + result.size().y);
                let text_cover = (if votable { 26.0 } else { 0.0 })
                    + label
                        .size()
                        .x
                        .max(result.as_ref().map_or(0.0, |result| result.size().x))
                    + 12.0;
                PollOptionCard {
                    text_cover: text_cover.min(content_width),
                    label,
                    result,
                    percent,
                    fraction,
                    chosen: option.result.as_ref().is_some_and(|result| result.chosen),
                    correct: option.result.as_ref().is_some_and(|result| result.correct),
                    height: content_height + pad * 2.0,
                }
            })
            .collect::<Vec<_>>();
        let options_height = options.iter().map(|option| option.height + 8.0).sum::<f32>();
        let submit = (votable && poll.multiple_choice).then(|| {
            ui.painter().layout_no_wrap(
                "Enviar".to_owned(),
                appearance::themed_font(ui.ctx(), appearance::STYLE_BUTTON),
                Color32::WHITE,
            )
        });
        let footer = poll.total_voters.map(|count| {
            let label = if poll.closed {
                format!(
                    "Resultados finais · {} votos",
                    rich_text::format_compact_count(count)
                )
            } else {
                format!("{} votos", rich_text::format_compact_count(count))
            };
            ui.painter().layout_no_wrap(
                label,
                appearance::themed_font(ui.ctx(), appearance::STYLE_CAPTION),
                theme.colors.dialogs_text_fg,
            )
        });
        let height = 10.0 + heading.size().y + 7.0 + question.size().y + 10.0
            + options_height
            + submit.as_ref().map_or(0.0, |_| 6.0 + 30.0)
            + footer.as_ref().map_or(0.0, |footer| 9.0 + footer.size().y)
            - if options.is_empty() { 8.0 } else { 0.0 };
        Self {
            heading,
            question,
            options,
            width,
            height,
            multiple_choice: poll.multiple_choice,
            votable,
            submit,
            footer,
        }
    }
}

#[derive(Clone)]
struct SpecialMediaCard {
    title: Arc<Galley>,
    detail: Option<Arc<Galley>>,
    width: f32,
    icon: Icon,
    icon_color: Color32,
    /// ponytail: drawn map placeholder; real tiles = upload.getWebFile(inputWebFileGeoPointLocation) on the webfile DC
    map: Option<(f32, Option<String>)>,
    contact: Option<ContactExtras>,
}

#[derive(Clone)]
struct ContactExtras {
    avatar_id: i64,
    avatar_name: String,
    message_url: Option<String>,
    message_label: Option<Arc<Galley>>,
    add_label: Option<Arc<Galley>>,
}

impl SpecialMediaCard {
    const HEIGHT: f32 = 52.0;

    fn measure(ui: &Ui, row: &MessageRow, width: f32, theme: Theme, dialogs: Option<&[DialogRow]>) -> Option<Self> {
        let is_v2 = theme::is_visual_v2(ui.ctx());
        let icon_color = if is_v2 && row.outgoing { theme.colors.msg_out_reply_bar_color } else { theme.colors.window_active_text_fg };
        if row.kind == "location" {
            let (title, detail, coordinates) = match &row.special_media {
                Some(SpecialMediaDetails::Venue { title, address, latitude, longitude }) => {
                    let title = title.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or("Localização");
                    let detail = address.as_deref().filter(|s| !s.trim().is_empty()).map(str::to_owned);
                    (title.to_owned(), detail, (*latitude).zip(*longitude))
                }
                Some(SpecialMediaDetails::Location { latitude, longitude, live }) => (
                    if *live { "Localização em tempo real".to_owned() } else { "Localização".to_owned() },
                    Some(format!("{latitude:.5}, {longitude:.5}")), Some((*latitude, *longitude)),
                ),
                _ => ("Localização".to_owned(), None, None),
            };
            let url = coordinates.map(|(lat, lon)| format!("https://www.openstreetmap.org/?mlat={lat:.6}&mlon={lon:.6}#map=16/{lat:.6}/{lon:.6}"));
            let card_w = width.min(320.0).max(80.0);
            let max_text_width = card_w - 20.0;
            let title = card_line(ui, &title, appearance::themed_font(ui.ctx(), appearance::STYLE_BODY_STRONG), if is_v2 && row.outgoing { theme.colors.history_text_out_fg } else { theme.colors.window_fg }, max_text_width);
            let detail = detail.map(|text| card_line(ui, &text, appearance::themed_font(ui.ctx(), appearance::STYLE_CAPTION), if is_v2 && row.outgoing { theme.colors.msg_out_date_fg } else { theme.colors.dialogs_text_fg }, max_text_width));
            return Some(Self { title, detail, width: card_w, icon: Icon::Location, icon_color, map: Some(((card_w * 200.0 / 320.0).round(), url)), contact: None });
        }
        if row.kind == "contact" {
            let (name, first_name, last_name, phone, uid) = match &row.special_media {
                Some(SpecialMediaDetails::Contact { name, first_name, last_name, phone, user_id }) => (name.clone(), first_name.clone(), last_name.clone(), phone.clone(), *user_id),
                _ => (None, String::new(), String::new(), String::new(), None),
            };
            let dialog = uid.and_then(|id| dialogs?.iter().find(|d| d.id == id));
            let message_url = dialog.map(|d| format!("{}{}", rich_text::MENTION_NAME_SCHEME, d.id));
            let message_label = dialog.map(|_| card_line(ui, "Enviar mensagem", appearance::themed_font(ui.ctx(), appearance::STYLE_BODY_STRONG), icon_color, width.max(80.0)));
            let add_label = (!phone.is_empty() && !dialog.is_some_and(|d| d.contact)).then(|| card_line(ui, "Adicionar contato", appearance::themed_font(ui.ctx(), appearance::STYLE_BODY_STRONG), icon_color, width.max(80.0)));
            let title_text = name.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "Contato".to_owned());
            let detail_text = (!phone.is_empty()).then(|| if phone.starts_with('+') { phone.clone() } else { format!("+{phone}") });
            let title = card_line(ui, &title_text, appearance::themed_font(ui.ctx(), appearance::STYLE_BODY_STRONG), if is_v2 && row.outgoing { theme.colors.history_text_out_fg } else { theme.colors.window_fg }, (width - 76.0).max(24.0));
            let detail = detail_text.map(|s| card_line(ui, &s, appearance::themed_font(ui.ctx(), appearance::STYLE_CAPTION), if is_v2 && row.outgoing { theme.colors.msg_out_date_fg } else { theme.colors.dialogs_text_fg }, (width - 76.0).max(24.0)));
            let text_width = title.size().x.max(detail.as_ref().map_or(0.0, |g| g.size().x)).max(message_label.as_ref().map_or(0.0, |g| g.size().x)).max(add_label.as_ref().map_or(0.0, |g| g.size().x));
            let avatar_name = if first_name.is_empty() && last_name.is_empty() { title_text.clone() } else { format!("{first_name} {last_name}").trim().to_owned() };
            let avatar_id = uid.unwrap_or_else(|| phone.bytes().fold(0i64, |hash, byte| hash.wrapping_mul(31).wrapping_add(i64::from(byte))));
            return Some(Self { title, detail, width: (text_width + 70.0).clamp(240.0, width.min(320.0).max(240.0)), icon: Icon::Contacts, icon_color, map: None, contact: Some(ContactExtras { avatar_id, avatar_name, message_url, message_label, add_label }) });
        }
        let (title, detail, icon) = match row.kind.as_str() {
            "dice" => {
                let detail = match &row.special_media {
                    Some(SpecialMediaDetails::Dice { emoji, value: Some(value) }) => {
                        Some(if emoji.trim().is_empty() {
                            format!("Resultado: {value}")
                        } else {
                            format!("{emoji} · Resultado: {value}")
                        })
                    }
                    _ => None,
                };
                ("Dado", detail, Icon::Dice)
            }
            _ => return None,
        };

        let is_v2 = theme::is_visual_v2(ui.ctx());
        let available_width = width.min(300.0).max(80.0);
        let max_text_width = (available_width - 54.0).max(24.0);
        let title = card_line(
            ui,
            title,
            appearance::themed_font(ui.ctx(), appearance::STYLE_BODY_STRONG),
            if is_v2 && row.outgoing {
                theme.colors.history_text_out_fg
            } else {
                theme.colors.window_fg
            },
            max_text_width,
        );
        let detail = detail.map(|text| {
            card_line(
                ui,
                &text,
                appearance::themed_font(ui.ctx(), appearance::STYLE_CAPTION),
                if is_v2 && row.outgoing {
                    theme.colors.msg_out_date_fg
                } else {
                    theme.colors.dialogs_text_fg
                },
                max_text_width,
            )
        });
        let text_width = title
            .size()
            .x
            .max(detail.as_ref().map_or(0.0, |detail| detail.size().x));
        Some(Self {
            title,
            detail,
            width: (text_width + 54.0).clamp(180.0, available_width),
            icon,
            icon_color,
            map: None,
            contact: None,
        })
    }

    fn height(&self) -> f32 {
        if let Some((map_h, _)) = self.map { return map_h + 8.0 + self.title.size().y + self.detail.as_ref().map_or(0.0, |d| 2.0 + d.size().y) + 8.0; }
        if let Some(c) = &self.contact { return 64.0 + if c.message_label.is_some() || c.add_label.is_some() { 36.0 } else { 0.0 }; }
        if self.detail.is_some() { 60.0 } else { Self::HEIGHT }
    }
}

fn card_line(ui: &Ui, text: &str, font: egui::FontId, color: Color32, max_width: f32) -> Arc<Galley> {
    let painter = ui.painter();
    let full = painter.layout_no_wrap(text.to_owned(), font.clone(), color);
    if full.size().x <= max_width {
        return full;
    }

    let chars = text.chars().collect::<Vec<_>>();
    let mut shortened = painter.layout_no_wrap("…".to_owned(), font.clone(), color);
    for length in (0..chars.len()).rev() {
        let mut candidate = chars[..length].iter().collect::<String>();
        candidate.push('…');
        let galley = painter.layout_no_wrap(candidate, font.clone(), color);
        if galley.size().x <= max_width {
            shortened = galley;
            break;
        }
    }
    shortened
}

/// tdesktop grouped-media geometry (`Ui::LayoutMediaGroup`,
/// `Telegram/SourceFiles/ui/grouped_layout.cpp`), ported to f32 cells.
/// `ratios` are width / height per photo; `total` is the full album size —
/// albums beyond four photos run tdesktop's complex layouter over the
/// visible ratios. Returns `(offset, size)` per cell.
fn album_cells_geometry(
    ratios: &[f32],
    total: usize,
    average_ratio: f32,
    max_width: f32,
    min_width: f32,
    spacing: f32,
) -> Vec<(egui::Vec2, egui::Vec2)> {
    let ratios = if ratios.is_empty() { &[1.0] } else { ratios };
    let count = ratios.len();
    let max_height = max_width;
    let rects = match count {
        1 => vec![(0.0, 0.0, max_width, (max_width / ratios[0]).round())],
        2 => album_layout_two(ratios, max_width, max_height, min_width, spacing),
        3 => album_layout_three(ratios, max_width, max_height, min_width, spacing),
        // Four visible cells of a bigger album take the complex path, like
        // tdesktop's five-and-up groups.
        4 if total > 4 => {
            album_layout_complex(ratios, average_ratio, max_width, min_width, spacing)
        }
        4 => album_layout_four(ratios, max_width, max_height, min_width, spacing),
        _ => album_layout_complex(ratios, average_ratio, max_width, min_width, spacing),
    };
    rects
        .into_iter()
        .map(|(x, y, w, h)| {
            (
                vec2(x.max(0.0), y.max(0.0)),
                vec2(w.max(1.0), h.max(1.0)),
            )
        })
        .collect()
}

/// `w` when the photo is landscape, `n` when portrait, `q` when square-ish.
fn album_proportions(ratios: &[f32]) -> Vec<char> {
    ratios
        .iter()
        .map(|ratio| if *ratio > 1.2 { 'w' } else if *ratio < 0.8 { 'n' } else { 'q' })
        .collect()
}

fn album_layout_two(
    ratios: &[f32],
    max_width: f32,
    max_height: f32,
    min_width: f32,
    spacing: f32,
) -> Vec<(f32, f32, f32, f32)> {
    let proportions = album_proportions(ratios);
    let average = (ratios[0] + ratios[1]) * 0.5;
    // maxSizeRatio is 1.0 (square max size first), like every current client.
    if proportions == ['w', 'w']
        && average > 1.4
        && ratios[1] - ratios[0] < 0.2
    {
        // Two wide photos stacked top and bottom.
        let height = (max_width / ratios[0])
            .min(max_width / ratios[1])
            .min((max_height - spacing) / 2.0)
            .round();
        return vec![
            (0.0, 0.0, max_width, height),
            (0.0, height + spacing, max_width, height),
        ];
    } else if proportions == ['w', 'w'] || proportions == ['q', 'q'] {
        // Two equal halves side by side.
        let width = ((max_width - spacing) / 2.0).floor();
        let height = (width / ratios[0]).min(width / ratios[1]).min(max_height).round();
        return vec![
            (0.0, 0.0, width, height),
            (width + spacing, 0.0, width, height),
        ];
    }
    // Mixed proportions: widths follow the aspect ratios.
    let minimal_width = (min_width * 1.5).round();
    let second_width = ((0.4 * (max_width - spacing))
        .max((max_width - spacing) / ratios[0] / (1.0 / ratios[0] + 1.0 / ratios[1]))
        .round())
    .min(max_width - spacing - minimal_width);
    let first_width = max_width - second_width - spacing;
    let height = max_height
        .min((first_width / ratios[0]).min(second_width / ratios[1]).round())
        .max(1.0);
    vec![
        (0.0, 0.0, first_width, height),
        (first_width + spacing, 0.0, second_width, height),
    ]
}

fn album_layout_three(
    ratios: &[f32],
    max_width: f32,
    max_height: f32,
    min_width: f32,
    spacing: f32,
) -> Vec<(f32, f32, f32, f32)> {
    if album_proportions(ratios)[0] == 'n' {
        // Portrait first photo on the left, two stacked cells on the right.
        let first_height = max_height;
        let third_height = ((max_height - spacing) / 2.0)
            .min(ratios[1] * (max_width - spacing) / (ratios[2] + ratios[1]))
            .round();
        let second_height = (first_height - third_height - spacing).max(1.0);
        let right_width = min_width
            .max(
                ((max_width - spacing) / 2.0)
                    .min(third_height * ratios[2].max(0.001))
                    .min(second_height * ratios[1].max(0.001)),
            )
            .round();
        let left_width = (first_height * ratios[0].max(0.001))
            .round()
            .min(max_width - spacing - right_width)
            .max(1.0);
        return vec![
            (0.0, 0.0, left_width, first_height),
            (left_width + spacing, 0.0, right_width, second_height),
            (left_width + spacing, second_height + spacing, right_width, third_height),
        ];
    }
    // Wide first photo on top, two equal halves below.
    let first_width = max_width;
    let first_height = (first_width / ratios[0])
        .min((max_height - spacing) * 0.66)
        .round();
    let second_width = ((max_width - spacing) / 2.0).floor();
    let second_height = (max_height - first_height - spacing)
        .min((second_width / ratios[1]).min(second_width / ratios[2]).round())
        .max(1.0);
    let third_width = (first_width - second_width - spacing).max(1.0);
    vec![
        (0.0, 0.0, first_width, first_height),
        (0.0, first_height + spacing, second_width, second_height),
        (second_width + spacing, first_height + spacing, third_width, second_height),
    ]
}

fn album_layout_four(
    ratios: &[f32],
    max_width: f32,
    max_height: f32,
    min_width: f32,
    spacing: f32,
) -> Vec<(f32, f32, f32, f32)> {
    if album_proportions(ratios)[0] == 'w' {
        // Wide first photo on top, three cells in a row below.
        let h0 = (max_width / ratios[0])
            .min((max_height - spacing) * 0.66)
            .round();
        let h = ((max_width - 2.0 * spacing) / (ratios[1] + ratios[2] + ratios[3])).round();
        let w0 = min_width
            .max(((max_width - 2.0 * spacing) * 0.4).min(h * ratios[1].max(0.001)))
            .round();
        let w2 = (min_width
            .max((max_width - 2.0 * spacing) * 0.33)
            .max(h * ratios[3].max(0.001)))
        .round();
        let w1 = (max_width - w0 - w2 - 2.0 * spacing).max(1.0);
        let h1 = (max_height - h0 - spacing).min(h).max(1.0);
        return vec![
            (0.0, 0.0, max_width, h0),
            (0.0, h0 + spacing, w0, h1),
            (w0 + spacing, h0 + spacing, w1, h1),
            (w0 + spacing + w1 + spacing, h0 + spacing, w2, h1),
        ];
    }
    // Tall first photo on the left, three stacked cells on the right.
    let h = max_height;
    let w0 = (h * ratios[0].max(0.001))
        .round()
        .min((max_width - spacing) * 0.6);
    let w = ((max_height - 2.0 * spacing)
        / (1.0 / ratios[1].max(0.001) + 1.0 / ratios[2].max(0.001) + 1.0 / ratios[3].max(0.001)))
    .round();
    let h0 = (w / ratios[1].max(0.001)).round().max(1.0);
    let h1 = (w / ratios[2].max(0.001)).round().max(1.0);
    let h2 = (h - h0 - h1 - 2.0 * spacing).max(1.0);
    let w1 = min_width.max((max_width - w0 - spacing).min(w));
    vec![
        (0.0, 0.0, w0, h),
        (w0 + spacing, 0.0, w1, h0),
        (w0 + spacing, h0 + spacing, w1, h1),
        (w0 + spacing, h0 + h1 + 2.0 * spacing, w1, h2),
    ]
}

/// tdesktop's `ComplexLayouter`: line-split attempts scored against a 4:3
/// max height. Used from five photos on, here over the four visible cells.
fn album_layout_complex(
    ratios: &[f32],
    average_ratio: f32,
    max_width: f32,
    min_width: f32,
    spacing: f32,
) -> Vec<(f32, f32, f32, f32)> {
    let crop = |ratio: f32| {
        if average_ratio > 1.1 {
            ratio.clamp(1.0, 2.75)
        } else {
            ratio.clamp(0.6667, 1.0)
        }
    };
    let ratios: Vec<f32> = ratios.iter().map(|ratio| crop(*ratio)).collect();
    let count = ratios.len();
    let max_height = max_width * 4.0 / 3.0;
    let line_height = |offset: usize, amount: usize| {
        let sum: f32 = ratios[offset..offset + amount].iter().sum();
        (max_width - (amount - 1) as f32 * spacing) / sum.max(0.001)
    };
    // Every split into two, three and four lines with up to three (four for
    // very portrait averages) cells per line.
    let mut attempts = Vec::new();
    let mut push = |counts: Vec<usize>| {
        let mut heights = Vec::with_capacity(counts.len());
        let mut offset = 0;
        for amount in &counts {
            heights.push(line_height(offset, *amount));
            offset += amount;
        }
        attempts.push((counts, heights));
    };
    for first in 1..count {
        let second = count - first;
        if first <= 3 && second <= 3 {
            push(vec![first, second]);
        }
    }
    for first in 1..count.saturating_sub(1) {
        for second in 1..(count - first) {
            let third = count - first - second;
            let second_cap = if average_ratio < 0.85 { 4 } else { 3 };
            if first <= 3 && second <= second_cap && third <= 3 {
                push(vec![first, second, third]);
            }
        }
    }
    for first in 1..count.saturating_sub(1) {
        for second in 1..(count - first) {
            for third in 1..(count - first - second) {
                let fourth = count - first - second - third;
                if first <= 3 && second <= 3 && third <= 3 && fourth <= 3 {
                    push(vec![first, second, third, fourth]);
                }
            }
        }
    }
    let best = attempts
        .into_iter()
        .min_by(|a, b| {
            let score = |attempt: &(Vec<usize>, Vec<f32>)| {
                let (counts, heights) = attempt;
                let lines = counts.len();
                let total: f32 = heights.iter().sum::<f32>() + (lines - 1) as f32 * spacing;
                let bad_height = if heights.iter().any(|height| *height < min_width) {
                    1.5
                } else {
                    1.0
                };
                let bad_order = if counts[1..].iter().zip(counts).any(|(next, prev)| prev > next) {
                    1.5
                } else {
                    1.0
                };
                ((total - max_height).abs() * bad_height * bad_order * 1000.0).round() as i64
            };
            score(a).cmp(&score(b))
        })
        .expect("complex album layout has at least one attempt");
    let mut rects = Vec::with_capacity(count);
    let mut y = 0.0;
    let mut index = 0;
    for (row, amount) in best.0.iter().enumerate() {
        let row_height = best.1[row].round().max(1.0);
        let mut x = 0.0;
        for col in 0..*amount {
            let width = if col + 1 == *amount {
                max_width - x
            } else {
                (ratios[index] * best.1[row]).round()
            };
            rects.push((x, y, width.max(1.0), row_height));
            x += width + spacing;
            index += 1;
        }
        y += row_height + spacing;
    }
    rects
}

impl VoiceMessage {
    fn height(&self) -> f32 {
        56.0
    }

    fn width(&self) -> f32 {
        if self.title.is_some() {
            324.0
        } else if self.classic_voice {
            324.0
        } else if self.waveform.is_empty() {
            192.0
        } else {
            228.0
        }
    }
}

fn unpack_waveform(packed: &[u8]) -> Vec<u8> {
    let bar_count = (packed.len().saturating_mul(8) / 5).min(100);
    (0..bar_count)
        .map(|bar| {
            let first_bit = bar * 5;
            let mut value = 0u8;
            for bit in 0..5 {
                let index = first_bit + bit;
                let packed_bit = (packed[index / 8] >> (index % 8)) & 1;
                value |= packed_bit << bit;
            }
            value
        })
        .collect()
}

fn fit_waveform(bars: &[u8], max_count: usize) -> Vec<u8> {
    if bars.len() <= max_count {
        return bars.to_vec();
    }
    if max_count == 0 {
        return Vec::new();
    }

    (0..max_count)
        .map(|bucket| {
            let start = bucket * bars.len() / max_count;
            let end = ((bucket + 1) * bars.len() / max_count).max(start + 1);
            (bars[start..end].iter().map(|value| u16::from(*value)).sum::<u16>()
                / (end - start) as u16) as u8
        })
        .collect()
}

/// Clickable regions painted for one audio/voice bubble.
#[derive(Clone, Copy, Default)]
struct AudioRects {
    play: Option<Rect>,
    seek: Option<Rect>,
    speed: Option<Rect>,
    prev: Option<Rect>,
    next: Option<Rect>,
}

#[allow(clippy::too_many_arguments)]
fn paint_voice_message(
    ui: &Ui,
    origin: egui::Pos2,
    width: f32,
    voice: &VoiceMessage,
    active: Color32,
    inactive: Color32,
    audio: AudioDisplay,
    cover: Option<&TextureHandle>,
    accent: Color32,
    glyph: Color32,
) -> AudioRects {
    let painter = ui.painter();
    // Web A: 44 px round play button.
    let button_size: f32 = if voice.classic_voice { 46.0 } else if theme::is_visual_v2(ui.ctx()) { 44.0 } else { 34.0 };
    const BUTTON_GAP: f32 = 6.0;
    const BAR_WIDTH: f32 = 2.0;
    const BAR_GAP: f32 = 1.0;
    const COVER: f32 = 42.0;
    const STEP_BTN: f32 = 16.0;

    let height = voice.height();
    let duration = if audio.duration > 0.0 {
        audio.duration
    } else {
        f64::from(voice.duration)
    };
    let position = audio.position.clamp(0.0, duration.max(0.0));
    let fraction = if duration > 0.0 {
        (position / duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };

    // Music and documents keep the rectangular card. Music (titled) puts the
    // cover slot first — the document thumbnail or a peer-coloured tile —
    // with the play button beside it and the skip controls near the speed
    // pick, as in tdesktop's audio document layout.
    let music = voice.title.is_some();
    let play_center = if music {
        pos2(
            origin.x + COVER + BUTTON_GAP + button_size * 0.5,
            origin.y + height * 0.5,
        )
    } else {
        pos2(origin.x + button_size * 0.5, origin.y + height * 0.5)
    };
    let cover_rect = Rect::from_min_size(
        pos2(origin.x, origin.y + (height - COVER) * 0.5),
        vec2(COVER, COVER),
    );
    if music {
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
                painter.rect_filled(cover_rect, 6.0, accent.gamma_multiply(0.55));
                icons::draw(
                    painter,
                    cover_rect.center(),
                    icons::Icon::Audio,
                    20.0,
                    Color32::WHITE,
                );
            }
        }
    }
    let play_rect = audio.available.then(|| {
        let rect = Rect::from_center_size(play_center, vec2(button_size, button_size));
        painter.circle_filled(play_center, button_size * 0.5, active);
        if audio.playing {
            for x in [-4.0, 3.0] {
                painter.rect_filled(
                    Rect::from_center_size(play_center + vec2(x, 0.0), vec2(3.0, 13.0)),
                    1,
                    glyph,
                );
            }
        } else {
            painter.add(Shape::convex_polygon(
                vec![
                    pos2(play_center.x - 3.0, play_center.y - 7.0),
                    pos2(play_center.x - 3.0, play_center.y + 7.0),
                    pos2(play_center.x + 8.0, play_center.y),
                ],
                glyph,
                Stroke::NONE,
            ));
        }
        rect
    });

    let waveform_x = if music {
        origin.x + COVER + BUTTON_GAP + button_size + BUTTON_GAP
    } else {
        origin.x + button_size + BUTTON_GAP
    };
    let waveform_width = (origin.x + width - waveform_x).max(0.0);

    if let Some(title) = &voice.title {
        let queue_multi = audio.queue.filter(|&(_, total)| total > 1);
        let badge_w = if let Some((pos, total)) = queue_multi {
            let badge = painter.layout_no_wrap(
                format!("{pos}/{total}"),
                appearance::themed_font(painter.ctx(), appearance::STYLE_CAPTION),
                active.gamma_multiply(0.85),
            );
            let w = badge.size().x;
            painter.galley(
                pos2(origin.x + width - w, origin.y + 3.0),
                badge,
                active.gamma_multiply(0.85),
            );
            w + 8.0
        } else {
            0.0
        };
        let title_rect = Rect::from_min_size(
            pos2(waveform_x, origin.y + 1.0),
            vec2((waveform_width - badge_w).max(0.0), title.size().y.min(18.0)),
        );
        painter
            .with_clip_rect(title_rect)
            .galley(title_rect.min, title.clone(), active);
        let bar = Rect::from_min_size(pos2(waveform_x, origin.y + 24.0), vec2(waveform_width, 4.0));
        painter.rect_filled(bar, 2, inactive);
        painter.rect_filled(
            Rect::from_min_size(bar.min, vec2(bar.width() * fraction, bar.height())),
            2,
            active,
        );
        let seek_rect = audio.available.then(|| {
            Rect::from_min_max(
                pos2(bar.left(), bar.top() - 7.0),
                pos2(bar.right(), bar.bottom() + 7.0),
            )
        });
        painter.text(
            pos2(waveform_x, origin.y + 42.0),
            Align2::LEFT_CENTER,
            format!("{} / {}", playback_time(position), playback_time(duration)),
            appearance::themed_font(painter.ctx(), appearance::STYLE_CAPTION),
            active,
        );
        let speed_rect = audio.available.then(|| {
            Rect::from_min_size(pos2(origin.x + width - 46.0, origin.y + 32.0), vec2(46.0, 20.0))
        });
        let (mut prev_rect, mut next_rect) = (None, None);
        if audio.available
            && let Some((pos, total)) = queue_multi
        {
            let next_center = pos2(origin.x + width - 45.0 - 3.0 - STEP_BTN * 0.5, origin.y + 42.0);
            let prev_center = pos2(next_center.x - STEP_BTN - 3.0, origin.y + 42.0);
            if prev_center.x - STEP_BTN * 0.5 > waveform_x + 54.0 {
                let prev_box = Rect::from_center_size(prev_center, vec2(STEP_BTN, STEP_BTN));
                let next_box = Rect::from_center_size(next_center, vec2(STEP_BTN, STEP_BTN));
                let can_prev = pos > 1;
                let can_next = pos < total;
                if can_prev && ui.rect_contains_pointer(prev_box) {
                    painter.circle_filled(prev_center, STEP_BTN * 0.5, active.gamma_multiply(0.14));
                }
                if can_next && ui.rect_contains_pointer(next_box) {
                    painter.circle_filled(next_center, STEP_BTN * 0.5, active.gamma_multiply(0.14));
                }
                icons::draw(
                    painter,
                    prev_center,
                    icons::Icon::SkipPrevious,
                    12.0,
                    if can_prev { active } else { inactive },
                );
                icons::draw(
                    painter,
                    next_center,
                    icons::Icon::SkipNext,
                    12.0,
                    if can_next { active } else { inactive },
                );
                prev_rect = can_prev.then_some(prev_box);
                next_rect = can_next.then_some(next_box);
            }
        }
        return AudioRects {
            play: play_rect,
            seek: seek_rect,
            speed: speed_rect,
            prev: prev_rect,
            next: next_rect,
        };
    }

    let seek_rect = audio.available.then(|| {
        Rect::from_min_max(
            pos2(waveform_x, origin.y + 1.0),
            pos2(waveform_x + waveform_width, origin.y + 31.0),
        )
    });
    if voice.waveform.is_empty() {
        let bar = Rect::from_min_size(pos2(waveform_x, origin.y + 14.0), vec2(waveform_width, 4.0));
        painter.rect_filled(bar, 2, inactive);
        painter.rect_filled(
            Rect::from_min_size(bar.min, vec2(bar.width() * fraction, bar.height())),
            2,
            active,
        );
    } else {
        let max_count = ((waveform_width + BAR_GAP) / (BAR_WIDTH + BAR_GAP))
            .floor()
            .max(0.0) as usize;
        let bars = fit_waveform(&voice.waveform, max_count);
        let center_y = origin.y + 16.0;
        let pitch = waveform_width / bars.len().max(1) as f32;
        let bar_width = BAR_WIDTH.min((pitch - BAR_GAP).max(1.0));
        for (index, value) in bars.iter().enumerate() {
            let bar_height = 4.0 + (f32::from(*value) / 31.0) * 20.0;
            let left = waveform_x + index as f32 * pitch + (pitch - bar_width) * 0.5;
            let rect = Rect::from_center_size(
                pos2(left + bar_width * 0.5, center_y),
                vec2(bar_width, bar_height),
            );
            // tdesktop: the played part takes the accent, the rest stays
            // muted — so an idle voice shows an all-muted waveform.
            let progress_color = if (index as f32 + 0.5) / bars.len().max(1) as f32 <= fraction {
                active
            } else {
                inactive
            };
            painter.rect_filled(rect, 1, progress_color);
        }
    }
    let unplayed = voice.classic_voice && !audio.playing && position == 0.0;
    // tdesktop's voice labels pad the minutes ("00:05").
    let clock = |seconds: f64| {
        if voice.classic_voice {
            let seconds = seconds.max(0.0).floor() as u64;
            format!("{:02}:{:02}", seconds / 60, seconds % 60)
        } else {
            playback_time(seconds)
        }
    };
    let duration_text = if unplayed {
        let size = if voice.file_size > 0 {
            format!(", {}", crate::rich_text::format_file_size(voice.file_size))
        } else {
            String::new()
        };
        format!("{}{size}", clock(duration))
    } else {
        format!("{} / {}", clock(position), clock(duration))
    };
    let duration_galley = painter.layout_no_wrap(
        duration_text,
        appearance::themed_font(painter.ctx(), appearance::STYLE_CAPTION),
        active,
    );
    painter.galley(pos2(waveform_x, origin.y + 36.0), duration_galley.clone(), active);
    // tdesktop marks an unheard voice with a small dot after the label.
    if unplayed && voice.media_unread {
        let dot_center = pos2(
            waveform_x + duration_galley.size().x + 10.0,
            origin.y + 36.0,
        );
        painter.circle_filled(dot_center, 4.0, active);
    }
    let speed_rect = (audio.available && (!voice.classic_voice || audio.playing || position > 0.0)).then(|| {
        Rect::from_min_size(pos2(origin.x + width - 46.0, origin.y + 32.0), vec2(46.0, 20.0))
    });
    AudioRects {
        play: play_rect,
        seek: seek_rect,
        speed: speed_rect,
        prev: None,
        next: None,
    }
}

/// Reply arrow + gap before the replies count in the message meta.
const REPLIES_ICON_W: f32 = 17.0;

fn paint_replies(p: &egui::Painter, left: f32, center_y: f32, count: &Arc<Galley>, color: Color32) {
    crate::icons::draw(p, pos2(left + 6.5, center_y), Icon::Reply, 14.0, color);
    p.galley(pos2(left + REPLIES_ICON_W, center_y - count.size().y * 0.5), count.clone(), color);
}

fn playback_time(seconds: f64) -> String {
    let seconds = seconds.max(0.0).floor() as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

pub fn local_date(unix: i64) -> Option<NaiveDate> {
    chrono::DateTime::from_timestamp(unix, 0).map(|dt| dt.with_timezone(&Local).date_naive())
}

pub fn local_time(unix: i64) -> String {
    rich_text::format_time(unix)
}

fn media_kind_label(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "photo" => "Foto",
        "video" => "Vídeo",
        "gif" => "GIF",
        "voice" => "Mensagem de voz",
        "audio" => "Áudio",
        "sticker" => "Sticker",
        "document" => "Arquivo",
        "poll" => "Enquete",
        "location" => "Localização",
        "contact" => "Contato",
        "round" => "Mensagem de vídeo",
        _ => return None,
    })
}

pub fn attachment_label(row: &MessageRow) -> Option<String> {
    let base = media_kind_label(&row.kind)?;
    if row.kind == "audio" && !row.track.is_empty() {
        return Some(format!("🎵 {}", row.track));
    }
    if !row.file_name.is_empty() && row.kind == "document" {
        let size = if row.file_size > 0 {
            format!(" · {}", rich_text::format_file_size(row.file_size))
        } else {
            String::new()
        };
        return Some(format!("📄 {}{size}", row.file_name));
    }
    if matches!(row.kind.as_str(), "voice" | "audio" | "video") && row.duration > 0 {
        return Some(format!(
            "{base} · {}:{:02}",
            row.duration / 60,
            row.duration % 60
        ));
    }
    Some(base.to_owned())
}

fn single_emoji(text: &str) -> bool {
    use unicode_segmentation::UnicodeSegmentation;
    text.graphemes(true).take(2).count() == 1 && rich_text::is_emoji_only(text)
}

#[test]
fn single_emoji_recognizes_joined_sequences() {
    assert!(single_emoji("❤️"));
    assert!(single_emoji("👩‍💻"));
    assert!(single_emoji("👍🏽"));
    assert!(!single_emoji("😂😂"));
    assert!(!single_emoji("oi 😂"));
}

#[derive(Default)]
pub struct ReplyLookup<'a> {
    pub deleted: Option<&'a std::collections::HashSet<i32>>,
    pub previews: Option<&'a std::collections::HashMap<i32, MessageRow>>,
    /// Contact cards: is the shared user a known chat / a contact.
    pub dialogs: Option<&'a [DialogRow]>,
}

impl Bubble {
    pub fn measure(
        ui: &Ui,
        rows: &[MessageRow],
        index: usize,
        limit: f32,
        group: bool,
        left_align_out: bool,
        revealed_spoiler: bool,
        theme: Theme,
        message_scale: f32,
        large_emoji: bool,
        unread_index: Option<usize>,
        search: Option<&SearchHighlight>,
        replies: &ReplyLookup<'_>,
    ) -> Self {
        Self::measure_with_alignment(
            ui, rows, index, limit, group, true, left_align_out, revealed_spoiler,
            theme, message_scale, large_emoji, unread_index, search, replies,
        )
    }

    /// Measures a message while keeping visual side independent of whether it
    /// was sent or received. Logical direction still owns all colors, checks,
    /// reply permissions, and delivery state.
    pub fn measure_with_alignment(
        ui: &Ui,
        rows: &[MessageRow],
        index: usize,
        limit: f32,
        group: bool,
        left_align_in: bool,
        left_align_out: bool,
        revealed_spoiler: bool,
        theme: Theme,
        message_scale: f32,
        large_emoji: bool,
        unread_index: Option<usize>,
        search: Option<&SearchHighlight>,
        replies: &ReplyLookup<'_>,
    ) -> Self {
        let row = &rows[index];
        let is_v2 = theme::is_visual_v2(ui.ctx());
        let colors = theme.colors;
        let metrics = theme.metrics;
        let pad_x = metrics.bubble_pad_x;
        let pad_y = metrics.bubble_pad_y;

        let previous = index.checked_sub(1).and_then(|i| rows.get(i));
        let next = rows.get(index + 1);
        let cur_date = local_date(row.date);
        let new_day = previous.and_then(|r| local_date(r.date)) != cur_date || previous.is_none();
        let day = new_day
            .then_some(cur_date)
            .flatten()
            .map(rich_text::format_day_pill);

        let joins = |a: &MessageRow, b: &MessageRow| {
            a.outgoing == b.outgoing
                && a.sender_id == b.sender_id
                && b.date.saturating_sub(a.date) < 900
                && local_date(a.date) == local_date(b.date)
        };
        let unread_divider = unread_index == Some(index);
        if row.kind == "service" {
            let service_icon = service_icon(&row.text);
            let icon_pad = if service_icon.is_some() { 18.0 } else { 0.0 };
            let pad_x_service = if is_v2 { V2_DATE_PILL_PAD_X } else { 12.0 };
            let text_width = (limit - (pad_x_service * 2.0 + 4.0) - icon_pad).max(48.0);
            let plain = TextFormat {
                font_id: appearance::themed_font(
                    ui.ctx(),
                    if is_v2 {
                        appearance::STYLE_CAPTION_STRONG
                    } else {
                        appearance::STYLE_CAPTION
                    },
                ),
                color: if is_v2 {
                    colors.window_fg_active
                } else {
                    colors.window_fg
                },
                ..Default::default()
            };
            // The actor's name leads the line and takes their peer color.
            let name_color = if is_v2 {
                colors.window_fg_active
            } else if row.outgoing {
                colors.msg_in_service_fg
            } else {
                appearance::peer_name_color(&colors, row.sender_id.unwrap_or_default())
            };
            let mut job = LayoutJob::default();
            job.wrap.max_width = text_width;
            if let Some(rest) = row
                .text
                .strip_prefix(row.sender_name.as_str())
                .filter(|_| !row.sender_name.is_empty())
            {
                job.append(&row.sender_name, 0.0, TextFormat { color: name_color, ..plain.clone() });
                job.append(rest, 0.0, plain);
            } else {
                job.append(&row.text, 0.0, plain);
            }
            let label = ui.painter().layout_job(job);
            let (width, height) = if is_v2 {
                let v2 = WebV2Metrics::from_theme(&theme);
                (
                    (label.size().x + V2_DATE_PILL_PAD_X * 2.0 + icon_pad)
                        .clamp(72.0, limit)
                        .ceil(),
                    (label.size().y + V2_DATE_PILL_PAD_Y * 2.0).max(v2.date_pill_height),
                )
            } else {
                (
                    (label.size().x + 24.0 + icon_pad).clamp(72.0, limit).ceil(),
                    (label.size().y + 12.0).max(28.0),
                )
            };
            let empty_meta = ui.painter().layout_no_wrap(
                String::new(),
                appearance::themed_font(ui.ctx(), appearance::STYLE_METADATA),
                colors.dialogs_text_fg,
            );
            return Self {
                width,
                height,
                buttons_height: 0.0,
                service: Some(label),
                service_icon,
                forward: None,
                sender: None,
                rank: None,
                rank_color: Color32::TRANSPARENT,
                reply_name: None,
                reply_text: None,
                reply_color: colors.msg_in_reply_bar_color,
                reply_thumb_sticker: false,
                sticker_reply_stacked: false,
                reply_thumb: false,
                body: None,
                document_card: None,
                special_media_card: None,
                poll_card: None,
                links: Vec::new(),
                has_spoiler: false,
                marks: Vec::new(),
                emoji: Vec::new(),
                search_marks: Vec::new(),
                spoiler_hidden: false,
                preview: Vec::new(),
                preview_large: false,
                voice_message: None,
                reactions: Vec::new(),
                meta: empty_meta,
                comments: None,
                views: None,
                media: 0.0,
                media_width: 0.0,
                standalone_media: false,
                overlay_time: false,
                day,
                unread_divider,
                attached_top: false,
                tail: true,
                avatar: false,
                left_aligned: false,
                group,
                pad_x: 0.0,
                pad_y: 0.0,
                gap_below: metrics.bubble_gap,
                album: None,
                hidden: false,
                visual_v2: is_v2,
                large_emoji,
            };
        }
        let attached_top = !unread_divider && previous.is_some_and(|p| joins(p, row));
        let tail = unread_index != Some(index + 1) && next.is_none_or(|n| !joins(row, n));
        let left_aligned = if row.outgoing { left_align_out } else { left_align_in };
        let show_sender = group && !row.outgoing && !row.sender_name.is_empty() && !attached_top;
        let avatar = group && !row.outgoing && tail && !row.sender_name.is_empty();

        // Wrap all link content using the same cap as the final media bubble.
        let limit = if is_v2 && row.web.is_some() && row.image_w > 0 && row.image_h > 0 {
            limit.min(V2_MEDIA_MAX_W + pad_x * 2.0)
        } else {
            limit
        };
        let inner = (limit - pad_x * 2.0).max(80.0);
        let foreground = if row.outgoing { colors.history_text_out_fg } else { colors.window_fg };
        let date_color = if row.outgoing { colors.msg_out_date_fg } else { colors.msg_in_date_fg };
        let layout_plain =
            |text: &str, font, color, w| ui.painter().layout(text.to_owned(), font, color, w);

        let forward = (!row.forward_from.is_empty() || row.forward_id != 0).then(|| {
            // tdesktop paints "Forwarded from" in the chat's link color; the
            // name resolves from the dialog list upstream when Telegram only
            // carried an id.
            let name = if row.forward_from.is_empty() { "…" } else { row.forward_from.as_str() };
            let color = if row.outgoing {
                colors.history_link_out_fg
            } else {
                colors.history_link_in_fg
            };
            let format = egui::TextFormat::simple(
                appearance::themed_font(ui.ctx(), appearance::STYLE_SENDER_NAME),
                color,
            );
            // The original author's photo sits in the gap before the name.
            let gap = if row.forward_id != 0 { FORWARD_AVATAR + 5.0 } else { 0.0 };
            let mut job = egui::text::LayoutJob {
                wrap: egui::text::TextWrapping::truncate_at_width(inner),
                ..Default::default()
            };
            job.append(FORWARD_PREFIX, 0.0, format.clone());
            job.append(name, gap, format);
            ui.painter().layout_job(job)
        });
        let sender = show_sender.then(|| {
            let name_color = if row.outgoing {
                colors.history_link_out_fg
            } else {
                appearance::peer_name_color(&colors, row.sender_id.unwrap_or_default())
            };
            layout_plain(
                &row.sender_name,
                appearance::themed_font(ui.ctx(), appearance::STYLE_SENDER_NAME),
                name_color,
                inner,
            )
        });
        // tdesktop's admin badge: rank text in the sender's peer color on a
        // translucent pill of the same color (sampled 42,47,73 on 24,37,51).
        let rank_color = appearance::peer_name_color(&colors, row.sender_id.unwrap_or(row.peer_id));
        let rank = (show_sender && !row.sender_rank.is_empty()).then(|| {
            layout_plain(
                &row.sender_rank,
                appearance::themed_font(ui.ctx(), appearance::STYLE_CAPTION),
                rank_color,
                (inner * 0.45).max(40.0),
            )
        });

        let is_sticker = row.kind == "sticker";
        let bare_sticker = transparent_media(row);
        let sticker_reply_stacked = bare_sticker
            && limit < bare_media_reserve(row, limit) + STICKER_SIDE_REPLY_MIN_W;
        let (reply_name, reply_text, reply_color, reply_thumb, reply_thumb_sticker) = if let Some(reply_id) = row.reply_to_id {
            let target = rows
                .binary_search_by_key(&reply_id, |r| r.id)
                .ok()
                .and_then(|i| rows.get(i))
                .or_else(|| replies.previews?.get(&reply_id));
            // A deleted original: tdesktop shows a single "Deleted message"
            // line in the plain reply color, even when a stale local row is
            // still around.
            let deleted_target = replies.deleted.is_some_and(|ids| ids.contains(&reply_id));
            let bar_color = if row.outgoing {
                colors.msg_out_reply_bar_color
            } else if let Some(t) = target.filter(|_| !deleted_target) {
                appearance::peer_name_color(&colors, t.sender_id.unwrap_or(t.peer_id))
            } else {
                colors.msg_in_reply_bar_color
            };
            let reply_thumb_sticker =
                !deleted_target && target.is_some_and(|t| t.kind == "sticker");
            // tdesktop shows no media preview on a deleted original.
            let reply_thumb = !deleted_target
                && target.is_some_and(|t| {
                    (t.kind == "sticker" && !is_v2)
                        || (t.kind != "sticker" && t.image_w > 0 && t.image_h > 0)
                });
            let name = if deleted_target {
                "Mensagem apagada"
            } else {
                target
                    .map(|t| {
                        if t.sender_name.is_empty() {
                            if t.outgoing { "Você" } else { "Mensagem" }
                        } else {
                            t.sender_name.as_str()
                        }
                    })
                    .unwrap_or("Resposta")
            };
            // tdesktop colors a media-only excerpt ("Voice message", "Photo")
            // like the reply name and drops the duration.
            let media_excerpt = !deleted_target && target.is_some_and(|t| t.text.is_empty());
            let excerpt = if deleted_target {
                String::new()
            } else {
                target
                    .map(|t| {
                    if !t.text.is_empty() {
                        chats::mask_spoilers(&t.text, &t.entities)
                            .lines()
                            .next()
                            .unwrap_or_default()
                            .chars()
                            .take(64)
                            .collect::<String>()
                    } else if t.kind == "sticker" && !t.sticker_emoji.is_empty() {
                        format!("{} Sticker", t.sticker_emoji)
                    } else if t.kind == "document" && !t.file_name.is_empty() {
                        t.file_name.clone()
                    } else {
                        media_kind_label(&t.kind).unwrap_or("Mídia").to_owned()
                    }
                })
                .unwrap_or_else(|| "Mensagem original".into())
            };
            let (r_w, show_thumb) = if bare_sticker {
                let quote_width = if sticker_reply_stacked {
                    limit
                } else {
                    (limit - bare_media_reserve(row, limit)).max(40.0)
                };
                v1_sticker_reply_text_width(quote_width, reply_thumb, reply_thumb_sticker)
            } else {
                ((inner - 14.0 - if reply_thumb { 48.0 } else { 0.0 }).max(40.0), reply_thumb)
            };
            let name_font = appearance::themed_font(ui.ctx(), appearance::STYLE_REPLY_NAME);
            let excerpt_font = appearance::themed_font(ui.ctx(), appearance::STYLE_REPLY_TEXT);
            // tdesktop: reply name and excerpt are single ellipsized lines.
            let name_galley = card_line(ui, name, name_font, bar_color, r_w);
            let excerpt_color = if media_excerpt {
                bar_color
            } else {
                foreground
            };
            let excerpt_galley = card_line(ui, &excerpt, excerpt_font, excerpt_color, r_w);
            (
                Some(name_galley),
                Some(excerpt_galley),
                bar_color,
                show_thumb,
                reply_thumb_sticker,
            )
        } else {
            (None, None, colors.msg_in_reply_bar_color, false, false)
        };

        let has_media = is_sticker
            || (row.kind != "audio" && row.image_w > 0 && row.image_h > 0)
            || (row.playable && matches!(row.kind.as_str(), "gif" | "video" | "round"));
        // A link preview with a picture renders tdesktop's large layout: the
        // media fills the block and the message text floats over its top.
        let preview_large = row.web.is_some() && row.image_w > 0 && row.image_h > 0;
        let classic_aspect_media = has_media
            && !preview_large
            && matches!(row.kind.as_str(), "photo" | "gif" | "video");
        let classic_media_at_top = classic_aspect_media
            && forward.is_none()
            && sender.is_none()
            && reply_name.is_none();
        let special_media_card = SpecialMediaCard::measure(ui, row, inner, theme, replies.dialogs);

        let mut links = Vec::new();
        let mut emoji_spans = Vec::new();
        let mut has_spoiler = false;
        let mut marks = Vec::new();
        let mut search_marks = Vec::new();
        let body_inner = inner;
        let body = if !row.text.is_empty() {
            let message_scale = message_scale
                * if large_emoji && rich_text::is_emoji_only(&row.text) {
                    1.8
                } else {
                    1.0
                };
            let (job, found_links, found_emoji, spoiler) = rich_text::build_message_job_with_theme(
                ui.ctx(),
                &row.text,
                &row.entities,
                row.outgoing,
                revealed_spoiler,
                body_inner,
                colors,
                message_scale,
            );
            links = found_links;
            emoji_spans = found_emoji;
            has_spoiler = spoiler;
            marks = rich_text::marked_spans(&row.text, &row.entities, row.outgoing, body_inner, colors);
            if let Some(search) = search {
                // Ranges live in the job's own bytes, which carry block padding
                // the message text does not; occurrence ordinals still line up.
                let active = search.active.filter(|(id, _)| *id == row.id).map(|(_, at)| at);
                for (ordinal, (start, end)) in
                    search_match_ranges(&job.text, &search.query).into_iter().enumerate()
                {
                    search_marks.push((start, end, active == Some(ordinal)));
                }
            }
            Some(ui.painter().layout_job(job))
        } else if row.kind != "document"
            && row.poll.is_none()
            && !has_media
            && !(matches!(row.kind.as_str(), "voice" | "audio") && (row.duration > 0 || row.playable))
            && special_media_card.is_none()
        {
            attachment_label(row).map(|label| {
                layout_plain(
                    &label,
                    appearance::themed_font(ui.ctx(), appearance::STYLE_BODY),
                    foreground,
                    inner,
                )
            })
        } else {
            None
        };

        let document_card = (row.kind == "document" && !has_media)
            .then(|| DocumentCard::measure(ui, row, inner.min(300.0), theme));
        let poll_card = row
            .poll
            .as_ref()
            .map(|poll| PollCard::measure(ui, poll, inner, theme));

        // tdesktop proportions: one site line, up to two title lines and up to
        // four description lines; the site name rides the peer accent.
        let preview_accent = if row.outgoing {
            colors.history_link_out_fg
        } else {
            appearance::peer_name_color(&colors, row.sender_id.unwrap_or(row.peer_id))
        };
        let preview_width = if preview_large && is_v2 {
            inner
        } else {
            (inner - 14.0).max(40.0)
        };
        let preview = row
            .web
            .iter()
            .flat_map(|web| {
                [
                    (
                        &web.site,
                        appearance::themed_font(ui.ctx(), appearance::STYLE_CAPTION_STRONG),
                        preview_accent,
                        1usize,
                    ),
                    (
                        &web.title,
                        appearance::themed_font(ui.ctx(), appearance::STYLE_BODY_STRONG),
                        foreground,
                        2,
                    ),
                    (
                        &web.description,
                        appearance::themed_font(ui.ctx(), appearance::STYLE_CAPTION),
                        foreground,
                        4,
                    ),
                ]
            })
            .filter(|(label, _, _, _)| !label.is_empty())
            .map(|(label, font, color, max_rows)| {
                let text: String = label.chars().take(180).collect();
                let mut job = LayoutJob::simple(text, font, color, preview_width);
                job.wrap.max_rows = max_rows;
                ui.painter().layout_job(job)
            })
            .collect::<Vec<_>>();

        let voice = matches!(row.kind.as_str(), "audio" | "voice");
        let voice_message = (voice && (row.duration > 0 || row.playable)).then(|| {
            VoiceMessage {
                duration: row.duration,
                title: (row.kind == "audio").then(|| {
                    let title = if !row.track.is_empty() {
                        row.track.as_str()
                    } else if !row.file_name.is_empty() {
                        row.file_name.as_str()
                    } else {
                        "Áudio"
                    };
                    let mut job = LayoutJob::simple(
                        title.to_owned(),
                        appearance::themed_font(ui.ctx(), appearance::STYLE_BODY_STRONG),
                        if row.outgoing {
                            colors.history_link_out_fg
                        } else {
                            colors.window_active_text_fg
                        },
                        (inner - 94.0).max(60.0),
                    );
                    job.wrap.max_rows = 1;
                    job.wrap.break_anywhere = true;
                    ui.painter().layout_job(job)
                }),
                waveform: if row.kind == "voice" {
                    unpack_waveform(&row.waveform)
                } else {
                    Vec::new()
                },
                classic_voice: row.kind == "voice" && !is_v2,
                file_size: row.file_size,
                media_unread: row.media_unread,
            }
        });

        let mut reactions = Vec::new();
        for reaction in &row.reactions {
            if reaction.emoji.is_empty() {
                continue;
            }
            let glyph = if reaction.emoji == "❤" { "❤️" } else { &reaction.emoji };
            let display = format!("{glyph} {}", rich_text::format_compact_count(reaction.count));
            let w = ui
                .painter()
                .layout_no_wrap(
                    display.clone(),
                    appearance::themed_font(ui.ctx(), appearance::STYLE_BADGE),
                    colors.window_fg,
                )
                .size()
                .x
                + 16.0;
            reactions.push((reaction.emoji.clone(), display, w.max(42.0), reaction.mine));
        }

        // Metadata text: [↩ N  ][editada  ]HH:MM
        // The replies chip is tinted at paint time (normal/hover), so its
        // galley is laid out with the placeholder color.
        let comments = (row.comments > 0).then(|| {
            ui.painter().layout_no_wrap(
                rich_text::format_compact_count(row.comments),
                appearance::themed_font(ui.ctx(), appearance::STYLE_METADATA),
                Color32::PLACEHOLDER,
            )
        });
        // A pending or failed send shows only the clock / "!" glyph, so the
        // line keeps a spacer galley and the bubble geometry stays put.
        let unconfirmed = row.outgoing && row.send_state.is_local();
        let mut meta_parts = Vec::new();
        if row.send_state == chats::SendState::Deleted {
            meta_parts.push("apagada".to_owned());
        }
        if row.edited && !unconfirmed {
            meta_parts.push("editada".to_owned());
        }
        if !unconfirmed {
            meta_parts.push(local_time(row.date));
        }
        let meta_str = if unconfirmed {
            " ".to_owned()
        } else {
            meta_parts.join("  ")
        };
        let meta_color = if has_media && body.is_none() && preview.is_empty() && reply_name.is_none() && sender.is_none() && reactions.is_empty() {
            if is_v2 {
                colors.msg_date_img_fg
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 242)
            }
        } else {
            date_color
        };
        let meta = ui
            .painter()
            .layout_no_wrap(
                meta_str,
                appearance::themed_font(ui.ctx(), appearance::STYLE_METADATA),
                meta_color,
            );
        // Channel posts ride the view counter in the meta (tdesktop's eye +
        // compact count). Same bake color as the time, so both paths tint it.
        let views = (row.views > 0).then(|| {
            ui.painter().layout_no_wrap(
                rich_text::format_compact_count(row.views),
                appearance::themed_font(ui.ctx(), appearance::STYLE_METADATA),
                meta_color,
            )
        });
        // Eye glyph (11 px) + gaps around the count.
        let views_w = views.as_ref().map_or(0.0, |views| views.size().x + 21.0);
        let ticks_w = if row.outgoing { if is_v2 { V2_TICKS_W } else { 16.0 } } else { 0.0 };
        let comments_w = comments.as_ref().map_or(0.0, |comments| comments.size().x + REPLIES_ICON_W + 6.0);
        let meta_total_w = meta.size().x + ticks_w + comments_w + views_w;

        let standalone_emoji = (is_v2 || large_emoji)
            && row.kind == "text" && !has_media
            && !has_spoiler && marks.is_empty() && links.is_empty()
            && row.web.is_none() && row.poll.is_none() && special_media_card.is_none()
            && single_emoji(&row.text);
        let standalone_media = ((has_media && body.is_none()) || standalone_emoji)
            && reply_name.is_none()
            && forward.is_none()
            && sender.is_none()
            && preview.is_empty()
            && reactions.is_empty();

        // tdesktop overlays the timestamp on the media whenever the bubble
        // has one (caption and reactions ride below, no meta strip), in the
        // classic and Web A layouts alike.
        // Voice rides the media overlay too: tdesktop paints the duration
        // (with the unplayed dot) inside the waveform row, no meta strip.
        // A caption takes the time at its end instead, like a text message.
        let overlay_time = bare_sticker
            || voice_message.is_some()
            || (has_media
                && !standalone_media
                && !is_sticker
                && body.is_none()
                && preview.is_empty()
                && document_card.is_none()
                && special_media_card.is_none()
                && poll_card.is_none());

        // Inline time if single-line body (or last line of multi-line body) has room on the right.
        let (inline_time, inline_width) = if (!has_media || (body.is_some() && !is_sticker))
            && document_card.is_none()
            && special_media_card.is_none()
            && poll_card.is_none()
            && preview.is_empty()
            && voice_message.is_none()
            && reactions.is_empty()
            && let Some(body) = &body
            && let Some(last_row) = body.rows.last()
        {
            let last_w = last_row.size.x;
            if last_w + meta_total_w + 12.0 <= inner {
                (true, (last_w + meta_total_w + 12.0).max(body.size().x))
            } else {
                (false, body.size().x.max(meta_total_w))
            }
        } else {
            (false, meta_total_w)
        };

        let sender_line_w = match (&sender, &rank) {
            (Some(s), Some(r)) => s.size().x + r.size().x + 14.0,
            (Some(s), None) => s.size().x,
            _ => 0.0,
        };
        let forward_line_w = forward.as_ref().map_or(0.0, |f| f.size().x);
        let reply_w = match (&reply_name, &reply_text) {
            (Some(n), Some(t)) => n.size().x.max(t.size().x) + 16.0 + if reply_thumb && !is_v2 { 48.0 } else { 0.0 },
            _ => 0.0,
        };
        let reactions_line_w = if reactions.is_empty() {
            0.0
        } else {
            reactions.iter().map(|r| r.2 + 5.0).sum::<f32>().min(inner)
        };

        let content_max_w = [
            inline_width,
            sender_line_w,
            forward_line_w,
            reply_w,
            body.as_ref().map_or(0.0, |b| b.size().x),
            document_card.as_ref().map_or(0.0, |card| card.width),
            special_media_card.as_ref().map_or(0.0, |card| card.width),
            poll_card.as_ref().map_or(0.0, |card| card.width),
            voice_message.as_ref().map_or(0.0, VoiceMessage::width),
            reactions_line_w,
        ]
        .into_iter()
        .chain(preview.iter().map(|g| g.size().x + 14.0))
        .fold(0.0_f32, f32::max);

        let width = if let Some(card) = &poll_card {
            (card.width + pad_x * 2.0).min(limit).ceil()
        } else if bare_sticker && !standalone_media {
            if sticker_reply_stacked || (forward.is_some() && reply_name.is_none()) {
                let side = if is_sticker { sticker_size(row, limit).x } else { ROUND_VIDEO_SIDE };
                let label_width = if is_v2 || forward.is_some() { sender_line_w.max(forward_line_w) + 16.0 } else { 0.0 };
                content_max_w.max(label_width).max(side).min(limit).ceil()
            } else {
                v1_bare_sticker_width(content_max_w, bare_media_reserve(row, limit), limit)
            }
        } else if standalone_media {
            if standalone_emoji {
                (if large_emoji { 128.0_f32 } else { 96.0_f32 }).min(limit)
            } else if is_sticker {
                sticker_size(row, limit).x.floor()
            } else if row.kind == "round" {
                ROUND_VIDEO_SIDE.min(limit).floor()
            } else if classic_aspect_media && !is_v2 {
                let ratio = if row.image_w > 0 && row.image_h > 0 {
                    row.image_w as f32 / row.image_h as f32
                } else {
                    16.0 / 9.0
                };
                v1_aspect_media_size(ratio, limit, V1_MEDIA_MAX_H).x.floor()
            } else {
                let ratio = if row.image_w > 0 && row.image_h > 0 {
                    row.image_w as f32 / row.image_h as f32
                } else {
                    16.0 / 9.0
                };
                if is_v2 {
                    v2_media_width(ratio, limit)
                } else {
                    let target_h = 340.0_f32;
                    (target_h * ratio).clamp(180.0, limit).floor()
                }
            }
        } else if classic_aspect_media && has_media {
            tdesktop_bubble_media_width(row, limit, content_max_w + pad_x * 2.0)
        } else if is_sticker {
            (content_max_w + pad_x * 2.0)
                .max((220.0 + pad_x * 2.0).min(limit))
                .min(limit)
                .ceil()
        } else if is_v2 && has_media && preview.is_empty() {
            // Web A: the media box keeps the photo's aspect ratio (so the box
            // never crops or letterboxes the photo); wider text content may
            // still widen the bubble.
            let ratio = if row.image_w > 0 && row.image_h > 0 {
                row.image_w as f32 / row.image_h as f32
            } else {
                16.0 / 9.0
            };
            (v2_media_width(ratio, inner) + pad_x * 2.0)
                .max((content_max_w + pad_x * 2.0).min(limit))
                .min(limit)
        } else if is_v2 && has_media {
            limit.min(V2_MEDIA_MAX_W + pad_x * 2.0)
        } else if has_media || !preview.is_empty() {
            limit
        } else {
            (content_max_w + pad_x * 2.0)
                .max(voice_message.as_ref().map_or_else(
                    || if voice { 220.0 } else { 80.0 },
                    |voice| voice.width() + pad_x * 2.0,
                ))
                .min(limit)
                .ceil()
        };

        let mut media_width = 0.0;
        let media = if has_media {
            if is_sticker && bare_sticker {
                let size = sticker_size(row, limit);
                media_width = size.x.min(width);
                size.y
            } else if is_sticker {
                media_width = (if standalone_media { width } else { width - pad_x * 2.0 })
                .min(220.0)
                .max(80.0);
                media_width
            } else if row.kind == "round" {
                media_width = (if standalone_media || bare_sticker { width } else { width - pad_x * 2.0 })
                    .min(ROUND_VIDEO_SIDE)
                    .max(80.0);
                media_width
            } else if classic_aspect_media && !standalone_media {
                // tdesktop: media inside a bubble spans its full width.
                media_width = width;
                tdesktop_bubble_media_height(row, width)
            } else if classic_aspect_media && !is_v2 {
                let ratio = if row.image_w > 0 && row.image_h > 0 {
                    row.image_w as f32 / row.image_h as f32
                } else {
                    16.0 / 9.0
                };
                let fit = v1_aspect_media_size(ratio, width, V1_MEDIA_MAX_H);
                media_width = fit.x;
                fit.y
            } else if preview_large {
                // Large layout: the photo fills the bubble width at its own
                // ratio, kept tall enough to hold the floating caption box.
                let ratio = row.image_h as f32 / row.image_w as f32;
                let caption_h = body.as_ref().filter(|_| !is_v2).map_or(0.0, |b| {
                    b.size().y + PREVIEW_FLOAT_PAD_Y * 2.0 + PREVIEW_FLOAT_MARGIN * 2.0
                });
                if is_v2 {
                    media_width = width;
                    (width * ratio)
                        .clamp(PREVIEW_MEDIA_MIN_H, PREVIEW_MEDIA_MAX_H)
                        .max(caption_h)
                        .min(PREVIEW_MEDIA_MAX_H)
                        .round()
                } else {
                    // tdesktop: the photo sits inside the preview block, below
                    // the site/title/description lines.
                    let _ = caption_h;
                    media_width = (inner - PREVIEW_BLOCK_INSET).max(40.0);
                    (media_width * ratio)
                        .clamp(PREVIEW_MEDIA_MIN_H, PREVIEW_MEDIA_MAX_H)
                        .round()
                }
            } else {
                let ratio = if row.image_w > 0 && row.image_h > 0 {
                    row.image_h as f32 / row.image_w as f32
                } else {
                    9.0 / 16.0
                };
                let media_w = if standalone_media {
                    width
                } else {
                    (width - pad_x * 2.0).max(80.0)
                };
                media_width = media_w;
                (media_w * ratio)
                    .clamp(80.0, if is_v2 { V2_MEDIA_MAX_H } else { 360.0 })
                    .round()
            }
        } else {
            0.0
        };

        // Reactions start below the text. Share their last row with the
        // timestamp only when the entire metadata block fits on the right.
        let (reactions_height, time_by_reactions) = if reactions.is_empty() {
            (0.0, false)
        } else {
            let avail = width - if bare_sticker { 0.0 } else { pad_x * 2.0 };
            let (rows, last_width) = reaction_layout(&reactions, avail);
            let fits = last_width + 12.0 + meta_total_w <= avail;
            (rows as f32 * 26.0, fits)
        };

        let height = if bare_sticker && !standalone_media {
            let header_padding = if forward.is_some() || (is_v2 && sender.is_some()) { 10.0 } else { 0.0 };
            let reply_trim = if is_v2 && reply_name.is_some() { 5.0 } else { 0.0 };
            let sender_height = sender.as_ref().map_or(0.0, |s| s.size().y + 3.0);
            let reply_h = reply_height(reply_name.as_ref(), reply_text.as_ref(), reply_thumb);
            let body_height = if sticker_reply_stacked {
                v1_bare_sticker_height(sender_height, reply_h, media, reactions_height)
            } else {
                sender_height + reply_h.max(media + if media > 0.0 { 4.0 } else { 0.0 }) + reactions_height
            };
            header_padding - reply_trim
                + forward.as_ref().map_or(0.0, |f| f.size().y + 3.0)
                + body_height
        } else if standalone_media && standalone_emoji {
            width + 18.0
        } else if standalone_media {
            media
        } else {
            // tdesktop: an uncaptioned photo under a name/reply runs to the
            // bubble bottom — no bottom padding strip.
            let classic_media_at_bottom = classic_aspect_media
                && body.is_none()
                && reactions.is_empty()
                && preview.is_empty();
            let mut h = pad_y
                + if classic_media_at_top || classic_media_at_bottom { 0.0 } else { pad_y };
            if let Some(f) = &forward {
                h += f.size().y + 3.0;
            }
            if let Some(s) = &sender {
                h += s.size().y + 3.0;
            }
            h += reply_height(reply_name.as_ref(), reply_text.as_ref(), reply_thumb);
            if (overlay_time || classic_aspect_media) && reply_name.is_some() {
                // Paint leaves a 5 px gap under the reply quote.
                h += 5.0;
            }
            if media > 0.0 && preview.is_empty() {
                h += media
                    + if body.is_some() {
                        6.0
                    } else if classic_media_at_bottom {
                        0.0
                    } else {
                        4.0
                    };
            }
            if document_card.is_some() {
                h += DocumentCard::HEIGHT + if body.is_some() { 6.0 } else { 4.0 };
            }
            if let Some(card) = &special_media_card {
                h += card.height() + if body.is_some() { 6.0 } else { 4.0 };
            }
            if let Some(card) = &poll_card {
                h += card.height + if body.is_some() { 6.0 } else { 4.0 };
            }
            if let Some(b) = &body {
                h += b.size().y + 2.0;
            }
            if let Some(voice) = &voice_message {
                h += voice.height() + 4.0;
            }
            if !preview.is_empty() {
                let lines_h = preview.iter().map(|g| g.size().y + 2.0).sum::<f32>();
                if preview_large && !is_v2 {
                    // One block: lines, a gap, then the photo.
                    h += lines_h + 10.0 + media + PREVIEW_PHOTO_GAP + 3.0;
                } else if preview_large {
                    // Photo block, a gap, then the site/title/description lines.
                    h += media + 8.0 + lines_h + 8.0;
                    if body.is_some() {
                        h += 6.0;
                    }
                } else {
                    h += lines_h + 12.0;
                }
            }
            if reactions_height > 0.0 {
                h += reactions_height;
            }
            if !inline_time && !overlay_time && !time_by_reactions {
                h += meta.size().y + 2.0;
            }
            h.max(32.0)
        };

        let buttons_height = if row.buttons.is_empty() {
            0.0
        } else {
            row.buttons.len() as f32 * 35.0 + 3.0
        };

        let gap_below = if tail || (is_v2 && has_media) {
            metrics.bubble_gap
        } else {
            metrics.bubble_gap_grouped
        };

        Self {
            width,
            height,
            buttons_height,
            service: None,
            service_icon: None,
            forward,
            sender,
            rank,
            rank_color,
            reply_name,
            reply_text,
            reply_color,
            reply_thumb_sticker,
            sticker_reply_stacked,
            reply_thumb,
            body,
            document_card,
            special_media_card,
            poll_card,
            links,
            has_spoiler,
            marks,
            emoji: emoji_spans,
            search_marks,
            spoiler_hidden: has_spoiler && !revealed_spoiler,
            preview,
            preview_large,
            voice_message,
            reactions,
            meta,
            comments,
            views,
            media,
            media_width,
            standalone_media,
            overlay_time,
            day,
            unread_divider,
            attached_top,
            tail,
            avatar,
            left_aligned,
            group,
            pad_x,
            pad_y,
            gap_below,
            album: None,
            hidden: false,
            visual_v2: is_v2,
            large_emoji,
        }
    }

    pub fn measure_album(
        ui: &Ui,
        rows: &[MessageRow],
        start: usize,
        end: usize,
        limit: f32,
        group: bool,
        left_align_out: bool,
        revealed_spoiler: &std::collections::HashSet<(i64, i32)>,
        theme: Theme,
        message_scale: f32,
        large_emoji: bool,
        unread_index: Option<usize>,
        search: Option<&SearchHighlight>,
        replies: &ReplyLookup<'_>,
    ) -> Self {
        Self::measure_album_with_alignment(
            ui, rows, start, end, limit, group, true, left_align_out,
            revealed_spoiler, theme, message_scale, large_emoji, unread_index, search, replies,
        )
    }

    pub fn measure_album_with_alignment(
        ui: &Ui,
        rows: &[MessageRow],
        start: usize,
        end: usize,
        limit: f32,
        group: bool,
        left_align_in: bool,
        left_align_out: bool,
        revealed_spoiler: &std::collections::HashSet<(i64, i32)>,
        theme: Theme,
        message_scale: f32,
        large_emoji: bool,
        unread_index: Option<usize>,
        search: Option<&SearchHighlight>,
        replies: &ReplyLookup<'_>,
    ) -> Self {
        let count = end - start;
        // tdesktop group geometry: albums span the full bubble content width
        // and cells keep their photo aspect ratios (Ui::LayoutMediaGroup).
        // From five media on, tdesktop's complex layouter runs over the four
        // visible cells and the last cell becomes the "+N" overflow tile.
        let gap = 3.0;
        let pad_x = theme.metrics.bubble_pad_x;
        let max_grid_width = (limit - pad_x * 2.0).max(80.0);
        let visible = count.min(4);
        let ratios: Vec<f32> = rows[start..start + visible]
            .iter()
            .map(|row| {
                if row.image_w > 0 && row.image_h > 0 {
                    row.image_w as f32 / row.image_h as f32
                } else {
                    1.0
                }
            })
            .collect();
        let average_ratio = if count > visible {
            let all: Vec<f32> = rows[start..end]
                .iter()
                .map(|row| {
                    if row.image_w > 0 && row.image_h > 0 {
                        row.image_w as f32 / row.image_h as f32
                    } else {
                        1.0
                    }
                })
                .collect();
            all.iter().sum::<f32>() / all.len().max(1) as f32
        } else {
            ratios.iter().sum::<f32>() / ratios.len().max(1) as f32
        };
        let min_width = 100.0_f32.min(max_grid_width * 0.5);
        let placed = album_cells_geometry(
            &ratios,
            count,
            average_ratio,
            max_grid_width,
            min_width,
            gap,
        );
        let grid_width = placed
            .iter()
            .map(|(offset, size)| offset.x + size.x)
            .fold(0.0_f32, f32::max);
        let grid_height = placed
            .iter()
            .map(|(offset, size)| offset.y + size.y)
            .fold(0.0_f32, f32::max);
        let bubble_width = (grid_width + pad_x * 2.0).min(limit);
        let first = &rows[start];
        let caption_index = album_caption_index(rows, start, end);
        let mut bubble = Self::measure_with_alignment(
            ui,
            rows,
            start,
            bubble_width,
            group,
            left_align_in,
            left_align_out,
            revealed_spoiler.contains(&(first.peer_id, first.id)),
            theme,
            message_scale,
            large_emoji,
            unread_index,
            search,
            replies,
        );
        if caption_index != start {
            let caption = Self::measure_with_alignment(
                ui,
                rows,
                caption_index,
                bubble_width,
                group,
                left_align_in,
                left_align_out,
                revealed_spoiler.contains(&(rows[caption_index].peer_id, rows[caption_index].id)),
                theme,
                message_scale,
                large_emoji,
                unread_index,
                search,
                replies,
            );
            bubble.body = caption.body;
            bubble.links = caption.links;
            bubble.marks = caption.marks;
            bubble.emoji = caption.emoji;
            bubble.spoiler_hidden = caption.spoiler_hidden;
            bubble.has_spoiler = caption.has_spoiler;
            bubble.search_marks = caption.search_marks;
        }
        if (start..end).all(|index| rows[index].text.is_empty()) {
            bubble.body = None;
            bubble.links.clear();
            bubble.has_spoiler = false;
            bubble.search_marks.clear();
        }

        let last = Self::measure_with_alignment(
            ui,
            rows,
            end - 1,
            bubble_width,
            group,
            left_align_in,
            left_align_out,
            false,
            theme,
            message_scale,
            large_emoji,
            unread_index,
            search,
            replies,
        );
        bubble.tail = last.tail;
        bubble.avatar = last.avatar;
        bubble.gap_below = last.gap_below;
        bubble.width = bubble_width;
        bubble.media = grid_height;
        bubble.standalone_media = false;
        bubble.overlay_time = false;
        bubble.preview.clear();
        // Web K: a caption-less album is bare rounded media with the time pill on top.
        let frameless = album_frameless(
            theme::is_visual_v2(ui.ctx()),
            bubble.body.is_none()
                && bubble.forward.is_none()
                && bubble.sender.is_none()
                && bubble.reply_name.is_none()
                && bubble.voice_message.is_none()
                && bubble.reactions.is_empty(),
        );
        if frameless {
            bubble.standalone_media = true;
            bubble.width = grid_width.min(limit);
        }

        let mut cells = Vec::with_capacity(visible);
        for (offset, size) in placed {
            // Outer corners of the grid get the bubble-side rounding, exactly
            // like tdesktop's RectPart edges.
            let (top, bottom, left, right) = (
                offset.y <= 0.5,
                (offset.y + size.y).max(0.0) >= grid_height - 0.5,
                offset.x <= 0.5,
                (offset.x + size.x).max(0.0) >= grid_width - 0.5,
            );
            let radius = if frameless { theme.metrics.bubble_radius_large.round() as u8 } else { 9 };
            cells.push(AlbumCell {
                offset,
                size,
                corners: CornerRadius {
                    nw: if top && left { radius } else { 0 },
                    ne: if top && right { radius } else { 0 },
                    sw: if bottom && left { radius } else { 0 },
                    se: if bottom && right { radius } else { 0 },
                },
            });
        }
        let overflow = (count > visible).then(|| count - visible);
        let overflow_text = overflow.map(|extra| {
            ui.painter().layout_no_wrap(
                format!("+{extra}"),
                appearance::themed_font(ui.ctx(), appearance::STYLE_BODY_STRONG),
                Color32::WHITE,
            )
        });
        bubble.album = Some(AlbumLayout {
            cells,
            caption_index,
            overflow,
            overflow_text,
        });

        if frameless {
            bubble.height = grid_height;
            return bubble;
        }
        let mut height = bubble.pad_y * 2.0;
        if let Some(forward) = &bubble.forward {
            height += forward.size().y + 3.0;
        }
        if let Some(sender) = &bubble.sender {
            height += sender.size().y + 3.0;
        }
        if let (Some(reply_name), Some(reply_text)) = (&bubble.reply_name, &bubble.reply_text) {
            height += reply_height(Some(reply_name), Some(reply_text), bubble.reply_thumb);
        }
        height += grid_height + if bubble.body.is_some() { 6.0 } else { 4.0 };
        if let Some(body) = &bubble.body {
            height += body.size().y + 2.0;
        }
        if let Some(voice) = &bubble.voice_message {
            height += voice.height() + 4.0;
        }
        if !bubble.reactions.is_empty() {
            let available = (bubble.width - bubble.pad_x * 2.0).max(60.0);
            let mut x = 0.0;
            let mut rows_count = 1usize;
            for (_, _, pill_width, _) in &bubble.reactions {
                if x > 0.0 && x + *pill_width > available {
                    rows_count += 1;
                    x = *pill_width + 5.0;
                } else {
                    x += *pill_width + 5.0;
                }
            }
            height += rows_count as f32 * 26.0 + 4.0;
        }
        bubble.height = (height + bubble.meta.size().y + 2.0).max(32.0);
        bubble
    }

    pub fn hidden_after_album(&self) -> Self {
        let mut hidden = self.clone();
        hidden.height = 0.0;
        hidden.buttons_height = 0.0;
        hidden.day = None;
        hidden.gap_below = 0.0;
        hidden.album = None;
        hidden.hidden = true;
        hidden
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    pub fn album_caption_index(&self) -> Option<usize> {
        self.album.as_ref().map(|album| album.caption_index)
    }

    pub fn extent(&self) -> f32 {
        if self.hidden {
            return 0.0;
        }
        let day_height = if self.visual_v2 {
            V2_DATE_PILL_SLOT_HEIGHT
        } else {
            V1_DATE_PILL_SLOT_HEIGHT
        };
        self.height
            + self.buttons_height
            + if self.day.is_some() { day_height } else { 0.0 }
            + if self.unread_divider { UNREAD_DIVIDER_HEIGHT + UNREAD_DIVIDER_GAP } else { 0.0 }
            + self.gap_below
    }

    /// Web A / tdesktop: the dark rounded pill over the bottom-right corner of
    /// `area` that wraps the whole meta (views, "editada", time, ticks).
    /// Returns the comments chip and the failed-send retry rect.

    fn paint_media_time_pill(
        &self,
        ui: &Ui,
        area: Rect,
        row: &MessageRow,
        read_outbox: i32,
        theme: Theme,
    ) -> (Option<Rect>, Option<Rect>) {
        let p = ui.painter();
        let is_v2 = theme::is_visual_v2(ui.ctx());
        let colors = theme.colors;
        let mut comments_chip = None;
        let mut retry_rect = None;
            // Floating dark translucent timestamp pill at bottom-right.
            let ticks_w = if row.outgoing { if is_v2 { V2_TICKS_W } else { 15.0 } } else { 0.0 };
            let views_w = self
                .views
                .as_ref()
                .map_or(0.0, |views| views.size().x + 21.0);
            let comments_w = self.comments.as_ref().map_or(0.0, |comments| comments.size().x + REPLIES_ICON_W + 6.0);
            let pill = media_time_pill_rect(area, self.meta.size(), ticks_w, views_w, comments_w);
            let pill_h = pill.height();
            // Content (comments chip, views, time, ticks) starts after the 7 px pad.
            let lead = pill.left() + 7.0 + comments_w;
            p.rect_filled(
                pill,
                (pill_h * 0.5).round() as u8,
                media_time_overlay_bg(is_v2, colors),
            );
            let overlay_fg = if is_v2 {
                colors.msg_date_img_fg
            } else {
                Color32::WHITE
            };
            if let Some(views) = &self.views {
                icons::draw(
                    p,
                    pos2(lead + 5.5, pill.center().y),
                    Icon::Views,
                    11.0,
                    overlay_fg,
                );
                p.galley(
                    pos2(lead + 15.0, pill.center().y - views.size().y * 0.5),
                    views.clone(),
                    overlay_fg,
                );
            }
            p.galley_with_override_text_color(
                pos2(lead + views_w, pill.center().y - self.meta.size().y * 0.5),
                self.meta.clone(),
                overlay_fg,
            );
            if let Some(comments) = &self.comments {
                let w = comments.size().x + REPLIES_ICON_W;
                let chip = Rect::from_min_size(pos2(pill.left() + 4.0, pill.top() + 2.5), vec2(w, pill_h - 5.0));
                let fg = if ui.rect_contains_pointer(chip) { colors.history_link_in_fg } else { overlay_fg };
                paint_replies(p, chip.left(), pill.center().y, comments, fg);
                comments_chip = Some(chip);
            }
            if row.outgoing {
                // Send state rides where the ticks sit: clock while pending,
                // red "!" when refused, ticks once acknowledged (tdesktop).
                let center = pos2(pill.right() - 7.0, pill.center().y);
                let white = if is_v2 {
                    colors.msg_date_img_fg
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 240)
                };
                match row.send_state {
                    chats::SendState::Pending => appearance::draw_send_clock(p, center, white),
                    chats::SendState::Failed => {
                        retry_rect = Some(appearance::draw_send_failed(p, center, colors.send_failed_fg));
                    }
                    chats::SendState::Deleted => {}
                    chats::SendState::Sent => {
                        let read = row.id <= read_outbox;
                        if is_v2 {
                            appearance::draw_checkmarks_v2(p, center + vec2(0.5, 0.0), read, white);
                        } else {
                            appearance::draw_checkmarks(p, center, read, white);
                        }
                    }
                }
            }
        (comments_chip, retry_rect)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &self,
        ui: &Ui,
        history: Rect,
        top: f32,
        row: &MessageRow,
        image: Option<&TextureHandle>,
        sender_avatar: Option<&TextureHandle>,
        read_outbox: i32,
        highlight_alpha: f32,
        theme: Theme,
        audio: AudioDisplay,
        reply_image: Option<&TextureHandle>,
        album_media: Option<(&[MessageRow], &[Option<TextureHandle>])>,
        selecting: bool,
        selected: bool,
    ) -> PaintOutput {
        let p = ui.painter();
        let is_v2 = theme::is_visual_v2(ui.ctx());
        let colors = theme.colors;
        let column = bubble_column_rect(history, is_v2, theme);
        let mut top = top;

        if let Some(day) = &self.day {
            let pill_center_y = date_pill_center_offset(is_v2);
            // The day pill fades out as it scrolls up under the sticky one.
            let alpha = ((top + pill_center_y - history.top()) / 20.0).clamp(0.0, 1.0);
            if alpha > 0.0 {
                let mut faded = p.clone();
                faded.set_opacity(alpha);
                paint_date_pill(&faded, column.center().x, top + pill_center_y, day, theme);
            }
            top += if is_v2 {
                V2_DATE_PILL_SLOT_HEIGHT
            } else {
                V1_DATE_PILL_SLOT_HEIGHT
            };
        }
        if self.unread_divider {
            paint_unread_divider(p, column, top + UNREAD_DIVIDER_HEIGHT * 0.5, theme, is_v2);
            top += UNREAD_DIVIDER_HEIGHT + UNREAD_DIVIDER_GAP;
        }

        if let Some(label) = &self.service {
            let rect = Rect::from_center_size(
                pos2(column.center().x, top + self.height * 0.5),
                vec2(self.width, self.height),
            );
            let service_radius = if is_v2 {
                WebV2Metrics::from_theme(&theme).date_pill_radius.round() as u8
            } else {
                12
            };
            p.rect_filled(rect, service_radius, colors.msg_service_bg);
            let icon_pad = self.service_icon.map_or(0.0, |_| 18.0);
            let text_x = rect.center().x - (label.size().x + icon_pad) * 0.5;
            p.galley(
                pos2(text_x + icon_pad, rect.center().y - label.size().y * 0.5),
                label.clone(),
                if is_v2 {
                    colors.window_fg_active
                } else {
                    colors.window_fg
                },
            );
            if let Some(icon) = self.service_icon {
                icons::draw(
                    p,
                    pos2(text_x + 7.0, rect.center().y),
                    icon,
                    14.0,
                    if is_v2 {
                        colors.window_fg_active
                    } else {
                        colors.window_bg_active
                    },
                );
            }
            return PaintOutput {
                bounds: rect,
                media_rect: None,
                video_controls_rect: None,
                reply_rect: None,
                forward_avatar_rect: None,
                comments_chip: None,
                reactions: Vec::new(),
                buttons: Vec::new(),
                body_rect: None,
                links: Vec::new(),
                add_contact_rect: None,
                media_cells: Vec::new(),
                audio_play_rect: None,
                audio_seek_rect: None,
                audio_speed_rect: None,
                audio_prev_rect: None,
                audio_next_rect: None,
                copy_code: Vec::new(),
                // Service pills are status text, not messages to select.
                selection_checkbox: None,
                retry_rect: None,
                poll_vote: None,
            };
        }

        let x = bubble_horizontal_x(
            column,
            self.width,
            self.left_aligned,
            self.group,
            is_v2,
            theme,
        );
        let rect = Rect::from_min_size(pos2(x, top), vec2(self.width, self.height));

        let corners = bubble_corners(
            self.left_aligned,
            self.attached_top,
            self.tail,
            self.standalone_media,
            is_v2,
            theme,
        );

        let bubble_fill = if row.outgoing {
            colors.msg_out_bg
        } else {
            colors.msg_in_bg
        };
        let deleted = row.send_state == chats::SendState::Deleted;
        let bubble_fill = if deleted { deleted_tint(bubble_fill, theme) } else { bubble_fill };

        if is_v2 && selected {
            let row_rect = v2_selection_row_rect(history, rect, self.buttons_height);
            p.rect_filled(row_rect, 0, colors.msg_select_overlay);
        }

        if self.avatar {
            let area = sender_avatar_rect(column, rect.bottom(), self.left_aligned, is_v2, theme);
            let av_r = area.width() * 0.5;
            if let Some(tex) = sender_avatar {
                egui::Image::new((tex.id(), area.size()))
                    .corner_radius(av_r.round() as u8)
                    .paint_at(ui, area);
            } else {
                appearance::draw_initials_avatar(
                    p,
                    area.center(),
                    av_r,
                    row.sender_id.unwrap_or(row.peer_id),
                    &row.sender_name,
                );
            }
        }

        let mut reply_rect = None;
        let mut forward_avatar_rect = None;
        let mut card_links: Vec<(Rect, String)> = Vec::new();
        let mut add_contact_rect = None;
        let mut comments_chip = None;
        let mut body_rect = None;
        let mut media_rect = None;
        let mut reaction_rects = Vec::new();
        let mut button_rects = Vec::new();
        let mut media_cells = Vec::new();
        let mut audio_play_rect = None;
        let mut audio_seek_rect = None;
        let mut audio_speed_rect = None;
        let mut audio_prev_rect = None;
        let mut audio_next_rect = None;
        let mut copy_code = Vec::new();
        let mut retry_rect = None;
        let mut poll_vote = None;

        if self.standalone_media && self.body.is_some() && self.album.is_none() {
            let area = Rect::from_min_size(rect.min, vec2(rect.width(), rect.width()));
            let clicked = ui.interact(area, ui.id().with(("single-emoji", row.peer_id, row.id)),
                egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
            if let Some(texture) = crate::sticker_anim::single_frame(
                ui.ctx(), row, self.emoji.first().map(|span| span.document_id), area.width(), clicked,
            ) {
                egui::Image::new((texture.id(), area.size())).paint_at(ui, area);
            } else {
                p.text(area.center(), Align2::CENTER_CENTER, &row.text,
                    egui::FontId::proportional(area.width() * 0.65), colors.window_fg);
            }
            (comments_chip, retry_rect) = self.paint_media_time_pill(ui, rect, row, read_outbox, theme);
        } else if self.standalone_media {
            media_rect = Some(rect);
            if row.kind == "sticker" {
                // Animated (tgs) stickers play here; the static preview is
                // the fallback while frames load or animation is unavailable.
                let animated = crate::sticker_anim::bubble_frame(ui.ctx(), rect, row);
                paint_media_box(ui, rect, row, animated.as_ref().or(image), CornerRadius::ZERO, theme);
            } else if row.kind == "round" {
                paint_media_box(ui, rect, row, image, CornerRadius::ZERO, theme);
            } else {
                if is_v2 {
                    paint_v2_bubble_shadow(p, rect, corners, None);
                }
                p.rect_filled(rect, corners, colors.msg_in_bg);
            }
            if let (Some((album_rows, album_images)), Some(album)) = (album_media, self.album.as_ref()) {
                let mut bounds: Option<Rect> = None;
                for ((member, image), cell) in album_rows.iter().zip(album_images).zip(&album.cells) {
                    let cell_rect = Rect::from_min_size(rect.min + cell.offset, cell.size);
                    paint_media_box(ui, cell_rect, member, image.as_ref(), cell.corners, theme);
                    media_cells.push((cell_rect, member.id));
                    bounds = Some(bounds.map_or(cell_rect, |b| b.union(cell_rect)));
                }
                media_rect = bounds.or(media_rect);
            } else if !matches!(row.kind.as_str(), "sticker" | "round") && let Some(tex) = image {
                let size = tex.size_vec2();
                let scale = (rect.width() / size.x).max(rect.height() / size.y);
                let visible = rect.size() / (size * scale);
                let uv = Rect::from_center_size(pos2(0.5, 0.5), visible);
                egui::Image::new((tex.id(), rect.size()))
                    .uv(uv)
                    .corner_radius(corners)
                    .paint_at(ui, rect);
            }
            // tdesktop keeps the media time pill visible, except on stickers,
            // which only show it while hovered.
            // A deleted one always shows it: the pill carries the mark.
            if deleted && !matches!(row.kind.as_str(), "sticker" | "round") {
                p.rect_filled(rect, corners, colors.attention_button_fg.gamma_multiply(DELETED_TINT));
            }
            if row.kind != "sticker" || deleted || ui.rect_contains_pointer(rect) {
                (comments_chip, retry_rect) =
                    self.paint_media_time_pill(ui, rect, row, read_outbox, theme);
            }
        } else {
            let bare_sticker = transparent_media(row);
            if is_v2 && !bare_sticker {
                paint_v2_bubble_shadow(p, rect, corners, self.tail.then_some(!self.left_aligned));
            }
            if !bare_sticker {
                p.rect_filled(rect, corners, bubble_fill);
            }
            if self.tail && !is_v2 && !bare_sticker {
                appearance::draw_bubble_tail(p, rect, !self.left_aligned, bubble_fill);
            }

            let classic_aspect_media = self.media > 0.0
                && matches!(row.kind.as_str(), "photo" | "gif" | "video")
                && !self.preview_large;
            let classic_media_at_top = classic_aspect_media
                && self.forward.is_none()
                && self.sender.is_none()
                && self.reply_name.is_none();
            let inner_x = x + if bare_sticker { 0.0 } else { self.pad_x };
            let inner_w = rect.width() - if bare_sticker { 0.0 } else { self.pad_x * 2.0 };
            let mut y = top + if bare_sticker || classic_media_at_top { 0.0 } else { self.pad_y };

            let compact_header = bare_sticker && (self.forward.is_some() || (is_v2 && self.sender.is_some()));
            let label_x = if compact_header {
                let height = self.sender.as_ref().map_or(0.0, |g| g.size().y + 3.0)
                    + self.forward.as_ref().map_or(0.0, |g| g.size().y + 3.0);
                let label_width = if self.rank.is_some() {
                    inner_w
                } else {
                    let name = self.sender.as_ref().map_or(0.0, |g| g.size().x);
                    let source = self.forward.as_ref().map_or(0.0, |g| g.size().x);
                    (name.max(source) + 12.0).min(inner_w)
                };
                let header = Rect::from_min_size(pos2(inner_x, y), vec2(label_width, height + 5.0));
                p.rect_filled(header, 7, bubble_fill);
                y += 4.0;
                inner_x + 6.0
            } else {
                inner_x
            };
            if let Some(forward) = &self.forward {
                p.galley(pos2(label_x, y), forward.clone(), colors.window_active_text_fg);
                if row.forward_id != 0 {
                    // The cursor before the name's first letter ends the gap.
                    let name = egui::text::CCursor::new(FORWARD_PREFIX.chars().count());
                    let right = label_x + forward.pos_from_cursor(name).left() - 4.0;
                    let area = Rect::from_center_size(
                        pos2(right - FORWARD_AVATAR * 0.5, y + forward.size().y * 0.5),
                        egui::Vec2::splat(FORWARD_AVATAR),
                    );
                    appearance::draw_initials_avatar(p, area.center(), FORWARD_AVATAR * 0.5, row.forward_id, &row.forward_from);
                    forward_avatar_rect = Some(area);
                }
                y += forward.size().y + 3.0;
            }
            if let Some(sender) = &self.sender {
                p.galley(pos2(label_x, y), sender.clone(), colors.window_active_text_fg);
                if let Some(rank) = &self.rank {
                    let rx = (rect.right() - self.pad_x - rank.size().x)
                        .max(label_x + sender.size().x + 8.0);
                    let pill = Rect::from_min_max(
                        pos2(rx - 6.0, y - 2.0),
                        pos2(rx + rank.size().x + 6.0, y + rank.size().y + 3.0),
                    );
                    p.rect_filled(pill, 4.0, self.rank_color.gamma_multiply(0.14));
                    p.galley(pos2(rx, y + 1.0), rank.clone(), self.rank_color);
                }
                y += sender.size().y + 3.0;
            }

            if compact_header {
                y += 6.0;
            }
            let side_sticker_reply = bare_sticker
                && !self.sticker_reply_stacked
                && self.reply_name.is_some();
            let mut side_reply_bottom = None;
            if let (Some(rn), Some(rt)) = (&self.reply_name, &self.reply_text) {
                let rh = reply_height(self.reply_name.as_ref(), self.reply_text.as_ref(), self.reply_thumb);
                let reply_width = if bare_sticker {
                    if self.sticker_reply_stacked {
                        inner_w
                    } else {
                        (inner_w - self.media_width - SIDE_REPLY_GAP).max(40.0)
                    }
                } else {
                    inner_w
                };
                // The media hugs the chat's edge and the quote faces the middle,
                // whichever side the settings put these messages on.
                let reply_x = if side_sticker_reply && self.left_aligned {
                    (rect.right() - reply_width).max(inner_x)
                } else {
                    inner_x
                };
                let area = Rect::from_min_size(pos2(reply_x, y), vec2(reply_width, rh));
                let rstyle = reply_box_style(row.outgoing, self.reply_color, is_v2, colors);
                if bare_sticker {
                    // Some themes tint the bubble with a translucent quote;
                    // there is no bubble here, so bring its color along.
                    p.rect_filled(area, rstyle.radius, bubble_fill);
                }
                p.rect_filled(area, rstyle.radius, rstyle.bg);
                p.rect_filled(
                    Rect::from_min_size(area.min, vec2(rstyle.bar_width, area.height())),
                    rstyle.bar_radius,
                    rstyle.bar_color,
                );
                // Desktop places the thumbnail before the quote, Web after it.
                let thumb_left = self.reply_thumb && !is_v2;
                let text_x = area.left() + if thumb_left { 54.0 } else { 8.0 };
                let clip_rect = Rect::from_min_max(
                    pos2(text_x - 3.0, area.top()),
                    pos2(area.right() - if self.reply_thumb && is_v2 { 48.0 } else { 5.0 }, area.bottom()),
                );
                let clip = p.with_clip_rect(clip_rect);
                clip.galley(pos2(text_x, y + 3.0), rn.clone(), rstyle.bar_color);
                clip.galley(
                    pos2(text_x, y + 3.0 + rn.size().y + 1.0),
                    rt.clone(),
                    rstyle.text_color,
                );
                reply_rect = Some(area);
                if self.reply_thumb {
                    let thumb = Rect::from_min_size(
                        pos2(if thumb_left { area.left() + 8.0 } else { area.right() - 43.0 }, area.top() + (rh - 40.0) * 0.5),
                        vec2(40.0, 40.0),
                    );
                    p.rect_filled(thumb, 4, colors.history_bg);
                    if let Some(tex) = reply_image {
                        let size = tex.size_vec2();
                        if self.reply_thumb_sticker {
                            let scale = (thumb.width() / size.x).min(thumb.height() / size.y);
                            let image_size = size * scale;
                            egui::Image::new((tex.id(), image_size))
                                .paint_at(ui, Rect::from_center_size(thumb.center(), image_size));
                        } else {
                            let scale = (thumb.width() / size.x).max(thumb.height() / size.y);
                            egui::Image::new((tex.id(), thumb.size()))
                                .uv(Rect::from_center_size(pos2(0.5, 0.5), thumb.size() / (size * scale)))
                                .corner_radius(4)
                                .paint_at(ui, thumb);
                        }
                    }
                }
                if side_sticker_reply {
                    side_reply_bottom = Some(y + rh);
                } else {
                    y += rh + if bare_sticker && !is_v2 { 10.0 } else { 5.0 };
                }
            }

            let is_preview = !self.preview.is_empty();
            if self.media > 0.0 && (!is_preview || album_media.is_some()) {
                let media_width = self.media_width;
                let media_x = if classic_aspect_media {
                    rect.left() + (rect.width() - media_width) * 0.5
                } else if bare_sticker && !self.left_aligned {
                    rect.right() - media_width
                } else {
                    inner_x
                };
                let area = Rect::from_min_size(pos2(media_x, y), vec2(media_width, self.media));
                if let (Some((album_rows, album_images)), Some(album)) =
                    (album_media, self.album.as_ref())
                {
                    let last_cell = album.cells.len().saturating_sub(1);
                    for (cell_index, ((member, image), cell)) in album_rows
                        .iter()
                        .zip(album_images)
                        .zip(&album.cells)
                        .enumerate()
                    {
                        let cell_rect = Rect::from_min_size(
                            pos2(inner_x, y) + cell.offset,
                            cell.size,
                        );
                        paint_media_box(ui, cell_rect, member, image.as_ref(), cell.corners, theme);
                        media_cells.push((cell_rect, member.id));
                        media_rect = Some(media_rect.map_or(cell_rect, |bounds: Rect| {
                            bounds.union(cell_rect)
                        }));
                        // tdesktop's overflow tile: scrim + "+N" over the
                        // last visible cell when the album has more media.
                        if cell_index == last_cell
                            && album.overflow.is_some()
                            && let Some(text) = album.overflow_text.as_ref()
                        {
                            p.rect_filled(cell_rect, cell.corners, Color32::from_black_alpha(110));
                            p.galley(
                                pos2(
                                    cell_rect.center().x - text.size().x * 0.5,
                                    cell_rect.center().y - text.size().y * 0.5,
                                ),
                                text.clone(),
                                Color32::WHITE,
                            );
                        }
                    }
                } else {
                    // Captioned stickers animate too; the static preview is
                    // the fallback while frames load or animation is out of
                    // reach (`bubble_frame` gates on the sticker kind).
                    let animated = crate::sticker_anim::bubble_frame(ui.ctx(), area, row);
                    // Web K: captioned media sits flush at the bubble top.
                    let flush = is_v2
                        && row.kind != "sticker"
                        && self.forward.is_none()
                        && self.sender.is_none()
                        && self.reply_name.is_none()
                        && self.body.is_some()
                        && y <= top + self.pad_y + 0.5;
                    let (area, radius) = if classic_aspect_media
                        && classic_media_at_top
                        && media_width >= rect.width() - 0.5
                    {
                        (
                            area,
                            CornerRadius {
                                nw: corners.nw,
                                ne: corners.ne,
                                sw: 0,
                                se: 0,
                            },
                        )
                    } else if classic_aspect_media
                        && self.body.is_none()
                        && self.reactions.is_empty()
                        && media_width >= rect.width() - 0.5
                    {
                        (
                            area,
                            CornerRadius { nw: 0, ne: 0, sw: corners.sw, se: corners.se },
                        )
                    } else if classic_aspect_media && media_width >= rect.width() - 0.5 {
                        (area, CornerRadius::ZERO)
                    } else if classic_aspect_media {
                        (area, CornerRadius::same(8))
                    } else if flush {
                        (
                            Rect::from_min_max(rect.left_top(), pos2(rect.right(), area.bottom())),
                            CornerRadius { nw: corners.nw, ne: corners.ne, sw: 0, se: 0 },
                        )
                    } else {
                        (area, CornerRadius::same(8))
                    };
                    paint_media_box(
                        ui,
                        area,
                        row,
                        animated.as_ref().or(image),
                        if bare_sticker { CornerRadius::ZERO } else { radius },
                        theme,
                    );
                    media_rect = Some(area);
        if self.overlay_time && (row.kind != "sticker" || ui.rect_contains_pointer(area)) {
            (comments_chip, retry_rect) =
                self.paint_media_time_pill(ui, area, row, read_outbox, theme);
        }
                }
                y += self.media + if self.body.is_some() { 6.0 } else { 4.0 };
                if side_sticker_reply && let Some(reply_bottom) = side_reply_bottom {
                    y = y.max(reply_bottom + 4.0);
                }
            }

            if let Some(card) = &self.document_card {
                let card_rect = Rect::from_min_size(
                    pos2(inner_x, y),
                    vec2(inner_w.min(card.width), DocumentCard::HEIGHT),
                );
                let card_fill = if row.outgoing {
                    colors.reply_out_bg
                } else {
                    colors.reply_in_bg
                };
                if is_v2 {
                    p.rect_filled(card_rect, 8, card_fill);
                    let tile = Rect::from_min_size(
                        pos2(card_rect.left() + 5.0, card_rect.top() + 5.0),
                        vec2(38.0, 38.0),
                    );
                    p.rect_filled(tile, 7, card.icon_color.gamma_multiply(0.16));
                    icons::draw(p, tile.center(), Icon::File, 23.0, card.icon_color);
                    let text_x = tile.right() + 9.0;
                    p.galley(
                        pos2(text_x, card_rect.top() + 8.0),
                        card.file_name.clone(),
                        colors.window_fg,
                    );
                    p.galley(
                        pos2(text_x, card_rect.top() + 27.0),
                        card.details.clone(),
                        colors.dialogs_text_fg,
                    );
                } else {
                    // tdesktop file row: no card, a 44px blue circle with the
                    // download arrow (file glyph once saved), name and size.
                    let center = pos2(card_rect.left() + 22.0, card_rect.center().y);
                    p.circle_filled(center, 22.0, DOCUMENT_CIRCLE_BG);
                    if card.saved {
                        icons::draw(p, center, Icon::File, 22.0, Color32::WHITE);
                    } else {
                        let stroke = Stroke::new(2.2, Color32::WHITE);
                        p.line_segment([center + vec2(0.0, -8.0), center + vec2(0.0, 7.0)], stroke);
                        p.add(Shape::line(
                            vec![
                                center + vec2(-6.0, 1.5),
                                center + vec2(0.0, 7.5),
                                center + vec2(6.0, 1.5),
                            ],
                            stroke,
                        ));
                    }
                    let text_x = card_rect.left() + 44.0 + 12.0;
                    p.galley(
                        pos2(text_x, card_rect.top() + 4.0),
                        card.file_name.clone(),
                        colors.window_fg,
                    );
                    p.galley(
                        pos2(text_x, card_rect.top() + 26.0),
                        card.details.clone(),
                        if row.outgoing { colors.msg_out_date_fg } else { colors.msg_in_date_fg },
                    );
                }
                y += DocumentCard::HEIGHT + if self.body.is_some() { 6.0 } else { 4.0 };
            }

            if let Some(card) = &self.special_media_card {
                let card_height = card.height();
                let card_rect = Rect::from_min_size(
                    pos2(inner_x, y),
                    vec2(inner_w.min(card.width), card_height),
                );
                let card_fill = if row.outgoing {
                    colors.reply_out_bg
                } else {
                    colors.reply_in_bg
                };
                p.rect_filled(card_rect, 8, card_fill);
                if let Some((map_h, url)) = &card.map {
                    let map_rect = Rect::from_min_size(card_rect.min, vec2(card_rect.width(), *map_h));
                    p.rect_filled(map_rect, CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, card.icon_color.gamma_multiply(0.10));
                    let grid = Stroke::new(1.0, card.icon_color.gamma_multiply(0.12));
                    let mut x = map_rect.left() + 28.0;
                    while x < map_rect.right() { p.line_segment([pos2(x, map_rect.top()), pos2(x, map_rect.bottom())], grid); x += 28.0; }
                    let mut y_grid = map_rect.top() + 28.0;
                    while y_grid < map_rect.bottom() { p.line_segment([pos2(map_rect.left(), y_grid), pos2(map_rect.right(), y_grid)], grid); y_grid += 28.0; }
                    let road = Stroke::new(4.0, card.icon_color.gamma_multiply(0.22));
                    p.line_segment([pos2(map_rect.left(), map_rect.center().y), pos2(map_rect.right(), map_rect.top())], road);
                    p.line_segment([pos2(map_rect.left() + map_rect.width() * 0.25, map_rect.top()), pos2(map_rect.left() + map_rect.width() * 0.70, map_rect.bottom())], road);
                    let c = map_rect.center();
                    p.circle_filled(c + vec2(0.0, 2.0), 4.0, card.icon_color.gamma_multiply(0.35));
                    icons::draw(p, c - vec2(0.0, 14.0), Icon::Location, 32.0, card.icon_color);
                    p.galley(pos2(card_rect.left() + 10.0, map_rect.bottom() + 8.0), card.title.clone(), colors.window_fg);
                    if let Some(detail) = &card.detail { p.galley(pos2(card_rect.left() + 10.0, map_rect.bottom() + 8.0 + card.title.size().y + 2.0), detail.clone(), colors.dialogs_text_fg); }
                    if let Some(url) = url { card_links.push((card_rect, url.clone())); }
                } else if let Some(c) = &card.contact {
                    appearance::draw_initials_avatar(p, pos2(card_rect.left() + 32.0, card_rect.top() + 32.0), 22.0, c.avatar_id, &c.avatar_name);
                    p.galley(pos2(card_rect.left() + 64.0, card_rect.top() + 12.0), card.title.clone(), colors.window_fg);
                    if let Some(detail) = &card.detail { p.galley(pos2(card_rect.left() + 64.0, card_rect.top() + 34.0), detail.clone(), colors.dialogs_text_fg); }
                    let has_buttons = c.message_label.is_some() || c.add_label.is_some();
                    if has_buttons {
                        p.hline(card_rect.left()..=card_rect.right(), card_rect.top() + 64.0, Stroke::new(1.0, card.icon_color.gamma_multiply(0.2)));
                        let row_rect = Rect::from_min_max(pos2(card_rect.left(), card_rect.top() + 64.0), card_rect.max);
                        let both = c.message_label.is_some() && c.add_label.is_some();
                        let (message_slot, add_slot) = if both {
                            let mid = row_rect.center().x;
                            (Some(Rect::from_min_max(row_rect.min, pos2(mid, row_rect.bottom()))), Some(Rect::from_min_max(pos2(mid, row_rect.top()), row_rect.max)))
                        } else if c.message_label.is_some() { (Some(row_rect), None) } else { (None, Some(row_rect)) };
                        if let (Some(slot), Some(label), Some(url)) = (message_slot, &c.message_label, &c.message_url) {
                            p.galley(slot.center() - label.size() * 0.5, label.clone(), card.icon_color);
                            card_links.push((slot, url.clone()));
                        }
                        if let (Some(slot), Some(label)) = (add_slot, &c.add_label) {
                            p.galley(slot.center() - label.size() * 0.5, label.clone(), card.icon_color);
                            add_contact_rect = Some(slot);
                        }
                    }
                } else {
                    let tile = Rect::from_center_size(pos2(card_rect.left() + 25.0, card_rect.center().y), vec2(40.0, 40.0));
                    p.rect_filled(tile, 8, card.icon_color.gamma_multiply(0.16));
                    icons::draw(p, tile.center(), card.icon, 24.0, card.icon_color);
                    let text_x = tile.right() + 9.0;
                    if let Some(detail) = &card.detail {
                        p.galley(pos2(text_x, card_rect.top() + 10.0), card.title.clone(), colors.window_fg);
                        p.galley(pos2(text_x, card_rect.top() + 32.0), detail.clone(), colors.dialogs_text_fg);
                    } else { p.galley(pos2(text_x, card_rect.center().y - card.title.size().y * 0.5), card.title.clone(), colors.window_fg); }
                }
                y += card_height + if self.body.is_some() { 6.0 } else { 4.0 };
            }


            if let Some(body) = &self.body {
                let origin = pos2(inner_x, y);
                let mut marks = mark_rects(body, &self.marks, origin);
                // A code block's box also covers the language over it.
                let labels: Vec<_> = marks.extract_if(.., |mark| mark.3 == "language").collect();
                for (_, end, label, _) in labels {
                    if let Some(code) = marks.iter_mut().filter(|mark| mark.3 == "pre" && mark.0 >= end).min_by_key(|mark| mark.0) {
                        code.2 = code.2.union(label);
                    }
                }
                let (code_bg, spoiler_bg, bar_color, block_bg, mono_fg) = if row.outgoing {
                    (colors.code_out_bg, colors.spoiler_out_bg, colors.msg_out_reply_bar_color, colors.reply_out_bg, colors.msg_out_mono_fg)
                } else {
                    (colors.code_in_bg, colors.spoiler_in_bg, colors.msg_in_reply_bar_color, colors.reply_in_bg, colors.msg_in_mono_fg)
                };
                for (_, _, rect, kind) in marks.iter().filter(|mark| matches!(mark.3, "pre" | "quote")) {
                    let bg = if *kind == "pre" { code_bg } else { block_bg };
                    p.rect_filled(rect.expand2(vec2(4.0, 1.0)), 6, bg);
                }
                // Search matches sit behind the text; the active one stands out.
                let search_marks = mark_rects(body, &self.search_marks, origin);
                for &(_, _, rect, active) in &search_marks {
                    let bg = if active {
                        colors.search_highlight_active_bg
                    } else {
                        colors.search_highlight_bg
                    };
                    p.rect_filled(rect.expand2(vec2(1.5, 1.5)), 3, bg);
                }
                let b_rect = Rect::from_min_size(origin, body.size());
                let animated_single_emoji = !is_v2
                    && self.large_emoji
                    && row.kind == "text"
                    && !self.standalone_media
                    && self.preview.is_empty()
                    && self.poll_card.is_none()
                    && self.special_media_card.is_none()
                    && self.document_card.is_none()
                    && !self.has_spoiler
                    && self.marks.is_empty()
                    && self.links.is_empty()
                    && single_emoji(&row.text);
                if animated_single_emoji {
                    let side = body.size().x.min(body.size().y);
                    let area = Rect::from_center_size(b_rect.center(), vec2(side, side));
                    let clicked = ui
                        .interact(
                            area,
                            ui.id().with(("single-emoji", row.peer_id, row.id)),
                            egui::Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked();
                    if let Some(texture) = crate::sticker_anim::single_frame(
                        ui.ctx(),
                        row,
                        self.emoji.first().map(|span| span.document_id),
                        side,
                        clicked,
                    ) {
                        egui::Image::new((texture.id(), area.size())).paint_at(ui, area);
                    } else {
                        p.galley(origin, body.clone(), colors.window_fg);
                        // Animated custom emoji replace their alt glyphs once
                        // a frame exists; until then the glyph is the fallback.
                        paint_custom_emoji(ui, &body, &self.emoji, origin, bubble_fill, &marks);
                    }
                } else {
                    p.galley(origin, body.clone(), colors.window_fg);
                    // Animated custom emoji replace their alt glyphs once a
                    // frame exists; until then the glyph is the fallback.
                    paint_custom_emoji(ui, &body, &self.emoji, origin, bubble_fill, &marks);
                }
                body_rect = Some(b_rect);
                for &(start, end, rect, kind) in &marks {
                    match kind {
                        "pre" => {
                            let button = Rect::from_min_size(rect.right_top() + vec2(-14.0, -4.0), vec2(20.0, 20.0));
                            p.rect_filled(button, 5, block_bg);
                            icons::draw(p, button.center(), Icon::Copy, 12.0, mono_fg);
                            copy_code.push((button, body.job.text[start..end].to_owned()));
                        }
                        "quote" => {
                            p.rect_filled(
                                Rect::from_min_size(pos2(rect.left() - 5.0, rect.top()), vec2(2.5, rect.height())),
                                2,
                                bar_color,
                            );
                        }
                        // A hidden spoiler is a rounded cover with a passing shimmer, as in tdesktop.
                        _ if self.spoiler_hidden => {
                            let area = rect.shrink2(vec2(-1.0, 1.5));
                            p.rect_filled(area, 3, spoiler_bg);
                            if crate::power::effects_allowed(p.ctx()) {
                                let band = 22.0;
                                let travel = area.width() + band * 2.0;
                                let x = area.left() - band + (p.ctx().input(|input| input.time) as f32 * 55.0) % travel;
                                p.with_clip_rect(area).add(Shape::convex_polygon(
                                    vec![
                                        pos2(x, area.top()),
                                        pos2(x + band, area.top()),
                                        pos2(x + band - 8.0, area.bottom()),
                                        pos2(x - 8.0, area.bottom()),
                                    ],
                                    colors.window_fg.gamma_multiply(0.10),
                                    Stroke::NONE,
                                ));
                                p.ctx().request_repaint();
                            }
                        }
                        // Just revealed: the cover dissolves instead of vanishing.
                        "spoiler" => {
                            let id = spoiler_reveal_id(row.peer_id, row.id);
                            if !crate::power::effects_allowed(p.ctx()) {
                                p.ctx().data_mut(|d| d.remove::<f64>(id));
                            } else {
                                let now = p.ctx().input(|input| input.time);
                                if let Some(at) = p.ctx().data(|d| d.get_temp::<f64>(id)) {
                                    let t = ((now - at) as f32 / 0.5).clamp(0.0, 1.0);
                                    if t < 1.0 {
                                        let area = rect.shrink2(vec2(-1.0, 1.5));
                                        p.rect_filled(area, 3, spoiler_bg.gamma_multiply(1.0 - crate::motion::ease(t)));
                                        p.ctx().request_repaint();
                                    } else {
                                        p.ctx().data_mut(|d| d.remove::<f64>(id));
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                y += body.size().y + 2.0;
            }

            if let Some(voice) = &self.voice_message {
                let (active, inactive) = if row.outgoing {
                    (
                        colors.msg_waveform_out_active_fg,
                        colors.msg_waveform_out_inactive_fg,
                    )
                } else {
                    (
                        colors.msg_waveform_in_active_fg,
                        colors.msg_waveform_in_inactive_fg,
                    )
                };
                let audio_rects = paint_voice_message(
                    ui,
                    pos2(inner_x, y),
                    voice.width().min(inner_w),
                    voice,
                    active,
                    inactive,
                    audio,
                    image,
                    appearance::peer_name_color(&colors, row.sender_id.unwrap_or(row.peer_id)),
                    // Outgoing buttons are light: the glyph takes the bubble color.
                    if row.outgoing { colors.msg_out_bg } else { Color32::WHITE },
                );
                audio_play_rect = audio_rects.play;
                audio_seek_rect = audio_rects.seek;
                // v2: speed lives only in the top audio player, as in Web A.
                audio_speed_rect = audio_rects
                    .speed
                    .filter(|_| !crate::theme::is_visual_v2(ui.ctx()));
                audio_prev_rect = audio_rects.prev;
                audio_next_rect = audio_rects.next;
                y += voice.height() + 4.0;
            }

            if let Some(card) = &self.poll_card {
                let card_width = card.width.min(inner_w);
                let card_rect = Rect::from_min_size(
                    pos2(inner_x, y),
                    vec2(card_width, card.height),
                );
                let card_fill = if row.outgoing {
                    colors.reply_out_bg
                } else {
                    colors.reply_in_bg
                };
                p.rect_filled(card_rect, 8, card_fill);
                let content_x = card_rect.left() + 12.0;
                let content_width = (card_rect.width() - 24.0).max(40.0);
                let mut card_y = card_rect.top() + 10.0;
                p.galley(pos2(content_x, card_y), card.heading.clone(), colors.window_active_text_fg);
                card_y += card.heading.size().y + 7.0;
                p.galley(pos2(content_x, card_y), card.question.clone(), colors.window_fg);
                card_y += card.question.size().y + 10.0;
                // The user's own choice rides the poll peer's color, like
                // tdesktop's chosen poll bar.
                let accent = appearance::peer_name_color(&colors, row.sender_id.unwrap_or_default());
                let indent = if card.votable { 26.0 } else { 0.0 };
                let actual: Vec<usize> = card
                    .options
                    .iter()
                    .enumerate()
                    .filter(|(_, option)| option.chosen)
                    .map(|(index, _)| index)
                    .collect();
                let pending_id = ui.scope_id().with((row.peer_id, row.id, "poll-pending"));
                let pending = ui
                    .data(|data| data.get_temp::<(Vec<usize>, Vec<usize>)>(pending_id))
                    .filter(|(base, _)| *base == actual);
                let checked = |index: usize| {
                    pending.as_ref().map_or(actual.contains(&index), |(_, chosen)| {
                        chosen.contains(&index)
                    })
                };
                for (index, option) in card.options.iter().enumerate() {
                    let row_rect = Rect::from_min_size(
                        pos2(content_x, card_y),
                        vec2(content_width, option.height),
                    );
                    let pad = if option.fraction.is_some() { 5.0 } else { 0.0 };
                    let block_top = row_rect.top() + pad;
                    let mut bar_tint = None;
                    let mut bar_covers_percent = false;
                    if card.votable && !selecting {
                        let response = ui.interact(
                            row_rect,
                            ui.scope_id().with((row.peer_id, row.id, "poll-option", index)),
                            egui::Sense::click(),
                        );
                        if response.hovered() {
                            p.rect_filled(row_rect, 6, colors.window_fg.gamma_multiply(0.06));
                        }
                        if response.clicked() {
                            poll_vote = if card.multiple_choice {
                                // Checkboxes collect locally until Enviar.
                                let mut chosen = pending
                                    .as_ref()
                                    .map_or_else(|| actual.clone(), |(_, chosen)| chosen.clone());
                                if checked(index) {
                                    chosen.retain(|item| *item != index);
                                } else if !chosen.contains(&index) {
                                    chosen.push(index);
                                }
                                chosen.sort();
                                ui.data_mut(|data| {
                                    data.insert_temp(pending_id, (actual.clone(), chosen.clone()))
                                });
                                None
                            } else if option.chosen {
                                // A second click on the chosen answer retracts it.
                                Some(Vec::new())
                            } else {
                                Some(vec![index])
                            };
                        }
                    }
                    if let Some(fraction) = option.fraction {
                        // The chosen bar always reaches past its text, so the
                        // white-on-accent tint stays readable.
                        let width = (content_width * fraction)
                            .round()
                            .max(if option.chosen { option.text_cover } else { 0.0 })
                            .min(content_width);
                        let bar = Rect::from_min_size(row_rect.min, vec2(width, row_rect.height()));
                        if option.chosen {
                            p.rect_filled(bar, 6, accent);
                        } else {
                            p.rect_filled(bar, 6, colors.window_fg.gamma_multiply(0.12));
                        }
                        let covered = option.chosen
                            && width >= indent + option.label.size().x.max(
                                option.result.as_ref().map_or(0.0, |result| result.size().x),
                            );
                        bar_tint = covered.then_some(Color32::WHITE);
                        bar_covers_percent = option.chosen
                            && width
                                >= content_width
                                    - option.percent.as_ref().map_or(0.0, |p| p.size().x);
                    }
                    if card.votable {
                        let center = pos2(
                            content_x + 10.0,
                            block_top + option.label.size().y.max(16.0) * 0.5,
                        );
                        let marked = option.chosen || (card.multiple_choice && checked(index));
                        if card.multiple_choice {
                            let square = Rect::from_center_size(center, vec2(16.0, 16.0));
                            if marked {
                                p.rect_filled(square, 4, accent);
                                let mark = [
                                    pos2(center.x - 3.5, center.y + 0.5),
                                    pos2(center.x - 1.0, center.y + 3.0),
                                    pos2(center.x + 4.0, center.y - 3.0),
                                ];
                                p.add(Shape::line(
                                    mark.to_vec(),
                                    Stroke::new(1.8, Color32::WHITE),
                                ));
                            } else {
                                p.rect_stroke(
                                    square,
                                    4,
                                    Stroke::new(1.5, colors.dialogs_text_fg),
                                    egui::StrokeKind::Inside,
                                );
                            }
                        } else {
                            p.circle_stroke(center, 7.0, Stroke::new(1.5, colors.dialogs_text_fg));
                            if marked {
                                p.circle_filled(center, 3.5, accent);
                            }
                        }
                    }
                    let on_bar = bar_tint.is_some();
                    let label_color = if let Some(tint) = bar_tint {
                        tint
                    } else if option.chosen || option.correct {
                        colors.window_active_text_fg
                    } else {
                        colors.window_fg
                    };
                    p.galley(
                        pos2(content_x + indent, block_top),
                        option.label.clone(),
                        label_color,
                    );
                    if let Some(percent) = &option.percent {
                        let percent_y =
                            block_top + option.label.size().y.max(16.0) * 0.5 - percent.size().y * 0.5;
                        let percent_color = if bar_covers_percent {
                            Color32::WHITE
                        } else {
                            colors.dialogs_text_fg
                        };
                        p.galley(
                            pos2(row_rect.right() - percent.size().x, percent_y),
                            percent.clone(),
                            percent_color,
                        );
                    }
                    if let Some(result) = &option.result {
                        p.galley(
                            pos2(content_x + indent, block_top + option.label.size().y + 4.0),
                            result.clone(),
                            if on_bar { Color32::WHITE } else { colors.dialogs_text_fg },
                        );
                    }
                    card_y += option.height + 8.0;
                }
                if let Some(submit) = &card.submit {
                    let button = Rect::from_min_size(
                        pos2(content_x, card_y + 6.0),
                        vec2(content_width, 30.0),
                    );
                    let armed = pending.as_ref().is_some_and(|(_, chosen)| !chosen.is_empty());
                    let response = (!selecting).then(|| {
                        ui.interact(
                            button,
                            ui.scope_id().with((row.peer_id, row.id, "poll-submit")),
                            egui::Sense::click(),
                        )
                    });
                    let hovered = response.as_ref().is_some_and(|response| response.hovered());
                    let fill = if armed {
                        if hovered { accent.gamma_multiply(0.8) } else { accent }
                    } else if hovered {
                        colors.window_fg.gamma_multiply(0.08)
                    } else {
                        colors.window_fg.gamma_multiply(0.12)
                    };
                    p.rect_filled(button, 8, fill);
                    p.galley(
                        pos2(
                            button.center().x - submit.size().x * 0.5,
                            button.center().y - submit.size().y * 0.5,
                        ),
                        submit.clone(),
                        if armed { Color32::WHITE } else { colors.dialogs_text_fg },
                    );
                    if armed && response.is_some_and(|response| response.clicked()) {
                        poll_vote = pending.map(|(_, chosen)| chosen);
                    }
                    card_y += 36.0;
                }
                if let Some(footer) = &card.footer {
                    p.galley(pos2(content_x, card_y + 9.0), footer.clone(), colors.dialogs_text_fg);
                }
                y += card.height + if self.body.is_some() { 6.0 } else { 4.0 };
            }

            if is_preview {
                if self.preview_large && is_v2 {
                    // V2 keeps the URL in the normal text flow above the image.
                    {
                        if self.body.is_some() {
                            y += 6.0;
                        }
                        let area = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), self.media));
                        paint_media_box(ui, area, row, image, CornerRadius::same(4), theme);
                        media_rect = Some(area);
                        y += self.media + 8.0;
                    }
                    for line in &self.preview {
                        p.galley(pos2(inner_x, y), line.clone(), colors.window_fg);
                        y += line.size().y + 2.0;
                    }
                    y += 8.0;
                } else {
                    let lines_h = self.preview.iter().map(|l| l.size().y + 2.0).sum::<f32>() + 10.0;
                    // tdesktop's large preview keeps the photo inside the block.
                    let photo_h = if self.preview_large { self.media + PREVIEW_PHOTO_GAP } else { 0.0 };
                    let ph = lines_h + photo_h;
                    let area = Rect::from_min_size(pos2(inner_x, y), vec2(inner_w, ph));
                    let p_bg = if row.outgoing {
                        colors.reply_out_bg
                    } else {
                        colors.reply_in_bg
                    };
                    let p_radius = if is_v2 { V2_REPLY_RADIUS } else { 6 };
                    let p_bar_w = if is_v2 { V2_REPLY_BAR_WIDTH } else { 2.5 };
                    p.rect_filled(area, p_radius, p_bg);
                    p.rect_filled(
                        Rect::from_min_size(area.min, vec2(p_bar_w, ph)),
                        if is_v2 {
                            CornerRadius { nw: V2_REPLY_RADIUS, sw: V2_REPLY_RADIUS, ne: 0, se: 0 }
                        } else {
                            CornerRadius::same(2)
                        },
                        if row.outgoing { colors.msg_out_reply_bar_color } else { colors.msg_in_reply_bar_color },
                    );
                    let mut py = y + 4.0;
                    for line in &self.preview {
                        p.galley(pos2(inner_x + 9.0, py), line.clone(), colors.window_fg);
                        py += line.size().y + 2.0;
                    }
                    if self.preview_large {
                        let photo = Rect::from_min_size(
                            pos2(inner_x + 9.0, y + lines_h - 4.0),
                            vec2(self.media_width, self.media),
                        );
                        paint_media_box(ui, photo, row, image, CornerRadius::same(6), theme);
                        media_rect = Some(photo);
                    }
                    y += ph + 3.0;
                }
            }

            if !self.reactions.is_empty() {
                let mut rx = inner_x;
                let mut ry = y + 2.0;
                let reaction_right = rect.right() - if bare_sticker { 0.0 } else { self.pad_x };
                for (emoji, label, pw, mine) in &self.reactions {
                    if rx > inner_x && rx + *pw > reaction_right {
                        rx = inner_x;
                        ry += 26.0;
                    }
                    let pill = Rect::from_min_size(pos2(rx, ry), vec2(*pw, 22.0));
                    let fill = if *mine {
                        if row.outgoing { colors.msg_out_bg_selected } else { colors.msg_in_bg_selected }
                    } else if row.outgoing {
                        colors.reply_out_bg
                    } else {
                        colors.reply_in_bg
                    };
                    let fg = if is_v2 && row.outgoing {
                        colors.history_text_out_fg
                    } else {
                        colors.window_fg
                    };
                    p.rect_filled(pill, 11, fill);
                    p.text(
                        pill.center(),
                        Align2::CENTER_CENTER,
                        label,
                        appearance::themed_font(p.ctx(), appearance::STYLE_BADGE),
                        fg,
                    );
                    reaction_rects.push((pill, emoji.clone()));
                    rx += *pw + 5.0;
                }
            }

            // Timestamp + checkmarks at bottom-right (overlay media paints its own
            // pill). Voice keeps no meta strip but tdesktop still puts the time
            // in the corner, on the duration row.
            if !self.overlay_time || self.voice_message.is_some() {
            let ticks_w = if row.outgoing { if is_v2 { V2_TICKS_W } else { 15.0 } } else { 0.0 };
            let views_w = self
                .views
                .as_ref()
                .map_or(0.0, |views| views.size().x + 21.0);
            let time_x = rect.right() - self.pad_x - self.meta.size().x - ticks_w;
            let time_y = rect.bottom() - self.pad_y + 1.0 - self.meta.size().y;
            let views_color = if row.outgoing {
                colors.msg_out_date_fg
            } else {
                colors.msg_in_date_fg
            };
            if let Some(views) = &self.views {
                // The counter sits left of the time (tdesktop): eye glyph +
                // compact count, tinted like the time.
                let views_x = time_x - views_w - 4.0;
                icons::draw(
                    p,
                    pos2(views_x + 5.5, time_y + self.meta.size().y * 0.52),
                    Icon::Views,
                    11.0,
                    views_color,
                );
                p.galley(pos2(views_x + 15.0, time_y), views.clone(), views_color);
            }
            if let Some(comments) = &self.comments {
                // tdesktop: a plain reply arrow + count in the date color,
                // inline before the time (no chip).
                let w = comments.size().x + REPLIES_ICON_W;
                let chip = Rect::from_min_max(
                    pos2(time_x - w - 6.0 - views_w, time_y - 2.0),
                    pos2(time_x - 6.0 - views_w, time_y + self.meta.size().y + 2.0),
                );
                let fg = if ui.rect_contains_pointer(chip) {
                    if row.outgoing { colors.history_link_out_fg } else { colors.history_link_in_fg }
                } else {
                    views_color
                };
                paint_replies(p, chip.left(), time_y + self.meta.size().y * 0.5, comments, fg);
                comments_chip = Some(chip);
            }
            p.galley(
                pos2(time_x, time_y),
                self.meta.clone(),
                views_color,
            );
            if row.outgoing {
                // Send state rides where the ticks sit: clock while pending,
                // red "!" when refused, ticks once acknowledged (tdesktop).
                let center = pos2(
                    rect.right() - self.pad_x - 4.5,
                    time_y + self.meta.size().y * 0.52,
                );
                // The dialog list shares this token on its own surface; here it sits on the bubble.
                let tick = theme::ensure_contrast(colors.sent_tick, colors.msg_out_bg, 2.8);
                match row.send_state {
                    chats::SendState::Pending => appearance::draw_send_clock(p, center, tick),
                    chats::SendState::Failed => {
                        retry_rect = Some(appearance::draw_send_failed(p, center, colors.send_failed_fg));
                    }
                    chats::SendState::Deleted => {}
                    chats::SendState::Sent => {
                        let right_center =
                            pos2(rect.right() - self.pad_x, time_y + self.meta.size().y * 0.52);
                        let read = row.id <= read_outbox;
                        if is_v2 {
                            appearance::draw_checkmarks_v2(p, right_center, read, tick);
                        } else {
                            appearance::draw_checkmarks(p, right_center, read, tick);
                        }
                    }
                }
            }
            }
        }

        // Inline bot keyboard buttons attached directly below bubble.
        if !row.buttons.is_empty() {
            let mut by = rect.bottom() + 3.0;
            for button_row in &row.buttons {
                if button_row.is_empty() {
                    continue;
                }
                let gap = 3.0;
                let bw = ((rect.width() - gap * (button_row.len() as f32 - 1.0))
                    / button_row.len() as f32)
                    .max(40.0);
                for (col, btn) in button_row.iter().enumerate() {
                    let b_rect = Rect::from_min_size(
                        pos2(rect.left() + col as f32 * (bw + gap), by),
                        vec2(bw, 32.0),
                    );
                    p.rect_filled(b_rect, 7, Color32::from_rgba_unmultiplied(0x24, 0x2F, 0x3D, 0xE6));
                    p.text(
                        b_rect.center(),
                        Align2::CENTER_CENTER,
                        &btn.text,
                        appearance::themed_font(p.ctx(), appearance::STYLE_BUTTON),
                        Color32::WHITE,
                    );
                    if btn.kind == "url" {
                        p.text(
                            b_rect.right_top() + vec2(-5.0, 3.0),
                            Align2::RIGHT_TOP,
                            "↗",
                            appearance::themed_font(p.ctx(), appearance::STYLE_TINY),
                            colors.dialogs_text_fg,
                        );
                    }
                    button_rects.push((b_rect, btn.clone()));
                }
                by += 35.0;
            }
        }

        if highlight_alpha > 0.01 {
            let alpha = (highlight_alpha * 90.0).round() as u8;
            let highlight_color = if is_v2 {
                let [r, g, b, _] = colors.window_active_text_fg.to_srgba_unmultiplied();
                Color32::from_rgba_unmultiplied(r, g, b, alpha)
            } else {
                Color32::from_rgba_unmultiplied(0x6A, 0xB3, 0xF3, alpha)
            };
            p.rect_filled(rect, corners, highlight_color);
        }

        let mut links: Vec<(Rect, String)> = match (&self.body, body_rect) {
            (Some(body), Some(body_rect)) => self
                .links
                .iter()
                .filter_map(|link| {
                    let start = body.job.text.get(..link.start)?.chars().count();
                    let end = body.job.text.get(..link.end)?.chars().count();
                    let start = body.pos_from_cursor(egui::text::CCursor::new(start));
                    let end = body.pos_from_cursor(egui::text::CCursor::new(end));
                    let rect = Rect::from_two_pos(
                        body_rect.min + start.min.to_vec2(),
                        body_rect.min + end.max.to_vec2(),
                    )
                    .expand2(vec2(2.0, 1.0));
                    rect.is_positive().then(|| (rect, link.url.clone()))
                })
                .collect(),
            _ => Vec::new(),
        };
        links.extend(card_links);

        // Classic v1 selection controls ease in and out without changing the
        // bubble or hit-target geometry. Keep the output rect alive for the
        // duration of the exit fade; cache_chat only consumes it while selecting.
        let selection_checkbox = if is_v2 {
            selecting.then(|| {
                paint_selection_checkbox(p, rect, self.left_aligned, selected, true, colors)
            })
        } else {
            let visibility = crate::motion::progress(
                ui.ctx(),
                egui::Id::new(("v1-selection-checkbox-visible", row.peer_id, row.id)),
                selecting,
                crate::motion::MENU_SECS,
            );
            let checked = crate::motion::progress(
                ui.ctx(),
                egui::Id::new(("v1-selection-checkbox-checked", row.peer_id, row.id)),
                selecting && selected,
                crate::motion::MENU_SECS,
            );
            (visibility > 0.001).then(|| {
                paint_selection_checkbox_animated(p, rect, checked, visibility, colors)
            })
        };

        PaintOutput {
            bounds: rect,
            media_rect,
            video_controls_rect: None,
            reply_rect,
            forward_avatar_rect,
            comments_chip,
            reactions: reaction_rects,
            buttons: button_rects,
            body_rect,
            links,
            add_contact_rect,
            media_cells,
            audio_play_rect,
            audio_seek_rect,
            audio_speed_rect,
            audio_prev_rect,
            audio_next_rect,
            copy_code,
            selection_checkbox,
            retry_rect,
            poll_vote,
        }
    }
}

/// Selection-mode checkbox: circular Web K check in Visual v2, or `defaultCheckbox.diameter`
/// (22 style px) rounded square in Classic v1, riding the bubble's outer top corner.
fn paint_selection_checkbox(
    p: &egui::Painter,
    bubble: Rect,
    left_aligned: bool,
    selected: bool,
    visual_v2: bool,
    colors: crate::theme::Palette,
) -> Rect {
    const SIZE: f32 = 22.0;
    let radius = if visual_v2 { 11u8 } else { 6u8 };
    let center = if left_aligned {
        pos2(bubble.left(), bubble.top() + 10.0)
    } else {
        pos2(bubble.right(), bubble.top() + 10.0)
    };
    let rect = Rect::from_center_size(center, vec2(SIZE, SIZE));
    if selected {
        p.rect_filled(rect, radius, colors.window_bg_active);
        if visual_v2 {
            p.rect_stroke(
                rect,
                radius,
                Stroke::new(1.5, Color32::WHITE),
                egui::StrokeKind::Inside,
            );
        }
        // Hand-drawn check: short down-stroke into a long up-stroke.
        p.line_segment(
            [pos2(rect.left() + 5.5, rect.center().y + 1.0), pos2(rect.center().x - 1.0, rect.bottom() - 7.0)],
            Stroke::new(2.0, Color32::WHITE),
        );
        p.line_segment(
            [pos2(rect.center().x - 1.0, rect.bottom() - 7.0), pos2(rect.right() - 5.0, rect.top() + 7.0)],
            Stroke::new(2.0, Color32::WHITE),
        );
    } else {
        p.rect_filled(
            rect,
            radius,
            Color32::from_black_alpha(110),
        );
        p.rect_stroke(
            rect,
            radius,
            Stroke::new(
                1.5,
                if visual_v2 {
                    Color32::from_white_alpha(200)
                } else {
                    colors.checkbox_fg
                },
            ),
            egui::StrokeKind::Inside,
        );
    }
    rect
}

/// Classic v1 selection checkbox transition. The returned hit target stays at
/// its final position and size while only the paint scales/fades, so animation
/// never moves message rows or changes their interaction targets.
fn paint_selection_checkbox_animated(
    p: &egui::Painter,
    bubble: Rect,
    checked: f32,
    visibility: f32,
    colors: crate::theme::Palette,
) -> Rect {
    let rect = v1_selection_checkbox_rect(bubble);
    let center = rect.center();
    let scale = 0.78 + 0.22 * visibility;
    let paint_rect = Rect::from_center_size(center, rect.size() * scale);

    if checked < 1.0 {
        let mut unchecked_painter = p.clone();
        unchecked_painter.set_opacity(visibility * (1.0 - checked));
        paint_selection_checkbox_state(&unchecked_painter, paint_rect, false, colors);
    }
    if checked > 0.0 {
        let mut checked_painter = p.clone();
        checked_painter.set_opacity(visibility * checked);
        paint_selection_checkbox_state(&checked_painter, paint_rect, true, colors);
    }
    rect
}

fn v1_selection_checkbox_rect(bubble: Rect) -> Rect {
    const SIZE: f32 = 22.0;
    // Desktop keeps selection controls in the left gutter for both incoming
    // and outgoing messages. The one pixel inset clears the group avatar while
    // keeping the control outside the bubble's text padding.
    let center = pos2(bubble.left() + 1.0, bubble.top() + 10.0);
    Rect::from_center_size(center, vec2(SIZE, SIZE))
}

fn paint_selection_checkbox_state(
    p: &egui::Painter,
    rect: Rect,
    selected: bool,
    colors: crate::theme::Palette,
) {
    let radius = 6;
    if selected {
        p.rect_filled(rect, radius, colors.window_bg_active);
        p.line_segment(
            [
                pos2(rect.left() + 5.5, rect.center().y + 1.0),
                pos2(rect.center().x - 1.0, rect.bottom() - 7.0),
            ],
            Stroke::new(2.0, Color32::WHITE),
        );
        p.line_segment(
            [
                pos2(rect.center().x - 1.0, rect.bottom() - 7.0),
                pos2(rect.right() - 5.0, rect.top() + 7.0),
            ],
            Stroke::new(2.0, Color32::WHITE),
        );
    } else {
        p.rect_filled(rect, radius, Color32::from_black_alpha(110));
        p.rect_stroke(
            rect,
            radius,
            Stroke::new(1.5, colors.checkbox_fg),
            egui::StrokeKind::Inside,
        );
    }
}

pub fn paint_date_pill(
    p: &egui::Painter,
    center_x: f32,
    center_y: f32,
    label: &str,
    theme: Theme,
) {
    paint_date_pill_at(p, egui::Align2::CENTER_CENTER, pos2(center_x, center_y), label, theme);
}

/// Scrollbar-drag date bubble (tdesktop): pill hangs left of the scrollbar,
/// right edge at `right_x`, vertically centered on the cursor.
pub fn paint_scroll_date_pill(
    p: &egui::Painter,
    right_x: f32,
    center_y: f32,
    label: &str,
    theme: Theme,
) {
    paint_date_pill_at(p, egui::Align2::RIGHT_CENTER, pos2(right_x, center_y), label, theme);
}

fn paint_date_pill_at(
    p: &egui::Painter,
    anchor: egui::Align2,
    anchor_pos: egui::Pos2,
    label: &str,
    theme: Theme,
) {
    let is_v2 = theme::is_visual_v2(p.ctx());
    let mut font = appearance::themed_font(
        p.ctx(),
        if is_v2 {
            appearance::STYLE_CAPTION_STRONG
        } else {
            appearance::STYLE_CAPTION
        },
    );
    if is_v2 {
        font.size = 15.0; // Web A date separator: 15px / 500
    }
    let galley = p.layout_no_wrap(label.to_owned(), font, theme.colors.window_fg_active);
    let pill = date_pill_geometry(galley.size(), is_v2, theme);
    let rect = anchor.anchor_size(anchor_pos, pill.size);
    p.rect_filled(rect, pill.radius, pill.bg);
    p.galley(rect.center() - galley.size() * 0.5, galley, pill.fg);
}

fn paint_unread_divider(p: &egui::Painter, history: Rect, center_y: f32, theme: Theme, is_v2: bool) {
    let colors = theme.colors;
    let label = p.layout_no_wrap(
        "Mensagens não lidas".to_owned(),
        appearance::themed_font(p.ctx(), appearance::STYLE_CAPTION_STRONG),
        colors.history_unread_bar_fg,
    );
    let bar = Rect::from_min_size(
        pos2(history.left(), center_y - UNREAD_DIVIDER_HEIGHT * 0.5),
        vec2(history.width(), UNREAD_DIVIDER_HEIGHT),
    );
    if is_v2 {
        let inset = 12.0;
        let gap = label.size().x * 0.5 + 10.0;
        let center = bar.center().x;
        if center - gap > bar.left() + inset {
            let stroke = Stroke::new(1.0, colors.history_unread_bar_fg.gamma_multiply(0.55));
            p.hline(bar.left() + inset..=center - gap, center_y, stroke);
            p.hline(center + gap..=bar.right() - inset, center_y, stroke);
        }
    } else {
        p.rect_filled(bar, 0.0, colors.history_unread_bar_bg);
        let line = |y: f32| Rect::from_x_y_ranges(bar.x_range(), y..=y + 1.0);
        p.rect_filled(line(bar.top()), 0.0, colors.history_unread_bar_border);
        p.rect_filled(line(bar.bottom() - 1.0), 0.0, colors.history_unread_bar_border);
    }
    p.galley(bar.center() - label.size() * 0.5, label, colors.history_unread_bar_fg);
}

/// Video notes are circles of this diameter (Web A: 240 px).
const ROUND_VIDEO_SIDE: f32 = 240.0;

/// UV rect that center-crops a texture of `tex` pixels to fill a `area` box
/// without stretching (object-fit: cover).
pub(crate) fn cover_uv(area: egui::Vec2, tex: egui::Vec2) -> Rect {
    let scale = (area.x / tex.x.max(1.0)).max(area.y / tex.y.max(1.0));
    Rect::from_center_size(pos2(0.5, 0.5), area / (tex.max(vec2(1.0, 1.0)) * scale))
}

/// Paints `tex` center-cropped into the circle inscribed in `area`.
fn paint_circle_image(p: &egui::Painter, area: Rect, tex: &TextureHandle) {
    let uv = cover_uv(area.size(), tex.size_vec2());
    let mut mesh = egui::Mesh::with_texture(tex.id());
    let radius = area.width().min(area.height()) * 0.5;
    let center = area.center();
    const STEPS: u32 = 72;
    mesh.colored_vertex(center, Color32::WHITE);
    mesh.vertices[0].uv = uv.center();
    for step in 0..=STEPS {
        let angle = step as f32 / STEPS as f32 * std::f32::consts::TAU;
        let (sin, cos) = angle.sin_cos();
        let pos = center + vec2(cos, sin) * radius;
        let uv_pos = uv.center() + vec2(cos, sin) * uv.size() * 0.5;
        mesh.vertices.push(egui::epaint::Vertex { pos, uv: uv_pos, color: Color32::WHITE });
        if step > 0 {
            mesh.indices.extend([0, step, step + 1]);
        }
    }
    p.add(Shape::mesh(mesh));
}

/// How much red a deleted message takes on.
const DELETED_TINT: f32 = 0.28;

/// The bubble color of a message that only exists as a kept copy.
fn deleted_tint(fill: Color32, theme: Theme) -> Color32 {
    fill.lerp_to_gamma(theme.colors.attention_button_fg, DELETED_TINT)
}

fn media_placeholder_color(row: &MessageRow, theme: Theme) -> Color32 {
    if row.outgoing {
        theme.colors.msg_out_bg
    } else {
        theme.colors.msg_in_bg
    }
}

fn paint_media_box(
    ui: &Ui,
    area: Rect,
    row: &MessageRow,
    image: Option<&TextureHandle>,
    corners: CornerRadius,
    theme: Theme,
) {
    let p = ui.painter();
    let placeholder = media_placeholder_color(row, theme);
    if row.kind == "round" {
        let side = area.width().min(area.height());
        let circle = Rect::from_center_size(area.center(), vec2(side, side));
        p.circle_filled(circle.center(), side * 0.5, placeholder);
        if let Some(tex) = image {
            paint_circle_image(p, circle, tex);
        }
        return;
    }
    if row.kind == "sticker" {
        let sticker_area = Rect::from_center_size(
            area.center(),
            vec2(area.width().min(220.0), area.height().min(220.0)),
        );
        if let Some(tex) = image {
            let size = tex.size_vec2();
            let fit = (sticker_area.width() / size.x).min(sticker_area.height() / size.y);
            let image_size = size * fit;
            egui::Image::new((tex.id(), image_size))
                .paint_at(ui, Rect::from_center_size(sticker_area.center(), image_size));
        } else {
            p.rect_filled(sticker_area, corners, placeholder);
            let animated = std::path::Path::new(&row.file_name)
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| {
                    matches!(extension.to_ascii_lowercase().as_str(), "tgs" | "webm")
                });
            p.text(
                sticker_area.center(),
                Align2::CENTER_CENTER,
                if animated {
                    "Prévia animada indisponível"
                } else {
                    "Prévia do sticker indisponível"
                },
                appearance::themed_font(p.ctx(), appearance::STYLE_CAPTION),
                theme.colors.dialogs_text_fg,
            );
        }
        return;
    }
    p.rect_filled(area, corners, placeholder);
    if let Some(tex) = image {
        egui::Image::new((tex.id(), area.size()))
            .uv(cover_uv(area.size(), tex.size_vec2()))
            .corner_radius(corners)
            .paint_at(ui, area);
    }
    let badge_bg = if theme::is_visual_v2(p.ctx()) {
        theme.colors.msg_date_img_bg
    } else {
        Color32::from_rgba_unmultiplied(0, 0, 0, 130)
    };
    if row.kind == "gif" {
        let badge = Rect::from_min_size(area.left_top() + vec2(6.0, 6.0), vec2(32.0, 18.0));
        p.rect_filled(badge, 9, badge_bg);
        p.text(
            badge.center(),
            Align2::CENTER_CENTER,
            "GIF",
            appearance::themed_font(p.ctx(), appearance::STYLE_TINY),
            Color32::WHITE,
        );
    } else if row.kind == "video"
        && row.duration > 0
        && !(cfg!(target_os = "linux") && row.playable && theme::is_visual_v2(p.ctx()))
    {
        let text = format!("{}:{:02}", row.duration / 60, row.duration % 60);
        let badge = Rect::from_min_size(area.left_top() + vec2(6.0, 6.0), vec2(40.0, 18.0));
        p.rect_filled(badge, 9, badge_bg);
        p.text(
            badge.center(),
            Align2::CENTER_CENTER,
            text,
            appearance::themed_font(p.ctx(), appearance::STYLE_TINY),
            Color32::WHITE,
        );
    }
    if row
        .web
        .as_ref()
        .is_some_and(|web| web.video || web.site.eq_ignore_ascii_case("youtube"))
    {
        let center = area.center();
        p.rect_filled(
            Rect::from_center_size(center, vec2(56.0, 38.0)),
            10,
            Color32::from_rgba_unmultiplied(232, 49, 49, 200),
        );
        p.add(Shape::convex_polygon(
            vec![
                center + vec2(-5.0, -8.0),
                center + vec2(-5.0, 8.0),
                center + vec2(9.0, 0.0),
            ],
            Color32::WHITE,
            Stroke::NONE,
        ));
    }
}

fn reply_height(name: Option<&Arc<Galley>>, text: Option<&Arc<Galley>>, thumb: bool) -> f32 {
    match (name, text) {
        (Some(name), Some(text)) => {
            // An empty excerpt (deleted original) is a one-line quote.
            let text_h = if text.text().is_empty() { 0.0 } else { text.size().y };
            (name.size().y + text_h + 7.0).max(if thumb { 40.0 } else { 0.0 })
        }
        _ => 0.0,
    }
}

/// Icon for a service line, matched on the wording `rustgram_core::service::text` produces
/// in its source language; a translated line falls back to no icon.
fn service_icon(text: &str) -> Option<Icon> {
    let words = text.to_ascii_lowercase();
    [
        ("pinned", Icon::Pin),
        ("created the group", Icon::Group),
        ("group name", Icon::Group),
        ("supergroup", Icon::Group),
        ("channel", Icon::Channel),
        ("photo", Icon::Photo),
        ("screenshot", Icon::Photo),
        ("joined", Icon::Contacts),
        ("added", Icon::Contacts),
        ("removed", Icon::Contacts),
        ("left the", Icon::Contacts),
        ("accepted", Icon::Contacts),
        ("call", Icon::Voice),
        ("history cleared", Icon::Clear),
        ("on telegram", Icon::MentionAt),
    ]
    .into_iter()
    .find(|(word, _)| words.contains(word))
    .map(|(_, icon)| icon)
}

/// Screen rects of `marks` (job byte ranges) in a laid-out body: (start, end, rect, tag).
fn mark_rects<T: Copy>(
    body: &Galley,
    marks: &[(usize, usize, T)],
    origin: Pos2,
) -> Vec<(usize, usize, Rect, T)> {
    let text = &body.job.text;
    let chars = |bytes: usize| text.get(..bytes).map(|head| head.chars().count());
    let rows = body.rows.iter().map(|row| row.rect()).collect::<Vec<_>>();
    marks
        .iter()
        .filter_map(|&(start, end, kind)| {
            let first = body.pos_from_cursor(CCursor::new(chars(start)?));
            let last = body.pos_from_cursor(CCursor::new(chars(end)?));
            // Lines the run wraps through span the whole row.
            let rect = rows
                .iter()
                .filter(|row| row.top() >= first.min.y - 1.0 && row.bottom() <= last.max.y + 1.0)
                .fold(Rect::from_two_pos(first.min, last.max), |acc, row| acc.union(*row));
            let rect = rect.translate(origin.to_vec2());
            rect.is_positive().then_some((start, end, rect, kind))
        })
        .collect()
}

/// Paints animated custom-emoji frames over their laid-out alt glyphs, the
/// way tdesktop draws the entity's document inline at the text size. The
/// glyph stays until the off-thread player hands over a frame, and only
/// glyphs with a ready frame are covered: the fallback is never blank.
/// Emoji inside `pre`/`quote` blocks keep the glyph — covering it would
/// punch a hole in the block background.
fn paint_custom_emoji(
    ui: &Ui,
    body: &Galley,
    spans: &[EmojiSpan],
    origin: Pos2,
    cover: Color32,
    marks: &[(usize, usize, Rect, &'static str)],
) {
    if spans.is_empty() {
        return;
    }
    let p = ui.painter();
    let text = &body.job.text;
    let chars = |bytes: usize| text.get(..bytes).map(|head| head.chars().count());
    for &span in spans {
        let (Some(first), Some(last)) = (
            chars(span.start).map(|at| body.pos_from_cursor(CCursor::new(at))),
            chars(span.end).map(|at| body.pos_from_cursor(CCursor::new(at))),
        ) else {
            continue;
        };
        // An emoji never wraps: a range across rows keeps its glyph.
        if (first.min.y - last.min.y).abs() > 1.0 {
            continue;
        }
        let glyph = Rect::from_two_pos(first.min, last.max).translate(origin.to_vec2());
        if marks
            .iter()
            .any(|(_, _, rect, kind)| *kind != "spoiler" && rect.intersects(glyph))
        {
            continue;
        }
        // The line's box is the emoji's square, as tdesktop sizes it.
        let line = glyph.height().max(12.0);
        let Some(texture) = crate::sticker_anim::emoji_frame(ui.ctx(), span.document_id, line)
        else {
            continue;
        };
        let area = Rect::from_center_size(glyph.center(), vec2(line, line));
        // Hide the glyph under the bubble fill before drawing the frame, so
        // no anti-aliased edge of the old glyph bleeds through.
        p.rect_filled(area.expand2(vec2(1.0, 1.0)), 0, cover);
        egui::Image::new((texture.id(), area.size())).paint_at(ui, area);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn unread_bar_paints_theme_tokens_in_v1_and_v2_day_and_night() {
        use eframe::egui::{self, Shape, pos2, vec2};
        for (theme, light, is_v2) in [
            (super::theme::DEFAULT_THEME, false, false),
            (super::theme::LIGHT_THEME, true, false),
            (crate::visual_v2::WEB_V2_NIGHT_THEME, false, true),
            (crate::visual_v2::WEB_V2_DAY_THEME, true, true),
        ] {
            let ctx = egui::Context::default();
            super::appearance::apply_theme(&ctx, theme);
            let result = ctx.run_ui(egui::RawInput::default(), |ui| {
                let history = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 400.0));
                super::paint_unread_divider(ui.painter(), history, 100.0, theme, is_v2);
            });
            let mut lines = Vec::new();
            let mut fills = Vec::new();
            let mut label = None;
            for clipped in &result.shapes {
                match &clipped.shape {
                    Shape::Rect(rect) => fills.push((rect.rect, rect.fill)),
                    Shape::LineSegment { points, .. } => lines.push(*points),
                    Shape::Text(text) => label = Some(text),
                    _ => {}
                }
            }
            let colors = theme.colors;
            let label = label.expect("unread label");
            assert_eq!(label.fallback_color, colors.history_unread_bar_fg);
            if is_v2 {
                assert!(fills.is_empty());
                assert_eq!(lines.len(), 2);
                assert!(lines.iter().flatten().all(|p| p.y == 100.0));
                assert!(lines[0][1].x < label.pos.x);
                assert!(lines[1][0].x > label.pos.x + label.galley.size().x);
                assert_eq!(lines[0][1].x + lines[1][0].x, 600.0);
                continue;
            }
            let (bar, bg) = fills[0];
            assert_eq!(bg, colors.history_unread_bar_bg);
            assert_eq!(bar.height(), super::UNREAD_DIVIDER_HEIGHT);
            assert_eq!(bar.width(), 600.0);
            assert!(fills[1..].iter().all(|(r, c)| r.height() == 1.0 && *c == colors.history_unread_bar_border));
            assert_eq!(fills.len(), 3, "bar + top/bottom border");
            // Day themes must not paint the old solid near-black strip.
            assert_eq!(bg.r() > 0xF0, light);
        }
    }

    #[test]
    fn classic_selection_checkbox_uses_the_same_left_gutter_for_both_directions() {
        use eframe::egui::{Rect, pos2, vec2};
        let incoming = Rect::from_min_size(pos2(40.0, 80.0), vec2(180.0, 48.0));
        let outgoing = Rect::from_min_size(pos2(360.0, 80.0), vec2(180.0, 48.0));
        let incoming_check = super::v1_selection_checkbox_rect(incoming);
        let outgoing_check = super::v1_selection_checkbox_rect(outgoing);

        assert_eq!(incoming_check.center().x, incoming.left() + 1.0);
        assert_eq!(outgoing_check.center().x, outgoing.left() + 1.0);
        assert_eq!(incoming_check.right(), incoming.left() + 12.0);
        assert_eq!(outgoing_check.right(), outgoing.left() + 12.0);
        assert_eq!(incoming_check.size(), vec2(22.0, 22.0));
        assert_eq!(outgoing_check.size(), vec2(22.0, 22.0));
    }

    #[test]
    fn media_placeholder_uses_the_message_surface_in_both_directions() {
        let theme = super::theme::DEFAULT_THEME;
        let incoming = test_message(1, false, 2, "Ana", "");
        let outgoing = test_message(2, true, 2, "Ana", "");
        assert_eq!(
            super::media_placeholder_color(&incoming, theme),
            theme.colors.msg_in_bg
        );
        assert_eq!(
            super::media_placeholder_color(&outgoing, theme),
            theme.colors.msg_out_bg
        );
    }

    #[test]
    fn media_time_pill_wraps_meta_and_ticks() {
        use eframe::egui::{Rect, pos2, vec2};
        let area = Rect::from_min_size(pos2(10.0, 20.0), vec2(300.0, 200.0));
        let meta = vec2(30.0, 13.0);
        let pill = super::media_time_pill_rect(area, meta, super::V2_TICKS_W, 0.0, 0.0);
        assert_eq!(pill.height(), 20.0);
        assert_eq!(pill.right(), area.right() - 6.0);
        assert_eq!(pill.bottom(), area.bottom() - 6.0);
        // Text starts 7 px in; ticks end 6.5 px from the right edge.
        let text_right = pill.left() + 7.0 + meta.x;
        let ticks_left = pill.right() - 6.5 - 16.5;
        assert!(text_right <= ticks_left && ticks_left >= pill.left());
        let wider = super::media_time_pill_rect(area, meta, super::V2_TICKS_W, 30.0, 40.0);
        assert!(wider.width() >= pill.width() + 70.0);
    }

    #[test]
    fn classic_bare_sticker_width_reserves_media_and_auxiliary_content() {
        assert_eq!(super::v1_bare_sticker_width(190.0, 236.0, 500.0), 426.0);
        assert_eq!(super::v1_bare_sticker_width(400.0, 236.0, 400.0), 400.0);
        assert_eq!(super::v1_bare_sticker_width(20.0, 236.0, 500.0), 256.0);
        assert_eq!(super::v1_bare_sticker_width(0.0, 236.0, 500.0), 236.0);
    }

    #[test]
    fn classic_bare_sticker_height_places_reactions_after_media() {
        assert_eq!(super::v1_bare_sticker_height(16.0, 44.0, 220.0, 30.0), 324.0);
        assert_eq!(super::v1_bare_sticker_height(18.0, 0.0, 220.0, 30.0), 272.0);
    }

    #[test]
    fn bare_sticker_reaction_wrap_uses_the_full_unpadded_width() {
        let reactions = vec![
            ("👍".to_owned(), String::new(), 90.0, false),
            ("❤️".to_owned(), String::new(), 90.0, false),
        ];
        assert_eq!(super::reaction_layout(&reactions, 190.0).0, 1);
        assert_eq!(super::reaction_layout(&reactions, 158.0).0, 2);
    }

    #[test]
    fn classic_uncaptioned_group_photo_runs_to_the_bubble_bottom() {
        // tdesktop: name on top, photo flush to the bubble bottom — no strip.
        let ctx = egui::Context::default();
        let theme = theme::DEFAULT_THEME;
        appearance::apply_theme(&ctx, theme);
        let mut message = test_message(1, false, 71, "Caduzito", "");
        message.kind = "photo".into();
        message.image_w = 1280;
        message.image_h = 720;
        let rows = [message];
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            let bubble = Bubble::measure(
                ui, &rows, 0, 420.0, true, false, false, theme, 1.0, true, None, None,
                &Default::default(),
            );
            let sender = bubble.sender.as_ref().expect("group photo shows the name").size().y;
            assert!(bubble.media > 0.0);
            assert_eq!(bubble.height, bubble.pad_y + sender + 3.0 + bubble.media);
        });
        result.textures_delta.clear();
    }

    #[test]
    fn classic_voice_bubble_extent_matches_tdesktop_compact_height() {
        // tdesktop renders a 10 s outgoing voice note in a ~72 px bubble
        // (button + waveform + duration line + inline time). A much taller
        // row means dead space between the duration label and the time.
        let ctx = egui::Context::default();
        let theme = theme::DEFAULT_THEME;
        appearance::apply_theme(&ctx, theme);
        let mut message = test_message(1, true, -71, "Você", "");
        message.kind = "voice".into();
        message.file_name = "voice-out.wav".into();
        message.file_size = 56_832;
        message.playable = true;
        message.duration = 10;
        message.waveform = vec![0x1F, 0x64, 0x8C, 0x2A, 0xD5, 0x73, 0x90, 0x3B, 0xE1, 0x55];
        let rows = [message];
        let mut height = 0.0;
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            let bubble = Bubble::measure(
                ui, &rows, 0, 420.0, true, false, false, theme, 1.0, true, None, None,
                &Default::default(),
            );
            // tdesktop's ~72 px is the bubble itself; extent() would also count
            // the day-pill slot this single-row fixture forces (first row gets
            // a date header) plus the tail gap — not part of the bubble.
            height = bubble.height;
        });
        result.textures_delta.clear();
        assert!(
            height <= 76.0,
            "voice bubble height {height}px is taller than tdesktop's compact ~72px"
        );
    }

    #[test]
    fn classic_single_emoji_keeps_reply_group_sender_and_reactions_in_bubble_flow() {
        let ctx = egui::Context::default();
        let theme = theme::DEFAULT_THEME;
        appearance::apply_theme(&ctx, theme);
        let target = test_message(1, false, 10, "Bia", "Resposta");
        let mut message = test_message(2, false, 11, "Ana", "👩‍💻");
        message.reply_to_id = Some(1);
        message.reactions = vec![chats::Reaction {
            emoji: "❤️".into(),
            count: 2,
            mine: false,
        }];
        let rows = [target, message];
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            let bubble = Bubble::measure(
                ui, &rows, 1, 420.0, true, false, false, theme, 1.0, true, None, None,
                &Default::default(),
            );
            assert!(!bubble.standalone_media);
            assert!(bubble.sender.is_some());
            assert!(bubble.reply_name.is_some());
            assert!(bubble.body.is_some());
            assert_eq!(bubble.reactions.len(), 1);
            assert!(bubble.height > bubble.body.as_ref().unwrap().size().y);
        });
        result.textures_delta.clear();
    }

    #[test]
    fn narrow_sticker_reply_gives_excerpt_room_instead_of_a_tiny_thumb_slot() {
        assert_eq!(super::v1_sticker_reply_text_width(100.0, true, true), (84.0, false));
        assert_eq!(super::v1_sticker_reply_text_width(136.0, true, true), (72.0, true));
    }

    #[test]
    fn classic_sticker_reply_excerpt_elides() {
        let ctx = egui::Context::default();
        appearance::apply_theme(&ctx, theme::DEFAULT_THEME);
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            let galley = super::card_line(
                ui,
                "Já pensou em ingressar na iniciativa overemployed?",
                appearance::themed_font(ui.ctx(), appearance::STYLE_REPLY_TEXT),
                Color32::WHITE,
                130.0,
            );
            assert!(galley.text().ends_with('…'));
            assert!(galley.size().x <= 130.0);
        });
        result.textures_delta.clear();
    }

    #[test]
    fn classic_reply_keeps_a_sticker_thumb_when_dimensions_are_missing() {
        let ctx = egui::Context::default();
        let theme = theme::DEFAULT_THEME;
        appearance::apply_theme(&ctx, theme);
        let mut target = test_message(1, false, 11, "Ana", "");
        target.kind = "sticker".into();
        let mut reply = test_message(2, true, 12, "Você", "");
        reply.kind = "sticker".into();
        reply.reply_to_id = Some(1);
        let rows = [target, reply];
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            let bubble = Bubble::measure(
                ui, &rows, 1, 300.0, false, false, false, theme, 1.0, false, None, None,
            &Default::default(),
            );
            assert!(bubble.reply_thumb);
            assert!(bubble.reply_thumb_sticker);
            assert!(bubble.sticker_reply_stacked);
            assert_eq!(bubble.media, 220.0);
            assert!(bubble.width <= 300.0);
            assert_eq!(
                bubble.reply_name.as_ref().unwrap().job.sections[0].format.color,
                theme.colors.msg_out_reply_bar_color,
            );
        });
        result.textures_delta.clear();
    }

    #[test]
    fn visual_v2_sticker_reply_quote_sits_beside_media_and_stacks_when_narrow() {
        let ctx = egui::Context::default();
        let theme = theme::DEFAULT_THEME;
        appearance::apply_theme(&ctx, theme);
        let mut quotes = Vec::new();
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            for outgoing in [false, true] {
                let target = test_message(1, false, 11, "Ana", "Mensagem original citada");
                let mut reply = test_message(2, outgoing, 12, "Bia", "");
                reply.kind = "sticker".into();
                reply.reply_to_id = Some(1);
                let rows = [target, reply];
                let wide = Bubble::measure(
                    ui, &rows, 1, 520.0, true, false, false, theme, 1.0, true, None, None,
                    &Default::default(),
                );
                assert!(!wide.sticker_reply_stacked);
                let painted = wide.paint(
                    ui, Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)), 0.0,
                    &rows[1], None, None, 0, 0.0, theme, AudioDisplay::default(),
                    None, None, false, false,
                );
                let quote = painted.reply_rect.expect("quote block");
                quotes.push(quote);
                let sticker = painted.media_rect.expect("large sticker");
                assert!((quote.top() - sticker.top()).abs() < 0.5, "quote and sticker align at top");
                if outgoing {
                    assert!(quote.right() <= sticker.left(), "sent sticker mirrors quote to its left");
                } else {
                    assert!(sticker.right() <= quote.left(), "received sticker keeps quote on the right");
                }

                let narrow = Bubble::measure(
                    ui, &rows, 1, 250.0, true, false, false, theme, 1.0, true, None, None,
                    &Default::default(),
                );
                assert!(narrow.sticker_reply_stacked);
                let narrow_painted = narrow.paint(
                    ui, Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)), 0.0,
                    &rows[1], None, None, 0, 0.0, theme, AudioDisplay::default(),
                    None, None, false, false,
                );
                assert!(narrow_painted.reply_rect.unwrap().bottom() <= narrow_painted.media_rect.unwrap().top());
                quotes.push(narrow_painted.reply_rect.unwrap());
                assert!(narrow.width <= 250.0, "narrow bubble must respect available width");
            }
            let (text_width, show_thumb) = super::v1_sticker_reply_text_width(72.0, true, true);
            assert!(!show_thumb);
            assert!(text_width >= 40.0);
        });
        result.textures_delta.clear();
        // The quoted name is painted inside its own box, never over the sticker.
        let names: Vec<_> = result.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Ana" => Some(text.pos),
            _ => None,
        }).collect();
        assert_eq!(names.len(), quotes.len());
        for (name, quote) in names.iter().zip(&quotes) {
            assert!(quote.contains(*name), "{name:?} outside {quote:?}");
        }
    }

    #[test]
    fn sticker_reply_faces_the_chat_middle_on_either_side() {
        let ctx = egui::Context::default();
        let theme = theme::DEFAULT_THEME;
        appearance::apply_theme(&ctx, theme);
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            for (outgoing, left) in [(false, false), (false, true), (true, false), (true, true)] {
                let target = test_message(1, false, 11, "Ana", "Mensagem original citada");
                let mut reply = test_message(2, outgoing, 12, "Bia", "");
                reply.kind = "sticker".into();
                (reply.image_w, reply.image_h) = (512, 456);
                reply.reply_to_id = Some(1);
                let rows = [target, reply];
                let bubble = Bubble::measure_with_alignment(
                    ui, &rows, 1, 350.0, true, left, left, false, theme, 1.0, false, None, None,
                    &Default::default(),
                );
                assert!(!bubble.sticker_reply_stacked);
                let painted = bubble.paint(
                    ui, Rect::from_min_size(Pos2::ZERO, vec2(480.0, 600.0)), 0.0,
                    &rows[1], None, None, 0, 0.0, theme, AudioDisplay::default(),
                    None, None, false, false,
                );
                let (quote, sticker) = (painted.reply_rect.unwrap(), painted.media_rect.unwrap());
                let gap = if left {
                    quote.left() - sticker.right()
                } else {
                    sticker.left() - quote.right()
                };
                assert!((gap - super::SIDE_REPLY_GAP).abs() < 1.5, "outgoing={outgoing} gap={gap}");
                assert_eq!(quote.top(), sticker.top());
                // No empty band above a sticker that is not square.
                let ratio = sticker.width() / sticker.height();
                assert!((ratio - 512.0 / 456.0).abs() < 0.02, "{ratio}");
            }
        });
        result.textures_delta.clear();
    }

    #[test]
    fn cover_uv_crops_without_stretching() {
        // 16:9 frame into a 9:16 box: full height, centered horizontal slice.
        let uv = cover_uv(vec2(270.0, 480.0), vec2(1280.0, 720.0));
        assert!((uv.height() - 1.0).abs() < 1e-5);
        assert!((uv.width() - 0.31640625).abs() < 1e-5);
        assert!((uv.center().x - 0.5).abs() < 1e-5);
        // Matching ratio: whole texture.
        let uv = cover_uv(vec2(360.0, 640.0), vec2(720.0, 1280.0));
        assert!((uv.width() - 1.0).abs() < 1e-5 && (uv.height() - 1.0).abs() < 1e-5);
        // Region pixel ratio always equals the box ratio.
        let tex = vec2(320.0, 180.0);
        let uv = cover_uv(vec2(200.0, 300.0), tex);
        assert!(((uv.width() * tex.x) / (uv.height() * tex.y) - 200.0 / 300.0).abs() < 1e-4);
    }

    #[test]
    fn v2_media_width_caps_and_keeps_min() {
        assert_eq!(super::v2_media_width(16.0 / 9.0, 570.0), 420.0);
        assert_eq!(super::v2_media_width(0.5, 570.0), 240.0);
        assert_eq!(super::v2_media_width(0.1, 570.0), 120.0);
    }

    use super::*;

    #[test]
    fn two_square_photos_split_the_grid_in_equal_halves() {
        let cells = album_cells_geometry(&[1.0, 1.0], 2, 1.0, 406.0, 100.0, 3.0);
        assert_eq!(cells.len(), 2);
        assert_eq!(cells[0].1, cells[1].1);
        let (_, size) = cells[0];
        assert_eq!(size.x, ((406.0_f32 - 3.0) / 2.0).floor());
        assert_eq!(cells[1].0.x, size.x + 3.0);
    }

    #[test]
    fn wide_lead_photo_takes_the_top_of_three() {
        let cells = album_cells_geometry(&[1.778, 0.667, 0.75], 3, 1.06, 406.0, 100.0, 3.0);
        assert_eq!(cells.len(), 3);
        // The lead cell spans the full grid width on the first row.
        assert_eq!(cells[0].0.x, 0.0);
        assert_eq!(cells[0].1.x, 406.0);
        // The other two sit side by side below it with the same height.
        let (b, c) = (cells[1], cells[2]);
        assert!(b.0.y > cells[0].0.y);
        assert_eq!(b.1.y, c.1.y);
        assert!(c.0.x > b.0.x);
    }

    #[test]
    fn mixed_two_photos_follow_their_ratios() {
        let cells = album_cells_geometry(&[0.667, 1.333], 2, 1.0, 406.0, 100.0, 3.0);
        assert_eq!(cells.len(), 2);
        // Both cells share the row height and fill the grid side by side.
        assert_eq!(cells[0].1.y, cells[1].1.y);
        assert_eq!(cells[0].0.x + cells[0].1.x, cells[1].0.x - 3.0);
        assert_eq!(cells[0].1.x + cells[1].1.x + 3.0, 406.0);
    }

    #[test]
    fn complex_layout_keeps_every_cell_inside_the_grid() {
        let cells = album_cells_geometry(&[1.0; 5], 5, 1.0, 406.0, 100.0, 3.0);
        assert_eq!(cells.len(), 5);
        for (offset, size) in &cells {
            assert!(offset.x >= 0.0 && offset.y >= 0.0);
            assert!(offset.x + size.x <= 406.5);
        }
    }

    fn test_message(id: i32, outgoing: bool, sender_id: i64, sender_name: &str, text: &str) -> MessageRow {
        MessageRow {
            id,
            peer_id: -500,
            sender_id: Some(sender_id),
            sender_name: sender_name.to_owned(),
            sender_photo: None,
            unread_mention: false,
            media_unread: false,
            sender_rank: String::new(),
            date: 1_796_400_000 + i64::from(id) * 60,
            text: text.to_owned(),
            kind: "text".to_owned(),
            sticker_emoji: String::new(),
            special_media: None,
            outgoing,
            protected: false,
            expires: false,
            edited: false,
            send_state: chats::SendState::Sent,
            image_w: 0,
            image_h: 0,
            file_name: String::new(),
            file_size: 0,
            playable: false,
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
        }
    }

    #[test]
    fn message_alignment_options_move_bubbles_without_changing_authorship() {
        let ctx = egui::Context::default();
        let theme = theme::DEFAULT_THEME;
        appearance::apply_theme(&ctx, theme);
        let history = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            for visual_v2 in [false, true] {
                theme::set_visual_v2(ui.ctx(), visual_v2);
                let active_theme = theme::current(ui.ctx());
                for incoming_left in [false, true] {
                    for outgoing_left in [false, true] {
                        for outgoing in [false, true] {
                            let row = test_message(
                                10 + i32::from(outgoing),
                                outgoing,
                                42,
                                "Marina",
                                "mensagem de teste",
                            );
                            let expected_left = if outgoing { outgoing_left } else { incoming_left };
                            let bubble = Bubble::measure_with_alignment(
                                ui,
                                std::slice::from_ref(&row),
                                0,
                                430.0,
                                true,
                                incoming_left,
                                outgoing_left,
                                false,
                                active_theme,
                                1.0,
                                false,
                                None,
                                None,
                                &Default::default(),
                            );
                            assert_eq!(bubble.left_aligned, expected_left);
                            assert_eq!(bubble.avatar, !outgoing, "avatar ownership stays incoming-only");
                            let text_color = bubble.body.as_ref().unwrap().job.sections[0].format.color;
                            assert_eq!(
                                text_color,
                                if outgoing {
                                    active_theme.colors.history_text_out_fg
                                } else {
                                    active_theme.colors.window_fg
                                },
                                "alignment does not change direction colors",
                            );
                            let painted = bubble.paint(
                                ui,
                                history,
                                0.0,
                                &row,
                                None,
                                None,
                                0,
                                0.0,
                                active_theme,
                                AudioDisplay::default(),
                                None,
                                None,
                                false,
                                false,
                            );
                            let column = super::bubble_column_rect(history, visual_v2, active_theme);
                            if bubble.avatar {
                                let avatar = super::sender_avatar_rect(
                                    column,
                                    painted.bounds.bottom(),
                                    expected_left,
                                    visual_v2,
                                    active_theme,
                                );
                                assert_eq!(
                                    avatar.center().x < column.center().x,
                                    expected_left,
                                    "incoming avatar follows visual side",
                                );
                            }
                            let expected_x = super::bubble_horizontal_x(
                                column,
                                bubble.width,
                                expected_left,
                                bubble.group,
                                visual_v2,
                                active_theme,
                            );
                            assert!((painted.bounds.left() - expected_x).abs() < 0.5);
                        }
                    }
                }
            }
        });
        result.textures_delta.clear();
    }

    #[test]
    fn forwarded_message_carries_the_forwarded_from_line() {
        let ctx = egui::Context::default();
        let theme = theme::DEFAULT_THEME;
        appearance::apply_theme(&ctx, theme);
        let mut row = test_message(1, false, 10, "Ana", "repassada");
        row.forward_from = "Bruna".into();
        let rows = [row];
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            let bubble = Bubble::measure(
                ui, &rows, 0, 520.0, false, false, false, theme, 1.0, false, None, None,
                &Default::default(),
            );
            let forward = bubble.forward.as_ref().expect("forward line galley");
            assert!(forward.text().starts_with("Encaminhada de Bruna"));
            let plain = {
                let mut plain_row = rows[0].clone();
                plain_row.forward_from.clear();
                plain_row.forward_id = 0;
                Bubble::measure(
                    ui, &[plain_row], 0, 520.0, false, false, false, theme, 1.0, false, None,
                    None, &Default::default(),
                )
            };
            assert!(plain.forward.is_none());
            // A photo without a caption keeps the line too, above the picture.
            let mut photo = rows[0].clone();
            photo.kind = "photo".into();
            photo.text.clear();
            (photo.image_w, photo.image_h) = (800, 450);
            photo.forward_id = 77;
            let photos = [photo];
            let bubble = Bubble::measure(
                ui, &photos, 0, 520.0, false, false, false, theme, 1.0, false, None, None,
                &Default::default(),
            );
            assert!(!bubble.standalone_media);
            let output = bubble.paint(ui, Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0)), 0.0, &photos[0], None, None, 0, 0.0, theme, AudioDisplay::default(), None, None, false, false);
            let (avatar, media) = (output.forward_avatar_rect.unwrap(), output.media_rect.unwrap());
            assert!(avatar.top() > output.bounds.top() + 2.0 && avatar.bottom() <= media.top());
            assert!(avatar.left() > output.bounds.left() + 60.0, "after the prefix");
            assert!((media.bottom() - output.bounds.bottom()).abs() < 1.0);
            assert!(bubble.height > plain.height);
        });
        result.textures_delta.clear();
    }

    fn special_media_dialog(contact: bool) -> DialogRow {
        DialogRow { id: 501, kind: "user".into(), title: "Marina Oliveira".into(), last_text: String::new(), last_date: 0, last_outgoing: false, last_id: 0, unread: 0, read_inbox: None, details: Default::default(), pinned: false, archived: false, photo_id: None, read_outbox: 0, unread_reactions: 0, muted: false, silent: false, contact, bot: false, presence: None, can_post: true, can_send_text: true, can_send_media: true, can_send_polls: true }
    }

    fn paint_special_row(ui: &Ui, rows: &[MessageRow], replies: &ReplyLookup<'_>, theme: Theme) -> (Bubble, PaintOutput) {
        let bubble = Bubble::measure(ui, rows, 0, 520.0, false, false, false, theme, 1.0, false, None, None, replies);
        let output = bubble.paint(ui, Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0)), 0.0, &rows[0], None, None, 0, 0.0, theme, AudioDisplay::default(), None, None, false, false);
        (bubble, output)
    }

    #[test]
    fn location_card_is_map_sized_and_links_to_openstreetmap() {
        for visual_v2 in [false, true] {
            let ctx = egui::Context::default();
            theme::set_visual_v2(&ctx, visual_v2);
            let theme = theme::current(&ctx);
            let mut row = test_message(71, false, 10, "Ana", "");
            row.kind = "location".into();
            row.special_media = Some(SpecialMediaDetails::Location { latitude: -23.5, longitude: -46.6, live: false });
            let rows = [row];
            let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
                let (bubble, output) = paint_special_row(ui, &rows, &ReplyLookup::default(), theme);
                let card = bubble.special_media_card.as_ref().unwrap();
                assert_eq!(card.width, 320.0);
                assert_eq!(card.map.as_ref().unwrap().0, 200.0);
                assert!(card.height() > 200.0);
                assert!(output.links.iter().any(|(rect, url)| url.starts_with("https://www.openstreetmap.org/?mlat=-23.500000") && rect.height() >= 200.0));
            });
            result.textures_delta.clear();
        }
    }

    #[test]
    fn venue_without_geo_has_no_map_link() {
        let ctx = egui::Context::default();
        theme::set_visual_v2(&ctx, false);
        let theme = theme::current(&ctx);
        let mut row = test_message(72, false, 10, "Ana", "");
        row.kind = "location".into();
        row.special_media = Some(SpecialMediaDetails::Venue { title: Some("Parque".into()), address: Some("São Paulo".into()), latitude: None, longitude: None });
        let rows = [row];
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            let (bubble, output) = paint_special_row(ui, &rows, &ReplyLookup::default(), theme);
            assert!(bubble.special_media_card.as_ref().unwrap().map.is_some());
            assert!(output.links.is_empty());
        });
        result.textures_delta.clear();
    }

    #[test]
    fn contact_card_buttons_follow_dialog_state() {
        let mut row = test_message(73, false, 10, "Ana", "");
        row.kind = "contact".into();
        row.special_media = Some(SpecialMediaDetails::Contact { name: Some("Marina Oliveira".into()), first_name: "Marina".into(), last_name: "Oliveira".into(), phone: "5511987654321".into(), user_id: Some(501) });
        let rows = [row];
        for visual_v2 in [false, true] {
            let ctx = egui::Context::default();
            theme::set_visual_v2(&ctx, visual_v2);
            let theme = theme::current(&ctx);
            let dialogs = [special_media_dialog(false)];
            let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
                let (_, output) = paint_special_row(ui, &rows, &ReplyLookup { dialogs: Some(&dialogs), ..Default::default() }, theme);
                assert!(output.add_contact_rect.is_some());
                assert!(output.links.iter().any(|(_, url)| url == "tg://user?id=501"));
                let known_contact = [special_media_dialog(true)];
                let (_, output) = paint_special_row(ui, &rows, &ReplyLookup { dialogs: Some(&known_contact), ..Default::default() }, theme);
                assert!(output.add_contact_rect.is_none());
                assert!(output.links.iter().any(|(_, url)| url == "tg://user?id=501"));
                let (_, output) = paint_special_row(ui, &rows, &ReplyLookup::default(), theme);
                assert!(output.add_contact_rect.is_some());
                assert!(!output.links.iter().any(|(_, url)| url == "tg://user?id=501"));
            });
            result.textures_delta.clear();
        }
    }

    #[test]
    fn caption_reactions_below_text_share_last_row_with_time() {
        for v2 in [false, true] {
            let ctx = egui::Context::default();
            theme::set_visual_v2(&ctx, v2);
            let theme = theme::current(&ctx);
            let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
                for limit in [520.0, 180.0] {
                    let mut photo = test_message(1, false, 10, "Ana", "Legenda curta");
                    photo.kind = "photo".into();
                    photo.image_w = 1280;
                    photo.image_h = 720;
                    photo.reactions.push(chats::Reaction {
                        emoji: "🔥".into(), count: 1, mine: true,
                    });
                    let rows = [photo];
                    let bubble = Bubble::measure(
                        ui, &rows, 0, limit, true, false, false, theme, 1.0, false,
                        None, None, &Default::default(),
                    );
                    let output = bubble.paint(
                        ui, Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 700.0)),
                        0.0, &rows[0], None, None, 0, 0.0, theme, AudioDisplay::default(),
                        None, None, false, false,
                    );
                    let body = output.body_rect.unwrap();
                    let pill = output.reactions[0].0;
                    assert!(output.bounds.contains_rect(pill));
                    assert!(pill.top() >= body.bottom());
                    assert!((pill.left() - body.left()).abs() < 1.0);
                    let time_bottom = output.bounds.bottom() - bubble.pad_y + 1.0;
                    assert!(pill.y_range().contains(time_bottom - bubble.meta.size().y * 0.5));
                    assert!(pill.right() < output.bounds.right() - bubble.pad_x - bubble.meta.size().x);
                }
            });
            result.textures_delta.clear();
        }
    }

    #[test]
    fn v2_rectangular_sticker_uses_its_actual_height() {
        let mut row = test_message(1, false, 10, "Ana", "");
        row.kind = "sticker".into();
        row.image_w = 500;
        row.image_h = 300;
        assert_eq!(super::sticker_size(&row, 520.0), vec2(220.0, 132.0));
        row.outgoing = true;
        row.reply_to_id = Some(1);
        row.id = 2;
        let rows = [test_message(1, false, 11, "Ana", "Resposta"), row];
        let ctx = egui::Context::default();
        theme::set_visual_v2(&ctx, true);
        let theme = theme::current(&ctx);
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            let bubble = Bubble::measure(
                ui, &rows, 1, 520.0, true, false, false, theme, 1.0, false,
                None, None, &Default::default(),
            );
            let output = bubble.paint(
                ui, Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 700.0)),
                0.0, &rows[1], None, None, 0, 0.0, theme, AudioDisplay::default(),
                None, None, false, false,
            );
            let media = output.media_rect.unwrap();
            assert_eq!(media.right(), output.bounds.right());
            assert_eq!(media.size(), vec2(220.0, 132.0));
            let quote = output.reply_rect.unwrap();
            assert!((quote.top() - media.top()).abs() < 0.5);
            assert!(quote.right() <= media.left());
        });
        result.textures_delta.clear();
    }

    #[test]
    fn v2_sticker_and_round_replies_keep_quote_beside_media_without_a_card() {
        let ctx = egui::Context::default();
        theme::set_visual_v2(&ctx, true);
        let theme = theme::current(&ctx);
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            for kind in ["round", "sticker"] {
                let mut reply = test_message(2, false, 12, "Ana", "");
                reply.kind = kind.into();
                reply.playable = true;
                reply.reply_to_id = Some(1);
                let rows = [test_message(1, true, 11, "Você", "Resposta"), reply];
                let bubble = Bubble::measure(
                    ui, &rows, 1, 520.0, true, false, false, theme, 1.0, false,
                    None, None, &Default::default(),
                );
                assert!(super::transparent_media(&rows[1]));
                assert!(!bubble.sticker_reply_stacked);
                assert!(bubble.width > bubble.media);
                assert!(bubble.height > bubble.media);
            }
        });
        result.textures_delta.clear();
    }

    #[test]
    fn round_video_never_gets_a_bubble() {
        for v2 in [false, true] {
            let ctx = egui::Context::default();
            appearance::apply_theme(&ctx, theme::DEFAULT_THEME);
            theme::set_visual_v2(&ctx, v2);
            let theme = theme::current(&ctx);
            for (outgoing, replied) in [(false, false), (false, true), (true, true)] {
                let mut round = test_message(2, outgoing, 12, "Ana", "");
                round.kind = "round".into();
                round.playable = true;
                round.reply_to_id = replied.then_some(1);
                let rows = [test_message(1, false, 11, "Bia", "Mensagem original citada"), round];
                let mut output = None;
                let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
                    let bubble = Bubble::measure(
                        ui, &rows, 1, 520.0, true, false, false, theme, 1.0, false,
                        None, None, &Default::default(),
                    );
                    output = Some(bubble.paint(
                        ui, Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 700.0)),
                        0.0, &rows[1], None, None, 0, 0.0, theme, AudioDisplay::default(),
                        None, None, false, false,
                    ));
                });
                result.textures_delta.clear();
                let output = output.unwrap();
                let media = output.media_rect.unwrap();
                assert_eq!(media.size(), vec2(240.0, 240.0));
                let fill = if outgoing { theme.colors.msg_out_bg } else { theme.colors.msg_in_bg };
                let boxed = result.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Rect(r) if r.fill == fill && r.rect.contains_rect(media)));
                assert!(!boxed, "v2={v2} outgoing={outgoing} replied={replied}");
                if let Some(quote) = output.reply_rect {
                    assert!(!quote.shrink(0.5).intersects(media), "quote {quote:?} over video {media:?}");
                }
            }
        }
    }

    #[test]
    fn v2_group_photo_with_sender_paints_measured_width() {
        let ctx = egui::Context::default();
        theme::set_visual_v2(&ctx, true);
        let theme = theme::current(&ctx);
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            for (w, h) in [(1280, 720), (720, 1280)] {
                let mut photo = test_message(1, false, 10, "Ana", "Legenda");
                photo.kind = "photo".into();
                photo.image_w = w;
                photo.image_h = h;
                let rows = [photo];
                let bubble = Bubble::measure(
                    ui, &rows, 0, 520.0, true, false, false, theme, 1.0, false,
                    None, None, &Default::default(),
                );
                assert!(bubble.sender.is_some());
                let output = bubble.paint(
                    ui, Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 700.0)),
                    0.0, &rows[0], None, None, 0, 0.0, theme, AudioDisplay::default(),
                    None, None, false, false,
                );
                let area = output.media_rect.unwrap();
                assert_eq!(area.width(), bubble.media_width);
                assert_eq!(area.width(), bubble.width);
                assert!((area.width() / area.height() - w as f32 / h as f32).abs() < 0.01);
                assert!(output.bounds.contains_rect(area));
            }
        });
        result.textures_delta.clear();
    }

    #[test]
    fn classic_captioned_photo_fills_bubble_width_at_source_aspect() {
        let ctx = egui::Context::default();
        let theme = theme::DEFAULT_THEME;
        appearance::apply_theme(&ctx, theme);
        let mut photo = test_message(1, false, 10, "Ana", "Legenda da foto");
        photo.kind = "photo".into();
        photo.image_w = 1280;
        photo.image_h = 720;
        let rows = [photo];
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            let bubble = Bubble::measure(
                ui, &rows, 0, 520.0, false, false, false, theme, 1.0, false, None, None,
            &Default::default(),
            );
            assert!(!bubble.standalone_media);
            assert_eq!(bubble.media_width, bubble.width);
            assert!((bubble.media_width / bubble.media - 16.0 / 9.0).abs() < 0.01);

            let output = bubble.paint(
                ui,
                Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0)),
                0.0,
                &rows[0],
                None,
                None,
                0,
                0.0,
                theme,
                AudioDisplay::default(),
                None,
                None,
                false,
                false,
            );
            let area = output.media_rect.unwrap();
            assert_eq!(area.width(), bubble.width);
            assert_eq!(area.top(), output.bounds.top());
            assert!((area.width() / area.height() - 16.0 / 9.0).abs() < 0.01);
            let uv = cover_uv(area.size(), vec2(1280.0, 720.0));
            assert!((uv.width() - 1.0).abs() < 0.01);
            assert!((uv.height() - 1.0).abs() < 1e-5);
        });
        result.textures_delta.clear();
    }

    #[test]
    fn classic_standalone_portrait_gif_keeps_its_source_aspect() {
        let ctx = egui::Context::default();
        let theme = theme::DEFAULT_THEME;
        appearance::apply_theme(&ctx, theme);
        let mut gif = test_message(1, false, 10, "Ana", "");
        gif.kind = "gif".into();
        gif.image_w = 360;
        gif.image_h = 640;
        let rows = [gif];
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            let bubble = Bubble::measure(
                ui, &rows, 0, 520.0, false, false, false, theme, 1.0, false, None, None,
            &Default::default(),
            );
            assert!(bubble.standalone_media);
            assert!(bubble.height <= V1_MEDIA_MAX_H);
            assert!((bubble.width / bubble.height - 9.0 / 16.0).abs() < 0.01);

            let output = bubble.paint(
                ui,
                Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0)),
                0.0,
                &rows[0],
                None,
                None,
                0,
                0.0,
                theme,
                AudioDisplay::default(),
                None,
                None,
                false,
                false,
            );
            let area = output.media_rect.unwrap();
            assert!((area.width() / area.height() - 9.0 / 16.0).abs() < 0.01);
            let uv = cover_uv(area.size(), vec2(360.0, 640.0));
            assert!((uv.width() - 1.0).abs() < 1e-5);
            assert!((uv.height() - 1.0).abs() < 1e-5);
        });
        result.textures_delta.clear();
    }

    #[test]
    fn v2_column_centers_at_696px_while_classic_v1_uses_full_history() {
        let wide = Rect::from_min_size(pos2(340.0, 0.0), vec2(1100.0, 800.0));
        let v1_col = bubble_column_rect(wide, false, theme::DEFAULT_THEME);
        assert_eq!(v1_col, wide);
        assert_eq!(history_column_width(1100.0, false, theme::DEFAULT_THEME), 1100.0);

        let v2_col = bubble_column_rect(wide, true, crate::visual_v2::WEB_V2_NIGHT_THEME);
        assert_eq!(v2_col.width(), 760.0);
        assert!((v2_col.center().x - wide.center().x).abs() < 1e-4);
        assert_eq!(
            history_column_width(1100.0, true, crate::visual_v2::WEB_V2_NIGHT_THEME),
            760.0
        );

        let narrow = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 800.0));
        let v2_narrow = bubble_column_rect(narrow, true, crate::visual_v2::WEB_V2_NIGHT_THEME);
        assert_eq!(v2_narrow.left(), 16.0);
        assert_eq!(v2_narrow.width(), 468.0);
        assert_eq!(
            history_column_width(500.0, true, crate::visual_v2::WEB_V2_NIGHT_THEME),
            468.0
        );
    }

    #[test]
    fn caption_less_album_is_frameless_only_in_v2() {
        assert!(album_frameless(true, true));
        assert!(!album_frameless(true, false));
        assert!(!album_frameless(false, true));
    }

    #[test]
    fn album_caption_can_belong_to_a_later_item() {
        let rows = [
            test_message(1, false, 1, "A", ""),
            test_message(2, false, 1, "A", "Legenda"),
            test_message(3, false, 1, "A", ""),
        ];
        assert_eq!(album_caption_index(&rows, 0, rows.len()), 1);
        assert_eq!(album_caption_index(&rows, 2, rows.len()), 2);
    }

    #[test]
    fn v2_bubble_corners_15_5_0_vs_classic_v1_16_6() {
        let v2 = crate::visual_v2::WEB_V2_NIGHT_THEME;
        let v1 = theme::DEFAULT_THEME;

        // Visual v2 (Web A): 15px large, 6px small corner, tail corner is also 6px (no SVG tail).
        for (left, top, tail, media, want) in [
            (true, false, true, false, CornerRadius { nw: 15, ne: 15, sw: 6, se: 15 }),
            (false, false, true, false, CornerRadius { nw: 15, ne: 15, sw: 15, se: 6 }),
            (true, false, false, false, CornerRadius { nw: 15, ne: 15, sw: 6, se: 15 }),
            (true, true, false, false, CornerRadius { nw: 6, ne: 15, sw: 6, se: 15 }),
            (false, true, true, false, CornerRadius { nw: 15, ne: 6, sw: 15, se: 6 }),
            (true, false, true, true, CornerRadius { nw: 15, ne: 15, sw: 6, se: 15 }),
        ] {
            assert_eq!(bubble_corners(left, top, tail, media, true, v2), want);
        }

        // Classic v1: 16px large, 6px small, untouched.
        assert_eq!(
            bubble_corners(true, false, true, false, false, v1),
            CornerRadius { nw: 16, ne: 16, sw: 6, se: 16 }
        );
        assert_eq!(
            bubble_corners(false, false, true, false, false, v1),
            CornerRadius { nw: 16, ne: 16, sw: 16, se: 6 }
        );
        assert_eq!(
            bubble_corners(true, true, false, false, false, v1),
            CornerRadius { nw: 6, ne: 16, sw: 6, se: 16 }
        );
        assert_eq!(
            bubble_corners(false, true, false, false, false, v1),
            CornerRadius { nw: 16, ne: 6, sw: 16, se: 6 }
        );
    }

    #[test]
    fn v2_curved_tail_sweeps_smoothly_and_mirrors_symmetrically() {
        let rect = Rect::from_min_size(pos2(200.0, 100.0), vec2(220.0, 48.0));
        let right = v2_bubble_tail_points(rect, true);
        let left = v2_bubble_tail_points(rect, false);

        assert_eq!(right.len(), left.len());
        assert_eq!(right[0], pos2(rect.right(), rect.bottom() - 17.0));
        assert_eq!(left[0], pos2(rect.left(), rect.bottom() - 17.0));
        assert_eq!(right.last().unwrap().y, rect.bottom());
        assert_eq!(left.last().unwrap().y, rect.bottom());

        // Outgoing tail protrudes to the right; incoming tail protrudes symmetrically to the left.
        let max_right = right.iter().map(|p| p.x - rect.right()).fold(0.0_f32, f32::max);
        let max_left = left.iter().map(|p| rect.left() - p.x).fold(0.0_f32, f32::max);
        assert!((max_right - max_left).abs() < 1e-4);
        assert!(max_right >= 8.5 && max_right <= 10.0);

        // Every sampled point descends monotonically toward the bottom edge and preserves
        // star-shaped angle monotonicity around the interior corner anchor.
        let origin_r = pos2(rect.right() - 1.0, rect.bottom());
        let mut prev_angle = -std::f32::consts::PI;
        for pair in right.windows(2) {
            assert!(pair[1].y >= pair[0].y - 1e-4);
            let angle = (pair[1].y - origin_r.y).atan2(pair[1].x - origin_r.x);
            assert!(angle >= prev_angle - 1e-4);
            prev_angle = angle;
        }
    }

    #[test]
    fn v2_web_k_colors_and_reply_strip_vs_classic_v1() {
        let night = crate::visual_v2::WEB_V2_NIGHT_THEME;
        let day = crate::visual_v2::WEB_V2_DAY_THEME;
        let classic = theme::DEFAULT_THEME;

        // Brand Night/Day bubble & text/time colors.
        assert_eq!(night.colors.msg_in_bg, Color32::from_rgb(0x21, 0x21, 0x21));
        assert_eq!(night.colors.msg_out_bg, Color32::from_rgb(0x1D, 0x5C, 0x8C));
        assert_eq!(night.colors.history_text_out_fg, Color32::from_rgb(0xFF, 0xFF, 0xFF));
        assert_eq!(
            night.colors.msg_out_date_fg,
            Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0xC0)
        );
        assert_eq!(day.colors.msg_in_bg, Color32::from_rgb(0xFF, 0xFF, 0xFF));
        assert_eq!(day.colors.msg_out_bg, Color32::from_rgb(0xDC, 0xEF, 0xFC));
        assert_eq!(day.colors.history_text_out_fg, Color32::from_rgb(0x00, 0x00, 0x00));
        assert_eq!(day.colors.msg_out_date_fg, Color32::from_rgb(0x2A, 0x6A, 0x96));

        // Web A shadow rgba(16, 16, 16, 0.61).
        assert_eq!(V2_BUBBLE_SHADOW_RGB, (16, 16, 16));
        assert_eq!(V2_BUBBLE_SHADOW_ALPHA, 156);

        // Outgoing reply quote box: rgba(255,255,255,0.10), 2px #FFFFFF left bar, radius 4px.
        let v2_night_reply = reply_box_style(
            true,
            night.colors.msg_out_reply_bar_color,
            true,
            night.colors,
        );
        assert_eq!(v2_night_reply.radius, 4);
        assert_eq!(v2_night_reply.bar_width, 2.0);
        assert_eq!(
            v2_night_reply.bg,
            Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0x1A)
        );
        assert_eq!(v2_night_reply.bar_color, Color32::from_rgb(0xFF, 0xFF, 0xFF));
        assert_eq!(v2_night_reply.text_color, Color32::from_rgb(0xFF, 0xFF, 0xFF));

        let v2_day_reply = reply_box_style(
            true,
            day.colors.msg_out_reply_bar_color,
            true,
            day.colors,
        );
        assert_eq!(v2_day_reply.radius, 4);
        assert_eq!(v2_day_reply.bar_width, 2.0);
        assert_eq!(v2_day_reply.bar_color, Color32::from_rgb(0x18, 0x77, 0xB5));

        // Classic v1 reply quote box stays 5px radius, 2.5px bar.
        let v1_reply = reply_box_style(
            true,
            classic.colors.msg_out_reply_bar_color,
            false,
            classic.colors,
        );
        assert_eq!(v1_reply.radius, 5);
        assert_eq!(v1_reply.bar_width, 2.5);
        assert_eq!(v1_reply.bg, classic.colors.reply_out_bg);
    }

    #[test]
    fn v2_date_pill_avatar_media_overlay_and_selection_vs_classic_v1() {
        let night = crate::visual_v2::WEB_V2_NIGHT_THEME;
        let day = crate::visual_v2::WEB_V2_DAY_THEME;
        let classic = theme::DEFAULT_THEME;

        // Date pill: radius 14px, padding 4.5px 10px, Night rgba(46,155,224,0.30) / Day rgba(0,0,0,0.22).
        let text_sz = vec2(64.0, 20.0);
        let pill_night = date_pill_geometry(text_sz, true, night);
        assert_eq!(pill_night.radius, 13);
        assert_eq!(pill_night.size, vec2(84.0, 29.0));
        assert_eq!(
            pill_night.bg,
            Color32::from_rgba_unmultiplied_const(0x2A, 0x2A, 0x2A, 0xCC)
        );
        assert_eq!(pill_night.fg, Color32::WHITE);

        let pill_day = date_pill_geometry(text_sz, true, day);
        assert_eq!(pill_day.radius, 13);
        assert_eq!(
            pill_day.bg,
            Color32::from_rgba_unmultiplied_const(0x36, 0x54, 0x6F, 0xCC)
        );
        assert_eq!(pill_day.fg, Color32::WHITE);

        let pill_v1 = date_pill_geometry(text_sz, false, classic);
        assert_eq!(pill_v1.radius, 12);
        assert_eq!(pill_v1.size, vec2(86.0, 23.0));

        // Group sender avatar: 34x34 in v2 vs 33x33 in Classic v1.
        let history = Rect::from_min_size(pos2(0.0, 0.0), vec2(1100.0, 800.0));
        let v2_col = bubble_column_rect(history, true, night);
        let v2_avatar = sender_avatar_rect(v2_col, 200.0, true, true, night);
        assert_eq!(v2_avatar.size(), vec2(34.0, 34.0));
        assert!(v2_avatar.left() >= v2_col.left());

        let v1_avatar = sender_avatar_rect(history, 200.0, true, false, classic);
        assert_eq!(v1_avatar.size(), vec2(33.0, 33.0));
        assert_eq!(v1_avatar.left(), 12.0);

        // Media time overlay: #00000059 in v2 vs #00000080 in Classic v1.
        assert_eq!(
            media_time_overlay_bg(true, night.colors),
            Color32::from_rgba_unmultiplied_const(0, 0, 0, 0x59)
        );
        assert_eq!(
            media_time_overlay_bg(false, classic.colors),
            Color32::from_rgba_unmultiplied(0, 0, 0, 128)
        );

        // Full-row selection highlight spans the entire history width with rgba(46,155,224,0.30).
        let bubble = Rect::from_min_size(pos2(450.0, 120.0), vec2(260.0, 48.0));
        let sel_row = v2_selection_row_rect(history, bubble, 0.0);
        assert_eq!(sel_row.left(), history.left());
        assert_eq!(sel_row.right(), history.right());
        assert!(sel_row.width() > v2_col.width());
        assert_eq!(
            night.colors.msg_select_overlay,
            Color32::from_rgba_unmultiplied_const(0x2E, 0x9B, 0xE0, 0x4D)
        );
    }

    #[test]
    fn classic_reply_keeps_the_excerpt_visible_beside_the_thumbnail() {
        let ctx = egui::Context::default();
        let theme = theme::DEFAULT_THEME;
        appearance::apply_theme(&ctx, theme);
        let mut photo = test_message(1, false, 11, "Ana", "Uma foto");
        photo.kind = "photo".into();
        photo.image_w = 320;
        photo.image_h = 240;
        let mut reply = test_message(2, false, 12, "Bia", "Ok");
        reply.reply_to_id = Some(1);
        let rows = [photo, reply];
        let mut result = ctx.run_ui(egui::RawInput::default(), |ui| {
            let bubble = Bubble::measure(ui, &rows, 1, 400.0, false, false, false,
                theme, 1.0, false, None, None, &Default::default());
            assert!(bubble.reply_thumb);
            bubble.paint(ui, Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 400.0)),
                0.0, &rows[1], None, None, 0, 0.0, theme, AudioDisplay::default(),
                None, None, false, false);
        });
        result.textures_delta.clear();
        assert!(result.shapes.iter().any(|shape| {
            matches!(&shape.shape, Shape::Text(text) if text.galley.text() == "Uma foto"
                && shape.clip_rect.contains(text.pos + text.galley.size() * 0.5))
        }));
    }

    #[test]
    fn paint_pipeline_proves_v2_and_classic_v1_end_to_end() {
        let mut photo = test_message(4, false, -101, "Marina", "");
        photo.kind = "photo".to_owned();
        photo.image_w = 1280;
        photo.image_h = 720;
        photo.sender_name.clear(); // standalone media (no sender header)

        let mut reply_out = test_message(3, true, -99, "Você", "Confirmado para amanhã.");
        reply_out.reply_to_id = Some(1);

        let mut service = test_message(5, false, -101, "Marina", "Marina created the group");
        service.kind = "service".to_owned();

        let rows = vec![
            test_message(1, false, -101, "Marina", "Bom dia, tudo pronto?"),
            test_message(2, false, -101, "Marina", "Seguem os ajustes do layout."),
            reply_out,
            photo,
            service,
        ];
        let history = Rect::from_min_size(pos2(0.0, 0.0), vec2(1100.0, 900.0));

        let run_pass = |visual_v2: bool, night: bool| {
            let ctx = egui::Context::default();
            theme::set_night(&ctx, night);
            theme::set_visual_v2(&ctx, visual_v2);
            let active = theme::current(&ctx);
            let mut outputs = Vec::new();
            let mut full = ctx.run_ui(egui::RawInput::default(), |ui| {
                let col_w = history_column_width(history.width(), visual_v2, active);
                let limit = ((col_w - 32.0) * 0.74)
                    .clamp(136.0, active.metrics.bubble_max_width)
                    .floor();
                let mut y = history.top();
                for i in 0..rows.len() {
                    let b = Bubble::measure(
                        ui,
                        &rows,
                        i,
                        limit,
                        true,
                        false,
                        false,
                        active,
                        1.0,
                        false,
                        None,
                        None,
                    &Default::default(),
                    );
                    let out = b.paint(
                        ui,
                        history,
                        y,
                        &rows[i],
                        None,
                        None,
                        10,
                        0.0,
                        active,
                        AudioDisplay::default(),
                        None,
                        None,
                        true,
                        i == 2, // select the outgoing reply message
                    );
                    outputs.push(out);
                    y += b.extent();
                }
            });
            full.textures_delta.clear();
            (outputs, full.shapes)
        };

        let collect_rects = |shapes: &[egui::epaint::ClippedShape]| -> Vec<egui::epaint::RectShape> {
            fn walk(shape: &Shape, out: &mut Vec<egui::epaint::RectShape>) {
                match shape {
                    Shape::Rect(r) => out.push(r.clone()),
                    Shape::Vec(v) => {
                        for s in v {
                            walk(s, out);
                        }
                    }
                    _ => {}
                }
            }
            let mut rects = Vec::new();
            for clipped in shapes {
                walk(&clipped.shape, &mut rects);
            }
            rects
        };


        // 1. Classic v1 path must remain 100% untouched.
        let (v1_out, v1_shapes) = run_pass(false, true);
        let v1_rects = collect_rects(&v1_shapes);
        assert_eq!(v1_out[0].bounds.left(), 55.0); // history.left() + (33 + 22)
        assert_eq!(v1_out[2].bounds.right(), history.right() - 14.0);
        assert!(v1_out[2].reply_rect.is_some());
        assert!(v1_out[2].selection_checkbox.is_some());
        assert!(v1_rects.iter().any(|r| {
            r.fill == theme::DEFAULT_THEME.colors.msg_out_bg
                && r.corner_radius == CornerRadius { nw: 16, ne: 16, sw: 16, se: 6 }
        }));
        assert!(v1_rects.iter().any(|r| {
            r.fill == theme::DEFAULT_THEME.colors.msg_service_bg
                && r.corner_radius == CornerRadius::same(12)
        }));
        // tdesktop keeps the media timestamp pill visible without hover.
        assert!(v1_rects.iter().any(|r| {
            r.fill == Color32::from_rgba_unmultiplied(0, 0, 0, 128)
        }));
        // Classic v1 never draws a full-row selection band spanning history.width().
        assert!(!v1_rects.iter().any(|r| {
            r.fill == theme::DEFAULT_THEME.colors.msg_select_overlay
                && (r.rect.width() - history.width()).abs() < 1.0
        }));

        // 2. Visual v2 Night path: centered 696px column, 15/5/0 radii, curved tail mesh,
        // shadow, #212121 / #8774E1 bubbles, 4px/2px reply strip, 14px date pill, #00000059
        // media overlay, and full-row rgba(46,155,224,0.30) selection highlight.
        let (v2_out, v2_shapes) = run_pass(true, true);
        let v2_rects = collect_rects(&v2_shapes);
        let expected_col = bubble_column_rect(history, true, crate::visual_v2::WEB_V2_NIGHT_THEME);
        assert_eq!(expected_col.width(), 760.0);
        assert!(v2_out[0].bounds.left() > expected_col.left());
        assert!(v2_out[2].bounds.right() <= expected_col.right());
        assert!(v2_out[2].bounds.right() - v2_out[0].bounds.left() <= 760.0);
        // Incoming first-of-group (15/15/5/15) and last-of-group (5/15/0/15) fills.
        assert!(v2_rects.iter().any(|r| {
            r.fill == Color32::from_rgb(0x21, 0x21, 0x21)
                && r.corner_radius == CornerRadius { nw: 15, ne: 15, sw: 6, se: 15 }
        }));
        assert!(v2_rects.iter().any(|r| {
            r.fill == Color32::from_rgb(0x21, 0x21, 0x21)
                && r.corner_radius == CornerRadius { nw: 6, ne: 15, sw: 6, se: 15 }
        }));
        // Outgoing #1D5C8C bubble with 6px tail corner.
        assert!(v2_rects.iter().any(|r| {
            r.fill == Color32::from_rgb(0x1D, 0x5C, 0x8C)
                && r.corner_radius == CornerRadius { nw: 15, ne: 15, sw: 15, se: 6 }
        }));
        // Outgoing reply quote box: rgba(255,255,255,0.10), radius 4px, 2px #FFFFFF left bar.
        assert!(v2_rects.iter().any(|r| {
            r.fill == Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 0x1A)
                && r.corner_radius == CornerRadius::same(4)
        }));
        assert!(v2_rects.iter().any(|r| {
            r.fill == Color32::from_rgb(0xFF, 0xFF, 0xFF)
                && (r.rect.width() - 2.0).abs() < 1e-4
        }));
        // Date pill & service pill: radius 13px, bg night #2A2A2A at 80% (visible on the black Web A wallpaper).
        assert!(v2_rects.iter().any(|r| {
            r.fill == Color32::from_rgba_unmultiplied_const(0x2A, 0x2A, 0x2A, 0xCC)
                && r.corner_radius == CornerRadius::same(13)
        }));
        // Media time overlay #00000059 stays visible without hover.
        assert!(v2_rects.iter().any(|r| {
            r.fill == Color32::from_rgba_unmultiplied_const(0, 0, 0, 0x59)
        }));
        // Full-row selection highlight spanning full history width with rgba(46,155,224,0.30).
        assert!(v2_rects.iter().any(|r| {
            r.fill == Color32::from_rgba_unmultiplied_const(0x2E, 0x9B, 0xE0, 0x4D)
                && (r.rect.width() - history.width()).abs() < 1.0
                && r.corner_radius == CornerRadius::ZERO
        }));

        // 3. Visual v2 Day path: #FFFFFF incoming, #DCEFFC outgoing, rgba(0,0,0,0.22) date pill.
        let (_v2_day_out, v2_day_shapes) = run_pass(true, false);
        let v2_day_rects = collect_rects(&v2_day_shapes);
        assert!(v2_day_rects.iter().any(|r| {
            r.fill == Color32::from_rgb(0xFF, 0xFF, 0xFF)
                && r.corner_radius == CornerRadius { nw: 6, ne: 15, sw: 6, se: 15 }
        }));
        assert!(v2_day_rects.iter().any(|r| {
            r.fill == Color32::from_rgb(0xDC, 0xEF, 0xFC)
                && r.corner_radius == CornerRadius { nw: 15, ne: 15, sw: 15, se: 6 }
        }));
        assert!(v2_day_rects.iter().any(|r| {
            r.fill == Color32::from_rgba_unmultiplied_const(0x36, 0x54, 0x6F, 0xCC)
                && r.corner_radius == CornerRadius::same(13)
        }));
    }
}

/// Temp-data key holding the time a message's spoiler was revealed.
pub fn spoiler_reveal_id(peer: i64, id: i32) -> egui::Id {
    egui::Id::new(("spoiler-reveal", peer, id))
}

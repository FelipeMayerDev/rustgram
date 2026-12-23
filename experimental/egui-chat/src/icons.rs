use std::collections::HashMap;

use eframe::egui::{
    self, Color32, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Ui, vec2,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    // Navigation / Shell
    Menu,
    Search,
    /// tdesktop `top_bar_search`: the padded 32px header icon.
    TopBarSearch,
    Close,
    Back,
    InfoSidebar,
    More,
    // Chat / Dialog status & types
    Group,
    Channel,
    Bot,
    Pin,
    Unpin,
    Mute,
    Unmute,
    VolumeMuted,
    Volume,
    Archive,
    Unarchive,
    Read,
    Unread,
    Views,
    // Composer
    Attach,
    BotCommands,
    Emoji,
    Mic,
    Send,
    Schedule,
    SaveCheck,
    // Message actions / Menus
    Reply,
    Edit,
    Forward,
    Copy,
    Save,
    Link,
    Report,
    Select,
    Delete,
    Clear,
    Leave,
    // Floating / Folder / Info / Drawer
    DownArrow,
    MentionAt,
    AllChats,
    Folder,
    Contacts,
    Saved,
    Settings,
    Animations,
    Lock,
    LogOut,
    Photo,
    Video,
    File,
    Location,
    Dice,
    Audio,
    Voice,
    Gif,
    Sticker,
    Poll,
    Contact,
    Refresh,
    Wallpaper,
    Play,
    Pause,
    Fullscreen,
    FullscreenExit,
    Info,
    SkipPrevious,
    SkipNext,
    Paperclip,
    // The paperclip menu.
    AttachPhoto,
    AttachFile,
    AttachPoll,
    Article,
    AttachLocation,
    AttachMusic,
    Call,
    Camera,
    Birthday,
    MoreVertical,
}

#[derive(Clone, Default)]
struct SvgTextureCache(HashMap<(Icon, u16), TextureHandle>);

macro_rules! svg {
    ($path:literal) => {
        include_str!(concat!(
            "../assets/telegram-desktop-icons/Telegram/Resources/icons/",
            $path
        ))
    };
}
/// Upstream ships these glyphs only as opaque white-on-black `@3x` PNG masks.
macro_rules! png {
    ($path:literal) => {
        include_bytes!(concat!(
            "../assets/telegram-desktop-icons/Telegram/Resources/icons/",
            $path,
            "@3x.png"
        ))
    };
}

enum Source {
    Svg(&'static str),
    Png(&'static [u8]),
}

use Source::{Png, Svg};

/// Telegram Desktop asset for `icon`, if upstream ships one. Glyphs with no
/// upstream asset keep the drawings in [`draw`].
fn source(icon: Icon) -> Option<Source> {
    Some(match icon {
        Icon::Menu => Svg(svg!("wallet/menu_bars.svg")),
        Icon::Search | Icon::TopBarSearch => Png(png!("top_bar_search")),
        Icon::Back => Png(png!("title_back")),
        Icon::More => Png(png!("profile/profile_more")),
        Icon::Group => Png(png!("folders/folders_group")),
        Icon::Channel => Png(png!("dialogs/dialogs_channel")),
        Icon::Bot => Png(png!("dialogs/dialogs_bot")),
        Icon::Pin => Png(png!("menu/pin")),
        Icon::Unpin => Png(png!("menu/unpin")),
        Icon::Archive => Png(png!("folders/folders_type_archived")),
        Icon::Unarchive => Png(png!("menu/unarchive")),
        Icon::Read => Png(png!("menu/read_ticks")),
        Icon::Unread => Png(png!("menu/unread")),
        Icon::Mic | Icon::Voice => Png(png!("voice_lock/input_mic_s")),
        Icon::BotCommands => Png(png!("menu/bot_commands")),
        Icon::Schedule => Png(png!("chat/input_schedule")),
        Icon::Reply => Png(png!("menu/reply")),
        Icon::Forward => Png(png!("menu/forward")),
        Icon::Copy => Png(png!("menu/copy")),
        Icon::Save => Png(png!("menu/save_image")),
        Icon::Select => Png(png!("menu/select")),
        Icon::Delete => Png(png!("menu/delete")),
        Icon::Clear => Png(png!("menu/clear")),
        Icon::DownArrow => Png(png!("history_down_arrow")),
        Icon::Saved => Png(png!("menu/saved_messages")),
        Icon::Contacts => Png(png!("folders/folders_type_contacts")),
        Icon::Gif => Png(png!("menu/gif")),
        Icon::Close => Svg(svg!("menu/rich/cancel.svg")),
        Icon::InfoSidebar => Svg(svg!("chat/menu_sidebar1.svg")),
        Icon::Mute => Svg(svg!("profile/mute.svg")),
        Icon::Unmute => Svg(svg!("profile/unmute.svg")),
        Icon::Attach => Svg(svg!("menu/rich/media_add.svg")),
        Icon::Emoji => Svg(svg!("menu/rich/emoji.svg")),
        Icon::Send => Svg(svg!("menu/rich/send.svg")),
        Icon::SaveCheck => Svg(svg!("menu/rich/save.svg")),
        Icon::Edit => Svg(svg!("profile/edit_info.svg")),
        Icon::Link => Svg(svg!("menu/rich/link.svg")),
        Icon::Report => Svg(svg!("profile/report.svg")),
        Icon::Leave => Svg(svg!("profile/leave.svg")),
        Icon::MentionAt => Svg(svg!("dialogs/dialogs_chatlist_mention.svg")),
        Icon::AllChats => Svg(svg!("folders/svg/folders_all.svg")),
        Icon::Folder => Svg(svg!("folders/svg/folders_custom.svg")),
        Icon::Lock => Svg(svg!("folders/svg/folders_private.svg")),
        Icon::Settings => Svg(svg!("folders/svg/section_settings.svg")),
        // ponytail: tdesktop’s wallpaper glyph is not in the bundled icon set.
        Icon::Photo | Icon::Wallpaper => Svg(svg!("local_storage/photos.svg")),
        Icon::Video => Svg(svg!("local_storage/videos.svg")),
        Icon::File => Svg(svg!("local_storage/documents.svg")),
        Icon::Location => Svg(svg!("menu/rich/location.svg")),
        Icon::Dice => Svg(svg!("chat/mini_roll.svg")),
        Icon::AttachPhoto => Png(png!("menu/image")),
        Icon::AttachFile => Png(png!("menu/file")),
        Icon::AttachPoll => Png(png!("menu/create_poll")),
        Icon::AttachLocation => Png(png!("menu/payment_address")),
        Icon::AttachMusic => Png(png!("menu/sound_select")),
        Icon::Article => Svg(svg!("menu/article_rich.svg")),
        Icon::Audio => Svg(svg!("menu/rich/audio.svg")),
        Icon::Sticker => Svg(svg!("local_storage/stickers.svg")),
        Icon::Poll => Svg(svg!("poll/general/outline_poll_add.svg")),
        Icon::Contact => Svg(svg!("chat/large_user_tag.svg")),
        Icon::Refresh => Svg(svg!("chat/refresh.svg")),
        Icon::Call => Svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#ffffff" d="M6.6 10.8c1.4 2.8 3.8 5.1 6.6 6.6l2.2-2.2c.3-.3.7-.4 1-.2 1.1.4 2.3.6 3.6.6.6 0 1 .4 1 1V20c0 .6-.4 1-1 1C10.6 21 3 13.4 3 4c0-.6.4-1 1-1h3.5c.6 0 1 .4 1 1 0 1.3.2 2.5.6 3.6.1.3 0 .7-.2 1z"/></svg>"##,
        ),
        Icon::Camera => Svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path fill="#ffffff" fill-rule="evenodd" d="M9 4 7.2 6H4a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-3.2L15 4zm3 4.5a4.5 4.5 0 1 1 0 9 4.5 4.5 0 0 1 0-9zm0 1.8a2.7 2.7 0 1 0 0 5.4 2.7 2.7 0 0 0 0-5.4z"/></svg>"##,
        ),
        Icon::Birthday => Svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><g stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 20v-7a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v7M3 20h18M4 15.5c1.3 1.3 2.7 1.3 4 0s2.7-1.3 4 0 2.7 1.3 4 0 2.7-1.3 4 0M12 11V8"/></g><path fill="#ffffff" d="M12 2.5c1 1.3 1.6 2 1.6 2.9a1.6 1.6 0 0 1-3.2 0c0-.9.6-1.6 1.6-2.9z"/></svg>"##,
        ),
        Icon::Volume => Svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><g fill="#ffffff"><path d="M3 9v6h4l5 5V4L7 9z"/><path d="M14 8.5a5 5 0 0 1 0 7v-2a3 3 0 0 0 0-3zM16.2 6.3a8 8 0 0 1 0 11.4l-1.4-1.4a6 6 0 0 0 0-8.6z"/></g></svg>"##,
        ),
        Icon::VolumeMuted => Svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><g fill="#ffffff"><path d="M3 9v6h4l5 5V4L7 9z"/><path d="M15.3 9.7l1.4-1.4 2.3 2.3 2.3-2.3 1.4 1.4-2.3 2.3 2.3 2.3-1.4 1.4-2.3-2.3-2.3 2.3-1.4-1.4 2.3-2.3z"/></g></svg>"##,
        ),
        Icon::MoreVertical => Svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><g fill="#ffffff"><circle cx="12" cy="5" r="2"/><circle cx="12" cy="12" r="2"/><circle cx="12" cy="19" r="2"/></g></svg>"##,
        ),
        Icon::Paperclip => Svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"><path d="M21.44 11.05l-9.19 9.19a6 6 0 0 1-8.49-8.49l9.19-9.19a4 4 0 0 1 5.66 5.66l-9.2 9.19a2 2 0 0 1-2.83-2.83l8.49-8.48" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"##,
        ),
        _ => return None,
    })
}

fn texture(p: &Painter, icon: Icon, size: f32) -> Option<TextureHandle> {
    let pixels = (size * p.pixels_per_point()).round().clamp(1.0, 512.0) as u16;
    let key = (icon, pixels);
    let cache_id = egui::Id::unique("rustgram.telegram-desktop-svg-icons");
    if let Some(texture) = p.ctx().data_mut(|data| {
        data.get_temp_mut_or_default::<SvgTextureCache>(cache_id)
            .0
            .get(&key)
            .cloned()
    }) {
        return Some(texture);
    }

    let image = rasterize(source(icon)?, pixels)?;
    let texture = p.ctx().load_texture(
        format!("telegram-desktop-{icon:?}-{pixels}"),
        image,
        TextureOptions::LINEAR,
    );
    p.ctx().data_mut(|data| {
        data.get_temp_mut_or_default::<SvgTextureCache>(cache_id)
            .0
            .insert(key, texture.clone());
    });
    Some(texture)
}

/// Rasterizes `source` into a `size` px square, scaled uniformly and centered
/// so non-square glyphs keep their aspect, as white with the asset's coverage
/// as alpha (luminance for PNG masks).
fn rasterize(source: Source, size: u16) -> Option<egui::ColorImage> {
    match source {
        Svg(svg) => rasterize_svg(svg, size),
        Png(png) => rasterize_png(png, size),
    }
}

fn rasterize_svg(svg: &str, size: u16) -> Option<egui::ColorImage> {
    let tree = resvg::usvg::Tree::from_data(svg.as_bytes(), &resvg::usvg::Options::default())
        .ok()?;
    let size_px = u32::from(size);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size_px, size_px)?;
    let svg_size = tree.size();
    let scale = size_px as f32 / svg_size.width().max(svg_size.height());
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(
            (size_px as f32 - svg_size.width() * scale) / 2.0,
            (size_px as f32 - svg_size.height() * scale) / 2.0,
        ),
        &mut pixmap.as_mut(),
    );

    let mut rgba = pixmap.data().to_vec();
    for pixel in rgba.chunks_exact_mut(4) {
        pixel[..3].fill(255);
    }
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [usize::from(size), usize::from(size)],
        &rgba,
    ))
}

fn rasterize_png(png: &[u8], size: u16) -> Option<egui::ColorImage> {
    let decoded = image::load_from_memory(png).ok()?.to_rgb8();
    let size_px = u32::from(size);
    // Fit into the square like the SVG path does.
    let scale = f64::from(size_px) / f64::from(decoded.width().max(decoded.height()));
    let (w, h) = (
        (f64::from(decoded.width()) * scale).round().max(1.0) as u32,
        (f64::from(decoded.height()) * scale).round().max(1.0) as u32,
    );
    let scaled = image::imageops::resize(&decoded, w, h, image::imageops::FilterType::Triangle);
    let mut rgba = vec![0; (size_px * size_px * 4) as usize];
    let left = ((size_px - w) / 2) as usize * 4;
    for (y, row) in scaled.rows().enumerate() {
        let offset = ((size_px - h) / 2 + y as u32) as usize * size_px as usize * 4 + left;
        for (dst, pixel) in rgba[offset..offset + w as usize * 4]
            .chunks_exact_mut(4)
            .zip(row)
        {
            dst[..3].fill(255);
            dst[3] = pixel.0[0];
        }
    }
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [size_px as usize, size_px as usize],
        &rgba,
    ))
}

pub fn draw(p: &Painter, center: Pos2, icon: Icon, size: f32, color: Color32) {
    if let Some(texture) = texture(p, icon, size) {
        p.image(
            texture.id(),
            Rect::from_center_size(center, vec2(size, size)),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            color,
        );
        return;
    }

    let s = size / 20.0;
    let stroke = Stroke::new((1.65 * s).max(1.2), color);
    let thin = Stroke::new((1.35 * s).max(1.0), color);
    let pt = |x: f32, y: f32| center + vec2(x * s, y * s);
    let poly = |pts: &[(f32, f32)], st: Stroke| {
        p.add(Shape::line(
            pts.iter().map(|&(x, y)| pt(x, y)).collect(),
            st,
        ));
    };
    let rect_s = |cx: f32, cy: f32, w: f32, h: f32, r: f32, st: Stroke| {
        p.rect_stroke(
            Rect::from_center_size(pt(cx, cy), vec2(w * s, h * s)),
            r * s,
            st,
            StrokeKind::Middle,
        );
    };

    match icon {
        Icon::Animations => {
            p.circle_stroke(center, 6.4 * s, thin);
            p.circle_filled(pt(0.0, -6.4), 1.5 * s, color);
            p.circle_filled(pt(5.5, 3.2), 1.5 * s, color);
            p.circle_filled(pt(-5.5, 3.2), 1.5 * s, color);
            poly(&[(-2.4, -1.8), (0.0, 0.8), (2.7, -2.2)], thin);
        }
        Icon::Views => {
            // No upstream asset ships for the views counter; the eye keeps
            // the stroke weight of the other painter-drawn glyphs.
            let bezier = |from: (f32, f32), c1: (f32, f32), c2: (f32, f32), to: (f32, f32)| {
                p.add(Shape::CubicBezier(
                    egui::epaint::CubicBezierShape::from_points_stroke(
                        [pt(from.0, from.1), pt(c1.0, c1.1), pt(c2.0, c2.1), pt(to.0, to.1)],
                        false,
                        Color32::TRANSPARENT,
                        thin,
                    ),
                ));
            };
            bezier((-8.0, 0.0), (-3.4, -7.2), (3.4, -7.2), (8.0, 0.0));
            bezier((-8.0, 0.0), (-3.4, 7.2), (3.4, 7.2), (8.0, 0.0));
            p.circle_filled(center, 2.6 * s, color);
        }
        Icon::LogOut => {
            rect_s(-3.6, 0.0, 8.0, 15.0, 1.0, thin);
            poly(&[(0.0, 0.0), (8.0, 0.0)], stroke);
            poly(&[(4.8, -3.2), (8.0, 0.0), (4.8, 3.2)], stroke);
        }
        Icon::Play => {
            p.add(Shape::convex_polygon(
            vec![pt(-4.5, -6.5), pt(-4.5, 6.5), pt(7.0, 0.0)],
            color,
            Stroke::NONE,
            ));
        }
        Icon::Pause => {
            p.rect_filled(Rect::from_center_size(pt(-3.5, 0.0), vec2(3.5 * s, 12.0 * s)), 1.0, color);
            p.rect_filled(Rect::from_center_size(pt(3.5, 0.0), vec2(3.5 * s, 12.0 * s)), 1.0, color);
        }
        Icon::Fullscreen => {
            poly(&[(-8.0, -4.5), (-8.0, -8.0), (-4.5, -8.0)], stroke);
            poly(&[(4.5, -8.0), (8.0, -8.0), (8.0, -4.5)], stroke);
            poly(&[(-8.0, 4.5), (-8.0, 8.0), (-4.5, 8.0)], stroke);
            poly(&[(4.5, 8.0), (8.0, 8.0), (8.0, 4.5)], stroke);
        }
        // The fullscreen corners with arrows pointing back to the center,
        // so the immersive toggle reads apart from the enter one.
        Icon::FullscreenExit => {
            for &(sx, sy) in &[(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                poly(&[(8.0 * sx, 8.0 * sy), (4.2 * sx, 4.2 * sy)], stroke);
                poly(&[(4.2 * sx, 4.2 * sy), (4.2 * sx + 2.6 * sx, 4.2 * sy)], stroke);
                poly(&[(4.2 * sx, 4.2 * sy), (4.2 * sx, 4.2 * sy + 2.6 * sy)], stroke);
            }
        }
        // No upstream asset ships for the media info button; the circled i
        // keeps the stroke weight of the other painter-drawn glyphs.
        Icon::Info => {
            p.circle_stroke(center, 8.0 * s, stroke);
            p.circle_filled(pt(0.0, -4.4), 1.6 * s, color);
            p.rect_filled(
                Rect::from_min_max(pt(-1.1, -1.4), pt(1.1, 6.6)),
                1.0 * s,
                color,
            );
        }
        Icon::SkipPrevious => {
            p.rect_filled(
                Rect::from_center_size(pt(-5.6, 0.0), vec2(2.2 * s, 11.0 * s)),
                1.0,
                color,
            );
            p.add(Shape::convex_polygon(
                vec![pt(-3.4, 0.0), pt(5.8, -5.8), pt(5.8, 5.8)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::SkipNext => {
            p.add(Shape::convex_polygon(
                vec![pt(-5.8, -5.8), pt(-5.8, 5.8), pt(3.4, 0.0)],
                color,
                Stroke::NONE,
            ));
            p.rect_filled(
                Rect::from_center_size(pt(5.6, 0.0), vec2(2.2 * s, 11.0 * s)),
                1.0,
                color,
            );
        }
        // Rendered from upstream assets above; unreachable.
        _ => {}
    }
}

pub fn button(
    ui: &mut Ui,
    rect: Rect,
    id: &'static str,
    icon: Icon,
    color: Color32,
    hover_color: Color32,
    hover_bg: Color32,
    active_bg: Option<Color32>,
    enabled: bool,
) -> Response {
    let response = ui.push_id(id, |ui| ui.put(
        rect,
        egui::Button::new("").frame(false).min_size(rect.size()).sense(if enabled { Sense::click() } else { Sense::hover() }),
    )).inner;
    let label = id.replace('-', " ");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label.clone()));
    let hovered = enabled && response.hovered();
    if let Some(bg) = active_bg {
        ui.painter().circle_filled(rect.center(), rect.height().min(rect.width()) * 0.48, bg);
    } else if hovered {
        ui.painter().circle_filled(rect.center(), rect.height().min(rect.width()) * 0.48, hover_bg);
    }
    let glyph_color = if !enabled {
        color.gamma_multiply(0.45)
    } else if hovered {
        hover_color
    } else {
        color
    };
    if enabled && response.has_focus() {
        ui.painter().circle_stroke(
            rect.center(),
            rect.height().min(rect.width()) * 0.48,
            egui::Stroke::new(1.5, hover_color),
        );
    }
    // Web A: 24px glyph in a 40px hit area.
    let size = if crate::theme::is_visual_v2(ui.ctx()) {
        (rect.width().min(rect.height()) * 0.6).min(24.0)
    } else if icon == Icon::TopBarSearch {
        // tdesktop's `top_bar_search` is a padded 32px icon drawn at native size.
        32.0
    } else {
        19.0
    };
    draw(ui.painter(), rect.center(), icon, size, glyph_color);
    response
}

//! The profile photo viewer (every photo of a user, with delete and "set as
//! main" on the own account) and the round crop box for a new photo.

use super::{
    CacheChat, MenuGlyph, Request, draw_menu_glyph, settings_text, viewer_fit_scale, viewer_photo_size, viewer_zoom_keys,
    viewer_zoom_pointer, zoom_viewer,
};
use crate::{appearance, icons::Icon, photo_menu};
use eframe::egui::{self, Align2, Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2};
use rustgram_core::profile_photos::ProfilePhoto;
use std::{collections::HashMap, sync::Arc};

const THUMB: f32 = 48.0;
const THUMB_GAP: f32 = 4.0;

pub(super) struct ProfileViewer {
    pub(super) peer: i64,
    title: String,
    /// The small photo already on screen, shown until the full one arrives.
    avatar: Option<TextureHandle>,
    photos: Vec<Arc<ProfilePhoto>>,
    total: usize,
    index: usize,
    loading: bool,
    /// By photo id and size; `None` while asked for or when it failed.
    textures: HashMap<(i64, bool), Option<TextureHandle>>,
    rotation: u8,
    zoom: f32,
    pan: Vec2,
    menu_open: bool,
    confirm_delete: bool,
    /// A delete or "set as main" is on its way.
    changing: bool,
}

/// The part of `picture` a new profile photo takes: a square, in its pixels.
pub(super) struct PhotoCrop {
    pub(super) picture: Arc<image::RgbImage>,
    pub(super) crop: CropSquare,
    texture: TextureHandle,
    /// The corner being dragged; `None` moves the whole square.
    corner: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CropSquare {
    center: Pos2,
    side: f32,
}

impl CropSquare {
    /// The biggest square of the picture, in its middle.
    pub(super) fn centered(picture: &image::RgbImage) -> Self {
        let (width, height) = (picture.width() as f32, picture.height() as f32);
        Self { center: pos2(width * 0.5, height * 0.5), side: width.min(height) }
    }

    /// Kept inside the picture and not smaller than what still looks sharp.
    fn fit(self, picture: Vec2) -> Self {
        let most = picture.min_elem();
        let side = self.side.clamp(160.0_f32.min(most), most);
        let half = side * 0.5;
        Self {
            center: pos2(
                self.center.x.clamp(half, picture.x - half),
                self.center.y.clamp(half, picture.y - half),
            ),
            side,
        }
    }

    fn rect(self) -> Rect {
        Rect::from_center_size(self.center, Vec2::splat(self.side))
    }

    /// Drags a corner to `at` with the opposite one held in place.
    fn drag_corner(self, corner: usize, at: Pos2, picture: Vec2) -> Self {
        let sign = CORNERS[corner];
        let held = self.center - sign * self.side * 0.5;
        let out = (at - held) * sign;
        // As far as the picture goes from the held corner.
        let room = Rect::from_min_size(Pos2::ZERO, picture);
        let limit_x = if sign.x > 0.0 { room.right() - held.x } else { held.x };
        let limit_y = if sign.y > 0.0 { room.bottom() - held.y } else { held.y };
        let least = 160.0_f32.min(picture.min_elem());
        let side = out.max_elem().min(limit_x).min(limit_y).max(least);
        Self { center: held + sign * side * 0.5, side }.fit(picture)
    }
}

const CORNERS: [Vec2; 4] = [vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0)];

/// Decodes an image file the way the camera meant it.
pub(super) fn open_photo(bytes: &[u8]) -> Result<image::RgbImage, String> {
    use image::ImageDecoder;
    let read = || -> image::ImageResult<image::DynamicImage> {
        let mut decoder =
            image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?.into_decoder()?;
        let orientation = decoder.orientation()?;
        let mut photo = image::DynamicImage::from_decoder(decoder)?;
        photo.apply_orientation(orientation);
        Ok(photo)
    };
    read().map(|photo| photo.into_rgb8()).map_err(|_| "This file is not an image Rustgram can read.".to_owned())
}

/// The cropped square as the JPEG Telegram takes for a profile photo.
pub(super) fn crop_photo(picture: &image::RgbImage, crop: CropSquare) -> Result<Vec<u8>, String> {
    let side = (crop.side.round() as u32).clamp(1, picture.width().min(picture.height()));
    let at = |center: f32, length: u32| ((center - side as f32 * 0.5).round().max(0.0) as u32).min(length - side);
    let square = image::imageops::crop_imm(
        picture,
        at(crop.center.x, picture.width()),
        at(crop.center.y, picture.height()),
        side,
        side,
    )
    .to_image();
    // Telegram refuses photos that are too small.
    let size = side.clamp(320, 1280);
    let square = image::imageops::resize(&square, size, size, image::imageops::FilterType::Triangle);
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
        .encode_image(&square)
        .map_err(|error| error.to_string())?;
    Ok(jpeg)
}

/// Darkens everything around a circle, within `area`.
fn shade_around(painter: &egui::Painter, area: Rect, center: Pos2, radius: f32, color: Color32) {
    const STEPS: u32 = 128;
    let far = area.size().length() * 2.0;
    let mut mesh = egui::Mesh::default();
    for step in 0..=STEPS {
        let direction = Vec2::angled(step as f32 / STEPS as f32 * std::f32::consts::TAU);
        mesh.colored_vertex(center + direction * radius, color);
        mesh.colored_vertex(center + direction * far, color);
        if step > 0 {
            let at = step * 2;
            mesh.add_triangle(at - 2, at - 1, at);
            mesh.add_triangle(at - 1, at + 1, at);
        }
    }
    painter.with_clip_rect(area).add(mesh);
}

/// A picture turned by quarters, filling `rect`'s middle.
fn paint_turned(painter: &egui::Painter, texture: &TextureHandle, center: Pos2, size: Vec2, quarters: u8) {
    let turn = egui::emath::Rot2::from_angle(f32::from(quarters % 4) * std::f32::consts::FRAC_PI_2);
    let mut mesh = egui::Mesh::with_texture(texture.id());
    for corner in CORNERS {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: center + turn * (corner * size * 0.5),
            uv: ((corner + Vec2::splat(1.0)) * 0.5).to_pos2(),
            color: Color32::WHITE,
        });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(mesh);
}

impl CacheChat {
    /// Screenshot fixtures: `--fixture-profile-photos`, `--fixture-photo-crop`
    /// and `--fixture-inline-gifs`, with drawn pictures.
    pub(super) fn photo_and_gif_fixtures(&mut self, ctx: &egui::Context) {
        let has = |flag: &str| std::env::args().any(|arg| arg == flag);
        let drawn = |seed: i64, width: u32, height: u32| {
            image::RgbImage::from_fn(width, height, |x, y| {
                let (x, y) = (x * 255 / width, y * 255 / height);
                image::Rgb([(x as i64 + seed * 60) as u8, y as u8, (255 - x) as u8])
            })
        };
        let texture = |ctx: &egui::Context, seed, width, height| {
            let picture = image::DynamicImage::ImageRgb8(drawn(seed, width, height)).into_rgba8();
            ctx.load_texture("fixture", crate::color_image(picture), TextureOptions::LINEAR)
        };
        // Hover actions only show while connected.
        if has("--fixture-hover-actions") {
            self.connected = true;
        }
        if has("--fixture-code")
            && let Some(peer) = self.peer
        {
            self.history.clear();
            for (at, text) in [
                "Olha:\n```rust\nfn main() {\n    println!(\"oi\");\n}\n```",
                "```md\n# Plano da semana\n\nTexto com **negrito**, *itálico* e [link](https://example.com).\n\n- primeiro\n- segundo\n- [x] feito\n\n> uma citação\n\n| Item | Qtd |\n|---|---|\n| Café | 2 |\n| Pão | 10 |\n```",
            ].into_iter().enumerate() {
                let mut row = super::pending_text_row(peer, text, None);
                row.id = at as i32 + 1;
                row.outgoing = at == 1;
                row.send_state = super::chats::SendState::Sent;
                self.history.push(row);
            }
            self.layout.clear();
        }
        if has("--fixture-photo-crop") {
            self.open_photo_crop(ctx, drawn(1, 1200, 800));
        }
        if has("--fixture-profile-photos") {
            let account = super::AccountProfile::synthetic();
            self.open_profile_photos(account.id, account.name.clone(), None);
            self.my_account = Some(account);
            if let Some(viewer) = self.profile_viewer.as_mut() {
                viewer.loading = false;
                viewer.total = 9;
                viewer.index = 1;
                viewer.menu_open = true;
                for id in 0..9 {
                    let date = 1_780_000_000 - id * 9_000_000;
                    viewer.photos.push(Arc::new(rustgram_core::profile_photos::preview_photo(id, date)));
                    viewer.textures.insert((id, true), Some(texture(ctx, id, 640, 640)));
                    viewer.textures.insert((id, false), Some(texture(ctx, id, 160, 160)));
                }
            }
        }
        if has("--fixture-inline-gifs")
            && let Some(peer) = self.peer
        {
            self.picker.fixture_connected = true;
            self.picker.gifs.query = Some("gato".into());
            self.drafts.entry(peer).or_default().text = "@gif gato".into();
            for id in 0..12 {
                self.picker.gifs.found.push(Arc::new(rustgram_core::actions::preview_sticker(id, "gato")));
                self.picker.thumbnails.insert(id, texture(ctx, id, 160, 120));
            }
        }
    }

    pub(super) fn open_profile_photos(&mut self, peer: i64, title: String, avatar: Option<TextureHandle>) {
        let loading = self.request.send(Request::ProfilePhotos { peer, offset: 0 }).is_ok();
        self.profile_viewer = Some(ProfileViewer {
            peer,
            title,
            avatar,
            photos: Vec::new(),
            total: 0,
            index: 0,
            loading,
            textures: HashMap::new(),
            rotation: 0,
            zoom: 1.0,
            pan: Vec2::ZERO,
            menu_open: false,
            confirm_delete: false,
            changing: false,
        });
    }

    pub(super) fn profile_photos_loaded(
        &mut self,
        peer: i64,
        offset: usize,
        result: Result<(Vec<ProfilePhoto>, usize), String>,
    ) {
        // The first photo is the current one: the account page follows it.
        if offset == 0
            && let Ok((photos, _)) = &result
            && let Some(profile) = self.my_account.as_mut().filter(|profile| profile.id == peer)
        {
            profile.photo_id = photos.first().map(|photo| photo.id.to_string());
        }
        let Some(viewer) = self.profile_viewer.as_mut().filter(|viewer| viewer.peer == peer) else {
            return;
        };
        viewer.loading = false;
        match result {
            Ok((photos, total)) => {
                if offset == 0 {
                    viewer.photos.clear();
                }
                if offset == viewer.photos.len() {
                    viewer.total = total.max(offset + photos.len());
                    viewer.photos.extend(photos.into_iter().map(Arc::new));
                }
                viewer.index = viewer.index.min(viewer.photos.len().saturating_sub(1));
                if viewer.changing && viewer.photos.is_empty() {
                    self.profile_viewer = None;
                } else {
                    viewer.changing = false;
                }
            }
            Err(error) => {
                viewer.changing = false;
                // No more pages from here.
                viewer.total = viewer.photos.len();
                self.notify(error);
            }
        }
    }

    pub(super) fn profile_photo_image(&mut self, ctx: &egui::Context, id: i64, full: bool, image: Option<ColorImage>) {
        if let Some(viewer) = self.profile_viewer.as_mut()
            && let Some(slot) = viewer.textures.get_mut(&(id, full))
        {
            *slot = image.map(|image| ctx.load_texture("profile-photo", image, TextureOptions::LINEAR));
        }
    }

    /// A photo was deleted or made the main one: read the list again.
    pub(super) fn profile_photo_changed(&mut self, peer: i64, front: bool, result: Result<(), String>) {
        match result {
            Ok(()) => {
                if front && let Some(viewer) = self.profile_viewer.as_mut().filter(|viewer| viewer.peer == peer) {
                    viewer.index = 0;
                }
                let _ = self.request.send(Request::ProfilePhotos { peer, offset: 0 });
            }
            Err(error) => {
                if let Some(viewer) = self.profile_viewer.as_mut() {
                    viewer.changing = false;
                }
                self.notify(error);
            }
        }
    }

    /// Full-window viewer: the photo in the middle, its neighbours in a strip
    /// below, the position and date at the left and the actions at the right.
    pub(super) fn profile_photo_viewer(&mut self, ctx: &egui::Context) {
        let own = self.my_account.as_ref().map(|profile| profile.id);
        let Some(viewer) = self.profile_viewer.as_mut() else {
            return;
        };
        let theme = crate::theme::current(ctx);
        let screen = ctx.content_rect();
        let mut close = false;
        let mut step = 0_isize;
        if !viewer.confirm_delete {
            ctx.input_mut(|input| {
                if input.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
                    if viewer.menu_open { viewer.menu_open = false } else { close = true }
                }
                step += isize::from(input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight));
                step -= isize::from(input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft));
            });
        }
        if !viewer.confirm_delete && let Some(factor) = viewer_zoom_keys(ctx) {
            zoom_viewer(&mut viewer.zoom, &mut viewer.pan, factor, Vec2::ZERO);
        }
        let request = &self.request;
        let ask = |textures: &mut HashMap<(i64, bool), Option<TextureHandle>>, photo: &Arc<ProfilePhoto>, full: bool| {
            textures
                .entry((photo.id, full))
                .or_insert_with(|| {
                    let _ = request.send(Request::ProfilePhotoImage { photo: photo.clone(), full });
                    None
                })
                .clone()
        };
        let mut save = None;
        let mut set_main = None;
        egui::Modal::new(egui::Id::unique("profile-photo-viewer"))
            .frame(egui::Frame::NONE)
            .backdrop_color(theme.colors.media_viewer_scrim)
            .show(ctx, |ui| {
                ui.set_min_size(screen.size());
                let white = Color32::WHITE;
                let dim = Color32::from_white_alpha(150);
                if ui.interact(screen, ui.scope_id().with("around"), egui::Sense::click()).clicked() {
                    if viewer.menu_open { viewer.menu_open = false } else { close = true }
                }
                let photo = viewer.photos.get(viewer.index).cloned();
                let full = photo.as_ref().and_then(|photo| ask(&mut viewer.textures, photo, true));
                let small = photo.as_ref().and_then(|photo| viewer.textures.get(&(photo.id, false)).cloned().flatten());
                let waiting = full.is_none();
                // The avatar is the first photo, so it stands in for that one only.
                let texture = full.or(small).or_else(|| viewer.avatar.clone().filter(|_| viewer.index == 0));

                let strip = viewer.photos.len() > 1;
                let area = Rect::from_min_max(
                    screen.min + vec2(16.0, 16.0),
                    screen.max - vec2(16.0, if strip { THUMB + 32.0 } else { 64.0 }),
                );
                if let Some(texture) = &texture {
                    let natural = photo.as_ref().map_or(vec2(640.0, 640.0), |photo| {
                        let (width, height) = photo.size();
                        vec2(width.max(1) as f32, height.max(1) as f32)
                    });
                    let natural = viewer_photo_size(natural, natural, ctx.zoom_factor());
                    let turned = if viewer.rotation % 2 == 1 { natural.yx() } else { natural };
                    let fit = viewer_fit_scale(turned, area.size());
                    let shown = Rect::from_center_size(area.center() + viewer.pan, turned * fit * viewer.zoom);
                    // Clicks on the photo do not close the viewer.
                    let response = ui.interact(shown, ui.scope_id().with("photo"), egui::Sense::click_and_drag());
                    if response.dragged() {
                        viewer.pan += response.drag_delta();
                    }
                    if !viewer.menu_open && ui.rect_contains_pointer(screen) {
                        let factor = viewer_zoom_pointer(ctx, response.double_clicked(), viewer.zoom);
                        let anchor = ctx.input(|input| input.pointer.hover_pos()).map_or(Vec2::ZERO, |pos| pos - area.center());
                        zoom_viewer(&mut viewer.zoom, &mut viewer.pan, factor, anchor);
                    }
                    let scale = fit * viewer.zoom;
                    let overflow = ((turned * scale - area.size()) * 0.5).max(Vec2::ZERO);
                    viewer.pan = viewer.pan.clamp(-overflow, overflow);
                    let shown = Rect::from_center_size(area.center() + viewer.pan, turned * scale);
                    paint_turned(ui.painter(), texture, shown.center(), natural * scale, viewer.rotation);
                }
                if waiting && (viewer.loading || photo.is_some()) || viewer.changing {
                    egui::Spinner::new().color(white).paint_at(ui, Rect::from_center_size(area.center(), Vec2::splat(40.0)));
                }

                for (left, there) in [(true, viewer.index > 0), (false, viewer.index + 1 < viewer.photos.len())] {
                    if !there {
                        continue;
                    }
                    let x = if left { screen.left() + 50.0 } else { screen.right() - 50.0 };
                    let zone = Rect::from_center_size(pos2(x, area.center().y), vec2(100.0, area.height() * 0.7));
                    let label = if left { "Foto anterior" } else { "Próxima foto" };
                    let response = ui.interact(zone, ui.scope_id().with(("side", left)), egui::Sense::click());
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
                    if response.hovered() {
                        ui.painter().circle_filled(zone.center(), 24.0, Color32::from_white_alpha(20));
                    }
                    let tip = if left { -5.0 } else { 5.0 };
                    ui.painter().add(egui::Shape::line(
                        vec![
                            zone.center() + vec2(-tip, -10.0),
                            zone.center() + vec2(tip, 0.0),
                            zone.center() + vec2(-tip, 10.0),
                        ],
                        egui::Stroke::new(2.0, white),
                    ));
                    if response.clicked() {
                        step += if left { -1 } else { 1 };
                    }
                }

                if strip {
                    let room = (screen.width() - 640.0).max(THUMB * 3.0);
                    let around = ((room / (THUMB + THUMB_GAP)) as usize).clamp(3, 11) / 2;
                    let first = viewer.index.saturating_sub(around);
                    let last = (viewer.index + around).min(viewer.photos.len() - 1);
                    for at in first..=last {
                        let photo = viewer.photos[at].clone();
                        let x = screen.center().x + (at as f32 - viewer.index as f32) * (THUMB + THUMB_GAP);
                        let rect = Rect::from_center_size(pos2(x, screen.bottom() - 16.0 - THUMB * 0.5), Vec2::splat(THUMB));
                        let response = ui.interact(rect, ui.scope_id().with(("thumb", photo.id)), egui::Sense::click());
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Foto {}", at + 1))
                        });
                        let bright = at == viewer.index || response.hovered();
                        match ask(&mut viewer.textures, &photo, false) {
                            Some(texture) => egui::Image::new((texture.id(), rect.size()))
                                .uv(crate::bubble::cover_uv(rect.size(), texture.size_vec2()))
                                .tint(if bright { white } else { Color32::from_gray(120) })
                                .paint_at(ui, rect),
                            None => {
                                ui.painter().rect_filled(rect, 0, Color32::from_white_alpha(24));
                            }
                        }
                        if response.clicked() {
                            step = at as isize - viewer.index as isize;
                        }
                    }
                }

                let font = appearance::themed_font(ui.ctx(), appearance::STYLE_CAPTION);
                if viewer.total > 0 {
                    ui.painter().text(
                        pos2(screen.left() + 16.0, screen.bottom() - 45.0),
                        Align2::LEFT_CENTER,
                        format!("Foto {} de {}", viewer.index + 1, viewer.total),
                        font.clone(),
                        white,
                    );
                }
                let when = photo.as_ref().and_then(|photo| chrono::DateTime::from_timestamp(photo.date, 0)).map(|date| {
                    let date = date.with_timezone(&chrono::Local).naive_local();
                    let now = chrono::Local::now().naive_local();
                    // Years go by between profile photos.
                    if (now.date() - date.date()).num_days() < 2 {
                        photo_menu::seen_when(date, now)
                    } else {
                        date.format("%d/%m/%Y às %H:%M").to_string()
                    }
                });
                let byline = when.map_or_else(|| viewer.title.clone(), |when| format!("{} · {when}", viewer.title));
                let mut job = egui::text::LayoutJob::simple_singleline(byline, font, dim);
                job.wrap = egui::text::TextWrapping::truncate_at_width((screen.width() * 0.5 - 180.0).max(120.0));
                let byline = ui.painter().layout_job(job);
                ui.painter().galley(pos2(screen.left() + 16.0, screen.bottom() - 27.0), byline, dim);

                let Some(photo) = photo else { return };
                let button = |ui: &Ui, place: f32, label: &str| {
                    let rect = Rect::from_center_size(
                        pos2(screen.right() - 30.0 - 48.0 * place, screen.bottom() - 32.0),
                        Vec2::splat(40.0),
                    );
                    let response = ui.interact(rect, ui.scope_id().with(("button", label)), egui::Sense::click()).on_hover_text(label);
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
                    if response.hovered() {
                        ui.painter().circle_filled(rect.center(), 18.0, Color32::from_white_alpha(26));
                    }
                    (rect.center(), response.clicked())
                };
                // Only the own account has something behind the ⋮.
                let own = own == Some(viewer.peer);
                let mut place = 0.0;
                if own {
                    let (center, clicked) = button(ui, place, "Mais");
                    crate::icons::draw(ui.painter(), center, Icon::More, 18.0, white);
                    if clicked {
                        viewer.menu_open = !viewer.menu_open;
                    }
                    place += 1.0;
                }
                let (center, clicked) = button(ui, place, "Girar");
                draw_menu_glyph(ui.painter(), center, MenuGlyph::Rotate, white);
                if clicked {
                    viewer.rotation = (viewer.rotation + 1) % 4;
                }
                let (center, clicked) = button(ui, place + 1.0, "Salvar como…");
                crate::icons::draw(ui.painter(), center, Icon::Save, 20.0, white);
                if clicked {
                    save = Some(photo.clone());
                }

                if own && viewer.menu_open {
                    let style = theme.photo_menu;
                    let width = 250.0;
                    let rows = if viewer.index > 0 { 2.0 } else { 1.0 };
                    let height = rows * (style.row_height + 2.0) + 2.0 * f32::from(style.padding);
                    let rect = Rect::from_min_size(
                        pos2(screen.right() - 10.0 - width, screen.bottom() - 58.0 - height),
                        vec2(width, height),
                    );
                    let mut menu = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                    photo_menu::popup_frame(ui.ctx()).show(&mut menu, |ui| {
                        ui.set_min_width(width - 2.0 * f32::from(style.padding) - 2.0);
                        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
                        if viewer.index > 0
                            && Self::viewer_menu_row(ui, "Definir como foto principal", Some(Icon::Contact), None, false, style)
                        {
                            set_main = Some(photo.clone());
                        }
                        if Self::viewer_menu_row(ui, "Apagar foto", Some(Icon::Delete), None, true, style) {
                            viewer.confirm_delete = true;
                        }
                    });
                    if set_main.is_some() || viewer.confirm_delete {
                        viewer.menu_open = false;
                    }
                }
            });

        if viewer.confirm_delete {
            let (mut delete, mut cancel) = (false, false);
            let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(18);
            let modal = egui::Modal::new(egui::Id::unique("profile-photo-delete")).frame(frame).show(ctx, |ui| {
                ui.set_width(300.0);
                ui.heading("Apagar foto");
                ui.add_space(8.0);
                ui.label("Apagar esta foto do seu perfil? Isso não pode ser desfeito.");
                ui.add_space(14.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let text = egui::RichText::new("Apagar").color(Color32::WHITE);
                    delete = ui.add(egui::Button::new(text).fill(theme.colors.attention_button_fg).corner_radius(16)).clicked();
                    cancel = ui.button("Cancelar").clicked();
                });
            });
            if delete && let Some(photo) = viewer.photos.get(viewer.index).cloned() {
                viewer.changing = request
                    .send(Request::DeleteProfilePhoto { peer: viewer.peer, photo, current: viewer.index == 0 })
                    .is_ok();
            }
            if delete || cancel || modal.should_close() {
                viewer.confirm_delete = false;
            }
        }
        if let Some(photo) = set_main.filter(|_| !viewer.changing) {
            viewer.changing = request.send(Request::SetCurrentProfilePhoto { peer: viewer.peer, photo }).is_ok();
        }
        if let Some(photo) = save {
            let _ = request.send(Request::SaveProfilePhoto(photo));
        }
        if step != 0
            && !viewer.changing
            && let Some(index) = viewer.index.checked_add_signed(step).filter(|index| *index < viewer.photos.len())
        {
            viewer.index = index;
            viewer.rotation = 0;
            viewer.zoom = 1.0;
            viewer.menu_open = false;
        }
        // The next page, before the strip reaches the end.
        let loaded = viewer.photos.len();
        if !viewer.loading && !viewer.changing && loaded > 0 && loaded < viewer.total && viewer.index + 12 > loaded {
            viewer.loading = request.send(Request::ProfilePhotos { peer: viewer.peer, offset: loaded }).is_ok();
        }
        if close {
            self.profile_viewer = None;
        }
    }

    pub(super) fn open_photo_crop(&mut self, ctx: &egui::Context, picture: image::RgbImage) {
        let mut preview = image::DynamicImage::ImageRgb8(picture);
        let picture = preview.to_rgb8();
        if preview.width().max(preview.height()) > 1600 {
            preview = preview.thumbnail(1600, 1600);
        }
        self.photo_crop = Some(PhotoCrop {
            crop: CropSquare::centered(&picture),
            texture: ctx.load_texture("photo-crop", crate::color_image(preview.into_rgba8()), TextureOptions::LINEAR),
            picture: Arc::new(picture),
            corner: None,
        });
    }

    /// The box between choosing a photo and sending it: the circle others
    /// will see, moved by dragging, resized by its corners or the wheel.
    pub(super) fn photo_crop_box(&mut self, ctx: &egui::Context) {
        let language = self.language.clone();
        let tr = |source: &str| settings_text(source, &language);
        let colors = crate::theme::current(ctx).colors;
        let Some(state) = self.photo_crop.as_mut() else {
            return;
        };
        let screen = ctx.content_rect();
        let picture = vec2(state.picture.width() as f32, state.picture.height() as f32);
        let room = vec2((screen.width() - 100.0).clamp(200.0, 560.0), (screen.height() - 200.0).clamp(160.0, 520.0));
        // Small pictures are enlarged too: the circle needs room to be grabbed.
        let scale = (room.x / picture.x).min(room.y / picture.y);
        let (mut save, mut cancel) = (false, false);
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(18);
        let modal = egui::Modal::new(egui::Id::unique("photo-crop-box")).frame(frame).show(ctx, |ui| {
            ui.set_width((picture.x * scale).max(300.0));
            ui.heading(tr("Crop photo"));
            ui.add_space(12.0);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), picture.y * scale), egui::Sense::hover());
            let shown = Rect::from_center_size(row.center(), picture * scale);
            let response = ui.interact(shown.expand(8.0), ui.scope_id().with("crop"), egui::Sense::drag());
            let on_screen = |at: Pos2| shown.min + at.to_vec2() * scale;
            let on_picture = |at: Pos2| ((at - shown.min) / scale).to_pos2();
            let corner_at = |crop: CropSquare, at: Pos2| {
                CORNERS.iter().position(|sign| on_screen(crop.center + *sign * crop.side * 0.5).distance(at) < 16.0)
            };
            if response.drag_started()
                && let Some(at) = ui.input(|input| input.pointer.press_origin())
            {
                state.corner = corner_at(state.crop, at);
            }
            if response.dragged() {
                match (state.corner, response.interact_pointer_pos()) {
                    (Some(corner), Some(at)) => state.crop = state.crop.drag_corner(corner, on_picture(at), picture),
                    _ => state.crop.center += response.drag_delta() / scale,
                }
            }
            if response.hovered() {
                let wheel = ui.input(|input| (input.smooth_scroll_delta.y * 0.004).exp() * input.zoom_delta());
                state.crop.side /= wheel;
            }
            state.crop = state.crop.fit(picture);
            if let Some(at) = response.hover_pos() {
                let corner = if response.dragged() { state.corner } else { corner_at(state.crop, at) };
                ui.ctx().set_cursor_icon(match corner {
                    Some(0 | 2) => egui::CursorIcon::ResizeNwSe,
                    Some(_) => egui::CursorIcon::ResizeNeSw,
                    None if response.dragged() => egui::CursorIcon::Grabbing,
                    None => egui::CursorIcon::Grab,
                });
            }

            egui::Image::new((state.texture.id(), shown.size())).paint_at(ui, shown);
            let square = state.crop.rect();
            let square = Rect::from_min_max(on_screen(square.min), on_screen(square.max));
            let painter = ui.painter();
            shade_around(painter, shown, square.center(), square.width() * 0.5, Color32::from_black_alpha(150));
            painter.circle_stroke(square.center(), square.width() * 0.5, egui::Stroke::new(1.5, Color32::WHITE));
            for sign in CORNERS {
                let corner = square.center() + sign * square.width() * 0.5;
                let stroke = egui::Stroke::new(3.0, Color32::WHITE);
                painter.line_segment([corner, corner - vec2(sign.x * 14.0, 0.0)], stroke);
                painter.line_segment([corner, corner - vec2(0.0, sign.y * 14.0)], stroke);
            }
            ui.add_space(10.0);
            ui.label(egui::RichText::new(tr("Drag to move, use the corners or the wheel to resize.")).small().color(colors.window_sub_text_fg));
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let text = egui::RichText::new(tr("Set photo")).color(colors.active_button_fg);
                save = ui.add(egui::Button::new(text).fill(colors.active_button_bg).corner_radius(16)).clicked();
                cancel = ui.button(tr("Cancel")).clicked();
            });
        });
        if save {
            let request = Request::UploadAccountPhoto { picture: state.picture.clone(), crop: state.crop };
            self.my_account_photo_busy = self.request.send(request).is_ok();
        }
        if save || cancel || modal.should_close() {
            self.photo_crop = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PICTURE: Vec2 = vec2(1200.0, 400.0);

    #[test]
    fn the_crop_stays_inside_the_picture() {
        let whole = Rect::from_min_size(Pos2::ZERO, PICTURE).expand(0.01);
        let start = CropSquare { center: pos2(600.0, 200.0), side: 400.0 };
        let small = start.drag_corner(2, pos2(650.0, 250.0), PICTURE);
        // The opposite corner did not move.
        assert_eq!(small, CropSquare { center: pos2(525.0, 125.0), side: 250.0 });
        for corner in 0..4 {
            for at in [pos2(-900.0, -900.0), pos2(3000.0, 50.0), pos2(600.0, 200.0), pos2(20.0, 900.0)] {
                let crop = small.drag_corner(corner, at, PICTURE);
                assert!(whole.contains_rect(crop.rect()) && crop.side >= 160.0, "{corner} {at:?}: {crop:?}");
            }
        }
        let moved = CropSquare { center: pos2(-50.0, 900.0), side: 9000.0 }.fit(PICTURE);
        assert_eq!(moved, CropSquare { center: pos2(200.0, 200.0), side: 400.0 });
        // A picture smaller than the least size is used whole.
        let tiny = CropSquare { center: pos2(5.0, 5.0), side: 1.0 }.fit(vec2(100.0, 80.0));
        assert_eq!(tiny.side, 80.0);
    }

    #[test]
    fn the_uploaded_photo_is_the_chosen_square() {
        // Red, green, blue thirds.
        let wide = image::RgbImage::from_fn(1200, 400, |x, _| image::Rgb(match x / 400 {
            0 => [255, 0, 0],
            1 => [0, 255, 0],
            _ => [0, 0, 255],
        }));
        let mut png = Vec::new();
        image::DynamicImage::from(wide).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let picture = open_photo(&png).unwrap();
        let blue = CropSquare { center: pos2(1000.0, 200.0), side: 400.0 };
        for (crop, channel) in [(CropSquare::centered(&picture), 1), (blue, 2)] {
            let photo = image::load_from_memory(&crop_photo(&picture, crop).unwrap()).unwrap().into_rgb8();
            assert_eq!(photo.dimensions(), (400, 400));
            for x in [20, 200, 380] {
                let pixel = photo.get_pixel(x, 200).0;
                assert!((0..3).all(|at| (pixel[at] > 200) == (at == channel)), "{x}: {pixel:?}");
            }
        }
        // A small part is enlarged to what Telegram accepts.
        let part = CropSquare { center: pos2(200.0, 200.0), side: 160.0 };
        let photo = image::load_from_memory(&crop_photo(&picture, part).unwrap()).unwrap();
        assert_eq!((photo.width(), photo.height()), (320, 320));
        assert!(open_photo(b"not an image").is_err());
    }
}

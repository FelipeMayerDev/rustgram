//! Theme pickers: Settings has Telegram's own themes and one Rustgram card, the
//! Rustgram menu has every theme that is not Telegram's. Both paint the same preview cards, as does the wallpaper.

use super::*;
use crate::theme::Theme;

/// Stored theme id of Telegram's built-in light/dark pair; `night_mode` picks the side.
pub(super) const TELEGRAM_BUILTIN: &str = "telegram";

#[derive(Clone, Copy)]
enum Backdrop {
    /// The theme's plain color.
    Plain,
    BuiltIn(u8),
    Picture(egui::TextureId, egui::Vec2),
}

/// One option: its name and a miniature chat painted with `themes` side by side
/// over `wallpaper`. `System` passes both palettes; every other card passes one.
struct Card {
    label: String,
    selected: bool,
    themes: Vec<Theme>,
    wallpaper: Backdrop,
}

impl From<(String, bool, Vec<Theme>)> for Card {
    fn from((label, selected, themes): (String, bool, Vec<Theme>)) -> Self {
        Self { label, selected, themes, wallpaper: Backdrop::Plain }
    }
}

/// The chat background. Patterns are drawn
/// stronger than in the chat, or they would not show at this size.
fn paint_wallpaper(p: &egui::Painter, rect: Rect, radius: u8, theme: &Theme, wallpaper: Backdrop) {
    let index = match wallpaper {
        Backdrop::BuiltIn(index) => index,
        Backdrop::Plain => {
            p.rect_filled(rect, radius, theme.colors.history_bg);
            return;
        }
        Backdrop::Picture(texture, size) => return crate::chat_background::paint(p, rect, radius, texture, size),
    };
    if let Some(tone) = appearance::wallpaper_tone(index) {
        p.rect_filled(rect, radius, tone);
        return;
    }
    let night = crate::theme::night(p.ctx());
    let web = index == 0 && crate::theme::is_visual_v2(p.ctx());
    let gradient = crate::visual_v2::wallpaper_gradient(night)[1].1;
    let (bg, ink) = match (web, night) {
        (true, true) => (theme.colors.history_bg, gradient),
        (true, false) => (gradient, Color32::from_rgba_unmultiplied(0x14, 0x3C, 0x1E, 0x50)),
        _ => (theme.colors.history_bg, theme.colors.dialogs_text_fg.gamma_multiply(0.45)),
    };
    p.rect_filled(rect, radius, bg);
    let mask = appearance::wallpaper_mask_texture(p.ctx(), index);
    // Half-size tiles, so a card shows more than one doodle.
    let uv = Rect::from_min_size(Pos2::ZERO, rect.size() * 2.0 / crate::theme::WALLPAPER_TILE);
    p.add(egui::epaint::RectShape::filled(rect, radius, ink).with_texture(mask.id(), uv));
}

fn theme_card(ui: &mut Ui, width: f32, card: &Card) -> egui::Response {
    let Card { label, selected, themes, wallpaper } = card;
    let selected = *selected;
    let colors = crate::theme::current(ui.ctx()).colors;
    let (rect, response) = ui.allocate_exact_size(vec2(width, 84.0), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), selected, label));
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let preview = Rect::from_min_size(rect.min, vec2(width, 58.0)).shrink(2.0);
    for (index, theme) in themes.iter().enumerate() {
        let part = width / themes.len() as f32;
        let clip = Rect::from_min_size(pos2(rect.left() + part * index as f32, rect.top()), vec2(part, 58.0));
        let p = ui.painter().with_clip_rect(clip.intersect(ui.clip_rect()));
        let c = theme.colors;
        paint_wallpaper(&p, preview, 9, theme, *wallpaper);
        let bubble = vec2(preview.width() * 0.52, 14.0);
        let incoming = Rect::from_min_size(preview.min + vec2(8.0, 9.0), bubble);
        p.rect_filled(incoming, 6, c.msg_in_bg);
        if c.msg_in_bg == c.history_bg { p.rect_stroke(incoming, 6, egui::Stroke::new(1.0, c.border), egui::StrokeKind::Inside); }
        let out = Rect::from_min_size(pos2(preview.right() - 8.0 - bubble.x, preview.top() + 29.0), bubble);
        p.rect_filled(out, 6, c.msg_out_bg);
        p.circle_filled(pos2(preview.left() + 15.0, out.center().y), 5.0, c.window_active_text_fg);
    }
    let focus = selected || response.has_focus() || response.hovered();
    ui.painter().rect_stroke(
        preview,
        9,
        egui::Stroke::new(if selected { 2.0 } else { 1.0 }, if focus { colors.window_active_text_fg } else { colors.border }),
        egui::StrokeKind::Outside,
    );
    if selected {
        // Not color alone: the active card also carries a check mark.
        let center = preview.right_top() + vec2(-11.0, 11.0);
        ui.painter().circle_filled(center, 8.0, colors.active_button_bg);
        ui.painter().line(
            vec![center + vec2(-3.5, 0.0), center + vec2(-1.0, 2.8), center + vec2(3.8, -2.8)],
            egui::Stroke::new(1.6, colors.active_button_fg),
        );
    }
    let color = if selected { colors.window_active_text_fg } else { colors.window_fg };
    let mut job = egui::text::LayoutJob::simple_singleline(
        label.to_owned(), appearance::themed_font(ui.ctx(), appearance::STYLE_TINY), color,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(pos2(rect.center().x - galley.size().x * 0.5, rect.top() + 63.0), galley, color);
    // Keyboard focus previews too, not just the pointer.
    if response.hovered() || response.has_focus() {
        hover_preview(ui, preview, themes, *wallpaper);
    }
    response
}

/// A larger sample chat floating beside the hovered card. It never takes
/// input and changes nothing until the card is clicked.
fn hover_preview(ui: &Ui, card: Rect, themes: &[Theme], wallpaper: Backdrop) {
    let ctx = ui.ctx();
    let size = vec2(320.0, 208.0);
    let screen = ctx.content_rect();
    let below = card.bottom() + 28.0;
    let y = if below + size.y <= screen.bottom() - 8.0 { below } else { card.top() - 10.0 - size.y };
    let x = (card.center().x - size.x * 0.5).clamp(screen.left() + 8.0, (screen.right() - size.x - 8.0).max(screen.left() + 8.0));
    egui::Area::new(egui::Id::unique("theme-hover-preview"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(pos2(x, y.max(screen.top() + 8.0)))
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            let border = crate::theme::current(ui.ctx()).colors.window_active_text_fg;
            for (index, theme) in themes.iter().enumerate() {
                let part = size.x / themes.len() as f32;
                let clip = Rect::from_min_size(rect.min + vec2(part * index as f32, 0.0), vec2(part, size.y));
                sample_chat(&ui.painter().with_clip_rect(clip), rect, theme, wallpaper);
            }
            ui.painter().rect_stroke(rect, 10, egui::Stroke::new(1.5, border), egui::StrokeKind::Outside);
        });
}

fn sample_chat(p: &egui::Painter, rect: Rect, theme: &Theme, wallpaper: Backdrop) {
    let c = theme.colors;
    let font = egui::FontId::proportional(12.0);
    let small = egui::FontId::proportional(10.0);
    let text = |source: &str| settings_text(source, "");
    paint_wallpaper(p, rect, 10, theme, wallpaper);
    // Chat list.
    let list = Rect::from_min_size(rect.min, vec2(104.0, rect.height()));
    p.rect_filled(list, egui::CornerRadius { nw: 10, sw: 10, ne: 0, se: 0 }, c.window_bg);
    for (row, (name, preview)) in [("Ana", "How are you?"), ("Bia", "See you there"), ("Leo", "Photo")].into_iter().enumerate() {
        let area = Rect::from_min_size(list.min + vec2(0.0, 8.0 + 44.0 * row as f32), vec2(list.width(), 40.0));
        let active = row == 0;
        if active { p.rect_filled(area, 0, c.dialogs_bg_active); }
        p.circle_filled(area.left_center() + vec2(18.0, 0.0), 11.0, c.peer_name_fg[row]);
        let name_color = if active { c.window_fg_active } else { c.dialogs_name_fg };
        let text_color = if active { c.window_fg_active } else { c.dialogs_text_fg };
        let left = area.left() + 34.0;
        p.text(pos2(left, area.top() + 13.0), Align2::LEFT_CENTER, name, font.clone(), name_color);
        let list_clip = p.with_clip_rect(p.clip_rect().intersect(area));
        list_clip.text(pos2(left, area.top() + 27.0), Align2::LEFT_CENTER, text(preview), small.clone(), text_color);
        if row == 1 {
            let badge = pos2(area.right() - 12.0, area.top() + 13.0);
            p.circle_filled(badge, 7.0, c.dialogs_unread_bg);
            p.text(badge, Align2::CENTER_CENTER, "3", small.clone(), c.dialogs_unread_fg);
        }
    }
    // Messages.
    let chat = Rect::from_min_max(pos2(list.right(), rect.top()), rect.max);
    let bubble = |source: &str, top: f32, outgoing: bool, bg: Color32, fg: Color32| {
        let galley = p.layout(text(source), font.clone(), fg, chat.width() - 60.0);
        let size = galley.size() + vec2(18.0, 12.0);
        let x = if outgoing { chat.right() - 10.0 - size.x } else { chat.left() + 10.0 };
        let area = Rect::from_min_size(pos2(x, chat.top() + top), size);
        p.rect_filled(area, 9, bg);
        // White bubbles on a white history would vanish without an edge.
        if bg == c.history_bg { p.rect_stroke(area, 9, egui::Stroke::new(1.0, c.border), egui::StrokeKind::Inside); }
        p.galley(pos2(x + 9.0, chat.top() + top + 6.0), galley, fg);
    };
    bubble("What do you think of this theme?", 12.0, false, c.msg_in_bg, c.history_text_in_fg);
    bubble("I like these colors!", 60.0, true, c.msg_out_bg, c.history_text_out_fg);
    bubble("telegram.org", 96.0, false, c.msg_in_bg, c.history_link_in_fg);
    // Composer.
    let composer = Rect::from_min_max(pos2(chat.left(), chat.bottom() - 36.0), chat.max);
    p.rect_filled(composer, egui::CornerRadius { se: 10, ..egui::CornerRadius::ZERO }, c.window_bg);
    p.text(composer.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, text("Message"), font, c.placeholder_fg);
    p.circle_filled(composer.right_center() - vec2(20.0, 0.0), 11.0, c.active_button_bg);
}

/// Lays cards out three per row and returns the clicked index.
fn theme_cards(ui: &mut Ui, cards: impl IntoIterator<Item = impl Into<Card>>) -> Option<usize> {
    let cards: Vec<Card> = cards.into_iter().map(Into::into).collect();
    let mut picked = None;
    let gap = 10.0;
    let width = ((ui.available_width() - gap * 2.0) / 3.0).max(1.0);
    for (row, chunk) in cards.chunks(3).enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (column, card) in chunk.iter().enumerate() {
                if theme_card(ui, width, card).clicked() {
                    picked = Some(row * 3 + column);
                }
            }
        });
    }
    picked
}

fn section_title(ui: &mut Ui, title: String, note: String) {
    let muted = crate::theme::current(ui.ctx()).colors.dialogs_text_fg;
    ui.label(egui::RichText::new(title).size(15.0).strong());
    if !note.is_empty() {
        ui.label(egui::RichText::new(note).color(muted));
    }
    ui.add_space(8.0);
}

/// A sample bubble above the hovered stop, as large as `scale` would make it.
fn scale_preview(ui: &Ui, bottom: Pos2, scale: u32, current: u32) {
    let zoom = scale as f32 / current as f32;
    let theme = crate::theme::current(ui.ctx());
    let c = theme.colors;
    egui::Area::new(egui::Id::unique("scale-hover-preview"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(bottom)
        .constrain(true)
        .show(ui.ctx(), |ui| {
            let layout = |text: String, size: f32, color| ui.painter().layout_no_wrap(text, egui::FontId::proportional(size), color);
            let title = layout(format!("{scale}%"), 12.0, c.window_active_text_fg);
            let text = layout(settings_text("How are you?", ""), theme.typography.message * zoom, c.history_text_in_fg);
            let bubble = text.size() + vec2(20.0, 12.0) * zoom;
            let size = vec2(bubble.x.max(title.size().x) + 20.0, bubble.y + title.size().y + 24.0);
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            let p = ui.painter();
            p.rect(rect, 10, c.history_bg, egui::Stroke::new(1.5, c.window_active_text_fg), egui::StrokeKind::Inside);
            p.galley(pos2(rect.center().x - title.size().x * 0.5, rect.top() + 7.0), title, c.window_active_text_fg);
            let area = Rect::from_min_size(pos2(rect.center().x - bubble.x * 0.5, rect.bottom() - 10.0 - bubble.y), bubble);
            p.rect(area, 9.0 * zoom, c.msg_in_bg, egui::Stroke::new(1.0, c.border), egui::StrokeKind::Inside);
            p.galley(area.min + vec2(10.0, 6.0) * zoom, text, c.history_text_in_fg);
        });
}

/// A slider that only stops at `INTERFACE_SCALES`, each stop marked and named.
/// Returns the new scale once the pointer lets go: applying it mid-drag would
/// resize the slider under the pointer.
pub(super) fn interface_scale_slider(ui: &mut Ui, current: u32) -> Option<u32> {
    let scales = crate::theme::INTERFACE_SCALES;
    let last = scales.len() - 1;
    let colors = crate::theme::current(ui.ctx()).colors;
    let mut index = scales.iter().position(|scale| *scale == current).unwrap_or(3);
    let response = ui.scope(|ui| {
        ui.spacing_mut().slider_width = ui.available_width();
        ui.visuals_mut().selection.bg_fill = colors.active_button_bg;
        ui.add(
            egui::Slider::new(&mut index, 0..=last)
                .show_value(false)
                .trailing_fill(true)
                .handle_shape(egui::style::HandleShape::Circle)
                .custom_formatter(move |value, _| format!("{}%", scales[(value as usize).min(last)])),
        )
    }).inner;
    // Same inset egui gives a round handle, so marks sit under its stops.
    let rail = response.rect.x_range().shrink(response.rect.height() / 2.5);
    let (labels, names) = ui.allocate_exact_size(vec2(response.rect.width(), 16.0), egui::Sense::hover());
    let font = appearance::themed_font(ui.ctx(), appearance::STYLE_TINY);
    for (stop, scale) in scales.into_iter().enumerate() {
        let x = egui::lerp(rail, stop as f32 / last as f32);
        let active = stop == index;
        if !active {
            let mark = if stop < index { colors.active_button_fg } else { colors.dialogs_text_fg };
            ui.painter().circle_filled(pos2(x, response.rect.center().y), 2.0, mark);
        }
        let (text, color) = if active { (format!("{scale}%"), colors.window_active_text_fg) } else { (scale.to_string(), colors.dialogs_text_fg) };
        let galley = ui.painter().layout_no_wrap(text, font.clone(), color);
        let left = (x - galley.size().x * 0.5).clamp(labels.left(), labels.right() - galley.size().x);
        ui.painter().galley(pos2(left, labels.top()), galley, color);
    }
    let pointer = if response.dragged() { response.interact_pointer_pos() } else { response.union(names).hover_pos() };
    if let Some(pointer) = pointer {
        let stop = (egui::remap_clamp(pointer.x, rail, 0.0..=last as f32)).round() as usize;
        let x = egui::lerp(rail, stop as f32 / last as f32);
        scale_preview(ui, pos2(x, response.rect.top() - 6.0), scales[stop], current);
    }
    (!response.dragged() && scales[index] != current).then_some(scales[index])
}

impl CacheChat {
    /// Settings → Chat Settings: the chat background, drawn over the active theme.
    pub(super) fn wallpaper_settings(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        section_title(ui, self.theme_text("Chat wallpaper"), String::new());
        let theme = crate::theme::current(ctx);
        let gallery = self.backgrounds.chosen.is_some();
        let solid = !gallery && !self.wallpaper_pattern && self.wallpaper_index == 0;
        let mut cards = vec![Card { label: self.theme_text("Solid color"), selected: solid, themes: vec![theme], wallpaper: Backdrop::Plain }];
        cards.extend(appearance::wallpaper_names().enumerate().map(|(index, name)| Card {
            label: name.to_owned(),
            selected: !gallery && !solid && self.wallpaper_index == index as u8,
            themes: vec![theme],
            wallpaper: Backdrop::BuiltIn(index as u8),
        }));
        match theme_cards(ui, cards) {
            Some(0) => {
                self.set_wallpaper_index(ctx, 0);
                self.set_wallpaper_pattern(ctx, false);
            }
            Some(card) => self.set_wallpaper_index(ctx, card as u8 - 1),
            None => {}
        }
        ui.add_space(8.0);
        egui::CollapsingHeader::new(self.theme_text("Telegram gallery"))
            .id_salt("telegram-background-gallery")
            .show_unindented(ui, |ui| self.background_gallery(ui, ctx));
    }

    fn background_gallery(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let muted = crate::theme::current(ctx).colors.dialogs_text_fg;
        ui.label(egui::RichText::new(self.theme_text("Changes this device only. A chat with its own background keeps it.")).color(muted));
        ui.add_space(8.0);
        if self.backgrounds.gallery.is_empty() {
            if self.live && self.connected {
                if !self.backgrounds.gallery_asked {
                    self.backgrounds.gallery_asked = self.request.send(Request::BackgroundGallery).is_ok();
                }
                ui.spinner();
            } else {
                ui.label(egui::RichText::new(self.theme_text("Connect to load the gallery.")).color(muted));
            }
            return;
        }
        let theme = crate::theme::current(ctx);
        let label = self.theme_text("Background");
        let chosen = self.backgrounds.chosen.as_ref().map(|paper| paper.key());
        let cards: Vec<Card> = self.backgrounds.gallery.iter().enumerate().map(|(index, paper)| {
            let key = paper.key();
            Card {
                label: format!("{label} {}", index + 1),
                selected: chosen.as_ref() == Some(&key),
                themes: vec![theme],
                wallpaper: self.backgrounds.thumbs.get(&key).map_or(Backdrop::Plain, |texture| Backdrop::Picture(texture.id(), texture.size_vec2())),
            }
        }).collect();
        if let Some(picked) = theme_cards(ui, cards) {
            self.backgrounds.chosen = Some(self.backgrounds.gallery[picked].clone());
            self.backgrounds.failed.clear();
            self.save_now = true;
            ctx.request_repaint();
        }
    }

    fn theme_text(&self, source: &str) -> String {
        settings_text(source, &self.language)
    }

    fn catalog_preview(&self, shared: &rustgram_core::themes::SharedTelegramTheme) -> Theme {
        let night = self.night_mode;
        let settings = shared.settings.iter().find(|s| s.dark == night).or_else(|| shared.settings.first());
        let base = crate::telegram_palettes::resolve(settings.map_or(night, |s| s.dark), self.visual_v2);
        settings.map_or(base, |s| apply_telegram_theme_settings(base, s))
    }

    /// Emoji themes of the open conversation; index 0 is "no theme".
    fn chat_catalog_cards(&self, peer: i64) -> (Vec<Option<rustgram_core::themes::SharedTelegramTheme>>, Vec<(String, bool, Vec<Theme>)>) {
        let current = self.chat_telegram_theme_ids.get(&peer);
        let mut entries = vec![None];
        let mut cards = vec![(self.theme_text("No theme"), current.is_none(), vec![self.base_theme(self.night_mode)])];
        for shared in self.telegram_themes.iter().filter(|theme| theme.for_chat) {
            let label = if shared.emoticon.is_empty() { shared.title.clone() } else { shared.emoticon.clone() };
            cards.push((label, current == Some(&shared.id), vec![self.catalog_preview(shared)]));
            entries.push(Some(shared.clone()));
        }
        (entries, cards)
    }

    /// The catalog loads by itself; only a failure needs a control.
    fn theme_catalog_status(&mut self, ui: &mut Ui) {
        if !self.telegram_themes_requested && self.live && self.connected {
            self.request_telegram_themes();
        }
        if let Some(error) = &self.telegram_themes_error {
            ui.colored_label(crate::theme::current(ui.ctx()).photo_menu.danger, error);
            if ui.button(self.theme_text("Retry loading themes")).clicked() {
                self.request_telegram_themes();
            }
        } else if !self.telegram_themes_requested {
            ui.weak(self.theme_text("Connect to Telegram to load available themes."));
        }
    }

    /// Account catalog themes, either Telegram's own or the custom ones we can
    /// paint. A custom theme without settings is only a `.tdesktop-theme` file.
    fn account_catalog_cards(&self, official: bool) -> (Vec<String>, Vec<(String, bool, Vec<Theme>)>) {
        let current = self.account_telegram_theme_id.as_ref().filter(|_| !self.follow_omarchy);
        self.telegram_themes.iter()
            .filter(|theme| !theme.for_chat && theme.is_official() == official && (official || !theme.settings.is_empty()))
            .map(|shared| {
                let label = if shared.title.is_empty() { shared.emoticon.clone() } else { shared.title.clone() };
                (shared.id.clone(), (label, current == Some(&shared.id), vec![self.catalog_preview(shared)]))
            })
            .unzip()
    }

    /// The Rustgram palette `choose_theme` would apply, keeping light/dark.
    fn native_preview(&self) -> Theme {
        let night = self.follow_system_theme.then_some(self.system_theme_mode).flatten().unwrap_or(self.night_mode);
        let theme = crate::theme::resolve_theme(night, self.visual_v2);
        if self.high_contrast { crate::theme::high_contrast(theme) } else { theme }
    }

    /// Settings → Chat Settings: Rustgram's native theme and Telegram's own.
    pub(super) fn telegram_theme_settings(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        section_title(ui, self.theme_text("Theme"), String::new());
        let native = !self.follow_omarchy && self.account_telegram_theme_id.is_none();
        let builtin = !self.follow_omarchy && self.account_telegram_theme_id.as_deref() == Some(TELEGRAM_BUILTIN);
        let night = crate::theme::night(ctx);
        let mut cards = vec![
            ("Rustgram".to_owned(), native, vec![self.native_preview()]),
            (self.theme_text("Telegram light"), builtin && !night, vec![crate::telegram_palettes::resolve(false, self.visual_v2)]),
            (self.theme_text("Telegram dark"), builtin && night, vec![crate::telegram_palettes::resolve(true, self.visual_v2)]),
        ];
        let (official, official_cards) = self.account_catalog_cards(true);
        cards.extend(official_cards);
        match theme_cards(ui, cards) {
            Some(0) => self.choose_theme(ctx, None, (!self.follow_system_theme).then_some(self.night_mode)),
            Some(index @ (1 | 2)) => self.choose_theme(ctx, Some(TELEGRAM_BUILTIN), Some(index == 2)),
            Some(index) => self.choose_theme(ctx, Some(&official[index - 3]), Some(self.night_mode)),
            None => {}
        }
        self.theme_catalog_status(ui);

        // Telegram only supports shared themes in one-on-one chats.
        let private_peer = self.peer.filter(|peer| self.dialogs.iter().any(|row| row.id == *peer && row.kind == "user"));
        if let Some(peer) = private_peer && self.live && self.connected {
            let (entries, cards) = self.chat_catalog_cards(peer);
            if entries.len() > 1 {
                ui.add_space(14.0);
                section_title(ui, self.theme_text("Theme for this conversation"), self.theme_text("Both of you see this theme in Telegram."));
                if let Some(index) = theme_cards(ui, cards) {
                    let emoticon = entries[index].as_ref().map(|theme| theme.emoticon.clone());
                    let _ = self.request.send(Request::SetTelegramChatTheme { peer, emoticon });
                }
            }
        }
    }

    /// Rustgram → Themes: every theme that is not Telegram's, and local-only overrides.
    pub(super) fn rustgram_theme_settings(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        section_title(ui, self.theme_text("Theme"), String::new());
        let v2 = self.visual_v2;
        let (light, dark) = (crate::theme::resolve_theme(false, v2), crate::theme::resolve_theme(true, v2));
        let own = !self.follow_omarchy && self.account_telegram_theme_id.is_none();
        let manual = own && !self.follow_system_theme;
        let mut cards = vec![
            (self.theme_text("Rustgram dark"), manual && self.night_mode, vec![dark]),
            (self.theme_text("Rustgram light"), manual && !self.night_mode, vec![light]),
            (self.theme_text("Rustgram system"), own && self.follow_system_theme, vec![light, dark]),
        ];
        if self.follow_omarchy || self.omarchy_palette.is_some() {
            let preview = self.omarchy_palette.as_ref().map_or(dark, |palette| {
                crate::omarchy::apply_to_theme(crate::theme::resolve_theme(palette.mode.is_dark(), v2), palette, v2)
            });
            cards.push(("Omarchy".to_owned(), self.follow_omarchy, vec![preview]));
        }
        let first_custom = cards.len();
        let (custom, custom_cards) = self.account_catalog_cards(false);
        cards.extend(custom_cards);
        let telegram = self.account_telegram_theme_id.as_ref().is_some_and(|id| {
            id == TELEGRAM_BUILTIN || self.telegram_themes.iter().any(|theme| &theme.id == id && theme.is_official())
        });
        match theme_cards(ui, cards) {
            Some(index) if index >= first_custom => self.choose_theme(ctx, Some(&custom[index - first_custom]), Some(self.night_mode)),
            Some(index @ (0..=2)) => self.choose_theme(ctx, None, [Some(true), Some(false), None][index]),
            Some(_) => {
                self.set_follow_omarchy(ctx, true);
                self.save_now = true;
            }
            None => {}
        }
        if self.follow_omarchy {
            ui.weak(self.theme_text("Follows your desktop colors, including light and dark."));
        } else if telegram {
            ui.weak(self.theme_text("A Telegram theme is active. Choosing one here replaces it."));
        }
        self.theme_catalog_status(ui);

        ui.add_space(6.0);
        ui.separator();
        let mut contrast = self.high_contrast;
        let muted = crate::theme::current(ctx).colors.dialogs_text_fg;
        if notification_option(
            ui, &mut contrast,
            &self.theme_text("High contrast"),
            &self.theme_text("Strengthens text colors in any theme."),
            muted,
        ) {
            self.set_high_contrast(ctx, contrast);
            self.save_now = true;
        }

        // Omarchy colors every conversation, so an override would do nothing.
        let Some(peer) = self.peer.filter(|_| !self.follow_omarchy) else { return; };
        ui.separator();
        ui.add_space(8.0);
        section_title(ui, self.theme_text("Only in this conversation"), self.theme_text("Changes this device only. Nobody else sees it."));
        let mode = self.chat_theme_modes.get(&peer).copied();
        let cards = [
            (self.theme_text("Default"), mode.is_none(), vec![self.base_theme(self.night_mode)]),
            (self.theme_text("Light"), mode == Some(false), vec![self.base_theme(false)]),
            (self.theme_text("Dark"), mode == Some(true), vec![self.base_theme(true)]),
        ];
        if let Some(index) = theme_cards(ui, cards) {
            self.set_chat_theme_mode(ctx, [None, Some(false), Some(true)][index]);
            self.save_now = true;
        }
    }

    /// The palette family every conversation starts from.
    pub(super) fn base_theme(&self, night: bool) -> Theme {
        if self.account_telegram_theme_id.as_deref() == Some(TELEGRAM_BUILTIN) {
            crate::telegram_palettes::resolve(night, self.visual_v2)
        } else {
            crate::theme::resolve_theme(night, self.visual_v2)
        }
    }

    /// The one place a theme card lands: `id` is a Telegram theme (`None` for
    /// Rustgram's), `night` is light/dark (`None` follows the system).
    pub(super) fn choose_theme(&mut self, ctx: &egui::Context, id: Option<&str>, night: Option<bool>) {
        self.account_telegram_theme_id = id.map(str::to_owned);
        match night {
            Some(night) => self.set_night_mode(ctx, night),
            None => self.set_follow_system_theme(ctx, true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tests::make_visual_v2_test_app;

    fn omarchy_app(ctx: &egui::Context) -> CacheChat {
        let mut app = make_visual_v2_test_app(ctx, false, true);
        app.omarchy_palette = Some(crate::omarchy::parse_colors_toml(
            "mode = \"dark\"\nbackground = \"#121212\"\nforeground = \"#bebebe\"\naccent = \"#e68e0d\"\nselection = \"#2a2a2a\"\nmuted = \"#333333\"",
        ).unwrap());
        app
    }

    #[test]
    fn every_theme_choice_is_exclusive() {
        let ctx = egui::Context::default();
        let mut app = omarchy_app(&ctx);
        assert!(!app.follow_omarchy, "Rustgram is the default theme");

        app.set_follow_omarchy(&ctx, true);
        app.set_night_mode(&ctx, false);
        assert!(!app.follow_omarchy && !crate::theme::night(&ctx), "light replaces Omarchy");

        app.set_follow_omarchy(&ctx, true);
        app.set_follow_system_theme(&ctx, true);
        assert!(!app.follow_omarchy && app.follow_system_theme, "system replaces Omarchy");
        app.set_night_mode(&ctx, true);
        assert!(!app.follow_system_theme && crate::theme::night(&ctx), "dark replaces system");

        app.set_follow_omarchy(&ctx, true);
        app.choose_theme(&ctx, Some(TELEGRAM_BUILTIN), Some(true));
        assert!(!app.follow_omarchy, "Telegram replaces Omarchy");
        assert_eq!(crate::theme::current(&ctx), crate::telegram_palettes::resolve(true, false));
        app.set_visual_v2(&ctx, true);
        assert_eq!(crate::theme::current(&ctx), crate::telegram_palettes::resolve(true, true), "kept across layouts");
        app.set_night_mode(&ctx, false);
        assert_eq!(crate::theme::current(&ctx), crate::telegram_palettes::resolve(false, true), "kept across day and night");
        app.set_visual_v2(&ctx, false);

        app.choose_theme(&ctx, None, Some(true));
        assert_eq!(crate::theme::current(&ctx), crate::theme::DEFAULT_THEME);
    }

    #[test]
    fn hovering_a_card_previews_without_applying() {
        let ctx = egui::Context::default();
        let mut app = make_visual_v2_test_app(&ctx, false, true);
        app.language = "pt-BR".into();
        app.open_settings_menu(true);
        app.settings_home = false;
        app.settings_extra_page = Some(("themes", "Themes"));
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(700.0, 700.0));
        let mut frame = |events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| app.settings_window(ui.ctx()));
            out.textures_delta.clear();
            out.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(t) => Some((t.pos, t.galley.text().to_owned())),
                _ => None,
            }).collect::<Vec<_>>()
        };
        for _ in 0..2 { frame(vec![]); }
        let texts = frame(vec![]);
        let card = texts.iter().find(|(_, text)| text == "Rustgram claro").expect("light card").0 - vec2(0.0, 30.0);
        assert!(!texts.iter().any(|(_, text)| text == "telegram.org"));
        frame(vec![egui::Event::PointerMoved(card)]);
        frame(vec![]);
        assert!(frame(vec![]).iter().any(|(_, text)| text == "telegram.org"), "preview is shown");
        frame(vec![egui::Event::PointerMoved(pos2(2.0, 2.0))]);
        frame(vec![]);
        assert!(!frame(vec![]).iter().any(|(_, text)| text == "telegram.org"), "preview goes away");
        assert!(app.night_mode && crate::theme::night(&ctx), "hover never applies the theme");
    }

    #[test]
    fn scale_slider_snaps_to_stops_and_applies_on_release() {
        let ctx = egui::Context::default();
        appearance::apply_theme(&ctx, crate::theme::DEFAULT_THEME);
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100.0));
        let frame = |events: Vec<egui::Event>| {
            let mut picked = None;
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| picked = interface_scale_slider(ui, 100));
            out.textures_delta.clear();
            picked
        };
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let (start, end) = (pos2(120.0, 10.0), pos2(396.0, 10.0));
        for _ in 0..2 { assert_eq!(frame(vec![]), None); }
        frame(vec![egui::Event::PointerMoved(start)]);
        assert_eq!(frame(vec![button(start, true)]), None);
        assert_eq!(frame(vec![egui::Event::PointerMoved(end)]), None, "nothing applies mid-drag");
        assert_eq!(frame(vec![button(end, false)]), Some(300));
        // Hovering a stop samples its size without choosing it.
        let mut hovered = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| assert_eq!(interface_scale_slider(ui, 100), None));
            out.textures_delta.clear();
            hovered = out.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            }).collect();
        }
        assert!(hovered.iter().any(|text| text == "300%"), "{hovered:?}");
        // Between two stops it lands on one of them.
        let between = pos2(207.0, 10.0);
        frame(vec![egui::Event::PointerMoved(between)]);
        frame(vec![button(between, true)]);
        let picked = frame(vec![button(between, false)]).expect("a click picks a stop");
        assert!(crate::theme::INTERFACE_SCALES.contains(&picked) && picked != 100);
    }

    fn catalog() -> Vec<rustgram_core::themes::SharedTelegramTheme> {
        let theme = |slug: &str, title: &str, emoticon: &str, painted: bool| rustgram_core::themes::SharedTelegramTheme {
            id: format!("account:{slug}"), title: title.into(), slug: slug.into(), for_chat: false, emoticon: emoticon.into(),
            settings: painted.then(|| rustgram_core::themes::TelegramThemeSettings {
                dark: true, accent: 0x336699, outbox_accent: Some(0x225588), message_colors: vec![0x225588],
            }).into_iter().collect(),
        };
        vec![theme("official", "Official", "🌙", true), theme("custom", "Custom", "", true), theme("file", "File only", "", false)]
    }

    /// Draws one theme page, optionally clicks a card, and returns the text
    /// that was on screen before the click.
    fn page(ctx: &egui::Context, app: &mut CacheChat, rustgram: bool, click: Option<&str>) -> Vec<(Rect, String)> {
        app.open_settings_menu(rustgram);
        app.settings_home = false;
        app.settings_extra_page = rustgram.then_some(("themes", "Themes"));
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(390.0, 900.0));
        let mut frame = |events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| app.settings_window(ui.ctx()));
            out.textures_delta.clear();
            out.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(t) => Some((Rect::from_min_size(t.pos, t.galley.size()), t.galley.text().to_owned())),
                _ => None,
            }).collect::<Vec<_>>()
        };
        for _ in 0..2 { frame(vec![]); }
        let texts = frame(vec![]);
        if let Some(label) = click {
            let pos = card_text(&texts, label).center() - vec2(0.0, 30.0);
            frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
            }
        }
        texts
    }

    /// The last match: a page title above the cards may share the label.
    fn card_text(texts: &[(Rect, String)], label: &str) -> Rect {
        texts.iter().rev().find(|(_, text)| text == label).unwrap_or_else(|| panic!("no {label} card in {texts:?}")).0
    }

    #[test]
    fn theme_pages_fit_and_offer_only_their_own_themes() {
        for v2 in [false, true] {
            let ctx = egui::Context::default();
            let mut app = omarchy_app(&ctx);
            app.telegram_themes = catalog();
            app.set_visual_v2(&ctx, v2);
            app.language = "pt-BR".into();
            for rustgram in [false, true] {
                let texts = page(&ctx, &mut app, rustgram, None);
                let has = |label: &str| texts.iter().any(|(rect, text)| text == label && rect.right() < 390.0);
                for label in ["Rustgram escuro", "Rustgram claro", "Rustgram sistema", "Omarchy", "Custom"] {
                    assert_eq!(has(label), rustgram, "{label} v2={v2} rustgram={rustgram}");
                }
                for label in ["Telegram claro", "Telegram escuro", "Official"] {
                    assert_eq!(has(label), !rustgram, "{label} v2={v2} rustgram={rustgram}");
                }
                assert!(!has("File only"), "a theme we cannot paint is not offered");
                if !rustgram {
                    let order: Vec<_> = ["Rustgram", "Telegram claro", "Telegram escuro", "Official"].map(|label| card_text(&texts, label)).into();
                    assert!(order.windows(2).all(|pair| (pair[0].top(), pair[0].left()) < (pair[1].top(), pair[1].left())), "{order:?}");
                }
                assert!(!has("Seguir Omarchy"));
            }
        }
    }

    /// Labels of the selected cards of both pages, read from what is drawn:
    /// only a selected card paints its label in the accent color.
    fn selected(ctx: &egui::Context, app: &mut CacheChat) -> [Vec<String>; 2] {
        [false, true].map(|rustgram| {
            let mut found = Vec::new();
            for _ in 0..3 {
                let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(390.0, 900.0))), ..Default::default() }, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        if rustgram { app.rustgram_theme_settings(ui, ctx) } else { app.telegram_theme_settings(ui, ctx) }
                    });
                });
                out.textures_delta.clear();
                let accent = crate::theme::current(ctx).colors.window_active_text_fg;
                found = out.shapes.iter().filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.job.sections.first().is_some_and(|section| section.format.color == accent) => Some(t.galley.text().to_owned()),
                    _ => None,
                }).collect();
            }
            found
        })
    }

    #[test]
    fn the_active_theme_is_selected_only_where_it_is_listed() {
        for v2 in [false, true] {
            let ctx = egui::Context::default();
            let mut app = omarchy_app(&ctx);
            app.set_visual_v2(&ctx, v2);
            app.language = "pt-BR".into();
            app.peer = None; // Leaves out the cards of the open conversation.
            assert_eq!(selected(&ctx, &mut app), [vec!["Rustgram"], vec!["Rustgram escuro"]], "default profile");

            // A saved custom theme, before and after the catalog arrives.
            app.choose_theme(&ctx, Some("account:custom"), Some(true));
            assert_eq!(selected(&ctx, &mut app), [Vec::<String>::new(), vec![]]);
            app.telegram_themes = catalog();
            app.restore_manual_theme(&ctx);
            assert_eq!(selected(&ctx, &mut app), [vec![], vec!["Custom"]]);

            app.choose_theme(&ctx, Some("account:official"), Some(true));
            assert_eq!(selected(&ctx, &mut app), [vec!["Official"], vec![]]);

            // A theme we no longer list leaves both pages usable.
            app.choose_theme(&ctx, Some("account:file"), Some(true));
            assert_eq!(selected(&ctx, &mut app), [Vec::<String>::new(), vec![]]);
            page(&ctx, &mut app, true, Some("Custom"));
            assert_eq!(app.account_telegram_theme_id.as_deref(), Some("account:custom"));
            page(&ctx, &mut app, false, Some("Official"));
            assert_eq!(app.account_telegram_theme_id.as_deref(), Some("account:official"));

            app.set_follow_omarchy(&ctx, true);
            assert_eq!(selected(&ctx, &mut app), [vec![], vec!["Omarchy"]]);
        }
    }

    #[test]
    fn the_rustgram_card_keeps_light_dark_and_system() {
        for v2 in [false, true] {
            let ctx = egui::Context::default();
            let mut app = omarchy_app(&ctx);
            app.set_visual_v2(&ctx, v2);
            for night in [false, true] {
                app.choose_theme(&ctx, Some(TELEGRAM_BUILTIN), Some(night));
                page(&ctx, &mut app, false, Some("Rustgram"));
                assert_eq!(app.account_telegram_theme_id, None);
                assert!(app.night_mode == night && !app.follow_system_theme);
                assert_eq!(crate::theme::current(&ctx).colors, app.native_preview().colors);

                app.set_follow_omarchy(&ctx, true);
                page(&ctx, &mut app, false, Some("Rustgram"));
                assert!(!app.follow_omarchy && app.night_mode == night && !app.follow_system_theme);
                assert_eq!(crate::theme::current(&ctx).colors, app.native_preview().colors);
            }
            app.set_follow_system_theme(&ctx, true);
            app.set_follow_omarchy(&ctx, true);
            page(&ctx, &mut app, false, Some("Rustgram"));
            assert!(!app.follow_omarchy && app.follow_system_theme, "system is kept");

            // After a restart the saved night flag may disagree with the system.
            app.system_theme_mode = Some(!app.night_mode);
            app.high_contrast = true;
            app.restore_manual_theme(&ctx);
            assert_eq!(crate::theme::current(&ctx).colors, app.native_preview().colors);
        }
    }
}

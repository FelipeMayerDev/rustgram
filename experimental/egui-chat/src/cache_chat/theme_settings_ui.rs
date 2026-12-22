//! Theme pickers: Telegram's own themes live in Settings, Rustgram's in the
//! Rustgram menu. Both paint the same preview cards.

use super::*;
use crate::theme::Theme;

/// A miniature chat painted with `themes` side by side, its name below.
/// `System` passes both palettes; every other card passes one.
fn theme_card(ui: &mut Ui, width: f32, label: &str, selected: bool, themes: &[Theme]) -> egui::Response {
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
        p.rect_filled(preview, 9, c.history_bg);
        let bubble = vec2(preview.width() * 0.52, 14.0);
        p.rect_filled(Rect::from_min_size(preview.min + vec2(8.0, 9.0), bubble), 6, c.msg_in_bg);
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
    response
}

/// Lays cards out three per row and returns the clicked index.
fn theme_cards(ui: &mut Ui, cards: &[(String, bool, Vec<Theme>)]) -> Option<usize> {
    let mut picked = None;
    let gap = 10.0;
    let width = ((ui.available_width() - gap * 2.0) / 3.0).max(1.0);
    for (row, chunk) in cards.chunks(3).enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (column, (label, selected, themes)) in chunk.iter().enumerate() {
                if theme_card(ui, width, label, *selected, themes).clicked() {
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

impl CacheChat {
    fn theme_text(&self, source: &str) -> String {
        settings_text(source, &self.language)
    }

    fn catalog_preview(&self, shared: &rustgram_core::themes::SharedTelegramTheme) -> Theme {
        let night = self.night_mode;
        let settings = shared.settings.iter().find(|s| s.dark == night).or_else(|| shared.settings.first());
        let base = crate::theme::resolve_theme(settings.map_or(night, |s| s.dark), self.visual_v2);
        settings.map_or(base, |s| apply_telegram_theme_settings(base, s))
    }

    /// Emoji themes of the open conversation; index 0 is "no theme".
    fn chat_catalog_cards(&self, peer: i64) -> (Vec<Option<rustgram_core::themes::SharedTelegramTheme>>, Vec<(String, bool, Vec<Theme>)>) {
        let current = self.chat_telegram_theme_ids.get(&peer);
        let mut entries = vec![None];
        let mut cards = vec![(self.theme_text("No theme"), current.is_none(), vec![crate::theme::resolve_theme(self.night_mode, self.visual_v2)])];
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

    /// Settings → Chat Settings: light, dark or system, plus Telegram's themes.
    pub(super) fn telegram_theme_settings(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let v2 = self.visual_v2;
        let (light, dark) = (crate::theme::resolve_theme(false, v2), crate::theme::resolve_theme(true, v2));
        let note = if self.follow_omarchy {
            self.theme_text("The Omarchy theme is active. Choosing one here replaces it.")
        } else {
            String::new()
        };
        section_title(ui, self.theme_text("Theme"), note);
        let manual = !self.follow_omarchy && !self.follow_system_theme;
        let cards = [
            (self.theme_text("Light"), manual && !self.night_mode, vec![light]),
            (self.theme_text("Dark"), manual && self.night_mode, vec![dark]),
            (self.theme_text("System"), !self.follow_omarchy && self.follow_system_theme, vec![light, dark]),
        ];
        match theme_cards(ui, &cards) {
            Some(2) => self.set_follow_system_theme(ctx, true),
            Some(index) => self.set_night_mode(ctx, index == 1),
            None => {}
        }

        ui.add_space(14.0);
        section_title(ui, self.theme_text("Telegram themes"), String::new());
        self.theme_catalog_status(ui);
        let account: Vec<_> = self.telegram_themes.iter().filter(|theme| !theme.for_chat).cloned().collect();
        if account.is_empty() {
            if self.telegram_themes_requested && self.telegram_themes_error.is_none() {
                ui.weak(self.theme_text("No shared themes available."));
            }
        } else {
            let current = self.account_telegram_theme_id.clone().filter(|_| !self.follow_omarchy);
            let mut cards = vec![(
                self.theme_text("Default"),
                !self.follow_omarchy && current.is_none(),
                vec![crate::theme::resolve_theme(self.night_mode, v2)],
            )];
            cards.extend(account.iter().map(|shared| {
                let label = if shared.title.is_empty() { shared.emoticon.clone() } else { shared.title.clone() };
                (label, current.as_ref() == Some(&shared.id), vec![self.catalog_preview(shared)])
            }));
            if let Some(index) = theme_cards(ui, &cards) {
                self.choose_account_theme(ctx, index.checked_sub(1).map(|index| account[index].id.clone()));
            }
        }

        // Telegram only supports shared themes in one-on-one chats.
        let private_peer = self.peer.filter(|peer| self.dialogs.iter().any(|row| row.id == *peer && row.kind == "user"));
        if let Some(peer) = private_peer && self.live && self.connected {
            let (entries, cards) = self.chat_catalog_cards(peer);
            if entries.len() > 1 {
                ui.add_space(14.0);
                section_title(ui, self.theme_text("Theme for this conversation"), self.theme_text("Both of you see this theme in Telegram."));
                if let Some(index) = theme_cards(ui, &cards) {
                    let emoticon = entries[index].as_ref().map(|theme| theme.emoticon.clone());
                    let _ = self.request.send(Request::SetTelegramChatTheme { peer, emoticon });
                }
            }
        }
    }

    /// Rustgram → Themes: the client's own themes and local-only overrides.
    pub(super) fn rustgram_theme_settings(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        section_title(ui, self.theme_text("Theme"), String::new());
        let v2 = self.visual_v2;
        let base = crate::theme::resolve_theme(self.night_mode, v2);
        let mut cards = vec![(
            "Rustgram".to_owned(),
            !self.follow_omarchy && self.account_telegram_theme_id.is_none(),
            vec![base],
        )];
        if self.follow_omarchy || self.omarchy_palette.is_some() {
            let preview = self.omarchy_palette.as_ref().map_or(base, |palette| {
                crate::omarchy::apply_to_theme(crate::theme::resolve_theme(palette.mode.is_dark(), v2), palette, v2)
            });
            cards.push(("Omarchy".to_owned(), self.follow_omarchy, vec![preview]));
        }
        match theme_cards(ui, &cards) {
            Some(0) => self.choose_account_theme(ctx, None),
            Some(_) => {
                self.set_follow_omarchy(ctx, true);
                self.save_now = true;
            }
            None => {}
        }
        let note = if self.follow_omarchy {
            "Follows your desktop colors, including light and dark."
        } else {
            "Light, dark or system is chosen in Settings → Chat Settings."
        };
        ui.weak(self.theme_text(note));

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
            (self.theme_text("Default"), mode.is_none(), vec![base]),
            (self.theme_text("Light"), mode == Some(false), vec![crate::theme::resolve_theme(false, v2)]),
            (self.theme_text("Dark"), mode == Some(true), vec![crate::theme::resolve_theme(true, v2)]),
        ];
        if let Some(index) = theme_cards(ui, &cards) {
            self.set_chat_theme_mode(ctx, [None, Some(false), Some(true)][index]);
            self.save_now = true;
        }
        self.theme_catalog_status(ui);
        let (entries, cards) = self.chat_catalog_cards(peer);
        if entries.len() > 1 {
            ui.add_space(8.0);
            if let Some(index) = theme_cards(ui, &cards) {
                let id = entries[index].as_ref().map(|theme| theme.id.clone());
                self.set_local_telegram_theme(ctx, id.as_deref(), true);
                self.save_now = true;
            }
        }
    }

    /// Selects an account-wide theme; `None` is the Rustgram default. Omarchy
    /// is one of the choices, so picking another turns it off.
    pub(super) fn choose_account_theme(&mut self, ctx: &egui::Context, id: Option<String>) {
        self.set_local_telegram_theme(ctx, id.as_deref(), false);
        if self.follow_omarchy {
            self.set_follow_omarchy(ctx, false);
        }
        self.save_now = true;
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
        app.choose_account_theme(&ctx, None);
        assert!(!app.follow_omarchy);
        assert_eq!(crate::theme::current(&ctx), crate::theme::DEFAULT_THEME);
    }

    #[test]
    fn theme_pages_fit_and_offer_only_their_own_themes() {
        for v2 in [false, true] {
            let ctx = egui::Context::default();
            let mut app = omarchy_app(&ctx);
            app.set_visual_v2(&ctx, v2);
            app.language = "pt-BR".into();
            for rustgram in [false, true] {
                app.open_settings_menu(rustgram);
                app.settings_home = false;
                app.settings_extra_page = rustgram.then_some(("themes", "Themes"));
                let screen = Rect::from_min_size(Pos2::ZERO, vec2(390.0, 700.0));
                let mut texts = Vec::new();
                for _ in 0..3 {
                    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| app.settings_window(ui.ctx()));
                    texts = out.shapes.iter().filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(t) => Some((t.pos.x + t.galley.size().x, t.galley.text().to_owned())),
                        _ => None,
                    }).collect();
                    out.textures_delta.clear();
                }
                let has = |label: &str| texts.iter().any(|(right, text)| text == label && *right < screen.right());
                assert_eq!(has("Omarchy"), rustgram, "v2={v2}");
                assert_eq!(has("Sistema"), !rustgram, "v2={v2}");
                assert!(!texts.iter().any(|(_, text)| text == "Seguir Omarchy"));
            }
        }
    }
}

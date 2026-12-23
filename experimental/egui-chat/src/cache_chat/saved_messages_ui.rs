//! Saved Messages 2.0 UI (V1 & V2): origin grouping, official Premium tags,
//! combined search and filters, pagination, dedicated V2 split navigation,
//! chronological list preservation, hidden-origin handling and content
//! protection enforcement.

use std::collections::{BTreeSet, HashMap, HashSet};

use chrono::{Local, TimeZone};
use eframe::egui::{self, CornerRadius, Margin, Stroke, Ui, vec2};
use rustgram_core::saved_messages::{
    HIDDEN_ORIGIN_KEY, HIDDEN_ORIGIN_TITLE, PROTECTED_PREVIEW, SELF_ORIGIN_KEY,
    SavedCapabilities, SavedDialogRow, SavedFilter, SavedMediaFilter, SavedPage, SavedTag,
    SavedTagError, SavedViewMode, can_copy_or_export, can_forward_saved, extract_official_tags,
    filter_saved_messages, group_saved_dialogs, origin_of_message, paginate_messages,
    paginate_slice, safe_batch_copy_text, safe_copy_text, safe_saved_preview,
};
use rustgram_core::store::chats::{DialogRow, MessageRow, Reaction};

use super::{CacheChat, Pinned, Request, dialog_title};

const DEFAULT_ORIGINS_PAGE_SIZE: usize = 6;
const DEFAULT_MESSAGES_PAGE_SIZE: usize = 8;
const QUICK_OFFICIAL_TAGS: [(&str, &str); 4] = [
    ("⭐", "Favoritos"),
    ("📌", "Importante"),
    ("💡", "Ideias"),
    ("✅", "Concluído"),
];

/// Persistent UI state for Saved Messages 2.0 inside `CacheChat`.
#[derive(Clone, Debug)]
pub(super) struct SavedMessagesState {
    pub view_mode: SavedViewMode,
    pub filter: SavedFilter,
    pub origins_page: usize,
    pub origins_page_size: usize,
    pub messages_page: usize,
    pub messages_page_size: usize,
    pub selected_ids: BTreeSet<i32>,
    pub pinned_origins: HashSet<String>,
    pub tag_titles: HashMap<String, String>,
    pub last_peer: Option<i64>,
    pub premium_override: Option<bool>,
    /// Prevents a filtered empty history from requesting the same cursor forever.
    pub last_older_request: Option<(SavedFilter, i32)>,
}

impl Default for SavedMessagesState {
    fn default() -> Self {
        Self {
            view_mode: SavedViewMode::Chronological,
            filter: SavedFilter::default(),
            origins_page: 0,
            origins_page_size: DEFAULT_ORIGINS_PAGE_SIZE,
            messages_page: 0,
            messages_page_size: DEFAULT_MESSAGES_PAGE_SIZE,
            selected_ids: BTreeSet::new(),
            pinned_origins: HashSet::new(),
            tag_titles: HashMap::new(),
            last_peer: None,
            premium_override: None,
            last_older_request: None,
        }
    }
}

impl SavedMessagesState {
    pub fn capabilities(&self, self_premium: bool) -> SavedCapabilities {
        SavedCapabilities::from_account(self.premium_override.unwrap_or(self_premium))
    }

    pub fn sync_peer(&mut self, peer: Option<i64>) {
        if self.last_peer != peer {
            self.last_peer = peer;
            self.origins_page = 0;
            self.messages_page = 0;
            self.selected_ids.clear();
            self.last_older_request = None;
        }
    }

    pub fn set_view_mode(&mut self, mode: SavedViewMode) {
        if self.view_mode != mode {
            self.view_mode = mode;
            self.selected_ids.clear();
        }
    }

    pub fn select_origin(&mut self, origin_key: Option<String>) {
        if self.filter.origin_key != origin_key {
            self.filter.origin_key = origin_key;
            self.messages_page = 0;
            self.selected_ids.clear();
        }
    }

    pub fn toggle_tag_filter(
        &mut self,
        tag_id: &str,
        caps: SavedCapabilities,
    ) -> Result<(), SavedTagError> {
        if !caps.can_filter_by_tags() {
            self.filter.tag_id = None;
            return Err(SavedTagError::PremiumRequired);
        }
        if self.filter.tag_id.as_deref() == Some(tag_id) {
            self.filter.tag_id = None;
        } else {
            self.filter.tag_id = Some(tag_id.to_owned());
        }
        self.origins_page = 0;
        self.messages_page = 0;
        self.selected_ids.clear();
        Ok(())
    }

    pub fn clear_filters(&mut self) {
        self.filter.clear_search_and_facets();
        self.origins_page = 0;
        self.messages_page = 0;
        self.selected_ids.clear();
    }

    pub fn clear_all_filters(&mut self) {
        self.filter.clear();
        self.origins_page = 0;
        self.messages_page = 0;
        self.selected_ids.clear();
    }

    pub fn toggle_select_message(&mut self, message_id: i32) {
        if !self.selected_ids.remove(&message_id) {
            self.selected_ids.insert(message_id);
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected_ids.clear();
    }

    pub fn prev_origins_page(&mut self) {
        self.origins_page = self.origins_page.saturating_sub(1);
    }

    pub fn next_origins_page(&mut self, total_pages: usize) {
        if self.origins_page + 1 < total_pages {
            self.origins_page += 1;
        }
    }

    pub fn prev_messages_page(&mut self) {
        self.messages_page = self.messages_page.saturating_sub(1);
    }

    pub fn next_messages_page(&mut self, total_pages: usize) {
        if self.messages_page + 1 < total_pages {
            self.messages_page += 1;
        }
    }

    /// Claims one older-history request for the current filter and cursor.
    /// A page that returns no new rows cannot trigger an automatic retry loop.
    pub fn claim_older_request(&mut self, cursor: i32, has_more: bool, pending: bool) -> bool {
        if !has_more || pending {
            return false;
        }
        let request = (self.filter.clone(), cursor);
        if self.last_older_request.as_ref() == Some(&request) {
            return false;
        }
        self.last_older_request = Some(request);
        true
    }

    pub fn older_request_was_claimed(&self, cursor: i32) -> bool {
        self.last_older_request
            .as_ref()
            .is_some_and(|(filter, requested_cursor)| {
                filter == &self.filter && *requested_cursor == cursor
            })
    }
}

/// Actions emitted by the Saved Messages 2.0 UI for `CacheChat` to execute.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum SavedUiAction {
    OpenInChronological(i32),
    ToggleTag(i32, String, Vec<Reaction>),
    CopyText(String),
    Notify(String),
}

fn format_saved_timestamp(unix_ts: i64) -> String {
    Local
        .timestamp_opt(unix_ts, 0)
        .single()
        .map(|dt| dt.format("%d/%m %H:%M").to_string())
        .unwrap_or_default()
}

fn saved_card_frame(colors: &crate::theme::Palette, is_v2: bool, selected: bool) -> egui::Frame {
    let fill = if selected {
        colors.dialogs_bg_active.gamma_multiply(0.18)
    } else if is_v2 {
        colors.window_bg
    } else {
        colors.filter_input_inactive_bg
    };
    let stroke_color = if selected {
        colors.window_active_text_fg
    } else {
        colors.border
    };
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke_color))
        .corner_radius(CornerRadius::same(if is_v2 { 16 } else { 8 }))
        .inner_margin(Margin::same(10))
}

fn paint_mode_toolbar(
    ui: &mut Ui,
    state: &mut SavedMessagesState,
    colors: &crate::theme::Palette,
    is_v2: bool,
    caps: SavedCapabilities,
    total_saved: usize,
) {
    let bar_frame = egui::Frame::new()
        .fill(colors.window_bg)
        .stroke(Stroke::new(1.0, colors.border))
        .corner_radius(CornerRadius::same(if is_v2 { 18 } else { 0 }))
        .inner_margin(Margin::symmetric(12, 8));

    let outer_margin = if is_v2 {
        Margin::symmetric(12, 6)
    } else {
        Margin::same(0)
    };
    egui::Frame::NONE.outer_margin(outer_margin).show(ui, |ui| {
        bar_frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if ui
                    .selectable_label(
                        state.view_mode == SavedViewMode::ByOrigin,
                        SavedViewMode::ByOrigin.label(),
                    )
                    .clicked()
                {
                    state.set_view_mode(SavedViewMode::ByOrigin);
                }
                if ui
                    .selectable_label(
                        state.view_mode == SavedViewMode::Chronological,
                        SavedViewMode::Chronological.label(),
                    )
                    .clicked()
                {
                    state.set_view_mode(SavedViewMode::Chronological);
                }

                ui.separator();
                ui.label(
                    egui::RichText::new(format!(
                        "{total_saved} {}",
                        if total_saved == 1 {
                            "mensagem salva"
                        } else {
                            "mensagens salvas"
                        }
                    ))
                    .small()
                    .color(colors.window_sub_text_fg),
                );

                if caps.tags_supported {
                    ui.label(
                        egui::RichText::new("Premium · Etiquetas ativas")
                            .small()
                            .color(colors.window_active_text_fg),
                    );
                } else {
                    ui.label(
                        egui::RichText::new("Sem etiquetas (conta padrão)")
                            .small()
                            .color(colors.window_sub_text_fg),
                    );
                }
            });
        });
    });
}

fn paint_search_and_filters(
    ui: &mut Ui,
    state: &mut SavedMessagesState,
    tags: &[SavedTag],
    colors: &crate::theme::Palette,
    is_v2: bool,
    caps: SavedCapabilities,
) -> Option<SavedUiAction> {
    let mut action = None;
    let frame = egui::Frame::new()
        .fill(colors.window_bg)
        .stroke(Stroke::new(1.0, colors.border))
        .corner_radius(CornerRadius::same(if is_v2 { 18 } else { 6 }))
        .inner_margin(Margin::symmetric(12, 8));

    egui::Frame::NONE
        .outer_margin(Margin::symmetric(if is_v2 { 12 } else { 8 }, 4))
        .show(ui, |ui| {
            frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let prev_query = state.filter.query.clone();
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut state.filter.query)
                            .id(ui.make_persistent_id("saved-v2-search"))
                            .hint_text("Buscar em Mensagens Salvas…")
                            .desired_width((ui.available_width() - 120.0).max(140.0)),
                    );
                    if edit.changed() && state.filter.query != prev_query {
                        state.origins_page = 0;
                        state.messages_page = 0;
                        state.clear_selection();
                    }
                    if state.filter.has_non_origin_filters()
                        && ui.button("Limpar filtros").clicked()
                    {
                        state.clear_filters();
                    }
                });

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                    for media in SavedMediaFilter::ALL {
                        let active = state.filter.media == media;
                        if ui.selectable_label(active, media.label()).clicked() && !active {
                            state.filter.media = media;
                            state.origins_page = 0;
                            state.messages_page = 0;
                            state.clear_selection();
                        }
                    }
                });

                ui.add_space(6.0);
                if caps.can_filter_by_tags() {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                        ui.label(
                            egui::RichText::new("Etiquetas oficiais:")
                                .small()
                                .color(colors.window_sub_text_fg),
                        );
                        let all_selected = state.filter.tag_id.is_none();
                        if ui.selectable_label(all_selected, "Todas").clicked() && !all_selected {
                            state.filter.tag_id = None;
                            state.origins_page = 0;
                            state.messages_page = 0;
                            state.clear_selection();
                        }
                        if tags.is_empty() {
                            ui.label(
                                egui::RichText::new("Nenhuma etiqueta aplicada ainda")
                                    .small()
                                    .color(colors.window_sub_text_fg),
                            );
                        } else {
                            for tag in tags {
                                let selected =
                                    state.filter.tag_id.as_deref() == Some(tag.id.as_str());
                                if ui
                                    .selectable_label(selected, tag.display_label())
                                    .clicked()
                                    && let Err(err) = state.toggle_tag_filter(&tag.id, caps)
                                {
                                    action = Some(SavedUiAction::Notify(err.to_string()));
                                }
                            }
                        }
                    });
                } else {
                    ui.label(
                        egui::RichText::new(
                            "Etiquetas oficiais disponíveis no Telegram Premium · exibindo organização por origem e filtros padrão.",
                        )
                        .small()
                        .color(colors.window_sub_text_fg),
                    );
                }
            });
        });
    action
}

fn paint_origins_pane(
    ui: &mut Ui,
    state: &mut SavedMessagesState,
    origins_page: &SavedPage<SavedDialogRow>,
    colors: &crate::theme::Palette,
    is_v2: bool,
    split_mode: bool,
) {
    let header_label = if origins_page.total_items == 0 {
        "Origens (0)".to_owned()
    } else {
        format!("Origens ({})", origins_page.total_items)
    };
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(header_label)
                .strong()
                .color(colors.window_bold_fg),
        );
        if split_mode {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let all_active = state.filter.origin_key.is_none();
                if ui.selectable_label(all_active, "Todas").clicked() {
                    state.select_origin(None);
                }
            });
        }
    });
    ui.add_space(6.0);

    if origins_page.items.is_empty() {
        ui.label(
            egui::RichText::new("Nenhuma origem encontrada para os filtros atuais.")
                .color(colors.window_sub_text_fg),
        );
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt(("saved-v2-origins-list", split_mode))
        .auto_shrink([false, false])
        .max_height((ui.available_height() - 72.0).max(100.0))
        .show(ui, |ui| {
            for dialog in &origins_page.items {
                let selected =
                    state.filter.origin_key.as_deref() == Some(dialog.origin_key.as_str());
                saved_card_frame(colors, is_v2, selected).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let clicked = ui
                        .vertical(|ui| {
                            ui.horizontal(|ui| {
                                let icon_prefix = if dialog.hidden_origin {
                                    "🕵"
                                } else if dialog.origin_key == SELF_ORIGIN_KEY {
                                    "🔖"
                                } else {
                                    "💬"
                                };
                                let title_text = format!("{icon_prefix} {}", dialog.title);
                                let title_resp = ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(title_text)
                                            .strong()
                                            .color(colors.window_fg),
                                    )
                                    .sense(egui::Sense::click()),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} · {}",
                                                dialog.message_count,
                                                format_saved_timestamp(dialog.last_date)
                                            ))
                                            .small()
                                            .color(colors.window_sub_text_fg),
                                        );
                                    },
                                );
                                title_resp.clicked()
                            })
                            .inner
                        })
                        .inner;

                    if dialog.hidden_origin {
                        ui.label(
                            egui::RichText::new(
                                "Remetente ocultou a conta ao encaminhar (sem perfil vinculado)",
                            )
                            .small()
                            .color(colors.window_sub_text_fg),
                        );
                    }
                    let preview_color = if dialog.last_protected {
                        colors.attention_button_fg
                    } else {
                        colors.dialogs_text_fg
                    };
                    let preview_label = if dialog.last_protected {
                        format!("🔒 {PROTECTED_PREVIEW}")
                    } else {
                        dialog.last_preview.clone()
                    };
                    let preview_clicked = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(preview_label)
                                    .small()
                                    .color(preview_color),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .clicked();

                    ui.horizontal(|ui| {
                        if ui.small_button(if selected { "Aberta" } else { "Abrir origem" }).clicked()
                            || clicked
                            || preview_clicked
                        {
                            state.select_origin(Some(dialog.origin_key.clone()));
                        }
                        let pin_label = if dialog.pinned { "Desafixar" } else { "Fixar" };
                        if ui.small_button(pin_label).clicked() {
                            if !state.pinned_origins.remove(&dialog.origin_key) {
                                state.pinned_origins.insert(dialog.origin_key.clone());
                            }
                        }
                    });
                });
                ui.add_space(6.0);
            }
        });

    if origins_page.total_pages > 1 {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(origins_page.has_prev, egui::Button::new("Anterior"))
                .clicked()
            {
                state.prev_origins_page();
            }
            ui.label(
                egui::RichText::new(format!(
                    "Página {} de {}",
                    origins_page.page + 1,
                    origins_page.total_pages
                ))
                .small()
                .color(colors.window_sub_text_fg),
            );
            if ui
                .add_enabled(origins_page.has_next, egui::Button::new("Próxima"))
                .clicked()
            {
                state.next_origins_page(origins_page.total_pages);
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_messages_pane(
    ui: &mut Ui,
    state: &mut SavedMessagesState,
    history: &mut [MessageRow],
    messages_page: &SavedPage<MessageRow>,
    self_peer_id: i64,
    peer_titles: &HashMap<i64, String>,
    colors: &crate::theme::Palette,
    is_v2: bool,
    caps: SavedCapabilities,
    split_mode: bool,
    selected_origin_title: Option<&str>,
    pictures: &mut super::Pictures,
    request: &std::sync::mpsc::Sender<Request>,
) -> Option<SavedUiAction> {
    let mut action = None;

    ui.horizontal_wrapped(|ui| {
        if !split_mode && state.filter.origin_key.is_some() && ui.button("← Voltar às origens").clicked()
        {
            state.select_origin(None);
        }
        let heading = match selected_origin_title {
            Some(title) => format!("Origem: {title}"),
            None => "Todas as mensagens salvas".to_owned(),
        };
        ui.label(
            egui::RichText::new(heading)
                .strong()
                .color(colors.window_bold_fg),
        );
        ui.label(
            egui::RichText::new(format!("({} itens)", messages_page.total_items))
                .small()
                .color(colors.window_sub_text_fg),
        );
    });

    if !state.selected_ids.is_empty() {
        ui.add_space(6.0);
        let selected_rows: Vec<&MessageRow> = history
            .iter()
            .filter(|row| state.selected_ids.contains(&row.id))
            .collect();
        let any_copyable = selected_rows.iter().any(|row| can_copy_or_export(row));
        egui::Frame::new()
            .fill(colors.dialogs_bg_active.gamma_multiply(0.16))
            .stroke(Stroke::new(1.0, colors.window_active_text_fg))
            .corner_radius(CornerRadius::same(if is_v2 { 14 } else { 6 }))
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} selecionada(s)",
                            state.selected_ids.len()
                        ))
                        .strong(),
                    );
                    let copy_btn = ui
                        .add_enabled(any_copyable, egui::Button::new("Copiar"))
                        .on_disabled_hover_text(
                            "Conteúdo protegido não pode ser copiado ou exportado.",
                        );
                    if copy_btn.clicked() {
                        match safe_batch_copy_text(&selected_rows) {
                            Ok(text) if !text.is_empty() => {
                                action = Some(SavedUiAction::CopyText(text));
                            }
                            Ok(_) => {
                                action = Some(SavedUiAction::Notify(
                                    "Nenhum texto copiável na seleção.".into(),
                                ));
                            }
                            Err(err) => {
                                action = Some(SavedUiAction::Notify(err.to_string()));
                            }
                        }
                    }
                    if ui.button("Limpar seleção").clicked() {
                        state.clear_selection();
                    }
                });
            });
    }

    ui.add_space(6.0);

    if messages_page.items.is_empty() {
        saved_card_frame(colors, is_v2, false).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let empty_msg = if history.is_empty() {
                "Nenhuma mensagem salva ainda."
            } else if state.filter.origin_key.is_some() {
                "Nenhuma mensagem nesta origem com os filtros atuais."
            } else {
                "Nenhum resultado para os filtros atuais."
            };
            ui.label(egui::RichText::new(empty_msg).color(colors.window_sub_text_fg));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if state.filter.has_non_origin_filters() && ui.button("Limpar filtros").clicked() {
                    state.clear_filters();
                }
                if state.filter.origin_key.is_some() && ui.button("Ver todas as origens").clicked()
                {
                    state.select_origin(None);
                }
            });
        });
        return action;
    }

    let mut tag_toggle_request: Option<(i32, String)> = None;

    egui::ScrollArea::vertical()
        .id_salt(("saved-v2-messages-list", split_mode))
        .auto_shrink([false, false])
        .max_height((ui.available_height() - 72.0).max(120.0))
        .show(ui, |ui| {
            for row in &messages_page.items {
                let selected = state.selected_ids.contains(&row.id);
                let (origin_key, _peer_id, _kind, origin_title) =
                    origin_of_message(row, self_peer_id, peer_titles);
                let is_hidden = origin_key == HIDDEN_ORIGIN_KEY;

                saved_card_frame(colors, is_v2, selected).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        let mut checked = selected;
                        if ui.checkbox(&mut checked, "").changed() {
                            state.toggle_select_message(row.id);
                        }
                        let origin_badge = if is_hidden {
                            format!("🕵 {HIDDEN_ORIGIN_TITLE}")
                        } else {
                            origin_title.clone()
                        };
                        ui.label(
                            egui::RichText::new(origin_badge)
                                .small()
                                .strong()
                                .color(if is_hidden {
                                    colors.window_sub_text_fg
                                } else {
                                    colors.window_active_text_fg
                                }),
                        );
                        ui.label(
                            egui::RichText::new(format_saved_timestamp(row.date))
                                .small()
                                .color(colors.window_sub_text_fg),
                        );
                        if row.protected {
                            ui.label(
                                egui::RichText::new("🔒 Protegido")
                                    .small()
                                    .color(colors.attention_button_fg),
                            );
                        }
                    });

                    ui.add_space(4.0);
                    if row.protected {
                        ui.label(
                            egui::RichText::new(format!("🔒 {PROTECTED_PREVIEW}"))
                                .italics()
                                .color(colors.window_sub_text_fg),
                        );
                    } else {
                        if super::image_message(row) || matches!(row.kind.as_str(), "gif" | "video") {
                            let width = ui.available_width().clamp(1.0, 300.0);
                            let (rect, response) = ui.allocate_exact_size(
                                vec2(width, width * 0.6), egui::Sense::click(),
                            );
                            if let Some(texture) = super::shared_media_thumbnail(
                                ui, rect, pictures, request, row,
                            ) {
                                let size = texture.size_vec2();
                                let scale = super::viewer_fit_scale(size, rect.size());
                                egui::Image::new(&texture).paint_at(
                                    ui, egui::Rect::from_center_size(rect.center(), size * scale),
                                );
                            } else {
                                ui.painter().rect_filled(rect, 6.0, colors.filter_input_inactive_bg);
                            }
                            if response.clicked() {
                                action = Some(SavedUiAction::OpenInChronological(row.id));
                            }
                        }
                        let body = safe_saved_preview(row);
                        ui.label(egui::RichText::new(body).color(colors.window_fg));
                    }

                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let copy_btn = ui
                            .add_enabled(can_copy_or_export(row), egui::Button::new("Copiar").small())
                            .on_disabled_hover_text(
                                "Conteúdo protegido não pode ser copiado.",
                            );
                        if copy_btn.clicked() {
                            match safe_copy_text(row) {
                                Ok(text) => action = Some(SavedUiAction::CopyText(text)),
                                Err(err) => action = Some(SavedUiAction::Notify(err.to_string())),
                            }
                        }

                        if !can_forward_saved(row) {
                            ui.label(
                                egui::RichText::new("Encaminhamento bloqueado")
                                    .small()
                                    .color(colors.window_sub_text_fg),
                            );
                        }

                        if ui.small_button("Ver na lista cronológica").clicked() {
                            action = Some(SavedUiAction::OpenInChronological(row.id));
                        }

                        if caps.can_manage_tags() {
                            for (emoji, label) in QUICK_OFFICIAL_TAGS {
                                let has_tag = row
                                    .reactions
                                    .iter()
                                    .any(|r| r.mine && r.emoji == emoji);
                                if ui
                                    .selectable_label(has_tag, emoji)
                                    .on_hover_text(format!("Etiqueta oficial: {label}"))
                                    .clicked()
                                {
                                    tag_toggle_request = Some((row.id, emoji.to_owned()));
                                }
                            }
                        }
                    });
                });
                ui.add_space(6.0);
            }
        });

    if let Some((msg_id, tag_emoji)) = tag_toggle_request
        && let Some(target) = history.iter().find(|row| row.id == msg_id)
    {
        if caps.can_manage_tags() {
            action = Some(SavedUiAction::ToggleTag(
                msg_id,
                tag_emoji,
                target.reactions.clone(),
            ));
        } else {
            action = Some(SavedUiAction::Notify(SavedTagError::PremiumRequired.to_string()));
        }
    }

    if messages_page.total_pages > 1 {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(messages_page.has_prev, egui::Button::new("Anterior"))
                .clicked()
            {
                state.prev_messages_page();
            }
            ui.label(
                egui::RichText::new(format!(
                    "Página {} de {} · {} mensagens",
                    messages_page.page + 1,
                    messages_page.total_pages,
                    messages_page.total_items
                ))
                .small()
                .color(colors.window_sub_text_fg),
            );
            if ui
                .add_enabled(messages_page.has_next, egui::Button::new("Próxima"))
                .clicked()
            {
                state.next_messages_page(messages_page.total_pages);
            }
        });
    }

    action
}

/// Pure, self-contained renderer for Saved Messages 2.0 (used by `CacheChat` and headless tests).
///
/// Returns `(consumed_body, optional_action)`. When `consumed_body` is `false`,
/// the caller continues rendering the classic chronological message history.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_saved_messages_2(
    ui: &mut Ui,
    state: &mut SavedMessagesState,
    history: &mut [MessageRow],
    self_peer_id: i64,
    peer_titles: &HashMap<i64, String>,
    self_premium: bool,
    is_v2: bool,
    pictures: &mut super::Pictures,
    request: &std::sync::mpsc::Sender<Request>,
) -> (bool, Option<SavedUiAction>) {
    let theme = crate::theme::current(ui.ctx());
    let colors = theme.colors;
    let caps = state.capabilities(self_premium);
    state.filter.sanitize_for_capabilities(caps);

    paint_mode_toolbar(ui, state, &colors, is_v2, caps, history.len());

    if state.view_mode == SavedViewMode::Chronological {
        return (false, None);
    }

    let tags = extract_official_tags(history, &state.tag_titles, caps);
    let mut action = paint_search_and_filters(ui, state, &tags, &colors, is_v2, caps);

    let origins = group_saved_dialogs(
        history,
        self_peer_id,
        peer_titles,
        &state.pinned_origins,
        &state.filter,
        caps,
    );
    let origins_page = paginate_slice(&origins, state.origins_page, state.origins_page_size);
    state.origins_page = origins_page.page;

    let selected_origin_title = state.filter.origin_key.as_deref().map(|key| {
        origins
            .iter()
            .find(|row| row.origin_key == key)
            .map(|row| row.title.as_str())
            .unwrap_or(if key == HIDDEN_ORIGIN_KEY {
                HIDDEN_ORIGIN_TITLE
            } else {
                "Origem selecionada"
            })
            .to_owned()
    });

    let filtered_messages =
        filter_saved_messages(history, self_peer_id, peer_titles, &state.filter, caps);
    let messages_page = paginate_messages(
        &filtered_messages,
        state.messages_page,
        state.messages_page_size,
    );
    state.messages_page = messages_page.page;

    let split_mode = is_v2 && ui.available_width() >= 680.0;

    egui::Frame::NONE
        .outer_margin(Margin::symmetric(if is_v2 { 12 } else { 8 }, 4))
        .show(ui, |ui| {
            if split_mode {
                let total_w = ui.available_width();
                // `section_card_frame` adds 32 px of horizontal padding to
                // each inner width; account for it so both cards fit in V2.
                let left_w = (total_w * 0.36).clamp(220.0, 320.0) - 32.0;
                let right_w = (total_w - left_w - 76.0).max(208.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let column_height = ui.available_height();
                    ui.allocate_ui_with_layout(
                        vec2(left_w + 32.0, column_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            crate::visual_v2::section_card_frame(&colors, 20).show(ui, |ui| {
                                ui.set_width(left_w);
                                paint_origins_pane(
                                    ui,
                                    state,
                                    &origins_page,
                                    &colors,
                                    is_v2,
                                    true,
                                );
                            });
                        },
                    );
                    ui.allocate_ui_with_layout(
                        vec2(right_w + 32.0, column_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            crate::visual_v2::section_card_frame(&colors, 20).show(ui, |ui| {
                                ui.set_width(right_w);
                                if let Some(next_action) = paint_messages_pane(
                                    ui,
                                    state,
                                    history,
                                    &messages_page,
                                    self_peer_id,
                                    peer_titles,
                                    &colors,
                                    is_v2,
                                    caps,
                                    true,
                                    selected_origin_title.as_deref(),
                                    pictures,
                                    request,
                                ) {
                                    action = Some(next_action);
                                }
                            });
                        },
                    );
                });
            } else if state.filter.origin_key.is_some() || state.filter.has_non_origin_filters() {
                if let Some(next_action) = paint_messages_pane(
                    ui,
                    state,
                    history,
                    &messages_page,
                    self_peer_id,
                    peer_titles,
                    &colors,
                    is_v2,
                    caps,
                    false,
                    selected_origin_title.as_deref(),
                    pictures,
                    request,
                ) {
                    action = Some(next_action);
                }
            } else {
                paint_origins_pane(ui, state, &origins_page, &colors, is_v2, false);
            }
        });

    (true, action)
}

/// Builds a synthetic offline Saved Messages 2.0 dataset exercising:
/// self notes, multiple peers, hidden origin, protected content, official tags,
/// media categories, and multi-page pagination.
pub(super) fn saved_messages_fixture_data() -> (DialogRow, Vec<MessageRow>, HashMap<i64, String>) {
    const SELF_PEER: i64 = 777_001;
    const BASE_TS: i64 = 1_796_400_000;

    let mut peer_titles = HashMap::new();
    peer_titles.insert(1001, "Equipe Engenharia".into());
    peer_titles.insert(1002, "Marina Costa".into());
    peer_titles.insert(-100_3001, "Canal Rust Brasil".into());
    peer_titles.insert(-100_3002, "Releases & Notas".into());
    peer_titles.insert(-100_3003, "Arquitetura UI".into());
    peer_titles.insert(-100_3004, "Segurança".into());
    peer_titles.insert(-100_3005, "Design System".into());

    let make = |id: i32, offset_secs: i64, text: &str| -> MessageRow {
        MessageRow {
            id,
            peer_id: SELF_PEER,
            sender_id: Some(SELF_PEER),
            sender_name: "Você".into(),
            sender_photo: None,
            unread_mention: false,
            media_unread: false,
            sender_rank: String::new(),
            date: BASE_TS - offset_secs,
            text: text.into(),
            kind: "text".into(),
            sticker_emoji: String::new(),
            special_media: None,
            outgoing: true,
            protected: false,
            expires: false,
            edited: false,
            send_state: Default::default(),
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
    };

    let mut rows = Vec::new();

    // Direct self notes
    let mut n1 = make(101, 60, "Lista de compras e tarefas da semana");
    n1.reactions.push(Reaction {
        emoji: "⭐".into(),
        count: 1,
        mine: true,
    });
    rows.push(n1);

    let mut n2 = make(102, 120, "Ideia para paginação rápida de mensagens salvas");
    n2.reactions.push(Reaction {
        emoji: "💡".into(),
        count: 1,
        mine: true,
    });
    rows.push(n2);

    // Known peers with varied media types
    let mut p1 = make(103, 180, "Especificação técnica da release 2.0");
    p1.forward_id = 1001;
    p1.kind = "document".into();
    p1.file_name = "spec-salvas-2.0.pdf".into();
    p1.reactions.push(Reaction {
        emoji: "📌".into(),
        count: 1,
        mine: true,
    });
    rows.push(p1);

    let mut p2 = make(104, 240, "Referência visual do painel V2");
    p2.forward_id = 1002;
    p2.kind = "photo".into();
    p2.reactions.push(Reaction {
        emoji: "⭐".into(),
        count: 1,
        mine: true,
    });
    rows.push(p2);

    // Hidden origin message
    let mut hidden1 = make(105, 300, "Resumo encaminhado de conta com privacidade restrita");
    hidden1.forward_id = 0;
    hidden1.forward_from = "Conta Privada".into();
    rows.push(hidden1);

    // Protected content message (must never expose text/filename!)
    let mut protected = make(106, 360, "SEGREDO-PROTEGIDO-NAO-EXPOR");
    protected.forward_id = -100_3004;
    protected.protected = true;
    protected.file_name = "arquivo-sigiloso.pdf".into();
    rows.push(protected);

    // Additional origins & messages to exercise pagination (> 6 origins, > 8 messages)
    for (idx, (&peer_id, title)) in peer_titles.iter().enumerate() {
        let mut msg = make(
            110 + idx as i32,
            400 + idx as i64 * 90,
            &format!("Atualização importante de {title} #{}", idx + 1),
        );
        msg.forward_id = peer_id;
        if idx % 2 == 0 {
            msg.reactions.push(Reaction {
                emoji: "📌".into(),
                count: 1,
                mine: true,
            });
        }
        rows.push(msg);
    }

    rows.sort_by_key(|row| row.id);

    let dialog = DialogRow {
        id: SELF_PEER,
        kind: "saved".into(),
        title: "Mensagens salvas".into(),
        last_text: rows.last().map(|r| safe_saved_preview(r)).unwrap_or_default(),
        last_date: BASE_TS,
        last_outgoing: true,
        last_id: rows.last().map_or(0, |r| r.id),
        unread: 0,
        read_inbox: Some(rows.last().map_or(0, |r| r.id)),
        details: Default::default(),
        pinned: true,
        archived: false,
        photo_id: None,
        read_outbox: i32::MAX,
        unread_reactions: 0,
        muted: false,
        silent: false,
        contact: false,
        bot: false,
        presence: None,
        can_post: true,
        can_send_text: true,
        can_send_media: true,
        can_send_polls: true,
    };

    (dialog, rows, peer_titles)
}

impl CacheChat {
    pub(super) fn is_saved_messages_open(&self) -> bool {
        self.peer.is_some_and(|peer| {
            self.dialogs
                .iter()
                .any(|dialog| dialog.id == peer && dialog.kind == "saved")
        })
    }

    /// Renders Saved Messages 2.0 when the active chat is Saved Messages (`kind == "saved"`).
    /// Returns `true` when the dedicated 2.0 body replaced the chronological message list.
    pub(super) fn saved_messages_2_surface(&mut self, ui: &mut Ui, is_v2: bool) -> bool {
        if !self.is_saved_messages_open() {
            return false;
        }
        let Some(self_peer_id) = self.peer else {
            return false;
        };
        self.saved_v2.sync_peer(Some(self_peer_id));

        let peer_titles: HashMap<i64, String> = self
            .dialogs
            .iter()
            .map(|dialog| (dialog.id, dialog_title(dialog).to_owned()))
            .collect();

        let searching_older_for_empty_result = self.saved_v2.view_mode == SavedViewMode::ByOrigin
            && filter_saved_messages(
                &self.history,
                self_peer_id,
                &peer_titles,
                &self.saved_v2.filter,
                self.saved_v2.capabilities(self.self_premium),
            )
            .is_empty();

        let (consumed, action) = render_saved_messages_2(
            ui,
            &mut self.saved_v2,
            &mut self.history,
            self_peer_id,
            &peer_titles,
            self.self_premium,
            is_v2,
            &mut self.pictures,
            &self.request,
        );

        let mut request_older = false;
        if consumed && self.saved_v2.view_mode == SavedViewMode::ByOrigin {
            let cursor = self.history.first().map(|row| row.id);
            if searching_older_for_empty_result {
                request_older = cursor.is_some_and(|cursor| {
                    self.saved_v2
                        .claim_older_request(cursor, self.more, self.pending)
                });
                if self.pending || request_older {
                    ui.label("Buscando mensagens anteriores…");
                } else if self.more {
                    ui.label(
                        "A busca pausou porque a página anterior não avançou; filtros preservados.",
                    );
                }
            } else if self.pending {
                ui.label("Carregando mensagens anteriores…");
            } else if self.more {
                let attempted = cursor.is_some_and(|cursor| {
                    self.saved_v2.older_request_was_claimed(cursor)
                });
                if attempted {
                    ui.label("A página anterior não avançou; filtros e seleção foram preservados.");
                } else if ui.button("Carregar mensagens anteriores").clicked() {
                    request_older = cursor.is_some_and(|cursor| {
                        self.saved_v2
                            .claim_older_request(cursor, self.more, self.pending)
                    });
                }
            }
        }
        if request_older && let Some(cursor) = self.history.first().map(|row| row.id) {
            self.page(Some(cursor));
        }

        if let Some(action) = action {
            match action {
                SavedUiAction::OpenInChronological(message_id) => {
                    self.saved_v2.set_view_mode(SavedViewMode::Chronological);
                    self.navigate_to_message(self_peer_id, message_id, ui.ctx());
                }
                SavedUiAction::ToggleTag(message_id, emoji, current) => {
                    if let Err(err) = self.request.send(Request::React {
                        peer: self_peer_id,
                        id: message_id,
                        emoji,
                        current,
                    }) {
                        self.notify(format!("Não foi possível aplicar a etiqueta: {err}"));
                    }
                }
                SavedUiAction::CopyText(text) => {
                    ui.ctx().copy_text(text);
                    self.notify("Texto copiado.");
                }
                SavedUiAction::Notify(msg) => {
                    self.notify(&msg);
                }
            }
        }

        consumed
    }

    /// Loads an offline synthetic Saved Messages 2.0 fixture (Premium or standard fallback).
    pub fn open_saved_messages_fixture(&mut self, premium: bool) {
        let (saved_dialog, history, peer_titles) = saved_messages_fixture_data();
        let peer_id = saved_dialog.id;
        let mut dialogs = vec![saved_dialog];
        for (id, title) in peer_titles {
            dialogs.push(DialogRow {
                id,
                kind: if id < 0 { "channel".into() } else { "user".into() },
                title,
                last_text: String::new(),
                last_date: 0,
                last_outgoing: false,
                last_id: 0,
                unread: 0,
                read_inbox: Some(0),
                details: Default::default(),
                pinned: false,
                archived: false,
                photo_id: None,
                read_outbox: 0,
                unread_reactions: 0,
                muted: false,
                silent: false,
                contact: false,
                bot: false,
                presence: None,
                can_post: true,
                can_send_text: true,
                can_send_media: true,
                can_send_polls: true,
            });
        }
        self.peer = Some(peer_id);
        self.dialogs = dialogs;
        self.history = history;
        self.pinned = Pinned::default();
        self.history_established = true;
        self.history_latest_id = self.history.last().map(|row| row.id);
        self.self_premium = premium;
        self.saved_v2 = SavedMessagesState { view_mode: SavedViewMode::ByOrigin, ..Default::default() };
        self.saved_v2.tag_titles.insert("⭐".into(), "Favoritos".into());
        self.saved_v2.tag_titles.insert("📌".into(), "Importante".into());
        self.saved_v2.tag_titles.insert("💡".into(), "Ideias".into());
        self.saved_v2.sync_peer(Some(peer_id));
        self.filter();
        self.more = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Rect, pos2};

    fn run_saved_frame(
        ctx: &egui::Context,
        width: f32,
        state: &mut SavedMessagesState,
        history: &mut [MessageRow],
        self_peer_id: i64,
        peer_titles: &HashMap<i64, String>,
        premium: bool,
        is_v2: bool,
    ) -> (bool, Option<SavedUiAction>, Vec<String>) {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 820.0));
        let mut consumed = false;
        let mut action = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let (c, a) = render_saved_messages_2(
                    ui,
                    state,
                    history,
                    self_peer_id,
                    peer_titles,
                    premium,
                    is_v2,
                    &mut super::super::Pictures::new(),
                    &std::sync::mpsc::channel().0,
                );
                consumed = c;
                action = a;
            },
        );
        output.textures_delta.clear();
        let texts = output
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        (consumed, action, texts)
    }

    #[test]
    fn saved_v2_default_timeline_and_origin_photo_loading() {
        let ctx = egui::Context::default();
        crate::theme::set_visual_v2(&ctx, true);
        let (dialog, mut history, titles) = saved_messages_fixture_data();
        history.truncate(1);
        history[0].kind = "photo".into();
        let key = (dialog.id, history[0].id);
        let mut state = SavedMessagesState::default();
        let mut pictures = super::super::Pictures::new();
        let (tx, rx) = std::sync::mpsc::channel();
        for step in 0..4 {
            if step == 1 {
                state.set_view_mode(SavedViewMode::ByOrigin);
                history[0].protected = true;
            } else if step == 2 {
                history[0].protected = false;
            } else if step == 3 {
                pictures.finish(&ctx, key, Some(egui::ColorImage::filled([80, 40], egui::Color32::RED)));
            }
            let mut output = ctx.run_ui(egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(970.0, 600.0))),
                ..Default::default()
            }, |ui| {
                let (consumed, _) = render_saved_messages_2(
                    ui, &mut state, &mut history, dialog.id, &titles, false, true, &mut pictures, &tx,
                );
                assert_eq!(consumed, step != 0);
            });
            if step == 2 {
                assert!(matches!(rx.try_recv(), Ok(Request::Image { key: k, original: true }) if k == key));
            }
            assert!(rx.try_recv().is_err());
            if step == 3 {
                let id = pictures.cached(key).unwrap().id();
                assert!(output.shapes.iter().any(|shape| shape.shape.texture_id() == id));
            }
            output.textures_delta.clear();
        }
    }

    #[test]
    fn saved_v2_selection_origin_navigation_and_chronological_preservation() {
        let ctx = egui::Context::default();
        crate::theme::set_visual_v2(&ctx, true);
        let (dialog, mut history, peer_titles) = saved_messages_fixture_data();
        let mut state = SavedMessagesState { view_mode: SavedViewMode::ByOrigin, ..Default::default() };
        state.tag_titles.insert("⭐".into(), "Favoritos".into());

        // V2 wide layout renders dedicated split view with origins and messages.
        let (consumed, _, texts) = run_saved_frame(
            &ctx,
            1024.0,
            &mut state,
            &mut history,
            dialog.id,
            &peer_titles,
            true,
            true,
        );
        assert!(consumed);
        assert!(texts.iter().any(|t| t == "Por origem"));
        assert!(texts.iter().any(|t| t == "Lista cronológica"));
        assert!(texts.iter().any(|t| t.contains("Origem oculta")));

        // Selecting an origin filters messages and resets message pagination.
        state.messages_page = 2;
        state.select_origin(Some("peer:1001".into()));
        assert_eq!(state.messages_page, 0);
        assert_eq!(state.filter.origin_key.as_deref(), Some("peer:1001"));

        // Selecting messages tracks selection ids cleanly.
        state.toggle_select_message(103);
        assert!(state.selected_ids.contains(&103));
        state.toggle_select_message(103);
        assert!(!state.selected_ids.contains(&103));

        // Switching to Chronological mode preserves direct access to the chronological list.
        state.set_view_mode(SavedViewMode::Chronological);
        let (consumed_chrono, _, texts_chrono) = run_saved_frame(
            &ctx,
            1024.0,
            &mut state,
            &mut history,
            dialog.id,
            &peer_titles,
            true,
            true,
        );
        assert!(
            !consumed_chrono,
            "Chronological mode must hand off body rendering to the chronological message list"
        );
        assert!(texts_chrono.iter().any(|t| t == "Lista cronológica"));
    }

    #[test]
    fn saved_v2_pagination_controls_and_bounds() {
        let ctx = egui::Context::default();
        let (dialog, mut history, peer_titles) = saved_messages_fixture_data();
        let mut state = SavedMessagesState {
            view_mode: SavedViewMode::ByOrigin,
            origins_page_size: 3,
            messages_page_size: 4,
            ..Default::default()
        };

        let (_, _, texts_p0) = run_saved_frame(
            &ctx,
            1024.0,
            &mut state,
            &mut history,
            dialog.id,
            &peer_titles,
            true,
            true,
        );
        assert!(
            texts_p0.iter().any(|t| t.contains("Página 1 de")),
            "{texts_p0:?}"
        );

        // Advance and clamp origins page.
        state.next_origins_page(3);
        assert_eq!(state.origins_page, 1);
        state.prev_origins_page();
        assert_eq!(state.origins_page, 0);
        state.prev_origins_page();
        assert_eq!(state.origins_page, 0);

        // Advance messages page and verify clamping when out of range.
        state.messages_page = 99;
        let _ = run_saved_frame(
            &ctx,
            1024.0,
            &mut state,
            &mut history,
            dialog.id,
            &peer_titles,
            true,
            true,
        );
        assert!(state.messages_page < 99);
    }

    #[test]
    fn saved_v2_older_search_claims_each_filter_cursor_once() {
        let mut state = SavedMessagesState { view_mode: SavedViewMode::ByOrigin, ..Default::default() };
        state.selected_ids.insert(7);
        assert!(state.claim_older_request(200, true, false));
        assert!(!state.claim_older_request(200, true, false));
        assert!(!state.claim_older_request(200, true, true));

        // A newly loaded page advances the cursor and permits exactly one more
        // request; a filter change also starts a distinct bounded search.
        assert!(state.claim_older_request(120, true, false));
        state.filter.query = "termo antigo".into();
        assert!(state.claim_older_request(120, true, false));
        assert_eq!(state.filter.query, "termo antigo");
        assert!(state.selected_ids.contains(&7));

        state.sync_peer(Some(77));
        state.sync_peer(Some(78));
        assert!(state.claim_older_request(120, true, false));
        assert!(!state.claim_older_request(120, false, false));
    }

    #[test]
    fn saved_v2_permissions_premium_fallback_and_protected_content() {
        let ctx = egui::Context::default();
        let (dialog, mut history, peer_titles) = saved_messages_fixture_data();

        // Non-Premium account: official tags are blocked and fallback message is shown.
        let mut free_state = SavedMessagesState { view_mode: SavedViewMode::ByOrigin, ..Default::default() };
        free_state.filter.tag_id = Some("⭐".into());
        let free_caps = free_state.capabilities(false);
        assert_eq!(
            free_state.toggle_tag_filter("⭐", free_caps),
            Err(SavedTagError::PremiumRequired)
        );
        let (_, _, free_texts) = run_saved_frame(
            &ctx,
            1024.0,
            &mut free_state,
            &mut history,
            dialog.id,
            &peer_titles,
            false,
            true,
        );
        assert_eq!(free_state.filter.tag_id, None);
        assert!(
            free_texts
                .iter()
                .any(|t| t.contains("Etiquetas oficiais disponíveis no Telegram Premium"))
        );

        // Protected content must NEVER appear in rendered UI shapes!
        assert!(
            !free_texts
                .iter()
                .any(|t| t.contains("SEGREDO-PROTEGIDO-NAO-EXPOR")),
            "Protected message body leaked into UI shapes!"
        );
        assert!(
            !free_texts.iter().any(|t| t.contains("arquivo-sigiloso.pdf")),
            "Protected message file name leaked into UI shapes!"
        );
        assert!(
            free_texts.iter().any(|t| t.contains(PROTECTED_PREVIEW)),
            "Protected placeholder should be shown: {free_texts:?}"
        );

        // Premium account sees official tags and can filter by them.
        let mut premium_state = SavedMessagesState { view_mode: SavedViewMode::ByOrigin, ..Default::default() };
        premium_state.tag_titles.insert("⭐".into(), "Favoritos".into());
        let premium_caps = premium_state.capabilities(true);
        assert!(premium_state.toggle_tag_filter("⭐", premium_caps).is_ok());
        assert_eq!(premium_state.filter.tag_id.as_deref(), Some("⭐"));
        let (_, _, premium_texts) = run_saved_frame(
            &ctx,
            1024.0,
            &mut premium_state,
            &mut history,
            dialog.id,
            &peer_titles,
            true,
            true,
        );
        assert!(premium_texts.iter().any(|t| t.contains("⭐ Favoritos")));
    }

    #[test]
    fn saved_v2_hidden_origin_and_empty_results() {
        let ctx = egui::Context::default();
        let (dialog, mut history, peer_titles) = saved_messages_fixture_data();
        let mut state = SavedMessagesState { view_mode: SavedViewMode::ByOrigin, ..Default::default() };

        // Filter to hidden origin.
        state.select_origin(Some(HIDDEN_ORIGIN_KEY.into()));
        let (_, _, hidden_texts) = run_saved_frame(
            &ctx,
            1024.0,
            &mut state,
            &mut history,
            dialog.id,
            &peer_titles,
            true,
            true,
        );
        assert_eq!(state.filter.origin_key.as_deref(), Some(HIDDEN_ORIGIN_KEY));
        assert!(
            hidden_texts
                .iter()
                .any(|t| t.contains("Origem: Origem oculta")),
            "{hidden_texts:?}"
        );

        // Query yielding empty results shows pt-BR empty state.
        state.filter.query = "termo-absolutamente-inexistente".into();
        let (_, _, empty_texts) = run_saved_frame(
            &ctx,
            1024.0,
            &mut state,
            &mut history,
            dialog.id,
            &peer_titles,
            true,
            true,
        );
        assert!(
            empty_texts
                .iter()
                .any(|t| t.contains("Nenhuma mensagem nesta origem com os filtros atuais."))
        );
    }
}

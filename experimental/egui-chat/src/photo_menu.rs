use std::collections::HashMap;

use eframe::egui::{
    self, Align2, Frame, Rect, Response, Sense, Stroke, TextureHandle, Ui, pos2, vec2,
};

use crate::appearance;
use crate::icons::{self, Icon};
use crate::theme::{self, PhotoMenuStyle};
use crate::visual_v2::WebV2Metrics;

pub enum Action {
    /// A refused text: send it again, or drop it. Neither has a message id.
    Retry,
    Discard,
    Reply,
    Edit,
    Pin,
    Save,
    CopyImage,
    CopyLink,
    OpenUrl,
    CopyUrl,
    Forward,
    Report,
    Select,
    /// Select every loaded message from the current selection's start up to
    /// this one (tdesktop's "select messages up to here").
    SelectUntil,
    CopyText,
    /// Copy the text with its typing-shortcut markers rebuilt, so pasting it
    /// back into the composer keeps the formatting.
    CopyFormatted,
    /// tdesktop's "Translate": messages.translateText into the UI language.
    Translate,
    /// Delete only for this account.
    Delete,
    /// Delete for everyone (own messages outside channels).
    DeleteEveryone,
    React(String),
    /// A "Seen by" reader was clicked: open their chat (dialog ID).
    OpenSeen(i64),
}

/// A group item (like tdesktop's "Copy") that opens a small secondary menu.
#[derive(Clone, Copy, PartialEq)]
enum Group {
    Copy,
    Delete,
    Seen,
}

pub struct Options<'a> {
    /// A text the server refused: retry and discard.
    pub failed_text: bool,
    pub reply: bool,
    pub edit: bool,
    pub pin: bool,
    /// The message is pinned: the pin item becomes "Desafixar".
    pub pinned: bool,
    pub export: bool,
    pub copy_image: bool,
    pub link: bool,
    pub open_url: bool,
    pub copy_url: bool,
    pub forward: bool,
    pub report: bool,
    pub select: bool,
    pub copy_text: bool,
    pub copy_label: &'a str,
    /// A formatting-aware copy makes sense (the text carries markers the
    /// composer's shortcuts round-trip).
    pub copy_formatted: bool,
    pub translate: bool,
    /// Delete for this account is allowed.
    pub delete: bool,
    /// Delete for everyone is allowed (own messages outside channels).
    pub delete_everyone: bool,
    /// Previews open with the reaction grid expanded, so screenshots show
    /// the full picker instead of the quick row alone.
    pub expand_reactions: bool,
    pub reactions: &'a [String],
    pub mine: &'a [rustgram_core::store::chats::Reaction],
    /// Web A's "Seen by" row (own messages in small groups).
    pub seen: Option<Seen<'a>>,
}

/// Readers of an own message; `None` while the list is loading.
pub struct Seen<'a> {
    pub readers: Option<&'a [rustgram_core::store::chats::ReactionPeer]>,
    pub avatars: &'a HashMap<(i64, i64), Option<TextureHandle>>,
}

/// Telegram's defaults for `chat_read_mark_size_threshold` / `_expire_period`.
const SEEN_MAX_MEMBERS: usize = 100;
const SEEN_MAX_AGE_SECS: i64 = 7 * 24 * 3600;

/// Whether the "Seen by" row applies: own message in a basic group or
/// supergroup (not a channel, not 1:1) of at most 100 members (unknown size
/// passes; the server refuses big groups) and newer than 7 days.
pub fn seen_eligible(outgoing: bool, group: bool, members: Option<usize>, age_secs: i64) -> bool {
    outgoing && group && members.is_none_or(|n| n <= SEEN_MAX_MEMBERS) && age_secs <= SEEN_MAX_AGE_SECS
}

pub fn seen_label(count: usize) -> String {
    match count {
        0 => "Ninguém viu".to_owned(),
        1 => "1 visualizou".to_owned(),
        n => format!("{n} visualizaram"),
    }
}

/// "hoje às 14:05", "ontem às 20:15" or "dd/mm às HH:MM".
pub fn seen_when(read: chrono::NaiveDateTime, now: chrono::NaiveDateTime) -> String {
    let day = match (now.date() - read.date()).num_days() {
        0 => "hoje".to_owned(),
        1 => "ontem".to_owned(),
        _ => read.format("%d/%m").to_string(),
    };
    format!("{day} às {}", read.format("%H:%M"))
}


pub fn popup_frame(ctx: &egui::Context) -> Frame {
    let style = theme::current(ctx).photo_menu;
    let frame = Frame::popup(&ctx.global_style())
        .fill(style.background)
        .inner_margin(egui::Margin::same(style.padding))
        .corner_radius(style.corner_radius)
        .stroke(Stroke::new(1.0, style.border));
    if theme::is_visual_v2(ctx) {
        frame.shadow(egui::Shadow {
            offset: [0, 4],
            blur: 16,
            spread: 0,
            color: egui::Color32::from_black_alpha(72),
        })
    } else {
        frame
    }
}

fn menu_frame(ctx: &egui::Context) -> Frame {
    if theme::is_visual_v2(ctx) {
        popup_frame(ctx).fill(egui::Color32::TRANSPARENT)
    } else {
        popup_frame(ctx)
    }
}

// Reserve a paint slot below all rows, including popups that return early.
fn menu_contents<R>(draw: impl FnOnce(&mut Ui) -> R) -> impl FnOnce(&mut Ui) -> R {
    move |ui| {
        if !theme::is_visual_v2(ui.ctx()) {
            return draw(ui);
        }
        let slot = ui.painter().add(egui::Shape::Noop);
        let result = draw(ui);
        let style = theme::current(ui.ctx()).photo_menu;
        let rect = ui.min_rect().expand(f32::from(style.padding));
        let radius = f32::from(style.corner_radius) - 1.0;
        let layers = crate::visual_v2::menu_glass_shapes(ui.ctx(), rect, radius);
        ui.painter().set(slot, egui::Shape::Vec(layers));
        result
    }
}

pub fn show(response: &Response, options: Options<'_>, force_open: bool) -> Option<Action> {
    let theme = theme::current(&response.ctx);
    let mut style = theme.photo_menu;
    let v2 = theme::is_visual_v2(&response.ctx);
    let popup_id = egui::Popup::default_response_id(response);
    let expanded_id = response.id.with("expanded_reactions");
    let open_group_id = response.id.with("open_group");
    if response.secondary_clicked() {
        response.ctx.data_mut(|data| {
            data.remove::<bool>(expanded_id);
            data.remove::<Group>(open_group_id);
        });
    }
    let popup = egui::Popup::context_menu(response);
    let popup = if force_open {
        // V2 previews open with the copy submenu expanded. The reaction-picker
        // preview expands its grid instead; V1 has direct copy rows. A one-shot
        // marker keeps later frames from reopening a seeded submenu.
        let seeded_id = response.id.with("preview_seeded");
        response.ctx.data_mut(|data| {
            if data.get_temp::<bool>(seeded_id).is_none() {
                data.insert_temp(seeded_id, true);
                if options.expand_reactions {
                    data.insert_temp(expanded_id, true);
                } else if v2 {
                    data.insert_temp(open_group_id, Group::Copy);
                }
            }
        });
        popup.open(true).anchor(response)
    } else {
        popup
    };
    if !v2 {
        style.width = style.compact_width;
    }
    // The V1 menu opens from the context-click corner. Remember that point
    // independently of egui's PointerFixed anchor, which keeps the popup's
    // final position stable after the pointer moves.
    let reveal_anchor_id = response.id.with("message-menu-reveal-anchor");
    if !v2 && response.secondary_clicked()
        && let Some(anchor) = response
            .ctx
            .pointer_interact_pos()
            .or_else(|| response.ctx.pointer_hover_pos())
    {
        response
            .ctx
            .data_mut(|data| data.insert_temp(reveal_anchor_id, anchor));
    }
    let reveal_anchor = (!v2)
        .then(|| {
            response
                .ctx
                .data(|data| data.get_temp::<egui::Pos2>(reveal_anchor_id))
        })
        .flatten();
    let popup = if v2 || force_open {
        popup
    } else {
        let popup = if let Some(anchor) = reveal_anchor {
            popup.anchor(anchor)
        } else {
            popup
        };
        popup
            .align(egui::RectAlign::BOTTOM_START)
            .align_alternatives(&[
                egui::RectAlign::BOTTOM_END,
                egui::RectAlign::TOP_START,
                egui::RectAlign::TOP_END,
                egui::RectAlign::RIGHT_START,
                egui::RectAlign::LEFT_START,
                egui::RectAlign::RIGHT_END,
                egui::RectAlign::LEFT_END,
            ])
            .gap(3.0)
    };
    // Popup content already has egui's short fade. We clip the V1 content and
    // frame from the pointer corner; V2 keeps its existing rendering path.
    let opening = !v2
        && (force_open
            || response.secondary_clicked()
            || egui::Popup::is_id_open(&response.ctx, popup_id));
    let reveal = if v2 || force_open {
        1.0
    } else {
        crate::motion::menu_progress(
            &response.ctx,
            popup_id.with("message-menu-reveal"),
            opening,
        )
    };
    let reveal_frame = if !v2 && opening && reveal < 1.0 {
        reveal_anchor
            .and_then(|anchor| popup.get_popup_rect().map(|rect| (rect, anchor)))
            .map(|(rect, anchor)| (rect, directional_reveal_rect(rect, anchor, reveal)))
    } else {
        None
    };
    let reveal_clip = reveal_frame.map(|(_, clip)| clip);
    // The reaction bar is a sibling popup. Its clicks belong to this menu,
    // including the toggle which changes the bar's bounds on release.
    let reaction_pill_id = response.id.with(if v2 {
        "v2-reactions-pill"
    } else {
        "v1-reactions-pill"
    });
    let in_reactions = !options.reactions.is_empty()
        && response.ctx.pointer_interact_pos()
            .and_then(|pos| response.ctx.layer_id_at(pos))
            .is_some_and(|layer| layer.id == reaction_pill_id);
    let menu_popup = popup
        .width(style.width)
        .close_behavior(if in_reactions {
            egui::PopupCloseBehavior::IgnoreClicks
        } else {
            egui::PopupCloseBehavior::CloseOnClickOutside
        })
        .frame(if v2 || reveal_clip.is_none() {
            menu_frame(&response.ctx)
        } else {
            // The V1 frame is painted inside the same animated clip as its
            // rows, avoiding a shadow or border flashing in ahead of content.
            popup_frame(&response.ctx)
                .fill(egui::Color32::TRANSPARENT)
                .stroke(Stroke::new(1.0, egui::Color32::TRANSPARENT))
                .shadow(egui::Shadow::NONE)
        })
        .show(menu_contents(|ui| {
            ui.set_min_width(style.width - 2.0 * f32::from(style.padding));
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            begin_rows(ui);
            let frame_shape = if let (false, Some(clip)) = (v2, reveal_clip) {
                ui.set_clip_rect(ui.clip_rect().intersect(clip));
                Some(
                    ui.painter()
                        .with_clip_rect(clip)
                        .add(egui::Shape::Noop),
                )
            } else {
                None
            };
            let mut action = None;
            if options.failed_text {
                if item(ui, "Tentar novamente", Icon::Refresh, false, style) {
                    action = Some(Action::Retry);
                } else if item(ui, "Descartar", Icon::Delete, true, style) {
                    action = Some(Action::Discard);
                }
            }
            if options.reply && action.is_none() {
                action = item(ui, "Responder", Icon::Reply, false, style)
                    .then_some(Action::Reply);
            }
            if options.edit && action.is_none() {
                action = item(ui, "Editar", Icon::Edit, false, style).then_some(Action::Edit);
            }
            if options.pin && action.is_none() {
                // Like tdesktop, the item reflects the pinned state and the
                // action toggles it.
                let (label, icon) = if options.pinned {
                    ("Desafixar", Icon::Unpin)
                } else {
                    ("Fixar", Icon::Pin)
                };
                action = item(ui, label, icon, false, style).then_some(Action::Pin);
            }
            if options.export && action.is_none() {
                action = item(ui, "Salvar como…", Icon::Save, false, style)
                    .then_some(Action::Save);
            }
            if action.is_none() {
                action = if v2 {
                    copy_items(ui, response.id, &options, style)
                } else {
                    copy_items_v1(ui, response.id, &options, style)
                };
            }
            if options.translate && action.is_none() {
                action = item(ui, "Traduzir", Icon::Info, false, style)
                    .then_some(Action::Translate);
            }
            if options.open_url && action.is_none() {
                action = item(ui, "Abrir link", Icon::Link, false, style)
                    .then_some(Action::OpenUrl);
            }
            if options.copy_url && action.is_none() {
                action = item(ui, "Copiar endereço do link", Icon::Copy, false, style)
                    .then_some(Action::CopyUrl);
            }
            if options.forward && action.is_none() {
                action = item(ui, "Encaminhar…", Icon::Forward, false, style)
                    .then_some(Action::Forward);
            }
            // tdesktop's AddMessageActions: Report, Select, then Delete last
            // (attention-coloured), in both layouts.
            if options.report && action.is_none() {
                action = item(ui, "Denunciar…", Icon::Report, false, style)
                    .then_some(Action::Report);
            }
            if options.select && action.is_none() {
                action = item(ui, "Selecionar", Icon::Select, false, style)
                    .then_some(Action::Select);
            }
            if options.select && action.is_none() {
                action = item(ui, "Selecionar até aqui", Icon::Select, false, style)
                    .then_some(Action::SelectUntil);
            }
            if action.is_none() {
                action = delete_items(ui, response.id, &options, style);
            }
            if action.is_none()
                && let Some(seen) = &options.seen
            {
                if v2 {
                    ui.separator();
                } else {
                    let (divider, _) = ui.allocate_exact_size(
                        vec2(ui.available_width(), 10.0),
                        Sense::hover(),
                    );
                    ui.painter().rect_filled(
                        Rect::from_center_size(divider.center(), vec2(divider.width(), 6.0)),
                        0.0,
                        style.hover,
                    );
                }
                action = seen_items(ui, response.id, seen, style);
            }
            if let (Some(frame_shape), Some((menu_rect, _))) = (frame_shape, reveal_frame)
                && reveal > 0.0
            {
                let frame = popup_frame(&response.ctx).multiply_with_opacity(reveal);
                let content_rect = menu_rect.shrink(f32::from(style.padding) + 1.0);
                ui.painter().set(frame_shape, frame.paint(content_rect));
            }
            menu_keys(ui, open_group_id, false);
            action
        }));

    if let Some(menu_inner) = menu_popup {
        let menu_rect = menu_inner.response.rect;
        let menu_layer = menu_inner.response.layer_id;
        let mut action = menu_inner.inner;
        if action.is_none() && !options.reactions.is_empty() {
            let reaction = if v2 {
                v2_reactions_pill(
                    &response.ctx,
                    response.id,
                    expanded_id,
                    menu_rect,
                    menu_layer,
                    options.reactions,
                    options.mine,
                    style,
                )
            } else {
                v1_reactions_pill(
                    &response.ctx,
                    response.id,
                    expanded_id,
                    menu_rect,
                    menu_layer,
                    options.reactions,
                    options.mine,
                    style,
                    reveal,
                )
            };
            if let Some(reaction) = reaction {
                egui::Popup::close_all(&response.ctx);
                action = Some(Action::React(reaction));
            }
        }
        action
    } else {
        None
    }
}

/// Clip a menu from the corner nearest the original context-click point.
/// The same rectangle is applied to the frame and its contents, so the reveal
/// does not leave an invisible strip that can receive a click.
pub(crate) fn directional_reveal_rect(menu: Rect, anchor: egui::Pos2, progress: f32) -> Rect {
    let progress = progress.clamp(0.0, 1.0);
    let from_left = anchor.x <= menu.center().x;
    let from_top = anchor.y <= menu.center().y;
    let width = menu.width() * progress;
    let height = menu.height() * progress;
    let x = if from_left {
        menu.left()..=menu.left() + width
    } else {
        menu.right() - width..=menu.right()
    };
    let y = if from_top {
        menu.top()..=menu.top() + height
    } else {
        menu.bottom() - height..=menu.bottom()
    };
    Rect::from_min_max(pos2(*x.start(), *y.start()), pos2(*x.end(), *y.end()))
}

/// V2 copy actions as a flat item (one target) or a "Copiar" group opening a
/// small secondary menu (tdesktop's copy submenu).
fn copy_items(
    ui: &mut Ui,
    response_id: egui::Id,
    options: &Options<'_>,
    style: PhotoMenuStyle,
) -> Option<Action> {
    let mut targets = Vec::new();
    if options.copy_text {
        targets.push((options.copy_label, Icon::Copy, false, Action::CopyText));
    }
    if options.copy_formatted {
        targets.push((
            "Copiar com formatação",
            Icon::Copy,
            false,
            Action::CopyFormatted,
        ));
    }
    if options.copy_image {
        targets.push(("Copiar imagem", Icon::Copy, false, Action::CopyImage));
    }
    if options.link {
        targets.push((
            "Copiar link da mensagem",
            Icon::Link,
            false,
            Action::CopyLink,
        ));
    }
    if targets.len() > 1 {
        return match open_group(ui, response_id, Group::Copy, group_label(Group::Copy), style) {
            Some(rect) => submenu(ui, response_id, Group::Copy, rect, style, targets),
            None => None,
        };
    }
    match targets.pop() {
        Some((label, icon, danger, action)) => {
            item(ui, label, icon, danger, style).then_some(action)
        }
        None => None,
    }
}

/// V1 keeps the two commonly used copies in the main list. Less common
/// variants stay available below a secondary group so media and formatted
/// messages retain their existing copy actions without widening the menu.
fn copy_items_v1(
    ui: &mut Ui,
    response_id: egui::Id,
    options: &Options<'_>,
    style: PhotoMenuStyle,
) -> Option<Action> {
    if options.copy_text && item(ui, options.copy_label, Icon::Copy, false, style) {
        return Some(Action::CopyText);
    }
    if options.link && item(ui, "Copiar link da mensagem", Icon::Link, false, style) {
        return Some(Action::CopyLink);
    }

    let mut extras = Vec::new();
    if options.copy_formatted {
        extras.push((
            "Copiar com formatação",
            Icon::Copy,
            false,
            Action::CopyFormatted,
        ));
    }
    if options.copy_image {
        extras.push(("Copiar imagem", Icon::Copy, false, Action::CopyImage));
    }
    match extras.len() {
        0 => None,
        1 => {
            let (label, icon, danger, action) = extras.pop().expect("one extra copy action");
            item(ui, label, icon, danger, style).then_some(action)
        }
        _ => match open_group(
            ui,
            response_id,
            Group::Copy,
            "Mais opções de cópia",
            style,
        ) {
            Some(rect) => submenu(ui, response_id, Group::Copy, rect, style, extras),
            None => None,
        },
    }
}

/// Web A's "Seen by": status icon, count and up to three overlapping reader
/// avatars; opens the reader list (avatar, name, read time).
fn seen_items(ui: &mut Ui, response_id: egui::Id, seen: &Seen<'_>, style: PhotoMenuStyle) -> Option<Action> {
    let label = seen.readers.map_or_else(|| "…".to_owned(), |r| seen_label(r.len()));
    let rect = open_group(ui, response_id, Group::Seen, &label, style);
    // The row was just allocated; its rect is the last widget's.
    let row = ui.min_rect();
    let row = Rect::from_min_max(pos2(row.left(), row.bottom() - style.row_height), row.max);
    let avatar_right_inset = if theme::is_visual_v2(ui.ctx()) {
        34.0
    } else {
        24.0
    };
    let avatar_spacing = if theme::is_visual_v2(ui.ctx()) {
        10.0
    } else {
        14.0
    };
    for (i, reader) in seen.readers.unwrap_or_default().iter().take(3).enumerate() {
        let center = pos2(
            row.right() - avatar_right_inset - avatar_spacing * i as f32,
            row.center().y,
        );
        let texture = reader
            .photo_id
            .parse::<i64>()
            .ok()
            .and_then(|photo| seen.avatars.get(&(reader.peer_id, photo)).cloned().flatten());
        reader_avatar(ui, center, 11.0, reader, texture.as_ref());
    }
    let rect = rect?;
    let state_id = response_id.with("open_group");
    let popup = egui::Popup::new(response_id.with("seen-submenu"), ui.ctx().clone(), rect, ui.layer_id())
        .open(true)
        .kind(egui::PopupKind::Menu)
        .align(egui::RectAlign::RIGHT_START)
        .align_alternatives(&[
            egui::RectAlign::LEFT_START,
            egui::RectAlign::LEFT_END,
            egui::RectAlign::RIGHT_END,
            egui::RectAlign::BOTTOM_START,
        ])
        .gap(4.0)
        .width(style.width)
        .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
        .frame(menu_frame(ui.ctx()))
        .show(menu_contents(|ui| {
            ui.set_min_width(style.width - 2.0 * f32::from(style.padding));
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                close_submenu(ui, state_id);
                return None;
            }
            let Some(readers) = seen.readers else {
                ui.spinner();
                return None;
            };
            let now = chrono::Local::now().naive_local();
            let mut picked = None;
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for reader in readers {
                    let (row, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
                    if response.hovered() {
                        ui.painter().rect_filled(row, style.row_radius, style.hover);
                    }
                    let texture = reader
                        .photo_id
                        .parse::<i64>()
                        .ok()
                        .and_then(|photo| seen.avatars.get(&(reader.peer_id, photo)).cloned().flatten());
                    reader_avatar(ui, pos2(row.left() + 22.0, row.center().y), 16.0, reader, texture.as_ref());
                    let font = appearance::themed_font(ui.ctx(), appearance::STYLE_MENU);
                    let name = if reader.name.is_empty() { "Usuário" } else { reader.name.as_str() };
                    ui.painter().text(pos2(row.left() + 46.0, row.center().y - 8.0), Align2::LEFT_CENTER, name, font.clone(), style.text);
                    let when = chrono::DateTime::from_timestamp(reader.date, 0)
                        .map(|d| seen_when(d.with_timezone(&chrono::Local).naive_local(), now))
                        .unwrap_or_default();
                    ui.painter().text(pos2(row.left() + 46.0, row.center().y + 9.0), Align2::LEFT_CENTER, when, font, style.muted);
                    if response.clicked() {
                        picked = Some(Action::OpenSeen(reader.peer_id));
                    }
                }
            });
            picked
        }));
    if let Some(menu) = &popup {
        dismiss_departed_group(ui, state_id, Group::Seen, rect, menu.response.rect);
    }
    let action = popup.and_then(|popup| popup.inner);
    if action.is_some() {
        ui.data_mut(|data| data.remove::<Group>(state_id));
        ui.close();
    }
    action
}

fn reader_avatar(
    ui: &Ui,
    center: egui::Pos2,
    radius: f32,
    reader: &rustgram_core::store::chats::ReactionPeer,
    texture: Option<&TextureHandle>,
) {
    if let Some(texture) = texture {
        let area = Rect::from_center_size(center, vec2(radius * 2.0, radius * 2.0));
        egui::Image::new((texture.id(), area.size()))
            .corner_radius(radius.round() as u8)
            .paint_at(ui, area);
    } else {
        let name = if reader.name.is_empty() { "Usuário" } else { reader.name.as_str() };
        appearance::draw_initials_avatar(ui.painter(), center, radius, reader.peer_id, name);
    }
}

/// The delete actions: both variants under an "Excluir…" group when the
/// message ownership allows deleting for everyone, a single item otherwise.
fn delete_items(
    ui: &mut Ui,
    response_id: egui::Id,
    options: &Options<'_>,
    style: PhotoMenuStyle,
) -> Option<Action> {
    let mut targets = Vec::new();
    if options.delete {
        targets.push((
            "Excluir para mim",
            Icon::Delete,
            true,
            Action::Delete,
        ));
    }
    if options.delete_everyone {
        targets.push((
            "Excluir para todos",
            Icon::Delete,
            true,
            Action::DeleteEveryone,
        ));
    }
    if targets.len() > 1 {
        return match open_group(ui, response_id, Group::Delete, group_label(Group::Delete), style) {
            Some(rect) => submenu(ui, response_id, Group::Delete, rect, style, targets),
            None => None,
        };
    }
    match targets.pop() {
        Some((label, icon, danger, action)) => {
            item(ui, label, icon, danger, style).then_some(action)
        }
        None => None,
    }
}

/// Draws the group row and keeps the open secondary menu in egui's temp data.
// Keep the small gap between the row and the popup traversable. Keyboard
// navigation must not be cancelled by a stationary pointer elsewhere.
fn dismiss_departed_group(ui: &Ui, state: egui::Id, group: Group, row: Rect, popup: Rect) {
    let left = ui.input(|input| input.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerGone))
        && input.pointer.hover_pos().is_none_or(|p| {
            !row.expand2(vec2(6.0, 1.0)).contains(p) && !popup.expand(5.0).contains(p)
        }));
    if left && ui.data(|d| d.get_temp::<Group>(state)) == Some(group) {
        ui.data_mut(|d| d.remove::<Group>(state));
        ui.ctx().request_repaint();
    }
}

/// Hovering opens the group, and pointer clicks (touch
/// included) keep it open, like egui's `SubMenu`; only the keyboard toggles,
/// so a click cannot undo a hover-open. Returns the row rect while the group
/// is open, to anchor the secondary menu.
fn open_group(
    ui: &mut Ui,
    response_id: egui::Id,
    group: Group,
    label: &str,
    style: PhotoMenuStyle,
) -> Option<Rect> {
    let state_id = response_id.with("open_group");
    let mut open = ui.data(|data| data.get_temp::<Group>(state_id)) == Some(group);
    let icon = if group == Group::Seen && !theme::is_visual_v2(ui.ctx()) {
        Icon::Read
    } else {
        group_icon(group)
    };
    let (response, rect) = group_item(ui, label, icon, open, group != Group::Seen, style);

    let set_open = if response.clicked_by(egui::PointerButton::Primary) {
        Some(true)
    } else if response.clicked() {
        // Keyboard or accessibility click: toggle, and move into the submenu.
        if !open {
            ui.data_mut(|data| data.insert_temp(state_id.with("focus-first"), true));
        }
        Some(!open)
    } else if response.hovered()
        && !open
        && !response.is_pointer_button_down_on()
    {
        Some(true)
    } else {
        None
    };
    if let Some(set_open) = set_open {
        ui.data_mut(|data| {
            if set_open {
                data.insert_temp(state_id, group);
            } else {
                data.remove::<Group>(state_id);
            }
        });
        open = set_open;
    }
    if open {
        ui.data_mut(|data| data.insert_temp(state_id.with("row"), response.id));
    }
    open.then_some(rect)
}

fn group_label(group: Group) -> &'static str {
    match group {
        Group::Copy => "Copiar",
        Group::Delete => "Excluir…",
        Group::Seen => "",
    }
}

fn group_icon(group: Group) -> Icon {
    match group {
        Group::Copy => Icon::Copy,
        Group::Delete => Icon::Delete,
        Group::Seen => Icon::Group,
    }
}

/// A small secondary menu beside the group row (tdesktop's submenu, without
/// the stock `menu_button` widget). Clicks inside bubble the chosen action up;
/// clicks outside close the parent menu, and with it this one.
fn submenu(
    ui: &mut Ui,
    response_id: egui::Id,
    group: Group,
    rect: Rect,
    style: PhotoMenuStyle,
    targets: Vec<(&str, Icon, bool, Action)>,
) -> Option<Action> {
    let state_id = response_id.with("open_group");
    let popup = egui::Popup::new(
        response_id.with((group_label(group), "submenu")),
        ui.ctx().clone(),
        rect,
        ui.layer_id(),
    )
    .open(true)
    .kind(egui::PopupKind::Menu)
    .align(egui::RectAlign::RIGHT_START)
    .align_alternatives(&[
        egui::RectAlign::LEFT_START,
        egui::RectAlign::RIGHT_END,
        egui::RectAlign::BOTTOM_START,
    ])
    .gap(4.0)
    .width(style.width)
    .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
    .frame(menu_frame(ui.ctx()))
    .show(menu_contents(|ui| {
        ui.set_min_width(style.width - 2.0 * f32::from(style.padding));
        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
        // Escape closes only the secondary menu; consuming the key keeps the
        // parent menu open, like tdesktop.
        if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            close_submenu(ui, state_id);
            return None;
        }
        begin_rows(ui);
        let mut picked = None;
        for (label, icon, danger, target) in targets {
            if item(ui, label, icon, danger, style) {
                picked = Some(target);
                break;
            }
        }
        menu_keys(ui, state_id, true);
        picked
    }));
    if let Some(menu) = &popup {
        dismiss_departed_group(ui, state_id, group, rect, menu.response.rect);
    }
    let action = popup.and_then(|popup| popup.inner);
    if action.is_some() {
        ui.data_mut(|data| data.remove::<Group>(state_id));
    }
    action
}

/// V1's reaction bar floats above the message menu, matching the standalone
/// toolbar used by Telegram Desktop. Seven reactions stay visible; the final
/// control expands the complete allowed set without closing the menu.
#[allow(clippy::too_many_arguments)]
fn v1_reactions_pill(
    ctx: &egui::Context,
    response_id: egui::Id,
    expanded_id: egui::Id,
    menu_rect: Rect,
    menu_layer: egui::LayerId,
    allowed: &[String],
    mine: &[rustgram_core::store::chats::Reaction],
    style: PhotoMenuStyle,
    opening: f32,
) -> Option<String> {
    if allowed.is_empty() {
        return None;
    }
    let mut expanded = ctx
        .data(|data| data.get_temp::<bool>(expanded_id))
        .unwrap_or(false);
    let has_more = allowed.len() > 7;
    let visible = allowed.len().min(7);
    let grid_progress = crate::motion::progress(
        ctx,
        expanded_id.with("reaction-grid-expand"),
        expanded,
        0.12,
    );
    let opacity = opening.clamp(0.0, 1.0);
    let radius = ((style.reaction_size + 8.0) * 0.5).round() as u8;
    let frame = Frame::popup(&ctx.global_style())
        .fill(style.background.gamma_multiply(opacity))
        .corner_radius(egui::CornerRadius::same(radius))
        .inner_margin(egui::Margin::symmetric(8, 4))
        .stroke(Stroke::new(1.0, style.border.gamma_multiply(opacity)))
        .shadow(egui::Shadow {
            offset: [0, 4],
            blur: 14,
            spread: 0,
            color: egui::Color32::from_black_alpha((64.0 * opacity).round() as u8),
        });
    let popup = egui::Popup::new(
        response_id.with("v1-reactions-pill"),
        ctx.clone(),
        menu_rect,
        menu_layer,
    )
    .open(true)
    .kind(egui::PopupKind::Menu)
    .align(egui::RectAlign::TOP)
    .align_alternatives(&[
        egui::RectAlign::BOTTOM,
        egui::RectAlign::TOP_START,
        egui::RectAlign::TOP_END,
        egui::RectAlign::BOTTOM_START,
        egui::RectAlign::BOTTOM_END,
    ])
    // Leave the toolbar close to the menu at rest; the small extra opening
    // gap gives it a subtle glide into place with the menu's reveal.
    .gap(4.0 + 3.0 * (1.0 - opacity))
    .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
    .frame(frame)
    .show(|ui| {
        ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
        let mut reaction = None;
        ui.horizontal(|ui| {
            for emoji in &allowed[..visible] {
                if let Some(picked) = v1_pill_reaction_button(ui, emoji, mine, style, opacity) {
                    reaction = Some(picked);
                }
            }
            if has_more {
                let tooltip = if expanded {
                    "Menos reações"
                } else {
                    "Mais reações"
                };
                let button = v1_pill_control_button(
                    ui,
                    "",
                    style.reaction_size,
                    style,
                    false,
                    opacity,
                    Some(expanded),
                );
                if appearance::on_hover_text(button, tooltip).clicked() {
                    expanded = !expanded;
                    ui.data_mut(|data| data.insert_temp(expanded_id, expanded));
                }
            }
        });
        if has_more && (expanded || grid_progress > 0.0) {
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .show(ui, |ui| {
                    for row in allowed[visible..].chunks(8) {
                        ui.horizontal(|ui| {
                            for emoji in row {
                                if let Some(picked) =
                                    v1_pill_reaction_button(
                                        ui,
                                        emoji,
                                        mine,
                                        style,
                                        opacity * grid_progress,
                                    )
                                {
                                    reaction = Some(picked);
                                }
                            }
                        });
                    }
                });
        }
        reaction
    });
    popup.and_then(|popup| popup.inner)
}

pub(crate) fn v1_pill_reaction_button(
    ui: &mut Ui,
    emoji: &str,
    mine: &[rustgram_core::store::chats::Reaction],
    style: PhotoMenuStyle,
    opacity: f32,
) -> Option<String> {
    let selected = mine.iter().any(|entry| entry.mine && entry.emoji == emoji);
    let response = v1_pill_control_button(
        ui,
        if emoji == "❤" { "❤️" } else { emoji },
        style.reaction_size,
        style,
        selected,
        opacity,
        None,
    );
    response.clicked().then(|| {
        if selected {
            String::new()
        } else {
            emoji.to_owned()
        }
    })
}

fn v1_pill_control_button(
    ui: &mut Ui,
    label: &str,
    size: f32,
    style: PhotoMenuStyle,
    selected: bool,
    opacity: f32,
    chevron: Option<bool>,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui.ctx().animate_bool_with_time_and_easing(
        response.id.with("reaction-hover"),
        response.hovered(),
        0.13,
        crate::motion::ease,
    );
    let scale = 1.0 + 0.12 * hover;
    let center = pos2(rect.center().x, rect.center().y - 2.0 * hover);
    let paint_rect = Rect::from_center_size(center, rect.size() * scale);
    if hover > 0.0 {
        ui.painter().rect_filled(
            paint_rect.translate(vec2(0.0, 2.0)),
            9,
            egui::Color32::from_black_alpha((28.0 * hover * opacity).round() as u8),
        );
    }
    if let Some(expanded) = chevron {
        let circle_fill = style.hover.gamma_multiply((0.36 + 0.24 * hover) * opacity);
        ui.painter()
            .circle_filled(center, size * (0.31 + 0.025 * hover), circle_fill);
        let color = style.icon.gamma_multiply(opacity);
        let (left, point, right) = if expanded {
            (
                pos2(center.x - 4.0, center.y + 1.0),
                pos2(center.x, center.y - 3.0),
                pos2(center.x + 4.0, center.y + 1.0),
            )
        } else {
            (
                pos2(center.x - 4.0, center.y - 1.0),
                pos2(center.x, center.y + 3.0),
                pos2(center.x + 4.0, center.y - 1.0),
            )
        };
        ui.painter()
            .line_segment([left, point], Stroke::new(1.8, color));
        ui.painter()
            .line_segment([point, right], Stroke::new(1.8, color));
    } else {
        if selected {
            ui.painter().rect_filled(
                paint_rect,
                9,
                ui.visuals().selection.bg_fill.gamma_multiply(opacity),
            );
        } else if hover > 0.0 {
            ui.painter().rect_filled(
                paint_rect,
                9,
                style.hover.gamma_multiply(hover * opacity),
            );
        }
        let color = style.text.gamma_multiply(opacity);
        if ui.is_rect_visible(rect)
            && let Some(frame) = crate::sticker_anim::picker_emoji(ui.ctx(), label)
        {
            let side = size * (0.80 + 0.34 * hover);
            let area = Rect::from_center_size(center, vec2(side, side));
            egui::Image::new((frame.id(), area.size()))
                .tint(egui::Color32::WHITE.gamma_multiply(opacity))
                .paint_at(ui, area);
        } else {
            ui.painter().text(
                center,
                Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(size * 0.68),
                color,
            );
        }
    }
    response
}

/// Visual v2 floating reactions pill (`height: 40px`, `border-radius: 20px`)
/// anchored `8px` above the context menu.
#[allow(clippy::too_many_arguments)]
fn v2_reactions_pill(
    ctx: &egui::Context,
    response_id: egui::Id,
    expanded_id: egui::Id,
    menu_rect: Rect,
    menu_layer: egui::LayerId,
    allowed: &[String],
    mine: &[rustgram_core::store::chats::Reaction],
    style: PhotoMenuStyle,
) -> Option<String> {
    let mut expanded = ctx
        .data(|data| data.get_temp::<bool>(expanded_id))
        .unwrap_or(false);
    let pill_radius = WebV2Metrics::REACTIONS_BAR_RADIUS.round() as u8;
    let pill_height = WebV2Metrics::REACTIONS_BAR_HEIGHT;
    let pill_frame = Frame::popup(&ctx.global_style())
        .fill(style.background)
        .corner_radius(egui::CornerRadius::same(pill_radius))
        .inner_margin(egui::Margin::symmetric(6, 4))
        .stroke(Stroke::new(1.0, style.border))
        .shadow(egui::Shadow {
            offset: [0, 4],
            blur: 16,
            spread: 0,
            color: egui::Color32::from_black_alpha(72),
        });

    let popup = egui::Popup::new(
        response_id.with("v2-reactions-pill"),
        ctx.clone(),
        menu_rect,
        menu_layer,
    )
    .open(true)
    .kind(egui::PopupKind::Menu)
    .align(egui::RectAlign::TOP_START)
    .align_alternatives(&[
        egui::RectAlign::TOP_END,
        egui::RectAlign::BOTTOM_START,
        egui::RectAlign::BOTTOM_END,
    ])
    .gap(8.0)
    .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
    .frame(pill_frame)
    .show(|ui| {
        ui.set_min_height(pill_height - 8.0);
        ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
        let mut reaction = None;
        let columns = 7usize;
        let has_more = allowed.len() > columns;
        let visible = if has_more { columns - 1 } else { allowed.len() };
        ui.horizontal(|ui| {
            for emoji in &allowed[..visible] {
                if let Some(picked) = reaction_button(ui, emoji, mine, style.reaction_size) {
                    reaction = Some(picked);
                }
            }
            if has_more
                && appearance::on_hover_text(
                    ui.add_sized(
                        [style.reaction_size; 2],
                        egui::Button::new(if expanded { "⌃" } else { "⌄" })
                            .corner_radius(egui::CornerRadius::same(16)),
                    ),
                    if expanded {
                        "Menos reações"
                    } else {
                        "Mais reações"
                    },
                )
                .clicked()
            {
                expanded = !expanded;
                ui.data_mut(|data| data.insert_temp(expanded_id, expanded));
            }
        });
        if expanded && has_more {
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .show(ui, |ui| {
                    for row in allowed[visible..].chunks(columns) {
                        ui.horizontal(|ui| {
                            for emoji in row {
                                if let Some(picked) =
                                    reaction_button(ui, emoji, mine, style.reaction_size)
                                {
                                    reaction = Some(picked);
                                }
                            }
                        });
                    }
                });
        }
        reaction
    });
    popup.and_then(|p| p.inner)
}

pub(crate) fn reaction_button(
    ui: &mut Ui,
    emoji: &str,
    mine: &[rustgram_core::store::chats::Reaction],
    size: f32,
) -> Option<String> {
    let selected = mine.iter().any(|entry| entry.mine && entry.emoji == emoji);
    let label = if emoji == "❤" { "❤️" } else { emoji };
    let frame = ui
        .is_rect_visible(Rect::from_min_size(ui.cursor().min, vec2(size, size)))
        .then(|| crate::sticker_anim::picker_emoji(ui.ctx(), label))
        .flatten();
    let text = if frame.is_some() { "" } else { label };
    let button = egui::Button::new(egui::RichText::new(text).size(size * 0.64))
        .selected(selected)
        .frame_when_inactive(selected)
        .corner_radius(8);
    let response = ui.add_sized([size; 2], button);
    if let Some(frame) = frame {
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
        let area = Rect::from_center_size(response.rect.center(), vec2(size, size) * 0.75);
        egui::Image::new((frame.id(), area.size())).paint_at(ui, area);
    }
    response.clicked().then(|| {
        if selected {
            String::new()
        } else {
            emoji.to_owned()
        }
    })
}

/// The who-reacted popup: the recent reactors of one reaction pill, with the
/// reaction each one gave, tagged on the right and grouped by emoji like
/// tdesktop's who-reacted preview. Recent first (the core sorts by date);
/// tdesktop caps the list at 50, which the fetch applies.
///
/// Returns whether the popup should close (clicked outside, Escape, or the
/// popup moved offscreen with its bubble) and the reactor photo keys whose
/// avatars are not loaded yet, for the caller's avatar pipeline.
pub fn who_reacted(
    ctx: &egui::Context,
    anchor: Rect,
    layer: egui::LayerId,
    popup_id: egui::Id,
    entries: &[rustgram_core::store::chats::ReactionPeer],
    pending: bool,
    hidden: usize,
    avatars: &HashMap<(i64, i64), Option<TextureHandle>>,
) -> (bool, Vec<(i64, i64)>) {
    let style = theme::current(ctx).photo_menu;
    let mut requests = Vec::new();
    let menu_font = || appearance::themed_font(ctx, appearance::STYLE_MENU);
    let response = egui::Popup::new(popup_id, ctx.clone(), anchor, layer)
        .open(true)
        .kind(egui::PopupKind::Menu)
        .align(egui::RectAlign::TOP_START)
        .align_alternatives(&[
            egui::RectAlign::TOP_END,
            egui::RectAlign::BOTTOM_START,
            egui::RectAlign::BOTTOM_END,
        ])
        .gap(2.0)
        .width(248.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .frame(menu_frame(ctx))
        .show(menu_contents(|ui| {
            ui.set_min_width(200.0);
            ui.spacing_mut().item_spacing = vec2(0.0, 4.0);
            if entries.is_empty() {
                let label = if pending {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(egui::RichText::new("Carregando reações…").font(menu_font()));
                    });
                    None
                } else {
                    Some("Reações recentes indisponíveis")
                };
                if let Some(label) = label {
                    ui.label(
                        egui::RichText::new(label)
                            .font(menu_font())
                            .color(style.muted),
                    );
                }
            } else {
                // Rows grouped by reaction emoji, each tagged with it on the
                // right; the groups keep the order the reactions arrived in.
                let mut groups: Vec<(&str, Vec<&rustgram_core::store::chats::ReactionPeer>)> =
                    Vec::new();
                for entry in entries {
                    match groups.iter_mut().find(|(emoji, _)| *emoji == entry.emoji) {
                        Some((_, group)) => group.push(entry),
                        None => groups.push((&entry.emoji, vec![entry])),
                    }
                }
                let viewport = ctx.content_rect().height();
                egui::ScrollArea::vertical()
                    .max_height((viewport * 0.5).clamp(120.0, 320.0))
                    .show(ui, |ui| {
                        for (emoji, group) in &groups {
                            for entry in group.iter() {
                                reactor_row(ui, entry, emoji, &style, avatars, &mut requests);
                            }
                        }
                    });
                if hidden > 0 {
                    ui.label(
                        egui::RichText::new(format!("+ {hidden} reações restantes"))
                            .small()
                            .color(style.muted),
                    );
                }
            }
        }));
    let should_close = response
        .map(|response| response.response.should_close())
        .unwrap_or(true);
    (should_close, requests)
}

/// One reactor: avatar (texture when loaded, initials otherwise), name and
/// the reaction they gave.
fn reactor_row(
    ui: &mut Ui,
    entry: &rustgram_core::store::chats::ReactionPeer,
    emoji: &str,
    style: &PhotoMenuStyle,
    avatars: &HashMap<(i64, i64), Option<TextureHandle>>,
    requests: &mut Vec<(i64, i64)>,
) {
    const DIAMETER: f32 = 24.0;
    let (row, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), style.row_height), Sense::hover());
    let center = pos2(row.left() + 6.0 + DIAMETER * 0.5, row.center().y);
    let photo = entry.photo_id.parse::<i64>().ok();
    let texture = photo.and_then(|photo| avatars.get(&(entry.peer_id, photo)).cloned().flatten());
    if let Some(texture) = texture {
        let area = Rect::from_center_size(center, vec2(DIAMETER, DIAMETER));
        egui::Image::new((texture.id(), area.size()))
            .corner_radius((DIAMETER * 0.5).round() as u8)
            .paint_at(ui, area);
    } else {
        if let Some(photo) = photo {
            requests.push((entry.peer_id, photo));
        }
        appearance::draw_initials_avatar(
            ui.painter(),
            center,
            DIAMETER * 0.5,
            entry.peer_id,
            if entry.name.is_empty() {
                "Conversa"
            } else {
                &entry.name
            },
        );
    }
    let text_left = row.left() + 6.0 + DIAMETER + 8.0;
    let name = if entry.name.is_empty() {
        "Conversa"
    } else {
        entry.name.as_str()
    };
    ui.painter().text(
        pos2(text_left, row.center().y),
        Align2::LEFT_CENTER,
        name,
        appearance::themed_font(ui.ctx(), appearance::STYLE_MENU),
        if entry.mine { style.accent } else { style.text },
    );
    ui.painter().text(
        pos2(row.right() - 10.0, row.center().y),
        Align2::RIGHT_CENTER,
        if emoji == "❤" { "❤️" } else { emoji },
        appearance::themed_font(ui.ctx(), appearance::STYLE_MENU),
        style.text,
    );
}

/// The sticker-set manage affordance: a small "…" button on a set header
/// (tdesktop's pack context menu) opening Archive/Restore and Remove. The
/// recent-stickers section (no short name) gets no button.
#[derive(Clone, Debug)]
pub enum StickerSetAction {
    /// Put the set in the archive (`installStickerSet` archived).
    Archive(String),
    /// Move an archived set back to the installed list.
    Restore(String),
    /// Remove the set (`uninstallStickerSet`); confirmed by the caller.
    Remove(String),
}

impl StickerSetAction {
    pub fn short_name(&self) -> &str {
        match self {
            Self::Archive(short_name) | Self::Restore(short_name) | Self::Remove(short_name) => {
                short_name
            }
        }
    }
}

/// Draws the button and opens its menu when clicked, returning the chosen
/// action for the panel to confirm or send.
pub fn sticker_set_button(
    ui: &mut Ui,
    set_id: egui::Id,
    short_name: &str,
    archived: bool,
) -> Option<StickerSetAction> {
    let style = theme::current(ui.ctx()).photo_menu;
    let (rect, response) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, "Gerenciar coleção de stickers")
    });
    let active = response.hovered() || response.has_focus();
    let painter = ui.painter();
    if active {
        painter.rect_filled(rect, style.row_radius, style.hover);
    }
    icons::draw(
        painter,
        rect.center(),
        Icon::More,
        15.0,
        if active { style.accent } else { style.muted },
    );
    let mut action = None;
    egui::Popup::menu(&response)
        .id(set_id.with("sticker-set-menu"))
        .width(style.width)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .frame(menu_frame(ui.ctx()))
        .show(menu_contents(|ui| {
            ui.set_min_width(style.width - 2.0 * f32::from(style.padding));
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            let (label, restore) = if archived {
                ("Restaurar coleção", true)
            } else {
                ("Arquivar coleção", false)
            };
            let owned = short_name.to_owned();
            if item(ui, label, Icon::Archive, false, style) {
                action = Some(if restore {
                    StickerSetAction::Restore(owned)
                } else {
                    StickerSetAction::Archive(owned)
                });
            }
            if item(ui, "Remover coleção", Icon::Delete, true, style) {
                action = Some(StickerSetAction::Remove(short_name.to_owned()));
            }
        }));
    action
}

fn item(
    ui: &mut Ui,
    label: &str,
    icon: Icon,
    danger: bool,
    style: PhotoMenuStyle,
) -> bool {
    let (row, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), style.row_height), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    register_row(ui, response.id);
    let active = response.hovered() || response.has_focus();
    let hover = row_hover_progress(&response, active);
    let v2 = theme::is_visual_v2(ui.ctx());
    let color = if danger { style.danger } else { style.text };
    let icon_color = if danger {
        style.danger
    } else if v2 {
        style.muted.lerp_to_gamma(style.accent, hover)
    } else {
        style.icon.lerp_to_gamma(style.accent, hover)
    };
    let painter = ui.painter();
    if hover > 0.001 {
        painter.rect_filled(
            row,
            style.row_radius,
            style.hover.gamma_multiply(hover),
        );
    }
    let (icon_offset, icon_size, text_offset) = if v2 {
        (18.0, 16.5, 38.0)
    } else {
        (21.0, 22.0, 48.0)
    };
    icons::draw(
        painter,
        pos2(row.left() + icon_offset, row.center().y),
        icon,
        icon_size,
        icon_color,
    );
    painter.text(
        pos2(row.left() + text_offset, row.center().y),
        Align2::LEFT_CENTER,
        label,
        appearance::themed_font(ui.ctx(), appearance::STYLE_MENU),
        color,
    );
    if response.clicked() {
        ui.close();
        true
    } else {
        false
    }
}

/// A group row that opens a secondary menu instead of firing an action:
/// same metrics as `item`, plus a right-pointing arrow and it stays
/// highlighted while its submenu is open.
fn group_item(
    ui: &mut Ui,
    label: &str,
    icon: Icon,
    open: bool,
    show_arrow: bool,
    style: PhotoMenuStyle,
) -> (Response, Rect) {
    let (row, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), style.row_height), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    register_row(ui, response.id);
    let active = open || response.hovered() || response.has_focus();
    let hover = row_hover_progress(&response, active);
    let v2 = theme::is_visual_v2(ui.ctx());
    let icon_color = if v2 {
        style.muted.lerp_to_gamma(style.accent, hover)
    } else {
        style.icon.lerp_to_gamma(style.accent, hover)
    };
    let painter = ui.painter();
    if hover > 0.001 {
        painter.rect_filled(
            row,
            style.row_radius,
            style.hover.gamma_multiply(hover),
        );
    }
    let (icon_offset, icon_size, text_offset) = if v2 {
        (18.0, 16.5, 38.0)
    } else {
        (21.0, 22.0, 48.0)
    };
    icons::draw(
        painter,
        pos2(row.left() + icon_offset, row.center().y),
        icon,
        icon_size,
        icon_color,
    );
    painter.text(
        pos2(row.left() + text_offset, row.center().y),
        Align2::LEFT_CENTER,
        label,
        appearance::themed_font(ui.ctx(), appearance::STYLE_MENU),
        style.text,
    );
    // The submenu arrow, like `SubMenuButton::arrow_shape`.
    if show_arrow {
        let arrow = Rect::from_center_size(
            pos2(row.right() - 14.0, row.center().y),
            vec2(5.0, 8.0),
        );
        let arrow_color = if v2 {
            style.muted.lerp_to_gamma(style.accent, hover)
        } else {
            style.icon.lerp_to_gamma(style.accent, hover)
        };
        painter.add(egui::Shape::convex_polygon(
            vec![
                pos2(arrow.left(), arrow.top()),
                pos2(arrow.left(), arrow.bottom()),
                pos2(arrow.right(), row.center().y),
            ],
            arrow_color,
            Stroke::NONE,
        ));
    }
    (response, row)
}

/// A short easing pass keeps hover and submenu-open feedback responsive while
/// avoiding the abrupt color jumps of a static context menu.
fn row_hover_progress(response: &Response, active: bool) -> f32 {
    if theme::is_visual_v2(&response.ctx) {
        return if active { 1.0 } else { 0.0 };
    }
    crate::motion::progress(
        &response.ctx,
        response.id.with("photo-menu-hover"),
        active,
        0.11,
    )
}

/// Focusable rows of the menu being drawn, one list per popup layer, so the
/// arrow keys stay inside the menu instead of egui's screen-wide search.
fn rows_id(ui: &Ui) -> egui::Id {
    ui.layer_id().id.with("photo-menu-rows")
}

fn begin_rows(ui: &Ui) {
    ui.data_mut(|data| data.insert_temp(rows_id(ui), Vec::<egui::Id>::new()));
}

fn register_row(ui: &Ui, id: egui::Id) {
    let key = rows_id(ui);
    ui.data_mut(|data| data.get_temp_mut_or_default::<Vec<egui::Id>>(key).push(id));
}

/// Escape or Left in a secondary menu: close it and give focus back to its
/// group row, leaving the parent menu open.
fn close_submenu(ui: &Ui, state_id: egui::Id) {
    let row = ui.data_mut(|data| {
        data.remove::<Group>(state_id);
        data.get_temp::<egui::Id>(state_id.with("row"))
    });
    if let Some(row) = row {
        ui.memory_mut(|memory| memory.request_focus(row));
    }
}

/// Keyboard navigation for a menu that is being shown (so nothing is taken
/// while no menu is open): Up/Down move focus through its rows and wrap,
/// Enter/Space is the focused row's click (egui's), Right enters an open
/// secondary menu and Left leaves one. A secondary menu answers only while
/// it holds focus; its parent handles the keys otherwise. Handled keys are
/// consumed so widgets behind the menu never see them.
fn menu_keys(ui: &mut Ui, state_id: egui::Id, submenu: bool) {
    const NONE: egui::Modifiers = egui::Modifiers::NONE;
    let rows = ui
        .data_mut(|data| data.remove_temp::<Vec<egui::Id>>(rows_id(ui)))
        .unwrap_or_default();
    if rows.is_empty() {
        return;
    }
    let focus_first = state_id.with("focus-first");
    if submenu && ui.data_mut(|data| data.remove_temp::<bool>(focus_first)).is_some() {
        ui.memory_mut(|memory| memory.request_focus(rows[0]));
        return;
    }
    let at = ui
        .memory(|memory| memory.focused())
        .and_then(|id| rows.iter().position(|row| *row == id));
    if submenu && at.is_none() {
        return;
    }
    let open_group = ui.data(|data| data.get_temp::<Group>(state_id));
    let (down, up, side, stray) = ui.input_mut(|input| {
        let down = input.consume_key(NONE, egui::Key::ArrowDown);
        let up = input.consume_key(NONE, egui::Key::ArrowUp);
        let (mut side, mut stray) = (false, false);
        if at.is_some() {
            // Left/Right never fall through to egui's screen-wide search.
            let left = input.consume_key(NONE, egui::Key::ArrowLeft);
            let right = input.consume_key(NONE, egui::Key::ArrowRight);
            side = if submenu { left } else { right && open_group.is_some() };
            stray = left || right;
            input.consume_key(NONE, egui::Key::Enter);
            input.consume_key(NONE, egui::Key::Space);
        }
        (down, up, side, stray)
    });
    if !(down || up || stray) {
        return;
    }
    // egui read the arrow from the raw input already; drop its spatial move.
    ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    if side {
        if submenu {
            close_submenu(ui, state_id);
        } else {
            ui.data_mut(|data| data.insert_temp(focus_first, true));
        }
        return;
    }
    if !(down || up) {
        return;
    }
    let n = rows.len();
    let next = match (at, down) {
        (Some(i), true) => (i + 1) % n,
        (Some(i), false) => (i + n - 1) % n,
        (None, true) => 0,
        (None, false) => n - 1,
    };
    ui.memory_mut(|memory| memory.request_focus(rows[next]));
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Pos2;
    use eframe::egui::Rect;

    fn find_label(shape: &egui::Shape, label: &str) -> Option<Pos2> {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find_label(shape, label)),
            _ => None,
        }
    }

    fn find_labels(shape: &egui::Shape, label: &str, found: &mut Vec<Pos2>) {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                found.push(text.pos + text.galley.size() * 0.5);
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    find_labels(shape, label, found);
                }
            }
            _ => {}
        }
    }

    fn label_positions(output: &egui::FullOutput, label: &str) -> Vec<Pos2> {
        let mut found = Vec::new();
        for shape in &output.shapes {
            find_labels(&shape.shape, label, &mut found);
        }
        found
    }

    /// The app registers its themed fonts at startup (`appearance::apply`);
    /// bare contexts need the menu style to paint the rows.
    fn themed_menu_font(ctx: &egui::Context) {
        ctx.all_styles_mut(|style| {
            style.text_styles.insert(
                egui::TextStyle::Name(crate::appearance::STYLE_MENU.into()),
                egui::FontId::proportional(13.0),
            );
        });
    }

    #[test]
    fn menu_reveal_expands_from_the_nearest_click_corner() {
        let menu = Rect::from_min_max(pos2(100.0, 200.0), pos2(300.0, 400.0));
        for (anchor, expected_min, expected_max) in [
            (pos2(90.0, 190.0), pos2(100.0, 200.0), pos2(200.0, 300.0)),
            (pos2(310.0, 190.0), pos2(200.0, 200.0), pos2(300.0, 300.0)),
            (pos2(90.0, 410.0), pos2(100.0, 300.0), pos2(200.0, 400.0)),
            (pos2(310.0, 410.0), pos2(200.0, 300.0), pos2(300.0, 400.0)),
        ] {
            let halfway = directional_reveal_rect(menu, anchor, 0.5);
            assert_eq!(halfway.min, expected_min);
            assert_eq!(halfway.max, expected_max);
            assert_eq!(directional_reveal_rect(menu, anchor, 1.0), menu);
        }
    }

    #[test]
    fn right_click_opens_the_photo_menu_and_selects_a_message() {
        check_message_menu(false);
    }

    #[test]
    fn lower_right_context_menu_stays_inside_the_viewport_without_a_phantom_action() {
        let ctx = egui::Context::default();
        themed_menu_font(&ctx);
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0));
        let pointer = pos2(895.0, 695.0);
        let mut popup_id = None;
        let mut action = None;
        let mut frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let response = ui.allocate_rect(screen, Sense::click());
                    popup_id = Some(egui::Popup::default_response_id(&response));
                    action = show(
                        &response,
                        Options {
                            failed_text: false,
                            reply: true,
                            edit: false,
                            pin: false,
                            pinned: false,
                            export: false,
                            copy_image: false,
                            link: false,
                            open_url: false,
                            copy_url: false,
                            forward: false,
                            report: false,
                            select: false,
                            copy_text: false,
                            copy_label: "Copiar texto",
                            copy_formatted: false,
                            translate: false,
                            delete: false,
                            delete_everyone: false,
                            expand_reactions: false,
                            reactions: &[],
                            mine: &[],
                            seen: None,
                        },
                        false,
                    );
                },
            );
            out.textures_delta.clear();
            out
        };
        let click = |pressed| egui::Event::PointerButton {
            pos: pointer,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };

        frame(vec![]);
        frame(vec![egui::Event::PointerMoved(pointer), click(true)]);
        frame(vec![click(false)]);
        frame(vec![]);

        let id = popup_id.expect("message popup ID was allocated");
        let menu = ctx
            .read_response(id)
            .expect("right click opened the message menu");
        assert!(screen.contains_rect(menu.rect), "menu is kept on screen: {:?}", menu.rect);
        assert!(action.is_none(), "opening by right click must not choose an item");
    }

    #[test]
    fn expanding_and_collapsing_reactions_keeps_the_message_menu_open() {
        check_message_menu(true);
    }

    #[test]
    fn v1_floating_reactions_expand_and_collapse_without_duplicates_or_closing() {
        let ctx = egui::Context::default();
        theme::set_visual_v2(&ctx, false);
        themed_menu_font(&ctx);
        let reactions: Vec<String> = (1..=9).map(|n| n.to_string()).collect();
        let photo = Rect::from_min_size(pos2(80.0, 60.0), vec2(200.0, 120.0));
        let mut popup_id = None;
        let mut time = 0.0;
        let mut frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let response = ui.allocate_rect(photo, Sense::click());
                    popup_id = Some(egui::Popup::default_response_id(&response));
                    show(
                        &response,
                        Options {
                            failed_text: false,
                            reply: true,
                            edit: false,
                            pin: false,
                            pinned: false,
                            export: false,
                            copy_image: false,
                            link: false,
                            open_url: false,
                            copy_url: false,
                            forward: false,
                            report: false,
                            select: false,
                            copy_text: false,
                            copy_label: "Copiar texto",
                            copy_formatted: false,
                            translate: false,
                            delete: false,
                            delete_everyone: false,
                            expand_reactions: false,
                            reactions: &reactions,
                            mine: &[],
                            seen: None,
                        },
                        false,
                    );
                },
            );
            out.textures_delta.clear();
            time += 0.2;
            out
        };
        let click = |pos, button, pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let cursor = photo.center();

        frame(vec![]);
        frame(vec![
            egui::Event::PointerMoved(cursor),
            click(cursor, egui::PointerButton::Secondary, true),
        ]);
        frame(vec![click(cursor, egui::PointerButton::Secondary, false)]);
        let quick = frame(vec![]);
        assert_eq!(label_positions(&quick, "1").len(), 1);
        assert_eq!(label_positions(&quick, "7").len(), 1);
        assert!(label_positions(&quick, "8").is_empty());
        assert!(label_positions(&quick, "9").is_empty());

        let seven = label_positions(&quick, "7")[0];
        let arrow = pos2(
            seven.x + theme::current(&ctx).photo_menu.reaction_size + 2.0,
            seven.y,
        );
        frame(vec![
            egui::Event::PointerMoved(arrow),
            click(arrow, egui::PointerButton::Primary, true),
        ]);
        frame(vec![click(arrow, egui::PointerButton::Primary, false)]);
        let expanded = frame(vec![]);
        assert_eq!(label_positions(&expanded, "1").len(), 1, "quick reactions aren't repeated");
        assert_eq!(label_positions(&expanded, "7").len(), 1, "quick reactions aren't repeated");
        assert_eq!(label_positions(&expanded, "8").len(), 1);
        assert_eq!(label_positions(&expanded, "9").len(), 1);

        let seven = label_positions(&expanded, "7")[0];
        let arrow = pos2(
            seven.x + theme::current(&ctx).photo_menu.reaction_size + 2.0,
            seven.y,
        );
        frame(vec![
            egui::Event::PointerMoved(arrow),
            click(arrow, egui::PointerButton::Primary, true),
        ]);
        frame(vec![click(arrow, egui::PointerButton::Primary, false)]);
        let collapsed = frame(vec![]);
        assert_eq!(label_positions(&collapsed, "1").len(), 1);
        assert_eq!(label_positions(&collapsed, "7").len(), 1);
        assert!(label_positions(&collapsed, "8").is_empty());
        assert!(label_positions(&collapsed, "9").is_empty());
        let id = popup_id.expect("message menu has an ID");
        assert!(
            egui::Popup::is_id_open(&ctx, id),
            "parent menu stays open through reaction expansion and collapse"
        );
    }

    fn check_message_menu(v2: bool) {
        let ctx = egui::Context::default();
        theme::set_visual_v2(&ctx, v2);
        let reactions: Vec<String> = (1..=10).map(|n| n.to_string()).collect();
        themed_menu_font(&ctx);
        let photo = Rect::from_min_size(pos2(80.0, 60.0), vec2(200.0, 120.0));
        let mut selected = false;
        let mut time = 0.0;
        let mut frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let response = ui.allocate_rect(photo, Sense::click());
                    selected |= matches!(
                        show(
                            &response,
                            Options {
                                failed_text: false,
                                reply: true,
                                edit: false,
                                pin: true,
                                pinned: false,
                                export: true,
                                copy_image: true,
                                link: true,
                                open_url: false,
                                copy_url: false,
                                forward: true,
                                report: false,
                                select: true,
                                copy_text: false,
                                copy_label: "Copiar legenda",
                                copy_formatted: false,
                                translate: false,
                                delete: true,
                                delete_everyone: true,
                                expand_reactions: false,
                                reactions: if v2 { &reactions } else { &[] },
                                mine: &[],
                                seen: None,
                            },
                            false,
                        ),
                        Some(Action::Select),
                    );
                },
            );
            out.textures_delta.clear();
            time += 0.1;
            out
        };
        let click = |pos, button, pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let cursor = photo.center();
        frame(vec![]);
        frame(vec![
            egui::Event::PointerMoved(cursor),
            click(cursor, egui::PointerButton::Secondary, true),
        ]);
        frame(vec![click(cursor, egui::PointerButton::Secondary, false)]);
        if v2 {
            for (arrow, expanded) in [("⌄", false), ("⌃", true)] {
                frame(vec![]);
                let popup = frame(vec![]);
                let labels = |text| popup.shapes.iter()
                    .filter_map(|shape| find_label(&shape.shape, text)).collect::<Vec<_>>();
                assert_eq!(labels("1").len(), 1);
                assert_eq!(!labels("10").is_empty(), expanded);
                let point = labels(arrow)[0];
                frame(vec![egui::Event::PointerMoved(point)]);
                frame(vec![click(point, egui::PointerButton::Primary, true)]);
                frame(vec![click(point, egui::PointerButton::Primary, false)]);
            }
            frame(vec![]);
        }
        let popup = frame(vec![]);
        let label = |name| {
            popup
                .shapes
                .iter()
                .find_map(|shape| find_label(&shape.shape, name))
        };
        if v2 {
            assert!(label("Copiar").is_some(), "V2 retains the copy group");
            assert!(label("Copiar imagem").is_none(), "V2 copies stay in its submenu");
        } else {
            assert!(label("Copiar").is_none(), "V1 copies are direct rows");
            assert!(label("Copiar link da mensagem").is_some());
            assert!(label("Copiar imagem").is_some());
        }
        assert!(label("Excluir…").is_some());
        assert!(label("Excluir para mim").is_none());
        let target = label("Selecionar").expect("selection action is visible");
        let delete = label("Excluir…").expect("delete is visible");
        assert!(delete.y > target.y, "v2={v2}: Delete comes last, after Select (tdesktop)");
        frame(vec![
            egui::Event::PointerMoved(target),
            click(target, egui::PointerButton::Primary, true),
        ]);
        frame(vec![click(target, egui::PointerButton::Primary, false)]);
        assert!(selected);
    }

    #[test]
    fn v1_text_and_message_link_copy_are_separate_direct_rows() {
        let ctx = egui::Context::default();
        theme::set_visual_v2(&ctx, false);
        themed_menu_font(&ctx);
        let photo = Rect::from_min_size(pos2(80.0, 60.0), vec2(200.0, 120.0));
        let action = std::cell::RefCell::new(None);
        let mut time = 0.0;
        let mut frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let response = ui.allocate_rect(photo, Sense::click());
                    if let Some(chosen) = show(
                        &response,
                        Options {
                            failed_text: false,
                            reply: false,
                            edit: false,
                            pin: false,
                            pinned: false,
                            export: false,
                            copy_image: false,
                            link: true,
                            open_url: false,
                            copy_url: false,
                            forward: false,
                            report: false,
                            select: false,
                            copy_text: true,
                            copy_label: "Copiar texto",
                            copy_formatted: false,
                            translate: false,
                            delete: false,
                            delete_everyone: false,
                            expand_reactions: false,
                            reactions: &[],
                            mine: &[],
                            seen: None,
                        },
                        false,
                    ) {
                        *action.borrow_mut() = Some(chosen);
                    }
                },
            );
            out.textures_delta.clear();
            time += 0.1;
            out
        };
        let click = |pos, button, pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let cursor = photo.center();
        frame(vec![]);
        frame(vec![
            egui::Event::PointerMoved(cursor),
            click(cursor, egui::PointerButton::Secondary, true),
        ]);
        frame(vec![click(cursor, egui::PointerButton::Secondary, false)]);
        let popup = frame(vec![]);
        let text = popup
            .shapes
            .iter()
            .find_map(|shape| find_label(&shape.shape, "Copiar texto"))
            .expect("copy text is a direct V1 row");
        let link = popup
            .shapes
            .iter()
            .find_map(|shape| find_label(&shape.shape, "Copiar link da mensagem"))
            .expect("copy link is a direct V1 row");
        assert_ne!(text.y, link.y, "the two copy actions have separate rows");
        frame(vec![
            egui::Event::PointerMoved(link),
            click(link, egui::PointerButton::Primary, true),
        ]);
        frame(vec![click(link, egui::PointerButton::Primary, false)]);
        assert!(matches!(*action.borrow(), Some(Action::CopyLink)));
    }

    #[test]
    fn copy_group_opens_a_submenu_whose_items_fire() {
        let ctx = egui::Context::default();
        theme::set_visual_v2(&ctx, true);
        themed_menu_font(&ctx);
        let photo = Rect::from_min_size(pos2(80.0, 60.0), vec2(200.0, 120.0));
        let mut action = None;
        let mut time = 0.0;
        let mut frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let response = ui.allocate_rect(photo, Sense::click());
                    if let Some(chosen) = show(
                        &response,
                        Options {
                            failed_text: false,
                            reply: false,
                            edit: false,
                            pin: false,
                            pinned: false,
                            export: false,
                            copy_image: true,
                            link: true,
                            open_url: false,
                            copy_url: false,
                            forward: false,
                            report: false,
                            select: false,
                            copy_text: true,
                            copy_label: "Copiar texto",
                            copy_formatted: false,
                            translate: false,
                            delete: false,
                            delete_everyone: false,
                            expand_reactions: false,
                            reactions: &[],
                            mine: &[],
                            seen: None,
                        },
                        false,
                    ) {
                        action = Some(chosen);
                    }
                },
            );
            out.textures_delta.clear();
            time += 0.1;
            out
        };
        let click = |pos, button, pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let cursor = photo.center();
        frame(vec![]);
        frame(vec![
            egui::Event::PointerMoved(cursor),
            click(cursor, egui::PointerButton::Secondary, true),
        ]);
        frame(vec![click(cursor, egui::PointerButton::Secondary, false)]);
        let popup = frame(vec![]);
        let label = |name| {
            popup
                .shapes
                .iter()
                .find_map(|shape| find_label(&shape.shape, name))
        };
        let group = label("Copiar").expect("copy group row is visible");
        frame(vec![
            egui::Event::PointerMoved(group),
            click(group, egui::PointerButton::Primary, true),
        ]);
        frame(vec![click(group, egui::PointerButton::Primary, false)]);
        let popup = frame(vec![]);
        let label = |name| {
            popup
                .shapes
                .iter()
                .find_map(|shape| find_label(&shape.shape, name))
        };
        assert!(
            label("Copiar imagem").is_some(),
            "submenu items render after opening the group",
        );
        let target = label("Copiar link da mensagem")
            .expect("copy link item is in the submenu");
        frame(vec![
            egui::Event::PointerMoved(target),
            click(target, egui::PointerButton::Primary, true),
        ]);
        frame(vec![click(target, egui::PointerButton::Primary, false)]);
        frame(vec![]);
        assert!(matches!(action, Some(Action::CopyLink)));
    }

    fn reactor(
        name: &str,
        emoji: &str,
        mine: bool,
        peer_id: i64,
    ) -> rustgram_core::store::chats::ReactionPeer {
        rustgram_core::store::chats::ReactionPeer {
            peer_id,
            name: name.to_owned(),
            photo_id: String::new(),
            emoji: emoji.to_owned(),
            mine,
            date: 0,
        }
    }

    #[test]
    fn who_reacted_popup_lists_recent_reactors_with_their_reaction() {
        let ctx = egui::Context::default();
        themed_menu_font(&ctx);
        let pill = Rect::from_min_size(pos2(400.0, 300.0), vec2(60.0, 28.0));
        let entries = vec![
            reactor("Marina Costa", "🔥", false, -8001),
            reactor("Rafael Lima", "🔥", false, -8002),
            reactor("Beto", "❤", true, -8003),
        ];
        let result = std::cell::RefCell::new(None);
        let mut frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    *result.borrow_mut() = Some(who_reacted(
                        ui.ctx(),
                        pill,
                        ui.layer_id(),
                        ui.make_persistent_id("who-reacted-test"),
                        &entries,
                        false,
                        4,
                        &HashMap::new(),
                    ));
                },
            );
            out.textures_delta.clear();
            out
        };
        let click = |pos, button, pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![]);
        let popup = frame(vec![]);
        let (should_close, requests) = result.borrow().as_ref().expect("the popup ran").clone();
        assert!(!should_close, "the popup stays open without clicks");
        assert!(requests.is_empty(), "no avatars to request");
        let label = |name| {
            popup
                .shapes
                .iter()
                .find_map(|shape| find_label(&shape.shape, name))
        };
        assert!(label("Marina Costa").is_some(), "reactor rows render");
        assert!(label("Beto").is_some());
        assert!(label("❤️").is_some(), "rows carry their reaction emoji");
        assert!(
            label("+ 4 reações restantes").is_some(),
            "reactions beyond the fetched list are counted"
        );
        // A click anywhere outside dismisses it.
        frame(vec![
            egui::Event::PointerMoved(Pos2::new(60.0, 60.0)),
            click(Pos2::new(60.0, 60.0), egui::PointerButton::Primary, true),
        ]);
        frame(vec![click(
            Pos2::new(60.0, 60.0),
            egui::PointerButton::Primary,
            false,
        )]);
        let (should_close, _) = result.borrow().as_ref().expect("the popup ran").clone();
        assert!(should_close, "clicking outside closes the popup");
    }

    #[test]
    fn sticker_set_menu_offers_archive_and_remove() {
        let ctx = egui::Context::default();
        themed_menu_font(&ctx);
        let button = Rect::from_min_size(pos2(400.0, 300.0), vec2(20.0, 20.0));
        let action = std::cell::RefCell::new(None);
        let placed = std::cell::RefCell::new(button);
        let mut frame = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    if let Some(chosen) =
                        sticker_set_button(ui, egui::Id::unique("set"), "referencias", false)
                    {
                        *action.borrow_mut() = Some(chosen);
                    }
                    *placed.borrow_mut() = ui.min_rect();
                },
            );
            out.textures_delta.clear();
            out
        };
        let click = |pos, button, pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![]);
        let cursor = placed.borrow().center();
        frame(vec![
            egui::Event::PointerMoved(cursor),
            click(cursor, egui::PointerButton::Primary, true),
        ]);
        frame(vec![click(cursor, egui::PointerButton::Primary, false)]);
        let popup = frame(vec![]);
        let label = |name| {
            popup
                .shapes
                .iter()
                .find_map(|shape| find_label(&shape.shape, name))
        };
        assert!(label("Arquivar coleção").is_some(), "archive item shows");
        assert!(label("Remover coleção").is_some(), "remove item shows");
        let target = label("Remover coleção").expect("remove item is clickable");
        frame(vec![
            egui::Event::PointerMoved(target),
            click(target, egui::PointerButton::Primary, true),
        ]);
        frame(vec![click(target, egui::PointerButton::Primary, false)]);
        frame(vec![]);
        match action.borrow().as_ref() {
            Some(StickerSetAction::Remove(short_name)) => {
                assert_eq!(short_name, "referencias");
            }
            other => panic!("remove fires the remove action, got {other:?}"),
        }
        // An archived set offers the restore variant instead.
        // (Covered by the fixture screenshot; the label flips with `archived`.)
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// Drives one message menu: `open` right-clicks it, then each step's
    /// keys are sent in their own frame. Returns the chosen action, whether
    /// the menu is still open, and the shapes of the last frame.
    struct KeyMenu {
        ctx: egui::Context,
        photo: Rect,
        time: f64,
        options: fn() -> Options<'static>,
        popup_id: Option<egui::Id>,
        action: Option<Action>,
        /// An ArrowDown reached the code after the menu this frame.
        leaked_down: bool,
    }

    impl KeyMenu {
        fn new(v2: bool, options: fn() -> Options<'static>) -> Self {
            let ctx = egui::Context::default();
            theme::set_visual_v2(&ctx, v2);
            themed_menu_font(&ctx);
            Self {
                ctx,
                photo: Rect::from_min_size(pos2(80.0, 60.0), vec2(200.0, 120.0)),
                time: 0.0,
                options,
                popup_id: None,
                action: None,
                leaked_down: false,
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            let (photo, options) = (self.photo, self.options);
            let (mut popup_id, mut action, mut leaked) = (None, None, false);
            let mut out = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let response = ui.allocate_rect(photo, Sense::click());
                    popup_id = Some(egui::Popup::default_response_id(&response));
                    action = show(&response, options(), false);
                    leaked = ui.input(|i| i.key_pressed(egui::Key::ArrowDown));
                },
            );
            out.textures_delta.clear();
            self.time += 0.5;
            self.popup_id = popup_id;
            self.leaked_down = leaked;
            if action.is_some() {
                self.action = action;
            }
            out
        }

        fn open(&mut self) {
            let pos = self.photo.center();
            let click = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(vec![]);
            self.frame(vec![egui::Event::PointerMoved(pos), click(true)]);
            self.frame(vec![click(false)]);
            self.frame(vec![]);
            assert!(self.is_open(), "right click opened the menu");
        }

        fn press(&mut self, keys: &[egui::Key]) -> egui::FullOutput {
            for k in keys {
                self.frame(vec![key(*k)]);
            }
            self.frame(vec![])
        }

        fn is_open(&self) -> bool {
            egui::Popup::is_id_open(&self.ctx, self.popup_id.expect("menu drawn"))
        }
    }

    fn plain_options() -> Options<'static> {
        Options {
            failed_text: false,
            reply: true,
            edit: true,
            pin: false,
            pinned: false,
            export: false,
            copy_image: false,
            link: false,
            open_url: false,
            copy_url: false,
            forward: true,
            report: false,
            select: false,
            copy_text: false,
            copy_label: "Copiar texto",
            copy_formatted: false,
            translate: false,
            delete: false,
            delete_everyone: false,
            expand_reactions: false,
            reactions: &[],
            mine: &[],
            seen: None,
        }
    }

    fn copy_group_options() -> Options<'static> {
        Options {
            copy_text: true,
            copy_formatted: true,
            copy_image: true,
            link: true,
            ..plain_options()
        }
    }

    #[test]
    fn arrow_keys_move_through_the_message_menu_and_enter_runs_one_action() {
        for v2 in [false, true] {
            use egui::Key::{ArrowDown, ArrowUp, Enter};
            // Reply, Edit, Forward: Up from nothing wraps to the last row,
            // Down from the last row wraps to the first.
            let mut menu = KeyMenu::new(v2, plain_options);
            menu.open();
            menu.press(&[ArrowDown, ArrowDown]);
            assert!(menu.is_open() && menu.action.is_none(), "arrows only move focus");
            menu.press(&[Enter]);
            assert!(matches!(menu.action, Some(Action::Edit)), "v2={v2}: Enter runs the focused row");
            assert!(!menu.is_open(), "the action closes the menu");

            let mut menu = KeyMenu::new(v2, plain_options);
            menu.open();
            menu.press(&[ArrowUp]);
            assert!(!menu.leaked_down);
            menu.press(&[ArrowDown, Enter]);
            assert!(matches!(menu.action, Some(Action::Reply)), "v2={v2}: focus wraps around");
        }
    }

    #[test]
    fn translate_item_appears_only_when_enabled_and_returns_translate() {
        for v2 in [false, true] {
            use egui::Key::{ArrowDown, Enter};
            // Rows: Reply, Edit, Traduzir, Forward.
            let mut menu = KeyMenu::new(v2, || Options { translate: true, ..plain_options() });
            menu.open();
            menu.press(&[ArrowDown, ArrowDown, ArrowDown, Enter]);
            assert!(matches!(menu.action, Some(Action::Translate)), "v2={v2}");
            // Without the flag the third row is Forward again.
            let mut menu = KeyMenu::new(v2, plain_options);
            menu.open();
            menu.press(&[ArrowDown, ArrowDown, ArrowDown, Enter]);
            assert!(matches!(menu.action, Some(Action::Forward)), "v2={v2}");
        }
    }

    #[test]
    fn report_select_then_danger_delete_close_the_menu_like_tdesktop() {
        fn label_color(output: &egui::FullOutput, label: &str) -> Option<egui::Color32> {
            fn walk(shape: &egui::Shape, label: &str) -> Option<egui::Color32> {
                match shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.fallback_color)
                    }
                    egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| walk(s, label)),
                    _ => None,
                }
            }
            output.shapes.iter().find_map(|s| walk(&s.shape, label))
        }
        for v2 in [false, true] {
            let options = || Options {
                report: true,
                select: true,
                delete: true,
                ..plain_options()
            };
            let mut menu = KeyMenu::new(v2, options);
            menu.open();
            let output = menu.frame(vec![]);
            let y = |label| {
                output
                    .shapes
                    .iter()
                    .find_map(|s| find_label(&s.shape, label))
                    .unwrap_or_else(|| panic!("v2={v2}: {label} is shown"))
                    .y
            };
            let order = ["Encaminhar…", "Denunciar…", "Selecionar", "Selecionar até aqui", "Excluir para mim"];
            assert!(order.windows(2).all(|w| y(w[0]) < y(w[1])), "v2={v2}: {order:?}");
            let danger = theme::current(&menu.ctx).photo_menu.danger;
            assert_eq!(label_color(&output, "Excluir para mim"), Some(danger), "v2={v2}");
            // Up from nothing wraps to the last row: Delete.
            menu.press(&[egui::Key::ArrowUp, egui::Key::Enter]);
            assert!(matches!(menu.action, Some(Action::Delete)), "v2={v2}");
        }
    }

    #[test]
    fn v2_copy_submenu_and_parent_share_glass_surface() {
        let mut menu = KeyMenu::new(true, copy_group_options);
        menu.open();
        let initial = menu.frame(vec![]);
        let copy = initial.shapes.iter()
            .find_map(|s| find_label(&s.shape, "Copiar")).unwrap();
        menu.frame(vec![egui::Event::PointerMoved(copy)]);
        let _ = menu.frame(vec![]);
        let output = menu.frame(vec![]);
        let surface = theme::current(&menu.ctx).photo_menu.background.to_opaque();
        let backgrounds: Vec<_> = output.shapes.iter().filter_map(|s| {
            let egui::Shape::Vec(layers) = &s.shape else { return None };
            let egui::Shape::Rect(rect) = layers.last()? else { return None };
            (rect.fill == surface).then_some(rect.rect)
        }).collect();
        for label in ["Copiar", "Copiar imagem"] {
            let pos = output.shapes.iter().find_map(|s| find_label(&s.shape, label)).unwrap();
            assert!(backgrounds.iter().any(|rect| rect.contains(pos)), "{label}: {backgrounds:?}");
        }
    }

    #[test]
    fn pointer_leaving_copy_group_closes_submenu() {
        let mut menu = KeyMenu::new(true, copy_group_options);
        menu.open();
        let label = |out: &egui::FullOutput, text: &str| {
            out.shapes.iter().find_map(|s| find_label(&s.shape, text))
        };
        let initial = menu.frame(vec![]);
        let copy = label(&initial, "Copiar").unwrap();
        menu.frame(vec![egui::Event::PointerMoved(copy)]);
        let opened = menu.frame(vec![]);
        assert!(label(&opened, "Copiar imagem").is_some());
        let reply = label(&opened, "Responder").unwrap();
        menu.frame(vec![egui::Event::PointerMoved(reply)]);
        assert!(label(&menu.frame(vec![]), "Copiar imagem").is_none());
        assert!(menu.action.is_none());
    }

    #[test]
    fn escape_leaves_a_submenu_without_running_an_action() {
        use egui::Key::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Enter, Escape};
        // V2: Reply, Edit, Copiar ▸ (four targets), Forward.
        // V1: Reply, Edit, Copiar texto, Copiar link, Mais opções ▸ (two), Forward.
        for (v2, to_group, target) in [(true, 3, "Copiar imagem"), (false, 5, "Copiar imagem")] {
            let mut menu = KeyMenu::new(v2, copy_group_options);
            menu.open();
            menu.press(&vec![ArrowDown; to_group]);
            let shapes = menu.press(&[Enter]);
            let visible = |out: &egui::FullOutput, label: &str| {
                out.shapes.iter().any(|shape| find_label(&shape.shape, label).is_some())
            };
            assert!(visible(&shapes, target), "v2={v2}: Enter opens the group");
            assert!(menu.action.is_none(), "opening a group runs nothing");

            let shapes = menu.press(&[Escape]);
            assert!(!visible(&shapes, target), "v2={v2}: Escape closes the submenu");
            assert!(menu.is_open(), "the message menu stays open");
            assert!(menu.action.is_none(), "Escape runs nothing");

            // Focus went back to the group row: Right re-enters its submenu
            // once open, Left leaves it, Enter on the row reopens it, and
            // Down then Enter picks the second submenu row.
            menu.press(&[Enter, ArrowLeft]);
            assert!(menu.is_open() && menu.action.is_none());
            menu.press(&[Enter]);
            menu.press(&[ArrowDown, ArrowUp, ArrowRight, ArrowDown]);
            assert!(menu.action.is_none(), "v2={v2}: moving runs nothing");
            menu.press(&[Enter]);
            assert!(
                matches!(menu.action, Some(Action::CopyFormatted | Action::CopyImage)),
                "v2={v2}: Enter picks the focused submenu row",
            );
            // The second submenu row: V2 lists text first, V1 formatted.
            let second = if v2 { Action::CopyFormatted } else { Action::CopyImage };
            assert_eq!(
                std::mem::discriminant(menu.action.as_ref().unwrap()),
                std::mem::discriminant(&second),
            );
        }
    }

    #[test]
    fn arrow_keys_pass_through_while_no_menu_is_open() {
        let mut menu = KeyMenu::new(false, plain_options);
        menu.frame(vec![]);
        menu.frame(vec![key(egui::Key::ArrowDown)]);
        assert!(menu.leaked_down, "a closed menu leaves the arrows alone");
        assert!(menu.action.is_none());
    }

    #[test]
    fn seen_label_pluralizes() {
        assert_eq!(seen_label(0), "Ninguém viu");
        assert_eq!(seen_label(1), "1 visualizou");
        assert_eq!(seen_label(5), "5 visualizaram");
    }

    #[test]
    fn seen_eligibility_follows_telegram_rules() {
        let day = 24 * 3600;
        assert!(seen_eligible(true, true, Some(100), day));
        assert!(seen_eligible(true, true, None, 7 * day));
        assert!(!seen_eligible(false, true, Some(5), 0));
        assert!(!seen_eligible(true, false, Some(5), 0));
        assert!(!seen_eligible(true, true, Some(101), 0));
        assert!(!seen_eligible(true, true, Some(5), 7 * day + 1));
    }

    #[test]
    fn seen_when_names_today_and_yesterday() {
        let at = |d, h| chrono::NaiveDate::from_ymd_opt(2026, 12, d).unwrap().and_hms_opt(h, 5, 0).unwrap();
        assert_eq!(seen_when(at(9, 14), at(9, 18)), "hoje às 14:05");
        assert_eq!(seen_when(at(8, 20), at(9, 18)), "ontem às 20:05");
        assert_eq!(seen_when(at(3, 9), at(9, 18)), "03/12 às 09:05");
    }
}

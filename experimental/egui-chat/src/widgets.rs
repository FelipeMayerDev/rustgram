//! Telegram-style widgets shared by the list, the history and the composer.

use eframe::egui::{
    self, Align2, Color32, Pos2, Sense, Stroke, Ui, pos2, vec2,
};

use crate::appearance;
use crate::theme::{self, Theme};
use crate::icons::{self, Icon};

/// A tdesktop popup menu: rows of icon + label, separators, hover, danger colour.
pub fn menu<F: FnOnce(&mut Menu)>(
    ui: &mut Ui,
    response: &egui::Response,
    force_open: bool,
    add: F,
) {
    let theme = theme::current(ui.ctx());
    let style = theme.photo_menu;
    let frame = egui::Frame::popup(&ui.ctx().global_style())
        .fill(style.background)
        .inner_margin(egui::Margin::same(5))
        .corner_radius(style.corner_radius)
        .stroke(Stroke::new(1.0, style.border));
    let ctx = ui.ctx();
    let id = egui::Popup::default_response_id(response);
    // A context menu stays where the pointer was when it opened. One forced
    // open without a pointer has no such place, and egui would never show
    // it: anchor it to the widget instead.
    let unplaced = if force_open {
        ctx.pointer_hover_pos().is_none()
    } else {
        egui::Popup::is_id_open(ctx, id) && egui::Popup::position_of_id(ctx, id).is_none()
    };
    let popup = egui::Popup::context_menu(response);
    let popup = if force_open {
        popup.open_memory(Some(egui::SetOpenCommand::Bool(true)))
    } else {
        popup
    };
    let popup = if unplaced { popup.anchor(response.rect) } else { popup };
    popup
        .width(style.width)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .frame(frame)
        .show(|ui| {
            ui.set_min_width(style.width - 10.0);
            ui.spacing_mut().item_spacing = vec2(0.0, 1.0);
            add(&mut Menu { ui, theme });
        });
}

#[must_use = "menu rows return true when clicked"]
pub struct Menu<'a> {
    ui: &'a mut Ui,
    theme: Theme,
}

impl<'a> Menu<'a> {
    /// Rows drawn straight into `ui`, for a popup egui already framed.
    pub fn new(ui: &'a mut Ui) -> Self {
        let theme = theme::current(ui.ctx());
        Menu { ui, theme }
    }
}

impl Menu<'_> {
    pub fn item(&mut self, icon: Icon, label: &str) -> bool {
        self.item_colored(Some(icon), label, false, None)
    }

    /// A row that stays visible but greyed out and inert while `enabled` is
    /// false, explaining why in `disabled_hint` on hover.
    pub fn item_enabled(&mut self, icon: Icon, label: &str, enabled: bool, disabled_hint: &str) -> bool {
        self.row_enabled(Some(icon), label, enabled, false, disabled_hint)
    }

    /// A red [`Self::item_enabled`], like tdesktop's "Mute forever".
    pub fn danger_enabled(&mut self, icon: Icon, label: &str, enabled: bool, disabled_hint: &str) -> bool {
        self.row_enabled(Some(icon), label, enabled, true, disabled_hint)
    }

    /// An icon-less [`Self::item_enabled`], for choices inside a submenu.
    pub fn choice_enabled(&mut self, label: &str, enabled: bool, disabled_hint: &str) -> bool {
        self.row_enabled(None, label, enabled, false, disabled_hint)
    }

    /// Small muted text that wraps inside the menu, like an offline notice.
    pub fn note(&mut self, text: &str) {
        let style = self.theme.photo_menu;
        let font = appearance::themed_font(self.ui.ctx(), appearance::STYLE_SMALL);
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(MENU_TEXT_ONLY_X as i8, 4))
            .show(self.ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(text).font(font).color(style.muted)).wrap());
            });
    }

    fn row_enabled(&mut self, icon: Option<Icon>, label: &str, enabled: bool, danger: bool, disabled_hint: &str) -> bool {
        if enabled {
            return self.item_colored(icon, label, danger, None);
        }
        let style = self.theme.photo_menu;
        let (row, response) = self
            .ui
            .allocate_exact_size(vec2(self.ui.available_width(), style.row_height), Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, false, label));
        response.on_hover_text(disabled_hint);
        let painter = self.ui.painter();
        if let Some(icon) = icon {
            icons::draw(painter, Pos2::new(row.left() + 18.0, row.center().y), icon, 17.0, style.muted);
        }
        painter.text(
            Pos2::new(row.left() + menu_label_x(icon.is_some()), row.center().y),
            Align2::LEFT_CENTER,
            label,
            appearance::themed_font(self.ui.ctx(), appearance::STYLE_MENU),
            style.muted,
        );
        false
    }

    pub fn item_with_shortcut(&mut self, icon: Icon, label: &str, shortcut: &str) -> bool {
        self.item_colored(Some(icon), label, false, Some(shortcut))
    }

    pub fn danger(&mut self, icon: Icon, label: &str) -> bool {
        self.item_colored(Some(icon), label, true, None)
    }

    /// A row like [`Self::item`] with a trailing arrow that opens a nested
    /// menu of the same look. egui's [`SubMenu`] keeps the behaviour: hover,
    /// click, Enter or Right open it, Left or Esc go back.
    ///
    /// [`SubMenu`]: egui::containers::menu::SubMenu
    pub fn submenu<R>(
        &mut self,
        icon: Icon,
        label: &str,
        add_contents: impl FnOnce(&mut Menu) -> R,
    ) -> Option<R> {
        use egui::containers::menu::{MenuConfig, MenuState, SubMenu, SubMenuButton};
        let theme = self.theme;
        let style = theme.photo_menu;
        let colors = theme.colors;
        let (row, response) = self
            .ui
            .allocate_exact_size(vec2(self.ui.available_width(), style.row_height), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        let submenu_id = SubMenu::id_from_widget_id(response.id);
        let open = MenuState::from_ui(self.ui, |state, _| state.open_item == Some(submenu_id));
        let active = open || response.hovered() || response.has_focus();
        let painter = self.ui.painter();
        if active {
            painter.rect_filled(row, style.row_radius, style.hover);
        }
        let icon_color = if active { colors.menu_icon_fg_over } else { colors.menu_icon_fg };
        icons::draw(painter, Pos2::new(row.left() + 18.0, row.center().y), icon, 17.0, icon_color);
        painter.text(
            Pos2::new(row.left() + menu_label_x(true), row.center().y),
            Align2::LEFT_CENTER,
            label,
            appearance::themed_font(self.ui.ctx(), appearance::STYLE_MENU),
            colors.window_fg,
        );
        painter.add(SubMenuButton::arrow_shape(submenu_arrow_rect(row), icon_color));

        // The nested popup gets the same frame as `menu`.
        let config = MenuConfig::find(self.ui).style(move |s: &mut egui::Style| {
            egui::containers::menu::menu_style(s);
            s.visuals.window_fill = style.background;
            s.visuals.window_stroke = Stroke::new(1.0, style.border);
            s.visuals.menu_corner_radius = style.corner_radius.into();
            s.spacing.menu_margin = egui::Margin::same(5);
        });
        SubMenu::new()
            .config(config)
            .show(self.ui, &response, |ui| {
                // Full-width rows otherwise expand to egui’s default 600-point popup.
                ui.set_width(SUBMENU_WIDTH);
                ui.spacing_mut().item_spacing = vec2(0.0, 1.0);
                add_contents(&mut Menu { ui, theme })
            })
            .map(|inner| inner.inner)
    }

    fn item_colored(
        &mut self,
        icon: Option<Icon>,
        label: &str,
        danger: bool,
        shortcut: Option<&str>,
    ) -> bool {
        let style = self.theme.photo_menu;
        let colors = self.theme.colors;
        let (row, response) = self
            .ui
            .allocate_exact_size(vec2(self.ui.available_width(), style.row_height), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        let active = response.hovered() || response.has_focus();
        let painter = self.ui.painter();
        if active {
            painter.rect_filled(row, style.row_radius, style.hover);
        }
        let icon_color = if danger {
            style.danger
        } else if active {
            colors.menu_icon_fg_over
        } else {
            colors.menu_icon_fg
        };
        if let Some(icon) = icon {
            icons::draw(
                painter,
                Pos2::new(row.left() + 18.0, row.center().y),
                icon,
                17.0,
                icon_color,
            );
        }
        painter.text(
            Pos2::new(row.left() + menu_label_x(icon.is_some()), row.center().y),
            Align2::LEFT_CENTER,
            label,
            appearance::themed_font(self.ui.ctx(), appearance::STYLE_MENU),
            if danger { style.danger } else { colors.window_fg },
        );
        if let Some(shortcut) = shortcut {
            painter.text(
                Pos2::new(row.right() - 18.0, row.center().y),
                Align2::RIGHT_CENTER,
                shortcut,
                appearance::themed_font(self.ui.ctx(), appearance::STYLE_SMALL),
                style.muted,
            );
        }
        if response.clicked() {
            self.ui.close();
            true
        } else {
            false
        }
    }

    pub fn separator(&mut self) {
        let (rect, _) = self
            .ui
            .allocate_exact_size(vec2(self.ui.available_width(), 7.0), Sense::hover());
        self.ui.painter().hline(
            (rect.left() + 6.0)..=(rect.right() - 6.0),
            rect.center().y,
            Stroke::new(1.0, self.theme.colors.divider),
        );
    }
}

/// Label start of a menu row: after the icon column, or near the edge for
/// text-only submenu choices.
const MENU_TEXT_ONLY_X: f32 = 14.0;
const SUBMENU_WIDTH: f32 = 190.0;

fn menu_label_x(has_icon: bool) -> f32 {
    if has_icon { 38.0 } else { MENU_TEXT_ONLY_X }
}

/// The submenu arrow sits where `item_with_shortcut` ends its shortcut.
fn submenu_arrow_rect(row: egui::Rect) -> egui::Rect {
    egui::Rect::from_center_size(pos2(row.right() - 18.0, row.center().y), vec2(12.0, 12.0))
}

/// Unread counter pill: accent for chats, faded without background for
/// muted ones, "99+" above 99.
pub fn badge(p: &egui::Painter, right: f32, center_y: f32, count: i32, muted: bool, theme: Theme) {
    let Some(label) = badge_label(count) else {
        return;
    };
    let font = appearance::themed_font(p.ctx(), appearance::STYLE_BADGE);
    let width = badge_width(p, count).unwrap_or(theme::BADGE_HEIGHT);
    let rect = egui::Rect::from_min_size(
        Pos2::new(right - width, center_y - theme::BADGE_HEIGHT * 0.5),
        vec2(width, theme::BADGE_HEIGHT),
    );
    let (bg, fg) = if muted {
        // tdesktop `dialogsUnreadBgMuted`: gray pill, same white count.
        (theme.colors.dialogs_unread_bg_muted, Color32::WHITE)
    } else {
        (theme.colors.dialogs_unread_bg, Color32::WHITE)
    };
    p.rect_filled(rect, theme::BADGE_CORNER_RADIUS, bg);
    p.text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
}

/// tdesktop `dialogsUnreadReaction`: an 18 px heart icon for unseen
/// reactions (no badge circle). Returns the width it took.
pub fn reaction_badge(p: &egui::Painter, right: f32, center_y: f32, color: Color32) -> f32 {
    const SIZE: f32 = 18.0;
    paint_heart(p, Pos2::new(right - SIZE * 0.5, center_y + 0.5), 7.0, color);
    SIZE
}

/// A filled heart (the classic parametric curve) of half-width `r`.
pub fn paint_heart(p: &egui::Painter, center: Pos2, r: f32, color: Color32) {
    let scale = r / 16.0;
    let points: Vec<Pos2> = (0..48)
        .map(|i| {
            let t = i as f32 / 48.0 * std::f32::consts::TAU;
            let x = 16.0 * t.sin().powi(3);
            let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
            center + vec2(x * scale, -y * scale - 1.5 * scale)
        })
        .collect();
    // The notch makes it non-convex: fan the fill from the center, then
    // stroke the outline for anti-aliasing.
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, color);
    for point in &points {
        mesh.colored_vertex(*point, color);
    }
    let n = points.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    p.add(mesh);
    p.add(egui::Shape::closed_line(points, egui::Stroke::new(0.8, color)));
}

pub fn badge_width(p: &egui::Painter, count: i32) -> Option<f32> {
    let label = badge_label(count)?;
    let font = appearance::themed_font(p.ctx(), appearance::STYLE_BADGE);
    let text_w = p.layout_no_wrap(label, font, Color32::WHITE).size().x;
    Some((text_w + 13.0).max(theme::BADGE_HEIGHT))
}

/// A tdesktop folder tab: label, 2px `activeLineFg` underline when selected,
/// and the unread pill after the label.
pub fn tab(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    unread: i32,
    theme: Theme,
) -> egui::Response {
    let colors = theme.colors;
    let font = appearance::themed_font(ui.ctx(), appearance::STYLE_SMALL);
    let text_width = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), colors.window_fg)
        .size()
        .x;
    let pill = if unread > 0 {
        badge_width(ui.painter(), unread).unwrap_or(19.0) + 5.0
    } else {
        0.0
    };
    let width = text_width + pill + 16.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Tab, selected, label));
    let text_color = if selected {
        colors.window_fg
    } else {
        colors.window_sub_text_fg
    };
    let text_left = rect.left() + 8.0;
    ui.painter().text(
        pos2(text_left, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        text_color,
    );
    if unread > 0 {
        badge(
            ui.painter(),
            text_left + text_width + pill - 2.0,
            rect.center().y,
            unread,
            false,
            theme,
        );
    }
    if selected {
        ui.painter().hline(
            text_left..=(text_left + text_width),
            rect.bottom() - 1.0,
            Stroke::new(2.0, colors.active_line_fg),
        );
    }
    response
}

fn badge_label(count: i32) -> Option<String> {
    match count {
        ..=0 => None,
        1..=99 => Some(count.to_string()),
        _ => Some("99+".to_owned()),
    }
}

/// Round icon button like tdesktop's `IconButton`: hover circle and hover colour.
pub fn icon_button(
    ui: &mut Ui,
    rect: egui::Rect,
    id: &'static str,
    icon: Icon,
    size: f32,
    enabled: bool,
) -> egui::Response {
    let theme = theme::current(ui.ctx());
    let colors = theme.colors;
    let response = ui.interact(
        rect,
        ui.scope_id().with(id),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let hovered = enabled && (response.hovered() || response.is_pointer_button_down_on());
    if hovered {
        ui.painter()
            .circle_filled(rect.center(), theme::ICON_BUTTON_HOVER_RADIUS, colors.dialogs_bg_over);
    }
    icons::draw(
        ui.painter(),
        rect.center(),
        icon,
        size,
        if !enabled {
            colors.menu_icon_fg.gamma_multiply(0.45)
        } else if hovered {
            colors.menu_icon_fg_over
        } else {
            colors.menu_icon_fg
        },
    );
    response
}

/// Formats a widget tooltip with its action label and active shortcut binding.
pub fn shortcut_hint(label: &str, binding: &crate::shortcuts::ShortcutBinding) -> String {
    format!("{label}{}{}", theme::SHORTCUT_HINT_SEPARATOR, binding.display_label())
}

/// Round icon button with a themed tooltip hint.
#[allow(dead_code)]
pub fn icon_button_with_hint(
    ui: &mut Ui,
    rect: egui::Rect,
    id: &'static str,
    icon: Icon,
    size: f32,
    enabled: bool,
    hint: &str,
) -> egui::Response {
    appearance::on_hover_text(icon_button(ui, rect, id, icon, size, enabled), hint)
}

/// The composer's rightmost button: blue send icon when there is something to send.
pub fn send_button(ui: &mut Ui, rect: egui::Rect, icon: Icon, enabled: bool) -> bool {
    let theme = theme::current(ui.ctx());
    let response = ui.interact(
        rect,
        ui.scope_id().with("composer-send"),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let hovered = enabled && (response.hovered() || response.is_pointer_button_down_on());
    if hovered {
        ui.painter()
            .circle_filled(rect.center(), theme::ICON_BUTTON_HOVER_RADIUS, theme.colors.dialogs_bg_over);
    }
    icons::draw(
        ui.painter(),
        rect.center(),
        icon,
        22.0,
        if enabled {
            theme.colors.window_bg_active
        } else {
            theme.colors.menu_icon_fg
        },
    );
    response.clicked()
}

/// A pill-shaped tdesktop `RoundButton` (blue when `active`).
pub fn round_button(ui: &mut Ui, text: &str, active: bool) -> egui::Response {
    let theme = theme::current(ui.ctx());
    let fill = if active {
        theme.colors.active_button_bg
    } else {
        theme.colors.filter_input_inactive_bg
    };
    let response = ui.add(
        egui::Button::new(
            egui::RichText::new(text)
                .color(if active { Color32::WHITE } else { theme.colors.window_active_text_fg })
                .strong(),
        )
        .fill(fill)
        .corner_radius(theme::ROUND_BUTTON_CORNER_RADIUS)
        .min_size(vec2(0.0, theme::ROUND_BUTTON_MIN_HEIGHT)),
    );
    if response.hovered() {
        ui.painter()
            .rect_filled(response.rect, theme::ROUND_BUTTON_CORNER_RADIUS, Color32::from_white_alpha(16));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_label_saturates_at_99_and_hides_at_zero() {
        assert_eq!(badge_label(0), None);
        assert_eq!(badge_label(7).as_deref(), Some("7"));
        assert_eq!(badge_label(100).as_deref(), Some("99+"));
    }

    #[test]
    fn shortcut_hint_uses_theme_separator_token() {
        let binding = crate::shortcuts::ShortcutBinding::new("F", true, false, false);
        assert_eq!(shortcut_hint("Search", &binding), "Search · Ctrl+F");
    }

    #[derive(Default)]
    struct MuteMenuProbe {
        item_height: f32,
        submenu_row: Option<egui::Rect>,
        choice_row: Option<egui::Rect>,
        chosen: bool,
        popup: Option<egui::Id>,
    }

    fn mute_menu_frame(
        ctx: &egui::Context,
        force_open: bool,
        events: Vec<egui::Event>,
        probe: &mut MuteMenuProbe,
    ) {
        let screen = egui::Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        probe.choice_row = None;
        let mut out = ctx.run_ui(
            egui::RawInput { screen_rect: Some(screen), events, ..Default::default() },
            |ui| {
                let anchor = egui::Rect::from_min_size(pos2(20.0, 20.0), vec2(120.0, 30.0));
                let response = ui.allocate_rect(anchor, Sense::click());
                probe.popup = Some(egui::Popup::default_response_id(&response));
                menu(ui, &response, force_open, |items| {
                    let top = items.ui.cursor().min.y;
                    let _ = items.item(Icon::Mute, "Arquivar");
                    let middle = items.ui.cursor().min.y;
                    probe.item_height = middle - top;
                    let mut row = None;
                    let _ = items.submenu(Icon::Mute, "Silenciar por", |choices| {
                        let top = choices.ui.cursor().min.y;
                        if choices.choice_enabled("1 hora", true, "") {
                            probe.chosen = true;
                        }
                        let rect = choices.ui.min_rect();
                        row = Some(egui::Rect::from_x_y_ranges(rect.x_range(), top..=choices.ui.cursor().min.y));
                    });
                    let rect = items.ui.min_rect();
                    probe.submenu_row = Some(egui::Rect::from_x_y_ranges(rect.x_range(), middle..=items.ui.cursor().min.y));
                    probe.choice_row = row;
                });
            },
        );
        out.textures_delta.clear();
    }

    fn menu_test_context() -> egui::Context {
        let ctx = egui::Context::default();
        ctx.all_styles_mut(|style| {
            for name in [appearance::STYLE_MENU, appearance::STYLE_SMALL] {
                style
                    .text_styles
                    .insert(egui::TextStyle::Name(name.into()), egui::FontId::proportional(13.0));
            }
        });
        ctx
    }

    fn click_at(pos: Pos2) -> Vec<egui::Event> {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        vec![egui::Event::PointerMoved(pos), button(true), button(false)]
    }

    #[test]
    fn mute_submenu_row_matches_items_and_opens_on_hover_to_choose() {
        let ctx = menu_test_context();
        let mut probe = MuteMenuProbe::default();
        mute_menu_frame(&ctx, true, vec![], &mut probe);
        mute_menu_frame(&ctx, false, vec![], &mut probe);
        assert_eq!(probe.submenu_row.unwrap().height(), probe.item_height, "same height as plain rows");
        assert!(probe.choice_row.is_none(), "closed until hovered");

        let hover = vec![egui::Event::PointerMoved(probe.submenu_row.unwrap().center())];
        mute_menu_frame(&ctx, false, hover, &mut probe);
        mute_menu_frame(&ctx, false, vec![], &mut probe);
        let choice = probe.choice_row.expect("hover opens the submenu");
        assert_eq!(choice.height(), probe.item_height, "choices use the same row height");

        mute_menu_frame(&ctx, false, click_at(choice.center()), &mut probe);
        mute_menu_frame(&ctx, false, vec![], &mut probe);
        assert!(probe.chosen, "clicking a duration chooses it");
        assert!(!egui::Popup::is_id_open(&ctx, probe.popup.unwrap()), "choosing closes the menu");
    }

    #[test]
    fn mute_submenu_opens_on_click_and_escape_closes_it() {
        let ctx = menu_test_context();
        let mut probe = MuteMenuProbe::default();
        mute_menu_frame(&ctx, true, vec![], &mut probe);
        mute_menu_frame(&ctx, false, vec![], &mut probe);
        mute_menu_frame(&ctx, false, click_at(probe.submenu_row.unwrap().center()), &mut probe);
        mute_menu_frame(&ctx, false, vec![], &mut probe);
        assert!(probe.choice_row.is_some(), "click opens the submenu");
        assert!(!probe.chosen);

        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        mute_menu_frame(&ctx, false, vec![escape], &mut probe);
        mute_menu_frame(&ctx, false, vec![], &mut probe);
        assert!(probe.choice_row.is_none(), "Esc closes the submenu");
        assert!(!probe.chosen);
    }

    #[test]
    fn submenu_arrow_and_labels_line_up_with_menu_rows() {
        let row = egui::Rect::from_min_size(pos2(10.0, 0.0), vec2(200.0, 34.0));
        let arrow = submenu_arrow_rect(row);
        assert_eq!(arrow.center(), pos2(192.0, 17.0), "where shortcuts end");
        assert_eq!(menu_label_x(true), 38.0);
        assert!(menu_label_x(false) < menu_label_x(true));
    }
}

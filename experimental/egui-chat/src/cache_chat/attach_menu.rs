//! The paperclip menu of both visuals and the windows it opens: article,
//! location and music. Files keep going through the send-files box.

use std::collections::HashMap;
use std::ops::Range;
use std::time::Instant;

use eframe::egui::{self, Align2, Color32, Rect, RichText, Stroke, Ui, pos2, vec2};
use rustgram_core::map::{MAX_ZOOM, Place};
use rustgram_core::store::chats::MessageRow;
use rustgram_core::{markdown, markup};

use super::{CacheChat, PollComposer, Request, TextSend, drawer_row, media_grid};
use crate::appearance;
use crate::icons::{self, Icon};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    Media,
    File,
    Poll,
    Article,
    Location,
    Music,
}

/// What the paperclip opened.
#[derive(Default)]
pub(super) struct Attach {
    /// Picked in the menu, opened after the composer is drawn.
    pub(super) choice: Option<Choice>,
    window: Option<(i64, Window)>,
    /// Unsent articles, by chat.
    articles: HashMap<i64, String>,
    /// Where the map was left.
    last_place: Option<([f64; 2], u8)>,
    sequence: u64,
}

enum Window {
    Article,
    Location(MapPicker),
    Music(MusicPicker),
}

/// tdesktop's paperclip: the menu opens under the pointer and goes away when
/// the pointer leaves both.
pub(super) fn menu(button: &egui::Response, can_poll: bool, poll_enabled: bool) -> Option<Choice> {
    let ctx = &button.ctx;
    let id = egui::Popup::default_response_id(button);
    let hover = button.hovered() && !ctx.input(|i| i.pointer.any_down()) && !egui::Popup::is_any_open(ctx);
    let open = (button.clicked() || hover).then_some(egui::SetOpenCommand::Bool(true));
    let mut choice = None;
    let shown = egui::Popup::menu(button).width(200.0).open_memory(open).show(|ui| {
        for (id, icon, label, picked, enabled) in [
            ("at-media", Icon::AttachPhoto, "Foto ou vídeo", Choice::Media, true),
            ("at-file", Icon::AttachFile, "Documento", Choice::File, true),
            ("at-poll", Icon::AttachPoll, "Enquete", Choice::Poll, poll_enabled),
            ("at-article", Icon::Article, "Artigo", Choice::Article, true),
            ("at-location", Icon::AttachLocation, "Localização", Choice::Location, true),
            ("at-music", Icon::AttachMusic, "Música", Choice::Music, true),
        ] {
            if (picked != Choice::Poll || can_poll)
                && drawer_row(ui, id, icon, label, enabled, None, false, 1.0, None).clicked()
            {
                choice = Some(picked);
                ui.close();
            }
        }
    });
    // When the pointer was last over the button or the menu; a menu opened by
    // the keyboard has no such time and stays.
    let seen = id.with("pointer-inside");
    let Some(shown) = shown else {
        ctx.data_mut(|data| data.remove::<f64>(seen));
        return choice;
    };
    let now = ctx.input(|i| i.time);
    let zone = shown.response.rect.union(button.rect).expand(8.0);
    if ctx.pointer_latest_pos().is_some_and(|at| zone.contains(at)) {
        ctx.data_mut(|data| data.insert_temp(seen, now));
    } else if let Some(last) = ctx.data(|data| data.get_temp::<f64>(seen)) {
        if now - last > 0.3 {
            egui::Popup::close_id(ctx, id);
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    choice
}

fn window<R>(ctx: &egui::Context, id: &str, width: f32, add: impl FnOnce(&mut Ui) -> R) -> egui::ModalResponse<R> {
    let colors = crate::theme::current(ctx).colors;
    let frame = egui::Frame::popup(&ctx.global_style())
        .fill(colors.window_bg)
        .inner_margin(egui::Margin::same(18))
        .corner_radius(10)
        .stroke(Stroke::new(1.0, colors.border));
    egui::Modal::new(egui::Id::unique(id)).frame(frame).backdrop_color(Color32::from_black_alpha(160)).show(ctx, |ui| {
        ui.set_width(width.min(ctx.content_rect().width() - 60.0));
        add(ui)
    })
}

fn title(ui: &mut Ui, text: &str) {
    let font = appearance::themed_font(ui.ctx(), appearance::STYLE_TITLE);
    ui.label(RichText::new(text).font(font).color(crate::theme::current(ui.ctx()).colors.window_fg));
    ui.add_space(10.0);
}

/// Cancel at the left, the accent button at the right. True when sent.
fn footer(ui: &mut Ui, label: &str, enabled: bool) -> bool {
    let colors = crate::theme::current(ui.ctx()).colors;
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.add(egui::Button::new("Cancelar").min_size(vec2(90.0, 32.0))).clicked() {
            ui.close();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let button = egui::Button::new(RichText::new(label).strong().color(colors.active_button_fg))
                .fill(colors.active_button_bg)
                .min_size(vec2(110.0, 32.0));
            ui.add_enabled(enabled, button).clicked()
        })
        .inner
    })
    .inner
}

// ---- Article ---------------------------------------------------------------

/// Telegram's limit for one message, in UTF-16 units.
const ARTICLE_LIMIT: usize = 4095;

#[derive(Clone, Copy)]
enum Edit {
    /// Marks around the selection, taken away when they are already there.
    Wrap(&'static str, &'static str),
    /// A mark at the start of every selected line, in place of another one.
    Line(&'static str),
    Insert(&'static str),
}

/// Applies `edit` to the characters `at` of `text`; returns the new selection.
fn edit(text: &mut String, at: Range<usize>, edit: Edit) -> Range<usize> {
    let byte = |text: &str, at: usize| text.char_indices().nth(at).map_or(text.len(), |(byte, _)| byte);
    let (start, end) = (byte(text, at.start), byte(text, at.end));
    match edit {
        Edit::Wrap(open, close) => {
            if text[..start].ends_with(open) && text[end..].starts_with(close) {
                text.replace_range(end..end + close.len(), "");
                text.replace_range(start - open.len()..start, "");
                let by = open.chars().count();
                return at.start - by..at.end - by;
            }
            text.insert_str(end, close);
            text.insert_str(start, open);
            let by = open.chars().count();
            at.start + by..at.end + by
        }
        Edit::Line(mark) => {
            let first = text[..start].rfind('\n').map_or(0, |at| at + 1);
            let last = text[end..].find('\n').map_or(text.len(), |at| end + at);
            let lines: Vec<String> = text[first..last]
                .split('\n')
                .map(|line| {
                    let bare = line.trim_start_matches('#').trim_start_matches(['>', '-', ' ']);
                    if line == format!("{mark}{bare}") { bare.to_owned() } else { format!("{mark}{bare}") }
                })
                .collect();
            let lines = lines.join("\n");
            text.replace_range(first..last, &lines);
            let end = text[..first].chars().count() + lines.chars().count();
            end..end
        }
        Edit::Insert(piece) => {
            text.insert_str(end, piece);
            let end = at.end + piece.chars().count();
            end..end
        }
    }
}

const TABLE: &str = "\n\n| Coluna | Coluna |\n| --- | --- |\n| texto | texto |\n\n";

/// The formatting picked, and whether the bin was clicked.
fn article_toolbar(ui: &mut Ui, some: bool) -> (Option<Edit>, bool) {
    let (mut picked, mut erase) = (None, false);
    let rows = |ui: &mut Ui, picked: &mut Option<Edit>, rows: &[(&str, Edit)]| {
        ui.set_min_width(150.0);
        for (label, edit) in rows {
            if ui.button(*label).clicked() {
                *picked = Some(*edit);
                ui.close();
            }
        }
    };
    ui.horizontal(|ui| {
        let styles = ui.button(RichText::new("Aa").strong());
        egui::Popup::menu(&styles).show(|ui| {
            rows(ui, &mut picked, &[
                ("Título 1", Edit::Line("# ")),
                ("Título 2", Edit::Line("## ")),
                ("Título 3", Edit::Line("### ")),
                ("Texto", Edit::Line("")),
                ("Citação", Edit::Line("> ")),
                ("Bloco de código", Edit::Wrap("\n```\n", "\n```\n")),
                ("Divisor", Edit::Insert("\n\n---\n\n")),
            ]);
        });
        for (label, hint, action) in [
            (RichText::new("B").strong(), "Negrito", Edit::Wrap("**", "**")),
            (RichText::new("I").italics(), "Itálico", Edit::Wrap("*", "*")),
            (RichText::new("S").strikethrough(), "Tachado", Edit::Wrap("~~", "~~")),
            (RichText::new("</>").monospace(), "Código", Edit::Wrap("`", "`")),
            (RichText::new("•"), "Lista", Edit::Line("- ")),
            (RichText::new("Tabela"), "Inserir uma tabela", Edit::Insert(TABLE)),
            (RichText::new("Link"), "Link", Edit::Wrap("[", "](https://)")),
        ] {
            if ui.button(label).on_hover_text(hint).clicked() {
                picked = Some(action);
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (_, rect) = ui.allocate_space(vec2(28.0, 24.0));
            erase = crate::widgets::icon_button(ui, rect, "article-erase", Icon::Delete, 19.0, some)
                .on_hover_text("Apagar tudo")
                .clicked();
        });
    });
    (picked, erase)
}

/// The source with its formatting drawn over it, marks included.
fn article_job(ctx: &egui::Context, text: &str, width: f32) -> egui::text::LayoutJob {
    let colors = crate::theme::current(ctx).colors;
    let mut spans = markdown::spans(text);
    let byte = |at: i32| {
        let mut left = at;
        let next = |c: char| { left -= c.len_utf16() as i32; left < 0 };
        text.char_indices().zip(text.chars().map(next)).find(|(_, past)| *past).map_or(text.len(), |((byte, _), _)| byte)
    };
    // The composer's layout knows no headings and leaves quotes plain.
    let mut extra = Vec::new();
    for span in &mut spans {
        let range = byte(span.offset)..byte(span.offset + span.length);
        // It also joins pieces that look the same, so each gets a style.
        let (kind, scale, color) = match span.kind.as_str() {
            "heading1" => ("bold", 1.5, None),
            "heading2" => ("bold", 1.3, None),
            kind if kind.starts_with("heading") => ("bold", 1.15, None),
            "quote" => ("italic", 1.0, Some(colors.window_sub_text_fg)),
            "textUrl" => ("underline", 1.0, Some(colors.window_active_text_fg)),
            _ => continue,
        };
        span.kind = kind.into();
        extra.push((range, scale, color));
    }
    let mut job = crate::rich_text::build_composer_job(ctx, text, &spans, width, colors);
    for section in &mut job.sections {
        for (range, scale, color) in &extra {
            if range.contains(&section.byte_range.start.0) {
                section.format.font_id.size *= scale;
                section.format.color = color.unwrap_or(section.format.color);
            }
        }
    }
    job
}

// ---- Location ----------------------------------------------------------------

const TILE: f64 = 256.0;

pub(super) type TileKey = (u8, u32, u32);

enum Tile {
    Loading,
    Failed(Instant),
    Ready(egui::TextureHandle),
}

struct MapPicker {
    /// The point under the pin, both axes from 0 to 1 (Web Mercator).
    center: [f64; 2],
    zoom: u8,
    scroll: f32,
    tiles: HashMap<TileKey, Tile>,
    query: String,
    searching: bool,
    places: Vec<Place>,
    error: Option<String>,
}

fn project(lat: f64, long: f64) -> [f64; 2] {
    let lat = lat.clamp(-85.0, 85.0).to_radians();
    [(long + 180.0) / 360.0, (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / std::f64::consts::PI) / 2.0]
}

fn unproject([x, y]: [f64; 2]) -> (f64, f64) {
    let lat = (std::f64::consts::PI * (1.0 - 2.0 * y)).sinh().atan().to_degrees();
    (lat, x * 360.0 - 180.0)
}

impl MapPicker {
    fn new(center: [f64; 2], zoom: u8) -> Self {
        Self {
            center,
            zoom,
            scroll: 0.0,
            tiles: HashMap::new(),
            query: String::new(),
            searching: false,
            places: Vec::new(),
            error: None,
        }
    }

    fn move_by(&mut self, points: egui::Vec2) {
        let world = TILE * f64::from(1u32 << self.zoom);
        self.center[0] = (self.center[0] + f64::from(points.x) / world).rem_euclid(1.0);
        self.center[1] = (self.center[1] + f64::from(points.y) / world).clamp(0.0, 1.0);
    }

    /// One zoom step that keeps the point `from_center` away from the pin.
    fn zoom(&mut self, closer: bool, from_center: egui::Vec2) {
        let zoom = if closer { self.zoom + 1 } else { self.zoom.saturating_sub(1) }.clamp(2, MAX_ZOOM);
        if zoom != self.zoom {
            self.move_by(from_center);
            self.zoom = zoom;
            self.move_by(-from_center);
        }
    }

    /// Draws the map and returns the tiles still to be asked for.
    fn show(&mut self, ui: &mut Ui, height: f32) -> Vec<TileKey> {
        let colors = crate::theme::current(ui.ctx()).colors;
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::click_and_drag());
        if response.dragged() {
            self.move_by(-response.drag_delta());
        }
        if response.clicked() && let Some(at) = response.interact_pointer_pos() {
            self.move_by(at - rect.center());
        }
        if let Some(at) = response.hover_pos() {
            self.scroll += ui.input(|i| i.smooth_scroll_delta().y);
            if self.scroll.abs() >= 30.0 {
                self.zoom(self.scroll > 0.0, at - rect.center());
                self.scroll = 0.0;
            }
        }
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, colors.filter_input_inactive_bg);
        let count = 1i64 << self.zoom;
        let world = TILE * count as f64;
        let corner = [
            self.center[0] * world - f64::from(rect.width()) / 2.0,
            self.center[1] * world - f64::from(rect.height()) / 2.0,
        ];
        let last = |axis: usize, size: f32| ((corner[axis] + f64::from(size)) / TILE).floor() as i64;
        let mut wanted = Vec::new();
        for ty in ((corner[1] / TILE).floor() as i64).max(0)..=last(1, rect.height()).min(count - 1) {
            for tx in (corner[0] / TILE).floor() as i64..=last(0, rect.width()) {
                let key = (self.zoom, tx.rem_euclid(count) as u32, ty as u32);
                let at = rect.min
                    + vec2((tx as f64 * TILE - corner[0]) as f32, (ty as f64 * TILE - corner[1]) as f32);
                match self.tiles.get(&key) {
                    Some(Tile::Ready(texture)) => {
                        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                        painter.image(texture.id(), Rect::from_min_size(at, vec2(256.0, 256.0)), uv, Color32::WHITE);
                    }
                    Some(Tile::Loading) => {}
                    Some(Tile::Failed(at)) if at.elapsed().as_secs() < 5 => {
                        ui.ctx().request_repaint_after(std::time::Duration::from_secs(5));
                    }
                    _ => {
                        self.tiles.insert(key, Tile::Loading);
                        wanted.push(key);
                    }
                }
            }
        }
        // The pin's tip is the point.
        let tip = rect.center();
        let red = Color32::from_rgb(0xE5, 0x39, 0x35);
        painter.circle_filled(tip, 3.0, Color32::from_black_alpha(90));
        painter.add(egui::Shape::convex_polygon(
            vec![tip, tip + vec2(-9.0, -18.0), tip + vec2(9.0, -18.0)],
            red,
            Stroke::NONE,
        ));
        painter.circle_filled(tip + vec2(0.0, -24.0), 12.0, red);
        painter.circle_filled(tip + vec2(0.0, -24.0), 5.0, Color32::WHITE);

        let mut over = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        for (index, (label, closer)) in [("+", true), ("−", false)].into_iter().enumerate() {
            let at = Rect::from_min_size(rect.right_top() + vec2(-42.0, 10.0 + 36.0 * index as f32), vec2(32.0, 32.0));
            if over.put(at, egui::Button::new(RichText::new(label).size(18.0))).clicked() {
                self.zoom(closer, egui::Vec2::ZERO);
            }
        }
        // The licence of the map asks for this line.
        let credit = Rect::from_min_max(rect.right_bottom() - vec2(150.0, 18.0), rect.right_bottom());
        painter.rect_filled(credit, 0.0, Color32::from_white_alpha(200));
        painter.text(credit.center(), Align2::CENTER_CENTER, "© OpenStreetMap", egui::FontId::proportional(11.0), Color32::from_gray(60));
        wanted
    }
}

// ---- Music -------------------------------------------------------------------

struct MusicPicker {
    query: String,
    /// The text asked for, and when the field last changed.
    asked: Option<String>,
    changed: Instant,
    sequence: u64,
    loading: bool,
    rows: Vec<MessageRow>,
    /// In the order they were clicked, which is the order they are sent.
    selected: Vec<(i64, i32)>,
    error: Option<String>,
}

fn music_row(ui: &mut Ui, row: &MessageRow, selected: bool) -> bool {
    let colors = crate::theme::current(ui.ctx()).colors;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), egui::Sense::click());
    let name = if row.track.is_empty() { &row.file_name } else { &row.track };
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, selected, name.as_str()));
    let painter = ui.painter_at(rect);
    if response.hovered() || selected {
        painter.rect_filled(rect, 8.0, colors.window_bg_over);
    }
    let center = pos2(rect.left() + 26.0, rect.center().y);
    painter.circle_filled(center, 17.0, colors.window_bg_active);
    icons::draw(&painter, center, if selected { Icon::SaveCheck } else { Icon::AttachMusic }, 22.0, Color32::WHITE);
    let text = |style, color, text: &str, y: f32| {
        let font = appearance::themed_font(ui.ctx(), style);
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 64.0);
        let galley = painter.layout_job(job);
        let at = pos2(rect.left() + 54.0, rect.center().y + y - galley.size().y / 2.0);
        painter.galley(at, galley, color);
    };
    text(appearance::STYLE_BODY_STRONG, colors.window_fg, name, -9.0);
    let size = crate::rich_text::format_file_size(row.file_size);
    let detail = format!("{} · {size}", media_grid::duration_label(row.duration));
    text(appearance::STYLE_CAPTION, colors.window_sub_text_fg, &detail, 10.0);
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

// ---- The app -------------------------------------------------------------------

impl CacheChat {
    /// Runs what the menu picked and draws the window it opened.
    pub(super) fn attach_windows(&mut self, ctx: &egui::Context, peer: i64, reply: Option<i32>, send_as_id: Option<i64>) {
        if let Some(choice) = self.attach.choice.take() {
            self.open_attachment(peer, choice);
        }
        let Some((_, mut open)) = self.attach.window.take().filter(|(owner, _)| *owner == peer) else {
            return;
        };
        let ready = self.connected && self.live && self.sending.is_none();
        let keep = match &mut open {
            Window::Article => self.article_window(ctx, peer, reply, send_as_id),
            Window::Location(picker) => self.location_window(ctx, picker, peer, reply, send_as_id, ready),
            Window::Music(picker) => self.music_window(ctx, picker, peer, reply, send_as_id, ready),
        };
        if keep {
            self.attach.window = Some((peer, open));
        } else {
            self.composer_focus_pending = true;
        }
    }

    pub(super) fn open_attachment(&mut self, peer: i64, choice: Choice) {
        let window = match choice {
            Choice::Media | Choice::File => {
                let _ = self.request.send(Request::PickAttachment { peer, media_only: choice == Choice::Media });
                return;
            }
            Choice::Poll => {
                self.poll_composer = Some(PollComposer::new());
                return;
            }
            Choice::Article => Window::Article,
            Choice::Location => {
                // Without a last place: Brazil, or the whole world in English.
                let start = if crate::rich_text::language_is_english(&self.language) { ([0.5, 0.4], 2) } else { (project(-15.0, -52.0), 4) };
                let (center, zoom) = self.attach.last_place.unwrap_or(start);
                Window::Location(MapPicker::new(center, zoom))
            }
            Choice::Music => Window::Music(MusicPicker {
                query: String::new(),
                asked: None,
                changed: Instant::now(),
                sequence: 0,
                loading: false,
                rows: Vec::new(),
                selected: Vec::new(),
                error: None,
            }),
        };
        self.attach.window = Some((peer, window));
    }

    /// The reply and the one-shot "send without sound" leave with the message.
    fn attachment_left(&mut self, peer: i64, reply: Option<i32>) {
        self.sending = Some(peer);
        self.send_silent = false;
        if reply.is_some() {
            self.composing = None;
        }
    }

    fn article_window(&mut self, ctx: &egui::Context, peer: i64, reply: Option<i32>, send_as_id: Option<i64>) -> bool {
        let colors = crate::theme::current(ctx).colors;
        let mut text = self.attach.articles.remove(&peer).unwrap_or_default();
        let can_send = self.connected || !self.live;
        let modal = window(ctx, "attach-article", 640.0, |ui| {
            title(ui, "Artigo");
            let id = egui::Id::unique("article-text");
            let (action, erase) = article_toolbar(ui, !text.is_empty());
            if erase {
                text.clear();
            }
            if let Some(action) = action {
                let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
                let all = text.chars().count();
                let at = state.cursor.char_range().map_or(all..all, |range| {
                    let [a, b] = range.sorted_cursors();
                    a.index.0.min(all)..b.index.0.min(all)
                });
                let at = edit(&mut text, at, action);
                state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(at.start),
                    egui::text::CCursor::new(at.end),
                )));
                state.store(ctx, id);
                ctx.memory_mut(|memory| memory.request_focus(id));
            }
            ui.add_space(8.0);
            let height = (ctx.content_rect().height() - 260.0).clamp(160.0, 460.0);
            egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).show(ui, |ui| {
                let mut layouter = |ui: &Ui, buffer: &dyn egui::TextBuffer, width: f32| {
                    let job = article_job(ui.ctx(), buffer.as_str(), width);
                    ui.fonts_mut(|fonts| fonts.layout_job(job))
                };
                let editor = egui::TextEdit::multiline(&mut text)
                    .id(id)
                    .hint_text("Escreva o artigo. Markdown também funciona: # título, **negrito**, > citação")
                    .desired_width(f32::INFINITY)
                    .min_size(vec2(0.0, height))
                    .layouter(&mut layouter);
                let response = ui.add(editor);
                if ctx.memory(|memory| memory.focused().is_none()) {
                    response.request_focus();
                }
            });
            let left = ARTICLE_LIMIT as i64 - text.encode_utf16().count() as i64;
            if left < 400 {
                let color = if left < 0 { colors.attention_button_fg } else { colors.window_sub_text_fg };
                ui.label(RichText::new(format!("{left}")).color(color));
            }
            let some = !markup::parse(&format!("{}{text}", markup::ARTICLE)).0.trim().is_empty();
            footer(ui, "Enviar", some && left >= 0 && can_send)
        });
        if modal.inner {
            let mut send = TextSend::new(peer, None, format!("{}{}", markup::ARTICLE, text.trim()), reply, send_as_id);
            send.silent = self.send_silent;
            if self.send_text(send) {
                self.send_silent = false;
                if reply.is_some() {
                    self.composing = None;
                }
                return false;
            }
            self.notify("Não foi possível enviar o artigo. Tente novamente.");
        }
        if !text.is_empty() {
            self.attach.articles.insert(peer, text);
        }
        !modal.should_close()
    }

    fn location_window(
        &mut self,
        ctx: &egui::Context,
        picker: &mut MapPicker,
        peer: i64,
        reply: Option<i32>,
        send_as_id: Option<i64>,
        ready: bool,
    ) -> bool {
        let colors = crate::theme::current(ctx).colors;
        let mut wanted = Vec::new();
        let mut search = false;
        let modal = window(ctx, "attach-location", 560.0, |ui| {
            title(ui, "Localização");
            ui.horizontal(|ui| {
                let field = ui.add_sized(
                    [ui.available_width() - 80.0, 30.0],
                    egui::TextEdit::singleline(&mut picker.query).align(Align2::LEFT_CENTER).hint_text("Buscar um endereço ou lugar"),
                );
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let button = ui.add_enabled(!picker.searching && picker.query.trim().len() > 1, egui::Button::new("Buscar"));
                search = (enter && button.enabled()) || button.clicked();
            });
            if let Some(error) = &picker.error {
                ui.colored_label(colors.attention_button_fg, error);
            }
            let mut picked = None;
            for place in &picker.places {
                if ui.add(egui::Button::new(&place.name).frame(false).truncate()).clicked() {
                    picked = Some(project(place.lat, place.long));
                }
            }
            if let Some(center) = picked {
                (picker.center, picker.zoom) = (center, 16);
                picker.places.clear();
            }
            ui.add_space(8.0);
            let taken = if picker.places.is_empty() { 240.0 } else { 400.0 };
            wanted = picker.show(ui, (ctx.content_rect().height() - taken).clamp(140.0, 360.0));
            ui.add_space(6.0);
            let (lat, long) = unproject(picker.center);
            ui.label(RichText::new(format!("{lat:.5}, {long:.5}")).color(colors.window_sub_text_fg));
            footer(ui, "Enviar localização", ready)
        });
        for key in wanted {
            let _ = self.request.send(Request::MapTile { proxy: self.current_proxy(), key });
        }
        if search {
            picker.searching = true;
            picker.error = None;
            let _ = self.request.send(Request::MapSearch {
                proxy: self.current_proxy(),
                query: picker.query.clone(),
                language: if crate::rich_text::language_is_english(&self.language) { "en" } else { "pt-BR" },
            });
        }
        self.attach.last_place = Some((picker.center, picker.zoom));
        if modal.inner {
            let request = Request::SendLocation {
                peer,
                reply,
                point: unproject(picker.center),
                send_as_id,
                silent: self.send_silent,
            };
            if self.request.send(request).is_ok() {
                self.attachment_left(peer, reply);
                return false;
            }
        }
        !modal.should_close()
    }

    fn music_window(
        &mut self,
        ctx: &egui::Context,
        picker: &mut MusicPicker,
        peer: i64,
        reply: Option<i32>,
        send_as_id: Option<i64>,
        ready: bool,
    ) -> bool {
        let colors = crate::theme::current(ctx).colors;
        // The first list right away, then one search per pause in the typing.
        // The server refuses a single letter.
        let query = picker.query.trim().to_owned();
        if picker.asked.as_ref() != Some(&query) && query.chars().count() != 1 && self.connected {
            if picker.asked.is_none() || picker.changed.elapsed().as_millis() > 400 {
                self.attach.sequence += 1;
                picker.sequence = self.attach.sequence;
                picker.loading = self
                    .request
                    .send(Request::MusicSearch { query: query.clone(), sequence: picker.sequence })
                    .is_ok();
                picker.asked = Some(query);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        let mut from_files = false;
        let modal = window(ctx, "attach-music", 400.0, |ui| {
            title(ui, "Música");
            let field = ui.add_sized(
                [ui.available_width(), 30.0],
                egui::TextEdit::singleline(&mut picker.query).align(Align2::LEFT_CENTER).hint_text("Buscar"),
            );
            if field.changed() {
                picker.changed = Instant::now();
            }
            ui.add_space(6.0);
            from_files = drawer_row(ui, "mu-files", Icon::AttachFile, "Escolher dos arquivos", true, None, false, 1.0, None).clicked();
            ui.add_space(6.0);
            ui.label(RichText::new("Das suas conversas").strong().color(colors.window_active_text_fg));
            let height = (ctx.content_rect().height() - 300.0).clamp(120.0, 340.0);
            egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if let Some(error) = &picker.error {
                    ui.colored_label(colors.attention_button_fg, error);
                } else if picker.rows.is_empty() {
                    ui.weak(if picker.loading { "Carregando…" } else { "Nenhuma música encontrada." });
                }
                for row in &picker.rows {
                    let key = (row.peer_id, row.id);
                    let at = picker.selected.iter().position(|picked| *picked == key);
                    if music_row(ui, row, at.is_some()) {
                        match at {
                            Some(at) => drop(picker.selected.remove(at)),
                            None => picker.selected.push(key),
                        }
                    }
                }
            });
            let label = match picker.selected.len() { 0 | 1 => "Enviar".to_owned(), count => format!("Enviar {count}") };
            footer(ui, &label, ready && !picker.selected.is_empty())
        });
        if from_files {
            let _ = self.request.send(Request::PickMusic(peer));
            return false;
        }
        if modal.inner {
            let request = Request::SendMusic {
                peer,
                reply,
                items: picker.selected.clone(),
                send_as_id,
                silent: self.send_silent,
            };
            if self.request.send(request).is_ok() {
                self.attachment_left(peer, reply);
                return false;
            }
        }
        !modal.should_close()
    }

    pub(super) fn map_tile_ready(&mut self, ctx: &egui::Context, key: TileKey, image: Option<egui::ColorImage>) {
        if let Some((_, Window::Location(picker))) = &mut self.attach.window {
            let tile = match image {
                Some(image) => Tile::Ready(ctx.load_texture(format!("map-{key:?}"), image, egui::TextureOptions::LINEAR)),
                None => Tile::Failed(Instant::now()),
            };
            picker.error = matches!(tile, Tile::Failed(_)).then(|| "Não foi possível carregar o mapa.".to_owned());
            picker.tiles.insert(key, tile);
        }
    }

    pub(super) fn map_places_found(&mut self, found: Result<Vec<Place>, String>) {
        if let Some((_, Window::Location(picker))) = &mut self.attach.window {
            picker.searching = false;
            match found {
                Ok(places) if places.is_empty() => picker.error = Some("Nenhum lugar encontrado.".into()),
                Ok(places) => picker.places = places,
                Err(error) => picker.error = Some(error),
            }
        }
    }

    pub(super) fn music_found(&mut self, sequence: u64, found: Result<Vec<MessageRow>, String>) {
        if let Some((_, Window::Music(picker))) = &mut self.attach.window
            && picker.sequence == sequence
        {
            picker.loading = false;
            picker.error = None;
            match found {
                Ok(rows) => picker.rows = rows,
                Err(error) => picker.error = Some(error),
            }
        }
    }

    /// Synthetic data for `--fixture-attach=<article|location|music>`.
    pub(crate) fn attach_fixture(&mut self, name: &str) {
        let Some(peer) = self.peer else { return };
        match name {
            "location" => {
                self.attach.last_place = Some((project(-22.9519, -43.2105), 13));
                self.open_attachment(peer, Choice::Location);
            }
            "music" => {
                self.open_attachment(peer, Choice::Music);
                let rows = ["Banda Aurora — Primeira faixa", "Banda Aurora — Um nome de música muito comprido que não cabe na linha", ""];
                let rows = rows.iter().zip(1..).map(|(track, id)| MessageRow {
                    id,
                    peer_id: peer,
                    kind: "audio".into(),
                    track: (*track).into(),
                    file_name: "gravação.ogg".into(),
                    file_size: 2_400_000 * i64::from(id),
                    duration: 95 * id,
                    ..super::pending_text_row(peer, "", None)
                });
                let rows = rows.collect();
                if let Some((_, Window::Music(picker))) = &mut self.attach.window {
                    (picker.rows, picker.asked) = (rows, Some(String::new()));
                    picker.selected.push((peer, 1));
                }
            }
            _ => {
                let text = "# Notas da versão\n\nO **Rustgram** agora envia *artigos* com `código` e [links](https://example.com).\n\n> Uma citação\n\n- item\n- outro\n\n```\nlet x = 1;\n```\n";
                self.attach.articles.insert(peer, text.into());
                self.open_attachment(peer, Choice::Article);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn article_buttons_edit_the_markdown() {
        let run = |text: &str, at: Range<usize>, action| {
            let mut text = text.to_owned();
            let at = edit(&mut text, at, action);
            (text, at)
        };
        let bold = Edit::Wrap("**", "**");
        assert_eq!(run("é um dia", 2..4, bold), ("é **um** dia".into(), 4..6));
        assert_eq!(run("é **um** dia", 4..6, bold), ("é um dia".into(), 2..4), "a second click undoes it");
        assert_eq!(run("a\nção\nb", 3..3, Edit::Line("## ")), ("a\n## ção\nb".into(), 8..8));
        assert_eq!(run("## ção", 3..3, Edit::Line("> ")).0, "> ção", "one mark takes the other's place");
        assert_eq!(run("> a\n> b", 0..7, Edit::Line("> ")).0, "a\nb");
        assert_eq!(run("# a", 1..1, Edit::Line("")).0, "a");
    }

    #[test]
    fn the_map_keeps_the_point_and_wraps_around() {
        let (lat, long) = unproject(project(-22.9519, -43.2105));
        assert!((lat + 22.9519).abs() < 1e-9 && (long + 43.2105).abs() < 1e-9);
        let mut map = MapPicker::new(project(-22.9519, -43.2105), 10);
        let away = vec2(120.0, -40.0);
        let mut there = MapPicker::new(map.center, 10);
        there.move_by(away);
        map.zoom(true, away);
        assert_eq!(map.zoom, 11);
        map.move_by(away);
        assert!((map.center[0] - there.center[0]).abs() < 1e-12 && (map.center[1] - there.center[1]).abs() < 1e-12);
        map.move_by(vec2(1e9, 1e9));
        assert!((0.0..1.0).contains(&map.center[0]) && map.center[1] == 1.0);
        for _ in 0..30 { map.zoom(true, egui::Vec2::ZERO); }
        assert_eq!(map.zoom, MAX_ZOOM);
    }
}

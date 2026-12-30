//! Rustgram's own notification windows, as Telegram Desktop shows on Windows:
//! picture, chat, sender and text at the bottom right corner of the screen.
//! Linux keeps the desktop's notification service.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, Rect, Sense, TextureHandle, ViewportBuilder, ViewportCommand, ViewportId, pos2, vec2};

use crate::icons::Icon;

// Telegram Desktop's `window.style` notify metrics.
const SIZE: egui::Vec2 = vec2(320.0, 80.0);
const PHOTO: Rect = Rect { min: pos2(9.0, 9.0), max: pos2(71.0, 71.0) };
const TEXT_LEFT: f32 = 81.0;
const MARGIN: egui::Vec2 = vec2(6.0, 7.0);
const MAX_SHOWN: usize = 3;
const SHOWN_FOR: Duration = Duration::from_secs(7);
/// How long one stays after the pointer leaves it.
const AFTER_HOVER: Duration = Duration::from_secs(3);

#[derive(Clone)]
pub struct Popup {
    pub title: String,
    /// Who wrote in a group; empty elsewhere.
    pub sender: String,
    pub text: String,
    pub photo: Option<TextureHandle>,
    /// The chat's ID, for the colour of its initials, and the message.
    pub target: Option<(i64, i32)>,
}

struct Shown {
    id: u64,
    popup: Popup,
    until: Instant,
    /// Has a window; the main window's pass creates them.
    window: bool,
}

/// Oldest first; the newest sits at the bottom.
static SHOWN: Mutex<Vec<Shown>> = Mutex::new(Vec::new());

/// Shows `popup`; callable from any thread.
pub fn push(ctx: &egui::Context, popup: Popup) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut shown = SHOWN.lock().unwrap();
    shown.push(Shown { id, popup, until: Instant::now() + SHOWN_FOR, window: false });
    let extra = shown.len().saturating_sub(MAX_SHOWN);
    shown.drain(..extra);
    drop(shown);
    ctx.request_repaint_of(ViewportId::ROOT);
}

/// Each pass of the main window's logic, which also runs while it is hidden:
/// there, no ui pass would come to open the window of a new popup.
pub fn wake_hidden(ctx: &egui::Context) {
    if SHOWN.lock().unwrap().iter().any(|shown| !shown.window) {
        ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
        ctx.request_repaint();
    }
}

/// Declares the windows of the current popups. True when there were any.
pub fn show(ctx: &egui::Context) -> bool {
    let mut shown = SHOWN.lock().unwrap();
    let any = !shown.is_empty();
    let now = Instant::now();
    shown.retain(|shown| shown.until > now);
    for (row, popup) in shown.iter_mut().rev().enumerate() {
        let id = popup.id;
        popup.window = true;
        let mut builder = ViewportBuilder::default()
            .with_title("Rustgram")
            .with_inner_size(SIZE)
            .with_decorations(false)
            .with_resizable(false)
            .with_taskbar(false)
            .with_active(false)
            .with_always_on_top();
        if let Some(area) = work_area() {
            builder = builder.with_position(position(area, row, ctx.pixels_per_point()));
        }
        ctx.show_viewport_deferred(viewport(id), builder, move |ui, _| window(ui, id));
        ctx.request_repaint_after(popup.until - now);
        ctx.request_repaint_of(viewport(id));
    }
    any
}

fn viewport(id: u64) -> ViewportId {
    ViewportId::from_hash_of(("notification", id))
}

fn dismiss(ctx: &egui::Context, id: u64) {
    SHOWN.lock().unwrap().retain(|shown| shown.id != id);
    ctx.request_repaint_of(ViewportId::ROOT);
}

/// The top left corner, in points, of the popup `row` places above the bottom
/// of `area`, which is in pixels.
fn position(area: Rect, row: usize, pixels_per_point: f32) -> egui::Pos2 {
    let step = SIZE + MARGIN;
    (area.max.to_vec2() / pixels_per_point - vec2(step.x, step.y * (row + 1) as f32)).to_pos2()
}

fn window(ui: &mut egui::Ui, id: u64) {
    let ctx = ui.ctx().clone();
    let (popup, row) = {
        let mut shown = SHOWN.lock().unwrap();
        let Some(index) = shown.iter().position(|shown| shown.id == id) else { return };
        let row = shown.len() - 1 - index;
        if ctx.input(|input| input.pointer.has_pointer()) {
            let until = Instant::now() + AFTER_HOVER;
            shown[index].until = shown[index].until.max(until);
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        (shown[index].popup.clone(), row)
    };
    // The window's own scale is known only now, and differs between monitors.
    if let Some(area) = work_area() {
        let wanted = position(area, row, ctx.pixels_per_point());
        let now = ctx.input(|input| input.viewport().outer_rect);
        if now.is_some_and(|now| now.min.distance(wanted) > 1.0) {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(wanted));
        }
    }
    let whole = ui.interact(ctx.content_rect(), ui.scope_id().with("open"), Sense::click());
    let close = close_rect();
    let closing = ui.interact(close, ui.scope_id().with("close"), Sense::click());
    paint(ui, &popup, closing.hovered());
    if closing.clicked() || whole.secondary_clicked() || ctx.input(|input| input.viewport().close_requested()) {
        dismiss(&ctx, id);
    } else if whole.clicked() {
        if let Some((peer, message)) = popup.target {
            crate::notifications::push_click(peer, message);
        }
        dismiss(&ctx, id);
    }
}

fn close_rect() -> Rect {
    Rect::from_min_size(pos2(SIZE.x - 31.0, 2.0), vec2(30.0, 30.0))
}

fn paint(ui: &egui::Ui, popup: &Popup, closing: bool) {
    let colors = crate::theme::current(ui.ctx()).colors;
    let painter = ui.painter();
    let area = Rect::from_min_size(pos2(0.0, 0.0), SIZE);
    painter.rect_filled(area.expand(2.0), 0, colors.window_bg);
    painter.rect_stroke(area, 0, egui::Stroke::new(1.0, colors.window_shadow_fg), egui::StrokeKind::Inside);
    if let Some(photo) = &popup.photo {
        egui::Image::new((photo.id(), PHOTO.size()))
            .corner_radius((PHOTO.width() * 0.5) as u8)
            .paint_at(ui, PHOTO);
    } else {
        let peer = popup.target.map_or(0, |(peer, _)| peer);
        crate::appearance::draw_initials_avatar(painter, PHOTO.center(), PHOTO.width() * 0.5, peer, &popup.title);
    }
    let close = close_rect();
    crate::icons::draw(
        painter,
        close.center(),
        Icon::Close,
        18.0,
        if closing { colors.window_fg } else { colors.window_sub_text_fg },
    );
    let line = |parts: &[(&str, egui::FontId, Color32)], width: f32, rows: usize| {
        let mut job = LayoutJob::default();
        for (text, font, color) in parts {
            job.append(&text.replace('\n', " "), 0.0, TextFormat::simple(font.clone(), *color));
        }
        job.wrap = egui::text::TextWrapping { max_width: width, max_rows: rows, ..Default::default() };
        painter.layout_job(job)
    };
    let mut left = TEXT_LEFT;
    if !popup.sender.is_empty() {
        crate::icons::draw(painter, pos2(left + 8.0, 18.0), Icon::Group, 16.0, colors.dialogs_name_fg);
        left += 20.0;
    }
    let title = line(
        &[(&popup.title, crate::appearance::strong(13.0), colors.dialogs_name_fg)],
        close.left() - left,
        1,
    );
    painter.galley(pos2(left, 9.0), title, colors.dialogs_name_fg);
    let font = egui::FontId::proportional(13.0);
    let sender = if popup.sender.is_empty() { String::new() } else { format!("{}: ", popup.sender) };
    let body = line(
        &[(&sender, font.clone(), colors.window_active_text_fg), (&popup.text, font, colors.dialogs_text_fg)],
        SIZE.x - TEXT_LEFT - 12.0,
        2,
    );
    painter.galley(pos2(TEXT_LEFT, 31.0), body, colors.dialogs_text_fg);
}

/// The primary screen without the taskbar, in pixels.
#[cfg(windows)]
fn work_area() -> Option<Rect> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    let mut area = RECT::default();
    // SAFETY: this action writes one RECT to the pointer.
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&raw mut area).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .ok()?;
    Some(Rect::from_min_max(
        pos2(area.left as f32, area.top as f32),
        pos2(area.right as f32, area.bottom as f32),
    ))
}

#[cfg(not(windows))]
fn work_area() -> Option<Rect> {
    None
}

/// Whether a full screen game or a presentation is on, where Windows holds
/// its own notifications back too.
#[cfg(windows)]
pub fn busy() -> bool {
    use windows::Win32::UI::Shell::{
        QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
    };
    // SAFETY: no arguments; it only reads the session's state.
    unsafe { SHQueryUserNotificationState() }
        .is_ok_and(|state| state == QUNS_PRESENTATION_MODE || state == QUNS_RUNNING_D3D_FULL_SCREEN)
}

/// The sound Windows has for instant messages.
#[cfg(windows)]
pub fn play_sound() {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
    // SAFETY: the alias is a static, null terminated string.
    let _ = unsafe {
        PlaySoundW(windows::core::w!("Notification.IM"), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT)
    };
}

/// Sample popups, for `--fixture-notification-popup`.
pub fn push_samples(ctx: &egui::Context) {
    let photo = image::load_from_memory(include_bytes!("../fixtures/preview.jpg")).ok().map(|image| {
        let image = image.resize_to_fill(96, 96, image::imageops::FilterType::Triangle).into_rgba8();
        let image = egui::ColorImage::from_rgba_unmultiplied([96, 96], &image);
        ctx.load_texture("notification-sample", image, egui::TextureOptions::LINEAR)
    });
    push(ctx, Popup {
        title: "Maria Souza".into(),
        sender: String::new(),
        text: "Chegou bem? 😄".into(),
        photo: None,
        target: Some((-8010, 41)),
    });
    push(ctx, Popup {
        title: "Grupo de demonstração com um nome bem comprido".into(),
        sender: "NotíciasBOT".into(),
        text: "The National Commentary - 🚨 BREAKING: uma notícia longa que não cabe em duas linhas da janela".into(),
        photo,
        target: Some((-8011, 42)),
    });
}

#[test]
fn popups_stack_upwards_from_the_corner_and_keep_the_newest() {
    let area = Rect::from_min_max(pos2(0.0, 0.0), pos2(1920.0, 1040.0));
    assert_eq!(position(area, 0, 1.0), pos2(1594.0, 953.0));
    assert_eq!(position(area, 1, 1.0), pos2(1594.0, 866.0));
    assert_eq!(position(area, 0, 2.0), pos2(634.0, 433.0));

    let ctx = egui::Context::default();
    for _ in 0..3 {
        push_samples(&ctx);
    }
    let ids: Vec<u64> = SHOWN.lock().unwrap().iter().map(|shown| shown.id).collect();
    assert_eq!(ids, [3, 4, 5]);
    dismiss(&ctx, 4);
    assert_eq!(SHOWN.lock().unwrap().len(), 2);
}

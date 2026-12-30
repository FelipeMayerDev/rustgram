//! The "new version" card: finds a newer release on GitHub, shows what it
//! brings, swaps the running file and starts it again.
//!
//! Only a Linux AppImage and the packaged Windows executable can replace
//! themselves; any other build never asks.
use std::{
    path::PathBuf,
    sync::{atomic::{AtomicBool, Ordering}, mpsc},
    time::{Duration, Instant},
};

use eframe::egui::{self, Color32, FontId, Rect, RichText, Stroke, pos2, vec2};
use rustgram_core::{error::UiError, proxy::ProxyConfig, update::{self, Release}};

const EVERY: Duration = Duration::from_secs(12 * 3600);
/// After a check that failed.
const RETRY: Duration = Duration::from_secs(30 * 60);
const WIDTH: f32 = 360.0;

/// Set when the window closes to start the version just installed.
static RESTART: AtomicBool = AtomicBool::new(false);

enum Event {
    Checked { manual: bool, result: Result<Option<Release>, UiError> },
    Progress(f32),
    Installed(Result<(), UiError>),
}

#[derive(Debug, PartialEq)]
enum Phase {
    Offer,
    Downloading(f32),
    /// In place; restarts as soon as nothing is being sent.
    Installed,
    Failed(String),
}

pub struct Updater {
    /// The AppImage or executable this process runs from.
    target: Option<PathBuf>,
    pub auto: bool,
    /// The version whose card was closed.
    pub dismissed: String,
    release: Option<Release>,
    phase: Phase,
    shown: bool,
    checking: bool,
    /// Answer to a check asked for in the About box.
    status: Option<String>,
    next_check: Option<Instant>,
    events: (mpsc::Sender<Event>, mpsc::Receiver<Event>),
}

impl Updater {
    pub fn new(live: bool, auto: bool, dismissed: String) -> Self {
        let target = live.then(own_file).flatten().filter(|path| path.is_file());
        if cfg!(windows) && let Some(target) = &target {
            update::remove_replaced(target);
        }
        Self {
            target,
            auto,
            dismissed,
            release: None,
            phase: Phase::Offer,
            shown: false,
            checking: false,
            status: None,
            next_check: None,
            events: mpsc::channel(),
        }
    }

    pub fn supported(&self) -> bool {
        self.target.is_some()
    }

    pub fn available(&self) -> Option<&str> {
        self.release.as_ref().map(|release| release.version.as_str())
    }

    pub fn open(&mut self) {
        self.shown = self.release.is_some();
    }

    /// Runs the timers and takes the answers. True once the new version is in
    /// place and the app should close to start it; `busy` holds that back.
    pub fn tick(&mut self, ctx: &egui::Context, proxy: impl FnOnce() -> ProxyConfig, busy: bool) -> bool {
        while let Ok(event) = self.events.1.try_recv() {
            self.apply(event);
        }
        if self.supported() && self.auto && self.release.is_none() && !self.checking {
            let now = Instant::now();
            match self.next_check {
                Some(at) if at > now => ctx.request_repaint_after(at - now),
                _ => self.check(ctx, proxy(), false),
            }
        }
        self.phase == Phase::Installed && !busy
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Checked { manual, result } => {
                self.checking = false;
                self.next_check = Some(Instant::now() + if result.is_ok() { EVERY } else { RETRY });
                match result {
                    // A release still without its files is offered later.
                    Ok(Some(release)) if release.asset.is_some() && release.sums.is_some() => {
                        self.shown = manual || release.version != self.dismissed;
                        self.status = None;
                        self.phase = Phase::Offer;
                        self.release = Some(release);
                    }
                    Ok(_) if manual => self.status = Some("Você já tem a versão mais recente".into()),
                    Err(error) if manual => {
                        self.status = Some(match error.code.as_str() {
                            "UPDATE_LIMIT" => "O GitHub recebeu pedidos demais da sua rede. Tente de novo mais tarde.".into(),
                            _ => format!("Não foi possível verificar: {}", error.message),
                        });
                    }
                    _ => {}
                }
            }
            Event::Progress(part) => self.phase = Phase::Downloading(part),
            Event::Installed(Ok(())) => self.phase = Phase::Installed,
            Event::Installed(Err(error)) => {
                self.shown = true;
                self.phase = Phase::Failed(match error.code.as_str() {
                    "UPDATE_CHECKSUM" => "O arquivo baixado não confere com o publicado. Nada foi alterado.".into(),
                    "STORAGE" => format!("Não foi possível gravar a nova versão: {}", error.message),
                    _ => format!("Não foi possível baixar a atualização: {}", error.message),
                });
            }
        }
    }

    /// Runs `work` off the UI thread and hands it the way to report back.
    fn spawn<F: Future<Output = ()>>(&self, ctx: &egui::Context, work: impl FnOnce(Box<dyn Fn(Event)>) -> F + Send + 'static) {
        let (sender, ctx) = (self.events.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("update runtime");
            runtime.block_on(work(Box::new(move |event| {
                let _ = sender.send(event);
                ctx.request_repaint();
            })));
        });
    }

    fn check(&mut self, ctx: &egui::Context, proxy: ProxyConfig, manual: bool) {
        self.checking = true;
        self.status = manual.then(|| "Verificando…".into());
        self.spawn(ctx, move |report| async move {
            let result = update::check_standalone(&proxy, env!("CARGO_PKG_VERSION")).await;
            report(Event::Checked { manual, result });
        });
    }

    fn install(&mut self, ctx: &egui::Context, proxy: ProxyConfig) {
        let (Some(release), Some(target)) = (self.release.clone(), self.target.clone()) else { return };
        self.phase = Phase::Downloading(0.0);
        self.spawn(ctx, move |report| async move {
            let size = release.asset.as_ref().map_or(1, |asset| asset.size.max(1));
            let shown = std::cell::Cell::new(0);
            let result = update::install_standalone(&proxy, &release, &target, |bytes| {
                let percent = bytes * 100 / size;
                if percent > shown.replace(percent) {
                    report(Event::Progress(percent as f32 / 100.0));
                }
            })
            .await;
            report(Event::Installed(result));
        });
    }

    /// The rows of the About box.
    pub fn about_rows(&mut self, ui: &mut egui::Ui, proxy: impl FnOnce() -> ProxyConfig) -> bool {
        let changed = ui.checkbox(&mut self.auto, "Procurar atualizações automaticamente").changed();
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!self.checking, egui::Button::new("Procurar atualizações")).clicked() {
                if self.release.is_some() {
                    self.open();
                } else {
                    self.check(ui.ctx(), proxy(), true);
                }
            }
            if let Some(status) = &self.status {
                ui.weak(status);
            }
        });
        changed
    }

    /// Paints the card. True when it was closed, so that the choice is saved.
    pub fn show(&mut self, ctx: &egui::Context, busy: bool, proxy: impl FnOnce() -> ProxyConfig) -> bool {
        let Some(release) = self.release.as_ref().filter(|_| self.shown) else { return false };
        let theme = crate::theme::current(ctx);
        let colors = theme.colors;
        let window = ctx.content_rect();
        let width = WIDTH.min(window.width() - 32.0);
        let mut close = false;
        let mut install = false;
        egui::Area::new(egui::Id::unique("update-card"))
            .anchor(egui::Align2::LEFT_BOTTOM, vec2(16.0, -16.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(colors.window_bg)
                    .stroke(Stroke::new(1.0, colors.border))
                    .corner_radius(16)
                    .inner_margin(18)
                    .show(ui, |ui| {
                        ui.set_width(width - 36.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Nova versão disponível").size(theme.typography.heading).strong().color(colors.window_fg));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                close = ui.add(egui::Button::new("×").frame(false).min_size(vec2(24.0, 24.0)))
                                    .on_hover_text("Agora não")
                                    .clicked();
                            });
                        });
                        ui.add_space(10.0);
                        banner(ui, &release.version, colors.active_button_bg);
                        ui.add_space(12.0);
                        egui::ScrollArea::vertical()
                            .max_height((window.height() - 360.0).clamp(80.0, 260.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 6.0;
                                for line in highlights(&release.notes) {
                                    let mut job = egui::text::LayoutJob::default();
                                    let heading = matches!(line, Line::Heading(_));
                                    let (Line::Heading(text) | Line::Item(text) | Line::Text(text)) = &line;
                                    let font = FontId::proportional(theme.typography.body);
                                    if matches!(line, Line::Item(_)) {
                                        job.append("•  ", 0.0, egui::TextFormat::simple(font.clone(), colors.window_active_text_fg));
                                    }
                                    for (part, bold) in inline(text) {
                                        let color = if bold || heading { colors.window_fg } else { colors.dialogs_text_fg };
                                        job.append(&part, 0.0, egui::TextFormat::simple(font.clone(), color));
                                    }
                                    ui.label(job);
                                }
                            });
                        ui.add_space(8.0);
                        ui.hyperlink_to(RichText::new("Notas da versão").size(theme.typography.small).underline().color(colors.window_active_text_fg), &release.page);
                        ui.add_space(10.0);
                        let size = vec2(ui.available_width(), 38.0);
                        match &self.phase {
                            Phase::Downloading(part) => {
                                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                                ui.painter().rect_filled(rect, 10.0, colors.filter_input_inactive_bg);
                                let done = Rect::from_min_size(rect.min, vec2(rect.width() * part, rect.height()));
                                ui.painter().with_clip_rect(done).rect_filled(rect, 10.0, colors.active_button_bg.gamma_multiply(0.55));
                                caption(ui, rect, &format!("Baixando… {:.0}%", part * 100.0), theme.typography.button, colors.window_fg);
                            }
                            Phase::Installed => {
                                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                                ui.painter().rect_filled(rect, 10.0, colors.filter_input_inactive_bg);
                                let text = if busy { "Reinicia quando a chamada ou o envio terminar" } else { "Reiniciando…" };
                                caption(ui, rect, text, theme.typography.body, colors.window_fg);
                            }
                            phase => {
                                if let Phase::Failed(error) = phase {
                                    ui.label(RichText::new(error).size(theme.typography.small).color(colors.attention_button_fg));
                                    ui.add_space(6.0);
                                }
                                let label = if matches!(phase, Phase::Failed(_)) { "Tentar de novo" } else { "Atualizar" };
                                let text = RichText::new(label).size(theme.typography.button).strong().color(colors.active_button_fg);
                                install = ui
                                    .vertical_centered_justified(|ui| {
                                        ui.add(egui::Button::new(text).fill(colors.active_button_bg).corner_radius(10).min_size(size))
                                    })
                                    .inner
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked();
                            }
                        }
                    });
            });
        if install {
            self.install(ctx, proxy());
        }
        if close {
            self.shown = false;
            self.dismissed = self.release.as_ref().map(|release| release.version.clone()).unwrap_or_default();
        }
        close
    }

    /// A card with nothing behind it, for screenshots and tests.
    pub fn fixture(&mut self) {
        let asset = update::Asset { name: "a".into(), url: String::new(), size: 1 };
        self.apply(Event::Checked { manual: true, result: Ok(Some(Release {
            version: "9.9.9".into(),
            page: "https://github.com/FelipeMayerDev/rustgram/releases".into(),
            notes: "## Rustgram 9.9.9\n\n**Atualização manual.** Baixe o arquivo.\n\n### Novidades\n\n- **Atualização automática:** o app avisa quando sai uma versão nova e se atualiza com um clique.\n- **Prévia de links** ao digitar.\n\n### Correções\n\n- O botão `↓` some no fim da conversa. [Detalhes](https://a.com)\n\n### Plataformas\n\n- **Linux x64** — AppImage.\n".into(),
            asset: Some(asset),
            sums: Some(String::new()),
        })) });
    }
}

fn caption(ui: &egui::Ui, rect: Rect, text: &str, size: f32, color: Color32) {
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, FontId::proportional(size), color);
}

fn banner(ui: &mut egui::Ui, version: &str, accent: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 116.0), egui::Sense::hover());
    let dark = accent.lerp_to_gamma(Color32::BLACK, 0.55);
    ui.painter().rect_filled(rect, 12.0, dark);
    // Light from the icon's corner.
    let glow = pos2(rect.right() - 64.0, rect.center().y);
    let painter = ui.painter();
    for step in 0..28 {
        painter.circle_filled(glow, 56.0 - step as f32 * 2.0, accent.gamma_multiply(0.05));
    }
    painter.text(pos2(rect.left() + 18.0, rect.center().y - 2.0), egui::Align2::LEFT_BOTTOM, "Rustgram", FontId::proportional(20.0), Color32::from_white_alpha(210));
    painter.text(pos2(rect.left() + 18.0, rect.center().y - 2.0), egui::Align2::LEFT_TOP, version, FontId::proportional(32.0), Color32::WHITE);
    crate::appearance::draw_app_icon(painter, glow, 76.0, 1.0);
}

#[derive(Debug, PartialEq)]
enum Line {
    Heading(String),
    Item(String),
    Text(String),
}

/// What the release brings: its "###" sections without the one about the
/// packages. Notes without sections are shown whole.
fn highlights(notes: &str) -> Vec<Line> {
    let sections = notes.lines().any(|line| line.starts_with("### "));
    let mut keep = !sections;
    let mut lines = Vec::new();
    for line in notes.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if let Some(title) = line.strip_prefix("### ") {
            keep = !matches!(title.trim().to_lowercase().as_str(), "plataformas" | "platforms");
            if keep {
                lines.push(Line::Heading(title.trim().into()));
            }
        } else if keep && !line.starts_with('#') {
            lines.push(match line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                Some(item) => Line::Item(item.into()),
                None => Line::Text(line.into()),
            });
        }
    }
    lines
}

/// Splits a line at its `**bold**` parts; links keep their text and code
/// loses its marks.
fn inline(text: &str) -> Vec<(String, bool)> {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('[') {
        let link = rest[start..].split_once("](").and_then(|(label, tail)| Some((&label[1..], tail.split_once(')')?.1)));
        let Some((label, tail)) = link else { break };
        plain += &rest[..start];
        plain += label;
        rest = tail;
    }
    plain += rest;
    plain
        .replace('`', "")
        .split("**")
        .enumerate()
        .filter(|(_, part)| !part.is_empty())
        .map(|(index, part)| (part.to_owned(), index % 2 == 1))
        .collect()
}

/// The single file this build ships as, when it is one that can replace itself.
fn own_file() -> Option<PathBuf> {
    if cfg!(target_os = "linux") {
        std::env::var_os("APPIMAGE").map(PathBuf::from)
    } else if cfg!(all(windows, target_arch = "x86_64")) && option_env!("RUSTGRAM_PACKAGE").is_some() {
        std::env::current_exe().ok()
    } else {
        None
    }
}

/// The link the app was opened with was already followed.
#[cfg(any(target_os = "linux", windows))]
fn restart_args() -> impl Iterator<Item = std::ffi::OsString> {
    std::env::args_os().skip(1).filter(|arg| !arg.to_str().is_some_and(crate::cache_chat::is_telegram_link))
}

/// Asks `main` to start the installed version once the window is gone.
pub fn request_restart() {
    RESTART.store(true, Ordering::Relaxed);
}

/// Becomes the new version. Runs after the window and its state are gone.
#[cfg(target_os = "linux")]
pub fn restart_if_requested() {
    use std::os::{fd::BorrowedFd, unix::process::CommandExt};
    if !RESTART.load(Ordering::Relaxed) {
        return;
    }
    let Some(target) = std::env::var_os("APPIMAGE") else { return };
    // The old AppImage stays mounted while anything holds its pipe.
    let open: Vec<i32> = std::fs::read_dir("/proc/self/fd")
        .map(|dir| dir.flatten().filter_map(|entry| entry.file_name().to_str()?.parse().ok()).collect())
        .unwrap_or_default();
    for fd in open.into_iter().filter(|fd| *fd > 2) {
        // SAFETY: only sets a flag; a number closed meanwhile just fails.
        let _ = rustix::io::fcntl_setfd(unsafe { BorrowedFd::borrow_raw(fd) }, rustix::io::FdFlags::CLOEXEC);
    }
    let error = std::process::Command::new(&target).args(restart_args()).exec();
    eprintln!("restart: {error}");
}

/// Starts the new version; this process ends right after.
#[cfg(windows)]
pub fn restart_if_requested() {
    if !RESTART.load(Ordering::Relaxed) {
        return;
    }
    let Some(target) = own_file() else { return };
    // This process still answers as the running window: without its address
    // the new one does not hand over to it and close.
    if let Some(path) = crate::single_instance::file() {
        let _ = std::fs::remove_file(path);
    }
    if let Err(error) = std::process::Command::new(&target).args(restart_args()).spawn() {
        eprintln!("restart: {error}");
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn restart_if_requested() {}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, updater: &mut Updater, events: Vec<egui::Event>) -> (Vec<(String, egui::Pos2)>, bool) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 800.0))),
            events,
            ..Default::default()
        };
        let mut closed = false;
        let mut output = ctx.run_ui(input, |ui| closed = updater.show(ui.ctx(), false, ProxyConfig::default));
        output.textures_delta.clear();
        let texts = output.shapes.into_iter().filter_map(|shape| match shape.shape {
            egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.pos)),
            _ => None,
        });
        (texts.collect(), closed)
    }

    #[test]
    fn the_card_tells_what_is_new_and_stays_closed() {
        let ctx = egui::Context::default();
        let mut updater = Updater::new(false, true, String::new());
        assert!(!updater.supported(), "only an AppImage updates itself");
        assert!(frame(&ctx, &mut updater, vec![]).0.is_empty());
        updater.fixture();
        frame(&ctx, &mut updater, vec![]);
        let (texts, _) = frame(&ctx, &mut updater, vec![]);
        let at = |wanted: &str| texts.iter().find(|(text, _)| text.contains(wanted)).map(|(_, pos)| *pos);
        for wanted in ["9.9.9", "Novidades", "•  Prévia de links ao digitar.", "some no fim da conversa. Detalhes", "Atualizar"] {
            assert!(at(wanted).is_some(), "{wanted}: {texts:?}");
        }
        assert!(at("Plataformas").is_none() && at("Baixe o arquivo").is_none() && at("**").is_none(), "{texts:?}");

        let pos = at("×").unwrap() + vec2(3.0, 6.0);
        let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        frame(&ctx, &mut updater, vec![egui::Event::PointerMoved(pos)]);
        assert!(frame(&ctx, &mut updater, vec![press(true), press(false)]).1);
        assert!(frame(&ctx, &mut updater, vec![]).0.is_empty());
        assert_eq!((updater.dismissed.as_str(), updater.available()), ("9.9.9", Some("9.9.9")));

        // Found again on the next start: quiet, but one click away.
        let release = updater.release.take();
        updater.apply(Event::Checked { manual: false, result: Ok(release) });
        assert!(!updater.shown);
        updater.open();
        assert!(updater.shown);
    }

    #[test]
    fn it_restarts_only_after_a_good_install_and_when_idle() {
        let ctx = egui::Context::default();
        let mut updater = Updater::new(false, true, String::new());
        updater.fixture();
        let send = updater.events.0.clone();
        let mut tick = |busy, event| {
            send.send(event).unwrap();
            let restart = updater.tick(&ctx, ProxyConfig::default, busy);
            (restart, format!("{:?}", updater.phase))
        };
        assert_eq!(tick(false, Event::Progress(0.5)), (false, "Downloading(0.5)".into()));
        let (restart, phase) = tick(false, Event::Installed(Err(UiError::new("UPDATE_CHECKSUM", "x"))));
        assert!(!restart && phase.contains("Nada foi alterado"), "{phase}");
        assert_eq!(tick(true, Event::Installed(Ok(()))), (false, "Installed".into()));
        assert!(updater.tick(&ctx, ProxyConfig::default, false));
    }

    #[test]
    fn a_failed_check_is_repeated_sooner() {
        let mut updater = Updater::new(false, true, String::new());
        let mut wait = |result| {
            updater.apply(Event::Checked { manual: true, result });
            (updater.next_check.unwrap() - Instant::now(), updater.status.clone().unwrap())
        };
        let (failed, status) = wait(Err(UiError::new("UPDATE_LIMIT", "GitHub answered HTTP 403")));
        assert!(failed <= RETRY && !status.contains("403"), "{status}");
        assert!(wait(Ok(None)).0 > RETRY);
    }

    #[test]
    fn a_release_without_its_files_is_not_offered() {
        let mut updater = Updater::new(false, true, String::new());
        updater.fixture();
        let mut release = updater.release.take().unwrap();
        release.asset = None;
        updater.apply(Event::Checked { manual: true, result: Ok(Some(release)) });
        assert!(updater.available().is_none() && updater.status.is_some());
    }
}

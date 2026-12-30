use eframe::egui::{self, Align2, Color32, Context, FontId, Pos2, Stroke, StrokeKind, vec2};

const LINKS: [(&str, &str, &str); 3] = [
    // The fork's own home until the repository itself is renamed.
    (
        "Rustgram no GitHub",
        "Código-fonte e novidades do projeto",
        "https://github.com/FelipeMayerDev/rustgram",
    ),
    (
        "Perguntas frequentes do Telegram",
        "Respostas sobre recursos e contas do Telegram",
        "https://telegram.org/faq",
    ),
    (
        "Relatar um problema",
        "Envie sua opinião ao projeto Rustgram",
        "https://github.com/FelipeMayerDev/rustgram/issues",
    ),
];

/// Whether it was closed, and whether an update preference changed.
pub fn show(
    ctx: &Context,
    fixture: bool,
    updater: &mut crate::updater::Updater,
    proxy: rustgram_core::proxy::ProxyConfig,
) -> (bool, bool) {
    let theme = crate::theme::current(ctx);
    let frame = egui::Frame::popup(&ctx.global_style())
        .fill(theme.colors.window_bg)
        .inner_margin(egui::Margin::same(22))
        .corner_radius(10)
        .stroke(Stroke::new(1.0, theme.colors.border));
    let mut close = false;
    let mut changed = false;
    let modal = egui::Modal::new(egui::Id::unique("rustgram-about-dialog"))
        .frame(frame)
        .backdrop_color(Color32::from_black_alpha(176))
        .show(ctx, |ui| {
            ui.set_width(390.0);
            ui.horizontal(|ui| {
                ui.heading("Sobre o Rustgram");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_sized(vec2(30.0, 28.0), egui::Button::new("×"))
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
            ui.add_space(12.0);

            ui.vertical_centered(|ui| {
                crate::appearance::app_icon(ui, 72.0);
                ui.add_space(7.0);
                ui.label(egui::RichText::new("Rustgram").size(23.0).strong());
                ui.label(
                    egui::RichText::new(format!("Versão {}", env!("CARGO_PKG_VERSION")))
                        .size(12.0)
                        .color(theme.colors.dialogs_text_fg),
                );
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("Um cliente de Telegram nativo e de código aberto.")
                        .color(theme.colors.window_fg),
                );
                ui.label(
                    egui::RichText::new("Não oficial e sem vínculo com o Telegram.")
                        .small()
                        .color(theme.colors.dialogs_text_fg),
                );
            });

            if updater.supported() || fixture {
                ui.add_space(14.0);
                changed = updater.about_rows(ui, || proxy);
            }

            ui.add_space(18.0);
            ui.separator();
            ui.add_space(10.0);
            for (index, (title, description, url)) in LINKS.iter().enumerate() {
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 52.0), egui::Sense::click());
                let fill = if response.hovered() {
                    theme.colors.dialogs_bg_over
                } else {
                    theme.colors.filter_input_inactive_bg
                };
                ui.painter().rect_filled(rect, 8.0, fill);
                ui.painter().rect_stroke(
                    rect,
                    8.0,
                    Stroke::new(1.0, theme.colors.border),
                    StrokeKind::Inside,
                );
                ui.painter().text(
                    Pos2::new(rect.left() + 13.0, rect.center().y - 7.0),
                    Align2::LEFT_CENTER,
                    *title,
                    FontId::proportional(14.0),
                    theme.colors.window_active_text_fg,
                );
                ui.painter().text(
                    Pos2::new(rect.left() + 13.0, rect.center().y + 10.0),
                    Align2::LEFT_CENTER,
                    *description,
                    FontId::proportional(11.0),
                    theme.colors.dialogs_text_fg,
                );
                ui.painter().text(
                    Pos2::new(rect.right() - 15.0, rect.center().y),
                    Align2::CENTER_CENTER,
                    "↗",
                    FontId::proportional(15.0),
                    theme.colors.dialogs_text_fg,
                );
                if response.clicked() && !fixture {
                    ctx.open_url(egui::OpenUrl::new_tab(*url));
                }
                ui.add_space(if index + 1 == LINKS.len() { 0.0 } else { 7.0 });
            }

            ui.add_space(12.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    egui::RichText::new("Licença MIT")
                        .small()
                        .color(theme.colors.dialogs_text_fg),
                );
            });
        });
    (close || modal.should_close(), changed)
}

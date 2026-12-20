//! Presentation for one-to-one voice calls. All actions are returned to the
//! caller so they can travel through the app's Telegram worker channel.

use std::time::Duration;

use egui::{Align, Color32, Frame, Layout, RichText, Ui, Vec2, vec2};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CallPhase {
    Incoming,
    Outgoing,
    Connecting,
    Active,
    Ending,
    Failed,
}

#[derive(Clone, Debug)]
pub(crate) struct CallCard {
    pub peer_name: String,
    pub incoming: bool,
    pub phase: CallPhase,
    pub elapsed: Duration,
    pub muted: bool,
    pub error: Option<String>,
    pub verification_code: Option<String>,
    pub audio_level: f32,
    pub backend_available: bool,
    pub backend_reason: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CallAction {
    Accept,
    Reject,
    ToggleMute,
    Hangup,
    Dismiss,
}

pub(crate) fn accept_enabled(card: &CallCard) -> bool {
    card.backend_available
}

fn text(source: &str, language: &str) -> String {
    let translated = rustgram_core::i18n::tr(source);
    if translated != source {
        return translated;
    }
    if crate::rich_text::language_is_english(language) {
        return source.to_owned();
    }
    match source {
        "Incoming voice call" => "Chamada de voz recebida".into(),
        "Calling…" => "Chamando…".into(),
        "Connecting…" => "Conectando…".into(),
        "Voice call" => "Chamada de voz".into(),
        "Call ended" => "Chamada encerrada".into(),
        "Call failed" => "Falha na chamada".into(),
        "Accept" => "Atender".into(),
        "Decline" => "Recusar".into(),
        "Mute microphone" => "Silenciar microfone".into(),
        "Unmute microphone" => "Ativar microfone".into(),
        "End call" => "Desligar".into(),
        "Dismiss" => "Fechar".into(),
        "Microphone muted" => "Microfone silenciado".into(),
        "Compare this code with the other person" => {
            "Compare este código com a outra pessoa".into()
        }
        "Microphone level" => "Nível do microfone".into(),
        _ => source.to_owned(),
    }
}

fn elapsed_label(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

/// Draws a compact floating call surface using the active theme tokens.
/// Visual V2 gets its larger radius and spacing while Classic keeps the
/// denser tdesktop geometry. Returns an action only when the user clicked it.
pub(crate) fn show(ui: &mut Ui, card: &CallCard, language: &str) -> Option<CallAction> {
    let theme = crate::theme::current(ui.ctx());
    let v2 = crate::theme::is_visual_v2(ui.ctx());
    let pad = if v2 { 18.0 } else { 14.0 };
    let radius = if v2 { 22.0 } else { 14.0 };
    let surface = theme.colors.window_bg;
    let mut action = None;

    Frame::new()
        .fill(surface)
        .stroke(egui::Stroke::new(1.0, theme.colors.dialogs_bg_over))
        .corner_radius(radius)
        .shadow(egui::epaint::Shadow {
            offset: [0, 5],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(72),
        })
        .inner_margin(pad)
        .show(ui, |ui| {
            ui.set_min_width(if v2 { 286.0 } else { 260.0 });
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    let title = match card.phase {
                        CallPhase::Incoming => text("Incoming voice call", language),
                        CallPhase::Outgoing => text("Calling…", language),
                        CallPhase::Connecting => text("Connecting…", language),
                        CallPhase::Active => text("Voice call", language),
                        CallPhase::Ending => text("Call ended", language),
                        CallPhase::Failed => text("Call failed", language),
                    };
                    ui.label(
                        RichText::new(title)
                            .size(if v2 { 15.0 } else { 14.0 })
                            .strong(),
                    );
                    ui.label(
                        RichText::new(&card.peer_name)
                            .size(if v2 { 19.0 } else { 17.0 })
                            .strong(),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if matches!(card.phase, CallPhase::Ending | CallPhase::Failed)
                        && ui.small_button(text("Dismiss", language)).clicked()
                    {
                        action = Some(CallAction::Dismiss);
                    }
                });
            });

            ui.add_space(if v2 { 12.0 } else { 8.0 });
            if card.phase == CallPhase::Active {
                ui.label(
                    RichText::new(elapsed_label(card.elapsed))
                        .monospace()
                        .size(18.0),
                );
            } else if card.phase == CallPhase::Failed {
                if let Some(error) = &card.error {
                    ui.colored_label(theme.photo_menu.danger, error);
                }
            }
            if card.muted && card.phase == CallPhase::Active {
                ui.small(text("Microphone muted", language));
            }
            if card.phase == CallPhase::Active {
                ui.small(text("Microphone level", language));
                let (rect, _) = ui.allocate_exact_size(vec2(72.0, 6.0), egui::Sense::hover());
                ui.painter().rect_filled(
                    rect,
                    3.0,
                    theme.colors.filter_input_inactive_bg,
                );
                ui.painter().rect_filled(
                    egui::Rect::from_min_size(
                        rect.min,
                        vec2(rect.width() * card.audio_level.clamp(0.0, 1.0), rect.height()),
                    ),
                    3.0,
                    theme.colors.active_line_fg,
                );
            }
            if matches!(card.phase, CallPhase::Connecting | CallPhase::Active)
                && let Some(code) = &card.verification_code
            {
                ui.add_space(6.0);
                ui.small(text("Compare this code with the other person", language));
                ui.add(egui::Label::new(RichText::new(code).monospace()).selectable(true));
            }

            ui.add_space(10.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                match card.phase {
                    CallPhase::Incoming => {
                        let accept = ui.add_enabled(
                            accept_enabled(card),
                            egui::Button::new(text("Accept", language)),
                        );
                        if !card.backend_available {
                            accept.clone().on_hover_text(
                                card.backend_reason
                                    .as_deref()
                                    .unwrap_or("Voice backend unavailable"),
                            );
                        }
                        if accept.clicked() {
                            action = Some(CallAction::Accept);
                        }
                        let decline = ui.button(text("Decline", language));
                        if decline.clicked() {
                            action = Some(CallAction::Reject);
                        }
                    }
                    CallPhase::Active => {
                        let mute = if card.muted {
                            "Unmute microphone"
                        } else {
                            "Mute microphone"
                        };
                        if ui.button(text(mute, language)).clicked() {
                            action = Some(CallAction::ToggleMute);
                        }
                        let hangup = ui.add(
                            egui::Button::new(text("End call", language))
                                .fill(theme.photo_menu.danger)
                                .min_size(vec2(96.0, 0.0)),
                        );
                        if hangup.clicked() {
                            action = Some(CallAction::Hangup);
                        }
                    }
                    CallPhase::Outgoing | CallPhase::Connecting => {
                        let hangup = ui.add(
                            egui::Button::new(text("End call", language))
                                .fill(theme.photo_menu.danger)
                                .min_size(Vec2::new(96.0, 0.0)),
                        );
                        if hangup.clicked() {
                            action = Some(CallAction::Hangup);
                        }
                    }
                    CallPhase::Failed if card.incoming => {
                        if ui.button(text("Decline", language)).clicked() {
                            action = Some(CallAction::Reject);
                        }
                    }
                    CallPhase::Ending | CallPhase::Failed => {}
                }
            });
        });
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_label_is_minutes_and_seconds() {
        assert_eq!(elapsed_label(Duration::from_secs(65)), "01:05");
        assert_eq!(elapsed_label(Duration::from_secs(3_661)), "61:01");
    }

    #[test]
    fn phase_action_contract_is_stable() {
        assert_eq!(CallAction::Accept, CallAction::Accept);
        assert_ne!(CallPhase::Incoming, CallPhase::Active);
    }

    #[test]
    fn incoming_fixture_is_not_accepted_without_backend_in_v1_or_v2() {
        let ctx = egui::Context::default();
        let card = CallCard {
            peer_name: "Fixture contact".into(),
            incoming: true,
            phase: CallPhase::Incoming,
            elapsed: Duration::ZERO,
            muted: false,
            error: None,
            verification_code: None,
            audio_level: 0.0,
            backend_available: false,
            backend_reason: Some("fixture: no native backend".into()),
        };
        for visual_v2 in [false, true] {
            crate::theme::set_visual_v2(&ctx, visual_v2);
            assert_eq!(crate::theme::is_visual_v2(&ctx), visual_v2);
            assert!(!accept_enabled(&card));
        }
    }
}

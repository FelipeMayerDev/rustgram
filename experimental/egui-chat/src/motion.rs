//! Shared motion helpers matching Telegram Web A's transitions.

use egui::{Context, Id};

/// Web A menu/popup transition length (`--transition-duration`-ish).
pub const MENU_SECS: f32 = 0.15;
/// Web A modal / overlay fade.
pub const MODAL_SECS: f32 = 0.2;

/// CSS ease, cubic-bezier(0.25, 0.1, 0.25, 1).
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t == 0.0 || t == 1.0 {
        return t;
    }
    // Invert x before evaluating y. The curve is strictly increasing.
    let mut u = t;
    for _ in 0..5 {
        let x = u * (0.75 + u * (u - 0.75));
        u -= (x - t) / (0.75 + u * (3.0 * u - 1.5));
    }
    u * (0.3 + u * (2.4 - 1.7 * u))
}

#[test]
fn css_ease_matches_control_curve() {
    assert_eq!(ease(0.0), 0.0);
    assert!((ease(0.5) - 0.8024).abs() < 0.0001);
    assert_eq!(ease(1.0), 1.0);
}

/// 0..=1 progress of a boolean state with Web A easing; requests repaints while moving.
/// When UI effects are disabled or the window is visually suspended, snaps immediately
/// without scheduling repaints.
pub fn progress(ctx: &Context, id: Id, on: bool, secs: f32) -> f32 {
    if !crate::power::effects_allowed(ctx) {
        return if on { 1.0 } else { 0.0 };
    }
    ctx.animate_bool_with_time_and_easing(id, on, secs, ease)
}

pub fn menu_progress(ctx: &Context, id: Id, on: bool) -> f32 {
    progress(ctx, id, on, MENU_SECS)
}

/// Position of a panel sliding in from an edge: 0 is off screen, 1 is in place.
/// Unlike [`progress`], a reversal starts from the current position, because
/// egui mirrors an asymmetric easing curve when a boolean flips midway.
#[derive(Default)]
pub struct Slide {
    pub open: bool,
    from: f32,
    start: f64,
    last_frame: Option<u64>,
}

impl Slide {
    /// Call on every frame. Snaps when `animate` is off, when effects are off,
    /// and when the previous frame did not draw it (start, lock screen, tray).
    pub fn step(&mut self, ctx: &Context, open: bool, animate: bool) -> f32 {
        let now = ctx.input(|input| input.time);
        let frame = ctx.cumulative_frame_nr();
        let seen = self.last_frame.replace(frame).is_some_and(|last| frame <= last + 1);
        if open != self.open {
            self.from = self.at(now);
            self.open = open;
            self.start = if animate { now } else { f64::NEG_INFINITY };
        }
        if !seen || !crate::power::effects_allowed(ctx) || ctx.global_style().animation_time <= 0.0 {
            self.start = f64::NEG_INFINITY;
        }
        if now - self.start < f64::from(MODAL_SECS) {
            ctx.request_repaint();
        }
        self.at(now)
    }

    fn at(&self, now: f64) -> f32 {
        let t = ((now - self.start) / f64::from(MODAL_SECS)).clamp(0.0, 1.0) as f32;
        let to = f32::from(u8::from(self.open));
        self.from + (to - self.from) * egui::emath::easing::cubic_out(t)
    }
}

/// Web A-style click ripple: a circle grows from the press point and fades out.
/// `painter` must already be clipped to `rect`.
pub fn ripple(
    painter: &egui::Painter,
    response: &egui::Response,
    rect: egui::Rect,
    color: egui::Color32,
) {
    const SECS: f32 = 0.6;
    let ctx = &response.ctx;
    let id = response.id.with("ripple");
    if !crate::power::effects_allowed(ctx) {
        ctx.data_mut(|d| d.remove::<(egui::Pos2, f64)>(id));
        return;
    }
    if (response.is_pointer_button_down_on() || response.clicked_by(egui::PointerButton::Primary))
        && ctx.input(|i| i.pointer.primary_pressed())
    {
        let origin = response.interact_pointer_pos().unwrap_or(rect.center());
        let now = ctx.input(|i| i.time);
        ctx.data_mut(|d| d.insert_temp(id, (origin, now)));
    }
    let Some((origin, start)) = ctx.data(|d| d.get_temp::<(egui::Pos2, f64)>(id)) else {
        return;
    };
    let t = ((ctx.input(|i| i.time) - start) as f32 / SECS).clamp(0.0, 1.0);
    // Don't restart while the button is still held down, and clear once finished.
    if t >= 1.0 {
        if !response.is_pointer_button_down_on() {
            ctx.data_mut(|d| d.remove::<(egui::Pos2, f64)>(id));
        }
        return;
    }
    let far = [
        rect.left_top(),
        rect.right_top(),
        rect.left_bottom(),
        rect.right_bottom(),
    ]
    .iter()
    .map(|c| c.distance(origin))
    .fold(0.0_f32, f32::max);
    let radius = far * ease(t);
    let alpha = (1.0 - t) * 0.5;
    painter.circle_filled(origin, radius, color.gamma_multiply(alpha));
    ctx.request_repaint();
}

#[cfg(test)]
mod power_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn progress_snaps_without_repaints_when_effects_disabled_or_suspended() {
        let ctx = Context::default();
        let mut settings = crate::power::PowerSavingSettings::default();
        settings.effects = false;
        crate::power::sync_context(&ctx, &settings, crate::power::WindowState::Active, false, false);

        let id = Id::new("power-test-progress");
        let mut value = 0.0;
        for _ in 0..2 {
            let mut bootstrap = ctx.run_ui(egui::RawInput::default(), |_| {});
            bootstrap.textures_delta.clear();
        }
        let mut out = ctx.run_ui(
            egui::RawInput {
                time: Some(0.0),
                ..Default::default()
            },
            |ui| {
                value = progress(ui.ctx(), id, true, 0.5);
            },
        );
        out.textures_delta.clear();
        assert_eq!(value, 1.0);
        let delay = out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|vp| vp.repaint_delay)
            .unwrap_or(Duration::MAX);
        assert_eq!(delay, Duration::MAX, "snapped progress must not schedule a repaint");

        // Suspended window also snaps immediately even if effects toggle is on.
        crate::power::sync_context(
            &ctx,
            &crate::power::PowerSavingSettings::default(),
            crate::power::WindowState::Suspended,
            true,
            false,
        );
        let mut out = ctx.run_ui(
            egui::RawInput {
                time: Some(1.0),
                ..Default::default()
            },
            |ui| {
                value = progress(ui.ctx(), id, false, 0.5);
            },
        );
        out.textures_delta.clear();
        assert_eq!(value, 0.0);
        let delay = out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|vp| vp.repaint_delay)
            .unwrap_or(Duration::MAX);
        assert_eq!(delay, Duration::MAX);
    }
}

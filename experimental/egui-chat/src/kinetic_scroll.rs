//! Touchpad inertia. macOS keeps sending scroll events after the fingers lift;
//! Wayland only says that they did (`axis_stop`, a wheel `TouchPhase::End`)
//! and leaves the glide to the application. Mouse wheels never send that end.

use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, RawInput, TouchPhase, Vec2};

/// Seconds for the glide to lose 63% of its speed; it travels `speed * GLIDE_SECS`.
/// The knob for how long it feels.
const GLIDE_SECS: f32 = 0.325;
/// Only the end of the gesture sets the speed, not its average.
const SAMPLE_WINDOW: f64 = 0.1;
/// Fingers that rested this long before lifting meant to stop.
const REST_SECS: f64 = 0.05;
/// Points per second below which a glide does not start, and where it ends.
const START_SPEED: f32 = 60.0;
const STOP_SPEED: f32 = 5.0;
/// Pointer travel that counts as touching the pad again, not lift-off jitter.
const POINTER_SLACK: f32 = 8.0;

#[derive(Default)]
pub struct KineticScroll {
    samples: Vec<(f64, Vec2)>,
    glide: Option<Glide>,
    pointer: Option<Pos2>,
}

struct Glide {
    velocity: Vec2,
    last: f64,
    pointer: Option<Pos2>,
}

impl KineticScroll {
    pub fn active(&self) -> bool {
        self.glide.is_some()
    }

    /// Feeds one frame's input and appends the glide's scroll events to it.
    pub fn update(&mut self, input: &mut RawInput, allowed: bool) {
        let Some(now) = input.time else { return };
        let was_gliding = self.active();
        let mut lifted = false;
        for event in &input.events {
            match event {
                Event::MouseWheel { unit, delta, phase, source, modifiers, .. } => {
                    self.glide = None;
                    lifted = false;
                    if *unit != MouseWheelUnit::Point
                        || *source != MouseWheelSource::Unknown
                        || modifiers.any()
                    {
                        self.samples.clear();
                        continue;
                    }
                    match phase {
                        TouchPhase::Start => {
                            self.samples.clear();
                            self.samples.push((now, *delta));
                        }
                        TouchPhase::Move => self.samples.push((now, *delta)),
                        TouchPhase::End => lifted = true,
                        TouchPhase::Cancel => self.samples.clear(),
                    }
                }
                Event::PointerMoved(pos) => {
                    self.pointer = Some(*pos);
                    if self.glide.as_ref().is_some_and(|glide| {
                        glide.pointer.is_none_or(|from| from.distance(*pos) > POINTER_SLACK)
                    }) {
                        self.glide = None;
                    }
                }
                Event::PointerButton { pressed: true, .. }
                | Event::Key { pressed: true, .. }
                | Event::Zoom(_)
                | Event::PointerGone
                | Event::WindowFocused(false) => {
                    self.glide = None;
                    self.samples.clear();
                    lifted = false;
                }
                _ => {}
            }
        }
        self.samples.retain(|(time, _)| now - time <= SAMPLE_WINDOW);
        if !allowed {
            self.glide = None;
            self.samples.clear();
        }
        if lifted {
            let velocity = self.release_velocity(now);
            self.samples.clear();
            if velocity.length() >= START_SPEED {
                self.glide = Some(Glide {
                    velocity,
                    last: now - f64::from(input.predicted_dt),
                    pointer: self.pointer,
                });
                // A started gesture is applied as is; a loose delta is smoothed again.
                input.events.push(wheel(TouchPhase::Start, Vec2::ZERO));
            }
        }
        if let Some(glide) = &mut self.glide {
            // A stalled frame must not become a jump.
            let dt = ((now - glide.last) as f32).clamp(0.0, 0.05);
            glide.last = now;
            let decay = (-dt / GLIDE_SECS).exp();
            let delta = glide.velocity * GLIDE_SECS * (1.0 - decay);
            glide.velocity *= decay;
            if glide.velocity.length() >= STOP_SPEED {
                input.events.push(wheel(TouchPhase::Move, delta));
                return;
            }
            self.glide = None;
        }
        // New fingers bring their own start; anything else must close the gesture.
        let new_scroll = input.events.iter().any(|event| matches!(event, Event::MouseWheel { .. }));
        if was_gliding && !new_scroll {
            input.events.push(wheel(TouchPhase::End, Vec2::ZERO));
        }
    }

    fn release_velocity(&self, now: f64) -> Vec2 {
        let (Some((first, _)), Some((last, _))) = (self.samples.first(), self.samples.last()) else {
            return Vec2::ZERO;
        };
        let span = last - first;
        if now - last > REST_SECS || span <= 0.0 {
            return Vec2::ZERO;
        }
        // The first frame's movement happened before the span starts.
        let moved = self
            .samples
            .iter()
            .filter(|(time, _)| time > first)
            .fold(Vec2::ZERO, |sum, (_, delta)| sum + *delta);
        moved / (span as f32).max(0.008)
    }
}

/// `Unknown`, like the finger scroll it continues, keeps each list's speed.
fn wheel(phase: TouchPhase, delta: Vec2) -> Event {
    Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta,
        phase,
        source: MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::vec2;

    const DT: f64 = 1.0 / 60.0;

    fn frame(scroll: &mut KineticScroll, time: f64, events: Vec<Event>) -> Vec<Event> {
        let given = events.len();
        let mut input = RawInput { time: Some(time), events, ..Default::default() };
        scroll.update(&mut input, true);
        input.events.split_off(given)
    }

    fn moved(events: &[Event]) -> f32 {
        events
            .iter()
            .map(|event| match event {
                Event::MouseWheel { delta, .. } => delta.y,
                _ => 0.0,
            })
            .sum()
    }

    /// Ten frames at 600 points per second.
    fn swipe(scroll: &mut KineticScroll) -> f64 {
        for step in 0..10 {
            let phase = if step == 0 { TouchPhase::Start } else { TouchPhase::Move };
            let added = frame(scroll, f64::from(step) * DT, vec![wheel(phase, vec2(0.0, 10.0))]);
            assert!(added.is_empty());
        }
        9.0 * DT
    }

    #[test]
    fn lifting_the_fingers_glides_and_slows_to_a_stop() {
        let mut scroll = KineticScroll::default();
        let mut time = swipe(&mut scroll) + DT;
        let mut last = moved(&frame(&mut scroll, time, vec![wheel(TouchPhase::End, Vec2::ZERO)]));
        assert!((9.0..=10.0).contains(&last), "keeps the finger speed: {last}");
        let mut total = last;
        while scroll.active() {
            time += DT;
            let step = moved(&frame(&mut scroll, time, vec![]));
            assert!(step < last);
            last = step;
            total += step;
        }
        assert!((180.0..=200.0).contains(&total), "{total}");
        assert!(frame(&mut scroll, time + DT, vec![]).is_empty());
    }

    #[test]
    fn resting_touching_again_or_a_wheel_does_not_glide() {
        let end = || vec![wheel(TouchPhase::End, Vec2::ZERO)];
        let mut scroll = KineticScroll::default();
        let time = swipe(&mut scroll);
        assert!(frame(&mut scroll, time + 0.08, end()).is_empty(), "rested before lifting");

        for stop in [
            wheel(TouchPhase::Start, vec2(0.0, -3.0)),
            Event::PointerMoved(Pos2::new(50.0, 50.0)),
        ] {
            let mut scroll = KineticScroll::default();
            frame(&mut scroll, -DT, vec![Event::PointerMoved(Pos2::ZERO)]);
            let time = swipe(&mut scroll) + DT;
            frame(&mut scroll, time, end());
            assert!(scroll.active());
            assert_eq!(moved(&frame(&mut scroll, time + DT, vec![stop])), 0.0);
            assert!(!scroll.active());
        }

        // A wheel notch has no end.
        let mut scroll = KineticScroll::default();
        frame(&mut scroll, 0.0, vec![wheel(TouchPhase::Start, vec2(0.0, 40.0))]);
        frame(&mut scroll, DT, vec![wheel(TouchPhase::Move, vec2(0.0, 40.0))]);
        assert!(!scroll.active());
    }
}

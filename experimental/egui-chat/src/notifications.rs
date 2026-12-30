//! Desktop notification adapter for the core incoming-message stream.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use rustgram_core::updates::{NotificationPreferences, Notifier, UiSink};

static MUTE_ALL: AtomicBool = AtomicBool::new(false);
/// Chats to open, from clicks on notification bodies; the window drains this.
static CLICKS: Mutex<Vec<(i64, i32)>> = Mutex::new(Vec::new());

pub fn mute_all() -> bool {
    MUTE_ALL.load(Ordering::Relaxed)
}

pub fn set_mute_all(on: bool) {
    if MUTE_ALL.swap(on, Ordering::Relaxed) != on {
        crate::tray::request_sync();
    }
}

/// Queues a chat to open, from a notification click (D-Bus thread).
pub fn push_click(peer: i64, message: i32) {
    if let Ok(mut clicks) = CLICKS.lock() {
        clicks.push((peer, message));
    }
}

/// The queued notification clicks, oldest first; drains the queue.
pub fn drain_clicks() -> Vec<(i64, i32)> {
    CLICKS
        .lock()
        .map(|mut clicks| std::mem::take(&mut *clicks))
        .unwrap_or_default()
}

/// egui's window focus is checked by the core before notifying the open chat.
pub struct DesktopNotifier {
    context: egui::Context,
    /// Core cache dir; chat photos live in `avatars/{peer}_{photo}.jpg`.
    cache_dir: std::path::PathBuf,
}

impl DesktopNotifier {
    pub fn install(
        context: egui::Context,
        cache_dir: std::path::PathBuf,
        ui: &UiSink,
        preferences: NotificationPreferences,
    ) {
        ui.set_notification_preferences(preferences);
        ui.set_notifier(Box::new(Self { context, cache_dir }));
    }
}

impl Notifier for DesktopNotifier {
    fn looking(&self) -> bool {
        if crate::power::is_window_obscured(&self.context) {
            return false;
        }
        self.context.input(|input| {
            let focused = input.viewport().focused.unwrap_or(input.focused);
            focused && input.viewport().minimized != Some(true)
        })
    }

    fn show(&self, title: String, body: String, avatar: Option<(i64, String)>, sound: bool) {
        self.show_with_target(title, "", body, avatar, sound, None);
    }

    fn show_with_target(
        &self,
        title: String,
        sender: &str,
        body: String,
        avatar: Option<(i64, String)>,
        sound: bool,
        target: Option<(i64, i32)>,
    ) {
        if mute_all() {
            return;
        }
        let context = self.context.clone();
        #[cfg(windows)]
        {
            use crate::notification_popup as popup;
            if popup::busy() {
                return;
            }
            if sound {
                popup::play_sound();
            }
            let text = match body.strip_prefix(sender).and_then(|rest| rest.strip_prefix(": ")) {
                Some(text) if !sender.is_empty() => text.to_owned(),
                _ => body,
            };
            let photo = avatar
                .and_then(|(peer, photo)| crate::cache_chat::avatar(&self.cache_dir, peer, photo.parse().ok()?))
                .map(|image| context.load_texture("notification", image, egui::TextureOptions::LINEAR));
            popup::push(&context, popup::Popup { title, sender: sender.to_owned(), text, photo, target });
        }
        #[cfg(not(windows))]
        show_desktop(context, &self.cache_dir, title, body, avatar, sound, target);
        #[cfg(not(windows))]
        let _ = sender;
    }
}

#[cfg(not(windows))]
fn show_desktop(
    context: egui::Context,
    cache_dir: &std::path::Path,
    title: String,
    body: String,
    avatar: Option<(i64, String)>,
    sound: bool,
    target: Option<(i64, i32)>,
) {
    // ponytail: only photos already cached by the chat list; a chat never
    // shown keeps the app icon (download it here if that matters).
    let picture = avatar
        .map(|(peer, photo)| cache_dir.join("avatars").join(format!("{peer}_{photo}.jpg")))
        .filter(|path| path.is_file());
    // D-Bus and the native notification APIs may block while showing a
    // toast, so keep the update-stream task free to receive new messages.
    std::thread::spawn(move || {
        let mut notification = notify_rust::Notification::new();
        notification.appname("Rustgram").summary(&title).body(&body);
        // Sender photo like Telegram: image hint for spec daemons, app icon for mako/dunst.
        if let Some(path) = picture.as_deref().and_then(|p| p.to_str()) {
            notification.image_path(path).icon(path);
        } else {
            #[cfg(target_os = "linux")]
            notification.icon("rustgram");
        }
        // The freedesktop new-message sound; daemons without it fall
        // back to their own default when the hint names a missing file.
        if sound {
            notification.sound_name("message-new-instant");
        }
        let Some((peer, message)) = target else {
            let _ = notification.show();
            return;
        };
        // Click-to-open: per the specification the body click activates
        // the "default" action, so it stays invisible on servers that
        // render actions as buttons. Daemons that ignore actions (GNOME
        // Shell) only close the toast; the tray and the window remain.
        notification.action("default", "");
        if let Ok(handle) = notification.show() {
            handle.wait_for_action(|action| {
                if action == "default" {
                    push_click(peer, message);
                    context.request_repaint();
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::time::{Duration, Instant};

    #[test]
    fn clicks_queue_in_order() {
        assert!(drain_clicks().is_empty());
        push_click(-8010, 41);
        push_click(723, 9);
        assert_eq!(drain_clicks(), vec![(-8010, 41), (723, 9)]);
        assert!(drain_clicks().is_empty());
    }

    #[test]
    fn looking_is_false_when_unfocused_minimized_or_hidden_so_notifications_keep_firing() {
        let ctx = egui::Context::default();
        let notifier = DesktopNotifier {
            context: ctx.clone(),
            cache_dir: std::env::temp_dir(),
        };

        // Focused & visible: user is looking at the open chat.
        let mut input = egui::RawInput::default();
        input.events = vec![egui::Event::WindowFocused(true)];
        input.viewports.entry(egui::ViewportId::ROOT).or_default().focused = Some(true);
        input.viewports.entry(egui::ViewportId::ROOT).or_default().minimized = Some(false);
        let mut output = ctx.run_ui(input.clone(), |_| {});
        output.textures_delta.clear();
        crate::power::sync_context(
            &ctx,
            &crate::power::PowerSavingSettings::default(),
            crate::power::WindowState::Active,
            false,
            false,
        );
        assert!(notifier.looking());

        // Focus lost: user is not looking, so notifications must be delivered.
        input.events = vec![egui::Event::WindowFocused(false)];
        input.viewports.entry(egui::ViewportId::ROOT).or_default().focused = Some(false);
        let mut output = ctx.run_ui(input.clone(), |_| {});
        output.textures_delta.clear();
        crate::power::sync_context(
            &ctx,
            &crate::power::PowerSavingSettings::default(),
            crate::power::WindowState::Unfocused,
            false,
            false,
        );
        assert!(!notifier.looking());

        // Minimized: even if focused flag lags, user is not looking.
        input.events = vec![egui::Event::WindowFocused(true)];
        input.viewports.entry(egui::ViewportId::ROOT).or_default().focused = Some(true);
        input.viewports.entry(egui::ViewportId::ROOT).or_default().minimized = Some(true);
        let mut output = ctx.run_ui(input.clone(), |_| {});
        output.textures_delta.clear();
        assert!(!notifier.looking());

        // Hidden to tray: obscured state forces looking() == false.
        input.events.clear();
        input.viewports.entry(egui::ViewportId::ROOT).or_default().minimized = Some(false);
        let mut output = ctx.run_ui(input, |_| {});
        output.textures_delta.clear();
        crate::power::sync_context(
            &ctx,
            &crate::power::PowerSavingSettings::default(),
            crate::power::WindowState::Suspended,
            false,
            true,
        );
        assert!(!notifier.looking());
    }

    /// Pops a real desktop toast with a click target. Run with
    /// `cargo test -- --ignored notification_toast_opens_its_chat` to see it
    /// and try the body click; it prints whether the click arrived, since
    /// only daemons that honour the freedesktop "default" action report it.
    #[test]
    #[ignore]
    fn notification_toast_opens_its_chat() {
        let notifier = DesktopNotifier {
            context: egui::Context::default(),
            cache_dir: std::env::temp_dir(),
        };
        notifier.show_with_target(
            "Maria Souza".into(),
            "",
            "Clique nesta notificação para abrir a conversa".into(),
            None,
            false,
            Some((-8010, 41)),
        );
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            if !drain_clicks().is_empty() {
                println!("click received: chat -8010, message 41");
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        println!("no click within 60 s (the daemon may not honour actions)");
    }
}

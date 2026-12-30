//! Live updates: one task reads Telegram's update stream, keeps the local
//! cache in step and forwards what the window needs to redraw.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use grammers_client::update::Update;
use grammers_client::{Client, InvocationError, tl};
use grammers_client::sender::UpdatesConfiguration;
use grammers_session::types::PeerId;
use grammers_session::updates::UpdatesLike;
use serde::Serialize;
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

use crate::chats::{self, PeerSummary};
use crate::store::Db;
use crate::tr;
use crate::store::chats::{self as cache, MessageRow, Presence};

/// Updates arriving within this window travel to the window as one batch,
/// so a burst costs one IPC hop and one redraw.
const BATCH_WINDOW: Duration = Duration::from_millis(30);
const MAX_BATCH: usize = 100;
const MAX_BACKOFF: Duration = Duration::from_secs(30);
const MAX_NOTIFIED_MESSAGES: usize = 4096;
const MAX_NOTIFICATION_AGE: i64 = 5 * 60;

/// Notification state for one updates task. Telegram replays updates during
/// catch-up and after reconnect, so age and message identity are checked
/// independently. The ID cache is bounded to keep long-running sessions small.
struct NotificationGate {
    session_started_at: i64,
    seen: HashSet<(i64, i32)>,
    order: VecDeque<(i64, i32)>,
    topic_read: HashMap<(i64, i32), i32>,
}

impl NotificationGate {
    fn new(session_started_at: i64) -> Self {
        Self { session_started_at, seen: HashSet::new(), order: VecDeque::new(), topic_read: HashMap::new() }
    }

    fn reconnect(&mut self, session_started_at: i64) {
        self.session_started_at = session_started_at;
    }

    /// Filters inexpensive message properties and remembers eligible IDs
    /// before consulting SQLite. Thus a replayed or old backlog entry never
    /// causes a database read.
    fn precheck(&mut self, message: &MessageRow, now: i64) -> bool {
        self.precheck_identity(
            message.peer_id,
            message.id,
            message.date,
            message.outgoing,
            now,
        )
    }

    fn precheck_identity(&mut self, peer_id: i64, id: i32, date: i64, outgoing: bool, now: i64) -> bool {
        if outgoing
            || date < self.session_started_at
            || now.saturating_sub(date) > MAX_NOTIFICATION_AGE
        {
            return false;
        }
        self.remember(peer_id, id)
    }

    fn is_unread(&self, id: i32, read_inbox: Option<i32>) -> bool {
        !read_inbox.is_some_and(|read| id <= read)
    }

    fn is_topic_unread(&self, peer_id: i64, topic_id: i32, id: i32) -> bool {
        !self.topic_read.get(&(peer_id, topic_id)).is_some_and(|read| id <= *read)
    }

    fn mark_topic_read(&mut self, peer_id: i64, topic_id: i32, max_id: i32) {
        self.topic_read.entry((peer_id, topic_id)).and_modify(|read| *read = (*read).max(max_id)).or_insert(max_id);
    }

    fn remember(&mut self, peer_id: i64, id: i32) -> bool {
        let key = (peer_id, id);
        if !self.seen.insert(key) {
            return false;
        }
        self.order.push_back(key);
        if self.order.len() > MAX_NOTIFIED_MESSAGES {
            if let Some(oldest) = self.order.pop_front() {
                self.seen.remove(&oldest);
            }
        }
        true
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum UiEvent {
    /// Lifecycle and opaque engine signaling for one-to-one calls.
    VoiceCall { event: crate::voice_call::VoiceCallEvent },
    /// A message was sent or received in `message.peer_id`.
    Message {
        message: MessageRow,
        /// Enough to show a chat that is not in the list yet.
        peer: PeerSummary,
    },
    /// A new forum reply routed to its thread instead of main history.
    TopicMessage { message: MessageRow, peer: PeerSummary, topic_id: i32 },
    /// An edit to a forum reply; callers must keep it inside that thread.
    TopicEdited { message: MessageRow, topic_id: i32 },
    /// Read marker for a forum thread; it does not change the main chat marker.
    TopicRead { peer_id: i64, topic_id: i32, unread: i32, max_id: i32 },
    Edited {
        message: MessageRow,
    },
    /// `peer_id` is only known for channels and supergroups.
    Deleted {
        peer_id: Option<i64>,
        ids: Vec<i32>,
        /// Those of `ids` whose copy on this device stays readable.
        kept: Vec<i32>,
    },
    /// Something a user did shows they were active at `at` (Unix time).
    /// Sent only while the user has that record turned on.
    LastActivity {
        user_id: i64,
        at: i64,
    },
    Connection {
        online: bool,
    },
    /// The other side read own messages in `peer_id` up to `max_id`.
    ReadOutbox {
        peer_id: i64,
        max_id: i32,
    },
    /// The chat was read (on another device too): `unread` messages are left.
    ReadInbox {
        peer_id: i64,
        unread: i32,
        max_id: i32,
    },
    /// `count` mentions/contents of a channel chat were read on any device.
    ReadContents {
        peer_id: i64,
        count: i32,
    },
    /// "Отметить как (не)прочитанное", on any device.
    UnreadMark {
        peer_id: i64,
        unread: bool,
    },
    /// The chat's cloud draft changed (another device). Empty text = cleared.
    Draft { peer_id: i64, draft: cache::CloudDraft },
    /// A forum thread's cloud draft, isolated by its topic root ID.
    TopicDraft { peer_id: i64, topic_id: i32, draft: cache::CloudDraft },
    /// The reactions under a message changed.
    Reactions {
        peer_id: i64,
        id: i32,
        reactions: Vec<cache::Reaction>,
    },
    /// Someone in `peer_id` is typing (or recording, uploading…); "cancel"
    /// when they stopped. Shown for a few seconds unless repeated.
    Typing {
        peer_id: i64,
        user_id: i64,
        action: &'static str,
    },
    /// The pinned messages of `peer_id` changed.
    Pinned {
        peer_id: i64,
    },
    /// Bytes of an outgoing file uploaded so far.
    Upload {
        token: String,
        bytes: u64,
    },
    /// A user's online status changed; `peer_id` is their private chat.
    Presence {
        peer_id: i64,
        presence: Presence,
    },
    /// A peer posted a story or one was read: the sidebar stories bar
    /// refetches.
    StoriesChanged,
    /// Telegram changed the account theme catalog. Consumers refresh it and
    /// reapply their existing local selection.
    TelegramThemesChanged,
    /// The background of one chat changed, here or on another device.
    ChatBackgroundChanged { peer_id: i64 },
}

/// Where events go: the window's queue.
/// `send` returns `false` once the window is gone.
pub trait EventSink: Send + Sync {
    fn send(&self, events: Vec<UiEvent>) -> bool;
}

/// System notifications and whether the user is looking at the window.
pub trait Notifier: Send + Sync {
    /// The main window is focused and not minimized.
    fn looking(&self) -> bool;
    /// `avatar`: the chat's peer ID and profile photo ID, when it has one.
    /// `sound` asks the desktop daemon to play the new-message sound.
    fn show(&self, title: String, body: String, avatar: Option<(i64, String)>, sound: bool);
    /// Like `show`, plus the (chat ID, message ID) the toast belongs to, so a
    /// click on it can open that chat. Notifiers that cannot map clicks back
    /// simply show the toast. Calls keep using `show` (there is no chat to
    /// open for a call). `sender` is who wrote in a group, whose name also
    /// starts `body` ("sender: text"); empty elsewhere.
    fn show_with_target(
        &self,
        title: String,
        sender: &str,
        body: String,
        avatar: Option<(i64, String)>,
        sound: bool,
        target: Option<(i64, i32)>,
    ) {
        let _ = (target, sender);
        self.show(title, body, avatar, sound);
    }
}

/// User-facing controls for desktop notifications. The core applies these
/// before any message text or sender name is handed to the system notifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotificationPreferences {
    pub enabled: bool,
    /// Alerts for one-on-one chats.
    pub private_chats: bool,
    /// Alerts for group messages.
    pub groups: bool,
    /// Alerts for channel posts.
    pub channels: bool,
    pub show_sender: bool,
    pub show_preview: bool,
    pub sound: bool,
    pub include_muted: bool,
}

impl Default for NotificationPreferences {
    fn default() -> Self {
        Self {
            enabled: true,
            private_chats: true,
            groups: true,
            channels: true,
            show_sender: true,
            show_preview: true,
            sound: true,
            include_muted: false,
        }
    }
}

/// The window's end of the event stream. It is replaced whenever the window
/// (re)subscribes; with no window attached, events are simply not sent and the
/// cache alone keeps up.
#[derive(Default)]
pub struct UiSink {
    channel: Mutex<Option<Box<dyn EventSink>>>,
    /// For system notifications; set once at start-up.
    notifier: std::sync::OnceLock<Box<dyn Notifier>>,
    notification_preferences: Mutex<NotificationPreferences>,
    /// The chat open in the window, or 0: its messages need no notification
    /// while the window has focus.
    active_chat: std::sync::atomic::AtomicI64,
}

impl UiSink {
    /// Forwards a voice-engine event generated outside the Telegram update loop.
    pub fn voice_call_event(&self, event: crate::voice_call::VoiceCallEvent) {
        self.send(vec![UiEvent::VoiceCall { event }]);
    }
    pub fn set_notifier(&self, notifier: Box<dyn Notifier>) {
        let _ = self.notifier.set(notifier);
    }

    pub fn set_active_chat(&self, peer_id: Option<i64>) {
        self.active_chat
            .store(peer_id.unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
    }

    pub fn set_notification_preferences(&self, preferences: NotificationPreferences) {
        if let Ok(mut current) = self.notification_preferences.lock() {
            *current = preferences;
        }
    }

    /// Shows a system notification for an incoming message unless the chat
    /// is muted or the user is looking at it right now. Works with the window
    /// closed to the tray too.
    fn notify(&self, db: &Db, message: &MessageRow, peer: &PeerSummary, sender: &str) {
        if message.outgoing {
            return;
        }
        let preferences = self.notification_preferences.lock().map_or_else(
            |_| NotificationPreferences::default(),
            |preferences| *preferences,
        );
        if !preferences.enabled {
            return;
        }
        let Some(notifier) = self.notifier.get() else { return };
        let active = self.active_chat.load(std::sync::atomic::Ordering::Relaxed);
        if active == message.peer_id && notifier.looking() {
            return;
        }
        let (muted, silent, listed_kind, listed_title, listed_photo) = match db.lock() {
            Ok(conn) => (
                cache::is_muted(&conn, message.peer_id),
                cache::is_silent(&conn, message.peer_id),
                cache::dialog_kind(&conn, message.peer_id),
                cache::dialog_title(&conn, message.peer_id),
                cache::dialog_photo(&conn, message.peer_id),
            ),
            Err(_) => (None, false, None, None, None),
        };
        let per_event = notification_kind_enabled(
            preferences,
            &peer.kind,
            peer.is_group,
            listed_kind.as_deref(),
            message.peer_id,
        );
        if !per_event {
            return;
        }
        // Missing cache state is not evidence that a group or channel is
        // unmuted. Keep unknown group/channel chats quiet until their mute
        // state is known; private chats retain their ordinary default.
        if should_suppress_muted_chat(preferences.include_muted, muted, message.peer_id) {
            return;
        }
        // Updates do not always carry the chat's details; the list has its
        // name, and in a private chat the sender is the chat.
        let title = if !preferences.show_sender {
            "Rustgram".to_owned()
        } else if peer.kind == "saved" {
            tr!("Saved Messages")
        } else if !peer.title.is_empty() {
            peer.title.clone()
        } else if let Some(title) = listed_title {
            title
        } else if !sender.is_empty() {
            sender.to_owned()
        } else {
            tr!("New message")
        };
        let text = if preferences.show_preview {
            notification_text(message)
        } else {
            tr!("New message")
        };
        let in_group = peer.is_group
            || peer.kind == "group"
            || (peer.kind.is_empty() && message.peer_id < 0);
        let sender = if preferences.show_sender && in_group && sender != title { sender } else { "" };
        let body = if sender.is_empty() { text } else { format!("{sender}: {text}") };
        // The chat's picture (a group's own, as in Telegram Desktop).
        let photo = peer.photo_id.clone().or(listed_photo);
        // The toast carries its chat and message so clicking it opens the
        // conversation on the new message.
        notifier.show_with_target(
            title,
            sender,
            body,
            photo.map(|photo| (message.peer_id, photo)),
            // A chat set to "Disable sound" still notifies, silently.
            preferences.sound && !silent,
            Some((message.peer_id, message.id)),
        );
    }

    /// Tells the user about an incoming call. Rustgram cannot carry the audio,
    /// so the call is answered — or not — in Telegram's own app.
    pub fn notify_call(&self, db: &Db, caller_id: i64) {
        let preferences = self.notification_preferences.lock().map_or_else(
            |_| NotificationPreferences::default(),
            |preferences| *preferences,
        );
        if !preferences.enabled {
            return;
        }
        let Some(notifier) = self.notifier.get() else { return };
        let peer_id = PeerId::user(caller_id).map(chats::dialog_id);
        let name = match (peer_id, db.lock()) {
            (Some(peer_id), Ok(conn)) => cache::dialog_title(&conn, peer_id).unwrap_or_default(),
            _ => String::new(),
        };
        let title = if !preferences.show_sender || name.is_empty() {
            tr!("Incoming call")
        } else {
            name
        };
        notifier.show(
            title,
            tr!("Answer it in the Telegram app: calls are not supported yet"),
            None,
            preferences.sound,
        );
    }

    pub fn attach(&self, sink: Box<dyn EventSink>) {
        if let Ok(mut slot) = self.channel.lock() {
            *slot = Some(sink);
        }
    }

    /// Reports how much of an outgoing file is uploaded.
    pub fn upload_progress(&self, token: &str, bytes: u64) {
        self.send(vec![UiEvent::Upload {
            token: token.to_owned(),
            bytes,
        }]);
    }

    fn send(&self, events: Vec<UiEvent>) {
        if events.is_empty() {
            return;
        }
        let Ok(mut slot) = self.channel.lock() else {
            return;
        };
        // A failed send means the window is gone: stop trying until it returns.
        if slot.as_ref().is_some_and(|sink| !sink.send(events)) {
            *slot = None;
        }
    }
}

fn notification_kind_enabled(
    preferences: NotificationPreferences,
    kind: &str,
    is_group: bool,
    cached_kind: Option<&str>,
    peer_id: i64,
) -> bool {
    if is_group || kind == "group" {
        preferences.groups
    } else {
        let kind = if kind.is_empty() {
            cached_kind.unwrap_or(if peer_id < 0 { "group" } else { "user" })
        } else {
            kind
        };
        match kind {
            "group" => preferences.groups,
            "channel" => preferences.channels,
            _ => preferences.private_chats,
        }
    }
}

fn should_suppress_muted_chat(include_muted: bool, muted: Option<bool>, peer_id: i64) -> bool {
    !include_muted && muted.unwrap_or(peer_id < 0)
}

#[cfg(test)]
mod notification_tests {
    use super::*;

    fn message(id: i32) -> MessageRow {
        MessageRow {
            id, peer_id: 7, sender_id: None, sender_name: String::new(), sender_photo: None,
            unread_mention: false, media_unread: false, sender_rank: String::new(), date: 100,
            text: format!("mensagem {id}"), kind: "text".into(), sticker_emoji: String::new(),
            special_media: None, outgoing: false, protected: false, expires: false, edited: false,
            send_state: crate::store::chats::SendState::Sent, image_w: 0, image_h: 0,
            file_name: String::new(), file_size: 0, playable: false, duration: 0,
            waveform: Vec::new(), track: String::new(), grouped_id: None, reactions: Vec::new(),
            reply_to_id: None, comments: 0, views: 0, forward_from: String::new(), forward_id: 0,
            entities: Vec::new(), web: None, buttons: Vec::new(), poll: None,
        }
    }

    #[test]
    fn raw_theme_update_notifies_the_window_without_rpc_side_effects() {
        let update = tl::enums::Update::Theme(tl::types::UpdateTheme {
            theme: tl::enums::Theme::Theme(tl::types::Theme {
                creator: false,
                default: false,
                for_chat: false,
                id: 1,
                access_hash: 2,
                slug: "night".into(),
                title: "Night".into(),
                document: None,
                settings: None,
                emoticon: Some("🌙".into()),
                installs_count: Some(0),
            }),
        });
        assert!(matches!(raw_theme_event(&update), Some(UiEvent::TelegramThemesChanged)));
    }

    #[test]
    fn a_read_receipt_counts_as_activity_at_its_own_date() {
        let read = |peer| tl::enums::Update::ReadHistoryOutbox(tl::types::UpdateReadHistoryOutbox {
            peer, max_id: 5, pts: 1, pts_count: 1,
        });
        let user = || tl::enums::Peer::User(tl::types::PeerUser { user_id: 42 });
        assert_eq!(raw_activity(&read(user()), 900, 1000), Some((42, 900)));
        assert_eq!(raw_activity(&read(user()), 0, 1000), Some((42, 1000)));
        // Somebody in the group read it, but not who.
        let group = tl::enums::Peer::Chat(tl::types::PeerChat { chat_id: 42 });
        assert_eq!(raw_activity(&read(group), 900, 1000), None);
    }

    #[test]
    fn notification_preferences_distinguish_broadcasts_from_megagroups() {
        let preferences = NotificationPreferences {
            groups: true,
            channels: false,
            private_chats: false,
            ..NotificationPreferences::default()
        };

        assert!(!notification_kind_enabled(preferences, "channel", false, None, -1));
        assert!(notification_kind_enabled(preferences, "channel", true, None, -1));
        assert!(notification_kind_enabled(preferences, "group", true, None, -1));
        assert!(!notification_kind_enabled(preferences, "user", false, None, 1));
    }

    #[test]
    fn empty_peer_kind_uses_cached_or_conservative_group_category() {
        let preferences = NotificationPreferences {
            groups: true,
            channels: false,
            private_chats: false,
            ..NotificationPreferences::default()
        };

        assert!(notification_kind_enabled(preferences, "", false, None, -1));
        assert!(notification_kind_enabled(preferences, "", false, Some("group"), -1));
        assert!(!notification_kind_enabled(preferences, "", false, Some("channel"), -1));
        assert!(!notification_kind_enabled(preferences, "", false, None, 1));
    }

    #[test]
    fn unknown_negative_peers_keep_the_conservative_muted_fallback() {
        assert!(should_suppress_muted_chat(false, None, -1));
        assert!(!should_suppress_muted_chat(false, Some(false), -1));
        assert!(should_suppress_muted_chat(false, Some(true), -1));
        assert!(!should_suppress_muted_chat(false, None, 1));
        assert!(!should_suppress_muted_chat(true, Some(true), -1));
    }

    #[test]
    fn notification_gate_drops_backlog_read_messages_and_duplicates() {
        let mut gate = NotificationGate::new(100);
        assert!(!gate.precheck_identity(7, 1, 99, false, 100)); // older than this run
        assert!(gate.precheck_identity(7, 2, 100, false, 100));
        assert!(!gate.is_unread(2, Some(2))); // already read, after precheck
        assert!(gate.precheck_identity(7, 3, 100, false, 100));
        assert!(gate.is_unread(3, Some(2)));
        assert!(!gate.precheck_identity(7, 3, 100, false, 100)); // replayed update
        assert!(gate.precheck_identity(8, 3, 100, false, 100)); // IDs are peer-local
    }

    #[test]
    fn topic_notification_read_state_is_isolated_and_deduplicated() {
        let mut gate = NotificationGate::new(100);
        gate.mark_topic_read(7, 71, 20);
        assert!(!gate.is_topic_unread(7, 71, 20));
        assert!(gate.is_topic_unread(7, 71, 21));
        assert!(gate.is_topic_unread(7, 82, 20));
        assert!(gate.precheck_identity(7, 21, 100, false, 100));
        assert!(!gate.precheck_identity(7, 21, 100, false, 100));
    }

    #[test]
    fn nested_group_reply_stays_in_main_history_even_with_a_thread_root() {
        let db = crate::store::open(":memory:").unwrap();
        let mut conn = db.lock().unwrap();
        let mut reply = message(73);
        reply.reply_to_id = Some(72);
        let topic = forum_thread(false, Some(71), reply.reply_to_id);
        assert_eq!(topic, None);
        cache_live_message(&mut conn, &reply, topic).unwrap();
        let rows = cache::load_messages(&conn, 7, None, 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].id, rows[0].reply_to_id), (73, Some(72)));
        assert_eq!(forum_thread(true, Some(71), Some(72)), Some(71));
        assert_eq!(forum_thread(true, None, Some(72)), Some(72));
    }

    #[test]
    fn topic_live_rows_update_preview_without_entering_main_history_cache() {
        let db = crate::store::open(":memory:").unwrap();
        let mut conn = db.lock().unwrap();
        let topic = message(71);
        cache_live_message(&mut conn, &topic, Some(70)).unwrap();
        assert!(cache::load_messages(&conn, 7, None, 10).unwrap().is_empty());
        assert_eq!(cache::load_dialogs(&conn).unwrap().len(), 0);
        let main = message(72);
        cache_live_message(&mut conn, &main, None).unwrap();
        assert_eq!(cache::load_messages(&conn, 7, None, 10).unwrap().iter().map(|row| row.id).collect::<Vec<_>>(), [72]);
    }

    #[test]
    fn reconnect_moves_age_floor_but_keeps_duplicate_memory() {
        let mut gate = NotificationGate::new(100);
        assert!(gate.precheck_identity(7, 3, 100, false, 100));
        gate.reconnect(200);
        assert!(!gate.precheck_identity(7, 3, 200, false, 200));
        assert!(!gate.precheck_identity(7, 4, 199, false, 200));
        assert!(gate.precheck_identity(7, 5, 200, false, 200));
    }

    #[test]
    fn old_after_suspend_and_outgoing_messages_stop_before_database_lookup() {
        let mut gate = NotificationGate::new(100);
        assert!(!gate.precheck_identity(7, 1, 100, true, 100)); // outgoing
        assert!(!gate.precheck_identity(7, 2, 100, false, 401)); // > 5 min old
        assert!(gate.precheck_identity(7, 3, 101, false, 401)); // age exactly 5 min
    }
}

pub async fn run(client: Client, receiver: mpsc::Receiver<UpdatesLike>, db: Db, ui: Arc<UiSink>,
    root: std::path::PathBuf, recent: crate::tg::RecentMessages, call_manager: Arc<crate::voice_call::VoiceCallManager>) {
    // No catch-up: grammers would replay every channel's gap one
    // getChannelDifference at a time, and while a slow one (12–45 s seen) is
    // pending Telegram holds every other reply on the connection, stalling
    // the UI for minutes after start. Dialogs, unread counts and histories
    // are fetched fresh anyway; tdesktop also fills channel gaps only on demand.
    let configuration = UpdatesConfiguration { catch_up: false };
    let mut stream = match client.stream_updates(receiver, configuration).await {
        Ok(stream) => stream,
        Err(_) => {
            ui.send(vec![UiEvent::Connection { online: false }]);
            return;
        }
    };

    let mut online = true;
    let (available, reason) = crate::voice_call::VoiceCallManager::backend_status();
    ui.send(vec![UiEvent::VoiceCall { event: crate::voice_call::VoiceCallEvent::BackendStatus { available, reason } }]);
    let mut notification_gate = NotificationGate::new(unix_timestamp());
    let mut backoff = Duration::from_secs(1);
    loop {
        let first = match stream.next().await {
            Ok(update) => update,
            // The network task is gone (sign-out or shutdown): nothing to read.
            Err(InvocationError::Dropped(_)) => return,
            Err(_) => {
                if online {
                    online = false;
                    ui.send(vec![UiEvent::Connection { online: false }]);
                }
                sleep(backoff).await;
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            }
        };
        backoff = Duration::from_secs(1);

        let mut events = Vec::new();
        if !online {
            online = true;
            // A reconnect starts a fresh age window. Replayed messages from
            // the outage stay quiet, while messages arriving now remain eligible.
            notification_gate.reconnect(unix_timestamp());
            events.push(UiEvent::Connection { online: true });
        }
        events.extend(note_activity(&db, &first));
        if let Some(event) = apply(&client, &ui, &db, &root, &recent, &call_manager, first).await { events.push(event); }
        notify_new(&ui, &db, &mut notification_gate, &events);
        // Gather whatever else arrives right away into the same batch.
        while events.len() < MAX_BATCH {
            match timeout(BATCH_WINDOW, stream.next()).await {
                Ok(Ok(update)) => {
                    let start = events.len();
                    events.extend(note_activity(&db, &update));
                    if let Some(event) = apply(&client, &ui, &db, &root, &recent, &call_manager, update).await { events.push(event); }
                    notify_new(&ui, &db, &mut notification_gate, &events[start..]);
                }
                _ => break,
            }
        }
        ui.send(events);
    }
}

/// Records the activity an update gives away, when the user turned that on.
fn note_activity(db: &Db, update: &Update) -> Option<UiEvent> {
    if !cache::tracks_activity() {
        return None;
    }
    let (user_id, at) = activity(update, unix_timestamp())?;
    store(db, |conn| cache::record_activity(conn, user_id, at));
    Some(UiEvent::LastActivity { user_id, at })
}

/// Who an update shows to be active, and when. A scheduled message looks
/// like any other to its recipient, so this is an estimate.
fn activity(update: &Update, now: i64) -> Option<(i64, i64)> {
    match update {
        Update::NewMessage(message) => {
            // `offline`: sent by an away or greeting message, not by hand.
            if message.outgoing()
                || matches!(&(**message).raw, tl::enums::Message::Message(raw) if raw.offline)
            {
                return None;
            }
            // Private messages may carry no sender: it is the chat itself.
            let sender = message.sender_id().unwrap_or_else(|| message.peer_id());
            Some((user_dialog(sender)?, message.date().as_second().min(now)))
        }
        Update::Raw(raw) => raw_activity(&raw.raw, i64::from(raw.state.date), now),
        _ => None,
    }
}

/// `sent` is the update's own date (0 when unknown): read receipts can be
/// replayed long after they happened.
fn raw_activity(update: &tl::enums::Update, sent: i64, now: i64) -> Option<(i64, i64)> {
    use tl::enums::Update as U;
    match update {
        U::UserTyping(typing) => Some((user_dialog(PeerId::user(typing.user_id)?)?, now)),
        U::ChatUserTyping(typing) => Some((user_dialog(PeerId::from(typing.from_id.clone()))?, now)),
        U::ChannelUserTyping(typing) => Some((user_dialog(PeerId::from(typing.from_id.clone()))?, now)),
        U::ReadHistoryOutbox(read) => {
            let at = if sent > 0 { sent.min(now) } else { now };
            Some((user_dialog(PeerId::from(read.peer.clone()))?, at))
        }
        U::MessageReactions(update) => {
            let tl::enums::MessageReactions::Reactions(reactions) = &update.reactions;
            reactions
                .recent_reactions
                .iter()
                .flatten()
                .filter_map(|reaction| {
                    let tl::enums::MessagePeerReaction::Reaction(reaction) = reaction;
                    let user = user_dialog(PeerId::from(reaction.peer_id.clone())).filter(|_| !reaction.my)?;
                    Some((user, i64::from(reaction.date).min(now)))
                })
                .max_by_key(|(_, at)| *at)
        }
        _ => None,
    }
}

fn user_dialog(peer: PeerId) -> Option<i64> {
    // Only users have positive dialog IDs.
    Some(chats::dialog_id(peer)).filter(|id| *id > 0)
}

fn notify_new(ui: &UiSink, db: &Db, gate: &mut NotificationGate, events: &[UiEvent]) {
    for event in events {
        match event {
            UiEvent::TopicRead { peer_id, topic_id, max_id, .. } => gate.mark_topic_read(*peer_id, *topic_id, *max_id),
            UiEvent::Message { message, peer } => {
                if !gate.precheck(message, unix_timestamp()) { continue; }
                let read_inbox = db.lock().ok().and_then(|conn| cache::read_inbox_limit(&conn, message.peer_id));
                if gate.is_unread(message.id, read_inbox) { ui.notify(db, message, peer, &message.sender_name); }
            }
            UiEvent::TopicMessage { message, peer, topic_id } => {
                if !gate.precheck(message, unix_timestamp()) || !gate.is_topic_unread(message.peer_id, *topic_id, message.id) { continue; }
                ui.notify(db, message, peer, &message.sender_name);
            }
            _ => {}
        }
    }
}

fn unix_timestamp() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn cache_live_message(conn: &mut rusqlite::Connection, row: &MessageRow, topic_id: Option<i32>) -> rusqlite::Result<()> {
    if topic_id.is_none() {
        cache::save_messages(conn, std::slice::from_ref(row))?;
    }
    cache::set_last_message(conn, row)
}

/// The body of a notification: the text, or what kind of message it is.
fn notification_text(message: &MessageRow) -> String {
    const MAX_CHARS: usize = 160;
    let text: String = message.text.chars().take(MAX_CHARS).collect();
    if !text.trim().is_empty() {
        return text;
    }
    match message.kind.as_str() {
        "photo" => tr!("Photo"),
        "video" => tr!("Video"),
        "round" => tr!("Video message"),
        "voice" => tr!("Voice message"),
        "audio" => tr!("Audio"),
        "sticker" => tr!("Sticker"),
        "gif" => "GIF".to_owned(),
        "document" => tr!("File"),
        "contact" => tr!("Contact"),
        "poll" => tr!("Poll"),
        "location" => tr!("Location"),
        _ => tr!("New message"),
    }
}

// Ordinary nested replies also carry a thread root. Only the forum flag
// authorizes routing a message away from the main history.
fn forum_thread(forum: bool, top: Option<i32>, parent: Option<i32>) -> Option<i32> {
    if !forum {
        return None;
    }
    top.or(parent).filter(|id| *id > 0)
}

fn forum_root_id(message: &tl::enums::Message) -> Option<i32> {
    let reply = match message {
        tl::enums::Message::Message(raw) => raw.reply_to.as_ref(),
        tl::enums::Message::Service(raw) => raw.reply_to.as_ref(),
        tl::enums::Message::Empty(_) => None,
    }?;
    let tl::enums::MessageReplyHeader::Header(header) = reply else { return None };
    forum_thread(header.forum_topic, header.reply_to_top_id, header.reply_to_msg_id)
}

async fn apply(client: &Client, ui: &Arc<UiSink>, db: &Db, root: &std::path::Path, recent: &crate::tg::RecentMessages, calls: &Arc<crate::voice_call::VoiceCallManager>, update: Update) -> Option<UiEvent> {
    match update {
        Update::NewMessage(message) => {
            let peer_id = chats::dialog_id(message.peer_id());
            let topic_id = match &message.raw {
                tl::enums::Update::NewMessage(raw) => forum_root_id(&raw.message),
                tl::enums::Update::NewChannelMessage(raw) => forum_root_id(&raw.message),
                _ => None,
            };
            let row = chats::message_row(&message, peer_id);
            let peer = chats::peer_summary(message.peer());
            // Forum replies advance the conversation preview, but belong only
            // to their thread and must not enter the main-history cache.
            store(db, |conn| cache_live_message(conn, &row, topic_id));
            Some(match topic_id {
                Some(topic_id) if topic_id > 0 => UiEvent::TopicMessage { message: row, peer, topic_id },
                _ => UiEvent::Message { message: row, peer },
            })
        }
        Update::MessageEdited(message) => {
            let peer_id = chats::dialog_id(message.peer_id());
            let topic_id = match &message.raw {
                tl::enums::Update::EditMessage(raw) => forum_root_id(&raw.message),
                tl::enums::Update::EditChannelMessage(raw) => forum_root_id(&raw.message),
                _ => None,
            };
            // The media cache would keep showing the message as it was.
            recent.lock().expect("recent messages").remove(&(peer_id, message.id()));
            chats::forget_pending_pages(Some(peer_id), &[message.id()]);
            let row = chats::message_row(&message, peer_id);
            if topic_id.is_none() {
                store(db, |conn| cache::save_messages(conn, std::slice::from_ref(&row)));
            }
            Some(match topic_id {
                Some(topic_id) if topic_id > 0 => UiEvent::TopicEdited { message: row, topic_id },
                _ => UiEvent::Edited { message: row },
            })
        }
        Update::MessageDeleted(deletion) => {
            let peer_id = deletion
                .channel_id()
                .and_then(PeerId::channel)
                .map(chats::dialog_id);
            let ids = deletion.into_messages();
            chats::forget_pending_pages(peer_id, &ids);
            let mut kept = Vec::new();
            store(db, |conn| {
                kept = cache::delete_reported(conn, peer_id, &ids)?;
                Ok(())
            });
            let gone: Vec<i32> = ids.iter().copied().filter(|id| !kept.contains(id)).collect();
            chats::purge_deleted_media(root, recent, peer_id, &gone);
            Some(UiEvent::Deleted { peer_id, ids, kept })
        }
        Update::Raw(raw) if matches!(raw.raw, tl::enums::Update::WebPage(_) | tl::enums::Update::ChannelWebPage(_)) => {
            let page = match &raw.raw {
                tl::enums::Update::WebPage(update) => &update.webpage,
                tl::enums::Update::ChannelWebPage(update) => &update.webpage,
                _ => return None,
            };
            let events: Vec<_> = chats::resolve_pending_page(page)
                .into_iter()
                .map(|message| {
                    let peer_id = chats::dialog_id(message.peer_id());
                    recent.lock().expect("recent messages").remove(&(peer_id, message.id()));
                    let row = chats::message_row(&message, peer_id);
                    match forum_root_id(&message.raw) {
                        Some(topic_id) => UiEvent::TopicEdited { message: row, topic_id },
                        None => {
                            store(db, |conn| cache::save_messages(conn, std::slice::from_ref(&row)));
                            UiEvent::Edited { message: row }
                        }
                    }
                })
                .collect();
            if !events.is_empty() {
                ui.send(events);
            }
            None
        }
        Update::Raw(raw) => raw_event(client, Arc::clone(ui), db, calls, raw.raw).await,
        _ => None,
    }
}

/// Updates grammers has no wrapper for yet.
async fn raw_event(client: &Client, ui: Arc<UiSink>, db: &Db, calls: &Arc<crate::voice_call::VoiceCallManager>, update: tl::enums::Update) -> Option<UiEvent> {
    use tl::enums::Update as U;
    if let Some(event) = raw_theme_event(&update) {
        return Some(event);
    }
    match update {
        // A call to this account: Rustgram has no audio stack, so it only says
        // who is calling; the call itself is answered in Telegram's app.
        U::PhoneCall(call) => {
            let call_id = match &call.phone_call {
                tl::enums::PhoneCall::Requested(call) => call.id,
                tl::enums::PhoneCall::Waiting(call) => call.id,
                tl::enums::PhoneCall::Accepted(call) => call.id,
                tl::enums::PhoneCall::Call(call) => call.id,
                tl::enums::PhoneCall::Discarded(call) => call.id,
                tl::enums::PhoneCall::Empty(call) => call.id,
            };
            if let tl::enums::PhoneCall::Requested(request) = &call.phone_call {
                ui.notify_call(db, request.admin_id);
            }
            let event = match calls.ingest_call_update(client, Arc::clone(&ui), call.phone_call).await {
                Ok(event) => event,
                Err(error) => calls.fail_call(client, call_id, error.message).await.ok().flatten(),
            };
            event.map(|event| UiEvent::VoiceCall { event })
        }
        U::PhoneCallSignalingData(data) => {
            // The packet is delivered directly to tgcalls and never crosses
            // the UI serialization boundary.
            let _ = calls.signaling_event(data.phone_call_id, data.data);
            None
        }
        U::ReadHistoryOutbox(read) => {
            let peer_id = chats::dialog_id(PeerId::from(read.peer));
            read_outbox(db, peer_id, read.max_id)
        }
        U::ReadChannelOutbox(read) => {
            let peer_id = chats::dialog_id(PeerId::channel(read.channel_id)?);
            read_outbox(db, peer_id, read.max_id)
        }
        // Threads of forums keep their own counters and notification read markers.
        U::ReadHistoryInbox(read) if read.top_msg_id.is_some() => {
            let peer_id = chats::dialog_id(PeerId::from(read.peer));
            Some(UiEvent::TopicRead { peer_id, topic_id: read.top_msg_id.unwrap_or_default(), unread: read.still_unread_count, max_id: read.max_id })
        }
        U::ReadHistoryInbox(read) if read.top_msg_id.is_none() => {
            let peer_id = chats::dialog_id(PeerId::from(read.peer));
            read_inbox(db, peer_id, read.still_unread_count, read.max_id)
        }
        U::ReadChannelInbox(read) => {
            let peer_id = chats::dialog_id(PeerId::channel(read.channel_id)?);
            read_inbox(db, peer_id, read.still_unread_count, read.max_id)
        }
        U::ChannelReadMessagesContents(read) => Some(UiEvent::ReadContents {
            peer_id: chats::dialog_id(PeerId::channel(read.channel_id)?),
            count: read.messages.len() as i32,
        }),
        U::DialogUnreadMark(mark) if mark.saved_peer_id.is_none() => {
            let tl::enums::DialogPeer::Peer(dialog) = mark.peer else { return None };
            let peer_id = chats::dialog_id(PeerId::from(dialog.peer));
            store(db, |conn| cache::set_unread_mark(conn, peer_id, mark.unread));
            Some(UiEvent::UnreadMark { peer_id, unread: mark.unread })
        }
        U::DraftMessage(update) if update.top_msg_id.is_some() && update.saved_peer_id.is_none() => {
            Some(UiEvent::TopicDraft {
                peer_id: chats::dialog_id(PeerId::from(update.peer)),
                topic_id: update.top_msg_id.unwrap_or_default(),
                draft: chats::cloud_draft(&update.draft),
            })
        }
        U::DraftMessage(update) if update.top_msg_id.is_none() && update.saved_peer_id.is_none() => {
            Some(UiEvent::Draft {
                peer_id: chats::dialog_id(PeerId::from(update.peer)),
                draft: chats::cloud_draft(&update.draft),
            })
        }
        U::MessageReactions(update) => {
            // Threads of forums and Saved Messages tags are not shown.
            if update.top_msg_id.is_some() || update.saved_peer_id.is_some() {
                return None;
            }
            let peer_id = chats::dialog_id(PeerId::from(update.peer));
            let reactions = chats::reactions(Some(&update.reactions));
            store(db, |conn| cache::set_reactions(conn, peer_id, update.msg_id, &reactions));
            Some(UiEvent::Reactions {
                peer_id,
                id: update.msg_id,
                reactions,
            })
        }
        U::UserTyping(typing) if typing.top_msg_id.is_none() => {
            let peer_id = chats::dialog_id(PeerId::user(typing.user_id)?);
            Some(UiEvent::Typing {
                peer_id,
                user_id: peer_id,
                action: typing_action(&typing.action),
            })
        }
        U::ChatUserTyping(typing) => Some(UiEvent::Typing {
            peer_id: chats::dialog_id(PeerId::chat(typing.chat_id)?),
            user_id: chats::dialog_id(PeerId::from(typing.from_id)),
            action: typing_action(&typing.action),
        }),
        U::ChannelUserTyping(typing) if typing.top_msg_id.is_none() => Some(UiEvent::Typing {
            peer_id: chats::dialog_id(PeerId::channel(typing.channel_id)?),
            user_id: chats::dialog_id(PeerId::from(typing.from_id)),
            action: typing_action(&typing.action),
        }),
        U::PinnedMessages(pinned) => Some(UiEvent::Pinned {
            peer_id: chats::dialog_id(PeerId::from(pinned.peer)),
        }),
        U::PinnedChannelMessages(pinned) => Some(UiEvent::Pinned {
            peer_id: chats::dialog_id(PeerId::channel(pinned.channel_id)?),
        }),
        U::UserStatus(status) => Some(UiEvent::Presence {
            peer_id: chats::dialog_id(PeerId::user(status.user_id)?),
            presence: chats::presence(&status.status),
        }),
        U::PeerWallpaper(update) => Some(UiEvent::ChatBackgroundChanged {
            peer_id: chats::dialog_id(PeerId::from(update.peer)),
        }),
        // A peer posted a story or its read cursor moved: the bar refetches.
        U::Story(_) | U::ReadStories(_) => Some(UiEvent::StoriesChanged),
        _ => None,
    }
}

fn raw_theme_event(update: &tl::enums::Update) -> Option<UiEvent> {
    matches!(update, tl::enums::Update::Theme(_))
        .then_some(UiEvent::TelegramThemesChanged)
}

/// What the other side is doing, as the window words it.
fn typing_action(action: &tl::enums::SendMessageAction) -> &'static str {
    use tl::enums::SendMessageAction as A;
    match action {
        A::SendMessageTypingAction => "typing",
        A::SendMessageCancelAction => "cancel",
        A::SendMessageRecordAudioAction | A::SendMessageUploadAudioAction(_) => "voice",
        A::SendMessageRecordRoundAction | A::SendMessageUploadRoundAction(_) => "round",
        A::SendMessageRecordVideoAction | A::SendMessageUploadVideoAction(_) => "video",
        A::SendMessageUploadPhotoAction(_) => "photo",
        A::SendMessageUploadDocumentAction(_) => "file",
        A::SendMessageChooseStickerAction => "sticker",
        _ => "typing",
    }
}

fn read_inbox(db: &Db, peer_id: i64, unread: i32, max_id: i32) -> Option<UiEvent> {
    let unread = unread.max(0);
    store(db, |conn| {
        cache::set_unread(conn, peer_id, unread)?;
        cache::set_read_inbox(conn, peer_id, max_id)
    });
    Some(UiEvent::ReadInbox {
        peer_id,
        unread,
        max_id,
    })
}

fn read_outbox(db: &Db, peer_id: i64, max_id: i32) -> Option<UiEvent> {
    store(db, |conn| cache::set_read_outbox(conn, peer_id, max_id));
    Some(UiEvent::ReadOutbox { peer_id, max_id })
}

/// Cache writes are best effort here: a failure only means the chat is
/// refetched from Telegram the next time it is opened.
fn store(db: &Db, write: impl FnOnce(&mut rusqlite::Connection) -> rusqlite::Result<()>) {
    if let Ok(mut conn) = db.lock() {
        let _ = write(&mut conn);
    }
}

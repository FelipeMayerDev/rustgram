//! Local cache of the dialog list and message history.
//!
//! The cache exists so a chat opens instantly; Telegram stays the source of
//! truth. Whatever the server no longer returns is removed here as well.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

/// One row of the chat list. `id` is the Bot-API style dialog ID, which is
/// unique across users, groups and channels.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogRow {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub last_text: String,
    pub last_date: i64,
    pub last_outgoing: bool,
    /// ID of the last message, to tell whether an own one was read.
    pub last_id: i32,
    pub unread: i32,
    /// Highest incoming message ID read in this chat. `None` when the cache
    /// predates the inbox boundary or the backend did not provide it.
    pub read_inbox: Option<i32>,
    pub details: DialogDetails,
    pub pinned: bool,
    /// Lives in the Archive folder rather than the main list.
    pub archived: bool,
    /// Profile photo ID, as a string: it does not fit a JavaScript number.
    pub photo_id: Option<String>,
    /// Own messages up to this ID have been read by the other side.
    pub read_outbox: i32,
    /// Reactions to own messages not seen yet.
    pub unread_reactions: i32,
    /// Notifications are off for this chat.
    pub muted: bool,
    /// Notifications arrive without sound (tdesktop's "Disable sound").
    pub silent: bool,
    /// A private chat with someone in the user's contacts.
    pub contact: bool,
    /// A private chat with a bot.
    pub bot: bool,
    /// Online status of a private chat's user. Changes too often to be worth
    /// caching, so rows loaded from disk have none.
    pub presence: Option<Presence>,
    /// At least one kind of message can be sent here. Not cached: a column
    /// would break older builds sharing the database, so rows from disk assume
    /// channels are read-only until the list arrives from Telegram.
    pub can_post: bool,
    /// Plain text is allowed. This may be false while media remains allowed.
    /// Not cached; see `can_post`.
    pub can_send_text: bool,
    /// The user may send at least one supported kind of media here. This is
    /// separate from `can_post` because `send_plain` restrictions still allow
    /// media. Not cached for the same compatibility reason.
    pub can_send_media: bool,
    /// The send-polls right, which can be banned alone while other media stay
    /// allowed. Not cached; see `can_post`.
    pub can_send_polls: bool,
}

impl DialogRow {
    /// Own messages up to this ID show as read. Saved Messages are always read.
    pub fn read_outbox_limit(&self) -> i32 {
        if self.kind == "saved" { i32::MAX } else { self.read_outbox }
    }

    /// A reloaded list (DB cache, or a page fetched before a live read
    /// receipt landed) never lowers the read markers already known.
    pub fn keep_read_outbox(old: &[DialogRow], new: &mut [DialogRow]) {
        for row in new {
            if let Some(old) = old.iter().find(|old| old.id == row.id) {
                row.read_outbox = row.read_outbox.max(old.read_outbox);
                row.read_inbox = row.read_inbox.max(old.read_inbox);
            }
        }
    }
}

/// Fresh dialog metadata. Cached rows are usable before it arrives.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogDetails {
    pub verified: bool,
    pub unread_mentions: i32,
    pub last_sender: String,
    pub last_kind: String,
    pub last_has_image: bool,
    /// The emoji of a sticker last message; empty otherwise. Not cached.
    pub last_sticker_emoji: String,
    /// File name of a document last message; empty otherwise. Not cached.
    pub last_file_name: String,
    /// Inline JPEG thumbnail of a photo/video/GIF last message; empty when
    /// none. Not cached nor serialized.
    #[serde(skip)]
    pub last_stripped_thumb: Vec<u8>,
    /// Items of the album the last message belongs to, oldest first; empty
    /// when it is not part of one. Not cached nor serialized.
    #[serde(skip)]
    pub last_album: Vec<AlbumItem>,
    /// The cloud draft from a network dialogs load. Not cached nor serialized.
    #[serde(skip)]
    pub draft: Option<CloudDraft>,
}

/// A chat's cloud draft (Dialog.draft / updateDraftMessage). Empty text = no draft.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudDraft {
    pub text: String,
    pub entities: Vec<Entity>,
    pub reply_to: Option<i32>,
}

/// One message of an album that is a chat's last message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AlbumItem {
    pub id: i32,
    pub kind: String,
    pub has_image: bool,
    pub stripped_thumb: Vec<u8>,
}

/// What Telegram reveals about when a user was last online.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Presence {
    /// "online", "offline", "recently", "week", "month" or "hidden".
    pub kind: &'static str,
    /// Unix time: until when "online" holds, or when "offline" began.
    pub at: i64,
}

/// How far an outgoing message got, as the front end tracks it while the
/// session confirms the send. The server cache only stores acknowledged
/// messages, so rows loaded from disk are always `Sent`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SendState {
    /// Acknowledged by the server (or unknown): draw the sent/read ticks.
    #[default]
    Sent,
    /// Sent, not yet acknowledged: draw the pending clock.
    Pending,
    /// Refused by the session: draw the failed mark.
    Failed,
    /// Gone from the server; only the copy kept on this device is left, so
    /// no request may use its ID.
    Deleted,
}

impl SendState {
    /// The server has no such message: not acknowledged yet, or deleted.
    pub fn is_transient(self) -> bool {
        self != Self::Sent
    }

    /// An optimistic bubble under a made-up ID, which the front end owns
    /// until it is acknowledged or retried.
    pub fn is_local(self) -> bool {
        matches!(self, Self::Pending | Self::Failed)
    }

    /// Serialization skip for acknowledged rows, which stay byte-identical.
    pub fn is_sent(&self) -> bool {
        *self == Self::Sent
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageRow {
    pub id: i32,
    pub peer_id: i64,
    pub sender_id: Option<i64>,
    pub sender_name: String,
    /// The sender's profile photo, for the avatar beside the message. Not
    /// cached (see `waveform`): rows from disk draw initials until fresh
    /// history brings it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sender_photo: Option<String>,
    pub unread_mention: bool,
    /// Voice/video note not listened to yet (tdesktop's unread dot). Not
    /// cached: rows from disk read as heard until fresh history arrives.
    pub media_unread: bool,
    pub sender_rank: String,
    pub date: i64,
    pub text: String,
    /// "text", or what stands in for content the client does not render yet.
    pub kind: String,
    /// Sticker's document alt emoji, carried by fresh Telegram messages for
    /// reply excerpts. It is not part of the shared message cache schema.
    #[serde(skip)]
    pub sticker_emoji: String,
    /// Contact, location or dice details from fresh history. This is not
    /// stored in SQLite yet, so rows restored from disk use their type label
    /// and caption instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub special_media: Option<SpecialMediaDetails>,
    pub outgoing: bool,
    /// Telegram's content protection flag. Not stored in the shared SQLite
    /// schema; restored rows default to false until fresh history arrives.
    #[serde(default, skip_serializing_if = "is_false")]
    pub protected: bool,
    /// Telegram removes this message (or its media) by itself after a while.
    /// No copy of it is ever kept, see [`archive_deleted`].
    #[serde(default, skip_serializing_if = "is_false")]
    pub expires: bool,
    pub edited: bool,
    /// Send acknowledgement, set by the front end while a send is in flight.
    #[serde(skip_serializing_if = "SendState::is_sent")]
    pub send_state: SendState,
    /// Size of the picture `message_image` can fetch; 0 when there is none.
    pub image_w: i32,
    pub image_h: i32,
    pub file_name: String,
    pub file_size: i64,
    /// The full file can be fetched with `message_file` and played or shown.
    pub playable: bool,
    /// Seconds of audio or video; 0 when not known.
    pub duration: i32,
    /// Voice messages: the waveform, 5 bits per bar, packed (see Telegram's
    /// `DocumentAttributeAudio.waveform`). The Tauri front end ignores it.
    /// Not cached: the database is shared with installed Tauri builds, whose
    /// positional INSERT breaks on extra columns; fresh history brings it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub waveform: Vec<u8>,
    /// Audio files: "performer — title" when the tags carry them (not cached
    /// either, see `waveform`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub track: String,
    /// Messages sharing this value form one album.
    pub grouped_id: Option<String>,
    pub reactions: Vec<Reaction>,
    /// The message this one answers, in the same chat.
    pub reply_to_id: Option<i32>,
    /// A channel post's comments (0 when it has no discussion group), or in
    /// a group the replies to the message.
    pub comments: i32,
    /// Channel-post view counter as the message was fetched; other messages
    /// keep 0. Not cached either (see `waveform`); fresh history brings it.
    pub views: i32,
    /// Forward attribution: the name Telegram carried on the forward header
    /// ("from_name", or a channel's "post_author"). The front end resolves
    /// `forward_id` against its dialog list when this is empty. Not cached
    /// (see `waveform`); fresh history brings them.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub forward_from: String,
    /// The source peer of a forwarded message. In Saved Messages this prefers
    /// Telegram's `saved_peer_id` / `saved_from_peer` over the forward author.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub forward_id: i64,
    /// Formatting and links inside `text` (offsets in UTF-16 units, as in
    /// JavaScript strings).
    pub entities: Vec<Entity>,
    /// The link preview under the text.
    pub web: Option<WebPreview>,
    /// Inline buttons under the message (bots, channels), row by row. Not
    /// cached either (see `waveform`); fresh history brings them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Vec<InlineButton>>,
    /// Poll details. Not cached: the database is shared with Tauri builds,
    /// whose positional INSERT breaks on extra columns; fresh history brings it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll: Option<PollData>,
}

fn is_false(value: &bool) -> bool {
    !value
}

/// Poll content supplied by Telegram for the current history page. The
/// result fields refresh whenever the message is fetched again (a vote
/// returns the fresh tallies).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PollData {
    pub question: String,
    pub options: Vec<PollOption>,
    pub total_voters: Option<i32>,
    pub closed: bool,
    /// Several answers may be picked (checkboxes in official clients).
    pub multiple_choice: bool,
    /// A quiz: wrong picks are marked and revoting is never offered.
    pub quiz: bool,
    /// Telegram refuses a second vote on this poll (`revotingDisabled`).
    pub revoting_disabled: bool,
}

/// One answer option and any result fields Telegram supplied for it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PollOption {
    pub text: String,
    pub result: Option<PollOptionResult>,
}

/// Per-answer poll results. Missing fields remain absent rather than inferred.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PollOptionResult {
    pub voters: Option<i32>,
    pub chosen: bool,
    pub correct: bool,
}

/// Displayable details on Telegram's contact, location and dice media.
/// Optional strings stay absent when Telegram did not provide a value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SpecialMediaDetails {
    Contact {
        name: Option<String>,
        #[serde(default)]
        first_name: String,
        #[serde(default)]
        last_name: String,
        #[serde(default)]
        phone: String,
        #[serde(default)]
        user_id: Option<i64>,
    },
    Venue {
        title: Option<String>,
        address: Option<String>,
        #[serde(default)]
        latitude: Option<f64>,
        #[serde(default)]
        longitude: Option<f64>,
    },
    Location {
        latitude: f64,
        longitude: f64,
        #[serde(default)]
        live: bool,
    },
    Dice {
        emoji: String,
        value: Option<i32>,
    },
}

/// An inline button.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineButton {
    pub text: String,
    /// "url", "callback" (value: the data in hex), "copy" (value: the
    /// text), "user" (value: the user's ID), or "other" (value empty: works
    /// only in Telegram's own apps).
    pub kind: String,
    pub value: String,
}

/// One span of formatting or a link inside a message text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entity {
    /// "bold", "italic", "underline", "strike", "code", "pre", "spoiler",
    /// "quote", "url", "textUrl", "mention", "mentionName", "hashtag",
    /// "email", "phone", "command", "customEmoji".
    pub kind: String,
    pub offset: i32,
    pub length: i32,
    /// Target of a "textUrl", the user ID of a "mentionName" or the language
    /// of a "pre".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// A UTF-16 entity's byte range, excluding invalid or partial code points.
pub fn entity_byte_range(text: &str, offset: i32, length: i32) -> Option<(usize, usize)> {
    let start = usize::try_from(offset).ok()?;
    let end = usize::try_from(offset.checked_add(length)?).ok()?;
    if end <= start { return None; }
    let mut bytes = None;
    let mut utf16 = 0;
    for (byte, character) in text.char_indices().chain(std::iter::once((text.len(), '\0'))) {
        if utf16 == start { bytes = Some(byte); }
        if utf16 == end { return Some((bytes?, byte)); }
        if utf16 > end { break; }
        utf16 += character.len_utf16();
    }
    None
}

/// Ordered, non-overlapping ranges of spoiler text.
pub fn spoiler_ranges(text: &str, entities: &[Entity]) -> Vec<(usize, usize)> {
    let mut ranges: Vec<_> = entities.iter().filter(|entity| entity.kind == "spoiler")
        .filter_map(|entity| entity_byte_range(text, entity.offset, entity.length)).collect();
    ranges.sort_unstable();
    let mut joined: Vec<(usize, usize)> = Vec::new();
    for (start, end) in ranges {
        if let Some((_, last_end)) = joined.last_mut() && start < *last_end {
            *last_end = (*last_end).max(end);
        } else {
            joined.push((start, end));
        }
    }
    joined
}

pub fn mask_spoilers<'a>(text: &'a str, entities: &[Entity]) -> std::borrow::Cow<'a, str> {
    let ranges = spoiler_ranges(text, entities);
    if ranges.is_empty() { return std::borrow::Cow::Borrowed(text); }
    let mut masked = String::with_capacity(text.len());
    let mut at = 0;
    for (start, end) in ranges {
        masked.push_str(&text[at..start]);
        mask_spoiler(&mut masked, &text[start..end]);
        at = end;
    }
    masked.push_str(&text[at..]);
    std::borrow::Cow::Owned(masked)
}

pub fn mask_spoiler(out: &mut String, text: &str) {
    out.extend(text.chars().map(|c| if c.is_whitespace() { c } else { '▰' }));
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebPreview {
    pub url: String,
    pub site: String,
    pub title: String,
    pub description: String,
    #[serde(default)]
    pub video: bool,
}

/// One reaction under a message, as Telegram counts it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reaction {
    /// The emoji, or "" for a custom (premium) emoji the client cannot draw.
    pub emoji: String,
    pub count: i32,
    /// The user's own reaction.
    pub mine: bool,
}

/// One peer's reaction under a message, from the recent-reactions list a
/// message carries alongside its counts (see `chats::reaction_peers`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReactionPeer {
    pub peer_id: i64,
    /// Display name; empty when the caller has no peer data to fill it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Profile-photo id for the avatar request; empty when there is none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub photo_id: String,
    /// The reaction emoji, or "custom:<document ID>" / "paid" (see `Reaction`).
    pub emoji: String,
    /// The user's own reaction.
    pub mine: bool,
    /// When the reaction was set; the who-reacted popup shows the most
    /// recent first.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub date: i64,
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

/// Both tables are caches, so a layout change simply recreates them and the
/// rows are fetched again.
pub const SCHEMA: &str = "
    DROP TABLE IF EXISTS dialogs;
    DROP TABLE IF EXISTS messages;
    CREATE TABLE dialogs (
        position INTEGER PRIMARY KEY,
        peer_id INTEGER NOT NULL UNIQUE,
        kind TEXT NOT NULL,
        title TEXT NOT NULL,
        last_text TEXT NOT NULL,
        last_date INTEGER NOT NULL,
        last_outgoing INTEGER NOT NULL,
        unread INTEGER NOT NULL,
        read_inbox INTEGER,
        pinned INTEGER NOT NULL,
        archived INTEGER NOT NULL,
        photo_id TEXT,
        read_outbox INTEGER NOT NULL,
        unread_reactions INTEGER NOT NULL,
        last_id INTEGER NOT NULL,
        muted INTEGER NOT NULL,
        contact INTEGER NOT NULL,
        bot INTEGER NOT NULL,
        silent INTEGER NOT NULL DEFAULT 0);
    CREATE TABLE messages (
        peer_id INTEGER NOT NULL,
        id INTEGER NOT NULL,
        sender_id INTEGER,
        sender_name TEXT NOT NULL,
        date INTEGER NOT NULL,
        text TEXT NOT NULL,
        kind TEXT NOT NULL,
        outgoing INTEGER NOT NULL,
        edited INTEGER NOT NULL,
        image_w INTEGER NOT NULL,
        image_h INTEGER NOT NULL,
        file_name TEXT NOT NULL,
        file_size INTEGER NOT NULL,
        playable INTEGER NOT NULL,
        grouped_id TEXT,
        reactions TEXT NOT NULL,
        reply_to_id INTEGER,
        entities TEXT NOT NULL,
        web TEXT,
        duration INTEGER NOT NULL,
        comments INTEGER NOT NULL,
        protected INTEGER NOT NULL DEFAULT 1,
        forward_from TEXT NOT NULL DEFAULT '',
        forward_id INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (peer_id, id)) WITHOUT ROWID;";

/// Tables of the two opt-in local records. Unlike the caches above, nothing
/// can bring these rows back, so a layout change must migrate them. They are
/// separate tables because older builds share the database and insert into
/// `messages` by position.
///
/// `deleted_messages` repeats the columns of `messages`, in the same order.
/// Messages cached before `expiring_messages` existed may be self-deleting
/// ones, so all of them count as such until they are fetched again.
pub const LOCAL_SCHEMA: &str = "
    CREATE TABLE deleted_messages (
        peer_id INTEGER NOT NULL,
        id INTEGER NOT NULL,
        sender_id INTEGER,
        sender_name TEXT NOT NULL,
        date INTEGER NOT NULL,
        text TEXT NOT NULL,
        kind TEXT NOT NULL,
        outgoing INTEGER NOT NULL,
        edited INTEGER NOT NULL,
        image_w INTEGER NOT NULL,
        image_h INTEGER NOT NULL,
        file_name TEXT NOT NULL,
        file_size INTEGER NOT NULL,
        playable INTEGER NOT NULL,
        grouped_id TEXT,
        reactions TEXT NOT NULL,
        reply_to_id INTEGER,
        entities TEXT NOT NULL,
        web TEXT,
        duration INTEGER NOT NULL,
        comments INTEGER NOT NULL,
        protected INTEGER NOT NULL DEFAULT 1,
        forward_from TEXT NOT NULL DEFAULT '',
        forward_id INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (peer_id, id)) WITHOUT ROWID;
    CREATE TABLE expiring_messages (
        peer_id INTEGER NOT NULL,
        id INTEGER NOT NULL,
        PRIMARY KEY (peer_id, id)) WITHOUT ROWID;
    INSERT INTO expiring_messages SELECT peer_id, id FROM messages;
    CREATE TABLE last_activity (
        user_id INTEGER PRIMARY KEY,
        at INTEGER NOT NULL);";

static KEEP_DELETED: AtomicBool = AtomicBool::new(false);
static TRACK_ACTIVITY: AtomicBool = AtomicBool::new(false);

/// Turns the opt-in local records on or off for this process. Rows already
/// stored stay until [`forget_deleted_messages`] / [`forget_activity`].
pub fn set_local_records(keep_deleted: bool, track_activity: bool) {
    KEEP_DELETED.store(keep_deleted, Ordering::Relaxed);
    TRACK_ACTIVITY.store(track_activity, Ordering::Relaxed);
}

pub fn tracks_activity() -> bool {
    TRACK_ACTIVITY.load(Ordering::Relaxed)
}

pub fn forget_deleted_messages(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM deleted_messages", []).map(drop)
}

pub fn forget_activity(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM last_activity", []).map(drop)
}

/// Remembers that a user did something at `at`; older times change nothing.
pub fn record_activity(conn: &Connection, user_id: i64, at: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO last_activity VALUES (?1, ?2)
         ON CONFLICT (user_id) DO UPDATE SET at = MAX(at, excluded.at)",
        params![user_id, at],
    )
    .map(drop)
}

/// The latest sign of activity known for a user, including their newest
/// cached message in the private chat. 0 when there is none.
pub fn last_activity(conn: &Connection, user_id: i64) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT MAX(
            COALESCE((SELECT at FROM last_activity WHERE user_id = ?1), 0),
            COALESCE((SELECT MAX(date) FROM messages WHERE peer_id = ?1 AND outgoing = 0 AND kind <> 'service'), 0))",
        [user_id],
        |row| row.get(0),
    )
}

/// Stores one page of the dialog list. `start` is the position of the first
/// row. A page only vouches for the chats it names: every other cached chat
/// moves below it instead of being dropped. Chats that really left the list
/// go through [`prune_dialogs`] or [`forget_chat`].
pub fn save_dialogs(conn: &mut Connection, start: usize, rows: &[DialogRow]) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    for row in rows {
        // A dialog that moved between pages must not linger at its old position.
        tx.execute("DELETE FROM dialogs WHERE peer_id = ?1", [row.id])?;
    }
    // Two steps through negative positions: SQLite checks the primary key row
    // by row, so shifting in place would collide with the next one.
    tx.execute(
        "UPDATE dialogs SET position = -(position + ?2) - 1 WHERE position >= ?1",
        params![start as i64, rows.len() as i64],
    )?;
    tx.execute("UPDATE dialogs SET position = -position - 1 WHERE position < 0", [])?;
    {
        let mut stmt = tx.prepare(
            "INSERT OR REPLACE INTO dialogs (position, peer_id, kind, title, last_text, last_date, last_outgoing, unread, read_inbox, pinned, archived, photo_id, read_outbox, unread_reactions, last_id, muted, contact, bot, silent)
             VALUES (?1, ?2, ?3, enc(?4), enc(?5), ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
        )?;
        for (offset, row) in rows.iter().enumerate() {
            stmt.execute(params![
                (start + offset) as i64,
                row.id,
                row.kind,
                row.title,
                row.last_text,
                row.last_date,
                row.last_outgoing,
                row.unread,
                row.read_inbox,
                row.pinned,
                row.archived,
                row.photo_id,
                row.read_outbox,
                row.unread_reactions,
                row.last_id,
                row.muted,
                row.contact,
                row.bot,
                row.silent,
            ])?;
        }
    }
    tx.commit()
}

/// Marks the cached messages of chats that forbid sharing. Lifting it needs no
/// counterpart: the messages lose the mark when Telegram sends them again.
pub fn protect_messages(conn: &Connection, peers: &[i64]) -> rusqlite::Result<()> {
    for peer in peers {
        conn.execute("UPDATE messages SET protected = 1 WHERE peer_id = ?1 AND protected = 0", [peer])?;
    }
    Ok(())
}

/// Drops the list rows of chats a complete walk of the server's list did not
/// return. `before` is what was cached (peer, last message) when the walk
/// began: a chat that got a message meanwhile may have jumped over the cursor,
/// so it stays. Cached messages are never touched here.
pub fn prune_dialogs(
    conn: &mut Connection,
    before: &[(i64, i32)],
    seen: &std::collections::HashSet<i64>,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    for (peer_id, last_id) in before.iter().filter(|(peer_id, _)| !seen.contains(peer_id)) {
        tx.execute(
            "DELETE FROM dialogs WHERE peer_id = ?1 AND last_id = ?2",
            params![peer_id, last_id],
        )?;
    }
    tx.commit()
}

/// Stores messages this client just sent. Telegram does not echo them as
/// updates, so the chat's place in the list is advanced here.
pub fn save_sent_messages(conn: &mut Connection, rows: &[MessageRow]) -> rusqlite::Result<()> {
    save_messages(conn, rows)?;
    rows.iter().try_for_each(|row| set_last_message(conn, row))
}

pub fn set_archived(conn: &Connection, peer_id: i64, archived: bool) -> rusqlite::Result<()> {
    conn.execute("UPDATE dialogs SET archived = ?2 WHERE peer_id = ?1", params![peer_id, archived])?;
    Ok(())
}

pub fn set_pinned(conn: &Connection, peer_id: i64, pinned: bool) -> rusqlite::Result<()> {
    conn.execute("UPDATE dialogs SET pinned = ?2 WHERE peer_id = ?1", params![peer_id, pinned])?;
    Ok(())
}

/// Drops a chat's cached messages and its row in the list (after it was
/// cleared or deleted).
pub fn forget_chat(conn: &mut Connection, peer_id: i64) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    for table in ["messages", "deleted_messages", "expiring_messages"] {
        tx.execute(&format!("DELETE FROM {table} WHERE peer_id = ?1"), [peer_id])?;
    }
    tx.execute("DELETE FROM dialogs WHERE peer_id = ?1", [peer_id])?;
    tx.commit()
}

/// Replaces the reactions shown under one message.
pub fn set_reactions(
    conn: &Connection,
    peer_id: i64,
    id: i32,
    reactions: &[Reaction],
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE messages SET reactions = ?3 WHERE peer_id = ?1 AND id = ?2",
        params![peer_id, id, encode_reactions(reactions)],
    )?;
    Ok(())
}

fn to_json<T: Serialize>(items: &[T]) -> String {
    if items.is_empty() {
        return "[]".to_owned();
    }
    serde_json::to_string(items).unwrap_or_else(|_| "[]".to_owned())
}

fn encode_reactions(reactions: &[Reaction]) -> String {
    if reactions.is_empty() {
        return String::new();
    }
    serde_json::to_string(reactions).unwrap_or_default()
}

fn decode_reactions(text: &str) -> Vec<Reaction> {
    if text.is_empty() {
        return Vec::new();
    }
    serde_json::from_str(text).unwrap_or_default()
}

/// Whether notifications are off for a chat; `None` when the chat is not
/// in the cached list.
pub fn is_muted(conn: &Connection, peer_id: i64) -> Option<bool> {
    conn.query_row("SELECT muted FROM dialogs WHERE peer_id = ?1", [peer_id], |row| row.get(0))
        .ok()
}

/// Highest incoming message ID known to be read in this chat. `None` means
/// the dialog has no cached read marker yet.
pub fn read_inbox_limit(conn: &Connection, peer_id: i64) -> Option<i32> {
    conn.query_row("SELECT read_inbox FROM dialogs WHERE peer_id = ?1", [peer_id], |row| {
        row.get::<_, Option<i32>>(0)
    })
    .ok()
    .flatten()
}

/// The chat type from the cached dialog list, when the chat is listed.
pub fn dialog_kind(conn: &Connection, peer_id: i64) -> Option<String> {
    conn.query_row("SELECT kind FROM dialogs WHERE peer_id = ?1", [peer_id], |row| row.get(0))
        .ok()
}

/// The chat's name as the list shows it, when the chat is in the list.
pub fn dialog_title(conn: &Connection, peer_id: i64) -> Option<String> {
    conn.query_row("SELECT dec(title) FROM dialogs WHERE peer_id = ?1", [peer_id], |row| row.get(0))
        .ok()
        .filter(|title: &String| !title.is_empty())
}

/// The profile photo ID of a listed chat.
pub fn dialog_photo(conn: &Connection, peer_id: i64) -> Option<String> {
    conn.query_row("SELECT photo_id FROM dialogs WHERE peer_id = ?1", [peer_id], |row| row.get::<_, Option<String>>(0))
        .ok()
        .flatten()
        .filter(|photo| !photo.is_empty())
}

pub fn set_muted(conn: &Connection, peer_id: i64, muted: bool) -> rusqlite::Result<()> {
    conn.execute("UPDATE dialogs SET muted = ?2 WHERE peer_id = ?1", params![peer_id, muted])?;
    Ok(())
}

pub fn set_silent(conn: &Connection, peer_id: i64, silent: bool) -> rusqlite::Result<()> {
    conn.execute("UPDATE dialogs SET silent = ?2 WHERE peer_id = ?1", params![peer_id, silent])?;
    Ok(())
}

/// Whether the chat's notifications should play no sound.
pub fn is_silent(conn: &Connection, peer_id: i64) -> bool {
    conn.query_row("SELECT silent FROM dialogs WHERE peer_id = ?1", [peer_id], |row| row.get(0))
        .unwrap_or(false)
}

/// Records that the other side read own messages up to `max_id`.
pub fn set_read_outbox(conn: &Connection, peer_id: i64, max_id: i32) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE dialogs SET read_outbox = MAX(read_outbox, ?2) WHERE peer_id = ?1",
        params![peer_id, max_id],
    )?;
    Ok(())
}

/// A live message becomes the chat's last one, so the cached list is not
/// stale after a restart (only chats of the first page are refetched).
pub fn set_last_message(conn: &Connection, row: &MessageRow) -> rusqlite::Result<()> {
    // Same "[kind]" marker as the network preview: the list stores no kind.
    let mut text = mask_spoilers(&row.text, &row.entities).into_owned();
    if text.trim().is_empty() && row.kind != "text" {
        text = format!("[{}]", row.kind);
    }
    conn.execute(
        "UPDATE dialogs SET last_text = enc(?2), last_date = ?3, last_outgoing = ?4, last_id = ?5
         WHERE peer_id = ?1 AND last_id <= ?5",
        params![row.peer_id, text, row.date, row.outgoing, row.id],
    )?;
    Ok(())
}

/// Peer ids from the cached dialog list, most recent position first. Used to
/// seed the background history prefetch with old-but-visited chats.
pub fn recent_dialog_peers(conn: &Connection, limit: usize) -> rusqlite::Result<Vec<i64>> {
    let mut stmt = conn.prepare("SELECT peer_id FROM dialogs ORDER BY position LIMIT ?1")?;
    let rows = stmt.query_map([limit as i64], |row| row.get::<_, i64>(0))?;
    Ok(rows.filter_map(Result::ok).collect())
}

/// Pinned chats in their stored order, then the most recent first: live and
/// sent messages update `last_date`, not `position`.
pub fn load_dialogs(conn: &Connection) -> rusqlite::Result<Vec<DialogRow>> {
    let mut stmt = conn.prepare(
        "SELECT peer_id, kind, dec(title), dec(last_text), last_date, last_outgoing, unread, read_inbox, pinned, archived, photo_id,
                read_outbox, unread_reactions, last_id, muted, contact, bot, silent
         FROM dialogs ORDER BY pinned DESC, CASE WHEN pinned THEN 0 ELSE -last_date END, position",
    )?;
    stmt.query_map([], |row| {
        Ok(DialogRow {
            id: row.get(0)?,
            kind: row.get(1)?,
            title: row.get(2)?,
            last_text: row.get(3)?,
            last_date: row.get(4)?,
            last_outgoing: row.get(5)?,
            unread: row.get(6)?,
            read_inbox: row.get(7)?,
            details: DialogDetails::default(),
            pinned: row.get(8)?,
            archived: row.get(9)?,
            photo_id: row.get(10)?,
            read_outbox: row.get(11)?,
            unread_reactions: row.get(12)?,
            last_id: row.get(13)?,
            muted: row.get(14)?,
            silent: row.get(17)?,
            contact: row.get(15)?,
            bot: row.get(16)?,
            presence: None,
            can_post: true,
            can_send_text: true,
            can_send_media: true,
            can_send_polls: true,
        })
    })?
    .map(|row| {
        row.map(|mut row| {
            row.can_post = row.kind != "channel";
            row.can_send_text = row.can_post;
            row.can_send_media = row.can_post;
            row.can_send_polls = row.can_post;
            row
        })
    })
    .collect()
}

/// The number of unread messages after a read on any device.
pub fn set_unread(conn: &Connection, peer_id: i64, unread: i32) -> rusqlite::Result<()> {
    conn.execute("UPDATE dialogs SET unread = ?2 WHERE peer_id = ?1", params![peer_id, unread])?;
    Ok(())
}

/// Advances the highest incoming message ID known to be read in this chat.
pub fn set_read_inbox(conn: &Connection, peer_id: i64, max_id: i32) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE dialogs SET read_inbox = MAX(COALESCE(read_inbox, 0), ?2) WHERE peer_id = ?1",
        params![peer_id, max_id],
    )?;
    Ok(())
}

/// A manual "unread" mark shows as a count of at least 1; taking it off
/// clears only that mark (a real count stays).
pub fn set_unread_mark(conn: &Connection, peer_id: i64, unread: bool) -> rusqlite::Result<()> {
    let sql = if unread {
        "UPDATE dialogs SET unread = MAX(unread, 1) WHERE peer_id = ?1"
    } else {
        "UPDATE dialogs SET unread = 0 WHERE peer_id = ?1 AND unread = 1"
    };
    conn.execute(sql, [peer_id])?;
    Ok(())
}

/// This device read the whole chat. Telegram does not echo that back as an
/// update, so the read marker advances here too.
pub fn clear_unread(conn: &Connection, peer_id: i64) -> rusqlite::Result<()> {
    conn.execute("UPDATE dialogs SET unread = 0, read_inbox = MAX(COALESCE(read_inbox, 0), last_id) WHERE peer_id = ?1", [peer_id])?;
    Ok(())
}

pub fn save_messages(conn: &mut Connection, rows: &[MessageRow]) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT OR REPLACE INTO messages
             VALUES (?1, ?2, ?3, enc(?4), ?5, enc(?6), ?7, ?8, ?9, ?10, ?11, enc(?12), ?13, ?14, ?15, ?16, ?17, enc(?18), enc(?19), ?20, ?21, ?22, enc(?23), ?24)",
        )?;
        // The server has it, so a kept copy marked as deleted is wrong.
        let mut restore = tx.prepare("DELETE FROM deleted_messages WHERE peer_id = ?1 AND id = ?2")?;
        let mut expiring = tx.prepare("INSERT OR IGNORE INTO expiring_messages VALUES (?1, ?2)")?;
        let mut lasting = tx.prepare("DELETE FROM expiring_messages WHERE peer_id = ?1 AND id = ?2")?;
        for row in rows {
            restore.execute(params![row.peer_id, row.id])?;
            let mark = if row.expires { &mut expiring } else { &mut lasting };
            mark.execute(params![row.peer_id, row.id])?;
            stmt.execute(params![
                row.peer_id,
                row.id,
                row.sender_id,
                row.sender_name,
                row.date,
                row.text,
                row.kind,
                row.outgoing,
                row.edited,
                row.image_w,
                row.image_h,
                row.file_name,
                row.file_size,
                row.playable,
                row.grouped_id,
                encode_reactions(&row.reactions),
                row.reply_to_id,
                to_json(&row.entities),
                row.web.as_ref().map(|web| serde_json::to_string(web).unwrap_or_default()),
                row.duration,
                row.comments,
                row.protected,
                row.forward_from,
                row.forward_id,
            ])?;
        }
    }
    tx.commit()
}

/// Replaces the cached slice `(.., before_id)` of a chat with a page freshly
/// fetched from Telegram (`rows`, newest first, at most `limit` of them).
///
/// Cached messages inside the span the page covers that the server did not
/// return were deleted remotely, so they are deleted here too (and copied to
/// `deleted_messages` first when the user asked to keep them).
pub fn sync_history_page(
    conn: &mut Connection,
    peer_id: i64,
    before_id: Option<i32>,
    limit: usize,
    rows: &[MessageRow],
) -> rusqlite::Result<()> {
    let upper = before_id.unwrap_or(i32::MAX);
    let lower = page_floor(rows, limit);
    // An empty page means the whole history was cleared, not single messages.
    if KEEP_DELETED.load(Ordering::Relaxed) && !rows.is_empty() {
        let fresh: HashSet<i32> = rows.iter().map(|row| row.id).collect();
        // A message that arrived while the page was loading is not in it.
        let settled = unix_now() - 60;
        let missing: Vec<i32> = conn
            .prepare("SELECT id FROM messages WHERE peer_id = ?1 AND id >= ?2 AND id < ?3 AND date < ?4")?
            .query_map(params![peer_id, lower, upper, settled], |row| row.get::<_, i32>(0))?
            .filter(|id| !matches!(id, Ok(id) if fresh.contains(id)))
            .collect::<rusqlite::Result<_>>()?;
        archive_deleted(conn, Some(peer_id), &missing)?;
    }
    conn.execute(
        "DELETE FROM messages WHERE peer_id = ?1 AND id >= ?2 AND id < ?3",
        params![peer_id, lower, upper],
    )?;
    save_messages(conn, rows)
}

/// Lowest ID a history page vouches for. A short page means the server has
/// nothing older: the span reaches the start of the chat. A full page only
/// vouches for IDs down to its oldest.
pub fn page_floor(rows: &[MessageRow], limit: usize) -> i32 {
    if rows.len() < limit {
        0
    } else {
        rows.iter().map(|row| row.id).min().unwrap_or(0)
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

/// The SQL condition and its second parameter (the first is the message ID)
/// for a deletion in one chat, or one that arrived without a chat.
fn deletion_scope(peer_id: Option<i64>) -> (&'static str, i64) {
    match peer_id {
        Some(peer_id) => ("id = ?1 AND peer_id = ?2", peer_id),
        None => ("id = ?1 AND peer_id > ?2", CHANNEL_ID_CEILING),
    }
}

/// Copies cached messages to `deleted_messages`. Self-deleting messages and
/// service lines are left out. Returns the IDs that were kept.
fn archive_deleted(conn: &Connection, peer_id: Option<i64>, ids: &[i32]) -> rusqlite::Result<Vec<i32>> {
    let (scope, bound) = deletion_scope(peer_id);
    let mut copy = conn.prepare(&format!(
        "INSERT OR REPLACE INTO deleted_messages
         SELECT * FROM messages AS m WHERE {scope} AND kind <> 'service'
            AND NOT EXISTS (SELECT 1 FROM expiring_messages AS e WHERE e.peer_id = m.peer_id AND e.id = m.id)"
    ))?;
    let mut kept = Vec::new();
    for id in ids {
        if copy.execute(params![id, bound])? > 0 {
            kept.push(*id);
        }
    }
    Ok(kept)
}

/// Applies a deletion Telegram reported. Returns the IDs whose messages stay
/// readable on this device, which is none unless the user asked for it.
pub fn delete_reported(
    conn: &mut Connection,
    channel_peer_id: Option<i64>,
    ids: &[i32],
) -> rusqlite::Result<Vec<i32>> {
    let kept = if KEEP_DELETED.load(Ordering::Relaxed) {
        archive_deleted(conn, channel_peer_id, ids)?
    } else {
        Vec::new()
    };
    remove_messages(conn, channel_peer_id, ids)?;
    Ok(kept)
}

/// Removes messages the user deleted here, kept copies included. Deletions
/// outside channels may come without a chat.
pub fn delete_messages(
    conn: &mut Connection,
    peer_id: Option<i64>,
    ids: &[i32],
) -> rusqlite::Result<()> {
    remove_messages(conn, peer_id, ids)?;
    let (scope, bound) = deletion_scope(peer_id);
    let mut forget = conn.prepare(&format!("DELETE FROM deleted_messages WHERE {scope}"))?;
    for id in ids {
        forget.execute(params![id, bound])?;
    }
    Ok(())
}

/// Smallest dialog ID that is not a channel or supergroup. Messages in those
/// have per-chat IDs; everywhere else IDs are unique across the account.
const CHANNEL_ID_CEILING: i64 = -1_000_000_000_000;

/// Drops messages from the caches. Deletions outside channels arrive without
/// a chat, only with account-wide message IDs. A chat that lost its last
/// message shows the newest one still cached.
fn remove_messages(
    conn: &mut Connection,
    channel_peer_id: Option<i64>,
    ids: &[i32],
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    let mut cleared: Vec<i64> = Vec::new();
    {
        let mut clear_preview = tx.prepare(
            "UPDATE dialogs SET last_text = enc(''), last_id = 0, last_outgoing = 0
             WHERE last_id = ?1 AND (peer_id = ?2 OR (?2 IS NULL AND peer_id > ?3))
             RETURNING peer_id",
        )?;
        let (scope, bound) = deletion_scope(channel_peer_id);
        let mut remove = tx.prepare(&format!("DELETE FROM messages WHERE {scope}"))?;
        let mut unmark = tx.prepare(&format!("DELETE FROM expiring_messages WHERE {scope}"))?;
        for id in ids {
            for peer in clear_preview
                .query_map(params![id, channel_peer_id, CHANNEL_ID_CEILING], |row| row.get(0))?
            {
                cleared.push(peer?);
            }
            remove.execute(params![id, bound])?;
            unmark.execute(params![id, bound])?;
        }
    }
    for peer in cleared {
        if let Some(previous) = load_messages(&tx, peer, None, 1)?.first() {
            set_last_message(&tx, previous)?;
        }
    }
    tx.commit()
}

/// Newest first, like the network API.
pub fn load_messages(
    conn: &Connection,
    peer_id: i64,
    before_id: Option<i32>,
    limit: usize,
) -> rusqlite::Result<Vec<MessageRow>> {
    let upper = before_id.unwrap_or(i32::MAX);
    select_messages(conn, "messages", SendState::Sent, peer_id, i32::MIN, upper, limit as i64)
}

/// A cached page with the kept copies of deleted messages in their places.
/// Only rows for which `send_state.is_sent()` count towards `limit`.
pub fn load_page(
    conn: &Connection,
    peer_id: i64,
    before_id: Option<i32>,
    limit: usize,
) -> rusqlite::Result<Vec<MessageRow>> {
    let mut rows = load_messages(conn, peer_id, before_id, limit)?;
    let lower = page_floor(&rows, limit);
    // Read-only connections can meet a file no newer build has migrated yet:
    // the page is still good without the kept copies.
    let _ = add_deleted(conn, peer_id, lower, before_id.unwrap_or(i32::MAX), &mut rows);
    Ok(rows)
}

/// Adds the kept copies with `lower <= id < upper` to a page, newest first.
pub fn add_deleted(
    conn: &Connection,
    peer_id: i64,
    lower: i32,
    upper: i32,
    rows: &mut Vec<MessageRow>,
) -> rusqlite::Result<()> {
    // A negative LIMIT is no limit.
    let kept = select_messages(conn, "deleted_messages", SendState::Deleted, peer_id, lower, upper, -1)?;
    if !kept.is_empty() {
        rows.extend(kept);
        rows.sort_by_key(|row| std::cmp::Reverse(row.id));
        // The sort is stable, so the server's own row wins over a copy.
        rows.dedup_by_key(|row| row.id);
    }
    Ok(())
}

fn select_messages(
    conn: &Connection,
    table: &'static str,
    send_state: SendState,
    peer_id: i64,
    lower: i32,
    upper: i32,
    limit: i64,
) -> rusqlite::Result<Vec<MessageRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT id, peer_id, sender_id, dec(sender_name), date, dec(text), kind, outgoing, edited,
                image_w, image_h, dec(file_name), file_size, playable, grouped_id, reactions, reply_to_id, dec(entities), dec(web), duration, comments, protected, dec(forward_from), forward_id
         FROM {table} WHERE peer_id = ?1 AND id < ?2 AND id >= ?4 ORDER BY id DESC LIMIT ?3"
    ))?;
    stmt.query_map(
        params![peer_id, upper, limit, lower],
        |row| {
            Ok(MessageRow {
                id: row.get(0)?,
                peer_id: row.get(1)?,
                sender_id: row.get(2)?,
                sender_name: row.get(3)?,
                date: row.get(4)?,
                text: row.get(5)?,
                kind: row.get(6)?,
                sticker_emoji: String::new(),
                special_media: None,
                outgoing: row.get(7)?,
                protected: row.get(21)?,
                expires: false,
                edited: row.get(8)?,
                send_state,
                image_w: row.get(9)?,
                image_h: row.get(10)?,
                file_name: row.get(11)?,
                file_size: row.get(12)?,
                playable: row.get(13)?,
                grouped_id: row.get(14)?,
                reactions: decode_reactions(&row.get::<_, String>(15)?),
                reply_to_id: row.get(16)?,
                entities: serde_json::from_str(&row.get::<_, String>(17)?).unwrap_or_default(),
                web: row
                    .get::<_, Option<String>>(18)?
                    .and_then(|text| serde_json::from_str(&text).ok()),
                duration: row.get(19)?,
                comments: row.get(20)?,
                views: 0,
                forward_from: row.get(22)?,
                forward_id: row.get(23)?,
                waveform: Vec::new(),
                sender_photo: None,
                unread_mention: false,
                media_unread: false,
                sender_rank: String::new(),
                track: String::new(),
                buttons: Vec::new(),
                poll: None,
            })
        },
    )?
    .collect()
}

/// Per-kind message counts of a cached chat history, for the shared-media
/// tab labels. Counts reflect what is indexed locally, like tdesktop.
pub fn media_counts(conn: &Connection, peer_id: i64) -> rusqlite::Result<Vec<(String, i64)>> {
    let mut stmt = conn.prepare(
        "SELECT kind, COUNT(*) FROM messages WHERE peer_id = ?1 GROUP BY kind",
    )?;
    let rows = stmt.query_map(params![peer_id], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store;
    use std::sync::Arc;

    /// One test covers both switches: they are process-wide.
    #[test]
    fn deleted_messages_are_kept_only_when_asked_and_never_expiring_ones() {
        let db = store::open(":memory:").unwrap();
        let mut conn = db.lock().unwrap();
        let states = |rows: &[MessageRow]| rows.iter().map(|row| (row.id, row.send_state)).collect::<Vec<_>>();
        use SendState::{Deleted, Sent};

        let expiring = MessageRow { expires: true, ..message(3) };
        save_messages(&mut conn, &[message(1), message(2), expiring, message(4), message(5)]).unwrap();
        set_local_records(false, false);
        assert!(delete_reported(&mut conn, None, &[1]).unwrap().is_empty());

        set_local_records(true, false);
        assert_eq!(delete_reported(&mut conn, None, &[1, 2, 3]).unwrap(), [2]);
        // A kept copy is not the chat's last message.
        save_dialogs(&mut conn, 0, &[DialogRow { last_id: 6, ..dialog(7, "chat") }]).unwrap();
        save_messages(&mut conn, &[message(6)]).unwrap();
        assert_eq!(delete_reported(&mut conn, None, &[6]).unwrap(), [6]);
        assert_eq!(load_dialogs(&conn).unwrap()[0].last_id, 5);
        delete_messages(&mut conn, None, &[6]).unwrap();
        assert_eq!(ids(&load_messages(&conn, 7, None, 9).unwrap()), [5, 4]);
        assert_eq!(states(&load_page(&conn, 7, None, 9).unwrap()), [(5, Sent), (4, Sent), (2, Deleted)]);
        // A full page does not reach down to the kept copy.
        assert_eq!(ids(&load_page(&conn, 7, None, 2).unwrap()), [5, 4]);

        // Deleted while the app was closed: the server's page lacks it.
        sync_history_page(&mut conn, 7, None, 3, &[message(5)]).unwrap();
        assert_eq!(states(&load_page(&conn, 7, None, 9).unwrap()), [(5, Sent), (4, Deleted), (2, Deleted)]);
        // The server returns it after all.
        save_messages(&mut conn, &[message(4)]).unwrap();
        assert_eq!(states(&load_page(&conn, 7, None, 9).unwrap()), [(5, Sent), (4, Sent), (2, Deleted)]);
        // A cleared history leaves nothing new behind.
        sync_history_page(&mut conn, 7, None, 3, &[]).unwrap();
        assert_eq!(ids(&load_page(&conn, 7, None, 9).unwrap()), [2]);
        // The user's own deletion takes the copy too.
        delete_messages(&mut conn, Some(7), &[2]).unwrap();
        assert!(load_page(&conn, 7, None, 9).unwrap().is_empty());
        set_local_records(false, false);
    }

    #[test]
    fn activity_only_moves_forward_and_counts_cached_messages() {
        let db = store::open(":memory:").unwrap();
        let mut conn = db.lock().unwrap();
        assert_eq!(last_activity(&conn, 7).unwrap(), 0);
        save_messages(&mut conn, &[message(5)]).unwrap();
        assert_eq!(last_activity(&conn, 7).unwrap(), 1005);
        record_activity(&conn, 7, 2000).unwrap();
        record_activity(&conn, 7, 1500).unwrap();
        assert_eq!(last_activity(&conn, 7).unwrap(), 2000);
        forget_activity(&conn).unwrap();
        assert_eq!(last_activity(&conn, 7).unwrap(), 1005);
    }

    /// The UI opens its own connection for the synchronous first page while
    /// the worker keeps writing: WAL must let both run without BUSY errors
    /// and the reader must see committed rows (issue #174 chat-open path).
    #[test]
    fn ui_sync_read_runs_while_worker_writes() {
        let dir = std::env::temp_dir().join(format!("rustgram-concurrent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rustgram.db");
        {
            let db = store::open(&path).unwrap();
            let mut conn = db.lock().unwrap();
            let mut row = message(1);
            row.peer_id = 42;
            save_messages(&mut conn, &[row]).unwrap();
        }
        let reader = store::open(&path).unwrap();
        let writer = store::open(&path).unwrap();

        let writer_handle = std::thread::spawn(move || {
            let mut conn = writer.lock().unwrap();
            for id in 2..60 {
                let mut row = message(id);
                row.peer_id = 42;
                save_messages(&mut conn, &[row]).unwrap();
                std::thread::sleep(std::time::Duration::from_micros(200));
            }
        });
        for _ in 0..40 {
            let rows = load_messages(&reader.lock().unwrap(), 42, None, 50)
                .map_err(|error| panic!("reader hit {error}"))
                .unwrap();
            assert!(!rows.is_empty());
            assert!(rows.iter().all(|row| row.peer_id == 42));
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
        writer_handle.join().unwrap();
        drop(reader);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_marker_never_lowers_and_saved_is_always_read() {
        let mut old = dialog(1, "a");
        old.read_outbox = 9;
        let mut new = [dialog(1, "a"), dialog(2, "b")];
        DialogRow::keep_read_outbox(&[old], &mut new);
        assert_eq!((new[0].read_outbox, new[1].read_outbox), (9, 0));
        
        new[1].kind = "saved".into();
        assert_eq!(new[1].read_outbox_limit(), i32::MAX);
        assert_eq!(new[0].read_outbox_limit(), 9);
    }

    fn dialog(id: i64, title: &str) -> DialogRow {
        DialogRow {
            id,
            kind: "user".into(),
            title: title.into(),
            last_text: "hi".into(),
            last_date: 100,
            last_outgoing: false,
            last_id: 0,
            unread: 3,
            read_inbox: Some(0),
            details: Default::default(),
            pinned: false,
            archived: false,
            photo_id: None,
            read_outbox: 0,
            unread_reactions: 0,
            muted: false,
            silent: false,
            contact: false,
            bot: false,
            presence: None,
            can_post: true,
            can_send_text: true,
            can_send_media: true,
            can_send_polls: true,
        }
    }

    fn message(id: i32) -> MessageRow {
        MessageRow {
            id,
            peer_id: 7,
            sender_id: Some(7),
            sender_name: "Ann".into(),
            date: 1000 + i64::from(id),
            text: format!("message {id}"),
            kind: "text".into(),
            sticker_emoji: String::new(),
            special_media: None,
            outgoing: id % 2 == 0,
            protected: false,
            expires: false,
            edited: false,
            send_state: SendState::Sent,
            image_w: 0,
            image_h: 0,
            file_name: String::new(),
            file_size: 0,
            playable: false,
            grouped_id: None,
            reactions: Vec::new(),
            reply_to_id: None,
            comments: 0,
            views: 0,
            forward_from: String::new(),
            forward_id: 0,
            entities: Vec::new(),
            web: None,
            duration: 0,
            waveform: Vec::new(),
            sender_photo: None,
            unread_mention: false,
            media_unread: false,
            sender_rank: String::new(),
            track: String::new(),
            buttons: Vec::new(),
            poll: None,
        }
    }

    fn ids(rows: &[MessageRow]) -> Vec<i32> {
        rows.iter().map(|row| row.id).collect()
    }

    #[test]
    fn dialog_pages_keep_server_order() {
        let db = store::open(":memory:").unwrap();
        let mut conn = db.lock().unwrap();

        save_dialogs(&mut conn, 0, &[dialog(1, "a"), dialog(2, "b")]).unwrap();
        save_dialogs(&mut conn, 2, &[dialog(3, "c")]).unwrap();
        let titles = |conn: &Connection| -> Vec<String> {
            load_dialogs(conn).unwrap().into_iter().map(|d| d.title).collect()
        };
        assert_eq!(titles(&conn), ["a", "b", "c"]);

        // A dialog seen again on a later page moves instead of duplicating.
        save_dialogs(&mut conn, 3, &[dialog(1, "a")]).unwrap();
        assert_eq!(titles(&conn), ["b", "c", "a"]);

        clear_unread(&conn, 2).unwrap();
        assert_eq!(load_dialogs(&conn).unwrap()[0].unread, 0);
        assert_eq!(read_inbox_limit(&conn, 2), Some(dialog(2, "b").last_id));

        // A new first page goes on top and keeps the chats it does not name.
        save_dialogs(&mut conn, 0, &[dialog(9, "z")]).unwrap();
        assert_eq!(titles(&conn), ["z", "b", "c", "a"]);
    }

    #[test]
    fn refreshing_the_first_page_keeps_chats_below_it() {
        let db = store::open(":memory:").unwrap();
        let mut conn = db.lock().unwrap();
        let mut all: Vec<_> = (1..=60).map(|id| dialog(id, "chat")).collect();
        all[54].archived = true;
        save_dialogs(&mut conn, 0, &all[..50]).unwrap();
        save_dialogs(&mut conn, 50, &all[50..]).unwrap();
        // Two refreshes in a row: the second one used to find only 50 chats.
        for _ in 0..2 {
            save_dialogs(&mut conn, 0, &all[..50]).unwrap();
            let rows = load_dialogs(&conn).unwrap();
            assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), (1..=60).collect::<Vec<_>>());
            assert!(rows[54].archived);
        }

        // A message sent to a chat far down brings it to the top of the cache.
        let mut sent = message(70);
        sent.peer_id = 58;
        sent.date = 500;
        save_sent_messages(&mut conn, &[sent]).unwrap();
        assert_eq!(load_dialogs(&conn).unwrap()[0].id, 58);
    }

    #[test]
    fn a_complete_walk_prunes_only_chats_gone_from_the_server() {
        let db = store::open(":memory:").unwrap();
        let mut conn = db.lock().unwrap();
        save_dialogs(&mut conn, 0, &[dialog(1, "a"), dialog(2, "gone"), dialog(3, "moved")]).unwrap();
        let mut old = message(5);
        old.peer_id = 2;
        save_messages(&mut conn, &[old]).unwrap();
        let before: Vec<_> = load_dialogs(&conn).unwrap().iter().map(|row| (row.id, row.last_id)).collect();
        // Chat 3 gets a message during the walk and jumps over the cursor.
        let mut live = message(9);
        live.peer_id = 3;
        set_last_message(&conn, &live).unwrap();
        prune_dialogs(&mut conn, &before, &[1].into_iter().collect()).unwrap();
        let mut left: Vec<_> = load_dialogs(&conn).unwrap().iter().map(|row| row.id).collect();
        left.sort_unstable();
        assert_eq!(left, [1, 3]);
        assert_eq!(load_messages(&conn, 2, None, 10).unwrap().len(), 1);
    }

    #[test]
    fn recent_dialog_peers_follows_position_order() {
        let db = store::open(":memory:").unwrap();
        let mut conn = db.lock().unwrap();
        save_dialogs(&mut conn, 0, &[dialog(1, "a"), dialog(2, "b")]).unwrap();
        assert_eq!(recent_dialog_peers(&conn, 1).unwrap(), [1]);
        assert_eq!(recent_dialog_peers(&conn, 10).unwrap(), [1, 2]);
        save_dialogs(&mut conn, 2, &[dialog(3, "c")]).unwrap();
        assert_eq!(recent_dialog_peers(&conn, 10).unwrap(), [1, 2, 3]);
    }

    #[test]
    fn history_is_paged_newest_first() {
        let db = store::open(":memory:").unwrap();
        let mut conn = db.lock().unwrap();
        let rows: Vec<_> = (1..=10).map(message).collect();
        save_messages(&mut conn, &rows).unwrap();

        let page = load_messages(&conn, 7, None, 4).unwrap();
        assert_eq!(ids(&page), [10, 9, 8, 7]);
        assert_eq!(page[0], message(10));
        assert_eq!(ids(&load_messages(&conn, 7, Some(7), 4).unwrap()), [6, 5, 4, 3]);
        assert!(load_messages(&conn, 8, None, 4).unwrap().is_empty());
    }

    #[test]
    fn saved_forward_origin_roundtrips_and_forward_name_uses_encrypted_text() {
        let db = store::open(":memory:").unwrap();
        let mut conn = db.lock().unwrap();
        let (_, key) = crate::vault::create("local-test-passcode").unwrap();
        crate::store::crypt::use_key(&conn, Some(Arc::new(key))).unwrap();

        let mut known_origin = message(1);
        known_origin.forward_id = -100_123;
        known_origin.forward_from = "Canal de origem".into();
        let mut hidden_origin = message(2);
        hidden_origin.forward_id = 0;
        hidden_origin.forward_from = "Autor oculto".into();
        save_messages(&mut conn, &[known_origin, hidden_origin]).unwrap();

        let raw_name: Vec<u8> = conn
            .query_row(
                "SELECT forward_from FROM messages WHERE id = 2",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!raw_name.windows("Autor oculto".len()).any(|bytes| bytes == b"Autor oculto"));

        let loaded = load_messages(&conn, 7, None, 5).unwrap();
        assert_eq!(loaded[0].forward_from, "Autor oculto");
        assert_eq!(loaded[0].forward_id, 0);
        assert_eq!(loaded[1].forward_from, "Canal de origem");
        assert_eq!(loaded[1].forward_id, -100_123);
    }

    #[test]
    fn protected_rows_and_deleted_previews_respect_channel_scope() {
        let db = store::open(":memory:").unwrap();
        let mut conn = db.lock().unwrap();
        let channel = -1_000_000_000_123;
        let make = |id| DialogRow { last_id: 5, ..dialog(id, "chat") };
        save_dialogs(&mut conn, 0, &[make(7), make(channel)]).unwrap();
        let row = MessageRow { peer_id: 7, protected: true, ..message(5) };
        save_messages(&mut conn, &[row]).unwrap();
        assert!(load_messages(&conn, 7, None, 1).unwrap()[0].protected);
        // A chat that forbids sharing covers what was cached before.
        save_messages(&mut conn, &[MessageRow { peer_id: 8, ..message(5) }]).unwrap();
        assert!(!load_messages(&conn, 8, None, 1).unwrap()[0].protected);
        protect_messages(&conn, &[8]).unwrap();
        assert!(load_messages(&conn, 8, None, 1).unwrap()[0].protected);
        delete_messages(&mut conn, None, &[5]).unwrap();
        let rows = load_dialogs(&conn).unwrap();
        assert!(rows.iter().any(|d| d.id == 7 && d.last_text.is_empty() && d.last_id == 0));
        assert!(rows.iter().any(|d| d.id == channel && d.last_text == "hi" && d.last_id == 5));
    }

    #[test]
    fn deleting_the_last_message_restores_the_previous_cached_preview() {
        let db = store::open(":memory:").unwrap();
        let mut conn = db.lock().unwrap();
        save_dialogs(&mut conn, 0, &[DialogRow { last_id: 6, ..dialog(7, "chat") }]).unwrap();
        let text = MessageRow { text: "antes".into(), ..message(3) };
        let photo = MessageRow { text: String::new(), kind: "photo".into(), ..message(4) };
        save_messages(&mut conn, &[text, photo, message(5), message(6)]).unwrap();
        let last = |conn: &Connection| {
            let row = load_dialogs(conn).unwrap().remove(0);
            (row.last_id, row.last_text)
        };
        // The newest survivor wins even when several go at once.
        delete_messages(&mut conn, None, &[6, 5]).unwrap();
        assert_eq!(last(&conn), (4, "[photo]".into()));
        delete_messages(&mut conn, Some(7), &[4]).unwrap();
        assert_eq!(last(&conn), (3, "antes".into()));
        delete_messages(&mut conn, Some(7), &[3]).unwrap();
        assert_eq!(last(&conn), (0, String::new()));
    }

    #[test]
    fn remote_deletions_respect_the_two_id_spaces() {
        let db = store::open(":memory:").unwrap();
        let mut conn = db.lock().unwrap();
        let channel = -1_000_000_000_123;
        let in_chat = |peer_id: i64, id: i32| MessageRow { peer_id, ..message(id) };
        save_messages(
            &mut conn,
            &[in_chat(7, 5), in_chat(8, 6), in_chat(channel, 5), in_chat(channel, 6)],
        )
        .unwrap();

        // No chat given: only non-channel messages with that ID go.
        delete_messages(&mut conn, None, &[5]).unwrap();
        assert!(load_messages(&conn, 7, None, 9).unwrap().is_empty());
        assert_eq!(ids(&load_messages(&conn, 8, None, 9).unwrap()), [6]);
        assert_eq!(ids(&load_messages(&conn, channel, None, 9).unwrap()), [6, 5]);

        // Channel given: only that channel is touched.
        delete_messages(&mut conn, Some(channel), &[6]).unwrap();
        assert_eq!(ids(&load_messages(&conn, channel, None, 9).unwrap()), [5]);
        assert_eq!(ids(&load_messages(&conn, 8, None, 9).unwrap()), [6]);
    }

    #[test]
    fn syncing_a_page_drops_remotely_deleted_messages() {
        let db = store::open(":memory:").unwrap();
        let mut conn = db.lock().unwrap();
        save_messages(&mut conn, &(1..=10).map(message).collect::<Vec<_>>()).unwrap();

        // Full page of 3 covering IDs 7..=10, where 9 is gone on the server.
        let fresh = [message(10), message(8), message(7)];
        sync_history_page(&mut conn, 7, None, 3, &fresh).unwrap();
        assert_eq!(
            ids(&load_messages(&conn, 7, None, 20).unwrap()),
            [10, 8, 7, 6, 5, 4, 3, 2, 1]
        );

        // Short page before 7: the server has only 5 left, the rest are gone.
        sync_history_page(&mut conn, 7, Some(7), 3, &[message(5)]).unwrap();
        assert_eq!(ids(&load_messages(&conn, 7, None, 20).unwrap()), [10, 8, 7, 5]);
    }
}

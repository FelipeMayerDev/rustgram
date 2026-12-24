//! Dialog list, message history, sending and pictures: network calls plus
//! the cache.

use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use grammers_client::Client;
use grammers_client::message::Message;
use grammers_client::peer::{Dialog, Peer};
use grammers_client::tl;
use grammers_session::Session;
use grammers_session::types::{PeerId, PeerKind, PeerRef};
use ring::rand::{SecureRandom, SystemRandom};
use serde::Serialize;

use crate::error::UiError;
use crate::media;
use crate::service;
use crate::store::Db;
use crate::store::chats::{self as cache, DialogRow, MessageRow, Presence, SpecialMediaDetails};
use crate::tg::{DialogCursor, Handles, Telegram};

const DIALOG_PAGE: usize = 50;
const MAX_HISTORY_PAGE: usize = 100;
/// Telegram's limit for one text message, in UTF-16 code units.
const MAX_MESSAGE_LEN: usize = 4096;
/// Telegram's current regular-user poll limits.
const MAX_POLL_QUESTION_LEN: usize = 255;
const MAX_POLL_ANSWER_LEN: usize = 100;
const MAX_POLL_ANSWERS: usize = 12;
/// Telegram's fixed ID of the Archive folder.
const ARCHIVE_FOLDER: i32 = 1;
/// Telegram Desktop only asks the participant list for chats whose complete
/// member list fits in one small list. Grammers fetches up to 200 per page.
const DESKTOP_CHAT_SIZE_MAX: usize = 200;

#[derive(Serialize)]
pub struct DialogPage {
    pub dialogs: Vec<DialogRow>,
    /// No more dialogs on the server after this page.
    pub done: bool,
}

/// A sender identity Telegram permits for one channel or supergroup.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendAsIdentity {
    /// Bot-API-style peer ID, for passing the explicit selection back to core.
    pub id: i64,
    pub title: String,
    pub is_self: bool,
}

/// A user in the account's blocked-user list.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockedUser {
    /// Bot-API-style peer ID, suitable for passing back to [`unblock_user`].
    pub id: i64,
    pub title: String,
    pub username: Option<String>,
}

/// How a chat is presented: enough to draw its row in the list.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerSummary {
    pub kind: String,
    /// Megagroups use the channel transport type, but Telegram groups settings
    /// still govern their notifications.
    #[serde(default)]
    pub is_group: bool,
    pub title: String,
    pub photo_id: Option<String>,
    pub verified: bool,
}

/// The dialog list as it was last seen, for an instant first paint.
pub async fn cached_dialogs(tg: &Telegram) -> Result<Vec<DialogRow>, UiError> {
    let Handles { db, .. } = tg.handles().await?;
    with_db(&db, |conn| cache::load_dialogs(conn))
}

/// Chats with unread messages in the Archive folder, muted ones included
/// (Web A's "Arquivados" badge), as counted by the server over the whole
/// folder. `None` when the call fails or the reply has no folder entry.
pub async fn archived_unread_peers(tg: &Telegram) -> Option<i32> {
    let Handles { client, .. } = tg.handles().await.ok()?;
    let request = tl::functions::messages::GetPeerDialogs {
        peers: vec![tl::types::InputDialogPeerFolder { folder_id: ARCHIVE_FOLDER }.into()],
    };
    let tl::enums::messages::PeerDialogs::Dialogs(reply) = client.invoke(&request).await.ok()?;
    reply.dialogs.into_iter().find_map(|dialog| match dialog {
        tl::enums::Dialog::Folder(f) => {
            Some(f.unread_muted_peers_count.saturating_add(f.unread_unmuted_peers_count))
        }
        _ => None,
    })
}

/// The server's unread "@" count for one chat. Content-read updates do not
/// say which ids were mentions, so the client asks instead of guessing.
pub async fn unread_mentions(tg: &Telegram, peer_id: i64) -> Result<i32, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let request = tl::functions::messages::GetPeerDialogs {
        peers: vec![tl::types::InputDialogPeer { peer: (&peer).into() }.into()],
    };
    let tl::enums::messages::PeerDialogs::Dialogs(reply) = handles.client.invoke(&request).await?;
    Ok(reply
        .dialogs
        .into_iter()
        .find_map(|dialog| match dialog {
            tl::enums::Dialog::Dialog(d) => Some(d.unread_mentions_count),
            _ => None,
        })
        .unwrap_or_default())
}

/// Fetches the next page of dialogs; `reset` starts over from the top.
pub async fn load_dialogs(tg: &Telegram, reset: bool) -> Result<DialogPage, UiError> {
    let started = std::time::Instant::now();
    let page = load_dialogs_page(tg, reset).await;
    if reset {
        crate::timing::mark("dialogs: first page (messages.getDialogs)", started);
    }
    page
}

async fn load_dialogs_page(tg: &Telegram, reset: bool) -> Result<DialogPage, UiError> {
    let Handles { client, db, .. } = tg.handles().await?;
    let mut guard = tg.dialog_cursor.lock().await;
    if reset || guard.is_none() {
        let before = with_db(&db, |conn| cache::load_dialogs(conn))?;
        *guard = Some(DialogCursor {
            iter: client.iter_dialogs(),
            loaded: 0,
            before: before.iter().map(|row| (row.id, row.last_id)).collect(),
            seen: Default::default(),
            skipped: 0,
        });
    }
    let Some(cursor) = guard.as_mut() else {
        return Err(UiError::internal("dialog cursor unavailable"));
    };

    let mut rows = Vec::with_capacity(DIALOG_PAGE);
    let mut protected = Vec::new();
    let mut done = false;
    while rows.len() < DIALOG_PAGE {
        match cursor.iter.next().await {
            // Official clients hide groups that no longer exist as such.
            Ok(Some(dialog)) if is_defunct(&dialog) => cursor.skipped += 1,
            Ok(Some(dialog)) => {
                let mut row = dialog_row(&dialog);
                if protects_content(dialog.peer()) {
                    protected.push(row.id);
                }
                if let Some(last) = dialog.last_message.as_ref().filter(|m| m.grouped_id().is_some()) {
                    row.details.last_album = last_album(&client, dialog.peer_ref(), last).await;
                }
                rows.push(row);
            }
            Ok(None) => {
                done = true;
                break;
            }
            Err(err) => {
                // The iterator's position is unknown after a failure.
                *guard = None;
                return Err(err.into());
            }
        }
    }

    let start = cursor.loaded;
    cursor.loaded += rows.len();
    let known = cursor.seen.len();
    cursor.seen.extend(rows.iter().map(|row| row.id));
    with_db(&db, |conn| {
        cache::save_dialogs(conn, start, &rows)?;
        cache::protect_messages(conn, &protected)
    })?;
    if done {
        // Telegram may end a walk early with a short slice. Only one that
        // covered the server's own total proves the other chats are gone.
        if matches!(cursor.iter.total().await, Ok(total) if cursor.seen.len() + cursor.skipped >= total) {
            with_db(&db, |conn| cache::prune_dialogs(conn, &cursor.before, &cursor.seen))?;
        }
    } else if cursor.seen.len() == known {
        // A page of repeats: the offset is stuck, so more pages add nothing.
        done = true;
    }
    Ok(DialogPage {
        dialogs: rows,
        done,
    })
}

/// Cached messages older than `before_id`, newest first.
pub async fn cached_history(
    tg: &Telegram,
    peer_id: i64,
    before_id: Option<i32>,
    limit: usize,
) -> Result<Vec<MessageRow>, UiError> {
    let Handles { db, .. } = tg.handles().await?;
    let limit = limit.clamp(1, MAX_HISTORY_PAGE);
    with_db(&db, |conn| cache::load_messages(conn, peer_id, before_id, limit))
}

/// Fetches messages older than `before_id` from Telegram, newest first, and
/// brings the cache in line with what the server returned. Kept copies of
/// deleted messages come along; only `send_state.is_sent()` rows count
/// towards `limit`.
pub async fn history(
    tg: &Telegram,
    peer_id: i64,
    before_id: Option<i32>,
    limit: usize,
) -> Result<Vec<MessageRow>, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let limit = limit.clamp(1, MAX_HISTORY_PAGE);

    let mut iter = handles.client.iter_messages(peer).limit(limit);
    if let Some(before_id) = before_id {
        iter = iter.offset_id(before_id);
    }
    let mut rows = Vec::with_capacity(limit);
    while let Some(message) = iter.next().await? {
        remember_message(tg, peer_id, &message);
        rows.push(message_row(&message, peer_id));
    }

    with_db(&handles.db, |conn| {
        cache::sync_history_page(conn, peer_id, before_id, limit, &rows)?;
        let lower = cache::page_floor(&rows, limit);
        cache::add_deleted(conn, peer_id, lower, before_id.unwrap_or(i32::MAX), &mut rows)
    })?;
    Ok(rows)
}

/// Fetch the next messages in chronological order when reading forward
/// from an old reply. IDs can be sparse, so use Telegram's reverse cursor.
pub async fn history_after(
    tg: &Telegram,
    peer_id: i64,
    after: i32,
    limit: usize,
) -> Result<Vec<MessageRow>, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let limit = limit.clamp(1, MAX_HISTORY_PAGE);
    let mut iter = handles.client.iter_messages(peer).offset_id(after).reverse(true).limit(limit);
    let mut rows = Vec::with_capacity(limit);
    while let Some(message) = iter.next().await? {
        if message.id() > after {
            remember_message(tg, peer_id, &message);
            rows.push(message_row(&message, peer_id));
        }
    }
    // This is not a newest-first page. Do not reconcile gaps as deletions.
    // The end of the page is the last ID the server vouched for: a kept copy
    // past it would hide the messages between them.
    let upper = rows.iter().map(|row| row.id).max().map_or(i32::MAX, |id| id.saturating_add(1));
    with_db(&handles.db, |conn| {
        cache::save_messages(conn, &rows)?;
        cache::add_deleted(conn, peer_id, after.saturating_add(1), upper, &mut rows)
    })?;
    Ok(rows)
}

/// Removes the kept copies of deleted messages from this device.
pub async fn forget_deleted(tg: &Telegram, peer_id: i64, ids: &[i32]) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    purge_deleted_media(&tg.cache_dir, &tg.recent_messages, Some(peer_id), ids);
    with_db(&handles.db, |conn| cache::delete_messages(conn, Some(peer_id), ids))
}

/// Applies the user's choice for the opt-in local records. Turning one off
/// erases what it stored.
pub async fn set_local_records(tg: &Telegram, keep_deleted: bool, track_activity: bool) -> Result<(), UiError> {
    cache::set_local_records(keep_deleted, track_activity);
    let handles = tg.handles().await?;
    with_db(&handles.db, |conn| {
        if !keep_deleted {
            cache::forget_deleted_messages(conn)?;
        }
        if !track_activity {
            cache::forget_activity(conn)?;
        }
        Ok(())
    })
}

/// Latest sign of activity known for a user, 0 when there is none.
pub async fn last_activity(tg: &Telegram, user_id: i64) -> Result<i64, UiError> {
    let handles = tg.handles().await?;
    with_db(&handles.db, |conn| cache::last_activity(conn, user_id))
}

/// Per-kind counts of the locally indexed history of a chat, for the
/// shared-media tab labels (tdesktop counts its local index the same way).
pub async fn cached_media_counts(tg: &Telegram, peer_id: i64) -> Result<Vec<(String, i64)>, UiError> {
    let Handles { db, .. } = tg.handles().await?;
    with_db(&db, |conn| cache::media_counts(conn, peer_id))
}

fn media_filter(kind: &str) -> Result<tl::enums::MessagesFilter, UiError> {
    use tl::enums::MessagesFilter as F;
    Ok(match kind {
        "media" => F::InputMessagesFilterPhotoVideo,
        "photo" => F::InputMessagesFilterPhotos,
        "video" => F::InputMessagesFilterVideo,
        "gif" => F::InputMessagesFilterGif,
        "file" => F::InputMessagesFilterDocument,
        "link" => F::InputMessagesFilterUrl,
        "voice" => F::InputMessagesFilterVoice,
        "round" => F::InputMessagesFilterRoundVoice,
        "audio" => F::InputMessagesFilterMusic,
        "pinned" => F::InputMessagesFilterPinned,
        _ => return Err(UiError::new("BAD_REQUEST", "unknown media kind")),
    })
}

/// One page of a chat's shared media of one kind ("media" = photos and
/// videos, "file", "link", "voice", "round" = round video notes, "audio"),
/// newest first, older than `before_id`. Not cached: the profile panel asks
/// for it on demand.
pub async fn shared_media(
    tg: &Telegram,
    peer_id: i64,
    kind: &str,
    before_id: Option<i32>,
    limit: usize,
) -> Result<Vec<MessageRow>, UiError> {
    shared_media_page(tg, peer_id, kind, MediaPage::Before(before_id), limit).await
}

/// Where a page of shared media starts. Every page is newest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaPage {
    /// Older than this id; the newest page for `None`.
    Before(Option<i32>),
    /// The items right above this id, with no gap down to it.
    After(i32),
    /// The newest items sent before this Unix time.
    Date(i64),
}

pub async fn shared_media_page(
    tg: &Telegram,
    peer_id: i64,
    kind: &str,
    page: MediaPage,
    limit: usize,
) -> Result<Vec<MessageRow>, UiError> {
    let filter = media_filter(kind)?;
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let mut limit = limit.clamp(1, MAX_HISTORY_PAGE);
    let before_id = match page {
        MediaPage::Before(before_id) => before_id,
        MediaPage::Date(date) => {
            // `messages.search` ignores `max_date` when only a filter is set,
            // so the history turns the date into an id.
            let date = i32::try_from(date).unwrap_or(i32::MAX);
            let mut iter = handles.client.iter_messages(peer).offset_date(date).limit(1);
            match iter.next().await? {
                Some(message) => Some(message.id().saturating_add(1)),
                None => return Ok(Vec::new()),
            }
        }
        MediaPage::After(after) => {
            // A negative `add_offset` slides the page above the offset, as in
            // tdesktop. grammers' search iterator cannot, so this finds which
            // ids come next and the iterator below fetches them.
            use tl::enums::messages::Messages;
            let found = handles
                .client
                .invoke(&tl::functions::messages::Search {
                    peer: (&peer).into(),
                    q: String::new(),
                    from_id: None,
                    saved_peer_id: None,
                    saved_reaction: None,
                    top_msg_id: None,
                    filter: filter.clone(),
                    min_date: 0,
                    max_date: 0,
                    offset_id: after,
                    add_offset: -(limit as i32),
                    limit: limit as i32,
                    max_id: 0,
                    min_id: 0,
                    hash: 0,
                })
                .await?;
            let messages = match found {
                Messages::Messages(page) => page.messages,
                Messages::Slice(page) => page.messages,
                Messages::ChannelMessages(page) => page.messages,
                Messages::NotModified(_) => Vec::new(),
            };
            let newer: Vec<_> = messages.iter().map(|message| message.id()).filter(|id| *id > after).collect();
            let Some(top) = newer.iter().max() else {
                return Ok(Vec::new());
            };
            limit = newer.len();
            Some(top.saturating_add(1))
        }
    };
    let mut iter = handles
        .client
        .search_messages(peer)
        .filter(filter)
        .limit(limit);
    if let Some(before_id) = before_id {
        iter = iter.offset_id(before_id);
    }
    let mut rows = Vec::with_capacity(limit);
    while let Some(message) = iter.next().await? {
        if matches!(page, MediaPage::After(after) if message.id() <= after) {
            break;
        }
        remember_message(tg, peer_id, &message);
        rows.push(message_row(&message, peer_id));
    }
    Ok(rows)
}

/// One UTC day of a chat's media calendar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaDay {
    /// Oldest matching message of the day; the next page's `offset_id`.
    pub min_id: i32,
    pub count: i32,
    /// Send times known for the day's first and last items, never empty.
    pub dates: Vec<i64>,
}

/// One page of `messages.getSearchResultsCalendar`, newest day first, older
/// than `offset_id` (0 for the newest). The last day may continue on the next
/// page; an empty page ends the calendar. `split_day` tells whether the UTC
/// day starting at a time crosses a month in the caller's time zone: only
/// then are the exact times of both of its ends looked up.
pub async fn media_calendar(
    tg: &Telegram,
    peer_id: i64,
    kind: &str,
    offset_id: i32,
    split_day: fn(i64) -> bool,
) -> Result<Vec<MediaDay>, UiError> {
    let filter = media_filter(kind)?;
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let tl::enums::messages::SearchResultsCalendar::Calendar(page) = handles
        .client
        .invoke(&tl::functions::messages::GetSearchResultsCalendar {
            peer: (&peer).into(),
            saved_peer_id: None,
            filter,
            offset_id,
            offset_date: 0,
        })
        .await?;
    let mut dates: std::collections::HashMap<i32, i64> = page
        .messages
        .iter()
        .filter_map(|message| match message {
            tl::enums::Message::Message(message) => Some((message.id, i64::from(message.date))),
            _ => None,
        })
        .collect();
    let periods: Vec<tl::types::SearchResultsCalendarPeriod> = page
        .periods
        .into_iter()
        .map(|tl::enums::SearchResultsCalendarPeriod::Period(period)| period)
        .collect();
    let mut missing: Vec<i32> = periods
        .iter()
        .filter(|period| split_day(i64::from(period.date)))
        .flat_map(|period| [period.min_msg_id, period.max_msg_id])
        .filter(|id| !dates.contains_key(id))
        .collect();
    missing.dedup();
    for ids in missing.chunks(MAX_HISTORY_PAGE) {
        let found = handles.client.get_messages_by_id(peer, ids).await?;
        dates.extend(found.iter().flatten().map(|message| (message.id(), message.date().as_second())));
    }
    Ok(media_days(&periods, &dates))
}

fn media_days(
    periods: &[tl::types::SearchResultsCalendarPeriod],
    dates: &std::collections::HashMap<i32, i64>,
) -> Vec<MediaDay> {
    periods
        .iter()
        .map(|period| {
            let mut known: Vec<i64> =
                [period.min_msg_id, period.max_msg_id].iter().filter_map(|id| dates.get(id).copied()).collect();
            if known.is_empty() {
                // Midday keeps the day in its month for most time zones.
                known.push(i64::from(period.date) + 43_200);
            }
            MediaDay { min_id: period.min_msg_id, count: period.count, dates: known }
        })
        .collect()
}

#[cfg(test)]
mod media_calendar_tests {
    use super::*;

    #[test]
    fn days_keep_known_times_and_fall_back_to_midday() {
        let period = |date, min_msg_id, max_msg_id, count| tl::types::SearchResultsCalendarPeriod {
            date, min_msg_id, max_msg_id, count,
        };
        let dates = [(20, 1_000), (25, 2_000), (9, 500)].into_iter().collect();
        let days = media_days(&[period(864_000, 20, 25, 4), period(86_400, 9, 12, 2), period(0, 3, 3, 1)], &dates);
        assert_eq!(days, [
            MediaDay { min_id: 20, count: 4, dates: vec![1_000, 2_000] },
            MediaDay { min_id: 9, count: 2, dates: vec![500] },
            MediaDay { min_id: 3, count: 1, dates: vec![43_200] },
        ]);
    }

    #[test]
    fn every_gallery_tab_has_a_filter() {
        for kind in ["photo", "video", "gif", "file", "link", "voice", "audio", "pinned"] {
            assert!(media_filter(kind).is_ok(), "{kind}");
        }
        assert!(media_filter("poll").is_err());
    }
}

/// A chat's pending scheduled messages, soonest first. Not cached: they leave
/// this list as soon as Telegram sends them.
pub async fn scheduled_messages(tg: &Telegram, peer_id: i64) -> Result<Vec<MessageRow>, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let history = scheduled_history(&handles, &peer).await?;
    let mut rows = Vec::with_capacity(history.len());
    for raw in &history {
        rows.push(scheduled_row(raw, peer_id));
    }
    rows.sort_by_key(|row| row.date);
    Ok(rows)
}

/// Cancels scheduled messages by deleting them, as official clients do.
pub async fn delete_scheduled_messages(
    tg: &Telegram,
    peer_id: i64,
    ids: &[i32],
) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    handles
        .client
        .invoke(&tl::functions::messages::DeleteScheduledMessages {
            peer: (&peer).into(),
            id: ids.to_vec(),
        })
        .await?;
    Ok(())
}

/// The chat's scheduled messages as raw TL messages, soonest first. The raw
/// response is needed both to list them and to resend one, since scheduled
/// content only lives server-side.
async fn scheduled_history(
    handles: &Handles,
    peer: &PeerRef,
) -> Result<Vec<tl::types::Message>, UiError> {
    let result = handles
        .client
        .invoke(&tl::functions::messages::GetScheduledHistory {
            peer: peer.into(),
            hash: 0,
        })
        .await?;
    let messages = match result {
        tl::enums::messages::Messages::Messages(page) => page.messages,
        tl::enums::messages::Messages::Slice(page) => page.messages,
        tl::enums::messages::Messages::ChannelMessages(page) => page.messages,
        tl::enums::messages::Messages::NotModified(_) => Vec::new(),
    };
    let mut raw_messages = Vec::with_capacity(messages.len());
    for message in messages {
        if let tl::enums::Message::Message(raw) = message {
            raw_messages.push(raw);
        }
    }
    raw_messages.sort_by_key(|raw| raw.date);
    Ok(raw_messages)
}

/// Sends a scheduled message now, or re-schedules it at a new time (the
/// scheduled list's edit). Telegram has no RPC to deliver a pending schedule
/// immediately, so this resends the same content — fetched fresh from
/// `messages.getScheduledHistory`, because regular history never shows
/// scheduled messages — and then cancels the scheduled copy. Sending first:
/// a failed cancel duplicates at worst, a failed send would lose the
/// content.
pub async fn send_scheduled_now(
    tg: &Telegram,
    peer_id: i64,
    id: i32,
    schedule_date: Option<i32>,
) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let raw = scheduled_history(&handles, &peer)
        .await?
        .into_iter()
        .find(|raw| raw.id == id)
        .ok_or_else(|| UiError::new("SCHEDULED_NOT_FOUND", "scheduled message not found"))?;

    let schedule_time = schedule_date.map(|date| {
        UNIX_EPOCH + Duration::from_secs(u64::try_from(date).expect("future timestamp is positive"))
    });
    let mut message = grammers_client::message::InputMessage::new()
        .text(raw.message.clone())
        .fmt_entities(raw.entities.clone().unwrap_or_default())
        .reply_to(scheduled_reply(&raw))
        .link_preview(matches!(raw.media, Some(tl::enums::MessageMedia::WebPage(_))))
        .schedule_date(schedule_time);
    if let Some(media) = raw.media.as_ref()
        && let Some(input) = scheduled_input_media(media)?
    {
        message = message.media(input);
    }
    handles.client.send_message(peer, message).await?;
    handles
        .client
        .invoke(&tl::functions::messages::DeleteScheduledMessages {
            peer: peer.into(),
            id: vec![id],
        })
        .await?;
    Ok(())
}

/// The message a scheduled message replies to, if any.
fn scheduled_reply(raw: &tl::types::Message) -> Option<i32> {
    match raw.reply_to.as_ref()? {
        tl::enums::MessageReplyHeader::Header(header) => header.reply_to_msg_id,
        _ => None,
    }
}

/// The media of a scheduled message, re-referenced through Telegram's input
/// types so a resend points at the same server-side file without
/// re-uploading. Text and web previews send as plain text (`None`); media
/// that cannot be recreated this way (polls, stories, paid media…) errors
/// out instead of silently losing the content.
fn scheduled_input_media(
    media: &tl::enums::MessageMedia,
) -> Result<Option<tl::enums::InputMedia>, UiError> {
    use tl::enums::{GeoPoint, InputMedia as IM, MessageMedia as MM};
    let geo_point = |point: &GeoPoint| -> Result<tl::enums::InputGeoPoint, UiError> {
        let tl::enums::GeoPoint::Point(point) = point else {
            return Err(unsupported_resend());
        };
        Ok(tl::types::InputGeoPoint {
            lat: point.lat,
            long: point.long,
            accuracy_radius: point.accuracy_radius,
        }
        .into())
    };
    Ok(match media {
        MM::Photo(photo) => {
            let Some(tl::enums::Photo::Photo(photo)) = photo.photo.as_ref() else {
                return Err(unsupported_resend());
            };
            Some(IM::Photo(
                tl::types::InputMediaPhoto {
                    spoiler: false,
                    live_photo: false,
                    id: tl::types::InputPhoto {
                        id: photo.id,
                        access_hash: photo.access_hash,
                        file_reference: photo.file_reference.clone(),
                    }
                    .into(),
                    ttl_seconds: None,
                    video: None,
                }
                .into(),
            ))
        }
        MM::Document(document) => {
            let Some(tl::enums::Document::Document(document)) = document.document.as_ref() else {
                return Err(unsupported_resend());
            };
            Some(IM::Document(tl::types::InputMediaDocument {
                spoiler: false,
                id: tl::types::InputDocument {
                    id: document.id,
                    access_hash: document.access_hash,
                    file_reference: document.file_reference.clone(),
                }
                .into(),
                video_cover: None,
                video_timestamp: None,
                ttl_seconds: None,
                query: None,
            }
            .into()))
        }
        MM::Geo(geo) => Some(IM::GeoPoint(
            tl::types::InputMediaGeoPoint {
                geo_point: geo_point(&geo.geo)?,
            }
            .into(),
        )),
        MM::GeoLive(live) => Some(IM::GeoLive(tl::types::InputMediaGeoLive {
            stopped: false,
            geo_point: geo_point(&live.geo)?,
            heading: live.heading,
            period: Some(live.period),
            proximity_notification_radius: live.proximity_notification_radius,
        }
        .into())),
        MM::Venue(venue) => Some(IM::Venue(tl::types::InputMediaVenue {
            geo_point: geo_point(&venue.geo)?,
            title: venue.title.clone(),
            address: venue.address.clone(),
            provider: venue.provider.clone(),
            venue_id: venue.venue_id.clone(),
            venue_type: venue.venue_type.clone(),
        }
        .into())),
        MM::Contact(contact) => Some(IM::Contact(tl::types::InputMediaContact {
            phone_number: contact.phone_number.clone(),
            first_name: contact.first_name.clone(),
            last_name: contact.last_name.clone(),
            vcard: contact.vcard.clone(),
        }
        .into())),
        MM::Dice(dice) => Some(IM::Dice(tl::types::InputMediaDice {
            emoticon: dice.emoticon.clone(),
        }
        .into())),
        // A web preview is part of the text: it regenerates on resend.
        MM::WebPage(_) | MM::Empty => None,
        _ => return Err(unsupported_resend()),
    })
}

/// The error for scheduled content a resend cannot recreate (polls,
/// stories, paid media…): refusing beats silently dropping it.
fn unsupported_resend() -> UiError {
    UiError::new(
        "SCHEDULED_RESEND_UNSUPPORTED",
        "this scheduled message type cannot be resent",
    )
}

#[cfg(test)]
mod member_count_tests {
    use super::{chat_list_member_count, members_or_listed};
    use grammers_client::tl;

    #[test]
    fn full_chat_count_wins_and_listed_count_fills_the_gap() {
        assert_eq!(members_or_listed(Some(13), Some(12)), Some(13));
        assert_eq!(members_or_listed(None, Some(13)), Some(13));
        assert_eq!(members_or_listed(None, None), None);
        assert_eq!(members_or_listed(None, Some(0)), None);

        let basic_chat = tl::enums::Chat::Chat(tl::types::Chat {
            creator: false,
            left: false,
            deactivated: false,
            call_active: false,
            call_not_empty: false,
            noforwards: false,
            id: 42,
            title: "Basic group".into(),
            photo: tl::enums::ChatPhoto::Empty,
            participants_count: 13,
            date: 0,
            version: 1,
            migrated_to: None,
            admin_rights: None,
            default_banned_rights: None,
        });
        assert_eq!(chat_list_member_count(42, &[basic_chat]), Some(13));
    }
}

#[cfg(test)]
mod scheduled_resend_tests {
    use super::scheduled_input_media;
    use grammers_client::tl;

    #[test]
    fn photo_resend_reuses_the_server_side_file() {
        let media = tl::enums::MessageMedia::Photo(tl::types::MessageMediaPhoto {
            spoiler: false,
            live_photo: false,
            photo: Some(tl::enums::Photo::Photo(tl::types::Photo {
                has_stickers: false,
                id: 7,
                access_hash: 99,
                file_reference: vec![1, 2],
                date: 100,
                sizes: Vec::new(),
                video_sizes: None,
                dc_id: 2,
            })),
            ttl_seconds: None,
            video: None,
        });
        let Some(tl::enums::InputMedia::Photo(input)) = scheduled_input_media(&media).unwrap()
        else {
            panic!("photo should map to an input media photo");
        };
        let tl::enums::InputPhoto::Photo(input) = input.id else {
            panic!("expected a photo reference");
        };
        assert_eq!(
            (input.id, input.access_hash, input.file_reference.as_slice()),
            (7, 99, &[1, 2][..])
        );
    }

    #[test]
    fn location_resend_reuses_the_coordinates() {
        let media = tl::enums::MessageMedia::Geo(tl::types::MessageMediaGeo {
            geo: tl::enums::GeoPoint::Point(tl::types::GeoPoint {
                long: -46.6,
                lat: -23.5,
                access_hash: 1,
                accuracy_radius: None,
            }),
        });
        let Some(tl::enums::InputMedia::GeoPoint(input)) = scheduled_input_media(&media).unwrap()
        else {
            panic!("location should map to an input media geo point");
        };
        let tl::enums::InputGeoPoint::Point(point) = input.geo_point else {
            panic!("expected a geo point reference");
        };
        assert_eq!((point.lat, point.long), (-23.5, -46.6));
    }

    #[test]
    fn web_previews_send_as_text() {
        let media = tl::enums::MessageMedia::WebPage(tl::types::MessageMediaWebPage {
            force_large_media: false,
            force_small_media: false,
            manual: false,
            safe: false,
            webpage: tl::enums::WebPage::Empty(tl::types::WebPageEmpty {
                id: 1,
                url: None,
            }),
        });
        assert!(matches!(scheduled_input_media(&media), Ok(None)));
    }

    #[test]
    fn empty_media_sends_as_text() {
        assert!(matches!(
            scheduled_input_media(&tl::enums::MessageMedia::Empty),
            Ok(None)
        ));
    }

    #[test]
    fn polls_refuse_the_resend_instead_of_losing_content() {
        let media = tl::enums::MessageMedia::Poll(Box::new(tl::types::MessageMediaPoll {
            poll: tl::types::Poll {
                id: 1,
                closed: false,
                public_voters: false,
                multiple_choice: false,
                quiz: false,
                open_answers: false,
                revoting_disabled: false,
                shuffle_answers: false,
                hide_results_until_close: false,
                creator: false,
                subscribers_only: false,
                question: tl::enums::TextWithEntities::Entities(tl::types::TextWithEntities {
                    text: "a".into(),
                    entities: Vec::new(),
                }),
                answers: vec![tl::enums::PollAnswer::Answer(tl::types::PollAnswer {
                    text: tl::enums::TextWithEntities::Entities(tl::types::TextWithEntities {
                        text: "b".into(),
                        entities: Vec::new(),
                    }),
                    option: vec![1],
                    media: None,
                    added_by: None,
                    date: None,
                })],
                close_period: None,
                close_date: None,
                countries_iso2: None,
                hash: 0,
            }
            .into(),
            results: tl::types::PollResults {
                min: false,
                has_unread_votes: false,
                can_view_stats: false,
                results: None,
                total_voters: None,
                recent_voters: None,
                solution: None,
                solution_entities: None,
                solution_media: None,
            }
            .into(),
            attached_media: None,
        }));
        let error = scheduled_input_media(&media).unwrap_err();
        assert_eq!(error.code, "SCHEDULED_RESEND_UNSUPPORTED");
    }
}

/// A scheduled message as a history row, from the raw response of
/// `messages.getScheduledHistory`: regular history APIs never see these, so
/// the shared `message_row` (which needs a client-backed message) does not
/// apply. Only what the scheduled list shows is mapped.
fn scheduled_row(raw: &tl::types::Message, peer_id: i64) -> MessageRow {
    let text = match &raw.media {
        Some(tl::enums::MessageMedia::WebPage(_)) | None => raw.message.clone(),
        Some(_) => String::new(),
    };
    let (kind, file_name) = match &raw.media {
        Some(media) => scheduled_media_details(media),
        None => ("text", String::new()),
    };
    MessageRow {
        id: raw.id,
        peer_id,
        sender_id: raw
            .from_id
            .as_ref()
            .map(|from| dialog_id(PeerId::from(from.clone()))),
        sender_name: String::new(),
        sender_photo: None,
        unread_mention: false,
        media_unread: false,
        sender_rank: String::new(),
        date: i64::from(raw.date),
        text,
        kind: kind.to_owned(),
        sticker_emoji: String::new(),
        special_media: None,
        outgoing: raw.out,
        protected: raw.noforwards,
        expires: raw.ttl_period.is_some(),
        edited: false,
        forward_from: String::new(),
        forward_id: 0,
        send_state: cache::SendState::Sent,
        image_w: 0,
        image_h: 0,
        file_name,
        file_size: 0,
        playable: false,
        duration: 0,
        waveform: Vec::new(),
        track: String::new(),
        grouped_id: raw.grouped_id.map(|id| id.to_string()),
        reactions: Vec::new(),
        reply_to_id: raw
            .reply_to
            .as_ref()
            .and_then(|reply| match reply {
                tl::enums::MessageReplyHeader::Header(header) => header.reply_to_msg_id,
                _ => None,
            }),
        comments: 0,
        views: 0,
        entities: entities(raw.entities.as_deref().unwrap_or_default()),
        web: None,
        buttons: Vec::new(),
        poll: None,
    }
}

/// The row kind and file name of a scheduled message's media, enough for the
/// preview label of the scheduled list.
fn scheduled_media_details(media: &tl::enums::MessageMedia) -> (&'static str, String) {
    use tl::enums::{DocumentAttribute as A, MessageMedia as M};
    match media {
        M::Photo(_) => ("photo", String::new()),
        M::Document(document) => {
            let Some(tl::enums::Document::Document(document)) = document.document.as_ref() else {
                return ("document", String::new());
            };
            let file_name = document
                .attributes
                .iter()
                .find_map(|attribute| match attribute {
                    A::Filename(attribute) => Some(attribute.file_name.clone()),
                    _ => None,
                })
                .unwrap_or_default();
            let kind = document
                .attributes
                .iter()
                .find_map(|attribute| match attribute {
                    A::Animated => Some("gif"),
                    A::Sticker(_) => Some("sticker"),
                    A::Video(_) => Some("video"),
                    A::Audio(audio) => Some(if audio.voice { "voice" } else { "audio" }),
                    _ => None,
                })
                .unwrap_or("document");
            (kind, file_name)
        }
        M::Geo(_) | M::GeoLive(_) | M::Venue(_) => ("location", String::new()),
        M::Contact(_) => ("contact", String::new()),
        M::Poll(_) => ("poll", String::new()),
        M::Dice(_) => ("dice", String::new()),
        _ => ("text", String::new()),
    }
}

/// A visible member of a group and their title, when they have one.
#[derive(Clone, Serialize)]
pub struct GroupMember {
    pub id: i64,
    pub name: String,
    /// Without the `@`; empty when the member has none.
    pub username: String,
    pub rank: String,
    pub administrator: bool,
    pub creator: bool,
    pub is_self: bool,
    pub photo_id: Option<String>,
    pub presence: Presence,
}

async fn members_filtered(
    tg: &Telegram,
    peer_id: i64,
    admins_only: bool,
) -> Result<Vec<GroupMember>, UiError> {
    use grammers_client::peer::Role;
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    // grammers' Participant drops the member tags ("rank" on regular and
    // restricted participants); read them from the raw list.
    let mut tags = std::collections::HashMap::new();
    if !admins_only && peer.id.kind() == PeerKind::Channel {
        let request = tl::functions::channels::GetParticipants {
            channel: (&peer).into(),
            filter: tl::enums::ChannelParticipantsFilter::ChannelParticipantsRecent,
            offset: 0,
            limit: 200,
            hash: 0,
        };
        if let Ok(tl::enums::channels::ChannelParticipants::Participants(list)) =
            handles.client.invoke(&request).await
        {
            for participant in list.participants {
                use tl::enums::ChannelParticipant as P;
                let (user, rank) = match participant {
                    P::Participant(p) => (Some(p.user_id), p.rank),
                    P::ParticipantSelf(p) => (Some(p.user_id), p.rank),
                    P::Banned(p) => match p.peer {
                        tl::enums::Peer::User(user) => (Some(user.user_id), p.rank),
                        _ => (None, None),
                    },
                    _ => (None, None),
                };
                if let (Some(user), Some(rank)) = (user, rank) {
                    tags.insert(user, rank);
                }
            }
        }
    }
    let mut participants = handles.client.iter_participants(peer);
    if admins_only {
        participants = participants
            .filter(tl::enums::ChannelParticipantsFilter::ChannelParticipantsAdmins);
    }
    let mut members = Vec::new();
    for _ in 0..100 {
        let Some(participant) = participants.next().await? else { break };
        let user_id = participant.user.id().bare_id().unwrap_or_default();
        let (rank, administrator, creator) = match &participant.role {
            Role::Creator(role) => (role.rank().map(str::to_owned), true, true),
            Role::Admin(role) => (role.rank().map(str::to_owned), true, false),
            // Restricted members still belong to the group (tdesktop lists
            // them); `Left` ones do not.
            Role::User(_) | Role::Banned(_) => (tags.get(&user_id).cloned(), false, false),
            _ => continue,
        };
        members.push(GroupMember {
            id: dialog_id(participant.user.id()),
            name: participant.user.full_name(),
            username: participant.user.username().unwrap_or_default().to_owned(),
            rank: rank.unwrap_or_default(),
            administrator,
            creator,
            is_self: participant.user.is_self(),
            photo_id: participant.user.photo().map(|photo| photo.photo_id.to_string()),
            presence: presence(participant.user.status()),
        });
    }
    if admins_only {
        members.retain(|member| member.administrator);
    }
    members.sort_by_key(|member| (!member.creator, !member.administrator));
    Ok(members)
}

pub async fn group_members(tg: &Telegram, peer_id: i64) -> Result<Vec<GroupMember>, UiError> {
    members_filtered(tg, peer_id, false).await
}

/// channels.getParticipants(channelParticipantsAdmins); basic groups filter their full list.
pub async fn group_admins(tg: &Telegram, peer_id: i64) -> Result<Vec<GroupMember>, UiError> {
    members_filtered(tg, peer_id, true).await
}

/// Turns notifications for a chat off for good, or back on.
pub async fn set_muted(tg: &Telegram, peer_id: i64, muted: bool) -> Result<(), UiError> {
    set_mute_until(tg, peer_id, if muted { i32::MAX } else { 0 }).await
}

/// Mutes a chat until the supplied Telegram timestamp, or unmutes it at zero.
/// The cache stores only whether notifications are currently muted, not the
/// selected duration.
pub async fn set_mute_until(
    tg: &Telegram,
    peer_id: i64,
    mute_until: i32,
) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let request = tl::functions::account::UpdateNotifySettings {
        peer: tl::types::InputNotifyPeer {
            peer: (&peer).into(),
        }
        .into(),
        settings: tl::types::InputPeerNotifySettings {
            show_previews: None,
            silent: None,
            mute_until: Some(mute_until),
            sound: None,
            stories_muted: None,
            stories_hide_sender: None,
            stories_sound: None,
        }
        .into(),
    };
    handles.client.invoke(&request).await?;
    let muted = i64::from(mute_until) > unix_timestamp();
    with_db(&handles.db, |conn| cache::set_muted(conn, peer_id, muted))?;
    Ok(())
}

/// tdesktop's "Disable sound" / "Enable sound": notifications keep coming,
/// silently, without muting the chat.
pub async fn set_silent(tg: &Telegram, peer_id: i64, silent: bool) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let request = tl::functions::account::UpdateNotifySettings {
        peer: tl::types::InputNotifyPeer {
            peer: (&peer).into(),
        }
        .into(),
        settings: tl::types::InputPeerNotifySettings {
            show_previews: None,
            silent: Some(silent),
            mute_until: None,
            sound: None,
            stories_muted: None,
            stories_hide_sender: None,
            stories_sound: None,
        }
        .into(),
    };
    handles.client.invoke(&request).await?;
    with_db(&handles.db, |conn| cache::set_silent(conn, peer_id, silent))?;
    Ok(())
}

pub async fn send_message(
    tg: &Telegram,
    peer_id: i64,
    text: &str,
    reply_to: Option<i32>,
    schedule_date: Option<i32>,
    send_as_id: Option<i64>,
    silent: bool,
    link_preview: bool,
) -> Result<MessageRow, UiError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(UiError::new("MESSAGE_EMPTY", "message is empty"));
    }
    if text.encode_utf16().count() > MAX_MESSAGE_LEN {
        return Err(UiError::new("MESSAGE_TOO_LONG", "message is too long"));
    }
    if schedule_date.is_some_and(|date| i64::from(date) <= unix_timestamp()) {
        return Err(UiError::new(
            "SCHEDULE_DATE_INVALID",
            "scheduled message time must be in the future",
        ));
    }

    let schedule_time = schedule_date.map(|date| {
        UNIX_EPOCH + Duration::from_secs(u64::try_from(date).expect("future timestamp is positive"))
    });

    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    // **bold**, __italic__, `code`… as typed in Telegram Desktop.
    let (plain, entities) = crate::markup::parse(text);
    let Some(send_as_id) = send_as_id else {
        let message = grammers_client::message::InputMessage::new()
            .text(plain)
            .fmt_entities(entities)
            .reply_to(reply_to)
            .schedule_date(schedule_time)
            .silent(silent)
            .link_preview(link_preview)
            .clear_draft(true);
        let sent = handles.client.send_message(peer, message).await?;
        let mut row = message_row(&sent, peer_id);
        if row.reply_to_id.is_none() {
            row.reply_to_id = reply_to;
        }
        if schedule_date.is_none() {
            with_db(&handles.db, |conn| {
                cache::save_sent_messages(conn, std::slice::from_ref(&row))
            })?;
        }
        return Ok(row);
    };

    let send_as = resolve_send_as(&handles, &peer, send_as_id).await?;
    let entities = resolve_input_mention_entities(&handles.session, entities).await?;
    let random_id = random_message_id()?;
    let updates = handles
        .client
        .invoke(&tl::functions::messages::SendMessage {
            no_webpage: !link_preview,
            silent,
            background: false,
            clear_draft: true,
            noforwards: false,
            update_stickersets_order: false,
            invert_media: false,
            allow_paid_floodskip: false,
            peer: (&peer).into(),
            reply_to: reply_to.map(input_reply_to),
            message: plain.clone(),
            random_id,
            reply_markup: None,
            entities: (!entities.is_empty()).then_some(entities),
            schedule_date,
            schedule_repeat_period: None,
            send_as: Some(send_as),
            quick_reply_shortcut: None,
            effect: None,
            allow_paid_stars: None,
            suggested_post: None,
            rich_message: None,
        })
        .await?;
    let message_id = sent_message_id(updates, random_id)
        .ok_or_else(|| UiError::new("SEND_FAILED", "Telegram did not return the sent message"))?;
    if let Some(date) = schedule_date {
        return Ok(scheduled_message_row(
            message_id,
            peer_id,
            &plain,
            i64::from(date),
            reply_to,
            send_as_id,
        ));
    }
    let sent = handles
        .client
        .get_messages_by_id(peer, &[message_id])
        .await?
        .into_iter()
        .next()
        .flatten()
        .ok_or_else(|| UiError::new("SEND_FAILED", "Telegram did not return the sent message"))?;
    save_sent_message(&handles, peer_id, reply_to, sent)
}

/// Sends a forum message with Telegram's explicit thread root. Replies always
/// carry both the selected reply target and `top_msg_id`, so no caller can
/// accidentally fall through to the forum's main chat.
pub async fn send_topic_message(
    tg: &Telegram,
    peer_id: i64,
    topic_id: i32,
    text: &str,
    reply_to: Option<i32>,
    send_as_id: Option<i64>,
    silent: bool,
    link_preview: bool,
) -> Result<MessageRow, UiError> {
    let text = text.trim();
    if topic_id <= 0 { return Err(UiError::new("FORUM_TOPIC_INVALID", "invalid forum topic")); }
    if text.is_empty() { return Err(UiError::new("MESSAGE_EMPTY", "message is empty")); }
    if text.encode_utf16().count() > MAX_MESSAGE_LEN { return Err(UiError::new("MESSAGE_TOO_LONG", "message is too long")); }
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let send_as = match send_as_id {
        Some(id) => Some(resolve_send_as(&handles, &peer, id).await?),
        None => None,
    };
    let (plain, entities) = crate::markup::parse(text);
    let entities = resolve_input_mention_entities(&handles.session, entities).await?;
    let random_id = random_message_id()?;
    let target = reply_to.unwrap_or(topic_id);
    let updates = handles.client.invoke(&tl::functions::messages::SendMessage {
        no_webpage: !link_preview,
        silent,
        background: false,
        clear_draft: false,
        noforwards: false,
        update_stickersets_order: false,
        invert_media: false,
        allow_paid_floodskip: false,
        peer: (&peer).into(),
        reply_to: Some(topic_reply_header(topic_id, target)),
        message: plain,
        random_id,
        reply_markup: None,
        entities: (!entities.is_empty()).then_some(entities),
        schedule_date: None,
        schedule_repeat_period: None,
        send_as,
        quick_reply_shortcut: None,
        effect: None,
        allow_paid_stars: None,
        suggested_post: None,
        rich_message: None,
    }).await?;
    let message_id = sent_message_id(updates, random_id)
        .ok_or_else(|| UiError::new("SEND_FAILED", "Telegram did not return the sent topic message"))?;
    let sent = handles.client.get_messages_by_id(peer, &[message_id]).await?.into_iter().next().flatten()
        .ok_or_else(|| UiError::new("SEND_FAILED", "Telegram did not return the sent topic message"))?;
    let row = message_row(&sent, peer_id);
    // The thread UI owns this row; caching it as ordinary chat history would
    // leak the reply into the main conversation after reopening the chat.
    let _ = save_topic_draft(tg, peer_id, topic_id, "", None).await;
    Ok(row)
}

/// Saves/clears a cloud draft in one forum topic by setting its thread root.
pub async fn save_topic_draft(
    tg: &Telegram,
    peer_id: i64,
    topic_id: i32,
    text: &str,
    reply_to: Option<i32>,
) -> Result<(), UiError> {
    if topic_id <= 0 { return Err(UiError::new("FORUM_TOPIC_INVALID", "invalid forum topic")); }
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let (plain, entities) = crate::markup::parse(text);
    let entities = resolve_input_mention_entities(&handles.session, entities).await?;
    let target = reply_to.unwrap_or(topic_id);
    let accepted = handles.client.invoke(&tl::functions::messages::SaveDraft {
        no_webpage: false,
        invert_media: false,
        reply_to: Some(topic_reply_header(topic_id, target)),
        peer: (&peer).into(),
        message: plain,
        entities: (!entities.is_empty()).then_some(entities),
        media: None,
        effect: None,
        suggested_post: None,
        rich_message: None,
    }).await?;
    if accepted { Ok(()) } else { Err(UiError::new("DRAFT_SAVE_FAILED", "Telegram did not save the topic draft")) }
}

fn topic_reply_header(topic_id: i32, reply_to: i32) -> tl::enums::InputReplyTo {
    tl::types::InputReplyToMessage {
        reply_to_msg_id: reply_to,
        top_msg_id: Some(topic_id),
        reply_to_peer_id: None,
        quote_text: None,
        quote_entities: None,
        quote_offset: None,
        monoforum_peer_id: None,
        todo_item_id: None,
        poll_option: None,
        quote_rich: None,
    }.into()
}

/// Telegram Desktop's cloud draft: `text` uses the composer's typing markers. Empty clears it.
pub async fn save_draft(
    tg: &Telegram,
    peer_id: i64,
    text: &str,
    reply_to: Option<i32>,
) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let (plain, entities) = crate::markup::parse(text);
    let entities = resolve_input_mention_entities(&handles.session, entities).await?;
    handles.client.invoke(&tl::functions::messages::SaveDraft {
        no_webpage: false,
        invert_media: false,
        reply_to: reply_to.map(input_reply_to),
        peer: (&peer).into(),
        message: plain,
        entities: (!entities.is_empty()).then_some(entities),
        media: None,
        effect: None,
        suggested_post: None,
        rich_message: None,
    })
    .await?;
    Ok(())
}

pub fn cloud_draft(draft: &tl::enums::DraftMessage) -> cache::CloudDraft {
    let tl::enums::DraftMessage::Message(draft) = draft else {
        return cache::CloudDraft::default();
    };
    cache::CloudDraft {
        text: draft.message.clone(),
        entities: draft.entities.as_deref().map(entities).unwrap_or_default(),
        reply_to: match &draft.reply_to {
            Some(tl::enums::InputReplyTo::Message(reply)) => Some(reply.reply_to_msg_id),
            _ => None,
        },
    }
}

/// The regular `Client::send_message` resolves `MentionName` to an
/// `InputMessageEntityMentionName` internally. `send_as` uses a raw TL call,
/// so resolve each mentioned user from the session and do the same conversion.
async fn resolve_input_mention_entities(
    session: &crate::store::session::SqliteSession,
    mut entities: Vec<tl::enums::MessageEntity>,
) -> Result<Vec<tl::enums::MessageEntity>, UiError> {
    use tl::enums::MessageEntity as Entity;

    for entity in &mut entities {
        let Entity::MentionName(mention) = entity else {
            continue;
        };
        let (offset, length, user_id) = (mention.offset, mention.length, mention.user_id);
        let auth = session
            .peer(PeerId::user_unchecked(user_id))
            .await
            .map_err(UiError::internal)?
            .and_then(|peer| peer.auth())
            .unwrap_or_default();
        *entity = input_mention_name_entity(offset, length, user_id, auth.hash());
    }
    Ok(entities)
}

fn input_mention_name_entity(
    offset: i32,
    length: i32,
    user_id: i64,
    access_hash: i64,
) -> tl::enums::MessageEntity {
    tl::types::InputMessageEntityMentionName {
        offset,
        length,
        user_id: tl::enums::InputUser::User(tl::types::InputUser {
            user_id,
            access_hash,
        }),
    }
    .into()
}

/// Sends a regular Telegram poll through `messages.sendMedia` with
/// `inputMediaPoll`, then stores the returned message in the local cache.
pub async fn send_poll(
    tg: &Telegram,
    peer_id: i64,
    question: &str,
    answers: &[String],
    anonymous: bool,
    multiple_choice: bool,
    reply_to: Option<i32>,
    send_as_id: Option<i64>,
    silent: bool,
) -> Result<MessageRow, UiError> {
    let question = question.trim();
    if question.is_empty() {
        return Err(UiError::new("POLL_QUESTION_INVALID", "poll question is empty"));
    }
    if question.chars().count() > MAX_POLL_QUESTION_LEN {
        return Err(UiError::new(
            "POLL_QUESTION_INVALID",
            "poll question exceeds 255 characters",
        ));
    }
    if !(2..=MAX_POLL_ANSWERS).contains(&answers.len()) {
        return Err(UiError::new(
            "POLL_ANSWERS_INVALID",
            "polls require between 2 and 12 answers",
        ));
    }
    let answers = answers
        .iter()
        .map(|answer| answer.trim())
        .collect::<Vec<_>>();
    if answers.iter().any(|answer| answer.is_empty()) {
        return Err(UiError::new("POLL_ANSWER_INVALID", "poll answers cannot be empty"));
    }
    if answers
        .iter()
        .any(|answer| answer.chars().count() > MAX_POLL_ANSWER_LEN)
    {
        return Err(UiError::new(
            "POLL_ANSWER_INVALID",
            "poll answers cannot exceed 100 characters",
        ));
    }
    let mut unique_answers = std::collections::HashSet::new();
    if answers.iter().any(|answer| !unique_answers.insert(*answer)) {
        return Err(UiError::new(
            "POLL_OPTION_DUPLICATE",
            "poll answers must be unique",
        ));
    }

    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let poll = tl::types::Poll {
        id: 0,
        closed: false,
        public_voters: !anonymous,
        multiple_choice,
        quiz: false,
        open_answers: false,
        revoting_disabled: false,
        shuffle_answers: false,
        hide_results_until_close: false,
        creator: false,
        subscribers_only: false,
        question: tl::types::TextWithEntities {
            text: question.to_owned(),
            entities: Vec::new(),
        }
        .into(),
        answers: answers
            .into_iter()
            .map(|answer| {
                tl::types::InputPollAnswer {
                    text: tl::types::TextWithEntities {
                        text: answer.to_owned(),
                        entities: Vec::new(),
                    }
                    .into(),
                    media: None,
                }
                .into()
            })
            .collect(),
        close_period: None,
        close_date: None,
        countries_iso2: None,
        hash: 0,
    };
    let media = tl::types::InputMediaPoll {
        poll: poll.into(),
        correct_answers: None,
        attached_media: None,
        solution: None,
        solution_entities: None,
        solution_media: None,
    };

    if let Some(send_as_id) = send_as_id {
        let send_as = resolve_send_as(&handles, &peer, send_as_id).await?;
        let random_id = random_message_id()?;
        let updates = handles
            .client
            .invoke(&tl::functions::messages::SendMedia {
                silent,
                background: false,
                clear_draft: false,
                noforwards: false,
                update_stickersets_order: false,
                invert_media: false,
                allow_paid_floodskip: false,
                peer: (&peer).into(),
                reply_to: reply_to.map(input_reply_to),
                media: media.into(),
                message: String::new(),
                random_id,
                reply_markup: None,
                entities: None,
                schedule_date: None,
                schedule_repeat_period: None,
                send_as: Some(send_as),
                quick_reply_shortcut: None,
                effect: None,
                allow_paid_stars: None,
                suggested_post: None,
            })
            .await?;
        let message_id = sent_message_id(updates, random_id)
            .ok_or_else(|| UiError::new("SEND_FAILED", "Telegram did not return the sent poll"))?;
        let sent = handles
            .client
            .get_messages_by_id(peer, &[message_id])
            .await?
            .into_iter()
            .next()
            .flatten()
            .ok_or_else(|| UiError::new("SEND_FAILED", "Telegram did not return the sent poll"))?;
        return save_sent_message(&handles, peer_id, reply_to, sent);
    }

    let message = grammers_client::message::InputMessage::new()
        .media(media)
        .reply_to(reply_to)
        .silent(silent);
    let sent = handles.client.send_message(peer, message).await?;
    save_sent_message(&handles, peer_id, reply_to, sent)
}

/// Votes in the poll of `message_id`, picking the answers at the positions
/// in `options` (indexes into `PollData::options`); an empty slice retracts
/// the vote when the poll allows revoting. Telegram refuses votes on closed
/// polls and on polls with `revoting_disabled` after the first vote. Returns
/// the message row with the results as Telegram now reports them.
pub async fn poll_vote(
    tg: &Telegram,
    peer_id: i64,
    message_id: i32,
    options: &[usize],
) -> Result<MessageRow, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let message = handles
        .client
        .get_messages_by_id(peer, &[message_id])
        .await?
        .into_iter()
        .next()
        .flatten()
        .filter(|m| message_belongs_to_peer(dialog_id(m.peer_id()), peer_id))
        .ok_or_else(|| UiError::new("MESSAGE_INVALID", "the poll is not available"))?;
    let Some(grammers_client::media::Media::Poll(poll)) = message.media() else {
        return Err(UiError::new("POLL_INVALID", "the message has no poll"));
    };
    if poll.raw.closed {
        return Err(UiError::new("POLL_CLOSED", "the poll is closed"));
    }
    // The wire answers are opaque bytes; positions index the same answers
    // `media::poll_data` keeps (`PollAnswer::Answer` only).
    let answers = poll
        .raw
        .answers
        .iter()
        .filter_map(|answer| match answer {
            tl::enums::PollAnswer::Answer(answer) => Some(answer.option.clone()),
            tl::enums::PollAnswer::InputPollAnswer(_) => None,
        })
        .collect::<Vec<_>>();
    validate_poll_vote_options(
        options,
        answers.len(),
        poll.raw.multiple_choice,
        poll.raw.revoting_disabled,
    )?;
    let picked = options
        .iter()
        .map(|index| answers[*index].clone())
        .collect::<Vec<_>>();
    handles
        .client
        .invoke(&tl::functions::messages::SendVote {
            peer: (&peer).into(),
            msg_id: message_id,
            options: picked,
        })
        .await?;
    // The vote only returns `updateMessagePoll`; fetch the message again so
    // the row carries the fresh tallies.
    let fresh = handles
        .client
        .get_messages_by_id(peer, &[message_id])
        .await?
        .into_iter()
        .next()
        .flatten()
        .ok_or_else(|| UiError::new("SEND_FAILED", "Telegram did not return the poll"))?;
    Ok(message_row(&fresh, peer_id))
}

fn validate_poll_vote_options(
    options: &[usize],
    answer_count: usize,
    multiple_choice: bool,
    revoting_disabled: bool,
) -> Result<(), UiError> {
    if options.iter().any(|index| *index >= answer_count) {
        return Err(UiError::new(
            "POLL_OPTION_INVALID",
            "poll answer is not available",
        ));
    }
    let unique_options = options.iter().copied().collect::<std::collections::HashSet<_>>();
    if unique_options.len() != options.len() {
        return Err(UiError::new(
            "POLL_OPTION_DUPLICATE",
            "poll answers must be unique",
        ));
    }
    if !multiple_choice && options.len() > 1 {
        return Err(UiError::new(
            "POLL_OPTIONS_INVALID",
            "this poll accepts only one answer",
        ));
    }
    if options.is_empty() && revoting_disabled {
        return Err(UiError::new(
            "POLL_REVOTING_DISABLED",
            "this poll does not allow retracting a vote",
        ));
    }
    Ok(())
}

fn scheduled_message_row(
    id: i32,
    peer_id: i64,
    text: &str,
    date: i64,
    reply_to: Option<i32>,
    sender_id: i64,
) -> MessageRow {
    MessageRow {
        id,
        peer_id,
        sender_id: Some(sender_id),
        sender_name: String::new(),
        sender_photo: None,
        unread_mention: false,
        media_unread: false,
        sender_rank: String::new(),
        date,
        text: text.to_owned(),
        kind: "text".into(),
        sticker_emoji: String::new(),
        special_media: None,
        outgoing: true,
        protected: false,
        expires: false,
        edited: false,
        forward_from: String::new(),
        forward_id: 0,
        send_state: cache::SendState::Sent,
        image_w: 0,
        image_h: 0,
        file_name: String::new(),
        file_size: 0,
        playable: false,
        duration: 0,
        waveform: Vec::new(),
        track: String::new(),
        grouped_id: None,
        reactions: Vec::new(),
        reply_to_id: reply_to,
        comments: 0,
        views: 0,
        entities: Vec::new(),
        web: None,
        buttons: Vec::new(),
        poll: None,
    }
}

pub(crate) fn save_sent_message(
    handles: &Handles,
    peer_id: i64,
    reply_to: Option<i32>,
    sent: Message,
) -> Result<MessageRow, UiError> {
    let mut row = message_row(&sent, peer_id);
    // The short update for a sent message carries no reply header.
    if row.reply_to_id.is_none() {
        row.reply_to_id = reply_to;
    }
    with_db(&handles.db, |conn| {
        cache::save_sent_messages(conn, std::slice::from_ref(&row))
    })?;
    Ok(row)
}

/// Sender identities Telegram permits for one channel or supergroup. Premium-
/// only entries are omitted when the current account is not Premium.
pub async fn send_as_identities(
    tg: &Telegram,
    peer_id: i64,
) -> Result<Vec<SendAsIdentity>, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    send_as_identities_for(&handles, &peer).await
}

async fn send_as_identities_for(
    handles: &Handles,
    peer: &PeerRef,
) -> Result<Vec<SendAsIdentity>, UiError> {
    if peer.id.kind() != PeerKind::Channel {
        return Ok(Vec::new());
    }
    let tl::enums::channels::SendAsPeers::Peers(result) = handles
        .client
        .invoke(&tl::functions::channels::GetSendAs {
            for_paid_reactions: false,
            for_live_stories: false,
            peer: peer.into(),
        })
        .await?;

    handles
        .session
        .cache_peers(
            result
                .users
                .iter()
                .cloned()
                .map(grammers_session::types::PeerInfo::from)
                .chain(
                    result
                        .chats
                        .iter()
                        .cloned()
                        .map(grammers_session::types::PeerInfo::from),
                )
                .collect(),
        )
        .await
        .map_err(UiError::internal)?;

    let current_user_has_premium = result
        .users
        .iter()
        .any(|user| matches!(user, tl::enums::User::User(user) if user.is_self && user.premium));
    let mut identities = Vec::new();
    for allowed in result.peers {
        let tl::enums::SendAsPeer::Peer(allowed) = allowed;
        if allowed.premium_required && !current_user_has_premium {
            continue;
        }
        let (id, title, is_self) = match allowed.peer {
            tl::enums::Peer::User(peer) => {
                let Some(tl::enums::User::User(user)) = result.users.iter().find(
                    |user| matches!(user, tl::enums::User::User(user) if user.id == peer.user_id),
                ) else {
                    continue;
                };
                let Some(id) = PeerId::user(peer.user_id).map(dialog_id) else {
                    continue;
                };
                let title = [
                    user.first_name.as_deref().unwrap_or(""),
                    user.last_name.as_deref().unwrap_or(""),
                ]
                .into_iter()
                .filter(|part| !part.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" ");
                (id, title, user.is_self)
            }
            tl::enums::Peer::Chat(peer) => {
                let Some(tl::enums::Chat::Chat(chat)) = result.chats.iter().find(
                    |chat| matches!(chat, tl::enums::Chat::Chat(chat) if chat.id == peer.chat_id),
                ) else {
                    continue;
                };
                let Some(id) = PeerId::chat(peer.chat_id).map(dialog_id) else {
                    continue;
                };
                (id, chat.title.clone(), false)
            }
            tl::enums::Peer::Channel(peer) => {
                let Some(tl::enums::Chat::Channel(channel)) = result.chats.iter().find(|chat| {
                    matches!(chat, tl::enums::Chat::Channel(channel) if channel.id == peer.channel_id)
                }) else {
                    continue;
                };
                let Some(id) = PeerId::channel(peer.channel_id).map(dialog_id) else {
                    continue;
                };
                (id, channel.title.clone(), false)
            }
        };
        let title = if title.trim().is_empty() && is_self {
            "Sua conta".to_owned()
        } else {
            title
        };
        if !title.trim().is_empty() {
            identities.push(SendAsIdentity { id, title, is_self });
        }
    }
    Ok(identities)
}

pub(crate) async fn resolve_send_as(
    handles: &Handles,
    peer: &PeerRef,
    send_as_id: i64,
) -> Result<tl::enums::InputPeer, UiError> {
    let allowed = send_as_identities_for(handles, peer).await?;
    if !allowed.iter().any(|identity| identity.id == send_as_id) {
        return Err(UiError::new(
            "SEND_AS_INVALID",
            "sender is no longer allowed for this chat",
        ));
    }
    let identity = resolve_peer(handles, send_as_id).await?;
    Ok((&identity).into())
}

pub(crate) fn input_reply_to(reply_to_msg_id: i32) -> tl::enums::InputReplyTo {
    tl::types::InputReplyToMessage {
        reply_to_msg_id,
        top_msg_id: None,
        reply_to_peer_id: None,
        quote_text: None,
        quote_entities: None,
        quote_offset: None,
        monoforum_peer_id: None,
        todo_item_id: None,
        poll_option: None,
        quote_rich: None,
    }
    .into()
}

pub(crate) fn random_message_id() -> Result<i64, UiError> {
    let mut bytes = [0; 8];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| UiError::new("RANDOM_FAILED", "could not generate a message ID"))?;
    Ok(i64::from_le_bytes(bytes))
}

pub(crate) fn sent_message_id(updates: tl::enums::Updates, random_id: i64) -> Option<i32> {
    let updates = match updates {
        tl::enums::Updates::Updates(updates) => updates.updates,
        tl::enums::Updates::Combined(updates) => updates.updates,
        tl::enums::Updates::UpdateShortSentMessage(message) => return Some(message.id),
        _ => return None,
    };
    updates.into_iter().find_map(|update| match update {
        tl::enums::Update::MessageId(message) if message.random_id == random_id => Some(message.id),
        _ => None,
    })
}

pub(crate) fn sent_message_ids(
    updates: tl::enums::Updates,
    random_ids: &[i64],
) -> Vec<i32> {
    let updates = match updates {
        tl::enums::Updates::Updates(updates) => updates.updates,
        tl::enums::Updates::Combined(updates) => updates.updates,
        _ => Vec::new(),
    };
    let message_ids: std::collections::HashMap<i64, i32> = updates
        .into_iter()
        .filter_map(|update| match update {
            tl::enums::Update::MessageId(message) => Some((message.random_id, message.id)),
            _ => None,
        })
        .collect();
    random_ids
        .iter()
        .filter_map(|random_id| message_ids.get(random_id).copied())
        .collect()
}

fn message_belongs_to_peer(actual_peer_id: i64, expected_peer_id: i64) -> bool {
    actual_peer_id == expected_peer_id
}

/// Messages of a chat by ID (for the quotes of replies to messages that
/// are not loaded), each with its row or `None` when it no longer exists.
pub async fn messages_by_id(
    tg: &Telegram,
    peer_id: i64,
    ids: &[i32],
) -> Result<Vec<(i32, Option<MessageRow>)>, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let mut out = Vec::with_capacity(ids.len());
    // Telegram takes up to 100 IDs per request.
    for chunk in ids.chunks(100) {
        let found = handles.client.get_messages_by_id(peer, chunk).await?;
        for (id, message) in chunk.iter().zip(found) {
            // Deleted messages come back as `MessageEmpty` stubs; non-channel
            // IDs are account-wide in Telegram, so drop any message belonging
            // to a different chat instead of misattributing it to `peer_id`.
            let message = message.filter(|m| {
                !matches!(m.raw, tl::enums::Message::Empty(_))
                    && message_belongs_to_peer(dialog_id(m.peer_id()), peer_id)
            });
            out.push((*id, message.map(|m| message_row(&m, peer_id))));
        }
    }
    Ok(out)
}

/// View counters of channel posts (`messages.getMessagesViews`), one entry
/// per requested id in the same order, 0 when Telegram omits the count.
/// `increment: true` counts this account as a viewer of the requested posts,
/// as official clients do for the posts on screen.
pub async fn message_views(
    tg: &Telegram,
    peer_id: i64,
    ids: &[i32],
) -> Result<Vec<(i32, i32)>, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let mut out = Vec::with_capacity(ids.len());
    // Telegram takes up to 100 IDs per request, like `messages_by_id`.
    for chunk in ids.chunks(100) {
        let views = handles
            .client
            .invoke(&tl::functions::messages::GetMessagesViews {
                peer: (&peer).into(),
                id: chunk.to_vec(),
                increment: true,
            })
            .await?;
        let tl::enums::messages::MessageViews::Views(views) = views;
        for (id, entry) in chunk.iter().zip(views.views) {
            let tl::enums::MessageViews::Views(entry) = entry;
            out.push((*id, entry.views.unwrap_or(0)));
        }
    }
    Ok(out)
}

static GHOST_MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// While on, nothing the user merely looks at or types is reported: topics
/// read, voice notes heard, stories viewed, typing. [`mark_read`] still works
/// because the front end also calls it when the user asks to; it must not
/// call it on its own while this is on.
pub fn set_ghost_mode(on: bool) {
    GHOST_MODE.store(on, std::sync::atomic::Ordering::SeqCst);
}

pub(crate) fn ghost_mode() -> bool {
    GHOST_MODE.load(std::sync::atomic::Ordering::SeqCst)
}

/// Tells Telegram the chat was read, as official clients do when it is opened.
pub async fn mark_read(tg: &Telegram, peer_id: i64) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    handles.client.mark_as_read(peer).await?;
    with_db(&handles.db, |conn| cache::clear_unread(conn, peer_id))
}

/// Finds a pending mention and acknowledges only that message.
pub async fn next_mention(tg: &Telegram, peer_id: i64) -> Result<Option<i32>, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let result = handles.client.invoke(&tl::functions::messages::GetUnreadMentions {
        peer: (&peer).into(),
        top_msg_id: None,
        offset_id: 0,
        add_offset: 0,
        limit: 1,
        max_id: 0,
        min_id: 0,
    }).await?;
    let messages = match result {
        tl::enums::messages::Messages::Messages(page) => page.messages,
        tl::enums::messages::Messages::Slice(page) => page.messages,
        tl::enums::messages::Messages::ChannelMessages(page) => page.messages,
        tl::enums::messages::Messages::NotModified(_) => Vec::new(),
    };
    let Some(id) = messages.into_iter().find_map(|message| match message {
        tl::enums::Message::Message(message) => Some(message.id),
        tl::enums::Message::Service(message) => Some(message.id),
        _ => None,
    }) else {
        return Ok(None);
    };
    read_contents(&handles, &peer, vec![id]).await?;
    Ok(Some(id))
}

async fn read_contents(handles: &Handles, peer: &PeerRef, ids: Vec<i32>) -> Result<(), UiError> {
    if peer.id.kind() == PeerKind::Channel {
        handles.client.invoke(&tl::functions::channels::ReadMessageContents {
            channel: peer.into(),
            id: ids,
        }).await?;
    } else {
        handles.client.invoke(&tl::functions::messages::ReadMessageContents { id: ids }).await?;
    }
    Ok(())
}

/// Marks a voice/video note as listened, as tdesktop does when it starts playing.
pub async fn mark_listened(tg: &Telegram, peer_id: i64, id: i32) -> Result<(), UiError> {
    if ghost_mode() {
        return Ok(());
    }
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    read_contents(&handles, &peer, vec![id]).await
}

/// Files are keyed by message, including partial downloads and full photos.
/// Non-channel deletions can arrive without a peer, even after SQLite eviction.
pub(crate) fn purge_deleted_media(
    root: &Path,
    recent: &crate::tg::RecentMessages,
    peer: Option<i64>,
    ids: &[i32],
) {
    let ids: std::collections::HashSet<_> = ids.iter().copied().collect();
    let matches = |p: i64, id: i32| {
        peer.map_or(p > -1_000_000_000_000, |target| target == p) && ids.contains(&id)
    };
    if let Ok(mut cache) = recent.lock() {
        cache.retain(|&(p, id), _| !matches(p, id));
    }
    for dir in ["messages", "files"] {
        let path = root.join(dir);
        if path.is_symlink() { continue; }
        let Ok(entries) = std::fs::read_dir(path) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some((key, _)) = name.to_str().and_then(|n| n.split_once('.')) else { continue };
            let Some((p, id)) = key.trim_end_matches("_full").split_once('_') else { continue };
            if let (Ok(p), Ok(id)) = (p.parse(), id.parse())
                && matches(p, id)
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

#[test]
fn purge_only_deleted_message_files() {
    let root = std::env::temp_dir().join(format!("rg-purge-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let recent = Default::default();
    for dir in ["files", "messages"] {
        let path = root.join(dir);
        std::fs::create_dir(&path).unwrap();
        for file in ["7_5.mp4", "7_5_full.jpg", "7_5.12.1.part", "7_50.jpg", "-1000000000123_5.jpg"] {
            std::fs::write(path.join(file), []).unwrap();
        }
    }
    purge_deleted_media(&root, &recent, None, &[5]);
    for dir in ["files", "messages"] {
        let path = root.join(dir);
        assert_eq!(std::fs::read_dir(&path).unwrap().count(), 2);
        assert!(path.join("7_50.jpg").exists());
        assert!(path.join("-1000000000123_5.jpg").exists());
    }
    purge_deleted_media(&root, &recent, Some(-1000000000123), &[5]);
    assert!(!root.join("messages/-1000000000123_5.jpg").exists());
    std::fs::remove_dir_all(root).unwrap();
}

/// Gives a copy of a message (a forward) the media already downloaded for the
/// original: files are keyed by message, so it would be fetched again. Best
/// effort, as whatever is not linked here still downloads on demand.
pub(crate) fn link_cached_media(root: &Path, from: (i64, i32), to: (i64, i32)) {
    let link = |dir: &str, suffix: &str| {
        let path = |(peer, id): (i64, i32)| root.join(dir).join(format!("{peer}_{id}{suffix}"));
        // Cached files are only ever replaced by a rename, never rewritten.
        let _ = std::fs::hard_link(path(from), path(to));
    };
    for suffix in [".jpg", ".webp", "_full.jpg"] {
        link("messages", suffix);
    }
    if let Some(ext) = cached_message_file(root, from.0, from.1).as_deref().and_then(|path| path.extension()?.to_str()) {
        link("files", &format!(".{ext}"));
    }
}

#[test]
fn a_forward_reuses_the_downloaded_media() {
    let root = std::env::temp_dir().join(format!("rg-link-{}", std::process::id()));
    for file in ["messages/7_5.jpg", "messages/7_5_full.jpg", "files/7_5.mp4", "files/7_6.part"] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, file).unwrap();
    }
    link_cached_media(&root, (7, 5), (-9, 80));
    link_cached_media(&root, (7, 6), (-9, 81));
    assert_eq!(cached_message_file(&root, -9, 80), Some(root.join("files/-9_80.mp4")));
    assert!(photo_full_path(&root, -9, 80).is_file());
    assert!(!root.join("files/-9_81.part").exists(), "half a download is not reused");
    // Deleting the original leaves the forward's media alone.
    purge_deleted_media(&root, &Default::default(), Some(7), &[5]);
    assert_eq!(std::fs::read(root.join("messages/-9_80.jpg")).unwrap(), b"messages/7_5.jpg");
    std::fs::remove_dir_all(root).unwrap();
}

/// Stashes a fetched message so thumbnail downloads skip the per-image
/// refetch; the file reference stays valid long enough for the visible page.
pub(crate) fn remember_message(tg: &Telegram, peer_id: i64, message: &Message) {
    let mut cache = tg.recent_messages.lock().expect("recent messages");
    if cache.len() > 1000 {
        cache.clear();
    }
    cache.insert((peer_id, message.id()), (std::time::Instant::now(), message.clone()));
}

/// Path of the picture for a message (photo thumbnail, sticker or preview
/// frame), downloading it on first use.
pub async fn message_image(tg: &Telegram, peer_id: i64, message_id: i32) -> Result<String, UiError> {
    let dir = tg.cache_dir.join("messages");
    // The format is only known once the message is fetched, so look for both.
    for ext in ["jpg", "webp"] {
        let path = dir.join(format!("{peer_id}_{message_id}.{ext}"));
        if path.is_file() {
            return Ok(path_string(path));
        }
    }

    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let _permit = tg.downloads.acquire().await.map_err(UiError::internal)?;
    // The recent-messages cache usually holds the page just loaded, saving a
    // refetch per image; a stale entry (dead file reference) falls back to it.
    let cached = tg.recent_messages.lock().expect("recent messages").get(&(peer_id, message_id)).filter(|(seen, _)| seen.elapsed() < std::time::Duration::from_secs(1800)).map(|(_, message)| message.clone());
    let message = if let Some(message) = cached
        && media::describe(&message).image.is_some()
    {
        message
    } else {
        // Refetching the message also yields a fresh file reference.
        let message = handles
            .client
            .get_messages_by_id(peer, &[message_id])
            .await?
            .into_iter()
            .next()
            .flatten()
            .filter(|m| message_belongs_to_peer(dialog_id(m.peer_id()), peer_id))
            .ok_or_else(no_picture)?;
        remember_message(tg, peer_id, &message);
        message
    };
    let source = media::describe(&message).image.ok_or_else(no_picture)?;
    let path = dir.join(format!("{peer_id}_{message_id}.{}", source.ext));
    if media::fetch(&handles.client, &source, &path).await.is_ok() {
        return Ok(path_string(path));
    }
    // A cached file reference may have gone stale: refetch and try once more.
    let message = handles
        .client
        .get_messages_by_id(peer, &[message_id])
        .await?
        .into_iter()
        .next()
        .flatten()
        .filter(|m| message_belongs_to_peer(dialog_id(m.peer_id()), peer_id))
        .ok_or_else(no_picture)?;
    remember_message(tg, peer_id, &message);
    let source = media::describe(&message).image.ok_or_else(no_picture)?;
    media::fetch(&handles.client, &source, &path).await?;
    Ok(path_string(path))
}

/// Where the full-size photo of a message is cached: beside the thumbnail,
/// under a `_full` suffix. The file only exists once complete.
pub fn photo_full_path(cache_dir: &Path, peer_id: i64, message_id: i32) -> PathBuf {
    cache_dir.join("messages").join(format!("{peer_id}_{message_id}_full.jpg"))
}

/// Path of the full-size photo of a message, downloading it on first use.
///
/// `prefetch` is `None` for a photo the user opened, which does not wait
/// behind queued downloads. A background fetch passes its size limit in bytes
/// and takes its turn like any thumbnail.
pub async fn message_photo_full(
    tg: &Telegram,
    peer_id: i64,
    message_id: i32,
    prefetch: Option<u64>,
) -> Result<String, UiError> {
    let path = photo_full_path(&tg.cache_dir, peer_id, message_id);
    if path.is_file() {
        return Ok(path_string(path));
    }
    // Before the lock: a queued prefetch must not hold up a click on its photo.
    let _permit = match prefetch {
        Some(_) => Some(tg.downloads.acquire().await.map_err(UiError::internal)?),
        None => None,
    };
    // A click during the prefetch of the same photo waits for that download.
    static PHOTO_LOCKS: [tokio::sync::Mutex<()>; 64] =
        [const { tokio::sync::Mutex::const_new(()) }; 64];
    let key = (peer_id.rotate_left(17) ^ i64::from(message_id)) as usize;
    let _lock = PHOTO_LOCKS[key % PHOTO_LOCKS.len()].lock().await;
    if path.is_file() {
        return Ok(path_string(path));
    }

    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    // As in `message_image`: the page just loaded saves a refetch per photo.
    let mut cached = tg
        .recent_messages
        .lock()
        .expect("recent messages")
        .get(&(peer_id, message_id))
        .filter(|(seen, _)| seen.elapsed() < std::time::Duration::from_secs(1800))
        .map(|(_, message)| message.clone())
        .filter(|message| media::full_photo(message).is_some());
    loop {
        let refetched = cached.is_none();
        let message = match cached.take() {
            Some(message) => message,
            None => handles
                .client
                .get_messages_by_id(peer, &[message_id])
                .await?
                .into_iter()
                .next()
                .flatten()
                .filter(|m| message_belongs_to_peer(dialog_id(m.peer_id()), peer_id))
                .ok_or_else(no_picture)?,
        };
        let source = media::full_photo(&message).ok_or_else(no_picture)?;
        if prefetch.is_some_and(|limit| media::full_photo_bytes(&message) > limit) {
            return Err(UiError::new("MEDIA_TOO_BIG", "over the automatic download limit"));
        }
        match media::fetch(&handles.client, &source, &path).await {
            Ok(()) => return Ok(path_string(path)),
            // A stale file reference deserves a refetch; a flood wait does not.
            Err(error) if refetched || error.wait_seconds.is_some() => return Err(error),
            Err(_) => {}
        }
    }
}

/// Path of a story's photo, downloading it on first use.
pub async fn story_photo(tg: &Telegram, peer_id: i64, story_id: i32) -> Result<String, UiError> {
    let dir = tg.cache_dir.join("stories");
    let path = dir.join(format!("{peer_id}_{story_id}.jpg"));
    if path.is_file() {
        return Ok(path_string(path));
    }
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let answer = handles
        .client
        .invoke(&tl::functions::stories::GetStoriesById {
            peer: (&peer).into(),
            id: vec![story_id],
        })
        .await?;
    let tl::enums::stories::Stories::Stories(stories) = answer;
    let media = stories
        .stories
        .iter()
        .find_map(|item| match item {
            tl::enums::StoryItem::Item(item) if item.id == story_id => Some(&item.media),
            _ => None,
        })
        .ok_or_else(no_picture)?;
    let photo = match media {
        tl::enums::MessageMedia::Photo(wrapped) => match &wrapped.photo {
            Some(tl::enums::Photo::Photo(photo)) => photo,
            _ => return Err(no_picture()),
        },
        _ => return Err(no_picture()),
    };
    let (thumb_size, width, height) = photo
        .sizes
        .iter()
        .filter_map(|size| match size {
            tl::enums::PhotoSize::Size(size) => Some((size.r#type.clone(), size.w, size.h)),
            _ => None,
        })
        .last()
        .ok_or_else(no_picture)?;
    let source = crate::media::ImageSource {
        location: tl::types::InputPhotoFileLocation {
            id: photo.id,
            access_hash: photo.access_hash,
            file_reference: photo.file_reference.clone(),
            thumb_size,
        }
        .into(),
        dc_id: Some(photo.dc_id),
        width,
        height,
        ext: "jpg",
    };
    let _permit = tg.downloads.acquire().await.map_err(UiError::internal)?;
    std::fs::create_dir_all(dir).map_err(UiError::internal)?;
    crate::media::fetch(&handles.client, &source, &path).await?;
    Ok(path_string(path))
}

/// Path of a chat's profile photo, downloading it on first use. A new photo
/// has a new ID and therefore a new file.
pub async fn avatar(tg: &Telegram, peer_id: i64, photo_id: &str) -> Result<String, UiError> {
    let photo: i64 = photo_id.parse().map_err(|_| no_picture())?;
    let path = tg
        .cache_dir
        .join("avatars")
        .join(format!("{peer_id}_{photo}.jpg"));
    if path.is_file() {
        return Ok(path_string(path));
    }

    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let _permit = tg.downloads.acquire().await.map_err(UiError::internal)?;
    media::fetch(&handles.client, &media::avatar(peer, photo), &path).await?;
    Ok(path_string(path))
}

/// Path of a custom emoji's picture, downloading it on first use.
pub async fn custom_emoji(tg: &Telegram, id: &str) -> Result<String, UiError> {
    let document_id: i64 = id.parse().map_err(|_| no_picture())?;
    let path = tg.cache_dir.join("emoji").join(format!("{document_id}.webp"));
    if path.is_file() {
        return Ok(path_string(path));
    }

    let handles = tg.handles().await?;
    let _permit = tg.downloads.acquire().await.map_err(UiError::internal)?;
    let documents = handles
        .client
        .invoke(&tl::functions::messages::GetCustomEmojiDocuments {
            document_id: vec![document_id],
        })
        .await?;
    let source = documents
        .iter()
        .find_map(|document| match document {
            tl::enums::Document::Document(document) => media::custom_emoji(document),
            tl::enums::Document::Empty(_) => None,
        })
        .ok_or_else(no_picture)?;
    media::fetch(&handles.client, &source, &path).await?;
    Ok(path_string(path))
}

/// Path of the full file behind a custom emoji — the animated (Lottie)
/// `.tgs` when the emoji moves, the `.webp` itself when it is still —
/// downloading it on first use.
pub async fn custom_emoji_file(tg: &Telegram, document_id: i64) -> Result<String, UiError> {
    let path_of = |ext: &str| tg.cache_dir.join("emoji").join(format!("{document_id}.{ext}"));
    if let Some(path) = ["tgs", "webm", "webp"].into_iter().map(path_of).find(|path| path.is_file()) {
        return Ok(path_string(path));
    }

    let handles = tg.handles().await?;
    let _permit = tg.downloads.acquire().await.map_err(UiError::internal)?;
    let documents = handles
        .client
        .invoke(&tl::functions::messages::GetCustomEmojiDocuments {
            document_id: vec![document_id],
        })
        .await?;
    let document = documents
        .iter()
        .find_map(|document| match document {
            tl::enums::Document::Document(document) => Some(document),
            tl::enums::Document::Empty(_) => None,
        })
        .ok_or_else(no_picture)?;
    let source = if matches!(document.mime_type.as_str(), "application/x-tgsticker" | "video/webm") {
        // The animation is the document itself; a thumbnail would only be
        // its preview frame.
        media::ImageSource {
            location: tl::types::InputDocumentFileLocation {
                id: document.id,
                access_hash: document.access_hash,
                file_reference: document.file_reference.clone(),
                thumb_size: String::new(),
            }
            .into(),
            dc_id: Some(document.dc_id),
            width: 100,
            height: 100,
            ext: if document.mime_type == "video/webm" { "webm" } else { "tgs" },
        }
    } else {
        media::custom_emoji(document).ok_or_else(no_picture)?
    };
    let path = path_of(source.ext);
    media::fetch(&handles.client, &source, &path).await?;
    Ok(path_string(path))
}

/// Path of the full file behind a message (video, audio, original photo),
/// downloading it on first use.
/// Downloads the full file behind a message into the cache, reporting the
/// bytes received so far through `progress`.
pub async fn message_file(
    tg: &Telegram,
    peer_id: i64,
    message_id: i32,
    progress: impl Fn(u64),
) -> Result<String, UiError> {
    let dir = tg.cache_dir.join("files");
    // Inline playback and the viewer can request the same original.
    static FILE_LOCKS: [tokio::sync::Mutex<()>; 64] =
        [const { tokio::sync::Mutex::const_new(()) }; 64];
    let key = (peer_id.rotate_left(17) ^ i64::from(message_id)) as usize;
    let _lock = FILE_LOCKS[key % FILE_LOCKS.len()].lock().await;
    if let Some(path) = cached_message_file(&tg.cache_dir, peer_id, message_id) {
        return Ok(path_string(path));
    }

    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let message = handles
        .client
        .get_messages_by_id(peer, &[message_id])
        .await?
        .into_iter()
        .next()
        .flatten()
        .filter(|m| message_belongs_to_peer(dialog_id(m.peer_id()), peer_id))
        .ok_or_else(no_picture)?;
    let ext = media::describe(&message).file_ext.ok_or_else(no_picture)?;
    let media = media::media_of(&message).ok_or_else(no_picture)?;

    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{peer_id}_{message_id}.{ext}"));
    // Download under another name so an interrupted file is never played.
    let partial = path.with_extension("part");
    let mut guard = RemoveOnDrop(Some(partial.clone()));
    download_to(&handles, &media, &partial, progress).await?;
    std::fs::rename(&partial, &path)?;
    guard.0 = None;
    trim_cache(&dir, FILE_CACHE_LIMIT, &path);
    Ok(path_string(path))
}

/// Finds a complete message file already present in the local cache without
/// contacting Telegram. `cache_dir` is the root passed to [`Telegram::new`].
pub fn cached_message_file(cache_dir: &Path, peer_id: i64, message_id: i32) -> Option<PathBuf> {
    [
        "mp4", "webm", "ogg", "mp3", "m4a", "wav", "jpg", "png", "webp", "gif", "tgs",
    ]
        .into_iter()
        .map(|ext| {
            cache_dir
                .join("files")
                .join(format!("{peer_id}_{message_id}.{ext}"))
        })
        .find(|path| path.is_file())
}

/// The discussion group of a channel post: the chat and the message in it
/// that holds the comments to `message_id`.
pub async fn discussion(tg: &Telegram, peer_id: i64, message_id: i32) -> Result<(i64, i32), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let tl::enums::messages::DiscussionMessage::Message(discussion) = handles
        .client
        .invoke(&tl::functions::messages::GetDiscussionMessage { peer: peer.into(), msg_id: message_id })
        .await?;
    // The first message is the automatic forward of the post that starts the
    // thread; its chat is the discussion group.
    let Some(tl::enums::Message::Message(raw)) = discussion.messages.into_iter().next() else {
        return Err(UiError::new("NO_DISCUSSION", "the post has no discussion group"));
    };
    Ok((dialog_id(PeerId::from(raw.peer_id)), raw.id))
}

/// Videos and audio kept for replay; beyond this the oldest go first.
const FILE_CACHE_LIMIT: u64 = 500 * 1024 * 1024;
/// Deletes the least recently written files in `dir` until it holds at most
/// `limit` bytes. `keep` (the file just fetched) is never deleted.
fn trim_cache(dir: &std::path::Path, limit: u64, keep: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            let path = entry.path();
            if !meta.is_file() || path.extension().is_some_and(|ext| ext == "part") {
                return None;
            }
            Some((meta.modified().ok()?, meta.len(), path))
        })
        .collect();
    let mut total: u64 = files.iter().map(|(_, len, _)| len).sum();
    files.sort_by_key(|(modified, _, _)| *modified);
    for (_, len, path) in files {
        if total <= limit {
            break;
        }
        if path != keep && std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

/// Downloads `media` to `path`, several 512 KB chunks at a time (as
/// official clients do: one request after another is slow on a far data
/// centre), reporting the bytes received so far. Memory stays at a few chunks.
async fn download_to(
    handles: &Handles,
    media: &grammers_client::media::Media,
    path: &std::path::Path,
    progress: impl Fn(u64),
) -> Result<(), UiError> {
    use std::io::{Seek, SeekFrom, Write};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};

    /// grammers' chunk size for `iter_download`.
    const CHUNK: u64 = 512 * 1024;

    let file = std::fs::File::create(path)?;
    let Some(size) = media.size().map(|size| size as u64).filter(|size| *size > CHUNK) else {
        // Small or of unknown size: one request after another is fine.
        let mut file = std::io::BufWriter::new(file);
        let mut download = handles.client.iter_download(media);
        let mut done = 0;
        while let Some(chunk) = download.next().await? {
            file.write_all(&chunk)?;
            done += chunk.len() as u64;
            progress(done);
        }
        file.flush()?;
        return Ok(());
    };

    file.set_len(size)?;
    let file = Mutex::new(file);
    let parts = size.div_ceil(CHUNK) as i32;
    let next = AtomicI32::new(0);
    let done = AtomicU64::new(0);

    // Each worker takes the next chunk index and fetches just that chunk.
    // A fresh iterator per chunk lets grammers handle data-centre moves and
    // authorization there, as it does for whole files.
    let worker = || async {
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= parts {
                return Ok::<(), UiError>(());
            }
            let chunk = handles
                .client
                .iter_download(media)
                .skip_chunks(index)
                .next()
                .await?
                .unwrap_or_default();
            {
                let mut file = file.lock().map_err(|_| UiError::new("STORAGE", "file lock"))?;
                file.seek(SeekFrom::Start(u64::from(index as u32) * CHUNK))?;
                file.write_all(&chunk)?;
            }
            let total = done.fetch_add(chunk.len() as u64, Ordering::Relaxed) + chunk.len() as u64;
            progress(total);
        }
    };
    tokio::try_join!(worker(), worker(), worker(), worker())?;
    Ok(())
}

/// Downloads the attachment of a message into `dir` under its own name (made
/// unique) and returns the full path, reporting the bytes received so far
/// through `progress`. `name` overrides the file name ("Сохранить как…").
/// Self-destructing media is refused, as official clients do. The file is
/// written as `*.oxipart` and renamed when complete; when the download fails
/// or its task is dropped (cancelled), the partial file is removed.
pub async fn save_file(
    tg: &Telegram,
    peer_id: i64,
    message_id: i32,
    dir: PathBuf,
    name: Option<String>,
    progress: impl Fn(u64),
) -> Result<String, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let message = handles
        .client
        .get_messages_by_id(peer, &[message_id])
        .await?
        .into_iter()
        .next()
        .flatten()
        .ok_or_else(no_file)?;
    if is_protected(&message) {
        return Err(UiError::new("PROTECTED_CONTENT", "Protected media cannot be saved"));
    }
    let media = media::media_of(&message).ok_or_else(no_file)?;
    if media::is_ephemeral(&media) {
        return Err(UiError::new(
            "MEDIA_EPHEMERAL",
            "self-destructing media cannot be saved",
        ));
    }
    let info = media::describe(&message);
    // A name from the save dialog is used as is (the dialog already asked
    // about replacing a file); the default one is made unique.
    let chosen = name.is_some();
    let name = file_name(name.as_deref().unwrap_or(&info.file_name), info.kind, info.file_ext, message_id);

    std::fs::create_dir_all(&dir)?;
    let path = if chosen { dir.join(&name) } else { unique_path(&dir, &name) };
    let partial = path.with_extension(format!(
        "{}oxipart",
        path.extension()
            .map(|ext| format!("{}.", ext.to_string_lossy()))
            .unwrap_or_default()
    ));
    let guard = RemoveOnDrop(Some(partial.clone()));
    download_to(&handles, &media, &partial, progress).await?;
    if path.exists() {
        std::fs::remove_file(&path)?;
    }
    std::fs::rename(&partial, &path)?;
    std::mem::forget(guard);
    Ok(path_string(path))
}

/// Removes a partial download when the download stops before the end.
struct RemoveOnDrop(Option<PathBuf>);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// A safe file name: the sender's name with characters Windows refuses
/// replaced, or a made-up one from the message ID.
fn file_name(original: &str, kind: &str, ext: Option<&str>, message_id: i32) -> String {
    let cleaned: String = original
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').to_owned();
    if !cleaned.is_empty() {
        return cleaned;
    }
    let base = match kind {
        "photo" => "photo",
        "video" | "gif" | "round" => "video",
        "voice" => "voice",
        "audio" => "audio",
        _ => "file",
    };
    format!("{base}_{message_id}.{}", ext.unwrap_or("bin"))
}

/// `name`, or `name (1)`, `name (2)`… if a file of that name already exists.
fn unique_path(dir: &std::path::Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    (1..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|path| !path.exists())
        .expect("some name is free")
}

fn no_file() -> UiError {
    UiError::new("MEDIA_EMPTY", "the file is not available")
}

/// What the profile panel shows about a chat.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerInfo {
    pub id: i64,
    pub kind: String,
    /// Megagroups use Telegram's channel transport but have a member list.
    #[serde(default)]
    pub is_group: bool,
    pub title: String,
    pub photo_id: Option<String>,
    pub username: Option<String>,
    pub phone: Option<String>,
    pub about: String,
    pub members: Option<i32>,
    /// Members online now (supergroups and channels).
    pub online: Option<i32>,
    /// "13.11" or "13.11.1990".
    pub birthday: Option<String>,
    /// Groups shared with this user.
    pub common_chats: Option<i32>,
    /// The chat's invite link, when the user may see it.
    pub invite_link: Option<String>,
    pub muted: bool,
    pub can_manage: bool,
    /// Whether Telegram's cached rights allow the current account to pin
    /// messages. None means the peer type did not expose enough data.
    #[serde(default)]
    pub can_pin_messages: Option<bool>,
    /// Whether the account may delete other members' messages here (creator,
    /// or admin with `delete_messages`). None for private chats.
    #[serde(default)]
    pub can_delete_messages: Option<bool>,
    /// Whether the account may edit the chat's name and description (creator,
    /// or admin with `change_info`; any admin of a basic group). None for users.
    #[serde(default)]
    pub can_change_info: Option<bool>,
    /// Whether the account may ban members (creator, or admin with
    /// `ban_users`). None for private chats.
    #[serde(default)]
    pub can_ban_users: Option<bool>,
    /// Slow mode interval; None when off or the account is exempt (admin/creator).
    #[serde(default)]
    pub slowmode_seconds: Option<i32>,
    /// Unix time when the next message may be sent (Telegram's ChannelFull).
    #[serde(default)]
    pub slowmode_next_send_date: Option<i32>,
    pub verified: bool,
    #[serde(default)]
    pub blocked: bool,
    /// For bots: whether it may be added to groups (`!bot_nochats`). None
    /// for anything that is not a bot.
    #[serde(default)]
    pub bot_can_join_groups: Option<bool>,
    /// Shared media, files and links in the chat, non-zero counts only.
    pub media: Vec<MediaCount>,
}

#[derive(Clone, Serialize)]
pub struct MediaCount {
    pub kind: &'static str,
    pub count: i32,
}

/// The shared-media sections of a profile, in Telegram's order.
const MEDIA_FILTERS: [(&str, tl::enums::MessagesFilter); 8] = [
    ("photo", tl::enums::MessagesFilter::InputMessagesFilterPhotos),
    ("video", tl::enums::MessagesFilter::InputMessagesFilterVideo),
    ("file", tl::enums::MessagesFilter::InputMessagesFilterDocument),
    ("audio", tl::enums::MessagesFilter::InputMessagesFilterMusic),
    ("link", tl::enums::MessagesFilter::InputMessagesFilterUrl),
    ("poll", tl::enums::MessagesFilter::InputMessagesFilterPoll),
    // tdesktop's "voice messages" counts voice and round video notes together.
    ("voice", tl::enums::MessagesFilter::InputMessagesFilterRoundVoice),
    ("gif", tl::enums::MessagesFilter::InputMessagesFilterGif),
];

fn is_muted(settings: &tl::enums::PeerNotifySettings) -> bool {
    let tl::enums::PeerNotifySettings::Settings(settings) = settings;
    settings
        .mute_until
        .is_some_and(|until| i64::from(until) > unix_timestamp())
}

fn is_silent(settings: &tl::enums::PeerNotifySettings) -> bool {
    let tl::enums::PeerNotifySettings::Settings(settings) = settings;
    settings.silent.unwrap_or(false)
}

fn unix_timestamp() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

fn invite_link(invite: Option<tl::enums::ExportedChatInvite>) -> Option<String> {
    match invite? {
        tl::enums::ExportedChatInvite::ChatInviteExported(invite) => Some(invite.link),
        _ => None,
    }
}

/// Commands advertised by a bot in a private conversation.
/// Commands for a bot chat, or for every bot in a group/supergroup (tdesktop
/// shows its `/` button whenever the peer has any).
pub async fn bot_commands(tg: &Telegram, peer_id: i64) -> Result<Vec<(String, String)>, UiError> {
    use tl::enums::ChatFull;
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let infos: Vec<tl::enums::BotInfo> = match peer.id.kind() {
        PeerKind::User => {
            let tl::enums::users::UserFull::Full(full) = handles.client.invoke(
                &tl::functions::users::GetFullUser { id: (&peer).into() },
            ).await?;
            let tl::enums::UserFull::Full(user) = full.full_user;
            user.bot_info.into_iter().collect()
        }
        PeerKind::Chat => {
            let tl::enums::messages::ChatFull::Full(full) = handles.client.invoke(
                &tl::functions::messages::GetFullChat { chat_id: peer.id.bare_id().unwrap_or_default() },
            ).await?;
            match full.full_chat {
                ChatFull::Full(chat) => chat.bot_info.unwrap_or_default(),
                ChatFull::ChannelFull(channel) => channel.bot_info,
                _ => Vec::new(),
            }
        }
        PeerKind::Channel => {
            let tl::enums::messages::ChatFull::Full(full) = handles.client.invoke(
                &tl::functions::channels::GetFullChannel { channel: (&peer).into() },
            ).await?;
            match full.full_chat {
                ChatFull::Full(chat) => chat.bot_info.unwrap_or_default(),
                ChatFull::ChannelFull(channel) => channel.bot_info,
                _ => Vec::new(),
            }
        }
    };
    let mut commands = Vec::new();
    for tl::enums::BotInfo::Info(info) in infos {
        for tl::enums::BotCommand::Command(command) in info.commands.unwrap_or_default() {
            let entry = (format!("/{}", command.command), command.description);
            if !commands.contains(&entry) {
                commands.push(entry);
            }
        }
    }
    Ok(commands)
}

pub async fn peer_info(tg: &Telegram, peer_id: i64) -> Result<PeerInfo, UiError> {
    peer_info_impl(tg, peer_id, false).await
}

/// Desktop-parity profile details. Group online counts come from the visible
/// participant list rather than Telegram's approximate `getOnlines` counter.
pub async fn desktop_peer_info(tg: &Telegram, peer_id: i64) -> Result<PeerInfo, UiError> {
    peer_info_impl(tg, peer_id, true).await
}

async fn peer_info_impl(
    tg: &Telegram,
    peer_id: i64,
    desktop_presence: bool,
) -> Result<PeerInfo, UiError> {
    let handles = tg.handles().await?;
    let peer_ref = resolve_peer(&handles, peer_id).await?;
    let peer = handles.client.resolve_peer(peer_ref).await?;
    let mut summary = peer_summary(Some(&peer));
    let phone = match &peer {
        Peer::User(user) => user.phone().map(str::to_owned),
        _ => None,
    };
    // As "Saved Messages" the own account has no name or photo; the profile
    // view needs both.
    if let Peer::User(user) = &peer {
        if user.is_self() {
            summary.title = display_name(&peer);
            summary.photo_id = user.photo().map(|photo| photo.photo_id.to_string());
        }
    }

    use tl::enums::ChatFull;
    let mut extra = Extra::default();
    let (about, members) = match peer_ref.id.kind() {
        PeerKind::User => {
            let request = tl::functions::users::GetFullUser {
                id: (&peer_ref).into(),
            };
            let tl::enums::users::UserFull::Full(full) = handles.client.invoke(&request).await?;
            let tl::enums::UserFull::Full(user) = full.full_user;
            extra.muted = is_muted(&user.notify_settings);
            extra.blocked = user.blocked;
            extra.common_chats = (user.common_chats_count > 0).then_some(user.common_chats_count);
            extra.birthday = user.birthday.map(|tl::enums::Birthday::Birthday(day)| match day.year {
                Some(year) => format!("{:02}.{:02}.{year}", day.day, day.month),
                None => format!("{:02}.{:02}", day.day, day.month),
            });
            // tdesktop's bot profile falls back to the bot's description
            // ("What can this bot do?") when the short about is empty.
            let about = user.about.filter(|about| !about.trim().is_empty()).or_else(|| {
                user.bot_info.and_then(|tl::enums::BotInfo::Info(info)| info.description)
            });
            (about.unwrap_or_default(), None)
        }
        PeerKind::Chat => {
            let chat_id = peer_ref.id.bare_id().unwrap_or_default();
            let request = tl::functions::messages::GetFullChat { chat_id };
            let tl::enums::messages::ChatFull::Full(full) = handles.client.invoke(&request).await?;
            let reply_members = chat_list_member_count(chat_id, &full.chats);
            match full.full_chat {
                ChatFull::Full(chat) => {
                    extra.muted = is_muted(&chat.notify_settings);
                    extra.invite_link = invite_link(chat.exported_invite);
                    let members = match chat.participants {
                        tl::enums::ChatParticipants::Participants(list) => {
                            Some(list.participants.len() as i32)
                        }
                        _ => None,
                    };
                    (chat.about, members_or_listed(members, reply_members))
                }
                ChatFull::ChannelFull(channel) => {
                    (channel.about, members_or_listed(channel.participants_count, reply_members))
                }
                _ => (String::new(), reply_members),
            }
        }
        PeerKind::Channel => {
            let bare_id = peer_ref.id.bare_id().unwrap_or_default();
            let request = tl::functions::channels::GetFullChannel {
                channel: (&peer_ref).into(),
            };
            let tl::enums::messages::ChatFull::Full(full) = handles.client.invoke(&request).await?;
            let reply_members = chat_list_member_count(bare_id, &full.chats);
            match full.full_chat {
                ChatFull::ChannelFull(channel) => {
                    extra.muted = is_muted(&channel.notify_settings);
                    extra.invite_link = invite_link(channel.exported_invite);
                    extra.slowmode_seconds = channel.slowmode_seconds;
                    extra.slowmode_next_send_date = channel.slowmode_next_send_date;
                    (channel.about, members_or_listed(channel.participants_count, reply_members))
                }
                ChatFull::Full(chat) => (chat.about, reply_members),
                _ => (String::new(), reply_members),
            }
        }
    };

    // The full-chat reply can omit the count (forbidden participant list,
    // missing participants_count); the dialog's own chat object still has it.
    let members = members_or_listed(members, listed_member_count(&peer));

    if peer_ref.id.kind() != PeerKind::User {
        if !desktop_presence {
            extra.online = onlines(&handles, &peer_ref).await;
        }
    }

    // Counters are a nicety: a failure leaves the sections out.
    let counters = tl::functions::messages::GetSearchCounters {
        peer: (&peer_ref).into(),
        saved_peer_id: None,
        top_msg_id: None,
        filters: MEDIA_FILTERS.iter().map(|(_, filter)| filter.clone()).collect(),
    };
    let media = match handles.client.invoke(&counters).await {
        Ok(found) => MEDIA_FILTERS
            .iter()
            .zip(found)
            .filter_map(|((kind, _), tl::enums::messages::SearchCounter::Counter(counter))| {
                (counter.count > 0).then_some(MediaCount {
                    kind,
                    count: counter.count,
                })
            })
            .collect(),
        Err(_) => Vec::new(),
    };

    let can_manage = match &peer {
        Peer::Group(group) => match &group.raw {
            tl::enums::Chat::Chat(raw) => raw.creator || raw.admin_rights.is_some(),
            tl::enums::Chat::Channel(raw) => raw.creator || raw.admin_rights.is_some(),
            _ => false,
        },
        Peer::Channel(channel) => channel.raw.creator || channel.raw.admin_rights.is_some(),
        _ => false,
    };

    Ok(PeerInfo {
        id: peer_id,
        kind: summary.kind,
        is_group: summary.is_group,
        title: summary.title,
        photo_id: summary.photo_id,
        username: peer.username().map(str::to_owned),
        phone,
        about,
        members,
        online: extra.online,
        birthday: extra.birthday,
        common_chats: extra.common_chats,
        invite_link: extra.invite_link,
        muted: extra.muted,
        can_manage,
        can_pin_messages: peer_pin_messages_permission(&peer, unix_now()),
        can_delete_messages: peer_admin_permission(&peer, |r| r.delete_messages),
        can_ban_users: peer_admin_permission(&peer, |r| r.ban_users),
        can_change_info: peer_change_info_permission(&peer),
        slowmode_seconds: extra.slowmode_seconds.filter(|_| !can_manage),
        slowmode_next_send_date: extra.slowmode_next_send_date.filter(|_| !can_manage),
        verified: summary.verified,
        blocked: extra.blocked,
        bot_can_join_groups: match &peer {
            Peer::User(user) => match &user.raw {
                tl::enums::User::User(raw) if raw.bot => Some(!raw.bot_nochats),
                _ => None,
            },
            _ => None,
        },
        media,
    })
}

/// Member count carried by a `tl::enums::Chat` entry in a full-chat reply.
fn chat_list_member_count(bare_id: i64, chats: &[tl::enums::Chat]) -> Option<i32> {
    chats
        .iter()
        .find_map(|chat| match chat {
            tl::enums::Chat::Chat(raw) if raw.id == bare_id => Some(raw.participants_count),
            tl::enums::Chat::Channel(raw) if raw.id == bare_id => raw.participants_count,
            _ => None,
        })
        .filter(|count| *count > 0)
}

/// Member count carried by the resolved chat/channel object itself.
fn listed_member_count(peer: &Peer) -> Option<i32> {
    match peer {
        Peer::Group(group) => match &group.raw {
            tl::enums::Chat::Chat(raw) => Some(raw.participants_count),
            tl::enums::Chat::Channel(raw) => raw.participants_count,
            _ => None,
        },
        Peer::Channel(channel) => channel.raw.participants_count,
        _ => None,
    }
}

fn members_or_listed(full: Option<i32>, listed: Option<i32>) -> Option<i32> {
    full.or(listed).filter(|count| *count > 0)
}

fn peer_pin_messages_permission(peer: &Peer, now: i64) -> Option<bool> {
    use tl::enums::Chat as ChatType;

    let permission = |creator: bool,
                      admin_rights: Option<&tl::enums::ChatAdminRights>,
                      current: Option<&tl::enums::ChatBannedRights>,
                      defaults: Option<&tl::enums::ChatBannedRights>| {
        if creator {
            Some(true)
        } else if let Some(rights) = admin_rights {
            Some(matches!(rights, tl::enums::ChatAdminRights::Rights(rights) if rights.pin_messages))
        } else {
            Some(member_can_pin_messages(current, defaults, now))
        }
    };

    match peer {
        Peer::Group(group) => match &group.raw {
            ChatType::Chat(raw) => Some(if raw.creator {
                true
            } else if let Some(rights) = &raw.admin_rights {
                matches!(rights, tl::enums::ChatAdminRights::Rights(rights) if rights.pin_messages)
            } else {
                member_can_pin_messages(None, raw.default_banned_rights.as_ref(), now)
            }),
            ChatType::Channel(raw) => permission(
                raw.creator,
                raw.admin_rights.as_ref(),
                raw.banned_rights.as_ref(),
                raw.default_banned_rights.as_ref(),
            ),
            ChatType::Forbidden(_) | ChatType::ChannelForbidden(_) => None,
            _ => None,
        },
        // Broadcast channels keep the existing posting-rights gate; this
        // capability is only used to refine group and supergroup pinning.
        Peer::Channel(_) => None,
        Peer::Community(community) => permission(
            community.raw.creator,
            community.raw.admin_rights.as_ref(),
            None,
            community.raw.default_banned_rights.as_ref(),
        ),
        Peer::User(_) => None,
    }
}

/// tdesktop's `canDeleteMessages()` / `canBanMembers()`: creator, or admin
/// with the given right (`delete_messages`, `ban_users`).
fn peer_admin_permission(
    peer: &Peer,
    right: impl Fn(&tl::types::ChatAdminRights) -> bool,
) -> Option<bool> {
    use tl::enums::{Chat as ChatType, ChatAdminRights};
    let allowed = |creator: bool, rights: Option<&ChatAdminRights>| {
        Some(creator || matches!(rights, Some(ChatAdminRights::Rights(r)) if right(r)))
    };
    match peer {
        Peer::Group(group) => match &group.raw {
            ChatType::Chat(raw) => allowed(raw.creator, raw.admin_rights.as_ref()),
            ChatType::Channel(raw) => allowed(raw.creator, raw.admin_rights.as_ref()),
            _ => None,
        },
        Peer::Channel(channel) => allowed(channel.raw.creator, channel.raw.admin_rights.as_ref()),
        Peer::Community(community) => {
            allowed(community.raw.creator, community.raw.admin_rights.as_ref())
        }
        Peer::User(_) => None,
    }
}

/// tdesktop's `canEditInformation` for admins: creator or `change_info`.
/// Basic groups give every admin that right, as tdesktop's `amCreator() || hasAdminRights()`.
fn peer_change_info_permission(peer: &Peer) -> Option<bool> {
    use tl::enums::{Chat as ChatType, ChatAdminRights};
    let allowed = |creator: bool, rights: Option<&ChatAdminRights>| {
        Some(creator || matches!(rights, Some(ChatAdminRights::Rights(r)) if r.change_info))
    };
    match peer {
        Peer::Group(group) => match &group.raw {
            ChatType::Chat(raw) => Some(raw.creator || raw.admin_rights.is_some()),
            ChatType::Channel(raw) => allowed(raw.creator, raw.admin_rights.as_ref()),
            _ => None,
        },
        Peer::Channel(channel) => allowed(channel.raw.creator, channel.raw.admin_rights.as_ref()),
        Peer::Community(community) => {
            allowed(community.raw.creator, community.raw.admin_rights.as_ref())
        }
        Peer::User(_) => None,
    }
}

fn member_can_pin_messages(
    current: Option<&tl::enums::ChatBannedRights>,
    defaults: Option<&tl::enums::ChatBannedRights>,
    now: i64,
) -> bool {
    !has_banned_right(current, now, |rights| rights.pin_messages)
        && !has_banned_right(defaults, now, |rights| rights.pin_messages)
}

/// Members other than the account itself that are online right now, as
/// Telegram Desktop counts them for a small group or megagroup header. The
/// account counts too only while the client is active, so the UI adds it.
/// `None` when nobody else is online or the list is unavailable/too large.
pub async fn desktop_group_onlines(
    tg: &Telegram,
    peer_id: i64,
) -> Result<Option<i32>, UiError> {
    let handles = tg.handles().await?;
    let peer_ref = resolve_peer(&handles, peer_id).await?;
    let peer = handles.client.resolve_peer(peer_ref).await?;

    match &peer {
        Peer::Group(group) => match &group.raw {
            tl::enums::Chat::Chat(chat)
                if !chat.left && !chat.deactivated && chat.migrated_to.is_none() => {}
            tl::enums::Chat::Channel(channel) if channel.megagroup => {}
            _ => return Ok(None),
        },
        Peer::Channel(channel) if channel.raw.megagroup && !channel.raw.broadcast => {}
        _ => return Ok(None),
    }

    if peer_ref.id.kind() == PeerKind::Channel {
        let request = tl::functions::channels::GetFullChannel {
            channel: (&peer_ref).into(),
        };
        let Ok(tl::enums::messages::ChatFull::Full(full)) = handles.client.invoke(&request).await else {
            return Ok(None);
        };
        let tl::enums::ChatFull::ChannelFull(full) = full.full_chat else {
            return Ok(None);
        };
        // tdesktop (TopBarWidget::updateOnlineDisplay) never shows the
        // server's online_count/getOnlines figure in the header: it counts
        // the recent participants whose status is online right now.
        if !full.can_view_participants
            || full
                .participants_count
                .is_none_or(|count| count as usize > DESKTOP_CHAT_SIZE_MAX)
        {
            return Ok(None);
        }
    }

    let mut participants = handles.client.iter_participants(peer_ref);
    let total = match participants.total().await {
        Ok(total) => total,
        Err(_) => return Ok(None),
    };
    if total == 0 || total > DESKTOP_CHAT_SIZE_MAX {
        return Ok(None);
    }

    let now = unix_timestamp();
    let mut others = 0_i32;
    let mut fetched = 0;
    loop {
        let participant = match participants.next().await {
            Ok(Some(participant)) => participant,
            Ok(None) => break,
            Err(_) => return Ok(None),
        };
        fetched += 1;
        if !participant.user.is_self()
            && let tl::enums::UserStatus::Online(status) = participant.user.status()
            && presence_is_active(status.expires, now)
        {
            others += 1;
        }
    }
    if fetched != total {
        return Ok(None);
    }

    Ok((others > 0).then_some(others))
}

fn presence_is_active(expires: i32, now: i64) -> bool {
    i64::from(expires) > now
}


/// Profile details that only some kinds of chat have.
#[derive(Default)]
struct Extra {
    online: Option<i32>,
    birthday: Option<String>,
    common_chats: Option<i32>,
    invite_link: Option<String>,
    muted: bool,
    blocked: bool,
    slowmode_seconds: Option<i32>,
    slowmode_next_send_date: Option<i32>,
}

/// Basic groups that were upgraded to a supergroup, deleted, or left stay in
/// the dialog list forever with only a service message in them.
fn is_defunct(dialog: &Dialog) -> bool {
    match dialog.peer() {
        Peer::Group(group) => match &group.raw {
            tl::enums::Chat::Chat(chat) => {
                chat.deactivated || chat.left || chat.migrated_to.is_some()
            }
            tl::enums::Chat::Forbidden(_) | tl::enums::Chat::ChannelForbidden(_) => true,
            _ => false,
        },
        _ => false,
    }
}

fn no_picture() -> UiError {
    UiError::new("MEDIA_EMPTY", "the picture is not available")
}

fn path_string(path: PathBuf) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod desktop_presence_tests {
    use super::presence_is_active;

    #[test]
    fn only_unexpired_online_statuses_are_active() {
        assert!(presence_is_active(101, 100));
        assert!(!presence_is_active(100, 100));
        assert!(!presence_is_active(99, 100));
    }
}

/// Turns a dialog ID from the frontend back into something requests can
/// address. Works for every peer the session has seen, i.e. every dialog
/// that was listed.
pub async fn resolve_peer(handles: &Handles, peer_id: i64) -> Result<PeerRef, UiError> {
    let unknown = || UiError::new("PEER_UNKNOWN", "unknown chat");
    let id = PeerId::from_bot_api_dialog_id(peer_id).ok_or_else(unknown)?;
    handles
        .session
        .peer_ref(id)
        .await
        .map_err(UiError::internal)?
        .ok_or_else(unknown)
}

pub(crate) fn with_db<T>(
    db: &Db,
    run: impl FnOnce(&mut rusqlite::Connection) -> rusqlite::Result<T>,
) -> Result<T, UiError> {
    let mut conn = db
        .lock()
        .map_err(|_| UiError::internal("database lock is poisoned"))?;
    Ok(run(&mut conn)?)
}

/// A user's first and last name (as saved in contacts, when they are one),
/// or a group's or channel's title.
pub fn display_name(peer: &Peer) -> String {
    match peer {
        Peer::User(user) => user.full_name(),
        other => other.name().unwrap_or_default().to_owned(),
    }
}

pub fn peer_summary(peer: Option<&Peer>) -> PeerSummary {
    let (kind, photo_id, is_group) = match peer {
        // The chat with oneself is "Saved Messages"; the frontend names it.
        Some(Peer::User(user)) if user.is_self() => ("saved", None, false),
        Some(Peer::User(user)) => ("user", user.photo().map(|photo| photo.photo_id), false),
        Some(Peer::Group(group)) => ("group", group.photo().map(|photo| photo.photo_id), true),
        Some(Peer::Channel(channel)) => (
            "channel",
            channel.photo().map(|photo| photo.photo_id),
            !channel.raw.broadcast,
        ),
        _ => ("group", None, true),
    };
    PeerSummary {
        kind: kind.to_owned(),
        is_group,
        title: match (kind, peer) {
            ("saved", _) | (_, None) => String::new(),
            (_, Some(peer)) => display_name(peer),
        },
        photo_id: photo_id.map(|id| id.to_string()),
        verified: match peer {
            Some(Peer::User(user)) => matches!(&user.raw, tl::enums::User::User(raw) if raw.verified),
            Some(Peer::Group(group)) => matches!(&group.raw, tl::enums::Chat::Channel(raw) if raw.verified),
            Some(Peer::Channel(channel)) => channel.raw.verified,
            _ => false,
        },
    }
}

/// Telegram's top message of a dialog is one item of an album; the rest are
/// its neighbours, so one small history request (only for albums) fetches them.
/// Empty on failure: the row then shows the single last item.
async fn last_album(client: &Client, peer: PeerRef, last: &Message) -> Vec<cache::AlbumItem> {
    let Some(group) = last.grouped_id() else { return Vec::new() };
    let mut iter = client.iter_messages(peer).limit(10);
    let mut items = Vec::new();
    while let Ok(Some(message)) = iter.next().await {
        if message.grouped_id() != Some(group) {
            break;
        }
        let info = media::describe(&message);
        items.push(cache::AlbumItem {
            id: message.id(),
            kind: info.kind.to_owned(),
            has_image: info.image.is_some(),
            stripped_thumb: media::stripped_thumb(&message),
        });
    }
    items.reverse();
    items
}

fn dialog_row(dialog: &Dialog) -> DialogRow {
    let draft = match &dialog.raw {
        tl::enums::Dialog::Dialog(raw) => raw.draft.as_ref().map(cloud_draft),
        _ => None,
    };
    let (unread, read_inbox, pinned, archived, read_outbox, unread_reactions, unread_mentions, muted, silent) = match &dialog.raw {
        tl::enums::Dialog::Dialog(raw) => (
            // A manual "unread" mark shows as a count of one, like the live update does.
            if raw.unread_mark { raw.unread_count.max(1) } else { raw.unread_count },
            Some(raw.read_inbox_max_id),
            raw.pinned,
            raw.folder_id == Some(ARCHIVE_FOLDER),
            raw.read_outbox_max_id,
            raw.unread_reactions_count,
            raw.unread_mentions_count,
            is_muted(&raw.notify_settings),
            is_silent(&raw.notify_settings),
        ),
        _ => (0, None, false, false, 0, 0, 0, false, false),
    };
    let (contact, bot) = match dialog.peer() {
        Peer::User(user) => match &user.raw {
            tl::enums::User::User(raw) => (raw.contact, raw.bot),
            _ => (false, false),
        },
        _ => (false, false),
    };
    let presence = match dialog.peer() {
        Peer::User(user) if !user.is_self() && !user.is_bot() => Some(presence(user.status())),
        _ => None,
    };
    let (can_post, can_send_text, can_send_media, can_send_polls) = dialog_send_permissions(dialog.peer(), unix_now());
    let summary = peer_summary(Some(dialog.peer()));
    let is_saved = summary.kind == "saved";
    let last = dialog.last_message.as_ref();
    let last_media = last.map(media::describe);
    let details = cache::DialogDetails {
        verified: summary.verified,
        unread_mentions,
        last_sender: last.and_then(Message::sender).map(display_name).unwrap_or_default(),
        last_kind: last_media.as_ref().map(|media| media.kind.to_owned()).unwrap_or_default(),
        last_has_image: last_media.as_ref().is_some_and(|media| {
            media.image.is_some()
                && (media.kind != "text" || last.is_some_and(media::webpage_has_list_thumb))
        }),
        last_sticker_emoji: last.map(media::sticker_emoji).unwrap_or_default(),
        last_file_name: last_media
            .as_ref()
            .filter(|media| media.kind == "document")
            .map(|media| media.file_name.clone())
            .unwrap_or_default(),
        last_stripped_thumb: last.map(media::stripped_thumb).unwrap_or_default(),
        last_album: Vec::new(),
        draft,
    };
    DialogRow {
        id: dialog_id(dialog.peer_id()),
        kind: summary.kind,
        title: summary.title,
        last_text: last.map(preview).unwrap_or_default(),
        last_date: last.map(|m| m.date().as_second()).unwrap_or_default(),
        // Everything in Saved Messages is the user's own, whatever `out` says.
        last_outgoing: is_saved || last.is_some_and(Message::outgoing),
        last_id: last.map(Message::id).unwrap_or_default(),
        unread,
        read_inbox,
        details,
        pinned,
        archived,
        photo_id: summary.photo_id,
        read_outbox,
        unread_reactions,
        muted,
        silent,
        contact,
        bot,
        presence,
        can_post,
        can_send_text,
        can_send_media,
        can_send_polls,
    }
}

/// Telegram can ban plain text while still allowing media. Keep the general
/// `can_post` capability separate so existing clients don't hide attachments.
/// Returns (can_post, text, media, polls).
fn dialog_send_permissions(peer: &Peer, now: i64) -> (bool, bool, bool, bool) {
    use tl::enums::Chat as ChatType;

    let (current, defaults, privileged) = match peer {
        Peer::Channel(channel) => {
            let can_post = channel.raw.creator
                || channel.admin_rights().is_some_and(|rights| rights.post_messages);
            return (can_post, can_post, can_post, can_post);
        }
        Peer::Group(group) => match &group.raw {
            ChatType::Chat(chat) => (
                None,
                chat.default_banned_rights.as_ref(),
                chat.creator || chat.admin_rights.is_some(),
            ),
            ChatType::Channel(channel) => (
                channel.banned_rights.as_ref(),
                channel.default_banned_rights.as_ref(),
                channel.creator || channel.admin_rights.is_some(),
            ),
            ChatType::Forbidden(_) | ChatType::ChannelForbidden(_) => return (false, false, false, false),
            _ => return (true, true, true, true),
        },
        Peer::Community(community) => (
            None,
            community.raw.default_banned_rights.as_ref(),
            community.raw.creator || community.raw.admin_rights.is_some(),
        ),
        Peer::User(_) => return (true, true, true, true),
    };
    send_permissions_from_banned_rights(current, defaults, privileged, now)
}

fn send_permissions_from_banned_rights(
    current: Option<&tl::enums::ChatBannedRights>,
    defaults: Option<&tl::enums::ChatBannedRights>,
    privileged: bool,
    now: i64,
) -> (bool, bool, bool, bool) {
    if privileged {
        return (true, true, true, true);
    }

    let banned = |flag: fn(&tl::types::ChatBannedRights) -> bool| {
        has_banned_right(current, now, flag) || has_banned_right(defaults, now, flag)
    };
    let blocked_all = banned(|rights| rights.send_messages);
    let can_send_text = !blocked_all && !banned(|rights| rights.send_plain);
    let can_send_media = !blocked_all
        && !banned(|rights| rights.send_media)
        && [
            banned(|rights| rights.send_photos),
            banned(|rights| rights.send_videos),
            banned(|rights| rights.send_roundvideos),
            banned(|rights| rights.send_audios),
            banned(|rights| rights.send_voices),
            banned(|rights| rights.send_docs),
            banned(|rights| rights.send_stickers),
            banned(|rights| rights.send_gifs),
            banned(|rights| rights.send_polls),
        ]
        .into_iter()
        .any(|blocked| !blocked);
    let can_send_polls =
        !blocked_all && !banned(|rights| rights.send_media) && !banned(|rights| rights.send_polls);
    (can_send_text || can_send_media, can_send_text, can_send_media, can_send_polls)
}

fn has_banned_right(
    rights: Option<&tl::enums::ChatBannedRights>,
    now: i64,
    flag: fn(&tl::types::ChatBannedRights) -> bool,
) -> bool {
    match rights {
        Some(tl::enums::ChatBannedRights::Rights(rights)) => {
            banned_rights_active(rights.until_date, now) && flag(rights)
        }
        None => false,
    }
}

fn banned_rights_active(until_date: i32, now: i64) -> bool {
    until_date == 0 || i64::from(until_date) > now
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

/// A chat folder, with the rules official clients use to fill it.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub id: i32,
    pub title: String,
    /// Shared chat lists use a different Telegram operation and cannot be
    /// edited as ordinary dialog filters.
    pub editable: bool,
    pub emoticon: Option<String>,
    pub contacts: bool,
    pub non_contacts: bool,
    pub groups: bool,
    pub channels: bool,
    pub bots: bool,
    pub exclude_muted: bool,
    pub exclude_read: bool,
    pub exclude_archived: bool,
    /// Chats always in the folder, pinned ones first.
    pub include: Vec<i64>,
    pub exclude: Vec<i64>,
}

/// The dialog ID of a peer as a folder names it.
fn input_peer_id(peer: &tl::enums::InputPeer, self_id: i64) -> Option<i64> {
    use tl::enums::InputPeer as I;
    let id = match peer {
        I::PeerSelf => return Some(self_id),
        I::User(user) => PeerId::user(user.user_id)?,
        I::UserFromMessage(user) => PeerId::user(user.user_id)?,
        I::Chat(chat) => PeerId::chat(chat.chat_id)?,
        I::Channel(channel) => PeerId::channel(channel.channel_id)?,
        I::ChannelFromMessage(channel) => PeerId::channel(channel.channel_id)?,
        I::Empty => return None,
    };
    Some(dialog_id(id))
}

/// The account's blocked users, sorted by title.
pub async fn blocked_users(tg: &Telegram) -> Result<Vec<BlockedUser>, UiError> {
    use grammers_session::Session;
    use grammers_session::types::PeerInfo;

    const PAGE_SIZE: i32 = 100;
    let handles = tg.handles().await?;
    let mut offset = 0_i32;
    let mut users_seen = std::collections::HashSet::new();
    let mut blocked_users = Vec::new();

    loop {
        let result = handles
            .client
            .invoke(&tl::functions::contacts::GetBlocked {
                my_stories_from: false,
                offset,
                limit: PAGE_SIZE,
            })
            .await?;
        let (blocked, users, total) = match result {
            tl::enums::contacts::Blocked::Blocked(found) => {
                (found.blocked, found.users, None)
            }
            tl::enums::contacts::Blocked::Slice(found) => {
                (found.blocked, found.users, Some(found.count))
            }
        };

        handles
            .session
            .cache_peers(users.iter().cloned().map(PeerInfo::from).collect())
            .await
            .map_err(UiError::internal)?;

        let users_by_id: std::collections::HashMap<_, _> = users
            .into_iter()
            .filter_map(|user| match user {
                tl::enums::User::User(user) => Some((user.id, user)),
                tl::enums::User::Empty(_) => None,
            })
            .collect();
        let page_len = blocked.len() as i32;
        for entry in blocked {
            let tl::enums::PeerBlocked::Blocked(entry) = entry;
            let tl::enums::Peer::User(peer) = entry.peer_id else {
                continue;
            };
            if !users_seen.insert(peer.user_id) {
                continue;
            }
            let Some(id) = PeerId::user(peer.user_id).map(dialog_id) else {
                continue;
            };
            let user = users_by_id.get(&peer.user_id);
            let title = user
                .map(|user| {
                    [user.first_name.as_deref(), user.last_name.as_deref()]
                        .into_iter()
                        .flatten()
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| "Unknown user".to_owned());
            let username = user
                .and_then(|user| user.username.clone())
                .filter(|username| !username.is_empty());
            blocked_users.push(BlockedUser {
                id,
                title,
                username,
            });
        }

        let next_offset = offset.saturating_add(page_len);
        let has_more = total.map_or(page_len == PAGE_SIZE, |total| next_offset < total);
        if !has_more || page_len == 0 {
            break;
        }
        offset = next_offset;
    }

    blocked_users.sort_by_key(|user| user.title.to_lowercase());
    Ok(blocked_users)
}

/// Removes one user from the account's blocked-user list.
pub async fn unblock_user(tg: &Telegram, peer_id: i64) -> Result<(), UiError> {
    if peer_id <= 0 {
        return Err(UiError::new("PEER_NOT_USER", "blocked peer is not a user"));
    }
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let result = handles
        .client
        .invoke(&tl::functions::contacts::Unblock {
            my_stories_from: false,
            id: (&peer).into(),
        })
        .await?;
    if result {
        Ok(())
    } else {
        Err(UiError::new(
            "UNBLOCK_FAILED",
            "Telegram did not unblock this user",
        ))
    }
}

/// Blocks or unblocks one user (tdesktop's profile/chat-menu action).
pub async fn set_user_blocked(tg: &Telegram, peer_id: i64, blocked: bool) -> Result<(), UiError> {
    if peer_id <= 0 {
        return Err(UiError::new("PEER_NOT_USER", "blocked peer is not a user"));
    }
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let done = if blocked {
        handles
            .client
            .invoke(&tl::functions::contacts::Block {
                my_stories_from: false,
                id: (&peer).into(),
            })
            .await?
    } else {
        handles
            .client
            .invoke(&tl::functions::contacts::Unblock {
                my_stories_from: false,
                id: (&peer).into(),
            })
            .await?
    };
    if done {
        Ok(())
    } else {
        Err(UiError::new(
            "BLOCK_FAILED",
            "Telegram did not change the block state",
        ))
    }
}

/// The user's chat folders, in their order.
pub async fn folders(tg: &Telegram, self_id: i64) -> Result<Vec<Folder>, UiError> {
    let handles = tg.handles().await?;
    let tl::enums::messages::DialogFilters::Filters(found) = handles
        .client
        .invoke(&tl::functions::messages::GetDialogFilters {})
        .await?;
    let ids = |peers: &[tl::enums::InputPeer]| -> Vec<i64> {
        peers.iter().filter_map(|peer| input_peer_id(peer, self_id)).collect()
    };
    Ok(found
        .filters
        .into_iter()
        .filter_map(|filter| match filter {
            tl::enums::DialogFilter::Filter(f) => {
                let tl::enums::TextWithEntities::Entities(title) = f.title;
                let mut include = ids(&f.pinned_peers);
                include.extend(ids(&f.include_peers));
                Some(Folder {
                    id: f.id,
                    title: title.text,
                    editable: true,
                    emoticon: f.emoticon,
                    contacts: f.contacts,
                    non_contacts: f.non_contacts,
                    groups: f.groups,
                    channels: f.broadcasts,
                    bots: f.bots,
                    exclude_muted: f.exclude_muted,
                    exclude_read: f.exclude_read,
                    exclude_archived: f.exclude_archived,
                    include,
                    exclude: ids(&f.exclude_peers),
                })
            }
            tl::enums::DialogFilter::Chatlist(f) => {
                let tl::enums::TextWithEntities::Entities(title) = f.title;
                let mut include = ids(&f.pinned_peers);
                include.extend(ids(&f.include_peers));
                Some(Folder {
                    id: f.id,
                    title: title.text,
                    editable: false,
                    emoticon: f.emoticon,
                    contacts: false,
                    non_contacts: false,
                    groups: false,
                    channels: false,
                    bots: false,
                    exclude_muted: false,
                    exclude_read: false,
                    exclude_archived: false,
                    include,
                    exclude: Vec::new(),
                })
            }
            tl::enums::DialogFilter::Default => None,
        })
        .collect())
}

/// Creates or updates one of the user's Telegram chat folders.
/// A zero ID creates a new folder; existing folder pins are preserved.
pub async fn save_folder(tg: &Telegram, folder: &Folder) -> Result<Vec<Folder>, UiError> {
    if !folder.editable {
        return Err(UiError::new(
            "FOLDER_UNSUPPORTED",
            "shared chat lists cannot be edited as folders",
        ));
    }
    if folder.title.trim().is_empty() || folder.title.encode_utf16().count() > 12 {
        return Err(UiError::new(
            "FOLDER_TITLE_INVALID",
            "folder names must contain 1 to 12 characters",
        ));
    }

    let me = match tg.state().await? {
        crate::tg::UiState::Ready { me } => me,
        _ => return Err(UiError::new("NOT_AUTHORIZED", "sign in to save chat folders")),
    };
    let handles = tg.handles().await?;
    let tl::enums::messages::DialogFilters::Filters(found) = handles
        .client
        .invoke(&tl::functions::messages::GetDialogFilters {})
        .await?;
    let mut filters = found.filters;
    let id = if folder.id > 0 {
        folder.id
    } else {
        let custom_count = filters
            .iter()
            .filter(|filter| !matches!(filter, tl::enums::DialogFilter::Default))
            .count();
        if custom_count >= 10 {
            return Err(UiError::new("FOLDER_LIMIT", "Telegram allows up to 10 folders"));
        }
        let used: std::collections::HashSet<i32> = filters
            .iter()
            .filter_map(|filter| match filter {
                tl::enums::DialogFilter::Filter(filter) => Some(filter.id),
                tl::enums::DialogFilter::Chatlist(filter) => Some(filter.id),
                tl::enums::DialogFilter::Default => None,
            })
            .collect();
        (2..=255)
            .find(|candidate| !used.contains(candidate))
            .ok_or_else(|| UiError::new("FOLDER_LIMIT", "no folder IDs are available"))?
    };

    let existing = filters
        .drain(..)
        .find(|filter| match filter {
            tl::enums::DialogFilter::Filter(filter) => filter.id == id,
            tl::enums::DialogFilter::Chatlist(filter) => filter.id == id,
            tl::enums::DialogFilter::Default => false,
        });
    let pinned_peers = match existing {
        Some(tl::enums::DialogFilter::Filter(filter)) => filter.pinned_peers,
        Some(tl::enums::DialogFilter::Chatlist(_)) => {
            return Err(UiError::new(
                "FOLDER_UNSUPPORTED",
                "shared chat lists cannot be edited as folders",
            ));
        }
        Some(tl::enums::DialogFilter::Default) => Vec::new(),
        None if folder.id > 0 => {
            return Err(UiError::new("FOLDER_UNKNOWN", "this folder no longer exists"));
        }
        None => Vec::new(),
    };
    let pinned_ids: std::collections::HashSet<i64> = pinned_peers
        .iter()
        .filter_map(|peer| input_peer_id(peer, me.id))
        .collect();
    let mut include_peers = Vec::new();
    for peer_id in &folder.include {
        if pinned_ids.contains(peer_id) {
            continue;
        }
        let peer = resolve_peer(&handles, *peer_id).await?;
        include_peers.push((&peer).into());
    }
    let mut exclude_peers = Vec::new();
    for peer_id in &folder.exclude {
        let peer = resolve_peer(&handles, *peer_id).await?;
        exclude_peers.push((&peer).into());
    }

    let filter = tl::types::DialogFilter {
        contacts: folder.contacts,
        non_contacts: folder.non_contacts,
        groups: folder.groups,
        broadcasts: folder.channels,
        bots: folder.bots,
        exclude_muted: folder.exclude_muted,
        exclude_read: folder.exclude_read,
        exclude_archived: folder.exclude_archived,
        title_noanimate: false,
        id,
        title: tl::types::TextWithEntities {
            text: folder.title.trim().to_owned(),
            entities: Vec::new(),
        }
        .into(),
        emoticon: folder.emoticon.clone(),
        color: None,
        pinned_peers,
        include_peers,
        exclude_peers,
    };
    let accepted = handles
        .client
        .invoke(&tl::functions::messages::UpdateDialogFilter {
            id,
            filter: Some(filter.into()),
        })
        .await?;
    if !accepted {
        return Err(UiError::new("FOLDER_SAVE_FAILED", "Telegram did not save the folder"));
    }
    folders(tg, me.id).await
}

/// Formatting spans the window knows how to draw; the rest are dropped.
pub fn entities(list: &[tl::enums::MessageEntity]) -> Vec<cache::Entity> {
    use tl::enums::MessageEntity as E;
    let span = |kind: &str, offset: i32, length: i32, target: Option<String>| cache::Entity {
        kind: kind.to_owned(),
        offset,
        length,
        target,
    };
    list.iter()
        .filter_map(|entity| {
            Some(match entity {
                E::Bold(e) => span("bold", e.offset, e.length, None),
                E::Italic(e) => span("italic", e.offset, e.length, None),
                E::Underline(e) => span("underline", e.offset, e.length, None),
                E::Strike(e) => span("strike", e.offset, e.length, None),
                E::Code(e) => span("code", e.offset, e.length, None),
                E::Pre(e) => {
                    let language = Some(e.language.clone()).filter(|language| !language.is_empty());
                    span("pre", e.offset, e.length, language)
                },
                E::Spoiler(e) => span("spoiler", e.offset, e.length, None),
                E::Blockquote(e) => span("quote", e.offset, e.length, None),
                E::Url(e) => span("url", e.offset, e.length, None),
                E::TextUrl(e) => span("textUrl", e.offset, e.length, Some(e.url.clone())),
                E::Mention(e) => span("mention", e.offset, e.length, None),
                E::MentionName(e) => {
                    let id = PeerId::user(e.user_id).map(dialog_id)?;
                    span("mentionName", e.offset, e.length, Some(id.to_string()))
                }
                E::Hashtag(e) => span("hashtag", e.offset, e.length, None),
                E::Email(e) => span("email", e.offset, e.length, None),
                E::Phone(e) => span("phone", e.offset, e.length, None),
                E::BotCommand(e) => span("command", e.offset, e.length, None),
                // The document rides in `target`; the front end animates it
                // inline and falls back to the alt text without it.
                E::CustomEmoji(e) => {
                    span("customEmoji", e.offset, e.length, Some(e.document_id.to_string()))
                }
                _ => return None,
            })
        })
        .collect()
}

/// The preview Telegram would attach to `link`, for the composer. A page the
/// server is still fetching is asked for again for a few seconds.
pub async fn link_preview(tg: &Telegram, link: &str) -> Result<Option<cache::WebPreview>, UiError> {
    let handles = tg.handles().await?;
    for attempt in 0..6 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        let tl::enums::messages::WebPagePreview::Preview(found) = handles
            .client
            .invoke(&tl::functions::messages::GetWebPagePreview { message: link.to_owned(), entities: None })
            .await?;
        match found.media {
            tl::enums::MessageMedia::WebPage(media) => match media.webpage {
                tl::enums::WebPage::Pending(_) => {}
                page => return Ok(web_preview(&page)),
            },
            _ => return Ok(None),
        }
    }
    Ok(None)
}

/// Messages whose link preview the server is still fetching, by page id.
static PENDING_PAGES: std::sync::Mutex<Vec<(i64, Message)>> = std::sync::Mutex::new(Vec::new());

fn note_pending_page(message: &Message) {
    let tl::enums::Message::Message(raw) = &message.raw else { return };
    let Some(tl::enums::MessageMedia::WebPage(media)) = &raw.media else { return };
    let tl::enums::WebPage::Pending(page) = &media.webpage else { return };
    let mut pending = PENDING_PAGES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    pending.retain(|(_, old)| old.id() != message.id() || old.peer_id() != message.peer_id());
    // Pages that never resolve are dropped oldest first.
    if pending.len() >= 64 {
        pending.remove(0);
    }
    pending.push((page.id, message.clone()));
}

/// An edited or deleted message no longer waits for its old preview.
/// Without a peer the ids belong to private chats and basic groups.
pub(crate) fn forget_pending_pages(peer_id: Option<i64>, ids: &[i32]) {
    PENDING_PAGES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).retain(|(_, message)| {
        !ids.contains(&message.id()) || peer_id.is_some_and(|peer| peer != dialog_id(message.peer_id()))
    });
}

/// The messages that were waiting for `page`, now carrying it.
pub(crate) fn resolve_pending_page(page: &tl::enums::WebPage) -> Vec<Message> {
    let id = match page {
        tl::enums::WebPage::Page(page) => page.id,
        tl::enums::WebPage::Empty(page) => page.id,
        _ => return Vec::new(),
    };
    let mut pending = PENDING_PAGES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    pending
        .extract_if(.., |(waiting, _)| *waiting == id)
        .map(|(_, mut message)| {
            if let tl::enums::Message::Message(raw) = &mut message.raw
                && let Some(tl::enums::MessageMedia::WebPage(media)) = &mut raw.media
            {
                media.webpage = page.clone();
            }
            message
        })
        .collect()
}

fn web_preview(page: &tl::enums::WebPage) -> Option<cache::WebPreview> {
    let tl::enums::WebPage::Page(page) = page else {
        return None;
    };
    let preview = cache::WebPreview {
        url: page.url.clone(),
        video: page.video_cover_photo || page.r#type.as_deref() == Some("video")
            || page.embed_type.as_deref() == Some("iframe") && page.duration.is_some(),
        site: page.site_name.clone().unwrap_or_default(),
        title: page.title.clone().unwrap_or_default(),
        description: page
            .description
            .as_deref()
            .unwrap_or_default()
            .chars()
            .take(300)
            .collect(),
    };
    // A preview with nothing to say is not worth a box.
    (!preview.site.is_empty() || !preview.title.is_empty() || !preview.description.is_empty()
        || page.photo.is_some() || preview.video && page.document.is_some()).then_some(preview)
}

/// The peers behind the `recent_reactions` a message carries, most recent
/// first. Names and photo ids are filled from the `users`/`chats` that came
/// with the same response (a fresh `getMessages`); callers without peer data
/// pass empty slices and the popup fetches the names when it needs them.
pub fn reaction_peers(
    raw: Option<&tl::enums::MessageReactions>,
    users: &[tl::enums::User],
    chats: &[tl::enums::Chat],
) -> Vec<cache::ReactionPeer> {
    let Some(tl::enums::MessageReactions::Reactions(raw)) = raw else {
        return Vec::new();
    };
    let Some(recent) = raw.recent_reactions.as_ref() else {
        return Vec::new();
    };
    let name_of = |peer: &tl::enums::Peer| -> (String, String) {
        match peer {
            tl::enums::Peer::User(peer) => users
                .iter()
                .find_map(|entry| match entry {
                    tl::enums::User::User(user) if user.id == peer.user_id => {
                        let name = [user.first_name.as_deref(), user.last_name.as_deref()]
                            .into_iter()
                            .flatten()
                            .filter(|part| !part.is_empty())
                            .collect::<Vec<_>>()
                            .join(" ");
                        let photo = match user.photo.as_ref() {
                            Some(tl::enums::UserProfilePhoto::Photo(photo)) => {
                                photo.photo_id.to_string()
                            }
                            _ => String::new(),
                        };
                        Some((name, photo))
                    }
                    _ => None,
                })
                .unwrap_or_default(),
            tl::enums::Peer::Chat(peer) => chats
                .iter()
                .find_map(|entry| match entry {
                    tl::enums::Chat::Chat(chat) if chat.id == peer.chat_id => {
                        Some((chat.title.clone(), chat_photo_id(&chat.photo)))
                    }
                    _ => None,
                })
                .unwrap_or_default(),
            tl::enums::Peer::Channel(peer) => chats
                .iter()
                .find_map(|entry| match entry {
                    tl::enums::Chat::Channel(chat) if chat.id == peer.channel_id => {
                        Some((chat.title.clone(), chat_photo_id(&chat.photo)))
                    }
                    _ => None,
                })
                .unwrap_or_default(),
        }
    };
    let mut peers: Vec<cache::ReactionPeer> = Vec::new();
    for tl::enums::MessagePeerReaction::Reaction(entry) in recent {
        let emoji = match &entry.reaction {
            tl::enums::Reaction::Emoji(emoji) => emoji.emoticon.clone(),
            tl::enums::Reaction::CustomEmoji(custom) => format!("custom:{}", custom.document_id),
            tl::enums::Reaction::Paid => "paid".to_owned(),
            tl::enums::Reaction::Empty => continue,
        };
        let (name, photo_id) = name_of(&entry.peer_id);
        peers.push(cache::ReactionPeer {
            peer_id: dialog_id(PeerId::from(entry.peer_id.clone())),
            name,
            photo_id,
            emoji,
            mine: entry.my,
            date: i64::from(entry.date),
        });
    }
    // Telegram orders recent reactions roughly newest first; sort anyway so
    // the popup shows the most recent reactors at the top.
    peers.sort_by(|a, b| b.date.cmp(&a.date));
    peers
}

/// A chat photo's id, for the avatar request pipeline; empty when there is
/// none.
fn chat_photo_id(photo: &tl::enums::ChatPhoto) -> String {
    match photo {
        tl::enums::ChatPhoto::Photo(photo) => photo.photo_id.to_string(),
        _ => String::new(),
    }
}

/// Who reacted to a message, with their reaction: the `recent_reactions`
/// list the message itself carries, refreshed from the server so the
/// names and photo ids come along. Capped like tdesktop's who-reacted
/// popup (50 entries).
pub async fn who_reacted(
    tg: &Telegram,
    peer_id: i64,
    message_id: i32,
) -> Result<Vec<cache::ReactionPeer>, UiError> {
    const LIMIT: usize = 50;
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let id = vec![tl::types::InputMessageId { id: message_id }.into()];
    let result = if peer.id.kind() == PeerKind::Channel {
        handles
            .client
            .invoke(&tl::functions::channels::GetMessages {
                channel: (&peer).into(),
                id,
            })
            .await?
    } else {
        handles
            .client
            .invoke(&tl::functions::messages::GetMessages { id })
            .await?
    };
    let (messages, users, chats) = match result {
        tl::enums::messages::Messages::Messages(page) => (page.messages, page.users, page.chats),
        tl::enums::messages::Messages::Slice(page) => (page.messages, page.users, page.chats),
        tl::enums::messages::Messages::ChannelMessages(page) => {
            (page.messages, page.users, page.chats)
        }
        tl::enums::messages::Messages::NotModified(_) => (Vec::new(), Vec::new(), Vec::new()),
    };
    let Some(message) = messages.into_iter().find_map(|message| match message {
        tl::enums::Message::Message(message)
            if message_belongs_to_peer(
                dialog_id(PeerId::from(message.peer_id.clone())),
                peer_id,
            ) =>
        {
            Some(message)
        }
        _ => None,
    }) else {
        return Ok(Vec::new());
    };
    Ok(reaction_peers(message.reactions.as_ref(), &users, &chats)
        .into_iter()
        .take(LIMIT)
        .collect())
}

/// Who read an own message in a small group (`messages.getMessageReadParticipants`),
/// with the read time in `date`, most recent first. Names and photo ids come from
/// one `users.getUsers` over the readers the session can resolve; the rest keep an
/// empty name (the caller shows a fallback).
pub async fn read_participants(
    tg: &Telegram,
    peer_id: i64,
    message_id: i32,
) -> Result<Vec<cache::ReactionPeer>, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let dates = handles
        .client
        .invoke(&tl::functions::messages::GetMessageReadParticipants {
            peer: (&peer).into(),
            msg_id: message_id,
        })
        .await?;
    let mut inputs = Vec::new();
    for tl::enums::ReadParticipantDate::Date(read) in &dates {
        if let Some(user) = PeerId::user(read.user_id)
            && let Ok(Some(user_ref)) = handles.session.peer_ref(user).await
        {
            inputs.push((&user_ref).into());
        }
    }
    let users = if inputs.is_empty() {
        Vec::new()
    } else {
        handles
            .client
            .invoke(&tl::functions::users::GetUsers { id: inputs })
            .await
            .unwrap_or_default()
    };
    let mut peers: Vec<cache::ReactionPeer> = dates
        .iter()
        .filter_map(|tl::enums::ReadParticipantDate::Date(read)| {
            let id = dialog_id(PeerId::user(read.user_id)?);
            let (name, photo_id) = users
                .iter()
                .find_map(|user| match user {
                    tl::enums::User::User(user) if user.id == read.user_id => Some((
                        [user.first_name.as_deref(), user.last_name.as_deref()]
                            .into_iter()
                            .flatten()
                            .filter(|part| !part.is_empty())
                            .collect::<Vec<_>>()
                            .join(" "),
                        match user.photo.as_ref() {
                            Some(tl::enums::UserProfilePhoto::Photo(photo)) => {
                                photo.photo_id.to_string()
                            }
                            _ => String::new(),
                        },
                    )),
                    _ => None,
                })
                .unwrap_or_default();
            Some(cache::ReactionPeer {
                peer_id: id,
                name,
                photo_id,
                emoji: String::new(),
                mine: false,
                date: i64::from(read.date),
            })
        })
        .collect();
    peers.sort_by(|a, b| b.date.cmp(&a.date));
    Ok(peers)
}

/// The reactions under a message, most popular first (Telegram's order).
pub fn reactions(raw: Option<&tl::enums::MessageReactions>) -> Vec<cache::Reaction> {
    let Some(tl::enums::MessageReactions::Reactions(raw)) = raw else {
        return Vec::new();
    };
    let mut list: Vec<cache::Reaction> = Vec::new();
    for tl::enums::ReactionCount::Count(count) in &raw.results {
        let emoji = match &count.reaction {
            tl::enums::Reaction::Emoji(emoji) => emoji.emoticon.clone(),
            // A custom emoji is named by its document; the window draws its
            // picture when that is switched on, a sparkle otherwise.
            tl::enums::Reaction::CustomEmoji(custom) => format!("custom:{}", custom.document_id),
            // Telegram Stars: shown, never sent from here (they cost money).
            tl::enums::Reaction::Paid => "paid".to_owned(),
            tl::enums::Reaction::Empty => continue,
        };
        let mine = count.chosen_order.is_some();
        // One entry per emoji: the window keys the list by it.
        match list.iter_mut().find(|reaction| reaction.emoji == emoji) {
            Some(same) => {
                same.count += count.count;
                same.mine |= mine;
            }
            None => list.push(cache::Reaction { emoji, count: count.count, mine }),
        }
    }
    list
}

/// Turns Telegram's user status into what the window shows.
pub fn presence(status: &tl::enums::UserStatus) -> Presence {
    use tl::enums::UserStatus;
    let (kind, at) = match status {
        UserStatus::Online(online) => ("online", online.expires),
        UserStatus::Offline(offline) => ("offline", offline.was_online),
        UserStatus::Recently(_) => ("recently", 0),
        UserStatus::LastWeek(_) => ("week", 0),
        UserStatus::LastMonth(_) => ("month", 0),
        UserStatus::Empty => ("hidden", 0),
    };
    Presence {
        kind,
        at: at.into(),
    }
}

/// Members online, as Telegram counts them (`messages.getOnlines`, the figure
/// Web A shows). `None` on error or zero, so no wrong number is displayed.
async fn onlines(handles: &Handles, peer_ref: &PeerRef) -> Option<i32> {
    let request = tl::functions::messages::GetOnlines { peer: peer_ref.into() };
    let tl::enums::ChatOnlines::Onlines(found) = handles.client.invoke(&request).await.ok()?;
    Some(found.onlines).filter(|count| *count > 0)
}

/// Fresh online count of a group or supergroup, for periodic refresh.
pub async fn peer_onlines(tg: &Telegram, peer_id: i64) -> Result<Option<i32>, UiError> {
    let handles = tg.handles().await?;
    let peer_ref = resolve_peer(&handles, peer_id).await?;
    Ok(onlines(&handles, &peer_ref).await)
}

/// The current status of a private chat's user, fetched fresh when the chat
/// is opened (the list's copy may be minutes old).
pub async fn peer_presence(tg: &Telegram, peer_id: i64) -> Result<Option<Presence>, UiError> {
    let handles = tg.handles().await?;
    let peer_ref = resolve_peer(&handles, peer_id).await?;
    if peer_ref.id.kind() != PeerKind::User {
        return Ok(None);
    }
    let request = tl::functions::users::GetUsers {
        id: vec![(&peer_ref).into()],
    };
    let users = handles.client.invoke(&request).await?;
    Ok(users.into_iter().find_map(|user| match user {
        tl::enums::User::User(user) if !user.is_self && !user.bot => {
            Some(presence(user.status.as_ref().unwrap_or(&tl::enums::UserStatus::Empty)))
        }
        _ => None,
    }))
}

fn tl_peer_dialog_id(peer: &tl::enums::Peer) -> i64 {
    match peer {
        tl::enums::Peer::User(user) => PeerId::user(user.user_id).map(dialog_id).unwrap_or_default(),
        tl::enums::Peer::Chat(chat) => PeerId::chat(chat.chat_id).map(dialog_id).unwrap_or_default(),
        tl::enums::Peer::Channel(channel) => PeerId::channel(channel.channel_id)
            .map(dialog_id)
            .unwrap_or_default(),
    }
}

/// Saved Messages carries an explicit source peer in `Message.saved_peer_id`;
/// forwarded headers can also provide `saved_from_peer`. Prefer these over
/// `from_id`, which may identify an author instead of the original chat.
fn saved_origin_peer_id(
    is_saved_chat: bool,
    saved_peer_id: Option<i64>,
    saved_from_peer_id: Option<i64>,
    forward_from_id: Option<i64>,
) -> i64 {
    if is_saved_chat {
        saved_peer_id.or(saved_from_peer_id).or(forward_from_id)
    } else {
        forward_from_id
    }
    .unwrap_or(0)
}

#[cfg(test)]
mod saved_origin_tests {
    use super::saved_origin_peer_id;

    #[test]
    fn saved_message_source_peer_takes_precedence_over_forward_author() {
        assert_eq!(saved_origin_peer_id(true, Some(-100_42), Some(12), Some(99)), -100_42);
        assert_eq!(saved_origin_peer_id(true, None, Some(-100_43), Some(99)), -100_43);
        assert_eq!(saved_origin_peer_id(false, Some(-100_44), Some(-100_45), Some(99)), 99);
        assert_eq!(saved_origin_peer_id(true, None, None, Some(99)), 99);
        assert_eq!(saved_origin_peer_id(false, None, None, None), 0);
    }
}

/// Chats seen with "restrict saving content" on, for messages that arrive
/// without their chat, as short updates do.
static PROTECTED_CHATS: std::sync::Mutex<std::collections::BTreeSet<i64>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Whether a group or channel forbids forwarding, copying and saving.
fn protects_content(peer: &Peer) -> bool {
    let protected = match peer {
        Peer::Group(group) => match &group.raw {
            tl::enums::Chat::Chat(raw) => raw.noforwards,
            tl::enums::Chat::Channel(raw) => raw.noforwards,
            _ => false,
        },
        Peer::Channel(channel) => channel.raw.noforwards,
        _ => false,
    };
    let mut chats = PROTECTED_CHATS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if protected {
        chats.insert(dialog_id(peer.id()));
    } else {
        chats.remove(&dialog_id(peer.id()));
    }
    protected
}

/// Whether Telegram forbids forwarding, copying and saving this message, by
/// itself or because of its chat.
pub fn is_protected(message: &Message) -> bool {
    matches!(&message.raw, tl::enums::Message::Message(raw) if raw.noforwards)
        || message.peer().map_or_else(
            || {
                let chats = PROTECTED_CHATS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                chats.contains(&dialog_id(message.peer_id()))
            },
            protects_content,
        )
}

/// Whether Telegram removes the message, or its media, on a timer.
fn expires(message: &Message) -> bool {
    use tl::enums::MessageMedia as M;
    let tl::enums::Message::Message(raw) = &message.raw else { return false };
    raw.ttl_period.is_some()
        || match &raw.media {
            Some(M::Photo(photo)) => photo.ttl_seconds.is_some(),
            Some(M::Document(document)) => document.ttl_seconds.is_some(),
            _ => false,
        }
}

pub fn message_row(message: &Message, peer_id: i64) -> MessageRow {
    note_pending_page(message);
    let is_saved_chat = message
        .peer()
        .is_some_and(|peer| matches!(peer, Peer::User(user) if user.is_self()));
    let quote_reply = match &message.raw {
        tl::enums::Message::Message(raw) => crate::actions::quote_reply_id_of(raw),
        _ => None,
    };
    let info = media::describe(message);
    let (image_w, image_h) = info
        .dimensions
        .or_else(|| info.image.as_ref().map(|image| (image.width, image.height)))
        .unwrap_or((0, 0));
    MessageRow {
        id: message.id(),
        peer_id,
        // Short updates carry no sender; an ID of 0 means "unknown".
        sender_id: message.sender_id().map(dialog_id).filter(|id| *id != 0),
        sender_name: message.sender().map(display_name).unwrap_or_default(),
        sender_photo: match message.sender() {
            Some(Peer::User(user)) => user.photo().map(|photo| photo.photo_id.to_string()),
            Some(Peer::Group(group)) => group.photo().map(|photo| photo.photo_id.to_string()),
            Some(Peer::Channel(channel)) => channel.photo().map(|photo| photo.photo_id.to_string()),
            _ => None,
        },
        unread_mention: message.mentioned() && message.media_unread(),
        media_unread: message.media_unread(),
        sender_rank: match &message.raw {
            tl::enums::Message::Message(raw) => raw.from_rank.clone().unwrap_or_default(),
            _ => String::new(),
        },
        date: message.date().as_second(),
        text: service::text(message).unwrap_or_else(|| message.text().to_owned()),
        kind: info.kind.to_owned(),
        sticker_emoji: media::sticker_emoji(message),
        special_media: special_media_details(message),
        outgoing: message.outgoing(),
        protected: is_protected(message),
        expires: expires(message),
        // Telegram also stamps an edit date for changes it marks hidden
        // (reactions, for one); official clients do not say "edited" then.
        edited: message.edit_date().is_some() && !message.edit_hide(),
        // Forward attribution: Telegram sends either a display name
        // ("from_name", hidden senders) or a channel's "post_author"; a
        // plain user forward carries only `from_id`, which the front end
        // resolves against its dialog list.
        forward_from: match &message.raw {
            tl::enums::Message::Message(raw) => match raw.fwd_from.as_ref() {
                Some(tl::enums::MessageFwdHeader::Header(fwd)) => fwd
                    .saved_from_name
                    .as_ref()
                    .filter(|_| is_saved_chat)
                    .cloned()
                    .or_else(|| fwd.from_name.clone())
                    .or_else(|| fwd.post_author.clone())
                    .unwrap_or_default(),
                _ => String::new(),
            },
            _ => String::new(),
        },
        forward_id: match &message.raw {
            tl::enums::Message::Message(raw) => {
                let saved_from_peer_id = raw.fwd_from.as_ref().and_then(|header| match header {
                    tl::enums::MessageFwdHeader::Header(fwd) => {
                        fwd.saved_from_peer.as_ref().map(tl_peer_dialog_id)
                    }
                });
                let forward_from_id = raw.fwd_from.as_ref().and_then(|header| match header {
                    tl::enums::MessageFwdHeader::Header(fwd) => {
                        fwd.from_id.as_ref().map(tl_peer_dialog_id)
                    }
                });
                saved_origin_peer_id(
                    is_saved_chat,
                    raw.saved_peer_id.as_ref().map(tl_peer_dialog_id),
                    saved_from_peer_id,
                    forward_from_id,
                )
            }
            _ => 0,
        },
        send_state: cache::SendState::Sent,
        image_w,
        image_h,
        file_name: info.file_name,
        file_size: info.file_size,
        playable: info.file_ext.is_some(),
        duration: info.duration,
        waveform: info.waveform,
        track: info.track,
        buttons: buttons(message),
        grouped_id: message.grouped_id().map(|id| id.to_string()),
        reply_to_id: message.reply_to_message_id().or(quote_reply),
        entities: if message.action().is_some() {
            Vec::new()
        } else {
            message.fmt_entities().map(|list| entities(list)).unwrap_or_default()
        },
        web: match message.media() {
            Some(grammers_client::media::Media::WebPage(page)) => web_preview(&page.raw.webpage),
            _ => None,
        },
        reactions: match &message.raw {
            tl::enums::Message::Message(raw) => reactions(raw.reactions.as_ref()),
            _ => Vec::new(),
        },
        // A channel post with a discussion group: the comments under it, which
        // the client opens with `messages.getDiscussionMessage`. In a group:
        // how many messages answer this one (Telegram's "↩ 3").
        comments: match &message.raw {
            tl::enums::Message::Message(raw) => match &raw.replies {
                Some(tl::enums::MessageReplies::Replies(replies)) if replies.comments || !raw.post => replies.replies,
                _ => 0,
            },
            _ => 0,
        },
        // Channel posts ride the view counter on the message itself, so a
        // fresh history page already carries current counts.
        views: match &message.raw {
            tl::enums::Message::Message(raw) => raw.views.unwrap_or(0),
            _ => 0,
        },
        poll: media::poll_data(message),
    }
}

fn special_media_details(message: &Message) -> Option<SpecialMediaDetails> {
    use grammers_client::media::Media;

    let optional_text = |value: &str| {
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_owned())
    };
    match media::media_of(message)? {
        Media::Contact(contact) => {
            let name = [contact.first_name(), contact.last_name()]
                .into_iter()
                .filter(|part| !part.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            Some(SpecialMediaDetails::Contact {
                name: optional_text(&name),
                first_name: contact.first_name().trim().to_owned(),
                last_name: contact.last_name().trim().to_owned(),
                phone: contact.phone_number().trim().to_owned(),
                user_id: (contact.raw.user_id != 0).then_some(contact.raw.user_id),
            })
        }
        Media::Venue(venue) => Some(SpecialMediaDetails::Venue {
            title: optional_text(venue.title()),
            address: optional_text(venue.address()),
            latitude: venue.geo.as_ref().map(|g| g.latitue()),
            longitude: venue.geo.as_ref().map(|g| g.longitude()),
        }),
        Media::Geo(geo) => Some(SpecialMediaDetails::Location {
            latitude: geo.latitue(),
            longitude: geo.longitude(),
            live: false,
        }),
        Media::GeoLive(geo) => geo.geo.map(|point| SpecialMediaDetails::Location {
            latitude: point.latitue(),
            longitude: point.longitude(),
            live: true,
        }),
        Media::Dice(dice) => Some(SpecialMediaDetails::Dice {
            emoji: dice.emoji().to_owned(),
            value: (dice.value() > 0).then_some(dice.value()),
        }),
        _ => None,
    }
}

pub fn dialog_id(id: PeerId) -> i64 {
    id.bot_api_dialog_id().unwrap_or_default()
}

/// The inline keyboard of a message, row by row.
fn buttons(message: &Message) -> Vec<Vec<cache::InlineButton>> {
    use tl::enums::InlineButtonType as T;
    let Some(tl::enums::ReplyMarkup::ReplyInlineMarkup(markup)) = message.reply_markup() else {
        return Vec::new();
    };
    markup
        .rows
        .into_iter()
        .map(|row| {
            let tl::enums::KeyboardInlineButtonRow::Row(row) = row;
            row.buttons
                .into_iter()
                .map(|button| {
                    let tl::enums::KeyboardInlineButton::Button(button) = button;
                    let (kind, value) = match button.r#type {
                        T::Url(t) => ("url", t.url),
                        T::UrlAuth(t) => ("url", t.url),
                        T::WebView(t) => ("url", t.url),
                        T::Callback(t) if !t.requires_password => {
                            ("callback", t.data.iter().map(|b| format!("{b:02x}")).collect())
                        }
                        T::Copy(t) => ("copy", t.copy_text),
                        T::UserProfile(t) => ("user", t.user_id.to_string()),
                        _ => ("other", String::new()),
                    };
                    cache::InlineButton { text: button.text, kind: kind.to_owned(), value }
                })
                .collect()
        })
        .collect()
}

/// One-line text for the dialog list; "[kind]" when only the kind describes it.
pub fn preview(message: &Message) -> String {
    const MAX_CHARS: usize = 120;
    let text = service::text(message).unwrap_or_else(|| message.text().to_owned());
    let marks = message.fmt_entities().map(|list| entities(list)).unwrap_or_default();
    let text = cache::mask_spoilers(&text, &marks);
    let mut line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_CHARS)
        .collect();
    if line.trim().is_empty() {
        line = format!("[{}]", media::describe(message).kind);
    }
    line
}

#[cfg(test)]
mod save_tests {
    use super::{file_name, unique_path};

    #[test]
    fn names_are_cleaned_or_made_up() {
        assert_eq!(file_name("a/b:c?.zip", "document", None, 7), "a_b_c_.zip");
        assert_eq!(file_name("  ", "photo", Some("jpg"), 7), "photo_7.jpg");
        assert_eq!(file_name("", "document", None, 9), "file_9.bin");
    }

    #[test]
    fn existing_files_are_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("rustgram-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("x.txt"), b"1").unwrap();
        std::fs::write(dir.join("x (1).txt"), b"1").unwrap();
        assert_eq!(unique_path(&dir, "x.txt"), dir.join("x (2).txt"));
        assert_eq!(unique_path(&dir, "y"), dir.join("y"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod cache_tests {
    use super::trim_cache;

    #[test]
    fn oldest_files_go_first_and_the_new_one_stays() {
        let dir = std::env::temp_dir().join(format!("rustgram-trim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a", "b", "c"] {
            std::fs::write(dir.join(name), [0u8; 10]).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        trim_cache(&dir, 15, &dir.join("c"));
        assert!(!dir.join("a").exists());
        assert!(!dir.join("b").exists());
        assert!(dir.join("c").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod reactions_tests {
    use super::reaction_peers;
    use grammers_client::tl;
    use grammers_session::types::PeerId;

    fn fixture_user(id: i64, first: &str, last: Option<&str>, photo: Option<i64>) -> tl::enums::User {
        tl::enums::User::User(tl::types::User {
            is_self: false,
            contact: false,
            mutual_contact: false,
            deleted: false,
            bot: false,
            bot_chat_history: false,
            bot_nochats: false,
            verified: false,
            restricted: false,
            min: false,
            bot_inline_geo: false,
            support: false,
            scam: false,
            apply_min_photo: false,
            fake: false,
            bot_attach_menu: false,
            premium: false,
            attach_menu_enabled: false,
            bot_can_edit: false,
            close_friend: false,
            stories_hidden: false,
            stories_unavailable: false,
            contact_require_premium: false,
            bot_business: false,
            bot_has_main_app: false,
            bot_forum_view: false,
            bot_forum_can_manage_topics: false,
            bot_can_manage_bots: false,
            bot_guestchat: false,
            bot_guard: false,
            bot_forum_sidebar: false,
            id,
            access_hash: None,
            first_name: Some(first.to_owned()),
            last_name: last.map(str::to_owned),
            username: None,
            phone: None,
            photo: photo.map(|photo_id| {
                tl::enums::UserProfilePhoto::Photo(tl::types::UserProfilePhoto {
                    has_video: false,
                    personal: false,
                    photo_id,
                    stripped_thumb: None,
                    dc_id: 2,
                })
            }),
            status: None,
            bot_info_version: None,
            restriction_reason: None,
            bot_inline_placeholder: None,
            lang_code: None,
            usernames: None,
            stories_max_id: None,
            color: None,
            profile_color: None,
            emoji_status: None,
            bot_active_users: None,
            bot_verification_icon: None,
            send_paid_messages_stars: None,
            linked_community_id: None,
        })
    }

    fn fixture_reactions(entries: &[(i64, &str, bool, i32)]) -> tl::enums::MessageReactions {
        tl::enums::MessageReactions::Reactions(tl::types::MessageReactions {
            min: false,
            can_see_list: true,
            reactions_as_tags: false,
            results: Vec::new(),
            recent_reactions: Some(
                entries
                    .iter()
                    .map(|(user_id, emoticon, mine, date)| {
                        tl::enums::MessagePeerReaction::Reaction(tl::types::MessagePeerReaction {
                            big: false,
                            unread: false,
                            my: *mine,
                            peer_id: tl::enums::Peer::User(tl::types::PeerUser { user_id: *user_id }),
                            date: *date,
                            reaction: tl::enums::Reaction::Emoji(tl::types::ReactionEmoji {
                                emoticon: (*emoticon).to_owned(),
                            }),
                        })
                    })
                    .collect(),
            ),
            top_reactors: None,
        })
    }

    fn dialog_id_for(user_id: i64) -> i64 {
        super::dialog_id(PeerId::from(tl::types::PeerUser { user_id }))
    }

    #[test]
    fn recent_reactors_come_most_recent_first_with_names() {
        let users = vec![
            fixture_user(10, "Ana", Some("Souza"), Some(501)),
            fixture_user(11, "Beto", None, None),
        ];
        let reactions = fixture_reactions(&[(10, "👍", false, 100), (11, "🔥", true, 200)]);
        let peers = reaction_peers(Some(&reactions), &users, &[]);
        // The later reaction first, then the emoji it carries per peer.
        assert_eq!(peers.len(), 2);
        assert_eq!(peers[0].peer_id, dialog_id_for(11));
        assert_eq!(peers[0].name, "Beto");
        assert_eq!(peers[0].emoji, "🔥");
        assert!(peers[0].mine);
        assert_eq!(peers[1].peer_id, dialog_id_for(10));
        assert_eq!(peers[1].name, "Ana Souza");
        assert_eq!(peers[1].emoji, "👍");
        assert_eq!(peers[1].photo_id, "501");
        assert!(!peers[1].mine);
    }

    #[test]
    fn without_embedded_reactors_the_list_is_empty() {
        let mut reactions = fixture_reactions(&[(10, "👍", false, 100)]);
        let tl::enums::MessageReactions::Reactions(raw) = &mut reactions;
        raw.recent_reactions = None;
        let peers = reaction_peers(Some(&reactions), &[], &[]);
        assert!(peers.is_empty());
    }
}

#[cfg(test)]
mod mention_tests {
    use super::{input_mention_name_entity, tl};

    #[test]
    fn send_as_mention_resolves_to_input_entity_with_the_user_access_hash() {
        let entity = input_mention_name_entity(4, 3, 123, 456);
        let tl::enums::MessageEntity::InputMessageEntityMentionName(entity) = entity else {
            panic!("expected InputMessageEntityMentionName");
        };
        assert_eq!((entity.offset, entity.length), (4, 3));
        assert!(matches!(
            &entity.user_id,
            tl::enums::InputUser::User(user)
                if user.user_id == 123 && user.access_hash == 456
        ));
    }
}

#[cfg(test)]
mod dialog_permission_tests {
    use super::{member_can_pin_messages, send_permissions_from_banned_rights, tl};

    fn rights(
        send_messages: bool,
        send_plain: bool,
        send_media: bool,
        pin_messages: bool,
        until_date: i32,
    ) -> tl::enums::ChatBannedRights {
        tl::types::ChatBannedRights {
            view_messages: false,
            send_messages,
            send_media,
            send_stickers: false,
            send_gifs: false,
            send_games: false,
            send_inline: false,
            embed_links: false,
            send_polls: false,
            change_info: false,
            invite_users: false,
            pin_messages,
            manage_topics: false,
            send_photos: false,
            send_videos: false,
            send_roundvideos: false,
            send_audios: false,
            send_voices: false,
            send_docs: false,
            send_plain,
            edit_rank: false,
            send_reactions: false,
            manage_linked_peers: false,
            until_date,
        }
        .into()
    }

    #[test]
    fn group_pin_permission_respects_current_and_default_bans() {
        let default_ban = rights(false, false, false, true, 200);
        assert!(!member_can_pin_messages(None, Some(&default_ban), 100));

        let expired_ban = rights(false, false, false, true, 99);
        assert!(member_can_pin_messages(Some(&expired_ban), None, 100));

        let current_ban = rights(false, false, false, true, 200);
        assert!(!member_can_pin_messages(Some(&current_ban), None, 100));
    }

    #[test]
    fn plain_text_ban_keeps_media_available_and_expires() {
        let ban = rights(false, true, false, false, 2_000);
        assert_eq!(
            send_permissions_from_banned_rights(Some(&ban), None, false, 1_000),
            (true, false, true, true),
        );
        assert_eq!(
            send_permissions_from_banned_rights(Some(&ban), None, false, 2_000),
            (true, true, true, true),
        );

        let permanent = rights(false, true, false, false, 0);
        assert_eq!(
            send_permissions_from_banned_rights(None, Some(&permanent), false, 1_000),
            (true, false, true, true),
        );
    }

    #[test]
    fn global_send_ban_blocks_text_and_media_but_admin_bypasses_it() {
        let ban = rights(true, false, false, false, 2_000);
        assert_eq!(
            send_permissions_from_banned_rights(Some(&ban), None, false, 1_000),
            (false, false, false, false),
        );
        assert_eq!(
            send_permissions_from_banned_rights(Some(&ban), None, true, 1_000),
            (true, true, true, true),
        );
    }

    #[test]
    fn media_ban_does_not_disable_plain_text() {
        let ban = rights(false, false, true, false, 2_000);
        assert_eq!(
            send_permissions_from_banned_rights(Some(&ban), None, false, 1_000),
            (true, true, false, false),
        );
    }

    #[test]
    fn lone_poll_ban_keeps_other_media() {
        let tl::enums::ChatBannedRights::Rights(mut ban) = rights(false, false, false, false, 0);
        ban.send_polls = true;
        let ban = ban.into();
        assert_eq!(
            send_permissions_from_banned_rights(Some(&ban), None, false, 1_000),
            (true, true, true, false),
        );
        assert_eq!(
            send_permissions_from_banned_rights(None, Some(&ban), true, 1_000),
            (true, true, true, true),
        );
    }
}

#[cfg(test)]
mod poll_vote_validation_tests {
    use super::validate_poll_vote_options;

    #[test]
    fn rejects_invalid_duplicate_and_multiple_answers_on_single_choice_polls() {
        assert_eq!(
            validate_poll_vote_options(&[3], 3, true, false).unwrap_err().code,
            "POLL_OPTION_INVALID"
        );
        assert_eq!(
            validate_poll_vote_options(&[1, 1], 3, true, false).unwrap_err().code,
            "POLL_OPTION_DUPLICATE"
        );
        assert_eq!(
            validate_poll_vote_options(&[0, 1], 3, false, false)
                .unwrap_err()
                .code,
            "POLL_OPTIONS_INVALID"
        );
    }

    #[test]
    fn empty_vote_is_allowed_only_when_revoting_is_enabled() {
        assert!(validate_poll_vote_options(&[], 3, true, false).is_ok());
        assert_eq!(
            validate_poll_vote_options(&[], 3, true, true)
                .unwrap_err()
                .code,
            "POLL_REVOTING_DISABLED"
        );
    }
}

#[cfg(test)]
mod message_peer_ownership_tests {
    use super::{dialog_id, message_belongs_to_peer};
    use grammers_client::tl;
    use grammers_session::types::PeerId;

    #[test]
    fn cross_peer_message_ownership_rejects_foreign_dialog_ids() {
        let user_a = dialog_id(PeerId::from(tl::enums::Peer::User(tl::types::PeerUser {
            user_id: 101,
        })));
        let user_b = dialog_id(PeerId::from(tl::enums::Peer::User(tl::types::PeerUser {
            user_id: 303,
        })));
        let group_c = dialog_id(PeerId::from(tl::enums::Peer::Chat(tl::types::PeerChat {
            chat_id: 202,
        })));
        assert!(message_belongs_to_peer(user_a, user_a));
        assert!(!message_belongs_to_peer(user_b, user_a));
        assert!(!message_belongs_to_peer(group_c, user_a));
    }
}

#[cfg(test)]
mod forum_topic_send_tests {
    use super::topic_reply_header;
    use grammers_client::tl;

    #[test]
    fn reply_header_keeps_selected_thread_root_and_reply_target() {
        let tl::enums::InputReplyTo::Message(reply) = topic_reply_header(71, 94) else { panic!("message reply expected") };
        assert_eq!(reply.top_msg_id, Some(71));
        assert_eq!(reply.reply_to_msg_id, 94);
    }

    #[test]
    fn first_topic_message_targets_the_topic_root() {
        let tl::enums::InputReplyTo::Message(reply) = topic_reply_header(71, 71) else { panic!("message reply expected") };
        assert_eq!(reply.top_msg_id, Some(71));
        assert_eq!(reply.reply_to_msg_id, 71);
    }
}

#[cfg(test)]
mod link_preview_tests {
    use super::*;

    #[tokio::test]
    async fn a_finished_page_updates_only_the_messages_waiting_for_it() {
        let session = std::sync::Arc::new(grammers_session::storages::MemorySession::default());
        let pool = grammers_client::SenderPool::new(session, 1);
        let client = Client::new(pool.handle);
        let peer = PeerId::user_unchecked(70_001);
        let sent = |id: i32| {
            let updates = tl::types::UpdateShortSentMessage {
                out: true,
                id,
                pts: 0,
                pts_count: 0,
                date: 1,
                media: Some(tl::enums::MessageMedia::WebPage(tl::types::MessageMediaWebPage {
                    force_large_media: false,
                    force_small_media: false,
                    manual: false,
                    safe: false,
                    webpage: tl::types::WebPagePending { id: 9_001, url: None, date: 1 }.into(),
                })),
                entities: None,
                ttl_period: None,
            };
            let peer = PeerRef { id: peer, auth: Default::default() };
            Message::from_raw_short_updates(&client, updates, "a.com".into(), peer)
        };
        for id in [1, 2, 3] {
            assert!(message_row(&sent(id), 70_001).web.is_none());
        }
        forget_pending_pages(None, &[2]);
        forget_pending_pages(Some(-1), &[3]);
        let page = |id| -> tl::enums::WebPage { tl::types::WebPageEmpty { id, url: None }.into() };
        assert!(resolve_pending_page(&page(9_002)).is_empty());
        let found = resolve_pending_page(&page(9_001));
        assert_eq!(found.iter().map(Message::id).collect::<Vec<_>>(), [1, 3]);
        assert!(resolve_pending_page(&page(9_001)).is_empty(), "each message is updated once");
    }
}

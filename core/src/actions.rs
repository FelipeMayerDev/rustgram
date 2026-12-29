//! What the context menus do to chats and messages: pin, archive, mute,
//! mark unread, clear, delete; react, reply, edit, forward, pin, delete.

use grammers_client::message::InputReactions;
use grammers_client::tl;
use grammers_session::types::{PeerKind, PeerRef};
use ring::rand::{SecureRandom, SystemRandom};
use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::collections::VecDeque;

use crate::chats::{self, resolve_peer, with_db};
use crate::error::UiError;
use crate::store::chats::{self as cache, MessageRow};
use crate::tg::Telegram;

/// Telegram's fixed ID of the Archive folder.
const ARCHIVE_FOLDER: i32 = 1;

fn dialog_peer(peer: &PeerRef) -> tl::enums::InputDialogPeer {
    tl::types::InputDialogPeer { peer: peer.into() }.into()
}

/// The paged walk buffers rows ahead; after a local change to the list they
/// are stale and would undo it, so the next page starts over.
async fn restart_dialog_walk(tg: &Telegram) {
    *tg.dialog_cursor.lock().await = None;
}

pub async fn pin_dialog(tg: &Telegram, peer_id: i64, pinned: bool) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let request = tl::functions::messages::ToggleDialogPin {
        pinned,
        peer: dialog_peer(&peer),
    };
    handles.client.invoke(&request).await?;
    restart_dialog_walk(tg).await;
    with_db(&handles.db, |conn| cache::set_pinned(conn, peer_id, pinned))
}

/// The "unread" mark of a chat, which official clients set by hand.
pub async fn mark_unread(tg: &Telegram, peer_id: i64, unread: bool) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let request = tl::functions::messages::MarkDialogUnread {
        unread,
        parent_peer: None,
        peer: dialog_peer(&peer),
    };
    handles.client.invoke(&request).await?;
    Ok(())
}

pub async fn archive(tg: &Telegram, peer_id: i64, archived: bool) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let request = tl::functions::folders::EditPeerFolders {
        folder_peers: vec![
            tl::types::InputFolderPeer {
                peer: (&peer).into(),
                folder_id: if archived { ARCHIVE_FOLDER } else { 0 },
            }
            .into(),
        ],
    };
    handles.client.invoke(&request).await?;
    restart_dialog_walk(tg).await;
    with_db(&handles.db, |conn| cache::set_archived(conn, peer_id, archived))
}

/// Empties the chat for the user only. Not available for channels.
pub async fn clear_history(tg: &Telegram, peer_id: i64) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    if peer.id.kind() == PeerKind::Channel {
        return Err(UiError::new("CHANNEL_INVALID", "channels cannot be cleared"));
    }
    let request = tl::functions::messages::DeleteHistory {
        just_clear: true,
        revoke: false,
        peer: (&peer).into(),
        max_id: 0,
        min_date: None,
        max_date: None,
    };
    // Large chats are cleared in steps; repeat until nothing is left.
    for _ in 0..50 {
        let tl::enums::messages::AffectedHistory::History(done) =
            handles.client.invoke(&request).await?;
        if done.offset <= 0 {
            break;
        }
    }
    restart_dialog_walk(tg).await;
    with_db(&handles.db, |conn| cache::forget_chat(conn, peer_id))?;
    Ok(())
}

/// Removes the chat from the list: leaves groups and channels, deletes the
/// history of a private chat for the user.
pub async fn delete_chat(tg: &Telegram, peer_id: i64) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    handles.client.delete_dialog(peer).await?;
    restart_dialog_walk(tg).await;
    with_db(&handles.db, |conn| cache::forget_chat(conn, peer_id))?;
    Ok(())
}

/// Tells the other side the user is typing, as official clients do. Telegram
/// shows it for about six seconds; the window repeats it while typing.
pub async fn set_typing(tg: &Telegram, peer_id: i64) -> Result<(), UiError> {
    if crate::chats::ghost_mode() {
        return Ok(());
    }
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let request = tl::functions::messages::SetTyping {
        peer: (&peer).into(),
        top_msg_id: None,
        action: tl::enums::SendMessageAction::SendMessageTypingAction,
    };
    handles.client.invoke(&request).await?;
    Ok(())
}

/// Translates one message (`messages.translateText`) into `to_lang`.
pub async fn translate_message(
    tg: &Telegram,
    peer_id: i64,
    message_id: i32,
    to_lang: &str,
) -> Result<String, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let request = tl::functions::messages::TranslateText {
        peer: Some((&peer).into()),
        id: Some(vec![message_id]),
        text: None,
        to_lang: to_lang.to_owned(),
        tone: None,
    };
    let tl::enums::messages::TranslatedText::TranslateResult(result) =
        handles.client.invoke(&request).await?;
    Ok(result
        .result
        .into_iter()
        .map(|tl::enums::TextWithEntities::Entities(t)| t.text)
        .collect::<Vec<_>>()
        .join("\n"))
}

/// Sets a single reaction, or clears the selection when `emoji` is empty.
pub async fn react(tg: &Telegram, peer_id: i64, message_id: i32, emoji: &str) -> Result<(), UiError> {
    let emojis = if emoji.is_empty() {
        Vec::new()
    } else {
        vec![emoji.to_owned()]
    };
    react_selection(tg, peer_id, message_id, &emojis).await
}

/// Sets the user's complete reaction selection for a message.
pub async fn react_selection(
    tg: &Telegram,
    peer_id: i64,
    message_id: i32,
    emojis: &[String],
) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let mut reactions = Vec::with_capacity(emojis.len());
    for emoji in emojis {
        // Telegram names its reactions without the "emoji presentation" mark
        // that keyboards and pickers add (the red heart is the usual victim).
        let emoji = emoji.replace('\u{fe0f}', "");
        // A custom emoji already under the message can be added by anyone; it
        // is named "custom:<document ID>" (see `chats::reactions`).
        if emoji == "paid" {
            return Err(UiError::new("REACTION_INVALID", "paid reactions are not sent"));
        }
        let reaction = match emoji
            .strip_prefix("custom:")
            .and_then(|id| id.parse::<i64>().ok())
        {
            Some(document_id) => {
                tl::enums::Reaction::CustomEmoji(tl::types::ReactionCustomEmoji { document_id })
            }
            None => tl::enums::Reaction::Emoji(tl::types::ReactionEmoji { emoticon: emoji }),
        };
        reactions.push(reaction);
    }
    handles
        .client
        .send_reactions(peer, message_id, InputReactions::from(reactions))
        .await?;
    Ok(())
}

/// The account's configured per-message reaction cap. Telegram publishes the
/// default and Premium limits in appConfig; callers cache this for a session.
pub async fn reaction_user_max(tg: &Telegram) -> Result<usize, UiError> {
    let handles = tg.handles().await?;
    let response = handles
        .client
        .invoke(&tl::functions::help::GetAppConfig { hash: 0 })
        .await?;
    let tl::enums::help::AppConfig::Config(config) = response else {
        return Err(UiError::new(
            "REACTION_CONFIG",
            "reaction configuration is unavailable",
        ));
    };
    let default_limit = json_number(&config.config, "reactions_user_max_default")
        .and_then(|value| usize::try_from(value).ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| UiError::new("REACTION_CONFIG", "default reaction limit is unavailable"))?;
    let me = handles.client.get_me().await?;
    let premium = matches!(me.raw, tl::enums::User::User(user) if user.premium);
    Ok(if premium {
        json_number(&config.config, "reactions_user_max_premium")
            .and_then(|value| usize::try_from(value).ok())
            .filter(|value| *value > 0)
            .unwrap_or(default_limit)
    } else {
        default_limit
    })
}

fn json_number(value: &tl::enums::Jsonvalue, key: &str) -> Option<u64> {
    let tl::enums::Jsonvalue::JsonObject(object) = value else {
        return None;
    };
    object.value.iter().find_map(|entry| {
        let tl::enums::JsonobjectValue::JsonObjectValue(entry) = entry;
        if entry.key != key {
            return None;
        }
        let tl::enums::Jsonvalue::JsonNumber(number) = &entry.value else {
            return None;
        };
        u64::try_from(number.value as i64).ok()
    })
}

/// The reactions a chat allows: `None` when any emoji goes, otherwise the
/// list its admins chose (empty when reactions are switched off).
pub async fn allowed_reactions(tg: &Telegram, peer_id: i64) -> Result<Option<Vec<String>>, UiError> {
    use tl::enums::{ChatFull, ChatReactions};

    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let available = match peer.id.kind() {
        PeerKind::User => return Ok(None),
        PeerKind::Chat => {
            let request = tl::functions::messages::GetFullChat {
                chat_id: peer.id.bare_id().unwrap_or_default(),
            };
            let tl::enums::messages::ChatFull::Full(full) = handles.client.invoke(&request).await?;
            match full.full_chat {
                ChatFull::Full(chat) => chat.available_reactions,
                ChatFull::ChannelFull(channel) => channel.available_reactions,
                _ => None,
            }
        }
        PeerKind::Channel => {
            let request = tl::functions::channels::GetFullChannel {
                channel: (&peer).into(),
            };
            let tl::enums::messages::ChatFull::Full(full) = handles.client.invoke(&request).await?;
            match full.full_chat {
                ChatFull::Full(chat) => chat.available_reactions,
                ChatFull::ChannelFull(channel) => channel.available_reactions,
                _ => None,
            }
        }
    };
    Ok(match available {
        Some(ChatReactions::All(_)) => None,
        Some(ChatReactions::Some(some)) => Some(
            some.reactions
                .into_iter()
                .filter_map(|reaction| match reaction {
                    tl::enums::Reaction::Emoji(emoji) => Some(emoji.emoticon),
                    _ => None,
                })
                .collect(),
        ),
        Some(ChatReactions::None) | None => Some(Vec::new()),
    })
}

/// The server's active standard reactions for the expanded menu.
pub async fn standard_reactions(tg: &Telegram) -> Result<Vec<String>, UiError> {
    let handles = tg.handles().await?;
    let result = handles.client.invoke(&tl::functions::messages::GetAvailableReactions { hash: 0 }).await?;
    let tl::enums::messages::AvailableReactions::Reactions(result) = result else {
        return Ok(Vec::new());
    };
    Ok(result.reactions.into_iter().filter_map(|reaction| {
        let tl::enums::AvailableReaction::Reaction(reaction) = reaction;
        (!reaction.inactive && !reaction.premium).then_some(reaction.reaction)
    }).collect())
}

/// Telegram chooses the public or members-only link for the conversation.
pub async fn message_link(tg: &Telegram, peer_id: i64, message_id: i32) -> Result<String, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    if peer.id.kind() != PeerKind::Channel {
        return Err(UiError::new(
            "NO_MESSAGE_LINK",
            "this conversation has no message links",
        ));
    }
    let tl::enums::ExportedMessageLink::Link(link) = handles
        .client
        .invoke(&tl::functions::channels::ExportMessageLink {
            channel: (&peer).into(),
            grouped: false,
            thread: false,
            id: message_id,
        })
        .await?;
    Ok(link.link)
}

#[derive(serde::Serialize)]
pub enum ReportStep {
    Choose {
        title: String,
        options: Vec<(String, Vec<u8>)>,
    },
    Comment {
        option: Vec<u8>,
        optional: bool,
    },
    Reported,
}

/// An empty option starts the flow. Later calls pass the selected option back unchanged.
/// `message_id` 0 reports the whole chat, like tdesktop's peer report.
pub async fn report_message(
    tg: &Telegram,
    peer_id: i64,
    message_id: i32,
    option: Vec<u8>,
    comment: String,
) -> Result<ReportStep, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let step = handles
        .client
        .invoke(&tl::functions::messages::Report {
            peer: peer.into(),
            id: if message_id == 0 {
                Vec::new()
            } else {
                vec![message_id]
            },
            option,
            message: comment,
        })
        .await?;
    Ok(match step {
        tl::enums::ReportResult::ChooseOption(step) => ReportStep::Choose {
            title: step.title,
            options: step
                .options
                .into_iter()
                .map(|option| {
                    let tl::enums::MessageReportOption::Option(option) = option;
                    (option.text, option.option)
                })
                .collect(),
        },
        tl::enums::ReportResult::AddComment(step) => ReportStep::Comment {
            option: step.option,
            optional: step.optional,
        },
        tl::enums::ReportResult::Reported => ReportStep::Reported,
    })
}

pub async fn edit_message(
    tg: &Telegram,
    peer_id: i64,
    message_id: i32,
    text: &str,
    link_preview: bool,
) -> Result<(), UiError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(UiError::new("MESSAGE_EMPTY", "message is empty"));
    }
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let (plain, entities) = crate::markup::parse(text);
    let message = grammers_client::message::InputMessage::new()
        .text(plain)
        .fmt_entities(entities)
        .link_preview(link_preview);
    handles.client.edit_message(peer, message_id, message).await?;
    Ok(())
}

/// Deletes messages, for everyone or only for the user. In channels and
/// supergroups deletion is always for everyone.
pub async fn delete_messages(
    tg: &Telegram,
    peer_id: i64,
    ids: &[i32],
    for_everyone: bool,
) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    if peer.id.kind() == PeerKind::Channel {
        handles.client.delete_messages(peer, ids).await?;
    } else {
        let request = tl::functions::messages::DeleteMessages {
            revoke: for_everyone,
            id: ids.to_vec(),
        };
        handles.client.invoke(&request).await?;
    }
    crate::chats::purge_deleted_media(&tg.cache_dir, &tg.recent_messages, Some(peer_id), ids);
    with_db(&handles.db, |conn| cache::delete_messages(conn, Some(peer_id), ids))?;
    Ok(())
}

/// What the supergroup delete box also does to the author of the deleted
/// messages (tdesktop's DeleteMessagesBox moderation checkboxes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Moderation {
    pub sender_id: i64,
    pub ban: bool,
    pub report_spam: bool,
    pub delete_all: bool,
}

/// Runs the checked moderation actions in tdesktop's order: ban, report
/// spam (with the deleted ids), then delete all of the sender's messages.
pub async fn moderate_participant(
    tg: &Telegram,
    peer_id: i64,
    ids: &[i32],
    moderation: Moderation,
) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let channel = resolve_peer(&handles, peer_id).await?;
    let participant = resolve_peer(&handles, moderation.sender_id).await?;
    if moderation.ban {
        // tdesktop's ChatParticipants::kick: view_messages banned forever.
        let banned_rights = tl::types::ChatBannedRights {
            view_messages: true,
            send_messages: false,
            send_media: false,
            send_stickers: false,
            send_gifs: false,
            send_games: false,
            send_inline: false,
            embed_links: false,
            send_polls: false,
            change_info: false,
            invite_users: false,
            pin_messages: false,
            manage_topics: false,
            send_photos: false,
            send_videos: false,
            send_roundvideos: false,
            send_audios: false,
            send_voices: false,
            send_docs: false,
            send_plain: false,
            edit_rank: false,
            send_reactions: false,
            manage_linked_peers: false,
            until_date: 0,
        }
        .into();
        handles
            .client
            .invoke(&tl::functions::channels::EditBanned {
                channel: (&channel).into(),
                participant: (&participant).into(),
                banned_rights,
            })
            .await?;
    }
    if moderation.report_spam {
        handles
            .client
            .invoke(&tl::functions::channels::ReportSpam {
                channel: (&channel).into(),
                participant: (&participant).into(),
                id: ids.to_vec(),
            })
            .await?;
    }
    if moderation.delete_all {
        // tdesktop's deleteAllFromParticipantSend: repeat while the server
        // reports a positive offset (more history left to delete).
        loop {
            let tl::enums::messages::AffectedHistory::History(affected) = handles
                .client
                .invoke(&tl::functions::channels::DeleteParticipantHistory {
                    channel: (&channel).into(),
                    participant: (&participant).into(),
                })
                .await?;
            if affected.offset <= 0 {
                break;
            }
        }
    }
    Ok(())
}

pub async fn pin_message(
    tg: &Telegram,
    peer_id: i64,
    message_id: i32,
    pinned: bool,
) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    if pinned {
        handles.client.pin_message(peer, message_id).await?;
    } else {
        handles.client.unpin_message(peer, message_id).await?;
    }
    Ok(())
}

/// Forwards messages into another chat and returns them as they appear there.
pub async fn forward(
    tg: &Telegram,
    from_peer_id: i64,
    ids: &[i32],
    to_peer_id: i64,
) -> Result<Vec<MessageRow>, UiError> {
    forward_with_options(tg, from_peer_id, ids, to_peer_id, false, false).await
}

/// Forwards messages and optionally hides the original sender's identity or
/// notifies recipients (`silent`).
pub async fn forward_with_options(
    tg: &Telegram,
    from_peer_id: i64,
    ids: &[i32],
    to_peer_id: i64,
    drop_author: bool,
    silent: bool,
) -> Result<Vec<MessageRow>, UiError> {
    if ids.is_empty() {
        return Err(UiError::new("NO_MESSAGES", "select at least one message to forward"));
    }
    let handles = tg.handles().await?;
    let source = resolve_peer(&handles, from_peer_id).await?;
    let destination = resolve_peer(&handles, to_peer_id).await?;
    // The UI flag is only fresh while its history row is loaded. Recheck on
    // Telegram immediately before either forwarding path so stale cache data
    // cannot bypass content protection.
    let originals = handles.client.get_messages_by_id(source, ids).await?;
    if originals.iter().flatten().any(chats::is_protected) {
        return Err(UiError::new(
            "PROTECTED_CONTENT",
            "Telegram does not allow forwarding protected messages",
        ));
    }
    // One construction serves both paths, so `silent` applies with and
    // without `drop_author` (`Client::forward_messages` hardcodes
    // `silent: false`).
    let random_ids = forwarding_random_ids(ids.len())?;
    let request = tl::functions::messages::ForwardMessages {
        silent,
        background: false,
        with_my_score: false,
        drop_author,
        drop_media_captions: false,
        noforwards: false,
        allow_paid_floodskip: false,
        from_ephemeral: false,
        from_peer: (&source).into(),
        id: ids.to_vec(),
        random_id: random_ids.clone(),
        to_peer: (&destination).into(),
        top_msg_id: None,
        reply_to: None,
        schedule_date: None,
        schedule_repeat_period: None,
        send_as: None,
        quick_reply_shortcut: None,
        effect: None,
        video_timestamp: None,
        allow_paid_stars: None,
        suggested_post: None,
    };
    let updates = handles.client.invoke(&request).await?;
    let updates = match updates {
        tl::enums::Updates::Updates(updates) => updates.updates,
        tl::enums::Updates::Combined(updates) => updates.updates,
        _ => Vec::new(),
    };
    let sent_ids: Vec<i32> = random_ids
        .iter()
        .zip(ids)
        .filter_map(|(random_id, original)| {
            let sent = updates.iter().find_map(|update| match update {
                tl::enums::Update::MessageId(message_id)
                    if message_id.random_id == *random_id =>
                {
                    Some(message_id.id)
                }
                _ => None,
            })?;
            chats::link_cached_media(&tg.cache_dir, (from_peer_id, *original), (to_peer_id, sent));
            Some(sent)
        })
        .collect();
    let sent = if sent_ids.is_empty() {
        Vec::new()
    } else {
        handles
            .client
            .get_messages_by_id(destination, &sent_ids)
            .await?
    };
    let rows: Vec<MessageRow> = sent
        .into_iter()
        .flatten()
        .map(|message| chats::message_row(&message, to_peer_id))
        .collect();
    with_db(&handles.db, |conn| cache::save_sent_messages(conn, &rows))?;
    Ok(rows)
}

fn forwarding_random_ids(count: usize) -> Result<Vec<i64>, UiError> {
    let rng = SystemRandom::new();
    let mut ids = Vec::with_capacity(count);
    while ids.len() < count {
        let mut bytes = [0; 8];
        rng.fill(&mut bytes)
            .map_err(|_| UiError::new("RANDOM_FAILED", "could not generate a message ID"))?;
        let id = i64::from_le_bytes(bytes);
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

/// One row of the contacts list.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Contact {
    /// Also the ID of the private chat with them.
    pub id: i64,
    pub title: String,
    pub username: Option<String>,
    /// What the contact shares of their phone number ("5511…"), if any.
    pub phone: Option<String>,
    pub photo_id: Option<String>,
    pub presence: Option<cache::Presence>,
}

/// The user's contacts, online ones first, then by name. Their peers are
/// remembered in the session so a chat with any of them can be opened even
/// when there is no conversation yet.
pub async fn contacts(tg: &Telegram) -> Result<Vec<Contact>, UiError> {
    use grammers_session::Session;
    use grammers_session::types::{PeerId, PeerInfo};

    let handles = tg.handles().await?;
    let request = tl::functions::contacts::GetContacts { hash: 0 };
    let tl::enums::contacts::Contacts::Contacts(found) = handles.client.invoke(&request).await?
    else {
        return Ok(Vec::new());
    };
    handles
        .session
        .cache_peers(found.users.iter().cloned().map(PeerInfo::from).collect())
        .await
        .map_err(UiError::internal)?;

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default();
    let mut list: Vec<Contact> = found
        .users
        .into_iter()
        .filter_map(|user| match user {
            tl::enums::User::User(user) if !user.is_self && !user.deleted => Some(user),
            _ => None,
        })
        .filter_map(|user| {
            let id = chats::dialog_id(PeerId::user(user.id)?);
            let title = [user.first_name.as_deref(), user.last_name.as_deref()]
                .into_iter()
                .flatten()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let photo_id = match &user.photo {
                Some(tl::enums::UserProfilePhoto::Photo(photo)) => Some(photo.photo_id.to_string()),
                _ => None,
            };
            let presence = user.status.as_ref().map(chats::presence);
            Some(Contact {
                id,
                title,
                username: user.username.filter(|username| !username.is_empty()),
                phone: user.phone.filter(|phone| !phone.is_empty()),
                photo_id,
                presence,
            })
        })
        .collect();
    let online = |contact: &Contact| {
        contact
            .presence
            .as_ref()
            .is_some_and(|p| p.kind == "online" && p.at > now)
    };
    list.sort_by(|a, b| {
        online(b)
            .cmp(&online(a))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    Ok(list)
}

/// Largest file sent from the window in one go. The bytes pass through
/// memory once, so this bounds the peak; Telegram itself allows 2 GB.
const MAX_SEND_BYTES: usize = 512 * 1024 * 1024;

/// Counts bytes as the uploader reads them, to report progress.
struct Counting<R> {
    inner: R,
    read: u64,
    reported: u64,
    report: Box<dyn Fn(u64) + Send>,
    cancelled: Box<dyn Fn() -> bool + Send>,
}

impl<R: tokio::io::AsyncRead + Unpin> tokio::io::AsyncRead for Counting<R> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        if (self.cancelled)() {
            return std::task::Poll::Ready(Err(std::io::Error::other("upload cancelled")));
        }
        let before = buf.filled().len();
        let poll = std::pin::Pin::new(&mut self.inner).poll_read(cx, buf);
        let now = buf.filled().len();
        if now > before {
            self.read += (now - before) as u64;
            // Every 256 KB is plenty for a smooth bar.
            if self.read - self.reported >= 256 * 1024 {
                self.reported = self.read;
                (self.report)(self.read);
            }
        }
        poll
    }
}

/// What the window asks for when sending a file.
pub struct OutgoingFile {
    pub peer_id: i64,
    pub name: String,
    pub caption: String,
    pub reply_to: Option<i32>,
    /// Send a picture compressed as a photo rather than as a file.
    pub as_photo: bool,
    /// Ties upload progress events to this file.
    pub token: String,
    /// For a video the window could read: seconds, width, height. With it
    /// the file is sent as a playable video rather than as a plain file.
    pub video: Option<(u64, i32, i32)>,
}

/// Uploads `bytes` and sends them as a photo or a document.
pub async fn send_file(
    tg: &Telegram,
    file: OutgoingFile,
    bytes: Vec<u8>,
) -> Result<MessageRow, UiError> {
    send_file_with_thumb_as(tg, file, bytes, None, None, false).await
}

/// Uploads and sends a file from the composer as an allowed channel identity.
pub async fn send_file_as(
    tg: &Telegram,
    file: OutgoingFile,
    bytes: Vec<u8>,
    send_as_id: i64,
) -> Result<MessageRow, UiError> {
    send_file_with_thumb_as(tg, file, bytes, None, Some(send_as_id), false).await
}

/// Like [`send_file`]; `thumb` is a small JPEG shown as the preview of a
/// video (ignored for photos and plain files).
pub async fn send_file_with_thumb(
    tg: &Telegram,
    file: OutgoingFile,
    bytes: Vec<u8>,
    thumb: Option<Vec<u8>>,
) -> Result<MessageRow, UiError> {
    send_file_with_thumb_as(tg, file, bytes, thumb, None, false).await
}

/// Like [`send_file_with_thumb`], with an optional allowed channel identity;
/// `silent` sends without notifying recipients.
pub async fn send_file_with_thumb_as(
    tg: &Telegram,
    file: OutgoingFile,
    bytes: Vec<u8>,
    thumb: Option<Vec<u8>>,
    send_as_id: Option<i64>,
    silent: bool,
) -> Result<MessageRow, UiError> {
    use grammers_client::message::InputMessage;

    if file.caption.encode_utf16().count() > 1024 {
        return Err(UiError::new("CAPTION_TOO_LONG", "the caption is too long"));
    }
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, file.peer_id).await?;
    let uploaded = upload(tg, &handles, &file.name, &file.token, bytes).await?;
    let thumb = match thumb.filter(|_| !file.as_photo && file.video.is_some()) {
        Some(bytes) => Some(upload(tg, &handles, "thumb.jpg", &format!("{}#thumb", file.token), bytes).await?),
        None => None,
    };

    let (caption, entities) = crate::markup::parse(file.caption.trim());
    if let Some(send_as_id) = send_as_id {
        let media = if file.as_photo {
            tl::types::InputMediaUploadedPhoto {
                spoiler: false,
                file: uploaded.raw,
                stickers: None,
                ttl_seconds: None,
                live_photo: false,
                video: None,
            }
            .into()
        } else {
            let mime_type = mime_guess::from_path(&file.name)
                .first()
                .map(|mime| mime.essence_str().to_owned())
                .unwrap_or_else(|| "application/octet-stream".to_owned());
            let mut attributes: Vec<tl::enums::DocumentAttribute> = vec![
                grammers_client::media::Attribute::FileName(file.name.clone()).into(),
            ];
            if let Some((seconds, w, h)) = file.video {
                attributes.push(
                    grammers_client::media::Attribute::Video {
                        round_message: false,
                        supports_streaming: true,
                        duration: std::time::Duration::from_secs(seconds),
                        w,
                        h,
                    }
                    .into(),
                );
            }
            tl::types::InputMediaUploadedDocument {
                nosound_video: false,
                force_file: false,
                spoiler: false,
                file: uploaded.raw,
                thumb: thumb.map(|thumb| thumb.raw),
                mime_type,
                attributes,
                stickers: None,
                ttl_seconds: None,
                video_cover: None,
                video_timestamp: None,
            }
            .into()
        };
        return send_media_with_send_as(
            &handles,
            file.peer_id,
            peer,
            file.reply_to,
            media,
            caption,
            entities,
            send_as_id,
            silent,
        )
        .await;
    }
    let message = InputMessage::new()
        .text(caption)
        .fmt_entities(entities)
        .reply_to(file.reply_to)
        .silent(silent);
    let message = if file.as_photo {
        message.photo(uploaded)
    } else if let Some((seconds, w, h)) = file.video {
        // Without this attribute Telegram files the upload under documents:
        // no inline player, no preview, in every client.
        let message = message
            .document(uploaded)
            .attribute(grammers_client::media::Attribute::Video {
                round_message: false,
                supports_streaming: true,
                duration: std::time::Duration::from_secs(seconds),
                w,
                h,
            });
        match thumb {
            Some(thumb) => message.thumbnail(thumb),
            None => message,
        }
    } else {
        message.document(uploaded)
    };
    send_and_cache(&handles, file.peer_id, peer, message).await
}

/// Uploads an Ogg Opus recording as an inline voice message.
pub async fn send_voice(
    tg: &Telegram,
    peer_id: i64,
    reply_to: Option<i32>,
    bytes: Vec<u8>,
    duration: std::time::Duration,
    waveform: Vec<u8>,
) -> Result<MessageRow, UiError> {
    send_voice_as(tg, peer_id, reply_to, bytes, duration, waveform, None, false).await
}

/// Sends an Ogg Opus voice note as an allowed channel identity when supplied;
/// `silent` sends without notifying recipients.
pub async fn send_voice_as(
    tg: &Telegram,
    peer_id: i64,
    reply_to: Option<i32>,
    bytes: Vec<u8>,
    duration: std::time::Duration,
    waveform: Vec<u8>,
    send_as_id: Option<i64>,
    silent: bool,
) -> Result<MessageRow, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let uploaded = upload(tg, &handles, "voice.ogg", "", bytes).await?;
    if let Some(send_as_id) = send_as_id {
        let media = tl::types::InputMediaUploadedDocument {
            nosound_video: false,
            force_file: false,
            spoiler: false,
            file: uploaded.raw,
            thumb: None,
            mime_type: "audio/ogg".to_owned(),
            attributes: vec![
                grammers_client::media::Attribute::FileName("voice.ogg".to_owned()).into(),
                grammers_client::media::Attribute::Voice {
                    duration,
                    waveform: Some(waveform),
                }
                .into(),
            ],
            stickers: None,
            ttl_seconds: None,
            video_cover: None,
            video_timestamp: None,
        }
        .into();
        return send_media_with_send_as(
            &handles,
            peer_id,
            peer,
            reply_to,
            media,
            String::new(),
            Vec::new(),
            send_as_id,
            silent,
        )
        .await;
    }
    let message = grammers_client::message::InputMessage::new()
        .reply_to(reply_to)
        .document(uploaded)
        .mime_type("audio/ogg")
        .attribute(grammers_client::media::Attribute::Voice { duration, waveform: Some(waveform) })
        .silent(silent);
    send_and_cache(&handles, peer_id, peer, message).await
}

/// Voice-to-text for the "Aa" chip on voice bubbles: Telegram transcribes
/// the audio and returns the text (`messages.transcribeAudio`).
/// # ponytail: a `pending` response carries partial text and the rest arrives
/// via `updateTranscribedAudio`, which we don't correlate; voice notes are
/// short enough that the RPC answer is the whole transcript in practice.
pub async fn transcribe_voice(tg: &Telegram, peer_id: i64, msg_id: i32) -> Result<String, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let request = tl::functions::messages::TranscribeAudio {
        peer: (&peer).into(),
        msg_id,
    };
    let tl::enums::messages::TranscribedAudio::Audio(audio) = handles.client.invoke(&request).await?;
    Ok(audio.text)
}

async fn send_and_cache(
    handles: &crate::tg::Handles,
    peer_id: i64,
    peer: PeerRef,
    message: grammers_client::message::InputMessage,
) -> Result<MessageRow, UiError> {
    let sent = handles.client.send_message(peer, message).await?;
    let row = chats::message_row(&sent, peer_id);
    with_db(&handles.db, |conn| cache::save_sent_messages(conn, std::slice::from_ref(&row)))?;
    Ok(row)
}

async fn send_media_with_send_as(
    handles: &crate::tg::Handles,
    peer_id: i64,
    peer: PeerRef,
    reply_to: Option<i32>,
    media: tl::enums::InputMedia,
    caption: String,
    entities: Vec<tl::enums::MessageEntity>,
    send_as_id: i64,
    silent: bool,
) -> Result<MessageRow, UiError> {
    let send_as = chats::resolve_send_as(handles, &peer, send_as_id).await?;
    let random_id = chats::random_message_id()?;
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
            reply_to: reply_to.map(chats::input_reply_to),
            media,
            message: caption,
            random_id,
            reply_markup: None,
            entities: (!entities.is_empty()).then_some(entities),
            schedule_date: None,
            schedule_repeat_period: None,
            send_as: Some(send_as),
            quick_reply_shortcut: None,
            effect: None,
            allow_paid_stars: None,
            suggested_post: None,
        })
        .await?;
    let message_id = chats::sent_message_id(updates, random_id)
        .ok_or_else(|| UiError::new("SEND_FAILED", "Telegram did not return the sent message"))?;
    let sent = handles
        .client
        .get_messages_by_id(peer, &[message_id])
        .await?
        .into_iter()
        .next()
        .flatten()
        .ok_or_else(|| UiError::new("SEND_FAILED", "Telegram did not return the sent message"))?;
    chats::save_sent_message(handles, peer_id, reply_to, sent)
}

/// A saved animation or an installed sticker available to the composer.
#[derive(Clone)]
pub struct ComposerMedia {
    pub id: i64,
    pub label: String,
    raw: tl::types::Document,
}

impl ComposerMedia {
    /// Width / height from the document's video or image size; 1.0 when
    /// unknown. tdesktop's GIF panel lays rows out by this ratio.
    pub fn aspect(&self) -> f32 {
        self.raw
            .attributes
            .iter()
            .find_map(|attribute| match attribute {
                tl::enums::DocumentAttribute::Video(video) if video.w > 0 && video.h > 0 => {
                    Some(video.w as f32 / video.h as f32)
                }
                tl::enums::DocumentAttribute::ImageSize(size) if size.w > 0 && size.h > 0 => {
                    Some(size.w as f32 / size.h as f32)
                }
                _ => None,
            })
            .unwrap_or(1.0)
    }
}

/// A synthetic picker sticker for the window's offline previews, which have
/// no fetched document to build one from. The picture comes from the
/// window's own fixtures; only the id and label are read there.
pub fn preview_sticker(id: i64, label: &str) -> ComposerMedia {
    ComposerMedia {
        id,
        label: label.to_owned(),
        raw: tl::types::Document {
            id,
            access_hash: 0,
            file_reference: Vec::new(),
            date: 0,
            mime_type: "image/webp".to_owned(),
            size: 0,
            thumbs: None,
            video_thumbs: None,
            dc_id: 2,
            attributes: vec![tl::enums::DocumentAttribute::Filename(
                tl::types::DocumentAttributeFilename {
                    file_name: format!("{label}.webp"),
                },
            )],
        },
    }
}

/// Unicode emoji mapped to Telegram's standard animated sticker documents.
pub async fn animated_emoji_pack(tg: &Telegram) -> Result<Vec<(String, ComposerMedia)>, UiError> {
    let handles = tg.handles().await?;
    let result = handles.client.invoke(&tl::functions::messages::GetStickerSet {
        stickerset: tl::enums::InputStickerSet::AnimatedEmoji,
        hash: 0,
    }).await?;
    let tl::enums::messages::StickerSet::Set(set) = result else {
        return Ok(Vec::new());
    };
    let documents: std::collections::HashMap<_, _> =
        composer_media_documents(
            set.documents,
            &mut std::collections::HashSet::new(),
            usize::MAX,
        )
            .into_iter().map(|media| (media.id, media)).collect();
    let available: std::collections::HashSet<_> = documents.keys().copied().collect();
    let mappings = animated_emoji_document_mappings(
        set.packs.into_iter().map(|tl::enums::StickerPack::Pack(pack)| {
            (pack.emoticon, pack.documents)
        }),
        &available,
    );
    Ok(mappings
        .into_iter()
        .filter_map(|(emoji, document_id)| {
            documents
                .get(&document_id)
                .cloned()
                .map(|media| (emoji, media))
        })
        .collect())
}

/// Resolve each animated-emoji alias independently. Telegram can map several
/// emoji spellings to the same document, so callers must not consume a
/// document after the first alias has found it.
fn animated_emoji_document_mappings(
    packs: impl IntoIterator<Item = (String, Vec<i64>)>,
    available_documents: &std::collections::HashSet<i64>,
) -> Vec<(String, i64)> {
    packs
        .into_iter()
        .filter_map(|(emoji, documents)| {
            documents
                .into_iter()
                .find(|document| available_documents.contains(document))
                .map(|document| (emoji, document))
        })
        .collect()
}

pub async fn composer_media(tg: &Telegram, stickers: bool) -> Result<Vec<ComposerMedia>, UiError> {
    let handles = tg.handles().await?;
    let client = &handles.client;
    let documents = if stickers {
        let mut documents = match client.invoke(&tl::functions::messages::GetRecentStickers {
            attached: false,
            hash: 0,
        }).await? {
            tl::enums::messages::RecentStickers::Stickers(recent) => recent.stickers,
            _ => Vec::new(),
        };
        if documents.len() < 24
            && let tl::enums::messages::AllStickers::Stickers(installed) =
                client.invoke(&tl::functions::messages::GetAllStickers { hash: 0 }).await?
        {
            for tl::enums::StickerSet::Set(pack) in installed.sets.into_iter().take(3) {
                let request = tl::functions::messages::GetStickerSet {
                    stickerset: tl::types::InputStickerSetId { id: pack.id, access_hash: pack.access_hash }.into(),
                    hash: 0,
                };
                if let Ok(tl::enums::messages::StickerSet::Set(result)) = client.invoke(&request).await {
                    documents.extend(result.documents);
                }
            }
        }
        documents
    } else {
        match client.invoke(&tl::functions::messages::GetSavedGifs { hash: 0 }).await? {
            tl::enums::messages::SavedGifs::Gifs(saved) => saved.gifs,
            _ => Vec::new(),
        }
    };
    let mut seen = std::collections::HashSet::new();
    Ok(documents.into_iter().filter_map(|document| {
        let tl::enums::Document::Document(raw) = document else { return None };
        if !seen.insert(raw.id) { return None; }
        let label = raw.attributes.iter().find_map(|attribute| match attribute {
            tl::enums::DocumentAttribute::Sticker(sticker) => Some(sticker.alt.clone()),
            tl::enums::DocumentAttribute::Filename(file) => Some(file.file_name.clone()),
            _ => None,
        }).filter(|label| !label.trim().is_empty()).unwrap_or_default();
        Some(ComposerMedia { id: raw.id, label, raw })
    }).take(200).collect())
}

/// The bot behind Telegram's own GIF search.
const GIF_BOT: &str = "gif";

/// GIFs found online through Telegram's @gif bot (what is popular now when
/// `query` is empty) and the offset of the next page, empty after the last.
pub async fn search_gifs(tg: &Telegram, query: &str, offset: &str) -> Result<(Vec<ComposerMedia>, String), UiError> {
    // Resolving a username is rate limited, so the id is kept.
    static BOT: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    let handles = tg.handles().await?;
    let known = match BOT.get() {
        Some(id) => chats::resolve_peer(&handles, *id).await.ok(),
        None => None,
    };
    let bot = match known {
        Some(bot) => bot,
        // Unknown, or resolved for another account.
        None => {
            let id = resolve_username(tg, GIF_BOT).await?.id;
            let _ = BOT.set(id);
            chats::resolve_peer(&handles, id).await?
        }
    };
    let tl::enums::messages::BotResults::Results(found) = handles
        .client
        .invoke(&tl::functions::messages::GetInlineBotResults {
            bot: (&bot).into(),
            peer: tl::enums::InputPeer::Empty,
            geo_point: None,
            query: query.to_owned(),
            offset: offset.to_owned(),
        })
        .await?;
    Ok(gif_results(found))
}

fn gif_results(found: tl::types::messages::BotResults) -> (Vec<ComposerMedia>, String) {
    let documents = found
        .results
        .into_iter()
        .filter_map(|result| match result {
            tl::enums::BotInlineResult::BotInlineMediaResult(result) => result.document,
            _ => None,
        })
        .collect();
    let gifs = composer_media_documents(documents, &mut std::collections::HashSet::new(), usize::MAX);
    (gifs, found.next_offset.unwrap_or_default())
}

/// tdesktop lists every installed pack; this only bounds a pathological
/// collection.
const PICKER_STICKER_LIMIT: usize = 3000;
/// tdesktop's "Recently used" row count.
const PICKER_RECENT_STICKERS: usize = 20;

fn picker_sticker_room(total: usize) -> usize {
    PICKER_STICKER_LIMIT.saturating_sub(total.min(PICKER_STICKER_LIMIT))
}

fn picker_favorite_limit(favorite_count: usize, recent_count: usize) -> usize {
    let reserve_recent = usize::from(
        favorite_count >= PICKER_STICKER_LIMIT && recent_count > 0,
    );
    favorite_count.min(picker_sticker_room(reserve_recent))
}

fn take_unique_picker_items<T>(
    items: impl IntoIterator<Item = (i64, T)>,
    seen: &mut std::collections::HashSet<i64>,
    limit: usize,
) -> Vec<T> {
    let mut result = Vec::new();
    for (id, item) in items {
        if result.len() >= limit {
            break;
        }
        if seen.insert(id) {
            result.push(item);
        }
    }
    result
}

/// Documents as `ComposerMedia`, skipping duplicates already listed and
/// leaving documents beyond `limit` out of `seen` for later sections.
fn composer_media_documents(
    documents: Vec<tl::enums::Document>,
    seen: &mut std::collections::HashSet<i64>,
    limit: usize,
) -> Vec<ComposerMedia> {
    take_unique_picker_items(documents.into_iter().filter_map(|document| {
            let tl::enums::Document::Document(raw) = document else { return None };
            let label = raw.attributes.iter().find_map(|attribute| match attribute {
                tl::enums::DocumentAttribute::Sticker(sticker) => Some(sticker.alt.clone()),
                tl::enums::DocumentAttribute::Filename(file) => Some(file.file_name.clone()),
                _ => None,
            }).filter(|label| !label.trim().is_empty()).unwrap_or_default();
            Some((raw.id, ComposerMedia { id: raw.id, label, raw }))
        }), seen, limit)
}

#[cfg(test)]
mod picker_sticker_tests {
    use super::{
        animated_emoji_document_mappings, picker_favorite_limit, picker_sticker_room,
        take_unique_picker_items,
    };
    use std::collections::HashSet;

    #[test]
    fn favorite_stickers_leave_space_for_recents_when_server_returns_too_many() {
        let limit = super::PICKER_STICKER_LIMIT;
        assert_eq!(picker_favorite_limit(40, 20), 40);
        assert_eq!(picker_favorite_limit(limit, 20), limit - 1);
        assert_eq!(picker_favorite_limit(limit + 18, 20), limit - 1);
        assert_eq!(picker_favorite_limit(limit + 18, 0), limit);
        assert_eq!(picker_sticker_room(limit - 1), 1);
    }

    #[test]
    fn truncated_sticker_documents_do_not_hide_later_sections() {
        let mut seen = HashSet::new();
        let shown = take_unique_picker_items([(1, "a"), (2, "b"), (3, "c")], &mut seen, 2);
        assert_eq!(shown, ["a", "b"]);
        assert!(!seen.contains(&3));
        let later = take_unique_picker_items([(3, "c")], &mut seen, 1);
        assert_eq!(later, ["c"]);
    }

    #[test]
    fn animated_emoji_aliases_can_share_a_document() {
        let documents = HashSet::from([42, 43]);
        let mappings = animated_emoji_document_mappings(
            [
                ("👍".to_owned(), vec![42]),
                ("👍🏻".to_owned(), vec![42]),
                ("🔥".to_owned(), vec![999, 43]),
                ("🫥".to_owned(), vec![999]),
            ],
            &documents,
        );

        assert_eq!(
            mappings,
            [("👍".to_owned(), 42), ("👍🏻".to_owned(), 42), ("🔥".to_owned(), 43)]
        );
    }
}

/// An installed sticker set available to the composer panel. `title` is `None`
/// for the server-side recent stickers, which the UI localizes.
pub struct ComposerStickerSet {
    pub title: Option<String>,
    /// The set's server short name, empty for the recent stickers, which are
    /// not a set and cannot be installed or removed.
    pub short_name: String,
    /// The set sits in the archive; the panel offers to restore it.
    pub archived: bool,
    pub items: Vec<ComposerMedia>,
}

/// How long a fetched pack is reused. Its file references expire on the server
/// after some hours, so it is not kept for the whole session.
const STICKER_PACK_TTL: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// An installed pack's stickers, from memory while it has not changed.
async fn pack_documents(
    tg: &Telegram,
    client: &grammers_client::Client,
    pack: &tl::types::StickerSet,
) -> Option<Vec<tl::enums::Document>> {
    let key = (pack.id, pack.hash);
    if let Some((at, documents)) = tg.sticker_packs.lock().unwrap().get(&key)
        && at.elapsed() < STICKER_PACK_TTL
    {
        return Some(documents.clone());
    }
    let request = tl::functions::messages::GetStickerSet {
        stickerset: tl::types::InputStickerSetId { id: pack.id, access_hash: pack.access_hash }.into(),
        hash: 0,
    };
    let Ok(tl::enums::messages::StickerSet::Set(set)) = client.invoke(&request).await else {
        return None;
    };
    let mut packs = tg.sticker_packs.lock().unwrap();
    // Older contents of the same pack go away with the new ones.
    packs.retain(|(id, _), _| *id != pack.id);
    packs.insert(key, (std::time::Instant::now(), set.documents.clone()));
    Some(set.documents)
}

/// Favorite and recent stickers, then installed sets for the composer panel,
/// capped at 72 documents. Archived sets follow, so the panel can restore them.
pub async fn composer_sticker_sets(tg: &Telegram) -> Result<Vec<ComposerStickerSet>, UiError> {
    let handles = tg.handles().await?;
    let client = &handles.client;
    let mut sets = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut total = 0;
    // Asked for together: one after the other they cost four round trips.
    let (recent, favorites, installed, archived) = tokio::join!(
        client.invoke(&tl::functions::messages::GetRecentStickers { attached: false, hash: 0 }),
        client.invoke(&tl::functions::messages::GetFavedStickers { hash: 0 }),
        client.invoke(&tl::functions::messages::GetAllStickers { hash: 0 }),
        client.invoke(&tl::functions::messages::GetArchivedStickers {
            masks: false,
            emojis: false,
            offset_id: 0,
            limit: 20,
        }),
    );
    let recent_documents = match recent? {
        tl::enums::messages::RecentStickers::Stickers(recent) => recent.stickers,
        _ => Vec::new(),
    };
    let favorite_documents = match favorites {
        Ok(tl::enums::messages::FavedStickers::Stickers(favorites)) => favorites.stickers,
        _ => Vec::new(),
    };
    if !favorite_documents.is_empty() {
        let limit = picker_favorite_limit(favorite_documents.len(), recent_documents.len());
        let items = composer_media_documents(
            favorite_documents,
            &mut seen,
            limit,
        );
        if !items.is_empty() {
            total += items.len();
            sets.push(ComposerStickerSet {
                title: Some("Favoritos".to_owned()),
                short_name: String::new(),
                archived: false,
                items,
            });
        }
    }
    let items = composer_media_documents(
        recent_documents,
        &mut seen,
        picker_sticker_room(total).min(PICKER_RECENT_STICKERS),
    );
    if !items.is_empty() {
        total += items.len();
        sets.push(ComposerStickerSet {
            title: None,
            short_name: String::new(),
            archived: false,
            items,
        });
    }
    let installed = match installed? {
        tl::enums::messages::AllStickers::Stickers(installed) => installed,
        _ => return Ok(sets),
    };
    // Every installed pack, fetched concurrently (tdesktop shows them all).
    let packs: Vec<_> = installed
        .sets
        .into_iter()
        .map(|set| {
            let tl::enums::StickerSet::Set(pack) = set;
            pack
        })
        .collect();
    let fetched = futures_util::future::join_all(packs.iter().map(|pack| pack_documents(tg, client, pack))).await;
    for (pack, result) in packs.into_iter().zip(fetched) {
        if total >= PICKER_STICKER_LIMIT {
            break;
        }
        if let Some(documents) = result {
            let items = composer_media_documents(
                documents,
                &mut seen,
                picker_sticker_room(total),
            );
            if !items.is_empty() {
                total += items.len();
                sets.push(ComposerStickerSet {
                    title: Some(pack.title),
                    short_name: pack.short_name,
                    archived: pack.archived,
                    items,
                });
            }
        }
    }
    // Archived sets stay manageable: the panel lists them last with a
    // restore affordance instead of dropping them once archived.
    let Ok(tl::enums::messages::ArchivedStickers::Stickers(archived)) = archived else {
        return Ok(sets);
    };
    for covered in archived.sets {
        let (pack, items) = match covered {
            tl::enums::StickerSetCovered::Covered(covered) => {
                (covered.set, vec![covered.cover])
            }
            tl::enums::StickerSetCovered::StickerSetMultiCovered(covered) => {
                (covered.set, covered.covers)
            }
            tl::enums::StickerSetCovered::StickerSetFullCovered(covered) => {
                (covered.set, covered.documents)
            }
            tl::enums::StickerSetCovered::StickerSetNoCovered(_) => continue,
        };
        let tl::enums::StickerSet::Set(pack) = pack;
        let items = composer_media_documents(items, &mut seen, picker_sticker_room(total));
        if !items.is_empty() {
            total += items.len();
            sets.push(ComposerStickerSet {
                title: Some(pack.title),
                short_name: pack.short_name,
                archived: true,
                items,
            });
        }
    }
    Ok(sets)
}

/// Installs a sticker set; with `archived` it lands in the archive, where
/// the panel offers to restore it.
pub async fn install_sticker_set(
    tg: &Telegram,
    short_name: &str,
    archived: bool,
) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let request = tl::functions::messages::InstallStickerSet {
        stickerset: tl::types::InputStickerSetShortName {
            short_name: short_name.to_owned(),
        }.into(),
        archived,
    };
    handles.client.invoke(&request).await?;
    Ok(())
}

/// Removes a sticker set from the installed list.
pub async fn uninstall_sticker_set(tg: &Telegram, short_name: &str) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let request = tl::functions::messages::UninstallStickerSet {
        stickerset: tl::types::InputStickerSetShortName {
            short_name: short_name.to_owned(),
        }.into(),
    };
    handles.client.invoke(&request).await?;
    Ok(())
}

/// The whole set a sticker message belongs to, for tdesktop's sticker set
/// box, with whether it is installed. `None` for stickers without a set.
pub async fn message_sticker_set(
    tg: &Telegram,
    peer_id: i64,
    message_id: i32,
) -> Result<Option<(ComposerStickerSet, bool, bool)>, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let message = handles
        .client
        .get_messages_by_id(peer, &[message_id])
        .await?
        .into_iter()
        .next()
        .flatten();
    let Some(tl::enums::Message::Message(message)) = message.map(|message| message.raw) else {
        return Ok(None);
    };
    let Some(tl::enums::MessageMedia::Document(media)) = message.media else {
        return Ok(None);
    };
    let Some(tl::enums::Document::Document(document)) = media.document else {
        return Ok(None);
    };
    let Some(stickerset) = document.attributes.into_iter().find_map(|attribute| match attribute {
        tl::enums::DocumentAttribute::Sticker(sticker) => Some(sticker.stickerset),
        _ => None,
    }) else {
        return Ok(None);
    };
    if matches!(stickerset, tl::enums::InputStickerSet::Empty) {
        return Ok(None);
    }
    let result = handles
        .client
        .invoke(&tl::functions::messages::GetStickerSet { stickerset, hash: 0 })
        .await?;
    let tl::enums::messages::StickerSet::Set(result) = result else {
        return Ok(None);
    };
    let tl::enums::StickerSet::Set(pack) = result.set;
    let installed = pack.installed_date.is_some() && !pack.archived;
    let items = composer_media_documents(
        result.documents,
        &mut std::collections::HashSet::new(),
        usize::MAX,
    );
    Ok(Some((
        ComposerStickerSet {
            title: Some(pack.title),
            short_name: pack.short_name,
            archived: pack.archived,
            items,
        },
        installed,
        pack.creator,
    )))
}

pub async fn composer_thumbnail(tg: &Telegram, media: &ComposerMedia) -> Result<String, UiError> {
    let handles = tg.handles().await?;
    let source = crate::media::custom_emoji(&media.raw)
        .ok_or_else(|| UiError::new("MEDIA_EMPTY", "the picture is not available"))?;
    let path = tg.cache_dir.join("picker").join(format!("{}.{}", media.id, source.ext));
    if !path.is_file() {
        let _permit = tg.picker_downloads.acquire().await.map_err(UiError::internal)?;
        if !path.is_file() {
            crate::media::fetch(&handles.client, &source, &path).await?;
        }
    }
    Ok(path.to_string_lossy().into_owned())
}

/// Cache a bounded saved animation when a still thumbnail is insufficient.
pub async fn composer_gif_file(tg: &Telegram, media: &ComposerMedia) -> Result<std::path::PathBuf, UiError> {
    let ext = match media.raw.mime_type.as_str() {
        "video/mp4" => "mp4",
        "image/gif" => "gif",
        "video/webm" => "webm",
        _ => return Err(UiError::new("MEDIA_EMPTY", "unsupported animation")),
    };
    let dir = tg.cache_dir.join("picker");
    let full = dir.join(format!("{}.{}", media.id, ext));
    if full.is_file() {
        return Ok(full);
    }
    // Telegram's own small MP4 of the GIF, a fraction of the document.
    let preview = media.raw.video_thumbs.iter().flatten().find_map(|thumb| match thumb {
        tl::enums::VideoSize::Size(size) if size.r#type == "v" => Some((size.r#type.clone(), i64::from(size.size))),
        _ => None,
    });
    let (thumb_size, size, ext, path) = match preview {
        Some((thumb, size)) => (thumb, size, "mp4", dir.join(format!("{}.preview.mp4", media.id))),
        None => (String::new(), media.raw.size, ext, full),
    };
    if !path.is_file() {
        if !(1..=6 * 1024 * 1024).contains(&size) {
            return Err(UiError::new("MEDIA_EMPTY", "animation exceeds preview budget"));
        }
        let handles = tg.handles().await?;
        let source = crate::media::ImageSource {
            location: tl::types::InputDocumentFileLocation {
                id: media.id,
                access_hash: media.raw.access_hash,
                file_reference: media.raw.file_reference.clone(),
                thumb_size,
            }.into(),
            dc_id: Some(media.raw.dc_id),
            width: 0,
            height: 0,
            ext,
        };
        let _permit = tg.downloads.acquire().await.map_err(UiError::internal)?;
        if !path.is_file() {
            crate::media::fetch(&handles.client, &source, &path).await?;
        }
    }
    Ok(path)
}

/// Path of the full animated-sticker (Lottie `.tgs`) file behind a picker
/// sticker, downloading it on first use. Errors for static stickers, which
/// have no animation to fetch; the panel keeps their preview picture then.
pub async fn composer_sticker_file(tg: &Telegram, media: &ComposerMedia) -> Result<String, UiError> {
    if media.raw.mime_type != "application/x-tgsticker" {
        return Err(UiError::new("MEDIA_EMPTY", "the sticker is not animated"));
    }
    let dir = tg.cache_dir.join("picker");
    let path = dir.join(format!("{}.tgs", media.id));
    if !path.is_file() {
        let handles = tg.handles().await?;
        let source = crate::media::ImageSource {
            location: tl::types::InputDocumentFileLocation {
                id: media.raw.id,
                access_hash: media.raw.access_hash,
                file_reference: media.raw.file_reference.clone(),
                thumb_size: String::new(),
            }
            .into(),
            dc_id: Some(media.raw.dc_id),
            width: 0,
            height: 0,
            ext: "tgs",
        };
        let _permit = tg.downloads.acquire().await.map_err(UiError::internal)?;
        if !path.is_file() {
            crate::media::fetch(&handles.client, &source, &path).await?;
        }
    }
    Ok(path.to_string_lossy().into_owned())
}

/// Path of the animatable sticker file behind a picker sticker — the Lottie
/// `.tgs` for animated ones, the full `.webm` document for video stickers —
/// downloading it on first use. Errors for static stickers, which have no
/// animation to fetch; the panel keeps their preview picture then.
pub async fn composer_sticker_animation_file(
    tg: &Telegram,
    media: &ComposerMedia,
) -> Result<String, UiError> {
    if media.raw.mime_type == "video/webm" {
        // Video stickers animate the document itself, not a thumbnail.
        let dir = tg.cache_dir.join("picker");
        let path = dir.join(format!("{}.webm", media.id));
        if !path.is_file() {
            let handles = tg.handles().await?;
            let source = crate::media::ImageSource {
                location: tl::types::InputDocumentFileLocation {
                    id: media.raw.id,
                    access_hash: media.raw.access_hash,
                    file_reference: media.raw.file_reference.clone(),
                    thumb_size: String::new(),
                }
                .into(),
                dc_id: Some(media.raw.dc_id),
                width: 0,
                height: 0,
                ext: "webm",
            };
            let _permit = tg.downloads.acquire().await.map_err(UiError::internal)?;
            if !path.is_file() {
                crate::media::fetch(&handles.client, &source, &path).await?;
            }
        }
        return Ok(path.to_string_lossy().into_owned());
    }
    composer_sticker_file(tg, media).await
}

pub async fn send_picker_media(
    tg: &Telegram,
    peer_id: i64,
    reply_to: Option<i32>,
    media: &ComposerMedia,
) -> Result<MessageRow, UiError> {
    send_picker_media_as(tg, peer_id, reply_to, media, None, false).await
}

/// Sends a sticker or saved GIF as an allowed channel identity when supplied;
/// `silent` sends without notifying recipients.
pub async fn send_picker_media_as(
    tg: &Telegram,
    peer_id: i64,
    reply_to: Option<i32>,
    media: &ComposerMedia,
    send_as_id: Option<i64>,
    silent: bool,
) -> Result<MessageRow, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let document = input_document(&media.raw);
    send_media(&handles, peer_id, peer, reply_to, document, send_as_id, silent).await
}

fn input_document(document: &tl::types::Document) -> tl::enums::InputMedia {
    tl::types::InputMediaDocument {
        spoiler: false,
        id: tl::types::InputDocument {
            id: document.id,
            access_hash: document.access_hash,
            file_reference: document.file_reference.clone(),
        }.into(),
        video_cover: None,
        video_timestamp: None,
        ttl_seconds: None,
        query: None,
    }
    .into()
}

/// Sends media Telegram already has, without a caption.
async fn send_media(
    handles: &crate::tg::Handles,
    peer_id: i64,
    peer: PeerRef,
    reply_to: Option<i32>,
    media: tl::enums::InputMedia,
    send_as_id: Option<i64>,
    silent: bool,
) -> Result<MessageRow, UiError> {
    if let Some(send_as_id) = send_as_id {
        return send_media_with_send_as(
            handles, peer_id, peer, reply_to, media, String::new(), Vec::new(), send_as_id, silent,
        )
        .await;
    }
    let message = grammers_client::message::InputMessage::new()
        .reply_to(reply_to)
        .media(media)
        .silent(silent);
    send_and_cache(handles, peer_id, peer, message).await
}

/// Sends a point on the map.
pub async fn send_location(
    tg: &Telegram,
    peer_id: i64,
    reply_to: Option<i32>,
    (lat, long): (f64, f64),
    send_as_id: Option<i64>,
    silent: bool,
) -> Result<MessageRow, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let media = tl::types::InputMediaGeoPoint {
        geo_point: tl::types::InputGeoPoint { lat, long, accuracy_radius: None }.into(),
    };
    send_media(&handles, peer_id, peer, reply_to, media.into(), send_as_id, silent).await
}

/// Sends the file of a message from any chat as a new message.
pub async fn send_file_of(
    tg: &Telegram,
    peer_id: i64,
    reply_to: Option<i32>,
    (from_peer, id): (i64, i32),
    send_as_id: Option<i64>,
    silent: bool,
) -> Result<MessageRow, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let source = resolve_peer(&handles, from_peer).await?;
    // Asked again: the file reference expires and the protection can change.
    let message = handles.client.get_messages_by_id(source, &[id]).await?.into_iter().next().flatten();
    let message = message.ok_or_else(|| UiError::new("NOT_FOUND", "message not found"))?;
    if chats::is_protected(&message) {
        return Err(UiError::new("PROTECTED_CONTENT", "Telegram does not allow forwarding protected messages"));
    }
    let Some(grammers_client::media::Media::Document(document)) = message.media() else {
        return Err(UiError::new("NOT_FOUND", "the message has no file"));
    };
    let Some(tl::enums::Document::Document(raw)) = &document.raw.document else {
        return Err(UiError::new("NOT_FOUND", "the message has no file"));
    };
    send_media(&handles, peer_id, peer, reply_to, input_document(raw), send_as_id, silent).await
}

/// Uploads `bytes` to Telegram, reporting progress under `token`.
pub(crate) async fn upload(
    tg: &Telegram,
    handles: &crate::tg::Handles,
    name: &str,
    token: &str,
    bytes: Vec<u8>,
) -> Result<grammers_client::media::Uploaded, UiError> {
    if bytes.is_empty() {
        return Err(UiError::new("FILE_EMPTY", "the file is empty"));
    }
    if bytes.len() > MAX_SEND_BYTES {
        return Err(UiError::new("FILE_TOO_BIG", "the file is too big"));
    }
    let size = bytes.len();
    let ui = std::sync::Arc::clone(&tg.ui);
    let token = token.to_owned();
    let cancelled_uploads = std::sync::Arc::clone(&tg.cancelled_uploads);
    let cancel_token = token.clone();
    let mut reader = Counting {
        inner: std::io::Cursor::new(bytes),
        read: 0,
        reported: 0,
        report: Box::new(move |done| ui.upload_progress(&token, done)),
        cancelled: Box::new(move || {
            cancelled_uploads
                .lock()
                .is_ok_and(|prefixes| prefixes.iter().any(|prefix| cancel_token.starts_with(prefix)))
        }),
    };
    handles
        .client
        .upload_stream(&mut reader, size, name.to_owned())
        .await
        .map_err(|err| UiError::new("UPLOAD_FAILED", err.to_string()))
}

fn uploaded_file_name(uploaded: &grammers_client::media::Uploaded) -> &str {
    match &uploaded.raw {
        tl::enums::InputFile::File(file) => file.name.as_ref(),
        tl::enums::InputFile::Big(file) => file.name.as_ref(),
        tl::enums::InputFile::StoryDocument(_) => "",
    }
}

/// Uploads one file of an album and keeps it until `send_album` asks for it.
pub async fn upload_file(tg: &Telegram, name: &str, token: &str, bytes: Vec<u8>) -> Result<(), UiError> {
    upload_file_with_thumb(tg, name, token, bytes, None).await
}

/// Like [`upload_file`]; `thumb` is a small JPEG preview for a video, kept
/// under `"{token}#thumb"` for `send_album`.
pub async fn upload_file_with_thumb(
    tg: &Telegram,
    name: &str,
    token: &str,
    bytes: Vec<u8>,
    thumb: Option<Vec<u8>>,
) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let uploaded = upload(tg, &handles, name, token, bytes).await?;
    let thumb = match thumb {
        Some(bytes) => Some(upload(tg, &handles, "thumb.jpg", &format!("{token}#thumb"), bytes).await?),
        None => None,
    };
    let mut waiting = tg
        .uploads
        .lock()
        .map_err(|_| UiError::internal("uploads lock is poisoned"))?;
    waiting.insert(token.to_owned(), uploaded);
    if let Some(thumb) = thumb {
        waiting.insert(format!("{token}#thumb"), thumb);
    }
    Ok(())
}

/// Stops (or allows again) every upload whose token starts with `prefix`. A
/// file already handed to Telegram in full is still sent.
pub fn set_uploads_cancelled(tg: &Telegram, prefix: &str, cancelled: bool) {
    if let Ok(mut prefixes) = tg.cancelled_uploads.lock() {
        if cancelled {
            prefixes.insert(prefix.to_owned());
        } else {
            prefixes.remove(prefix);
        }
    }
}

/// Forgets uploads that will never be sent (the user cancelled).
pub fn discard_uploads(tg: &Telegram, tokens: &[String]) {
    if let Ok(mut waiting) = tg.uploads.lock() {
        for token in tokens {
            waiting.remove(token);
            waiting.remove(&format!("{token}#thumb"));
        }
    }
}

/// One file of an album, already uploaded under `token`.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumItem {
    pub token: String,
    pub as_photo: bool,
    /// This item's own caption; empty falls back to the album caption.
    #[serde(default)]
    pub caption: String,
    /// "seconds,width,height" for a video, empty otherwise.
    #[serde(default)]
    pub video: String,
}

/// Sends files uploaded with `upload_file` as one album (2 to 10 photos and
/// videos, or 2 to 10 files). The caption goes under the first one.
pub async fn send_album(
    tg: &Telegram,
    peer_id: i64,
    items: Vec<AlbumItem>,
    caption: &str,
    reply_to: Option<i32>,
) -> Result<Vec<MessageRow>, UiError> {
    send_album_as(tg, peer_id, items, caption, reply_to, None, false).await
}

/// Sends files as an album, optionally using an allowed channel identity;
/// `silent` sends without notifying recipients.
pub async fn send_album_as(
    tg: &Telegram,
    peer_id: i64,
    items: Vec<AlbumItem>,
    caption: &str,
    reply_to: Option<i32>,
    send_as_id: Option<i64>,
    silent: bool,
) -> Result<Vec<MessageRow>, UiError> {
    use grammers_client::media::Attribute;

    // Whatever happens next, the uploads leave the waiting room.
    let mut uploaded = Vec::with_capacity(items.len());
    let mut thumbs = Vec::with_capacity(items.len());
    {
        let mut waiting = tg
            .uploads
            .lock()
            .map_err(|_| UiError::internal("uploads lock is poisoned"))?;
        for item in &items {
            uploaded.push(waiting.remove(&item.token));
            thumbs.push(waiting.remove(&format!("{}#thumb", item.token)));
        }
    }
    if caption.encode_utf16().count() > 1024 {
        return Err(UiError::new("CAPTION_TOO_LONG", "the caption is too long"));
    }
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let (caption, entities) = crate::markup::parse(caption.trim());

    // One request serves both paths (`Client::send_album` hardcodes
    // `silent: false`); items already carry their uploaded files, so the
    // plain `InputMedia` pass of the grammers helper is not needed.
    let mut multi_media = Vec::with_capacity(items.len());
    let mut random_ids = Vec::with_capacity(items.len());
    for (index, ((item, file), thumb)) in items.iter().zip(uploaded).zip(thumbs).enumerate() {
        let file = file.ok_or_else(|| UiError::new("UPLOAD_FAILED", "the upload is gone"))?;
        // tdesktop: every album item carries its own caption; empty ones
        // fall back to the composer caption on the first item only.
        let (item_caption, item_entities) = if item.caption.is_empty() && index != 0 {
            (String::new(), Vec::new())
        } else if item.caption.is_empty() {
            (caption.clone(), entities.clone())
        } else {
            crate::markup::parse(item.caption.trim())
        };
        let media: tl::enums::InputMedia = if item.as_photo {
            tl::types::InputMediaUploadedPhoto {
                spoiler: false,
                file: file.raw,
                stickers: None,
                ttl_seconds: None,
                live_photo: false,
                video: None,
            }
            .into()
        } else {
            let file_name = uploaded_file_name(&file).to_owned();
            let mime_type = mime_guess::from_path(&file_name)
                .first()
                .map(|mime| mime.essence_str().to_owned())
                .unwrap_or_else(|| "application/octet-stream".to_owned());
            let mut attributes: Vec<tl::enums::DocumentAttribute> = vec![
                Attribute::FileName(file_name).into(),
            ];
            if let Some((seconds, w, h)) = parse_video(&item.video) {
                attributes.push(
                    Attribute::Video {
                        round_message: false,
                        supports_streaming: true,
                        duration: std::time::Duration::from_secs(seconds),
                        w,
                        h,
                    }
                    .into(),
                );
            }
            tl::types::InputMediaUploadedDocument {
                nosound_video: false,
                force_file: false,
                spoiler: false,
                file: file.raw,
                thumb: thumb.map(|thumb| thumb.raw),
                mime_type,
                attributes,
                stickers: None,
                ttl_seconds: None,
                video_cover: None,
                video_timestamp: None,
            }
            .into()
        };
        let random_id = chats::random_message_id()?;
        random_ids.push(random_id);
        multi_media.push(tl::enums::InputSingleMedia::Media(
            tl::types::InputSingleMedia {
                media,
                random_id,
                message: item_caption.clone(),
                entities: (!item_entities.is_empty()).then(|| item_entities.clone()),
            },
        ));
    }

    let send_as = match send_as_id {
        Some(send_as_id) => Some(chats::resolve_send_as(&handles, &peer, send_as_id).await?),
        None => None,
    };
    let updates = handles
        .client
        .invoke(&send_multi_media_request(&peer, multi_media, reply_to, send_as, silent))
        .await?;
    let ids = chats::sent_message_ids(updates, &random_ids);
    if ids.is_empty() {
        return Err(UiError::new("SEND_FAILED", "Telegram did not return the sent messages"));
    }
    let mut rows = Vec::with_capacity(ids.len());
    for sent in handles.client.get_messages_by_id(peer, &ids).await?.into_iter().flatten() {
        rows.push(chats::message_row(&sent, peer_id));
    }
    with_db(&handles.db, |conn| cache::save_sent_messages(conn, &rows))?;
    Ok(rows)
}

/// The `messages.sendMultiMedia` request for album sends, shared by the
/// plain and send-as paths so `silent` reaches both.
fn send_multi_media_request(
    peer: &PeerRef,
    multi_media: Vec<tl::enums::InputSingleMedia>,
    reply_to: Option<i32>,
    send_as: Option<tl::enums::InputPeer>,
    silent: bool,
) -> tl::functions::messages::SendMultiMedia {
    tl::functions::messages::SendMultiMedia {
        silent,
        background: false,
        clear_draft: false,
        noforwards: false,
        update_stickersets_order: false,
        invert_media: false,
        allow_paid_floodskip: false,
        peer: peer.into(),
        reply_to: reply_to.map(chats::input_reply_to),
        multi_media,
        schedule_date: None,
        send_as,
        quick_reply_shortcut: None,
        effect: None,
        allow_paid_stars: None,
    }
}

#[cfg(test)]
mod silent_send_tests {
    use super::{send_multi_media_request, tl};
    use grammers_session::types::{PeerAuth, PeerId, PeerRef};

    fn peer() -> PeerRef {
        PeerRef {
            id: PeerId::user(42).expect("test id in range"),
            auth: PeerAuth::from_hash(7),
        }
    }

    #[test]
    fn silent_flag_reaches_the_send_multi_media_request() {
        let request = send_multi_media_request(&peer(), Vec::new(), None, None, true);
        assert!(request.silent, "silent send must set messages.sendMultiMedia.silent");

        let request = send_multi_media_request(&peer(), Vec::new(), None, None, false);
        assert!(!request.silent);
    }

    #[test]
    fn send_multi_media_request_maps_reply_and_send_as() {
        let send_as = tl::enums::InputPeer::PeerSelf;
        let request = send_multi_media_request(&peer(), Vec::new(), Some(31), Some(send_as.clone()), true);
        let Some(tl::enums::InputReplyTo::Message(reply)) = request.reply_to else {
            panic!("reply_to must map to inputReplyToMessage");
        };
        assert_eq!(reply.reply_to_msg_id, 31);
        assert_eq!(request.send_as, Some(send_as));
        assert_eq!(request.multi_media, Vec::new());

        let request = send_multi_media_request(&peer(), Vec::new(), None, None, false);
        assert!(request.reply_to.is_none());
        assert_eq!(request.send_as, None);
    }
}

/// "seconds,width,height" of a video, as the window measured them.
pub fn parse_video(value: &str) -> Option<(u64, i32, i32)> {
    let mut parts = value.split(',');
    let seconds = parts.next()?.parse().ok()?;
    let width: i32 = parts.next()?.parse().ok()?;
    let height: i32 = parts.next()?.parse().ok()?;
    (width > 0 && height > 0).then_some((seconds, width, height))
}

/// A chat found by its public @username.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundChat {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub photo_id: Option<String>,
    /// The public @username, without "@".
    pub username: Option<String>,
    /// Subscribers or members, when Telegram tells.
    pub members: Option<i32>,
    /// A channel or supergroup the user has not joined (it can be read, and
    /// joined with `join_channel`).
    pub joinable: bool,
    /// A bot account (tdesktop marks these with the bot glyph).
    pub bot: bool,
}

/// People, groups and channels by name (contacts.search): own chats and
/// contacts first, then public ones. Each is remembered, so it can be
/// opened right away.
pub async fn search_peers(tg: &Telegram, query: &str, limit: i32) -> Result<Vec<FoundChat>, UiError> {
    use grammers_session::Session;
    use grammers_session::types::{PeerId, PeerInfo};

    let query = query.trim();
    if query.chars().count() < 2 {
        return Ok(Vec::new());
    }
    let handles = tg.handles().await?;
    let request = tl::functions::contacts::Search {
        broadcasts: false,
        bots: false,
        q: query.to_owned(),
        limit,
    };
    let tl::enums::contacts::Found::Found(found) = handles.client.invoke(&request).await?;

    // What the answer says about each peer, by its dialog ID.
    let mut about: std::collections::HashMap<i64, FoundChat> = std::collections::HashMap::new();
    for user in &found.users {
        let tl::enums::User::User(u) = user else { continue };
        let Some(id) = PeerId::user(u.id).map(chats::dialog_id) else { continue };
        let title = [u.first_name.as_deref(), u.last_name.as_deref()]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let photo_id = match &u.photo {
            Some(tl::enums::UserProfilePhoto::Photo(p)) => Some(p.photo_id.to_string()),
            _ => None,
        };
        let kind = if u.is_self { "saved" } else { "user" };
        about.insert(id, FoundChat {
            id,
            kind: kind.into(),
            title,
            photo_id,
            username: u.username.clone(),
            members: None,
            joinable: false,
            bot: u.bot,
        });
    }
    for chat in &found.chats {
        if let Some(found) = found_chat(chat) {
            about.insert(found.id, found);
        }
    }

    let mut peers: Vec<PeerInfo> = found.users.into_iter().map(PeerInfo::from).collect();
    peers.extend(found.chats.into_iter().map(PeerInfo::from));
    handles.session.cache_peers(peers).await.map_err(UiError::internal)?;

    let mut out = Vec::new();
    for peer in found.my_results.into_iter().chain(found.results) {
        let id = chats::dialog_id(PeerId::from(peer));
        if out.iter().any(|f: &FoundChat| f.id == id) {
            continue;
        }
        if let Some(chat) = about.remove(&id) {
            out.push(chat);
        }
    }
    Ok(out)
}

fn found_chat(chat: &tl::enums::Chat) -> Option<FoundChat> {
    use grammers_session::types::PeerId;

    match chat {
        tl::enums::Chat::Channel(c) => {
            let id = PeerId::channel(c.id).map(chats::dialog_id)?;
            let photo_id = match &c.photo {
                tl::enums::ChatPhoto::Photo(p) => Some(p.photo_id.to_string()),
                _ => None,
            };
            Some(FoundChat {
                id,
                kind: if c.broadcast { "channel" } else { "group" }.into(),
                title: c.title.clone(),
                photo_id,
                username: c.username.clone(),
                members: c.participants_count,
                joinable: c.left,
                bot: false,
            })
        }
        tl::enums::Chat::Chat(c) => {
            let id = PeerId::chat(c.id).map(chats::dialog_id)?;
            let photo_id = match &c.photo {
                tl::enums::ChatPhoto::Photo(p) => Some(p.photo_id.to_string()),
                _ => None,
            };
            Some(FoundChat {
                id,
                kind: "group".into(),
                title: c.title.clone(),
                photo_id,
                username: None,
                members: Some(c.participants_count),
                joinable: false,
                bot: false,
            })
        }
        _ => None,
    }
}

/// What a bot answered to a pressed callback button.
#[derive(serde::Serialize)]
pub struct ButtonAnswer {
    pub message: Option<String>,
    /// Show `message` as a dialog rather than a toast.
    pub alert: bool,
    pub url: Option<String>,
}

/// Presses a callback button (`data` in hex) of a message.
pub async fn press_button(tg: &Telegram, peer_id: i64, message_id: i32, data: &str) -> Result<ButtonAnswer, UiError> {
    let data: Vec<u8> = (0..data.len())
        .step_by(2)
        .filter_map(|i| u8::from_str_radix(data.get(i..i + 2)?, 16).ok())
        .collect();
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let request = tl::functions::messages::GetBotCallbackAnswer {
        game: false,
        peer: peer.into(),
        msg_id: message_id,
        data: Some(data),
        password: None,
    };
    let tl::enums::messages::BotCallbackAnswer::Answer(answer) = handles.client.invoke(&request).await?;
    Ok(ButtonAnswer { message: answer.message.filter(|m| !m.is_empty()), alert: answer.alert, url: answer.url })
}

/// Joins a public channel or supergroup ("Подписаться" / "Вступить").
pub async fn join_channel(tg: &Telegram, peer_id: i64) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    handles.client.join_chat(peer).await?;
    Ok(())
}

/// Finds a user, group or channel by @username (as in mentions and t.me
/// links) and remembers it, so its chat can be opened right away.
pub async fn resolve_username(tg: &Telegram, username: &str) -> Result<FoundChat, UiError> {
    use grammers_session::Session;
    use grammers_session::types::{PeerId, PeerInfo};

    let username = username.trim().trim_start_matches('@');
    if username.is_empty() {
        return Err(UiError::new("USERNAME_INVALID", "empty username"));
    }
    let handles = tg.handles().await?;
    let request = tl::functions::contacts::ResolveUsername {
        username: username.to_owned(),
        referer: None,
    };
    let tl::enums::contacts::ResolvedPeer::Peer(found) = handles.client.invoke(&request).await?;
    let mut peers: Vec<PeerInfo> = found.users.into_iter().map(PeerInfo::from).collect();
    peers.extend(found.chats.into_iter().map(PeerInfo::from));
    handles
        .session
        .cache_peers(peers)
        .await
        .map_err(UiError::internal)?;

    let id = chats::dialog_id(PeerId::from(found.peer));
    let peer_ref = resolve_peer(&handles, id).await?;
    let peer = handles.client.resolve_peer(peer_ref).await?;
    let summary = chats::peer_summary(Some(&peer));
    let (username, joinable) = match &peer {
        grammers_client::peer::Peer::Channel(c) => (c.username().map(str::to_owned), c.raw.left),
        grammers_client::peer::Peer::Group(g) => (g.username().map(str::to_owned), matches!(&g.raw, tl::enums::Chat::Channel(raw) if raw.left)),
        grammers_client::peer::Peer::User(u) => (u.username().map(str::to_owned), false),
        _ => (None, false),
    };
    Ok(FoundChat {
        id,
        kind: summary.kind,
        title: summary.title,
        photo_id: summary.photo_id,
        username,
        members: None,
        joinable,
        bot: matches!(&peer, grammers_client::peer::Peer::User(u) if u.is_bot()),
    })
}

/// What an invite link (t.me/+hash) leads to.
pub struct InviteInfo {
    pub title: String,
    pub channel: bool,
    pub members: i32,
    pub about: Option<String>,
    pub request_needed: bool,
    /// (peer, photo) when the chat is already known (peek).
    pub photo: Option<(i64, i64)>,
}

pub enum InviteCheck {
    Already(FoundChat),
    Preview(InviteInfo),
}

async fn remember_chats(handles: &crate::tg::Handles, chats: Vec<tl::enums::Chat>) -> Result<(), UiError> {
    use grammers_session::{Session, types::PeerInfo};
    handles.session.cache_peers(chats.into_iter().map(PeerInfo::from).collect()).await.map_err(UiError::internal)
}

/// Checks an invite link without joining it.
pub async fn check_chat_invite(tg: &Telegram, hash: &str) -> Result<InviteCheck, UiError> {
    let handles = tg.handles().await?;
    let invite = handles.client.invoke(&tl::functions::messages::CheckChatInvite { hash: hash.to_owned() }).await?;
    let unknown = || UiError::new("INVITE_HASH_INVALID", "unknown chat");
    match invite {
        tl::enums::ChatInvite::Already(a) => {
            let found = found_chat(&a.chat).ok_or_else(unknown)?;
            remember_chats(&handles, vec![a.chat]).await?;
            Ok(InviteCheck::Already(found))
        }
        tl::enums::ChatInvite::Peek(p) => {
            let f = found_chat(&p.chat).ok_or_else(unknown)?;
            remember_chats(&handles, vec![p.chat]).await?;
            let photo = f.photo_id.as_deref().and_then(|id| id.parse().ok()).map(|photo| (f.id, photo));
            Ok(InviteCheck::Preview(InviteInfo { title: f.title, channel: f.kind == "channel", members: f.members.unwrap_or(0), about: None, request_needed: false, photo }))
        }
        tl::enums::ChatInvite::Invite(i) => Ok(InviteCheck::Preview(InviteInfo {
            title: i.title, channel: i.broadcast, members: i.participants_count, about: i.about, request_needed: i.request_needed, photo: None })),
    }
}

/// Imports an invite and returns the joined chat.
pub async fn import_chat_invite(tg: &Telegram, hash: &str) -> Result<FoundChat, UiError> {
    let handles = tg.handles().await?;
    let tl::enums::messages::ChatInviteJoinResult::Ok(ok) = handles.client
        .invoke(&tl::functions::messages::ImportChatInvite { hash: hash.to_owned() }).await?
    else { return Err(UiError::new("INVITE_WEBVIEW", "Abra este convite no app oficial.")) };
    let chats = match ok.updates { tl::enums::Updates::Updates(u) => u.chats, tl::enums::Updates::Combined(u) => u.chats, _ => Vec::new() };
    let found = chats.iter().find_map(found_chat).ok_or_else(|| UiError::new("INVITE_HASH_INVALID", "no chat"))?;
    remember_chats(&handles, chats).await?;
    Ok(FoundChat { joinable: false, ..found })
}

/// Messages in one chat containing `query`, newest first.
pub async fn search_chat(
    tg: &Telegram,
    peer_id: i64,
    query: &str,
    limit: usize,
) -> Result<Vec<MessageRow>, UiError> {
    Ok(search_chat_page(tg, peer_id, query, None, limit).await?.0)
}

/// A page of [`search_chat`] older than `before`, and how many messages match
/// in all.
pub async fn search_chat_page(
    tg: &Telegram,
    peer_id: i64,
    query: &str,
    before: Option<i32>,
    limit: usize,
) -> Result<(Vec<MessageRow>, usize), UiError> {
    let query = query.trim();
    if query.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let mut iter = handles
        .client
        .search_messages(peer)
        .query(query)
        .offset_id(before.unwrap_or(0))
        .limit(limit.clamp(1, 100));
    let mut rows = Vec::new();
    while let Some(message) = iter.next().await? {
        rows.push(chats::message_row(&message, peer_id));
    }
    let total = iter.total().await?;
    Ok((rows, total))
}

/// A message found by the global search, with the chat it is in.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundMessage {
    pub message: MessageRow,
    pub peer: chats::PeerSummary,
}

/// One incremental page of a global search. The pager owns the Telegram
/// iterator, so subsequent calls continue at Telegram's server cursor.
pub struct GlobalSearchPage {
    pub messages: Vec<FoundMessage>,
    pub has_more: bool,
}

/// Stateful global search cursor for UI pagination. Native and MCP callers
/// keep using the bounded one-shot functions below.
pub struct GlobalSearchPager {
    source: Box<dyn GlobalSearchSource>,
    ready: VecDeque<FoundMessage>,
    done: bool,
    seen: HashSet<(i64, i32)>,
}

trait GlobalSearchSource: Send {
    fn next<'a>(
        &'a mut self,
    ) -> Pin<Box<dyn Future<Output = Result<Option<FoundMessage>, UiError>> + Send + 'a>>;
}

struct TelegramGlobalSearchSource {
    iter: grammers_client::client::GlobalSearchIter,
}

impl GlobalSearchSource for TelegramGlobalSearchSource {
    fn next<'a>(
        &'a mut self,
    ) -> Pin<Box<dyn Future<Output = Result<Option<FoundMessage>, UiError>> + Send + 'a>> {
        Box::pin(async move { Ok(self.iter.next().await?.map(found_message)) })
    }
}

impl GlobalSearchPager {
    pub async fn next_page(&mut self, page_size: usize) -> Result<GlobalSearchPage, UiError> {
        let page_size = page_size.clamp(1, 100);
        while self.ready.len() < page_size.saturating_add(1) && !self.done {
            let Some(message) = self.next_unique().await? else {
                self.done = true;
                break;
            };
            self.ready.push_back(message);
        }
        let take = page_size.min(self.ready.len());
        let messages = self.ready.drain(..take).collect();
        let has_more = !self.ready.is_empty();
        Ok(GlobalSearchPage { messages, has_more })
    }

    async fn next_unique(&mut self) -> Result<Option<FoundMessage>, UiError> {
        let mut duplicates = 0;
        loop {
            let found = if self.done {
                None
            } else {
                self.source.next().await?
            };
            let Some(found) = found else {
                self.done = true;
                return Ok(None);
            };
            let key = (found.message.peer_id, found.message.id);
            if self.seen.insert(key) {
                return Ok(Some(found));
            }
            duplicates += 1;
            if duplicates >= 100 {
                self.done = true;
                return Ok(None);
            }
        }
    }
}

fn found_message(message: grammers_client::message::Message) -> FoundMessage {
    let peer_id = chats::dialog_id(message.peer_id());
    FoundMessage {
        message: chats::message_row(&message, peer_id),
        peer: chats::peer_summary(message.peer()),
    }
}

/// Opens a global search iterator with Telegram's supported media filter.
/// `None` searches message text; `Some(kind)` uses the corresponding
/// `InputMessagesFilter_*` on the server. The grammers iterator does not
/// expose `messages.searchGlobal.min_date` or `max_date`, so date presets in
/// the UI remain a local filter over pages returned by this server cursor.
pub async fn global_search_pager(
    tg: &Telegram,
    query: &str,
    kind: Option<&str>,
) -> Result<GlobalSearchPager, UiError> {
    let query = query.trim();
    // With a filter, no text lists the newest ones.
    if query.chars().count() < 2 && (kind.is_none() || !query.is_empty()) {
        return Err(UiError::new("BAD_REQUEST", "search query is too short"));
    }
    let mut iter = tg.handles().await?.client.search_all_messages().query(query);
    if let Some(kind) = kind {
        let filter = messages_filter(kind)
            .ok_or_else(|| UiError::new("BAD_REQUEST", "unknown media kind"))?;
        iter = iter.filter(filter);
    }
    Ok(GlobalSearchPager {
        source: Box::new(TelegramGlobalSearchSource { iter }),
        ready: VecDeque::new(),
        done: false,
        seen: HashSet::new(),
    })
}

/// Messages in all chats containing `query`, newest first.
pub async fn search_global(
    tg: &Telegram,
    query: &str,
    limit: usize,
) -> Result<(Vec<FoundMessage>, usize), UiError> {
    let query = query.trim();
    if query.chars().count() < 2 {
        return Ok((Vec::new(), 0));
    }
    let handles = tg.handles().await?;
    let mut iter = handles
        .client
        .search_all_messages()
        .query(query)
        .limit(limit.clamp(1, 1_000));
    let mut found = Vec::new();
    while let Some(message) = iter.next().await? {
        found.push(found_message(message));
    }
    let total = iter.total().await.unwrap_or(found.len()).max(found.len());
    Ok((found, total))
}

/// The server-side `InputMessagesFilter_*` for a global search tab kind, as
/// in the global search tabs: "media", "gif", "file", "link", "audio" (music)
/// or "voice". `None` for unknown kinds.
pub fn messages_filter(kind: &str) -> Option<tl::enums::MessagesFilter> {
    use tl::enums::MessagesFilter as F;
    match kind {
        "media" => Some(F::InputMessagesFilterPhotoVideo),
        "gif" => Some(F::InputMessagesFilterGif),
        "file" => Some(F::InputMessagesFilterDocument),
        "link" => Some(F::InputMessagesFilterUrl),
        "audio" => Some(F::InputMessagesFilterMusic),
        "voice" => Some(F::InputMessagesFilterVoice),
        "photo" => Some(F::InputMessagesFilterPhotos),
        "video" => Some(F::InputMessagesFilterVideo),
        "mentions" => Some(F::InputMessagesFilterMyMentions),
        _ => None,
    }
}
/// The message id a reply's quote block navigates to, from the raw reply
/// header Telegram attaches to the reply message. The quote excerpt is
/// taken from the message `reply_to_msg_id` points at, so `Some` repeats
/// that id; the `Some`/`None` split marks replies that carry a quote block
/// (the `quote` flag, `quote_text`/`quote_entities`, or a `reply_from`
/// forward header) from plain replies, whose pill navigates by
/// `reply_to_id` alone. `None` also for quote replies of another chat
/// (`reply_to_peer_id` set) and story replies: the target lives in another
/// peer or no message at all, where same-chat navigation cannot follow.
pub fn quote_reply_id(raw: &tl::enums::Message) -> Option<i32> {
    let tl::enums::Message::Message(raw) = raw else {
        return None;
    };
    quote_reply_id_of(raw)
}

/// Same rule for an already-unwrapped regular message row.
pub fn quote_reply_id_of(raw: &tl::types::Message) -> Option<i32> {
    let tl::enums::MessageReplyHeader::Header(header) = raw.reply_to.as_ref()? else {
        return None;
    };
    let quoted = header.quote
        || header.quote_text.is_some()
        || header.quote_entities.is_some()
        || header.reply_from.is_some();
    if !quoted || header.reply_to_peer_id.is_some() {
        return None;
    }
    header.reply_to_msg_id
}

/// Messages of one media kind in all chats, matching `query`, newest first.
/// `kind` is one of "media", "gif", "file", "link", "audio" (music) or
/// "voice", as in the global search tabs. The shape follows [`search_global`].
pub async fn search_global_media(
    tg: &Telegram,
    query: &str,
    kind: &str,
    limit: usize,
) -> Result<(Vec<FoundMessage>, usize), UiError> {
    let filter = messages_filter(kind)
        .ok_or_else(|| UiError::new("BAD_REQUEST", "unknown media kind"))?;
    let query = query.trim();
    if query.chars().count() < 2 {
        return Ok((Vec::new(), 0));
    }
    let handles = tg.handles().await?;
    let mut iter = handles
        .client
        .search_all_messages()
        .filter(filter)
        .query(query)
        .limit(limit.clamp(1, 100));
    let mut found = Vec::new();
    while let Some(message) = iter.next().await? {
        found.push(found_message(message));
    }
    let total = iter.total().await.unwrap_or(found.len()).max(found.len());
    Ok((found, total))
}

/// Profile fields echoed back by Telegram after an account edit.
///
/// Each outer `Option` distinguishes a field confirmed/updated in this call
/// from one that was left untouched (for example when `account.updateUsername`
/// reports `USERNAME_NOT_MODIFIED` without returning a `User`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatedProfile {
    pub first_name: Option<String>,
    pub last_name: Option<Option<String>>,
    pub username: Option<Option<String>>,
    pub bio: Option<Option<String>>,
}

/// Telegram's username rules: 5–32 ASCII letters, digits or underscores,
/// starting with a letter, not ending with `_`, and no consecutive `__`.
fn is_valid_username(username: &str) -> bool {
    (5..=32).contains(&username.len())
        && username.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && !username.ends_with('_')
        && !username.contains("__")
        && username
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

/// Strips display punctuation from a phone number while keeping an optional
/// leading `+`, and rejects values that cannot be a Telegram phone number.
fn normalize_contact_phone(raw: &str) -> Result<String, UiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(UiError::new(
            "PHONE_NUMBER_INVALID",
            "Enter a valid phone number.",
        ));
    }
    let mut normalized = String::with_capacity(trimmed.len());
    let mut digits = 0usize;
    for (index, ch) in trimmed.chars().enumerate() {
        if ch == '+' && index == 0 {
            normalized.push(ch);
        } else if ch.is_ascii_digit() {
            normalized.push(ch);
            digits += 1;
        } else if matches!(ch, ' ' | '-' | '(' | ')' | '.') {
            continue;
        } else {
            return Err(UiError::new(
                "PHONE_NUMBER_INVALID",
                "Phone number may only contain digits, +, spaces, hyphens, or parentheses.",
            ));
        }
    }
    if !(5..=15).contains(&digits) {
        return Err(UiError::new(
            "PHONE_NUMBER_INVALID",
            "Enter a valid phone number with country code.",
        ));
    }
    Ok(normalized)
}

/// Updates the signed-in account's first name, last name, bio
/// (`account.updateProfile`), and/or username (`account.updateUsername`).
/// Only fields passed as `Some` are sent; passing `Some("")` for `last_name`,
/// `about`, or `username` clears that field.
pub async fn update_profile(
    tg: &Telegram,
    first_name: Option<&str>,
    last_name: Option<&str>,
    about: Option<&str>,
    username: Option<&str>,
) -> Result<UpdatedProfile, UiError> {
    use grammers_session::Session;
    use grammers_session::types::PeerInfo;

    let first_name = match first_name {
        Some(value) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                return Err(UiError::new(
                    "FIRSTNAME_INVALID",
                    "First name cannot be empty.",
                ));
            }
            Some(trimmed.to_owned())
        }
        None => None,
    };
    let last_name = last_name.map(|value| value.trim().to_owned());
    let about = about.map(|value| value.trim().to_owned());
    let username = match username {
        Some(value) => {
            let cleaned = value.trim().trim_start_matches('@').to_owned();
            if !cleaned.is_empty() && !is_valid_username(&cleaned) {
                return Err(UiError::new(
                    "USERNAME_INVALID",
                    "Username must be 5–32 characters using letters, numbers, or underscores.",
                ));
            }
            Some(cleaned)
        }
        None => None,
    };

    if first_name.is_none() && last_name.is_none() && about.is_none() && username.is_none() {
        return Err(UiError::new(
            "PROFILE_UNCHANGED",
            "No profile changes to save.",
        ));
    }

    let handles = tg.handles().await?;
    let mut updated_user: Option<tl::enums::User> = None;

    if first_name.is_some() || last_name.is_some() || about.is_some() {
        let request = tl::functions::account::UpdateProfile {
            first_name: first_name.clone(),
            last_name: last_name.clone(),
            about: about.clone(),
        };
        updated_user = Some(handles.client.invoke(&request).await?);
    }

    if let Some(username_value) = username.as_ref() {
        let request = tl::functions::account::UpdateUsername {
            username: username_value.clone(),
        };
        match handles.client.invoke(&request).await {
            Ok(user) => updated_user = Some(user),
            Err(err) => {
                let ui_err: UiError = err.into();
                if ui_err.code != "USERNAME_NOT_MODIFIED" {
                    return Err(ui_err);
                }
            }
        }
    }

    if let Some(user) = updated_user.as_ref() {
        handles
            .session
            .cache_peers(vec![PeerInfo::from(user.clone())])
            .await
            .map_err(UiError::internal)?;
    }

    let bio = about.map(|value| (!value.is_empty()).then_some(value));
    match updated_user {
        Some(tl::enums::User::User(user)) => Ok(UpdatedProfile {
            first_name: user.first_name.filter(|s| !s.is_empty()),
            last_name: Some(user.last_name.filter(|s| !s.is_empty())),
            username: Some(user.username.filter(|s| !s.is_empty())),
            bio,
        }),
        _ => Ok(UpdatedProfile {
            first_name,
            last_name: last_name.map(|value| (!value.is_empty()).then_some(value)),
            username: username.map(|value| (!value.is_empty()).then_some(value)),
            bio,
        }),
    }
}

/// Sets the signed-in account's profile photo and returns the new photo's id.
pub async fn set_profile_photo(tg: &Telegram, jpeg: Vec<u8>) -> Result<i64, UiError> {
    let handles = tg.handles().await?;
    let file = upload(tg, &handles, "photo.jpg", "profile-photo", jpeg).await?.raw;
    let tl::enums::photos::Photo::Photo(result) = handles
        .client
        .invoke(&tl::functions::photos::UploadProfilePhoto {
            fallback: false,
            bot: None,
            file: Some(file),
            video: None,
            video_start_ts: None,
            video_emoji_markup: None,
        })
        .await?;
    Ok(result.photo.id())
}

/// Sets the signed-in account's date of birth (day, month, year if shared);
/// `None` removes it.
pub async fn set_birthday(tg: &Telegram, birthday: Option<(i32, i32, Option<i32>)>) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let birthday = birthday.map(|(day, month, year)| tl::types::Birthday { day, month, year }.into());
    handles.client.invoke(&tl::functions::account::UpdateBirthday { birthday }).await?;
    Ok(())
}

/// Document behind an emoji status (plain or collectible); `None` when cleared.
pub fn emoji_status_document(status: &tl::enums::EmojiStatus) -> Option<i64> {
    match status {
        tl::enums::EmojiStatus::Status(s) => Some(s.document_id),
        tl::enums::EmojiStatus::Collectible(s) => Some(s.document_id),
        _ => None,
    }
}

/// Build `account.updateEmojiStatus`; `None` clears the current status.
pub fn emoji_status_request(status: Option<(i64, Option<i32>)>) -> tl::functions::account::UpdateEmojiStatus {
    tl::functions::account::UpdateEmojiStatus {
        emoji_status: match status {
            Some((document_id, until)) => tl::enums::EmojiStatus::Status(tl::types::EmojiStatus { document_id, until }),
            None => tl::enums::EmojiStatus::Empty,
        },
    }
}

pub async fn set_emoji_status(tg: &Telegram, status: Option<(i64, Option<i32>)>) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    handles.client.invoke(&emoji_status_request(status)).await?;
    Ok(())
}

/// Recent statuses first, then Telegram's defaults, deduplicated by document ID.
pub async fn emoji_statuses(tg: &Telegram) -> Result<Vec<i64>, UiError> {
    let handles = tg.handles().await?;
    let recent = handles.client.invoke(&tl::functions::account::GetRecentEmojiStatuses { hash: 0 }).await?;
    let default = handles.client.invoke(&tl::functions::account::GetDefaultEmojiStatuses { hash: 0 }).await?;
    let mut seen = std::collections::HashSet::new();
    Ok([recent, default].into_iter()
        .filter_map(|list| match list {
            tl::enums::account::EmojiStatuses::Statuses(list) => Some(list.statuses),
            tl::enums::account::EmojiStatuses::NotModified => None,
        }).flatten().filter_map(|status| emoji_status_document(&status))
        .filter(|id| seen.insert(*id)).collect())
}

/// Adds a contact by phone number and name (`contacts.importContacts`), caches
/// the imported peer in the session so a chat can open immediately, and returns
/// the resulting [`Contact`] row.
pub async fn import_contact(
    tg: &Telegram,
    phone: &str,
    first_name: &str,
    last_name: &str,
) -> Result<Contact, UiError> {
    use grammers_session::Session;
    use grammers_session::types::{PeerId, PeerInfo};

    let first_name = first_name.trim();
    if first_name.is_empty() {
        return Err(UiError::new("FIRSTNAME_INVALID", "First name is required."));
    }
    let last_name = last_name.trim();
    let phone = normalize_contact_phone(phone)?;

    let handles = tg.handles().await?;
    let request = tl::functions::contacts::ImportContacts {
        contacts: vec![tl::enums::InputContact::InputPhoneContact(
            tl::types::InputPhoneContact {
                client_id: 1,
                phone,
                first_name: first_name.to_owned(),
                last_name: last_name.to_owned(),
                note: None,
            },
        )],
    };
    let tl::enums::contacts::ImportedContacts::Contacts(result) =
        handles.client.invoke(&request).await?;
    if !result.users.is_empty() {
        handles
            .session
            .cache_peers(result.users.iter().cloned().map(PeerInfo::from).collect())
            .await
            .map_err(UiError::internal)?;
    }

    let imported_id = result.imported.iter().find_map(|entry| {
        let tl::enums::ImportedContact::Contact(imported) = entry;
        Some(imported.user_id)
    });
    let Some(user_id) = imported_id else {
        if !result.retry_contacts.is_empty() {
            return Err(UiError::new(
                "CONTACT_IMPORT_RETRY",
                "Telegram asked to retry importing this contact. Try again in a moment.",
            ));
        }
        return Err(UiError::new(
            "CONTACT_NOT_FOUND",
            "No Telegram account was found for this phone number.",
        ));
    };

    let user = result
        .users
        .into_iter()
        .find_map(|user| match user {
            tl::enums::User::User(user) if user.id == user_id && !user.deleted => Some(user),
            _ => None,
        })
        .ok_or_else(|| {
            UiError::new(
                "INTERNAL",
                "Telegram imported the contact but omitted the user record.",
            )
        })?;

    let id = chats::dialog_id(
        PeerId::user(user.id)
            .ok_or_else(|| UiError::new("INTERNAL", "invalid imported user id"))?,
    );
    let title = [user.first_name.as_deref(), user.last_name.as_deref()]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let photo_id = match &user.photo {
        Some(tl::enums::UserProfilePhoto::Photo(photo)) => Some(photo.photo_id.to_string()),
        _ => None,
    };
    let presence = user.status.as_ref().map(chats::presence);
    Ok(Contact {
        id,
        title: if title.is_empty() {
            [first_name, last_name]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            title
        },
        username: user.username.filter(|username| !username.is_empty()),
        phone: user.phone.filter(|phone| !phone.is_empty()),
        photo_id,
        presence,
    })
}

/// One peer row of the sidebar stories bar: their newest story against the
/// highest one already read on any device.
#[derive(Clone)]
pub struct StoriesBarEntry {
    pub peer: i64,
    pub name: String,
    /// `0` when the peer has no avatar photo yet.
    pub photo: i64,
    /// Highest live story id; stories above `max_read_id` are unseen.
    pub max_story_id: i32,
    pub max_read_id: i32,
}

/// The sidebar stories bar: peers with stories, newest story first, from
/// `stories.getAllStories`. Read state changes arrive as
/// [`crate::updates::UiEvent::StoriesChanged`], which refetches this.
pub async fn stories_bar(tg: &Telegram) -> Result<Vec<StoriesBarEntry>, UiError> {
    use grammers_session::{Session, types::{PeerId, PeerInfo}};

    let handles = tg.handles().await?;
    let request = tl::functions::stories::GetAllStories {
        next: false,
        hidden: false,
        state: None,
    };
    let tl::enums::stories::AllStories::Stories(all) = handles.client.invoke(&request).await?
    else {
        return Ok(Vec::new());
    };
    handles
        .session
        .cache_peers(
            all.users
                .iter()
                .cloned()
                .map(PeerInfo::from)
                .chain(all.chats.iter().cloned().map(PeerInfo::from))
                .collect(),
        )
        .await
        .map_err(UiError::internal)?;

    // Both maps are a handful of rows; a linear scan beats a HashMap here.
    let mut rows: Vec<(StoriesBarEntry, i32)> = Vec::new();
    for wrapped in all.peer_stories {
        let stories = match wrapped {
            tl::enums::PeerStories::Stories(stories) => stories,
        };
        let peer_id = chats::dialog_id(PeerId::from(&stories.peer));
        let newest = stories
            .stories
            .iter()
            .filter_map(|story| match story {
                tl::enums::StoryItem::Item(item) => Some(item.date),
                tl::enums::StoryItem::Skipped(item) => Some(item.date),
                tl::enums::StoryItem::Deleted(_) => None,
            })
            .max()
            .unwrap_or(0);
        if newest == 0 {
            continue;
        }
        let (name, photo) = match &stories.peer {
            tl::enums::Peer::User(user_id) => all
                .users
                .iter()
                .find_map(|user| match user {
                    tl::enums::User::User(user) if user.id == user_id.user_id => {
                        let name = [user.first_name.as_deref(), user.last_name.as_deref()]
                            .into_iter()
                            .flatten()
                            .filter(|part| !part.is_empty())
                            .collect::<Vec<_>>()
                            .join(" ");
                        let photo = match &user.photo {
                            Some(tl::enums::UserProfilePhoto::Photo(photo)) => photo.photo_id,
                            _ => 0,
                        };
                        Some((name, photo))
                    }
                    _ => None,
                })
                .unwrap_or_default(),
            tl::enums::Peer::Chat(chat_id) => all
                .chats
                .iter()
                .find_map(|chat| match chat {
                    tl::enums::Chat::Chat(chat) if chat.id == chat_id.chat_id => Some((
                        chat.title.clone(),
                        match &chat.photo {
                            tl::enums::ChatPhoto::Photo(photo) => photo.photo_id,
                            _ => 0,
                        },
                    )),
                    _ => None,
                })
                .unwrap_or_default(),
            tl::enums::Peer::Channel(_) => all
                .chats
                .iter()
                .find_map(|chat| match chat {
                    tl::enums::Chat::Channel(channel) => Some((
                        channel.title.clone(),
                        match &channel.photo {
                            tl::enums::ChatPhoto::Photo(photo) => photo.photo_id,
                            _ => 0,
                        },
                    )),
                    _ => None,
                })
                .unwrap_or_default(),
        };
        rows.push((
            StoriesBarEntry {
                peer: peer_id,
                name,
                photo,
                max_story_id: stories.stories.iter().map(|s| s.id()).max().unwrap_or(0),
                max_read_id: stories.max_read_id.unwrap_or(0),
            },
            newest,
        ));
    }
    rows.sort_by(|a, b| b.1.cmp(&a.1));
    Ok(rows.into_iter().map(|(entry, _)| entry).collect())
}

/// One story of a peer, for the full-screen viewer.
#[derive(Clone)]
pub struct StoryViewEntry {
    pub peer: i64,
    pub name: String,
    pub story_id: i32,
    pub date: i32,
    pub expire_date: i32,
    pub caption: Option<String>,
    /// Photo document id; `0` when the story carries no photo.
    pub photo_id: i64,
}

fn story_photo_id(media: &tl::enums::MessageMedia) -> i64 {
    match media {
        tl::enums::MessageMedia::Photo(wrapped) => match &wrapped.photo {
            Some(tl::enums::Photo::Photo(photo)) => photo.id,
            _ => 0,
        },
        _ => 0,
    }
}

/// Parse a `stories.getStoriesById` answer into viewer rows. Names come from
/// the answer's own users/chats, so this is testable without a session.
fn parse_stories_items(
    stories: tl::enums::stories::Stories,
    peer: i64,
) -> Vec<StoryViewEntry> {
    let tl::enums::stories::Stories::Stories(stories) = stories;
    // The answer carries no peer row; the story's own `from_id` names it.
    let owner = stories
        .stories
        .iter()
        .filter_map(|item| match item {
            tl::enums::StoryItem::Item(item) => item.from_id.as_ref(),
            tl::enums::StoryItem::Skipped(_) => None,
            tl::enums::StoryItem::Deleted(_) => None,
        })
        .next();
    let name = owner
        .map(|owner| peer_name_of(owner, &stories.users, &stories.chats))
        .unwrap_or_default();
    stories
        .stories
        .iter()
        .filter_map(|item| match item {
            tl::enums::StoryItem::Item(item) => Some(StoryViewEntry {
                peer,
                name: name.clone(),
                story_id: item.id,
                date: item.date,
                expire_date: item.expire_date,
                caption: item.caption.clone(),
                photo_id: story_photo_id(&item.media),
            }),
            _ => None,
        })
        .collect()
}

fn peer_name_of(
    peer: &tl::enums::Peer,
    users: &[tl::enums::User],
    chats: &[tl::enums::Chat],
) -> String {
    for user in users {
        if let tl::enums::User::User(user) = user
            && matches!(peer, tl::enums::Peer::User(id) if id.user_id == user.id)
        {
            return [user.first_name.as_deref(), user.last_name.as_deref()]
                .into_iter()
                .flatten()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
        }
    }
    for chat in chats {
        let matches = match (peer, chat) {
            (tl::enums::Peer::Chat(id), tl::enums::Chat::Chat(chat)) => id.chat_id == chat.id,
            (tl::enums::Peer::Channel(id), tl::enums::Chat::Channel(channel)) => {
                id.channel_id == channel.id
            }
            _ => false,
        };
        if matches {
            return match chat {
                tl::enums::Chat::Chat(chat) => chat.title.clone(),
                tl::enums::Chat::Channel(channel) => channel.title.clone(),
                _ => String::new(),
            };
        }
    }
    String::new()
}

/// The stories of one peer by id, for the full-screen viewer.
pub async fn stories_items(
    tg: &Telegram,
    peer: i64,
    ids: &[i32],
) -> Result<Vec<StoryViewEntry>, UiError> {
    let handles = tg.handles().await?;
    let peer_ref = resolve_peer(&handles, peer).await?;
    let request = tl::functions::stories::GetStoriesById {
        peer: (&peer_ref).into(),
        id: ids.to_vec(),
    };
    let answer = handles.client.invoke(&request).await?;
    Ok(parse_stories_items(answer, peer))
}

/// Mark a peer's stories as read up to `max_id`.
pub async fn stories_read(tg: &Telegram, peer: i64, max_id: i32) -> Result<(), UiError> {
    if crate::chats::ghost_mode() {
        return Ok(());
    }
    let handles = tg.handles().await?;
    let peer_ref = resolve_peer(&handles, peer).await?;
    let request = tl::functions::stories::ReadStories {
        peer: (&peer_ref).into(),
        max_id,
    };
    handles.client.invoke(&request).await?;
    Ok(())
}

#[cfg(test)]
mod quote_reply_id_tests {
    use super::{quote_reply_id, tl};

    fn reply_header(
        quote: bool,
        reply_to_msg_id: Option<i32>,
        reply_to_peer_id: Option<tl::enums::Peer>,
        quote_text: Option<String>,
    ) -> tl::enums::MessageReplyHeader {
        tl::enums::MessageReplyHeader::Header(tl::types::MessageReplyHeader {
            reply_to_scheduled: false,
            forum_topic: false,
            quote,
            reply_to_ephemeral: false,
            reply_to_msg_id,
            reply_to_peer_id,
            reply_from: None,
            reply_media: None,
            reply_to_top_id: None,
            quote_text,
            quote_entities: None,
            quote_offset: None,
            todo_item_id: None,
            poll_option: None,
            quote_rich: None,
        })
    }

    fn message(reply_to: Option<tl::enums::MessageReplyHeader>) -> tl::enums::Message {
        tl::enums::Message::Message(tl::types::Message {
            out: false,
            mentioned: false,
            media_unread: false,
            silent: false,
            post: false,
            from_scheduled: false,
            legacy: false,
            edit_hide: false,
            pinned: false,
            noforwards: false,
            invert_media: false,
            offline: false,
            video_processing_pending: false,
            paid_suggested_post_stars: false,
            paid_suggested_post_ton: false,
            id: 21,
            from_id: Some(tl::enums::Peer::User(tl::types::PeerUser { user_id: 100 })),
            from_boosts_applied: None,
            from_rank: None,
            peer_id: tl::enums::Peer::Chat(tl::types::PeerChat { chat_id: -300 }),
            saved_peer_id: None,
            fwd_from: None,
            via_bot_id: None,
            via_business_bot_id: None,
            guestchat_via_from: None,
            reply_to,
            date: 1_796_400_000,
            message: "resposta com citação".into(),
            media: None,
            reply_markup: None,
            entities: None,
            views: None,
            forwards: None,
            replies: None,
            edit_date: None,
            post_author: None,
            grouped_id: None,
            reactions: None,
            restriction_reason: None,
            ttl_period: None,
            quick_reply_shortcut_id: None,
            effect: None,
            factcheck: None,
            report_delivery_until_date: None,
            paid_message_stars: None,
            suggested_post: None,
            schedule_repeat_period: None,
            summary_from_language: None,
            rich_message: None,
        })
    }

    #[test]
    fn plain_reply_is_not_a_quote() {
        let raw = message(Some(reply_header(false, Some(11), None, None)));
        assert_eq!(quote_reply_id(&raw), None);
    }

    #[test]
    fn same_chat_quote_points_at_the_replied_message() {
        let raw = message(Some(reply_header(true, Some(11), None, Some("trecho".into()))));
        assert_eq!(quote_reply_id(&raw), Some(11));
    }

    #[test]
    fn quote_entities_alone_mark_a_quote() {
        let raw = message(Some(reply_header(false, Some(11), None, None)));
        // Rebuild with only quote_entities set.
        let tl::enums::Message::Message(msg) = raw else {
            unreachable!()
        };
        let tl::enums::MessageReplyHeader::Header(mut header) = msg.reply_to.unwrap() else {
            unreachable!()
        };
        header.quote_entities = Some(Vec::new());
        let raw = tl::enums::Message::Message(tl::types::Message {
            reply_to: Some(tl::enums::MessageReplyHeader::Header(header)),
            ..msg
        });
        assert_eq!(quote_reply_id(&raw), Some(11));
    }

    #[test]
    fn cross_chat_quote_yields_none() {
        let peer = Some(tl::enums::Peer::Channel(tl::types::PeerChannel {
            channel_id: -1_000_644_444,
        }));
        let raw = message(Some(reply_header(true, Some(11), peer, Some("trecho".into()))));
        assert_eq!(quote_reply_id(&raw), None);
    }

    #[test]
    fn story_reply_and_headerless_messages_yield_none() {
        let raw = message(Some(tl::enums::MessageReplyHeader::MessageReplyStoryHeader(
            tl::types::MessageReplyStoryHeader {
                peer: tl::enums::Peer::User(tl::types::PeerUser { user_id: 100 }),
                story_id: 7,
            },
        )));
        assert_eq!(quote_reply_id(&raw), None);
        let raw = message(None);
        assert_eq!(quote_reply_id(&raw), None);
        let raw = tl::enums::Message::Empty(tl::types::MessageEmpty { id: 3, peer_id: None });
        assert_eq!(quote_reply_id(&raw), None);
    }
}

#[cfg(test)]
mod account_contacts_tests {
    use super::{emoji_status_document, emoji_status_request, is_valid_username, json_number, normalize_contact_phone, tl};

    #[test]
    fn emoji_status_request_sets_and_clears() {
        let set = emoji_status_request(Some((42, None)));
        assert_eq!(emoji_status_document(&set.emoji_status), Some(42));
        let clear = emoji_status_request(None);
        assert!(matches!(clear.emoji_status, tl::enums::EmojiStatus::Empty));
    }

    #[test]
    fn reads_account_reaction_limit_from_app_config() {
        let value = tl::types::JsonObject {
            value: vec![tl::types::JsonObjectValue {
                key: "reactions_user_max_premium".into(),
                value: tl::enums::Jsonvalue::JsonNumber(tl::types::JsonNumber { value: 3.0 }),
            }
            .into()],
        };
        let value = tl::enums::Jsonvalue::JsonObject(value);
        assert_eq!(json_number(&value, "reactions_user_max_premium"), Some(3));
        assert_eq!(json_number(&value, "reactions_user_max_default"), None);
    }

    #[test]
    fn username_validation_follows_telegram_rules() {
        assert!(is_valid_username("alex_sample_demo"));
        assert!(is_valid_username("a1234"));
        assert!(!is_valid_username("abcd"));
        assert!(!is_valid_username("1alex"));
        assert!(!is_valid_username("_alex"));
        assert!(!is_valid_username("alex_"));
        assert!(!is_valid_username("alex__demo"));
        assert!(!is_valid_username("alex-demo"));
        assert!(!is_valid_username(&"a".repeat(33)));
    }

    #[test]
    fn contact_phone_normalization_strips_punctuation_and_validates() {
        assert_eq!(
            normalize_contact_phone(" +55 (11) 98765-4321 ").unwrap(),
            "+5511987654321"
        );
        assert_eq!(
            normalize_contact_phone("12025550147").unwrap(),
            "12025550147"
        );
        assert_eq!(normalize_contact_phone("").unwrap_err().code, "PHONE_NUMBER_INVALID");
        assert_eq!(normalize_contact_phone("1234").unwrap_err().code, "PHONE_NUMBER_INVALID");
        assert_eq!(
            normalize_contact_phone("+55 11 abcdef").unwrap_err().code,
            "PHONE_NUMBER_INVALID"
        );
        assert_eq!(
            normalize_contact_phone("55+11987654321").unwrap_err().code,
            "PHONE_NUMBER_INVALID"
        );
    }
}

#[cfg(test)]
mod global_search_filter_tests {
    use super::{
        FoundMessage, GlobalSearchPager, GlobalSearchSource, UiError, chats, messages_filter,
    };
    use std::collections::VecDeque;
    use std::future::Future;
    use std::pin::Pin;
    use grammers_client::tl::enums::MessagesFilter as F;

    enum Step {
        Message(FoundMessage),
        Error,
        End,
    }

    struct FakeSearchSource(VecDeque<Step>);

    impl GlobalSearchSource for FakeSearchSource {
        fn next<'a>(
            &'a mut self,
        ) -> Pin<Box<dyn Future<Output = Result<Option<FoundMessage>, UiError>> + Send + 'a>> {
            Box::pin(async move {
                match self.0.pop_front().unwrap_or(Step::End) {
                    Step::Message(message) => Ok(Some(message)),
                    Step::Error => Err(UiError::new("NETWORK", "synthetic failure")),
                    Step::End => Ok(None),
                }
            })
        }
    }

    fn synthetic_message(peer_id: i64, id: i32) -> FoundMessage {
        use crate::store::chats::MessageRow;
        FoundMessage {
            message: MessageRow {
                id,
                peer_id,
                sender_id: None,
                sender_name: String::new(),
                sender_photo: None,
                unread_mention: false,
                media_unread: false,
                sender_rank: String::new(),
                date: 1_700_000_000,
                text: format!("message {id}"),
                kind: "text".into(),
                sticker_emoji: String::new(),
                special_media: None,
                outgoing: false,
                protected: false,
                expires: false,
                edited: false,
                send_state: Default::default(),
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
                reply_to_id: None,
                comments: 0,
                views: 0,
                forward_from: String::new(),
                forward_id: 0,
                entities: Vec::new(),
                web: None,
                buttons: Vec::new(),
                poll: None,
            },
            peer: chats::PeerSummary {
                kind: "group".into(),
                is_group: true,
                title: "Synthetic".into(),
                photo_id: None,
                verified: false,
            },
        }
    }

    fn pager(steps: impl IntoIterator<Item = Step>) -> GlobalSearchPager {
        GlobalSearchPager {
            source: Box::new(FakeSearchSource(steps.into_iter().collect())),
            ready: VecDeque::new(),
            done: false,
            seen: Default::default(),
        }
    }

    #[test]
    fn kinds_map_to_expected_input_filters() {
        assert!(matches!(
            messages_filter("media"),
            Some(F::InputMessagesFilterPhotoVideo)
        ));
        assert!(matches!(
            messages_filter("gif"),
            Some(F::InputMessagesFilterGif)
        ));
        assert!(matches!(
            messages_filter("file"),
            Some(F::InputMessagesFilterDocument)
        ));
        assert!(matches!(
            messages_filter("link"),
            Some(F::InputMessagesFilterUrl)
        ));
        assert!(matches!(
            messages_filter("audio"),
            Some(F::InputMessagesFilterMusic)
        ));
        assert!(matches!(
            messages_filter("voice"),
            Some(F::InputMessagesFilterVoice)
        ));
        assert!(matches!(messages_filter("photo"), Some(F::InputMessagesFilterPhotos)));
        assert!(matches!(messages_filter("video"), Some(F::InputMessagesFilterVideo)));
        assert!(matches!(messages_filter("mentions"), Some(F::InputMessagesFilterMyMentions)));
        assert!(messages_filter("chat").is_none());
    }

    #[tokio::test]
    async fn pager_resumes_after_mid_page_error_without_losing_consumed_rows() {
        let mut pager = pager([
            Step::Message(synthetic_message(1, 1)),
            Step::Error,
            Step::Message(synthetic_message(1, 2)),
            Step::Message(synthetic_message(1, 3)),
            Step::End,
        ]);
        assert!(matches!(pager.next_page(2).await, Err(error) if error.code == "NETWORK"));

        let page = pager.next_page(2).await.unwrap();
        assert_eq!(page.messages.iter().map(|row| row.message.id).collect::<Vec<_>>(), [1, 2]);
        assert!(page.has_more);

        let page = pager.next_page(2).await.unwrap();
        assert_eq!(page.messages.iter().map(|row| row.message.id).collect::<Vec<_>>(), [3]);
        assert!(!page.has_more);
    }

    #[tokio::test]
    async fn pager_resumes_when_lookahead_errors_after_a_full_page() {
        let mut pager = pager([
            Step::Message(synthetic_message(1, 10)),
            Step::Message(synthetic_message(1, 11)),
            Step::Error,
            Step::Message(synthetic_message(1, 12)),
            Step::End,
        ]);
        assert!(matches!(pager.next_page(2).await, Err(error) if error.code == "NETWORK"));

        let page = pager.next_page(2).await.unwrap();
        assert_eq!(page.messages.iter().map(|row| row.message.id).collect::<Vec<_>>(), [10, 11]);
        assert!(page.has_more);
        let page = pager.next_page(2).await.unwrap();
        assert_eq!(page.messages.iter().map(|row| row.message.id).collect::<Vec<_>>(), [12]);
        assert!(!page.has_more);
    }

    #[tokio::test]
    async fn pager_skips_duplicates_and_detects_an_exact_page_end() {
        let mut pager = pager([
            Step::Message(synthetic_message(3, 20)),
            Step::Message(synthetic_message(3, 20)),
            Step::Message(synthetic_message(3, 21)),
            Step::End,
        ]);
        let page = pager.next_page(2).await.unwrap();
        assert_eq!(page.messages.iter().map(|row| row.message.id).collect::<Vec<_>>(), [20, 21]);
        assert!(!page.has_more);
        assert!(pager.next_page(2).await.unwrap().messages.is_empty());
    }
}

#[cfg(test)]
mod stories_items_tests {
    use super::parse_stories_items;
    use grammers_client::tl;

    fn user_fixture() -> tl::types::User {
        tl::types::User {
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
            id: 0,
            access_hash: None,
            first_name: None,
            last_name: None,
            username: None,
            phone: None,
            photo: None,
            status: None,
            bot_info_version: None,
            restriction_reason: None,
            bot_inline_placeholder: None,
            lang_code: None,
            emoji_status: None,
            usernames: None,
            stories_max_id: None,
            color: None,
            profile_color: None,
            bot_active_users: None,
            bot_verification_icon: None,
            send_paid_messages_stars: None,
            linked_community_id: None,
        }
    }


    fn story_item(id: i32, caption: Option<&str>) -> tl::enums::StoryItem {
        tl::enums::StoryItem::Item(Box::new(tl::types::StoryItem {
            pinned: false,
            public: true,
            close_friends: false,
            min: false,
            noforwards: false,
            edited: false,
            contacts: false,
            selected_contacts: false,
            out: false,
            id,
            date: 1_800_000_000 + id,
            from_id: Some(tl::enums::Peer::User(tl::types::PeerUser { user_id: 7 })),
            fwd_from: None,
            expire_date: 1_800_086_400,
            caption: caption.map(str::to_string),
            entities: None,
            media: tl::enums::MessageMedia::Photo(tl::types::MessageMediaPhoto {
                spoiler: false,
                live_photo: false,
                photo: Some(tl::enums::Photo::Photo(tl::types::Photo {
                    id: 4242 + i64::from(id),
                    has_stickers: false,
                    access_hash: 1,
                    file_reference: vec![],
                    date: 1_800_000_000,
                    sizes: vec![],
                    video_sizes: None,
                    dc_id: 2,
                })),
                ttl_seconds: None,
                video: None,
            }),
            media_areas: None,
            privacy: None,
            views: None,
            sent_reaction: None,
            albums: None,
            music: None,
        }))
    }

    fn answer(stories: Vec<tl::enums::StoryItem>) -> tl::enums::stories::Stories {
        tl::enums::stories::Stories::Stories(tl::types::stories::Stories {
            count: stories.len() as i32,
            stories,
            pinned_to_top: None,
            chats: Vec::new(),
            users: vec![tl::enums::User::User(tl::types::User {
                id: 7,
                first_name: Some("Ana".into()),
                last_name: Some("Silva".into()),
                ..user_fixture()
            })],
        })
    }

    #[test]
    fn parses_photo_stories_with_peer_name() {
        let entries = parse_stories_items(
            answer(vec![story_item(3, Some("oi")), story_item(4, None)]),
            1007,
        );
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].peer, 1007);
        assert_eq!(entries[0].name, "Ana Silva");
        assert_eq!(entries[0].story_id, 3);
        assert_eq!(entries[0].photo_id, 4245);
        assert_eq!(entries[0].caption.as_deref(), Some("oi"));
        assert_eq!(entries[1].photo_id, 4246);
        assert!(entries[1].caption.is_none());
    }

    #[test]
    fn skips_non_item_stories() {
        let entries = parse_stories_items(
            answer(vec![tl::enums::StoryItem::Skipped(tl::types::StoryItemSkipped {
                close_friends: false,
                live: false,
                id: 9,
                date: 1_800_000_000,
                expire_date: 1_800_086_400,
            })]),
            1007,
        );
        assert!(entries.is_empty());
    }
}

#[cfg(test)]
mod upload_cancel_tests {
    use super::Counting;
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    async fn cancelling_stops_the_upload_at_the_next_read() {
        let flag = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::clone(&flag);
        let mut reader = Counting {
            inner: std::io::Cursor::new(vec![0_u8; 8]),
            read: 0,
            reported: 0,
            report: Box::new(|_| {}),
            cancelled: Box::new(move || cancelled.load(Ordering::Relaxed)),
        };
        let mut part = [0_u8; 4];
        reader.read_exact(&mut part).await.unwrap();
        flag.store(true, Ordering::Relaxed);
        assert!(reader.read_exact(&mut part).await.is_err());
    }
}

#[cfg(test)]
mod gif_search_tests {
    use super::*;

    #[test]
    fn gif_results_keep_each_document_once_with_the_next_page() {
        let found = |id: i64| {
            tl::enums::BotInlineResult::BotInlineMediaResult(tl::types::BotInlineMediaResult {
                id: id.to_string(),
                r#type: "gif".into(),
                photo: None,
                document: Some(preview_sticker(id, "x").raw.into()),
                title: None,
                description: None,
                send_message: tl::types::BotInlineMessageMediaAuto {
                    invert_media: false,
                    message: String::new(),
                    entities: None,
                    reply_markup: None,
                }
                .into(),
            })
        };
        let (gifs, next) = gif_results(tl::types::messages::BotResults {
            gallery: true,
            query_id: 1,
            next_offset: Some("50".into()),
            switch_pm: None,
            switch_webview: None,
            results: vec![found(1), found(2), found(1)],
            cache_time: 0,
            users: Vec::new(),
        });
        assert_eq!(gifs.iter().map(|gif| gif.id).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(next, "50");
    }
}

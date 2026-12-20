//! Creating the peer-to-many chats from the drawer: basic groups
//! (`messages.createChat`) and channels (`channels.createChannel`). Member
//! Member management: editing info, photo, invite link, admins and members (the Manage box).

use grammers_client::tl;
use grammers_session::Session;
use grammers_session::types::{PeerId, PeerInfo, PeerKind};

use crate::chats::{dialog_id, resolve_peer};
use crate::error::UiError;
use crate::tg::Telegram;

/// The `chats` vector of an `Updates` response, for the chats Telegram
/// echoes back when something about them changed.
fn updates_chats(updates: &tl::enums::Updates) -> &[tl::enums::Chat] {
    const EMPTY: &[tl::enums::Chat] = &[];
    match updates {
        tl::enums::Updates::Updates(updates) => &updates.chats,
        tl::enums::Updates::Combined(updates) => &updates.chats,
        _ => EMPTY,
    }
}

/// Remembers every chat of an `Updates` response in the session, so the
/// created peer can be resolved (opened, renamed) right after creation.
async fn cache_updates_peers(
    tg_handles: &crate::tg::Handles,
    updates: &tl::enums::Updates,
) -> Result<(), UiError> {
    let peers = updates_chats(updates)
        .iter()
        .cloned()
        .map(PeerInfo::from)
        .collect::<Vec<_>>();
    tg_handles
        .session
        .cache_peers(peers)
        .await
        .map_err(UiError::internal)
}

/// The dialog ID of the basic group Telegram just created. `createChat`
/// answers with exactly one plain `Chat` in its updates.
fn created_group_id(updates: &tl::enums::Updates) -> Option<i64> {
    updates_chats(updates).iter().find_map(|chat| {
        let tl::enums::Chat::Chat(chat) = chat else {
            return None;
        };
        PeerId::chat(chat.id).map(dialog_id)
    })
}

/// The dialog ID of the channel Telegram just created, plain or supergroup.
fn created_channel_id(updates: &tl::enums::Updates) -> Option<i64> {
    updates_chats(updates).iter().find_map(|chat| {
        let tl::enums::Chat::Channel(channel) = chat else {
            return None;
        };
        PeerId::channel(channel.id).map(dialog_id)
    })
}

/// Creates a basic group named `title` with the given contacts (dialog IDs,
/// as the contacts list reports them) and returns the new chat's dialog ID.
pub async fn create_group(tg: &Telegram, title: &str, members: &[i64]) -> Result<i64, UiError> {
    let handles = tg.handles().await?;
    let mut users = Vec::with_capacity(members.len());
    for member in members {
        let peer = resolve_peer(&handles, *member).await?;
        users.push(tl::enums::InputUser::from(peer));
    }
    let request = tl::functions::messages::CreateChat {
        users,
        title: title.to_owned(),
        ttl_period: None,
    };
    let tl::enums::messages::InvitedUsers::Users(invited) =
        handles.client.invoke(&request).await?;
    cache_updates_peers(&handles, &invited.updates).await?;
    created_group_id(&invited.updates).ok_or_else(|| {
        UiError::new("INTERNAL", "the created chat was not in the response")
    })
}

/// Creates a channel (or public group when `megagroup`) named `title` with
/// `about` as its description. A public channel claims `username` right
/// after; without one the channel stays private. Returns the dialog ID.
pub async fn create_channel(
    tg: &Telegram,
    title: &str,
    about: &str,
    megagroup: bool,
    username: Option<&str>,
) -> Result<i64, UiError> {
    let handles = tg.handles().await?;
    let request = tl::functions::channels::CreateChannel {
        broadcast: !megagroup,
        megagroup,
        for_import: false,
        forum: false,
        title: title.to_owned(),
        about: about.to_owned(),
        geo_point: None,
        address: None,
        ttl_period: None,
    };
    let updates = handles.client.invoke(&request).await?;
    cache_updates_peers(&handles, &updates).await?;
    let peer = resolve_peer(
        &handles,
        created_channel_id(&updates)
            .ok_or_else(|| UiError::new("INTERNAL", "the created channel was not in the response"))?,
    )
    .await?;
    if let Some(username) = username {
        let request = tl::functions::channels::UpdateUsername {
            channel: tl::enums::InputChannel::from(peer),
            username: username.to_owned(),
        };
        handles.client.invoke(&request).await?;
    }
    Ok(peer.into())
}

/// Saves the Manage box's changed fields only: title and description.
pub async fn edit_chat_info(
    tg: &Telegram,
    peer_id: i64,
    title: Option<&str>,
    about: Option<&str>,
) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    if let Some(title) = title {
        if peer.id.kind() == PeerKind::Channel {
            handles
                .client
                .invoke(&tl::functions::channels::EditTitle {
                    channel: (&peer).into(),
                    title: title.to_owned(),
                })
                .await?;
        } else {
            handles
                .client
                .invoke(&tl::functions::messages::EditChatTitle {
                    chat_id: peer.id.bare_id().unwrap_or_default(),
                    title: title.to_owned(),
                })
                .await?;
        }
    }
    if let Some(about) = about {
        handles
            .client
            .invoke(&tl::functions::messages::EditChatAbout {
                peer: (&peer).into(),
                about: about.to_owned(),
            })
            .await?;
    }
    Ok(())
}

/// Sets or removes the chat photo.
pub async fn set_chat_photo(
    tg: &Telegram,
    peer_id: i64,
    file: Option<(String, Vec<u8>)>,
) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let photo: tl::enums::InputChatPhoto = match file {
        Some((name, bytes)) => tl::types::InputChatUploadedPhoto {
            file: Some(
                crate::actions::upload(tg, &handles, &name, "manage-chat-photo", bytes)
                    .await?
                    .raw,
            ),
            video: None,
            video_start_ts: None,
            video_emoji_markup: None,
        }
        .into(),
        None => tl::enums::InputChatPhoto::Empty,
    };
    if peer.id.kind() == PeerKind::Channel {
        handles
            .client
            .invoke(&tl::functions::channels::EditPhoto {
                channel: (&peer).into(),
                photo,
            })
            .await?;
    } else {
        handles
            .client
            .invoke(&tl::functions::messages::EditChatPhoto {
                chat_id: peer.id.bare_id().unwrap_or_default(),
                photo,
            })
            .await?;
    }
    Ok(())
}

/// Revokes the primary link (or creates one) and returns the new link.
pub async fn revoke_invite_link(tg: &Telegram, peer_id: i64) -> Result<String, UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let request = tl::functions::messages::ExportChatInvite {
        legacy_revoke_permanent: true,
        request_needed: false,
        peer: (&peer).into(),
        expire_date: None,
        usage_limit: None,
        title: None,
        subscription_pricing: None,
    };
    match handles.client.invoke(&request).await? {
        tl::enums::ExportedChatInvite::ChatInviteExported(invite) => Ok(invite.link),
        _ => Err(UiError::new(
            "INTERNAL",
            "Telegram did not return an invite link",
        )),
    }
}

/// Takes admin rights away.
pub async fn demote_admin(tg: &Telegram, peer_id: i64, user_id: i64) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let user = resolve_peer(&handles, user_id).await?;
    handles.client.set_admin_rights(peer, user).await?;
    Ok(())
}

/// Removes a member.
pub async fn remove_member(tg: &Telegram, peer_id: i64, user_id: i64) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let user = resolve_peer(&handles, user_id).await?;
    handles.client.kick_participant(peer, user).await?;
    Ok(())
}

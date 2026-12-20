//! Telegram shared chat folders (chatlists) and their official invite links.

use grammers_client::tl;
use grammers_session::types::PeerId;
use serde::Serialize;

use crate::{
    chats::{self, resolve_peer},
    error::UiError,
    tg::Telegram,
};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedLink {
    pub title: String,
    pub url: String,
    pub slug: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharePreview {
    pub title: String,
    pub peers: Vec<i64>,
    pub already_joined: bool,
}

fn chatlist(id: i32) -> tl::enums::InputChatlist {
    tl::types::InputChatlistDialogFilter { filter_id: id }.into()
}

fn dialog_peer_id(peer: tl::enums::Peer) -> Option<i64> {
    match peer {
        tl::enums::Peer::User(peer) => PeerId::user(peer.user_id).map(chats::dialog_id),
        tl::enums::Peer::Chat(peer) => PeerId::chat(peer.chat_id).map(chats::dialog_id),
        tl::enums::Peer::Channel(peer) => PeerId::channel(peer.channel_id).map(chats::dialog_id),
    }
}

fn slug_from_link(link: &str) -> Result<String, UiError> {
    let trimmed = link.trim();
    let path = trimmed
        .strip_prefix("https://t.me/addlist/")
        .or_else(|| trimmed.strip_prefix("http://t.me/addlist/"))
        .or_else(|| trimmed.strip_prefix("https://telegram.me/addlist/"))
        .or_else(|| trimmed.strip_prefix("http://telegram.me/addlist/"))
        .or_else(|| trimmed.strip_prefix("t.me/addlist/"))
        .ok_or_else(|| {
            UiError::new(
                "CHATLIST_LINK_INVALID",
                "expected an official Telegram addlist link",
            )
        })?;
    let slug = path.split(['?', '#', '/']).next().unwrap_or_default();
    if slug.is_empty()
        || !slug
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(UiError::new(
            "CHATLIST_LINK_INVALID",
            "invalid Telegram chat list link",
        ));
    }
    Ok(slug.to_owned())
}

/// Lists active official invite links for an owned shared chat list.
pub async fn links(tg: &Telegram, folder_id: i32) -> Result<Vec<SharedLink>, UiError> {
    let handles = tg.handles().await?;
    let result = handles
        .client
        .invoke(&tl::functions::chatlists::GetExportedInvites {
            chatlist: chatlist(folder_id),
        })
        .await?;
    let tl::enums::chatlists::ExportedInvites::Invites(result) = result;
    Ok(result
        .invites
        .into_iter()
        .filter_map(|invite| match invite {
            tl::enums::ExportedChatlistInvite::Invite(invite) => Some(SharedLink {
                title: invite.title,
                slug: invite.url.rsplit('/').next().unwrap_or_default().to_owned(),
                url: invite.url,
            }),
        })
        .collect())
}

/// Creates a share link only for a normal editable folder and peers explicitly included in it.
pub async fn create_link(
    tg: &Telegram,
    folder_id: i32,
    title: &str,
    selected: &[i64],
) -> Result<SharedLink, UiError> {
    if folder_id <= 0 || title.trim().is_empty() || title.encode_utf16().count() > 32 {
        return Err(UiError::new(
            "CHATLIST_SHARE_INVALID",
            "share name must contain 1 to 32 characters",
        ));
    }
    if selected.is_empty() || selected.len() > 100 {
        return Err(UiError::new(
            "CHATLIST_PEER_LIMIT",
            "select between 1 and 100 conversations",
        ));
    }
    let folders = chats::folders(
        tg,
        match tg.state().await? {
            crate::tg::UiState::Ready { me } => me.id,
            _ => return Err(UiError::new("NOT_AUTHORIZED", "sign in to share folders")),
        },
    )
    .await?;
    let folder = folders
        .iter()
        .find(|folder| folder.id == folder_id && folder.editable)
        .ok_or_else(|| {
            UiError::new(
                "FOLDER_UNSUPPORTED",
                "only an editable folder can be shared",
            )
        })?;
    if selected.iter().any(|peer| !folder.include.contains(peer)) {
        return Err(UiError::new(
            "CHATLIST_PEER_FORBIDDEN",
            "shared conversations must be included in this folder",
        ));
    }
    let handles = tg.handles().await?;
    let mut peers = Vec::with_capacity(selected.len());
    for id in selected {
        peers.push((&resolve_peer(&handles, *id).await?).into());
    }
    let result = handles
        .client
        .invoke(&tl::functions::chatlists::ExportChatlistInvite {
            chatlist: chatlist(folder_id),
            title: title.trim().to_owned(),
            peers,
        })
        .await?;
    let tl::enums::chatlists::ExportedChatlistInvite::Invite(result) = result;
    let tl::enums::ExportedChatlistInvite::Invite(invite) = result.invite;
    Ok(SharedLink {
        title: invite.title,
        slug: invite.url.rsplit('/').next().unwrap_or_default().to_owned(),
        url: invite.url,
    })
}

pub async fn revoke_link(tg: &Telegram, folder_id: i32, slug: &str) -> Result<(), UiError> {
    if slug.is_empty()
        || !slug
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(UiError::new("CHATLIST_LINK_INVALID", "invalid invite slug"));
    }
    let handles = tg.handles().await?;
    let revoked = handles
        .client
        .invoke(&tl::functions::chatlists::DeleteExportedInvite {
            chatlist: chatlist(folder_id),
            slug: slug.to_owned(),
        })
        .await?;
    if revoked {
        Ok(())
    } else {
        Err(UiError::new(
            "CHATLIST_REVOKE_FAILED",
            "Telegram did not revoke this link",
        ))
    }
}

pub async fn preview(tg: &Telegram, link: &str) -> Result<SharePreview, UiError> {
    let slug = slug_from_link(link)?;
    let handles = tg.handles().await?;
    let result = handles
        .client
        .invoke(&tl::functions::chatlists::CheckChatlistInvite { slug })
        .await?;
    let (title, peers, already_joined) = match result {
        tl::enums::chatlists::ChatlistInvite::Invite(invite) => (
            match invite.title {
                tl::enums::TextWithEntities::Entities(title) => title.text,
            },
            invite
                .peers
                .into_iter()
                .filter_map(dialog_peer_id)
                .collect(),
            false,
        ),
        tl::enums::chatlists::ChatlistInvite::Already(invite) => (
            String::new(),
            invite
                .missing_peers
                .into_iter()
                .filter_map(dialog_peer_id)
                .collect(),
            true,
        ),
    };
    Ok(SharePreview {
        title,
        peers,
        already_joined,
    })
}

/// Applies the user's confirmed peer selection after previewing the invite.
pub async fn join(tg: &Telegram, link: &str, selected: &[i64]) -> Result<(), UiError> {
    let slug = slug_from_link(link)?;
    if selected.is_empty() || selected.len() > 100 {
        return Err(UiError::new(
            "CHATLIST_PEER_LIMIT",
            "select between 1 and 100 conversations",
        ));
    }
    let handles = tg.handles().await?;
    let mut peers = Vec::with_capacity(selected.len());
    for id in selected {
        peers.push((&resolve_peer(&handles, *id).await?).into());
    }
    handles
        .client
        .invoke(&tl::functions::chatlists::JoinChatlistInvite { slug, peers })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::slug_from_link;

    #[test]
    fn accepts_only_official_addlist_links_and_ignores_tracking_query() {
        assert_eq!(
            slug_from_link("https://t.me/addlist/AbC_123?start=home").unwrap(),
            "AbC_123"
        );
        assert_eq!(
            slug_from_link("http://telegram.me/addlist/list-x#share").unwrap(),
            "list-x"
        );
        assert!(slug_from_link("https://example.com/addlist/secret").is_err());
        assert!(slug_from_link("https://t.me/addlist/").is_err());
        assert!(slug_from_link("https://t.me/addlist/../joinchat").is_err());
    }
}

//! The profile photos of a peer: the current one and, for users, the earlier ones.

use std::path::PathBuf;

use grammers_client::tl;
use grammers_session::types::PeerKind;

use crate::chats::resolve_peer;
use crate::error::UiError;
use crate::media::{self, ImageSource};
use crate::tg::Telegram;

/// Photos asked for at once.
const PAGE: i32 = 50;

#[derive(Clone, Debug)]
pub struct ProfilePhoto {
    pub id: i64,
    pub date: i64,
    full: ImageSource,
    thumb: ImageSource,
    input: tl::enums::InputPhoto,
}

impl ProfilePhoto {
    fn new(photo: tl::enums::Photo) -> Option<Self> {
        let full = media::photo_source(&photo, media::pick_largest)?;
        let thumb = media::photo_source(&photo, media::pick_thumb)?;
        let tl::enums::Photo::Photo(photo) = photo else { return None };
        Some(Self {
            id: photo.id,
            date: photo.date.into(),
            full,
            thumb,
            input: tl::types::InputPhoto {
                id: photo.id,
                access_hash: photo.access_hash,
                file_reference: photo.file_reference,
            }
            .into(),
        })
    }

    /// Width and height of the full picture.
    pub fn size(&self) -> (i32, i32) {
        (self.full.width, self.full.height)
    }
}

/// A photo for the window's offline previews; its pictures come from there.
pub fn preview_photo(id: i64, date: i64) -> ProfilePhoto {
    let sizes = vec![tl::types::PhotoSize { r#type: "c".into(), w: 640, h: 640, size: 0 }.into()];
    ProfilePhoto::new(
        tl::types::Photo {
            has_stickers: false,
            id,
            access_hash: 0,
            file_reference: Vec::new(),
            date: date as i32,
            sizes,
            video_sizes: None,
            dc_id: 2,
        }
        .into(),
    )
    .expect("a photo with a size")
}

/// A page of a peer's photos, newest (the current one) first, and how many
/// there are in all.
// ponytail: groups and channels only list the current photo; their earlier
// ones are service messages (messages.search with the ChatPhotos filter).
pub async fn profile_photos(tg: &Telegram, peer: i64, offset: usize) -> Result<(Vec<ProfilePhoto>, usize), UiError> {
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer).await?;
    let (photos, total) = match peer.id.kind() {
        PeerKind::User => {
            let request = tl::functions::photos::GetUserPhotos {
                user_id: (&peer).into(),
                offset: offset as i32,
                max_id: 0,
                limit: PAGE,
            };
            match handles.client.invoke(&request).await? {
                tl::enums::photos::Photos::Photos(all) => {
                    let total = offset + all.photos.len();
                    (all.photos, total)
                }
                tl::enums::photos::Photos::Slice(slice) => {
                    // An empty page ends the list whatever the count says.
                    let total = if slice.photos.is_empty() { offset } else { slice.count as usize };
                    (slice.photos, total)
                }
            }
        }
        PeerKind::Chat => {
            let request = tl::functions::messages::GetFullChat { chat_id: peer.id.bare_id().unwrap_or_default() };
            chat_photo(handles.client.invoke(&request).await?)
        }
        PeerKind::Channel => {
            let request = tl::functions::channels::GetFullChannel { channel: (&peer).into() };
            chat_photo(handles.client.invoke(&request).await?)
        }
    };
    Ok((photos.into_iter().filter_map(ProfilePhoto::new).collect(), total))
}

fn chat_photo(full: tl::enums::messages::ChatFull) -> (Vec<tl::enums::Photo>, usize) {
    let tl::enums::messages::ChatFull::Full(full) = full;
    let photo = match full.full_chat {
        tl::enums::ChatFull::Full(chat) => chat.chat_photo,
        tl::enums::ChatFull::ChannelFull(channel) => Some(channel.chat_photo),
        #[allow(unreachable_patterns)]
        _ => None,
    };
    (photo.into_iter().collect(), 1)
}

/// The picture in the media cache, downloaded on first use.
pub async fn profile_photo_file(tg: &Telegram, photo: &ProfilePhoto, full: bool) -> Result<PathBuf, UiError> {
    let source = if full { &photo.full } else { &photo.thumb };
    let name = format!("{}-{}.{}", photo.id, if full { "full" } else { "thumb" }, source.ext);
    let path = tg.cache_dir.join("profile").join(name);
    if !path.is_file() {
        let handles = tg.handles().await?;
        let _permit = tg.downloads.acquire().await.map_err(UiError::internal)?;
        if !path.is_file() {
            media::fetch(&handles.client, source, &path).await?;
        }
    }
    Ok(path)
}

/// Deletes one of the account's own photos. The current one is cleared
/// instead, like Telegram Desktop does, so the one before it takes its place.
pub async fn delete_profile_photo(tg: &Telegram, photo: &ProfilePhoto, current: bool) -> Result<(), UiError> {
    if current {
        return update_profile_photo(tg, tl::enums::InputPhoto::Empty).await;
    }
    let handles = tg.handles().await?;
    let request = tl::functions::photos::DeletePhotos { id: vec![photo.input.clone()] };
    if handles.client.invoke(&request).await?.is_empty() {
        return Err(UiError::new("PHOTO_NOT_DELETED", "Telegram did not delete the photo"));
    }
    Ok(())
}

/// Makes one of the account's earlier photos the current one again.
pub async fn set_current_profile_photo(tg: &Telegram, photo: &ProfilePhoto) -> Result<(), UiError> {
    update_profile_photo(tg, photo.input.clone()).await
}

async fn update_profile_photo(tg: &Telegram, id: tl::enums::InputPhoto) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let request = tl::functions::photos::UpdateProfilePhoto { fallback: false, bot: None, id };
    handles.client.invoke(&request).await?;
    Ok(())
}

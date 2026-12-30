//! Chat backgrounds. The one of a single chat is kept by Telegram and shows on
//! every device; the general one is each device's own choice from the gallery.
//! Nothing here changes the account.
use std::path::{Path, PathBuf};

use grammers_client::tl;
use grammers_session::types::PeerKind;
use serde::{Deserialize, Serialize};

use crate::{chats::resolve_peer, error::UiError, media::ImageSource, tg::Telegram};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wallpaper {
    pub id: i64,
    access_hash: i64,
    /// A picture or a pattern has to be downloaded; plain colors do not.
    has_file: bool,
    pub pattern: bool,
    /// None to four 0xRRGGBB colors: plain, linear or freeform gradient.
    pub colors: Vec<u32>,
    pub rotation: i32,
    /// Percent; negative shows the gradient only through the pattern, over black.
    pub intensity: i32,
    pub blur: bool,
    #[serde(skip)]
    document: Option<tl::types::Document>,
}

/// What Telegram keeps for one chat, per palette.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatBackground {
    /// The chat theme's emoji.
    pub theme: Option<String>,
    pub light: Option<Wallpaper>,
    pub dark: Option<Wallpaper>,
}

impl Wallpaper {
    /// Tells two looks of the same file apart.
    pub fn key(&self) -> String {
        format!("{} {:x?} {} {} {}", self.id, self.colors, self.rotation, self.intensity, self.blur)
    }

    /// Where its file is kept; `None` when it has none.
    pub fn file(&self, cache_dir: &Path) -> Option<PathBuf> {
        self.has_file.then(|| cache_dir.join("wallpapers").join(self.id.to_string()))
    }
}

fn wallpaper(raw: tl::enums::WallPaper) -> Wallpaper {
    let (mut wallpaper, settings) = match raw {
        tl::enums::WallPaper::Paper(raw) => {
            let document = match raw.document {
                tl::enums::Document::Document(document) => Some(document),
                tl::enums::Document::Empty(_) => None,
            };
            (Wallpaper { id: raw.id, access_hash: raw.access_hash, has_file: true, pattern: raw.pattern, document, ..Default::default() }, raw.settings)
        }
        tl::enums::WallPaper::NoFile(raw) => (Wallpaper { id: raw.id, ..Default::default() }, raw.settings),
    };
    // The apps' own default.
    wallpaper.intensity = 50;
    if let Some(tl::enums::WallPaperSettings::Settings(settings)) = settings {
        wallpaper.colors = [
            settings.background_color, settings.second_background_color,
            settings.third_background_color, settings.fourth_background_color,
        ].into_iter().flatten().map(|color| color as u32 & 0x00ff_ffff).collect();
        wallpaper.rotation = settings.rotation.unwrap_or(0);
        wallpaper.intensity = settings.intensity.unwrap_or(50).clamp(-100, 100);
        wallpaper.blur = settings.blur;
    }
    wallpaper
}

fn emoticon(raw: &tl::enums::WallPaper) -> Option<String> {
    let settings = match raw {
        tl::enums::WallPaper::Paper(raw) => &raw.settings,
        tl::enums::WallPaper::NoFile(raw) => &raw.settings,
    };
    let tl::enums::WallPaperSettings::Settings(settings) = settings.as_ref()?;
    settings.emoticon.clone().filter(|emoticon| !emoticon.is_empty())
}

/// The light and dark backgrounds of a theme.
fn theme_backgrounds(settings: Vec<tl::enums::ThemeSettings>) -> (Option<Wallpaper>, Option<Wallpaper>) {
    let (mut light, mut dark) = (None, None);
    for tl::enums::ThemeSettings::Settings(settings) in settings {
        let side = if matches!(settings.base_theme, tl::enums::BaseTheme::Night | tl::enums::BaseTheme::Tinted) { &mut dark } else { &mut light };
        *side = settings.wallpaper.map(wallpaper);
    }
    (light, dark)
}

/// The background and theme set for one chat.
pub async fn chat_background(tg: &Telegram, peer_id: i64) -> Result<ChatBackground, UiError> {
    use tl::enums::ChatFull;
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    let mut gift = None;
    let (raw, theme) = match peer.id.kind() {
        PeerKind::User => {
            let request = tl::functions::users::GetFullUser { id: (&peer).into() };
            let tl::enums::users::UserFull::Full(full) = handles.client.invoke(&request).await?;
            let tl::enums::UserFull::Full(user) = full.full_user;
            let theme = match user.theme {
                Some(tl::enums::ChatTheme::Theme(theme)) => Some(theme.emoticon),
                Some(tl::enums::ChatTheme::UniqueGift(theme)) => {
                    gift = Some(theme.theme_settings);
                    None
                }
                None => None,
            };
            (user.wallpaper, theme)
        }
        kind => {
            let tl::enums::messages::ChatFull::Full(full) = if kind == PeerKind::Chat {
                handles.client.invoke(&tl::functions::messages::GetFullChat { chat_id: peer.id.bare_id().unwrap_or_default() }).await?
            } else {
                handles.client.invoke(&tl::functions::channels::GetFullChannel { channel: (&peer).into() }).await?
            };
            match full.full_chat {
                ChatFull::Full(chat) => (None, chat.theme_emoticon),
                ChatFull::ChannelFull(channel) => (channel.wallpaper, channel.theme_emoticon),
                _ => (None, None),
            }
        }
    };
    let theme = theme.filter(|theme| !theme.is_empty());
    // Channels point at a theme's background by its emoji.
    let from_theme = raw.as_ref().and_then(emoticon);
    if let Some(raw) = raw.filter(|_| from_theme.is_none()) {
        let paper = Some(wallpaper(raw));
        return Ok(ChatBackground { theme, light: paper.clone(), dark: paper });
    }
    let (light, dark) = match (from_theme.as_ref().or(theme.as_ref()), gift) {
        (Some(wanted), _) => {
            let catalog = handles.client.invoke(&tl::functions::account::GetChatThemes { hash: 0 }).await?;
            let themes = match catalog {
                tl::enums::account::Themes::Themes(catalog) => catalog.themes,
                tl::enums::account::Themes::NotModified => Vec::new(),
            };
            themes.into_iter()
                .find_map(|tl::enums::Theme::Theme(theme)| (theme.emoticon.as_ref() == Some(wanted)).then_some(theme.settings).flatten())
                .map(theme_backgrounds)
                .unwrap_or_default()
        }
        (None, Some(settings)) => theme_backgrounds(settings),
        (None, None) => (None, None),
    };
    Ok(ChatBackground { theme, light, dark })
}

/// The backgrounds Telegram offers, plus the ones saved to the account.
pub async fn gallery(tg: &Telegram) -> Result<Vec<Wallpaper>, UiError> {
    let handles = tg.handles().await?;
    let request = tl::functions::account::GetWallPapers { hash: 0 };
    Ok(match handles.client.invoke(&request).await? {
        tl::enums::account::WallPapers::Papers(papers) => papers.wallpapers.into_iter().map(wallpaper)
            .filter(|paper| paper.has_file || !paper.colors.is_empty()).collect(),
        tl::enums::account::WallPapers::NotModified => Vec::new(),
    })
}

async fn document(tg: &Telegram, paper: &Wallpaper) -> Result<tl::types::Document, UiError> {
    let handles = tg.handles().await?;
    let request = tl::functions::account::GetWallPaper {
        wallpaper: tl::types::InputWallPaper { id: paper.id, access_hash: paper.access_hash }.into(),
    };
    wallpaper(handles.client.invoke(&request).await?).document
        .ok_or_else(|| UiError::new("MEDIA_EMPTY", "the background is not available"))
}

/// Downloads the background's file, unless it is already in the cache.
pub async fn download(tg: &Telegram, paper: &Wallpaper) -> Result<(), UiError> {
    let Some(path) = paper.file(&tg.cache_dir).filter(|path| !path.is_file()) else { return Ok(()) };
    let started = std::time::Instant::now();
    let mut result = Err(UiError::new("MEDIA_EMPTY", "the background is not available"));
    if let Some(document) = paper.document.clone() {
        result = download_document(tg, document, &path).await;
    }
    // One from the preferences has no document, and an old one has expired.
    if result.is_err() {
        result = download_document(tg, document(tg, paper).await?, &path).await;
    }
    crate::timing::mark("background: file", started);
    result
}

async fn download_document(tg: &Telegram, document: tl::types::Document, path: &Path) -> Result<(), UiError> {
    let source = ImageSource {
        location: tl::types::InputDocumentFileLocation {
            id: document.id,
            access_hash: document.access_hash,
            file_reference: document.file_reference,
            thumb_size: String::new(),
        }.into(),
        dc_id: Some(document.dc_id),
        width: 0,
        height: 0,
        ext: "",
    };
    let _permit = tg.downloads.acquire().await.map_err(UiError::internal)?;
    crate::media::fetch(&tg.handles().await?.client, &source, path).await
}

/// The gallery picture of a background: `None` for plain colors.
pub async fn thumbnail(tg: &Telegram, paper: &Wallpaper) -> Result<Option<PathBuf>, UiError> {
    let Some(path) = paper.file(&tg.cache_dir).map(|path| path.with_extension("thumb")) else { return Ok(None) };
    if !path.is_file() {
        let source = paper.document.as_ref().and_then(crate::media::document_thumbnail)
            .ok_or_else(|| UiError::new("MEDIA_EMPTY", "the background has no preview"))?;
        let _permit = tg.picker_downloads.acquire().await.map_err(UiError::internal)?;
        crate::media::fetch(&tg.handles().await?.client, &source, &path).await?;
    }
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(emoticon: Option<&str>) -> tl::enums::WallPaper {
        tl::types::WallPaperNoFile {
            id: 0, default: false, dark: false,
            settings: Some(tl::types::WallPaperSettings {
                blur: false, motion: false, background_color: Some(0x112233), second_background_color: Some(-1),
                third_background_color: None, fourth_background_color: None, intensity: None, rotation: Some(45),
                emoticon: emoticon.map(str::to_owned),
            }.into()),
        }.into()
    }

    #[test]
    fn colors_need_no_file_and_survive_the_preferences() {
        let paper = wallpaper(plain(None));
        assert_eq!((paper.colors.as_slice(), paper.rotation, paper.intensity), (&[0x112233, 0xffffff][..], 45, 50));
        assert_eq!(paper.file(Path::new("/cache")), None);
        let saved = serde_json::to_string(&paper).unwrap();
        assert_eq!(serde_json::from_str::<Wallpaper>(&saved).unwrap(), paper);
        assert_eq!(emoticon(&plain(Some("🌷"))).as_deref(), Some("🌷"));
        assert_eq!(emoticon(&plain(Some(""))), None);
    }

    #[test]
    fn a_theme_has_one_background_per_palette() {
        let settings = |base_theme, wallpaper| tl::types::ThemeSettings {
            message_colors_animated: false, base_theme, accent_color: 0, outbox_accent_color: None, message_colors: None, wallpaper,
        }.into();
        let (light, dark) = theme_backgrounds(vec![
            settings(tl::enums::BaseTheme::Classic, None),
            settings(tl::enums::BaseTheme::Tinted, Some(plain(None))),
        ]);
        assert!(light.is_none() && dark.is_some());
    }
}

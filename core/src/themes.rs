//! Telegram shared chat themes. Theme selection is an explicit per-chat RPC;
//! merely loading the catalog never changes the Telegram account or a chat.

use grammers_client::tl;

use crate::{error::UiError, tg::Telegram};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedTelegramTheme {
    /// Stable local key: `account:<slug>` or `chat:<emoticon>`.
    pub id: String,
    pub title: String,
    pub slug: String,
    pub for_chat: bool,
    pub emoticon: String,
    pub settings: Vec<TelegramThemeSettings>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TelegramThemeSettings {
    pub dark: bool,
    /// Telegram RGB values in 0xRRGGBB form.
    pub accent: u32,
    pub outbox_accent: Option<u32>,
    pub message_colors: Vec<u32>,
}

impl SharedTelegramTheme {
    /// Telegram's own themes carry an emoji. Users cannot set one: neither
    /// `account.createTheme` nor `account.updateTheme` takes an emoticon.
    pub fn is_official(&self) -> bool {
        !self.emoticon.is_empty()
    }
}

/// Loads account and conversation theme catalogs without changing remote state.
pub async fn telegram_themes(tg: &Telegram) -> Result<Vec<SharedTelegramTheme>, UiError> {
    let handles = tg.handles().await?;
    let account = handles.client.invoke(&tl::functions::account::GetThemes {
        format: "tdesktop".to_owned(),
        hash: 0,
    }).await?;
    let chat = handles.client.invoke(&tl::functions::account::GetChatThemes { hash: 0 }).await?;
    let mut themes = Vec::new();
    if let tl::enums::account::Themes::Themes(result) = account {
        themes.extend(result.themes.into_iter().filter_map(|theme| match theme {
            tl::enums::Theme::Theme(theme) => telegram_theme(theme, false),
        }));
    }
    if let tl::enums::account::Themes::Themes(result) = chat {
        themes.extend(result.themes.into_iter().filter_map(|theme| match theme {
            tl::enums::Theme::Theme(theme) => telegram_theme(theme, true),
        }));
    }
    themes.sort_by(|a, b| a.id.cmp(&b.id));
    themes.dedup_by(|a, b| a.id == b.id);
    Ok(themes)
}

fn telegram_theme(theme: tl::types::Theme, chat_catalog: bool) -> Option<SharedTelegramTheme> {
    if chat_catalog && !theme.for_chat { return None; }
    let for_chat = chat_catalog;
    let emoticon = theme.emoticon.unwrap_or_default();
    if for_chat && emoticon.is_empty() { return None; }
    let settings = theme.settings.unwrap_or_default().into_iter().filter_map(|setting| {
        let tl::enums::ThemeSettings::Settings(setting) = setting;
        Some(TelegramThemeSettings {
            dark: matches!(setting.base_theme, tl::enums::BaseTheme::Night | tl::enums::BaseTheme::Tinted),
            accent: setting.accent_color as u32 & 0x00ff_ffff,
            outbox_accent: setting.outbox_accent_color.map(|color| color as u32 & 0x00ff_ffff),
            message_colors: setting.message_colors.unwrap_or_default().into_iter()
                .map(|color| color as u32 & 0x00ff_ffff).collect(),
        })
    }).collect();
    let id = if for_chat { format!("chat:{}", emoticon) } else { format!("account:{}", theme.slug) };
    Some(SharedTelegramTheme {
        id,
        title: theme.title,
        slug: theme.slug,
        for_chat,
        emoticon,
        settings,
    })
}

/// Applies a Telegram shared theme to one chat after an explicit user action.
pub async fn apply_shared_chat_theme(
    tg: &Telegram,
    peer_id: i64,
    emoticon: Option<&str>,
) -> Result<(), UiError> {
    let handles = tg.handles().await?;
    let peer = crate::chats::resolve_peer(&handles, peer_id).await?;
    let theme = match emoticon {
        Some(emoticon) => tl::enums::InputChatTheme::Theme(tl::types::InputChatTheme {
            emoticon: emoticon.to_owned(),
        }),
        None => tl::enums::InputChatTheme::Empty,
    };
    handles.client.invoke(&tl::functions::messages::SetChatTheme {
        peer: (&peer).into(),
        theme,
    }).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(for_chat: bool, emoticon: Option<&str>) -> tl::types::Theme {
        tl::types::Theme {
            creator: false,
            default: false,
            for_chat,
            id: 1,
            access_hash: 2,
            slug: "fixture".into(),
            title: "Fixture".into(),
            document: None,
            settings: None,
            emoticon: emoticon.map(str::to_owned),
            installs_count: None,
        }
    }

    #[test]
    fn only_themes_with_an_emoticon_are_official() {
        let official = |emoticon| telegram_theme(fixture(false, emoticon), false).unwrap().is_official();
        assert!(official(Some("🌙")));
        assert!(!official(None));
        assert!(!official(Some("")));
        // The title is user-controlled, so it never counts.
        let mut lookalike = fixture(false, None);
        lookalike.title = "🌙 Theme".into();
        assert!(!telegram_theme(lookalike, false).unwrap().is_official());
    }

    #[test]
    fn account_and_chat_catalogs_keep_structured_settings_separate() {
        let mut account_theme = fixture(false, Some("🌙"));
        account_theme.settings = Some(vec![tl::types::ThemeSettings {
            message_colors_animated: false,
            base_theme: tl::enums::BaseTheme::Night,
            accent_color: 0x12_3456,
            outbox_accent_color: Some(0x65_4321),
            message_colors: Some(vec![0x11_2233, 0x44_5566]),
            wallpaper: None,
        }.into()]);
        let account = telegram_theme(account_theme, false).unwrap();
        assert_eq!(account.id, "account:fixture");
        assert!(!account.for_chat);
        assert_eq!(account.settings, vec![TelegramThemeSettings {
            dark: true,
            accent: 0x12_3456,
            outbox_accent: Some(0x65_4321),
            message_colors: vec![0x11_2233, 0x44_5566],
        }]);
        assert_eq!(telegram_theme(fixture(false, Some("🌙")), true), None);
        assert_eq!(telegram_theme(fixture(true, None), true), None);
        assert_eq!(telegram_theme(fixture(true, Some("🌙")), true).unwrap().id, "chat:🌙");
    }
}

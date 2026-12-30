#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, ColorImage, FontId, Pos2, Rect, TextureHandle, TextureOptions, Ui, pos2,
    vec2,
};
use image::AnimationDecoder;

mod appearance;
mod about_dialog;
mod bubble;
mod motion;
mod kinetic_scroll;
mod power;
mod cache_chat;
mod chat_background;
mod single_instance;
mod attachment_media;
mod audio_output;
mod composer_format;
mod emoji_shortnames;
mod confirmation_dialog;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod chat_playback;
mod theme;
mod omarchy;
mod visual_v2;
mod icons;
mod layout;
mod notifications;
mod notification_popup;
mod photo_menu;
mod stories_viewer;
mod voice_call_ui;
mod rich_text;
mod syntax;
mod sticker_anim;
mod system_theme;
mod telegram_palettes;
mod theme_sync;
mod webm_decode;
#[path = "../../../native/src/voice_recording.rs"]
mod voice_recording;
#[allow(dead_code)]
#[path = "../../../native/src/autostart.rs"]
mod autostart;
mod shortcuts;
mod tray;
mod updater;
const APP_ICON: &[u8] = include_bytes!("../../../native/icons/128x128@2x.png");
#[allow(dead_code, unexpected_cfgs)]
#[path = "../../../native/src/countries.rs"]
mod countries;

#[cfg(any(target_os = "linux", windows))]
#[allow(dead_code)]
#[path = "../../../native/src/video/mod.rs"]
mod video;
mod widgets;

const MESSAGE_COUNT: usize = 12_000;
const BENCH_TIME: Duration = Duration::from_secs(8);
const SURFACE: Color32 = Color32::from_rgb(22, 34, 47);
const MUTED: Color32 = Color32::from_rgb(166, 188, 206);
const ACCENT: Color32 = Color32::from_rgb(126, 208, 255);
const JPEG: &[u8] = include_bytes!("../fixtures/preview.jpg");
const GIF: &[u8] = include_bytes!("../fixtures/motion.gif");

fn main() -> eframe::Result {
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--mcp") {
        cache_chat::mcp::stdio();
        return Ok(());
    }
    let fonts = fastframe_fonts::FontSetup::default().definitions();
    let rendering = fastframe_text::detect();
    let document_fixture = std::env::args().any(|arg| arg == "--fixture-document");
    let poll_fixture = std::env::args().any(|arg| arg == "--fixture-poll");
    let poll_composer_fixture = std::env::args().any(|arg| arg == "--fixture-poll-composer");
    let audio_fixture = std::env::args().any(|arg| arg == "--fixture-audio-playback");
    let autostart_settings_fixture =
        std::env::args().any(|arg| arg == "--fixture-settings-autostart");
    let my_account_fixture = std::env::args().any(|arg| arg == "--fixture-my-account");
    let sticker_history_fixture = std::env::args().any(|arg| arg == "--fixture-sticker-history");
    let custom_emoji_fixture = std::env::args().any(|arg| arg == "--fixture-custom-emoji");
    let voice_recording_fixture = std::env::args().any(|arg| arg == "--fixture-voice-recording");
    let viewer_filmstrip_fixture = std::env::args().any(|arg| arg == "--fixture-viewer-filmstrip");
    let read_state_menu_fixture = std::env::args().any(|arg| arg == "--fixture-read-state-menu");
    let chat_context_actions_fixture = std::env::args()
        .any(|arg| arg == "--fixture-chat-context-actions");
    let message_context_menu_fixture = std::env::args()
        .any(|arg| arg == "--fixture-message-context-menu");
    let reaction_picker_fixture = std::env::args()
        .any(|arg| arg == "--fixture-reaction-picker");
    let who_reacted_fixture = std::env::args().any(|arg| arg == "--fixture-who-reacted");
    let sticker_manage_fixture = std::env::args().any(|arg| arg == "--fixture-sticker-manage");
    let chat_confirmation_fixture = std::env::args()
        .any(|arg| arg == "--fixture-chat-confirmation");
    let passcode_lock_fixture = std::env::args().any(|arg| arg == "--fixture-passcode-lock");
    let passcode_autolock_fixture = std::env::args().any(|arg| arg == "--fixture-passcode-autolock");
    let passcode_settings_fixture =
        std::env::args().any(|arg| arg == "--fixture-passcode-settings");
    let history_scrollbar_fixture = std::env::args()
        .any(|arg| arg == "--fixture-history-scrollbar");
    let responsive_columns_variant = std::env::args().find_map(|arg| match arg.as_str() {
        "--fixture-responsive-columns-small" => Some("small"),
        "--fixture-responsive-columns-medium" => Some("medium"),
        "--fixture-responsive-columns-large" => Some("large"),
        _ => None,
    });
    let responsive_columns_fixture = responsive_columns_variant.is_some()
        || std::env::args().any(|arg| arg == "--fixture-responsive-columns");
    let reply_preview_fixture = std::env::args().any(|arg| arg == "--fixture-reply-preview");
    let download_progress_fixture = std::env::args()
        .any(|arg| arg == "--fixture-download-progress");
    let proxy_settings_fixture = std::env::args().any(|arg| arg == "--fixture-proxy-settings");
    let notifications_fixture = std::env::args().any(|arg| arg == "--fixture-notifications");
    let info_notifications_fixture =
        std::env::args().any(|arg| arg == "--fixture-info-notifications");
    let info_presence_fixture = std::env::args().any(|arg| {
        arg == "--fixture-info-presence" || arg == "--fixture-info-presence-last-seen"
    });
    let info_presence_last_seen_fixture =
        std::env::args().any(|arg| arg == "--fixture-info-presence-last-seen");
    let typing_preview_fixture = std::env::args().any(|arg| arg == "--fixture-typing-preview");
    let shortcut_editor_fixture = std::env::args().any(|arg| arg == "--fixture-shortcut-editor");
    let composer_counter_fixture =
        std::env::args().any(|arg| arg == "--fixture-composer-counter");
    let unread_divider_fixture = std::env::args().any(|arg| arg == "--fixture-unread-divider");
    let connection_status_fixture =
        std::env::args().any(|arg| arg == "--fixture-connection-status");
    let chat_header_fixture = std::env::args().any(|arg| arg == "--fixture-chat-header");
    let italic_entities_fixture = std::env::args()
        .any(|arg| arg == "--fixture-italic-entities");
    let login_phone_fixture = std::env::args().any(|arg| arg == "--fixture-login");
    let login_code_fixture = std::env::args().any(|arg| arg == "--fixture-login-code");
    let login_password_fixture = std::env::args().any(|arg| arg == "--fixture-login-password");
    let login_qr_fixture = std::env::args().any(|arg| arg == "--fixture-login-qr");
    let login_fixture =
        login_phone_fixture || login_code_fixture || login_password_fixture || login_qr_fixture;
    let attachment_queue_fixture = std::env::args().any(|arg| arg == "--fixture-attachment-queue");
    let folder_editor_fixture = std::env::args().any(|arg| arg == "--fixture-folder-editor");
    let service_messages_fixture = std::env::args().any(|arg| {
        matches!(arg.as_str(), "--fixture-service-messages" | "--fixture-service-channel")
    });
    let service_channel_fixture = std::env::args().any(|arg| arg == "--fixture-service-channel");
    let discussion_header_fixture =
        std::env::args().any(|arg| arg == "--fixture-discussion-header");
    let tray_menu_fixture = std::env::args().any(|arg| arg == "--fixture-tray-menu");
    let send_as_media_fixture = std::env::args()
        .any(|arg| arg == "--fixture-send-as-media");
    let emoji_picker_fixture = std::env::args().any(|arg| arg == "--fixture-emoji-picker");
    let sticker_picker_fixture = std::env::args().any(|arg| arg == "--fixture-sticker-picker");
    let send_as_fixture = send_as_media_fixture
        || std::env::args().any(|arg| arg == "--fixture-send-as");
    let about_fixture = std::env::args().any(|arg| arg == "--fixture-about");
    let scheduled_message_fixture =
        std::env::args().any(|arg| arg == "--fixture-scheduled-message");
    let link = single_instance::link_arg(std::env::args().skip(1));
    // Packaged binaries open the real client on double-click. Explicit
    // arguments retain the fixture, benchmark and classic launch modes.
    let packaged = option_env!("RUSTGRAM_PACKAGE").is_some()
        && (std::env::args_os().len() == 1 || (std::env::args_os().len() == 2 && link.is_some()));
    let live = packaged || !std::env::args().any(|arg| arg.starts_with("--fixture-"))
        && std::env::args().any(|arg| arg == "--live");
    let dev = std::env::args().any(|arg| arg == "--dev");
    let primary = if live {
        match single_instance::file().map(|path| single_instance::claim(&path, link.as_deref())) {
            Some(Ok(None)) => return Ok(()), // forwarded to the running window
            Some(Ok(Some(primary))) => Some(primary),
            Some(Err(err)) => {
                eprintln!("single instance: {err}");
                None
            }
            None => None,
        }
    } else {
        None
    };
    let pinned_fixture = std::env::args().any(|arg| arg == "--fixture-pinned");
    let settings_fixture = std::env::args().any(|arg| arg == "--fixture-settings");
    let light_theme_fixture = std::env::args().any(|arg| arg == "--fixture-light-theme");
    let emoji_status_fixture = std::env::args().any(|a| a == "--fixture-emoji-status");
    let main_menu_fixture = emoji_status_fixture || std::env::args().any(|arg| arg == "--fixture-main-menu");
    let visual_v2_flag = packaged || std::env::args().any(|arg| arg == "--visual-v2");
    let visual_v2_fixture = std::env::args().any(|arg| arg == "--fixture-visual-v2");
    let settings_sections_fixture = std::env::args()
        .any(|arg| arg == "--fixture-settings-sections");
    let settings_language_fixture = std::env::args()
        .any(|arg| arg == "--fixture-settings-language");
    let selection_mode_fixture = std::env::args().any(|arg| arg == "--fixture-selection-mode");
    let send_states_fixture = std::env::args().any(|arg| arg == "--fixture-send-states");
    let sender_avatars_fixture = std::env::args().any(|arg| arg == "--fixture-sender-avatars");
    let message_search_fixture = std::env::args().any(|arg| arg == "--fixture-message-search");
    let link_preview_fixture = std::env::args().any(|arg| arg == "--fixture-link-preview");
    let album_voice_fixture = std::env::args().any(|arg| arg == "--fixture-album-voice");
    let group_creator_fixture = std::env::args().any(|arg| arg == "--fixture-new-group");
    let channel_creator_fixture = std::env::args().any(|arg| arg == "--fixture-new-channel");
    let blocked_users_fixture = std::env::args()
        .any(|arg| arg == "--fixture-settings-blocked-users");
    let privacy_settings_fixture =
        std::env::args().any(|arg| arg == "--fixture-settings-privacy");
    let privacy_editor_fixture =
        std::env::args().any(|arg| arg == "--fixture-privacy-rule-editor");
    let new_messages_fixture = std::env::args().any(|arg| arg == "--fixture-new-messages");
    let history_date_pill_fixture = std::env::args()
        .any(|arg| arg == "--fixture-history-date-pill");
    let locale_formatting_fixture = std::env::args()
        .any(|arg| arg == "--fixture-locale-formatting");
    let contacts_fixture = std::env::args().any(|arg| arg == "--fixture-contacts");
    let global_search_fixture = std::env::args().any(|arg| arg == "--fixture-global-search");
    let autocomplete_fixture = std::env::args().any(|arg| arg == "--fixture-autocomplete");
    let media_fixture = std::env::args().any(|arg| arg == "--fixture-media");
    let shared_media_fixture = std::env::args().any(|arg| arg == "--fixture-info-media");
    let folder_unread_fixture = std::env::args().any(|arg| arg == "--fixture-folder-unread");
    let special_media_fixture = std::env::args().any(|arg| arg == "--fixture-special-media");
    let mute_durations_fixture = std::env::args().any(|arg| arg == "--fixture-mute-durations");
    let cached = live
        || pinned_fixture
        || document_fixture
        || poll_fixture
        || poll_composer_fixture
        || settings_fixture
        || settings_sections_fixture
        || settings_language_fixture
        || privacy_settings_fixture
        || privacy_editor_fixture
        || selection_mode_fixture
        || sender_avatars_fixture
        || message_search_fixture
        || album_voice_fixture
        || group_creator_fixture
        || channel_creator_fixture        || blocked_users_fixture
        || autostart_settings_fixture
        || my_account_fixture
        || new_messages_fixture
        || history_date_pill_fixture
        || locale_formatting_fixture
        || contacts_fixture
        || global_search_fixture
        || autocomplete_fixture
        || composer_counter_fixture
        || media_fixture
        || shared_media_fixture
        || folder_unread_fixture
        || folder_editor_fixture
        || special_media_fixture
        || mute_durations_fixture
        || audio_fixture
        || sticker_history_fixture
        || custom_emoji_fixture
        || voice_recording_fixture
        || read_state_menu_fixture
        || chat_context_actions_fixture
        || message_context_menu_fixture
        || reaction_picker_fixture
        || who_reacted_fixture
        || chat_confirmation_fixture
        || sticker_manage_fixture
        || passcode_lock_fixture
        || passcode_autolock_fixture
        || passcode_settings_fixture
        || download_progress_fixture
        || proxy_settings_fixture
        || notifications_fixture
        || info_notifications_fixture
        || info_presence_fixture
        || typing_preview_fixture
        || reply_preview_fixture
        || link_preview_fixture
        || viewer_filmstrip_fixture
        || shortcut_editor_fixture
        || unread_divider_fixture
        || connection_status_fixture
        || chat_header_fixture
        || italic_entities_fixture
        || login_fixture
        || attachment_queue_fixture
        || folder_editor_fixture
        || service_messages_fixture
        || discussion_header_fixture
        || tray_menu_fixture
        || history_scrollbar_fixture
        || responsive_columns_fixture
        || send_as_fixture
        || about_fixture
        || scheduled_message_fixture
        || emoji_picker_fixture
        || sticker_picker_fixture
        || send_states_fixture
        || light_theme_fixture
        || main_menu_fixture
        || visual_v2_flag
        || visual_v2_fixture
        || std::env::args().any(|arg| arg == "--cache");
    let auto_bench = std::env::args().any(|arg| arg == "--benchmark");
    let title = if group_creator_fixture {
        "Rustgram · egui · novo grupo de demonstração"
    } else if channel_creator_fixture {
        "Rustgram · egui · novo canal de demonstração"
    } else if poll_composer_fixture {
        "Rustgram · egui · enquete de demonstração"
    } else if main_menu_fixture {
        "Rustgram · egui · menu principal de demonstração"
    } else if light_theme_fixture {
        "Rustgram · egui · tema claro de demonstração"
    } else if visual_v2_fixture {
        "Rustgram · egui · Visual v2 preview"
    } else if locale_formatting_fixture {
        "Rustgram · egui · prévia de formatação de locale"
    } else if about_fixture {
        "Rustgram · egui · About preview"
    } else if scheduled_message_fixture {
        "Rustgram · egui · scheduled message preview"
    } else if send_as_fixture {
        "Rustgram · egui · Send as composer preview"
    } else if history_scrollbar_fixture {
        "Rustgram · egui · barra de rolagem de demonstração"
    } else if tray_menu_fixture {
        "Rustgram · egui · system tray preview"
    } else if service_messages_fixture {
        "Rustgram · egui · mensagens de serviço de demonstração"
    } else if discussion_header_fixture {
        "Rustgram · egui · cabeçalho de discussão de demonstração"
    } else if autostart_settings_fixture {
        "Rustgram · egui · system startup settings preview"
    } else if settings_sections_fixture {
        "Rustgram · egui · settings sections preview"
    } else if settings_language_fixture {
        "Rustgram · egui · language settings preview"
    } else if selection_mode_fixture {
        "Rustgram · egui · seleção de mensagens de demonstração"
    } else if send_states_fixture {
        "Rustgram · egui · estados de envio de demonstração"
    } else if sender_avatars_fixture {
        "Rustgram · egui · avatares de remetente (demonstração)"
    } else if message_search_fixture {
        "Rustgram · egui · busca na conversa (demonstração)"
    } else if album_voice_fixture {
        "Rustgram · egui · álbum e voz redonda (demonstração)"
    } else if my_account_fixture {
        "Rustgram · egui · My Account preview"
    } else if blocked_users_fixture {
        "Rustgram · egui · blocked users settings preview"
    } else if responsive_columns_fixture {
        "Rustgram · egui · colunas responsivas de demonstração"
    } else if folder_editor_fixture {
        "Rustgram · egui · editor de pastas sintético"
    } else if attachment_queue_fixture {
        "Rustgram · egui · fila de anexos de demonstração"
    } else if connection_status_fixture {
        "Rustgram · egui · status de conexão de demonstração"
    } else if chat_header_fixture {
        "Rustgram · egui · cabeçalho de demonstração"
    } else if emoji_picker_fixture {
        "Rustgram · egui · seletor de emoji de demonstração"
    } else if sticker_picker_fixture {
        "Rustgram · egui · seletor de stickers de demonstração"
    } else if login_qr_fixture {
        "Rustgram · egui · QR sign-in preview"
    } else if login_password_fixture {
        "Rustgram · egui · two-step verification preview"
    } else if login_code_fixture {
        "Rustgram · egui · login code preview"
    } else if login_fixture {
        "Rustgram · egui · phone sign-in preview"
    } else if shortcut_editor_fixture {
        "Rustgram · egui · keyboard shortcuts demo"
    } else if composer_counter_fixture {
        "Rustgram · egui · contador do composer de demonstração"
    } else if italic_entities_fixture {
        "Rustgram · egui · italic typography demo"
    } else if viewer_filmstrip_fixture {
        "Rustgram · egui · visualizador de mídia de demonstração"
    } else if reply_preview_fixture {
        "Rustgram · egui · resposta de demonstração"
    } else if link_preview_fixture {
        "Rustgram · egui · prévia de link de demonstração"
    } else if voice_recording_fixture {
        "Rustgram · egui · demonstração de gravação de voz"
    } else if read_state_menu_fixture {
        "Rustgram · egui · status de leitura de demonstração"
    } else if chat_context_actions_fixture {
        "Rustgram · egui · ações de conversa de demonstração"
    } else if reaction_picker_fixture {
        "Rustgram · egui · seletor de reações sintético"
    } else if who_reacted_fixture {
        "Rustgram · egui · quem reagiu (demonstração)"
    } else if sticker_manage_fixture {
        "Rustgram · egui · gerenciar coleções de stickers"
    } else if message_context_menu_fixture {
        "Rustgram · egui · menu de mensagem sintética"
    } else if chat_confirmation_fixture {
        "Rustgram · egui · confirmação de demonstração"
    } else if sticker_history_fixture {
        "Rustgram · egui · stickers de demonstração"
    } else if custom_emoji_fixture {
        "Rustgram · egui · emoji customizados de demonstração"
    } else if proxy_settings_fixture {
        "Rustgram · egui · proxies de demonstração"
    } else if notifications_fixture {
        "Rustgram · egui · notificações de demonstração"
    } else if info_notifications_fixture {
        "Rustgram · egui · notificações da conversa de demonstração"
    } else if info_presence_fixture {
        "Rustgram · egui · presença de demonstração"
    } else if typing_preview_fixture {
        "Rustgram · egui · atividade de demonstração"
    } else if special_media_fixture {
        "Rustgram · egui · mídia especial de demonstração"
    } else if contacts_fixture {
        "Rustgram · egui · contatos de demonstração"
    } else if passcode_lock_fixture {
        "Rustgram · egui · tela de bloqueio de demonstração"
    } else if passcode_autolock_fixture {
        "Rustgram · egui · bloqueio automático de demonstração"
    } else if passcode_settings_fixture {
        "Rustgram · egui · configuração de código de demonstração"
    } else if live {
        "Rustgram · egui + FastFrame · Telegram"
    } else if document_fixture {
        "Rustgram · egui + FastFrame · documento de demonstração"
    } else if mute_durations_fixture {
        "Rustgram · egui + FastFrame · silenciamento de demonstração"
    } else if cached {
        "Rustgram · egui + FastFrame · histórico local"
    } else if cfg!(debug_assertions) {
        "Rustgram · egui + FastFrame"
    } else {
        "Rustgram · egui + FastFrame · release"
    };
    let app_id = if poll_composer_fixture {
        "app.rustgram.egui.poll-composer-preview"
    } else if main_menu_fixture {
        "app.rustgram.egui.main-menu-preview"
    } else if light_theme_fixture {
        "app.rustgram.egui.light-theme-preview"
    } else if visual_v2_fixture {
        "app.rustgram.egui.visual-v2-preview"
    } else if about_fixture {
        "app.rustgram.egui.about-preview"
    } else if scheduled_message_fixture {
        "app.rustgram.egui.scheduled-message-preview"
    } else if send_as_fixture {
        "app.rustgram.egui.send-as-preview"
    } else if my_account_fixture {
        "app.rustgram.egui.my-account-preview"
    } else if history_scrollbar_fixture {
        "app.rustgram.egui.history-scrollbar-preview"
    } else if tray_menu_fixture {
        "app.rustgram.egui.tray-menu-preview"
    } else if service_messages_fixture {
        "app.rustgram.egui.service-messages-preview"
    } else if discussion_header_fixture {
        "app.rustgram.egui.discussion-header-preview"
    } else if autostart_settings_fixture {
        "app.rustgram.egui.autostart-settings-preview"
    } else if settings_sections_fixture {
        "app.rustgram.egui.settings-sections-preview"
    } else if settings_language_fixture {
        "app.rustgram.egui.settings-language-preview"
    } else if selection_mode_fixture {
        "app.rustgram.egui.selection-mode-preview"
    } else if sender_avatars_fixture {
        "app.rustgram.egui.sender-avatars-preview"
    } else if blocked_users_fixture {
        "app.rustgram.egui.blocked-users-preview"
    } else if privacy_editor_fixture {
        "app.rustgram.egui.privacy-rule-editor-preview"
    } else if privacy_settings_fixture {
        "app.rustgram.egui.settings-privacy-preview"
    } else if responsive_columns_fixture {
        match responsive_columns_variant {
            Some("small") => "app.rustgram.egui.responsive-columns-small-preview",
            Some("medium") => "app.rustgram.egui.responsive-columns-medium-preview",
            Some("large") => "app.rustgram.egui.responsive-columns-large-preview",
            _ => "app.rustgram.egui.responsive-columns-preview",
        }
    } else if folder_editor_fixture {
        "app.rustgram.egui.folder-editor-preview"
    } else if attachment_queue_fixture {
        "app.rustgram.egui.attachment-queue-preview"
    } else if connection_status_fixture {
        "app.rustgram.egui.connection-status-preview"
    } else if chat_header_fixture {
        "app.rustgram.egui.chat-header-preview"
    } else if login_qr_fixture {
        "app.rustgram.egui.login-qr-preview"
    } else if login_password_fixture {
        "app.rustgram.egui.login-password-preview"
    } else if login_code_fixture {
        "app.rustgram.egui.login-code-preview"
    } else if login_fixture {
        "app.rustgram.egui.phone-login-preview"
    } else if shortcut_editor_fixture {
        "app.rustgram.egui.shortcut-editor-preview"
    } else if composer_counter_fixture {
        "app.rustgram.egui.composer-counter-preview"
    } else if italic_entities_fixture {
        "app.rustgram.egui.italic-entities-preview"
    } else if voice_recording_fixture {
        "app.rustgram.egui.voice-recording-preview"
    } else if read_state_menu_fixture {
        "app.rustgram.egui.read-state-menu-preview"
    } else if send_states_fixture {
        "app.rustgram.egui.send-states-preview"
    } else if chat_context_actions_fixture {
        "app.rustgram.egui.chat-context-actions-preview"
    } else if reaction_picker_fixture {
        "app.rustgram.egui.reaction-picker-preview"
    } else if who_reacted_fixture {
        "app.rustgram.egui.who-reacted-preview"
    } else if sticker_manage_fixture {
        "app.rustgram.egui.sticker-manage-preview"
    } else if message_context_menu_fixture {
        "app.rustgram.egui.message-context-menu-preview"
    } else if chat_confirmation_fixture {
        "app.rustgram.egui.chat-confirmation-preview"
    } else if sticker_history_fixture {
        "app.rustgram.egui.sticker-history-preview"
    } else if custom_emoji_fixture {
        "app.rustgram.egui.custom-emoji-preview"
    } else if proxy_settings_fixture {
        "app.rustgram.egui.proxy-settings-preview"
    } else if notifications_fixture {
        "app.rustgram.egui.notifications-preview"
    } else if info_notifications_fixture {
        "app.rustgram.egui.info-notifications-preview"
    } else if info_presence_fixture {
        "app.rustgram.egui.info-presence-preview"
    } else if special_media_fixture {
        "app.rustgram.egui.special-media-preview"
    } else if contacts_fixture {
        "app.rustgram.egui.contacts-preview"
    } else if passcode_lock_fixture {
        "app.rustgram.egui.passcode-preview"
    } else if passcode_autolock_fixture {
        "app.rustgram.egui.passcode-autolock-preview"
    } else if passcode_settings_fixture {
        "app.rustgram.egui.passcode-settings-preview"
    } else if live {
        "app.rustgram.egui.live"
    } else if cached {
        "app.rustgram.egui.cache"
    } else {
        "app.rustgram.egui"
    };
    let result = eframe::run_native(
        title,
        eframe::NativeOptions {
            renderer: eframe::Renderer::Glow,
            viewport: egui::ViewportBuilder::default()
                .with_icon(eframe::icon_data::from_png_bytes(APP_ICON).expect("invalid Rustgram icon"))
                .with_app_id(app_id)
                .with_inner_size(match responsive_columns_variant {
                    _ if locale_formatting_fixture => [840.0, 550.0],
                    Some("small") => [380.0, 700.0],
                    Some("medium") => [500.0, 700.0],
                    Some("large") => [760.0, 700.0],
                    _ if responsive_columns_fixture => [1200.0, 800.0],
                    _ => [1080.0, 760.0],
                })
                .with_fullscreen(
                    message_context_menu_fixture
                        || reaction_picker_fixture
                        || who_reacted_fixture
                        || selection_mode_fixture
                        || discussion_header_fixture
                        || sender_avatars_fixture
                        || message_search_fixture
                        || light_theme_fixture
                        || main_menu_fixture,
                )
                .with_min_inner_size(if responsive_columns_fixture {
                    [360.0, 430.0]
                } else {
                    [580.0, 430.0]
                })
                .with_clamp_size_to_monitor_size(true),
            persist_window: true,
            ..Default::default()
        },
        Box::new(move |cc| {
            let ctx = &cc.egui_ctx;
            ctx.set_visuals(egui::Visuals::dark());
            ctx.on_end_pass("cursor", std::sync::Arc::new(|ui| appearance::point_at_clickable(ui.ctx())));
            if cfg!(windows) {
                ctx.on_end_pass("finish", std::sync::Arc::new(|ui| appearance::finish_drawing(ui.ctx())));
            }
            if std::env::args().any(|arg| arg == "--fixture-notification-popup") {
                notification_popup::push_samples(ctx);
            }
            let mut fonts = fonts;
            if cached {
                appearance::configure(ctx, &mut fonts);
            }
            rendering.apply_to(&mut fonts);
            ctx.set_fonts(fonts);
            ctx.all_styles_mut(|style| rendering.apply_to_visuals(&mut style.visuals));
            if cached {
                let preferences = if about_fixture
                    || passcode_autolock_fixture
                    || passcode_settings_fixture
                    || responsive_columns_fixture
                    || message_context_menu_fixture
                    || reaction_picker_fixture
                {
                    layout::Preferences::default()
                } else if autostart_settings_fixture
                    || info_notifications_fixture
                    || info_presence_fixture
                    || blocked_users_fixture
                {
                    layout::Preferences::default()
                } else if notifications_fixture {
                    layout::Preferences {
                        desktop_notifications: true,
                        notification_sender: true,
                        message_preview: false,
                        include_muted_chats: false,
                        ..Default::default()
                    }
                } else if proxy_settings_fixture || tray_menu_fixture || visual_v2_fixture {
                    layout::Preferences::default()
                } else {
                    cc.storage
                        .and_then(|storage| {
                            eframe::get_value::<layout::Preferences>(
                                storage,
                                layout::PREFERENCES_KEY,
                            )
                        })
                        .or_else(|| live.then(layout::load_preferences_backup).flatten())
                        .unwrap_or_default()
                };
                let preferences = if light_theme_fixture {
                    layout::Preferences {
                        night_mode: false,
                        ..preferences
                    }
                } else {
                    preferences
                };
                let preferences = if main_menu_fixture {
                    layout::Preferences {
                        night_mode: !light_theme_fixture,
                        visual_v2: false,
                        ..preferences
                    }
                } else {
                    preferences
                };
                let preferences = if visual_v2_flag || visual_v2_fixture {
                    layout::Preferences {
                        visual_v2: true,
                        ..preferences
                    }
                } else {
                    preferences
                };
                let mut app = cache_chat::CacheChat::new(
                    ctx,
                    live,
                    dev,
                    preferences,
                    pinned_fixture,
                    document_fixture,
                    poll_fixture,
                    poll_composer_fixture,
                    settings_fixture,
                    blocked_users_fixture,
                    privacy_settings_fixture,
                    privacy_editor_fixture,
                    autostart_settings_fixture,
                    new_messages_fixture,
                    history_date_pill_fixture,
                    locale_formatting_fixture,
                    contacts_fixture,
                    global_search_fixture,
                    autocomplete_fixture,
                    composer_counter_fixture,
                    media_fixture,
                    shared_media_fixture,
                    special_media_fixture,
                    mute_durations_fixture,
                    audio_fixture,
                    sticker_history_fixture,
                    custom_emoji_fixture,
                    folder_unread_fixture,
                    folder_editor_fixture,
                    read_state_menu_fixture,
                    passcode_lock_fixture,
                    download_progress_fixture,
                    voice_recording_fixture,
                    proxy_settings_fixture,
                    notifications_fixture,
                    info_notifications_fixture,
                    info_presence_fixture,
                    info_presence_last_seen_fixture,
                    typing_preview_fixture,
                    reply_preview_fixture,
                    link_preview_fixture,
                    viewer_filmstrip_fixture,
                    shortcut_editor_fixture,
                    passcode_autolock_fixture,
                    unread_divider_fixture,
                    connection_status_fixture,
                    italic_entities_fixture,
                    login_fixture,
                    login_code_fixture,
                    login_password_fixture,
                    attachment_queue_fixture,
                    chat_context_actions_fixture,
                    message_context_menu_fixture,
                    reaction_picker_fixture,
                    who_reacted_fixture,
                    chat_confirmation_fixture,
                    sticker_manage_fixture,
                    history_scrollbar_fixture,
                    login_qr_fixture,
                    service_messages_fixture,
                    service_channel_fixture,
                    discussion_header_fixture,
                    tray_menu_fixture,
                    responsive_columns_fixture,
                    send_as_fixture,
                    my_account_fixture,
                    send_as_media_fixture,
                    about_fixture,
                    passcode_settings_fixture,
                    scheduled_message_fixture,
                    chat_header_fixture,
                    emoji_picker_fixture,
                    sticker_picker_fixture,
                    settings_sections_fixture,
                    settings_language_fixture,
                    selection_mode_fixture,
                    send_states_fixture,
                    sender_avatars_fixture,
                    message_search_fixture,
                    album_voice_fixture,
                    group_creator_fixture,
                    channel_creator_fixture,
                    light_theme_fixture,
                    visual_v2_fixture,
                );
                app.attach_instance(primary.map(|p| p.serve(ctx.clone())), link.clone());
                if !live && std::env::args().any(|arg| arg == "--fixture-update") {
                    app.updater.fixture();
                }
                if !live && let Some(name) = std::env::args().find_map(|arg| arg.strip_prefix("--fixture-attach=").map(str::to_owned)) {
                    app.attach_fixture(&name);
                }
                if emoji_status_fixture {
                    app.open_emoji_status_fixture();
                } else if main_menu_fixture {
                    app.open_main_menu_fixture();
                }
                Ok(Box::new(app))
            } else {
                Ok(Box::new(Chat::new(ctx, auto_bench)))
            }
        }),
    );
    updater::restart_if_requested();
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Text,
    Photo,
    Gif,
    Video,
    Preview,
    Voice,
}

fn kind(index: usize) -> Kind {
    match index % 13 {
        2 | 11 => Kind::Photo,
        4 => Kind::Gif,
        7 => Kind::Video,
        9 => Kind::Preview,
        12 => Kind::Voice,
        _ => Kind::Text,
    }
}

impl Kind {
    fn height(self, media_height: f32) -> f32 {
        match self {
            Self::Text => 66.0,
            Self::Voice => 72.0,
            Self::Preview => media_height + 82.0,
            _ => media_height + 46.0,
        }
    }
}

struct History {
    width: f32,
    offsets: Vec<f32>,
}

impl History {
    fn new() -> Self {
        Self {
            width: 0.0,
            offsets: Vec::new(),
        }
    }

    fn fit(&mut self, viewport_width: f32) {
        let width = (viewport_width - 42.0).clamp(180.0, 420.0).floor();
        if width == self.width {
            return;
        }
        self.width = width;
        self.offsets.clear();
        self.offsets.push(0.0);
        for index in 0..MESSAGE_COUNT {
            let next = self.height() + kind(index).height(self.media_height());
            self.offsets.push(next);
        }
    }

    fn height(&self) -> f32 {
        self.offsets.last().copied().unwrap_or_default()
    }

    fn media_height(&self) -> f32 {
        (self.width - 24.0) * 9.0 / 16.0
    }

    fn visible(&self, top: f32, bottom: f32) -> std::ops::Range<usize> {
        let start = self.offsets.partition_point(|offset| *offset <= top);
        let end = self.offsets.partition_point(|offset| *offset < bottom);
        start.saturating_sub(1).min(MESSAGE_COUNT)..end.min(MESSAGE_COUNT)
    }
}

enum Decoded {
    Thumbnail(ColorImage, Duration),
    Gif(Vec<(ColorImage, Duration)>),
    Error(String),
}

struct Media {
    decoded: Receiver<Decoded>,
    thumbnail: Option<TextureHandle>,
    gif: Vec<(ColorImage, Duration)>,
    gif_texture: Option<TextureHandle>,
    gif_epoch: Option<Instant>,
    gif_index: Option<usize>,
    load_ms: Option<f64>,
    error: Option<String>,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    player: Option<Box<dyn video::Player>>,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    clip: Result<tempfile::NamedTempFile, std::io::Error>,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    video_texture: Option<TextureHandle>,
}

impl Media {
    fn new(ctx: &egui::Context) -> Self {
        let (send, decoded) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let start = Instant::now();
            let thumb = image::load_from_memory_with_format(JPEG, image::ImageFormat::Jpeg)
                .map(|image| Decoded::Thumbnail(color_image(image.to_rgba8()), start.elapsed()))
                .unwrap_or_else(|err| Decoded::Error(err.to_string()));
            let _ = send.send(thumb);
            ctx.request_repaint();
            let gif = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(GIF))
                .and_then(|decoder| decoder.into_frames().collect_frames())
                .map(|frames| {
                    Decoded::Gif(
                        frames
                            .into_iter()
                            .map(|frame| {
                                let delay =
                                    Duration::from(frame.delay()).max(Duration::from_millis(16));
                                (color_image(frame.into_buffer()), delay)
                            })
                            .collect(),
                    )
                })
                .unwrap_or_else(|err| Decoded::Error(err.to_string()));
            let _ = send.send(gif);
            ctx.request_repaint();
        });
        Self {
            decoded,
            thumbnail: None,
            gif: Vec::new(),
            gif_texture: None,
            gif_epoch: None,
            gif_index: None,
            load_ms: None,
            error: None,
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            player: None,
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            clip: {
                use std::io::Write;
                tempfile::Builder::new()
                    .suffix(".mp4")
                    .tempfile()
                    .and_then(|mut file| {
                        file.write_all(include_bytes!("../fixtures/motion.mp4"))?;
                        Ok(file)
                    })
            },
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            video_texture: None,
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(item) = self.decoded.try_recv() {
            match item {
                Decoded::Thumbnail(image, decode_time) => {
                    self.thumbnail =
                        Some(ctx.load_texture("miniatura", image, TextureOptions::LINEAR));
                    self.load_ms = Some(decode_time.as_secs_f64() * 1000.0);
                }
                Decoded::Gif(frames) => self.gif = frames,
                Decoded::Error(error) => self.error = Some(error),
            }
        }
    }

    fn animate(&mut self, ctx: &egui::Context, gif_visible: bool, video_visible: bool) {
        if gif_visible && !self.gif.is_empty() {
            let total: Duration = self.gif.iter().map(|(_, delay)| *delay).sum();
            let elapsed = self.gif_epoch.get_or_insert_with(Instant::now).elapsed();
            let mut position = Duration::from_nanos((elapsed.as_nanos() % total.as_nanos()) as u64);
            for (index, (image, delay)) in self.gif.iter().enumerate() {
                if position < *delay {
                    if self.gif_index != Some(index) {
                        upload(ctx, &mut self.gif_texture, "gif", image.clone());
                        self.gif_index = Some(index);
                    }
                    ctx.request_repaint_after(*delay - position);
                    break;
                }
                position -= *delay;
            }
        } else {
            self.gif_epoch = None;
        }

        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if video_visible && self.error.is_none() {
            if self.player.is_none() {
                self.player =
                    match self
                        .clip
                        .as_ref()
                        .map_err(ToString::to_string)
                        .and_then(|clip| {
                            video::open(
                                clip.path(),
                                video::Options {
                                    autoplay: true,
                                    looped: true,
                                    muted: true,
                                    max_width: 384,
                                    max_height: 216,
                                    audio_only: false,
                                },
                            )
                        }) {
                        Ok(player) => Some(player),
                        Err(error) => {
                            self.error = Some(error);
                            None
                        }
                    };
            }
            if let Some(player) = &mut self.player {
                if player.is_paused() {
                    player.play();
                }
                if let Some(frame) = player.frame() {
                    let size = [frame.width as usize, frame.height as usize];
                    upload(
                        ctx,
                        &mut self.video_texture,
                        "vídeo",
                        ColorImage::from_rgba_unmultiplied(size, &frame.rgba),
                    );
                }
                self.error = player.error();
                if self.error.is_none() {
                    ctx.request_repaint_after(Duration::from_millis(33));
                }
            }
        } else if let Some(player) = &mut self.player
            && !player.is_paused()
        {
            player.pause();
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        let _ = video_visible;
    }

    fn texture(&self, kind: Kind, autoplay: bool) -> Option<&TextureHandle> {
        if autoplay {
            match kind {
                Kind::Gif if self.gif_epoch.is_some() => {
                    return self.gif_texture.as_ref().or(self.thumbnail.as_ref());
                }
                #[cfg(any(target_os = "linux", target_os = "windows"))]
                Kind::Video => return self.video_texture.as_ref().or(self.thumbnail.as_ref()),
                _ => {}
            }
        }
        self.thumbnail.as_ref()
    }
}

fn color_image(image: image::RgbaImage) -> ColorImage {
    ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    )
}

fn upload(ctx: &egui::Context, texture: &mut Option<TextureHandle>, name: &str, image: ColorImage) {
    if let Some(texture) = texture {
        texture.set(image, TextureOptions::LINEAR);
    } else {
        *texture = Some(ctx.load_texture(name, image, TextureOptions::LINEAR));
    }
}

struct Benchmark {
    start: Instant,
    previous: Instant,
    intervals: Vec<f64>,
    ui_times: Vec<f64>,
}

impl Benchmark {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            start: now,
            previous: now,
            intervals: Vec::new(),
            ui_times: Vec::new(),
        }
    }

    fn record(&mut self, start: Instant) {
        // Let texture uploads and the window settle before taking samples.
        if start.duration_since(self.start) > Duration::from_millis(500) {
            self.intervals
                .push(start.duration_since(self.previous).as_secs_f64() * 1000.0);
            self.ui_times.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        self.previous = start;
    }

    fn finish(mut self) -> String {
        let frames = self.intervals.len();
        fn p95(samples: &mut [f64]) -> f64 {
            samples.sort_unstable_by(f64::total_cmp);
            samples
                .get(
                    samples
                        .len()
                        .saturating_mul(95)
                        .div_ceil(100)
                        .saturating_sub(1),
                )
                .copied()
                .unwrap_or_default()
        }
        let frame_ms = p95(&mut self.intervals);
        let ui_ms = p95(&mut self.ui_times);
        format!("{frames} quadros · p95 entre quadros {frame_ms:.1} ms · p95 da UI {ui_ms:.2} ms")
    }
}

struct Chat {
    history: History,
    media: Media,
    benchmark: Option<Benchmark>,
    result: Option<String>,
    autoplay: bool,
    window_position_checked: bool,
}

impl Chat {
    fn new(ctx: &egui::Context, auto_bench: bool) -> Self {
        Self {
            history: History::new(),
            media: Media::new(ctx),
            benchmark: auto_bench.then(Benchmark::new),
            result: None,
            autoplay: true,
            window_position_checked: false,
        }
    }
}

impl eframe::App for Chat {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if !self.window_position_checked {
            layout::restore_visible_window(ctx, frame);
            self.window_position_checked = true;
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let start = Instant::now();
        self.media.poll(ui.ctx());
        egui::Frame::new()
            .fill(Color32::from_rgb(15, 24, 35))
            .inner_margin(14)
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.horizontal_wrapped(|ui| {
                    ui.heading("Conversa de teste");
                    ui.separator();
                    ui.label("12.000 mensagens");
                    ui.separator();
                    ui.checkbox(&mut self.autoplay, "Autoplay");
                    if ui
                        .add_enabled(self.benchmark.is_none(), egui::Button::new("Medir rolagem"))
                        .clicked()
                    {
                        self.result = None;
                        self.benchmark = Some(Benchmark::new());
                    }
                });
                let scale = ui.ctx().pixels_per_point();
                let thumb = self.media.load_ms.map_or_else(
                    || "Carregando miniatura…".to_owned(),
                    |ms| format!("Decodificação da miniatura {ms:.1} ms"),
                );
                ui.label(
                    egui::RichText::new(format!("{thumb}  ·  Escala {:.0}%", scale * 100.0))
                        .color(MUTED),
                );
                if let Some(result) = &self.result {
                    ui.label(egui::RichText::new(result).color(ACCENT));
                }
                if let Some(error) = &self.media.error {
                    ui.colored_label(Color32::LIGHT_RED, error);
                }
                ui.separator();

                self.history.fit(ui.available_width() - 12.0);
                let mut scroll = egui::ScrollArea::vertical()
                    .id_salt("history")
                    .auto_shrink([false; 2]);
                if let Some(test) = &self.benchmark {
                    let progress = test.start.elapsed().as_secs_f32() / BENCH_TIME.as_secs_f32();
                    scroll = scroll.vertical_scroll_offset(progress.min(1.0) * 40_000.0);
                    ui.ctx().request_repaint();
                }
                scroll.show_viewport(ui, |ui, viewport| {
                    let visible = self.history.visible(viewport.min.y, viewport.max.y);
                    let (rect, _) = ui.allocate_exact_size(
                        vec2(ui.available_width(), self.history.height()),
                        egui::Sense::hover(),
                    );
                    self.media.animate(
                        ui.ctx(),
                        self.autoplay && visible.clone().any(|index| kind(index) == Kind::Gif),
                        self.autoplay && visible.clone().any(|index| kind(index) == Kind::Video),
                    );
                    for index in visible {
                        self.paint_message(ui, rect, index);
                    }
                });
            });
        if let Some(test) = &mut self.benchmark {
            test.record(start);
            if test.start.elapsed() >= BENCH_TIME {
                let report = self.benchmark.take().unwrap().finish();
                println!("{report}");
                self.result = Some(report);
                ui.ctx().request_repaint();
            }
        }
    }
}

impl Chat {
    fn paint_message(&self, ui: &Ui, history: Rect, index: usize) {
        let kind = kind(index);
        let outgoing = index % 4 == 3;
        let width = self.history.width;
        let x = if outgoing {
            history.right() - width - 10.0
        } else {
            history.left() + 10.0
        };
        let y = history.top() + self.history.offsets[index];
        let bubble = Rect::from_min_size(
            pos2(x, y),
            vec2(width, kind.height(self.history.media_height()) - 8.0),
        );
        let p = ui.painter();
        p.rect_filled(
            bubble,
            10,
            if outgoing {
                Color32::from_rgb(36, 76, 109)
            } else {
                SURFACE
            },
        );
        let left = x + 12.0;
        let body = pos2(left, y + 9.0);
        let message = match kind {
            Kind::Text if outgoing => "Fechado, eu vejo isso daqui a pouco.",
            Kind::Text => [
                "Deixei mais duas referências aqui.",
                "Conseguiu testar na tela do notebook?",
                "No meu monitor ficou bem mais fluido.",
                "Já apareceu a atualização por aí?",
            ][index % 4],
            Kind::Photo => "Foto",
            Kind::Gif => "GIF",
            Kind::Video => "Vídeo · sem som",
            Kind::Preview => "Prévia de vídeo",
            Kind::Voice => "Mensagem de voz",
        };
        p.text(
            body,
            Align2::LEFT_TOP,
            message,
            FontId::proportional(14.0),
            Color32::WHITE,
        );
        if matches!(kind, Kind::Photo | Kind::Gif | Kind::Video | Kind::Preview) {
            let top = y + if kind == Kind::Preview { 55.0 } else { 30.0 };
            let art = Rect::from_min_size(
                pos2(left, top),
                vec2(width - 24.0, self.history.media_height()),
            );
            p.rect_filled(art, 4, Color32::from_rgb(36, 54, 63));
            if let Some(texture) = self.media.texture(kind, self.autoplay) {
                p.image(
                    texture.id(),
                    art,
                    Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            if kind == Kind::Preview {
                p.text(
                    pos2(left, y + 31.0),
                    Align2::LEFT_TOP,
                    "Gradiente em movimento",
                    FontId::proportional(13.0),
                    ACCENT,
                );
                p.circle_filled(art.center(), 18.0, Color32::from_rgb(20, 34, 50));
                let c = art.center();
                p.add(egui::Shape::convex_polygon(
                    vec![
                        c + vec2(-4.0, -7.0),
                        c + vec2(-4.0, 7.0),
                        c + vec2(8.0, 0.0),
                    ],
                    Color32::WHITE,
                    egui::Stroke::NONE,
                ));
            }
        } else if kind == Kind::Voice {
            for bar in 0..24 {
                let height = 3.0 + ((bar * 9 + index) % 14) as f32;
                let x = left + 4.0 * bar as f32;
                p.rect_filled(
                    Rect::from_center_size(pos2(x, y + 36.0), vec2(2.0, height)),
                    1,
                    ACCENT,
                );
            }
            p.text(
                pos2(left, bubble.bottom() - 6.0),
                Align2::LEFT_BOTTOM,
                "0:12",
                FontId::proportional(11.0),
                MUTED,
            );
        }
        p.text(
            bubble.right_bottom() - vec2(10.0, 6.0),
            Align2::RIGHT_BOTTOM,
            format!("{:02}:{:02}", (index / 60) % 24, index % 60),
            FontId::proportional(11.0),
            MUTED,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_only_rows_intersecting_viewport() {
        let mut history = History::new();
        history.fit(800.0);
        assert_eq!(history.visible(0.0, history.offsets[2]), 0..2);
        let top = history.offsets[4000];
        assert_eq!(history.visible(top, top + 1.0), 4000..4001);
        assert!(
            history
                .visible(history.height(), history.height() + 1.0)
                .is_empty()
        );
        assert!(history.visible(top, top + 760.0).len() < 20);
        let wide_height = history.height();
        history.fit(260.0);
        assert!(history.height() < wide_height);
    }
}

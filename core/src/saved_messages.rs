//! Saved Messages 2.0 domain model: grouping by origin, official Premium tags,
//! combined search/filtering, pagination, hidden-origin handling, and content
//! protection enforcement.
//!
//! All indexing, filtering, pagination and permission checks are pure and
//! deterministic so both offline fixtures and live histories share one source
//! of truth.

use std::collections::{HashMap, HashSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::store::chats::{MessageRow, Reaction, mask_spoilers};
use crate::tg::Me;

/// Canonical origin key for direct self notes (non-forwarded saved messages).
pub const SELF_ORIGIN_KEY: &str = "self";
/// Canonical origin key for forwarded messages whose original sender hid their account.
pub const HIDDEN_ORIGIN_KEY: &str = "hidden";
/// Safe placeholder used whenever a saved message carries content protection.
pub const PROTECTED_PREVIEW: &str = "Conteúdo protegido";
/// Default pt-BR label for direct self notes.
pub const SELF_ORIGIN_TITLE: &str = "Minhas notas";
/// Default pt-BR label for anonymous/hidden forward origins.
pub const HIDDEN_ORIGIN_TITLE: &str = "Origem oculta";

/// How Saved Messages are displayed to the user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SavedViewMode {
    /// Grouped by origin peer (Saved Messages 2.0).
    #[default]
    ByOrigin,
    /// Classic flat chronological history list.
    Chronological,
}

impl SavedViewMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::ByOrigin => "Por origem",
            Self::Chronological => "Lista cronológica",
        }
    }
}

/// Media category filter combinable with origin, official tag and text query.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SavedMediaFilter {
    #[default]
    All,
    Text,
    Media,
    Files,
    Links,
    Audio,
}

impl SavedMediaFilter {
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Text,
        Self::Media,
        Self::Files,
        Self::Links,
        Self::Audio,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Todas",
            Self::Text => "Texto",
            Self::Media => "Mídia",
            Self::Files => "Arquivos",
            Self::Links => "Links",
            Self::Audio => "Áudio",
        }
    }

    pub fn matches(self, row: &MessageRow) -> bool {
        match self {
            Self::All => true,
            Self::Text => row.kind == "text",
            Self::Media => matches!(row.kind.as_str(), "photo" | "video" | "gif" | "round"),
            Self::Files => matches!(row.kind.as_str(), "document" | "file"),
            Self::Links => {
                row.web.is_some()
                    || (!row.protected
                        && row
                            .entities
                            .iter()
                            .any(|entity| matches!(entity.kind.as_str(), "url" | "textUrl")))
            }
            Self::Audio => matches!(row.kind.as_str(), "audio" | "voice"),
        }
    }
}

/// Account-level capabilities for Saved Messages 2.0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedCapabilities {
    /// Official reaction tags in Saved Messages require Telegram Premium.
    pub tags_supported: bool,
}

impl SavedCapabilities {
    pub const fn from_account(premium: bool) -> Self {
        Self {
            tags_supported: premium,
        }
    }

    pub fn from_me(me: Option<&Me>) -> Self {
        Self::from_account(me.is_some_and(|account| account.premium))
    }

    pub const fn can_filter_by_tags(self) -> bool {
        self.tags_supported
    }

    pub const fn can_manage_tags(self) -> bool {
        self.tags_supported
    }
}

/// Permission or validation errors for Saved Messages 2.0 operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavedTagError {
    /// Official Saved Messages tags require a Telegram Premium account.
    PremiumRequired,
    /// Tag identifier/emoji is empty or malformed.
    InvalidTag,
    /// Action refused because the message has content protection enabled.
    ProtectedContent,
}

impl fmt::Display for SavedTagError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PremiumRequired => {
                write!(f, "Etiquetas oficiais em Mensagens Salvas requerem Telegram Premium.")
            }
            Self::InvalidTag => write!(f, "Etiqueta inválida."),
            Self::ProtectedContent => {
                write!(f, "Conteúdo protegido não pode ser copiado, encaminhado ou exportado.")
            }
        }
    }
}

impl std::error::Error for SavedTagError {}

/// Classification of a saved message's source origin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SavedOriginKind {
    /// Direct note sent by the user to Saved Messages (not forwarded from elsewhere).
    SelfNotes,
    /// Forwarded from a known peer (user, group or channel).
    Peer { peer_id: i64, title: String },
    /// Forwarded from an account that hid its profile on forward (`forward_id == 0`).
    Hidden { display_name: Option<String> },
}

/// One origin group (sub-dialog) in Saved Messages 2.0.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedDialogRow {
    pub origin_key: String,
    /// `None` when the origin is hidden; never fabricated.
    pub peer_id: Option<i64>,
    pub kind: SavedOriginKind,
    pub title: String,
    pub hidden_origin: bool,
    pub pinned: bool,
    pub message_count: usize,
    pub top_message_id: i32,
    pub last_date: i64,
    /// Sanitized preview; protected messages always show [`PROTECTED_PREVIEW`].
    pub last_preview: String,
    pub last_protected: bool,
}

/// One official reaction tag on Saved Messages (Telegram Premium).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedTag {
    pub id: String,
    pub emoji: String,
    pub custom_emoji_id: Option<i64>,
    pub title: Option<String>,
    pub count: usize,
}

impl SavedTag {
    pub fn display_label(&self) -> String {
        match self.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            Some(title) => format!("{} {title} ({})", self.emoji, self.count),
            None => format!("{} ({})", self.emoji, self.count),
        }
    }
}

/// Combined search and filter criteria for Saved Messages 2.0.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedFilter {
    pub query: String,
    pub origin_key: Option<String>,
    pub tag_id: Option<String>,
    pub media: SavedMediaFilter,
}

impl SavedFilter {
    pub fn is_empty(&self) -> bool {
        self.query.trim().is_empty()
            && self.origin_key.is_none()
            && self.tag_id.is_none()
            && self.media == SavedMediaFilter::All
    }

    pub fn has_non_origin_filters(&self) -> bool {
        !self.query.trim().is_empty()
            || self.tag_id.is_some()
            || self.media != SavedMediaFilter::All
    }

    pub fn clear(&mut self) {
        self.query.clear();
        self.origin_key = None;
        self.tag_id = None;
        self.media = SavedMediaFilter::All;
    }

    pub fn clear_search_and_facets(&mut self) {
        self.query.clear();
        self.tag_id = None;
        self.media = SavedMediaFilter::All;
    }

    /// Drops tag filters when the current account does not support official tags.
    pub fn sanitize_for_capabilities(&mut self, caps: SavedCapabilities) {
        if !caps.can_filter_by_tags() {
            self.tag_id = None;
        }
    }
}

/// Deterministic page slice returned for origin lists and message lists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedPage<T> {
    pub items: Vec<T>,
    pub page: usize,
    pub page_size: usize,
    pub total_items: usize,
    pub total_pages: usize,
    pub has_prev: bool,
    pub has_next: bool,
    pub next_offset_id: Option<i32>,
}

/// Classifies the origin of a saved message.
///
/// - Messages forwarded from a known peer (`forward_id != 0` and not `self_peer_id`)
///   group under `peer:<id>`.
/// - Messages forwarded with hidden sender (`forward_id == 0` with non-empty
///   `forward_from`) group under [`HIDDEN_ORIGIN_KEY`] with `peer_id = None`.
/// - Direct self messages group under [`SELF_ORIGIN_KEY`].
pub fn origin_of_message(
    row: &MessageRow,
    self_peer_id: i64,
    peer_titles: &HashMap<i64, String>,
) -> (String, Option<i64>, SavedOriginKind, String) {
    if row.forward_id != 0 {
        if row.forward_id == self_peer_id {
            return (
                SELF_ORIGIN_KEY.to_owned(),
                Some(self_peer_id),
                SavedOriginKind::SelfNotes,
                SELF_ORIGIN_TITLE.to_owned(),
            );
        }
        let title = peer_titles
            .get(&row.forward_id)
            .map(String::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .or_else(|| {
                let name = row.forward_from.trim();
                (!name.is_empty()).then_some(name)
            })
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Conversa {}", row.forward_id));
        return (
            format!("peer:{}", row.forward_id),
            Some(row.forward_id),
            SavedOriginKind::Peer {
                peer_id: row.forward_id,
                title: title.clone(),
            },
            title,
        );
    }

    let hidden_name = row.forward_from.trim();
    if !hidden_name.is_empty() {
        return (
            HIDDEN_ORIGIN_KEY.to_owned(),
            None,
            SavedOriginKind::Hidden {
                display_name: Some(hidden_name.to_owned()),
            },
            HIDDEN_ORIGIN_TITLE.to_owned(),
        );
    }

    (
        SELF_ORIGIN_KEY.to_owned(),
        Some(self_peer_id),
        SavedOriginKind::SelfNotes,
        SELF_ORIGIN_TITLE.to_owned(),
    )
}

/// Canonical tag id extracted from a reaction.
pub fn reaction_tag_id(reaction: &Reaction) -> Option<String> {
    let trimmed = reaction.emoji.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// Parses optional `custom:<id>` convention used by `Reaction.emoji`.
fn parse_custom_emoji_id(tag_id: &str) -> Option<i64> {
    tag_id.strip_prefix("custom:")?.parse::<i64>().ok()
}

/// Returns a safe preview string for a saved message.
///
/// Protected messages NEVER leak their text, caption, file name, link URL or spoilers.
pub fn safe_saved_preview(row: &MessageRow) -> String {
    if row.protected {
        return PROTECTED_PREVIEW.to_owned();
    }
    let trimmed = row.text.trim();
    if !trimmed.is_empty() {
        let masked = mask_spoilers(trimmed, &row.entities);
        let single_line = masked.split_whitespace().collect::<Vec<_>>().join(" ");
        return truncate_chars(&single_line, 96);
    }
    if !row.file_name.trim().is_empty() {
        return truncate_chars(row.file_name.trim(), 96);
    }
    media_kind_label(&row.kind).to_owned()
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

fn media_kind_label(kind: &str) -> &'static str {
    match kind {
        "photo" => "Foto",
        "video" => "Vídeo",
        "gif" => "GIF",
        "round" => "Mensagem de vídeo",
        "voice" => "Mensagem de voz",
        "audio" => "Áudio",
        "document" | "file" => "Arquivo",
        "sticker" => "Sticker",
        "poll" => "Enquete",
        "contact" => "Contato",
        "location" | "venue" => "Localização",
        "service" => "Mensagem de serviço",
        _ => "Mensagem",
    }
}

/// Whether a saved message may be copied or exported.
pub const fn can_copy_or_export(row: &MessageRow) -> bool {
    !row.protected
}

/// Whether a saved message may be forwarded to another chat.
pub const fn can_forward_saved(row: &MessageRow) -> bool {
    !row.protected
}

/// Returns copyable text for a single saved message, refusing protected content.
pub fn safe_copy_text(row: &MessageRow) -> Result<String, SavedTagError> {
    if row.protected {
        return Err(SavedTagError::ProtectedContent);
    }
    let trimmed = row.text.trim();
    if !trimmed.is_empty() {
        Ok(mask_spoilers(trimmed, &row.entities).into_owned())
    } else if !row.file_name.trim().is_empty() {
        Ok(row.file_name.trim().to_owned())
    } else {
        Ok(media_kind_label(&row.kind).to_owned())
    }
}

/// Returns copyable text for a batch selection, excluding protected messages.
/// Fails with [`SavedTagError::ProtectedContent`] when every selected message is protected.
pub fn safe_batch_copy_text(rows: &[&MessageRow]) -> Result<String, SavedTagError> {
    let mut parts = Vec::new();
    let mut saw_protected = false;
    for row in rows {
        if row.protected {
            saw_protected = true;
            continue;
        }
        if let Ok(text) = safe_copy_text(row)
            && !text.trim().is_empty()
        {
            parts.push(text);
        }
    }
    if parts.is_empty() {
        if saw_protected {
            Err(SavedTagError::ProtectedContent)
        } else {
            Ok(String::new())
        }
    } else {
        Ok(parts.join("\n\n"))
    }
}

/// Checks whether a saved message matches a text search query.
///
/// Protected messages NEVER match non-empty text queries so search cannot act
/// as a side-channel oracle to expose protected text or file names.
pub fn message_matches_query(row: &MessageRow, query: &str, origin_title: &str) -> bool {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    if row.protected {
        return false;
    }
    if row.text.to_lowercase().contains(&needle) {
        return true;
    }
    if !row.file_name.is_empty() && row.file_name.to_lowercase().contains(&needle) {
        return true;
    }
    if !row.track.is_empty() && row.track.to_lowercase().contains(&needle) {
        return true;
    }
    if origin_title.to_lowercase().contains(&needle) {
        return true;
    }
    if !row.forward_from.is_empty() && row.forward_from.to_lowercase().contains(&needle) {
        return true;
    }
    if let Some(web) = &row.web
        && (web.title.to_lowercase().contains(&needle)
            || web.url.to_lowercase().contains(&needle)
            || web.description.to_lowercase().contains(&needle))
    {
        return true;
    }
    false
}

/// Extracts official reaction tags present on Saved Messages.
///
/// Returns an empty list for accounts without Premium (`!caps.tags_supported`).
pub fn extract_official_tags(
    messages: &[MessageRow],
    custom_titles: &HashMap<String, String>,
    caps: SavedCapabilities,
) -> Vec<SavedTag> {
    if !caps.can_filter_by_tags() {
        return Vec::new();
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    for row in messages {
        let mut seen_in_row = HashSet::new();
        for reaction in &row.reactions {
            if !reaction.mine {
                continue;
            }
            if let Some(tag_id) = reaction_tag_id(reaction)
                && seen_in_row.insert(tag_id.clone())
            {
                *counts.entry(tag_id).or_insert(0) += 1;
            }
        }
    }
    let mut tags: Vec<SavedTag> = counts
        .into_iter()
        .map(|(id, count)| {
            let custom_emoji_id = parse_custom_emoji_id(&id);
            let emoji = if custom_emoji_id.is_some() {
                "✦".to_owned()
            } else {
                id.clone()
            };
            let title = custom_titles
                .get(&id)
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty());
            SavedTag {
                id,
                emoji,
                custom_emoji_id,
                title,
                count,
            }
        })
        .collect();
    tags.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.id.cmp(&b.id)));
    tags
}

/// Adds or removes an official Saved Messages tag on a message.
///
/// Refuses non-Premium accounts with [`SavedTagError::PremiumRequired`].
pub fn toggle_message_tag(
    row: &mut MessageRow,
    tag_id: &str,
    caps: SavedCapabilities,
) -> Result<bool, SavedTagError> {
    if !caps.can_manage_tags() {
        return Err(SavedTagError::PremiumRequired);
    }
    let tag_id = tag_id.trim();
    if tag_id.is_empty() {
        return Err(SavedTagError::InvalidTag);
    }
    if let Some(pos) = row
        .reactions
        .iter()
        .position(|r| r.mine && reaction_tag_id(r).as_deref() == Some(tag_id))
    {
        row.reactions.remove(pos);
        Ok(false)
    } else {
        row.reactions.push(Reaction {
            emoji: tag_id.to_owned(),
            count: 1,
            mine: true,
        });
        Ok(true)
    }
}

/// Checks whether a message carries a given official tag.
pub fn message_has_tag(row: &MessageRow, tag_id: &str) -> bool {
    row.reactions
        .iter()
        .any(|r| r.mine && reaction_tag_id(r).as_deref() == Some(tag_id))
}

/// Filters saved messages using all active criteria combined (origin + official
/// tag when supported + media category + text query), sorted newest first.
pub fn filter_saved_messages<'a>(
    messages: &'a [MessageRow],
    self_peer_id: i64,
    peer_titles: &HashMap<i64, String>,
    filter: &SavedFilter,
    caps: SavedCapabilities,
) -> Vec<&'a MessageRow> {
    let active_tag = if caps.can_filter_by_tags() {
        filter.tag_id.as_deref().filter(|t| !t.trim().is_empty())
    } else {
        None
    };

    let mut matched: Vec<&'a MessageRow> = messages
        .iter()
        .filter(|row| {
            if !filter.media.matches(row) {
                return false;
            }
            if let Some(tag) = active_tag
                && !message_has_tag(row, tag)
            {
                return false;
            }
            let (origin_key, _, _, origin_title) = origin_of_message(row, self_peer_id, peer_titles);
            if let Some(wanted_origin) = filter.origin_key.as_deref()
                && origin_key != wanted_origin
            {
                return false;
            }
            message_matches_query(row, &filter.query, &origin_title)
        })
        .collect();

    matched.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| b.id.cmp(&a.id)));
    matched
}

/// Groups saved messages into Saved Messages 2.0 origin sub-dialogs.
///
/// Applies search query, official tag (when supported), and media category filters
/// so the origin list reflects the active facets, while ignoring `filter.origin_key`
/// so sibling origins remain selectable.
pub fn group_saved_dialogs(
    messages: &[MessageRow],
    self_peer_id: i64,
    peer_titles: &HashMap<i64, String>,
    pinned_origins: &HashSet<String>,
    filter: &SavedFilter,
    caps: SavedCapabilities,
) -> Vec<SavedDialogRow> {
    let facet_filter = SavedFilter {
        origin_key: None,
        ..filter.clone()
    };
    let matching = filter_saved_messages(messages, self_peer_id, peer_titles, &facet_filter, caps);

    let mut grouped: HashMap<String, SavedDialogRow> = HashMap::new();
    for row in matching {
        let (origin_key, peer_id, kind, title) = origin_of_message(row, self_peer_id, peer_titles);
        let hidden_origin = matches!(kind, SavedOriginKind::Hidden { .. });
        let entry = grouped.entry(origin_key.clone()).or_insert_with(|| SavedDialogRow {
            origin_key: origin_key.clone(),
            peer_id,
            kind,
            title,
            hidden_origin,
            pinned: pinned_origins.contains(&origin_key),
            message_count: 0,
            top_message_id: row.id,
            last_date: row.date,
            last_preview: safe_saved_preview(row),
            last_protected: row.protected,
        });
        entry.message_count += 1;
        if (row.date, row.id) > (entry.last_date, entry.top_message_id) {
            entry.top_message_id = row.id;
            entry.last_date = row.date;
            entry.last_preview = safe_saved_preview(row);
            entry.last_protected = row.protected;
        }
    }

    let mut dialogs: Vec<SavedDialogRow> = grouped.into_values().collect();
    dialogs.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.last_date.cmp(&a.last_date))
            .then_with(|| b.top_message_id.cmp(&a.top_message_id))
            .then_with(|| a.origin_key.cmp(&b.origin_key))
    });
    dialogs
}

/// Paginates any slice deterministically with bounds clamping.
pub fn paginate_slice<T: Clone>(items: &[T], page: usize, page_size: usize) -> SavedPage<T> {
    let page_size = page_size.max(1);
    let total_items = items.len();
    if total_items == 0 {
        return SavedPage {
            items: Vec::new(),
            page: 0,
            page_size,
            total_items: 0,
            total_pages: 0,
            has_prev: false,
            has_next: false,
            next_offset_id: None,
        };
    }
    let total_pages = total_items.div_ceil(page_size);
    let clamped_page = page.min(total_pages - 1);
    let start = clamped_page * page_size;
    let end = (start + page_size).min(total_items);
    SavedPage {
        items: items[start..end].to_vec(),
        page: clamped_page,
        page_size,
        total_items,
        total_pages,
        has_prev: clamped_page > 0,
        has_next: clamped_page + 1 < total_pages,
        next_offset_id: None,
    }
}

/// Paginates filtered saved messages and computes `next_offset_id` for cursor paging.
pub fn paginate_messages(
    messages: &[&MessageRow],
    page: usize,
    page_size: usize,
) -> SavedPage<MessageRow> {
    let owned: Vec<MessageRow> = messages.iter().map(|row| (*row).clone()).collect();
    let mut paged = paginate_slice(&owned, page, page_size);
    if paged.has_next {
        paged.next_offset_id = paged.items.last().map(|row| row.id);
    }
    paged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_msg(id: i32, date: i64, text: &str) -> MessageRow {
        MessageRow {
            id,
            peer_id: 999,
            sender_id: Some(999),
            sender_name: "Você".into(),
            sender_photo: None,
            unread_mention: false,
            media_unread: false,
            sender_rank: String::new(),
            date,
            text: text.into(),
            kind: "text".into(),
            sticker_emoji: String::new(),
            special_media: None,
            outgoing: true,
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
        }
    }

    #[test]
    fn groups_by_origin_including_self_peers_hidden_and_pinned() {
        let mut peer_titles = HashMap::new();
        peer_titles.insert(101, "Equipe Produto".into());
        peer_titles.insert(-100202, "Canal Rust".into());

        let m1 = sample_msg(1, 1000, "Nota pessoal rápida");

        let mut m2 = sample_msg(2, 1100, "Checklist de deploy");
        m2.forward_id = 101;

        let mut m3 = sample_msg(3, 1200, "Encaminhamento anônimo");
        m3.forward_id = 0;
        m3.forward_from = "Usuário Privado".into();

        let mut m4 = sample_msg(4, 1300, "Release notes 2.0");
        m4.forward_id = -100202;

        let mut pinned = HashSet::new();
        pinned.insert(SELF_ORIGIN_KEY.to_owned());

        let dialogs = group_saved_dialogs(
            &[m1, m2, m3, m4],
            999,
            &peer_titles,
            &pinned,
            &SavedFilter::default(),
            SavedCapabilities::from_account(true),
        );

        assert_eq!(dialogs.len(), 4);
        // Pinned self notes come first even though older.
        assert_eq!(dialogs[0].origin_key, SELF_ORIGIN_KEY);
        assert!(dialogs[0].pinned);
        assert_eq!(dialogs[0].title, SELF_ORIGIN_TITLE);
        // Then ordered by last_date desc.
        assert_eq!(dialogs[1].origin_key, "peer:-100202");
        assert_eq!(dialogs[1].title, "Canal Rust");
        assert_eq!(dialogs[2].origin_key, HIDDEN_ORIGIN_KEY);
        assert!(dialogs[2].hidden_origin);
        assert_eq!(dialogs[2].peer_id, None);
        assert_eq!(dialogs[2].title, HIDDEN_ORIGIN_TITLE);
        assert_eq!(dialogs[3].origin_key, "peer:101");
    }

    #[test]
    fn protected_content_is_never_exposed_in_preview_search_or_copy() {
        let mut secret = sample_msg(10, 2000, "SEGREDO-CONFIDENCIAL-98765");
        secret.protected = true;
        secret.file_name = "contrato-sigiloso.pdf".into();
        secret.forward_id = 55;

        let mut titles = HashMap::new();
        titles.insert(55, "Canal Privado".into());

        // Preview redacts text and filename.
        let preview = safe_saved_preview(&secret);
        assert_eq!(preview, PROTECTED_PREVIEW);
        assert!(!preview.contains("SEGREDO"));
        assert!(!preview.contains("contrato"));

        // Permissions block copy/forward.
        assert!(!can_copy_or_export(&secret));
        assert!(!can_forward_saved(&secret));
        assert_eq!(safe_copy_text(&secret), Err(SavedTagError::ProtectedContent));
        assert_eq!(
            safe_batch_copy_text(&[&secret]),
            Err(SavedTagError::ProtectedContent)
        );

        // Search cannot act as an oracle to leak protected body.
        assert!(!message_matches_query(&secret, "SEGREDO", "Canal Privado"));
        assert!(!message_matches_query(&secret, "contrato", "Canal Privado"));
        // Empty query still lists the message with redacted preview.
        let dialogs = group_saved_dialogs(
            &[secret],
            999,
            &titles,
            &HashSet::new(),
            &SavedFilter::default(),
            SavedCapabilities::from_account(false),
        );
        assert_eq!(dialogs.len(), 1);
        assert!(dialogs[0].last_protected);
        assert_eq!(dialogs[0].last_preview, PROTECTED_PREVIEW);
    }

    #[test]
    fn official_tags_respect_premium_permissions_and_fallback() {
        let mut msg = sample_msg(1, 1000, "Ideia de arquitetura");
        let free = SavedCapabilities::from_account(false);
        let premium = SavedCapabilities::from_account(true);

        // Non-Premium cannot manage tags.
        assert_eq!(
            toggle_message_tag(&mut msg, "⭐", free),
            Err(SavedTagError::PremiumRequired)
        );
        assert!(msg.reactions.is_empty());

        // Premium can add and remove official tags.
        assert_eq!(toggle_message_tag(&mut msg, "⭐", premium), Ok(true));
        assert!(message_has_tag(&msg, "⭐"));

        let mut titles = HashMap::new();
        titles.insert("⭐".into(), "Favoritos".into());

        let premium_tags = extract_official_tags(&[msg.clone()], &titles, premium);
        assert_eq!(premium_tags.len(), 1);
        assert_eq!(premium_tags[0].display_label(), "⭐ Favoritos (1)");

        // Fallback for non-Premium hides tags and ignores tag filter.
        let free_tags = extract_official_tags(&[msg.clone()], &titles, free);
        assert!(free_tags.is_empty());

        let mut filter = SavedFilter {
            tag_id: Some("🔥".into()),
            ..Default::default()
        };
        // Under non-Premium, tag filter is ignored so messages remain accessible.
        let one_message = [msg.clone()];
        let filtered_free =
            filter_saved_messages(&one_message, 999, &HashMap::new(), &filter, free);
        assert_eq!(filtered_free.len(), 1);

        filter.sanitize_for_capabilities(free);
        assert_eq!(filter.tag_id, None);

        // Toggle off with Premium.
        assert_eq!(toggle_message_tag(&mut msg, "⭐", premium), Ok(false));
        assert!(!message_has_tag(&msg, "⭐"));
    }

    #[test]
    fn combined_filters_and_empty_results() {
        let mut titles = HashMap::new();
        titles.insert(10, "Design".into());

        let mut m1 = sample_msg(1, 1000, "Especificação do componente");
        m1.forward_id = 10;
        m1.kind = "document".into();
        m1.file_name = "spec-v2.pdf".into();
        m1.reactions.push(Reaction {
            emoji: "📌".into(),
            count: 1,
            mine: true,
        });

        let mut m2 = sample_msg(2, 1100, "Especificação antiga");
        m2.forward_id = 10;
        m2.kind = "text".into();
        m2.reactions.push(Reaction {
            emoji: "📌".into(),
            count: 1,
            mine: true,
        });

        let msgs = [m1, m2];
        let caps = SavedCapabilities::from_account(true);

        let filter = SavedFilter {
            query: "spec-v2".into(),
            origin_key: Some("peer:10".into()),
            tag_id: Some("📌".into()),
            media: SavedMediaFilter::Files,
        };
        let found = filter_saved_messages(&msgs, 999, &titles, &filter, caps);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, 1);

        // Non-matching query yields empty results cleanly.
        let empty_filter = SavedFilter {
            query: "inexistente".into(),
            ..filter
        };
        let empty = filter_saved_messages(&msgs, 999, &titles, &empty_filter, caps);
        assert!(empty.is_empty());
    }

    #[test]
    fn an_empty_loaded_page_can_find_a_match_after_older_rows_arrive() {
        let current = [sample_msg(30, 300, "mais recente")];
        let older = sample_msg(10, 100, "nota antiga procurada");
        let filter = SavedFilter {
            query: "procurada".into(),
            ..Default::default()
        };
        let titles = HashMap::new();
        assert!(
            filter_saved_messages(&current, 999, &titles, &filter, SavedCapabilities::default())
                .is_empty()
        );

        let mut extended = current.to_vec();
        extended.push(older);
        let matches = filter_saved_messages(
            &extended,
            999,
            &titles,
            &filter,
            SavedCapabilities::default(),
        );
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].id, 10);
    }

    #[test]
    fn pagination_handles_multiple_pages_clamping_and_empty() {
        let msgs: Vec<MessageRow> = (1..=11)
            .map(|id| sample_msg(id, 1000 + i64::from(id), &format!("Nota {id}")))
            .collect();
        let refs: Vec<&MessageRow> = msgs.iter().rev().collect();

        let p0 = paginate_messages(&refs, 0, 4);
        assert_eq!(p0.page, 0);
        assert_eq!(p0.total_pages, 3);
        assert_eq!(p0.items.len(), 4);
        assert!(!p0.has_prev);
        assert!(p0.has_next);
        assert_eq!(p0.next_offset_id, Some(8));

        let p1 = paginate_messages(&refs, 1, 4);
        assert_eq!(p1.page, 1);
        assert!(p1.has_prev);
        assert!(p1.has_next);
        assert_eq!(p1.items.len(), 4);

        let p_clamped = paginate_messages(&refs, 99, 4);
        assert_eq!(p_clamped.page, 2);
        assert!(p_clamped.has_prev);
        assert!(!p_clamped.has_next);
        assert_eq!(p_clamped.items.len(), 3);
        assert_eq!(p_clamped.next_offset_id, None);

        let empty = paginate_messages(&[], 0, 4);
        assert_eq!(empty.total_items, 0);
        assert_eq!(empty.total_pages, 0);
        assert!(!empty.has_prev);
        assert!(!empty.has_next);
        assert!(empty.items.is_empty());
    }
}

//! What a message's attachment is, and how to fetch a picture of it.
//!
//! Only a screen-sized thumbnail is ever downloaded for display: full-size
//! originals would cost memory and traffic for no visible gain.

use std::path::Path;

use grammers_client::Client;
use grammers_client::media::{Downloadable, Media};
use grammers_client::message::Message;
use grammers_client::tl;
use grammers_session::types::PeerRef;

use crate::error::UiError;
use crate::store::chats::{PollData, PollOption, PollOptionResult};

/// Longest side, in pixels, of the thumbnail picked for display.
const MAX_THUMB_SIDE: i32 = 800;
/// Stickers have no meaningful size when the attribute is missing.
const STICKER_SIDE: i32 = 512;

/// A downloadable picture: a photo thumbnail, a static sticker or an avatar.
#[derive(Clone, Debug)]
pub struct ImageSource {
    pub(crate) location: tl::enums::InputFileLocation,
    pub(crate) dc_id: Option<i32>,
    pub width: i32,
    pub height: i32,
    /// File extension matching the image format.
    pub ext: &'static str,
}

impl Downloadable for ImageSource {
    fn to_raw_input_location(&self) -> Option<tl::enums::InputFileLocation> {
        Some(self.location.clone())
    }

    fn dc_id(&self) -> Option<i32> {
        self.dc_id
    }
}

pub struct MediaInfo {
    /// "text" for a plain message, otherwise the attachment type.
    pub kind: &'static str,
    /// Extension for the full file when the client can play or show it.
    pub file_ext: Option<&'static str>,
    pub image: Option<ImageSource>,
    /// Intrinsic media dimensions when Telegram provides them independently
    /// of a downloadable preview thumbnail.
    pub dimensions: Option<(i32, i32)>,
    pub file_name: String,
    pub file_size: i64,
    /// Seconds of audio or video; 0 when not known.
    pub duration: i32,
    /// Voice messages: the waveform, 5 bits per bar, packed little-endian.
    pub waveform: Vec<u8>,
    /// Audio files: "performer — title" when the tags carry them.
    pub track: String,
}

impl MediaInfo {
    fn plain(kind: &'static str) -> Self {
        Self {
            kind,
            file_ext: None,
            image: None,
            dimensions: None,
            file_name: String::new(),
            file_size: 0,
            duration: 0,
            waveform: Vec::new(),
            track: String::new(),
        }
    }
}

/// The raw media of a message.
fn raw_media(message: &Message) -> Option<tl::enums::MessageMedia> {
    match &message.raw {
        tl::enums::Message::Message(m) => m.media.clone(),
        _ => None,
    }
}

/// The media to show and download: grammers' own, or the photo / video
/// inside paid media when Telegram sent it (free or already bought).
pub fn media_of(message: &Message) -> Option<Media> {
    if let Some(media) = message.media() {
        return Some(media);
    }
    match raw_media(message)? {
        tl::enums::MessageMedia::PaidMedia(paid) => paid.extended_media.into_iter().find_map(|extended| match extended {
            tl::enums::MessageExtendedMedia::Media(inner) => Media::from_raw(inner.media),
            tl::enums::MessageExtendedMedia::Preview(_) => None,
        }),
        _ => None,
    }
}

/// What a message whose media grammers does not know holds: "paid",
/// "story", "giveaway", "invoice", "game", "todo", "unsupported"; `None`
/// when it holds no media at all.
fn other_kind(message: &Message) -> Option<&'static str> {
    use tl::enums::MessageMedia as M;
    Some(match raw_media(message)? {
        M::Empty | M::WebPage(_) => return None,
        M::PaidMedia(_) => "paid",
        M::Story(_) => "story",
        M::Giveaway(_) | M::GiveawayResults(_) => "giveaway",
        M::Invoice(_) => "invoice",
        M::Game(_) => "game",
        M::ToDo(_) => "todo",
        _ => "unsupported",
    })
}

/// The emoji a sticker stands for, empty for anything else.
pub fn sticker_emoji(message: &Message) -> String {
    let Some(Media::Sticker(sticker)) = media_of(message) else {
        return String::new();
    };
    let Some(tl::enums::Document::Document(document)) = &sticker.document.raw.document else {
        return String::new();
    };
    document
        .attributes
        .iter()
        .find_map(|attribute| match attribute {
            tl::enums::DocumentAttribute::Sticker(sticker) => Some(sticker.alt.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

pub fn describe(message: &Message) -> MediaInfo {
    if message.action().is_some() {
        return MediaInfo::plain("service");
    }
    let media = media_of(message);
    if media.is_none()
        && let Some(kind) = other_kind(message)
    {
        return MediaInfo::plain(kind);
    }
    match media {
        // A link preview is still an ordinary text message.
        None => MediaInfo::plain("text"),
        Some(Media::WebPage(page)) => {
            let (image, dimensions, duration) = match &page.raw.webpage {
                tl::enums::WebPage::Page(page) => {
                    let image = page.photo.as_ref().and_then(photo_thumbnail).or_else(
                        || match page.document.as_ref()? {
                            tl::enums::Document::Document(document) => {
                                document_thumbnail(document)
                            }
                            _ => None,
                        },
                    );
                    // Embedded videos (x.com and friends) carry their own
                    // intrinsic size and duration even when the photo is a
                    // small square thumbnail or missing.
                    // The video behind an embed (x.com and friends) arrives as
                    // `document` with its intrinsic size; the photo is often a
                    // small square thumbnail.
                    let doc_dims = match page.document.as_ref() {
                        Some(tl::enums::Document::Document(document)) => document
                            .attributes
                            .iter()
                            .find_map(|attr| match attr {
                                tl::enums::DocumentAttribute::ImageSize(size) => {
                                    Some((i32::from(size.w), i32::from(size.h)))
                                }
                                _ => None,
                            }),
                        _ => None,
                    };
                    let dimensions = doc_dims
                        .filter(|(w, h)| *w > 0 && *h > 0)
                        .or_else(|| {
                            page.embed_width
                                .zip(page.embed_height)
                                .map(|(w, h)| (i32::from(w), i32::from(h)))
                        });
                    (image, dimensions, page.duration.unwrap_or(0))
                }
                _ => (None, None, 0),
            };
            MediaInfo {
                image,
                dimensions,
                duration,
                ..MediaInfo::plain("text")
            }
        }
        Some(Media::Photo(photo)) => MediaInfo {
            file_ext: photo.raw.ttl_seconds.is_none().then_some("jpg"),
            image: photo_image(&photo.raw),
            // The full photo's, not the thumbnail's: the viewer opens that size.
            dimensions: full_photo(message).map(|full| (full.width, full.height)),
            ..MediaInfo::plain("photo")
        },
        Some(Media::Document(document)) => document_info(&document.raw),
        Some(Media::Sticker(sticker)) => document_info(&sticker.document.raw),
        Some(Media::Contact(_)) => MediaInfo::plain("contact"),
        Some(Media::Poll(_)) => MediaInfo::plain("poll"),
        Some(Media::Geo(_) | Media::GeoLive(_) | Media::Venue(_)) => MediaInfo::plain("location"),
        Some(Media::Dice(_)) => MediaInfo::plain("dice"),
        Some(_) => MediaInfo::plain("media"),
    }
}

/// tdesktop `MediaWebPage::toPreview`: only photo/video/document pages (or
/// embeds) show their picture as a chat-list thumbnail; articles do not.
pub fn webpage_has_list_thumb(message: &Message) -> bool {
    let Some(Media::WebPage(page)) = media_of(message) else {
        return false;
    };
    match &page.raw.webpage {
        tl::enums::WebPage::Page(page) => {
            page.photo.is_some()
                && (page.embed_url.is_some()
                    || matches!(
                        page.r#type.as_deref(),
                        Some("video" | "gif" | "photo" | "document")
                    ))
        }
        _ => false,
    }
}

/// The tiny inline JPEG (already re-headered, ~40px) of a photo, video or GIF
/// message; empty when it has none. Needs no download.
pub fn stripped_thumb(message: &Message) -> Vec<u8> {
    let thumbs = match media_of(message) {
        Some(Media::Photo(photo)) => photo.thumbs(),
        Some(Media::Document(document)) => document.thumbs(),
        // ponytail: webpage photo only; a video embed without a photo gets
        // no thumbnail (tdesktop falls back to the document's).
        Some(Media::WebPage(page)) => match page.raw.webpage {
            tl::enums::WebPage::Page(page) => match page.photo {
                Some(photo) => grammers_client::media::Photo::from_raw(photo).thumbs(),
                None => return Vec::new(),
            },
            _ => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    thumbs
        .iter()
        .find_map(Downloadable::to_data)
        .filter(|data| !data.is_empty())
        .unwrap_or_default()
}

/// Poll data from the message's raw media, including only result fields
/// Telegram sent with that message. This is deliberately not persisted in the
/// shared positional SQLite message row.
pub fn poll_data(message: &Message) -> Option<PollData> {
    let Some(Media::Poll(poll)) = message.media() else {
        return None;
    };

    let tl::enums::TextWithEntities::Entities(question) = &poll.raw.question;
    let results = poll
        .raw_results
        .results
        .as_ref()
        .into_iter()
        .flatten()
        .map(|result| match result {
            tl::enums::PollAnswerVoters::Voters(result) => result,
        })
        .map(|result| {
            (
                result.option.clone(),
                PollOptionResult {
                    voters: result.voters,
                    chosen: result.chosen,
                    correct: result.correct,
                },
            )
        })
        .collect::<std::collections::HashMap<_, _>>();
    let options = poll
        .raw
        .answers
        .iter()
        .filter_map(|answer| match answer {
            tl::enums::PollAnswer::Answer(answer) => {
                let tl::enums::TextWithEntities::Entities(text) = &answer.text;
                Some(PollOption {
                    text: text.text.clone(),
                    result: results.get(&answer.option).cloned(),
                })
            }
            tl::enums::PollAnswer::InputPollAnswer(_) => None,
        })
        .collect();

    Some(PollData {
        question: question.text.clone(),
        options,
        total_voters: poll.raw_results.total_voters,
        closed: poll.raw.closed,
        multiple_choice: poll.raw.multiple_choice,
        quiz: poll.raw.quiz,
        revoting_disabled: poll.raw.revoting_disabled,
    })
}

/// Self-destructing ("view once" or timed) media, which is never stored.
pub fn is_ephemeral(media: &Media) -> bool {
    match media {
        Media::Photo(photo) => photo.raw.ttl_seconds.is_some(),
        Media::Document(document) => document.raw.ttl_seconds.is_some(),
        Media::Sticker(sticker) => sticker.document.raw.ttl_seconds.is_some(),
        _ => false,
    }
}

/// The profile photo of a peer, in its small variant.
pub fn avatar(peer: PeerRef, photo_id: i64) -> ImageSource {
    ImageSource {
        location: tl::types::InputPeerPhotoFileLocation {
            big: false,
            peer: peer.into(),
            photo_id,
        }
        .into(),
        dc_id: None,
        width: 160,
        height: 160,
        ext: "jpg",
    }
}

/// The still picture of a custom emoji: the emoji itself when it is a plain
/// image, its preview frame when it is animated.
pub fn custom_emoji(document: &tl::types::Document) -> Option<ImageSource> {
    let location = |thumb_size: String| -> tl::enums::InputFileLocation {
        tl::types::InputDocumentFileLocation {
            id: document.id,
            access_hash: document.access_hash,
            file_reference: document.file_reference.clone(),
            thumb_size,
        }
        .into()
    };
    if document.mime_type == "image/webp" {
        return Some(ImageSource {
            location: location(String::new()),
            dc_id: Some(document.dc_id),
            width: 100,
            height: 100,
            ext: "webp",
        });
    }
    let (thumb_size, width, height) = pick_thumb(document.thumbs.as_deref()?)?;
    Some(ImageSource {
        location: location(thumb_size),
        dc_id: Some(document.dc_id),
        width,
        height,
        // Preview frames of emoji are WebP whatever their size type says.
        ext: "webp",
    })
}

/// Downloads `source` to `path`. The file appears under its final name only
/// once complete, so a half-written picture is never served.
pub async fn fetch(client: &Client, source: &ImageSource, path: &Path) -> Result<(), UiError> {
    let mut bytes = Vec::new();
    let mut download = client.iter_download(source);
    while let Some(chunk) = download.next().await? {
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Err(UiError::new("MEDIA_EMPTY", "the picture is not available"));
    }

    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_PART: AtomicU64 = AtomicU64::new(0);
    let part = NEXT_PART.fetch_add(1, Ordering::Relaxed);
    let partial = path.with_extension(format!("{}.{part}.part", std::process::id()));
    // Sealed while a passcode is set (see vault::read_media).
    let result = std::fs::write(&partial, crate::vault::seal_media(bytes))
        .and_then(|()| std::fs::rename(&partial, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result?;
    Ok(())
}

fn photo_image(media: &tl::types::MessageMediaPhoto) -> Option<ImageSource> {
    // Self-destructing photos are not cached to disk.
    if media.ttl_seconds.is_some() {
        return None;
    }
    media.photo.as_ref().and_then(photo_thumbnail)
}

fn photo_thumbnail(photo: &tl::enums::Photo) -> Option<ImageSource> {
    photo_source(photo, pick_thumb)
}

/// The largest size of a message's photo, for the media viewer. `None` for
/// self-destructing photos and non-photo media.
pub fn full_photo(message: &Message) -> Option<ImageSource> {
    let Some(Media::Photo(photo)) = media_of(message) else {
        return None;
    };
    if photo.raw.ttl_seconds.is_some() {
        return None;
    }
    photo_source(photo.raw.photo.as_ref()?, pick_largest)
}

pub(crate) fn photo_source(
    photo: &tl::enums::Photo,
    pick: fn(&[tl::enums::PhotoSize]) -> Option<(String, i32, i32)>,
) -> Option<ImageSource> {
    let tl::enums::Photo::Photo(photo) = photo else {
        return None;
    };
    let (thumb_size, width, height) = pick(&photo.sizes)?;
    Some(ImageSource {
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
    })
}

fn document_info(media: &tl::types::MessageMediaDocument) -> MediaInfo {
    let Some(tl::enums::Document::Document(document)) = &media.document else {
        return MediaInfo::plain("document");
    };

    let mut is_sticker = false;
    let mut is_animation = false;
    let mut is_voice = false;
    let mut is_round = false;
    let mut image_size = None;
    let mut video_size = None;
    let mut file_name = String::new();
    let mut duration = 0;
    let mut waveform = Vec::new();
    let mut track = String::new();
    for attribute in &document.attributes {
        use tl::enums::DocumentAttribute as A;
        match attribute {
            A::Sticker(_) => is_sticker = true,
            A::Animated => is_animation = true,
            A::Audio(audio) => {
                is_voice = audio.voice;
                duration = audio.duration;
                waveform = audio.waveform.clone().unwrap_or_default();
                track = match (audio.performer.as_deref(), audio.title.as_deref()) {
                    (Some(p), Some(t)) if !p.is_empty() && !t.is_empty() => format!("{p} — {t}"),
                    (_, Some(t)) if !t.is_empty() => t.to_owned(),
                    (Some(p), _) if !p.is_empty() => p.to_owned(),
                    _ => String::new(),
                };
            }
            A::Video(video) => {
                is_round = video.round_message;
                duration = video.duration.round() as i32;
                video_size = Some((video.w, video.h));
            }
            A::ImageSize(size) => image_size = Some((size.w, size.h)),
            A::Filename(name) => file_name = name.file_name.clone(),
            _ => {}
        }
    }

    let mime = document.mime_type.as_str();
    let kind = if is_sticker {
        "sticker"
    } else if is_round {
        "round"
    } else if mime == "image/gif" || is_animation && mime.starts_with("video/") {
        "gif"
    } else if mime.starts_with("video/") {
        "video"
    } else if is_voice {
        "voice"
    } else if mime.starts_with("audio/") {
        "audio"
    } else {
        "document"
    };

    let location = |thumb_size: String| -> tl::enums::InputFileLocation {
        tl::types::InputDocumentFileLocation {
            id: document.id,
            access_hash: document.access_hash,
            file_reference: document.file_reference.clone(),
            thumb_size,
        }
        .into()
    };
    let dimensions = document_dimensions(mime, media.ttl_seconds.is_some(), video_size, image_size);
    let image = if media.ttl_seconds.is_some() {
        None
    } else if is_sticker && mime == "image/webp" {
        // A static sticker is itself a small image: show the real thing.
        let (width, height) = image_size.unwrap_or((STICKER_SIDE, STICKER_SIDE));
        Some(ImageSource {
            location: location(String::new()),
            dc_id: Some(document.dc_id),
            width,
            height,
            ext: "webp",
        })
    } else {
        // Videos, animated stickers and files show their preview frame.
        document_thumbnail(document).map(|thumb| with_media_size(thumb, dimensions))
    };

    // Formats the WebView can play. Anything else stays a plain file row.
    let file_ext = match (kind, mime) {
        _ if media.ttl_seconds.is_some() => None,
        ("video" | "gif" | "round", "video/mp4") => Some("mp4"),
        ("gif", "image/gif") => Some("gif"),
        ("video" | "gif", "video/webm") => Some("webm"),
        // Video stickers loop like GIFs; animated (Lottie) ones stay a frame.
        ("sticker", "video/webm") => Some("webm"),
        // Animated (Lottie) stickers: the full `.tgs` becomes fetchable
        // through `message_file` for the egui animation pipeline. No front
        // end plays it inline, and `playable` is kind-gated everywhere, so
        // this only names the download.
        ("sticker", "application/x-tgsticker") => Some("tgs"),
        ("voice" | "audio", "audio/ogg") => Some("ogg"),
        ("audio", "audio/mpeg") => Some("mp3"),
        ("audio", "audio/mp4" | "audio/x-m4a") => Some("m4a"),
        // A picture sent as a file (a screenshot, say): the viewer opens the
        // original, not the small preview.
        ("document", "image/png") => Some("png"),
        ("document", "image/jpeg" | "image/jpg") => Some("jpg"),
        ("document", "image/webp") => Some("webp"),
        _ => None,
    };

    MediaInfo {
        kind,
        file_ext,
        image,
        dimensions,
        file_name,
        file_size: document.size,
        duration,
        waveform,
        track,
    }
}

/// Intrinsic media dimensions are authoritative; a preview thumb's size can
/// differ because of rounding, rotation, or Telegram's square GIF previews.
fn with_media_size(mut thumb: ImageSource, dimensions: Option<(i32, i32)>) -> ImageSource {
    if let Some((w, h)) = dimensions.filter(|(w, h)| *w > 0 && *h > 0) {
        thumb.width = w;
        thumb.height = h;
    }
    thumb
}

fn document_dimensions(
    mime: &str,
    ephemeral: bool,
    video: Option<(i32, i32)>,
    image: Option<(i32, i32)>,
) -> Option<(i32, i32)> {
    if ephemeral {
        return None;
    }
    let valid = |size: Option<(i32, i32)>| size.filter(|(w, h)| *w > 0 && *h > 0);
    valid(video).or_else(|| {
        if mime == "image/gif" {
            valid(image)
        } else {
            None
        }
    })
}

pub(crate) fn document_thumbnail(document: &tl::types::Document) -> Option<ImageSource> {
    let (thumb_size, width, height) = pick_thumb(document.thumbs.as_deref()?)?;
    Some(ImageSource {
        location: tl::types::InputDocumentFileLocation {
            id: document.id,
            access_hash: document.access_hash,
            file_reference: document.file_reference.clone(),
            thumb_size,
        }
        .into(),
        dc_id: Some(document.dc_id),
        width,
        height,
        ext: "jpg",
    })
}

/// Download size in bytes of what [`full_photo`] picks; 0 when unknown.
pub fn full_photo_bytes(message: &Message) -> u64 {
    match media_of(message) {
        Some(Media::Photo(photo)) => match &photo.raw.photo {
            Some(tl::enums::Photo::Photo(photo)) => largest_bytes(&photo.sizes),
            _ => 0,
        },
        _ => 0,
    }
}

fn largest_bytes(sizes: &[tl::enums::PhotoSize]) -> u64 {
    let Some((picked, ..)) = pick_largest(sizes) else { return 0 };
    sizes
        .iter()
        .find_map(|size| match size {
            tl::enums::PhotoSize::Size(s) if s.r#type == picked => Some(s.size),
            tl::enums::PhotoSize::Progressive(s) if s.r#type == picked => s.sizes.iter().max().copied(),
            _ => None,
        })
        .map_or(0, |bytes| bytes.max(0) as u64)
}

/// Picks the largest downloadable size, whatever its dimensions.
pub(crate) fn pick_largest(sizes: &[tl::enums::PhotoSize]) -> Option<(String, i32, i32)> {
    sizes
        .iter()
        .filter_map(|size| match size {
            tl::enums::PhotoSize::Size(s) => Some((s.r#type.clone(), s.w, s.h)),
            tl::enums::PhotoSize::Progressive(s) => Some((s.r#type.clone(), s.w, s.h)),
            _ => None,
        })
        .max_by_key(|size| size.1.max(size.2))
}

/// Picks the largest thumbnail that still fits `MAX_THUMB_SIDE`, or the
/// smallest one when all are bigger. Returns its type and dimensions.
pub(crate) fn pick_thumb(sizes: &[tl::enums::PhotoSize]) -> Option<(String, i32, i32)> {
    let downloadable = sizes.iter().filter_map(|size| match size {
        tl::enums::PhotoSize::Size(s) => Some((s.r#type.clone(), s.w, s.h)),
        tl::enums::PhotoSize::Progressive(s) => Some((s.r#type.clone(), s.w, s.h)),
        _ => None,
    });
    let (mut fitting, mut smallest): (Option<(String, i32, i32)>, Option<(String, i32, i32)>) =
        (None, None);
    for candidate in downloadable {
        let side = candidate.1.max(candidate.2);
        if side <= MAX_THUMB_SIDE && fitting.as_ref().is_none_or(|f| side > f.1.max(f.2)) {
            fitting = Some(candidate.clone());
        }
        if smallest.as_ref().is_none_or(|s| side < s.1.max(s.2)) {
            smallest = Some(candidate);
        }
    }
    fitting.or(smallest)
}

/// Byte counts of the media cache grouped by content type, as shown in the
/// storage settings. `other` covers avatars, custom emoji, picker downloads
/// and anything not matching the markers below, so the types always sum to
/// the size `Telegram::cache_size` reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheUsage {
    pub photos: u64,
    pub videos: u64,
    pub documents: u64,
    pub audio: u64,
    pub stickers: u64,
    pub other: u64,
}

impl CacheUsage {
    pub fn total(self) -> u64 {
        self.photos + self.videos + self.documents + self.audio + self.stickers + self.other
    }
}

/// Walks `cache_dir` (the root passed to [`crate::tg::Telegram::new`]) once,
/// grouping every file by the directory and extension markers the download
/// paths use: `messages/` holds image thumbnails, `files/` holds originals
/// named by their real extension, everything else (avatars, emoji, picker)
/// counts as `other`. Static and video stickers cannot be told apart from
/// photos and videos by name alone, so only `.tgs` files are counted as
/// stickers; in-progress `.part` files are skipped.
pub fn cache_usage(cache_dir: &Path) -> CacheUsage {
    fn walk(dir: &Path, usage: &mut CacheUsage) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let path = entry.path();
            if meta.is_dir() {
                walk(&path, usage);
                continue;
            }
            let extension = path
                .extension()
                .and_then(|extension| extension.to_str())
                .map(str::to_ascii_lowercase);
            if extension.as_deref() == Some("part") {
                // An interrupted download still being written.
                continue;
            }
            let bytes = meta.len();
            match dir.file_name().and_then(|name| name.to_str()) {
                // Message pictures are always image thumbnails (jpg/webp).
                Some("messages") => usage.photos += bytes,
                Some("files") => match extension.as_deref() {
                    Some("tgs") | Some("lottie") => usage.stickers += bytes,
                    Some(
                        "mp4" | "webm" | "mov" | "mkv" | "avi" | "m4v" | "3gp",
                    ) => usage.videos += bytes,
                    Some("mp3" | "ogg" | "oga" | "m4a" | "wav" | "opus" | "flac") => {
                        usage.audio += bytes
                    }
                    Some("jpg" | "jpeg" | "png" | "webp" | "heic" | "gif") => {
                        usage.photos += bytes
                    }
                    _ => usage.documents += bytes,
                },
                _ => usage.other += bytes,
            }
        }
    }
    let mut usage = CacheUsage::default();
    walk(cache_dir, &mut usage);
    usage
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_attribute_size_overrides_thumb() {
        let thumb = || ImageSource {
            location: tl::types::InputDocumentFileLocation {
                id: 1,
                access_hash: 2,
                file_reference: Vec::new(),
                thumb_size: "m".into(),
            }
            .into(),
            dc_id: None,
            width: 320,
            height: 180,
            ext: "jpg",
        };
        let t = with_media_size(thumb(), Some((720, 1280)));
        assert_eq!((t.width, t.height), (720, 1280));
        for none in [None, Some((0, 1280)), Some((720, 0))] {
            let t = with_media_size(thumb(), none);
            assert_eq!((t.width, t.height), (320, 180));
        }
    }

    #[test]
    fn gif_canvas_size_is_kept_without_a_thumbnail() {
        assert_eq!(
            document_dimensions("image/gif", false, None, Some((640, 360))),
            Some((640, 360))
        );
        assert_eq!(
            document_dimensions("video/mp4", false, Some((720, 1280)), Some((640, 360))),
            Some((720, 1280))
        );
        assert_eq!(
            document_dimensions("image/gif", true, None, Some((640, 360))),
            None,
            "ephemeral media must not expose dimensions that make a preview render"
        );
        assert_eq!(document_dimensions("image/gif", false, None, Some((0, 360))), None);
    }

    fn size(kind: &str, w: i32, h: i32) -> tl::enums::PhotoSize {
        tl::types::PhotoSize {
            r#type: kind.to_owned(),
            w,
            h,
            size: w * h / 10,
        }
        .into()
    }

    #[test]
    fn picks_the_largest_thumbnail_that_fits() {
        let stripped: tl::enums::PhotoSize = tl::types::PhotoStrippedSize {
            r#type: "i".to_owned(),
            bytes: vec![1, 2, 3],
        }
        .into();
        let sizes = [
            stripped.clone(),
            size("m", 320, 240),
            size("x", 800, 600),
            size("y", 1280, 960),
        ];
        assert_eq!(pick_thumb(&sizes), Some(("x".to_owned(), 800, 600)));

        // Nothing fits: take the smallest rather than the multi-megabyte one.
        let big = [size("y", 1280, 960), size("w", 2560, 1920)];
        assert_eq!(pick_thumb(&big), Some(("y".to_owned(), 1280, 960)));

        // Inline-only previews cannot be requested from the server.
        assert_eq!(pick_thumb(&[stripped.clone()]), None);

        // The viewer wants the biggest one.
        let sizes = [stripped, size("x", 800, 600), size("w", 2560, 1920), size("y", 1280, 960)];
        assert_eq!(pick_largest(&sizes), Some(("w".to_owned(), 2560, 1920)));
        assert_eq!(largest_bytes(&sizes), 2560 * 1920 / 10);
    }

    #[test]
    fn groups_cache_files_by_type_markers() {
        let root = std::env::temp_dir().join(format!("rustgram-cache-usage-{}", std::process::id()));
        for (dir, name) in [
            ("messages", "77_1.jpg"),
            ("messages", "77_2.webp"),
            ("files", "77_3.mp4"),
            ("files", "77_4.tgs"),
            ("files", "77_5.wav"),
            ("files", "77_6.pdf"),
            ("files", "77_7.jpg.part"),
            ("avatars", "77_8.jpg"),
        ] {
            let dir = root.join(dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(name), [0u8; 10]).unwrap();
        }

        let usage = cache_usage(&root);
        assert_eq!(usage.photos, 20);
        assert_eq!(usage.videos, 10);
        assert_eq!(usage.stickers, 10);
        assert_eq!(usage.audio, 10);
        assert_eq!(usage.documents, 10);
        assert_eq!(usage.other, 10);
        assert_eq!(usage.total(), 70);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

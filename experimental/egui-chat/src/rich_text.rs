use std::sync::{OnceLock, RwLock};

use chrono::{DateTime, Datelike, Local, NaiveDate};
use eframe::egui::{
    Color32, Context, FontId, Stroke, TextFormat, text::LayoutJob,
};
use rustgram_core::chats::Folder;
use rustgram_core::store::chats::{DialogRow, Entity, Presence, entity_byte_range};

use crate::appearance::{self, strong};
use crate::theme::{DEFAULT_THEME, Palette};

#[derive(Clone, Debug)]
pub struct LinkSpan {
    pub url: String,
    pub start: usize,
    pub end: usize,
}

/// A custom-emoji entity surfaced to the renderer: the document to animate
/// and the byte range its alt glyph occupies in the laid-out job (the same
/// coordinates as [`LinkSpan`]). The glyph is the fallback until a frame of
/// the document exists.
#[derive(Clone, Copy, Debug)]
pub struct EmojiSpan {
    pub document_id: i64,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Copy, Debug)]
struct FormatLocale {
    english: bool,
    twelve_hour_clock: bool,
    month_first: bool,
    decimal_comma: bool,
}

impl FormatLocale {
    fn portuguese() -> Self {
        Self {
            english: false,
            twelve_hour_clock: false,
            month_first: false,
            decimal_comma: true,
        }
    }

    fn from_tag(tag: &str) -> Self {
        let normalized = tag
            .split(['.', '@'])
            .next()
            .unwrap_or_default()
            .replace('_', "-");
        let mut parts = normalized.split('-');
        let language = parts.next().unwrap_or_default().to_ascii_lowercase();
        let region = parts
            .find(|part| part.len() == 2 && part.chars().all(char::is_alphabetic))
            .map(str::to_ascii_uppercase);
        let english = language == "en";
        let locale_uses_twelve_hour_clock = english
            && region.as_deref().is_some_and(|region| {
                matches!(region, "US" | "CA" | "AU" | "NZ" | "PH" | "IN")
            });
        Self {
            english,
            twelve_hour_clock: locale_uses_twelve_hour_clock,
            month_first: locale_uses_twelve_hour_clock,
            decimal_comma: !english,
        }
    }
}

static FORMAT_LOCALE: OnceLock<RwLock<FormatLocale>> = OnceLock::new();

/// Sets the optional UI locale. An empty setting follows the system locale.
pub fn set_language(language: &str) {
    let locale = format_locale_for_setting(language);
    if let Ok(mut current) = FORMAT_LOCALE
        .get_or_init(|| RwLock::new(locale))
        .write()
    {
        *current = locale;
    }
}

fn format_locale_for_setting(language: &str) -> FormatLocale {
    if language.is_empty() {
        FormatLocale::from_tag(&system_language())
    } else {
        FormatLocale::from_tag(language)
    }
}

pub fn system_language() -> String {
    ["LC_ALL", "LC_TIME", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|key| std::env::var(key).ok().filter(|value| !value.trim().is_empty()))
        .or_else(sys_locale::get_locale)
        .unwrap_or_else(|| "pt-BR".to_owned())
}

pub fn language_is_english(setting: &str) -> bool {
    if setting.is_empty() {
        format_locale().english
    } else {
        setting.eq_ignore_ascii_case("en") || setting.to_ascii_lowercase().starts_with("en-")
    }
}

fn format_locale() -> FormatLocale {
    let locale = FORMAT_LOCALE.get_or_init(|| {
        RwLock::new(FormatLocale::from_tag(&system_language()))
    });
    locale.read().map_or_else(|_| FormatLocale::portuguese(), |value| *value)
}

fn translated_or_fallback(source: &str, portuguese: &str) -> String {
    let translated = rustgram_core::i18n::tr(source);
    if translated != source {
        translated
    } else if format_locale().english {
        source.to_owned()
    } else {
        portuguese.to_owned()
    }
}

fn format_clock(date: DateTime<Local>) -> String {
    clock_for_locale(date, format_locale())
}

fn clock_for_locale(date: DateTime<Local>, locale: FormatLocale) -> String {
    if locale.twelve_hour_clock {
        date.format("%-I:%M %p").to_string()
    } else {
        date.format("%H:%M").to_string()
    }
}

pub fn build_message_job(
    text: &str,
    entities: &[Entity],
    outgoing: bool,
    revealed_spoiler: bool,
    max_width: f32,
    colors: Palette,
) -> (LayoutJob, Vec<LinkSpan>, Vec<EmojiSpan>, bool) {
    build_message_job_with_fonts(
        text,
        entities,
        outgoing,
        revealed_spoiler,
        max_width,
        colors,
        FontId::proportional(DEFAULT_THEME.typography.message),
        strong(DEFAULT_THEME.typography.message),
        FontId::monospace(DEFAULT_THEME.typography.monospace),
    )
}

pub fn build_message_job_with_theme(
    ctx: &Context,
    text: &str,
    entities: &[Entity],
    outgoing: bool,
    revealed_spoiler: bool,
    max_width: f32,
    colors: Palette,
    message_scale: f32,
) -> (LayoutJob, Vec<LinkSpan>, Vec<EmojiSpan>, bool) {
    let (message, strong_message, monospace) = message_fonts(ctx, message_scale);
    build_message_job_with_fonts(
        text,
        entities,
        outgoing,
        revealed_spoiler,
        max_width,
        colors,
        message,
        strong_message,
        monospace,
    )
}

/// The composer's text: formatted, but character by character what was typed,
/// since the editor maps its cursor onto this layout.
pub fn build_composer_job(
    ctx: &Context,
    text: &str,
    entities: &[Entity],
    max_width: f32,
    colors: Palette,
) -> LayoutJob {
    let (message, strong_message, monospace) = message_fonts(ctx, 1.0);
    build(text, entities, true, true, max_width, colors, message, strong_message, monospace, true).0
}

fn message_fonts(ctx: &Context, message_scale: f32) -> (FontId, FontId, FontId) {
    let mut message = appearance::themed_font(ctx, appearance::STYLE_MESSAGE);
    let mut strong_message = appearance::themed_font(ctx, appearance::STYLE_MESSAGE_STRONG);
    let mut monospace = appearance::themed_font(ctx, appearance::STYLE_MONOSPACE);
    message.size *= message_scale;
    strong_message.size *= message_scale;
    monospace.size *= message_scale;
    (message, strong_message, monospace)
}

pub fn is_emoji_only(text: &str) -> bool {
    use unicode_segmentation::UnicodeSegmentation;

    let mut has_emoji = false;
    for grapheme in text.graphemes(true) {
        if grapheme.chars().all(char::is_whitespace) {
            continue;
        }

        let mut chars = grapheme.chars();
        if grapheme.contains('\u{20e3}') {
            let keycap_base = chars.next().is_some_and(|ch| matches!(ch, '#' | '*' | '0'..='9'));
            if !keycap_base || chars.any(|ch| !matches!(ch, '\u{fe0f}' | '\u{20e3}')) {
                return false;
            }
            has_emoji = true;
            continue;
        }

        for ch in grapheme.chars() {
            if is_emoji_continuation(ch) {
                continue;
            }
            if is_emoji_base(ch) {
                has_emoji = true;
                continue;
            }
            return false;
        }
    }
    has_emoji
}

fn is_emoji_continuation(ch: char) -> bool {
    matches!(
        ch as u32,
        0x200d | 0x20e3 | 0xfe0e..=0xfe0f | 0x1f3fb..=0x1f3ff | 0xe0020..=0xe007f
    )
}

fn is_emoji_base(ch: char) -> bool {
    matches!(
        ch as u32,
        0x00a9
            | 0x00ae
            | 0x203c
            | 0x2049
            | 0x2122
            | 0x2139
            | 0x2194..=0x21ff
            | 0x2300..=0x23ff
            | 0x2460..=0x24ff
            | 0x25a0..=0x27ff
            | 0x2934..=0x2935
            | 0x2b00..=0x2bff
            | 0x3030
            | 0x303d
            | 0x3297
            | 0x3299
            | 0x1f000..=0x1faff
    )
}

/// Byte range of a marked run, with the entity kind.
struct Span<'a> {
    start: usize,
    end: usize,
    kind: &'a str,
    target: Option<&'a str>,
}

const LINK_KINDS: [&str; 7] =
    ["url", "textUrl", "mention", "mentionName", "email", "phone", "command"];
const BLOCK_KINDS: [&str; 2] = ["pre", "quote"];

/// Entity ranges in message bytes, plus the runs derived from the text itself:
/// ``` fences become "pre" blocks and their markers "fence" runs that are not drawn.
fn resolve_spans<'a>(text: &'a str, entities: &'a [Entity]) -> Vec<Span<'a>> {
    let mut spans: Vec<Span<'a>> = entities
        .iter()
        .filter_map(|e| {
            entity_byte_range(text, e.offset, e.length).map(|(start, end)| Span {
                start,
                end,
                kind: e.kind.as_str(),
                target: e.target.as_deref(),
            })
        })
        .collect();
    if spans.iter().any(|span| span.kind == "pre") {
        return spans;
    }
    let mut rest = text;
    let mut base = 0;
    while let Some(open) = rest.find("```") {
        let body = open + 3;
        let Some(close) = rest[body..].find("```") else { break };
        let code_start = body + rest[body..].find('\n').filter(|n| *n < close).map_or(0, |n| n + 1);
        let code_end = body + close;
        let at = |from: usize| base + from;
        spans.push(Span { start: at(open), end: at(code_start), kind: "fence", target: None });
        spans.push(Span {
            start: at(code_start),
            end: at(code_end),
            kind: "pre",
            target: Some(rest[body..code_start].trim()).filter(|language| !language.is_empty()),
        });
        spans.push(Span { start: at(code_end), end: at(code_end + 3), kind: "fence", target: None });
        base += code_end + 3;
        rest = &rest[code_end + 3..];
    }
    spans
}

/// Ranges of `spoiler`, `pre` and `quote` runs in the bytes of the job
/// `build_message_job` lays out, which pads blocks with added spaces and line breaks.
pub fn marked_spans(
    text: &str,
    entities: &[Entity],
    outgoing: bool,
    max_width: f32,
    colors: Palette,
) -> Vec<(usize, usize, &'static str)> {
    let (_, _, _, _, marks) = build(
        text,
        entities,
        outgoing,
        true,
        max_width,
        colors,
        FontId::proportional(DEFAULT_THEME.typography.message),
        strong(DEFAULT_THEME.typography.message),
        FontId::monospace(DEFAULT_THEME.typography.monospace),
        false,
    );
    marks
}

fn build_message_job_with_fonts(
    text: &str,
    entities: &[Entity],
    outgoing: bool,
    revealed_spoiler: bool,
    max_width: f32,
    colors: Palette,
    message_font: FontId,
    bold_message_font: FontId,
    monospace_font: FontId,
) -> (LayoutJob, Vec<LinkSpan>, Vec<EmojiSpan>, bool) {
    let (job, links, emojis, has_spoiler, _) = build(
        text,
        entities,
        outgoing,
        revealed_spoiler,
        max_width,
        colors,
        message_font,
        bold_message_font,
        monospace_font,
        false,
    );
    (job, links, emojis, has_spoiler)
}

#[allow(clippy::too_many_arguments)]
fn build(
    text: &str,
    entities: &[Entity],
    outgoing: bool,
    revealed_spoiler: bool,
    max_width: f32,
    colors: Palette,
    message_font: FontId,
    bold_message_font: FontId,
    monospace_font: FontId,
    exact: bool,
) -> (LayoutJob, Vec<LinkSpan>, Vec<EmojiSpan>, bool, Vec<(usize, usize, &'static str)>) {
    let fg = if outgoing { colors.history_text_out_fg } else { colors.window_fg };
    let link_fg = if outgoing { colors.history_link_out_fg } else { colors.history_link_in_fg };
    let mention_fg = if outgoing {
        colors.msg_out_reply_bar_color
    } else {
        colors.msg_in_reply_bar_color
    };
    let mono_fg = if outgoing { colors.msg_out_mono_fg } else { colors.msg_in_mono_fg };
    let code_bg = if outgoing { colors.code_out_bg } else { colors.code_in_bg };
    let code_surface = (if outgoing { colors.msg_out_bg } else { colors.msg_in_bg }).blend(code_bg);
    let spoiler_bg = if outgoing { colors.spoiler_out_bg } else { colors.spoiler_in_bg };

    let mut job = LayoutJob::default();
    job.wrap.max_width = max_width.max(16.0);
    let mut links = Vec::new();

    let mut spans = resolve_spans(text, entities);
    let has_spoiler = spans.iter().any(|s| s.kind == "spoiler");

    if spans.is_empty() {
        job.append(
            text,
            0.0,
            TextFormat {
                font_id: message_font,
                color: fg,
                ..Default::default()
            },
        );
        return (job, links, Vec::new(), false, Vec::new());
    }

    let mut cuts = vec![0usize, text.len()];
    for span in &spans {
        cuts.push(span.start);
        cuts.push(span.end);
        if let Some(url) = entity_url(text, span) {
            links.push(LinkSpan { url, start: span.start, end: span.end });
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    spans.sort_unstable_by_key(|s| (s.start, s.end));

    // (message byte, net bytes added there). Marks and links in the original text shift by these.
    let mut inserted: Vec<(usize, isize)> = Vec::new();
    // Language names over the code blocks, in the bytes of the job.
    let mut labels = Vec::new();
    for pair in cuts.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start >= end || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            continue;
        }
        let slice = &text[start..end];
        let covering = spans.iter().filter(|s| s.start <= start && s.end >= end).collect::<Vec<_>>();
        let fence = covering.iter().any(|s| s.kind == "fence");
        if fence && !exact {
            // Fence markers are dropped, which shifts everything after them.
            shift(&mut inserted, start, -((end - start) as isize));
            continue;
        }
        let mut bold = false;
        let mut italic = false;
        let mut underline = false;
        let mut strike = false;
        let mut mono = fence;
        let mut spoiler = false;
        let mut is_link = false;
        let mut is_mention = false;
        let mut background = Color32::TRANSPARENT;

        for span in &covering {
            match span.kind {
                "bold" => bold = true,
                "italic" => italic = true,
                "underline" => underline = true,
                "strike" => strike = true,
                "code" | "pre" | "bankCardNumber" => mono = true,
                "spoiler" => spoiler = true,
                "mention" | "mentionName" | "hashtag" => {
                    is_link = LINK_KINDS.contains(&span.kind);
                    is_mention = true;
                }
                kind if LINK_KINDS.contains(&kind) => is_link = true,
                _ => {}
            }
        }
        if mono && background == Color32::TRANSPARENT {
            background = code_bg;
        }
        // A `pre` block paints its own background around every line (see `Bubble::paint`).
        if !exact && covering.iter().any(|s| s.kind == "pre") {
            background = Color32::TRANSPARENT;
        }

        let font_id = if mono {
            monospace_font.clone()
        } else if bold {
            bold_message_font.clone()
        } else {
            message_font.clone()
        };

        let text_color = if is_mention {
            mention_fg
        } else if is_link {
            link_fg
        } else if mono {
            mono_fg
        } else {
            fg
        };
        let mut fmt = TextFormat {
            font_id,
            color: text_color,
            // egui applies a synthetic glyph slant, so the bundled regular and semibold
            // faces cover italic entities without a separate italic font asset.
            italics: italic,
            underline: if underline { Stroke::new(1.0, text_color) } else { Stroke::NONE },
            strikethrough: if strike { Stroke::new(1.0, fg) } else { Stroke::NONE },
            background,
            ..Default::default()
        };

        if spoiler && !revealed_spoiler {
            fmt.color = spoiler_bg;
            fmt.background = spoiler_bg;
            fmt.underline = Stroke::NONE;
        }

        let language = covering.iter().find(|s| s.kind == "pre").and_then(|s| s.target);
        // Code of a known language is drawn in several colours.
        let append = |job: &mut LayoutJob, fmt: &TextFormat| {
            let Some(language) = language.filter(|_| !spoiler || revealed_spoiler) else {
                job.append(slice, 0.0, fmt.clone());
                return;
            };
            let dark = fg.intensity() > 0.5;
            for (piece, token) in crate::syntax::highlight(slice, language) {
                let mut fmt = fmt.clone();
                if let Some(color) = token.color(dark) {
                    fmt.color = crate::theme::ensure_contrast(color, code_surface, 4.5);
                }
                job.append(piece, 0.0, fmt);
            }
        };

        let block = covering
            .iter()
            .find(|s| !exact && BLOCK_KINDS.contains(&s.kind))
            .map(|s| (s.start == start, s.end == end, s.kind == "pre", s.target));
        if let Some((opens, closes, code, language)) = block {
            // A block starts and ends on its own line. A quote gets a one-space padding on
            // each side, code a first line for its language and the copy button.
            if opens && !job.text.is_empty() && !job.text.ends_with('\n') {
                push(&mut job, &mut inserted, start, "\n", fmt.clone());
            }
            if opens && code {
                let unnamed = if format_locale().english { "code" } else { "código" };
                let language = language.unwrap_or(unnamed);
                let mut label = fmt.clone();
                label.font_id.size *= 0.85;
                label.color = label.color.gamma_multiply(0.7);
                let at = job.text.len();
                push(&mut job, &mut inserted, start, &format!("{language}\n"), label);
                labels.push((at, job.text.len() - 1, "language"));
            }
            if opens && !code && !slice.starts_with('\n') {
                push(&mut job, &mut inserted, start, " ", fmt.clone());
            }
            append(&mut job, &fmt);
            if closes {
                if !code && !slice.ends_with('\n') {
                    push(&mut job, &mut inserted, end, " ", fmt);
                }
                if end < text.len() && !job.text.ends_with('\n') && !text[end..].starts_with('\n') {
                    push(&mut job, &mut inserted, end, "\n", message_fmt(message_font.clone(), fg));
                }
            }
        } else {
            append(&mut job, &fmt);
        }
    }

    let mapped = |pos: usize, at_end: bool| {
        (pos as isize + inserted
            .iter()
            .filter(|(at, _)| *at < pos || (*at == pos && !at_end))
            .map(|(_, n)| *n)
            .sum::<isize>()) as usize
    };
    for link in &mut links {
        link.start = mapped(link.start, false);
        link.end = mapped(link.end, true);
    }
    let emojis = spans
        .iter()
        .filter(|s| s.kind == "customEmoji")
        .filter_map(|s| {
            let document_id = s.target.as_deref()?.parse().ok()?;
            Some(EmojiSpan {
                document_id,
                start: mapped(s.start, false),
                end: mapped(s.end, true),
            })
        })
        .collect::<Vec<_>>();
    let marks = spans
        .iter()
        .filter(|s| matches!(s.kind, "spoiler" | "pre" | "quote"))
        .map(|s| {
            let kind = match s.kind {
                "spoiler" => "spoiler",
                "quote" => "quote",
                _ => "pre",
            };
            (mapped(s.start, false), mapped(s.end, true), kind)
        })
        .chain(labels)
        .collect::<Vec<_>>();

    (job, links, emojis, has_spoiler, marks)
}

fn push(job: &mut LayoutJob, inserted: &mut Vec<(usize, isize)>, at: usize, piece: &str, fmt: TextFormat) {
    if !piece.is_empty() {
        job.append(piece, 0.0, fmt);
        shift(inserted, at, piece.len() as isize);
    }
}

/// Notes `delta` bytes added (or removed, when negative) before message byte `at`.
fn shift(inserted: &mut Vec<(usize, isize)>, at: usize, delta: isize) {
    match inserted.last_mut() {
        Some(last) if last.0 == at => last.1 += delta,
        _ => inserted.push((at, delta)),
    }
}

fn message_fmt(font_id: FontId, color: Color32) -> TextFormat {
    TextFormat { font_id, color, ..Default::default() }
}

/// URL prefix of a mentionName link, handled in-app (see `mention_user_id`).
pub const MENTION_NAME_SCHEME: &str = "tg://user?id=";

/// URL prefix of a bot command link; a click sends the command to the chat.
pub const COMMAND_SCHEME: &str = "oxi-command:";

pub fn mention_user_id(url: &str) -> Option<i64> {
    url.strip_prefix(MENTION_NAME_SCHEME)?.parse().ok()
}

fn entity_url(text: &str, span: &Span<'_>) -> Option<String> {
    let slice = text.get(span.start..span.end)?;
    match span.kind {
        "textUrl" => span
            .target
            .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
            .map(str::to_owned),
        "url" => Some(if slice.starts_with("https://") || slice.starts_with("http://") {
            slice.to_owned()
        } else {
            format!("https://{slice}")
        }),
        "mention" => Some(format!("https://t.me/{}", slice.trim_start_matches('@'))),
        "command" => Some(format!("{COMMAND_SCHEME}{slice}")),
        // The target is the user's dialog ID; the history opens that chat.
        "mentionName" => span.target.map(|id| format!("{MENTION_NAME_SCHEME}{id}")),
        _ => None,
    }
}

pub fn format_presence(presence: &Presence) -> (String, bool) {
    format_presence_at(presence, chrono::Utc::now().timestamp())
}

/// The presence label, or an estimate from `activity` (Unix time, 0 when
/// unknown) for someone who hides their last seen time.
pub fn format_presence_or_activity(presence: &Presence, activity: i64) -> String {
    format_presence_or_activity_at(presence, activity, chrono::Utc::now().timestamp())
}

fn format_presence_or_activity_at(presence: &Presence, activity: i64, now: i64) -> String {
    const DAY: i64 = 24 * 3600;
    // Telegram's own vague label wins over activity older than what it says.
    let newest_known = match presence.kind {
        "recently" => 3 * DAY,
        "week" => 7 * DAY,
        "month" => 30 * DAY,
        "hidden" => i64::MAX,
        _ => 0,
    };
    if activity <= 0 || now.saturating_sub(activity) >= newest_known {
        return format_presence_at(presence, now).0;
    }
    let seen = format_presence_at(&Presence { kind: "offline", at: activity }, now).0;
    format!("≈ {}", seen.replacen("visto", "ativo", 1))
}

fn format_presence_at(presence: &Presence, now: i64) -> (String, bool) {
    match presence.kind {
        "online" if presence.at == 0 || presence.at > now => ("online".to_owned(), true),
        "online" | "offline" if presence.at > 0 => {
            let delta = now.saturating_sub(presence.at);
            let label = if delta < 60 {
                "visto agora há pouco".to_owned()
            } else if delta < 3600 {
                let minutes = delta / 60;
                format!("visto há {minutes} {}", if minutes == 1 { "minuto" } else { "minutos" })
            } else if delta < 12 * 3600 {
                // tdesktop OnlineText: whole hours below 12 h, then the clock.
                let hours = delta / 3600;
                format!("visto há {hours} {}", if hours == 1 { "hora" } else { "horas" })
            } else {
                let Some(date) = chrono::DateTime::from_timestamp(presence.at, 0).map(|d| d.with_timezone(&Local))
                else {
                    return (String::new(), false);
                };
                let days = (chrono::DateTime::from_timestamp(now, 0).map_or(date, |n| n.with_timezone(&Local))
                    .date_naive()
                    - date.date_naive())
                .num_days();
                match days {
                    0 => format!("visto por último hoje às {}", format_clock(date)),
                    1 => format!("visto por último ontem às {}", format_clock(date)),
                    _ => format!("visto por último em {}", date.format("%d/%m/%Y")),
                }
            };
            (label, false)
        }
        "recently" => ("visto recentemente".to_owned(), false),
        "week" => ("visto na última semana".to_owned(), false),
        "month" => ("visto no último mês".to_owned(), false),
        _ => (String::new(), false),
    }
}

pub fn format_day_pill(date: NaiveDate) -> String {
    day_pill_for_locale(date, format_locale())
}

fn day_pill_for_locale(date: NaiveDate, locale: FormatLocale) -> String {
    let today = Local::now().date_naive();
    if date == today {
        return translated_or_fallback("Today", "Hoje");
    }
    if today.pred_opt() == Some(date) {
        return translated_or_fallback("Yesterday", "Ontem");
    }
    const ENGLISH_MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August",
        "September", "October", "November", "December",
    ];
    const PORTUGUESE_MONTHS: [&str; 12] = [
        "janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto",
        "setembro", "outubro", "novembro", "dezembro",
    ];
    let month_index = (date.month() as usize).saturating_sub(1).min(11);
    let english_month = ENGLISH_MONTHS[month_index];
    let portuguese_month = PORTUGUESE_MONTHS[month_index];
    let year = (date.year() != today.year()).then_some(date.year());
    let source = if year.is_some() {
        format!("{english_month} {{}}, {{}}")
    } else {
        format!("{english_month} {{}}")
    };
    let translated = rustgram_core::i18n::tr(&source);
    if translated != source {
        let mut formatted = translated.replacen("{}", &date.day().to_string(), 1);
        if let Some(year) = year {
            formatted = formatted.replacen("{}", &year.to_string(), 1);
        }
        return formatted;
    }
    if locale.english {
        return match year {
            Some(year) => format!("{english_month} {}, {year}", date.day()),
            None => format!("{english_month} {}", date.day()),
        };
    }
    if let Some(year) = year {
        format!("{} de {portuguese_month} de {year}", date.day())
    } else {
        format!("{} de {portuguese_month}", date.day())
    }
}

fn format_short_date(date: DateTime<Local>) -> String {
    if format_locale().month_first {
        date.format("%-m/%-d").to_string()
    } else {
        date.format("%d/%m").to_string()
    }
}

pub fn format_time(unix: i64) -> String {
    chrono::DateTime::from_timestamp(unix, 0)
        .map(|date| format_clock(date.with_timezone(&Local)))
        .unwrap_or_default()
}

pub fn format_dialog_date(unix: i64) -> String {
    let Some(date) = chrono::DateTime::from_timestamp(unix, 0) else {
        return String::new();
    };
    if unix <= 0 {
        return String::new();
    }
    dialog_date_at(date.with_timezone(&Local), Local::now(), format_locale())
}

/// tdesktop's `FormatDialogsDate`: today or the last 20 hours → clock,
/// under 7 days → weekday, otherwise the locale's short numeric date.
fn dialog_date_at(date: DateTime<Local>, now: DateTime<Local>, locale: FormatLocale) -> String {
    const EN_DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const PT_DAYS: [&str; 7] = ["seg", "ter", "qua", "qui", "sex", "sáb", "dom"];
    let (day, today) = (date.date_naive(), now.date_naive());
    if day == today || (now - date).num_seconds().abs() < 20 * 3600 {
        return date.format(if locale.twelve_hour_clock { "%-I:%M %p" } else { "%H:%M" }).to_string();
    }
    let days = if locale.english { EN_DAYS } else { PT_DAYS };
    if (today - day).num_days().abs() < 7 {
        days[day.weekday().num_days_from_monday() as usize].to_owned()
    } else if locale.month_first {
        date.format("%-m/%-d/%y").to_string()
    } else {
        date.format("%d/%m/%Y").to_string()
    }
}

pub fn format_compact_count(count: i32) -> String {
    if count >= 1_000_000 {
        format!("{}M", compact_decimal(count as f64 / 1_000_000.0))
    } else if count >= 10_000 {
        format!("{}K", count / 1_000)
    } else if count >= 1_000 {
        format!("{}K", compact_decimal(count as f64 / 1_000.0))
    } else {
        count.to_string()
    }
}

fn compact_decimal(value: f64) -> String {
    let formatted = format!("{value:.1}");
    if format_locale().decimal_comma {
        formatted.replace('.', ",")
    } else {
        formatted
    }
}

/// tdesktop `formatSizeText`: one truncated decimal for KB and MB.
pub fn format_file_size(bytes: i64) -> String {
    let bytes = bytes.max(0);
    if bytes >= 1024 * 1024 {
        let tenths = bytes * 10 / (1024 * 1024);
        format!("{}.{} MB", tenths / 10, tenths % 10)
    } else if bytes >= 1024 {
        let tenths = bytes * 10 / 1024;
        format!("{}.{} KB", tenths / 10, tenths % 10)
    } else {
        format!("{bytes} B")
    }
}

pub fn folder_matches(dialog: &DialogRow, folder: &Folder) -> bool {
    if folder.exclude.contains(&dialog.id) {
        return false;
    }
    if folder.include.contains(&dialog.id) {
        return true;
    }
    if folder.exclude_archived && dialog.archived {
        return false;
    }
    if folder.exclude_muted && dialog.muted {
        return false;
    }
    if folder.exclude_read && dialog.unread == 0 {
        return false;
    }
    match dialog.kind.as_str() {
        "user" if dialog.bot => folder.bots,
        "user" if dialog.contact => folder.contacts,
        "user" => folder.non_contacts,
        "group" | "supergroup" => folder.groups,
        "channel" => folder.channels,
        _ => false,
    }
}

pub fn media_kind_label(kind: &str) -> Option<&'static str> {
    match kind {
        "photo" => Some("Foto"),
        "video" => Some("Vídeo"),
        "gif" => Some("GIF"),
        "sticker" => Some("Sticker"),
        "voice" => Some("Mensagem de voz"),
        "audio" => Some("Áudio"),
        "document" => Some("Arquivo"),
        "poll" => Some("Enquete"),
        "contact" => Some("Contato"),
        "location" => Some("Localização"),
        _ => None,
    }
}

/// Chat-list label of an album (Web A: "2 fotos", "2 vídeos", else "Álbum").
pub fn album_label(kinds: &[&str]) -> String {
    let n = kinds.len();
    match kinds.first() {
        Some(&"photo") if kinds.iter().all(|k| *k == "photo") => format!("{n} fotos"),
        Some(&"video") if kinds.iter().all(|k| *k == "video") => format!("{n} vídeos"),
        _ => "Álbum".to_owned(),
    }
}

/// Archived chats with something unread, manual "unread" marks included
/// (core reports those as a count of one). Web A's archive badge.
pub fn archived_unread_count(dialogs: &[rustgram_core::store::chats::DialogRow]) -> usize {
    dialogs.iter().filter(|row| row.archived && row.unread > 0).count()
}

/// Archive badge: the server's whole-folder count wins over the local one,
/// which only sees the dialogs loaded so far.
pub fn archived_badge_count(server: Option<i32>, local: usize) -> usize {
    server.map_or(local, |n| n.max(0) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::text::FontFamily;

    #[test]
    fn archived_badge_prefers_server() {
        assert_eq!(archived_badge_count(Some(23), 20), 23);
        assert_eq!(archived_badge_count(Some(0), 3), 0);
        assert_eq!(archived_badge_count(None, 20), 20);
        assert_eq!(archived_badge_count(Some(-1), 4), 0);
    }

    #[test]
    fn album_labels() {
        assert_eq!(album_label(&["photo", "photo"]), "2 fotos");
        assert_eq!(album_label(&["video", "video", "video"]), "3 vídeos");
        assert_eq!(album_label(&["photo", "video"]), "Álbum");
    }

    #[test]
    fn emoji_only_recognizes_keycap_sequences() {
        for emoji in ["1️⃣", "#️⃣", "*️⃣"] {
            assert!(is_emoji_only(emoji), "{emoji}");
        }
        assert!(!is_emoji_only("1#"));
        assert!(!is_emoji_only("12 1️⃣"));
        assert!(!is_emoji_only("1️⃣2"));
    }

    use crate::theme::DEFAULT_THEME;

    #[test]
    fn dialog_date_follows_tdesktop_rule() {
        use chrono::TimeZone;
        let at = |y, m, d, h| Local.with_ymd_and_hms(y, m, d, h, 52, 0).unwrap();
        let now = at(2026, 12, 9, 12); // Wednesday
        let pt = FormatLocale::portuguese();
        let en = FormatLocale::from_tag("en_US.UTF-8");
        assert_eq!(dialog_date_at(at(2026, 12, 9, 8), now, pt), "08:52");
        assert_eq!(dialog_date_at(at(2026, 12, 9, 8), now, en), "8:52 AM");
        assert_eq!(dialog_date_at(at(2026, 12, 7, 8), now, pt), "seg");
        assert_eq!(dialog_date_at(at(2026, 12, 7, 8), now, en), "Mon");
        // Yesterday evening is still within tdesktop's 20-hour window.
        assert_eq!(dialog_date_at(at(2026, 12, 8, 19), now, en), "7:52 PM");
        assert_eq!(dialog_date_at(at(2026, 12, 8, 8), now, pt), "ter");
        assert_eq!(dialog_date_at(at(2026, 12, 2, 8), now, pt), "02/12/2026");
        assert_eq!(dialog_date_at(at(2026, 12, 2, 8), now, en), "12/2/26");
        assert_eq!(dialog_date_at(at(2025, 12, 2, 8), now, pt), "02/12/2025");
        assert_eq!(dialog_date_at(at(2025, 12, 2, 8), now, en), "12/2/25");
    }

    #[test]
    fn clock_is_24h_except_us_style_locales() {
        assert!(FormatLocale::from_tag("en_US.UTF-8").twelve_hour_clock);
        for tag in ["pt_BR.UTF-8", "de_DE", "ru_RU", "en_GB"] {
            assert!(!FormatLocale::from_tag(tag).twelve_hour_clock, "{tag}");
        }
    }

    #[test]
    fn selected_language_overrides_the_system_locale_for_formatting() {
        let english = format_locale_for_setting("en");
        let portuguese = format_locale_for_setting("pt-BR");
        assert!(english.english);
        assert!(!english.decimal_comma);
        assert!(!portuguese.english);
        assert!(portuguese.decimal_comma);
    }

    #[test]
    fn formats_rich_entities_and_hides_spoilers_until_revealed() {
        let text = "Olá mundo secreto https://example.com";
        let entities = vec![
            Entity { kind: "bold".into(), offset: 0, length: 3, target: None },
            Entity { kind: "spoiler".into(), offset: 10, length: 7, target: None },
            Entity { kind: "url".into(), offset: 18, length: 19, target: None },
        ];
        let (hidden, links, _, has_spoiler) =
            build_message_job(text, &entities, false, false, 300.0, DEFAULT_THEME.colors);
        assert!(has_spoiler);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].url, "https://example.com");
        assert!(hidden.sections.iter().any(|s| s.format.font_id.family == FontFamily::Name(crate::appearance::STRONG.into())));
        let spoiler_sec = hidden.sections.iter().find(|s| &hidden.text[s.byte_range.start.0..s.byte_range.end.0] == "secreto").unwrap();
        assert_eq!(spoiler_sec.format.color, spoiler_sec.format.background);

        let (shown, _, _, _) =
            build_message_job(text, &entities, false, true, 300.0, DEFAULT_THEME.colors);
        let revealed_sec = shown.sections.iter().find(|s| shown.text[s.byte_range.start.0..s.byte_range.end.0].contains("secreto")).unwrap();
        assert_eq!(revealed_sec.format.color, DEFAULT_THEME.colors.window_fg);
    }

    #[test]
    fn surfaces_custom_emoji_entities_with_their_document() {
        let text = "Subiu 🚀 e 🔥 no board";
        let rocket_at = text.find("🚀").unwrap();
        let fire_at = text.find("🔥").unwrap();
        let entities = vec![
            Entity {
                kind: "customEmoji".into(),
                offset: text[..rocket_at].encode_utf16().count() as i32,
                length: 2,
                target: Some("1001".into()),
            },
            Entity {
                kind: "customEmoji".into(),
                offset: text[..fire_at].encode_utf16().count() as i32,
                length: 2,
                target: Some("1002".into()),
            },
            // A broken target falls back to the alt glyph silently.
            Entity {
                kind: "customEmoji".into(),
                offset: 0,
                length: 5,
                target: None,
            },
        ];
        let (job, _, emojis, _) =
            build_message_job(text, &entities, false, false, 300.0, DEFAULT_THEME.colors);
        // Only entities that carry a document surface; the alt glyph stays
        // as the fallback for the rest.
        assert_eq!(emojis.len(), 2);
        assert_eq!(emojis[0].document_id, 1001);
        assert_eq!(&job.text[emojis[0].start..emojis[0].end], "🚀");
        assert_eq!(emojis[1].document_id, 1002);
        assert_eq!(&job.text[emojis[1].start..emojis[1].end], "🔥");
        // The emoji keeps regular text formatting, not link colors. egui
        // merges same-format neighbors, so look up the covering section.
        let covering = job
            .sections
            .iter()
            .find(|s| s.byte_range.start.0 <= emojis[0].start && emojis[0].end <= s.byte_range.end.0)
            .expect("the emoji bytes sit in a section");
        assert_eq!(covering.format.color, DEFAULT_THEME.colors.window_fg);
    }

    #[test]
    fn formats_compact_counts_and_relative_days() {
        assert_eq!(format_compact_count(42), "42");
        assert_eq!(
            format_compact_count(1_500),
            if format_locale().decimal_comma { "1,5K" } else { "1.5K" }
        );
        assert_eq!(format_compact_count(23_400), "23K");
        let today = Local::now().date_naive();
        assert_eq!(format_day_pill(today), translated_or_fallback("Today", "Hoje"));
        assert_eq!(
            format_day_pill(today.pred_opt().unwrap()),
            translated_or_fallback("Yesterday", "Ontem")
        );
    }

    #[test]
    fn pt_br_day_pill_and_24h_time() {
        let pt = FormatLocale::from_tag("pt-BR");
        let format_day_pill = |date| day_pill_for_locale(date, pt);
        let format_time = |unix| clock_for_locale(DateTime::from_timestamp(unix, 0).unwrap().with_timezone(&Local), pt);
        assert_eq!(format_day_pill(NaiveDate::from_ymd_opt(2000, 11, 30).unwrap()), "30 de novembro de 2000");
        let now = Local::now().date_naive();
        let same_year = NaiveDate::from_ymd_opt(now.year(), 1, 2).unwrap();
        if same_year != now && now.pred_opt() != Some(same_year) {
            assert_eq!(format_day_pill(same_year), "2 de janeiro");
        }
        use chrono::TimeZone;
        let t = Local.with_ymd_and_hms(2026, 3, 1, 20, 19, 0).unwrap().timestamp();
        assert_eq!(format_time(t), "20:19");
        let t = Local.with_ymd_and_hms(2026, 3, 1, 0, 54, 0).unwrap().timestamp();
        assert_eq!(format_time(t), "00:54");
    }

    #[test]
    fn activity_replaces_only_a_hidden_last_seen_time() {
        let now = 1_700_000_000;
        let label = |kind, at, activity| super::format_presence_or_activity_at(&Presence { kind, at }, activity, now);
        assert_eq!(label("recently", 0, now - 300), "≈ ativo há 5 minutos");
        assert_eq!(label("hidden", 0, now - 300), "≈ ativo há 5 minutos");
        assert_eq!(label("recently", 0, 0), "visto recentemente");
        assert_eq!(label("recently", 0, now - 10 * 86_400), "visto recentemente");
        assert_eq!(label("offline", now - 7200, now - 300), "visto há 2 horas");
        assert_eq!(label("online", now + 60, now - 300), "online");
    }

    #[test]
    fn presence_labels_are_pt_br() {
        use chrono::TimeZone;
        let now = Local.with_ymd_and_hms(2026, 3, 10, 23, 0, 0).unwrap().timestamp();
        let p = |kind, at| format_presence_at(&Presence { kind, at }, now).0;
        assert_eq!(p("online", now + 60), "online");
        assert_eq!(p("offline", now - 5 * 60), "visto há 5 minutos");
        let at = Local.with_ymd_and_hms(2026, 3, 10, 20, 15, 0).unwrap().timestamp();
        assert_eq!(p("offline", at), "visto há 2 horas");
        let at = now - 12 * 3600;
        assert_eq!(p("offline", at), format!("visto por último hoje às {}", format_time(at)));
        let at = Local.with_ymd_and_hms(2026, 3, 9, 20, 15, 0).unwrap().timestamp();
        assert_eq!(p("offline", at), format!("visto por último ontem às {}", format_time(at)));
        assert_eq!(p("recently", 0), "visto recentemente");
    }

    #[test]
    fn mention_name_entity_is_a_clickable_in_app_link() {
        let (a, b, c, d) = (FontId::proportional(13.0), strong(13.0), FontId::monospace(12.0), DEFAULT_THEME.colors);
        let entity = Entity { kind: "mentionName".into(), offset: 4, length: 4, target: Some("42".into()) };
        let (job, links, _, _, _) = build("Oi, João!", &[entity], false, true, 400.0, d, a, b, c, false);
        assert_eq!(links.len(), 1);
        assert_eq!(mention_user_id(&links[0].url), Some(42));
        assert_eq!(&job.text[links[0].start..links[0].end], "João");
        assert_eq!(mention_user_id("https://t.me/x"), None);
    }

    #[test]
    fn bot_command_entity_is_a_clickable_command() {
        let (a, b, c, d) = (FontId::proportional(13.0), strong(13.0), FontId::monospace(12.0), DEFAULT_THEME.colors);
        let entity = Entity { kind: "command".into(), offset: 9, length: 8, target: None };
        let (job, links, _, _, _) = build("Avaliar: /rate533", &[entity], false, true, 400.0, d, a, b, c, false);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].url, "oxi-command:/rate533");
        assert_eq!(&job.text[links[0].start..links[0].end], "/rate533");
    }

    #[test]
    fn lays_out_blocks_and_keeps_links_aligned() {
        let fonts = |colors| (FontId::proportional(13.0), strong(13.0), FontId::monospace(12.0), colors);
        let text = "Run ```rust\nfn main() {}\n``` then @marina ok";
        let (a, b, c, d) = fonts(DEFAULT_THEME.colors);
        let at = text.find("@marina").unwrap();
        let mention_entity = Entity {
            kind: "mention".into(),
            offset: text[..at].encode_utf16().count() as i32,
            length: 7,
            target: None,
        };
        let (job, links, _, _, marks) = build(text, &[mention_entity], false, true, 400.0, d, a, b, c, false);
        assert!(job.sections.len() > 5, "the code is coloured");
        assert_eq!(job.text, format!("Run \nrust\nfn main() {{}}\n then @marina ok"));
        let mention = links.iter().find(|l| l.url == "https://t.me/marina").unwrap();
        assert_eq!(&job.text[mention.start..mention.end], "@marina");
        let (start, end, kind) = marks[0];
        assert_eq!(kind, "pre");
        assert_eq!(&job.text[start..end], "fn main() {}\n");

        // The composer shows exactly what was typed, fences included.
        let (a, b, c, d) = fonts(DEFAULT_THEME.colors);
        assert_eq!(build(text, &[], true, true, 400.0, d, a, b, c, true).0.text, text);

        // The language sits over the code and is not part of it.
        let code = vec![Entity { kind: "pre".into(), offset: 3, length: 4, target: Some("rust".into()) }];
        let (a, b, c, d) = fonts(DEFAULT_THEME.colors);
        let (job, _, _, _, marks) = build("Oi\nx();\ntchau", &code, false, true, 400.0, d, a, b, c, false);
        assert_eq!(job.text, "Oi\nrust\nx();\ntchau");
        assert_eq!(&job.text[marks[0].0..marks[0].1], "x();");
        assert_eq!((&job.text[marks[1].0..marks[1].1], marks[1].2), ("rust", "language"));

        let quote = "Hi\n> answer\nbye";
        let entities = vec![Entity { kind: "quote".into(), offset: 3, length: 9, target: None }];
        let (a, b, c, d) = fonts(DEFAULT_THEME.colors);
        let (job, _, _, _, marks) = build(quote, &entities, false, true, 400.0, d, a, b, c, false);
        assert_eq!(job.text, "Hi\n > answer\nbye");
        assert_eq!(marks[0].2, "quote");
    }

    #[test]
    fn presence_uses_hours_below_twelve() {
        let now = 1_800_000_000;
        let seen = |ago| super::format_presence_at(&Presence { kind: "offline", at: now - ago }, now).0;
        assert_eq!(seen(6 * 3600 + 120), "visto há 6 horas");
        assert_eq!(seen(3600), "visto há 1 hora");
        assert_eq!(seen(25 * 60), "visto há 25 minutos");
    }
}

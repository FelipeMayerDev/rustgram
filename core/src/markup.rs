//! Telegram Desktop's typing shortcuts for formatting: `**bold**`,
//! `__italic__`, `~~strike~~`, `||spoiler||`, `` `code` `` and
//! ```` ```pre``` ````. The markers are removed and become entities, whose
//! offsets count UTF-16 units as Telegram expects. A ```` ```md ```` block is
//! CommonMark and becomes formatted text (see `markdown`).

use grammers_client::tl;

/// Markers that wrap a span, longest first so ``` wins over `.
const MARKERS: [(&str, Kind); 6] = [
    ("```", Kind::Pre),
    ("**", Kind::Bold),
    ("__", Kind::Italic),
    ("~~", Kind::Strike),
    ("||", Kind::Spoiler),
    ("`", Kind::Code),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Bold,
    Italic,
    Strike,
    Spoiler,
    Code,
    Pre,
}

/// Starts a text that is CommonMark as a whole, as the article editor writes.
pub const ARTICLE: char = '\u{1}';

/// Splits `text` into the plain text to send and its formatting.
pub fn parse(text: &str) -> (String, Vec<tl::enums::MessageEntity>) {
    if let Some(source) = text.strip_prefix(ARTICLE) {
        return crate::markdown::convert(source);
    }
    // A lone bot command may hold `__` as part of its name (`/get_a__b__c`).
    if text.strip_prefix('/').is_some_and(|command| {
        command.starts_with(|c: char| c.is_ascii_alphanumeric())
            && command.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '@'))
    }) {
        return (text.to_owned(), Vec::new());
    }
    let mut out = String::with_capacity(text.len());
    let mut units: i32 = 0; // UTF-16 length of `out`
    let mut open: Vec<(Kind, i32)> = Vec::new();
    let mut entities = Vec::new();
    let mut mention_link: Option<(String, i64, i32)> = None;
    let mut text_url_link: Option<(String, String, i32)> = None;
    let mut rest = text;

    while !rest.is_empty() {
        // Inside code nothing is parsed until the same marker closes it.
        if let Some(&(kind, start)) = open.last() {
            if matches!(kind, Kind::Code | Kind::Pre) {
                if kind == Kind::Pre
                    && units == start
                    && let Some((body, after)) = markdown_block(rest)
                {
                    let (plain, inner) = crate::markdown::convert(body);
                    out.push_str(&plain);
                    units += utf16_len(&plain);
                    entities.extend(inner.into_iter().map(|mut entity| {
                        if let Some(offset) = offset_mut(&mut entity) {
                            *offset += start;
                        }
                        entity
                    }));
                    open.pop();
                    rest = after;
                    continue;
                }
                let marker = if kind == Kind::Pre { "```" } else { "`" };
                if let Some(end) = rest.find(marker) {
                    let body = &rest[..end];
                    // The first line of a block names its language.
                    let (language, body) = if kind == Kind::Pre && units == start {
                        split_language(body)
                    } else {
                        ("", body)
                    };
                    out.push_str(body);
                    units += utf16_len(body);
                    open.pop();
                    if units > start {
                        let mut entity = entity(kind, start, units - start);
                        if let tl::enums::MessageEntity::Pre(pre) = &mut entity {
                            pre.language = language.to_owned();
                        }
                        entities.push(entity);
                    }
                    rest = &rest[end + marker.len()..];
                    continue;
                }
                // Never closed: the marker was literal after all.
                open.pop();
                let marker_units = utf16_len(marker);
                out.insert_str(byte_index(&out, start), marker);
                units += marker_units;
                for entity in &mut entities {
                    shift_after(entity, start, marker_units);
                }
                continue;
            }
        }

        if let Some((suffix, user_id, start)) = mention_link.as_ref()
            && rest.starts_with(suffix)
        {
            if units > *start {
                entities.push(tl::types::MessageEntityMentionName {
                    offset: *start,
                    length: units - *start,
                    user_id: *user_id,
                }.into());
            }
            rest = &rest[suffix.len()..];
            mention_link = None;
            continue;
        }

        if let Some((suffix, url, start)) = text_url_link.as_ref()
            && rest.starts_with(suffix)
        {
            if units > *start {
                entities.push(tl::types::MessageEntityTextUrl {
                    offset: *start,
                    length: units - *start,
                    url: url.clone(),
                }.into());
            }
            rest = &rest[suffix.len()..];
            text_url_link = None;
            continue;
        }

        if mention_link.is_some()
            && let Some(escaped) = rest.strip_prefix('\\')
            && let Some(character) = escaped.chars().next()
        {
            out.push(character);
            units += character.len_utf16() as i32;
            rest = &escaped[character.len_utf8()..];
            continue;
        }

        if text_url_link.is_some()
            && let Some(escaped) = rest.strip_prefix('\\')
            && let Some(character) = escaped.chars().next()
        {
            out.push(character);
            units += character.len_utf16() as i32;
            rest = &escaped[character.len_utf8()..];
            continue;
        }

        if mention_link.is_none()
            && let Some((user_id, suffix)) = mention_link_start(rest)
        {
            mention_link = Some((suffix, user_id, units));
            rest = &rest[1..]; // The opening '[' is wire markup.
            continue;
        }

        if mention_link.is_none()
            && text_url_link.is_none()
            && let Some((url, suffix)) = text_url_link_start(rest)
        {
            text_url_link = Some((suffix, url, units));
            rest = &rest[1..];
            continue;
        }

        if let Some(&(marker, kind)) = MARKERS.iter().find(|(m, _)| rest.starts_with(m)) {
            if let Some(index) = open.iter().rposition(|(k, _)| *k == kind) {
                // Closing. Markers opened inside it and never closed were
                // literal text: put them back where they were typed.
                let inner: Vec<(Kind, i32)> = open.drain(index + 1..).collect();
                let (_, start) = open.pop().expect("index is in range");
                for (inner_kind, at) in inner.into_iter().rev() {
                    let text = MARKERS.iter().find(|(_, k)| *k == inner_kind).expect("known kind").0;
                    out.insert_str(byte_index(&out, at), text);
                    units += utf16_len(text);
                    for entity in &mut entities {
                        shift_after(entity, at, utf16_len(text));
                    }
                }
                if units > start {
                    entities.push(entity(kind, start, units - start));
                }
            } else {
                open.push((kind, units));
            }
            rest = &rest[marker.len()..];
            continue;
        }

        let c = rest.chars().next().expect("rest is not empty");
        out.push(c);
        units += c.len_utf16() as i32;
        rest = &rest[c.len_utf8()..];
    }

    // Markers never closed stay as typed: put them back, last first.
    while let Some((kind, start)) = open.pop() {
        let marker = MARKERS.iter().find(|(_, k)| *k == kind).expect("known kind").0;
        let marker_units = utf16_len(marker);
        out.insert_str(byte_index(&out, start), marker);
        for entity in &mut entities {
            shift_after(entity, start, marker_units);
        }
    }
    entities.sort_by_key(offset_of);
    (out, entities)
}

/// The language tag and the code of a ``` block. A first line that does not
/// look like a tag is code.
fn split_language(body: &str) -> (&str, &str) {
    match body.split_once('\n') {
        Some((first, rest))
            if first.trim_end().chars().all(|c| c.is_alphanumeric() || "+-#_.".contains(c)) =>
        {
            (first.trim_end(), rest)
        }
        _ => ("", body),
    }
}

/// What follows an opening ``` when it is a closed `md` block: its source and
/// the text after it. Code fences inside the block do not close it.
fn markdown_block(rest: &str) -> Option<(&str, &str)> {
    let (first, body) = rest.split_once('\n')?;
    if !matches!(first.trim().to_ascii_lowercase().as_str(), "md" | "markdown") {
        return None;
    }
    let mut at = 0;
    let mut nested = false;
    for line in body.split_inclusive('\n') {
        let mark = line.trim();
        if let Some(info) = mark.strip_prefix("```") {
            if nested {
                nested = !info.is_empty();
            } else if !info.is_empty() && info.chars().all(|c| c.is_alphanumeric() || "+-#_.".contains(c)) {
                nested = true;
            } else {
                let fence = at + line.find("```")?;
                return Some((&body[..at], &body[fence + 3..]));
            }
        } else if !nested && let Some(end) = line.find("```") {
            // Closed at the end of its last line.
            return Some((&body[..at + end], &body[at + end + 3..]));
        }
        at += line.len();
    }
    None
}

/// Parses the private-user Markdown link emitted by the composer for a name
/// that has no public username. Other Markdown links remain literal text.
fn mention_link_start(text: &str) -> Option<(i64, String)> {
    let label = text.strip_prefix('[')?;
    let close = label.find("](tg://user?id=")?;
    let mut escaped = false;
    for character in label[..close].chars() {
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if matches!(character, '[' | ']') {
            return None;
        }
    }
    let target_start = 1 + close + "](tg://user?id=".len();
    let target_end = text[target_start..].find(')')? + target_start;
    let raw_id = &text[target_start..target_end];
    if raw_id.is_empty() || !raw_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let user_id = raw_id.parse::<i64>().ok()?;
    if user_id <= 0 {
        return None;
    }
    let suffix = text[1 + close..=target_end].to_owned();
    Some((user_id, suffix))
}

/// Parses a composer text URL link. Private-user links are handled separately
/// so they retain their more specific `MentionName` entity.
fn text_url_link_start(text: &str) -> Option<(String, String)> {
    let label = text.strip_prefix('[')?;
    let close = label.find("](")?;
    let mut escaped = false;
    for character in label[..close].chars() {
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if matches!(character, '[' | ']') {
            return None;
        }
    }
    let target_start = close + 3;
    let mut target = String::new();
    let mut escaped = false;
    let mut target_end = None;
    for (index, character) in text[target_start..].char_indices() {
        if escaped {
            target.push(character);
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == ')' {
            target_end = Some(target_start + index);
            break;
        } else {
            target.push(character);
        }
    }
    let target_end = target_end?;
    if !valid_link_target(&target) {
        return None;
    }
    let suffix = text[1 + close..=target_end].to_owned();
    Some((target, suffix))
}

pub(crate) fn valid_link_target(target: &str) -> bool {
    if target.is_empty()
        || target.chars().any(char::is_whitespace)
        || target.starts_with("tg://user?id=")
    {
        return false;
    }
    let Some((scheme, rest)) = target.split_once(':') else {
        return false;
    };
    let mut characters = scheme.chars();
    if !characters.next().is_some_and(|character| character.is_ascii_alphabetic())
        || !characters.all(|character| character.is_ascii_alphanumeric() || matches!(character, '+' | '.' | '-'))
        || rest.is_empty()
    {
        return false;
    }
    if matches!(scheme, "http" | "https" | "tg") {
        rest.strip_prefix("//").is_some_and(|host| {
            !host.is_empty() && !host.starts_with('/') && !host.starts_with('?')
        })
    } else {
        true
    }
}

fn utf16_len(text: &str) -> i32 {
    text.encode_utf16().count() as i32
}

/// The byte index in `text` of the given UTF-16 offset.
fn byte_index(text: &str, units: i32) -> usize {
    let mut count = 0;
    for (index, c) in text.char_indices() {
        if count >= units {
            return index;
        }
        count += c.len_utf16() as i32;
    }
    text.len()
}

fn entity(kind: Kind, offset: i32, length: i32) -> tl::enums::MessageEntity {
    use tl::types as t;
    match kind {
        Kind::Bold => t::MessageEntityBold { offset, length }.into(),
        Kind::Italic => t::MessageEntityItalic { offset, length }.into(),
        Kind::Strike => t::MessageEntityStrike { offset, length }.into(),
        Kind::Spoiler => t::MessageEntitySpoiler { offset, length }.into(),
        Kind::Code => t::MessageEntityCode { offset, length }.into(),
        Kind::Pre => t::MessageEntityPre {
            offset,
            length,
            language: String::new(),
        }
        .into(),
    }
}

fn offset_of(entity: &tl::enums::MessageEntity) -> i32 {
    use tl::enums::MessageEntity as E;
    match entity {
        E::Bold(e) => e.offset,
        E::Italic(e) => e.offset,
        E::Strike(e) => e.offset,
        E::Spoiler(e) => e.offset,
        E::Code(e) => e.offset,
        E::Pre(e) => e.offset,
        E::Blockquote(e) => e.offset,
        E::TextUrl(e) => e.offset,
        E::MentionName(e) => e.offset,
        _ => 0,
    }
}

fn offset_mut(entity: &mut tl::enums::MessageEntity) -> Option<&mut i32> {
    use tl::enums::MessageEntity as E;
    Some(match entity {
        E::Bold(e) => &mut e.offset,
        E::Italic(e) => &mut e.offset,
        E::Strike(e) => &mut e.offset,
        E::Spoiler(e) => &mut e.offset,
        E::Code(e) => &mut e.offset,
        E::Pre(e) => &mut e.offset,
        E::Blockquote(e) => &mut e.offset,
        E::TextUrl(e) => &mut e.offset,
        E::MentionName(e) => &mut e.offset,
        _ => return None,
    })
}

/// Moves an entity right when text was inserted at or before its start.
fn shift_after(entity: &mut tl::enums::MessageEntity, at: i32, by: i32) {
    if let Some(offset) = offset_mut(entity)
        && *offset >= at
    {
        *offset += by;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(text: &str) -> (String, Vec<(&'static str, i32, i32)>) {
        use tl::enums::MessageEntity as E;
        let (plain, entities) = parse(text);
        let list = entities
            .iter()
            .map(|entity| match entity {
                E::Bold(e) => ("bold", e.offset, e.length),
                E::Italic(e) => ("italic", e.offset, e.length),
                E::Strike(e) => ("strike", e.offset, e.length),
                E::Spoiler(e) => ("spoiler", e.offset, e.length),
                E::Code(e) => ("code", e.offset, e.length),
                E::Pre(e) => ("pre", e.offset, e.length),
                _ => ("other", 0, 0),
            })
            .collect();
        (plain, list)
    }

    #[test]
    fn plain_text_is_untouched() {
        assert_eq!(spans("привет, мир"), ("привет, мир".into(), vec![]));
    }

    #[test]
    fn markers_become_entities() {
        assert_eq!(
            spans("a **b** __c__ ~~d~~ ||e|| `f`"),
            (
                "a b c d e f".into(),
                vec![("bold", 2, 1), ("italic", 4, 1), ("strike", 6, 1), ("spoiler", 8, 1), ("code", 10, 1)]
            )
        );
    }

    #[test]
    fn offsets_count_utf16_units() {
        // The emoji is two UTF-16 units.
        assert_eq!(spans("😀 **жир**"), ("😀 жир".into(), vec![("bold", 3, 3)]));
    }

    #[test]
    fn user_link_becomes_an_id_backed_mention_entity() {
        use tl::enums::MessageEntity as E;

        let (text, entities) = parse("Oi [Ána](tg://user?id=123)!");
        assert_eq!(text, "Oi Ána!");
        assert!(entities.iter().any(|entity| matches!(
            entity,
            E::MentionName(entity)
                if entity.offset == 3 && entity.length == 3 && entity.user_id == 123
        )));
    }

    #[test]
    fn user_link_can_keep_surrounding_formatting() {
        use tl::enums::MessageEntity as E;

        let (text, entities) = parse("**Oi** [Ána](tg://user?id=123)");
        assert_eq!(text, "Oi Ána");
        assert!(entities.iter().any(|entity| matches!(
            entity,
            E::Bold(entity) if entity.offset == 0 && entity.length == 2
        )));
        assert!(entities.iter().any(|entity| matches!(
            entity,
            E::MentionName(entity)
                if entity.offset == 3 && entity.length == 3 && entity.user_id == 123
        )));
    }

    #[test]
    fn a_lone_bot_command_keeps_its_underscores() {
        let (text, entities) = parse("/get_a__b__c@some_bot");
        assert_eq!(text, "/get_a__b__c@some_bot");
        assert!(entities.is_empty());
    }

    #[test]
    fn escaped_brackets_and_unicode_offsets_survive_the_id_link() {
        use tl::enums::MessageEntity as E;

        let (text, entities) = parse("😀 [A\\]na](tg://user?id=00123)");
        assert_eq!(text, "😀 A]na");
        assert!(entities.iter().any(|entity| matches!(
            entity,
            E::MentionName(entity)
                if entity.offset == 3 && entity.length == 4 && entity.user_id == 123
        )));
    }

    #[test]
    fn invalid_private_user_links_remain_literal() {
        let input = "[Ana](tg://user?id=0)";
        assert_eq!(parse(input).0, input);
    }

    #[test]
    fn text_url_link_becomes_an_entity_and_unescapes_its_target() {
        use tl::enums::MessageEntity as E;

        let (text, entities) = parse("😀 [clique aqui](https://example.test/a\\)b)");
        assert_eq!(text, "😀 clique aqui");
        assert!(entities.iter().any(|entity| matches!(
            entity,
            E::TextUrl(entity)
                if entity.offset == 3
                    && entity.length == 11
                    && entity.url == "https://example.test/a)b"
        )));
    }

    #[test]
    fn escaped_markdown_markers_inside_link_label_stay_literal() {
        use tl::enums::MessageEntity as E;

        let (text, entities) = parse("[use \\*\\* as text](https://example.test)");
        assert_eq!(text, "use ** as text");
        assert!(entities.iter().any(|entity| matches!(
            entity,
            E::TextUrl(entity) if entity.offset == 0 && entity.length == 14
        )));
        assert!(!entities.iter().any(|entity| matches!(entity, E::Bold(_))));
    }

    #[test]
    fn malformed_or_non_url_markdown_links_stay_literal() {
        for input in [
            "[name](word)",
            "[name](https://)",
            "[Ana](tg://user?id=abc)",
        ] {
            assert_eq!(parse(input).0, input);
        }
    }

    #[test]
    fn code_keeps_markers_inside() {
        assert_eq!(spans("`**x**`"), ("**x**".into(), vec![("code", 0, 5)]));
        assert_eq!(
            spans("```rust\nfn main() {}\n```"),
            ("fn main() {}\n".into(), vec![("pre", 0, 13)])
        );
    }

    #[test]
    fn code_blocks_keep_their_language() {
        let language = |text: &str| match &parse(text).1[0] {
            tl::enums::MessageEntity::Pre(pre) => pre.language.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(language("```rust\nfn main() {}\n```"), "rust");
        assert_eq!(language("```\nfn main() {}\n```"), "");
        // Code on the first line is not a language.
        assert_eq!(spans("```foo();\nbar();```"), ("foo();\nbar();".into(), vec![("pre", 0, 13)]));
        assert_eq!(spans("```\na\nb```"), ("a\nb".into(), vec![("pre", 0, 3)]));
    }

    #[test]
    fn md_block_becomes_formatted_text() {
        use tl::enums::MessageEntity as E;
        let source = "oi **você**\n```md\n# Título é 😀\n\nUm *itálico*, __forte__ e [site](https://a.b).\n\n- um\n- dois\n  1. três\n- [x] feito\n\n> citação\n\n```rust\nlet a = 1;\n```\n\n| a | bb |\n|---|---|\n| ccc | d |\n```\nfim";
        let (plain, entities) = parse(source);
        assert_eq!(
            plain,
            "oi você\nTítulo é 😀\n\nUm itálico, forte e site.\n\n• um\n• dois\n  1. três\n☑ feito\n\ncitação\n\nlet a = 1;\n\na   │ bb\nccc │ d\nfim"
        );
        let units: Vec<u16> = plain.encode_utf16().collect();
        let piece = |offset: i32, length: i32| {
            String::from_utf16(&units[offset as usize..(offset + length) as usize]).unwrap()
        };
        let list: Vec<_> = entities.iter().map(|entity| match entity {
            E::Bold(e) => ("bold", piece(e.offset, e.length)),
            E::Italic(e) => ("italic", piece(e.offset, e.length)),
            E::Blockquote(e) => ("quote", piece(e.offset, e.length)),
            E::TextUrl(e) => ("link", piece(e.offset, e.length)),
            E::Pre(e) => ("pre", piece(e.offset, e.length)),
            other => panic!("{other:?}"),
        }).collect();
        let expected = [
            ("bold", "você"), ("bold", "Título é 😀"), ("italic", "itálico"), ("bold", "forte"),
            ("link", "site"), ("quote", "citação"), ("pre", "let a = 1;"), ("pre", "a   │ bb\nccc │ d"),
        ];
        assert_eq!(list, expected.map(|(kind, text)| (kind, text.to_owned())));
        // Only an explicit, closed md block is Markdown.
        assert_eq!(parse("# a\n- b").0, "# a\n- b");
        assert_eq!(parse("```md\n# a").0, "```md\n# a");
    }

    #[test]
    fn unclosed_markers_stay_literal() {
        assert_eq!(spans("2 ** 3"), ("2 ** 3".into(), vec![]));
        assert_eq!(spans("a `b"), ("a `b".into(), vec![]));
        assert_eq!(spans("**a __b**"), ("a __b".into(), vec![("bold", 0, 5)]));
    }

    #[test]
    fn nesting_works() {
        assert_eq!(
            spans("**жирный __и курсив__**"),
            ("жирный и курсив".into(), vec![("bold", 0, 15), ("italic", 7, 8)])
        );
    }
}

use rustgram_core::store::chats::Entity;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    Pre,
    Spoiler,
    Link,
}

impl Format {
    pub fn entity_kind(self) -> &'static str {
        match self {
            Self::Bold => "bold",
            Self::Italic => "italic",
            Self::Underline => "underline",
            Self::Strike => "strike",
            Self::Code => "code",
            Self::Pre => "pre",
            Self::Spoiler => "spoiler",
            Self::Link => "textUrl",
        }
    }

    /// The typing marker that round-trips this format on the wire, as the
    /// core `markup::parse` understands it (`None` for entities the text
    /// channel cannot carry).
    fn marker(self) -> Option<&'static str> {
        match self {
            Self::Bold => Some("**"),
            Self::Italic => Some("__"),
            Self::Strike => Some("~~"),
            Self::Spoiler => Some("||"),
            Self::Code => Some("`"),
            Self::Pre => Some("```"),
            Self::Underline | Self::Link => None,
        }
    }
}

#[derive(Clone, Default)]
pub struct Draft {
    pub text: String,
    pub entities: Vec<Entity>,
    pub selection: (usize, usize),
    pub active: Vec<Format>,
    pub inactive: Vec<Format>,
    pub active_link: Option<String>,
    pub link_open: bool,
    pub link_url: String,
    /// Label for the link dialog: the text the link should show.
    pub link_text: String,
    pub link_selection: (usize, usize),
    pub link_focus_pending: bool,
}

impl Draft {
    pub fn has_content(&self) -> bool {
        !self.text.is_empty() || !self.entities.is_empty() || !self.active.is_empty()
    }

    pub fn is_active(&self, format: Format) -> bool {
        let (start, end) = sorted(self.selection);
        if start == end {
            if self.active.contains(&format) {
                return true;
            }
            if self.inactive.contains(&format) {
                return false;
            }
            let point = char_to_utf16(&self.text, start);
            return self.entities.iter().any(|entity| {
                entity.kind == format.entity_kind()
                    && entity.offset <= point
                    && point <= entity.offset.saturating_add(entity.length)
            });
        }
        let (start, end) = char_range_to_utf16(&self.text, start, end);
        is_covered(&self.entities, format.entity_kind(), start, end)
    }

    pub fn toggle(&mut self, format: Format) {
        let (start, end) = sorted(self.selection);
        if start == end {
            if self.is_active(format) {
                self.active.retain(|active| *active != format);
                if !self.inactive.contains(&format) {
                    self.inactive.push(format);
                }
                if format == Format::Link {
                    self.active_link = None;
                }
            } else {
                self.inactive.retain(|inactive| *inactive != format);
                if !self.active.contains(&format) {
                    self.active.push(format);
                }
            }
            return;
        }

        let (start, end) = char_range_to_utf16(&self.text, start, end);
        if is_covered(&self.entities, format.entity_kind(), start, end) {
            subtract_entity_range(&mut self.entities, format.entity_kind(), start, end);
        } else {
            self.entities.push(Entity {
                kind: format.entity_kind().to_owned(),
                offset: start,
                length: end - start,
                target: None,
            });
            normalize_entities(&mut self.entities);
        }
    }

    /// Turns the selection into one code block of `language`, empty for none;
    /// `None` takes the block away. Code drops the other formatting; "md" is
    /// sent as formatted text, so it keeps what Markdown can write.
    pub fn set_code_block(&mut self, language: Option<&str>) {
        let (start, end) = sorted(self.selection);
        let (start, end) = char_range_to_utf16(&self.text, start, end);
        if start == end {
            return;
        }
        let markdown = matches!(language, None | Some("md"));
        let mut kinds: Vec<String> = self.entities.iter().map(|entity| entity.kind.clone()).collect();
        kinds.retain(|kind| !(markdown && matches!(kind.as_str(), "bold" | "strike" | "code" | "textUrl" | "mentionName")));
        kinds.retain(|kind| language.is_some() || kind == "pre");
        for kind in kinds {
            subtract_entity_range(&mut self.entities, &kind, start, end);
        }
        if let Some(language) = language {
            self.entities.push(Entity {
                kind: "pre".to_owned(),
                offset: start,
                length: end - start,
                target: (!language.is_empty()).then(|| language.to_owned()),
            });
        }
        normalize_entities(&mut self.entities);
    }

    /// The characters covered by the current selection.
    pub fn selected_text(&self) -> String {
        let (start, end) = sorted(self.selection);
        let start_byte = char_to_byte(&self.text, start);
        let end_byte = char_to_byte(&self.text, end);
        self.text[start_byte..end_byte].to_owned()
    }

    /// Applies `url` over `selection`, replacing its text with `label` when
    /// the label is set and differs from what is selected (tdesktop asks for
    /// both text and URL). A collapsed selection with a label inserts the
    /// label linked; without one the url arms typing, as before.
    pub fn apply_link(&mut self, url: &str, label: &str, selection: (usize, usize)) {
        let url = normalize_url(url);
        if url.is_empty() {
            return;
        }
        let (start, end) = sorted(selection);
        let mut range = (start, end);
        if start == end {
            if label.is_empty() {
                self.active_link = Some(url);
                self.inactive.retain(|format| *format != Format::Link);
                if !self.active.contains(&Format::Link) {
                    self.active.push(Format::Link);
                }
                return;
            }
            self.selection = (start, start);
            self.insert_at_selection(label);
            range = (start, start + label.chars().count());
        } else if !label.is_empty() && label != self.selected_text() {
            self.selection = (start, end);
            self.insert_at_selection(label);
            range = (start, start + label.chars().count());
        }
        let (start, end) = char_range_to_utf16(&self.text, range.0, range.1);
        subtract_entity_range(&mut self.entities, "textUrl", start, end);
        self.entities.push(Entity {
            kind: "textUrl".to_owned(),
            offset: start,
            length: end - start,
            target: Some(url),
        });
        normalize_entities(&mut self.entities);
        // The cursor lands after the linked text, like tdesktop's box.
        let char_count = self.text.chars().count();
        let cursor = range.1.min(char_count);
        self.selection = (cursor, cursor);
    }

    pub fn link_url_for_selection(&self) -> Option<String> {
        let (start, end) = sorted(self.selection);
        let (start, end) = if start == end {
            let point = char_to_utf16(&self.text, start);
            (point, point)
        } else {
            char_range_to_utf16(&self.text, start, end)
        };
        let existing = self
            .entities
            .iter()
            .find(|entity| {
                if entity.kind != "textUrl" {
                    return false;
                }
                let Some(entity_end) = entity.offset.checked_add(entity.length) else {
                    return false;
                };
                if start == end {
                    entity.offset <= start && start <= entity_end
                } else {
                    entity.offset <= start && end <= entity_end
                }
            })
            .and_then(|entity| entity.target.clone());
        existing.or_else(|| {
            if start == end {
                self.active_link.clone()
            } else {
                None
            }
        })
    }

    pub fn insert_at_selection(&mut self, inserted: &str) {
        if inserted.is_empty() {
            return;
        }
        let (start, end) = sorted(self.selection);
        let start_byte = char_to_byte(&self.text, start);
        let end_byte = char_to_byte(&self.text, end);
        let mut updated = self.text.clone();
        updated.replace_range(start_byte..end_byte, inserted);
        let cursor = start + inserted.chars().count();
        self.sync_text_edit(&updated, (cursor, cursor));
    }

    /// Replaces a token with a display name that mentions a Telegram user by
    /// ID. The target remains attached to the visible text as it is edited.
    pub fn replace_with_mention(
        &mut self,
        range: (usize, usize),
        inserted: &str,
        mention_length: usize,
        user_id: i64,
    ) {
        if user_id <= 0 || mention_length == 0 || mention_length > inserted.chars().count() {
            return;
        }
        self.selection = range;
        self.insert_at_selection(inserted);
        let (offset, _) = char_range_to_utf16(&self.text, range.0, range.0);
        let end = char_to_utf16(&self.text, range.0.saturating_add(mention_length));
        subtract_entity_range(&mut self.entities, "mentionName", offset, end);
        self.entities.push(Entity {
            kind: "mentionName".to_owned(),
            offset,
            length: end - offset,
            target: Some(user_id.to_string()),
        });
        normalize_entities(&mut self.entities);
    }

    pub fn sync_text_edit(&mut self, updated: &str, selection: (usize, usize)) {
        let old_text = self.text.clone();
        let (old_start, old_end, new_end) = changed_char_range(&old_text, updated);
        let (old_start_units, old_end_units) = char_range_to_utf16(&old_text, old_start, old_end);
        let new_end_units = char_to_utf16(updated, new_end);
        let delta = new_end_units - old_end_units;

        let mut transformed = Vec::new();
        for entity in &self.entities {
            let entity_start = entity.offset;
            let Some(entity_end) = entity.offset.checked_add(entity.length) else {
                continue;
            };

            let inserted_length = new_end_units - old_start_units;
            let inherited_format = format_for_entity_kind(&entity.kind);
            if old_start_units == old_end_units
                && inserted_length > 0
                && entity_start <= old_start_units
                && old_start_units <= entity_end
                && !inherited_format.is_some_and(|format| self.inactive.contains(&format))
            {
                let mut extended = entity.clone();
                extended.length = extended.length.saturating_add(inserted_length);
                transformed.push(extended);
            } else if old_end_units <= entity_start {
                let mut shifted = entity.clone();
                shifted.offset = shifted.offset.saturating_add(delta);
                transformed.push(shifted);
            } else if old_start_units >= entity_end {
                transformed.push(entity.clone());
            } else {
                if entity_start < old_start_units {
                    let mut left = entity.clone();
                    left.length = old_start_units - entity_start;
                    transformed.push(left);
                }
                if entity_end > old_end_units {
                    let mut right = entity.clone();
                    right.offset = new_end_units;
                    right.length = entity_end - old_end_units;
                    transformed.push(right);
                }
                // Replacing text within a formatted span keeps the replacement
                // inside that span, including insertions at its boundaries.
                if entity_start <= old_start_units && old_end_units <= entity_end {
                    let inserted_length = new_end_units - old_start_units;
                    if inserted_length > 0 {
                        let mut middle = entity.clone();
                        middle.offset = old_start_units;
                        middle.length = inserted_length;
                        transformed.push(middle);
                    }
                }
            }
        }

        let (active_start, active_end) = char_range_to_utf16(updated, old_start, new_end);
        if active_end > active_start {
            for format in &self.inactive {
                subtract_entity_range(
                    &mut transformed,
                    format.entity_kind(),
                    active_start,
                    active_end,
                );
            }
            for format in &self.active {
                if *format == Format::Link {
                    if let Some(url) = &self.active_link {
                        transformed.push(Entity {
                            kind: "textUrl".to_owned(),
                            offset: active_start,
                            length: active_end - active_start,
                            target: Some(url.clone()),
                        });
                    }
                } else {
                    transformed.push(Entity {
                        kind: format.entity_kind().to_owned(),
                        offset: active_start,
                        length: active_end - active_start,
                        target: None,
                    });
                }
            }
        }

        self.text.clear();
        self.text.push_str(updated);
        self.entities = transformed;
        normalize_entities(&mut self.entities);
        let char_count = self.text.chars().count();
        self.selection = (selection.0.min(char_count), selection.1.min(char_count));
    }

    /// tdesktop's input replacements: a marker typed right after a word (or
    /// closing a span opened earlier in the same paragraph) turns the span
    /// into the matching entity and consumes the markers — `**bold**`,
    /// `__italic__`, `~~strike~~`, `||spoiler||` and `` `code` ``. Triple
    /// backticks toggle a `pre` block over the selection, or over the text
    /// between the cursor and the start of the line. Returns true when a
    /// replacement fired, so the caller re-syncs the editor cursor.
    pub fn consume_input_markers(&mut self) -> bool {
        let (start, end) = sorted(self.selection);
        // Inside a typed ``` block everything, its closing fence included, is
        // kept as typed: the send reads the language and the ```md there.
        let before: String = self.text.chars().take(start.min(end)).collect();
        if start == end && in_fence(before.strip_suffix("```").unwrap_or(&before)) {
            return false;
        }
        if start != end {
            // The ``` typed at the selection's end toggles the pre block.
            if at_marker(&self.text, end, "```") {
                self.remove_range(end - 3, end);
                let (u_start, u_end) = char_range_to_utf16(&self.text, start, end);
                self.toggle_span(Format::Pre, u_start, u_end);
                return true;
            }
            return false;
        }

        let at = start.min(self.text.chars().count());
        for (marker, format) in [
            ("```", Format::Pre),
            ("**", Format::Bold),
            ("__", Format::Italic),
            ("~~", Format::Strike),
            ("||", Format::Spoiler),
            ("`", Format::Code),
        ] {
            if !at_marker(&self.text, at, marker) {
                continue;
            }
            let marker_len = marker.chars().count();
            let closing_start = at - marker_len;
            let chars: Vec<char> = self.text.chars().collect();
            // 1) The closing pair may complete a span opened earlier in the
            // same paragraph (`**bold text**`).
            if let Some(open_start) = opening_marker(&chars, closing_start, marker) {
                self.remove_range(closing_start, at);
                self.remove_range(open_start, open_start + marker_len);
                let (u_start, u_end) = char_range_to_utf16(
                    &self.text,
                    open_start,
                    closing_start - marker_len,
                );
                self.apply_span(format, u_start, u_end);
                return true;
            }
            // 2) Otherwise the run right before the markers is wrapped: a
            // word, or for a pre block everything since the line start.
            let stops = |ch: char| {
                if format == Format::Pre {
                    ch == '\n'
                } else {
                    ch.is_whitespace()
                }
            };
            let mut run_start = closing_start;
            while run_start > 0 && !stops(chars[run_start - 1]) {
                run_start -= 1;
            }
            // Backticks alone are a fence being typed, not a word.
            let fence = chars[run_start..closing_start].iter().all(|ch| marker.contains(*ch));
            if run_start < closing_start && !fence {
                self.remove_range(closing_start, at);
                let (u_start, u_end) =
                    char_range_to_utf16(&self.text, run_start, closing_start);
                self.apply_span(format, u_start, u_end);
                return true;
            }
            return false;
        }
        false
    }

    /// tdesktop's typed-emoji replacement: a `:shortname:` token completed
    /// right before the caret becomes its unicode emoji.
    pub fn consume_typed_emoji(&mut self) -> bool {
        let (start, end) = sorted(self.selection);
        if start != end {
            return false;
        }
        let at = start.min(self.text.chars().count());
        if at == 0 {
            return false;
        }
        let chars: Vec<char> = self.text.chars().collect();
        // Fires only when the caret sits right after a closing colon.
        if chars[at - 1] != ':' {
            return false;
        }
        let Some(open) = chars[..at - 1].iter().rposition(|&c| c == ':') else {
            return false;
        };
        let shortname: String = chars[open + 1..at - 1].iter().collect();
        let Some(emoji) = crate::emoji_shortnames::lookup(&shortname) else {
            return false;
        };
        let mut updated = self.text.clone();
        let open_byte = char_to_byte(&self.text, open);
        let at_byte = char_to_byte(&self.text, at);
        updated.replace_range(open_byte..at_byte, emoji);
        let cursor = open + emoji.chars().count();
        self.sync_text_edit(&updated, (cursor, cursor));
        true
    }

    /// Removes `start..end` (char range) keeping entities consistent.
    fn remove_range(&mut self, start: usize, end: usize) {
        let start_byte = char_to_byte(&self.text, start);
        let end_byte = char_to_byte(&self.text, end);
        let mut updated = self.text.clone();
        updated.replace_range(start_byte..end_byte, "");
        self.sync_text_edit(&updated, (start, start));
    }

    /// Wraps `u_start..u_end` with `format`, replacing any same-kind entity.
    fn apply_span(&mut self, format: Format, u_start: i32, u_end: i32) {
        if u_end <= u_start {
            return;
        }
        subtract_entity_range(&mut self.entities, format.entity_kind(), u_start, u_end);
        self.entities.push(Entity {
            kind: format.entity_kind().to_owned(),
            offset: u_start,
            length: u_end - u_start,
            target: None,
        });
        normalize_entities(&mut self.entities);
        self.active.retain(|active| *active != format);
        self.inactive.retain(|inactive| *inactive != format);
    }

    /// Applies `format` over the range, or removes it when already covered.
    fn toggle_span(&mut self, format: Format, u_start: i32, u_end: i32) {
        if is_covered(&self.entities, format.entity_kind(), u_start, u_end) {
            subtract_entity_range(&mut self.entities, format.entity_kind(), u_start, u_end);
        } else {
            self.apply_span(format, u_start, u_end);
        }
        normalize_entities(&mut self.entities);
    }

    /// Serializes draft entities back into the typing markers the core
    /// `markup::parse` understands, so toolbar-applied formatting and input
    /// replacements survive the send path (which carries plain text only).
    /// Entities without a typing marker keep their text unless the wire
    /// format has an explicit link representation.
    pub fn markdown_text(&self) -> String {
        let text = self.text.as_str();
        // (byte offset, ordering at that boundary, marker). Telegram mentions
        // without usernames are represented as Markdown's tg://user link;
        // core's parser turns that link into MessageEntityMentionName.
        let mut events: Vec<(usize, u8, String)> = Vec::new();
        for entity in &self.entities {
            let Some((start, end)) = utf16_byte_range(text, entity.offset, entity.length)
            else {
                continue;
            };
            if entity.kind == "mentionName"
                && let Some(user_id) = entity.target.as_deref().and_then(|id| id.parse::<i64>().ok())
                && user_id > 0
            {
                events.push((start, 3, "[".to_owned()));
                events.push((end, 0, format!("](tg://user?id={user_id})")));
                continue;
            }
            if entity.kind == "textUrl"
                && let Some(url) = entity.target.as_deref().filter(|url| !url.is_empty())
            {
                let escaped_url = url.replace('\\', "\\\\").replace(')', "\\)");
                events.push((start, 3, "[".to_owned()));
                events.push((end, 0, format!("]({escaped_url})")));
                continue;
            }
            let Some(marker) = format_for_entity_kind(&entity.kind)
                .and_then(|format| format.marker())
            else {
                continue;
            };
            let opening = if entity.kind == "pre" {
                format!("{marker}{}\n", entity.target.as_deref().unwrap_or_default())
            } else {
                marker.to_owned()
            };
            events.push((start, 2, opening));
            events.push((end, 1, marker.to_owned()));
        }
        // At shared boundaries, close links before closing formatting, then
        // open formatting before opening links. This keeps nested markup valid.
        events.sort_by_key(|(offset, order, _)| (*offset, *order));
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        let mut inside_link = false;
        for (offset, order, marker) in events {
            let offset = offset.min(text.len());
            let chunk = &text[at..offset];
            if inside_link {
                for ch in chunk.chars() {
                    if matches!(ch, '\\' | '[' | ']' | '*' | '_' | '~' | '|' | '`') {
                        out.push('\\');
                    }
                    out.push(ch);
                }
            } else {
                out.push_str(chunk);
            }
            out.push_str(&marker);
            if order == 3 {
                inside_link = true;
            } else if order == 0 && marker.starts_with("](" ) {
                inside_link = false;
            }
            at = offset;
        }
        let tail = &text[at..];
        if inside_link {
            for ch in tail.chars() {
            if matches!(ch, '\\' | '[' | ']' | '*' | '_' | '~' | '|' | '`') {
                    out.push('\\');
                }
                out.push(ch);
            }
        } else {
            out.push_str(tail);
        }
        out
    }
}

/// Whether `before` ends inside a ``` block opened at the start of a line.
fn in_fence(before: &str) -> bool {
    before.lines().filter(|line| line.trim_start().starts_with("```")).count() % 2 == 1
}

/// Nearest opening `marker` pair closed at `at` (char slice provided): it
/// must sit at a word boundary and leave a non-empty span without newlines
/// that neither starts nor ends with a space.
fn opening_marker(chars: &[char], at: usize, marker: &str) -> Option<usize> {
    let marker_len = marker.chars().count();
    let marker_chars: Vec<char> = marker.chars().collect();
    if at < marker_len {
        return None;
    }
    let mut scan = at - marker_len;
    loop {
        if chars[scan..scan + marker_len] == marker_chars[..]
            && (scan == 0 || chars[scan - 1].is_whitespace())
            && at > scan + marker_len
            && !chars[scan + marker_len].is_whitespace()
            && !chars[at - 1].is_whitespace()
            && !chars[scan + marker_len..at].contains(&'\n')
        {
            return Some(scan);
        }
        if scan == 0 {
            return None;
        }
        scan -= 1;
    }
}

/// Whether the marker ends exactly at char position `at`.
fn at_marker(text: &str, at: usize, marker: &str) -> bool {
    let marker_len = marker.chars().count();
    if at < marker_len {
        return false;
    }
    let chars: Vec<char> = text.chars().collect();
    let at = at.min(chars.len());
    if at < marker_len {
        return false;
    }
    let marker_chars: Vec<char> = marker.chars().collect();
    chars[at - marker_len..at] == marker_chars[..]
}

/// Maps a UTF-16 entity range onto byte offsets of `text`.
fn utf16_byte_range(text: &str, offset: i32, length: i32) -> Option<(usize, usize)> {
    let mut units = 0_i32;
    let mut start = None;
    for (byte, ch) in text.char_indices() {
        if start.is_none() && units >= offset {
            start = Some(byte);
        }
        if units >= offset.checked_add(length)? {
            return Some((start?, byte));
        }
        units += ch.len_utf16() as i32;
    }
    Some((start?, text.len()))
}

pub fn normalize_url(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        String::new()
    } else if value.starts_with("https://") || value.starts_with("http://") {
        value.to_owned()
    } else {
        format!("https://{value}")
    }
}

fn sorted(range: (usize, usize)) -> (usize, usize) {
    if range.0 <= range.1 { range } else { (range.1, range.0) }
}

fn format_for_entity_kind(kind: &str) -> Option<Format> {
    match kind {
        "bold" => Some(Format::Bold),
        "italic" => Some(Format::Italic),
        "underline" => Some(Format::Underline),
        "strike" => Some(Format::Strike),
        "code" => Some(Format::Code),
        "pre" => Some(Format::Pre),
        "spoiler" => Some(Format::Spoiler),
        "textUrl" => Some(Format::Link),
        _ => None,
    }
}

fn char_to_byte(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map_or(text.len(), |(byte, _)| byte)
}

fn char_to_utf16(text: &str, index: usize) -> i32 {
    text.chars()
        .take(index)
        .map(char::len_utf16)
        .sum::<usize>() as i32
}

fn char_range_to_utf16(text: &str, start: usize, end: usize) -> (i32, i32) {
    let start = start.min(text.chars().count());
    let end = end.min(text.chars().count());
    (char_to_utf16(text, start), char_to_utf16(text, end))
}

fn changed_char_range(before: &str, after: &str) -> (usize, usize, usize) {
    let before_chars: Vec<char> = before.chars().collect();
    let after_chars: Vec<char> = after.chars().collect();
    let mut start = 0;
    while start < before_chars.len()
        && start < after_chars.len()
        && before_chars[start] == after_chars[start]
    {
        start += 1;
    }
    let mut suffix = 0;
    while suffix < before_chars.len() - start
        && suffix < after_chars.len() - start
        && before_chars[before_chars.len() - 1 - suffix]
            == after_chars[after_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }
    (
        start,
        before_chars.len() - suffix,
        after_chars.len() - suffix,
    )
}

fn is_covered(entities: &[Entity], kind: &str, start: i32, end: i32) -> bool {
    let mut ranges: Vec<_> = entities
        .iter()
        .filter(|entity| entity.kind == kind)
        .filter_map(|entity| {
            entity
                .offset
                .checked_add(entity.length)
                .map(|entity_end| (entity.offset, entity_end))
        })
        .collect();
    ranges.sort_unstable();
    let mut covered = start;
    for (range_start, range_end) in ranges {
        if range_end <= covered || range_start > covered {
            continue;
        }
        covered = covered.max(range_end);
        if covered >= end {
            return true;
        }
    }
    false
}

fn subtract_entity_range(entities: &mut Vec<Entity>, kind: &str, start: i32, end: i32) {
    let mut kept = Vec::new();
    for entity in entities.drain(..) {
        let entity_end = entity.offset.saturating_add(entity.length);
        if entity.kind != kind || entity_end <= start || entity.offset >= end {
            kept.push(entity);
            continue;
        }
        if entity.offset < start {
            let mut left = entity.clone();
            left.length = start - entity.offset;
            kept.push(left);
        }
        if entity_end > end {
            let mut right = entity;
            right.offset = end;
            right.length = entity_end - end;
            kept.push(right);
        }
    }
    *entities = kept;
}

fn normalize_entities(entities: &mut Vec<Entity>) {
    entities.retain(|entity| entity.length > 0 && entity.offset >= 0);
    entities.sort_by(|a, b| {
        (a.kind.as_str(), a.target.as_deref(), a.offset)
            .cmp(&(b.kind.as_str(), b.target.as_deref(), b.offset))
    });
    let mut merged: Vec<Entity> = Vec::with_capacity(entities.len());
    for entity in entities.drain(..) {
        if let Some(previous) = merged.last_mut()
            && previous.kind == entity.kind
            && previous.target == entity.target
            && previous.offset.saturating_add(previous.length) >= entity.offset
        {
            let end = entity.offset.saturating_add(entity.length);
            previous.length = previous
                .offset
                .saturating_add(previous.length)
                .max(end)
                - previous.offset;
        } else {
            merged.push(entity);
        }
    }
    merged.sort_by_key(|entity| (entity.offset, entity.length));
    *entities = merged;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str, cursor: usize) -> Draft {
        Draft {
            text: text.to_owned(),
            selection: (cursor, cursor),
            ..Default::default()
        }
    }

    fn entity(kind: &str, offset: i32, length: i32) -> Entity {
        Entity {
            kind: kind.to_owned(),
            offset,
            length,
            target: None,
        }
    }

    #[test]
    fn inserting_emoji_replaces_selection_and_keeps_surrounding_entities() {
        let mut draft = Draft {
            text: "a😀b".to_owned(),
            entities: vec![entity("bold", 0, 4)],
            selection: (1, 2),
            ..Default::default()
        };
        draft.insert_at_selection("🫶🏽");
        assert_eq!(draft.text, "a🫶🏽b");
        assert_eq!(draft.entities, [entity("bold", 0, 6)]);
        assert_eq!(draft.selection, (3, 3));
    }

    #[test]
    fn word_before_typed_markers_is_wrapped() {
        let mut draft = typed("olá**", 5);
        assert!(draft.consume_input_markers());
        assert_eq!(draft.text, "olá");
        assert_eq!(draft.entities, [entity("bold", 0, 3)]);
        assert_eq!(draft.selection, (3, 3));
    }

    #[test]
    fn typed_emoji_shortname_is_replaced() {
        let mut draft = typed("oi :smile:", 10);
        assert!(draft.consume_typed_emoji());
        assert_eq!(draft.text, "oi 😄");
        assert_eq!(draft.selection, (4, 4));

        // Unknown shortname stays as typed text.
        let mut draft = typed("oi :nope:", 9);
        assert!(!draft.consume_typed_emoji());
        assert_eq!(draft.text, "oi :nope:");

        // Only completes right at the caret, never rewrites history.
        let mut draft = typed(":smile: resto", 13);
        assert!(!draft.consume_typed_emoji());
        assert_eq!(draft.text, ":smile: resto");

        // URL-like colons don't resolve.
        let mut draft = typed("http://a", 8);
        assert!(!draft.consume_typed_emoji());

        // Works after multibyte text (char indices, not bytes).
        let mut draft = typed("🫶 :+1:", 8);
        assert!(draft.consume_typed_emoji());
        assert_eq!(draft.text, "🫶 👍");
        assert_eq!(draft.selection, (3, 3));
    }

    #[test]
    fn closing_pair_wraps_the_opened_span() {
        let mut draft = typed("**negrito forte", 15);
        assert!(!draft.consume_input_markers());
        draft.text.push_str("**");
        draft.selection = (17, 17);
        assert!(draft.consume_input_markers());
        assert_eq!(draft.text, "negrito forte");
        assert_eq!(draft.entities, [entity("bold", 0, 13)]);
        assert_eq!(draft.markdown_text(), "**negrito forte**");
    }

    #[test]
    fn spoiler_and_inline_code_markers_wrap() {
        let mut draft = typed("olá ||segredo||", 15);
        assert!(draft.consume_input_markers());
        assert_eq!(draft.text, "olá segredo");
        assert_eq!(draft.entities, [entity("spoiler", 4, 7)]);

        let mut draft = typed("`valor`", 7);
        assert!(draft.consume_input_markers());
        assert_eq!(draft.text, "valor");
        assert_eq!(draft.entities, [entity("code", 0, 5)]);
    }

    #[test]
    fn a_fence_can_be_typed_one_backtick_at_a_time() {
        let mut draft = typed("oi\n", 3);
        for ch in "```rust\nlet a;\n```".chars() {
            draft.text.push(ch);
            let end = draft.text.chars().count();
            draft.selection = (end, end);
            assert!(!draft.consume_input_markers(), "{:?}", draft.text);
        }
        assert_eq!(draft.text, "oi\n```rust\nlet a;\n```");
    }

    #[test]
    fn a_code_block_drops_formatting_and_markdown_keeps_what_it_can_write() {
        for (language, kept) in [("rust", vec!["pre"]), ("md", vec!["bold", "pre"])] {
            let mut draft = typed("abc def", 0);
            draft.entities = vec![entity("bold", 0, 3), entity("italic", 4, 3)];
            draft.selection = (0, 7);
            draft.set_code_block(Some(language));
            let kinds: Vec<&str> = draft.entities.iter().map(|entity| entity.kind.as_str()).collect();
            assert_eq!(kinds, kept);
        }
    }

    #[test]
    fn triple_backtick_toggles_pre_over_the_selection() {
        let mut draft = typed("linha de código```", 18);
        draft.selection = (0, 18);
        assert!(draft.consume_input_markers());
        assert_eq!(draft.text, "linha de código");
        assert_eq!(draft.entities, [entity("pre", 0, 15)]);

        // Typing ``` again over the covered selection removes the block.
        draft.text.push_str("```");
        draft.selection = (0, 18);
        assert!(draft.consume_input_markers());
        assert!(draft.entities.is_empty());
    }

    #[test]
    fn pre_block_wraps_from_the_line_start() {
        let mut draft = typed("passo 1\ncódigo aqui```", 22);
        assert!(draft.consume_input_markers());
        assert_eq!(draft.text, "passo 1\ncódigo aqui");
        assert_eq!(draft.entities, [entity("pre", 8, 11)]);
    }

    #[test]
    fn a_typed_fence_stays_as_typed() {
        for text in ["```rust", "```md\n**a**", "```md\n# a\nb```", "```rust\nfn a() {}\n```"] {
            let mut draft = typed(text, text.chars().count());
            assert!(!draft.consume_input_markers(), "{text}");
            assert_eq!(draft.text, text);
        }
    }

    #[test]
    fn a_code_block_keeps_its_first_line_and_language_on_the_wire() {
        let mut draft = typed("olá\nmundo", 9);
        draft.entities = vec![entity("pre", 0, 9)];
        assert_eq!(draft.markdown_text(), "```\nolá\nmundo```");
        draft.entities[0].target = Some("rust".into());
        assert_eq!(draft.markdown_text(), "```rust\nolá\nmundo```");
        assert_eq!(rustgram_core::markup::parse(&draft.markdown_text()).0, draft.text);
    }

    #[test]
    fn markdown_text_serializes_entities_to_wire_markers() {
        let mut draft = typed("texto simples", 13);
        draft.entities = vec![entity("bold", 0, 5), entity("spoiler", 6, 7)];
        assert_eq!(draft.markdown_text(), "**texto** ||simples||");
        // Underline and links have no text marker and keep their text bare.
        draft.entities.push(entity("underline", 6, 7));
        assert_eq!(draft.markdown_text(), "**texto** ||simples||");
    }

    #[test]
    fn id_mention_round_trips_as_telegram_mention_name() {
        let mut draft = typed("Oi @A", 5);
        draft.replace_with_mention((3, 5), "Ána ", 3, 123);

        assert_eq!(draft.text, "Oi Ána ");
        assert_eq!(draft.markdown_text(), "Oi [Ána](tg://user?id=123) ");
    }

    #[test]
    fn id_mention_keeps_other_formatting_in_the_wire_text() {
        let mut draft = typed("Oi Ána", 6);
        draft.entities = vec![Entity {
            kind: "mentionName".to_owned(),
            offset: 3,
            length: 3,
            target: Some("123".to_owned()),
        }, entity("bold", 0, 2)];

        assert_eq!(draft.markdown_text(), "**Oi** [Ána](tg://user?id=123)");
    }

    #[test]
    fn text_url_entity_survives_the_wire_text_and_escapes_closing_parenthesis() {
        let mut draft = typed("😀 clique aqui", 13);
        draft.entities.push(Entity {
            kind: "textUrl".to_owned(),
            offset: 3,
            length: 11,
            target: Some("https://example.test/a)b".to_owned()),
        });

        assert_eq!(
            draft.markdown_text(),
            "😀 [clique aqui](https://example.test/a\\)b)"
        );
    }

    #[test]
    fn link_dialog_label_replaces_the_selection() {
        let mut draft = typed("clique aqui depois", 18);
        draft.apply_link("exemplo.com", "página", (0, 11));
        assert_eq!(draft.text, "página depois");
        assert_eq!(draft.entities.len(), 1);
        assert_eq!(draft.entities[0].kind, "textUrl");
        assert_eq!(
            draft.entities[0].target.as_deref(),
            Some("https://exemplo.com")
        );
        // The same label as the selection keeps the text untouched.
        let mut draft = typed("clique aqui", 11);
        draft.apply_link("exemplo.com", "clique aqui", (0, 11));
        assert_eq!(draft.text, "clique aqui");
        assert_eq!(draft.entities[0].length, 11);
    }

    #[test]
    fn toolbar_spoiler_toggle_uses_the_spoiler_entity() {
        let mut draft = typed("segredo", 7);
        draft.selection = (0, 7);
        draft.toggle(Format::Spoiler);
        assert_eq!(draft.entities, [entity("spoiler", 0, 7)]);
        assert!(draft.is_active(Format::Spoiler));
        draft.toggle(Format::Spoiler);
        assert!(draft.entities.is_empty());
        assert!(!draft.is_active(Format::Spoiler));
    }
}

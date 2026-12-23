//! CommonMark for ```` ```md ```` blocks: the block is sent as text with
//! native entities, so every Telegram app shows it formatted.

use grammers_client::tl::{enums::MessageEntity, types as t};
use crate::store::chats::Entity;
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

#[derive(Default)]
struct Writer {
    out: String,
    entities: Vec<MessageEntity>,
    /// Line breaks owed before the next text.
    breaks: usize,
}

impl Writer {
    fn units(&self) -> i32 {
        self.out.encode_utf16().count() as i32
    }

    /// Pays the owed line breaks and tells where the next text starts.
    fn start(&mut self) -> i32 {
        if !self.out.is_empty() {
            let have = self.out.len() - self.out.trim_end_matches('\n').len();
            self.out.extend(std::iter::repeat_n('\n', self.breaks.saturating_sub(have)));
        }
        self.breaks = 0;
        self.units()
    }

    fn text(&mut self, text: &str) {
        self.start();
        self.out.push_str(text);
    }

    fn mark(&mut self, start: i32, entity: impl FnOnce(i32, i32) -> MessageEntity) {
        let length = self.units() - start;
        if length > 0 {
            self.entities.push(entity(start, length));
        }
    }
}

/// The plain text of `source` and its entities (UTF-16 offsets).
pub(crate) fn convert(source: &str) -> (String, Vec<MessageEntity>) {
    let mut w = Writer::default();
    let mut open: Vec<i32> = Vec::new();
    // Next number of each open list, `None` for bullets.
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut targets: Vec<String> = Vec::new();
    let mut language = String::new();
    let mut table: Vec<Vec<String>> = Vec::new();
    let mut in_table = false;
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES;
    for event in Parser::new_ext(source, options) {
        // Telegram has no tables: the cells become aligned columns of code.
        if in_table {
            match event {
                Event::Start(Tag::TableHead | Tag::TableRow) => table.push(Vec::new()),
                Event::Start(Tag::TableCell) => {
                    if let Some(row) = table.last_mut() {
                        row.push(String::new());
                    }
                }
                Event::Text(text) | Event::Code(text) | Event::Html(text) | Event::InlineHtml(text) => {
                    if let Some(cell) = table.last_mut().and_then(|row| row.last_mut()) {
                        cell.push_str(&text);
                    }
                }
                Event::End(TagEnd::Table) => {
                    in_table = false;
                    let start = w.start();
                    w.out.push_str(&columns(&table));
                    w.mark(start, |offset, length| {
                        t::MessageEntityPre { offset, length, language: String::new() }.into()
                    });
                    w.breaks = 2;
                }
                _ => {}
            }
            continue;
        }
        match event {
            Event::Start(Tag::Table(_)) => {
                in_table = true;
                table.clear();
            }
            Event::Start(Tag::List(first)) => {
                w.breaks = w.breaks.max(1);
                lists.push(first);
            }
            Event::Start(Tag::Item) => {
                w.breaks = w.breaks.max(1);
                let indent = "  ".repeat(lists.len().saturating_sub(1));
                let bullet = match lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{indent}{}. ", *number - 1)
                    }
                    _ => format!("{indent}• "),
                };
                w.text(&bullet);
            }
            Event::Start(tag) => {
                match tag {
                    Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                        targets.push(dest_url.into_string());
                    }
                    Tag::CodeBlock(CodeBlockKind::Fenced(info)) => {
                        language = info.split_whitespace().next().unwrap_or_default().to_owned();
                    }
                    Tag::CodeBlock(CodeBlockKind::Indented) => language.clear(),
                    _ => {}
                }
                open.push(w.start());
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
                w.breaks = if lists.is_empty() { 2 } else { 1 };
            }
            Event::End(TagEnd::Item) => w.breaks = 1,
            Event::End(tag) => {
                let start = open.pop().unwrap_or_default();
                match tag {
                    TagEnd::Paragraph | TagEnd::HtmlBlock => {
                        w.breaks = if lists.is_empty() { 2 } else { 1 };
                    }
                    TagEnd::Heading(_) => {
                        w.mark(start, |offset, length| t::MessageEntityBold { offset, length }.into());
                        w.breaks = 2;
                    }
                    TagEnd::Strong => {
                        w.mark(start, |offset, length| t::MessageEntityBold { offset, length }.into());
                    }
                    TagEnd::Emphasis => {
                        w.mark(start, |offset, length| t::MessageEntityItalic { offset, length }.into());
                    }
                    TagEnd::Strikethrough => {
                        w.mark(start, |offset, length| t::MessageEntityStrike { offset, length }.into());
                    }
                    TagEnd::BlockQuote(_) => {
                        w.mark(start, |offset, length| {
                            t::MessageEntityBlockquote { collapsed: false, offset, length }.into()
                        });
                        w.breaks = 2;
                    }
                    TagEnd::CodeBlock => {
                        w.out.truncate(w.out.trim_end_matches('\n').len());
                        let language = std::mem::take(&mut language);
                        w.mark(start, |offset, length| {
                            t::MessageEntityPre { offset, length, language }.into()
                        });
                        w.breaks = 2;
                    }
                    TagEnd::Link | TagEnd::Image => {
                        let url = targets.pop().unwrap_or_default();
                        if let Some(user_id) =
                            url.strip_prefix("tg://user?id=").and_then(|id| id.parse().ok())
                        {
                            w.mark(start, |offset, length| {
                                t::MessageEntityMentionName { offset, length, user_id }.into()
                            });
                        } else if crate::markup::valid_link_target(&url) {
                            w.mark(start, |offset, length| {
                                t::MessageEntityTextUrl { offset, length, url }.into()
                            });
                        } else if !url.is_empty() {
                            w.text(&format!(" ({url})"));
                        }
                    }
                    _ => {}
                }
            }
            Event::Code(code) => {
                let start = w.start();
                w.out.push_str(&code);
                w.mark(start, |offset, length| t::MessageEntityCode { offset, length }.into());
            }
            Event::SoftBreak | Event::HardBreak => w.text("\n"),
            Event::Rule => {
                w.text("———");
                w.breaks = 2;
            }
            Event::TaskListMarker(done) => {
                if w.out.ends_with("• ") {
                    w.out.truncate(w.out.len() - "• ".len());
                }
                w.text(if done { "☑ " } else { "☐ " });
            }
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => w.text(&text),
            _ => {}
        }
    }
    (w.out, w.entities)
}

/// Where the formatting of `source` lies, for an editor that shows it while
/// the marks stay in the text. Kinds as in `Entity`, plus "heading1".."heading6".
pub fn spans(source: &str) -> Vec<Entity> {
    let units = |byte: usize| source[..byte].encode_utf16().count() as i32;
    Parser::new_ext(source, Options::ENABLE_STRIKETHROUGH)
        .into_offset_iter()
        .filter_map(|(event, range)| {
            let mut target = None;
            let kind = match event {
                Event::Start(Tag::Heading { level, .. }) => format!("heading{}", level as u8),
                Event::Start(Tag::Strong) => "bold".to_owned(),
                Event::Start(Tag::Emphasis) => "italic".to_owned(),
                Event::Start(Tag::Strikethrough) => "strike".to_owned(),
                Event::Start(Tag::BlockQuote(_)) => "quote".to_owned(),
                Event::Start(Tag::CodeBlock(_)) => "pre".to_owned(),
                Event::Code(_) => "code".to_owned(),
                Event::Start(Tag::Link { dest_url, .. }) => {
                    target = Some(dest_url.into_string());
                    "textUrl".to_owned()
                }
                _ => return None,
            };
            let offset = units(range.start);
            Some(Entity { kind, offset, length: units(range.end) - offset, target })
        })
        .collect()
}

fn columns(rows: &[Vec<String>]) -> String {
    let count = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..count)
        .map(|at| rows.iter().filter_map(|row| row.get(at)).map(|cell| cell.chars().count()).max().unwrap_or(0))
        .collect();
    rows.iter()
        .map(|row| {
            let line: Vec<String> =
                row.iter().zip(&widths).map(|(cell, width)| format!("{cell:<width$}")).collect();
            line.join(" │ ").trim_end().to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_article_is_markdown_as_a_whole_and_shows_its_marks() {
        let source = "# Ação\n\nUm **forte** e `x`.\n\n```\ncode\n```\n\nfim";
        let (text, entities) = crate::markup::parse(&format!("{}{source}", crate::markup::ARTICLE));
        assert_eq!(text, "Ação\n\nUm forte e x.\n\ncode\n\nfim");
        assert_eq!(entities.len(), 4, "{entities:?}");
        let units: Vec<u16> = source.encode_utf16().collect();
        let shown: Vec<_> = spans(source)
            .into_iter()
            .map(|span| {
                let range = span.offset as usize..(span.offset + span.length) as usize;
                (span.kind, String::from_utf16(&units[range]).unwrap().trim_end().to_owned())
            })
            .collect();
        let shown: Vec<_> = shown.iter().map(|(kind, text)| (kind.as_str(), text.as_str())).collect();
        assert_eq!(shown, [("heading1", "# Ação"), ("bold", "**forte**"), ("code", "`x`"), ("pre", "```\ncode\n```")]);
    }
}

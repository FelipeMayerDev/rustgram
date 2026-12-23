//! Colours for the code blocks that name their language.
// ponytail: one tokenizer and one keyword list for every language; use syntect
// if a language needs its real grammar (it adds megabytes to the binary).

use egui::Color32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Plain,
    Keyword,
    Text,
    Number,
    Comment,
    /// Functions, and the keys of data formats.
    Name,
    Type,
    Added,
    Removed,
}

impl Token {
    /// `None` keeps the plain code colour.
    pub fn color(self, dark: bool) -> Option<Color32> {
        let (on_dark, on_light) = match self {
            Self::Plain => return None,
            Self::Keyword => (0xC792EA, 0x8E24AA),
            Self::Text | Self::Added => (0xA5D6A7, 0x2E6B2F),
            Self::Number => (0xF7A072, 0xA04000),
            Self::Comment => (0x9AA5B1, 0x5F6670),
            Self::Name => (0x82B8FF, 0x1F4FBF),
            Self::Type => (0xFFD479, 0x7A5200),
            Self::Removed => (0xFF9A9A, 0xB3261E),
        };
        let rgb: u32 = if dark { on_dark } else { on_light };
        Some(Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
    }
}

const KEYWORDS: &str = " abstract and as assert async await begin bool boolean break byte case catch chan char class const constexpr continue crate def default defer del delete do done double dyn echo elif else elseif end enum esac except export extends extern false False fi final finally float fn for foreach from func function global go goto if impl implements import in instanceof int interface is lambda let local long loop match mod module move mut namespace new nil None nonlocal not null nullptr operator or override package pass private protected pub public raise range readonly ref require return self Self short signed sizeof static str string struct super switch template then this throw throws trait true True try type typedef typeof undefined union unsafe unsigned until use using val var virtual void volatile when where while with yield ";
const SQL: &str = " add all alter and as asc begin between by case commit constraint create cross default delete desc distinct drop else end exists false foreign from full group having in index inner insert into is join key left like limit not null offset on or order outer primary references returning right rollback select set table then true union unique update using values view when where with ";
const CONSTANTS: &str = " true false null yes no on off ";

#[derive(PartialEq)]
enum Family {
    Code,
    Sql,
    /// JSON, YAML, TOML and CSS: `key: value`.
    Data,
    Markup,
}

/// Cuts `code` into consecutive pieces and tells what each one is.
pub fn highlight<'a>(code: &'a str, language: &str) -> Vec<(&'a str, Token)> {
    let language = language.to_ascii_lowercase();
    let (family, comments): (Family, &[&str]) = match language.as_str() {
        "" | "text" | "txt" | "plain" | "plaintext" | "md" | "markdown" | "log" => {
            return vec![(code, Token::Plain)];
        }
        "diff" | "patch" => {
            return code
                .split_inclusive('\n')
                .map(|line| {
                    let token = match line.as_bytes()[0] {
                        b'+' => Token::Added,
                        b'-' => Token::Removed,
                        b'@' => Token::Name,
                        _ => Token::Plain,
                    };
                    (line, token)
                })
                .collect();
        }
        "json" | "jsonc" | "json5" => (Family::Data, &["//"]),
        "yaml" | "yml" | "toml" | "ini" | "conf" | "env" | "properties" => (Family::Data, &["#"]),
        "css" | "scss" | "less" => (Family::Data, &[]),
        "html" | "xml" | "svg" | "vue" => (Family::Markup, &[]),
        "sql" | "psql" | "postgresql" | "mysql" | "sqlite" | "plpgsql" => (Family::Sql, &["--"]),
        "lua" | "haskell" | "hs" | "elm" | "ada" => (Family::Code, &["--"]),
        "lisp" | "clojure" | "clj" | "scheme" | "asm" | "nasm" => (Family::Code, &[";"]),
        "python" | "py" | "sh" | "bash" | "zsh" | "fish" | "shell" | "console" | "ruby" | "rb"
        | "perl" | "pl" | "r" | "make" | "makefile" | "dockerfile" | "docker" | "nix" | "elixir"
        | "ex" | "exs" | "julia" | "jl" | "cmake" | "tcl" | "powershell" | "ps1" => {
            (Family::Code, &["#"])
        }
        "php" => (Family::Code, &["//", "#"]),
        _ => (Family::Code, &["//"]),
    };
    let slashes = comments.contains(&"//") || language.contains("ss") || family == Family::Sql;
    let hyphens = matches!(language.as_str(), "css" | "scss" | "less" | "yaml" | "yml" | "toml")
        || family == Family::Markup;
    let word = |c: char| c.is_alphanumeric() || c == '_' || (hyphens && c == '-');

    let mut pieces: Vec<(&str, Token)> = Vec::new();
    let mut plain = 0;
    let mut at = 0;
    while let Some(c) = code[at..].chars().next() {
        let rest = &code[at..];
        let before = code[..at].chars().next_back();
        let to = |end: Option<usize>| end.unwrap_or(rest.len());
        let line = to(rest.find('\n'));
        let (length, token) = if comments.iter().any(|mark| rest.starts_with(mark))
            // `$#`, `a#b` and `http://` are not comments.
            && before.is_none_or(|b| b.is_whitespace() || (c != '#' && b != ':'))
        {
            (line, Token::Comment)
        } else if slashes && rest.starts_with("/*") {
            (to(rest.find("*/").map(|end| end + 2)), Token::Comment)
        } else if family == Family::Markup && rest.starts_with("<!--") {
            (to(rest.find("-->").map(|end| end + 3)), Token::Comment)
        } else if rest.starts_with("\"\"\"") || (language.starts_with("py") && rest.starts_with("'''")) {
            (to(rest[3..].find(&rest[..3]).map(|end| end + 6)), Token::Text)
        } else if let Some(length) = quoted(rest, &language)
            .filter(|_| family != Family::Markup || before == Some('='))
        {
            let key = family == Family::Data && rest[length..].trim_start().starts_with(':');
            (length, if key { Token::Name } else { Token::Text })
        } else if c.is_ascii_digit() {
            let end = rest.char_indices().find(|&(at, c)| {
                !(c.is_ascii_alphanumeric() || c == '_'
                    || (c == '.' && rest[at + 1..].starts_with(|c: char| c.is_ascii_digit())))
            });
            (to(end.map(|(at, _)| at)), Token::Number)
        } else if word(c) {
            let end = to(rest.find(|c| !word(c)));
            let (name, after) = rest.split_at(end);
            let listed = |list: &str, name: &str| list.contains(&format!(" {name} "));
            let token = match family {
                Family::Data if after.trim_start_matches(' ').starts_with([':', '=']) => Token::Name,
                Family::Data if listed(CONSTANTS, name) => Token::Keyword,
                Family::Data => Token::Plain,
                Family::Markup if matches!(before, Some('<' | '/')) => Token::Keyword,
                Family::Markup if after.starts_with('=') => Token::Name,
                Family::Markup => Token::Plain,
                Family::Sql if listed(SQL, &name.to_ascii_lowercase()) => Token::Keyword,
                Family::Code if listed(KEYWORDS, name) => Token::Keyword,
                _ if after.starts_with('(') || after.starts_with("!(") => Token::Name,
                Family::Code if c.is_uppercase() && name.contains(char::is_lowercase) => Token::Type,
                _ => Token::Plain,
            };
            (end, token)
        } else {
            (c.len_utf8(), Token::Plain)
        };
        if token != Token::Plain {
            if plain < at {
                pieces.push((&code[plain..at], Token::Plain));
            }
            pieces.push((&rest[..length], token));
            plain = at + length;
        }
        at += length;
    }
    if plain < code.len() {
        pieces.push((&code[plain..], Token::Plain));
    }
    pieces
}

/// Length of the string literal `rest` starts with. It has to close on its
/// line, except for backticks, so apostrophes and lifetimes stay plain.
fn quoted(rest: &str, language: &str) -> Option<usize> {
    let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\'' | '`'))?;
    let mut escaped = false;
    for (at, c) in rest.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote {
            let lifetime = quote == '\''
                && matches!(language, "rust" | "rs")
                && !rest[1..].starts_with('\\')
                && rest[1..at].chars().count() != 1;
            return (!lifetime).then_some(at + 1);
        } else if c == '\n' && quote != '`' {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(code: &str, language: &str) -> Vec<(String, Token)> {
        let pieces = highlight(code, language);
        assert_eq!(pieces.iter().map(|piece| piece.0).collect::<String>(), code, "{language}");
        pieces
            .into_iter()
            .filter(|piece| piece.1 != Token::Plain)
            .map(|(text, token)| (text.to_owned(), token))
            .collect()
    }

    fn list(items: &[(&str, Token)]) -> Vec<(String, Token)> {
        items.iter().map(|(text, token)| ((*text).to_owned(), *token)).collect()
    }

    #[test]
    fn colours_the_common_languages() {
        use Token::*;
        assert_eq!(
            found("fn f<'a>(x: &'a str) -> Vec { println!(\"é // {}\", 'b', 1.5); } // fim", "rust"),
            list(&[("fn", Keyword), ("str", Keyword), ("Vec", Type), ("println", Name),
                ("\"é // {}\"", Text), ("'b'", Text), ("1.5", Number), ("// fim", Comment)])
        );
        assert_eq!(
            found("def f(a): # oi\n    return 'x' + \"\"\"a\nb\"\"\"", "python"),
            list(&[("def", Keyword), ("f", Name), ("# oi", Comment), ("return", Keyword),
                ("'x'", Text), ("\"\"\"a\nb\"\"\"", Text)])
        );
        assert_eq!(
            found("{\"a\": \"b\", \"c\": [1, true]}", "json"),
            list(&[("\"a\"", Name), ("\"b\"", Text), ("\"c\"", Name), ("1", Number), ("true", Keyword)])
        );
        assert_eq!(
            found("SELECT id FROM t -- x", "SQL"),
            list(&[("SELECT", Keyword), ("FROM", Keyword), ("-- x", Comment)])
        );
        assert_eq!(
            found("<a href=\"x\">don't</a>", "html"),
            list(&[("a", Keyword), ("href", Name), ("\"x\"", Text), ("a", Keyword)])
        );
        assert_eq!(found("+a\n-b\n c", "diff"), list(&[("+a\n", Added), ("-b\n", Removed)]));
        assert!(found("let it be 1", "").is_empty());
    }

    #[test]
    fn unfinished_code_is_kept_whole() {
        for language in ["rust", "python", "js", "css", "html", "yaml", "sql", "diff", "json"] {
            for code in ["", "\n", "\"", "'''", "`a\nb", "/* ç", "<!-- 😀", "a: 'b", "1.", "\\", "😀(é"] {
                found(code, language);
            }
        }
    }
}

//! Real-time Omarchy theme synchronization for Rustgram (`V1` and `Visual V2`).
//!
//! This module is intentionally self-contained (zero extra crate dependencies)
//! and serves as the shared integration surface for both UI layouts and the
//! themes worker:
//!
//! - **Path resolution** ([`OmarchyPaths`]): reads
//!   `$XDG_STATE_HOME/omarchy/current/theme/colors.toml` (defaulting to
//!   `~/.local/state/omarchy/current/theme/colors.toml`) with compatibility
//!   fallback to `$XDG_CONFIG_HOME/omarchy/current/theme/colors.toml`
//!   (`~/.config/omarchy/current/theme/colors.toml`), plus `theme.generation`.
//! - **Strict read-only parsing** ([`parse_colors_toml`], [`load_from_paths`]):
//!   parses `mode`, `background`, `foreground`, `accent`, `selection`, `muted`,
//!   and semantic/ANSI colors without ever modifying Omarchy files. Malformed
//!   or partial writes return an error so callers preserve the last valid
//!   palette.
//! - **Theme derivation** ([`apply_to_theme`], [`v2_glass_fill`],
//!   [`v2_wallpaper_gradient`]): maps an [`OmarchyPalette`] into Rustgram's
//!   full [`Theme`] token set for both Classic V1 and Visual V2 while
//!   preserving typography, metrics, and user interface scale.
//! - **Event-driven Linux watcher** ([`OmarchyWatcher`]): uses Linux `inotify`
//!   + `poll` with a `UnixStream` stop channel — zero idle polling, burst
//!   coalescing, atomic directory/symlink swap detection, and clean join on
//!   drop.

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "linux"))]
use std::sync::mpsc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use eframe::egui::Color32;

use crate::theme::{Palette, PhotoMenuStyle, SidebarIconsStyle, Theme, TooltipStyle};

/// Default burst-coalescing window applied after an `inotify` event arrives.
pub const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(45);

/// Light/dark polarity reported by Omarchy's `colors.toml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OmarchyMode {
    Dark,
    Light,
}

impl OmarchyMode {
    /// Returns `true` when the active Omarchy theme is dark.
    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }

    /// Localized label for UI status copy.
    pub fn label(self, english: bool) -> &'static str {
        match (self, english) {
            (Self::Dark, false) => "Escuro",
            (Self::Light, false) => "Claro",
            (Self::Dark, true) => "Dark",
            (Self::Light, true) => "Light",
        }
    }
}

/// Optional semantic and ANSI colors parsed from Omarchy's `colors.toml`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OmarchySemanticColors {
    pub danger: Option<Color32>,
    pub warning: Option<Color32>,
    pub success: Option<Color32>,
    pub info: Option<Color32>,
    pub secondary_accent: Option<Color32>,
    pub surface: Option<Color32>,
    pub surface_alt: Option<Color32>,
    pub border: Option<Color32>,
    pub cursor: Option<Color32>,
    pub ansi: [Option<Color32>; 16],
}

impl OmarchySemanticColors {
    /// Resolves danger/error color (`danger`/`error`/`red` -> bright red -> red -> fallback).
    pub fn danger_or(&self, fallback: Color32) -> Color32 {
        self.danger
            .or(self.ansi[9])
            .or(self.ansi[1])
            .unwrap_or(fallback)
    }

    /// Resolves success/online color (`success`/`green` -> bright green -> green -> fallback).
    pub fn success_or(&self, fallback: Color32) -> Color32 {
        self.success
            .or(self.ansi[10])
            .or(self.ansi[2])
            .unwrap_or(fallback)
    }

    /// Resolves warning/connecting color (`warning`/`yellow` -> bright yellow -> yellow -> fallback).
    pub fn warning_or(&self, fallback: Color32) -> Color32 {
        self.warning
            .or(self.ansi[11])
            .or(self.ansi[3])
            .unwrap_or(fallback)
    }

    /// Resolves info/link color (`info`/`blue`/`cyan` -> bright blue/cyan -> fallback).
    pub fn info_or(&self, fallback: Color32) -> Color32 {
        self.info
            .or(self.ansi[12])
            .or(self.ansi[4])
            .or(self.ansi[14])
            .or(self.ansi[6])
            .unwrap_or(fallback)
    }

    /// Resolves secondary accent color (`secondary_accent`/`magenta` -> bright magenta -> fallback).
    pub fn secondary_accent_or(&self, fallback: Color32) -> Color32 {
        self.secondary_accent
            .or(self.ansi[13])
            .or(self.ansi[5])
            .unwrap_or(fallback)
    }
}

/// Validated Omarchy palette snapshot parsed from `colors.toml` and optional `theme.generation`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OmarchyPalette {
    pub mode: OmarchyMode,
    pub background: Color32,
    pub foreground: Color32,
    pub accent: Color32,
    pub selection: Color32,
    pub muted: Color32,
    pub semantic: OmarchySemanticColors,
    pub generation: Option<String>,
}

/// Runtime sync status surfaced to settings UI without mutating the last valid palette.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum OmarchySyncStatus {
    #[default]
    Inactive,
    Manual,
    Synced {
        auto_detected: bool,
    },
    MissingPreservingLastValid,
    InvalidPreservingLastValid(String),
    WaitingForTheme,
    UnsupportedPlatform,
}

/// Errors returned while parsing an Omarchy `colors.toml` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OmarchyParseError {
    EmptyFile,
    MalformedLine { line: usize },
    UnclosedQuote { line: usize },
    InvalidMode { line: usize, value: String },
    InvalidColor { line: usize, key: String, value: String },
    MissingRequiredKey(&'static str),
}

impl fmt::Display for OmarchyParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyFile => write!(f, "colors.toml está vazio"),
            Self::MalformedLine { line } => write!(f, "linha malformada na linha {line}"),
            Self::UnclosedQuote { line } => write!(f, "aspas não fechadas na linha {line}"),
            Self::InvalidMode { line, value } => {
                write!(f, "valor de mode inválido na linha {line}: {value}")
            }
            Self::InvalidColor { line, key, value } => {
                write!(f, "cor inválida para {key} na linha {line}: {value}")
            }
            Self::MissingRequiredKey(key) => {
                write!(f, "chave obrigatória ausente em colors.toml: {key}")
            }
        }
    }
}

impl std::error::Error for OmarchyParseError {}

/// Filesystem search roots for Omarchy's `current` theme directory.
///
/// Primary location: `$XDG_STATE_HOME/omarchy/current`
/// (default `~/.local/state/omarchy/current`).
/// Compatibility fallback: `$XDG_CONFIG_HOME/omarchy/current`
/// (default `~/.config/omarchy/current`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OmarchyPaths {
    pub primary_current_dir: PathBuf,
    pub compat_current_dir: Option<PathBuf>,
}

impl OmarchyPaths {
    /// Resolves Omarchy paths from the current process environment.
    pub fn from_env() -> Self {
        let xdg_state = std::env::var_os("XDG_STATE_HOME");
        let xdg_config = std::env::var_os("XDG_CONFIG_HOME");
        let home = std::env::var_os("HOME");
        Self::resolve_from(
            xdg_state.as_deref(),
            xdg_config.as_deref(),
            home.as_deref(),
        )
    }

    /// Pure path resolver used both in production and deterministic offline tests.
    pub fn resolve_from(
        xdg_state_home: Option<&OsStr>,
        xdg_config_home: Option<&OsStr>,
        home: Option<&OsStr>,
    ) -> Self {
        let non_empty = |value: Option<&OsStr>| -> Option<PathBuf> {
            value
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let home_dir = non_empty(home).or_else(dirs::home_dir);

        let state_base = non_empty(xdg_state_home)
            .or_else(|| home_dir.as_ref().map(|h| h.join(".local").join("state")))
            .unwrap_or_else(|| PathBuf::from(".local/state"));
        let config_base = non_empty(xdg_config_home)
            .or_else(|| home_dir.as_ref().map(|h| h.join(".config")));

        let primary_current_dir = state_base.join("omarchy").join("current");
        let compat_current_dir = config_base
            .map(|dir| dir.join("omarchy").join("current"))
            .filter(|compat| compat != &primary_current_dir);

        Self {
            primary_current_dir,
            compat_current_dir,
        }
    }

    /// Creates a single-root configuration pointing at `current_dir` (e.g. `<tmp>/omarchy/current`).
    pub fn from_current_dir(current_dir: PathBuf) -> Self {
        Self {
            primary_current_dir: current_dir,
            compat_current_dir: None,
        }
    }

    /// Creates a two-root configuration with explicit primary and compatibility `current` dirs.
    pub fn with_compat(primary_current_dir: PathBuf, compat_current_dir: PathBuf) -> Self {
        let compat = (compat_current_dir != primary_current_dir).then_some(compat_current_dir);
        Self {
            primary_current_dir,
            compat_current_dir: compat,
        }
    }

    /// Ordered candidate `.../omarchy/current` directories (primary first, compat fallback second).
    pub fn candidate_current_dirs(&self) -> Vec<PathBuf> {
        let mut out = Vec::with_capacity(2);
        out.push(self.primary_current_dir.clone());
        if let Some(compat) = &self.compat_current_dir
            && compat != &self.primary_current_dir
        {
            out.push(compat.clone());
        }
        out
    }

    /// Returns `<current_dir>/theme/colors.toml`.
    pub fn colors_file_in(current_dir: &Path) -> PathBuf {
        current_dir.join("theme").join("colors.toml")
    }

    /// Returns candidate `theme.generation` locations in `<current_dir>`.
    pub fn generation_files_in(current_dir: &Path) -> [PathBuf; 2] {
        [
            current_dir.join("theme.generation"),
            current_dir.join("theme").join("theme.generation"),
        ]
    }

    /// Returns `true` if a `colors.toml` file exists in either primary or compat root.
    pub fn has_any_colors_file(&self) -> bool {
        self.candidate_current_dirs()
            .into_iter()
            .any(|dir| Self::colors_file_in(&dir).is_file())
    }
}

/// Result of attempting to load Omarchy's active palette from disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadOutcome {
    Loaded(OmarchyPalette),
    Missing,
    Invalid(String),
}

/// Loads and validates `colors.toml` (and optional `theme.generation`) from `paths`.
///
/// Primary (`XDG_STATE_HOME`) takes precedence over the `~/.config` compatibility
/// fallback. If the primary file exists but is currently invalid (e.g. partial
/// write), returns [`LoadOutcome::Invalid`] instead of silently falling back to a
/// stale compat file.
pub fn load_from_paths(paths: &OmarchyPaths) -> LoadOutcome {
    let mut first_error: Option<String> = None;
    for current_dir in paths.candidate_current_dirs() {
        let colors_path = OmarchyPaths::colors_file_in(&current_dir);
        match fs::read_to_string(&colors_path) {
            Ok(contents) => match parse_colors_toml(&contents) {
                Ok(mut palette) => {
                    palette.generation = read_generation(&current_dir);
                    return LoadOutcome::Loaded(palette);
                }
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error.to_string());
                    }
                    // Primary exists but is invalid (e.g. partial write): do not
                    // jump to a stale compatibility file.
                    return LoadOutcome::Invalid(first_error.unwrap_or_default());
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(error.to_string());
                }
            }
        }
    }
    match first_error {
        Some(error) => LoadOutcome::Invalid(error),
        None => LoadOutcome::Missing,
    }
}

fn read_generation(current_dir: &Path) -> Option<String> {
    for path in OmarchyPaths::generation_files_in(current_dir) {
        if let Ok(contents) = fs::read_to_string(path) {
            let trimmed = contents.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

/// Parses an Omarchy `colors.toml` document strictly.
///
/// Supports `key = "value"` and `key = 'value'`, `#` comments outside quotes,
/// optional `[section]` headers, `#RGB`/`#RRGGBB`/`#RRGGBBAA` colors, core keys
/// (`mode`, `background`, `foreground`, `accent`, `selection`, `muted`), and
/// semantic/ANSI keys (`danger`/`error`/`red`, `warning`/`yellow`,
/// `success`/`green`, `info`/`blue`/`cyan`, `secondary_accent`/`magenta`,
/// `surface`, `surface_alt`, `border`, `cursor`, `color0..=color15`).
pub fn parse_colors_toml(input: &str) -> Result<OmarchyPalette, OmarchyParseError> {
    let trimmed_all = input.trim_start_matches('\u{feff}').trim();
    if trimmed_all.is_empty() {
        return Err(OmarchyParseError::EmptyFile);
    }

    let mut mode: Option<OmarchyMode> = None;
    let mut background: Option<Color32> = None;
    let mut foreground: Option<Color32> = None;
    let mut accent: Option<Color32> = None;
    let mut selection: Option<Color32> = None;
    let mut muted: Option<Color32> = None;
    let mut semantic = OmarchySemanticColors::default();
    let mut current_section = String::new();

    for (idx, raw_line) in input.trim_start_matches('\u{feff}').lines().enumerate() {
        let line_no = idx + 1;
        let line = strip_toml_comment(raw_line, line_no)?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            if !line.ends_with(']') || line.len() < 3 {
                return Err(OmarchyParseError::MalformedLine { line: line_no });
            }
            current_section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }

        let Some((raw_key, raw_val)) = line.split_once('=') else {
            return Err(OmarchyParseError::MalformedLine { line: line_no });
        };
        let key = raw_key.trim().to_ascii_lowercase();
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        {
            return Err(OmarchyParseError::MalformedLine { line: line_no });
        }
        let value = parse_toml_string(raw_val.trim(), line_no)?;
        let normalized_key = normalize_key(&current_section, &key);

        match normalized_key.as_str() {
            "mode" | "appearance" | "scheme" => {
                mode = Some(match value.trim().to_ascii_lowercase().as_str() {
                    "dark" => OmarchyMode::Dark,
                    "light" => OmarchyMode::Light,
                    other => {
                        return Err(OmarchyParseError::InvalidMode {
                            line: line_no,
                            value: other.to_owned(),
                        });
                    }
                });
            }
            "background" | "bg" => {
                background = Some(parse_color_field(&key, &value, line_no)?);
            }
            "foreground" | "fg" => {
                foreground = Some(parse_color_field(&key, &value, line_no)?);
            }
            "accent" | "primary" => {
                accent = Some(parse_color_field(&key, &value, line_no)?);
            }
            "selection" | "selection_background" | "selection_bg" => {
                selection = Some(parse_color_field(&key, &value, line_no)?);
            }
            "muted" | "subtle" | "muted_bg" | "muted_fg" => {
                muted = Some(parse_color_field(&key, &value, line_no)?);
            }
            "danger" | "error" | "critical" | "red" => {
                semantic.danger = Some(parse_color_field(&key, &value, line_no)?);
            }
            "warning" | "warn" | "amber" | "yellow" => {
                semantic.warning = Some(parse_color_field(&key, &value, line_no)?);
            }
            "success" | "ok" | "positive" | "green" | "online" => {
                semantic.success = Some(parse_color_field(&key, &value, line_no)?);
            }
            "info" | "link" | "blue" | "cyan" => {
                semantic.info = Some(parse_color_field(&key, &value, line_no)?);
            }
            "secondary_accent" | "accent_secondary" | "magenta" | "purple" => {
                semantic.secondary_accent = Some(parse_color_field(&key, &value, line_no)?);
            }
            "surface" | "panel" | "card" => {
                semantic.surface = Some(parse_color_field(&key, &value, line_no)?);
            }
            "surface_alt" | "surface_elevated" => {
                semantic.surface_alt = Some(parse_color_field(&key, &value, line_no)?);
            }
            "border" | "outline" | "divider" => {
                semantic.border = Some(parse_color_field(&key, &value, line_no)?);
            }
            "cursor" => {
                semantic.cursor = Some(parse_color_field(&key, &value, line_no)?);
            }
            other => {
                if let Some(index) = parse_ansi_index(other) {
                    semantic.ansi[index] = Some(parse_color_field(&key, &value, line_no)?);
                }
            }
        }
    }

    let background = background.ok_or(OmarchyParseError::MissingRequiredKey("background"))?;
    let foreground = foreground.ok_or(OmarchyParseError::MissingRequiredKey("foreground"))?;
    let accent = accent.ok_or(OmarchyParseError::MissingRequiredKey("accent"))?;
    let mode = mode.unwrap_or_else(|| {
        if relative_luminance(background) < 0.35 {
            OmarchyMode::Dark
        } else {
            OmarchyMode::Light
        }
    });
    let selection = selection.unwrap_or_else(|| {
        if mode.is_dark() {
            blend(background, accent, 0.22)
        } else {
            blend(background, accent, 0.16)
        }
    });
    let muted = muted.unwrap_or_else(|| {
        semantic
            .ansi[8]
            .unwrap_or_else(|| blend(background, foreground, if mode.is_dark() { 0.20 } else { 0.16 }))
    });

    Ok(OmarchyPalette {
        mode,
        background,
        foreground,
        accent,
        selection,
        muted,
        semantic,
        generation: None,
    })
}

fn normalize_key(section: &str, key: &str) -> String {
    let base = key.rsplit('.').next().unwrap_or(key).replace('-', "_");
    match section {
        "semantic" | "colors" | "palette" | "ansi" | "" => base,
        _ => base,
    }
}

fn parse_ansi_index(key: &str) -> Option<usize> {
    let suffix = key.strip_prefix("color")?;
    let idx: usize = suffix.parse().ok()?;
    (idx < 16).then_some(idx)
}

fn strip_toml_comment(line: &str, line_no: usize) -> Result<&str, OmarchyParseError> {
    let bytes = line.as_bytes();
    let mut in_quote: Option<u8> = None;
    let mut escaped = false;
    for (idx, &byte) in bytes.iter().enumerate() {
        if let Some(quote) = in_quote {
            if quote == b'"' && escaped {
                escaped = false;
                continue;
            }
            if quote == b'"' && byte == b'\\' {
                escaped = true;
                continue;
            }
            if byte == quote {
                in_quote = None;
            }
        } else if byte == b'"' || byte == b'\'' {
            in_quote = Some(byte);
        } else if byte == b'#' {
            return Ok(&line[..idx]);
        }
    }
    if in_quote.is_some() {
        return Err(OmarchyParseError::UnclosedQuote { line: line_no });
    }
    Ok(line)
}

fn parse_toml_string(raw: &str, line_no: usize) -> Result<String, OmarchyParseError> {
    if raw.is_empty() {
        return Err(OmarchyParseError::MalformedLine { line: line_no });
    }
    if raw.starts_with('"') {
        if raw.len() < 2 || !raw.ends_with('"') {
            return Err(OmarchyParseError::UnclosedQuote { line: line_no });
        }
        let inner = &raw[1..raw.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => return Err(OmarchyParseError::UnclosedQuote { line: line_no }),
                }
            } else {
                out.push(ch);
            }
        }
        Ok(out)
    } else if raw.starts_with('\'') {
        if raw.len() < 2 || !raw.ends_with('\'') {
            return Err(OmarchyParseError::UnclosedQuote { line: line_no });
        }
        Ok(raw[1..raw.len() - 1].to_owned())
    } else if raw.contains(char::is_whitespace) {
        Err(OmarchyParseError::MalformedLine { line: line_no })
    } else {
        Ok(raw.to_owned())
    }
}

fn parse_color_field(key: &str, value: &str, line_no: usize) -> Result<Color32, OmarchyParseError> {
    parse_hex_color(value).ok_or_else(|| OmarchyParseError::InvalidColor {
        line: line_no,
        key: key.to_owned(),
        value: value.to_owned(),
    })
}

/// Parses `#RGB`, `#RRGGBB`, or `#RRGGBBAA` hexadecimal color strings.
pub fn parse_hex_color(value: &str) -> Option<Color32> {
    let hex = value.trim().strip_prefix('#')?;
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some(Color32::from_rgb(r, g, b))
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(Color32::from_rgb(r, g, b))
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            Some(Color32::from_rgba_unmultiplied(r, g, b, a))
        }
        _ => None,
    }
}

fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

fn relative_luminance(c: Color32) -> f32 {
    fn linear(channel: u8) -> f32 {
        let v = f32::from(channel) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
}

fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn contrasting_fg(bg: Color32) -> Color32 {
    let light = Color32::WHITE;
    let dark = Color32::from_rgb(0x14, 0x14, 0x14);
    if contrast_ratio(bg, light) >= contrast_ratio(bg, dark) {
        light
    } else {
        dark
    }
}

fn ensure_readable(fg: Color32, bg: Color32, min_ratio: f32) -> Color32 {
    if contrast_ratio(fg, bg) >= min_ratio {
        return fg;
    }
    let target = contrasting_fg(bg);
    for step in 1..=10 {
        let candidate = blend(fg, target, step as f32 * 0.1);
        if contrast_ratio(candidate, bg) >= min_ratio {
            return candidate;
        }
    }
    target
}

/// Derives a complete Rustgram [`Theme`] from `base` and an [`OmarchyPalette`].
///
/// Works for both Classic V1 (`visual_v2 = false`) and Visual V2 (`visual_v2 = true`)
/// while preserving `base.metrics`, `base.typography`, and all layout dimensions.
pub fn apply_to_theme(mut base: Theme, palette: &OmarchyPalette, visual_v2: bool) -> Theme {
    let dark = palette.mode.is_dark();
    let bg = palette.background;
    let fg = palette.foreground;
    let accent = palette.accent;
    let selection = palette.selection;
    let muted = palette.muted;

    let danger = palette.semantic.danger_or(if dark {
        Color32::from_rgb(0xEC, 0x39, 0x42)
    } else {
        Color32::from_rgb(0xD1, 0x4E, 0x4E)
    });
    let warning = palette.semantic.warning_or(if dark {
        Color32::from_rgb(0xE1, 0xA5, 0x3F)
    } else {
        Color32::from_rgb(0xD4, 0x90, 0x20)
    });
    let success = palette.semantic.success_or(if dark {
        Color32::from_rgb(0x4D, 0xD9, 0x64)
    } else {
        Color32::from_rgb(0x0A, 0xC6, 0x30)
    });
    let info = palette.semantic.info_or(accent);
    let secondary = palette.semantic.secondary_accent_or(blend(accent, info, 0.5));

    let window_bg = palette.semantic.surface.unwrap_or(bg);
    let fg = ensure_readable(fg, window_bg, 4.5);
    let history_bg = if dark {
        blend(bg, Color32::BLACK, if visual_v2 { 0.28 } else { 0.22 })
    } else {
        blend(bg, muted, if visual_v2 { 0.30 } else { 0.20 })
    };
    let surface_alt = palette.semantic.surface_alt.unwrap_or_else(|| {
        if dark {
            blend(window_bg, muted, 0.58)
        } else {
            blend(window_bg, muted, 0.42)
        }
    });
    let hover_bg = if dark {
        blend(window_bg, selection, 0.72)
    } else {
        blend(window_bg, selection, 0.62)
    };
    let border = palette.semantic.border.unwrap_or_else(|| {
        if dark {
            blend(window_bg, muted, 0.75)
        } else {
            blend(window_bg, muted, 0.65)
        }
    });
    let divider = blend(window_bg, border, 0.78);

    // Muted text stays legible regardless of how dark/light `muted` is.
    let sub_text = ensure_readable(
        blend(fg, muted, if dark { 0.42 } else { 0.48 }),
        window_bg,
        3.5,
    );
    let date_text = ensure_readable(
        blend(fg, muted, if dark { 0.46 } else { 0.52 }),
        window_bg,
        3.2,
    );
    let icon_fg = ensure_readable(
        blend(fg, muted, if dark { 0.36 } else { 0.44 }),
        window_bg,
        3.5,
    );
    let active_text = ensure_readable(accent, window_bg, 3.6);
    let active_btn_fg = contrasting_fg(accent);

    let dialogs_bg_active = if visual_v2 {
        accent
    } else if dark {
        blend(selection, accent, 0.34)
    } else {
        blend(selection, accent, 0.24)
    };
    let window_fg_active = contrasting_fg(dialogs_bg_active);

    let msg_in_bg = if dark {
        blend(window_bg, muted, if visual_v2 { 0.40 } else { 0.32 })
    } else {
        blend(window_bg, Color32::WHITE, 0.55)
    };
    let msg_out_bg = if visual_v2 {
        if dark {
            blend(selection, accent, 0.42)
        } else {
            blend(bg, accent, 0.22)
        }
    } else if dark {
        blend(selection, accent, 0.32)
    } else {
        blend(bg, accent, 0.20)
    };
    let msg_in_fg = ensure_readable(fg, msg_in_bg, 4.5);
    let msg_out_fg = ensure_readable(fg, msg_out_bg, 4.5);
    let msg_in_date = ensure_readable(sub_text, msg_in_bg, 3.0);
    let msg_out_date = ensure_readable(blend(msg_out_fg, accent, 0.25), msg_out_bg, 3.0);
    let link_in = ensure_readable(info, msg_in_bg, 3.5);
    let link_out = ensure_readable(info, msg_out_bg, 3.5);
    let mono_in = ensure_readable(blend(info, msg_in_fg, 0.35), msg_in_bg, 3.5);
    let mono_out = ensure_readable(blend(info, msg_out_fg, 0.35), msg_out_bg, 3.5);

    let msg_in_selected = blend(msg_in_bg, accent, if dark { 0.38 } else { 0.28 });
    let msg_out_selected = blend(msg_out_bg, accent, if dark { 0.36 } else { 0.28 });
    let msg_service_bg = with_alpha(
        if dark {
            blend(history_bg, muted, 0.55)
        } else {
            blend(muted, fg, 0.30)
        },
        if dark { 0xD0 } else { 0xB8 },
    );

    let peer_palette = [
        ensure_readable(danger, msg_in_bg, 3.2),
        ensure_readable(warning, msg_in_bg, 3.2),
        ensure_readable(secondary, msg_in_bg, 3.2),
        ensure_readable(success, msg_in_bg, 3.2),
        ensure_readable(palette.semantic.ansi[6].unwrap_or(info), msg_in_bg, 3.2),
        ensure_readable(info, msg_in_bg, 3.2),
        ensure_readable(accent, msg_in_bg, 3.2),
    ];

    let colors = Palette {
        window_bg,
        history_bg,
        history_scroll_bar_bg: blend(window_bg, muted, if dark { 0.80 } else { 0.70 }),
        history_scroll_bg: history_bg,
        filter_input_inactive_bg: surface_alt,
        dialogs_bg_over: hover_bg,
        dialogs_bg_active,
        border,
        window_shadow_fg: Color32::BLACK,
        divider,
        window_fg: fg,
        history_text_out_fg: msg_out_fg,
        dialogs_text_fg: sub_text,
        dialogs_date_fg: date_text,
        msg_in_date_fg: msg_in_date,
        msg_out_date_fg: msg_out_date,
        window_active_text_fg: active_text,
        window_bg_active: accent,
        active_button_bg: accent,
        attention_button_fg: danger,
        connecting_bar_bg: warning,
        updating_bar_bg: hover_bg,
        dialogs_draft_fg: danger,
        msg_in_bg,
        msg_out_bg,
        msg_in_bg_selected: msg_in_selected,
        reply_in_bg: blend(msg_in_bg, accent, 0.14),
        reply_out_bg: blend(msg_out_bg, accent, 0.18),
        msg_in_reply_bar_color: accent,
        msg_out_reply_bar_color: ensure_readable(accent, msg_out_bg, 3.0),
        history_link_in_fg: link_in,
        history_link_out_fg: link_out,
        msg_in_mono_fg: mono_in,
        msg_out_mono_fg: mono_out,
        code_in_bg: with_alpha(if dark { history_bg } else { muted }, 0x80),
        code_out_bg: with_alpha(blend(msg_out_bg, history_bg, 0.45), 0x88),
        spoiler_in_bg: blend(msg_in_bg, muted, 0.55),
        spoiler_out_bg: blend(msg_out_bg, accent, 0.30),
        msg_service_bg,
        dialogs_unread_bg: accent,
        dialogs_unread_bg_soft: with_alpha(muted, if dark { 0xB8 } else { 0x99 }),
        dialogs_unread_bg_muted: blend(window_bg, muted, 0.72),
        fab_bg: if visual_v2 { accent } else { surface_alt },
        fab_hover: if visual_v2 {
            blend(accent, fg, if dark { 0.12 } else { 0.08 })
        } else {
            hover_bg
        },
        fab_fg: if visual_v2 { active_btn_fg } else { fg },
        rail_bg: history_bg,
        rail_active: selection,
        rail_fg: icon_fg,
        menu_icon_fg: icon_fg,
        menu_icon_fg_over: fg,
        sent_tick: ensure_readable(accent, msg_out_bg, 2.8),
        list_sender: active_text,
        window_fg_active,
        window_bold_fg: fg,
        window_sub_text_fg: sub_text,
        window_bg_over: hover_bg,
        window_bg_ripple: selection,
        dialogs_ripple_bg: selection,
        dialogs_name_fg: fg,
        dialogs_draft_fg_active: window_fg_active,
        dialogs_unread_fg: active_btn_fg,
        dialogs_verified_icon_bg: accent,
        dialogs_verified_icon_fg: active_btn_fg,
        dialogs_menu_icon_fg: icon_fg,
        dialogs_menu_icon_fg_over: fg,
        filter_input_active_bg: blend(window_bg, selection, if dark { 0.85 } else { 0.75 }),
        placeholder_fg: date_text,
        placeholder_fg_active: sub_text,
        menu_bg: if visual_v2 {
            with_alpha(window_bg, if dark { 0xE8 } else { 0xEE })
        } else {
            window_bg
        },
        menu_bg_over: fg,
        menu_bg_ripple: selection,
        menu_item_bg_over: hover_bg,
        menu_separator_fg: divider,
        toast_bg: with_alpha(if dark { Color32::BLACK } else { fg }, 0xC8),
        toast_fg: contrasting_fg(if dark { Color32::BLACK } else { fg }),
        title_button_fg: icon_fg,
        title_button_bg_active: surface_alt,
        title_button_close_bg_over: danger,
        input_border_fg: border,
        active_line_fg: active_text,
        msg_out_bg_selected: msg_out_selected,
        msg_in_date_fg_selected: ensure_readable(msg_in_fg, msg_in_selected, 3.0),
        msg_out_date_fg_selected: ensure_readable(msg_out_fg, msg_out_selected, 3.0),
        msg_in_service_fg: active_text,
        msg_out_service_fg: ensure_readable(accent, msg_out_bg, 3.0),
        history_text_in_fg: msg_in_fg,
        msg_service_bg_selected: with_alpha(accent, 0xCC),
        msg_select_overlay: with_alpha(accent, 0x4C),
        msg_date_img_bg: Color32::from_rgba_unmultiplied(0x00, 0x00, 0x00, 0x66),
        msg_date_img_bg_selected: with_alpha(accent, 0x87),
        msg_date_img_fg: Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 0xF2),
        history_scroll_bar_bg_over: with_alpha(fg, 0x90),
        history_scroll_bg_over: with_alpha(muted, 0x60),
        scroll_bar_bg: with_alpha(if dark { fg } else { Color32::BLACK }, 0x48),
        scroll_bg: with_alpha(if dark { fg } else { Color32::BLACK }, 0x18),
        active_button_bg_over: blend(accent, fg, if dark { 0.14 } else { 0.08 }),
        active_button_bg_ripple: blend(accent, bg, 0.18),
        active_button_fg: active_btn_fg,
        active_button_fg_over: active_btn_fg,
        active_button_secondary_fg: blend(active_btn_fg, accent, 0.35),
        light_button_bg: window_bg,
        light_button_bg_over: hover_bg,
        light_button_bg_ripple: selection,
        light_button_fg: active_text,
        attention_button_bg_over: with_alpha(danger, 0x44),
        attention_button_bg_ripple: with_alpha(danger, 0x64),
        slider_bg_active: accent,
        slider_bg_inactive: blend(window_bg, muted, 0.85),
        checkbox_fg: sub_text,
        peer_name_fg: peer_palette,
        peer_userpic_bg: base.colors.peer_userpic_bg,
        peer_userpic_bg2: base.colors.peer_userpic_bg2,
        emoji_skin_tones: base.colors.emoji_skin_tones,
        emoji_tone_default: base.colors.emoji_tone_default,
        media_viewer_scrim: Color32::from_rgba_unmultiplied(0x00, 0x00, 0x00, 0xF0),
        media_viewer_bar_bg: Color32::from_rgba_unmultiplied(0x00, 0x00, 0x00, 0x66),
        selection_bar_bg: window_bg,
        selection_bar_fg: fg,
        send_failed_fg: danger,
        search_highlight_bg: with_alpha(accent, 0x4C),
        search_highlight_active_bg: accent,
        msg_waveform_in_active_fg: active_text,
        msg_waveform_in_inactive_fg: blend(msg_in_bg, active_text, 0.35),
        msg_waveform_out_active_fg: ensure_readable(accent, msg_out_bg, 3.0),
        msg_waveform_out_inactive_fg: with_alpha(msg_out_fg, 0x55),
        shell_shadow_fg: if dark {
            Color32::from_rgba_unmultiplied(0x00, 0x00, 0x00, 0x66)
        } else {
            Color32::from_rgba_unmultiplied(0x00, 0x00, 0x00, 0x26)
        },
        wallpaper_scrim_fg: if dark {
            with_alpha(history_bg, 0x4D)
        } else {
            with_alpha(bg, 0x26)
        },
        drawer_scrim_fg: if dark {
            Color32::from_rgba_unmultiplied(0x00, 0x00, 0x00, 0xA4)
        } else {
            Color32::from_rgba_unmultiplied(0x00, 0x00, 0x00, 0x7F)
        },
        shared_media_placeholder_bg: surface_alt,
        history_unread_bar_bg: window_bg,
        history_unread_bar_border: border,
        history_unread_bar_fg: active_text,
    };

    base.colors = colors;
    base.tooltip = TooltipStyle {
        background: surface_alt,
        border,
        ..base.tooltip
    };
    base.photo_menu = PhotoMenuStyle {
        background: window_bg,
        border,
        hover: hover_bg,
        text: fg,
        muted: sub_text,
        icon: icon_fg,
        accent: active_text,
        danger,
        reactions_fill: surface_alt,
        ..base.photo_menu
    };
    base.sidebar_icons = SidebarIconsStyle {
        archive_avatar: blend(muted, fg, if dark { 0.35 } else { 0.25 }),
        saved_avatar_top: blend(accent, fg, if dark { 0.12 } else { 0.05 }),
        saved_avatar_bottom: blend(accent, bg, if dark { 0.18 } else { 0.12 }),
        glyph: active_btn_fg,
        ..base.sidebar_icons
    };
    base
}

/// Translucent frosted-glass surface fill for Visual V2 when Omarchy is active.
pub fn v2_glass_fill(palette: &OmarchyPalette) -> Color32 {
    let base = palette.semantic.surface.unwrap_or(palette.background);
    if palette.mode.is_dark() {
        with_alpha(base, 196)
    } else {
        with_alpha(base, 208)
    }
}

/// Five-stop vertical wallpaper gradient for Visual V2 harmonized with Omarchy.
pub fn v2_wallpaper_gradient(palette: &OmarchyPalette) -> [(f32, Color32); 5] {
    let bg = palette.background;
    let accent = palette.accent;
    let selection = palette.selection;
    let muted = palette.muted;
    let secondary = palette.semantic.secondary_accent_or(accent);
    if palette.mode.is_dark() {
        [
            (0.0, blend(muted, accent, 0.35)),
            (0.25, blend(selection, secondary, 0.30)),
            (0.5, blend(bg, muted, 0.55)),
            (0.75, blend(selection, accent, 0.28)),
            (1.0, blend(bg, secondary, 0.25)),
        ]
    } else {
        [
            (0.0, blend(bg, accent, 0.12)),
            (0.25, blend(bg, muted, 0.24)),
            (0.5, blend(bg, secondary, 0.14)),
            (0.75, blend(bg, selection, 0.28)),
            (1.0, blend(bg, accent, 0.18)),
        ]
    }
}

/// Subtle doodle overlay tint for Visual V2 light themes under Omarchy.
pub fn v2_day_doodle_tint(palette: &OmarchyPalette) -> Color32 {
    with_alpha(blend(palette.foreground, palette.accent, 0.30), 0x26)
}

/// Online status dot color harmonized with Omarchy semantic success color.
pub fn v2_online_green(palette: &OmarchyPalette) -> Color32 {
    palette.semantic.success_or(if palette.mode.is_dark() {
        crate::visual_v2::WEB_V2_NIGHT_GREEN
    } else {
        crate::visual_v2::WEB_V2_DAY_GREEN
    })
}

/// Events emitted by [`OmarchyWatcher`] when Omarchy files change on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OmarchyEvent {
    Updated(OmarchyPalette),
    Missing,
    Invalid(String),
}

/// Event-driven filesystem watcher for Omarchy themes.
///
/// On Linux, uses `inotify` + `poll` + a `UnixStream` stop channel so idle CPU
/// usage is strictly zero (no polling timers). Dropping the watcher signals
/// shutdown and joins the background thread cleanly.
pub struct OmarchyWatcher {
    events: Receiver<OmarchyEvent>,
    #[cfg(target_os = "linux")]
    stop: Option<std::os::unix::net::UnixStream>,
    #[cfg(target_os = "linux")]
    thread: Option<std::thread::JoinHandle<()>>,
}

impl OmarchyWatcher {
    /// Starts watching `paths` with [`DEFAULT_DEBOUNCE`], invoking `wake` whenever
    /// a debounced change produces an event.
    pub fn start_with_paths(
        paths: OmarchyPaths,
        initial: Option<OmarchyPalette>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        Self::start_with_debounce(paths, initial, DEFAULT_DEBOUNCE, wake)
    }

    /// Starts watching `paths` with an explicit burst-coalescing `debounce` window.
    #[cfg(target_os = "linux")]
    pub fn start_with_debounce(
        paths: OmarchyPaths,
        initial: Option<OmarchyPalette>,
        debounce: Duration,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        linux_watcher::spawn(paths, initial, debounce, wake)
    }

    /// Non-Linux stub: creates an inert watcher without spawning threads.
    #[cfg(not(target_os = "linux"))]
    pub fn start_with_debounce(
        _paths: OmarchyPaths,
        _initial: Option<OmarchyPalette>,
        _debounce: Duration,
        _wake: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let (_tx, events) = mpsc::channel();
        Ok(Self { events })
    }

    /// Drains all queued events without blocking.
    pub fn drain_events(&mut self) -> Vec<OmarchyEvent> {
        let mut out = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            out.push(event);
        }
        out
    }

    /// Non-blocking drain returning the most recent valid [`OmarchyPalette`], if any.
    pub fn try_recv_latest_palette(&mut self) -> Option<OmarchyPalette> {
        let mut latest = None;
        for event in self.drain_events() {
            if let OmarchyEvent::Updated(palette) = event {
                latest = Some(palette);
            }
        }
        latest
    }
}

#[cfg(target_os = "linux")]
impl Drop for OmarchyWatcher {
    fn drop(&mut self) {
        if let Some(mut stop) = self.stop.take() {
            use std::io::Write;
            let _ = stop.write_all(&[1]);
            drop(stop);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_watcher {
    use std::collections::HashMap;
    use std::ffi::{CString, c_char, c_int, c_short, c_ulong, c_void};
    use std::fs;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::{LoadOutcome, OmarchyEvent, OmarchyPalette, OmarchyPaths, OmarchyWatcher, load_from_paths};

    const IN_NONBLOCK: c_int = 0x0000_0800;
    const IN_CLOEXEC: c_int = 0x0008_0000;

    const IN_MODIFY: u32 = 0x0000_0002;
    const IN_ATTRIB: u32 = 0x0000_0004;
    const IN_CLOSE_WRITE: u32 = 0x0000_0008;
    const IN_MOVED_FROM: u32 = 0x0000_0040;
    const IN_MOVED_TO: u32 = 0x0000_0080;
    const IN_CREATE: u32 = 0x0000_0100;
    const IN_DELETE: u32 = 0x0000_0200;
    const IN_DELETE_SELF: u32 = 0x0000_0400;
    const IN_MOVE_SELF: u32 = 0x0000_0800;

    const WATCH_MASK: u32 = IN_MODIFY
        | IN_ATTRIB
        | IN_CLOSE_WRITE
        | IN_MOVED_FROM
        | IN_MOVED_TO
        | IN_CREATE
        | IN_DELETE
        | IN_DELETE_SELF
        | IN_MOVE_SELF;

    const POLLIN: c_short = 0x0001;

    /// Upper bound on burst coalescing so continuous external writes still surface promptly.
    const MAX_COALESCE: Duration = Duration::from_millis(200);

    #[repr(C)]
    struct RawPollFd {
        fd: c_int,
        events: c_short,
        revents: c_short,
    }

    unsafe extern "C" {
        fn inotify_init1(flags: c_int) -> c_int;
        fn inotify_add_watch(fd: c_int, pathname: *const c_char, mask: u32) -> c_int;
        fn inotify_rm_watch(fd: c_int, wd: c_int) -> c_int;
        fn poll(fds: *mut RawPollFd, nfds: c_ulong, timeout: c_int) -> c_int;
        fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
    }

    pub(super) fn spawn(
        paths: OmarchyPaths,
        initial: Option<OmarchyPalette>,
        debounce: Duration,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<OmarchyWatcher> {
        let raw_fd = unsafe { inotify_init1(IN_NONBLOCK | IN_CLOEXEC) };
        if raw_fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let inotify_fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
        // Install the nearest existing ancestor watches before returning from
        // start; otherwise an immediate late-directory creation can race the
        // background thread's first setup and be missed entirely.
        let mut active_watches = HashMap::new();
        sync_watches(&inotify_fd, &paths, &mut active_watches);
        let (stop_tx, stop_rx) = UnixStream::pair()?;
        let (tx, events) = mpsc::channel();

        let thread = thread::Builder::new()
            .name("omarchy-theme-watcher".into())
            .spawn(move || {
                run_loop(inotify_fd, stop_rx, paths, active_watches, initial, debounce, tx, wake);
            })?;

        Ok(OmarchyWatcher {
            events,
            stop: Some(stop_tx),
            thread: Some(thread),
        })
    }

    fn run_loop(
        inotify_fd: OwnedFd,
        stop_rx: UnixStream,
        paths: OmarchyPaths,
        mut active_watches: HashMap<(u64, u64), c_int>,
        mut last_valid: Option<OmarchyPalette>,
        debounce: Duration,
        tx: mpsc::Sender<OmarchyEvent>,
        wake: impl Fn() + Send + Sync + 'static,
    ) {
        let mut last_outcome_was_error: Option<String> = None;
        let mut last_outcome_was_missing = false;

        loop {
            // Block indefinitely until either an inotify event or shutdown arrives (0 idle polling).
            let ready = match wait_poll(&inotify_fd, &stop_rx, -1) {
                PollReady::Shutdown => break,
                PollReady::Inotify => true,
                PollReady::Timeout => false,
            };
            if !ready {
                continue;
            }
            drain_inotify(&inotify_fd);

            // Coalesce burst writes/renames without busy-waiting.
            if !debounce.is_zero() {
                let burst_start = Instant::now();
                let mut deadline = burst_start + debounce;
                let max_deadline = burst_start + MAX_COALESCE.max(debounce);
                loop {
                    let now = Instant::now();
                    if now >= deadline || now >= max_deadline {
                        break;
                    }
                    let wait = deadline.min(max_deadline).saturating_duration_since(now);
                    let wait_ms = wait.as_millis().clamp(1, c_int::MAX as u128) as c_int;
                    match wait_poll(&inotify_fd, &stop_rx, wait_ms) {
                        PollReady::Shutdown => return,
                        PollReady::Inotify => {
                            drain_inotify(&inotify_fd);
                            deadline = Instant::now() + debounce;
                        }
                        PollReady::Timeout => break,
                    }
                }
            }

            // Re-sync watches after atomic directory/symlink swaps before reading.
            sync_watches(&inotify_fd, &paths, &mut active_watches);

            match load_from_paths(&paths) {
                LoadOutcome::Loaded(palette) => {
                    last_outcome_was_error = None;
                    last_outcome_was_missing = false;
                    if last_valid.as_ref() != Some(&palette) {
                        last_valid = Some(palette.clone());
                        if tx.send(OmarchyEvent::Updated(palette)).is_err() {
                            break;
                        }
                        wake();
                    }
                }
                LoadOutcome::Missing => {
                    last_outcome_was_error = None;
                    if !last_outcome_was_missing {
                        last_outcome_was_missing = true;
                        if tx.send(OmarchyEvent::Missing).is_err() {
                            break;
                        }
                        wake();
                    }
                }
                LoadOutcome::Invalid(message) => {
                    last_outcome_was_missing = false;
                    if last_outcome_was_error.as_deref() != Some(message.as_str()) {
                        last_outcome_was_error = Some(message.clone());
                        if tx.send(OmarchyEvent::Invalid(message)).is_err() {
                            break;
                        }
                        wake();
                    }
                }
            }
        }
    }

    enum PollReady {
        Shutdown,
        Inotify,
        Timeout,
    }

    fn wait_poll(inotify_fd: &OwnedFd, stop_rx: &UnixStream, timeout_ms: c_int) -> PollReady {
        let mut fds = [
            RawPollFd {
                fd: inotify_fd.as_raw_fd(),
                events: POLLIN,
                revents: 0,
            },
            RawPollFd {
                fd: stop_rx.as_raw_fd(),
                events: POLLIN,
                revents: 0,
            },
        ];
        loop {
            fds[0].revents = 0;
            fds[1].revents = 0;
            let rc = unsafe { poll(fds.as_mut_ptr(), fds.len() as c_ulong, timeout_ms) };
            if rc < 0 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return PollReady::Shutdown;
            }
            if rc == 0 {
                return PollReady::Timeout;
            }
            if fds[1].revents != 0 {
                return PollReady::Shutdown;
            }
            if fds[0].revents != 0 {
                return PollReady::Inotify;
            }
            return PollReady::Timeout;
        }
    }

    fn drain_inotify(fd: &OwnedFd) {
        let mut buf = [0u8; 4096];
        loop {
            let n = unsafe { read(fd.as_raw_fd(), buf.as_mut_ptr().cast::<c_void>(), buf.len()) };
            if n > 0 {
                continue;
            }
            if n == 0 {
                break;
            }
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
    }

    fn sync_watches(
        inotify_fd: &OwnedFd,
        paths: &OmarchyPaths,
        active: &mut HashMap<(u64, u64), c_int>,
    ) {
        let mut desired: HashMap<(u64, u64), PathBuf> = HashMap::new();
        for current_dir in paths.candidate_current_dirs() {
            collect_watch_dirs(&current_dir, &mut desired);
        }

        let stale: Vec<((u64, u64), c_int)> = active
            .iter()
            .filter(|(key, _)| !desired.contains_key(*key))
            .map(|(k, wd)| (*k, *wd))
            .collect();
        for (key, wd) in stale {
            let _ = unsafe { inotify_rm_watch(inotify_fd.as_raw_fd(), wd) };
            active.remove(&key);
        }

        for (key, dir) in desired {
            if active.contains_key(&key) {
                continue;
            }
            if let Ok(c_path) = CString::new(dir.as_os_str().as_bytes()) {
                let wd =
                    unsafe { inotify_add_watch(inotify_fd.as_raw_fd(), c_path.as_ptr(), WATCH_MASK) };
                if wd >= 0 {
                    active.insert(key, wd);
                }
            }
        }
    }

    fn collect_watch_dirs(current_dir: &Path, desired: &mut HashMap<(u64, u64), PathBuf>) {
        let theme_dir = current_dir.join("theme");
        let omarchy_dir = current_dir.parent();
        let mut found_specific = false;

        for candidate in [Some(theme_dir.as_path()), Some(current_dir), omarchy_dir]
            .into_iter()
            .flatten()
        {
            if let Ok(meta) = fs::metadata(candidate)
                && meta.is_dir()
            {
                desired.insert((meta.dev(), meta.ino()), candidate.to_path_buf());
                found_specific = true;
            }
        }

        // If neither omarchy/, current/, nor theme/ exist yet, watch the nearest
        // existing ancestor so creating omarchy/current/theme wakes us without polling.
        if !found_specific {
            let mut ancestor = current_dir.parent();
            while let Some(dir) = ancestor {
                if let Ok(meta) = fs::metadata(dir)
                    && meta.is_dir()
                {
                    desired.insert((meta.dev(), meta.ino()), dir.to_path_buf());
                    break;
                }
                ancestor = dir.parent();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[cfg(target_os = "linux")]
    use std::sync::Arc;
    #[cfg(target_os = "linux")]
    use std::time::Instant;

    const DARK_FIXTURE: &str = r##"
mode = "dark"
background = "#121212"
foreground = "#bebebe"
accent = "#e68e0d"
selection = "#2a2a2a"
muted = "#333333"
"##;

    const LIGHT_FIXTURE: &str = r##"
# Omarchy light fixture with semantic colors
mode = "light"
background = "#f5f5f2"
foreground = "#1f1f1f"
accent = "#1d6fd6"
selection = "#dce8f8"
muted = "#d4d4ce"
danger = "#c9302c"
warning = "#d9822b"
success = "#2b9348"
info = "#0077b6"
color1 = "#d64545"
color2 = "#2d936c"
"##;

    #[test]
    fn parses_dark_and_light_synthetic_fixtures_with_semantic_colors() {
        let dark = parse_colors_toml(DARK_FIXTURE).expect("valid dark fixture");
        assert_eq!(dark.mode, OmarchyMode::Dark);
        assert_eq!(dark.background, Color32::from_rgb(0x12, 0x12, 0x12));
        assert_eq!(dark.foreground, Color32::from_rgb(0xbe, 0xbe, 0xbe));
        assert_eq!(dark.accent, Color32::from_rgb(0xe6, 0x8e, 0x0d));
        assert_eq!(dark.selection, Color32::from_rgb(0x2a, 0x2a, 0x2a));
        assert_eq!(dark.muted, Color32::from_rgb(0x33, 0x33, 0x33));

        let light = parse_colors_toml(LIGHT_FIXTURE).expect("valid light fixture");
        assert_eq!(light.mode, OmarchyMode::Light);
        assert_eq!(light.background, Color32::from_rgb(0xf5, 0xf5, 0xf2));
        assert_eq!(light.foreground, Color32::from_rgb(0x1f, 0x1f, 0x1f));
        assert_eq!(light.accent, Color32::from_rgb(0x1d, 0x6f, 0xd6));
        assert_eq!(light.selection, Color32::from_rgb(0xdc, 0xe8, 0xf8));
        assert_eq!(light.muted, Color32::from_rgb(0xd4, 0xd4, 0xce));
        assert_eq!(light.semantic.danger, Some(Color32::from_rgb(0xc9, 0x30, 0x2c)));
        assert_eq!(light.semantic.warning, Some(Color32::from_rgb(0xd9, 0x82, 0x2b)));
        assert_eq!(light.semantic.success, Some(Color32::from_rgb(0x2b, 0x93, 0x48)));
        assert_eq!(light.semantic.info, Some(Color32::from_rgb(0x00, 0x77, 0xb6)));
        assert_eq!(light.semantic.ansi[1], Some(Color32::from_rgb(0xd6, 0x45, 0x45)));
        assert_eq!(light.semantic.ansi[2], Some(Color32::from_rgb(0x2d, 0x93, 0x6c)));
    }

    #[test]
    fn rejects_partial_or_invalid_colors_toml() {
        assert!(parse_colors_toml("").is_err());
        assert!(parse_colors_toml("mode = \"dark\"\nbackground = \"#1212").is_err());
        assert!(parse_colors_toml("mode = \"invalid\"\nbackground = \"#121212\"\nforeground = \"#bebebe\"\naccent = \"#e68e0d\"").is_err());
        assert!(parse_colors_toml("mode = \"dark\"\nbackground = \"#12\"\nforeground = \"#bebebe\"\naccent = \"#e68e0d\"").is_err());
        assert!(parse_colors_toml("mode = \"dark\"\nbackground = \"#121212\"").is_err());
        assert!(parse_colors_toml("corrupted line without equals").is_err());
    }

    #[test]
    fn resolves_xdg_state_default_and_config_compat_paths() {
        let default_paths = OmarchyPaths::resolve_from(None, None, Some(OsStr::new("/home/tester")));
        assert_eq!(
            default_paths.primary_current_dir,
            PathBuf::from("/home/tester/.local/state/omarchy/current")
        );
        assert_eq!(
            default_paths.compat_current_dir,
            Some(PathBuf::from("/home/tester/.config/omarchy/current"))
        );

        let custom_paths = OmarchyPaths::resolve_from(
            Some(OsStr::new("/srv/state")),
            Some(OsStr::new("/srv/config")),
            Some(OsStr::new("/home/tester")),
        );
        assert_eq!(
            custom_paths.primary_current_dir,
            PathBuf::from("/srv/state/omarchy/current")
        );
        assert_eq!(
            custom_paths.compat_current_dir,
            Some(PathBuf::from("/srv/config/omarchy/current"))
        );
    }

    #[test]
    fn loads_primary_first_and_falls_back_to_compat_without_mutating_files() {
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("state/omarchy/current");
        let compat = dir.path().join("config/omarchy/current");
        fs::create_dir_all(compat.join("theme")).unwrap();
        let compat_file = compat.join("theme/colors.toml");
        fs::write(&compat_file, LIGHT_FIXTURE).unwrap();

        let paths = OmarchyPaths::with_compat(primary.clone(), compat.clone());
        let loaded = load_from_paths(&paths);
        assert!(matches!(loaded, LoadOutcome::Loaded(ref p) if p.mode == OmarchyMode::Light));

        // Adding primary overrides compat.
        fs::create_dir_all(primary.join("theme")).unwrap();
        let primary_file = primary.join("theme/colors.toml");
        fs::write(&primary_file, DARK_FIXTURE).unwrap();
        fs::write(primary.join("theme.generation"), "42\n").unwrap();
        let loaded = load_from_paths(&paths);
        match loaded {
            LoadOutcome::Loaded(palette) => {
                assert_eq!(palette.mode, OmarchyMode::Dark);
                assert_eq!(palette.generation.as_deref(), Some("42"));
            }
            other => panic!("expected primary dark palette, got {other:?}"),
        }

        // Verify Omarchy files were never modified.
        assert_eq!(fs::read_to_string(&primary_file).unwrap(), DARK_FIXTURE);
        assert_eq!(fs::read_to_string(&compat_file).unwrap(), LIGHT_FIXTURE);
    }

    #[test]
    fn derived_v1_and_v2_themes_validate_and_preserve_metrics() {
        let dark = parse_colors_toml(DARK_FIXTURE).unwrap();
        let light = parse_colors_toml(LIGHT_FIXTURE).unwrap();

        for (palette, visual_v2) in [
            (&dark, false),
            (&dark, true),
            (&light, false),
            (&light, true),
        ] {
            let mut base = crate::theme::resolve_theme(palette.mode.is_dark(), visual_v2);
            base.metrics.interface_scale = 125;
            let derived = apply_to_theme(base, palette, visual_v2);
            assert!(derived.validate().is_ok());
            assert_eq!(derived.metrics, base.metrics);
            assert_eq!(derived.typography, base.typography);
            assert_eq!(derived.colors.window_bg, palette.background);
            assert_eq!(derived.colors.window_fg, palette.foreground);
            assert_eq!(derived.colors.active_button_bg, palette.accent);
            assert!(contrast_ratio(derived.colors.history_text_in_fg, derived.colors.msg_in_bg) >= 4.4);
            assert!(contrast_ratio(derived.colors.history_text_out_fg, derived.colors.msg_out_bg) >= 4.4);
        }
    }

    #[cfg(target_os = "linux")]
    fn wait_for_event(
        watcher: &mut OmarchyWatcher,
        timeout: Duration,
        mut pred: impl FnMut(&OmarchyEvent) -> bool,
    ) -> Option<OmarchyEvent> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            for event in watcher.drain_events() {
                if pred(&event) {
                    return Some(event);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn watcher_handles_dark_light_atomic_rename_generation_partial_write_and_clean_shutdown() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("omarchy/current");
        let theme_dark_dir = dir.path().join("omarchy/themes/dark");
        let theme_light_dir = dir.path().join("omarchy/themes/light");
        fs::create_dir_all(&current).unwrap();
        fs::create_dir_all(&theme_dark_dir).unwrap();
        fs::create_dir_all(&theme_light_dir).unwrap();
        fs::write(theme_dark_dir.join("colors.toml"), DARK_FIXTURE).unwrap();
        fs::write(theme_light_dir.join("colors.toml"), LIGHT_FIXTURE).unwrap();
        symlink(&theme_dark_dir, current.join("theme")).unwrap();
        fs::write(current.join("theme.generation"), "1\n").unwrap();

        let paths = OmarchyPaths::from_current_dir(current.clone());
        let initial = match load_from_paths(&paths) {
            LoadOutcome::Loaded(p) => p,
            other => panic!("expected initial dark palette, got {other:?}"),
        };
        assert_eq!(initial.mode, OmarchyMode::Dark);
        assert_eq!(initial.generation.as_deref(), Some("1"));

        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_clone = Arc::clone(&wakes);
        let mut watcher = OmarchyWatcher::start_with_debounce(
            paths.clone(),
            Some(initial),
            Duration::from_millis(25),
            move || {
                wakes_clone.fetch_add(1, Ordering::SeqCst);
            },
        )
        .expect("start inotify watcher");

        // Zero idle polling: no events or wakes while nothing changes.
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(wakes.load(Ordering::SeqCst), 0);
        assert!(watcher.drain_events().is_empty());

        // Atomic symlink replacement of `current/theme` + `theme.generation` update.
        let tmp_link = current.join("theme.next");
        symlink(&theme_light_dir, &tmp_link).unwrap();
        fs::rename(&tmp_link, current.join("theme")).unwrap();
        fs::write(current.join("theme.generation"), "2\n").unwrap();

        let event = wait_for_event(&mut watcher, Duration::from_secs(2), |ev| {
            matches!(ev, OmarchyEvent::Updated(p) if p.mode == OmarchyMode::Light)
        })
        .expect("light palette update after atomic symlink swap");
        match event {
            OmarchyEvent::Updated(palette) => {
                assert_eq!(palette.accent, Color32::from_rgb(0x1d, 0x6f, 0xd6));
                assert_eq!(palette.generation.as_deref(), Some("2"));
            }
            _ => unreachable!(),
        }
        assert!(wakes.load(Ordering::SeqCst) >= 1);

        // Partial/corrupt write emits Invalid without emitting a corrupt palette.
        fs::write(theme_light_dir.join("colors.toml"), "mode = \"dark\"\nbackground = \"#12").unwrap();
        let invalid = wait_for_event(&mut watcher, Duration::from_secs(2), |ev| {
            matches!(ev, OmarchyEvent::Invalid(_))
        });
        assert!(invalid.is_some(), "partial write should report invalid status");

        // Subsequent valid write recovers cleanly and coalesces burst writes.
        for _ in 0..4 {
            fs::write(theme_light_dir.join("colors.toml"), DARK_FIXTURE).unwrap();
        }
        fs::write(current.join("theme.generation"), "3\n").unwrap();
        let recovered = wait_for_event(&mut watcher, Duration::from_secs(2), |ev| {
            matches!(ev, OmarchyEvent::Updated(p) if p.mode == OmarchyMode::Dark && p.generation.as_deref() == Some("3"))
        });
        assert!(recovered.is_some(), "valid write after partial write should recover");

        // Clean shutdown: drop must join the background thread promptly.
        let stop_start = Instant::now();
        drop(watcher);
        assert!(
            stop_start.elapsed() < Duration::from_secs(1),
            "watcher shutdown took too long: {:?}",
            stop_start.elapsed()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn watcher_handles_directory_rename_swap_and_late_creation() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("omarchy/current");
        let paths = OmarchyPaths::from_current_dir(current.clone());

        // Start watcher before `omarchy/current/theme` even exists.
        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_clone = Arc::clone(&wakes);
        let mut watcher = OmarchyWatcher::start_with_debounce(
            paths,
            None,
            Duration::from_millis(20),
            move || {
                wakes_clone.fetch_add(1, Ordering::SeqCst);
            },
        )
        .expect("start watcher before directory exists");

        // Create directory tree and initial dark theme.
        let theme_dir = current.join("theme");
        fs::create_dir_all(&theme_dir).unwrap();
        fs::write(theme_dir.join("colors.toml"), DARK_FIXTURE).unwrap();

        let created = wait_for_event(&mut watcher, Duration::from_secs(2), |ev| {
            matches!(ev, OmarchyEvent::Updated(p) if p.mode == OmarchyMode::Dark)
        });
        assert!(created.is_some(), "late directory creation should trigger load");

        // Replace `theme` directory via rename swap (old -> theme.old, next -> theme).
        let next_dir = current.join("theme.next");
        fs::create_dir_all(&next_dir).unwrap();
        fs::write(next_dir.join("colors.toml"), LIGHT_FIXTURE).unwrap();
        let old_dir = current.join("theme.old");
        fs::rename(&theme_dir, &old_dir).unwrap();
        fs::rename(&next_dir, &theme_dir).unwrap();

        let swapped = wait_for_event(&mut watcher, Duration::from_secs(2), |ev| {
            matches!(ev, OmarchyEvent::Updated(p) if p.mode == OmarchyMode::Light)
        });
        assert!(swapped.is_some(), "directory rename swap should reload light theme");
        assert!(wakes.load(Ordering::SeqCst) >= 2);
        drop(watcher);
    }
}

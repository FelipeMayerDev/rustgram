//! Layout and helpers for the shared-media tile grid (photos, videos, GIFs),
//! grouped by local month and year. Everything here is pure so the layout and
//! the visibility windows can be tested without a UI.

use std::ops::Range;

use chrono::{Datelike, TimeZone};

pub(super) const COLUMNS: usize = 3;
pub(super) const GAP: f32 = 2.0;
pub(super) const HEADER_HEIGHT: f32 = 30.0;
pub(super) const SECTION_GAP: f32 = 6.0;

/// Year and month (1..=12) in the local time zone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct MonthKey {
    pub year: i32,
    pub month: u32,
}

pub(super) fn month_key<Tz: TimeZone>(unix: i64, tz: &Tz) -> MonthKey {
    match tz.timestamp_opt(unix, 0).single() {
        Some(date) => MonthKey { year: date.year(), month: date.month() },
        None => MonthKey { year: 1970, month: 1 },
    }
}

pub(super) fn local_month_key(unix: i64) -> MonthKey {
    month_key(unix, &chrono::Local)
}

/// First instant after the month: midnight of the next one, or 1:00 where
/// daylight saving skips it.
pub(super) fn month_end<Tz: TimeZone>(key: MonthKey, tz: &Tz) -> i64 {
    let (year, month) = if key.month == 12 { (key.year + 1, 1) } else { (key.year, key.month + 1) };
    (0..2)
        .find_map(|hour| tz.with_ymd_and_hms(year, month, 1, hour, 0, 0).earliest())
        .map_or(i64::MAX, |date| date.timestamp())
}

pub(super) fn local_month_end(key: MonthKey) -> i64 {
    month_end(key, &chrono::Local)
}

pub(super) fn month_name(month: u32) -> &'static str {
    const NAMES: [&str; 12] = [
        "Janeiro", "Fevereiro", "Março", "Abril", "Maio", "Junho", "Julho", "Agosto",
        "Setembro", "Outubro", "Novembro", "Dezembro",
    ];
    NAMES[(month.clamp(1, 12) - 1) as usize]
}

/// "Dezembro de 2026".
pub(super) fn month_title(key: MonthKey) -> String {
    format!("{} de {}", month_name(key.month), key.year)
}

/// "0:07", "12:03" or "1:02:03".
pub(super) fn duration_label(seconds: i32) -> String {
    let seconds = seconds.max(0);
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// One run of consecutive rows sharing a month. Offsets are relative to the
/// top of the reserved grid area.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Section {
    pub key: MonthKey,
    pub rows: Range<usize>,
    pub header_top: f32,
    pub tiles_top: f32,
    pub bottom: f32,
}

impl Section {
    pub fn tile_lines(&self) -> usize {
        self.rows.len().div_ceil(COLUMNS)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct GridLayout {
    pub tile: f32,
    pub sections: Vec<Section>,
    pub height: f32,
}

pub(super) fn tile_size(width: f32) -> f32 {
    ((width - GAP * (COLUMNS as f32 - 1.0)) / COLUMNS as f32).floor().max(1.0)
}

/// A width whose tiles are `tile` wide.
pub(super) fn width_of(tile: f32) -> f32 {
    tile * COLUMNS as f32 + GAP * (COLUMNS as f32 - 1.0)
}

/// Rows arrive newest first, so consecutive equal keys form one section, even
/// when a page boundary falls in the middle of a month.
pub(super) fn build_layout(keys: &[MonthKey], width: f32) -> GridLayout {
    let tile = tile_size(width);
    let mut sections: Vec<Section> = Vec::new();
    let mut y = 0.0;
    let mut start = 0;
    while start < keys.len() {
        let key = keys[start];
        let end = start + keys[start..].iter().take_while(|k| **k == key).count();
        let lines = (end - start).div_ceil(COLUMNS);
        let tiles_top = y + HEADER_HEIGHT;
        let bottom = tiles_top + lines as f32 * (tile + GAP) - GAP + SECTION_GAP;
        sections.push(Section { key, rows: start..end, header_top: y, tiles_top, bottom });
        y = bottom;
        start = end;
    }
    GridLayout { tile, sections, height: y }
}

impl GridLayout {
    /// Sections that intersect the `[top, bottom]` window.
    pub fn visible_sections(&self, top: f32, bottom: f32) -> Range<usize> {
        let first = self.sections.partition_point(|s| s.bottom <= top);
        let end = self.sections.partition_point(|s| s.header_top < bottom);
        first..end.max(first)
    }

    /// Tile lines of `section` (0-based) intersecting the `[top, bottom]` window.
    pub fn visible_lines(&self, section: &Section, top: f32, bottom: f32) -> Range<usize> {
        let stride = self.tile + GAP;
        let lines = section.tile_lines();
        let first = ((top - section.tiles_top - self.tile) / stride).floor() + 1.0;
        let first = first.max(0.0) as usize;
        let end = ((bottom - section.tiles_top) / stride).ceil().max(0.0) as usize;
        first.min(lines)..end.min(lines)
    }

    pub fn tile_rect_min(&self, section: &Section, index: usize) -> (f32, f32) {
        let local = index - section.rows.start;
        let (line, column) = (local / COLUMNS, local % COLUMNS);
        let stride = self.tile + GAP;
        (column as f32 * stride, section.tiles_top + line as f32 * stride)
    }
}

/// Central crop UV rect that fills a square tile while keeping the aspect.
pub(super) fn center_crop_uv(width: f32, height: f32) -> [f32; 4] {
    if width <= 0.0 || height <= 0.0 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    if width > height {
        let span = height / width;
        let left = (1.0 - span) / 2.0;
        [left, 0.0, left + span, 1.0]
    } else {
        let span = width / height;
        let top = (1.0 - span) / 2.0;
        [0.0, top, 1.0, top + span]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn key(year: i32, month: u32) -> MonthKey {
        MonthKey { year, month }
    }

    #[test]
    fn tile_size_fills_three_columns() {
        let tile = tile_size(391.0);
        assert!(tile * 3.0 + GAP * 2.0 <= 391.0);
        assert!(tile * 3.0 + GAP * 2.0 > 391.0 - 3.0);
        assert_eq!(tile_size(0.0), 1.0);
    }

    #[test]
    fn groups_across_years_newest_first() {
        let keys = [key(2026, 1), key(2026, 1), key(2025, 12), key(2025, 12), key(2025, 11)];
        let layout = build_layout(&keys, 300.0);
        let titles: Vec<_> = layout.sections.iter().map(|s| month_title(s.key)).collect();
        assert_eq!(titles, ["Janeiro de 2026", "Dezembro de 2025", "Novembro de 2025"]);
        assert_eq!(layout.sections[1].rows, 2..4);
        assert_eq!(layout.height, layout.sections[2].bottom);
    }

    #[test]
    fn page_continuing_a_month_stays_in_one_section() {
        let keys = vec![key(2026, 3); 7];
        let layout = build_layout(&keys, 300.0);
        assert_eq!(layout.sections.len(), 1);
        assert_eq!(layout.sections[0].tile_lines(), 3);
    }

    #[test]
    fn local_offset_moves_month_boundary() {
        // 2026-01-01T01:00:00Z is still December 31st in UTC-3.
        let unix = 1_767_229_200;
        assert_eq!(month_key(unix, &FixedOffset::west_opt(3 * 3600).unwrap()), key(2025, 12));
        assert_eq!(month_key(unix, &FixedOffset::east_opt(0).unwrap()), key(2026, 1));
    }

    #[test]
    fn month_end_is_local_midnight_of_the_next_month() {
        let west = FixedOffset::west_opt(3 * 3600).unwrap();
        for (month, next) in [(key(2025, 12), key(2026, 1)), (key(2024, 2), key(2024, 3))] {
            let end = month_end(month, &west);
            assert_eq!(month_key(end, &west), next);
            assert_eq!(month_key(end - 1, &west), month);
        }
        assert_eq!(month_end(key(2025, 12), &west), 1_767_225_600 + 3 * 3600);
    }

    #[test]
    fn width_of_a_tile_gives_the_tile_back() {
        for width in [120.0, 302.0, 391.0] {
            assert_eq!(tile_size(width_of(tile_size(width))), tile_size(width));
        }
    }

    #[test]
    fn visibility_window_limits_sections_and_lines() {
        let keys: Vec<_> = (0..300).map(|i| if i < 150 { key(2026, 2) } else { key(2026, 1) }).collect();
        let layout = build_layout(&keys, 302.0);
        let tile = layout.tile;
        let stride = tile + GAP;
        let first = &layout.sections[0];
        // Window inside the first section only.
        let lines = layout.visible_lines(first, first.tiles_top + 10.0 * stride + 1.0, first.tiles_top + 12.0 * stride - 1.0);
        assert_eq!(lines, 10..12);
        assert_eq!(layout.visible_sections(0.0, 100.0), 0..1);
        // Window entirely beyond the layout renders nothing.
        let past = layout.height + 50.0;
        assert!(layout.visible_sections(past, past + 100.0).is_empty());
        // Window past the end of a section yields no lines for it.
        let none = layout.visible_lines(first, first.bottom + 10.0, first.bottom + 90.0);
        assert!(none.is_empty());
        // Window before the section yields none.
        assert!(layout.visible_lines(first, -100.0, 0.0).is_empty());
    }

    #[test]
    fn line_touching_edge_is_excluded_but_overlap_included() {
        let layout = build_layout(&vec![key(2026, 1); 9], 302.0);
        let s = &layout.sections[0];
        let stride = layout.tile + GAP;
        // A window inside the gap after line 0 sees no line.
        let gap = layout.visible_lines(s, s.tiles_top + layout.tile, s.tiles_top + layout.tile + 1.0);
        assert!(gap.is_empty());
        // Overlapping one pixel of line 1 includes it.
        let lines = layout.visible_lines(s, s.tiles_top + layout.tile, s.tiles_top + stride + 1.0);
        assert_eq!(lines, 1..2);
        // Window ending exactly at the top of line 1 only sees line 0.
        assert_eq!(layout.visible_lines(s, s.tiles_top, s.tiles_top + stride), 0..1);
    }

    #[test]
    fn tile_positions_and_crop() {
        let layout = build_layout(&vec![key(2026, 1); 4], 302.0);
        let s = &layout.sections[0];
        let stride = layout.tile + GAP;
        assert_eq!(layout.tile_rect_min(s, 2), (2.0 * stride, s.tiles_top));
        assert_eq!(layout.tile_rect_min(s, 3), (0.0, s.tiles_top + stride));
        assert_eq!(center_crop_uv(200.0, 100.0), [0.25, 0.0, 0.75, 1.0]);
        assert_eq!(center_crop_uv(100.0, 200.0), [0.0, 0.25, 1.0, 0.75]);
        assert_eq!(center_crop_uv(0.0, 5.0), [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn duration_labels() {
        assert_eq!(duration_label(7), "0:07");
        assert_eq!(duration_label(723), "12:03");
        assert_eq!(duration_label(3723), "1:02:03");
    }
}

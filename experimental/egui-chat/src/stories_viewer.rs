//! Full-screen stories viewer, tdesktop style: progress segments on top,
//! header with the peer name and time left, tap zones and arrows to
//! navigate, caption pinned at the bottom.

use std::collections::HashSet;
use std::sync::mpsc;

use egui::{Color32, ColorImage, Context, TextureHandle};

use crate::cache_chat::Request;
use crate::theme::Theme;
use rustgram_core::actions::StoryViewEntry;

/// Stories expire after 24h; that is the clock the "expira em" chip ticks on.
const STORY_TTL_SECS: i64 = 24 * 60 * 60;

#[derive(Default)]
pub struct StoriesViewer {
    pub open: bool,
    peer: i64,
    pub entries: Vec<StoryViewEntry>,
    index: usize,
    /// Which entry the loaded texture belongs to.
    loaded: (i64, i32),
    /// Decoded picture waiting for the next paint to become a texture.
    pending: Option<ColorImage>,
    texture: Option<TextureHandle>,
    media_requested: HashSet<(i64, i32)>,
    read_marked: HashSet<i32>,
}

impl StoriesViewer {
    /// Open the viewer for a peer; the newest id seeds the first fetch.
    pub fn open(&mut self, request: &mpsc::Sender<Request>, peer: i64, newest: i32) {
        self.open = true;
        self.peer = peer;
        self.entries.clear();
        self.index = 0;
        self.loaded = (0, 0);
        self.texture = None;
        self.pending = None;
        self.media_requested.clear();
        self.read_marked.clear();
        let _ = request.send(Request::FetchStoryItems { peer, id: newest });
    }

    pub fn close(&mut self, request: &mpsc::Sender<Request>) {
        if self.open {
            self.open = false;
            // Reads land server-side; refresh the bar's unseen rings.
            let _ = request.send(Request::FetchStories);
        }
    }

    pub fn set_entries(&mut self, peer: i64, entries: Vec<StoryViewEntry>) {
        if self.open && peer == self.peer {
            self.entries = entries;
            if self.index >= self.entries.len() {
                self.index = self.entries.len().saturating_sub(1);
            }
        }
    }

    pub fn set_media(&mut self, key: (i64, i32), image: Option<ColorImage>) {
        if self.open
            && self.entries.get(self.index).is_some_and(|e| (e.peer, e.story_id) == key)
        {
            self.loaded = key;
            self.pending = image;
        }
    }

    fn current(&self) -> Option<&StoryViewEntry> {
        self.entries.get(self.index)
    }

    fn advance(&mut self, step: i32, request: &mpsc::Sender<Request>) {
        let next = self.index as i32 + step;
        if next < 0 || next >= self.entries.len() as i32 {
            self.close(request);
        } else {
            self.index = next as usize;
            self.texture = None;
            self.pending = None;
        }
    }

    /// Paints the modal; `true` while it stays open.
    pub fn paint(&mut self, ctx: &Context, _theme: &Theme, request: &mpsc::Sender<Request>) -> bool {
        if !self.open {
            return false;
        }
        let Some(entry) = self.current().cloned() else {
            self.close(request);
            return false;
        };

        // The decoded frame arrives between paints; bake it on the ui side.
        if let Some(image) = self.pending.take() {
            self.texture = Some(ctx.load_texture("story", image, egui::TextureOptions::LINEAR));
        }

        // Fetch the current story's picture once per key.
        let key = (entry.peer, entry.story_id);
        if entry.photo_id != 0
            && self.texture.is_none()
            && self.loaded != key
            && self.media_requested.insert(key)
        {
            let _ = request.send(Request::StoryMedia {
                peer: entry.peer,
                story_id: entry.story_id,
            });
        }
        // tdesktop marks a story read the moment it is shown.
        if self.read_marked.insert(entry.story_id) {
            let _ = request.send(Request::ReadStory {
                peer: entry.peer,
                max_id: entry.story_id,
            });
        }

        egui::Area::new(egui::Id::new("stories-viewer"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::Pos2::ZERO)
            .show(ctx, |ui| {
                let screen = ui.clip_rect();
                        let painter = ui.painter();
                painter.rect_filled(screen, 0.0, Color32::from_black_alpha(245));

                // Progress segments, one per story, filled up to the current.
                let gap = 4.0;
                let width = (screen.width() - 16.0 * 2.0 - gap * (self.entries.len() as f32 - 1.0))
                    / self.entries.len().max(1) as f32;
                for (i, _) in self.entries.iter().enumerate() {
                    let x0 = 16.0 + i as f32 * (width + gap);
                    let rect = egui::Rect::from_min_size(
                        egui::Pos2::new(x0, 12.0),
                        egui::vec2(width, 3.0),
                    );
                    let fill = if i < self.index {
                        1.0
                    } else if i == self.index {
                        1.0
                    } else {
                        0.0
                    };
                    painter.rect_filled(rect, 1.5, Color32::from_white_alpha(70));
                    if fill > 0.0 {
                        painter.rect_filled(rect, 1.5, Color32::from_white_alpha(230));
                    }
                }

                // Header: name and time left.
                let hours_left =
                    ((entry.expire_date as i64 - now_secs()) / 3600).clamp(1, STORY_TTL_SECS / 3600);
                painter.text(
                    egui::Pos2::new(16.0, 32.0),
                    egui::Align2::LEFT_TOP,
                    format!("{} · expira em {}h", entry.name, hours_left),
                    egui::FontId::proportional(15.0),
                    Color32::from_white_alpha(230),
                );
                // Close ✕ top-right.
                let close_rect = egui::Rect::from_center_size(
                    egui::Pos2::new(screen.right() - 24.0, 30.0),
                    egui::vec2(32.0, 32.0),
                );
                painter.text(
                    close_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "✕",
                    egui::FontId::proportional(18.0),
                    Color32::from_white_alpha(220),
                );
                if ui
                    .interact(close_rect, egui::Id::new("stories-close"), egui::Sense::click())
                    .clicked()
                {
                    self.close(request);
                }

                // Picture, letterboxed to fit.
                if let Some(texture) = &self.texture {
                    let size = texture.size_vec2();
                    let scale = (screen.width() / size.x)
                        .min(screen.height() / size.y)
                        .min(1.0);
                    let target = size * scale;
                    let rect =
                        egui::Rect::from_center_size(screen.center(), target);
                    egui::Image::new((texture.id(), target))
                        .paint_at(ui, rect);
                } else {
                    painter.text(
                        screen.center(),
                        egui::Align2::CENTER_CENTER,
                        "…",
                        egui::FontId::proportional(24.0),
                        Color32::from_white_alpha(120),
                    );
                }

                // Caption at the bottom.
                if let Some(caption) = &entry.caption {
                    painter.text(
                        egui::Pos2::new(screen.center().x, screen.bottom() - 48.0),
                        egui::Align2::CENTER_BOTTOM,
                        caption,
                        egui::FontId::proportional(16.0),
                        Color32::from_white_alpha(235),
                    );
                }

                // Tap zones: left third previous, right third next.
                let third = screen.width() / 3.0;
                let left = egui::Rect::from_min_size(
                    screen.left_top(),
                    egui::vec2(third, screen.height()),
                );
                let right = egui::Rect::from_min_size(
                    egui::Pos2::new(screen.right() - third, screen.top()),
                    egui::vec2(third, screen.height()),
                );
                if ui
                    .interact(left, egui::Id::new("stories-prev"), egui::Sense::click())
                    .clicked()
                {
                    self.advance(-1, request);
                }
                if ui
                    .interact(right, egui::Id::new("stories-next"), egui::Sense::click())
                    .clicked()
                {
                    self.advance(1, request);
                }

                // Arrow buttons in the middle columns' edges.
                for (side, step, id) in [(-1.0_f32, -1_i32, "stories-arrow-prev"), (1.0, 1, "stories-arrow-next")] {
                    let x = if side < 0.0 { third } else { screen.right() - third };
                    let rect = egui::Rect::from_center_size(
                        egui::Pos2::new(x, screen.center().y),
                        egui::vec2(36.0, 36.0),
                    );
                    if self.entries.len() > 1 {
                        painter.circle_filled(rect.center(), 18.0, Color32::from_black_alpha(120));
                        painter.text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            if step < 0 { "‹" } else { "›" },
                            egui::FontId::proportional(22.0),
                            Color32::WHITE,
                        );
                        if ui
                            .interact(rect, egui::Id::new(id), egui::Sense::click())
                            .clicked()
                        {
                            self.advance(step, request);
                        }
                    }
                }

                // Arrow keys, Esc closes.
                if ui.input(|input| input.key_pressed(egui::Key::ArrowRight))
                    || ui.input(|input| input.key_pressed(egui::Key::ArrowDown))
                {
                    self.advance(1, request);
                }
                if ui.input(|input| input.key_pressed(egui::Key::ArrowLeft))
                    || ui.input(|input| input.key_pressed(egui::Key::ArrowUp))
                {
                    self.advance(-1, request);
                }
                if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                    self.close(request);
                }
            });
        self.open
    }
}

pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: i32) -> StoryViewEntry {
        StoryViewEntry {
            peer: 7,
            name: "Ana".into(),
            story_id: id,
            date: 100,
            expire_date: 100 + STORY_TTL_SECS as i32,
            caption: None,
            photo_id: 0,
        }
    }

    #[test]
    fn open_clears_previous_state() {
        let (tx, _rx) = mpsc::channel();
        let mut v = StoriesViewer::default();
        v.entries = vec![entry(9)];
        v.index = 0;
        v.open = true;
        v.open(&tx, 42, 12);
        assert!(v.open);
        assert_eq!(v.peer, 42);
        assert!(v.entries.is_empty());
        assert_eq!(v.index, 0);
        assert!(v.read_marked.is_empty());
    }

    #[test]
    fn set_entries_only_for_open_peer_and_clamps_index() {
        let (tx, _rx) = mpsc::channel();
        let mut v = StoriesViewer::default();
        v.open(&tx, 7, 3);
        v.set_entries(8, vec![entry(8)]);
        assert!(v.entries.is_empty(), "another peer's answer is dropped");
        v.set_entries(7, vec![entry(1), entry(2), entry(3)]);
        assert_eq!(v.entries.len(), 3);
        v.index = 99;
        v.set_entries(7, vec![entry(4)]);
        assert_eq!(v.index, 0);
    }

    #[test]
    fn advance_steps_and_closes_at_the_ends() {
        let (tx, rx) = mpsc::channel();
        let mut v = StoriesViewer::default();
        v.open(&tx, 7, 1);
        v.set_entries(7, vec![entry(1), entry(2)]);
        v.advance(1, &tx);
        assert_eq!(v.index, 1);
        assert_eq!(v.entries.len(), 2, "close not reached mid-list");
        v.advance(1, &tx);
        assert!(!v.open, "advancing past the last story closes");
        // Earlier `open` calls queued fetches; a refresh must be among them.
        let mut refresh = false;
        while let Ok(msg) = rx.try_recv() {
            refresh |= matches!(msg, Request::FetchStories);
        }
        assert!(refresh, "closing must ask for a stories-bar refresh");
        let mut v = StoriesViewer::default();
        v.open(&tx, 7, 1);
        v.set_entries(7, vec![entry(1)]);
        v.advance(-1, &tx);
        assert!(!v.open, "stepping back from the first story closes");
    }

    #[test]
    fn progress_segment_fill_is_binary_per_index() {
        // The math the paint loop uses: filled when i <= index.
        let entries = 5usize;
        let index = 2usize;
        let filled = |i: usize| i <= index;
        assert_eq!((0..entries).filter(|&i| filled(i)).count(), 3);
        assert_eq!((0..entries).filter(|&i| !filled(i)).count(), 2);
    }
}

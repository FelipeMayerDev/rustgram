//! Photos open in full quality: disk prefetch, decode-ahead and fallbacks.

use super::tests::make_visual_v2_test_app;
use super::*;

const PEER: i64 = 77;

struct Viewer {
    ctx: egui::Context,
    app: CacheChat,
    requests: mpsc::Receiver<Request>,
    updates: mpsc::Sender<Update>,
}

/// Photo quads one frame painted: texture name, pixel size, tint, bounds.
type Painted = Vec<(String, [usize; 2], Color32, Rect)>;

fn photo(id: i32) -> MessageRow {
    let mut row = fixture_message(PEER, id, "", 1_700_000_000 + i64::from(id));
    row.kind = "photo".into();
    // As stored by the core: the size of the full photo, not of the thumbnail.
    (row.image_w, row.image_h) = (2560, 1920);
    row
}

fn picture(w: usize, h: usize) -> ColorImage {
    ColorImage::filled([w, h], Color32::RED)
}

impl Viewer {
    /// Five photos (1..=5) with their bubble thumbnails already loaded.
    fn new() -> Self {
        let ctx = egui::Context::default();
        let mut app = make_visual_v2_test_app(&ctx, false, true);
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let (request, requests) = mpsc::channel();
        let (updates, incoming) = mpsc::channel();
        app.request = request;
        app.updates = incoming;
        app.connected = false;
        app.peer = Some(PEER);
        app.pending = false;
        app.history = (1..=5).map(photo).collect();
        app.pictures = Pictures::new();
        for id in 1..=5 {
            app.pictures.finish(&ctx, (PEER, id), Some(picture(640, 480)));
        }
        let mut viewer = Self { ctx, app, requests, updates };
        // egui draws an area invisibly the first time, to measure it.
        viewer.open(1);
        viewer.frame();
        viewer.answer(1, false, None);
        viewer.frame();
        viewer.close();
        viewer.asked();
        viewer.app.connected = true;
        viewer
    }

    fn open(&mut self, id: i32) {
        self.app.viewer_transition_at = None;
        self.app.viewer_closing_at = None;
        self.app.media_viewer = Some((PEER, id));
    }

    fn close(&mut self) {
        self.app.close_media_viewer();
        self.frame();
        self.frame();
        assert!(self.app.media_viewer.is_none() && self.app.viewer_full.is_empty());
    }

    fn frame(&mut self) -> Painted {
        self.app.receive(&self.ctx);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(input, |ui| app.media_viewer(ui.ctx()));
        out.textures_delta.clear();
        let textures = self.ctx.tex_manager();
        let textures = textures.read();
        out.shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Mesh(mesh) => {
                    let meta = textures.meta(mesh.texture_id)?;
                    let named = meta.name == "foto do visualizador"
                        || meta.name == "miniatura do histórico";
                    named.then(|| {
                        (meta.name.clone(), meta.size, mesh.vertices[0].color, mesh.calc_bounds())
                    })
                }
                _ => None,
            })
            .collect()
    }

    /// Full-image and prefetch requests sent since the last call.
    fn asked(&self) -> (Vec<(i32, bool)>, Vec<i32>) {
        let (mut full, mut prefetch) = (Vec::new(), Vec::new());
        for request in self.requests.try_iter() {
            match request {
                Request::FullImage { key, cached_only } => full.push((key.1, cached_only)),
                Request::PrefetchPhoto { key, .. } => prefetch.push(key.1),
                _ => {}
            }
        }
        (full, prefetch)
    }

    fn answer(&self, id: i32, cached_only: bool, image: Option<ColorImage>) {
        self.updates.send(Update::FullImage { key: (PEER, id), cached_only, image }).unwrap();
    }

    fn wait_out_the_hold(&mut self) {
        for photo in &mut self.app.viewer_full {
            photo.asked -= VIEWER_DECODE_HOLD;
        }
    }

    fn prefetch(&mut self, ids: std::ops::RangeInclusive<i32>) -> Vec<i32> {
        self.app.prefetch_photos(ids.map(|id| (PEER, id)));
        self.asked().1
    }
}

fn assert_full(painted: &Painted, size: [usize; 2]) {
    assert_eq!(painted.len(), 1, "{painted:?}");
    assert_eq!((painted[0].0.as_str(), painted[0].1), ("foto do visualizador", size));
    assert_eq!(painted[0].2, Color32::WHITE);
}

/// A photo-like 2560 × 1920 JPEG: gradients plus grain.
fn large_jpeg() -> Vec<u8> {
    let image = image::RgbImage::from_fn(2560, 1920, |x, y| {
        let grain = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)).rotate_left(13) % 24;
        let wave = ((x as f32 / 90.0).sin() * (y as f32 / 70.0).cos() * 50.0 + 100.0) as u32;
        image::Rgb([(wave + grain) as u8, (x / 12 + grain) as u8, (y / 9 + grain) as u8])
    });
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 87)
        .encode_image(&image)
        .unwrap();
    bytes
}

/// Real files, decoder and worker thread; no network. Prints the time from
/// click to the first painted frame (run with `--nocapture`).
#[test]
fn photos_on_disk_open_step_and_reopen_in_full_quality() {
    let mut v = Viewer::new();
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("messages")).unwrap();
    let jpeg = large_jpeg();
    for id in 1..=5 {
        std::fs::write(online::photo_full_path(root.path(), PEER, id), &jpeg).unwrap();
    }
    let (request, updates) =
        viewer_filmstrip_image_worker(v.ctx.clone(), root.path().to_path_buf());
    (v.app.request, v.app.updates) = (request, updates);
    let first_painted = |v: &mut Viewer| {
        let clicked = Instant::now();
        loop {
            // A busy test machine must not run out the hold; the time is printed.
            for photo in &mut v.app.viewer_full {
                photo.asked = Instant::now();
            }
            let painted = v.frame();
            if !painted.is_empty() {
                return (clicked.elapsed(), painted);
            }
            assert!(clicked.elapsed() < Duration::from_secs(60), "nothing was painted");
            std::thread::sleep(Duration::from_millis(4));
        }
    };

    v.open(3);
    let (took, painted) = first_painted(&mut v);
    eprintln!("click to full photo ({} KB JPEG): {took:?}", jpeg.len() / 1024);
    assert_full(&painted, [2560, 1920]);

    // The neighbours decode while the first photo is looked at.
    while v.app.viewer_full.iter().any(|photo| photo.result.is_none()) {
        v.frame();
        std::thread::sleep(Duration::from_millis(4));
    }
    v.app.navigate_media_viewer((PEER, 4));
    assert_full(&v.frame(), [2560, 1920]);
    v.app.navigate_media_viewer((PEER, 3));
    assert_full(&v.frame(), [2560, 1920]);
    assert!(v.app.viewer_full.len() <= 3, "only the photo and its neighbours stay decoded");

    v.close();
    v.open(3);
    let (took, painted) = first_painted(&mut v);
    eprintln!("reopen to full photo: {took:?}");
    assert_full(&painted, [2560, 1920]);
}

#[test]
fn decoding_never_enlarges_a_photo() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("photo.png");
    image::RgbImage::new(300, 200).save(&path).unwrap();
    assert_eq!(decode_photo(&path, FULL_PHOTO_SIDE, 64 << 20).unwrap().size, [300, 200]);
    assert_eq!(decode_photo(&path, (150, 150), 64 << 20).unwrap().size, [150, 100]);
}

#[test]
fn a_photo_not_yet_downloaded_waits_dimmed_at_its_final_place() {
    let mut v = Viewer::new();
    v.open(3);
    assert!(v.frame().is_empty(), "a disk read gets a moment before anything shows");
    assert!(v.app.viewer_transition_at.is_none(), "the opening fade waits too");
    assert_eq!(v.asked().0, [(3, false), (4, true), (2, true)], "the opened photo goes first");

    v.wait_out_the_hold();
    let waiting = v.frame();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].0, "miniatura do histórico");
    assert_eq!(waiting[0].2, Color32::from_gray(110), "dimmed under the spinner");

    v.answer(3, false, Some(picture(2560, 1920)));
    let full = v.frame();
    assert_full(&full, [2560, 1920]);
    assert_eq!(full[0].3, waiting[0].3, "same size and position");
}

#[test]
fn a_failed_download_shows_the_thumbnail_and_retries_on_reopen() {
    let mut v = Viewer::new();
    v.open(3);
    v.frame();
    v.asked();
    v.answer(3, false, None);
    let painted = v.frame();
    assert_eq!(painted.len(), 1);
    assert_eq!((painted[0].0.as_str(), painted[0].2), ("miniatura do histórico", Color32::WHITE));
    v.frame();
    assert!(v.asked().0.is_empty(), "no retry loop while it is open");

    v.close();
    v.open(3);
    v.frame();
    assert!(v.asked().0.contains(&(3, false)));
}

#[test]
fn late_results_never_replace_the_photo_on_screen() {
    let mut v = Viewer::new();
    v.open(1);
    v.frame();
    v.answer(1, false, Some(picture(2560, 1920)));
    assert_full(&v.frame(), [2560, 1920]);
    v.app.navigate_media_viewer((PEER, 4));
    v.frame();
    assert!(v.app.viewer_full.iter().all(|photo| photo.key.1 != 1), "photo 1 is dropped");

    // A late download of the old photo, and the disk miss of this one from
    // when it was a neighbour: neither answers for the photo on screen.
    v.answer(1, false, Some(picture(100, 100)));
    v.answer(4, true, None);
    v.frame();
    assert!(v.app.viewer_full.iter().any(|photo| photo.key.1 == 4 && photo.result.is_none()));
    v.answer(4, false, Some(picture(2000, 1500)));
    assert_full(&v.frame(), [2000, 1500]);
    v.answer(1, false, Some(picture(100, 100)));
    assert_full(&v.frame(), [2000, 1500]);
}

#[test]
fn a_neighbour_missing_on_disk_is_prefetched_then_decoded() {
    let mut v = Viewer::new();
    v.open(3);
    v.frame();
    assert_eq!(v.asked(), (vec![(3, false), (4, true), (2, true)], vec![]), "nothing else first");
    v.answer(4, true, None);
    v.answer(2, true, None);
    v.answer(3, false, Some(picture(2560, 1920)));
    v.frame();
    assert_eq!(v.asked(), (vec![], vec![4, 2]));

    v.updates.send(Update::PhotoPrefetched((PEER, 4), None)).unwrap();
    v.frame();
    assert_eq!(v.asked().0, [(4, true)]);
    v.answer(4, true, Some(picture(2560, 1920)));
    v.frame();
    v.app.navigate_media_viewer((PEER, 4));
    assert_full(&v.frame(), [2560, 1920]);

    // Stepping onto one that is still missing downloads it at once.
    v.asked();
    v.app.navigate_media_viewer((PEER, 5));
    v.frame();
    v.answer(5, true, None);
    v.frame();
    assert!(v.asked().0.contains(&(5, false)));
}

#[test]
fn photo_prefetch_is_bounded_unique_and_yields_to_the_rest() {
    let mut v = Viewer::new();
    assert_eq!(v.prefetch(1..=5), [1, 2], "two at once");
    assert!(v.prefetch(1..=5).is_empty());
    v.updates.send(Update::PhotoPrefetched((PEER, 1), None)).unwrap();
    v.app.receive(&v.ctx);
    assert_eq!(v.prefetch(1..=5), [3], "one ended, and none is sent twice");

    let mut v = Viewer::new();
    v.app.pictures.pending.push((PEER, 9));
    assert!(v.prefetch(1..=5).is_empty(), "bubble thumbnails first");
    v.app.pictures.pending.clear();
    v.app.pending = true;
    assert!(v.prefetch(1..=5).is_empty(), "messages first");
    v.app.pending = false;
    v.open(3);
    v.frame();
    v.asked();
    assert!(v.prefetch(1..=5).is_empty(), "the opened photo first");
    v.answer(3, false, None);
    v.app.receive(&v.ctx);
    assert_eq!(v.prefetch(1..=5), [1, 2]);
}

#[test]
fn photo_prefetch_honours_settings_and_flood_waits() {
    let mut v = Viewer::new();
    v.app.auto_download.photos = false;
    assert!(v.prefetch(1..=5).is_empty(), "automatic photo download off");
    v.app.auto_download.photos = true;
    v.app.power_saving.prefetch = false;
    assert!(v.prefetch(1..=5).is_empty(), "prefetch off");
    v.app.power_saving.prefetch = true;
    v.app.connected = false;
    assert!(v.prefetch(1..=5).is_empty(), "offline");
    v.app.connected = true;
    v.app.prefetch_usage = Some((Instant::now(), PREFETCH_CACHE_LIMIT + 1));
    assert!(v.prefetch(1..=5).is_empty(), "cache full");
    v.app.prefetch_usage = None;

    v.app.auto_download.limit_mb = 5;
    v.app.prefetch_photos([(PEER, 1)].into_iter());
    assert!(v.requests.try_iter().any(|request| {
        matches!(request, Request::PrefetchPhoto { key: (PEER, 1), limit: 5_000_000 })
    }));

    v.updates.send(Update::PhotoPrefetched((PEER, 1), Some(30))).unwrap();
    v.app.receive(&v.ctx);
    assert!(v.prefetch(1..=5).is_empty(), "Telegram asked to wait");
    v.app.photo_prefetch_hold = Some(Instant::now());
    assert_eq!(v.prefetch(1..=5), [1, 2], "the refused photo is tried again");
}

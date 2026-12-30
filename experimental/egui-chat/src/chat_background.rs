//! Turns a Telegram background (picture, colors, pattern) into one opaque
//! picture, drawn to cover the chat.
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::mpsc,
};

use eframe::egui::{self, Color32, ColorImage, Painter, Pos2, Rect, TextureHandle, TextureOptions, Vec2, pos2};
use image::imageops::{self, FilterType};
use rustgram_core::wallpapers::{ChatBackground, Wallpaper};

/// Patterns are laid out on this canvas: sharp up to a 1440p window.
const CANVAS: [u32; 2] = [2560, 1440];
pub const THUMB: [u32; 2] = [300, 174];
/// Backgrounds kept ready, so going back to a chat does not blink.
const KEPT: usize = 4;

type Composed = Result<(ColorImage, ColorImage), String>;

pub struct Shown {
    key: String,
    pub sharp: TextureHandle,
    /// Small and blurred, for the glass surfaces.
    pub glass: TextureHandle,
}

pub struct Backgrounds {
    /// This device's choice from Telegram's gallery.
    pub chosen: Option<Wallpaper>,
    /// What Telegram keeps for each chat, and the chats already asked about.
    pub chats: HashMap<i64, ChatBackground>,
    pub asked: HashSet<i64>,
    pub gallery: Vec<Wallpaper>,
    pub gallery_asked: bool,
    pub thumbs: HashMap<String, TextureHandle>,
    shown: Vec<Shown>,
    pub loading: Option<String>,
    pub failed: HashSet<String>,
    channel: (mpsc::Sender<(String, Composed)>, mpsc::Receiver<(String, Composed)>),
}

impl Backgrounds {
    pub fn new(chosen: Option<Wallpaper>, chats: HashMap<i64, ChatBackground>) -> Self {
        Self {
            chosen,
            chats,
            asked: HashSet::new(),
            gallery: Vec::new(),
            gallery_asked: false,
            thumbs: HashMap::new(),
            shown: Vec::new(),
            loading: None,
            failed: HashSet::new(),
            channel: mpsc::channel(),
        }
    }

    /// Another account: only this device's choice stays.
    pub fn forget_account(&mut self) {
        *self = Self::new(self.chosen.take(), HashMap::new());
    }

    fn of_chat(&self, peer: Option<i64>, night: bool) -> Option<&Wallpaper> {
        let chat = self.chats.get(&peer?)?;
        if night { chat.dark.as_ref() } else { chat.light.as_ref() }
    }

    /// The chat's own background wins over the general one.
    pub fn wanted(&self, peer: Option<i64>, night: bool) -> Option<&Wallpaper> {
        self.of_chat(peer, night).or(self.chosen.as_ref())
    }

    pub fn is_ready(&self, key: &str) -> bool {
        self.shown.iter().any(|shown| shown.key == key)
    }

    /// What to draw now; until the chat's own is ready, the general one.
    pub fn current(&self, peer: Option<i64>, night: bool) -> Option<&Shown> {
        [self.of_chat(peer, night), self.chosen.as_ref()].into_iter().flatten()
            .find_map(|paper| self.shown.iter().find(|shown| shown.key == paper.key()))
    }

    /// Composes `paper` off the UI thread; `file` is already downloaded.
    pub fn compose(&mut self, ctx: &egui::Context, paper: Wallpaper, file: Option<std::path::PathBuf>) {
        let key = paper.key();
        self.loading = Some(key.clone());
        let (tx, ctx) = (self.channel.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = compose(&paper, file.as_deref(), CANVAS).map(|image| (color_image(&image), color_image(&glass(&image))));
            if tx.send((key, result)).is_ok() {
                ctx.request_repaint();
            }
        });
    }

    /// Takes the composed pictures in.
    pub fn receive(&mut self, ctx: &egui::Context) {
        while let Ok((key, result)) = self.channel.1.try_recv() {
            if self.loading.as_ref() == Some(&key) {
                self.loading = None;
            }
            match result {
                Ok((sharp, glass)) if !self.is_ready(&key) => {
                    let load = |name, image| ctx.load_texture(format!("{name} {key}"), image, TextureOptions::LINEAR);
                    let (sharp, glass) = (load("background", sharp), load("background glass", glass));
                    self.shown.insert(0, Shown { key, sharp, glass });
                    self.shown.truncate(KEPT);
                }
                Ok(_) => {}
                Err(error) => {
                    eprintln!("background: {error}");
                    self.failed.insert(key);
                }
            }
        }
    }
}

/// The part of a picture that fills `area` without stretching.
pub fn cover_uv(picture: Vec2, area: Vec2) -> Rect {
    let shown = area / (area.x / picture.x).max(area.y / picture.y) / picture;
    Rect::from_center_size(pos2(0.5, 0.5), shown)
}

pub fn paint(painter: &Painter, area: Rect, radius: u8, texture: egui::TextureId, picture: Vec2) {
    painter.add(egui::epaint::RectShape::filled(area, radius, Color32::WHITE).with_texture(texture, cover_uv(picture, area.size())));
}

/// Where the background is drawn this frame, for the glass surfaces over it.
#[derive(Clone, Copy)]
pub struct GlassBackground {
    pub area: Rect,
    pub texture: egui::TextureId,
    pub picture: Vec2,
}

impl GlassBackground {
    pub fn id() -> egui::Id {
        egui::Id::new("rustgram-chat-background-glass")
    }

    pub fn uv(&self, rect: Rect) -> Rect {
        let uv = cover_uv(self.picture, self.area.size());
        let at = |p: Pos2| uv.lerp_inside((p - self.area.min) / self.area.size());
        Rect::from_min_max(at(rect.min), at(rect.max))
    }
}

pub fn color_image(image: &image::RgbImage) -> ColorImage {
    ColorImage::from_rgb([image.width() as usize, image.height() as usize], image.as_raw())
}

fn glass(image: &image::RgbImage) -> image::RgbImage {
    let height = (96 * image.height() / image.width()).max(1);
    imageops::blur(&imageops::resize(image, 96, height, FilterType::Triangle), 2.0)
}

/// `file` is the background's own file or, for a card, its preview.
pub fn compose(paper: &Wallpaper, file: Option<&Path>, canvas: [u32; 2]) -> Result<image::RgbImage, String> {
    let [width, height] = canvas;
    let bytes = file.map(rustgram_core::vault::read_media).transpose().map_err(|error| error.to_string())?;
    let Some(bytes) = bytes else {
        return Ok(if paper.colors.len() < 2 { gradient(paper, 1, 1) } else { gradient(paper, width.min(320), height.min(180)) });
    };
    if !paper.pattern {
        let image = image::load_from_memory(&bytes).map_err(|error| error.to_string())?;
        let image = if image.width() > width || image.height() > width { image.resize(width, width, FilterType::Triangle) } else { image };
        // The apps blur at a fixed size, so the look does not depend on the file.
        return Ok(if paper.blur { imageops::blur(&image.resize(450, 450, FilterType::Triangle).into_rgb8(), 6.0) } else { image.into_rgb8() });
    }
    let mask = pattern_mask(&bytes, height)?;
    let strength = paper.intensity.unsigned_abs() as f32 / 100.0 / 255.0;
    let colors = gradient(paper, 160, 90);
    let mut out = imageops::resize(&colors, width, height, FilterType::Triangle);
    // Whole patterns side by side, one of them in the middle.
    let left = mask.width() - (width / 2 + mask.width() - mask.width() / 2) % mask.width();
    for (x, y, pixel) in out.enumerate_pixels_mut() {
        let alpha = f32::from(mask.get_pixel((x + left) % mask.width(), y.min(mask.height() - 1)).0[0]) * strength;
        for channel in &mut pixel.0 {
            let color = f32::from(*channel);
            *channel = if paper.intensity < 0 {
                color * alpha
            } else {
                // Soft light with a black pattern.
                color * (1.0 - alpha) + color * color / 255.0 * alpha
            }.round() as u8;
        }
    }
    Ok(out)
}

/// How strongly the pattern covers each pixel, `height` tall. The file is a
/// gzipped SVG; its preview is a picture.
fn pattern_mask(bytes: &[u8], height: u32) -> Result<image::GrayImage, String> {
    use std::io::Read;
    if !bytes.starts_with(&[0x1f, 0x8b]) {
        let image = image::load_from_memory(bytes).map_err(|error| error.to_string())?.into_rgba8();
        let transparent = image.pixels().any(|pixel| pixel.0[3] < 255);
        let mask = image::GrayImage::from_fn(image.width(), image.height(), |x, y| {
            let [r, g, b, a] = image.get_pixel(x, y).0;
            image::Luma([if transparent { a } else { 255 - ((u16::from(r) + u16::from(g) + u16::from(b)) / 3) as u8 }])
        });
        let width = (image.width() * height / image.height()).max(1);
        return Ok(imageops::resize(&mask, width, height, FilterType::Triangle));
    }
    let mut svg = Vec::new();
    // A pattern is a few hundred KB; the limit is against a hostile file.
    flate2::read::GzDecoder::new(bytes).take(16 << 20).read_to_end(&mut svg).map_err(|error| error.to_string())?;
    let tree = resvg::usvg::Tree::from_data(&svg, &resvg::usvg::Options::default()).map_err(|error| error.to_string())?;
    let scale = height as f32 / tree.size().height();
    let width = ((tree.size().width() * scale).round() as u32).clamp(1, 4 * height);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height).ok_or("empty pattern")?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    Ok(image::GrayImage::from_fn(width, height, |x, y| image::Luma([pixmap.data()[((y * width + x) * 4 + 3) as usize]])))
}

/// One color, a line between two, or Telegram's freeform mix of three or four.
fn gradient(paper: &Wallpaper, width: u32, height: u32) -> image::RgbImage {
    // Where each color sits; the rotation walks them around in 45° steps.
    const PLACES: [[f32; 2]; 8] = [
        [0.80, 0.10], [0.60, 0.20], [0.35, 0.25], [0.25, 0.60],
        [0.20, 0.90], [0.40, 0.80], [0.65, 0.75], [0.75, 0.40],
    ];
    let colors: Vec<[f32; 3]> = paper.colors.iter()
        .map(|color| [16, 8, 0].map(|shift| (color >> shift & 0xff) as f32)).collect();
    let mix = |weights: &[f32]| {
        let total: f32 = weights.iter().sum();
        image::Rgb([0, 1, 2].map(|channel| {
            (colors.iter().zip(weights).map(|(color, weight)| color[channel] * weight).sum::<f32>() / total).round() as u8
        }))
    };
    let turn = paper.rotation.rem_euclid(360);
    let (sin, cos) = (turn as f32).to_radians().sin_cos();
    let longest = sin.abs().max(cos.abs());
    // From the first color to the second, corner to corner on diagonals.
    let line = [-sin / longest, cos / longest];
    image::RgbImage::from_fn(width, height, |x, y| {
        let (x, y) = ((x as f32 + 0.5) / width as f32 - 0.5, (y as f32 + 0.5) / height as f32 - 0.5);
        match colors.len() {
            // The apps' color under a pattern that brings none.
            0 => image::Rgb([213, 223, 233]),
            1 => mix(&[1.0]),
            2 => {
                let size = [width as f32, height as f32];
                let line = [line[0] * size[0], line[1] * size[1]];
                let along = (x * size[0] * line[0] + y * size[1] * line[1]) / (line[0] * line[0] + line[1] * line[1]) + 0.5;
                mix(&[1.0 - along.clamp(0.0, 1.0), along.clamp(0.0, 1.0)])
            }
            _ => {
                let swirl = 0.35 * x.hypot(y);
                let (sin, cos) = (swirl * swirl * 6.4).sin_cos();
                let at = [(0.5 + x * cos - y * sin).clamp(0.0, 1.0), (0.5 + x * sin + y * cos).clamp(0.0, 1.0)];
                let weights: Vec<f32> = (0..colors.len()).map(|index| {
                    let place = PLACES[(index * 2 + turn as usize / 45) % PLACES.len()];
                    (0.9 - (at[0] - place[0]).hypot(at[1] - place[1])).max(0.0).powi(4).max(1e-6)
                }).collect();
                mix(&weights)
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paper(json: &str) -> Wallpaper {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn a_picture_covers_the_area_without_stretching() {
        assert_eq!(cover_uv(egui::vec2(100.0, 100.0), egui::vec2(200.0, 100.0)), Rect::from_min_max(pos2(0.0, 0.25), pos2(1.0, 0.75)));
        let glass = GlassBackground { area: Rect::from_min_size(pos2(10.0, 0.0), egui::vec2(200.0, 100.0)), texture: Default::default(), picture: egui::vec2(100.0, 100.0) };
        assert_eq!(glass.uv(glass.area), cover_uv(glass.picture, glass.area.size()));
    }

    #[test]
    fn two_colors_follow_the_rotation() {
        let red_blue = |rotation: i32| gradient(&paper(&format!(r#"{{"colors":[16711680,255],"rotation":{rotation}}}"#)), 40, 20);
        let red = |image: &image::RgbImage, x, y| image.get_pixel(x, y).0[0] > 200;
        assert!(red(&red_blue(0), 20, 0) && !red(&red_blue(0), 20, 19));
        assert!(red(&red_blue(45), 39, 0) && !red(&red_blue(45), 0, 19));
        assert!(red(&red_blue(270), 0, 10) && !red(&red_blue(270), 39, 10));
        assert_eq!(gradient(&paper(r#"{"colors":[1122867]}"#), 1, 1).get_pixel(0, 0).0, [0x11, 0x22, 0x33]);
    }

    #[test]
    fn a_pattern_darkens_the_colors_or_lets_them_through_black() {
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 20"><rect width="5" height="20"/></svg>"#).unwrap();
        let file = std::env::temp_dir().join(format!("rustgram-pattern-{}", std::process::id()));
        std::fs::write(&file, gz.finish().unwrap()).unwrap();
        let tones = |intensity: i32| {
            let paper = paper(&format!(r#"{{"pattern":true,"colors":[8421504],"intensity":{intensity}}}"#));
            let image = compose(&paper, Some(&file), [40, 20]).unwrap();
            let mut tones: Vec<u8> = image.pixels().map(|pixel| pixel.0[0]).collect();
            tones.sort_unstable();
            (tones[0], tones[tones.len() - 1])
        };
        assert_eq!(tones(100), (64, 128));
        assert_eq!(tones(-50), (0, 64));
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn the_chat_wins_over_the_general_choice_until_another_account() {
        let mut backgrounds = Backgrounds::new(Some(paper(r#"{"id":1}"#)), HashMap::new());
        let of_chat = ChatBackground { theme: None, light: None, dark: Some(paper(r#"{"id":2}"#)) };
        backgrounds.chats.insert(7, of_chat);
        let id = |b: &Backgrounds, peer, night| b.wanted(peer, night).map(|paper| paper.id);
        assert_eq!([id(&backgrounds, Some(7), true), id(&backgrounds, Some(7), false), id(&backgrounds, Some(8), true)], [Some(2), Some(1), Some(1)]);
        backgrounds.forget_account();
        assert_eq!(id(&backgrounds, Some(7), true), Some(1));
    }
}

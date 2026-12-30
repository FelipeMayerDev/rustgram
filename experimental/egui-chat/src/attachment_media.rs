//! Background media inspection for the attachment composer.
//!
//! Image decoding and video probing can take long enough to stall the egui
//! frame loop, so the cache owns those jobs on worker threads. UI code calls
//! [`AttachmentMediaCache::request`] while the attachment is visible and
//! [`AttachmentMediaCache::get`] to read the last completed result.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use egui::{ColorImage, Context};
use image::{DynamicImage, ImageReader, Limits};

const CACHE_LIMIT: usize = 128;
const IMAGE_PREVIEW_EDGE: u32 = 512;
const VIDEO_THUMB_EDGE: u32 = 320;
const VIDEO_PROBE_TIMEOUT: Duration = Duration::from_secs(6);
const MAX_IMAGE_EDGE: u32 = 32_768;
const MAX_IMAGE_ALLOC: u64 = 256 * 1024 * 1024;

/// A completed attachment inspection. For a video, `video_upload_metadata`
/// returns the duration, dimensions and JPEG poster expected by Telegram's
/// upload request when the active platform has a video backend.
#[derive(Clone, Debug)]
pub struct AttachmentPreview {
    /// Aspect preserving image or video poster, ready for `Context::load_texture`.
    pub thumbnail: Option<ColorImage>,
    /// Whether the filename has a supported video extension.
    pub is_video: bool,
    /// Pixel dimensions of the decoded image or video frame.
    pub dimensions: Option<[u32; 2]>,
    /// Duration rounded to whole seconds, with a minimum of one second.
    pub duration: Option<Duration>,
    /// Compressed poster for Telegram's video upload thumbnail field.
    pub video_thumbnail_jpeg: Option<Vec<u8>>,
    /// A decode or probe failure. A completed item may still have a thumbnail.
    pub error: Option<String>,
}

impl AttachmentPreview {
    /// Upload metadata in the shape consumed by the attachment send request.
    pub fn video_upload_metadata(&self) -> Option<(u64, i32, i32, Vec<u8>)> {
        if !self.is_video || self.error.is_some() {
            return None;
        }
        let seconds = self.duration?.as_secs().max(1);
        let [width, height] = self.dimensions?;
        let width = i32::try_from(width).ok()?;
        let height = i32::try_from(height).ok()?;
        Some((seconds, width, height, self.video_thumbnail_jpeg.clone()?))
    }

    fn empty(is_video: bool) -> Self {
        Self {
            thumbnail: None,
            is_video,
            dimensions: None,
            duration: None,
            video_thumbnail_jpeg: None,
            error: None,
        }
    }

    fn failed(is_video: bool, error: impl Into<String>) -> Self {
        let mut preview = Self::empty(is_video);
        preview.error = Some(error.into());
        preview
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fingerprint {
    length: u64,
    modified: Option<SystemTime>,
}

enum CachedPreview {
    Pending,
    Ready(AttachmentPreview),
}

struct CacheEntry {
    fingerprint: Fingerprint,
    last_used: u64,
    preview: CachedPreview,
}

struct Completion {
    path: PathBuf,
    fingerprint: Fingerprint,
    preview: AttachmentPreview,
}

/// A small, fingerprinted cache for attachment image thumbnails and video
/// posters. Workers only return owned CPU pixels; egui textures stay on the UI
/// thread.
pub struct AttachmentMediaCache {
    entries: HashMap<PathBuf, CacheEntry>,
    completed_tx: Sender<Completion>,
    completed_rx: Receiver<Completion>,
    clock: u64,
}

impl Default for AttachmentMediaCache {
    fn default() -> Self {
        let (completed_tx, completed_rx) = mpsc::channel();
        Self {
            entries: HashMap::new(),
            completed_tx,
            completed_rx,
            clock: 0,
        }
    }
}

impl AttachmentMediaCache {
    /// Queue a background decode/probe once per path and file version. Call
    /// this during repainting while the attachment is visible; the worker
    /// asks egui for another repaint when the result is ready.
    pub fn request(&mut self, path: &Path, ctx: &Context) {
        self.collect_completed();
        self.clock = self.clock.wrapping_add(1);
        let touched_at = self.clock;
        let key = path.to_owned();
        let is_video = is_video_path(path);
        let fingerprint = match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_file() => Fingerprint {
                length: metadata.len(),
                modified: metadata.modified().ok(),
            },
            Ok(_) => {
                self.entries.insert(
                    key,
                    CacheEntry {
                        fingerprint: Fingerprint {
                            length: 0,
                            modified: None,
                        },
                        last_used: touched_at,
                        preview: CachedPreview::Ready(AttachmentPreview::failed(
                            is_video,
                            "The attachment is not a regular file",
                        )),
                    },
                );
                self.prune();
                return;
            }
            Err(error) => {
                self.entries.insert(
                    key,
                    CacheEntry {
                        fingerprint: Fingerprint {
                            length: 0,
                            modified: None,
                        },
                        last_used: touched_at,
                        preview: CachedPreview::Ready(AttachmentPreview::failed(
                            is_video,
                            error.to_string(),
                        )),
                    },
                );
                self.prune();
                return;
            }
        };

        if let Some(entry) = self.entries.get_mut(&key)
            && entry.fingerprint == fingerprint
        {
            entry.last_used = touched_at;
            return;
        }

        self.entries.insert(
            key.clone(),
            CacheEntry {
                fingerprint,
                last_used: touched_at,
                preview: CachedPreview::Pending,
            },
        );
        self.prune();

        let ctx = ctx.clone();
        let tx = self.completed_tx.clone();
        let worker_path = key.clone();
        let spawn = thread::Builder::new()
            .name("rustgram-media".to_owned())
            .spawn(move || {
                let preview = inspect_attachment(&worker_path);
                let _ = tx.send(Completion {
                    path: worker_path,
                    fingerprint,
                    preview,
                });
                ctx.request_repaint();
            });
        if let Err(error) = spawn {
            self.entries.insert(
                key,
                CacheEntry {
                    fingerprint,
                    last_used: touched_at,
                    preview: CachedPreview::Ready(AttachmentPreview::failed(
                        is_video,
                        error.to_string(),
                    )),
                },
            );
        }
    }

    /// Return a completed preview. `None` means this path has not been
    /// requested yet or its worker is still running. `Some` is final for the
    /// current file fingerprint, including when `error` is set.
    pub fn get(&self, path: &Path) -> Option<&AttachmentPreview> {
        match &self.entries.get(path)?.preview {
            CachedPreview::Pending => None,
            CachedPreview::Ready(preview) => Some(preview),
        }
    }

    fn collect_completed(&mut self) {
        for completion in self.completed_rx.try_iter() {
            let Some(entry) = self.entries.get_mut(&completion.path) else {
                continue;
            };
            if entry.fingerprint == completion.fingerprint
                && matches!(&entry.preview, CachedPreview::Pending)
            {
                entry.preview = CachedPreview::Ready(completion.preview);
            }
        }
    }

    fn prune(&mut self) {
        while self.entries.len() > CACHE_LIMIT {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(path, _)| path.clone());
            let Some(oldest) = oldest else { break };
            self.entries.remove(&oldest);
        }
    }
}

fn inspect_attachment(path: &Path) -> AttachmentPreview {
    if is_video_path(path) {
        inspect_video(path)
    } else if is_image_path(path) {
        inspect_image(path)
    } else {
        AttachmentPreview::empty(false)
    }
}

fn inspect_image(path: &Path) -> AttachmentPreview {
    let mut preview = AttachmentPreview::empty(false);
    let decoded = (|| -> Result<DynamicImage, String> {
        let mut reader = ImageReader::open(path)
            .map_err(|error| error.to_string())?
            .with_guessed_format()
            .map_err(|error| error.to_string())?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_IMAGE_EDGE);
        limits.max_image_height = Some(MAX_IMAGE_EDGE);
        limits.max_alloc = Some(MAX_IMAGE_ALLOC);
        reader.limits(limits);
        reader.decode().map_err(|error| error.to_string())
    })();

    match decoded {
        Ok(image) => {
            preview.dimensions = Some([image.width(), image.height()]);
            let rgba = image
                .thumbnail(IMAGE_PREVIEW_EDGE, IMAGE_PREVIEW_EDGE)
                .to_rgba8();
            preview.thumbnail = Some(ColorImage::from_rgba_unmultiplied(
                [rgba.width() as usize, rgba.height() as usize],
                rgba.as_raw(),
            ));
        }
        Err(error) => preview.error = Some(error),
    }
    preview
}

#[cfg(any(target_os = "linux", windows))]
fn inspect_video(path: &Path) -> AttachmentPreview {
    let mut preview = AttachmentPreview::empty(true);
    let options = crate::video::Options {
        autoplay: true,
        looped: false,
        muted: true,
        max_width: 4096,
        max_height: 4096,
        audio_only: false,
    };
    let mut player = match crate::video::open(path, options) {
        Ok(player) => player,
        Err(error) => {
            preview.error = Some(error);
            return preview;
        }
    };

    let start = Instant::now();
    let mut first_frame = None;
    let mut duration = None;
    let mut probe_error = None;
    while start.elapsed() < VIDEO_PROBE_TIMEOUT {
        if first_frame.is_none() {
            first_frame = player.frame();
        } else {
            // Keep polling the player even after the poster is obtained so
            // asynchronous demuxers can finish discovering stream metadata.
            let _ = player.frame();
        }

        let seconds = player.duration();
        if seconds.is_finite() && seconds > 0.0 {
            duration = Some(Duration::from_secs(seconds.round().max(1.0) as u64));
        }
        if let Some(error) = player.error() {
            probe_error = Some(error);
            break;
        }
        if first_frame.is_some() && duration.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }

    if let Some(frame) = first_frame {
        let dimensions = [frame.width, frame.height];
        preview.dimensions = Some(dimensions);
        match encode_video_frame(frame.width, frame.height, &frame.rgba) {
            Some((thumbnail, jpeg)) => {
                preview.thumbnail = Some(thumbnail);
                preview.video_thumbnail_jpeg = Some(jpeg);
            }
            None => {
                preview.error = Some("The video decoder returned an invalid frame".to_owned());
            }
        }
    }

    preview.duration = duration;
    preview.error = probe_error.or(preview.error).or_else(|| {
        (preview.thumbnail.is_none() || preview.duration.is_none())
            .then(|| "Could not read a video frame and duration".to_owned())
    });
    preview
}

#[cfg(not(any(target_os = "linux", windows)))]
fn inspect_video(_path: &Path) -> AttachmentPreview {
    AttachmentPreview::failed(true, "Video previews are unavailable on this platform")
}

fn encode_video_frame(width: u32, height: u32, rgba: &[u8]) -> Option<(ColorImage, Vec<u8>)> {
    let frame = image::RgbaImage::from_raw(width, height, rgba.to_vec())?;
    let image = DynamicImage::ImageRgba8(frame);
    let small = image
        .thumbnail(IMAGE_PREVIEW_EDGE, IMAGE_PREVIEW_EDGE)
        .to_rgba8();
    let thumbnail = ColorImage::from_rgba_unmultiplied(
        [small.width() as usize, small.height() as usize],
        small.as_raw(),
    );

    let jpeg_image = image
        .thumbnail(VIDEO_THUMB_EDGE, VIDEO_THUMB_EDGE)
        .to_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 80)
        .encode_image(&DynamicImage::ImageRgb8(jpeg_image))
        .ok()?;
    Some((thumbnail, jpeg))
}

fn is_video_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "mp4" | "m4v" | "mov" | "webm" | "mkv" | "avi" | "3gp"
            )
        })
}

fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "png" | "webp" | "gif"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_common_video_suffixes_without_case_sensitivity() {
        assert!(is_video_path(Path::new("clip.MP4")));
        assert!(is_video_path(Path::new("clip.webm")));
        assert!(!is_video_path(Path::new("clip.txt")));
    }

    #[test]
    fn video_upload_metadata_requires_a_complete_video_poster() {
        let preview = AttachmentPreview {
            thumbnail: None,
            is_video: true,
            dimensions: Some([640, 360]),
            duration: Some(Duration::from_secs(4)),
            video_thumbnail_jpeg: Some(vec![1, 2, 3]),
            error: None,
        };
        assert_eq!(
            preview.video_upload_metadata(),
            Some((4, 640, 360, vec![1, 2, 3]))
        );
        assert!(
            AttachmentPreview::empty(false)
                .video_upload_metadata()
                .is_none()
        );
        let mut failed_probe = preview;
        failed_probe.error = Some("probe failed".into());
        assert!(failed_probe.video_upload_metadata().is_none());
    }

    #[test]
    fn video_frame_becomes_aspect_preserving_preview_and_jpeg() {
        let pixels = vec![220; 640 * 360 * 4];
        let (thumbnail, jpeg) = encode_video_frame(640, 360, &pixels).unwrap();
        assert_eq!(thumbnail.size, [512, 288]);

        let decoded = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (320, 180));
    }

    #[test]
    fn fixture_image_is_decoded_to_a_bounded_preview() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/preview.jpg");
        let preview = inspect_image(&path);
        assert!(preview.error.is_none());
        assert!(preview.dimensions.is_some());
        assert!(preview.thumbnail.is_some());
    }

    #[cfg(all(target_os = "linux", feature = "gstreamer"))]
    #[test]
    fn motion_video_fixture_is_probed_for_upload_metadata() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/motion.mp4");
        let preview = inspect_video(&path);
        assert!(preview.error.is_none(), "{:?}", preview.error);
        assert!(preview.is_video);
        assert!(
            preview
                .dimensions
                .is_some_and(|[width, height]| width > 0 && height > 0)
        );
        assert!(
            preview
                .duration
                .is_some_and(|duration| duration.as_secs() > 0)
        );
        assert!(preview.video_thumbnail_jpeg.as_ref().is_some_and(|jpeg| {
            image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg).is_ok()
        }));
    }
}

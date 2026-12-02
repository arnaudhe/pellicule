//! Thumbnail generation with an on-disk cache.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use image::{ImageDecoder, ImageReader};
use tokio::sync::Semaphore;

use crate::media::{self, Ffmpeg, Kind};

pub const THUMB_SIZE: u32 = 400;

pub struct Thumbnailer {
    cache_dir: Option<PathBuf>,
    permits: Semaphore,
}

impl Thumbnailer {
    pub fn new(cache_dir: Option<PathBuf>) -> Self {
        let cache_dir = cache_dir.and_then(|d| match std::fs::create_dir_all(&d) {
            Ok(()) => Some(d),
            Err(e) => {
                eprintln!("⚠ cache de miniatures désactivé ({}): {e}", d.display());
                None
            }
        });
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2);
        Thumbnailer {
            cache_dir,
            permits: Semaphore::new(workers.max(2)),
        }
    }

    /// Returns a JPEG thumbnail for `abs`, identified by `id` in the cache.
    pub async fn get(&self, id: &str, abs: &Path, ffmpeg: &Ffmpeg) -> Option<Vec<u8>> {
        let meta = tokio::fs::metadata(abs).await.ok()?;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let cache_file = self
            .cache_dir
            .as_ref()
            .map(|d| d.join(format!("{id}-{mtime}-{THUMB_SIZE}.jpg")));
        if let Some(f) = &cache_file
            && let Ok(bytes) = tokio::fs::read(f).await
        {
            return Some(bytes);
        }

        let _permit = self.permits.acquire().await.ok()?;
        let bytes = match media::kind_of(abs) {
            Kind::Image => {
                let p = abs.to_path_buf();
                let native = tokio::task::spawn_blocking(move || image_thumbnail(&p))
                    .await
                    .ok()
                    .flatten();
                match native {
                    Some(b) => Some(b),
                    None => ffmpeg.thumbnail(abs, false, THUMB_SIZE, None).await,
                }
            }
            Kind::Video => {
                let duration = ffmpeg.probe(abs).await.and_then(|p| p.duration);
                ffmpeg.thumbnail(abs, true, THUMB_SIZE, duration).await
            }
            Kind::Other => None,
        }?;

        if let Some(f) = cache_file {
            let tmp = f.with_extension("tmp");
            if tokio::fs::write(&tmp, &bytes).await.is_ok() {
                let _ = tokio::fs::rename(&tmp, &f).await;
            }
        }
        Some(bytes)
    }
}

fn image_thumbnail(path: &Path) -> Option<Vec<u8>> {
    if media::ext(path) == "svg" {
        return None;
    }
    let reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok();
    let mut img = image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    // Thumbnail so that the *short* side is THUMB_SIZE (cropped by CSS).
    let (w, h) = (img.width().max(1), img.height().max(1));
    let scale = THUMB_SIZE as f32 / w.min(h) as f32;
    let img = if scale < 1.0 {
        img.thumbnail(
            ((w as f32 * scale).round() as u32).max(1),
            ((h as f32 * scale).round() as u32).max(1),
        )
    } else {
        img
    };
    let rgb = img.to_rgb8();
    let mut out = Cursor::new(Vec::new());
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82);
    rgb.write_with_encoder(encoder).ok()?;
    Some(out.into_inner())
}

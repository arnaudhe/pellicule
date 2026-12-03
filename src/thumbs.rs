//! Thumbnail generation with an on-disk cache.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::{ImageDecoder, ImageReader};
use tokio::sync::Semaphore;

use crate::index::Index;
use crate::media::{self, Ffmpeg, Kind};

pub const THUMB_SIZE: u32 = 400;

pub struct Thumbnailer {
    cache_dir: Option<PathBuf>,
    permits: Semaphore,
}

impl Thumbnailer {
    pub fn new(cache_dir: Option<PathBuf>) -> Self {
        // The folder was created and checked by cache::prepare.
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
        let version = media::version(&meta);
        let cache_file = self
            .cache_dir
            .as_ref()
            .map(|d| d.join(format!("{id}-{version}-{THUMB_SIZE}.jpg")));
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
            let data = bytes.clone();
            let _ =
                tokio::task::spawn_blocking(move || crate::cache::write_atomic(&f, &data)).await;
        }
        Some(bytes)
    }
}

impl Thumbnailer {
    /// Deletes cached thumbnails whose file is gone or has changed since, and
    /// leftover temporary files. Call after a full index scan.
    pub fn cleanup(&self, index: &Index) -> usize {
        let Some(dir) = &self.cache_dir else { return 0 };
        let Ok(entries) = std::fs::read_dir(dir) else {
            return 0;
        };
        let mut removed = 0;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "session.key" {
                continue;
            }
            let keep = name.strip_suffix(".jpg").and_then(|stem| {
                // <id:16>-<version>-<size>
                let (id, rest) = stem.split_at_checked(16)?;
                let (version, size) = rest.strip_prefix('-')?.rsplit_once('-')?;
                if size != THUMB_SIZE.to_string() {
                    return Some(false);
                }
                let rel = index.lookup(id)?;
                let meta = std::fs::metadata(index.absolute(&rel)?).ok()?;
                Some(media::version(&meta) == version)
            });
            let stale_tmp = name.ends_with(".tmp");
            if ((keep != Some(true) && name.ends_with(".jpg")) || stale_tmp)
                && std::fs::remove_file(entry.path()).is_ok()
            {
                removed += 1;
            }
        }
        removed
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

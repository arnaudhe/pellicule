//! Media types, probing and transcoding through ffmpeg.

use std::path::Path;
use std::process::Stdio;

use serde::Serialize;
use tokio::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Image,
    Video,
    Other,
}

/// Images browsers display natively.
const WEB_IMAGES: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "bmp", "svg", "avif", "ico",
];
/// Images that must be converted before display.
const OTHER_IMAGES: &[&str] = &["tif", "tiff", "heic", "heif"];
const VIDEOS: &[&str] = &[
    "mp4", "m4v", "webm", "ogv", "mov", "mkv", "avi", "wmv", "asf", "flv", "f4v", "mpg", "mpeg",
    "mpe", "m2v", "vob", "ts", "mts", "m2ts", "3gp", "3g2", "divx", "xvid", "rm", "rmvb", "dv",
    "ogm", "mxf", "nut",
];

/// Short opaque token identifying the current content of a file: it changes
/// whenever the file is modified (nanosecond mtime) or its size changes.
/// Used in URLs so that browsers can cache them forever.
pub fn version(meta: &std::fs::Metadata) -> String {
    use base64::Engine;
    let nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut h = blake3::Hasher::new();
    h.update(&nanos.to_le_bytes());
    h.update(&meta.len().to_le_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&h.finalize().as_bytes()[..6])
}

pub fn ext(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn kind_of(path: &Path) -> Kind {
    let e = ext(path);
    if WEB_IMAGES.contains(&e.as_str()) || OTHER_IMAGES.contains(&e.as_str()) {
        Kind::Image
    } else if VIDEOS.contains(&e.as_str()) {
        Kind::Video
    } else {
        Kind::Other
    }
}

pub fn is_web_image(path: &Path) -> bool {
    WEB_IMAGES.contains(&ext(path).as_str())
}

pub fn is_subtitle(path: &Path) -> bool {
    matches!(ext(path).as_str(), "srt" | "vtt")
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct EmbeddedSub {
    pub index: usize,
    pub label: String,
}

#[derive(Debug, Clone, Default)]
pub struct Probe {
    pub duration: Option<f64>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub format: String,
    pub width: Option<u64>,
    pub height: Option<u64>,
    /// Text subtitle streams, indexed among subtitle streams (`0:s:N`).
    pub subtitles: Vec<EmbeddedSub>,
    /// Recording date from the container tags, normalized (see `dates`).
    pub creation: Option<String>,
}

impl Probe {
    /// Whether the file can be handed as-is to a browser `<video>` element.
    pub fn browser_compatible(&self, path: &Path) -> bool {
        let container_ok = matches!(ext(path).as_str(), "mp4" | "m4v" | "webm" | "mov" | "ogv")
            && (self.format.contains("mp4")
                || self.format.contains("mov")
                || self.format.contains("webm")
                || self.format.contains("matroska")
                || self.format.contains("ogg"));
        let video_ok = match self.video_codec.as_deref() {
            Some(c) => matches!(c, "h264" | "vp8" | "vp9" | "av1" | "theora"),
            None => true,
        };
        let audio_ok = match self.audio_codec.as_deref() {
            Some(c) => matches!(c, "aac" | "mp3" | "opus" | "vorbis" | "flac"),
            None => true,
        };
        container_ok && video_ok && audio_ok
    }
}

#[derive(Clone)]
pub struct Ffmpeg {
    pub ffmpeg: String,
    pub ffprobe: String,
    pub available: bool,
}

impl Ffmpeg {
    pub async fn detect(ffmpeg: String, ffprobe: String) -> Self {
        let ok = |bin: String| async move {
            Command::new(bin)
                .arg("-version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await
                .map(|s| s.success())
                .unwrap_or(false)
        };
        let available = ok(ffmpeg.clone()).await && ok(ffprobe.clone()).await;
        Ffmpeg {
            ffmpeg,
            ffprobe,
            available,
        }
    }

    pub async fn probe(&self, path: &Path) -> Option<Probe> {
        if !self.available {
            return None;
        }
        let out = Command::new(&self.ffprobe)
            .args([
                "-v",
                "error",
                "-print_format",
                "json",
                "-show_format",
                "-show_streams",
            ])
            .arg(path)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .await
            .ok()?;
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
        let mut probe = Probe {
            format: json["format"]["format_name"]
                .as_str()
                .unwrap_or("")
                .to_string(),
            duration: json["format"]["duration"]
                .as_str()
                .and_then(|d| d.parse().ok()),
            ..Default::default()
        };
        // QuickTime's local date (with offset) first, then the generic UTC one,
        // then AVI/MKV spellings; the first video stream may carry it too.
        let tag_date = |tags: &serde_json::Value| {
            [
                "com.apple.quicktime.creationdate",
                "creation_time",
                "date",
                "DATE",
                "ICRD",
            ]
            .iter()
            .find_map(|k| tags[*k].as_str().and_then(crate::dates::normalize))
        };
        probe.creation = tag_date(&json["format"]["tags"]).or_else(|| {
            json["streams"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| s["codec_type"] == "video")
                .find_map(|s| tag_date(&s["tags"]))
        });
        let mut sub_index = 0;
        for s in json["streams"].as_array().into_iter().flatten() {
            let codec = s["codec_name"].as_str().unwrap_or("").to_string();
            match s["codec_type"].as_str() {
                Some("video") if probe.video_codec.is_none() => {
                    // Cover art in audio files / mkv attachments is not a real video.
                    if s["disposition"]["attached_pic"].as_i64() == Some(1) {
                        continue;
                    }
                    probe.width = s["width"].as_u64();
                    probe.height = s["height"].as_u64();
                    probe.video_codec = Some(codec);
                }
                Some("audio") if probe.audio_codec.is_none() => probe.audio_codec = Some(codec),
                Some("subtitle") => {
                    let text_based = matches!(
                        codec.as_str(),
                        "subrip" | "srt" | "ass" | "ssa" | "mov_text" | "webvtt" | "text"
                    );
                    if text_based {
                        let tags = &s["tags"];
                        let lang = tags["language"].as_str().unwrap_or("");
                        let title = tags["title"].as_str().unwrap_or("");
                        let label = match (lang, title) {
                            ("", "") => format!("Piste {}", sub_index + 1),
                            (l, "") => l.to_string(),
                            ("", t) => t.to_string(),
                            (l, t) => format!("{t} ({l})"),
                        };
                        probe.subtitles.push(EmbeddedSub {
                            index: sub_index,
                            label,
                        });
                    }
                    sub_index += 1;
                }
                _ => {}
            }
        }
        Some(probe)
    }

    /// Builds an ffmpeg command producing a fragmented MP4 (H.264 + AAC) on
    /// stdout, starting at `start` seconds.
    pub fn transcode_command(&self, path: &Path, probe: &Probe, start: f64) -> Command {
        let mut cmd = Command::new(&self.ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        if start > 0.0 {
            cmd.args(["-ss", &format!("{start:.3}")]);
        }
        // Old AVI/WMV files frequently have broken timestamps.
        cmd.args(["-fflags", "+genpts"]);
        cmd.arg("-i").arg(path);
        cmd.args(["-map", "0:v:0?", "-map", "0:a:0?", "-sn", "-dn"]);

        let copy_video = probe.video_codec.as_deref() == Some("h264")
            && !matches!(ext(path).as_str(), "avi" | "wmv" | "asf" | "flv");
        if copy_video {
            cmd.args(["-c:v", "copy"]);
        } else {
            cmd.args([
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "22",
                "-pix_fmt",
                "yuv420p",
                "-profile:v",
                "high",
                "-vf",
                "scale=trunc(iw/2)*2:trunc(ih/2)*2",
            ]);
        }
        if matches!(probe.audio_codec.as_deref(), Some("aac")) {
            cmd.args(["-c:a", "copy"]);
        } else {
            cmd.args(["-c:a", "aac", "-b:a", "192k", "-ac", "2"]);
        }
        cmd.args([
            "-movflags",
            "frag_keyframe+empty_moov+default_base_moof",
            "-max_muxing_queue_size",
            "1024",
            "-f",
            "mp4",
            "pipe:1",
        ]);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        cmd
    }

    /// Extracts an embedded text subtitle stream as SRT.
    pub async fn extract_subtitle(&self, path: &Path, index: usize) -> Option<Vec<u8>> {
        if !self.available {
            return None;
        }
        let out = Command::new(&self.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
            .arg(path)
            .args([
                "-map",
                &format!("0:s:{index}"),
                "-c:s",
                "srt",
                "-f",
                "srt",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output()
            .await
            .ok()?;
        out.status.success().then_some(out.stdout)
    }

    /// Grabs a frame from a video (or decodes an exotic image) as a small JPEG.
    pub async fn thumbnail(
        &self,
        path: &Path,
        video: bool,
        size: u32,
        duration: Option<f64>,
    ) -> Option<Vec<u8>> {
        if !self.available {
            return None;
        }
        let mut cmd = Command::new(&self.ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        if video {
            let at = duration.map(|d| (d * 0.1).min(30.0)).unwrap_or(1.0);
            cmd.args(["-ss", &format!("{at:.2}")]);
        }
        cmd.arg("-i").arg(path);
        let scale =
            format!("scale='if(gt(iw,ih),-2,{size})':'if(gt(iw,ih),{size},-2)':flags=lanczos");
        cmd.args([
            "-frames:v",
            "1",
            "-vf",
            &scale,
            "-q:v",
            "4",
            "-f",
            "image2",
            "-c:v",
            "mjpeg",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
        let out = tokio::time::timeout(std::time::Duration::from_secs(60), cmd.output())
            .await
            .ok()?
            .ok()?;
        (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
    }

    /// Converts an image the browser cannot show (TIFF, HEIC…) to JPEG.
    pub async fn convert_image(&self, path: &Path) -> Option<Vec<u8>> {
        if !self.available {
            return None;
        }
        let out = Command::new(&self.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
            .arg(path)
            .args([
                "-frames:v",
                "1",
                "-q:v",
                "2",
                "-f",
                "image2",
                "-c:v",
                "mjpeg",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output()
            .await
            .ok()?;
        (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_follows_content_changes() {
        let f = std::env::temp_dir().join(format!("pellicule-version-{}.jpg", std::process::id()));
        std::fs::write(&f, b"aaaa").unwrap();
        let v1 = version(&std::fs::metadata(&f).unwrap());
        assert_eq!(v1, version(&std::fs::metadata(&f).unwrap()), "stable");
        assert_eq!(v1.len(), 8);
        assert!(
            v1.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&f, b"bbbb").unwrap(); // same size, newer mtime
        assert_ne!(v1, version(&std::fs::metadata(&f).unwrap()));
        std::fs::remove_file(&f).unwrap();
    }
}

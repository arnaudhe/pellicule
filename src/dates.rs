//! Capture date of a media: EXIF for photos, container tags for videos, and
//! as a last resort the file's modification date (reported as such).
//!
//! Dates are returned as ISO 8601 strings:
//! - `2025-07-12T14:32:05`        local time without zone (EXIF without offset)
//! - `2025-07-12T14:32:05+02:00`  with an offset (EXIF 2.31, QuickTime)
//! - `2025-07-12T12:32:05Z`       UTC (MP4 `creation_time`, file dates)
//! - `2025-07-12`                 date only

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MediaDate {
    pub value: String,
    /// "exif", "video" (container metadata) or "file" (modification date).
    pub source: &'static str,
}

/// Normalizes the many date spellings found in metadata, or rejects them.
/// Accepts `YYYY-MM-DD`, `YYYY:MM:DD`, followed optionally by ` ` or `T`,
/// `HH:MM[:SS[.fff]]` and a zone (`Z`, `±HH:MM`, `±HHMM`, `±HH`).
pub fn normalize(raw: &str) -> Option<String> {
    let s = raw.trim().trim_end_matches('\0');
    let b = s.as_bytes();
    let digits = |r: std::ops::Range<usize>| -> Option<u32> {
        let part = s.get(r)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let year = digits(0..4)?;
    if b.get(4).is_none_or(|c| !matches!(c, b'-' | b':')) || b.get(7) != b.get(4) {
        return None;
    }
    let (month, day) = (digits(5..7)?, digits(8..10)?);
    // 1970/1904 come from zeroed timestamps; 0000 from unset EXIF fields.
    if !(1971..=2200).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let date = format!("{year:04}-{month:02}-{day:02}");
    if b.len() == 10 {
        return Some(date);
    }
    if !matches!(b[10], b' ' | b'T') {
        return None;
    }
    let (hour, minute) = (digits(11..13)?, digits(14..16)?);
    if b.get(13) != Some(&b':') || hour > 23 || minute > 59 {
        return None;
    }
    let mut i = 16;
    let mut second = 0;
    if b.get(i) == Some(&b':') {
        second = digits(17..19)?;
        if second > 60 {
            return None;
        }
        i = 19;
        if b.get(i) == Some(&b'.') {
            i += 1;
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
        }
    }
    let rest = s[i..].trim();
    let zone = match rest.as_bytes() {
        [] => String::new(),
        [b'Z'] | [b'z'] => "Z".into(),
        [sign @ (b'+' | b'-'), tail @ ..] => {
            let tail = std::str::from_utf8(tail).ok()?.replace(':', "");
            if !tail.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let (h, m) = match tail.len() {
                2 => (&tail[..2], "00"),
                4 => (&tail[..2], &tail[2..]),
                _ => return None,
            };
            format!("{}{h}:{m}", *sign as char)
        }
        _ => return None,
    };
    Some(format!("{date}T{hour:02}:{minute:02}:{second:02}{zone}"))
}

/// Date of capture from the EXIF block (JPEG, TIFF, HEIF, PNG, WebP).
pub fn exif_date(path: &Path) -> Option<String> {
    use exif::{In, Tag, Value};
    let file = std::fs::File::open(path).ok()?;
    let exif = exif::Reader::new()
        .read_from_container(&mut std::io::BufReader::new(file))
        .ok()?;
    let ascii = |tag: Tag| -> Option<String> {
        match &exif.get_field(tag, In::PRIMARY)?.value {
            Value::Ascii(v) => v.first().map(|b| String::from_utf8_lossy(b).into_owned()),
            _ => None,
        }
    };
    [
        (Tag::DateTimeOriginal, Tag::OffsetTimeOriginal),
        (Tag::DateTimeDigitized, Tag::OffsetTimeDigitized),
        (Tag::DateTime, Tag::OffsetTime),
    ]
    .into_iter()
    .find_map(|(date, offset)| {
        let d = ascii(date)?;
        let d = match ascii(offset) {
            Some(o) => format!("{} {}", d.trim(), o.trim()),
            None => d,
        };
        normalize(&d)
    })
}

/// File modification date, in UTC.
pub fn file_date(modified: SystemTime) -> Option<String> {
    let secs = modified.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn normalizes_metadata_dates() {
        assert_eq!(
            normalize("2025:07:12 14:32:05").as_deref(),
            Some("2025-07-12T14:32:05")
        );
        assert_eq!(
            normalize("2025:07:12 14:32:05 +02:00").as_deref(),
            Some("2025-07-12T14:32:05+02:00")
        );
        assert_eq!(
            normalize("2025-07-12T12:32:05.000000Z").as_deref(),
            Some("2025-07-12T12:32:05Z")
        );
        assert_eq!(
            normalize("2025-07-12T14:32:05+0200").as_deref(),
            Some("2025-07-12T14:32:05+02:00")
        );
        assert_eq!(normalize("2005-03-12").as_deref(), Some("2005-03-12"));
        assert_eq!(
            normalize("2005-03-12 10:20").as_deref(),
            Some("2005-03-12T10:20:00")
        );
        for bad in [
            "0000:00:00 00:00:00",
            "1970-01-01T00:00:00Z",
            "1904-01-01T00:00:00Z",
            "  ",
            "hier",
            "2025-13-01",
        ] {
            assert_eq!(normalize(bad), None, "{bad}");
        }
    }

    #[test]
    fn formats_file_dates() {
        let t = UNIX_EPOCH + Duration::from_secs(1_752_330_725);
        assert_eq!(file_date(t).as_deref(), Some("2025-07-12T14:32:05Z"));
        let leap = UNIX_EPOCH + Duration::from_secs(951_782_400); // 2000-02-29
        assert_eq!(file_date(leap).as_deref(), Some("2000-02-29T00:00:00Z"));
    }
}

//! SRT / WebVTT parsing into a simple list of cues rendered by the client.

use serde::Serialize;

#[derive(Debug, Serialize, PartialEq)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// Decodes subtitle bytes: UTF-8 (with or without BOM), UTF-16 with BOM,
/// otherwise Windows-1252 which covers most legacy French files.
pub fn decode(bytes: &[u8]) -> String {
    if let Some((enc, _)) = encoding_rs::Encoding::for_bom(bytes) {
        return enc.decode(bytes).0.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

fn parse_time(s: &str) -> Option<f64> {
    // Accepts "HH:MM:SS,mmm", "HH:MM:SS.mmm" and "MM:SS.mmm".
    // Drop WebVTT cue settings ("00:05.000 align:start").
    let s = s.split_whitespace().next()?.replace(',', ".");
    let parts: Vec<&str> = s.split(':').collect();
    let (h, m, sec) = match parts.as_slice() {
        [h, m, s] => (
            h.trim().parse::<f64>().ok()?,
            m.trim().parse::<f64>().ok()?,
            s.trim(),
        ),
        [m, s] => (0.0, m.trim().parse::<f64>().ok()?, s.trim()),
        _ => return None,
    };
    let sec: f64 = sec.split_whitespace().next()?.parse().ok()?;
    Some(h * 3600.0 + m * 60.0 + sec)
}

/// Strips formatting tags except the few the client renders (i, b, u).
fn clean_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find(['<', '{']) {
        out.push_str(&rest[..open]);
        let close_char = if rest[open..].starts_with('<') {
            '>'
        } else {
            '}'
        };
        match rest[open..].find(close_char) {
            Some(close) => {
                let tag = &rest[open..open + close + 1];
                let lower = tag.to_ascii_lowercase();
                if matches!(
                    lower.as_str(),
                    "<i>" | "</i>" | "<b>" | "</b>" | "<u>" | "</u>"
                ) {
                    out.push_str(&lower);
                }
                rest = &rest[open + close + 1..];
            }
            None => {
                out.push_str(&rest[open..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

pub fn parse(text: &str) -> Vec<Cue> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut cues = Vec::new();
    for block in text.split("\n\n") {
        let mut lines = block.lines().skip_while(|l| l.trim().is_empty());
        let mut timing = None;
        let mut body = Vec::new();
        for line in lines.by_ref() {
            if timing.is_none() {
                if let Some((a, b)) = line.split_once("-->")
                    && let (Some(s), Some(e)) = (parse_time(a), parse_time(b))
                {
                    timing = Some((s, e));
                }
                continue;
            }
            body.push(line);
        }
        if let Some((start, end)) = timing {
            let text = clean_text(&body.join("\n"));
            if !text.is_empty() {
                cues.push(Cue { start, end, text });
            }
        }
    }
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    cues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_srt() {
        let srt = "1\r\n00:00:01,500 --> 00:00:03,000\r\nBonjour <font color=\"red\">à</font> <i>tous</i>\r\n\r\n2\r\n00:01:02,000 --> 00:01:04,250\r\nLigne 1\r\nLigne 2\r\n";
        let cues = parse(srt);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].start, 1.5);
        assert_eq!(cues[0].text, "Bonjour à <i>tous</i>");
        assert_eq!(cues[1].end, 64.25);
        assert_eq!(cues[1].text, "Ligne 1\nLigne 2");
    }

    #[test]
    fn parses_vtt_and_latin1() {
        let vtt = "WEBVTT\n\n00:05.000 --> 00:06.000 align:start\nSalut\n";
        let cues = parse(vtt);
        assert_eq!(
            cues,
            vec![Cue {
                start: 5.0,
                end: 6.0,
                text: "Salut".into()
            }]
        );
        assert_eq!(decode(b"\xe9t\xe9"), "été");
    }
}

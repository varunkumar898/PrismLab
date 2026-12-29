//! Subtitle/caption interchange for SRT, WebVTT and ASS with bounded parsing,
//! millisecond timecodes, cue lookup and round-trip export.

use serde::{Deserialize, Serialize};
use std::fmt;

pub const MAX_CAPTION_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_CAPTION_CUES: usize = 100_000;
pub const MAX_CAPTION_TEXT_CHARS: usize = 16_384;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptionFormat {
    Srt,
    WebVtt,
    Ass,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptionCue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CaptionTrack {
    pub cues: Vec<CaptionCue>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptionError {
    TooLarge { bytes: usize, limit: usize },
    TooManyCues,
    Syntax { line: usize, message: String },
    InvalidRange { line: usize },
}

impl fmt::Display for CaptionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { bytes, limit } => {
                write!(f, "caption file is {bytes} bytes (limit {limit})")
            }
            Self::TooManyCues => write!(f, "caption file exceeds {MAX_CAPTION_CUES} cues"),
            Self::Syntax { line, message } => {
                write!(f, "caption syntax error on line {line}: {message}")
            }
            Self::InvalidRange { line } => {
                write!(f, "caption cue on line {line} ends before it starts")
            }
        }
    }
}

impl std::error::Error for CaptionError {}

fn parse_clock(value: &str, decimal_sep: char) -> Option<u64> {
    let normalized = value.trim().replace(decimal_sep, ".");
    let (clock, frac) = normalized
        .split_once('.')
        .unwrap_or((normalized.as_str(), "0"));
    let parts: Vec<&str> = clock.split(':').collect();
    let (h, m, s) = match parts.as_slice() {
        [h, m, s] => (
            h.parse::<u64>().ok()?,
            m.parse::<u64>().ok()?,
            s.parse::<u64>().ok()?,
        ),
        [m, s] => (0, m.parse::<u64>().ok()?, s.parse::<u64>().ok()?),
        _ => return None,
    };
    if m >= 60 || s >= 60 {
        return None;
    }
    let ms_digits: String = frac.chars().take_while(char::is_ascii_digit).collect();
    let ms = match ms_digits.len() {
        0 => 0,
        1 => ms_digits.parse::<u64>().ok()? * 100,
        2 => ms_digits.parse::<u64>().ok()? * 10,
        _ => ms_digits[..3].parse::<u64>().ok()?,
    };
    Some(((h * 60 + m) * 60 + s) * 1000 + ms)
}

fn parse_timing_line(line: &str, decimal_sep: char) -> Option<(u64, u64)> {
    let (left, right) = line.split_once("-->")?;
    let start = parse_clock(left.trim(), decimal_sep)?;
    let end_token = right.split_whitespace().next()?;
    let end = parse_clock(end_token, decimal_sep)?;
    Some((start, end))
}

fn clean_caption_text(line: &str) -> String {
    line.trim().to_owned()
}

fn push_cue(
    track: &mut CaptionTrack,
    start: u64,
    end: u64,
    text: String,
    line: usize,
) -> Result<(), CaptionError> {
    if end < start {
        return Err(CaptionError::InvalidRange { line });
    }
    if text.chars().count() > MAX_CAPTION_TEXT_CHARS {
        return Err(CaptionError::Syntax {
            line,
            message: format!("cue text exceeds {MAX_CAPTION_TEXT_CHARS} characters"),
        });
    }
    if track.cues.len() >= MAX_CAPTION_CUES {
        return Err(CaptionError::TooManyCues);
    }
    track.cues.push(CaptionCue {
        start_ms: start,
        end_ms: end,
        text,
    });
    Ok(())
}

fn parse_time_coded(text: &str, vtt: bool) -> Result<CaptionTrack, CaptionError> {
    if text.len() > MAX_CAPTION_BYTES {
        return Err(CaptionError::TooLarge {
            bytes: text.len(),
            limit: MAX_CAPTION_BYTES,
        });
    }
    let mut track = CaptionTrack::default();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0_usize;
    if vtt {
        // Skip optional BOM/leading blank lines and the WEBVTT header line.
        let mut found_header = false;
        while i < lines.len() {
            let header = lines[i].trim_start_matches('\u{feff}').trim();
            i += 1;
            if header.starts_with("WEBVTT") {
                found_header = true;
                break;
            }
            if !header.is_empty() {
                return Err(CaptionError::Syntax {
                    line: i,
                    message: "WebVTT file must start with WEBVTT".to_owned(),
                });
            }
        }
        // WebVTT allows header metadata lines (e.g. `Kind: captions`) between the WEBVTT line
        // and the first blank line; skip them instead of treating them as cues.
        if found_header {
            while i < lines.len() && !lines[i].trim().is_empty() {
                i += 1;
            }
        }
    }
    while i < lines.len() {
        let line = lines[i].trim_start_matches('\u{feff}').trim();
        let line_no = i + 1;
        if line.is_empty() {
            i += 1;
            continue;
        }
        if vtt
            && (line.starts_with("NOTE") || line.starts_with("STYLE") || line.starts_with("REGION"))
        {
            i += 1;
            while i < lines.len() && !lines[i].trim().is_empty() {
                i += 1;
            }
            continue;
        }
        let (timing, timing_line_no) = if line.contains("-->") {
            (line.to_owned(), line_no)
        } else {
            // Cue identifier line; next non-empty line must contain timing.
            i += 1;
            while i < lines.len() && lines[i].trim().is_empty() {
                i += 1;
            }
            if i >= lines.len() {
                break;
            }
            (lines[i].trim().to_owned(), i + 1)
        };
        let Some((start, end)) = parse_timing_line(&timing, if vtt { '.' } else { ',' }) else {
            return Err(CaptionError::Syntax {
                line: timing_line_no,
                message: "expected 'HH:MM:SS,mmm --> HH:MM:SS,mmm' timing".to_owned(),
            });
        };
        i += 1;
        let mut text_lines = Vec::new();
        while i < lines.len() && !lines[i].trim().is_empty() {
            text_lines.push(clean_caption_text(lines[i]));
            i += 1;
        }
        let cue_text = text_lines.join("\n");
        push_cue(&mut track, start, end, cue_text, timing_line_no)?;
    }
    Ok(track)
}

/// Parses SRT or WebVTT text.
pub fn parse_srt(text: &str) -> Result<CaptionTrack, CaptionError> {
    parse_time_coded(text, false)
}

pub fn parse_webvtt(text: &str) -> Result<CaptionTrack, CaptionError> {
    parse_time_coded(text, true)
}

fn parse_ass_time(value: &str) -> Option<u64> {
    parse_clock(value.trim(), '.')
}

fn strip_ass_overrides(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_braces = false;
    for ch in text.chars() {
        match ch {
            '{' => in_braces = true,
            '}' => in_braces = false,
            _ if !in_braces => out.push(ch),
            _ => {}
        }
    }
    out.replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ")
}

/// Parses ASS/SSA `[Events]` Dialogue lines, honoring the declared `Format:` column order.
pub fn parse_ass(text: &str) -> Result<CaptionTrack, CaptionError> {
    if text.len() > MAX_CAPTION_BYTES {
        return Err(CaptionError::TooLarge {
            bytes: text.len(),
            limit: MAX_CAPTION_BYTES,
        });
    }
    let mut track = CaptionTrack::default();
    let mut in_events = false;
    let mut format: Vec<String> = vec![
        "layer".to_owned(),
        "start".to_owned(),
        "end".to_owned(),
        "style".to_owned(),
        "name".to_owned(),
        "marginl".to_owned(),
        "marginr".to_owned(),
        "marginv".to_owned(),
        "effect".to_owned(),
        "text".to_owned(),
    ];
    for (idx, raw) in text.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw.trim_start_matches('\u{feff}').trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            in_events = line.eq_ignore_ascii_case("[Events]");
            continue;
        }
        if !in_events {
            continue;
        }
        if let Some(rest) = line.strip_prefix("Format:") {
            let cols: Vec<String> = rest
                .split(',')
                .map(|c| c.trim().to_ascii_lowercase())
                .collect();
            if cols.iter().any(|c| c == "start")
                && cols.iter().any(|c| c == "end")
                && cols.iter().any(|c| c == "text")
            {
                format = cols;
            }
            continue;
        }
        let Some(rest) = line.strip_prefix("Dialogue:") else {
            continue;
        };
        let max_fields = format.len();
        let fields: Vec<&str> = rest.splitn(max_fields, ',').collect();
        if fields.len() < max_fields {
            return Err(CaptionError::Syntax {
                line: line_no,
                message: "ASS Dialogue has fewer fields than Format declares".to_owned(),
            });
        }
        let get = |name: &str| -> Option<&str> {
            format
                .iter()
                .position(|c| c == name)
                .and_then(|i| fields.get(i).copied())
        };
        let start = get("start")
            .and_then(parse_ass_time)
            .ok_or_else(|| CaptionError::Syntax {
                line: line_no,
                message: "invalid ASS start time".to_owned(),
            })?;
        let end = get("end")
            .and_then(parse_ass_time)
            .ok_or_else(|| CaptionError::Syntax {
                line: line_no,
                message: "invalid ASS end time".to_owned(),
            })?;
        let cue_text = strip_ass_overrides(get("text").unwrap_or(""));
        push_cue(&mut track, start, end, cue_text, line_no)?;
    }
    Ok(track)
}

/// Auto-detects format from content and parses.
pub fn parse_captions(text: &str, format: CaptionFormat) -> Result<CaptionTrack, CaptionError> {
    match format {
        CaptionFormat::Srt => parse_srt(text),
        CaptionFormat::WebVtt => parse_webvtt(text),
        CaptionFormat::Ass => parse_ass(text),
    }
}

fn format_srt_time(ms: u64) -> String {
    let h = ms / 3_600_000;
    let m = (ms / 60_000) % 60;
    let s = (ms / 1000) % 60;
    let milli = ms % 1000;
    format!("{h:02}:{m:02}:{s:02},{milli:03}")
}

fn format_vtt_time(ms: u64) -> String {
    format_srt_time(ms).replace(',', ".")
}

fn format_ass_time(ms: u64) -> String {
    let h = ms / 3_600_000;
    let m = (ms / 60_000) % 60;
    let s = (ms / 1000) % 60;
    let cs = (ms % 1000) / 10;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

#[must_use]
pub fn export_srt(track: &CaptionTrack) -> String {
    let mut out = String::new();
    for (i, cue) in track.cues.iter().enumerate() {
        out.push_str(&(i + 1).to_string());
        out.push('\n');
        out.push_str(&format_srt_time(cue.start_ms));
        out.push_str(" --> ");
        out.push_str(&format_srt_time(cue.end_ms));
        out.push('\n');
        out.push_str(&cue.text);
        out.push_str("\n\n");
    }
    out
}

#[must_use]
pub fn export_webvtt(track: &CaptionTrack) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for (i, cue) in track.cues.iter().enumerate() {
        out.push_str(&(i + 1).to_string());
        out.push('\n');
        out.push_str(&format_vtt_time(cue.start_ms));
        out.push_str(" --> ");
        out.push_str(&format_vtt_time(cue.end_ms));
        out.push('\n');
        out.push_str(&cue.text);
        out.push_str("\n\n");
    }
    out
}

#[must_use]
pub fn export_ass(track: &CaptionTrack) -> String {
    let mut out = String::from(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\nWrapStyle: 0\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,2,0,2,40,40,40,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for cue in &track.cues {
        let text = cue
            .text
            .replace('\\', "\\\\")
            .replace('{', "\\{")
            .replace('\n', "\\N");
        out.push_str(&format!(
            "Dialogue: 0,{},{},Default,,0,0,0,,{}\n",
            format_ass_time(cue.start_ms),
            format_ass_time(cue.end_ms),
            text
        ));
    }
    out
}

#[must_use]
pub fn export_captions(track: &CaptionTrack, format: CaptionFormat) -> String {
    match format {
        CaptionFormat::Srt => export_srt(track),
        CaptionFormat::WebVtt => export_webvtt(track),
        CaptionFormat::Ass => export_ass(track),
    }
}

impl CaptionTrack {
    /// Returns the first cue active at `time_ms` (half-open `[start, end)`).
    #[must_use]
    pub fn lookup(&self, time_ms: u64) -> Option<&CaptionCue> {
        self.cues
            .iter()
            .find(|cue| time_ms >= cue.start_ms && time_ms < cue.end_ms)
    }

    /// Looks up cues by frame number for a given frame rate.
    #[must_use]
    pub fn lookup_frame(&self, frame: i64, fps: u32) -> Option<&CaptionCue> {
        if frame < 0 || fps == 0 {
            return None;
        }
        let ms = (frame as u64).saturating_mul(1000) / u64::from(fps);
        self.lookup(ms)
    }
}

/// Built-in sample caption track (used by tests and the demo project).
#[must_use]
pub fn sample_srt() -> &'static str {
    "1\n00:00:01,000 --> 00:00:03,500\nPrismLab sample caption\n\n2\n00:00:04,000 --> 00:00:06,000\nSecond line\nwith wrap\n"
}

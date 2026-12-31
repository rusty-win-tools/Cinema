use crate::files;
use anyhow::{Context, Result, ensure};
use std::{fmt::Write, path::Path};

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_CUES: usize = 50_000;
pub const MAX_TEXT: usize = 16 * 1024;
pub const MAX_MS: u64 = 3_599_999_999;
pub const MAX_DELAY: i64 = 600_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub start: u64,
    pub end: u64,
    pub text: String,
}

impl Cue {
    pub fn valid(&self) -> bool {
        self.start < self.end
            && self.end <= MAX_MS
            && !self.text.trim().is_empty()
            && self.text.len() <= MAX_TEXT
            && !self.text.contains(['\0', '\r'])
            && !self.text.lines().any(|line| line.trim().is_empty())
    }

    pub fn at(&self, delay: i64) -> u64 {
        self.start.saturating_add_signed(delay)
    }
}

#[derive(Default)]
pub struct Subtitles {
    pub cues: Vec<Cue>,
    pub skipped: usize,
    // A long cue can remain active after many shorter overlapping ones end.
    latest_end: Vec<u64>,
}

impl Subtitles {
    pub fn load(path: &Path) -> Result<Self> {
        files::local(path)?;
        let bytes = files::read(path, MAX_BYTES)?;
        Self::parse(&decode(&bytes)?)
    }

    pub fn parse(input: &str) -> Result<Self> {
        ensure!(input.len() <= MAX_BYTES, "Subtitles exceed 8 MiB");
        ensure!(
            !input.contains('\0'),
            "Use UTF-8 or UTF-16 with a byte order mark"
        );
        let input = input
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let mut lines = input.lines();
        let mut cues = Vec::new();
        let mut skipped = 0;
        while let Some(first) = lines.next() {
            let first = first.trim();
            if first.is_empty() {
                continue;
            }
            let mut block = lines.by_ref().take_while(|line| !line.trim().is_empty());
            if matches!(
                first.split_whitespace().next(),
                Some("WEBVTT" | "NOTE" | "STYLE" | "REGION")
            ) {
                block.for_each(drop);
                continue;
            }
            let timing = if first.contains("-->") {
                Some(first)
            } else {
                block.next()
            };
            let mut raw = String::new();
            for line in block {
                if raw.len() <= MAX_TEXT * 5 {
                    if !raw.is_empty() {
                        raw.push('\n');
                    }
                    raw.push_str(line);
                }
            }
            let Some((start, end)) = timing.and_then(interval) else {
                skipped += 1;
                continue;
            };
            if raw.len() > MAX_TEXT * 5 {
                skipped += 1;
                continue;
            }
            let cue = Cue {
                start,
                end,
                text: plain_text(&raw),
            };
            if !cue.valid() {
                skipped += 1;
                continue;
            }
            ensure!(cues.len() < MAX_CUES, "More than {MAX_CUES} subtitle cues");
            cues.push(cue);
        }
        ensure!(!cues.is_empty(), "No readable SRT or WebVTT cues found");
        cues.sort_by_key(|cue| cue.start);
        let mut end = 0;
        let latest_end = cues
            .iter()
            .map(|cue| {
                end = end.max(cue.end);
                end
            })
            .collect();
        Ok(Self {
            cues,
            skipped,
            latest_end,
        })
    }

    pub fn active(&self, position: u64, delay: i64) -> Vec<usize> {
        let Some(time) = position.checked_add_signed(delay.saturating_neg()) else {
            return vec![];
        };
        let stop = self.cues.partition_point(|cue| cue.start <= time);
        let start = self.latest_end[..stop].partition_point(|&end| end <= time);
        (start..stop)
            .filter(|&i| time < self.cues[i].end)
            .take(8)
            .collect()
    }

    pub fn export(cues: &[Cue], delay: i64) -> Result<String> {
        let mut out = String::new();
        let mut order: Vec<_> = cues.iter().enumerate().collect();
        order.sort_by_key(|(_, cue)| cue.start);
        let mut count = 0;
        for (i, cue) in order {
            ensure!(
                cue.valid(),
                "Check cue {}: use nonblank text and an end after its start",
                i + 1
            );
            let end = cue.end.saturating_add_signed(delay);
            if end == 0 {
                continue;
            }
            ensure!(end <= MAX_MS, "Shifted cue exceeds 999 hours");
            count += 1;
            let text = cue
                .text
                .trim()
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            writeln!(
                out,
                "{count}\n{} --> {}\n{text}\n",
                timestamp(cue.at(delay)),
                timestamp(end)
            )?;
            ensure!(out.len() <= MAX_BYTES, "The exported track exceeds 8 MiB");
        }
        ensure!(count > 0, "This delay moves all cues before the start");
        Ok(out)
    }
}

fn decode(bytes: &[u8]) -> Result<String> {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        ensure!(
            bytes.len().is_multiple_of(2),
            "Truncated UTF-16 subtitle file"
        );
        let endian = if bytes[0] == 0xff {
            u16::from_le_bytes
        } else {
            u16::from_be_bytes
        };
        let units: Vec<_> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(endian)
            .collect();
        return String::from_utf16(&units).context("Invalid UTF-16 subtitle text");
    }
    Ok(std::str::from_utf8(bytes)
        .context("Save subtitles as UTF-8 or UTF-16 with a byte order mark")?
        .to_owned())
}

pub fn timestamp(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

fn parse_time(s: &str) -> Option<u64> {
    fn digits(s: &str) -> Option<u64> {
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse().ok()
    }
    let (time, frac) = s.split_once(['.', ','])?;
    if !(1..=3).contains(&frac.len()) {
        return None;
    }
    let millis = digits(frac)? * 10_u64.pow(3 - frac.len() as u32);
    let mut parts = time.rsplit(':');
    let seconds = digits(parts.next()?)?;
    let minutes = digits(parts.next()?)?;
    let hours = digits(parts.next().unwrap_or("0"))?;
    if parts.next().is_some() || seconds >= 60 || minutes >= 60 || hours > 999 {
        return None;
    }
    Some(((hours * 60 + minutes) * 60 + seconds) * 1000 + millis)
}

fn interval(line: &str) -> Option<(u64, u64)> {
    let (from, to) = line.split_once("-->")?;
    Some((
        parse_time(from.trim())?,
        parse_time(to.split_whitespace().next()?)?,
    ))
}

fn plain_text(mut text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    while let Some((prefix, rest)) = text.split_once('<') {
        out.push_str(prefix);
        text = rest;
        if let Some(end) = rest.find(['<', '>']) {
            if rest.as_bytes()[end] == b'<' {
                out.push('<');
                continue;
            }
            let tag = &rest[..end];
            let kind = tag
                .trim_start_matches('/')
                .split([' ', '.', '/'])
                .next()
                .unwrap_or_default();
            match kind.to_ascii_lowercase().as_str() {
                "b" | "i" | "u" | "font" | "c" | "v" | "lang" | "rt" | "ruby" => {}
                "br" => out.push('\n'),
                _ if parse_time(tag).is_some() => {}
                _ => {
                    out.push('<');
                    continue;
                }
            }
            text = &rest[end + 1..];
        } else {
            out.push('<');
            break;
        }
    }
    out.push_str(text);
    out.trim()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&lrm;", "\u{200e}")
        .replace("&rlm;", "\u{200f}")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srt_sorts_overlaps_and_applies_signed_delay_at_both_edges() -> Result<()> {
        let subs = Subtitles::parse(
            "\u{feff}1\r\n00:00:02,000 --> 00:00:03,100\r\n<i>second</i>\r\n\r\n2\r\n00:00:00,000 --> 00:00:06,000\r\nfirst\r\nline two\r\n\r\nbad --> cue\r\nbroken",
        )?;
        assert_eq!(subs.skipped, 1);
        assert_eq!(subs.cues[0].text, "first\nline two");
        assert_eq!(subs.cues[1].text, "second");
        assert!(subs.active(49, 50).is_empty());
        assert_eq!(subs.active(2050, 50), [0, 1]);
        assert_eq!(subs.active(3000, -100), [0]);
        assert!(subs.active(5900, -100).is_empty());
        Ok(())
    }

    #[test]
    fn webvtt_accepts_ids_metadata_settings_and_utf16() -> Result<()> {
        let text = "WEBVTT Demo\n\nNOTE ignore\n00:00.1 --> 00:02.3\n\nSTYLE\n::cue { color:red; }\n\nID1\n00:01.5 --> 01:02.45 line:90%\n<v Sam>A &amp; B</v> <00:03.150><c.gold>Ω</c>";
        let mut utf16 = vec![0xfe, 0xff];
        utf16.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        let subs = Subtitles::parse(&decode(&utf16)?)?;
        assert_eq!(subs.skipped, 0);
        assert_eq!(
            subs.cues,
            [Cue {
                start: 1500,
                end: 62450,
                text: "A & B Ω".into()
            }]
        );
        assert!(Subtitles::parse("00:01.000 --> 00:00.999\nbackwards").is_err());
        assert!(Subtitles::parse("00:60.123 --> 00:70.000\ninvalid").is_err());
        Ok(())
    }

    #[test]
    fn corrected_copy_clips_negative_times_and_round_trips_literal_tags() -> Result<()> {
        let mut subs =
            Subtitles::parse("00:00.000 --> 00:01.000\none\n\n00:00.5 --> 00:02.375\ntwo")?;
        subs.cues[1].text = "2 < 3 & <i>".into();
        let out = Subtitles::export(&subs.cues, -1100)?;
        let parsed = Subtitles::parse(&out)?;
        assert_eq!(
            parsed.cues,
            [Cue {
                start: 0,
                end: 1275,
                text: "2 < 3 & <i>".into()
            }]
        );
        assert!(Subtitles::export(&subs.cues, -2500).is_err());
        Ok(())
    }
}

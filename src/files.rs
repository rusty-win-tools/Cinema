use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Component, Path, PathBuf, Prefix},
};
use windows::{
    Win32::{Storage::FileSystem::GetDriveTypeW, System::WindowsProgramming::DRIVE_REMOTE},
    core::HSTRING,
};

pub const MEDIA: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "avi", "wmv", "asf", "webm", "mpg", "mpeg", "ts", "m2ts", "mts",
    "3gp", "mp3", "m4a", "m4b", "aac", "flac", "wav", "wma", "ogg", "oga", "opus", "aif", "aiff",
];
pub const CAPTIONS: &[&str] = &["srt", "vtt"];

pub fn name(path: &Path) -> &str {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
}

pub fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

pub fn same(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

pub fn local_path(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        && path.to_str().is_some_and(|s| {
            s.len() <= 4096 && !s[2..].contains(':') && !s.chars().any(char::is_control)
        })
}

pub fn local(path: &Path) -> Result<()> {
    ensure!(local_path(path), "Choose a file on a local drive");
    let root = HSTRING::from(format!(
        "{}:\\",
        path.to_string_lossy().as_bytes()[0] as char
    ));
    ensure!(
        unsafe { GetDriveTypeW(&root) } != DRIVE_REMOTE,
        "Network drives are not supported"
    );
    Ok(())
}

pub fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "File exceeds {} MiB", limit >> 20);
    Ok(bytes)
}

pub fn write_srt(path: &Path, content: &str) -> Result<()> {
    local(path)?;
    if extension(path) != "srt" {
        bail!("Use an .srt file name");
    }
    let mut output =
        File::create_new(path).context("Choose a new name. Cinema never replaces a file")?;
    if let Err(e) = output
        .write_all(content.as_bytes())
        .and_then(|_| output.sync_all())
    {
        drop(output);
        let _ = fs::remove_file(path);
        return Err(e.into());
    }
    Ok(())
}

#[derive(Default)]
pub struct Inputs {
    pub media: Vec<PathBuf>,
    pub subtitles: Vec<PathBuf>,
    pub rejected: usize,
}

impl Inputs {
    pub fn collect(paths: Vec<PathBuf>) -> Self {
        let mut inputs = Self::default();
        for path in paths {
            let ext = extension(&path);
            let group = if MEDIA.contains(&ext.as_str()) {
                &mut inputs.media
            } else if CAPTIONS.contains(&ext.as_str()) {
                &mut inputs.subtitles
            } else {
                inputs.rejected += 1;
                continue;
            };
            if local(&path).is_err() || !path.is_file() {
                inputs.rejected += 1;
            } else if !group.iter().any(|other| same(other, &path)) {
                group.push(path);
            }
        }
        inputs
    }
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}

fn matches_stem(media: &str, title: &str) -> bool {
    title == media
        || title.strip_prefix(media).is_some_and(|tail| {
            tail.starts_with('.')
                && tail[1..].split('.').all(|tag| {
                    (1..=16).contains(&tag.len())
                        && tag.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-')
                })
        })
}

// Prefer the most specific title, then its own folder. Never assign an
// ambiguous track to an arbitrary item in a batch.
pub fn match_media(media: &[PathBuf], subtitle: &Path) -> Option<usize> {
    let title = stem(subtitle);
    let mut best = None;
    let mut score = None;
    for (i, path) in media.iter().enumerate() {
        let base = stem(path);
        if matches_stem(&base, &title) {
            let rank = Some((base.len(), path.parent() == subtitle.parent()));
            if rank > score {
                best = Some(i);
                score = rank;
            } else if rank == score {
                best = None;
            }
        }
    }
    best
}

pub fn sidecars(media: &Path) -> Vec<PathBuf> {
    if local(media).is_err() {
        return Vec::new();
    }
    let base = stem(media);
    let mut paths: Vec<_> = CAPTIONS
        .iter()
        .map(|ext| media.with_extension(ext))
        .filter(|p| p.is_file())
        .collect();
    if let Some(dir) = media.parent().and_then(|p| fs::read_dir(p).ok()) {
        let mut variants = Vec::new();
        for entry in dir.take(4096).flatten() {
            let path = entry.path();
            if CAPTIONS.contains(&extension(&path).as_str()) {
                let title = stem(&path);
                if title != base
                    && matches_stem(&base, &title)
                    && local_path(&path)
                    && path.is_file()
                {
                    variants.push(path);
                }
            }
        }
        variants.sort();
        paths.extend(variants);
    }
    paths
}

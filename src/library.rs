use crate::{
    files::{self, Inputs},
    player::Sound,
    subtitles::MAX_DELAY,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
};

const LIMIT: usize = 16 * 1024 * 1024;
const MAX_QUEUE: usize = 2000;
const MAX_LISTS: usize = 64;
const HISTORY: usize = 200;
pub const MAX_TRACKS: usize = 16;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Appearance {
    pub size: f32,
    pub color: [u8; 3],
    pub opacity: u8,
    pub lift: u8,
    pub bold: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            size: 28.0,
            color: [255; 3],
            opacity: 72,
            lift: 7,
            bold: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub sound: Sound,
    pub repeat: Repeat,
    pub remember: bool,
    pub auto_pair: bool,
    pub captions: bool,
    pub appearance: Appearance,
    pub skip_seconds: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            sound: Sound::default(),
            repeat: Repeat::Off,
            remember: true,
            auto_pair: true,
            captions: true,
            appearance: Appearance::default(),
            skip_seconds: 10,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub path: PathBuf,
    pub delay: i64,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tracks {
    pub files: Vec<Link>,
    pub selected: usize,
    pub manual: bool,
}

impl Tracks {
    pub fn active(&self) -> Option<&Link> {
        self.files.get(self.selected)
    }

    pub fn attach(&mut self, link: Link, select: bool) -> bool {
        let index = if let Some(i) = self
            .files
            .iter()
            .position(|t| files::same(&t.path, &link.path))
        {
            i
        } else if self.files.len() < MAX_TRACKS {
            self.files.push(link);
            self.files.len() - 1
        } else {
            return false;
        };
        if select {
            self.selected = index;
        }
        true
    }

    pub fn unlink(&mut self) {
        if !self.files.is_empty() {
            self.files.remove(self.selected);
            self.selected = self.selected.min(self.files.len().saturating_sub(1));
            self.manual = true;
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub duration: u64,
    pub position: u64,
    pub tracks: Tracks,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Playlist {
    pub name: String,
    pub files: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Library {
    version: u8,
    pub queue: Vec<PathBuf>,
    pub selected: usize,
    pub playlists: Vec<Playlist>,
    pub recent: Vec<PathBuf>,
    pub settings: Settings,
    records: BTreeMap<PathBuf, Record>,
    #[serde(skip)]
    pending: Tracks,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            version: 1,
            queue: Vec::new(),
            selected: 0,
            playlists: Vec::new(),
            recent: Vec::new(),
            settings: Settings::default(),
            records: BTreeMap::new(),
            pending: Tracks::default(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Intake {
    Open,
    Add,
    Drop,
    Subtitles,
}

#[derive(Default, Debug)]
pub struct Report {
    pub play: bool,
    pub added: usize,
    pub linked: usize,
    pub skipped: usize,
    pub reload: bool,
}

impl Library {
    pub fn current(&self) -> Option<&Path> {
        self.queue.get(self.selected).map(PathBuf::as_path)
    }

    pub fn record(&self, path: &Path) -> Option<&Record> {
        self.records.get(path)
    }

    pub fn resume(&self) -> u64 {
        if self.settings.remember {
            self.current()
                .and_then(|path| self.record(path))
                .map_or(0, |r| r.position)
        } else {
            0
        }
    }

    pub fn tracks(&self) -> &Tracks {
        self.current()
            .and_then(|path| self.record(path))
            .map_or(&self.pending, |r| &r.tracks)
    }

    pub fn tracks_mut(&mut self) -> &mut Tracks {
        if let Some(path) = self.queue.get(self.selected) {
            &mut self.records.entry(path.clone()).or_default().tracks
        } else {
            &mut self.pending
        }
    }

    pub fn discover(&mut self) {
        if let Some(path) = self.current() {
            let found = files::sidecars(path);
            let tracks = self.tracks_mut();
            tracks.manual = false;
            for path in found {
                if !tracks.attach(Link { path, delay: 0 }, false) {
                    break;
                }
            }
        }
    }

    pub fn import(&mut self, inputs: Inputs, mode: Intake) -> Result<Report> {
        let mut report = Report {
            skipped: inputs.rejected,
            ..Default::default()
        };
        let old_empty = self.queue.is_empty();
        let mut targets = Vec::new();
        if !inputs.media.is_empty() {
            let mut queue = if mode == Intake::Open {
                Vec::new()
            } else {
                self.queue.clone()
            };
            for path in inputs.media {
                let index =
                    if let Some(i) = queue.iter().position(|other| files::same(other, &path)) {
                        i
                    } else {
                        ensure!(
                            queue.len() < MAX_QUEUE,
                            "A queue can have up to {MAX_QUEUE} files"
                        );
                        queue.push(path);
                        report.added += 1;
                        queue.len() - 1
                    };
                targets.push(index);
            }
            self.queue = queue;
            report.play = old_empty || mode != Intake::Add;
            if report.play {
                self.selected = targets[0];
            }
        }
        let has_media = !targets.is_empty();
        let candidates: Vec<_> = if !has_media {
            self.queue.clone()
        } else {
            targets.iter().map(|&i| self.queue[i].clone()).collect()
        };
        let mut pending = if old_empty && has_media {
            std::mem::take(&mut self.pending)
        } else {
            Tracks::default()
        };
        if !pending.files.is_empty() {
            pending.files.rotate_left(pending.selected);
        }
        let explicit = inputs
            .subtitles
            .into_iter()
            .map(|path| Link { path, delay: 0 });
        let mut selected = BTreeSet::new();
        for link in explicit.chain(pending.files) {
            let target = if mode == Intake::Subtitles {
                self.current()
            } else if let Some(index) = files::match_media(&candidates, &link.path) {
                Some(candidates[index].as_path())
            } else if has_media && candidates.len() == 1 {
                Some(candidates[0].as_path())
            } else if !has_media {
                self.current()
            } else {
                report.skipped += 1;
                continue;
            };
            let target = target.map(Path::to_path_buf);
            let current = target.as_deref() == self.current();
            let activate = selected.insert(target.clone());
            let tracks = match target {
                Some(path) => &mut self.records.entry(path).or_default().tracks,
                None => &mut self.pending,
            };
            if tracks.attach(link, activate) {
                report.linked += 1;
                report.reload |= current;
            } else {
                report.skipped += 1;
            }
        }
        if report.reload {
            self.settings.captions = true;
        }
        Ok(report)
    }

    pub fn opened(&mut self) {
        if let Some(path) = self.queue.get(self.selected) {
            self.recent.retain(|other| !files::same(other, path));
            self.recent.insert(0, path.clone());
            self.recent.truncate(HISTORY);
        }
    }

    pub fn checkpoint(&mut self, position: u64, duration: u64) {
        if let Some(path) = self.queue.get(self.selected) {
            let record = self.records.entry(path.clone()).or_default();
            record.duration = duration;
            record.position = if self.recent.first() == Some(path)
                && self.settings.remember
                && position >= 1000
                && duration.saturating_sub(position) > 1500
            {
                position
            } else {
                0
            };
        }
    }

    pub fn forget(&mut self, index: usize) {
        let path = self.recent.remove(index);
        if let Some(record) = self.records.get_mut(&path) {
            record.position = 0;
        }
    }

    pub fn clear_history(&mut self) {
        self.recent.clear();
        for record in self.records.values_mut() {
            record.position = 0;
        }
    }

    pub fn next(&self, automatic: bool) -> Option<usize> {
        self.current()?;
        if automatic && self.settings.repeat == Repeat::One {
            Some(self.selected)
        } else if self.selected + 1 < self.queue.len() {
            Some(self.selected + 1)
        } else {
            (self.settings.repeat == Repeat::All).then_some(0)
        }
    }

    pub fn previous(&self) -> Option<usize> {
        self.current()?;
        self.selected
            .checked_sub(1)
            .or_else(|| (self.settings.repeat == Repeat::All).then(|| self.queue.len() - 1))
    }

    pub fn remove(&mut self, index: usize) -> bool {
        let current = index == self.selected;
        self.queue.remove(index);
        if self.selected > index || self.selected == self.queue.len() {
            self.selected = self.selected.saturating_sub(1);
        }
        current
    }

    pub fn reorder(&mut self, from: usize, to: usize) {
        let active = self.queue[self.selected].clone();
        let path = self.queue.remove(from);
        self.queue.insert(to, path);
        self.selected = self.queue.iter().position(|p| p == &active).unwrap();
    }

    pub fn shuffle(&mut self) {
        if !self.queue.is_empty() {
            self.queue.swap(0, self.selected);
            self.selected = 0;
            fastrand::shuffle(&mut self.queue[1..]);
        }
    }

    pub fn playlist_name(&self, text: &str, editing: Option<usize>) -> Result<String> {
        let name = text.trim();
        ensure!(
            !name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control),
            "Enter a playlist name up to 128 bytes"
        );
        ensure!(
            !self
                .playlists
                .iter()
                .enumerate()
                .any(|(i, p)| Some(i) != editing && name.to_lowercase() == p.name.to_lowercase()),
            "That name is already in use. Choose another or update the saved playlist."
        );
        Ok(name.to_owned())
    }

    pub fn save_playlist(&mut self, text: &str) -> Result<()> {
        ensure!(!self.queue.is_empty(), "Add media before saving a playlist");
        ensure!(
            self.playlists.len() < MAX_LISTS,
            "Up to {MAX_LISTS} named playlists can be saved"
        );
        let name = self.playlist_name(text, None)?;
        self.playlists.push(Playlist {
            name,
            files: self.queue.clone(),
        });
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        let media = |path: &PathBuf| {
            files::local_path(path) && files::MEDIA.contains(&files::extension(path).as_str())
        };
        let list = |paths: &[PathBuf]| {
            paths.len() <= MAX_QUEUE
                && paths.iter().all(media)
                && paths.iter().collect::<BTreeSet<_>>().len() == paths.len()
        };
        ensure!(
            self.version == 1 && list(&self.queue) && self.selected < self.queue.len().max(1),
            "Invalid library version or play queue"
        );
        ensure!(
            self.recent.len() <= HISTORY && list(&self.recent) && self.playlists.len() <= MAX_LISTS,
            "Invalid history or playlist collection"
        );
        for (i, playlist) in self.playlists.iter().enumerate() {
            self.playlist_name(&playlist.name, Some(i))?;
            ensure!(
                !playlist.files.is_empty() && list(&playlist.files),
                "Invalid saved playlist"
            );
        }
        for (path, record) in &self.records {
            let tracks = &record.tracks;
            ensure!(
                media(path)
                    && record.position <= record.duration
                    && tracks.files.len() <= MAX_TRACKS
                    && tracks.selected < tracks.files.len().max(1)
                    && tracks.files.iter().all(|t| files::local_path(&t.path)
                        && files::CAPTIONS.contains(&files::extension(&t.path).as_str())
                        && (-MAX_DELAY..=MAX_DELAY).contains(&t.delay)),
                "Invalid media record or subtitle link"
            );
        }
        let settings = self.settings;
        let style = settings.appearance;
        ensure!(
            (0.0..=1.0).contains(&settings.sound.volume)
                && (0.5..=2.0).contains(&settings.sound.rate)
                && (1..=60).contains(&settings.skip_seconds)
                && (14.0..=52.0).contains(&style.size)
                && style.opacity <= 100
                && style.lift <= 60,
            "Invalid playback settings"
        );
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self> {
        let data = match files::read(path, LIMIT) {
            Err(e)
                if e.downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
            {
                return Ok(Self::default());
            }
            result => result?,
        };
        let library: Self = serde_json::from_slice(&data)?;
        library.validate()?;
        Ok(library)
    }

    pub fn save(&mut self, path: &Path) -> Result<()> {
        let keep: BTreeSet<_> = self
            .queue
            .iter()
            .chain(&self.recent)
            .chain(self.playlists.iter().flat_map(|p| &p.files))
            .collect();
        self.records.retain(|path, _| keep.contains(path));
        self.validate()?;
        let data = serde_json::to_vec(self)?;
        ensure!(
            data.len() <= LIMIT,
            "Library exceeds 16 MiB. Remove some playlists or queue entries."
        );
        pulse_ui::save(path, data)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail, ensure};
use rusty_cinema_engine::{
    files::{self, Inputs},
    library::{Intake, Library, Repeat, Tracks},
    subtitles::{Cue, MAX_DELAY, Subtitles},
};
use serde_json::{Value, json};
use std::{
    fs,
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf, Prefix},
};
use windows::{
    Win32::{
        Media::MediaFoundation::{
            MF_ACCESSMODE_READ, MF_FILEFLAGS_NONE, MF_OPENMODE_FAIL_IF_NOT_EXIST,
            MF_SOURCE_READER_FIRST_AUDIO_STREAM, MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_VERSION,
            MFCreateFile, MFCreateSourceReaderFromByteStream, MFSTARTUP_LITE, MFShutdown,
            MFStartup,
        },
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
    },
    core::HSTRING,
};

#[derive(Default)]
pub struct Engine {
    profile: Option<PathBuf>,
    pending: Tracks,
    lock: Option<fs::File>,
    read_only: Option<Library>,
}

impl Engine {
    fn persist(&mut self, library: &mut Library, path: &Path) -> Result<()> {
        if let Some(cache) = &mut self.read_only {
            cache.clone_from(library);
            return Ok(());
        }
        library.save(path)
    }

    pub fn handle(&mut self, request: &Value) -> Result<Value> {
        if self.profile.is_none() {
            self.profile = Some(crate::data_dir()?);
        }
        let dir = self.profile.as_ref().unwrap();
        let opening = self.lock.is_none();
        if opening {
            let lock = fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(dir.join("cinema.lock"))?;
            lock.try_lock()
                .context("The Cinema library is open in another preview window. Use that window or close it first.")?;
            self.lock = Some(lock);
        }
        let file = dir.join("library.json");
        let mut lib = match &self.read_only {
            Some(cache) => cache.clone(),
            None => match Library::load(&file) {
                Ok(mut data) => {
                    if !file.exists() {
                        data.settings.auto_pair = false;
                    }
                    data
                }
                Err(_) if opening && request["op"] == "library" => {
                    let mut data = Library::default();
                    data.settings.auto_pair = false;
                    self.read_only = Some(data.clone());
                    data
                }
                Err(error) => {
                    return Err(error.context(
                        "Cannot read the Cinema preview library. Its contents were not changed",
                    ));
                }
            },
        };
        // A standalone subtitle selection is session-only in the classic library.
        if lib.current().is_none() {
            *lib.tracks_mut() = self.pending.clone();
        }
        let op = request["op"].as_str().context("Choose a Cinema command")?;
        let index = |len: usize| -> Result<usize> {
            let i = request["index"].as_u64().context("Select an item")? as usize;
            ensure!(i < len, "This item is no longer in the list");
            Ok(i)
        };
        let name = || request["name"].as_str().context("Name this playlist");
        let mut play = false;
        let mut skipped = 0;
        let mut resume = true;
        match op {
            "library" => {}
            "open" | "add" | "attach" | "drop" | "receive" => {
                let paths: Vec<PathBuf> = serde_json::from_value(request["paths"].clone())?;
                let max = if op == "receive" { 64 } else { 2000 };
                ensure!(
                    !paths.is_empty() && paths.len() <= max,
                    "Choose 1–{max} files"
                );
                for path in &paths {
                    check_file(path)
                        .with_context(|| format!("Cannot add {}", files::name(path)))?;
                }
                let inputs = Inputs::collect(paths);
                ensure!(
                    inputs.rejected == 0,
                    "Select only supported local media, SRT or VTT files. No folders or links."
                );
                for path in &inputs.subtitles {
                    Subtitles::load(path)
                        .with_context(|| format!("Check {}", files::name(path)))?;
                }
                probe_media(&inputs.media)?;
                let mode = if op == "drop" {
                    Intake::Drop
                } else if op == "attach" {
                    ensure!(
                        !inputs.subtitles.is_empty() && inputs.media.is_empty(),
                        "Choose a local SRT or VTT track"
                    );
                    Intake::Subtitles
                } else if op == "receive" {
                    Intake::Add
                } else if op == "open" {
                    Intake::Open
                } else {
                    Intake::Add
                };
                let report = lib.import(inputs, mode)?;
                if op == "receive" {
                    ensure!(
                        report.skipped == 0,
                        "Not all tracks could be paired. Match each track to the media name and check the 16-track limit."
                    );
                }
                play = report.play && op != "receive";
                skipped = report.skipped;
            }
            "play" => {
                lib.selected = index(lib.queue.len())?;
                play = true;
            }
            "opened" => {
                if same_current(&lib, request) {
                    lib.opened();
                    self.persist(&mut lib, &file)?;
                }
                return Ok(json!({
                    "recent": lib.recent,
                    "recentDetails": playback_details(&lib, &lib.recent),
                }));
            }
            "previous" | "next" | "ended" => {
                let automatic = op == "ended";
                if automatic {
                    ensure!(same_current(&lib, request), "Playback has changed");
                    rewind(&mut lib);
                }
                let target = if op == "previous" {
                    lib.previous()
                } else {
                    lib.next(automatic)
                };
                if let Some(target) = target {
                    lib.selected = target;
                    play = true;
                    resume = !automatic;
                }
            }
            "checkpoint" => {
                if same_current(&lib, request) {
                    let position = request["position"].as_u64().context("Missing playhead")?;
                    let duration = request["duration"].as_u64().context("Unknown duration")?;
                    ensure!(
                        position <= duration && duration < 86_400_000_000,
                        "Invalid playback position"
                    );
                    if !request["sound"].is_null() {
                        lib.settings.sound = serde_json::from_value(request["sound"].clone())?;
                    }
                    lib.checkpoint(position, duration);
                    self.persist(&mut lib, &file)?;
                }
                return Ok(json!(true));
            }
            "repeat" => {
                lib.settings.repeat = serde_json::from_value::<Repeat>(request["mode"].clone())?
            }
            "stop" => rewind(&mut lib),
            "captions" => {
                lib.settings.captions = request["visible"]
                    .as_bool()
                    .context("Choose caption visibility")?;
            }
            "settings" => {
                lib.settings.appearance = serde_json::from_value(request["appearance"].clone())?;
                lib.settings.skip_seconds = request["skip_seconds"]
                    .as_u64()
                    .context("Set a skip interval")?;
                lib.settings.remember = request["remember"]
                    .as_bool()
                    .context("Choose resume behavior")?;
                lib.settings.auto_pair = request["auto_pair"]
                    .as_bool()
                    .context("Choose automatic subtitle pairing")?;
                lib.settings.sound = serde_json::from_value(request["sound"].clone())?;
            }
            "remove" => {
                let removed_current = lib.remove(index(lib.queue.len())?);
                play = removed_current && lib.current().is_some() && request["keepOpen"] == true;
            }
            "clear" => {
                lib.queue.clear();
                lib.selected = 0;
            }
            "up" | "down" | "next_up" => {
                let from = index(lib.queue.len())?;
                let to = match op {
                    "up" => from.saturating_sub(1),
                    "down" => (from + 1).min(lib.queue.len() - 1),
                    _ => lib.selected + usize::from(from > lib.selected),
                };
                lib.reorder(from, to);
            }
            "shuffle" => lib.shuffle(),
            "save_list" => lib.save_playlist(name()?)?,
            "inspect_list" => {
                return Ok(json!(lib.playlists[index(lib.playlists.len())?]));
            }
            "rename_list" => {
                let i = index(lib.playlists.len())?;
                lib.playlists[i].name = lib.playlist_name(name()?, Some(i))?;
            }
            "update_list" => {
                let i = index(lib.playlists.len())?;
                ensure!(
                    !lib.queue.is_empty(),
                    "Add media before updating this playlist"
                );
                lib.playlists[i].files.clone_from(&lib.queue);
            }
            "delete_list" => {
                lib.playlists.remove(index(lib.playlists.len())?);
            }
            "load_list" | "append_list" => {
                let files = lib.playlists[index(lib.playlists.len())?].files.clone();
                let mode = if op == "load_list" {
                    Intake::Open
                } else {
                    Intake::Add
                };
                let report = lib.import(
                    Inputs {
                        media: files,
                        ..Inputs::default()
                    },
                    mode,
                )?;
                play = report.play;
            }
            "forget" => lib.clear_history(),
            "forget_one" => lib.forget(index(lib.recent.len())?),
            "recent" => {
                let path = lib.recent[index(lib.recent.len())?].clone();
                lib.import(
                    Inputs {
                        media: vec![path],
                        ..Inputs::default()
                    },
                    Intake::Drop,
                )?;
                play = true;
            }
            "nearby" => {
                check_file(lib.current().context("Select media first")?)?;
                lib.discover();
            }
            "track" => {
                lib.tracks_mut().selected = index(lib.tracks().files.len())?;
                lib.settings.captions = true;
            }
            "unlink" => lib.tracks_mut().unlink(),
            "delay" => {
                let ms = request["ms"]
                    .as_i64()
                    .context("Enter a delay in milliseconds")?;
                ensure!(
                    (-MAX_DELAY..=MAX_DELAY).contains(&ms),
                    "Use a delay within ±10 minutes"
                );
                let active = lib.tracks().selected;
                let track = lib
                    .tracks_mut()
                    .files
                    .get_mut(active)
                    .context("Attach a subtitle track first")?;
                track.delay = ms;
            }
            "export_draft" => {
                let delay = request["delay"].as_i64().context("Invalid delay")?;
                ensure!(
                    (-MAX_DELAY..=MAX_DELAY).contains(&delay),
                    "Delay outside ±10 minutes"
                );
                let rows = request["rows"]
                    .as_array()
                    .context("Missing caption draft")?;
                ensure!((1..=50_000).contains(&rows.len()), "Use 1–50,000 cues");
                let cues = rows
                    .iter()
                    .map(|row| {
                        Ok(Cue {
                            start: row["Start"].as_u64().context("Invalid start time")?,
                            end: row["End"].as_u64().context("Invalid end time")?,
                            text: row["Text"]
                                .as_str()
                                .context("Missing subtitle text")?
                                .to_owned(),
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                return save_track(request, &cues, delay);
            }
            "cues" | "export" | "draft" => {
                let link = lib
                    .tracks()
                    .active()
                    .context("Attach an SRT or WebVTT track first")?;
                check_file(&link.path)?;
                let track = Subtitles::load(&link.path)?;
                if op == "draft" {
                    let rows = track
                        .cues
                        .iter()
                        .map(|cue| json!({"Start":cue.start,"End":cue.end,"Text":cue.text}))
                        .collect::<Vec<_>>();
                    return Ok(
                        json!({"rows":rows, "source":link.path, "delay":link.delay, "skipped":track.skipped}),
                    );
                }
                if op == "export" {
                    return save_track(request, &track.cues, link.delay);
                }
                let cues = track
                    .cues
                    .iter()
                    .filter_map(|cue| {
                        let end = cue.end.saturating_add_signed(link.delay);
                        (end > 0)
                            .then(|| json!({"Start":cue.at(link.delay),"End":end,"Text":cue.text}))
                    })
                    .collect::<Vec<_>>();
                return Ok(json!({"cues":cues, "skipped":track.skipped}));
            }
            _ => bail!("Unknown Cinema command"),
        }
        if play {
            check_file(lib.current().context("Add media to the queue first")?)?;
            if lib.settings.auto_pair && !lib.tracks().manual {
                lib.discover();
            }
        }
        if op != "library" {
            self.persist(&mut lib, &file)?;
        }
        self.pending = if lib.current().is_none() {
            lib.tracks().clone()
        } else {
            Tracks::default()
        };
        let playlists: Vec<_> = lib
            .playlists
            .iter()
            .map(|list| json!({"name":list.name,"count":list.files.len()}))
            .collect();
        Ok(json!({
            "queue":lib.queue, "selected":lib.selected, "current":lib.current(),
            "queueDetails":playback_details(&lib, &lib.queue),
            "recentDetails":playback_details(&lib, &lib.recent),
            "libraryPath":file, "readOnly":self.read_only.is_some(),
            "play":play, "resume":if resume { lib.resume() } else { 0 }, "skipped":skipped,
            "settings":lib.settings, "repeat":lib.settings.repeat, "recent":lib.recent, "lists":playlists, "tracks":lib.tracks()
        }))
    }
}

fn rewind(library: &mut Library) {
    let duration = library
        .current()
        .and_then(|path| library.record(path))
        .map_or(0, |record| record.duration);
    library.checkpoint(0, duration);
}

fn playback_details(library: &Library, paths: &[PathBuf]) -> Vec<Value> {
    paths
        .iter()
        .map(|path| {
            let record = library.record(path);
            let duration = record.map_or(0, |r| r.duration);
            let position = record
                .filter(|_| library.settings.remember)
                .map_or(0, |r| r.position);
            json!({"duration":duration, "position":position})
        })
        .collect()
}

// Read only the local container headers. Intake never opens a URL or starts playback.
fn probe_media(paths: &[PathBuf]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    struct Foundation;
    impl Drop for Foundation {
        fn drop(&mut self) {
            unsafe {
                let _ = MFShutdown();
            }
        }
    }
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let _apartment = Apartment;
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }
        .context("Windows Media Foundation is unavailable")?;
    let _foundation = Foundation;
    for path in paths {
        let stream = unsafe {
            MFCreateFile(
                MF_ACCESSMODE_READ,
                MF_OPENMODE_FAIL_IF_NOT_EXIST,
                MF_FILEFLAGS_NONE,
                &HSTRING::from(path.as_path()),
            )
        }
        .with_context(|| format!("Cannot read {}", files::name(path)))?;
        let reader =
            unsafe { MFCreateSourceReaderFromByteStream(&stream, None) }.with_context(|| {
                format!(
                    "Cannot read the media format of {}. Check Windows codecs.",
                    files::name(path)
                )
            })?;
        let tracks = [
            MF_SOURCE_READER_FIRST_AUDIO_STREAM,
            MF_SOURCE_READER_FIRST_VIDEO_STREAM,
        ];
        ensure!(
            tracks
                .iter()
                .any(|track| unsafe { reader.GetNativeMediaType(track.0 as u32, 0) }.is_ok()),
            "No audio or video in {}",
            files::name(path)
        );
    }
    Ok(())
}

fn save_track(request: &Value, cues: &[Cue], delay: i64) -> Result<Value> {
    let dir = Path::new(request["folder"].as_str().context("Choose a folder")?);
    check_local(dir)?;
    ensure!(dir.is_dir(), "Choose an existing local folder");
    let name = request["name"]
        .as_str()
        .context("Enter a new subtitle file name")?
        .trim();
    ensure!(
        name.len() > 4
            && name.len() <= 240
            && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
            && !name.chars().any(char::is_control)
            && files::extension(Path::new(name)) == "srt",
        "Enter a new .srt file name without a folder"
    );
    let path = dir.join(name);
    files::write_srt(&path, &Subtitles::export(cues, delay)?)?;
    Ok(json!({"path":path}))
}

fn check_local(path: &Path) -> Result<()> {
    files::local(path)?;
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        if matches!(component, Component::Normal(_)) {
            let attributes = fs::symlink_metadata(&current)?.file_attributes();
            ensure!(
                attributes & (0x400 | 0x1000 | 0x40000 | 0x400000) == 0,
                "Choose a path without links or offline placeholders"
            );
        } else {
            ensure!(
                matches!(component, Component::RootDir | Component::Prefix(_)),
                "Use a full local path without parent components"
            );
        }
    }
    let resolved = fs::canonicalize(path)
        .context("Cannot find this media file. Open it again from its new location")?;
    ensure!(
        matches!(resolved.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))),
        "Network media is not supported"
    );
    Ok(())
}

fn check_file(path: &Path) -> Result<()> {
    check_local(path)?;
    let metadata = fs::metadata(path)?;
    let max = if files::CAPTIONS.contains(&files::extension(path).as_str()) {
        8 << 20
    } else {
        512 * 1024_u64.pow(3)
    };
    ensure!(
        metadata.is_file() && (1..=max).contains(&metadata.len()),
        "Choose a non-empty local file. Maximum sizes: 8 MiB for subtitles, 512 GiB for media."
    );
    Ok(())
}

fn same_current(lib: &Library, request: &Value) -> bool {
    lib.current().is_some_and(|p| {
        request["path"]
            .as_str()
            .is_some_and(|s| files::same(Path::new(s), p))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_audio(path: &Path) -> Result<()> {
        let mut wave = b"RIFF".to_vec();
        wave.extend(32036_u32.to_le_bytes());
        wave.extend(b"WAVEfmt ");
        wave.extend(16_u32.to_le_bytes());
        wave.extend([1, 0, 1, 0]);
        wave.extend(16000_u32.to_le_bytes());
        wave.extend(32000_u32.to_le_bytes());
        wave.extend([2, 0, 16, 0]);
        wave.extend(b"data");
        wave.extend(32000_u32.to_le_bytes());
        wave.resize(32044, 0);
        Ok(fs::write(path, wave)?)
    }

    #[test]
    fn queue_checkpoint_playlists_and_automatic_advance_are_consistent() -> Result<()> {
        let dir = tempfile::Builder::new()
            .prefix(".fixture-")
            .tempdir_in(std::path::absolute("src")?)?;
        let mut app = Engine {
            profile: Some(dir.path().to_owned()),
            ..Default::default()
        };
        let first = dir.path().join("Scene.wav");
        let other = dir.path().join("Score.wav");
        write_audio(&first)?;
        write_audio(&other)?;
        let damaged = dir.path().join("Broken.mp4");
        fs::write(&damaged, b"not a movie")?;
        assert!(
            app.handle(&json!({"op":"receive","paths":[first, damaged]}))
                .is_err()
        );
        assert!(
            app.handle(&json!({"op":"receive","paths":vec![&first;65]}))
                .is_err()
        );
        assert!(
            app.handle(&json!({"op":"receive","paths":[first,other,r"\\server\movie.mp4"]}))
                .is_err()
        );
        assert_eq!(app.handle(&json!({"op":"library"}))?["queue"], json!([]));
        let state = app.handle(&json!({"op":"receive","paths":[first,first,other]}))?;
        assert_eq!(state["queue"], json!([first, other]));
        assert_eq!(state["play"], false);
        assert_eq!(state["recent"], json!([]));
        app.handle(&json!({"op":"play","index":0}))?;
        assert_eq!(
            app.handle(&json!({"op":"opened","path":other}))?["recent"],
            json!([])
        );
        assert_eq!(
            app.handle(&json!({"op":"opened","path":first}))?["recent"],
            json!([first])
        );
        app.handle(&json!({"op":"save_list","name":"Test"}))?;
        app.handle(&json!({"op":"rename_list","index":0,"name":"Renamed"}))?;
        assert_eq!(
            app.handle(&json!({"op":"inspect_list","index":0}))?["name"],
            "Renamed"
        );
        app.handle(&json!({"op":"checkpoint","path":first,"position":3200,"duration":9000}))?;
        app.handle(&json!({"op":"checkpoint","path":other,"position":4500,"duration":9000}))?;
        app.handle(&json!({"op":"clear"}))?;
        let load = app.handle(&json!({"op":"load_list","index":0}))?;
        assert_eq!(load["resume"], 3200);
        assert_eq!(load["queueDetails"][0]["position"], 3200);
        let next = app.handle(&json!({"op":"ended","path":first}))?;
        assert_eq!(next["current"], json!(other));
        assert_eq!(next["resume"], 0);
        assert_eq!(next["recentDetails"][0]["position"], 0);
        assert_eq!(next["recentDetails"][0]["duration"], 9000);
        let dropped = app.handle(&json!({"op":"drop","paths":[first]}))?;
        assert_eq!(dropped["queue"], json!([first, other]));
        assert_eq!(dropped["current"], json!(first));
        assert_eq!(dropped["play"], true);
        assert!(app.handle(&json!({"op":"remove","index":222})).is_err());
        assert_eq!(app.handle(&json!({"op":"library"}))?["play"], false);
        let after = app.handle(&json!({"op":"remove","index":0,"keepOpen":true}))?;
        assert_eq!(after["current"], json!(other));
        assert_eq!(after["play"], true);
        Ok(())
    }

    #[test]
    fn unreadable_library_opens_in_memory_only_and_locks_the_profile() -> Result<()> {
        let dir = tempfile::Builder::new()
            .prefix(".fixture-")
            .tempdir_in(std::path::absolute("src")?)?;
        let profile = || Engine {
            profile: Some(dir.path().to_owned()),
            ..Default::default()
        };
        let library = dir.path().join("library.json");
        fs::write(&library, b"incomplete library")?;
        let mut app = profile();
        assert_eq!(app.handle(&json!({"op":"library"}))?["readOnly"], true);
        let mut second = profile();
        assert!(second.handle(&json!({"op":"library"})).is_err());
        let path = dir.path().join("Sample.wav");
        write_audio(&path)?;
        app.handle(&json!({"op":"receive","paths":[path]}))?;
        assert_eq!(
            app.handle(&json!({"op":"library"}))?["queue"],
            json!([path])
        );
        assert_eq!(fs::read(&library)?, b"incomplete library");
        drop(app);
        assert_eq!(second.handle(&json!({"op":"library"}))?["queue"], json!([]));
        Ok(())
    }

    #[test]
    fn caption_delay_applies_to_display_and_non_destructive_export() -> Result<()> {
        let dir = tempfile::Builder::new()
            .prefix(".fixture-")
            .tempdir_in(std::path::absolute("src")?)?;
        let mut app = Engine {
            profile: Some(dir.path().to_owned()),
            ..Default::default()
        };
        let movie = dir.path().join("Test.wav");
        let track = dir.path().join("Test.en.vtt");
        let original = "WEBVTT\n\n00:00.100 --> 00:01.500\n<b>Greetings</b>";
        write_audio(&movie)?;
        fs::write(&track, original)?;
        app.handle(&json!({"op":"receive","paths":[track]}))?;
        app.handle(&json!({"op":"delay","ms":-300}))?;
        app.handle(&json!({"op":"open","paths":[movie]}))?;
        let cues = app.handle(&json!({"op":"cues"}))?;
        assert_eq!(
            cues["cues"][0],
            json!({"Start":0,"End":1200,"Text":"Greetings"})
        );
        let request = json!({"op":"export","folder":dir.path(),"name":"adjusted.srt"});
        let path = app.handle(&request)?;
        assert!(fs::read_to_string(path["path"].as_str().unwrap())?.contains("00:00:01,200"));
        assert!(app.handle(&request).is_err());
        let mut draft = app.handle(&json!({"op":"draft"}))?;
        assert_eq!(draft["rows"][0]["Start"], 100);
        draft["rows"][0]["Text"] = json!("Corrected\nline");
        draft["op"] = json!("export_draft");
        draft["folder"] = json!(dir.path());
        draft["name"] = json!(r"..\outside.srt");
        assert!(app.handle(&draft).is_err());
        draft["name"] = json!("Edited.srt");
        let saved = app.handle(&draft)?;
        assert!(
            fs::read_to_string(saved["path"].as_str().unwrap())?
                .contains("00:00:01,200\nCorrected\nline")
        );
        assert!(app.handle(&draft).is_err());
        assert_eq!(fs::read_to_string(track)?, original);
        fs::write(dir.path().join("library.json"), b"invalid")?;
        assert!(app.handle(&json!({"op":"clear"})).is_err());
        assert_eq!(fs::read(dir.path().join("library.json"))?, b"invalid");
        Ok(())
    }
}

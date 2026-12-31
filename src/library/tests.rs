use super::*;
use anyhow::Result;
use std::fs;
use tempfile::Builder;

fn media(names: &[&str]) -> Inputs {
    Inputs {
        media: names
            .iter()
            .map(|n| PathBuf::from(r"F:\Cinema-fixtures").join(n))
            .collect(),
        ..Default::default()
    }
}

#[test]
fn mixed_batch_pairs_specific_names_and_stages_a_subtitle_only_drop() -> Result<()> {
    let mut library = Library::default();
    let subtitles = vec![PathBuf::from(r"F:\Cinema-fixtures\alternate.srt")];
    let report = library.import(
        Inputs {
            subtitles,
            ..Default::default()
        },
        Intake::Drop,
    )?;
    assert!(report.reload && !report.play);
    library.tracks_mut().files[0].delay = -250;
    let report = library.import(media(&["Film.mp4"]), Intake::Open)?;
    assert!(report.play);
    assert_eq!(library.tracks().active().unwrap().delay, -250);
    let mut batch = media(&["Film.mp4", "Film.2.MKV", "song.wav"]);
    batch.subtitles = vec![
        r"F:\Cinema-fixtures\film.2.fr.vtt".into(),
        r"F:\Cinema-fixtures\Film.en.srt".into(),
        r"F:\Cinema-fixtures\unknown.srt".into(),
    ];
    let report = library.import(batch, Intake::Add)?;
    assert!(!report.play);
    assert_eq!((report.added, report.linked, report.skipped), (2, 2, 1));
    assert_eq!(
        files::name(&library.tracks().active().unwrap().path),
        "Film.en.srt"
    );
    library.selected = 1;
    assert_eq!(
        files::name(&library.tracks().active().unwrap().path),
        "film.2.fr.vtt"
    );
    Ok(())
}

#[test]
fn queue_changes_keep_the_active_item_and_end_policy_is_distinct_from_next() -> Result<()> {
    let mut lib = Library::default();
    lib.import(media(&["one.mp3", "two.wav", "three.mp4"]), Intake::Open)?;
    lib.selected = 1;
    let current = lib.current().unwrap().to_owned();
    lib.reorder(0, 2);
    assert_eq!(lib.selected, 0);
    lib.reorder(0, 1);
    assert!(!lib.remove(0));
    assert_eq!(lib.current(), Some(current.as_path()));
    lib.settings.repeat = Repeat::One;
    assert_eq!(lib.next(true), Some(0));
    assert_eq!(lib.next(false), Some(1));
    lib.selected = 1;
    lib.settings.repeat = Repeat::Off;
    assert_eq!(lib.next(true), None);
    lib.settings.repeat = Repeat::All;
    assert_eq!(lib.next(true), Some(0));
    lib.shuffle();
    assert_eq!(lib.previous(), Some(1));
    assert!(lib.remove(0));
    assert!(lib.remove(0));
    assert_eq!(lib.previous(), None);
    assert_eq!(lib.next(true), None);
    Ok(())
}

#[test]
fn named_snapshots_resume_and_track_settings_survive_atomic_save() -> Result<()> {
    let state = Builder::new()
        .prefix(".cinema-library-")
        .tempfile_in(std::env::current_dir()?)?
        .into_temp_path();
    let mut lib = Library::default();
    lib.import(media(&["film.mp4", "encore.mp3"]), Intake::Open)?;
    lib.opened();
    lib.checkpoint(12_500, 80_000);
    lib.tracks_mut().attach(
        Link {
            path: r"F:\Cinema-fixtures\en.srt".into(),
            delay: 1700,
        },
        true,
    );
    lib.settings.appearance.opacity = 40;
    lib.save_playlist("Weekend")?;
    assert!(lib.save_playlist("  weekend ").is_err());
    lib.reorder(0, 1);
    lib.save(&state)?;
    let mut restored = Library::load(&state)?;
    assert_eq!(restored, lib);
    assert_eq!(restored.resume(), 12_500);
    assert_eq!(restored.playlists[0].files[0], restored.queue[1]);
    restored.checkpoint(79_000, 80_000);
    assert_eq!(restored.resume(), 0);
    restored.checkpoint(45_000, 80_000);
    restored.forget(0);
    restored.checkpoint(49_000, 80_000);
    assert_eq!(restored.resume(), 0);
    restored.opened();
    restored.checkpoint(51_000, 80_000);
    assert_eq!(restored.resume(), 51_000);
    assert_eq!(restored.tracks().active().unwrap().delay, 1700);
    fs::write(&state, b"not json")?;
    assert!(Library::load(&state).is_err());
    assert_eq!(fs::read(&state)?, b"not json");
    Ok(())
}

#[test]
fn local_inputs_and_auto_pair_use_generated_siblings_without_overwriting() -> Result<()> {
    let media = Builder::new()
        .prefix(".cinema-sidecar-")
        .suffix(".MP4")
        .tempfile_in(std::env::current_dir()?)?
        .into_temp_path();
    let srt = media.with_extension("srt");
    let text = "1\n00:00:01,250 --> 00:00:01,750\npaired\n";
    files::write_srt(&srt, text)?;
    let srt = tempfile::TempPath::try_from_path(srt)?;
    assert!(files::write_srt(&srt, "do not replace").is_err());
    assert_eq!(fs::read_to_string(&srt)?, text);
    let inputs = Inputs::collect(vec![
        media.to_path_buf(),
        media.to_path_buf(),
        r"\\server\share\file.mkv".into(),
        r"F:\Cinema-fixtures\file.txt".into(),
        "https://example.invalid/movie.mp4".into(),
        r"F:\Cinema-fixtures\file.mp4:stream.mp4".into(),
    ]);
    assert_eq!(inputs.rejected, 4);
    assert_eq!(inputs.media.len(), 1);
    let mut lib = Library::default();
    lib.import(inputs, Intake::Drop)?;
    lib.discover();
    assert_eq!(lib.tracks().active().unwrap().path, srt.to_path_buf());
    lib.tracks_mut().unlink();
    assert!(lib.tracks().manual && lib.tracks().active().is_none());
    Ok(())
}

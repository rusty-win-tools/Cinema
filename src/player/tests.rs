use super::*;
use std::io::Write;
use tempfile::{Builder, TempPath};
use windows::{
    Media::{
        Devices::{AudioDeviceRole, MediaDevice},
        Editing::{BackgroundAudioTrack, MediaClip, MediaComposition, MediaTrimmingPreference},
        MediaProperties::{MediaEncodingProfile, VideoEncodingQuality},
        Transcoding::TranscodeFailureReason,
    },
    UI::Color,
    Win32::Foundation::{ERROR_NOT_FOUND, ERROR_SERVICE_NOT_ACTIVE},
};

const MUTED: Sound = Sound {
    volume: 0.0,
    muted: true,
    rate: 1.0,
};

fn generated(extension: &str) -> Result<TempPath> {
    Ok(Builder::new()
        .prefix(".cinema-test-")
        .suffix(extension)
        .tempfile_in(std::env::current_dir()?)?
        .into_temp_path())
}

fn silence() -> Result<TempPath> {
    let path = generated(".wav")?;
    let mut file = std::fs::File::create(&path)?;
    let count = 4 * 16_000 * 2_u32;
    file.write_all(b"RIFF")?;
    file.write_all(&(count + 36).to_le_bytes())?;
    file.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x01\0")?;
    file.write_all(&16_000_u32.to_le_bytes())?;
    file.write_all(&32_000_u32.to_le_bytes())?;
    file.write_all(b"\x02\0\x10\0data")?;
    file.write_all(&count.to_le_bytes())?;
    file.write_all(&vec![0; count as usize])?;
    Ok(path)
}

fn scene(movie: &Path, audio: &Path) -> Result<()> {
    let composition = MediaComposition::new()?;
    for (red, blue) in [(255, 0), (0, 255)] {
        let color = Color {
            A: 255,
            R: red,
            G: 0,
            B: blue,
        };
        composition
            .Clips()?
            .Append(&MediaClip::CreateFromColor(color, ticks(2000))?)?;
    }
    let track = BackgroundAudioTrack::CreateFromFileAsync(&storage(audio)?)?.join()?;
    composition.BackgroundAudioTracks()?.Append(&track)?;
    let profile = MediaEncodingProfile::CreateMp4(VideoEncodingQuality::Qvga)?;
    profile.Video()?.SetWidth(320)?;
    profile.Video()?.SetHeight(180)?;
    let result = composition
        .RenderToFileWithProfileAsync(&storage(movie)?, MediaTrimmingPreference::Precise, &profile)?
        .join()?;
    ensure!(
        result == TranscodeFailureReason::None,
        "Test movie encoding failed: {result:?}"
    );
    Ok(())
}

fn seekable_audio() -> Result<(TempPath, [u32; 2])> {
    let mut path = silence()?;
    let mut video = [0, 0];
    runtime(|| {
        let unavailable = [
            ERROR_NOT_FOUND.to_hresult(),
            ERROR_SERVICE_NOT_ACTIVE.to_hresult(),
        ];
        let has_output = match MediaDevice::GetDefaultAudioRenderId(AudioDeviceRole::Default) {
            Ok(id) => !id.is_empty(),
            Err(error) if unavailable.contains(&error.code()) => false,
            Err(error) => return Err(error.into()),
        };
        if !has_output {
            // Without an audio sink, Media Foundation needs a video track to drive the clock.
            let movie = generated(".mp4")?;
            scene(&movie, &path)?;
            path = movie;
            video = [320, 180];
        }
        Ok(())
    })?;
    Ok((path, video))
}

fn wait(player: &Player, mut ready: impl FnMut(Clock, Color32) -> bool) -> Result<Clock> {
    let start = Instant::now();
    let (mut clock, mut pixel) = (Clock::default(), Color32::BLACK);
    loop {
        if let Some(event) = player.notice() {
            anyhow::bail!("Unexpected playback event {event:?} at {clock:?} with {pixel:?}");
        }
        if let Some(image) = player.frame() {
            pixel = image[(image.width() / 2, image.height() / 2)];
        }
        if let Some(update) = player.clock() {
            clock = update;
        }
        if ready(clock, pixel) {
            return Ok(clock);
        }
        ensure!(
            start.elapsed().as_secs() < 15,
            "Timed out at {clock:?} with {pixel:?}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn audio_opens_paused_and_seeks_on_its_native_clock() -> Result<()> {
    let (audio, video) = seekable_audio()?;
    let mut player = Player::default();
    player.open(&UiContext::default(), &audio, 1250, false, MUTED)?;
    let clock = wait(&player, |clock, _| clock.position.abs_diff(1250) < 100)?;
    assert!(clock.can_seek && !clock.playing);
    assert_eq!(clock.video, video);
    assert!(clock.duration.abs_diff(4000) < 100);
    player.send(Command::Seek(500));
    wait(&player, |c, _| c.position.abs_diff(500) < 100)?;
    Ok(())
}

#[test]
fn a_bad_source_reports_failure_and_does_not_poison_the_next_stream() -> Result<()> {
    let bad = generated(".mp4")?;
    std::fs::write(&bad, b"Invalid generated media")?;
    let (audio, _) = seekable_audio()?;
    let mut player = Player::default();
    let ctx = UiContext::default();
    player.open(&ctx, &bad, 0, false, MUTED)?;
    let start = Instant::now();
    loop {
        if let Some(event) = player.notice() {
            ensure!(
                matches!(event, Notice::Failed(_)),
                "Unexpected event: {event:?}"
            );
            break;
        }
        ensure!(start.elapsed().as_secs() < 25, "No native failure event");
        thread::sleep(Duration::from_millis(20));
    }
    player.open(&ctx, &audio, 0, false, MUTED)?;
    wait(&player, |c, _| !c.playing && c.duration > 3000)?;
    Ok(())
}

#[test]
fn muted_av_decodes_actual_frames_pauses_seeks_and_finishes() -> Result<()> {
    let audio = silence()?;
    let video = generated(".mp4")?;
    runtime(|| scene(&video, &audio))?;
    let mut player = Player::default();
    let ctx = UiContext::default();
    player.open(&ctx, &audio, 0, false, MUTED)?;
    player.open(&ctx, &video, 0, true, MUTED)?;
    let first = wait(&player, |clock, pixel| {
        clock.playing && clock.position > 50 && pixel.r() > 200
    })?;
    assert_eq!(first.video, [320, 180]);
    player.send(Command::Play(false));
    wait(&player, |clock, _| clock.duration > 0 && !clock.playing)?;
    player.send(Command::Seek(2600));
    wait(&player, |clock, pixel| {
        !clock.playing && clock.position.abs_diff(2600) < 150 && pixel.b() > 200
    })?;
    player.send(Command::Sound(Sound { rate: 1.5, ..MUTED }));
    player.send(Command::Play(true));
    wait(&player, |c, _| {
        c.playing && c.position > 2700 && c.rate == 1.5
    })?;
    let start = Instant::now();
    loop {
        if let Some(event) = player.notice() {
            assert!(matches!(event, Notice::Ended), "{event:?}");
            return Ok(());
        }
        ensure!(
            start.elapsed().as_secs() < 10,
            "No native end-of-media event"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

use crate::files;
use anyhow::{Context, Result, ensure};
use pulse_ui::{
    Latest,
    egui::{Color32, ColorImage, Context as UiContext},
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::{
    Foundation::{TimeSpan, TypedEventHandler},
    Graphics::{
        DirectX::DirectXPixelFormat,
        Imaging::{BitmapAlphaMode, BitmapPixelFormat},
    },
    Media::{
        Core::MediaSource,
        Playback::{
            MediaPlaybackSession, MediaPlaybackState, MediaPlayer, MediaPlayerFailedEventArgs,
        },
        VideoFrame,
    },
    Storage::{
        StorageFile,
        Streams::{Buffer, DataReader},
    },
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::HSTRING,
};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sound {
    pub volume: f64,
    pub muted: bool,
    pub rate: f64,
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            volume: 0.7,
            muted: false,
            rate: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clock {
    pub position: u64,
    pub duration: u64,
    pub video: [u32; 2],
    pub can_seek: bool,
    pub playing: bool,
    pub buffering: bool,
    pub rate: f64,
}

pub enum Command {
    Play(bool),
    Seek(u64),
    Sound(Sound),
}

#[derive(Debug)]
pub enum Notice {
    Ended,
    Failed(String),
    Warning(String),
    RateRejected(f64),
}

struct Job {
    path: PathBuf,
    ctx: UiContext,
    sound: Sound,
    at: u64,
    play: bool,
    commands: Receiver<Command>,
    events: Sender<Notice>,
    clock: Arc<Latest<Clock>>,
    frames: Arc<Latest<ColorImage>>,
    visible: Arc<AtomicBool>,
}

impl Job {
    fn notify(&self, event: Notice) {
        if self.events.send(event).is_ok() {
            self.ctx.request_repaint();
        }
    }
}

struct Stream {
    commands: Sender<Command>,
    events: Receiver<Notice>,
    clock: Arc<Latest<Clock>>,
    frames: Arc<Latest<ColorImage>>,
    visible: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct Player {
    worker: Option<(Sender<Job>, JoinHandle<()>)>,
    stream: Option<Stream>,
}

impl Player {
    pub fn open(
        &mut self,
        ctx: &UiContext,
        path: &Path,
        at: u64,
        play: bool,
        sound: Sound,
    ) -> Result<()> {
        self.close();
        if self.worker.is_none() {
            let (jobs, next) = mpsc::channel::<Job>();
            let worker = thread::Builder::new()
                .name("Cinema playback".into())
                .spawn(move || {
                    while let Ok(job) = next.recv() {
                        if let Err(error) = runtime(|| play_file(&job)) {
                            job.notify(Notice::Failed(format!("{error:#}")));
                        }
                    }
                })?;
            self.worker = Some((jobs, worker));
        }
        // Each source has its own mailboxes. Disconnecting the old sender
        // stops that player before the worker can open or play the next one.
        let (send, commands) = mpsc::channel();
        let (events, receive) = mpsc::channel();
        let clock = Latest::new(ctx);
        let frames = Latest::new(ctx);
        let visible = Arc::new(AtomicBool::new(true));
        let job = Job {
            path: path.into(),
            ctx: ctx.clone(),
            sound,
            at,
            play,
            commands,
            events,
            clock: clock.clone(),
            frames: frames.clone(),
            visible: visible.clone(),
        };
        self.worker
            .as_ref()
            .unwrap()
            .0
            .send(job)
            .map_err(|_| anyhow::anyhow!("Playback worker unavailable. Restart Cinema."))?;
        self.stream = Some(Stream {
            commands: send,
            events: receive,
            clock,
            frames,
            visible,
        });
        Ok(())
    }

    pub fn is_open(&self) -> bool {
        self.stream.is_some()
    }

    pub fn close(&mut self) {
        self.stream = None;
    }

    pub fn show_video(&self, visible: bool) {
        if let Some(stream) = &self.stream {
            stream.visible.store(visible, Ordering::Relaxed);
        }
    }

    pub fn send(&self, command: Command) {
        if let Some(stream) = &self.stream {
            let _ = stream.commands.send(command);
        }
    }

    pub fn clock(&self) -> Option<Clock> {
        self.stream.as_ref()?.clock.take()
    }

    pub fn frame(&self) -> Option<ColorImage> {
        self.stream.as_ref()?.frames.take()
    }

    pub fn notice(&self) -> Option<Notice> {
        match self.stream.as_ref()?.events.try_recv() {
            Ok(event) => Some(event),
            Err(TryRecvError::Disconnected) => Some(Notice::Failed("Playback interrupted".into())),
            Err(TryRecvError::Empty) => None,
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.close();
        if let Some((sender, worker)) = self.worker.take() {
            drop(sender);
            let _ = worker.join();
        }
    }
}

fn runtime(work: impl FnOnce() -> Result<()>) -> Result<()> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() };
        }
    }
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }?;
    let _apartment = Apartment;
    work()
}

struct Native(MediaPlayer);

impl Drop for Native {
    fn drop(&mut self) {
        let _ = self.0.Close();
    }
}

fn storage(path: &Path) -> Result<StorageFile> {
    files::local(path)?;
    StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?
        .join()
        .context("Cannot open this file. Check its location and read permissions")
}

fn ticks(ms: u64) -> TimeSpan {
    TimeSpan {
        Duration: ms.saturating_mul(10_000).min(i64::MAX as u64) as i64,
    }
}

fn ms(time: TimeSpan) -> u64 {
    time.Duration.max(0) as u64 / 10_000
}

#[derive(Default)]
struct Changes {
    play: Option<bool>,
    seek: Option<u64>,
    sound: Option<Sound>,
}

impl Changes {
    fn receive(&mut self, commands: &Receiver<Command>, wait_ms: u64) -> bool {
        let mut wait = Duration::from_millis(wait_ms);
        loop {
            match commands.recv_timeout(wait) {
                Ok(Command::Play(value)) => self.play = Some(value),
                Ok(Command::Seek(value)) => self.seek = Some(value),
                Ok(Command::Sound(value)) => self.sound = Some(value),
                Err(RecvTimeoutError::Timeout) => return true,
                Err(RecvTimeoutError::Disconnected) => return false,
            }
            wait = Duration::ZERO;
        }
    }

    fn apply(
        &mut self,
        job: &Job,
        player: &MediaPlayer,
        session: &MediaPlaybackSession,
    ) -> Result<()> {
        if let Some(sound) = self.sound.take() {
            player.SetVolume(sound.volume)?;
            player.SetIsMuted(sound.muted)?;
            let rate = session.PlaybackRate()?;
            if rate != sound.rate && session.SetPlaybackRate(sound.rate).is_err() {
                job.notify(Notice::RateRejected(rate));
            }
        }
        if let Some(at) = self.seek.take() {
            let duration = ms(session.NaturalDuration()?);
            if !session.CanSeek()? || duration == 0 {
                job.notify(Notice::Warning("Windows cannot seek in this file".into()));
            } else if let Err(e) = session.SetPosition(ticks(at.min(duration - 1))) {
                job.notify(Notice::Warning(format!("Could not seek: {e}")));
            }
        }
        if let Some(play) = self.play.take() {
            if play {
                player.Play()?;
            } else {
                player.Pause()?;
            }
        }
        Ok(())
    }
}

fn play_file(job: &Job) -> Result<()> {
    let mut changes = Changes {
        play: Some(job.play),
        seek: (job.at != 0).then_some(job.at),
        sound: Some(job.sound),
    };
    if !changes.receive(&job.commands, 0) {
        return Ok(());
    }
    let source = MediaSource::CreateFromStorageFile(&storage(&job.path)?)?;
    let native =
        Native(MediaPlayer::new().context("Install the Windows media features to play this file")?);
    let player = &native.0;
    player.SetAutoPlay(false)?;
    player.SetIsMuted(job.sound.muted)?;
    player.SetVolume(job.sound.volume)?;
    player.SetIsVideoFrameServerEnabled(true)?;
    if let Ok(manager) = player.CommandManager() {
        let _ = manager.SetIsEnabled(false);
    }
    let (events, incoming) = mpsc::channel();
    let ended = events.clone();
    player.MediaEnded(&TypedEventHandler::new(move |_, _| {
        let _ = ended.send(Notice::Ended);
        Ok(())
    }))?;
    player.MediaFailed(&TypedEventHandler::<MediaPlayer, MediaPlayerFailedEventArgs>::new(move |_, args| {
        let message = args.as_ref().and_then(|a| a.ErrorMessage().ok()).unwrap_or_default();
        let code = args.as_ref().and_then(|a| a.ExtendedErrorCode().ok()).unwrap_or_default();
        let _ = events.send(Notice::Failed(format!(
            "Windows could not play this file ({code:?}). {message} Check the format and installed codecs."
        )));
        Ok(())
    }))?;
    let pending = Arc::new(AtomicBool::new(false));
    let flag = pending.clone();
    player.VideoFrameAvailable(&TypedEventHandler::new(move |_, _| {
        flag.store(true, Ordering::Release);
        Ok(())
    }))?;
    player.SetSource(&source)?;
    let session = player.PlaybackSession()?;
    let loading = Instant::now();
    while session.PlaybackState()? != MediaPlaybackState::Paused {
        if let Ok(event) = incoming.try_recv() {
            job.notify(event);
            return Ok(());
        }
        ensure!(
            loading.elapsed() < Duration::from_secs(20),
            "Windows timed out opening this file"
        );
        if !changes.receive(&job.commands, 10) {
            return Ok(());
        }
    }
    ensure!(
        !session.IsProtected()?,
        "Protected media cannot be displayed in Cinema"
    );
    let mut screen: Option<Screen> = None;
    let mut last_clock = None;
    let mut last_copy = Instant::now();
    let mut last_tick = Instant::now();
    let mut wait_ms = 0;
    while changes.receive(&job.commands, wait_ms) {
        if let Ok(event) = incoming.try_recv() {
            job.notify(event);
            return Ok(());
        }
        changes.apply(job, player, &session)?;
        let state = session.PlaybackState()?;
        let playing = state == MediaPlaybackState::Playing;
        let video = [session.NaturalVideoWidth()?, session.NaturalVideoHeight()?];
        let clock = Clock {
            position: ms(session.Position()?),
            duration: ms(session.NaturalDuration()?),
            video,
            can_seek: session.CanSeek()?,
            playing,
            buffering: state == MediaPlaybackState::Buffering,
            rate: session.PlaybackRate()?,
        };
        let display = !video.contains(&0) && job.visible.load(Ordering::Relaxed);
        let copy = display
            && (pending.swap(false, Ordering::AcqRel)
                || playing && last_copy.elapsed() > Duration::from_millis(150));
        if copy {
            if screen.as_ref().is_none_or(|s| s.source != video) {
                screen =
                    Some(Screen::new(video).context("Cannot create the Direct3D video surface")?);
            }
            let frame = screen
                .as_mut()
                .unwrap()
                .copy(player)
                .context("Cannot display this video frame")?;
            job.frames.post(frame);
            last_copy = Instant::now();
        }
        if last_clock != Some(clock)
            && (last_clock.is_none()
                || !playing
                || copy
                || last_tick.elapsed() >= Duration::from_millis(32))
        {
            job.clock.post(clock);
            last_clock = Some(clock);
            last_tick = Instant::now();
        }
        wait_ms = if !playing {
            50
        } else if display {
            8
        } else {
            32
        };
    }
    Ok(())
}

struct Screen {
    source: [u32; 2],
    size: [usize; 2],
    gpu: VideoFrame,
    cpu: VideoFrame,
    buffer: Buffer,
    pixels: Vec<u8>,
}

impl Screen {
    fn new([w, h]: [u32; 2]) -> Result<Self> {
        // Bound CPU readback and texture upload, not Windows playback.
        let scale = (1920.0 / w.max(h) as f64)
            .min(1080.0 / w.min(h) as f64)
            .min(1.0);
        let even = |n| ((n as f64 * scale).round() as i32 & !1).max(2);
        let (width, height) = (even(w), even(h));
        let bytes = (width * height * 4) as u32;
        Ok(Self {
            source: [w, h],
            size: [width as usize, height as usize],
            gpu: VideoFrame::CreateAsDirect3D11SurfaceBacked(
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                width,
                height,
            )?,
            cpu: VideoFrame::CreateWithAlpha(
                BitmapPixelFormat::Bgra8,
                width,
                height,
                BitmapAlphaMode::Ignore,
            )?,
            buffer: Buffer::Create(bytes)?,
            pixels: vec![0; bytes as usize],
        })
    }

    fn copy(&mut self, player: &MediaPlayer) -> Result<ColorImage> {
        player.CopyFrameToVideoSurface(&self.gpu.Direct3DSurface()?)?;
        self.gpu.CopyToAsync(&self.cpu)?.join()?;
        self.cpu.SoftwareBitmap()?.CopyToBuffer(&self.buffer)?;
        DataReader::FromBuffer(&self.buffer)?.ReadBytes(&mut self.pixels)?;
        let colors = self
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| Color32::from_rgb(p[2], p[1], p[0]))
            .collect();
        Ok(ColorImage::new(self.size, colors))
    }
}

#[cfg(test)]
mod tests;

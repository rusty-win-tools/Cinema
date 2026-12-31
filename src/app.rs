mod captions;
mod collections;
mod screen;

use captions::{CaptionView, Editor};
use cinema::{
    files::{self, Inputs},
    library::{Intake, Library},
    player::{Clock, Command, Notice, Player},
    subtitles::MAX_DELAY,
};
use pulse_ui::{self as pulse, Shell, eframe, egui::*};
use rfd::FileDialog;
use screen::{Mode, Window};
use std::time::{Duration, Instant};

const NOW: usize = 0;
const QUEUE: usize = 1;
const LISTS: usize = 2;
const SUBS: usize = 3;
const HISTORY: usize = 4;
const SETTINGS: usize = 5;
const PAGES: &[(&str, &str)] = &[
    ("\u{e768}", "Now playing"),
    ("\u{e8fd}", "Play queue"),
    ("\u{e8f1}", "Playlists"),
    ("\u{e7f0}", "Subtitles"),
    ("\u{e81c}", "History"),
    ("\u{e713}", "Settings"),
];
const STORAGE: &str = "library.json";

#[derive(PartialEq)]
enum Phase {
    Idle,
    Loading,
    Ready,
    Ended,
    Failed(String),
}

enum Dialog {
    Name {
        rename: Option<usize>,
        text: String,
        error: String,
    },
    Delete(usize),
    Update(usize),
    ClearQueue,
    ClearHistory,
    Appearance,
    Edit(Editor),
}

pub struct Cinema {
    shell: Shell,
    picker: FileDialog,
    page: usize,
    library: Library,
    player: Player,
    clock: Clock,
    phase: Phase,
    playing: bool,
    scrub: Option<u64>,
    frame: Option<TextureHandle>,
    captions: CaptionView,
    window: Window,
    dialog: Option<Dialog>,
    query: String,
    last_drop: Option<u64>,
    last_checkpoint: Instant,
    dirty: Option<Instant>,
    read_only: bool,
    save_error: Option<String>,
}

impl Cinema {
    pub fn new(cc: &eframe::CreationContext<'_>, mut shell: Shell) -> Self {
        let (library, save_error) = match Library::load(&shell.dir.join(STORAGE)) {
            Ok(data) => (data, None),
            Err(error) => {
                let message = format!(
                    "Could not read {STORAGE}: {error}. Changes will not be saved. Move the file aside and restart Cinema."
                );
                shell.notice(&message);
                (Library::default(), Some(message))
            }
        };
        let mut app = Self {
            shell,
            picker: FileDialog::new().set_parent(cc),
            page: NOW,
            library,
            player: Player::default(),
            clock: Clock::default(),
            phase: Phase::Idle,
            playing: false,
            scrub: None,
            frame: None,
            captions: CaptionView::default(),
            window: Window::default(),
            dialog: None,
            query: String::new(),
            last_drop: None,
            last_checkpoint: Instant::now(),
            dirty: None,
            read_only: save_error.is_some(),
            save_error,
        };
        app.reset(&cc.egui_ctx);
        app
    }

    fn changed(&mut self) {
        if !self.read_only {
            self.dirty = Some(Instant::now());
        }
    }

    fn flush(&mut self) {
        if self.dirty.take().is_none() {
            return;
        }
        self.save_error = self
            .library
            .save(&self.shell.dir.join(STORAGE))
            .err()
            .map(|e| {
                let message = format!("Could not save the library: {e:#}");
                self.shell.notice(&message);
                message
            });
    }

    fn checkpoint(&mut self) {
        if self.phase == Phase::Ready {
            self.library
                .checkpoint(self.clock.position, self.clock.duration);
            self.last_checkpoint = Instant::now();
            self.changed();
        }
    }

    fn reset(&mut self, ctx: &Context) {
        self.player.close();
        self.frame = None;
        self.scrub = None;
        self.playing = false;
        self.phase = Phase::Idle;
        let current = self.library.current();
        let title = current.map_or_else(
            || "Rusty Cinema".into(),
            |path| format!("{}  —  Rusty Cinema", files::name(path)),
        );
        ctx.send_viewport_cmd(ViewportCommand::Title(title));
        let duration = current
            .and_then(|p| self.library.record(p))
            .map_or(0, |r| r.duration);
        self.clock = Clock {
            position: self.library.resume(),
            duration,
            can_seek: duration > 0,
            ..Clock::default()
        };
    }

    fn load_selected(&mut self, ctx: &Context, at: Option<u64>, play: bool) {
        self.reset(ctx);
        if self.library.settings.auto_pair && !self.library.tracks().manual {
            self.library.discover();
        }
        self.reload_captions(ctx);
        self.changed();
        let Some(path) = self.library.current() else {
            return;
        };
        let position = at.unwrap_or(self.clock.position);
        self.clock.position = position;
        let sound = self.library.settings.sound;
        match self.player.open(ctx, path, position, play, sound) {
            Ok(()) => {
                self.phase = Phase::Loading;
                self.playing = play;
            }
            Err(e) => self.fail(format!("{e:#}")),
        }
    }

    fn select(&mut self, ctx: &Context, index: usize) {
        self.checkpoint();
        self.library.selected = index;
        self.load_selected(ctx, None, true);
    }

    fn step(&mut self, ctx: &Context, forward: bool) {
        let next = if forward {
            self.library.next(false)
        } else {
            self.library.previous()
        };
        if let Some(index) = next {
            self.select(ctx, index);
        }
    }

    fn fail(&mut self, message: String) {
        self.checkpoint();
        self.player.close();
        self.playing = false;
        self.frame = None;
        if self.page != NOW {
            self.shell.notice(&message);
        }
        self.phase = Phase::Failed(message);
    }

    fn stop(&mut self, ctx: &Context) {
        self.library.checkpoint(0, self.clock.duration);
        self.reset(ctx);
        self.changed();
    }

    fn toggle(&mut self, ctx: &Context) {
        if self.player.is_open() {
            self.playing = !self.playing;
            self.player.send(Command::Play(self.playing));
            if !self.playing {
                self.checkpoint();
            }
        } else if self.library.current().is_some() {
            self.load_selected(ctx, None, true);
        } else {
            self.pick(ctx, Intake::Open);
        }
    }

    fn seek(&mut self, ctx: &Context, target: u64) {
        if self.library.current().is_none() {
            return;
        }
        if !self.player.is_open() {
            self.load_selected(ctx, Some(target), false);
        } else if self.clock.can_seek || self.phase == Phase::Loading {
            let at = if self.clock.duration == 0 {
                target
            } else {
                target.min(self.clock.duration - 1)
            };
            self.clock.position = at;
            self.player.send(Command::Seek(at));
        } else {
            self.shell.notice("Seeking is unavailable for this file");
        }
    }

    fn skip(&mut self, ctx: &Context, forward: bool) {
        let amount = self.library.settings.skip_seconds * 1000;
        let at = self.clock.position;
        self.seek(
            ctx,
            if forward {
                at.saturating_add(amount)
            } else {
                at.saturating_sub(amount)
            },
        );
    }

    fn poll(&mut self, ctx: &Context) {
        self.captions.poll(&mut self.shell);
        if let Some(clock) = self.player.clock() {
            let first = self.phase == Phase::Loading;
            if first {
                self.phase = Phase::Ready;
                self.library.opened();
                self.changed();
            }
            let paused = !clock.playing && self.clock != clock;
            self.clock = clock;
            if first || paused || self.last_checkpoint.elapsed().as_secs() >= 5 {
                self.checkpoint();
            }
        }
        if let Some(frame) = self.player.frame() {
            if let Some(texture) = self.frame.as_mut() {
                texture.set(frame, TextureOptions::LINEAR);
            } else {
                self.frame = Some(ctx.load_texture("Cinema frame", frame, TextureOptions::LINEAR));
            }
        }
        while let Some(event) = self.player.notice() {
            match event {
                Notice::Ended => {
                    self.player.close();
                    self.playing = false;
                    self.phase = Phase::Ended;
                    self.clock.position = self.clock.duration;
                    self.library.checkpoint(0, self.clock.duration);
                    self.changed();
                    if let Some(next) = self.library.next(true) {
                        self.library.selected = next;
                        self.load_selected(ctx, Some(0), true);
                    }
                }
                Notice::Failed(message) => self.fail(message),
                Notice::Warning(message) => self.shell.notice(message),
                Notice::RateRejected(rate) => {
                    self.library.settings.sound.rate = rate.clamp(0.5, 2.0);
                    self.shell
                        .notice("Windows did not accept this playback speed");
                }
            }
        }
    }

    fn pick(&mut self, ctx: &Context, mode: Intake) {
        let picker = match mode {
            Intake::Subtitles => self
                .picker
                .clone()
                .set_title("Attach subtitle tracks")
                .add_filter("SRT and WebVTT", files::CAPTIONS),
            _ => self
                .picker
                .clone()
                .set_title(if mode == Intake::Add {
                    "Add files to queue"
                } else {
                    "Open media and subtitles"
                })
                .add_filter(
                    "Media and subtitles",
                    &[files::MEDIA, files::CAPTIONS].concat(),
                )
                .add_filter("Audio and video", files::MEDIA)
                .add_filter("SRT and WebVTT", files::CAPTIONS),
        };
        if self.playing {
            self.player.send(Command::Play(false));
        }
        if let Some(paths) = picker.pick_files() {
            self.receive(ctx, Inputs::collect(paths), mode);
        }
        if self.playing {
            self.player.send(Command::Play(true));
        }
    }

    fn receive(&mut self, ctx: &Context, inputs: Inputs, mode: Intake) {
        self.checkpoint();
        let report = match self.library.import(inputs, mode) {
            Ok(report) => report,
            Err(error) => {
                self.shell.notice(error.to_string());
                return;
            }
        };
        if report.added > 0 {
            self.query.clear();
        }
        if report.play {
            self.load_selected(ctx, None, true);
            if mode == Intake::Open {
                self.page = NOW;
            }
        } else if report.reload {
            self.reload_captions(ctx);
            if self.library.current().is_none() {
                self.page = SUBS;
            }
        }
        self.changed();
        if report.skipped > 0 {
            self.shell.notice(format!(
                "{} skipped: check local formats, subtitle names and the track limit. {} media added, {} tracks linked.",
                report.skipped, report.added, report.linked
            ));
        } else if !report.play {
            self.shell.notice(format!(
                "{} media added  ·  {} subtitle tracks linked",
                report.added, report.linked
            ));
        }
    }

    fn offset(&mut self, delta: i64) {
        let tracks = self.library.tracks_mut();
        if let Some(track) = tracks.files.get_mut(tracks.selected) {
            track.delay = (track.delay + delta).clamp(-MAX_DELAY, MAX_DELAY);
            self.shell
                .notice(format!("Subtitle delay: {:+} ms", track.delay));
            self.changed();
        }
    }

    fn toggle_captions(&mut self, ctx: &Context) {
        if self.library.tracks().active().is_none() {
            self.pick(ctx, Intake::Subtitles);
        } else {
            self.library.settings.captions = !self.library.settings.captions;
        }
    }

    fn volume(&mut self, change: f64) {
        let sound = &mut self.library.settings.sound;
        sound.volume = (sound.volume + change).clamp(0.0, 1.0);
        sound.muted = false;
    }

    fn shortcuts(&mut self, ctx: &Context) {
        if self.dialog.is_some()
            || ctx.memory(|m| m.top_modal_layer().is_some())
            || Popup::is_any_open(ctx)
        {
            return;
        }
        let key = |modifiers, key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        if self.window.mode != Mode::Normal && key(Modifiers::NONE, Key::Escape) {
            self.window.switch(ctx, Mode::Normal);
            return;
        }
        if ctx.wants_keyboard_input() {
            return;
        }
        let plain = |code| key(Modifiers::NONE, code);
        if key(Modifiers::CTRL | Modifiers::SHIFT, Key::O) {
            self.pick(ctx, Intake::Add);
        } else if key(Modifiers::CTRL, Key::O) {
            self.pick(ctx, Intake::Open);
        } else if key(Modifiers::CTRL, Key::L) {
            self.pick(ctx, Intake::Subtitles);
        } else if plain(Key::Space) {
            self.toggle(ctx);
        } else if key(Modifiers::CTRL, Key::ArrowRight) {
            self.step(ctx, true);
        } else if key(Modifiers::CTRL, Key::ArrowLeft) {
            self.step(ctx, false);
        } else if plain(Key::ArrowRight) {
            self.skip(ctx, true);
        } else if plain(Key::ArrowLeft) {
            self.skip(ctx, false);
        } else if plain(Key::Home) {
            self.seek(ctx, 0);
        } else if plain(Key::ArrowUp) {
            self.volume(0.05);
        } else if plain(Key::ArrowDown) {
            self.volume(-0.05);
        } else if plain(Key::M) {
            self.library.settings.sound.muted = !self.library.settings.sound.muted;
        } else if plain(Key::C) {
            self.toggle_captions(ctx);
        } else if plain(Key::OpenBracket) {
            self.offset(-100);
        } else if plain(Key::CloseBracket) {
            self.offset(100);
        } else if plain(Key::F11) || plain(Key::F) {
            self.window.toggle(ctx, Mode::Full);
        } else if plain(Key::P) {
            self.window.toggle(ctx, Mode::Compact);
        }
    }
}

impl eframe::App for Cinema {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let before = self.library.settings;
        self.poll(ctx);
        self.shortcuts(ctx);
        let normal = self.window.mode == Mode::Normal;
        if normal {
            self.shell
                .nav(ctx, &mut self.page, PAGES, "Ctrl+O  Open files");
        }
        let dropped = pulse_ui::dropped(ctx);
        let number = ctx.cumulative_frame_nr();
        if !dropped.is_empty() && self.last_drop != Some(number) {
            self.last_drop = Some(number);
            if self.dialog.is_none() {
                self.receive(ctx, Inputs::collect(dropped), Intake::Drop);
            } else {
                self.shell
                    .notice("Close the dialog, then drop your files again.");
            }
        }
        let t = self.shell.t;
        if normal {
            self.transport_panel(ctx);
            pulse::body(t).show(ctx, |ui| match self.page {
                QUEUE => self.queue(ui),
                LISTS => self.playlists(ui),
                SUBS => self.subtitles(ui),
                HISTORY => self.history(ui),
                SETTINGS => self.settings(ui),
                _ => self.now_playing(ui),
            });
            self.dialog(ctx);
        } else {
            self.immersive(ctx);
        }
        self.player.show_video(
            (self.page == NOW || self.window.mode != Mode::Normal)
                && !ctx.input(|i| i.viewport().minimized == Some(true)),
        );
        if before.sound != self.library.settings.sound {
            self.player
                .send(Command::Sound(self.library.settings.sound));
        }
        if before != self.library.settings {
            self.changed();
        }
        if self.phase == Phase::Idle {
            self.clock.position = self.library.resume();
        }
        if let Some(since) = self.dirty {
            let remaining = Duration::from_millis(450).saturating_sub(since.elapsed());
            if remaining.is_zero() {
                self.flush();
            } else {
                ctx.request_repaint_after(remaining);
            }
        }
        self.shell.finish(ctx);
    }
}

impl Drop for Cinema {
    fn drop(&mut self) {
        self.checkpoint();
        self.flush();
    }
}

fn time(ms: u64) -> String {
    let seconds = ms / 1000;
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

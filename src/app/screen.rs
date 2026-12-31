use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Normal,
    Full,
    Compact,
}

pub(super) struct Window {
    pub mode: Mode,
    position: Option<Pos2>,
    size: Vec2,
    maximized: bool,
    activity: Instant,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            mode: Mode::Normal,
            position: None,
            size: vec2(1100., 730.),
            maximized: false,
            activity: Instant::now(),
        }
    }
}

impl Window {
    pub fn toggle(&mut self, ctx: &Context, target: Mode) {
        self.switch(
            ctx,
            if self.mode == target {
                Mode::Normal
            } else {
                target
            },
        );
    }

    pub fn switch(&mut self, ctx: &Context, target: Mode) {
        use ViewportCommand as Cmd;
        let send = |cmd| ctx.send_viewport_cmd(cmd);
        let minimum = vec2(820., 540.);
        match self.mode {
            Mode::Normal => ctx.input(|i| {
                let viewport = i.viewport();
                self.maximized = viewport.maximized == Some(true);
                self.position = viewport.outer_rect.map(|r| r.min);
                if let Some(rect) = viewport.inner_rect
                    && !self.maximized
                {
                    self.size = rect.size().max(minimum);
                }
            }),
            Mode::Full => send(Cmd::Fullscreen(false)),
            Mode::Compact => {
                send(Cmd::WindowLevel(WindowLevel::Normal));
                send(Cmd::Maximized(false));
                send(Cmd::MinInnerSize(minimum));
                send(Cmd::InnerSize(self.size));
                if let Some(position) = self.position {
                    send(Cmd::OuterPosition(position));
                }
                if self.maximized {
                    send(Cmd::Maximized(true));
                }
            }
        }
        match target {
            Mode::Normal => {}
            Mode::Full => send(Cmd::Fullscreen(true)),
            Mode::Compact => {
                send(Cmd::Maximized(false));
                send(Cmd::MinInnerSize(vec2(320., 180.)));
                send(Cmd::InnerSize(vec2(448., 252.)));
                send(Cmd::WindowLevel(WindowLevel::AlwaysOnTop));
            }
        }
        self.mode = target;
        self.activity = Instant::now();
        ctx.request_repaint();
    }

    fn show_controls(&mut self, ctx: &Context, playing: bool) -> bool {
        if !playing
            || ctx.is_using_pointer()
            || Popup::is_any_open(ctx)
            || ctx.input(|i| {
                i.pointer.delta() != Vec2::ZERO
                    || i.pointer.any_pressed()
                    || i.events
                        .iter()
                        .any(|e| matches!(e, Event::Key { pressed: true, .. }))
            })
        {
            self.activity = Instant::now();
        }
        let time = Duration::from_millis(2600).saturating_sub(self.activity.elapsed());
        if time.is_zero() {
            false
        } else {
            ctx.request_repaint_after(time);
            true
        }
    }
}

impl Cinema {
    pub(super) fn now_playing(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        pulse::header(ui, "Now playing", |ui| {
            if pulse::primary(ui, t, "Open files")
                .on_hover_text("Replace queue and play  ·  Ctrl+O")
                .clicked()
            {
                self.pick(ui.ctx(), Intake::Open);
            }
            if ui
                .button(format!("Queue  ·  {}", self.library.queue.len()))
                .clicked()
            {
                self.page = QUEUE;
            }
        });
        self.stage(ui, 0.);
    }

    pub(super) fn immersive(&mut self, ctx: &Context) {
        let compact = self.window.mode == Mode::Compact || ctx.content_rect().width() < 670.;
        let controls = self.window.show_controls(ctx, self.playing);
        let t = self.shell.t;
        let bottom = if !controls {
            0.
        } else if compact {
            88.
        } else {
            122.
        };
        CentralPanel::default()
            .frame(Frame::NONE.fill(Color32::BLACK))
            .show(ctx, |ui| {
                self.stage(ui, bottom);
            });
        if controls {
            let width = (ctx.content_rect().width() - 32.).clamp(250., 900.);
            Area::new("overlay controls".into())
                .anchor(Align2::CENTER_BOTTOM, [0., -8.])
                .show(ctx, |ui| {
                    Frame::NONE
                        .fill(t.panel)
                        .inner_margin(8)
                        .corner_radius(pulse::CARD)
                        .show(ui, |ui| {
                            ui.set_width(width);
                            self.transport(ui, compact);
                        });
                });
        } else if self.window.mode == Mode::Full {
            ctx.set_cursor_icon(CursorIcon::None);
        }
    }

    fn stage(&mut self, ui: &mut Ui, bottom: f32) {
        let t = self.shell.t;
        let normal = self.window.mode == Mode::Normal;
        let (rect, response) =
            ui.allocate_exact_size(ui.available_size().max(Vec2::splat(1.)), Sense::click());
        let paint = ui.painter().with_clip_rect(rect);
        let video = self.frame.as_ref();
        let dark = !normal || video.is_some();
        let ink = if dark { Color32::WHITE } else { t.ink };
        let subtle = if dark { Color32::LIGHT_GRAY } else { t.sub };
        let radius = if normal { pulse::CARD } else { 0 };
        paint.rect_filled(rect, radius, if dark { Color32::BLACK } else { t.panel });
        let mut safe = rect;
        safe.max.y -= bottom.min(rect.height() * 0.55);
        if let Some(frame) = video {
            let native = frame.size_vec2();
            let scale = (rect.width() / native.x).min(rect.height() / native.y);
            let target = Rect::from_center_size(rect.center(), native * scale);
            paint.image(
                frame.id(),
                target,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
        } else {
            let current = self.library.current();
            let file = current.map(files::name).unwrap_or("Open a video or song");
            let (icon, title, hint) = match &self.phase {
                Phase::Failed(error) => ("\u{e7ba}", "Cannot play this file", error.as_str()),
                Phase::Loading => ("\u{e768}", file, "Opening in Windows MediaPlayer…"),
                Phase::Idle if current.is_none() => (
                    "\u{e8b2}",
                    file,
                    "Drop media and subtitle files here, or click to browse.",
                ),
                Phase::Idle => ("\u{e768}", file, "Click to play  ·  Space"),
                Phase::Ended => ("\u{e768}", file, "Playback finished  ·  Click to replay"),
                Phase::Ready if self.clock.video.contains(&0) => ("\u{e8d6}", file, "Audio"),
                Phase::Ready => ("\u{e714}", file, "Waiting for a video frame"),
            };
            let small = safe.height() < 190. || safe.width() < 470.;
            let center = safe.center();
            let half = if small { 15. } else { 36. };
            let at = center - vec2(0., half);
            if safe.height() > 125. {
                paint.circle_filled(
                    at,
                    half,
                    if dark {
                        t.accent.gamma_multiply(0.24)
                    } else {
                        t.hover
                    },
                );
                paint.text(
                    at,
                    Align2::CENTER_CENTER,
                    icon,
                    pulse::symbol(half),
                    t.accent,
                );
            }
            let width = (safe.width() - 36.).max(1.);
            let row = Rect::from_center_size(
                center + vec2(0., if small { 10. } else { 28. }),
                vec2(width, 36.),
            );
            pulse::text(
                ui,
                row,
                title,
                pulse::bold(if small { 16. } else { 23. }),
                ink,
                Align::Center,
            );
            let mut job = text::LayoutJob::simple(
                hint.to_owned(),
                FontId::proportional(14.),
                subtle,
                width.min(590.),
            );
            job.halign = Align::Center;
            job.wrap.max_rows = if small { 1 } else { 3 };
            let galley = paint.layout_job(job);
            paint.galley(pos2(center.x, row.bottom() + 2.), galley, subtle);
        }
        if normal {
            paint.rect_stroke(rect, radius, Stroke::new(1_f32, t.line), StrokeKind::Inside);
        }
        if self.phase == Phase::Ready && self.library.settings.captions {
            self.draw_captions(ui, safe);
        }
        if response.double_clicked() && self.player.is_open() {
            self.window.toggle(ui.ctx(), Mode::Full);
        } else if !self.player.is_open() && response.clicked() {
            self.toggle(ui.ctx());
        }
        if let Phase::Failed(message) = &self.phase {
            response.on_hover_text(format!("{message}\nClick to retry, or open another file."));
        } else if !self.player.is_open() {
            response.on_hover_cursor(CursorIcon::PointingHand);
        }
    }

    pub(super) fn transport_panel(&mut self, ctx: &Context) {
        TopBottomPanel::bottom("playback")
            .resizable(false)
            .show_separator_line(false)
            .frame(
                Frame::NONE
                    .fill(self.shell.t.panel)
                    .inner_margin(Margin::symmetric(20, 12)),
            )
            .show(ctx, |ui| self.transport(ui, false));
    }

    fn transport(&mut self, ui: &mut Ui, compact: bool) {
        let t = self.shell.t;
        ui.spacing_mut().item_spacing = vec2(5., 4.);
        ui.spacing_mut().button_padding.x = 5.;
        if !compact {
            let current = self.library.current();
            let title = current.map(files::name).unwrap_or("Nothing queued");
            let state = match &self.phase {
                Phase::Idle if current.is_none() => "Ready".to_owned(),
                Phase::Idle if self.clock.position > 0 => {
                    format!("Resume at {}", time(self.clock.position))
                }
                Phase::Idle => "Stopped".to_owned(),
                Phase::Loading => "Opening…".to_owned(),
                Phase::Ended => "Finished".to_owned(),
                Phase::Failed(_) => "Playback failed".to_owned(),
                Phase::Ready => {
                    let status = if self.clock.buffering {
                        "Buffering"
                    } else if self.playing {
                        "Playing"
                    } else {
                        "Paused"
                    };
                    let [w, h] = self.clock.video;
                    if w > 0 && h > 0 {
                        format!("{status}   ·   {w} × {h}")
                    } else {
                        format!("{status}   ·   Audio")
                    }
                }
            };
            let (rect, info) =
                ui.allocate_exact_size(vec2(ui.available_width(), 21.), Sense::hover());
            let (left, right) = rect.split_left_right_at_x(rect.right() - 212.);
            pulse::text(ui, left, title, pulse::bold(pulse::BODY), t.ink, Align::Min);
            pulse::text(
                ui,
                right,
                &state,
                FontId::proportional(pulse::CAPTION),
                t.sub,
                Align::Max,
            );
            if let Some(current) = current {
                info.on_hover_text(current.display().to_string());
            }
        }
        self.timeline(ui);
        self.buttons(ui, compact);
    }

    fn timeline(&mut self, ui: &mut Ui) {
        let duration = self.clock.duration;
        let mut at = self.scrub.unwrap_or(self.clock.position).min(duration);
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 22.;
            let label_width = if duration >= 3_600_000 { 74. } else { 47. };
            ui.horizontal(|ui| {
                ui.add_sized(
                    [label_width, 22.],
                    Label::new(RichText::new(time(at)).monospace().size(13.)),
                );
                ui.spacing_mut().slider_width = (ui.available_width() - label_width - 5.).max(40.);
                let response = ui.add_enabled(
                    self.clock.can_seek && duration > 0,
                    Slider::new(&mut at, 0..=duration.max(1))
                        .show_value(false)
                        .trailing_fill(true),
                );
                if response.dragged() {
                    self.scrub = Some(at);
                } else if response.drag_stopped() || response.changed() {
                    self.scrub = None;
                    self.seek(ui.ctx(), at);
                }
                if response.hovered()
                    && let Some(pos) = response.hover_pos()
                {
                    let fraction =
                        ((pos.x - response.rect.left()) / response.rect.width()).clamp(0., 1.);
                    response.on_hover_text_at_pointer(time((fraction * duration as f32) as u64));
                }
                ui.add_sized(
                    [label_width, 22.],
                    Label::new(RichText::new(time(duration)).monospace().size(13.)),
                );
            });
        });
    }

    fn buttons(&mut self, ui: &mut Ui, compact: bool) {
        let t = self.shell.t;
        let skip = self.library.settings.skip_seconds;
        let media = self.library.current().is_some();
        ui.horizontal(|ui| {
            if icon(
                ui,
                "\u{e892}",
                "Previous  ·  Ctrl+Left",
                self.library.previous().is_some(),
            ) {
                self.step(ui.ctx(), false);
            }
            if !compact
                && ui
                    .add_enabled(media, Button::new(format!("−{skip}s")))
                    .on_hover_text("Skip back  ·  Left")
                    .clicked()
            {
                self.skip(ui.ctx(), false);
            }
            let (symbol, label) = if self.playing {
                ("\u{e769}", "Pause")
            } else {
                ("\u{e768}", "Play")
            };
            if ui
                .add_sized(
                    [42., 36.],
                    Button::new(
                        RichText::new(symbol)
                            .font(pulse::symbol(18.))
                            .color(t.contrast),
                    )
                    .fill(t.accent)
                    .stroke(Stroke::NONE),
                )
                .on_hover_text(format!("{label}  ·  Space"))
                .clicked()
            {
                self.toggle(ui.ctx());
            }
            if !compact
                && ui
                    .add_enabled(media, Button::new(format!("+{skip}s")))
                    .on_hover_text("Skip forward  ·  Right")
                    .clicked()
            {
                self.skip(ui.ctx(), true);
            }
            if icon(
                ui,
                "\u{e893}",
                "Next  ·  Ctrl+Right",
                self.library.next(false).is_some(),
            ) {
                self.step(ui.ctx(), true);
            }
            if !compact && icon(ui, "\u{e71a}", "Stop and rewind", media) {
                self.stop(ui.ctx());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if compact {
                    if icon(ui, "\u{e923}", "Restore window  ·  Esc", true) {
                        self.window.switch(ui.ctx(), Mode::Normal);
                    }
                } else {
                    let exit = self.window.mode == Mode::Full;
                    if icon(
                        ui,
                        if exit { "\u{e73f}" } else { "\u{e740}" },
                        "Toggle fullscreen  ·  F11",
                        true,
                    ) {
                        self.window.toggle(ui.ctx(), Mode::Full);
                    }
                    if ui
                        .button("PiP")
                        .on_hover_text("Picture-in-picture  ·  P")
                        .clicked()
                    {
                        self.window.toggle(ui.ctx(), Mode::Compact);
                    }
                }
                let has_subs = self.library.tracks().active().is_some();
                let cc = Button::new("CC").selected(has_subs && self.library.settings.captions);
                if ui
                    .add_sized([36., 36.], cc)
                    .on_hover_text("Show, hide or add subtitles  ·  C")
                    .clicked()
                {
                    self.toggle_captions(ui.ctx());
                }
                let sound = &mut self.library.settings.sound;
                if !compact {
                    ComboBox::from_id_salt("playback rate")
                        .width(78.)
                        .selected_text(format!("{}×", sound.rate))
                        .show_ui(ui, |ui| {
                            for rate in [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0] {
                                ui.selectable_value(&mut sound.rate, rate, format!("{rate}×"));
                            }
                        })
                        .response
                        .on_hover_text("Playback speed");
                    ui.spacing_mut().slider_width = 100.;
                    let percent = (sound.volume * 100.).round();
                    if ui
                        .add(
                            Slider::new(&mut sound.volume, 0.0..=1.0)
                                .show_value(false)
                                .trailing_fill(true),
                        )
                        .on_hover_text(format!("Volume  ·  {percent}%"))
                        .changed()
                    {
                        sound.muted = false;
                    }
                }
                if icon(
                    ui,
                    if sound.muted { "\u{e74f}" } else { "\u{e767}" },
                    "Mute or unmute  ·  M",
                    true,
                ) {
                    sound.muted = !sound.muted;
                }
            });
        });
    }
}

pub(super) fn icon(ui: &mut Ui, glyph: &str, label: &str, enabled: bool) -> bool {
    ui.add_enabled_ui(enabled, |ui| {
        pulse::glyph_button(ui, glyph, label).clicked()
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use ViewportCommand as Cmd;

    #[test]
    fn compact_mode_restores_geometry_and_releases_topmost_before_fullscreen() {
        let ctx = Context::default();
        let mut window = Window::default();
        let size = vec2(1200., 680.);
        let origin = pos2(123., 87.);
        let mut input = RawInput::default();
        let viewport = input.viewports.get_mut(&ViewportId::ROOT).unwrap();
        viewport.inner_rect = Some(Rect::from_min_size(origin + vec2(0., 30.), size));
        viewport.outer_rect = Some(Rect::from_min_size(origin, size + vec2(0., 30.)));
        let mut switch = |input, target| {
            let output = ctx.run(input, |ctx| window.toggle(ctx, target));
            output.viewport_output[&ViewportId::ROOT].commands.clone()
        };
        let compact = switch(input, Mode::Compact);
        assert!(compact.contains(&Cmd::WindowLevel(WindowLevel::AlwaysOnTop)));
        assert!(
            compact
                .iter()
                .any(|cmd| matches!(cmd, Cmd::InnerSize(s) if s.x < size.x && s.y < size.y))
        );
        let full = switch(RawInput::default(), Mode::Full);
        assert!(full.contains(&Cmd::InnerSize(size)));
        assert!(full.contains(&Cmd::OuterPosition(origin)));
        let level = full
            .iter()
            .position(|cmd| *cmd == Cmd::WindowLevel(WindowLevel::Normal))
            .unwrap();
        let enter = full
            .iter()
            .position(|cmd| *cmd == Cmd::Fullscreen(true))
            .unwrap();
        assert!(level < enter);
        assert!(switch(RawInput::default(), Mode::Full).contains(&Cmd::Fullscreen(false)));
    }
}

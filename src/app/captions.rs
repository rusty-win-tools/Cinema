use super::*;
use anyhow::Result;
use cinema::{
    library::{Appearance, Link, MAX_TRACKS},
    subtitles::{Cue, MAX_MS, MAX_TEXT, Subtitles, timestamp},
};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

#[derive(Default)]
pub(super) struct CaptionView {
    path: Option<PathBuf>,
    job: Option<Receiver<Result<Subtitles>>>,
    track: Subtitles,
    error: Option<String>,
    query: String,
    matches: Vec<usize>,
}

impl CaptionView {
    pub fn poll(&mut self, shell: &mut Shell) {
        let Some(job) = &self.job else { return };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("Subtitle reader stopped")),
        };
        self.job = None;
        match result {
            Ok(track) => {
                self.matches = (0..track.cues.len()).collect();
                self.track = track;
            }
            Err(e) => {
                let message = format!("Cannot read subtitles: {e:#}");
                shell.notice(&message);
                self.error = Some(message);
            }
        }
    }
}

pub(super) struct Editor {
    cues: Vec<Cue>,
    number: usize,
    delay: i64,
    error: String,
}

impl Cinema {
    pub(super) fn reload_captions(&mut self, ctx: &Context) {
        self.captions = CaptionView::default();
        let Some(track) = self.library.tracks().active() else {
            return;
        };
        let path = track.path.clone();
        self.captions.path = Some(path.clone());
        let (send, receive) = mpsc::channel();
        let ctx = ctx.clone();
        match thread::Builder::new()
            .name("Cinema subtitles".into())
            .spawn(move || {
                if send.send(Subtitles::load(&path)).is_ok() {
                    ctx.request_repaint();
                }
            }) {
            Ok(_) => self.captions.job = Some(receive),
            Err(e) => self.captions.error = Some(e.to_string()),
        }
    }

    pub(super) fn draw_captions(&self, ui: &Ui, rect: Rect) {
        let Some(track) = self.library.tracks().active() else {
            return;
        };
        let subs = &self.captions.track;
        let active = subs.active(self.clock.position, track.delay);
        if active.is_empty() {
            return;
        }
        let text = active
            .iter()
            .map(|&index| subs.cues[index].text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        paint_text(ui, rect, &text, self.library.settings.appearance);
    }

    pub(super) fn subtitles(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        pulse::header(ui, "Subtitles", |ui| {
            if pulse::primary(ui, t, "Add tracks")
                .on_hover_text("Attach SRT or WebVTT files  ·  Ctrl+L")
                .clicked()
            {
                self.pick(ui.ctx(), Intake::Subtitles);
            }
            if ui.button("Appearance").clicked() {
                self.dialog = Some(Dialog::Appearance);
            }
        });
        if self.captions.path.as_ref() != self.library.tracks().active().map(|link| &link.path) {
            self.reload_captions(ui.ctx());
        }
        let has_media = self.library.current().is_some();
        pulse::panel(ui, t, |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.library.settings.captions, "Show");
                let tracks = self.library.tracks();
                let mut selected = tracks.selected;
                let label = tracks
                    .active()
                    .map_or("No track", |track| files::name(&track.path));
                let width = (ui.available_width() - 197.).max(108.);
                ComboBox::from_id_salt("track")
                    .width(width)
                    .truncate()
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        ui.set_max_width(width);
                        for (index, link) in tracks.files.iter().enumerate() {
                            ui.selectable_value(&mut selected, index, files::name(&link.path))
                                .on_hover_text(link.path.display().to_string());
                        }
                    });
                if selected != tracks.selected {
                    self.library.tracks_mut().selected = selected;
                    self.library.settings.captions = true;
                    self.reload_captions(ui.ctx());
                    self.changed();
                }
                let attached = self.library.tracks().active().is_some();
                ui.spacing_mut().button_padding.x = 6.;
                if screen::icon(ui, "\u{e72c}", "Reload from disk", attached) {
                    self.reload_captions(ui.ctx());
                }
                if screen::icon(
                    ui,
                    "\u{e711}",
                    "Unlink track; keep the source file",
                    attached,
                ) {
                    self.library.tracks_mut().unlink();
                    self.reload_captions(ui.ctx());
                    self.changed();
                }
                if ui
                    .add_enabled(has_media, Button::new("Find nearby"))
                    .on_hover_text(
                        "Scan for matching SRT and WebVTT files and allow automatic pairing again",
                    )
                    .clicked()
                {
                    self.library.discover();
                    self.reload_captions(ui.ctx());
                    self.changed();
                }
            });
            if !has_media {
                ui.label(pulse::small(t, "Open a media file to pair these tracks. Standalone tracks last until you close Cinema."));
            }
            let tracks = self.library.tracks_mut();
            if let Some(link) = tracks.files.get_mut(tracks.selected) {
                let before = link.delay;
                ui.horizontal_wrapped(|ui| {
                    ui.label("Delay");
                    if ui.button("−100").clicked() {
                        link.delay = (link.delay - 100).max(-MAX_DELAY);
                    }
                    ui.add(
                        DragValue::new(&mut link.delay)
                            .range(-MAX_DELAY..=MAX_DELAY)
                            .speed(10)
                            .suffix(" ms"),
                    );
                    if ui.button("+100").clicked() {
                        link.delay = (link.delay + 100).min(MAX_DELAY);
                    }
                    if ui.button("Reset").clicked() {
                        link.delay = 0;
                    }
                    ui.label(pulse::small(t, "Positive shows text later"));
                });
                if before != link.delay {
                    self.changed();
                }
            }
        });
        if let Some(error) = &self.captions.error {
            ui.colored_label(t.warning, error);
        } else if self.captions.job.is_some() {
            ui.spinner();
        } else if self.captions.track.cues.is_empty() {
            pulse::empty(
                ui,
                t,
                "\u{e7f0}",
                "No subtitles attached",
                "Drop an SRT or WebVTT file. Cinema also looks for matching names like Film.en.srt when you play Film.mp4.",
            );
        } else {
            self.cue_list(ui);
        }
    }

    fn cue_list(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let delay = self.library.tracks().active().map_or(0, |link| link.delay);
        let view = &mut self.captions;
        let subs = &view.track;
        let active = subs.active(self.clock.position, delay);
        let at = active.first().copied().unwrap_or_else(|| {
            subs.cues
                .partition_point(|cue| cue.at(delay) < self.clock.position)
                .min(subs.cues.len() - 1)
        });
        let mut jump_to = None;
        let mut edit = false;
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                edit = ui.button("Edit & export").clicked();
                if ui.button("Current").clicked() {
                    view.query.clear();
                    view.matches = (0..subs.cues.len()).collect();
                    jump_to = Some(at);
                }
                pulse::badge(ui, t, &format!("{} cues", view.matches.len()));
                let before = view.query.clone();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    pulse::search(
                        ui,
                        &mut view.query,
                        "Find a cue  ·  Ctrl+F",
                        ui.available_width() - 20.,
                    );
                });
                if before != view.query {
                    let mut filter = pulse::TextFilter::new(&view.query);
                    view.matches = subs
                        .cues
                        .iter()
                        .enumerate()
                        .filter_map(|(i, cue)| filter.matches(&cue.text).then_some(i))
                        .collect();
                }
            })
        });
        if subs.skipped > 0 {
            ui.colored_label(
                t.warning,
                format!("Skipped {} invalid blocks.", subs.skipped),
            );
        }
        let mut seek = None;
        let mut scroll = ScrollArea::vertical()
            .id_salt(("cues", &view.path))
            .auto_shrink([false; 2]);
        if let Some(index) = jump_to {
            let y = index as f32 * (pulse::ROW + ui.spacing().item_spacing.y);
            scroll = scroll.vertical_scroll_offset((y - ui.available_height() / 2.).max(0.));
        }
        scroll.show_rows(ui, pulse::ROW, view.matches.len(), |ui, rows| {
            for row in rows {
                let index = view.matches[row];
                let cue = &subs.cues[index];
                let start = timestamp(cue.at(delay));
                let text = cue.text.replace('\n', "  ");
                let details = format!(
                    "{} → {}\n{}",
                    start,
                    timestamp(cue.end.saturating_add_signed(delay)),
                    cue.text
                );
                if pulse::row(
                    ui,
                    t,
                    &[(&start, 0.22, Align::Min), (&text, 0.78, Align::Min)],
                    false,
                    active.contains(&index),
                )
                .on_hover_text(details)
                .clicked()
                {
                    seek = Some(cue.at(delay));
                }
            }
        });
        if edit {
            let number = if view.query.is_empty() {
                at
            } else {
                view.matches.first().copied().unwrap_or(at)
            } + 1;
            let cues = subs.cues.clone();
            if self.playing {
                self.toggle(ui.ctx());
            }
            self.dialog = Some(Dialog::Edit(Editor {
                cues,
                number,
                delay,
                error: String::new(),
            }));
        } else if let Some(at) = seek
            && self.library.current().is_some()
        {
            self.seek(ui.ctx(), at);
        }
    }

    pub(super) fn appearance(&mut self, ui: &mut Ui) -> bool {
        let style = &mut self.library.settings.appearance;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 104.), Sense::hover());
        ui.painter()
            .rect_filled(rect, pulse::RADIUS, Color32::from_rgb(28, 44, 67));
        paint_text(ui, rect, "A line of dialogue", *style);
        Grid::new("caption style")
            .num_columns(2)
            .spacing(vec2(16., 8.))
            .show(ui, |ui| {
                ui.spacing_mut().slider_width = 190.;
                ui.label("Text");
                ui.horizontal(|ui| {
                    ui.color_edit_button_srgb(&mut style.color);
                    ui.checkbox(&mut style.bold, "Bold");
                });
                ui.end_row();
                ui.label("Size");
                ui.add(
                    Slider::new(&mut style.size, 14.0..=52.0)
                        .integer()
                        .suffix(" pt"),
                );
                ui.end_row();
                ui.label("Background");
                ui.add(Slider::new(&mut style.opacity, 0..=100).suffix("%"));
                ui.end_row();
                ui.label("Bottom margin");
                ui.add(Slider::new(&mut style.lift, 0..=60).suffix("%"));
                ui.end_row();
            });
        ui.horizontal(|ui| {
            if ui.button("Use defaults").clicked() {
                *style = Appearance::default();
            }
            pulse::primary(ui, self.shell.t, "Done").clicked()
        })
        .inner
    }

    pub(super) fn edit_cues(&mut self, ui: &mut Ui, editor: &mut Editor) -> bool {
        let t = self.shell.t;
        let count = editor.cues.len();
        ui.horizontal(|ui| {
            ui.label("Cue");
            if screen::icon(ui, "\u{e76b}", "Previous cue", editor.number > 1) {
                editor.number -= 1;
            }
            ui.add(DragValue::new(&mut editor.number).range(1..=count));
            if screen::icon(ui, "\u{e76c}", "Next cue", editor.number < count) {
                editor.number += 1;
            }
            ui.label(format!("of {count}"));
        });
        let cue = &mut editor.cues[editor.number - 1];
        ui.horizontal(|ui| {
            ui.label("Start");
            ui.add(
                DragValue::new(&mut cue.start)
                    .range(0..=MAX_MS)
                    .speed(10)
                    .suffix(" ms"),
            );
            ui.label("End");
            ui.add(
                DragValue::new(&mut cue.end)
                    .range(0..=MAX_MS)
                    .speed(10)
                    .suffix(" ms"),
            );
        });
        ScrollArea::vertical()
            .id_salt("edit text")
            .max_height(108.)
            .show(ui, |ui| {
                ui.add(
                    TextEdit::multiline(&mut cue.text)
                        .id_salt(("draft", editor.number))
                        .char_limit(MAX_TEXT)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                );
            });
        ui.label(pulse::small(t, format!(
            "Edits stay in this draft. The new plain SRT includes the {:+} ms delay. Closing discards unsaved edits.", editor.delay
        )));
        if !editor.error.is_empty() {
            ui.colored_label(t.danger, &editor.error);
        }
        ui.horizontal(|ui| {
            if pulse::primary(ui, t, "Save a new SRT").clicked() {
                match self.export(ui.ctx(), editor) {
                    Ok(saved) => return saved,
                    Err(e) => editor.error = format!("{e:#}"),
                }
            }
            ui.button("Cancel").clicked()
        })
        .inner
    }

    fn export(&mut self, ctx: &Context, editor: &Editor) -> Result<bool> {
        let text = Subtitles::export(&editor.cues, editor.delay)?;
        let name = self
            .captions
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .unwrap_or_default();
        let Some(mut file) = self
            .picker
            .clone()
            .add_filter("SubRip", &["srt"])
            .set_file_name(format!("{}.adjusted.srt", name.to_string_lossy()))
            .set_title("Save corrected subtitles under a new name")
            .save_file()
        else {
            return Ok(false);
        };
        if file.extension().is_none() {
            file.set_extension("srt");
        }
        files::write_srt(&file, &text)?;
        if self.library.tracks_mut().attach(
            Link {
                path: file.clone(),
                delay: 0,
            },
            true,
        ) {
            self.reload_captions(ctx);
            self.changed();
            self.shell
                .notice(format!("Saved and selected {}", file.display()));
        } else {
            self.shell.notice(format!(
                "Saved {}. All {MAX_TRACKS} track slots are full; unlink a track before adding the copy.",
                file.display()
            ));
        }
        Ok(true)
    }
}

fn paint_text(ui: &Ui, area: Rect, text: &str, style: Appearance) {
    let [r, g, b] = style.color;
    let color = Color32::from_rgb(r, g, b);
    let size = style.size * (area.width() / 810.).clamp(0.58, 1.65);
    let font = if style.bold {
        pulse::bold(size)
    } else {
        FontId::proportional(size)
    };
    let mut job = text::LayoutJob::simple(
        text.chars().take(2048).collect(),
        font,
        color,
        area.width() * 0.89,
    );
    job.halign = Align::Center;
    job.wrap.max_rows = ((area.height() / (size * 1.4)).floor() as usize).clamp(1, 6);
    let paint = ui.painter().with_clip_rect(area);
    let galley = paint.layout_job(job);
    let y = area.bottom() - area.height() * f32::from(style.lift) / 100. - galley.size().y - 6.;
    let at = pos2(area.center().x, y.max(area.top() + 6.));
    let background = Rect::from_min_size(at - vec2(galley.size().x * 0.5, 0.), galley.size())
        .expand2(vec2(9., 4.));
    paint.rect_filled(
        background,
        5,
        Color32::from_black_alpha((f32::from(style.opacity) * 2.55).round() as u8),
    );
    paint.galley_with_override_text_color(at + vec2(1., 1.), galley.clone(), Color32::BLACK);
    paint.galley(at, galley, color);
}

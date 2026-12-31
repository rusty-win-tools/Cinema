use super::*;
use cinema::library::Repeat;
use screen::icon;
use std::path::Path;

impl Cinema {
    fn detail(&self, path: &Path) -> String {
        let folder = path.parent().unwrap_or(path).display();
        match self.library.record(path) {
            Some(record) if record.position > 0 && self.library.settings.remember => {
                format!(
                    "Resume {} / {}   ·   {folder}",
                    time(record.position),
                    time(record.duration)
                )
            }
            Some(record) if record.duration > 0 => {
                format!("{}   ·   {folder}", time(record.duration))
            }
            _ => folder.to_string(),
        }
    }

    fn name_dialog(&mut self, index: Option<usize>) {
        let text = index.map_or_else(String::new, |i| self.library.playlists[i].name.clone());
        self.dialog = Some(Dialog::Name {
            rename: index,
            text,
            error: String::new(),
        });
    }

    pub(super) fn queue(&mut self, ui: &mut Ui) {
        enum Action {
            Play(usize),
            Move(usize, usize),
            Remove(usize),
        }
        let t = self.shell.t;
        pulse::header(ui, "Play queue", |ui| {
            if pulse::primary(ui, t, "Add files")
                .on_hover_text("Append to the queue  ·  Ctrl+Shift+O")
                .clicked()
            {
                self.pick(ui.ctx(), Intake::Add);
            }
            if ui
                .add_enabled(!self.library.queue.is_empty(), Button::new("Save playlist"))
                .clicked()
            {
                self.name_dialog(None);
            }
        });
        let count = self.library.queue.len();
        if count == 0 {
            pulse::empty(
                ui,
                t,
                "\u{e8fd}",
                "Queue is empty",
                "Add files here or open a saved playlist. Drag media into Cinema to play it now.",
            );
            return;
        }
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Clear").clicked() {
                    self.dialog = Some(Dialog::ClearQueue);
                }
                if ui
                    .add_enabled(count > 2, Button::new("Shuffle"))
                    .on_hover_text("Keep the current file first and shuffle all others")
                    .clicked()
                {
                    self.library.shuffle();
                    self.changed();
                }
                let repeat = &mut self.library.settings.repeat;
                let options = [
                    (Repeat::Off, "Repeat off"),
                    (Repeat::One, "Repeat one"),
                    (Repeat::All, "Repeat all"),
                ];
                let label = options.iter().find(|(r, _)| r == repeat).unwrap().1;
                ComboBox::from_id_salt("repeat")
                    .width(132.)
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        for (choice, label) in options {
                            ui.selectable_value(repeat, choice, label);
                        }
                    });
                pulse::badge(ui, t, &format!("{count} files"));
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    pulse::search(
                        ui,
                        &mut self.query,
                        "Filter files  ·  Ctrl+F",
                        ui.available_width() - 20.,
                    );
                });
            })
        });
        let mut filter = pulse::TextFilter::new(&self.query);
        let matching: Vec<_> = self
            .library
            .queue
            .iter()
            .enumerate()
            .filter_map(|(index, path)| filter.matches(files::name(path)).then_some(index))
            .collect();
        if matching.is_empty() {
            ui.label(pulse::small(
                t,
                "No matching files. Clear the filter to see the full queue.",
            ));
        }
        let mut action = None;
        let current = self.library.selected;
        ScrollArea::vertical()
            .id_salt("queue")
            .auto_shrink([false; 2])
            .show_rows(ui, 62., matching.len(), |ui, rows| {
                for row in rows {
                    let index = matching[row];
                    let path = &self.library.queue[index];
                    let title = format!("{:02}    {}", index + 1, files::name(path));
                    ui.horizontal(|ui| {
                        if item(ui, t, 4, &title, &self.detail(path), index == current)
                            .on_hover_text(format!("Play  ·  {}", path.display()))
                            .clicked()
                        {
                            action = Some(Action::Play(index));
                        }
                        if icon(ui, "\u{e74a}", "Move up", index > 0) {
                            action = Some(Action::Move(index, index - 1));
                        }
                        if icon(ui, "\u{e74b}", "Move down", index + 1 < count) {
                            action = Some(Action::Move(index, index + 1));
                        }
                        if icon(
                            ui,
                            "\u{e8f4}",
                            "Move directly after current file",
                            index != current && index != current + 1,
                        ) {
                            action = Some(Action::Move(
                                index,
                                if index < current {
                                    current
                                } else {
                                    current + 1
                                },
                            ));
                        }
                        if icon(ui, "\u{e711}", "Remove from queue", true) {
                            action = Some(Action::Remove(index));
                        }
                    });
                }
            });
        match action {
            Some(Action::Play(index)) => {
                self.select(ui.ctx(), index);
                self.page = NOW;
            }
            Some(Action::Move(from, to)) => {
                self.library.reorder(from, to);
                self.changed();
            }
            Some(Action::Remove(index)) => {
                self.checkpoint();
                if self.library.remove(index) {
                    if self.player.is_open() && self.library.current().is_some() {
                        self.load_selected(ui.ctx(), None, self.playing);
                    } else {
                        self.reset(ui.ctx());
                        self.captions = CaptionView::default();
                    }
                }
                self.changed();
            }
            None => {}
        }
    }

    pub(super) fn playlists(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        pulse::header(ui, "Playlists", |ui| {
            if ui
                .add_enabled(
                    !self.library.queue.is_empty(),
                    Button::new("Save current queue"),
                )
                .clicked()
            {
                self.name_dialog(None);
            }
        });
        if self.library.playlists.is_empty() {
            pulse::empty(
                ui,
                t,
                "\u{e8f1}",
                "Save a queue to play later",
                "Arrange files in Play queue, then save a named playlist. Editing the queue leaves saved playlists unchanged.",
            );
            if pulse::primary(ui, t, "Go to queue").clicked() {
                self.page = QUEUE;
            }
            return;
        }
        ui.label(pulse::small(
            t,
            "Click a playlist to replace the queue and play. Use + to append instead.",
        ));
        let mut load = None;
        let mut rename = None;
        ScrollArea::vertical()
            .id_salt("playlists")
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                for (index, list) in self.library.playlists.iter().enumerate() {
                    pulse::panel(ui, t, |ui| {
                        let detail = format!(
                            "{} files   ·   Starts with {}",
                            list.files.len(),
                            files::name(&list.files[0])
                        );
                        ui.horizontal(|ui| {
                            if item(ui, t, 4, &list.name, &detail, false)
                                .on_hover_text(format!("Play {}", list.name))
                                .clicked()
                            {
                                load = Some((index, Intake::Open));
                            }
                            if icon(ui, "\u{e710}", "Append to queue", true) {
                                load = Some((index, Intake::Add));
                            }
                            if icon(
                                ui,
                                "\u{e74e}",
                                "Replace playlist with current queue",
                                !self.library.queue.is_empty(),
                            ) {
                                self.dialog = Some(Dialog::Update(index));
                            }
                            if icon(ui, "\u{e70f}", "Rename playlist", true) {
                                rename = Some(index);
                            }
                            if icon(ui, "\u{e74d}", "Delete playlist", true) {
                                self.dialog = Some(Dialog::Delete(index));
                            }
                        });
                        CollapsingHeader::new("Show files")
                            .id_salt(("contents", index))
                            .show(ui, |ui| {
                                ScrollArea::vertical()
                                    .id_salt(("saved items", index))
                                    .max_height(180.)
                                    .show_rows(ui, 22., list.files.len(), |ui, rows| {
                                        for row in rows {
                                            let path = &list.files[row];
                                            ui.add_sized(
                                                [ui.available_width(), 22.],
                                                Label::new(pulse::small(
                                                    t,
                                                    format!("{}   {}", row + 1, files::name(path)),
                                                ))
                                                .halign(Align::Min)
                                                .truncate(),
                                            )
                                            .on_hover_text(path.display().to_string());
                                        }
                                    });
                            });
                    });
                }
            });
        if let Some((i, mode)) = load {
            let media = self.library.playlists[i].files.clone();
            self.receive(
                ui.ctx(),
                Inputs {
                    media,
                    ..Default::default()
                },
                mode,
            );
        } else if let Some(index) = rename {
            self.name_dialog(Some(index));
        }
    }

    pub(super) fn history(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        pulse::header(ui, "History", |ui| {
            if ui
                .add_enabled(
                    !self.library.recent.is_empty(),
                    Button::new("Clear history"),
                )
                .clicked()
            {
                self.dialog = Some(Dialog::ClearHistory);
            }
        });
        if self.library.recent.is_empty() {
            pulse::empty(
                ui,
                t,
                "\u{e81c}",
                "No recent media",
                "Successfully opened files appear here. Click one to play it again.",
            );
            return;
        }
        ui.label(pulse::small(
            t,
            "Choose a file to play it. Removing a history entry also forgets its saved position.",
        ));
        let mut play = None;
        let mut forget = None;
        ScrollArea::vertical()
            .id_salt("recent")
            .auto_shrink([false; 2])
            .show_rows(ui, 62., self.library.recent.len(), |ui, rows| {
                for index in rows {
                    let path = &self.library.recent[index];
                    let current = self.library.current() == Some(path.as_path());
                    ui.horizontal(|ui| {
                        if item(ui, t, 1, files::name(path), &self.detail(path), current)
                            .on_hover_text(path.display().to_string())
                            .clicked()
                        {
                            play = Some(path.clone());
                        }
                        if icon(ui, "\u{e711}", "Forget this file", true) {
                            forget = Some(index);
                        }
                    });
                }
            });
        if let Some(path) = play {
            self.receive(
                ui.ctx(),
                Inputs {
                    media: vec![path],
                    ..Default::default()
                },
                Intake::Drop,
            );
            self.page = NOW;
        } else if let Some(index) = forget {
            self.library.forget(index);
            self.changed();
        }
    }

    pub(super) fn settings(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        pulse::header(ui, "Settings", |_| {});
        ScrollArea::vertical().id_salt("settings").auto_shrink([false; 2]).show(ui, |ui| {
            pulse::panel(ui, t, |ui| {
                ui.label(pulse::section("Playback"));
                let settings = &mut self.library.settings;
                ui.checkbox(&mut settings.remember, "Resume manually opened files from their saved positions");
                ui.checkbox(&mut settings.auto_pair, "Find matching subtitles next to the media file");
                ui.horizontal(|ui| {
                    ui.label("Skip interval");
                    ui.add(DragValue::new(&mut settings.skip_seconds).range(1..=60).suffix(" s"));
                    if ui.button("Subtitle appearance").clicked() {
                        self.dialog = Some(Dialog::Appearance);
                    }
                });
            });
            pulse::panel(ui, t, |ui| {
                ui.label(pulse::section("Local data"));
                ui.label("Cinema stores the queue, playlists, recent paths, subtitle links and playback settings on this PC.");
                ui.add(Label::new(pulse::small(t, self.shell.dir.display().to_string())).wrap().selectable(true));
                if let Some(error) = &self.save_error {
                    ui.colored_label(t.danger, error);
                    if !self.read_only && ui.button("Retry saving").clicked() {
                        self.changed();
                    }
                }
                if ui.button("Clear history and resume positions").clicked() {
                    self.dialog = Some(Dialog::ClearHistory);
                }
            });
            pulse::panel(ui, t, |ui| {
                ui.label(pulse::section("Keyboard shortcuts"));
                for (shortcut, action) in [
                    ("Ctrl+O", "Open media and replace queue"),
                    ("Ctrl+Shift+O", "Append files"),
                    ("Ctrl+L", "Attach subtitle tracks"),
                    ("Space", "Play or pause"),
                    ("Left / Right", "Skip back or forward"),
                    ("Ctrl+Left / Right", "Previous or next file"),
                    ("Home", "Seek to the start"),
                    ("Up / Down · M", "Adjust volume · mute or unmute"),
                    ("C · [ / ]", "Toggle subtitles · adjust delay by 100 ms"),
                    ("F or F11 · P", "Fullscreen · picture-in-picture"),
                    ("Esc", "Restore the normal player"),
                    ("Ctrl+B · Ctrl+Alt+J", "Sidebar · worksets and guide"),
                ] {
                    pulse::property(ui, t, shortcut, action);
                }
            });
        });
    }

    pub(super) fn dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let title = match &dialog {
            Dialog::Name {
                rename: Some(_), ..
            } => "Rename playlist",
            Dialog::Name { .. } => "Save queue as playlist",
            Dialog::Delete(_) => "Delete playlist?",
            Dialog::Update(_) => "Replace saved playlist?",
            Dialog::ClearQueue => "Clear play queue?",
            Dialog::ClearHistory => "Clear history and positions?",
            Dialog::Appearance => "Subtitle appearance",
            Dialog::Edit(_) => "Edit subtitle copy",
        };
        let t = self.shell.t;
        let close = pulse::dialog(ctx, t, title, |ui| {
            let (prompt, confirm) = match &mut dialog {
                Dialog::Name { rename, text, error } => {
                    let field = ui.add(TextEdit::singleline(text).hint_text("Playlist name")
                        .char_limit(128).desired_width(f32::INFINITY));
                    if !error.is_empty() {
                        ui.colored_label(t.danger, &*error);
                    }
                    return ui.horizontal(|ui| {
                        if pulse::primary(ui, t, "Save").clicked() ||
                            field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            let result = if let Some(index) = *rename {
                                self.library.playlist_name(text, Some(index)).map(|name| self.library.playlists[index].name = name)
                            } else {
                                self.library.save_playlist(text)
                            };
                            match result {
                                Ok(()) => {
                                    self.changed();
                                    self.shell.notice("Playlist saved");
                                    return true;
                                }
                                Err(e) => *error = e.to_string(),
                            }
                        }
                        ui.button("Cancel").clicked()
                    }).inner;
                }
                Dialog::Appearance => return self.appearance(ui),
                Dialog::Edit(editor) => return self.edit_cues(ui, editor),
                Dialog::Delete(index) => (format!("Remove “{}”? Source files and the queue will be kept.", self.library.playlists[*index].name), "Delete"),
                Dialog::Update(index) => (format!("Replace “{}” with the {} files in the current queue?", self.library.playlists[*index].name, self.library.queue.len()), "Replace"),
                Dialog::ClearQueue => ("Playback will stop. Saved playlists and files will not change.".to_owned(), "Clear"),
                Dialog::ClearHistory => ("Remove all recent entries and resume points. Cinema will remember progress again when you open a file.".to_owned(), "Clear"),
            };
            ui.label(prompt);
            ui.horizontal(|ui| {
                if pulse::primary(ui, t, confirm).clicked() {
                    match dialog {
                        Dialog::Delete(index) => {
                            self.library.playlists.remove(index);
                        }
                        Dialog::Update(index) => {
                            self.library.playlists[index]
                                .files
                                .clone_from(&self.library.queue);
                        }
                        Dialog::ClearQueue => {
                            self.checkpoint();
                            self.library.queue.clear();
                            self.library.selected = 0;
                            self.query.clear();
                            self.reset(ctx);
                            self.captions = CaptionView::default();
                        }
                        Dialog::ClearHistory => self.library.clear_history(),
                        _ => unreachable!(),
                    }
                    self.changed();
                    return true;
                }
                ui.button("Cancel").clicked()
            })
            .inner
        });
        if !close {
            self.dialog = Some(dialog);
        }
    }
}

fn item(
    ui: &mut Ui,
    t: pulse::Palette,
    buttons: usize,
    title: &str,
    detail: &str,
    current: bool,
) -> Response {
    ui.spacing_mut().button_padding.x = 5.;
    let width = (ui.available_width()
        - buttons as f32 * (pulse::CONTROL + ui.spacing().item_spacing.x))
        .max(80.);
    ui.allocate_ui_with_layout(vec2(width, 62.), Layout::top_down(Align::Min), |ui| {
        pulse::item(ui, t, title, detail, current)
    })
    .inner
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod board;
mod compose;
mod console;
mod editor;
mod feed;
mod geometry;
mod layouts;
mod output;
mod privacy;
mod program;
mod prompter;
mod source;
mod storage;
mod wgc;

use board::{Arrangement, Scene};
use compose::{SIZE, compose};
use console::{Action, Console};
use editor::Editor;
use feed::{Feeds, Worker};
use geometry::Region;
use output::Output;
use privacy::PrivateWindow;
use program::{Control, Mode, Status};
use prompter::Prompter;
use pulse_ui::{Latest, Palette, Shell, eframe, egui::*, native};
use source::Picker;
use std::sync::Arc;
use storage::Storage;

fn main() {
    pulse_ui::run("Stage", App::new);
}

#[derive(Clone, PartialEq)]
struct Plan {
    scene: Scene,
    revision: u64,
}

struct Snapshot {
    revision: u64,
    preview: Arc<ColorImage>,
    feeds: Feeds,
}

enum Dialog {
    Pick(Picker, Option<usize>),
    Edit(Box<Editor>),
    Layout(layouts::Dialog),
    Remove(usize),
}

struct App {
    shell: Shell,
    page: usize,
    storage: Storage,
    console: Console,
    privacy: PrivateWindow,
    prompter: Prompter,
    dialog: Option<Dialog>,
    submitted: Option<(usize, Scene)>,
    revision: u64,
    incoming: Arc<Latest<Snapshot>>,
    worker: Result<Worker<Plan>, String>,
    output: Result<Output, String>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, shell: Shell) -> Self {
        let ctx = &cc.egui_ctx;
        let privacy = PrivateWindow::new(native::window(cc));
        let output = Output::new(ctx).map_err(|e| e.to_string());
        let publisher = output.as_ref().ok().map(|out| out.publisher.clone());
        let incoming = Latest::new(ctx);
        let mailbox = incoming.clone();
        let worker = Worker::new(move |plan: &Plan, feeds| {
            let result = compose(&plan.scene, &feeds, SIZE);
            if let Some(publisher) = &publisher {
                publisher.publish(plan.revision, result.output);
            }
            mailbox.post(Snapshot {
                revision: plan.revision,
                preview: result.preview,
                feeds,
            });
        })
        .map_err(|e| e.to_string());
        let storage = Storage::open(&shell.dir);
        Self {
            shell,
            page: 0,
            storage,
            console: Console::default(),
            privacy,
            prompter: Prompter::default(),
            dialog: None,
            submitted: None,
            revision: 0,
            incoming,
            worker,
            output,
        }
    }

    fn submit(&mut self) {
        let scene = self.storage.book.scene();
        let active = self.storage.book.active;
        if self
            .submitted
            .as_ref()
            .is_none_or(|(i, old)| *i != active || !scene.same_permissions(old))
        {
            self.revision = self.revision.wrapping_add(1);
            if let Ok(out) = &self.output {
                out.revise(self.revision);
            }
            self.console.preview.clear();
            self.submitted = Some((active, scene.clone()));
        }
        let mut targets = scene.targets();
        if let Some(Dialog::Edit(editor)) = &self.dialog {
            targets.push((editor.source.key, Region::FULL));
        }
        if let Ok(worker) = &mut self.worker {
            worker.submit(
                Plan {
                    scene: scene.clone(),
                    revision: self.revision,
                },
                targets,
            );
        }
    }

    fn switch(&mut self, index: usize) {
        self.storage.book.active = index;
        self.console.select(0);
        self.page = 0;
    }

    fn switch_keys(&mut self, ctx: &Context) {
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::P)) {
            self.page = 2;
        }
        let keys = [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
            Key::Num8,
            Key::Num9,
        ];
        for (index, key) in keys
            .into_iter()
            .take(self.storage.book.scenes.len())
            .enumerate()
        {
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, key)) {
                self.switch(index);
            }
        }
    }

    fn status(&self) -> Status {
        self.output.as_ref().map(Output::status).unwrap_or_default()
    }

    fn command(&mut self, command: Control) -> bool {
        if let Ok(out) = &self.output
            && let Err(e) = out.control(command)
        {
            self.shell.notice(format!("Output command failed: {e}"));
            return false;
        }
        true
    }

    fn prepare_private_edit(&mut self) -> bool {
        if self.status().mode == Mode::Live {
            if !self.command(Control::Freeze) {
                return false;
            }
            self.shell
                .notice("Output frozen for editing. Review the layout before going live again.");
        }
        true
    }

    fn action(&mut self, ctx: &Context, action: Action) {
        if let Action::Spotlight(change) = action {
            self.storage.book.scene_mut().spotlight(change);
            return;
        }
        if let Action::Raise(i) | Action::Lower(i) = action {
            let to = if matches!(action, Action::Raise(_)) {
                i + 1
            } else {
                i - 1
            };
            let scene = self.storage.book.scene_mut();
            scene.layers.swap(i, to);
            scene.arrangement = Arrangement::Free;
            self.console.select(to);
            return;
        }
        if !self.prepare_private_edit() {
            return;
        }
        let scene = self.storage.book.scene();
        self.dialog = Some(match action {
            Action::Add => Dialog::Pick(Picker::new(ctx, None), None),
            Action::Edit(i) | Action::Duplicate(i) => {
                let replace = matches!(action, Action::Edit(_)).then_some(i);
                let duplicate = matches!(action, Action::Duplicate(_)).then_some(i);
                if let Some(binding) = &scene.layers[i].binding {
                    Dialog::Edit(Box::new(Editor::new(
                        scene,
                        binding.source.clone(),
                        replace,
                        duplicate,
                    )))
                } else {
                    Dialog::Pick(Picker::new(ctx, replace), duplicate)
                }
            }
            Action::Reconnect(i) => Dialog::Pick(Picker::new(ctx, Some(i)), None),
            Action::Remove(i) => Dialog::Remove(i),
            Action::Raise(_) | Action::Lower(_) | Action::Spotlight(_) => unreachable!(),
        });
    }

    fn show_dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let t = self.shell.t;
        let close = match &mut dialog {
            Dialog::Pick(picker, duplicate) => {
                let (close, selected) = picker.show(ctx, t);
                if let Some(source) = selected {
                    let editor = Editor::new(
                        self.storage.book.scene(),
                        source,
                        picker.replace,
                        *duplicate,
                    );
                    self.dialog = Some(Dialog::Edit(Box::new(editor)));
                }
                close
            }
            Dialog::Edit(editor) => {
                let result = editor.show(ctx, t, &self.console.preview.feeds);
                if result == Some(true) {
                    let index = self
                        .storage
                        .book
                        .scene_mut()
                        .commit(editor.draft.clone(), editor.replace);
                    self.console.select(index);
                }
                result.is_some()
            }
            Dialog::Layout(dialog) => {
                let (close, switch) = dialog.show(ctx, t, &mut self.storage.book);
                if let Some(i) = switch {
                    self.switch(i);
                }
                close
            }
            Dialog::Remove(i) => {
                let scene = self.storage.book.scene_mut();
                pulse_ui::dialog(ctx, t, "Remove region?", |ui| {
                    ui.label(format!(
                        "Remove “{}” from this layout? Its source window stays open.",
                        scene.layers[*i].label
                    ));
                    layouts::confirm(ui, t, || {
                        scene.remove(*i);
                        self.console.select(0);
                    })
                })
            }
        };
        if !close {
            self.dialog = Some(dialog);
        }
    }

    fn controls(&mut self, ui: &mut Ui, t: Palette) {
        let status = self.status();
        let (caption, color) = match status.mode {
            Mode::Closed => ("Output closed", t.sub),
            Mode::Live => ("LIVE", t.danger),
            Mode::Frozen => ("Frozen", t.warning),
            Mode::Blank => ("Blank", t.accent),
        };
        ui.horizontal(|ui| {
            ui.heading("Presenter");
            ui.label(
                RichText::new(caption)
                    .font(pulse_ui::bold(15.))
                    .color(color),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if status.mode == Mode::Closed {
                    ui.add_enabled_ui(self.output.is_ok(), |ui| {
                        if pulse_ui::primary(ui, t, "Open output")
                            .on_hover_text("Opens a separate black window")
                            .clicked()
                        {
                            self.command(Control::Open);
                        }
                    });
                } else {
                    if pulse_ui::glyph_button(ui, "\u{e711}", "Close output").clicked() {
                        self.command(Control::Close);
                    }
                    if ui
                        .button(RichText::new("Blank").color(t.danger))
                        .on_hover_text("Ctrl+Alt+B")
                        .clicked()
                    {
                        self.command(Control::Blank);
                    }
                    if ui
                        .add_enabled(status.mode == Mode::Live, Button::new("Freeze"))
                        .on_hover_text("Ctrl+Alt+F")
                        .clicked()
                    {
                        self.command(Control::Freeze);
                    }
                    let ready = self
                        .storage
                        .book
                        .scene()
                        .layers
                        .iter()
                        .any(|l| l.image(&self.console.preview.feeds).is_ok());
                    ui.add_enabled_ui(ready && status.mode != Mode::Live, |ui| {
                        if pulse_ui::primary(ui, t, "Go live")
                            .on_hover_text("Send the current layout to the output window")
                            .clicked()
                        {
                            self.command(Control::GoLive(status.ticket));
                        }
                    });
                }
            });
        });
        if let Err(e) = &self.output {
            ui.colored_label(t.danger, format!("Cannot create output: {e}"));
        }
        if let Err(e) = &self.worker {
            ui.colored_label(t.danger, format!("Cannot start capture: {e}"));
        }
        if status.paint_error {
            ui.colored_label(
                t.danger,
                "Drawing failed. Output blanked. Reopen the output or retry Go live.",
            );
        }
        if status.mode != Mode::Closed {
            let freeze = if status.freeze_key {
                "Ctrl+Alt+F   Freeze"
            } else {
                "Freeze shortcut unavailable"
            };
            let blank = if status.blank_key {
                "Ctrl+Alt+B   Blank"
            } else {
                "Blank shortcut unavailable"
            };
            let color = if status.freeze_key && status.blank_key {
                t.sub
            } else {
                t.warning
            };
            ui.add(
                Label::new(
                    RichText::new(format!(
                        "{freeze}     ·     {blank}     ·     Share Rusty Stage — Output only"
                    ))
                    .color(color)
                    .size(13.),
                )
                .truncate(),
            );
        }
        ui.separator();
    }
}

fn guide(ui: &mut Ui, t: Palette, protected: bool) {
    ui.heading("Privacy & keys");
    ScrollArea::vertical().show(ui, |ui| {
        pulse_ui::panel(ui, t, |ui| {
            ui.label(pulse_ui::section("Share only Rusty Stage — Output"));
            ui.label("Open output, choose that window in your meeting app, review the private layout preview, then Go live. Drag the output to move it, resize at its edges or double-click to maximize.");
            ui.label("Source and crop editing freezes a live output. Freeze holds the last presented image. Blank replaces it with black. Only Go live resumes updates. While live, layout switches, movement, visibility and zoom go out immediately.");
            if protected {
                ui.label(pulse_ui::small(t, "Windows accepted capture exclusion for this console. This is best effort, not a substitute for selecting the correct share window."));
            } else {
                ui.colored_label(t.warning, "Console capture exclusion unavailable. Never share this console or the whole desktop.");
            }
        });
        pulse_ui::panel(ui, t, |ui| {
            ui.label(pulse_ui::section("Spotlight & teleprompter"));
            ui.label("Select a region and choose Spotlight only. Shift+click other regions to include or exclude their windows. Dim others changes the live composition, never the original windows. Clear restores normal brightness. Dimming is not redaction.");
            ui.label("Type or import a script in Teleprompter and open the private reader by your webcam. The reader and console are never part of the output. Drag the reader to reposition it. Scripts are not saved.");
        });
        pulse_ui::panel(ui, t, |ui| {
            ui.label(pulse_ui::section("Source safeguards"));
            ui.label("Masks are fixed regions of a window, shared by its crops in the active layout. They do not track moving content. If the source changes size, review the crop before broadcasting it again. Restore minimized sources or reconnect closed ones.");
            ui.label("Layout settings are saved locally, not frames. On restart, connect each region explicitly. The console preview continues updating while the output is blank, frozen or closed.");
        });
        pulse_ui::panel(ui, t, |ui| {
            ui.label(pulse_ui::section("Keyboard"));
            for (keys, action) in [
                ("Ctrl+Alt+B / Ctrl+Alt+F", "Blank / freeze from any app while output is open"),
                ("Ctrl+1…9", "Switch layouts"),
                ("S / Shift+S", "Spotlight only / toggle selected window"),
                ("Ctrl+P", "Teleprompter script and controls"),
                ("Space / Home", "Play or pause / rewind in the reader"),
                ("Ctrl+N / Ctrl+D", "Add source / duplicate region"),
                ("Arrows / Shift+Arrows", "Move / resize the selected region"),
                ("Enter / Delete", "Edit / remove region"),
                ("Ctrl+B / Esc", "Toggle sidebar / dismiss a dialog"),
            ] {
                pulse_ui::property(ui, t, keys, action);
            }
        });
    });
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if let Some(snapshot) = self.incoming.take()
            && snapshot.revision == self.revision
        {
            self.console
                .preview
                .update(ctx, snapshot.preview, snapshot.feeds);
        }
        let shortcuts = self.dialog.is_none() && !ctx.wants_keyboard_input();
        if shortcuts {
            self.switch_keys(ctx);
        }
        self.shell.nav(
            ctx,
            &mut self.page,
            &[
                ("\u{e7f4}", "Console"),
                ("\u{e8a9}", "Layouts"),
                ("\u{e8a5}", "Teleprompter"),
                ("\u{e72e}", "Privacy & keys"),
            ],
            "Ctrl+Alt+B   Blank\nCtrl+Alt+F   Freeze",
        );
        let t = self.shell.t;
        pulse_ui::body(t).show(ctx, |ui| {
            self.controls(ui, t);
            self.storage.banner(ui, t);
            match self.page {
                0 => {
                    if let Some(action) =
                        self.console.show(ui, t, &mut self.storage.book, shortcuts)
                    {
                        self.action(ctx, action);
                    }
                }
                1 => match layouts::show(ui, t, &self.storage.book) {
                    Some(layouts::Action::Switch(i)) => self.switch(i),
                    Some(layouts::Action::Edit(dialog))
                        if !dialog.deleting() || self.prepare_private_edit() =>
                    {
                        self.dialog = Some(Dialog::Layout(dialog));
                    }
                    _ => {}
                },
                2 => self.prompter.editor(ui, t, &self.privacy),
                _ => guide(ui, t, self.privacy.protected),
            }
        });
        self.show_dialog(ctx);
        self.prompter.show_reader(ctx, t, &self.privacy);
        self.submit();
        self.storage.autosave(ctx);
        self.shell.finish(ctx);
    }
}

use crate::privacy::{PrivateWindow, READER_TITLE};
use anyhow::{Result, ensure};
use pulse_ui::{Latest, Palette, egui::*};
use std::{
    ffi::OsString,
    fs::File,
    io::Read,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::{Win32::UI::Controls::Dialogs::*, core::w};

const MAX_CHARS: usize = 32_000;
const MAX_BYTES: usize = MAX_CHARS * 4 + 3;

fn pick_script(owner: isize) -> Result<Option<PathBuf>> {
    let mut path = vec![0u16; 32768];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner as _,
        lpstrTitle: w!("Import private script"),
        lpstrFilter: w!("UTF-8 text or Markdown\0*.txt;*.md\0\0"),
        nFilterIndex: 1,
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        Flags: OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR
            | OFN_EXPLORER
            | OFN_DONTADDTORECENT,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        let error = unsafe { CommDlgExtendedError() };
        ensure!(
            error == 0,
            "File picker failed ({error}). Drop a text file instead."
        );
        return Ok(None);
    }
    let len = path.iter().position(|&c| c == 0).unwrap_or(path.len());
    Ok(Some(OsString::from_wide(&path[..len]).into()))
}

fn read_script(input: impl Read) -> Result<String> {
    let mut bytes = vec![];
    input.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= MAX_BYTES,
        "Script exceeds 32,000 characters."
    );
    let text = std::str::from_utf8(&bytes)
        .ok()
        .filter(|s| !s.contains('\0'))
        .ok_or_else(|| anyhow::anyhow!("Choose a UTF-8 text file."))?;
    let script = text
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    ensure!(
        script.chars().count() <= MAX_CHARS,
        "Script exceeds 32,000 characters."
    );
    ensure!(!script.trim().is_empty(), "The script is empty.");
    Ok(script)
}

fn load(path: PathBuf) -> Result<String> {
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("txt") || ext.eq_ignore_ascii_case("md")),
        "Choose a .txt or .md file."
    );
    let file = File::open(path)?;
    ensure!(file.metadata()?.is_file(), "Choose a regular text file.");
    read_script(file)
}

struct Playback {
    progress: f32,
    speed: f32,
    font: f32,
    last: Option<Instant>,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            progress: 0.,
            speed: 32.,
            font: 34.,
            last: None,
        }
    }
}

impl Playback {
    fn seek(&mut self, fraction: f32) {
        self.progress = fraction.clamp(0., 1.);
        self.last = None;
    }

    fn toggle(&mut self, now: Instant) {
        if self.last.take().is_none() {
            if self.progress >= 1. {
                self.progress = 0.;
            }
            self.last = Some(now);
        }
    }

    fn tick(&mut self, now: Instant, travel: f32) {
        if let Some(previous) = self.last {
            // Don't skip paragraphs when Windows resumes or a native dialog closes.
            let elapsed = now
                .saturating_duration_since(previous)
                .as_secs_f32()
                .min(0.25);
            self.progress = (self.progress + self.speed * elapsed / travel.max(1.)).min(1.);
            self.last = (self.progress < 1.).then_some(now);
        }
    }

    fn controls(&mut self, ui: &mut Ui, t: Palette) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding.x = 9.;
            let label = if self.last.is_some() {
                "Pause"
            } else if self.progress >= 1. {
                "Replay"
            } else {
                "Play"
            };
            if pulse_ui::primary(ui, t, label)
                .on_hover_text("Space in the reader")
                .clicked()
            {
                self.toggle(Instant::now());
            }
            if ui
                .button("Rewind")
                .on_hover_text("Home in the reader")
                .clicked()
            {
                self.seek(0.);
            }
            ui.label("Speed");
            ui.add(
                DragValue::new(&mut self.speed)
                    .range(5.0..=180.)
                    .suffix(" pt/s"),
            );
            ui.label("Font");
            ui.add(
                DragValue::new(&mut self.font)
                    .range(18.0..=72.)
                    .suffix(" pt"),
            );
            ui.spacing_mut().slider_width = (ui.available_width() - 10.).max(70.);
            if ui
                .add(Slider::new(&mut self.progress, 0.0..=1.0).show_value(false))
                .on_hover_text("Seek and pause")
                .changed()
            {
                self.last = None;
            }
        });
    }
}

#[derive(Default)]
pub struct Prompter {
    script: String,
    playback: Playback,
    open: bool,
    center: bool,
    reader: Option<PrivateWindow>,
    incoming: Option<Arc<Latest<Result<String>>>>,
    pending: Option<String>,
    error: Option<String>,
}

impl Prompter {
    fn import(&mut self, ctx: &Context, path: PathBuf) {
        self.playback.last = None;
        self.error = None;
        let inbox = Latest::new(ctx);
        let send = inbox.clone();
        match thread::Builder::new()
            .name("Script import".into())
            .spawn(move || send.post(load(path)))
        {
            Ok(_) => self.incoming = Some(inbox),
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.playback.last = None;
        self.reader = None;
    }

    pub fn editor(&mut self, ui: &mut Ui, t: Palette, console: &PrivateWindow) {
        if let Some(result) = self.incoming.as_ref().and_then(|inbox| inbox.take()) {
            self.incoming = None;
            match result {
                Ok(text) => self.pending = Some(text),
                Err(e) => self.error = Some(e.to_string()),
            }
        }
        let can_import = self.incoming.is_none() && self.pending.is_none();
        if can_import {
            let mut paths = pulse_ui::dropped(ui.ctx());
            if paths.len() > 1 {
                self.error = Some("Drop one script at a time.".into());
            } else if let Some(path) = paths.pop() {
                self.import(ui.ctx(), path);
            }
        }
        pulse_ui::header(ui, "Teleprompter", |ui| {
            if self.open {
                if ui.button("Close reader").clicked() {
                    self.close();
                }
                if ui
                    .button("By camera")
                    .on_hover_text("Move to the top center of this display")
                    .clicked()
                {
                    self.center = true;
                }
            } else {
                ui.add_enabled_ui(!self.script.trim().is_empty(), |ui| {
                    if pulse_ui::primary(ui, t, "Open reader").clicked() {
                        self.open = true;
                        self.center = true;
                    }
                });
            }
            if ui.add_enabled(can_import, Button::new("Import…")).clicked() {
                self.playback.last = None;
                match pick_script(console.hwnd) {
                    Ok(Some(path)) => self.import(ui.ctx(), path),
                    Ok(None) => {}
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
        });
        ui.colored_label(
            t.accent,
            "Presenter only   ·   Never included in Rusty Stage — Output.",
        );
        if !console.protected {
            ui.colored_label(t.warning, "Windows capture exclusion unavailable. Share only Output, never this console or your display.");
        }
        ui.label(pulse_ui::small(t, "Paste or drop a UTF-8 .txt / .md file. The script stays in memory until you exit. Drag the reader by its title bar to your webcam."));
        if let Some(error) = &self.error {
            ui.colored_label(t.danger, error);
        }
        if self.incoming.is_some() {
            ui.spinner();
        }
        if let Some(text) = &self.pending {
            ui.add(
                Label::new(pulse_ui::small(
                    t,
                    format!("Import: {}", text.trim().lines().next().unwrap_or_default()),
                ))
                .truncate(),
            );
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    self.pending = None;
                } else if ui
                    .button(if self.script.is_empty() {
                        "Use script"
                    } else {
                        "Replace script"
                    })
                    .clicked()
                {
                    self.script = self.pending.take().unwrap();
                    self.playback.seek(0.);
                }
            });
        }
        ui.add_enabled_ui(self.open, |ui| self.playback.controls(ui, t));
        ui.label(pulse_ui::small(
            t,
            format!(
                "Script   ·   {} / 32,000 characters   ·   Editing rewinds",
                self.script.chars().count()
            ),
        ));
        ScrollArea::vertical().id_salt("script").show(ui, |ui| {
            if ui
                .add(
                    TextEdit::multiline(&mut self.script)
                        .id_salt("private script")
                        .char_limit(MAX_CHARS)
                        .desired_width(f32::INFINITY)
                        .desired_rows(16)
                        .hint_text("Type your opening lines here…"),
                )
                .changed()
            {
                self.playback.seek(0.);
                if self.script.trim().is_empty() {
                    self.close();
                }
            }
        });
    }

    pub fn show_reader(&mut self, ctx: &Context, t: Palette, console: &PrivateWindow) {
        if !self.open {
            return;
        }
        let builder = ViewportBuilder::default()
            .with_title(READER_TITLE)
            .with_inner_size([620., 260.])
            .with_min_inner_size([510., 220.])
            .with_always_on_top()
            .with_taskbar(false)
            .with_minimize_button(false)
            .with_maximize_button(false)
            .with_drag_and_drop(false);
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("private reader"),
            builder,
            |ctx, class| {
                if class == ViewportClass::Embedded {
                    let mut open = true;
                    Window::new(READER_TITLE)
                        .open(&mut open)
                        .default_size([620., 260.])
                        .show(ctx, |ui| self.reader_ui(ui, t, console.protected));
                    if !open {
                        self.close();
                    }
                    return;
                }
                if ctx.input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape)) {
                    self.close();
                    ctx.request_repaint_of(ViewportId::ROOT);
                    return;
                }
                if self.reader.is_none() {
                    self.reader = PrivateWindow::reader();
                }
                CentralPanel::default().show(ctx, |ui| {
                    let Some(reader) = &self.reader else {
                        ui.colored_label(
                            t.warning,
                            "Cannot identify the private reader. Close and reopen it.",
                        );
                        return;
                    };
                    if self.center {
                        if !reader.near_camera(console) {
                            self.error = Some(
                                "Could not center the reader. Drag it by its title bar.".into(),
                            );
                        }
                        self.center = false;
                    }
                    self.reader_ui(ui, t, reader.protected);
                });
            },
        );
    }

    fn reader_ui(&mut self, ui: &mut Ui, t: Palette, protected: bool) {
        ui.spacing_mut().item_spacing = vec2(7., 5.);
        if !ui.ctx().wants_keyboard_input() {
            ui.input_mut(|i| {
                if i.events.iter().any(|e| {
                    matches!(
                        e,
                        Event::Key {
                            key: Key::Space,
                            pressed: true,
                            repeat: false,
                            ..
                        }
                    )
                }) && i.consume_key(Modifiers::NONE, Key::Space)
                {
                    self.playback.toggle(Instant::now());
                }
                if i.consume_key(Modifiers::NONE, Key::Home) {
                    self.playback.seek(0.);
                }
            });
        }
        let (tone, notice) = if protected {
            (
                t.accent,
                "Private   ·   Never in Stage output   ·   Wheel to seek, Space to pause",
            )
        } else {
            (
                t.warning,
                "Not in Stage output   ·   Windows exclusion unavailable. Never share this display.",
            )
        };
        ui.label(RichText::new(notice).size(13.).color(tone));
        self.playback.controls(ui, t);
        let (rect, response) =
            ui.allocate_exact_size(ui.available_size().max(vec2(1., 1.)), Sense::hover());
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, 6, Color32::from_rgb(10, 14, 23));
        let font = self.playback.font;
        let lines = painter.layout(
            self.script.clone(),
            pulse_ui::bold(font),
            Color32::WHITE,
            (rect.width() - 42.).max(1.),
        );
        let travel = (lines.size().y - font).max(1.);
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0. {
                self.playback.seek(self.playback.progress - scroll / travel);
            }
        }
        let advancing = self.playback.last.is_some();
        self.playback.tick(Instant::now(), travel);
        let cue = rect.top() + (rect.height() * 0.3).max(font * 0.55);
        painter.rect_filled(
            Rect::from_center_size(pos2(rect.left() + 9., cue), vec2(4., font)),
            2,
            Color32::LIGHT_GREEN,
        );
        painter.galley(
            pos2(
                rect.left() + 21.,
                cue - font * 0.5 - self.playback.progress * travel,
            ),
            lines,
            Color32::WHITE,
        );
        if advancing {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_handles_utf8_and_rejects_binary_blank_and_oversize_scripts() {
        assert_eq!(
            read_script("\u{feff}Café\r\nB\rC".as_bytes()).unwrap(),
            "Café\nB\nC"
        );
        for input in [&b"\xff"[..], b"a\0b", b" \t\n"] {
            assert!(read_script(input).is_err());
        }
        assert!(read_script("a".repeat(MAX_CHARS + 1).as_bytes()).is_err());
        assert!(read_script("😀".repeat(MAX_CHARS).as_bytes()).is_ok());
    }

    #[test]
    fn elapsed_time_drives_scroll_and_pause_seek_and_end_never_skip_text() {
        let now = Instant::now();
        let mut playback = Playback {
            speed: 50.,
            ..Playback::default()
        };
        playback.toggle(now);
        playback.tick(now + Duration::from_millis(200), 100.);
        assert!((playback.progress - 0.1).abs() < 0.001);
        playback.toggle(now + Duration::from_millis(250));
        let held = playback.progress;
        playback.tick(now + Duration::from_secs(20), 100.);
        assert_eq!(playback.progress, held);
        playback.toggle(now + Duration::from_secs(20));
        playback.tick(now + Duration::from_secs(120), 100.);
        assert!(playback.progress < 0.3);
        playback.seek(0.99);
        assert!(playback.last.is_none());
        playback.toggle(now);
        playback.tick(now + Duration::from_millis(100), 100.);
        assert_eq!(playback.progress, 1.);
        assert!(playback.last.is_none());
        playback.toggle(now);
        assert_eq!(playback.progress, 0.);
    }

    #[test]
    fn reader_renders_private_cues_and_holding_space_does_not_keep_toggling() {
        let ctx = Context::default();
        let t = Palette::new(false, "Stage");
        pulse_ui::fonts(&ctx);
        t.apply(&ctx, false);
        let mut prompter = Prompter {
            script: "Opening cue\nNext cue\nClosing cue".into(),
            ..Default::default()
        };
        let frame = |reader: &mut Prompter, key, repeat| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(510., 220.))),
                    events: vec![Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat,
                        modifiers: Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| reader.reader_ui(ui, t, true));
                },
            )
        };
        let output = frame(&mut prompter, Key::Space, false);
        assert!(prompter.playback.last.is_some());
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            Shape::Text(text) if text.galley.text() == prompter.script && text.visual_bounding_rect().intersects(shape.clip_rect)
        )));
        frame(&mut prompter, Key::Space, true);
        assert!(prompter.playback.last.is_some());
        frame(&mut prompter, Key::Home, false);
        assert!(prompter.playback.last.is_none());
        assert_eq!(prompter.playback.progress, 0.);
    }
}

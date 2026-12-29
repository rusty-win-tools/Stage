use crate::board::{Book, MAX_SCENES, Scene};
use pulse_ui::{Palette, egui::*};

#[derive(Clone, Copy)]
pub enum Change {
    Create,
    Copy(usize),
    Rename(usize),
    Delete(usize),
}

pub struct Dialog {
    change: Change,
    name: String,
}

pub enum Action {
    Switch(usize),
    Edit(Dialog),
}

pub fn show(ui: &mut Ui, t: Palette, book: &Book) -> Option<Action> {
    let mut action = None;
    pulse_ui::header(ui, "Layouts", |ui| {
        ui.add_enabled_ui(book.scenes.len() < MAX_SCENES, |ui| {
            if pulse_ui::primary(ui, t, "+ New layout").clicked() {
                action = Some(Action::Edit(Dialog {
                    change: Change::Create,
                    name: String::new(),
                }));
            }
        });
    });
    ui.label(pulse_ui::small(t, "Ctrl+1…9 switches layouts, including on live output. Reconnect windows after restarting Stage."));
    ScrollArea::vertical().show(ui, |ui| {
        for (i, scene) in book.scenes.iter().enumerate() {
            ui.push_id(i, |ui| {
                pulse_ui::panel(ui, t, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(88., 50.), Sense::hover());
                        ui.painter().rect_filled(r, 4, t.surface);
                        for layer in &scene.layers {
                            let rect = layer.place.within(r).shrink(1.);
                            let color = if layer.enabled { t.accent } else { t.line };
                            ui.painter().rect_filled(rect, 2, color);
                            ui.painter().rect_stroke(
                                rect,
                                2,
                                Stroke::new(1_f32, t.panel),
                                StrokeKind::Inside,
                            );
                        }
                        ui.vertical(|ui| {
                            ui.set_width((ui.available_width() - 310.).max(100.));
                            ui.add(
                                Label::new(pulse_ui::section(format!(
                                    "{}  ·  {}",
                                    i + 1,
                                    scene.name
                                )))
                                .truncate(),
                            );
                            let count = scene.layers.iter().filter(|l| l.binding.is_some()).count();
                            ui.label(pulse_ui::small(
                                t,
                                format!("{count} / {} linked", scene.layers.len()),
                            ));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_enabled_ui(book.scenes.len() > 1, |ui| {
                                if pulse_ui::glyph_button(ui, "\u{e74d}", "Delete layout").clicked()
                                {
                                    action = Some(Action::Edit(Dialog {
                                        change: Change::Delete(i),
                                        name: scene.name.clone(),
                                    }));
                                }
                            });
                            if ui.button("Rename").clicked() {
                                action = Some(Action::Edit(Dialog {
                                    change: Change::Rename(i),
                                    name: scene.name.clone(),
                                }));
                            }
                            if ui
                                .add_enabled(book.scenes.len() < MAX_SCENES, Button::new("Copy"))
                                .clicked()
                            {
                                action = Some(Action::Edit(Dialog {
                                    change: Change::Copy(i),
                                    name: format!(
                                        "{} copy",
                                        scene.name.chars().take(43).collect::<String>()
                                    ),
                                }));
                            }
                            if ui
                                .button(if i == book.active {
                                    "Current"
                                } else {
                                    "Switch"
                                })
                                .clicked()
                            {
                                action = Some(Action::Switch(i));
                            }
                        });
                    });
                });
            });
        }
    });
    action
}

impl Dialog {
    pub fn deleting(&self) -> bool {
        matches!(self.change, Change::Delete(_))
    }

    pub fn show(&mut self, ctx: &Context, t: Palette, book: &mut Book) -> (bool, Option<usize>) {
        let mut switch = None;
        let title = if self.deleting() {
            "Delete layout?"
        } else {
            "Layout name"
        };
        let close = pulse_ui::dialog(ctx, t, title, |ui| {
            if let Change::Delete(index) = self.change {
                ui.label(format!(
                    "Delete “{}” and all its region settings?",
                    self.name
                ));
                return confirm(ui, t, || {
                    book.scenes.remove(index);
                    if book.active > index || book.active == book.scenes.len() {
                        book.active -= 1;
                    }
                    switch = Some(book.active);
                });
            }
            ui.add(
                TextEdit::singleline(&mut self.name)
                    .char_limit(48)
                    .desired_width(ui.available_width()),
            );
            let name = self.name.trim();
            let exists = book.scenes.iter().enumerate().any(|(i, s)| {
                !matches!(self.change, Change::Rename(n) if n == i)
                    && name.eq_ignore_ascii_case(&s.name)
            });
            if exists {
                ui.colored_label(t.warning, "Choose a different name.");
            }
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    return true;
                }
                if ui
                    .add_enabled(!exists && !name.is_empty(), Button::new("Save"))
                    .clicked()
                {
                    match self.change {
                        Change::Rename(i) => {
                            book.scenes[i].name = name.into();
                            return true;
                        }
                        Change::Create => book.scenes.push(Scene::new(name.into())),
                        Change::Copy(i) => book.scenes.push(Scene {
                            name: name.into(),
                            ..book.scenes[i].clone()
                        }),
                        Change::Delete(_) => return true,
                    }
                    switch = Some(book.scenes.len() - 1);
                    return true;
                }
                false
            })
            .inner
        });
        (close, switch)
    }
}

pub fn confirm(ui: &mut Ui, t: Palette, remove: impl FnOnce()) -> bool {
    ui.horizontal(|ui| {
        if ui.button("Cancel").clicked() {
            return true;
        }
        if ui.button(RichText::new("Remove").color(t.danger)).clicked() {
            remove();
            return true;
        }
        false
    })
    .inner
}

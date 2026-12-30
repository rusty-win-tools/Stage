use crate::{
    board::{Arrangement, Book, MAX_LAYERS, Scene, Spotlight},
    compose::SIZE,
    feed::Feeds,
    geometry::{Region, fit},
};
use pulse_ui::{Palette, egui::*};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub enum Action {
    Add,
    Edit(usize),
    Reconnect(usize),
    Duplicate(usize),
    Remove(usize),
    Raise(usize),
    Lower(usize),
    Spotlight(Spotlight),
}

#[derive(Default)]
pub struct Preview {
    pub feeds: Feeds,
    texture: Option<TextureHandle>,
}

impl Preview {
    pub fn update(&mut self, ctx: &Context, pixels: Arc<ColorImage>, feeds: Feeds) {
        self.feeds = feeds;
        if let Some(texture) = &mut self.texture {
            texture.set(pixels, TextureOptions::LINEAR);
        } else {
            self.texture = Some(ctx.load_texture("masked preview", pixels, TextureOptions::LINEAR));
        }
    }

    pub fn clear(&mut self) {
        self.feeds.clear();
        self.texture = None;
    }
}

struct Drag {
    index: usize,
    origin: Pos2,
    initial: Region,
    resize: bool,
}

#[derive(Default)]
pub struct Console {
    pub selected: usize,
    pub preview: Preview,
    snap: bool,
    drag: Option<Drag>,
}

impl Console {
    pub fn select(&mut self, index: usize) {
        self.selected = index;
        self.drag = None;
    }

    fn keys(&mut self, ctx: &Context, scene: &mut Scene) -> Option<Action> {
        ctx.input_mut(|input| {
            if input.consume_key(Modifiers::CTRL, Key::N) && scene.layers.len() < MAX_LAYERS {
                return Some(Action::Add);
            }
            let n = self.selected;
            let can_duplicate = scene.layers.len() < MAX_LAYERS;
            let layer = scene.layers.get_mut(n)?;
            if input.events.iter().any(|e| {
                matches!(
                    e,
                    Event::Key {
                        key: Key::S,
                        pressed: true,
                        repeat: false,
                        ..
                    }
                )
            }) {
                if input.consume_key(Modifiers::SHIFT, Key::S) {
                    return Some(Action::Spotlight(Spotlight::Toggle(n)));
                }
                if input.consume_key(Modifiers::NONE, Key::S) {
                    return Some(Action::Spotlight(Spotlight::Only(n)));
                }
            }
            if input.consume_key(Modifiers::NONE, Key::Enter) {
                return Some(Action::Edit(n));
            }
            if input.consume_key(Modifiers::NONE, Key::Delete) {
                return Some(Action::Remove(n));
            }
            if input.consume_key(Modifiers::CTRL, Key::D) && can_duplicate {
                return Some(Action::Duplicate(n));
            }
            for (key, delta) in [
                (Key::ArrowLeft, vec2(-1., 0.)),
                (Key::ArrowRight, vec2(1., 0.)),
                (Key::ArrowUp, vec2(0., -1.)),
                (Key::ArrowDown, vec2(0., 1.)),
            ] {
                let resize = input.consume_key(Modifiers::SHIFT, key);
                if resize || input.consume_key(Modifiers::NONE, key) {
                    layer.place = layer.place.drag(
                        delta * if self.snap { 0.05 } else { 0.01 },
                        resize,
                        self.snap,
                    );
                    scene.arrangement = Arrangement::Free;
                }
            }
            None
        })
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        t: Palette,
        book: &mut Book,
        shortcuts: bool,
    ) -> Option<Action> {
        let mut action = if shortcuts {
            self.keys(ui.ctx(), book.scene_mut())
        } else {
            None
        };
        ui.horizontal(|ui| {
            let before = book.active;
            ComboBox::from_id_salt("layout")
                .width((ui.available_width() - 413.).clamp(133., 260.))
                .selected_text(format!("{}  ·  {}", book.active + 1, book.scene().name))
                .truncate()
                .show_ui(ui, |ui| {
                    for (i, scene) in book.scenes.iter().enumerate() {
                        ui.selectable_value(
                            &mut book.active,
                            i,
                            format!("{}  ·  {}", i + 1, scene.name),
                        );
                    }
                });
            if before != book.active {
                action = None;
                self.select(0);
            }
            let scene = book.scene_mut();
            for (arrangement, label) in [
                (Arrangement::Grid, "Grid"),
                (Arrangement::Spotlight, "Lead"),
                (Arrangement::Inset, "Inset"),
            ] {
                if ui
                    .selectable_label(scene.arrangement == arrangement, label)
                    .clicked()
                {
                    scene.arrange(arrangement);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(scene.layers.len() < MAX_LAYERS, |ui| {
                    if pulse_ui::primary(ui, t, "+ Add source")
                        .on_hover_text("Ctrl+N")
                        .clicked()
                    {
                        action = Some(Action::Add);
                    }
                });
            });
        });
        let scene = book.scene_mut();
        if scene.layers.is_empty() {
            ui.add_space(24.);
            pulse_ui::empty(
                ui,
                t,
                "\u{e7f4}",
                "Prepare your first layout",
                "Select an app window, draw a crop and mask private areas. Share only Rusty Stage — Output. The separate output opens black until you choose Go live.",
            );
            ui.vertical_centered(|ui| {
                if pulse_ui::primary(ui, t, "Choose a window").clicked() {
                    action = Some(Action::Add);
                }
            });
            return action;
        }
        self.selected = self.selected.min(scene.layers.len() - 1);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding.x = 9.;
            let i = self.selected;
            let lit = scene.layers[i].spotlight;
            let count = scene.layers.iter().filter(|l| l.spotlight).count();
            if ui
                .button("Spotlight only")
                .on_hover_text("Keep this window bright and dim the others  (S)")
                .clicked()
            {
                action = Some(Action::Spotlight(Spotlight::Only(i)));
            }
            if ui
                .selectable_label(lit, if lit { "Exclude" } else { "Include" })
                .on_hover_text("Toggle this window in the spotlight  (Shift+S or Shift+click)")
                .clicked()
            {
                action = Some(Action::Spotlight(Spotlight::Toggle(i)));
            }
            ui.label("Dim others");
            ui.spacing_mut().slider_width = (ui.available_width() - 190.).clamp(82., 175.);
            ui.add(Slider::new(&mut scene.dimming, 0..=100).suffix("%"))
                .on_hover_text(
                    "Changes the preview and live output, not the source. Use masks for privacy.",
                );
            if ui
                .add_enabled(count > 0, Button::new(format!("Clear ({count})")))
                .on_hover_text("End spotlight and restore normal brightness for all regions")
                .clicked()
            {
                action = Some(Action::Spotlight(Spotlight::Clear));
            }
        });
        let right = (ui.available_width() * 0.29).clamp(219., 285.);
        let width = (ui.available_width() - right - 16.).max(160.);
        let height = ui.available_height();
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(width, height), Layout::top_down(Align::Min), |ui| {
                ui.set_width(width);
                self.canvas(ui, t, scene, &mut action);
            });
            ui.add_space(8.);
            ui.vertical(|ui| {
                ui.set_width(right);
                ScrollArea::vertical().id_salt("inspector").show(ui, |ui| {
                    self.inspector(ui, t, scene, &mut action);
                });
            });
        });
        action
    }

    fn canvas(&mut self, ui: &mut Ui, t: Palette, scene: &mut Scene, action: &mut Option<Action>) {
        ui.horizontal(|ui| {
            ui.label(pulse_ui::section("Layout preview"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.checkbox(&mut self.snap, "Snap")
                    .on_hover_text("Align to a 5% grid");
            });
        });
        let width = ui.available_width();
        let height = (ui.available_height() - 92.)
            .max(120.)
            .min(width * 9. / 16.);
        let (bounds, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let frame = fit(bounds, SIZE);
        let paint = ui.painter().with_clip_rect(frame);
        paint.rect_filled(frame, 0, Color32::BLACK);
        if let Some(texture) = &self.preview.texture {
            paint.image(
                texture.id(),
                frame,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
        }
        let total = scene.layers.len();
        for (i, layer) in scene.layers.iter_mut().enumerate() {
            if !layer.enabled {
                continue;
            }
            let r = layer.place.within(frame);
            let grip = Rect::from_min_max(r.max - vec2(20., 20.), r.max);
            let response = ui.interact(r, Id::new(("region", i)), Sense::click_and_drag());
            let resize = response.hover_pos().is_some_and(|p| grip.contains(p));
            let response = response.on_hover_cursor(if resize {
                CursorIcon::ResizeNwSe
            } else {
                CursorIcon::Grab
            });
            if response.clicked() || response.secondary_clicked() || response.drag_started() {
                self.selected = i;
            }
            if response.clicked() && ui.input(|input| input.modifiers.shift) {
                *action = Some(Action::Spotlight(Spotlight::Toggle(i)));
            } else if response.double_clicked() {
                *action = Some(Action::Edit(i));
            }
            if response.drag_started()
                && let Some(origin) = ui.input(|input| input.pointer.press_origin())
            {
                self.drag = Some(Drag {
                    index: i,
                    origin,
                    initial: layer.place,
                    resize: grip.contains(origin),
                });
            }
            if let Some(drag) = &self.drag
                && drag.index == i
                && let Some(p) = response.interact_pointer_pos()
            {
                layer.place =
                    drag.initial
                        .drag((p - drag.origin) / frame.size(), drag.resize, self.snap);
                scene.arrangement = Arrangement::Free;
            }
            if response.drag_stopped() {
                self.drag = None;
            }
            response.context_menu(|ui| {
                for (text, choice, enabled) in [
                    (
                        "Spotlight only",
                        Action::Spotlight(Spotlight::Only(i)),
                        true,
                    ),
                    (
                        if layer.spotlight {
                            "Exclude from spotlight"
                        } else {
                            "Include in spotlight"
                        },
                        Action::Spotlight(Spotlight::Toggle(i)),
                        true,
                    ),
                    ("Edit crop and masks", Action::Edit(i), true),
                    ("Connect another window", Action::Reconnect(i), true),
                    ("Duplicate region", Action::Duplicate(i), total < MAX_LAYERS),
                    ("Move forward", Action::Raise(i), i + 1 < total),
                    ("Move backward", Action::Lower(i), i > 0),
                    ("Remove region…", Action::Remove(i), true),
                ] {
                    if ui.add_enabled(enabled, Button::new(text)).clicked() {
                        *action = Some(choice);
                        ui.close();
                    }
                }
            });
            let r = layer.place.within(frame);
            let color = if layer.spotlight {
                t.series[0]
            } else if self.selected == i {
                t.accent
            } else {
                Color32::from_white_alpha(144)
            };
            paint.rect_stroke(
                r,
                0,
                Stroke::new(if self.selected == i { 2_f32 } else { 1. }, color),
                StrokeKind::Inside,
            );
            let tag = Rect::from_min_size(r.min, vec2(23., 22.)).intersect(r);
            paint.rect_filled(
                tag,
                3,
                if layer.spotlight {
                    t.series[0]
                } else if self.selected == i {
                    t.accent
                } else {
                    t.panel
                },
            );
            paint.text(
                tag.center(),
                Align2::CENTER_CENTER,
                i + 1,
                pulse_ui::bold(13.),
                if self.selected == i || layer.spotlight {
                    t.contrast
                } else {
                    t.ink
                },
            );
            let status = layer.status(&self.preview.feeds);
            if status != "Ready" && r.width() > 64. && r.height() > 50. {
                pulse_ui::text(
                    ui,
                    r.shrink(10.),
                    status,
                    pulse_ui::bold(13.),
                    Color32::WHITE,
                    Align::Center,
                );
            }
            let corner = Rect::from_min_max(r.max - vec2(12., 12.), r.max);
            paint.rect_filled(corner, 1, color);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding = vec2(7., 4.);
            ui.spacing_mut().item_spacing.x = 4.;
            for (i, layer) in scene.layers.iter().enumerate() {
                let label = if !layer.enabled {
                    format!("–{}", i + 1)
                } else if layer.spotlight {
                    format!("•{}", i + 1)
                } else {
                    (i + 1).to_string()
                };
                let hover = format!("{}  ·  {}", layer.label, layer.status(&self.preview.feeds));
                if ui
                    .selectable_label(self.selected == i, label)
                    .on_hover_text(hover)
                    .clicked()
                {
                    self.select(i);
                    if ui.input(|input| input.modifiers.shift) {
                        *action = Some(Action::Spotlight(Spotlight::Toggle(i)));
                    }
                }
            }
        });
        ui.add(
            Label::new(pulse_ui::small(
                t,
                "Shift+click to spotlight  ·  Drag to move  ·  Pull a corner to resize",
            ))
            .truncate(),
        );
    }

    fn inspector(
        &mut self,
        ui: &mut Ui,
        t: Palette,
        scene: &mut Scene,
        action: &mut Option<Action>,
    ) {
        ui.label(pulse_ui::section("Source"));
        ComboBox::from_id_salt("selection")
            .width(ui.available_width() - 8.)
            .selected_text(format!(
                "{}  ·  {}",
                self.selected + 1,
                scene.layers[self.selected].label
            ))
            .truncate()
            .show_ui(ui, |ui| {
                for (i, layer) in scene.layers.iter().enumerate() {
                    ui.selectable_value(
                        &mut self.selected,
                        i,
                        format!("{}  ·  {}", i + 1, layer.label),
                    );
                }
            });
        let i = self.selected;
        let n = scene.layers.len();
        let layer = &mut scene.layers[i];
        if let Some(binding) = &layer.binding {
            let text = &binding.source.title;
            ui.add(Label::new(pulse_ui::small(t, text)).truncate())
                .on_hover_text(text);
        }
        let status = layer.status(&self.preview.feeds);
        let tone = if status == "Ready" {
            t.accent
        } else {
            t.warning
        };
        ui.add(Label::new(RichText::new(status).color(tone)).truncate())
            .on_hover_text(status);
        ui.horizontal(|ui| {
            if ui
                .button("Crop & masks")
                .on_hover_text("Edit privately  (Enter)")
                .clicked()
            {
                *action = Some(Action::Edit(i));
            }
            if pulse_ui::glyph_button(ui, "\u{e74d}", "Remove region  (Delete)").clicked() {
                *action = Some(Action::Remove(i));
            }
        });
        if ui
            .button(if layer.binding.is_some() {
                "Reconnect"
            } else {
                "Choose window"
            })
            .clicked()
        {
            *action = Some(Action::Reconnect(i));
        }
        ui.horizontal(|ui| {
            ui.checkbox(&mut layer.enabled, "Visible");
            ui.label(pulse_ui::small(t, format!("{} masks", layer.masks.len())));
        });
        ui.horizontal(|ui| {
            for (icon, tip, command, enabled) in [
                ("\u{e72b}", "Move backward", Action::Lower(i), i > 0),
                ("\u{e72a}", "Move forward", Action::Raise(i), i + 1 < n),
                (
                    "\u{e8a7}",
                    "Duplicate region  (Ctrl+D)",
                    Action::Duplicate(i),
                    n < MAX_LAYERS,
                ),
            ] {
                ui.add_enabled_ui(enabled, |ui| {
                    if pulse_ui::glyph_button(ui, icon, tip).clicked() {
                        *action = Some(command);
                    }
                });
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(pulse_ui::section("Zoom"));
            if ui.small_button("Reset").clicked() {
                layer.zoom = 1.;
                layer.pan = [0.5; 2];
            }
        });
        ui.spacing_mut().slider_width = (ui.available_width() - 78.).max(75.);
        ui.add(
            Slider::new(&mut layer.zoom, 1.0..=6.0)
                .fixed_decimals(2)
                .suffix("×"),
        );
        if layer.zoom > 1. {
            for (j, name) in ["Pan left / right", "Pan up / down"].iter().enumerate() {
                ui.label(pulse_ui::small(t, *name));
                ui.add(Slider::new(&mut layer.pan[j], 0.0..=1.0).fixed_decimals(2));
            }
        }
    }
}

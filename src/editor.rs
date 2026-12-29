use crate::{
    board::{Binding, Layer, MAX_MASKS, Scene},
    feed::{Feed, Feeds},
    geometry::{Region, fit},
    source::Source,
};
use pulse_ui::{Palette, egui::*};
use std::sync::Arc;

#[derive(PartialEq)]
enum Tool {
    Crop,
    Mask,
}

pub struct Editor {
    pub draft: Layer,
    pub source: Source,
    pub replace: Option<usize>,
    tool: Tool,
    anchor: Option<Pos2>,
    dragging: Option<Region>,
    texture: Option<TextureHandle>,
    last: Option<Arc<ColorImage>>,
}

impl Editor {
    pub fn new(
        scene: &Scene,
        source: Source,
        replace: Option<usize>,
        duplicate: Option<usize>,
    ) -> Self {
        let mut draft = replace
            .or(duplicate)
            .map(|i| scene.layers[i].clone())
            .unwrap_or_else(|| Layer::new(format!("Region {}", scene.layers.len() + 1)));
        if duplicate.is_some() {
            draft.label = format!("Region {}", scene.layers.len() + 1);
        }
        draft.binding = None;
        for peer in scene.layers.iter().filter(|l| l.key() == Some(source.key)) {
            for mask in &peer.masks {
                if !draft.masks.contains(mask) {
                    draft.masks.push(*mask);
                }
            }
        }
        Self {
            draft,
            source,
            replace,
            tool: Tool::Crop,
            anchor: None,
            dragging: None,
            texture: None,
            last: None,
        }
    }

    fn image(&mut self, ui: &mut Ui, t: Palette, bounds: Rect, pixels: &Arc<ColorImage>) {
        if self
            .last
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(old, pixels))
        {
            if let Some(texture) = &mut self.texture {
                texture.set(pixels.clone(), TextureOptions::LINEAR);
            } else {
                self.texture = Some(ui.ctx().load_texture(
                    "private draft",
                    pixels.clone(),
                    TextureOptions::LINEAR,
                ));
            }
            self.last = Some(pixels.clone());
        }
        let rect = fit(bounds, pixels.size);
        let response = ui
            .interact(rect, "crop-tool".into(), Sense::drag())
            .on_hover_cursor(CursorIcon::Crosshair);
        if response.drag_started() {
            self.anchor = ui.input(|i| i.pointer.press_origin());
        }
        if let (Some(start), Some(end)) = (self.anchor, response.interact_pointer_pos()) {
            self.dragging = Region::selection(rect, start, end);
        }
        if response.drag_stopped() {
            if let Some(selection) = self.dragging.take() {
                if self.tool == Tool::Crop {
                    self.draft.crop = selection;
                    self.draft.zoom = 1.;
                    self.draft.pan = [0.5; 2];
                } else if self.draft.masks.len() < MAX_MASKS {
                    self.draft.masks.push(selection);
                }
            }
            self.anchor = None;
        }
        let paint = ui.painter();
        paint.image(
            self.texture.as_ref().unwrap().id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
        let crop = if self.tool == Tool::Crop {
            self.dragging.unwrap_or(self.draft.crop)
        } else {
            self.draft.crop
        };
        let focus = crop.within(rect);
        for r in [
            Rect::from_min_max(rect.min, pos2(rect.right(), focus.top())),
            Rect::from_min_max(pos2(rect.left(), focus.bottom()), rect.max),
            Rect::from_min_max(pos2(rect.left(), focus.top()), focus.left_bottom()),
            Rect::from_min_max(focus.right_top(), pos2(rect.right(), focus.bottom())),
        ] {
            paint.rect_filled(r, 0, Color32::from_black_alpha(164));
        }
        let draft_mask = self.dragging.filter(|_| self.tool == Tool::Mask);
        for mask in self.draft.masks.iter().chain(draft_mask.iter()) {
            let mask = mask.within(rect);
            paint.rect_filled(mask, 0, Color32::BLACK);
            paint.rect_stroke(mask, 0, Stroke::new(1.5_f32, t.warning), StrokeKind::Inside);
        }
        paint.rect_stroke(focus, 0, Stroke::new(2_f32, t.accent), StrokeKind::Inside);
        if self.draft.zoom > 1.
            && self.dragging.is_none()
            && let Some(zoom) = crop.zoom(self.draft.zoom, self.draft.pan)
        {
            paint.rect_stroke(
                zoom.within(rect),
                0,
                Stroke::new(1_f32, Color32::WHITE),
                StrokeKind::Inside,
            );
        }
    }

    pub fn show(&mut self, ctx: &Context, t: Palette, feeds: &Feeds) -> Option<bool> {
        let mut apply = false;
        let feed = feeds.get(&self.source.key).unwrap_or(&Feed::Connecting);
        let image = feed
            .image()
            .filter(|frame| frame.window == frame.pixels.size);
        let modal = Modal::new("source-editor".into())
            .frame(pulse_ui::card(t))
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 92.).min(940.));
                ui.horizontal(|ui| {
                    ui.label(pulse_ui::section("Private preview"));
                    ui.label("Label");
                    ui.add(
                        TextEdit::singleline(&mut self.draft.label)
                            .char_limit(64)
                            .desired_width(ui.available_width() - 8.),
                    );
                });
                ui.add(
                    Label::new(pulse_ui::small(
                        t,
                        format!("{}  ·  {}", self.source.app, self.source.title),
                    ))
                    .truncate(),
                );
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tool, Tool::Crop, "Crop");
                    ui.add_enabled_ui(self.draft.masks.len() < MAX_MASKS, |ui| {
                        ui.selectable_value(&mut self.tool, Tool::Mask, "Draw mask");
                    });
                    if ui
                        .add_enabled(!self.draft.masks.is_empty(), Button::new("Undo mask"))
                        .clicked()
                    {
                        self.draft.masks.pop();
                    }
                    if ui.button("Whole window").clicked() {
                        self.draft.crop = Region::FULL;
                        self.draft.zoom = 1.;
                        self.draft.pan = [0.5; 2];
                    }
                    pulse_ui::badge(
                        ui,
                        t,
                        &format!("{} / {MAX_MASKS} masks", self.draft.masks.len()),
                    );
                });
                let text = if self.draft.masks.len() > MAX_MASKS {
                    "This connection combines too many masks. Remove extras or cancel."
                } else if self.tool == Tool::Mask {
                    "Drag to black out an area in every crop of this window in this layout."
                } else {
                    "Drag to set a crop and reset zoom. Masks stay anchored to the source."
                };
                ui.label(text);
                let size = vec2(
                    ui.available_width(),
                    (ctx.content_rect().height() - 315.).clamp(120., 570.),
                );
                let (bounds, _) = ui.allocate_exact_size(size, Sense::hover());
                ui.painter().rect_filled(bounds, 8, t.base);
                let mut valid = false;
                if let Some(frame) = image {
                    self.image(ui, t, bounds, &frame.pixels);
                    valid = self
                        .draft
                        .crop
                        .zoom(self.draft.zoom, self.draft.pan)
                        .and_then(|crop| crop.pixels(frame.window, false))
                        .is_some()
                        && !self.draft.label.trim().is_empty()
                        && self.draft.masks.len() <= MAX_MASKS;
                } else {
                    let text = if feed.image().is_some() {
                        "Loading full window…"
                    } else {
                        feed.label()
                    };
                    pulse_ui::text(
                        ui,
                        bounds.shrink(12.),
                        text,
                        pulse_ui::bold(15.),
                        t.sub,
                        Align::Center,
                    );
                }
                let mut cancel = false;
                ui.horizontal(|ui| {
                    if let Some(frame) = image
                        && let Some(p) = self.draft.crop.pixels(frame.window, false)
                    {
                        ui.label(pulse_ui::small(
                            t,
                            format!("{} × {} px  ·  {:.1}× zoom", p.w, p.h, self.draft.zoom),
                        ));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled_ui(valid, |ui| {
                            apply = pulse_ui::primary(ui, t, "Apply to layout").clicked();
                        });
                        cancel = ui.button("Cancel").clicked();
                    });
                });
                cancel
            });
        if apply && let Some(frame) = image {
            self.draft.binding = Some(Binding {
                source: self.source.clone(),
                approved_size: frame.window,
            });
        }
        (apply || modal.inner || modal.should_close()).then_some(apply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{board::synthetic, wgc::Image};

    #[test]
    fn editor_drag_changes_only_draft_until_explicit_apply() {
        let ctx = Context::default();
        let t = Palette::new(false, "Stage");
        pulse_ui::fonts(&ctx);
        t.apply(&ctx, false);
        let mut scene = Scene::new("Layout".into());
        let layer = synthetic(7, [160, 90]);
        let source = layer.binding.as_ref().unwrap().source.clone();
        scene.commit(layer, None);
        let image = Image {
            window: [160, 90],
            area: Region::FULL.pixels([160, 90], true).unwrap(),
            pixels: Arc::new(ColorImage::filled([160, 90], Color32::RED)),
        };
        let feeds = Feeds::from([(source.key, Feed::Live(image))]);
        let mut editor = Editor::new(&scene, source, Some(0), None);
        let frame = |editor: &mut Editor, events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(860., 540.))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                editor.show(ctx, t, &feeds);
            });
            ctx.read_response("crop-tool".into()).unwrap().rect
        };
        frame(&mut editor, vec![]);
        let r = frame(&mut editor, vec![]);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for (tool, size) in [(Tool::Crop, 0.4), (Tool::Mask, 0.1)] {
            editor.tool = tool;
            let start = r.center() - r.size() * size;
            let end = r.center() + r.size() * size;
            frame(
                &mut editor,
                vec![Event::PointerMoved(start), button(start, true)],
            );
            frame(&mut editor, vec![Event::PointerMoved(end)]);
            frame(&mut editor, vec![button(end, false)]);
        }
        assert_ne!(editor.draft.crop, Region::FULL);
        assert_eq!(editor.draft.masks.len(), 1);
        assert!(editor.draft.masks[0].left > editor.draft.crop.left);
        assert_eq!(scene.layers[0].crop, Region::FULL);
        assert!(scene.layers[0].masks.is_empty());
    }
}

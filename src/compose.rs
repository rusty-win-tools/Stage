use crate::{
    board::{Layer, Scene},
    feed::Feeds,
    geometry::Pixels,
};
use pulse_ui::egui::{Color32, ColorImage};
use std::sync::Arc;

pub const SIZE: [usize; 2] = [1280, 720];

/// Only the finished, opaque composition can cross into the output window.
pub struct Surface {
    pub size: [usize; 2],
    pub bgra: Vec<u32>,
}

pub struct Composition {
    pub preview: Arc<ColorImage>,
    pub output: Arc<Surface>,
}

pub fn compose(scene: &Scene, feeds: &Feeds, size: [usize; 2]) -> Composition {
    let mut pixels = ColorImage::filled(size, Color32::BLACK);
    let active = scene.layers.iter().any(|l| l.spotlight && l.enabled);
    for layer in scene.layers.iter().filter(|l| l.enabled) {
        let dim = if active && !layer.spotlight {
            scene.dimming
        } else {
            0
        };
        draw_layer(&mut pixels, layer, feeds, dim);
    }
    let bgra = pixels
        .pixels
        .iter()
        .map(|c| u32::from_le_bytes([c.b(), c.g(), c.r(), 255]))
        .collect();
    Composition {
        preview: Arc::new(pixels),
        output: Arc::new(Surface { size, bgra }),
    }
}

fn clear(image: &mut ColorImage, rect: Pixels) {
    for y in rect.y..rect.y + rect.h {
        let start = y * image.size[0] + rect.x;
        image.pixels[start..start + rect.w].fill(Color32::BLACK);
    }
}

fn draw_layer(out: &mut ColorImage, layer: &Layer, feeds: &Feeds, dim: u8) {
    let Some(slot) = layer.place.pixels(out.size, true) else {
        return;
    };
    // Even offline insets occlude the layers below them.
    clear(out, slot);
    if dim >= 100 {
        return;
    }
    let Ok(image) = layer.image(feeds) else {
        return;
    };
    let Some(src) = layer
        .crop
        .zoom(layer.zoom, layer.pan)
        .and_then(|crop| crop.pixels(image.window, false))
    else {
        return;
    };
    let dest = slot.fit([src.w, src.h]);
    let ox = src.x - image.area.x;
    let oy = src.y - image.area.y;
    let columns: Vec<_> = (0..dest.w)
        .map(|x| ox + (2 * x + 1) * src.w / (2 * dest.w))
        .collect();
    let scale = |value: u8| ((u16::from(value) * u16::from(100 - dim) + 50) / 100) as u8;
    for y in 0..dest.h {
        let row = (oy + (2 * y + 1) * src.h / (2 * dest.h)) * image.area.w;
        let start = (dest.y + y) * out.size[0] + dest.x;
        let line = &mut out.pixels[start..start + dest.w];
        for (pixel, &x) in line.iter_mut().zip(&columns) {
            let c = image.pixels.pixels[row + x];
            *pixel = if dim == 0 {
                c
            } else {
                Color32::from_rgb(scale(c.r()), scale(c.g()), scale(c.b()))
            };
        }
    }
    for region in &layer.masks {
        let Some(mask) = region.pixels(image.window, true) else {
            clear(out, slot);
            return;
        };
        if let Some(rect) = project_mask(mask, src, dest) {
            clear(out, rect);
        }
    }
}

fn project_mask(mask: Pixels, crop: Pixels, dest: Pixels) -> Option<Pixels> {
    let left = mask.x.max(crop.x);
    let top = mask.y.max(crop.y);
    let right = (mask.x + mask.w).min(crop.x + crop.w);
    let bottom = (mask.y + mask.h).min(crop.y + crop.h);
    if left >= right || top >= bottom {
        return None;
    }
    // Cover every touched output pixel, even at fractional downscale boundaries.
    let x = (left - crop.x) * dest.w / crop.w;
    let y = (top - crop.y) * dest.h / crop.h;
    let w = ((right - crop.x) * dest.w).div_ceil(crop.w) - x;
    let h = ((bottom - crop.y) * dest.h).div_ceil(crop.h) - y;
    Some(Pixels {
        x: dest.x + x,
        y: dest.y + y,
        w,
        h,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        board::{Arrangement, Spotlight, synthetic},
        feed::Feed,
        geometry::Region,
        source::Key,
        wgc::Image,
    };

    fn feed(size: [usize; 2], pixels: Vec<Color32>) -> Feed {
        Feed::Live(Image {
            window: size,
            area: Region::FULL.pixels(size, true).unwrap(),
            pixels: Arc::new(ColorImage::new(size, pixels)),
        })
    }

    #[test]
    fn spotlight_dims_the_composite_not_feeds_or_geometry_and_keeps_masks_black() {
        let source = Color32::from_rgb(240, 180, 90);
        let feeds = Feeds::from([
            (Key::synthetic(1), feed([2, 1], vec![source; 2])),
            (Key::synthetic(2), feed([2, 1], vec![Color32::RED; 2])),
        ]);
        let mut scene = Scene::new("Talk".into());
        let mut first = synthetic(1, [2, 1]);
        first.masks.push(Region {
            right: 0.5,
            ..Region::FULL
        });
        scene.commit(first, None);
        scene.commit(synthetic(2, [2, 1]), None);
        let original = scene.clone();
        let before = compose(&scene, &feeds, [4, 1]).output;
        scene.spotlight(Spotlight::Only(1));
        scene.dimming = 50;
        let frame = compose(&scene, &feeds, [4, 1]);
        assert_eq!(
            frame.output.bgra,
            [0xff000000, 0xff785a2d, 0xffff0000, 0xffff0000]
        );
        assert_eq!(frame.preview.pixels[1], Color32::from_rgb(120, 90, 45));
        scene.dimming = 100;
        assert_eq!(compose(&scene, &feeds, [4, 1]).output.bgra[1], 0xff000000);
        scene.spotlight(Spotlight::Toggle(0));
        assert_eq!(compose(&scene, &feeds, [4, 1]).output.bgra, before.bgra);
        scene.spotlight(Spotlight::Only(0));
        scene.dimming = 0;
        assert_eq!(compose(&scene, &feeds, [4, 1]).output.bgra, before.bgra);
        scene.dimming = 80;
        scene.spotlight(Spotlight::Clear);
        assert_eq!(scene.layers, original.layers);
        assert_eq!(compose(&scene, &feeds, [4, 1]).output.bgra, before.bgra);
    }

    #[test]
    fn only_selected_crops_go_to_both_outputs() {
        let size = [4, 2];
        let feeds = Feeds::from([
            (
                Key::synthetic(1),
                feed(
                    size,
                    [Color32::RED, Color32::RED, Color32::BLUE, Color32::BLUE].repeat(2),
                ),
            ),
            (Key::synthetic(2), feed(size, vec![Color32::GREEN; 8])),
            (Key::synthetic(3), feed(size, vec![Color32::YELLOW; 8])),
        ]);
        let mut scene = Scene::new("Review".into());
        let mut first = synthetic(1, size);
        first.crop.left = 0.5;
        scene.commit(first, None);
        let mut second = synthetic(2, size);
        second.crop.right = 0.5;
        scene.commit(second, None);
        let composition = compose(&scene, &feeds, size);
        assert_eq!(
            composition.preview.pixels,
            [Color32::BLUE, Color32::BLUE, Color32::GREEN, Color32::GREEN].repeat(2)
        );
        assert_eq!(
            composition.output.bgra,
            [0xff0000ff, 0xff0000ff, 0xff00ff00, 0xff00ff00].repeat(2)
        );
    }

    #[test]
    fn mask_follows_zoom_and_pan_instead_of_canvas_coordinates() {
        let mut scene = Scene::new("Zoom".into());
        let mut layer = synthetic(1, [8, 4]);
        layer.zoom = 2.;
        layer.pan = [1., 1.];
        layer.masks.push(Region {
            left: 0.63,
            right: 0.74,
            top: 0.5,
            bottom: 1.,
        });
        scene.commit(layer, None);
        let feeds = Feeds::from([(Key::synthetic(1), feed([8, 4], vec![Color32::RED; 32]))]);
        let out = compose(&scene, &feeds, [6, 3]);
        assert_eq!(
            out.preview.pixels,
            [
                Color32::RED,
                Color32::BLACK,
                Color32::BLACK,
                Color32::RED,
                Color32::RED,
                Color32::RED
            ]
            .repeat(3)
        );
        assert_eq!(out.output.bgra[1], 0xff000000);
        assert_eq!(out.output.bgra[2], 0xff000000);
        scene.layers[0].pan = [0., 0.];
        assert!(
            compose(&scene, &feeds, [6, 3])
                .preview
                .pixels
                .iter()
                .all(|c| *c == Color32::RED)
        );
    }

    #[test]
    fn unavailable_top_layer_blacks_its_slot_and_never_substitutes_a_feed() {
        let mut scene = Scene::new("Overlap".into());
        scene.commit(synthetic(1, [2, 2]), None);
        scene.commit(synthetic(2, [2, 2]), None);
        scene.arrangement = Arrangement::Free;
        scene.layers[0].place = Region::FULL;
        scene.layers[1].place = Region {
            left: 0.5,
            top: 0.5,
            ..Region::FULL
        };
        let mut feeds = Feeds::from([
            (Key::synthetic(1), feed([2, 2], vec![Color32::GREEN; 4])),
            (Key::synthetic(2), Feed::Offline("Closed".into())),
        ]);
        let output = compose(&scene, &feeds, [2, 2]);
        assert_eq!(
            output.preview.pixels,
            [
                Color32::GREEN,
                Color32::GREEN,
                Color32::GREEN,
                Color32::BLACK
            ]
        );
        feeds.remove(&Key::synthetic(1));
        assert!(
            compose(&scene, &feeds, [2, 2])
                .output
                .bgra
                .iter()
                .all(|c| *c == 0xff000000)
        );
    }

    #[test]
    fn cropped_gpu_readback_and_letterbox_do_not_reveal_outside_pixels() {
        let mut scene = Scene::new("Partial texture".into());
        let mut layer = synthetic(1, [8, 8]);
        layer.crop = Region {
            left: 0.5,
            top: 0.25,
            right: 1.,
            bottom: 0.5,
        };
        scene.commit(layer, None);
        let feeds = Feeds::from([(
            Key::synthetic(1),
            Feed::Live(Image {
                window: [8, 8],
                area: Pixels {
                    x: 3,
                    y: 2,
                    w: 5,
                    h: 2,
                },
                pixels: Arc::new(ColorImage::new(
                    [5, 2],
                    [
                        Color32::RED,
                        Color32::BLUE,
                        Color32::BLUE,
                        Color32::BLUE,
                        Color32::BLUE,
                    ]
                    .repeat(2),
                )),
            }),
        )]);
        let result = compose(&scene, &feeds, [4, 4]);
        assert!(!result.preview.pixels.contains(&Color32::RED));
        assert_eq!(&result.preview.pixels[4..12], &[Color32::BLUE; 8]);
        assert_eq!(&result.preview.pixels[..4], &[Color32::BLACK; 4]);
        assert_eq!(&result.preview.pixels[12..], &[Color32::BLACK; 4]);
    }
}

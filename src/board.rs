use crate::{
    feed::{Feeds, Targets},
    geometry::Region,
    source::{Key, Source},
    wgc::Image,
};
use serde::{Deserialize, Serialize};

pub const MAX_LAYERS: usize = 8;
pub const MAX_MASKS: usize = 16;
pub const MAX_SCENES: usize = 9;

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub source: Source,
    pub approved_size: [usize; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    #[serde(skip)]
    pub binding: Option<Binding>,
    pub label: String,
    pub crop: Region,
    pub place: Region,
    pub masks: Vec<Region>,
    pub zoom: f32,
    pub pan: [f32; 2],
    pub enabled: bool,
    #[serde(default)]
    pub spotlight: bool,
}

impl Layer {
    pub fn new(label: String) -> Self {
        Self {
            binding: None,
            label,
            crop: Region::FULL,
            place: Region::FULL,
            masks: vec![],
            zoom: 1.,
            pan: [0.5; 2],
            enabled: true,
            spotlight: false,
        }
    }

    pub fn key(&self) -> Option<Key> {
        self.binding.as_ref().map(|b| b.source.key)
    }

    pub fn image<'a>(&self, feeds: &'a Feeds) -> Result<&'a Image, &'a str> {
        if !self.enabled {
            return Err("Hidden");
        }
        let binding = self.binding.as_ref().ok_or("Choose a window")?;
        let feed = feeds.get(&binding.source.key).ok_or("Connecting…")?;
        let Some(image) = feed.image() else {
            return Err(feed.label());
        };
        if image.window != binding.approved_size {
            return Err("Size changed · review crop");
        }
        let Some(crop) = self
            .crop
            .zoom(self.zoom, self.pan)
            .and_then(|r| r.pixels(image.window, false))
        else {
            return Err("Crop too small");
        };
        if !image.area.includes(crop) {
            return Err("Updating…");
        }
        Ok(image)
    }

    pub fn status<'a>(&self, feeds: &'a Feeds) -> &'a str {
        match self.image(feeds) {
            Ok(_) => "Ready",
            Err(message) => message,
        }
    }

    fn valid(&self) -> bool {
        !self.label.trim().is_empty()
            && self.label.chars().count() <= 64
            && self.place.valid()
            && self.crop.zoom(self.zoom, self.pan).is_some()
            && self.masks.len() <= MAX_MASKS
            && self.masks.iter().all(|r| r.valid())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Arrangement {
    Grid,
    Spotlight,
    Inset,
    Free,
}

#[derive(Clone, Copy)]
pub enum Spotlight {
    Only(usize),
    Toggle(usize),
    Clear,
}

fn default_dimming() -> u8 {
    65
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub name: String,
    pub layers: Vec<Layer>,
    pub arrangement: Arrangement,
    #[serde(default = "default_dimming")]
    pub dimming: u8,
}

impl Scene {
    pub fn new(name: String) -> Self {
        Self {
            name,
            layers: vec![],
            arrangement: Arrangement::Grid,
            dimming: default_dimming(),
        }
    }

    pub fn spotlight(&mut self, change: Spotlight) {
        let (index, solo) = match change {
            Spotlight::Only(i) => (i, true),
            Spotlight::Toggle(i) => (i, false),
            Spotlight::Clear => {
                for layer in &mut self.layers {
                    layer.spotlight = false;
                }
                return;
            }
        };
        let selected = &self.layers[index];
        let key = selected.key();
        let lit = solo || !selected.spotlight;
        for (i, layer) in self.layers.iter_mut().enumerate() {
            if i == index || (key.is_some() && layer.key() == key) {
                layer.spotlight = lit;
            } else if solo {
                layer.spotlight = false;
            }
        }
    }

    pub fn targets(&self) -> Targets {
        self.layers
            .iter()
            .filter(|layer| layer.enabled)
            .filter_map(|layer| Some((layer.key()?, layer.crop)))
            .collect()
    }

    pub fn same_permissions(&self, other: &Self) -> bool {
        self.layers.len() == other.layers.len()
            && self.layers.iter().zip(&other.layers).all(|(a, b)| {
                a.binding == b.binding
                    && a.enabled == b.enabled
                    && a.crop == b.crop
                    && a.masks == b.masks
            })
    }

    pub fn arrange(&mut self, arrangement: Arrangement) {
        self.arrangement = arrangement;
        let n = self.layers.len();
        for (i, layer) in self.layers.iter_mut().enumerate() {
            layer.place = match arrangement {
                Arrangement::Free => layer.place,
                _ if n == 1 => Region::FULL,
                Arrangement::Grid => Region::cell(i, n),
                Arrangement::Spotlight if i == 0 => Region {
                    right: 0.72,
                    ..Region::FULL
                },
                Arrangement::Spotlight => Region {
                    left: 0.72,
                    right: 1.,
                    top: (i - 1) as f32 / (n - 1) as f32,
                    bottom: i as f32 / (n - 1) as f32,
                },
                Arrangement::Inset if i == 0 => Region::FULL,
                Arrangement::Inset => {
                    let right = 0.97 - ((i - 1) % 3) as f32 * 0.31;
                    let bottom = 0.96 - ((i - 1) / 3) as f32 * 0.31;
                    Region {
                        left: right - 0.28,
                        top: bottom - 0.28,
                        right,
                        bottom,
                    }
                }
            };
        }
    }

    pub fn commit(&mut self, mut layer: Layer, replace: Option<usize>) -> usize {
        // Make it impossible for another crop of the same window to bypass a mask.
        if let Some(key) = layer.key() {
            for peer in self.layers.iter_mut().filter(|l| l.key() == Some(key)) {
                peer.masks.clone_from(&layer.masks);
                layer.spotlight = peer.spotlight;
            }
        }
        if let Some(index) = replace {
            self.layers[index] = layer;
            return index;
        }
        let index = self.layers.len();
        if self.arrangement == Arrangement::Free {
            let p = 0.06 * index as f32;
            layer.place = Region {
                left: p,
                top: p,
                right: p + 0.5,
                bottom: p + 0.5,
            };
        }
        self.layers.push(layer);
        self.arrange(self.arrangement);
        index
    }

    pub fn remove(&mut self, index: usize) {
        self.layers.remove(index);
        self.arrange(self.arrangement);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Book {
    version: u8,
    pub active: usize,
    pub scenes: Vec<Scene>,
}

impl Default for Book {
    fn default() -> Self {
        Self {
            version: 1,
            active: 0,
            scenes: vec![Scene::new("Main".into())],
        }
    }
}

impl Book {
    pub fn scene(&self) -> &Scene {
        &self.scenes[self.active]
    }

    pub fn scene_mut(&mut self) -> &mut Scene {
        &mut self.scenes[self.active]
    }

    pub fn valid(&self) -> bool {
        self.version == 1
            && self.active < self.scenes.len()
            && self.scenes.len() <= MAX_SCENES
            && self.scenes.iter().all(|scene| {
                !scene.name.trim().is_empty()
                    && scene.name.chars().count() <= 48
                    && scene.dimming <= 100
                    && scene.layers.len() <= MAX_LAYERS
                    && scene.layers.iter().all(Layer::valid)
            })
    }
}

#[cfg(test)]
pub fn synthetic(id: isize, size: [usize; 2]) -> Layer {
    Layer {
        binding: Some(Binding {
            source: Source {
                key: Key::synthetic(id),
                app: "Synthetic".into(),
                title: "Private title".into(),
            },
            approved_size: size,
        }),
        ..Layer::new(format!("Region {id}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{feed::Feed, geometry::Pixels};
    use pulse_ui::egui::{Color32, ColorImage};
    use std::sync::Arc;

    #[test]
    fn spotlight_tracks_the_same_window_through_copies_and_reordering() {
        let mut scene = Scene::new("Demo".into());
        scene.commit(synthetic(1, [4, 2]), None);
        scene.commit(synthetic(2, [4, 2]), None);
        scene.spotlight(Spotlight::Only(0));
        scene.commit(synthetic(1, [4, 2]), None);
        assert!(scene.layers[2].spotlight);
        scene.layers.swap(0, 1);
        scene.spotlight(Spotlight::Toggle(0));
        assert!(scene.layers.iter().all(|layer| layer.spotlight));
        scene.spotlight(Spotlight::Toggle(2));
        assert!(scene.layers[0].spotlight);
        assert!(!scene.layers[1].spotlight && !scene.layers[2].spotlight);
        scene.remove(0);
        assert!(scene.layers.iter().all(|layer| !layer.spotlight));
    }

    #[test]
    fn old_layouts_open_undimmed_and_new_settings_never_restore_capture() {
        let mut book = Book::default();
        book.scene_mut().commit(synthetic(42, [2, 2]), None);
        let mut old = serde_json::to_value(&book).unwrap();
        let scene = &mut old["scenes"][0];
        scene.as_object_mut().unwrap().remove("dimming");
        scene["layers"][0]
            .as_object_mut()
            .unwrap()
            .remove("spotlight");
        book.scene_mut().layers[0].binding = None;
        assert_eq!(serde_json::from_value::<Book>(old).unwrap(), book);
        book.scene_mut().dimming = 82;
        book.scene_mut().spotlight(Spotlight::Only(0));
        let restored: Book = serde_json::from_slice(&serde_json::to_vec(&book).unwrap()).unwrap();
        assert_eq!(restored, book);
        assert!(restored.scene().targets().is_empty());
        book.scene_mut().dimming = 101;
        assert!(!book.valid());
    }

    #[test]
    fn persisted_layout_keeps_edits_but_cannot_recapture() {
        let mut book = Book::default();
        let scene = book.scene_mut();
        let mut layer = synthetic(10, [12, 8]);
        layer.crop.left = 0.25;
        layer.zoom = 2.;
        layer.masks.push(Region {
            right: 0.5,
            ..Region::FULL
        });
        scene.commit(layer, None);
        scene.commit(synthetic(11, [8, 4]), None);
        scene.arrange(Arrangement::Inset);
        let encoded = serde_json::to_string(&book).unwrap();
        assert!(!encoded.contains("Private title") && !encoded.contains("hwnd"));
        let restored: Book = serde_json::from_str(&encoded).unwrap();
        assert!(restored.valid());
        assert!(restored.scene().targets().is_empty());
        let layer = &restored.scene().layers[0];
        assert_eq!(layer.zoom, 2.);
        assert_eq!(layer.crop.left, 0.25);
        assert_eq!(layer.masks.len(), 1);
        assert_eq!(
            restored.scene().layers[1].place,
            book.scene().layers[1].place
        );
        book.scene_mut().layers[0].masks[0].right = 1.2;
        assert!(!book.valid());
    }

    #[test]
    fn resized_or_minimized_inputs_cannot_reuse_live_pixels() {
        let layer = synthetic(42, [3, 3]);
        let key = layer.key().unwrap();
        let mut feeds = Feeds::from([(
            key,
            Feed::Live(Image {
                window: [4, 4],
                area: Pixels {
                    x: 0,
                    y: 0,
                    w: 4,
                    h: 4,
                },
                pixels: Arc::new(ColorImage::filled([4, 4], Color32::RED)),
            }),
        )]);
        assert!(layer.image(&feeds).is_err());
        feeds.insert(key, Feed::Offline("Minimized".into()));
        assert_eq!(layer.status(&feeds), "Minimized");
    }

    #[test]
    fn editing_masks_restricts_other_regions_in_same_layout() {
        let mut scene = Scene::new("Presentation".into());
        let mut layer = synthetic(4, [8, 6]);
        scene.commit(layer.clone(), None);
        let before = scene.clone();
        layer.masks.push(Region::FULL);
        scene.commit(layer, None);
        assert_eq!(scene.layers[0].masks, vec![Region::FULL]);
        assert!(!scene.same_permissions(&before));
        let mut arranged = scene.clone();
        arranged.arrange(Arrangement::Spotlight);
        assert!(scene.same_permissions(&arranged));
        assert_ne!(scene.layers[0].place, arranged.layers[0].place);
    }
}

use super::Draft;
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rusty_stage_engine::{
    board::Scene,
    compose::{SIZE, Surface, compose},
    feed::{Feed, Feeds, Targets, Worker},
    output::Publisher,
    wgc::Image,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Default)]
struct Frame {
    revision: u64,
    sequence: u64,
    feeds: Feeds,
    surface: Option<Arc<Surface>>,
    reviewed: bool,
    publisher: Option<Publisher>,
}

pub(super) struct Capture {
    worker: Worker<(u64, Option<Scene>)>,
    latest: Arc<Mutex<Frame>>,
}

fn ready(scene: &Scene, feeds: &Feeds) -> bool {
    scene.layers.iter().any(|l| l.enabled)
        && scene
            .layers
            .iter()
            .filter(|l| l.enabled)
            .all(|l| l.image(feeds).is_ok())
}

fn full(image: &Image) -> bool {
    image.window == image.pixels.size && image.area.x == 0 && image.area.y == 0
}

fn thumbnail([w, h]: [usize; 2], pixel: impl Fn(usize) -> [u8; 4]) -> Value {
    let scale = (800.0 / w as f32).min(450.0 / h as f32).min(1.);
    let width = (w as f32 * scale).round().max(1.) as usize;
    let height = (h as f32 * scale).round().max(1.) as usize;
    let mut bytes = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let row = y * h / height * w;
        for x in 0..width {
            bytes.extend_from_slice(&pixel(row + x * w / width));
        }
    }
    json!({"width":width,"height":height,"bgra":STANDARD.encode(bytes)})
}

impl Capture {
    pub(super) fn new() -> Result<Self> {
        let latest = Arc::new(Mutex::new(Frame::default()));
        let state = latest.clone();
        let worker = Worker::new(move |(revision, scene): &(u64, Option<Scene>), feeds| {
            // Draft pixels are available only to the private editor. Only a
            // completed, masked, opaque composition can reach the publisher.
            let surface = scene.as_ref().map(|s| compose(s, &feeds, SIZE).output);
            let mut frame = state.lock().unwrap_or_else(|e| e.into_inner());
            if frame.revision != *revision {
                return;
            }
            if let (Some(output), Some(image)) = (&frame.publisher, &surface) {
                output.publish(*revision, image.clone());
            }
            frame.sequence += 1;
            frame.surface = surface;
            frame.feeds = feeds;
        })?;
        Ok(Self { worker, latest })
    }

    fn lock(&self) -> MutexGuard<'_, Frame> {
        self.latest.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn submit(
        &mut self,
        revision: u64,
        scene: Option<Scene>,
        targets: Targets,
        publisher: Option<Publisher>,
    ) {
        *self.lock() = Frame {
            revision,
            publisher: scene.is_some().then_some(publisher).flatten(),
            ..Default::default()
        };
        self.worker.submit((revision, scene), targets);
    }

    pub(super) fn draft_size(&self, draft: &Draft) -> Option<[usize; 2]> {
        let latest = self.lock();
        latest
            .feeds
            .get(&draft.source.key)?
            .image()
            .filter(|img| full(img))
            .map(|img| img.window)
    }

    pub(super) fn arm(&self, scene: &Scene, output: &Publisher) -> Result<()> {
        let mut latest = self.lock();
        ensure!(
            latest.reviewed && ready(scene, &latest.feeds),
            "Review the preview. Reconnect, review or hide unavailable regions."
        );
        let image = latest
            .surface
            .clone()
            .context("Wait for the layout preview.")?;
        output.publish(latest.revision, image);
        latest.publisher = Some(output.clone());
        Ok(())
    }

    pub(super) fn preview(
        &self,
        previous: Option<u64>,
        draft: Option<&Draft>,
        scene: &Scene,
    ) -> Option<Value> {
        let (sequence, feeds, surface, can_present) = {
            let mut latest = self.lock();
            if Some(latest.sequence) == previous {
                return None;
            }
            let can_present =
                draft.is_none() && latest.surface.is_some() && ready(scene, &latest.feeds);
            latest.reviewed = can_present;
            (
                latest.sequence,
                latest.feeds.clone(),
                latest.surface.clone(),
                can_present,
            )
        };
        if let Some(draft) = draft {
            let feed = feeds.get(&draft.source.key).unwrap_or(&Feed::Connecting);
            let frame = feed.image().filter(|img| full(img));
            let image = frame.map(|img| {
                thumbnail(img.window, |i| {
                    let c = img.pixels.pixels[i];
                    [c.b(), c.g(), c.r(), 255]
                })
            });
            return Some(
                json!({"sequence":sequence,"status":feed.label(),"size":frame.map(|i|i.window),"image":image}),
            );
        }
        let rows: Vec<_> = scene.layers.iter().map(|l| l.status(&feeds)).collect();
        let image = surface.map(|s| thumbnail(s.size, |i| s.bgra[i].to_le_bytes()));
        Some(json!({"sequence":sequence,"rows":rows,"image":image,"ready":can_present}))
    }
}

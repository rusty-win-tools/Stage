use anyhow::{Context, Result, bail, ensure};
use rusty_stage_engine::{
    board::{
        Arrangement, Binding, Book, Layer, MAX_LAYERS, MAX_MASKS, MAX_SCENES, Scene, Spotlight,
    },
    egui::{Context as OutputEvents, vec2},
    geometry::Region,
    output::Output,
    program::{Control, Mode},
    source::{self, Source},
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{
    fs,
    io::{ErrorKind, Read},
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::Path,
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW,
    },
    System::WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
};

mod capture;
use capture::Capture;

const LAYOUT_LIMIT: u64 = 4 * 1024 * 1024;

fn read_layouts(path: &Path) -> Result<Option<Vec<u8>>> {
    let mut data = Vec::new();
    match fs::File::open(path) {
        Ok(file) => file.take(LAYOUT_LIMIT + 1).read_to_end(&mut data)?,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    ensure!(data.len() as u64 <= LAYOUT_LIMIT, "Layouts exceed 4 MiB.");
    Ok(Some(data))
}

fn script(input: impl Read) -> Result<String> {
    const MAX_BYTES: usize = 32_000 * 4 + 3;
    let mut data = Vec::new();
    input.take(MAX_BYTES as u64 + 1).read_to_end(&mut data)?;
    ensure!(data.len() <= MAX_BYTES, "Script exceeds 32,000 characters.");
    let text = std::str::from_utf8(&data)
        .context("Choose a UTF-8 script.")?
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    ensure!(
        !text.contains('\0') && !text.trim().is_empty(),
        "Choose a non-empty plain text script."
    );
    ensure!(
        text.chars().count() <= 32_000,
        "Script exceeds 32,000 characters."
    );
    Ok(text)
}

fn import(r: &Value) -> Result<Value> {
    let inputs: Vec<String> = field(r, "inputs")?;
    let [source] = inputs.as_slice() else {
        bail!("Choose one UTF-8 .txt or .md file.");
    };
    let path = Path::new(source);
    ensure!(
        crate::store::local(path)
            && source.as_bytes().get(2) == Some(&b'\\')
            && !source[3..].contains(['/', '*', '?', '"', '<', '>', '|'])
            && source[3..]
                .split('\\')
                .all(|part| !part.is_empty() && !part.ends_with(['.', ' ']))
            && path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("txt") || x.eq_ignore_ascii_case("md")),
        "Choose a local .txt or .md file."
    );
    let drive: Vec<_> = path.as_os_str().encode_wide().take(3).chain([0]).collect();
    ensure!(
        matches!(
            unsafe { GetDriveTypeW(drive.as_ptr()) },
            DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK
        ),
        "Choose a script on a local drive."
    );
    for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let metadata = fs::symlink_metadata(part)?;
        ensure!(
            if part == path {
                metadata.is_file()
            } else {
                metadata.is_dir()
            },
            "Choose a regular local script."
        );
        ensure!(
            metadata.file_attributes()
                & (FILE_ATTRIBUTE_OFFLINE
                    | FILE_ATTRIBUTE_REPARSE_POINT
                    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
                    | FILE_ATTRIBUTE_RECALL_ON_OPEN)
                == 0,
            "Choose a local file, not a link, redirected folder or cloud placeholder."
        );
    }
    let file = fs::File::open(path)?;
    ensure!(file.metadata()?.is_file(), "Choose a regular text file.");
    Ok(json!(script(file)?))
}

fn text<'a>(r: &'a Value, field: &str) -> Result<&'a str> {
    r[field]
        .as_str()
        .with_context(|| format!("Missing {field}."))
}

fn field<T: DeserializeOwned>(r: &Value, key: &str) -> Result<T> {
    serde_json::from_value(r[key].clone()).with_context(|| format!("Check {key}."))
}

fn index(r: &Value, count: usize) -> Result<usize> {
    let i = field(r, "index")?;
    ensure!(i < count, "Select an existing item.");
    Ok(i)
}

fn name(r: &Value, key: &str, max: usize) -> Result<String> {
    let s = text(r, key)?.trim();
    ensure!(
        !s.is_empty() && s.chars().count() <= max && !s.contains(char::is_control),
        "Use a {key} of 1–{max} visible characters."
    );
    Ok(s.to_owned())
}

fn edit(book: &mut Book, r: &Value) -> Result<()> {
    let op = text(r, "op")?;
    match op {
        "new" | "copy" | "rename" => {
            let name = name(r, "name", 48)?;
            let target = if r["index"].is_null() {
                book.active
            } else {
                index(r, book.scenes.len())?
            };
            ensure!(
                !book
                    .scenes
                    .iter()
                    .enumerate()
                    .any(|(i, s)| (op != "rename" || i != target)
                        && s.name.to_lowercase() == name.to_lowercase()),
                "Choose a unique layout name."
            );
            if op == "rename" {
                book.scenes[target].name = name;
            } else {
                ensure!(book.scenes.len() < MAX_SCENES, "Use up to nine layouts.");
                let scene = if op == "copy" {
                    Scene {
                        name,
                        ..book.scenes[target].clone()
                    }
                } else {
                    Scene::new(name)
                };
                book.active = book.scenes.len();
                book.scenes.push(scene);
            }
        }
        "select" => book.active = index(r, book.scenes.len())?,
        "deleteLayout" => {
            ensure!(book.scenes.len() > 1, "Keep at least one layout.");
            let i = index(r, book.scenes.len())?;
            book.scenes.remove(i);
            if i < book.active {
                book.active -= 1;
            }
            book.active = book.active.min(book.scenes.len() - 1);
        }
        "arrange" => book.scene_mut().arrange(field(r, "arrangement")?),
        "dim" => book.scene_mut().dimming = field(r, "dimming")?,
        "clear" => book.scene_mut().spotlight(Spotlight::Clear),
        _ => {
            let scene = book.scene_mut();
            let count = scene.layers.len();
            let i = index(r, count)?;
            match op {
                "drag" => {
                    let [dx, dy]: [f32; 2] = field(r, "delta")?;
                    ensure!(
                        dx.is_finite() && dy.is_finite(),
                        "Choose a valid placement."
                    );
                    let layer = &mut scene.layers[i];
                    layer.place =
                        layer
                            .place
                            .drag(vec2(dx, dy), r["resize"] == true, r["snap"] == true);
                    scene.arrangement = Arrangement::Free;
                }
                "front" | "back" => {
                    scene.arrangement = Arrangement::Free;
                    let layer = scene.layers.remove(i);
                    scene
                        .layers
                        .insert(if op == "front" { count - 1 } else { 0 }, layer);
                }
                "spotlight" => scene.spotlight(Spotlight::Only(i)),
                "include" => scene.spotlight(Spotlight::Toggle(i)),
                "remove" => scene.remove(i),
                "show" => scene.layers[i].enabled = !scene.layers[i].enabled,
                "earlier" | "later" => {
                    let other = if op == "earlier" {
                        i.saturating_sub(1)
                    } else {
                        (i + 1).min(count - 1)
                    };
                    scene.layers.swap(i, other);
                    scene.arrange(scene.arrangement);
                }
                "transform" => {
                    let layer = &mut scene.layers[i];
                    layer.zoom = field(r, "zoom")?;
                    layer.pan = field(r, "pan")?;
                    let place = field(r, "place")?;
                    if layer.place != place {
                        layer.place = place;
                        scene.arrangement = Arrangement::Free;
                    }
                }
                _ => bail!("Unknown Stage command."),
            }
        }
    }
    ensure!(
        book.valid(),
        "Check the region positions, crops, zoom and dimming."
    );
    Ok(())
}

struct Draft {
    layer: Layer,
    source: Source,
    replace: Option<usize>,
}

impl Draft {
    fn new(
        scene: &Scene,
        source: Source,
        replace: Option<usize>,
        duplicate: Option<usize>,
    ) -> Self {
        let mut layer = replace
            .or(duplicate)
            .map(|i| scene.layers[i].clone())
            .unwrap_or_else(|| Layer::new(format!("Region {}", scene.layers.len() + 1)));
        if duplicate.is_some() {
            layer.label = format!("Region {}", scene.layers.len() + 1);
        }
        layer.binding = None;
        for peer in scene.layers.iter().filter(|l| l.key() == Some(source.key)) {
            for &mask in &peer.masks {
                if !layer.masks.contains(&mask) {
                    layer.masks.push(mask);
                }
            }
        }
        Self {
            layer,
            source,
            replace,
        }
    }

    fn commit(&self, scene: &mut Scene, r: &Value, current: [usize; 2]) -> Result<()> {
        ensure!(
            field::<[usize; 2]>(r, "size")? == current,
            "Window size changed. Review the current frame before applying."
        );
        self.source.check()?;
        let layer = Layer {
            label: name(r, "label", 64)?,
            crop: field(r, "crop")?,
            masks: field(r, "masks")?,
            zoom: field(r, "zoom")?,
            pan: field(r, "pan")?,
            binding: Some(Binding {
                source: self.source.clone(),
                approved_size: current,
            }),
            ..self.layer.clone()
        };
        ensure!(
            layer
                .crop
                .zoom(layer.zoom, layer.pan)
                .and_then(|c| c.pixels(current, false))
                .is_some(),
            "Select a larger crop inside the source."
        );
        ensure!(
            layer.masks.len() <= MAX_MASKS && layer.masks.iter().all(|m| m.valid()),
            "Use up to sixteen valid masks inside the source."
        );
        scene.commit(layer, self.replace);
        Ok(())
    }
}

#[derive(Default)]
pub struct Engine {
    loaded: bool,
    bytes: Option<Vec<u8>>,
    book: Book,
    revision: u64,
    picker: u64,
    sources: Vec<Source>,
    draft: Option<Draft>,
    capture: Option<Capture>,
    events: OutputEvents,
    output: Option<Output>,
    live_edits: bool,
}

fn may_publish(mode: Mode, allow_changes: bool, draft: bool, connected: bool) -> bool {
    mode == Mode::Live && allow_changes && !draft && connected
}

impl Engine {
    fn status(&self) -> Value {
        let s = self.output.as_ref().map(Output::status).unwrap_or_default();
        json!({"mode":format!("{:?}",s.mode),"ticket":s.ticket,"freezeKey":s.freeze_key,
            "blankKey":s.blank_key,"paintError":s.paint_error,"liveEdits":s.mode==Mode::Live && self.live_edits})
    }

    fn summary(&self) -> Value {
        let names: Vec<_> = self.book.scenes.iter().map(|s| &s.name).collect();
        let layouts:Vec<_>=self.book.scenes.iter().map(|s|{
            let regions:Vec<_>=s.layers.iter().map(|layer|json!({"place":layer.place,"enabled":layer.enabled})).collect();
            json!({"regions":regions,"connected":s.layers.iter().filter(|l|l.binding.is_some()).count()})
        }).collect();
        let scene = self.book.scene();
        let connected: Vec<_> = scene
            .layers
            .iter()
            .map(|l| l.binding.as_ref().map(|b| &b.source.title))
            .collect();
        let draft = self
            .draft
            .as_ref()
            .map(|d| json!({"title":d.source.title, "layer":d.layer}));
        let bound = self
            .book
            .scenes
            .iter()
            .any(|s| s.layers.iter().any(|l| l.binding.is_some()));
        json!({"names":names,"layouts":layouts,"active":self.book.active,"scene":scene,"connected":connected,
            "revision":self.revision,"output":self.status(),"draft":draft,"bound":bound})
    }

    fn revise(&mut self) -> Result<()> {
        self.revision += 1;
        self.sources.clear();
        let scene = self.book.scene();
        let targets = if let Some(draft) = &self.draft {
            vec![(draft.source.key, Region::FULL)]
        } else {
            scene.targets()
        };
        let mut publisher = None;
        if let Some(output) = &self.output {
            let mode = output.status().mode;
            if may_publish(
                mode,
                self.live_edits,
                self.draft.is_some(),
                !targets.is_empty(),
            ) {
                publisher = Some(output.publisher.clone());
            } else if mode == Mode::Live {
                output.control(Control::Blank)?;
                self.live_edits = false;
            }
            // Program::revise clears live frames from the old plan while
            // retaining only the frame actually presented when frozen.
            output.revise(self.revision);
        }
        if targets.is_empty() {
            self.capture = None;
        } else {
            if self.capture.is_none() {
                self.capture = Some(Capture::new()?);
            }
            if let Some(capture) = &mut self.capture {
                let plan = self.draft.is_none().then(|| scene.clone());
                capture.submit(self.revision, plan, targets, publisher);
            }
        }
        Ok(())
    }

    fn save(&mut self, next: Book) -> Result<()> {
        ensure!(next.valid(), "Check the layout settings.");
        let path = crate::data_dir()?.join("layouts.json");
        let data = serde_json::to_vec(&next)?;
        ensure!(data.len() as u64 <= LAYOUT_LIMIT, "Layouts exceed 4 MiB.");
        ensure!(
            read_layouts(&path)? == self.bytes,
            "Layouts changed in another window. Reopen Stage before editing."
        );
        crate::store::save(&path, &data)?;
        self.bytes = Some(data);
        self.book = next;
        self.draft = None;
        self.revise()
    }

    fn start_draft(&mut self, r: &Value) -> Result<()> {
        ensure!(self.draft.is_none(), "Finish or cancel the active draft.");
        let scene = self.book.scene();
        let template = if r["index"].is_null() {
            None
        } else {
            Some(index(r, scene.layers.len())?)
        };
        let duplicate = r["duplicate"] == true;
        ensure!(
            !duplicate || template.is_some(),
            "Select a region to duplicate."
        );
        let replace = template.filter(|_| !duplicate);
        ensure!(
            replace.is_some() || scene.layers.len() < MAX_LAYERS,
            "Use up to eight regions."
        );
        let source = if !r["source"].is_null() {
            ensure!(
                r["picker"].as_u64() == Some(self.picker),
                "Refresh the window list."
            );
            self.sources
                .get(field::<usize>(r, "source")?)
                .context("Choose a source.")?
                .clone()
        } else {
            template
                .and_then(|i| scene.layers[i].binding.as_ref())
                .context("Choose a source.")?
                .source
                .clone()
        };
        source.check()?;
        if let Some(output) = &self.output {
            ensure!(
                output.status().mode != Mode::Live,
                "Freeze or blank the output before opening a private source."
            );
        }
        if self.capture.is_none() {
            self.capture = Some(Capture::new()?);
        }
        self.live_edits = false;
        self.draft = Some(Draft::new(
            scene,
            source,
            replace,
            template.filter(|_| duplicate),
        ));
        self.revise()
    }

    fn go_live(&mut self, r: &Value) -> Result<()> {
        ensure!(self.draft.is_none(), "Apply or cancel the private draft.");
        let output = self.output.as_ref().context("Open the output first.")?;
        let status = output.status();
        let ticket: isize = field(r, "ticket")?;
        ensure!(
            matches!(status.mode, Mode::Blank | Mode::Frozen) && ticket == status.ticket,
            "Output changed. Review it before going live."
        );
        let capture = self.capture.as_ref().context("Connect a source first.")?;
        capture.arm(self.book.scene(), &output.publisher)?;
        output.control(Control::GoLive(ticket))?;
        for _ in 0..50 {
            if output.status().ticket != ticket {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        if output.status().ticket == ticket {
            output.control(Control::Blank)?;
            bail!("Live output was not confirmed. Review the preview and retry.");
        }
        self.live_edits = r["liveEdits"] == true;
        Ok(())
    }

    pub fn handle(&mut self, r: &Value) -> Result<Value> {
        let op = text(r, "op")?;
        match op {
            "load" => {
                if !self.loaded {
                    let data = read_layouts(&crate::data_dir()?.join("layouts.json"))?;
                    let book: Book = data
                        .as_deref()
                        .map(serde_json::from_slice)
                        .transpose()
                        .context("Could not read layouts. The file was not changed.")?
                        .unwrap_or_default();
                    ensure!(
                        book.valid(),
                        "Invalid layout file. The file was not changed."
                    );
                    self.book = book;
                    self.bytes = data;
                    self.loaded = true;
                    self.revision += 1;
                }
                return Ok(self.summary());
            }
            "script" => return import(r),
            "blank" | "freeze" | "closeOutput" => {
                self.live_edits = false;
                if let Some(output) = &self.output {
                    output.control(match op {
                        "blank" => Control::Blank,
                        "freeze" => Control::Freeze,
                        _ => Control::Close,
                    })?;
                    if op == "freeze" {
                        for _ in 0..50 {
                            if output.status().mode != Mode::Live {
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(4));
                        }
                        ensure!(
                            output.status().mode != Mode::Live,
                            "Freeze not confirmed. Blank the output and retry."
                        );
                    }
                }
                return Ok(self.status());
            }
            _ => {}
        }
        ensure!(
            self.loaded && r["revision"].as_u64() == Some(self.revision),
            "The presenter changed. Reload it and try again."
        );
        match op {
            "sources" => {
                self.picker += 1;
                self.sources = source::list(field(r, "host")?)?;
                let entries: Vec<_> = self
                    .sources
                    .iter()
                    .enumerate()
                    .map(|(i, s)| json!({"index":i,"title":s.title,"app":s.app}))
                    .collect();
                return Ok(json!({"picker":self.picker,"entries":entries}));
            }
            "draft" => self.start_draft(r)?,
            "apply" => {
                let draft = self.draft.as_ref().context("Choose a source.")?;
                let size = self
                    .capture
                    .as_ref()
                    .and_then(|c| c.draft_size(draft))
                    .context("Wait for the private preview.")?;
                let mut next = self.book.clone();
                draft.commit(next.scene_mut(), r, size)?;
                self.save(next)?;
            }
            "cancel" => {
                self.draft = None;
                self.revise()?;
            }
            "disconnect" => {
                self.draft = None;
                self.live_edits = false;
                if let Some(output) = &self.output {
                    output.control(Control::Blank)?;
                }
                for scene in &mut self.book.scenes {
                    for layer in &mut scene.layers {
                        layer.binding = None;
                    }
                }
                self.revise()?;
            }
            "openOutput" => {
                self.live_edits = false;
                if self.output.is_none() {
                    self.output = Some(Output::new(&self.events)?);
                }
                if let Some(output) = &self.output {
                    output.revise(self.revision);
                    output.control(Control::Open)?;
                }
                return Ok(self.status());
            }
            "live" => {
                self.go_live(r)?;
                return Ok(self.status());
            }
            "poll" => {
                let output = self.events.take_repaint().then(|| self.status());
                let frame = self
                    .capture
                    .as_ref()
                    .filter(|_| r["preview"] == true)
                    .and_then(|c| {
                        c.preview(
                            r["sequence"].as_u64(),
                            self.draft.as_ref(),
                            self.book.scene(),
                        )
                    });
                return Ok(json!({"output":output,"frame":frame}));
            }
            _ => {
                ensure!(self.draft.is_none(), "Finish or cancel the active draft.");
                if matches!(op, "remove" | "deleteLayout")
                    && let Some(output) = &self.output
                {
                    ensure!(
                        output.status().mode != Mode::Live,
                        "Freeze output before deleting regions or layouts."
                    );
                }
                let mut next = self.book.clone();
                edit(&mut next, r)?;
                self.save(next)?;
            }
        }
        Ok(self.summary())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_import_only_accepts_bounded_plain_utf8() {
        assert_eq!(
            script("\u{feff}Hello\r\nStage\r".as_bytes()).unwrap(),
            "Hello\nStage\n"
        );
        assert!(script(&b"\xff\xfe"[..]).is_err());
        assert!(script(&b"one\0two"[..]).is_err());
        assert!(script("x".repeat(32_001).as_bytes()).is_err());
        assert!(script(" ".as_bytes()).is_err());
        for inputs in [
            json!([]),
            json!(["a", "b"]),
            json!([r"\\remote\script.md"]),
            json!([r"C:\docs\..\script.txt"]),
            json!([r"C:\script.html"]),
            json!([r"C:\script.txt:more.txt"]),
        ] {
            assert!(import(&json!({"inputs":inputs})).is_err());
        }
    }

    #[test]
    fn private_drafts_and_new_plans_never_bypass_live_consent() {
        assert!(may_publish(Mode::Live, true, false, true));
        assert!(!may_publish(Mode::Live, false, false, true));
        assert!(!may_publish(Mode::Live, true, true, true));
        assert!(!may_publish(Mode::Live, true, false, false));
        for mode in [Mode::Closed, Mode::Frozen, Mode::Blank] {
            assert!(!may_publish(mode, true, false, true));
        }
    }

    #[test]
    fn manual_drag_is_bounded_and_layering_preserves_masks() {
        let mut book = Book::default();
        let mut layer = Layer::new("A".into());
        layer.masks.push(Region::FULL);
        book.scene_mut().commit(layer, None);
        book.scene_mut().commit(Layer::new("B".into()), None);
        edit(
            &mut book,
            &json!({"op":"drag","index":0,"delta":[0.13,0.1],"snap":true}),
        )
        .unwrap();
        let bounds = book.scene().layers[0].place;
        assert_eq!(bounds.left, 0.15);
        assert_eq!(bounds.top, 0.);
        edit(&mut book, &json!({"op":"front","index":0})).unwrap();
        assert_eq!(book.scene().layers[1].place, bounds);
        assert_eq!(book.scene().layers[1].masks, [Region::FULL]);
        edit(
            &mut book,
            &json!({"op":"drag","index":1,"delta":[-5,4],"resize":true}),
        )
        .unwrap();
        assert!(book.scene().layers[1].place.valid());
        assert_eq!(book.scene().arrangement, Arrangement::Free);
    }

    #[test]
    fn dimming_transforms_and_deletion_preserve_selected_layout() {
        let mut book = Book::default();
        book.scene_mut()
            .commit(Layer::new("Presenter".into()), None);
        edit(&mut book, &json!({"op":"copy","name":"Notes"})).unwrap();
        edit(&mut book, &json!({"op":"dim","dimming":75})).unwrap();
        edit(
            &mut book,
            &json!({"op":"transform","index":0,"zoom":2,"pan":[1,0],
            "place":{"left":0.25,"top":0,"right":0.75,"bottom":1}}),
        )
        .unwrap();
        edit(&mut book, &json!({"op":"deleteLayout","index":0})).unwrap();
        assert_eq!(book.scene().name, "Notes");
        assert_eq!(book.scene().dimming, 75);
        assert_eq!(book.scene().arrangement, Arrangement::Free);
        assert_eq!(book.scene().layers[0].zoom, 2.);
        assert!(book.scene().targets().is_empty());
    }

    #[test]
    fn inactive_layout_can_be_copied_or_renamed_without_switching_to_it() {
        let mut book = Book::default();
        book.scene_mut().commit(Layer::new("Intro".into()), None);
        edit(&mut book, &json!({"op":"new","name":"Other"})).unwrap();
        edit(&mut book, &json!({"op":"rename","index":0,"name":"Start"})).unwrap();
        assert_eq!(book.scene().name, "Other");
        assert!(edit(&mut book, &json!({"op":"rename","index":0,"name":"OTHER"})).is_err());
        edit(&mut book, &json!({"op":"copy","index":0,"name":"Copy"})).unwrap();
        assert_eq!(book.scene().layers[0].label, "Intro");
        assert_eq!(book.scenes[0].name, "Start");
        assert!(edit(&mut book, &json!({"op":"duplicate","index":0})).is_err());
    }

    #[test]
    fn stale_output_and_mutation_requests_are_rejected_before_work() {
        let mut engine = Engine {
            loaded: true,
            revision: 4,
            ..Default::default()
        };
        assert!(
            engine
                .handle(&json!({"op":"new","revision":3,"name":"Other"}))
                .is_err()
        );
        assert_eq!(engine.book.scenes.len(), 1);
        assert!(
            engine
                .handle(&json!({"op":"live","revision":4,"ticket":0}))
                .is_err()
        );
        assert_eq!(
            engine.handle(&json!({"op":"blank"})).unwrap()["mode"],
            "Closed"
        );
    }
}

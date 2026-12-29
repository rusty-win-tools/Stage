use crate::{
    geometry::Region,
    source::{Key, Visibility},
    wgc::{Apartment, Device, Image, PERIOD, Poll, Stream},
};
use anyhow::{Result, ensure};
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub type Feeds = HashMap<Key, Feed>;
pub type Targets = Vec<(Key, Region)>;

#[derive(Clone, Default)]
pub enum Feed {
    #[default]
    Connecting,
    Live(Image),
    Offline(String),
}

impl Feed {
    pub fn label(&self) -> &str {
        match self {
            Self::Connecting => "Connecting…",
            Self::Live(_) => "Live",
            Self::Offline(message) => message,
        }
    }

    pub fn image(&self) -> Option<&Image> {
        if let Self::Live(image) = self {
            Some(image)
        } else {
            None
        }
    }
}

#[derive(Default)]
struct Slot {
    stream: Option<Stream>,
    view: Feed,
    retry: Option<Instant>,
    waiting: Option<Instant>,
    closed: bool,
}

impl Slot {
    fn stop(&mut self, message: &str) -> bool {
        self.stream = None;
        self.waiting = None;
        let changed = self.view.label() != message;
        self.view = Feed::Offline(message.to_owned());
        changed
    }

    fn update(&mut self, gpu: &Device, key: Key, area: Region, budget: usize) -> bool {
        if self.closed {
            return false;
        }
        let state = if self.stream.as_ref().is_some_and(Stream::closed) {
            Visibility::Closed
        } else {
            key.visibility()
        };
        match state {
            Visibility::Closed => {
                self.closed = true;
                return self.stop("Closed · reconnect");
            }
            Visibility::Minimized => return self.stop("Minimized · restore source"),
            Visibility::Hidden => return self.stop("Window hidden"),
            Visibility::Protected => return self.stop("Capture protected"),
            Visibility::Ready => {}
        }
        if self.retry.is_some_and(|at| at > Instant::now()) {
            return false;
        }
        match self.grab(gpu, key, area, budget) {
            Ok(changed) => changed,
            Err(e) => {
                self.retry = Some(Instant::now() + Duration::from_secs(3));
                self.stop(&format!("Capture unavailable: {e}"))
            }
        }
    }

    fn grab(&mut self, gpu: &Device, key: Key, area: Region, budget: usize) -> Result<bool> {
        if self.stream.is_none() {
            self.stream = Some(Stream::open(gpu, key.hwnd, budget)?);
            ensure!(key.visibility() == Visibility::Ready, "Source changed");
        }
        let stream = self.stream.as_mut().unwrap();
        match stream.poll(gpu, area, budget)? {
            Poll::Fresh(image) if !stream.closed() => {
                self.view = Feed::Live(image);
                self.waiting = None;
                Ok(true)
            }
            Poll::Idle if let Some(old) = self.view.image() => {
                if area
                    .pixels(old.window, true)
                    .is_some_and(|r| old.area.includes(r))
                {
                    return Ok(false);
                }
                // Static sources need not emit another frame when the requested crop expands.
                self.stream = None;
                self.view = Feed::Connecting;
                Ok(true)
            }
            _ => {
                let changed = !matches!(self.view, Feed::Connecting);
                self.view = Feed::Connecting;
                let wait = self.waiting.get_or_insert_with(Instant::now);
                ensure!(
                    wait.elapsed() < Duration::from_secs(5),
                    "No frames from this window"
                );
                Ok(changed)
            }
        }
    }
}

fn group(requests: Targets) -> Targets {
    let mut result = Targets::new();
    for (key, area) in requests {
        if let Some((_, existing)) = result.iter_mut().find(|(k, _)| *k == key) {
            *existing = existing.union(area);
        } else {
            result.push((key, area));
        }
    }
    result
}

enum Command<P> {
    Idle,
    Update(P, Targets),
    Stop,
}

pub struct Worker<P> {
    last: Option<(P, Targets)>,
    command: Arc<Mutex<Command<P>>>,
    thread: Option<JoinHandle<()>>,
}

impl<P: Clone + PartialEq + Send + 'static> Worker<P> {
    pub fn new(mut deliver: impl FnMut(&P, Feeds) + Send + 'static) -> io::Result<Self> {
        let command = Arc::new(Mutex::new(Command::Idle));
        let inbox = command.clone();
        let thread = thread::Builder::new()
            .name("Window capture".into())
            .spawn(move || {
                let apartment = Apartment::enter();
                let mut device = None;
                let mut slots: HashMap<Key, Slot> = HashMap::new();
                let mut current = None;
                loop {
                    let started = Instant::now();
                    let command = std::mem::replace(&mut *inbox.lock().unwrap(), Command::Idle);
                    let mut changed = false;
                    match command {
                        Command::Stop => break,
                        Command::Update(plan, targets) => {
                            slots.retain(|key, _| targets.iter().any(|(k, _)| k == key));
                            current = Some((plan, targets));
                            changed = true;
                        }
                        Command::Idle => {}
                    }
                    let Some((plan, targets)) = &current else {
                        thread::park();
                        continue;
                    };
                    if targets.is_empty() {
                        device = None;
                    }
                    let mut budget = 24_000_000usize;
                    for &(key, area) in targets {
                        let slot = slots.entry(key).or_default();
                        let gpu = device.get_or_insert_with(|| match &apartment {
                            Ok(_) => Device::new().map_err(|e| e.to_string()),
                            Err(e) => Err(e.to_string()),
                        });
                        match gpu {
                            Ok(gpu) => changed |= slot.update(gpu, key, area, budget),
                            Err(e) => changed |= slot.stop(&format!("Cannot start capture: {e}")),
                        }
                        if let Some(stream) = &slot.stream {
                            budget = budget.saturating_sub(stream.size[0] * stream.size[1]);
                        }
                    }
                    if changed {
                        deliver(
                            plan,
                            slots.iter().map(|(&k, v)| (k, v.view.clone())).collect(),
                        );
                    }
                    if slots.values().all(|slot| slot.closed) {
                        thread::park();
                    } else {
                        thread::sleep(PERIOD.saturating_sub(started.elapsed()));
                    }
                }
            })?;
        Ok(Self {
            last: None,
            command,
            thread: Some(thread),
        })
    }

    pub fn submit(&mut self, plan: P, targets: Targets) {
        let targets = group(targets);
        if self
            .last
            .as_ref()
            .is_some_and(|(p, t)| *p == plan && *t == targets)
        {
            return;
        }
        self.last = Some((plan.clone(), targets.clone()));
        *self.command.lock().unwrap() = Command::Update(plan, targets);
        self.thread.as_ref().unwrap().thread().unpark();
    }
}

impl<P> Drop for Worker<P> {
    fn drop(&mut self) {
        if let Some(handle) = self.thread.take() {
            *self.command.lock().unwrap() = Command::Stop;
            handle.thread().unpark();
            let _ = handle.join();
        }
    }
}

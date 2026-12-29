use crate::board::Book;
use anyhow::{Context as _, Result, ensure};
use pulse_ui::egui::{Context, Ui};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const LIMIT: u64 = 4 * 1024 * 1024;

fn load(path: &Path) -> Result<Book> {
    match fs::metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Book::default()),
        info => ensure!(info?.len() <= LIMIT, "File too large"),
    }
    let book: Book = serde_json::from_slice(&fs::read(path)?)?;
    ensure!(book.valid(), "Invalid or incompatible layouts");
    Ok(book)
}

pub struct Storage {
    path: PathBuf,
    pub book: Book,
    saved: Book,
    due: Option<Instant>,
    blocked: bool,
    error: Option<String>,
}

impl Storage {
    pub fn open(dir: &Path) -> Self {
        let path = dir.join("layouts.json");
        let (book, error) = match load(&path) {
            Ok(book) => (book, None),
            Err(e) => (
                Book::default(),
                Some(format!("Read only · {e}. Check {}", path.display())),
            ),
        };
        Self {
            path,
            saved: book.clone(),
            book,
            due: None,
            blocked: error.is_some(),
            error,
        }
    }

    pub fn banner(&mut self, ui: &mut Ui, colors: pulse_ui::Palette) {
        if let Some(error) = &self.error {
            let retry = ui
                .horizontal(|ui| {
                    let retry = !self.blocked && ui.button("Retry save").clicked();
                    ui.colored_label(colors.danger, error);
                    retry
                })
                .inner;
            if retry {
                self.error = None;
                self.flush();
            }
        }
    }

    pub fn autosave(&mut self, ctx: &Context) {
        if self.error.is_some() || self.saved == self.book {
            self.due = None;
            return;
        }
        let delay = Duration::from_millis(450);
        let due = self.due.get_or_insert_with(|| Instant::now() + delay);
        if ctx.input(|i| i.pointer.any_down()) {
            *due = Instant::now() + delay;
        }
        if *due <= Instant::now() {
            self.flush();
        } else {
            ctx.request_repaint_after(due.saturating_duration_since(Instant::now()));
        }
    }

    fn write(&self) -> Result<()> {
        ensure!(self.book.valid(), "Invalid layout settings");
        let data = serde_json::to_vec_pretty(&self.book)?;
        ensure!(data.len() as u64 <= LIMIT, "Layouts file too large");
        pulse_ui::save(&self.path, data).context("Cannot save layouts")
    }

    fn flush(&mut self) {
        self.due = None;
        if self.blocked || self.saved == self.book {
            return;
        }
        match self.write() {
            Ok(()) => self.saved = self.book.clone(),
            Err(e) => self.error = Some(format!("Changes not saved: {e:#}")),
        }
    }
}

impl Drop for Storage {
    fn drop(&mut self) {
        self.flush();
    }
}

use pulse_ui::{Latest, Palette, egui::*, native};
use std::{io, sync::Arc, thread};
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, HWND},
    Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
    System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    UI::WindowsAndMessaging::*,
};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Key {
    pub hwnd: isize,
    pid: u32,
    tid: u32,
    created: u64,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Source {
    pub key: Key,
    pub title: String,
    pub app: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Ready,
    Minimized,
    Hidden,
    Protected,
    Closed,
}

fn created(pid: u32) -> Option<u64> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut t = [FILETIME::default(); 4];
        let ok = GetProcessTimes(handle, &mut t[0], &mut t[1], &mut t[2], &mut t[3]);
        CloseHandle(handle);
        (ok != 0).then_some(((t[0].dwHighDateTime as u64) << 32) | t[0].dwLowDateTime as u64)
    }
}

impl Key {
    fn identify(window: HWND) -> Option<Self> {
        unsafe {
            let mut pid = 0;
            let tid = GetWindowThreadProcessId(window, &mut pid);
            if tid == 0
                || pid == std::process::id()
                || crate::privacy::marked(window)
                || window == GetShellWindow()
                || window == GetDesktopWindow()
                || GetAncestor(window, GA_ROOT) != window
                || GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0
            {
                return None;
            }
            let mut buf = [0u16; 256];
            let n = GetClassNameW(window, buf.as_mut_ptr(), buf.len() as i32);
            let name = String::from_utf16_lossy(&buf[..n as usize]);
            if matches!(
                name.as_str(),
                "" | "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return None;
            }
            Some(Self {
                hwnd: window as isize,
                pid,
                tid,
                created: created(pid)?,
            })
        }
    }

    pub fn visibility(self) -> Visibility {
        let window = self.hwnd as HWND;
        if Self::identify(window) != Some(self) {
            return Visibility::Closed;
        }
        unsafe {
            if IsIconic(window) != 0 {
                return Visibility::Minimized;
            }
            let mut affinity = 0;
            if GetWindowDisplayAffinity(window, &mut affinity) != 0 && affinity != WDA_NONE {
                return Visibility::Protected;
            }
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(
                window,
                DWMWA_CLOAKED as u32,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            );
            if IsWindowVisible(window) == 0 || cloaked != 0 {
                return Visibility::Hidden;
            }
        }
        Visibility::Ready
    }

    #[cfg(test)]
    pub fn synthetic(id: isize) -> Self {
        Self {
            hwnd: id,
            pid: 0,
            tid: 0,
            created: 0,
        }
    }
}

fn windows() -> io::Result<Vec<Source>> {
    unsafe extern "system" fn visit(hwnd: HWND, data: isize) -> i32 {
        let Some(key) = Key::identify(hwnd) else {
            return 1;
        };
        if key.visibility() != Visibility::Ready {
            return 1;
        }
        let mut text = [0u16; 512];
        let n = unsafe { GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32) };
        if n > 0 {
            let title = String::from_utf16_lossy(&text[..n as usize])
                .trim()
                .to_owned();
            if !title.is_empty() {
                let app = native::executable(key.pid)
                    .and_then(|p| p.file_name().map(|s| s.to_string_lossy().into_owned()))
                    .unwrap_or_else(|| format!("Process {}", key.pid));
                // EnumWindows calls this synchronously on the enumerating thread.
                unsafe { &mut *(data as *mut Vec<Source>) }.push(Source { key, title, app });
            }
        }
        1
    }
    let mut result = Vec::<Source>::new();
    if unsafe { EnumWindows(Some(visit), (&raw mut result) as isize) } == 0 {
        return Err(io::Error::last_os_error());
    }
    result.sort_by_cached_key(|w| (w.app.to_lowercase(), w.title.to_lowercase()));
    Ok(result)
}

pub struct Picker {
    incoming: Arc<Latest<io::Result<Vec<Source>>>>,
    list: Option<io::Result<Vec<Source>>>,
    query: String,
    pub replace: Option<usize>,
}

impl Picker {
    pub fn new(ctx: &Context, replace: Option<usize>) -> Self {
        let mut picker = Self {
            incoming: Latest::new(ctx),
            list: None,
            query: String::new(),
            replace,
        };
        picker.refresh();
        picker
    }

    fn refresh(&mut self) {
        self.list = None;
        let inbox = self.incoming.clone();
        if let Err(e) = thread::Builder::new()
            .name("Window list".into())
            .spawn(move || inbox.post(windows()))
        {
            self.list = Some(Err(e));
        }
    }

    pub fn show(&mut self, ctx: &Context, t: Palette) -> (bool, Option<Source>) {
        if let Some(list) = self.incoming.take() {
            self.list = Some(list);
        }
        let mut chosen = None;
        let modal = Modal::new("picker".into())
            .frame(pulse_ui::card(t))
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 100.).min(620.));
                pulse_ui::header(ui, "Choose a window", |ui| {
                    if ui
                        .add_enabled(self.list.is_some(), Button::new("Refresh"))
                        .clicked()
                    {
                        self.refresh();
                    }
                });
                ui.label(pulse_ui::small(
                    t,
                    "Only visible app windows are listed. Restore minimized windows, then refresh.",
                ));
                pulse_ui::search(
                    ui,
                    &mut self.query,
                    "Filter by title or app  (Ctrl+F)",
                    ui.available_width() - 22.,
                );
                match &self.list {
                    Some(Ok(list)) => {
                        let mut filter = pulse_ui::TextFilter::new(&self.query);
                        let matches: Vec<_> = list
                            .iter()
                            .filter(|w| filter.matches(&w.title) || filter.matches(&w.app))
                            .collect();
                        if matches.is_empty() {
                            ui.label("No matching windows");
                        }
                        ScrollArea::vertical()
                            .max_height((ctx.content_rect().height() - 295.).max(90.))
                            .show_rows(ui, 62., matches.len(), |ui, rows| {
                                for i in rows {
                                    let w = matches[i];
                                    let detail = format!(
                                        "{}  ·  PID {}  ·  {:X}",
                                        w.app, w.key.pid, w.key.hwnd
                                    );
                                    if pulse_ui::item(ui, t, &w.title, &detail, false).clicked() {
                                        chosen = Some(w.clone());
                                    }
                                }
                            });
                    }
                    Some(Err(e)) => {
                        ui.colored_label(t.danger, format!("Cannot list windows: {e}"));
                    }
                    None => {
                        ui.spinner();
                    }
                }
                ui.button("Cancel").clicked()
            });
        (
            modal.inner || modal.should_close() || chosen.is_some(),
            chosen,
        )
    }
}

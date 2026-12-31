use anyhow::{Result, ensure};
use std::{io, path::Path};
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, HWND},
    Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
    System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    },
    UI::WindowsAndMessaging::*,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub hwnd: isize,
    pid: u32,
    tid: u32,
    started: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub key: Key,
    pub title: String,
    pub app: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Ready,
    Hidden,
    Minimized,
    Protected,
    Closed,
}

fn identity(hwnd: HWND) -> Option<Key> {
    unsafe {
        let mut pid = 0;
        let tid = GetWindowThreadProcessId(hwnd, &mut pid);
        if tid == 0
            || pid == std::process::id()
            || hwnd == GetShellWindow()
            || hwnd == GetDesktopWindow()
            || crate::privacy::marked(hwnd)
            || GetAncestor(hwnd, GA_ROOT) != hwnd
            || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0
        {
            return None;
        }
        let mut class = [0; 256];
        let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        if matches!(
            String::from_utf16_lossy(&class[..n as usize]).as_str(),
            "" | "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut t = [FILETIME::default(); 4];
        let ok = GetProcessTimes(handle, &mut t[0], &mut t[1], &mut t[2], &mut t[3]);
        CloseHandle(handle);
        (ok != 0).then_some(Key {
            hwnd: hwnd as isize,
            pid,
            tid,
            started: ((t[0].dwHighDateTime as u64) << 32) | t[0].dwLowDateTime as u64,
        })
    }
}

impl Key {
    #[cfg(test)]
    pub fn synthetic(id: isize) -> Self {
        Self {
            hwnd: id,
            pid: 0,
            tid: 0,
            started: 0,
        }
    }

    pub fn visibility(self) -> Visibility {
        let hwnd = self.hwnd as HWND;
        if identity(hwnd) != Some(self) {
            return Visibility::Closed;
        }
        unsafe {
            if IsIconic(hwnd) != 0 {
                return Visibility::Minimized;
            }
            let mut affinity = 0;
            if GetWindowDisplayAffinity(hwnd, &mut affinity) != 0 && affinity != WDA_NONE {
                return Visibility::Protected;
            }
            let mut cloaked = 0u32;
            if IsWindowVisible(hwnd) == 0
                || DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4)
                    < 0
                || cloaked != 0
            {
                return Visibility::Hidden;
            }
        }
        Visibility::Ready
    }
}

fn title(hwnd: HWND) -> String {
    let mut text = [0u16; 512];
    let size = unsafe { GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32) };
    String::from_utf16_lossy(&text[..size as usize])
        .trim()
        .to_owned()
}

fn app_name(pid: u32) -> String {
    let mut path = [0u16; 2048];
    let mut size = path.len() as u32;
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if !handle.is_null() {
            let ok = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut size);
            CloseHandle(handle);
            if ok != 0
                && let Some(name) =
                    Path::new(&String::from_utf16_lossy(&path[..size as usize])).file_name()
            {
                return name.to_string_lossy().into_owned();
            }
        }
    }
    format!("Process {pid}")
}

impl Source {
    pub fn check(&self) -> Result<()> {
        ensure!(
            self.key.visibility() == Visibility::Ready
                && title(self.key.hwnd as HWND) == self.title,
            "The window changed. Refresh the picker and select it again."
        );
        Ok(())
    }
}

pub fn list(host: u32) -> Result<Vec<Source>> {
    unsafe extern "system" fn visit(hwnd: HWND, data: isize) -> i32 {
        unsafe { &mut *(data as *mut Vec<HWND>) }.push(hwnd);
        1
    }
    let mut handles = Vec::<HWND>::new();
    if unsafe { EnumWindows(Some(visit), &raw mut handles as isize) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let mut sources = vec![];
    for hwnd in handles {
        let Some(key) = identity(hwnd) else {
            continue;
        };
        if key.pid == host || key.visibility() != Visibility::Ready {
            continue;
        }
        let title = title(hwnd);
        if !title.is_empty() {
            sources.push(Source {
                key,
                title,
                app: app_name(key.pid),
            });
        }
    }
    sources.sort_by_cached_key(|s| (s.app.to_lowercase(), s.title.to_lowercase()));
    Ok(sources)
}

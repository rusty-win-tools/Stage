use windows_sys::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
        },
        System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

pub const READER_TITLE: &str = "Rusty Stage — Private teleprompter";
// A local opt-out understood by both Stage and Mosaic, even without DWM affinity support.
const PRIVATE: *const u16 = w!("RustyStage.Private");

pub fn marked(hwnd: HWND) -> bool {
    unsafe {
        let owner = GetAncestor(hwnd, GA_ROOTOWNER);
        !GetPropW(hwnd, PRIVATE).is_null()
            || (owner != hwnd && !owner.is_null() && !GetPropW(owner, PRIVATE).is_null())
    }
}

pub struct PrivateWindow {
    pub hwnd: isize,
    pub protected: bool,
}

impl PrivateWindow {
    pub fn new(hwnd: isize) -> Self {
        let protected = hwnd != 0
            && unsafe {
                SetPropW(hwnd as HWND, PRIVATE, hwnd as HWND);
                SetWindowDisplayAffinity(hwnd as HWND, WDA_EXCLUDEFROMCAPTURE) != 0
            };
        Self { hwnd, protected }
    }

    pub fn reader() -> Option<Self> {
        // eframe exposes only the root HWND. Search this UI thread, never other apps.
        unsafe extern "system" fn visit(hwnd: HWND, result: isize) -> i32 {
            let mut title = [0u16; 64];
            let count = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
            if title[..count as usize]
                .iter()
                .copied()
                .eq(READER_TITLE.encode_utf16())
            {
                unsafe { *(result as *mut isize) = hwnd as isize };
                return 0;
            }
            1
        }
        let mut hwnd = 0isize;
        unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(visit), (&raw mut hwnd) as isize) };
        (hwnd != 0).then(|| Self::new(hwnd))
    }

    pub fn near_camera(&self, console: &Self) -> bool {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut r = RECT::default();
        unsafe {
            let monitor = MonitorFromWindow(console.hwnd as HWND, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(monitor, &mut info) == 0
                || GetWindowRect(self.hwnd as HWND, &mut r) == 0
            {
                return false;
            }
            let work = info.rcWork;
            let x = work.left + (work.right - work.left - (r.right - r.left)).max(0) / 2;
            SetWindowPos(
                self.hwnd as HWND,
                std::ptr::null_mut(),
                x,
                work.top,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            ) != 0
        }
    }
}

impl Drop for PrivateWindow {
    fn drop(&mut self) {
        let hwnd = self.hwnd as HWND;
        unsafe {
            if !hwnd.is_null()
                && GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) == GetCurrentThreadId()
            {
                RemovePropW(hwnd, PRIVATE);
            }
        }
    }
}

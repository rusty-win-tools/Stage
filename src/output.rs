use crate::{
    compose::Surface,
    geometry::Pixels,
    program::{Control, Mode, Program, Status},
};
use pulse_ui::egui::Context;
use std::{
    io,
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

const CLASS: *const u16 = w!("RustyStageOutput");
const REPAINT: u32 = WM_APP + 1;
const OPEN: u32 = WM_APP + 2;
const LIVE: u32 = WM_APP + 3;
const FREEZE: u32 = WM_APP + 4;
const BLANK: u32 = WM_APP + 5;
const SHUTDOWN: u32 = WM_APP + 6;
const FREEZE_KEY: i32 = 1;
const BLANK_KEY: i32 = 2;

struct Shared {
    program: Mutex<Program>,
    queued: AtomicBool,
    ctx: Context,
}

impl Shared {
    fn new(ctx: &Context) -> Self {
        Self {
            program: Mutex::default(),
            queued: AtomicBool::new(false),
            ctx: ctx.clone(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Program> {
        self.program.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Clone)]
pub struct Publisher {
    hwnd: isize,
    shared: Arc<Shared>,
}

impl Publisher {
    pub fn publish(&self, revision: u64, surface: Arc<Surface>) {
        if self.shared.lock().offer(revision, surface) {
            self.redraw();
        }
    }

    fn redraw(&self) {
        if !self.shared.queued.swap(true, Ordering::AcqRel)
            && unsafe { PostMessageW(self.hwnd as HWND, REPAINT, 0, 0) } == 0
        {
            self.shared.queued.store(false, Ordering::Release);
        }
    }
}

pub struct Output {
    pub publisher: Publisher,
    thread: Option<JoinHandle<()>>,
}

impl Output {
    pub fn new(ctx: &Context) -> io::Result<Self> {
        let shared = Arc::new(Shared::new(ctx));
        let state = shared.clone();
        let (ready, started) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("Stage output".into())
            .spawn(move || {
                let hwnd = match create_window(&state) {
                    Ok(hwnd) => hwnd,
                    Err(e) => {
                        let _ = ready.send(Err(e));
                        return;
                    }
                };
                unsafe {
                    if ready.send(Ok(hwnd as isize)).is_ok() {
                        let mut message = MSG::default();
                        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                            TranslateMessage(&message);
                            DispatchMessageW(&message);
                        }
                    }
                    if IsWindow(hwnd) != 0 {
                        DestroyWindow(hwnd);
                    }
                    UnregisterClassW(CLASS, GetModuleHandleW(null()));
                }
            })?;
        let hwnd = started.recv().map_err(io::Error::other)??;
        Ok(Self {
            publisher: Publisher { hwnd, shared },
            thread: Some(thread),
        })
    }

    pub fn status(&self) -> Status {
        self.publisher.shared.lock().status
    }

    pub fn revise(&self, revision: u64) {
        if self.publisher.shared.lock().revise(revision) {
            self.publisher.redraw();
        }
    }

    pub fn control(&self, command: Control) -> io::Result<()> {
        let (message, token) = match command {
            Control::Open => (OPEN, 0),
            Control::GoLive(ticket) => (LIVE, ticket),
            Control::Freeze => (FREEZE, 0),
            Control::Blank => (BLANK, 0),
            Control::Close => (WM_CLOSE, 0),
        };
        if unsafe { PostMessageW(self.publisher.hwnd as HWND, message, 0, token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            unsafe { PostMessageW(self.publisher.hwnd as HWND, SHUTDOWN, 0, 0) };
            let _ = thread.join();
        }
    }
}

pub fn protect_console(hwnd: isize) -> bool {
    hwnd != 0 && unsafe { SetWindowDisplayAffinity(hwnd as HWND, WDA_EXCLUDEFROMCAPTURE) != 0 }
}

fn create_window(state: &Shared) -> io::Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: GetStockObject(BLACK_BRUSH),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            CLASS,
            w!("Rusty Stage — Output"),
            WS_POPUP | WS_THICKFRAME | WS_SYSMENU | WS_MAXIMIZEBOX,
            64,
            64,
            976,
            556,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            let e = io::Error::last_os_error();
            UnregisterClassW(CLASS, instance);
            return Err(e);
        }
        // The owner thread retains this allocation until after DestroyWindow.
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, std::ptr::from_ref(state) as isize);
        Ok(hwnd)
    }
}

fn redraw(hwnd: HWND) {
    unsafe {
        InvalidateRect(hwnd, null(), 0);
        UpdateWindow(hwnd);
    }
}

fn transition(hwnd: HWND, shared: &Shared, command: Control) {
    let (before, after) = {
        let mut program = shared.lock();
        let before = program.status.mode;
        program.command(command);
        (before, program.status.mode)
    };
    if before == Mode::Closed && after != Mode::Closed {
        let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        let freeze_key = unsafe { RegisterHotKey(hwnd, FREEZE_KEY, mods, b'F'.into()) != 0 };
        let blank_key = unsafe { RegisterHotKey(hwnd, BLANK_KEY, mods, b'B'.into()) != 0 };
        {
            let mut program = shared.lock();
            program.status.freeze_key = freeze_key;
            program.status.blank_key = blank_key;
        }
        unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    }
    redraw(hwnd);
    if after == Mode::Closed && before != Mode::Closed {
        unsafe {
            UnregisterHotKey(hwnd, FREEZE_KEY);
            UnregisterHotKey(hwnd, BLANK_KEY);
            ShowWindow(hwnd, SW_HIDE);
        }
    }
    shared.ctx.request_repaint();
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Shared;
        let Some(shared) = state.as_ref() else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        match msg {
            WM_ERASEBKGND => return 1,
            WM_NCHITTEST => {
                let hit = DefWindowProcW(hwnd, msg, wp, lp);
                return if hit == HTCLIENT as isize {
                    HTCAPTION as isize
                } else {
                    hit
                };
            }
            WM_HOTKEY if wp == FREEZE_KEY as usize => transition(hwnd, shared, Control::Freeze),
            WM_HOTKEY if wp == BLANK_KEY as usize => transition(hwnd, shared, Control::Blank),
            WM_KEYDOWN if wp == VK_ESCAPE as usize => transition(hwnd, shared, Control::Blank),
            WM_SYSCOMMAND if (wp & 0xfff0) == SC_MINIMIZE as usize => {
                transition(hwnd, shared, Control::Close)
            }
            OPEN => transition(hwnd, shared, Control::Open),
            LIVE => transition(hwnd, shared, Control::GoLive(lp)),
            FREEZE => transition(hwnd, shared, Control::Freeze),
            BLANK => transition(hwnd, shared, Control::Blank),
            WM_CLOSE => transition(hwnd, shared, Control::Close),
            REPAINT => {
                shared.queued.store(false, Ordering::Release);
                redraw(hwnd);
            }
            WM_PAINT | WM_PRINTCLIENT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = if msg == WM_PAINT {
                    BeginPaint(hwnd, &mut ps)
                } else {
                    wp as HDC
                };
                let mut client = RECT::default();
                GetClientRect(hwnd, &mut client);
                let surface = shared.lock().present();
                let ok = paint(dc, client.right, client.bottom, surface.as_deref());
                if msg == WM_PAINT {
                    EndPaint(hwnd, &ps);
                }
                if !ok {
                    {
                        let mut program = shared.lock();
                        program.command(Control::Blank);
                        program.status.paint_error = true;
                    }
                    shared.ctx.request_repaint();
                }
            }
            SHUTDOWN => {
                transition(hwnd, shared, Control::Close);
                DestroyWindow(hwnd);
            }
            WM_DESTROY => PostQuitMessage(0),
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        0
    }
}

fn bitmap([width, height]: [usize; 2]) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn paint(dc: HDC, width: i32, height: i32, frame: Option<&Surface>) -> bool {
    if width <= 0 || height <= 0 {
        return true;
    }
    let black = |x, y, w, h| w <= 0 || h <= 0 || unsafe { PatBlt(dc, x, y, w, h, BLACKNESS) != 0 };
    let Some(frame) = frame else {
        return black(0, 0, width, height);
    };
    let [w, h] = frame.size;
    if w == 0 || h == 0 || frame.bgra.len() != w * h {
        black(0, 0, width, height);
        return false;
    }
    let area = Pixels {
        x: 0,
        y: 0,
        w: width as usize,
        h: height as usize,
    }
    .fit(frame.size);
    let (x, y, dw, dh) = (area.x as i32, area.y as i32, area.w as i32, area.h as i32);
    let ok = black(0, 0, width, y)
        && black(0, y + dh, width, height - y - dh)
        && black(0, y, x, dh)
        && black(x + dw, y, width - x - dw, dh)
        && unsafe {
            SetStretchBltMode(dc, COLORONCOLOR);
            StretchDIBits(
                dc,
                x,
                y,
                dw,
                dh,
                0,
                0,
                w as i32,
                h as i32,
                frame.bgra.as_ptr().cast(),
                &bitmap(frame.size),
                DIB_RGB_COLORS,
                SRCCOPY,
            ) > 0
        };
    if !ok {
        black(0, 0, width, height);
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        board::{Scene, synthetic},
        compose::compose,
        feed::{Feed, Feeds},
        geometry::Region,
        source::Key,
        wgc::{Apartment, Device, Image, PERIOD, Poll, Stream},
    };
    use pulse_ui::egui::{Color32, ColorImage};

    #[test]
    #[ignore = "Requires Windows Graphics Capture; targets only the test's own synthetic window"]
    fn own_output_round_trip() -> anyhow::Result<()> {
        let _apartment = Apartment::enter()?;
        let gpu = Device::new()?;
        let output = Output::new(&Context::default())?;
        let hwnd = output.publisher.hwnd;
        let key = Key::synthetic(1);
        let mut scene = Scene::new("Synthetic".into());
        let mut layer = synthetic(1, [16, 9]);
        layer.masks.push(Region {
            right: 0.5,
            ..Region::FULL
        });
        scene.commit(layer, None);
        let send = |color| {
            let image = Image {
                window: [16, 9],
                area: Region::FULL.pixels([16, 9], true).unwrap(),
                pixels: Arc::new(ColorImage::filled([16, 9], color)),
            };
            let picture = compose(&scene, &Feeds::from([(key, Feed::Live(image))]), [160, 90]);
            output.publisher.publish(0, picture.output);
        };
        // Do not register global hotkeys or enumerate any user windows during this test.
        output.publisher.shared.lock().command(Control::Open);
        assert_ne!(
            unsafe {
                SetWindowPos(
                    hwnd as HWND,
                    HWND_BOTTOM,
                    12,
                    12,
                    176,
                    106,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
            },
            0
        );
        send(Color32::RED);
        output.control(Control::GoLive(output.status().ticket))?;
        let mut capture = Stream::open(&gpu, hwnd, 1_000_000)?;
        let mut verify = |expected: Color32| -> anyhow::Result<()> {
            let mut last = None;
            for _ in 0..35 {
                thread::sleep(PERIOD);
                if let Poll::Fresh(frame) = capture.poll(&gpu, Region::FULL, 1_000_000)? {
                    let [w, h] = frame.window;
                    let left = frame.pixels[(w / 4, h / 2)];
                    let right = frame.pixels[(3 * w / 4, h / 2)];
                    last = Some((w, h, left, right));
                    if left == Color32::BLACK && right == expected {
                        return Ok(());
                    }
                }
            }
            let status = output.status();
            anyhow::bail!(
                "Synthetic output: expected {expected:?}, received {last:?}; mode={:?}, paint error={}",
                status.mode,
                status.paint_error
            )
        };
        verify(Color32::RED)?;
        send(Color32::BLUE);
        verify(Color32::BLUE)?;
        output.control(Control::Blank)?;
        verify(Color32::BLACK)?;
        Ok(())
    }

    #[test]
    fn native_paint_draws_pixels_letterbox_and_blank_to_memory_dc() {
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            assert!(!dc.is_null());
            let mut ptr = null_mut();
            let target =
                CreateDIBSection(dc, &bitmap([4, 4]), DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
            assert!(!target.is_null() && !ptr.is_null());
            let old = SelectObject(dc, target);
            let frame = Surface {
                size: [2, 1],
                bgra: vec![0xffff0000, 0xff0000ff],
            };
            assert!(paint(dc, 4, 4, Some(&frame)));
            GdiFlush();
            let pixels = std::slice::from_raw_parts(ptr.cast::<u32>(), 16);
            assert_eq!(pixels[0] & 0xffffff, 0);
            assert_eq!(pixels[4] & 0xffffff, 0xff0000);
            assert_eq!(pixels[7] & 0xffffff, 0x0000ff);
            assert_eq!(pixels[15] & 0xffffff, 0);
            assert!(paint(dc, 4, 4, None));
            GdiFlush();
            assert!((0..16).all(|i| *ptr.cast::<u32>().add(i) & 0xffffff == 0));
            SelectObject(dc, old);
            DeleteObject(target);
            DeleteDC(dc);
        }
    }
}

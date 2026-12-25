#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::{cell::Cell, mem::*, path::PathBuf, ptr::*};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::*,
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};
pub const W: i32 = 402;
pub const H: i32 = 472;
pub const GAP: i32 = 5;
const TRAY: u32 = WM_APP + 43;
pub const REVEAL: u32 = WM_APP + 44;
pub const TITLE: &str = "LitePulse · 性能悬浮窗";
thread_local! {
static CODE:Cell<i32>=const{Cell::new(0)};
static GRAB:Cell<Option<(i32,i32)>>=const{Cell::new(None)};
static STRIP:Cell<(i32,i32,i32,i32)>=const{Cell::new((0,0,0,0))};
static LOCKED:Cell<bool>=const{Cell::new(false)};
static CLICK:Cell<u64>=const{Cell::new(0)};
static LAST:Cell<u64>=const{Cell::new(0)};
static NEED:Cell<u64>=const{Cell::new(0)};
}
pub fn clock() -> u64 {
    unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() }
}
pub fn dirty() {
    NEED.set(clock() + 45)
}
pub fn pointer() -> (i32, i32) {
    unsafe {
        let mut p = zeroed();
        GetCursorPos(&mut p);
        (p.x, p.y)
    }
}
pub fn take() -> i32 {
    CODE.replace(0)
}
pub fn grabbed() -> bool {
    GRAB.get().is_some()
}
pub fn inside((x, y): (i32, i32), (l, t, w, h): (i32, i32, i32, i32)) -> bool {
    x >= l && x < l + w && y >= t && y < t + h
}
unsafe extern "system" fn hook(
    h: HWND,
    m: u32,
    w: usize,
    l: isize,
    _id: usize,
    _data: usize,
) -> isize {
    match m {
        WM_NCCALCSIZE => return 0,
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        WM_NCHITTEST => {
            return if LOCKED.get() && inside(pointer(), STRIP.get()) {
                HTTRANSPARENT as isize
            } else {
                HTCLIENT as isize
            };
        }
        WM_ERASEBKGND => return 1,
        WM_PAINT if clock() > NEED.get() && clock().saturating_sub(LAST.get()) < 1500 => {
            ValidateRect(h, null());
            return 0;
        }
        WM_PAINT => LAST.set(clock()),
        REVEAL => {
            CODE.set(20);
            return 0;
        }
        TRAY => {
            match l as u32 {
                WM_LBUTTONUP => CODE.set(20),
                WM_RBUTTONUP => CODE.set(21),
                _ => {}
            }
            return 0;
        }
        WM_CLOSE => {
            CODE.set(99);
            return 0;
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            CODE.set(23);
            return 0;
        }
        WM_RBUTTONUP => {
            CODE.set(22);
            return 0;
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if inside(pointer(), STRIP.get()) => {
            let now = clock();
            let prev = CLICK.replace(now);
            if m == WM_LBUTTONDBLCLK || now.saturating_sub(prev) < GetDoubleClickTime() as u64 {
                CLICK.set(0);
                CODE.set(4);
                return 0;
            }
            let pt = pointer();
            let mut r: RECT = zeroed();
            GetWindowRect(h, &mut r);
            GRAB.set(Some((pt.0 - r.left, pt.1 - r.top)));
            SetCapture(h);
            return 0;
        }
        WM_MOUSEMOVE if grabbed() => {
            if let Some((dx, dy)) = GRAB.get() {
                let (x, y) = pointer();
                let mut r: RECT = zeroed();
                GetWindowRect(h, &mut r);
                if x - dx == r.left && y - dy == r.top {
                    return 0;
                }
                let mut b = STRIP.get();
                b.0 += x - dx - r.left;
                b.1 += y - dy - r.top;
                STRIP.set(b);
                SetWindowPos(
                    h,
                    null_mut(),
                    x - dx,
                    y - dy,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                CLICK.set(0);
            }
            return 0;
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED if grabbed() => {
            GRAB.set(None);
            ReleaseCapture();
            CODE.set(24);
            return 0;
        }
        _ => {}
    }
    DefSubclassProc(h, m, w, l)
}
fn config_path() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join("MixMeter")
        .join("position.ini")
}
pub struct Desk {
    pub hwnd: isize,
    pub mini: bool,
    pub gpu: bool,
    pub net: bool,
    pub lock: bool,
    pub panel: bool,
    pub hover: bool,
    pub mem: bool,
    pub alpha: i32,
    pub show: bool,
    pub x: i32,
    pub y: i32,
    pub centered: bool,
    pub scale: f32,
    pub strip: (i32, i32, i32, i32),
    pub pane: (i32, i32, i32, i32),
    pub top: bool,
    pub test: bool,
    pub tiny: bool,
}
impl Desk {
    pub fn new(test: bool) -> Self {
        let data = std::fs::read_to_string(config_path()).unwrap_or_default();
        let vals: Vec<_> = data
            .trim()
            .split(',')
            .map(|s| s.parse::<i32>().unwrap_or(0))
            .collect();
        let get = |idx: usize, fallback: i32| vals.get(idx).copied().unwrap_or(fallback);
        Self {
            hwnd: 0,
            x: get(0, 0)
                + if vals.len() == 11 && get(3, 1) == 1 {
                    if get(4, 1) == 1 { 31 } else { 21 }
                } else {
                    0
                },
            y: get(1, 0),
            centered: get(2, 1) != 0,
            mini: get(3, 1) != 0,
            gpu: get(4, 1) != 0,
            net: get(5, 1) != 0,
            lock: get(6, 0) != 0,
            alpha: get(7, 82).clamp(50, 100),
            panel: get(8, 0) != 0,
            hover: get(9, 1) != 0,
            mem: get(10, 0) != 0,
            tiny: get(12, 1) != 0,
            scale: 1.,
            show: true,
            strip: (0, 0, 0, 0),
            pane: (0, 0, 0, 0),
            top: true,
            test,
        }
    }
    pub fn save(&self) {
        if self.test {
            return;
        }
        let a = [
            self.x,
            self.y,
            self.centered as i32,
            self.mini as i32,
            self.gpu as i32,
            self.net as i32,
            self.lock as i32,
            self.alpha,
            self.panel as i32,
            self.hover as i32,
            self.mem as i32,
            1, // Reserved for old settings files.
            self.tiny as i32,
        ];
        let path = config_path();
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        let _ = std::fs::write(path, a.map(|v| v.to_string()).join(","));
    }
    pub fn sw(&self) -> i32 {
        let n = if self.gpu { 3 } else { 2 };
        if self.mini && self.tiny {
            64 * n
        } else if self.mini {
            85 * n
        } else {
            119 * n + if self.net { 108 } else { 0 }
        }
    }
    pub fn sh(&self) -> i32 {
        if self.mini && self.tiny {
            26
        } else if self.mini {
            34
        } else {
            44
        }
    }
    pub fn drag_done(&mut self) {
        let r = STRIP.get();
        self.x = r.0;
        self.y = r.1;
        self.centered = false;
    }
    pub fn setup(&mut self, h: HWND) {
        unsafe {
            self.hwnd = h as isize;
            SetWindowSubclass(h, Some(hook), 1, 0);
            SetWindowTextW(
                h,
                wide(if self.test {
                    "LitePulse · GPUI 验证"
                } else {
                    TITLE
                })
                .as_ptr(),
            );
            SetWindowLongW(h, GWL_STYLE, WS_POPUP as i32);
            SetWindowLongW(
                h,
                GWL_EXSTYLE,
                GetWindowLongW(h, GWL_EXSTYLE) | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as i32,
            );
            if !self.test {
                self.tray(true)
            }
            self.place(false)
        }
    }
    pub fn tray(&self, on: bool) {
        unsafe {
            let mut data: NOTIFYICONDATAW = zeroed();
            data.cbSize = size_of_val(&data) as _;
            data.hWnd = self.hwnd as _;
            data.uID = 42;
            data.uFlags = NIF_TIP | NIF_ICON | NIF_MESSAGE;
            data.uCallbackMessage = TRAY;
            data.hIcon = LoadIconW(GetModuleHandleW(null()), 1usize as _);
            if data.hIcon.is_null() {
                data.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
            }
            let tip = wide("LitePulse  ·  左键显示并解锁，右键设置");
            data.szTip[..tip.len()].copy_from_slice(&tip);
            Shell_NotifyIconW(if on { NIM_ADD } else { NIM_DELETE }, &data);
        }
    }
    pub fn place(&mut self, open: bool) {
        unsafe {
            let h = self.hwnd as HWND;
            let monitor = MonitorFromPoint(
                POINT {
                    x: self.x,
                    y: self.y,
                },
                if self.centered {
                    MONITOR_DEFAULTTOPRIMARY
                } else {
                    MONITOR_DEFAULTTONEAREST
                },
            );
            let mut info: MONITORINFO = zeroed();
            info.cbSize = size_of_val(&info) as _;
            GetMonitorInfoW(monitor, &mut info);
            let area = info.rcWork;
            self.scale = (GetDpiForWindow(h) as f32 / 96.).max(1.);
            let s = |x: i32| (x as f32 * self.scale).round() as i32;
            let (w, sh) = (s(self.sw()), s(self.sh()));
            if self.centered {
                self.x = area.left + (area.right - area.left - w) / 2;
                self.y = area.top + s(6)
            }
            if self.test {
                self.x = area.left + 45;
                self.y = area.top + 60;
            }
            self.x = self.x.max(area.left).min(area.right - w);
            self.y = self.y.max(area.top).min(area.bottom - sh);
            let px = (self.x + (w - s(W)) / 2)
                .max(area.left)
                .min(area.right - s(W));
            self.top = self.y + sh + s(GAP + H) <= area.bottom;
            let py = if self.top {
                self.y + sh + s(GAP)
            } else {
                self.y - s(GAP + H)
            };
            self.strip = (self.x, self.y, w, sh);
            self.pane = (px, py, s(W), s(H));
            STRIP.set(self.strip);
            LOCKED.set(self.lock);
            let (x, y, cw, ch) = if open {
                let x = px.min(self.x);
                let y = py.min(self.y);
                (
                    x,
                    y,
                    (px + s(W)).max(self.x + w) - x,
                    (py + s(H)).max(self.y + sh) - y,
                )
            } else {
                self.strip
            };
            dirty();
            let flags = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            let desired = if self.lock && !open {
                flags | WS_EX_TRANSPARENT
            } else {
                flags & !WS_EX_TRANSPARENT
            };
            if flags != desired {
                SetWindowLongW(h, GWL_EXSTYLE, desired as i32);
            }
            SetWindowPos(
                h,
                HWND_TOPMOST,
                x,
                y,
                cw,
                ch,
                SWP_NOACTIVATE
                    | SWP_FRAMECHANGED
                    | if self.show {
                        SWP_SHOWWINDOW
                    } else {
                        SWP_HIDEWINDOW
                    },
            );
        }
    }
}
pub fn send(code: i32) {
    CODE.set(code)
}
pub fn invalidate(hwnd: isize) {
    unsafe {
        InvalidateRect(hwnd as HWND, null(), 0);
    }
}

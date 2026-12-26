//! Win32 window subclass, tray icon and DPI-aware positioning.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::{mem::*, ptr::*};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::*, SystemServices::MK_LBUTTON},
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};
const TRAY: u32 = WM_APP + 43;
pub const REVEAL: u32 = WM_APP + 44;
#[derive(Clone, Copy)]
struct Grab {
    anchor: (i32, i32),
    threshold: (i32, i32),
    moved: bool,
}

thread_local! {
static GRAB:Cell<Option<Grab>>=const{Cell::new(None)};
static STRIP:Cell<(i32,i32,i32,i32)>=const{Cell::new((0,0,0,0))};
static LOCKED:Cell<bool>=const{Cell::new(false)};
static LAST:Cell<u64>=const{Cell::new(0)};
static NEED:Cell<u64>=const{Cell::new(0)};
}
pub fn clock() -> u64 {
    // Preserve system uptime for the dashboard, but use a high resolution
    // monotonic clock between frames instead of a quantized system tick.
    use std::{sync::OnceLock, time::Instant};
    static START: OnceLock<(Instant, u64)> = OnceLock::new();
    let (start, uptime) = START.get_or_init(|| {
        (Instant::now(), unsafe {
            windows_sys::Win32::System::SystemInformation::GetTickCount64()
        })
    });
    uptime + start.elapsed().as_millis() as u64
}

// Only wait for the compositor while animating, always on a worker. Skip
// whole refreshes above 120 Hz to keep a steady cadence on fast displays.
pub(super) async fn next_frame(hz: Option<u32>) {
    let start = std::time::Instant::now();
    for _ in 0..hz.unwrap_or(60).div_ceil(120).clamp(1, 4) {
        if unsafe { windows_sys::Win32::Graphics::Dwm::DwmFlush() } < 0 {
            break;
        }
    }
    // A disconnected or sleeping display can return immediately.
    if start.elapsed() < Duration::from_millis(1) {
        Timer::after(Duration::from_millis(15)).await;
    }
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
pub fn grabbed() -> bool {
    GRAB.get().is_some_and(|g| g.moved)
}

unsafe fn drag_to(h: HWND, (x, y): (i32, i32)) {
    let Some(mut grab) = GRAB.get() else { return };
    let (dx, dy) = (x - grab.anchor.0, y - grab.anchor.1);
    if (dx == 0 && dy == 0)
        || (!grab.moved && dx.abs() < grab.threshold.0 && dy.abs() < grab.threshold.1)
    {
        return;
    }
    let mut r: RECT = zeroed();
    if GetWindowRect(h, &mut r) == 0 {
        return;
    }
    grab.anchor = (x, y);
    grab.moved = true;
    GRAB.set(Some(grab));
    let mut b = STRIP.get();
    b.0 += dx;
    b.1 += dy;
    STRIP.set(b);
    SetWindowPos(
        h,
        null_mut(),
        r.left + dx,
        r.top + dy,
        0,
        0,
        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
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
                WM_RBUTTONUP => CODE.set(22),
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
            let dpi = GetDpiForWindow(h);
            GRAB.set(Some(Grab {
                anchor: pointer(),
                threshold: (
                    GetSystemMetricsForDpi(SM_CXDRAG, dpi).max(1),
                    GetSystemMetricsForDpi(SM_CYDRAG, dpi).max(1),
                ),
                moved: false,
            }));
            SetCapture(h);
            return 0;
        }
        WM_MOUSEMOVE if GRAB.get().is_some() && w & MK_LBUTTON as usize != 0 => {
            drag_to(h, pointer());
            return 0;
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED | WM_CANCELMODE | WM_MOUSEMOVE if GRAB.get().is_some() => {
            let pt = pointer();
            if m == WM_LBUTTONUP {
                drag_to(h, pt);
            }
            // ReleaseCapture may synchronously dispatch WM_CAPTURECHANGED.
            let grab = GRAB.take();
            if GetCapture() == h {
                ReleaseCapture();
            }
            if let Some(grab) = grab {
                if grab.moved {
                    CODE.set(24);
                } else if m == WM_LBUTTONUP && inside(pt, STRIP.get()) {
                    CODE.set(31);
                }
            }
            return 0;
        }
        _ => {}
    }
    DefSubclassProc(h, m, w, l)
}
impl Desk {
    pub fn begin_panel(&mut self) {
        self.panel_bounds = Some(self.window_bounds(true));
    }

    // Moving a transparent HWND before Present moves the old picture too.
    // Reserve the band once on expansion, before any page is visible.
    pub(super) fn fit_panel(&mut self, area: Area, open: bool, geo: &Geometry) {
        if !open {
            self.panel_bounds = None;
            return;
        }
        let Some((old_x, old_y, old_w, old_h)) = self.panel_bounds else {
            return;
        };
        let (x, y, w, h) = self.content_bounds(true);
        let widest = METRICS
            .into_iter()
            .map(|metric| {
                Module {
                    metric,
                    style: Style::Trend,
                }
                .width(LABEL_MAX, GAP_MAX)
            })
            .max()
            .unwrap();
        // A narrow side dock only needs room for its columns and a pane
        // beside them. Avoid a full-monitor render target on large displays.
        let mut left = area.left;
        let mut right = area.right;
        if self.dock.x != Edge::Free && self.dock.columns > 0 {
            let max_rows =
                ((self.height_limit - 2 * BACKDROP_INSET.1 + 4) / (geo.row_height + 4)).max(1);
            let min_cols = METRICS.len().div_ceil(max_rows as usize) as i32;
            let strip = self.dock.columns.max(min_cols) * widest + 2 * BACKDROP_INSET.0;
            let band = ((strip + GAP + W) as f32 * self.scale).ceil() as i32;
            if self.dock.x == Edge::Start {
                right = (left + band).max(x + w).max(old_x + old_w).min(right);
            } else {
                left = (right - band).min(x).min(old_x).max(left);
            }
        }
        // Once the band fits, retain it through edits and interrupted animations.
        if old_x == left
            && old_x + old_w == right
            && old_y >= area.top
            && old_y + old_h <= area.bottom
            && old_y <= y
            && y + h <= old_y + old_h
        {
            return;
        }
        let mut columns = (self.width_limit - 2 * BACKDROP_INSET.0) / widest;
        if self.dock.x != Edge::Free {
            columns = columns.min(self.dock.columns);
        }
        let rows = METRICS.len().div_ceil(columns.max(1) as usize) as i32;
        let max_height = (geo.row_height + 4) * rows - 4 + 2 * BACKDROP_INSET.1;
        let extra = ((max_height as f32 * self.scale).ceil() as i32 - self.strip.3).max(0);
        let above = if self.dock.y == Edge::End {
            extra
        } else {
            (self.strip.1 + self.strip.3 + extra - area.bottom).clamp(0, extra)
        };
        let top = (y - above).min(old_y).max(area.top);
        let bottom = (y + h + extra - above).max(old_y + old_h).min(area.bottom);
        self.panel_bounds = Some((left, top, right - left, bottom - top));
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
                    window_title()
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
            let tip = wide("LitePulse  ·  点击打开概览，左键同时解锁小条");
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
            let dpi = (GetDpiForWindow(h) as f32 / 96.).max(1.);
            let (x, y, cw, ch) = self.layout_window(
                Area {
                    left: area.left,
                    top: area.top,
                    right: area.right,
                    bottom: area.bottom,
                },
                dpi,
                open,
            );
            let (px, py, pw, ph) = self.pane;
            let (_, _, w, sh) = self.strip;
            let covered =
                px < self.x + w && px + pw > self.x && py < self.y + sh && py + ph > self.y;
            STRIP.set(if open && covered {
                (0, 0, 0, 0)
            } else {
                self.strip
            });
            LOCKED.set(self.lock);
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
pub fn invalidate(hwnd: isize) {
    unsafe {
        InvalidateRect(hwnd as HWND, null(), 0);
    }
}

#[test]
fn overview_and_settings_share_one_surface_until_the_panel_closes() {
    let area = Area {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1400,
    };
    for smart in [false, true] {
        let mut d = Desk::from_config(false, "697,0,0\n1|cpu:1,ram:1,read:0,write:0");
        d.smart.enabled = smart;
        d.scene = smart.then_some(Scene::Office);
        let compact = d.layout_window(area, 1., false);
        d.begin_panel();
        let expanded = d.layout_window(area, 1., true);
        let pane = d.visible_pane();
        let strip = d.strip;
        assert_eq!(reflow::union(expanded, d.content_bounds(true)), expanded);
        for _ in 0..5 {
            assert_eq!(d.layout_window(area, 1., true), expanded);
            assert_eq!(d.visible_pane(), pane);
            assert_eq!(d.strip, strip);
        }
        assert_eq!(d.layout_window(area, 1., false), compact);
        assert!(d.panel_bounds.is_none());
    }
}

#[test]
fn single_column_panel_can_expand_without_covering_a_whole_4k_monitor() {
    let area = Area {
        left: -3840,
        top: -352,
        right: 0,
        bottom: 1792,
    };
    for edge in [Edge::Start, Edge::End] {
        let mut d = Desk::from_config(false, "-3840,-352,0\n1|cpu:1,ram:1");
        d.dock = Dock {
            x: edge,
            y: Edge::Start,
            columns: 1,
        };
        d.layout_window(area, 1.5, false);
        d.begin_panel();
        let expanded = d.layout_window(area, 1.5, true);
        assert!(expanded.2 < (area.right - area.left) / 2);
        for metric in METRICS {
            if !d.layout.has(metric) {
                d.layout.edit(Edit::Toggle(metric));
            }
            assert_eq!(d.layout_window(area, 1.5, true), expanded);
            assert_eq!(reflow::union(expanded, d.content_bounds(true)), expanded);
        }
    }
}

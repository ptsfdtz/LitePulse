//! Win32 window subclass, tray icon and DPI-aware positioning.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::{mem::*, ptr::*};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::SystemServices::MK_LBUTTON,
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};
mod input;
mod tray;
pub const REVEAL: u32 = WM_APP + 44;
#[derive(Clone, Copy)]
struct Grab {
    drag: StripDrag,
    threshold: (i32, i32),
    moved: bool,
}

impl Grab {
    fn finish(self, released_on_strip: bool) {
        if self.moved {
            send(24);
        } else if released_on_strip {
            send(OPEN_DETAILS);
        }
    }
}

thread_local! {
    static GRAB: Cell<Option<Grab>> = const { Cell::new(None) };
    static STRIP: Cell<Placement> = Cell::new(Placement::default());
    static PENDING_DRAG: Cell<Option<StripDrag>> = const { Cell::new(None) };
    static PANE: Cell<Option<(i32, i32, i32, i32)>> = const { Cell::new(None) };
    static PASSIVE_STRIP: Cell<bool> = const { Cell::new(false) };
    static DISPLAY_CHANGED: Cell<bool> = const { Cell::new(false) };
}

// SetWindowPos can deliver a DPI change in the middle of a drag or startup.
// Keep the layout request independent of the pending user command.
fn request_display_change() {
    DISPLAY_CHANGED.set(true);
    request_frame();
}

pub fn take_display_change() -> bool {
    DISPLAY_CHANGED.replace(false)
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

fn hit_test(point: (i32, i32)) -> isize {
    let on_panel = PANE.get().is_some_and(|pane| inside(point, pane));
    if on_panel || grabbed() || (!PASSIVE_STRIP.get() && inside(point, STRIP.get().bounds)) {
        HTCLIENT as isize
    } else {
        HTTRANSPARENT as isize
    }
}

fn drag_to((x, y): (i32, i32)) {
    let Some(mut grab) = GRAB.get() else { return };
    let (dx, dy) = (x - grab.drag.pointer.0, y - grab.drag.pointer.1);
    if (dx == 0 && dy == 0)
        || (!grab.moved && dx.abs() < grab.threshold.0 && dy.abs() < grab.threshold.1)
    {
        return;
    }
    // Use one native move per frame, even with a high polling rate mouse.
    // Keep the final position until the UI loop sees the release command.
    let first = !grab.moved;
    grab.drag.pointer = (x, y);
    grab.moved = true;
    GRAB.set(Some(grab));
    PENDING_DRAG.set(Some(grab.drag));
    if first {
        request_frame();
    }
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
            // Use the tested screen point, including negative monitor origins.
            return hit_test((l as i16 as i32, (l >> 16) as i16 as i32));
        }
        WM_ERASEBKGND => return 1,
        REVEAL => {
            send(20);
            return 0;
        }
        tray::CALLBACK => {
            tray::handle(h, w, l);
            return 0;
        }
        _ if tray::taskbar_created(m) => {
            tray::install(h);
            return 0;
        }
        WM_CLOSE => {
            send(99);
            return 0;
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            // Let GPUI update its display and input scale before the next layout.
            request_display_change();
        }
        // Keep GPUI's right-button release from ending a native left drag.
        WM_RBUTTONDOWN | WM_RBUTTONDBLCLK | WM_RBUTTONUP if GRAB.get().is_some() => return 0,
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK
            if !PASSIVE_STRIP.get() && inside(pointer(), STRIP.get().bounds) =>
        {
            let dpi = GetDpiForWindow(h);
            GRAB.set(Some(Grab {
                drag: STRIP.get().grab(pointer()),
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
            drag_to(pointer());
            return 0;
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED | WM_CANCELMODE | WM_MOUSEMOVE if GRAB.get().is_some() => {
            let pt = pointer();
            if m == WM_LBUTTONUP {
                drag_to(pt);
            }
            // ReleaseCapture may synchronously dispatch WM_CAPTURECHANGED.
            let grab = GRAB.take();
            if GetCapture() == h {
                ReleaseCapture();
            }
            if let Some(grab) = grab {
                grab.finish(m == WM_LBUTTONUP && inside(pt, STRIP.get().bounds));
            }
            return 0;
        }
        _ => {}
    }
    DefSubclassProc(h, m, w, l)
}
impl Desk {
    pub fn sync_pane(&self, pane: (i32, i32, i32, i32)) {
        // Reflow can move the panel inside the existing native surface.
        if PANE.replace(Some(pane)) != Some(pane) && self.passive {
            unsafe { input::mask_pane(self.hwnd as HWND, pane) };
        }
    }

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

    pub fn poll_drag(&mut self) -> bool {
        if let Some(drag) = PENDING_DRAG.take() {
            self.drag = Some(drag);
            return true;
        }
        false
    }
    pub fn setup(&mut self, h: HWND) {
        unsafe {
            self.hwnd = h as isize;
            SetWindowSubclass(h, Some(hook), 1, 0);
            SetWindowTextW(
                h,
                wide(if self.test {
                    tr("LitePulse · GPUI 验证", "LitePulse · GPUI check")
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
                self.init_tray()
            }
            self.place(false)
        }
    }
    // GPUI builds the first scene before setup() shows the HWND. Position the
    // strip inside the shared smart-mode bounds before that initial paint.
    pub fn attach_window(&mut self, hwnd: isize) {
        self.hwnd = hwnd;
        if self.smart.enabled {
            let _ = self.layout_on_monitor(false);
        }
    }

    fn layout_on_monitor(&mut self, open: bool) -> Option<(i32, i32, i32, i32)> {
        unsafe {
            let h = self.hwnd as HWND;
            let dragging = self.drag.is_some();
            // The saved full-width anchor can extend onto an adjacent
            // display when a compact strip sits near a monitor seam.
            let anchor = if self.scene.is_some() && self.strip.2 != 0 {
                (self.strip.0, self.strip.1)
            } else {
                (self.x, self.y)
            };
            let (x, y) = self.drag.map_or(anchor, |drag| drag.pointer);
            let monitor = MonitorFromPoint(
                POINT { x, y },
                if self.centered && !dragging {
                    MONITOR_DEFAULTTOPRIMARY
                } else {
                    MONITOR_DEFAULTTONEAREST
                },
            );
            let mut info: MONITORINFO = zeroed();
            info.cbSize = size_of_val(&info) as _;
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return None;
            }
            let area = info.rcWork;
            // On launch, the HWND may still be on a different display.
            let (mut dx, mut dy) = (0, 0);
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) < 0 || dx == 0 {
                dx = GetDpiForWindow(h);
            }
            let dpi = (dx as f32 / 96.).max(1.);
            Some(self.layout_window(
                Area {
                    left: area.left,
                    top: area.top,
                    right: area.right,
                    bottom: area.bottom,
                },
                dpi,
                open,
            ))
        }
    }

    pub fn place(&mut self, open: bool) {
        let dragging = self.drag.is_some();
        let Some((x, y, cw, ch)) = self.layout_on_monitor(open) else {
            return;
        };
        unsafe {
            let h = self.hwnd as HWND;
            let (px, py, pw, ph) = self.pane;
            let (sx, sy, w, sh) = self.strip;
            let covered = px < sx + w && px + pw > sx && py < sy + sh && py + ph > sy;
            let mut placement = self.placement();
            if open && covered {
                placement.bounds = (0, 0, 0, 0);
            }
            STRIP.set(placement);
            let pane = open.then(|| self.visible_pane());
            let pane_moved = PANE.replace(pane) != pane;
            PASSIVE_STRIP.set(self.passive);
            if dragging && self.show && !open {
                let mut rect = zeroed();
                let mut flags = SWP_NOACTIVATE | SWP_NOZORDER;
                if GetWindowRect(h, &mut rect) != 0
                    && (rect.right - rect.left, rect.bottom - rect.top) == (cw, ch)
                {
                    if (rect.left, rect.top) == (x, y) {
                        return;
                    }
                    flags |= SWP_NOSIZE;
                }
                SetWindowPos(h, null_mut(), x, y, cw, ch, flags);
                return;
            }
            let changed = input::set_style(h, self.passive, open);
            if !changed
                && !pane_moved
                && (self.panel_bounds.is_some() || self.surface_bounds.is_some())
                && self.show
                && IsWindowVisible(h) != 0
            {
                let mut rect = zeroed();
                if GetWindowRect(h, &mut rect) != 0
                    && (
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                    ) == (x, y, cw, ch)
                {
                    return;
                }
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
            if self.passive
                && let Some(pane) = pane
            {
                input::mask_pane(h, pane);
            }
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

#[test]
fn editor_passes_through_unused_space_and_keeps_the_pane_interactive() {
    STRIP.set(Placement {
        bounds: (-680, 0, 360, 36),
        ..Default::default()
    });
    PANE.set(Some((-905, 41, 810, 540)));
    assert_eq!(hit_test((-500, 20)), HTCLIENT as isize);
    assert_eq!(hit_test((-950, 50)), HTTRANSPARENT as isize);
    assert_eq!(hit_test((-500, 39)), HTTRANSPARENT as isize);
    PASSIVE_STRIP.set(true);
    assert_eq!(hit_test((-500, 20)), HTTRANSPARENT as isize);
    assert_eq!(hit_test((-500, 50)), HTCLIENT as isize);
    PASSIVE_STRIP.set(false);
    PANE.set(None);
    STRIP.set(Placement::default());
}

#[test]
fn left_click_opens_details_but_drag_and_cancel_do_not() {
    let placement = Placement {
        bounds: (0, 0, 360, 36),
        scale: 1.,
        ..Default::default()
    };
    for (distance, released_on_strip, expected) in [
        (0, true, OPEN_DETAILS),
        (3, true, OPEN_DETAILS),
        (0, false, 0),
        (4, true, 24),
        (25, false, 24),
    ] {
        GRAB.set(Some(Grab {
            drag: placement.grab((12, 8)),
            threshold: (4, 4),
            moved: false,
        }));
        drag_to((12 + distance, 8));
        GRAB.take().unwrap().finish(released_on_strip);
        assert_eq!(super::take(), expected);
        PENDING_DRAG.set(None);
    }
}

#[test]
fn rapid_drop_applies_only_the_last_pointer_sample_after_release() {
    let mut d = Desk::from_config(true, "");
    let area = Area {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };
    d.layout_window(area, 1., false);
    GRAB.set(Some(Grab {
        drag: d.placement().grab((d.x + 12, d.y + 8)),
        threshold: (4, 4),
        moved: false,
    }));
    drag_to((2, 400));
    assert!(grabbed());
    assert_eq!(super::take(), 0);
    drag_to((960, 200));
    drag_to((1919, 1039));
    assert!(!REQUESTED.get());
    GRAB.take().unwrap().finish(false);
    assert_eq!(super::take(), 24);
    assert!(!grabbed());
    assert!(d.poll_drag());
    d.layout_window(area, 1., false);
    assert_eq!((d.x + d.strip.2, d.y + d.strip.3), (1920, 1040));
    assert!(!d.poll_drag());
}

#[test]
fn display_changes_coalesce_without_overwriting_user_commands() {
    for code in [OPEN_DETAILS, OPEN_SETTINGS, 24, 30] {
        send(code);
        request_display_change();
        request_display_change();
        assert_eq!(super::take(), code);
        assert!(take_display_change());
        assert!(!take_display_change());
    }
}

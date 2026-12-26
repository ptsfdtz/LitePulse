#![cfg_attr(windows, windows_subsystem = "windows")]
#![allow(unsafe_op_in_unsafe_fn)]
mod design;
mod desktop;
mod i18n;
mod modules;
mod smart;
mod stats;
use desktop::*;
use gpui::{
    App, Application, Bounds, Timer, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions, point, prelude::*, px, size,
};
use i18n::tr;
use modules::*;
#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use smart::{SCENES, Scene, Smart};
use stats::*;
use std::{cell::RefCell, rc::Rc, time::Duration};
#[cfg(windows)]
use windows_sys::Win32::{Foundation::*, System::Threading::*, UI::WindowsAndMessaging::*};
#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
// Exact critically damped spring updates keep velocity across reversals.
// Indices 0..=2 match the settings switches in display order.
const BACK: usize = 0;
const ALPHA_TAB: usize = 3;
const OPACITY: usize = 4;
const SORT: usize = 5;
const ENTER: usize = 6;
const REVEAL_PANEL: usize = 7;
const COUNT: usize = 8;
struct Motion {
    v: [f32; COUNT],
    speed: [f32; COUNT],
}
impl Motion {
    fn targets(d: &Desk, open: bool) -> [f32; COUNT] {
        let mut v = [0.; COUNT];
        for (i, enabled) in [d.panel, d.hover, d.lock].into_iter().enumerate() {
            v[i] = if enabled { 1. } else { 0. };
        }
        v[ALPHA_TAB] = [50, 65, 82, 90, 100]
            .iter()
            .position(|n| *n == d.alpha)
            .unwrap_or(2) as f32;
        v[OPACITY] = d.alpha as f32 / 100.;
        v[SORT] = if d.mem { 1. } else { 0. };
        v[ENTER] = 1.;
        v[REVEAL_PANEL] = if open { 1. } else { 0. };
        v
    }
    fn new(d: &Desk) -> Self {
        Self {
            v: Self::targets(d, false),
            speed: [0.; COUNT],
        }
    }
    fn update(&mut self, d: &Desk, open: bool, dt: f32) -> bool {
        let targets = Self::targets(d, open);
        let mut changed = false;
        for (i, dest) in targets.into_iter().enumerate() {
            if self.v[i] == dest && self.speed[i] == 0. {
                continue;
            }
            changed = true;
            let omega = if i == REVEAL_PANEL {
                if open { 28. } else { 38. }
            } else {
                35.
            };
            let a = self.v[i] - dest;
            let b = self.speed[i] + omega * a;
            let decay = (-omega * dt).exp();
            self.v[i] = dest + (a + b * dt) * decay;
            self.speed[i] = (self.speed[i] - b * dt * omega) * decay;
            if (self.v[i] - dest).abs() < 0.003 && self.speed[i].abs() < 0.15 {
                self.v[i] = dest;
                self.speed[i] = 0.;
            }
        }
        changed
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dashboard {
    Overview,
    Processes,
    Sensors,
}

struct Widget {
    motion: Motion,
    animate_sample: bool,
    desk: Rc<RefCell<Desk>>,
    stats: Stats,
    tasks: Tasks,
    drive_page: usize,
    dashboard_view: Dashboard,
    list_page: usize,
    appearance: bool,
    module_page: usize,
    edit: Option<Edit>,
    history: History,
    settings: bool,
    hold_until: u64,
    progress: f32,
    open: bool,
    extended: bool,
    sample: u64,
    process: u64,
    previous: [f32; 3],
    start: u64,
    entered: u64,
    left: u64,
    tick: u64,
    delay_until: u64,
}
impl Widget {
    fn init(d: Rc<RefCell<Desk>>, _window: &gpui::Window, cx: &mut gpui::Context<Self>) -> Self {
        let now = clock();
        if !d.borrow().test {
            send(31);
        }
        #[cfg(windows)]
        let desk = d.clone();
        #[cfg(windows)]
        cx.spawn(async move |this, cx| {
            Timer::after(Duration::from_millis(20)).await;
            desk.borrow_mut().place(false);
            loop {
                let code = take();
                if code == 99 {
                    if !desk.borrow().test {
                        desk.borrow().tray(false)
                    }
                    stats::watch_frames(false);
                    std::process::exit(0)
                }
                let Ok((resize, next, repaint)) = this.update(cx, |v, cx| v.pulse(code, cx)) else {
                    break;
                };
                if let Some(open) = resize {
                    desk.borrow_mut().place(open);
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
                if repaint || resize.is_some() {
                    invalidate(desk.borrow().hwnd)
                }
                next.wait(cx.background_executor()).await;
            }
        })
        .detach();

        #[cfg(unix)]
        cx.spawn_in(_window, async move |this, cx| {
            loop {
                let Ok(next) = this.update_in(cx, |v, window, cx| {
                    v.desk.borrow_mut().observe_window(window, v.extended);
                    let code = take();
                    if code == 99 {
                        cx.quit();
                        return NextPulse::After(100);
                    }
                    let (resize, next, repaint) = v.pulse(code, cx);
                    if let Some(open) = resize {
                        let frame = v.desk.borrow_mut().frame(window.display(cx), open);
                        window.request_bounds(frame);
                    }
                    if repaint || resize.is_some() {
                        window.refresh();
                    }
                    next
                }) else {
                    break;
                };
                next.wait(cx.background_executor()).await;
            }
        })
        .detach();
        Self {
            motion: Motion::new(&d.borrow()),
            animate_sample: false,
            desk: d.clone(),
            stats: Stats::new(),
            tasks: Tasks::default(),
            drive_page: 0,
            dashboard_view: Dashboard::Overview,
            list_page: 0,
            appearance: false,
            module_page: 0,
            edit: None,
            history: History::default(),
            settings: false,
            hold_until: 0,
            progress: 0.,
            open: false,
            extended: false,
            sample: now.saturating_sub(600),
            process: 0,
            previous: [0.; 3],
            start: now,
            entered: 0,
            left: 0,
            tick: now,
            delay_until: 0,
        }
    }
    fn pulse(
        &mut self,
        code: i32,
        cx: &mut gpui::Context<Self>,
    ) -> (Option<bool>, NextPulse, bool) {
        let now = clock();
        let dt = now.saturating_sub(self.tick).min(40);
        self.tick = now;
        let mut d = self.desk.borrow_mut();
        let mut redraw = code != 0;
        let mut resize = None;
        if matches!(code, 20 | 22 | 31) {
            // Startup, tray, strip and "查看概览" all open the same page.
            if code == 20 && d.lock {
                d.lock = false;
                d.save();
                resize = Some(true);
            }
            d.show = true;
            self.settings = false;
            self.dashboard_view = Dashboard::Overview;
            self.list_page = 0;
            self.hold_until = now + 3600;
            self.left = 0;
            self.delay_until = 0;
            self.process = 0;
        } else if code == 21 {
            self.settings = true;
            self.hold_until = now + 750;
        } else if code != 0 {
            let old = d.sw();
            match code {
                1 => d.show = !d.show,
                2 => {
                    d.centered = true;
                    d.show = true;
                    d.x = 0;
                    d.y = 0
                }
                3 => d.lock = !d.lock,
                5 => d.panel = !d.panel,
                30 => {
                    if let Some(edit) = self.edit.take() {
                        let layout = &mut d.layout;
                        if let Some(index) = layout.edit(edit) {
                            self.module_page = index / MODULE_ROWS;
                        }
                        self.module_page =
                            self.module_page.min((layout.items.len() - 1) / MODULE_ROWS);
                    }
                }
                8 => d.hover = !d.hover,
                24 => d.drag_done(),
                150..=200 => d.alpha = code - 100,
                _ => {}
            }
            if code == 30 {
                self.motion.v[ENTER] = 0.;
                self.motion.speed[ENTER] = 0.;
            }
            if !d.centered {
                d.x += ((old - d.sw()) as f32 * d.scale * 0.5) as i32
            }
            if code == 25 {
                self.settings = true;
                self.hold_until = 0;
                self.left = now.saturating_sub(400);
                self.open = false;
                self.delay_until = now + 640;
                self.entered = 0;
            } else if self.settings && matches!(code, 3 | 5 | 8 | 30 | 150..=200) {
                resize = Some(true);
                self.hold_until = now + 750;
                d.save();
            } else {
                self.hold_until = 0;
                self.settings = false;
                self.extended = false;
                self.open = false;
                self.progress = 0.;
                self.motion.v[REVEAL_PANEL] = 0.;
                self.motion.speed[REVEAL_PANEL] = 0.;
                self.entered = 0;
                self.left = 0;
                self.delay_until = now + 480;
                self.tasks = Tasks::default();
                resize = Some(false);
                d.save();
            }
        }
        if d.test && now - self.start > 21000 {
            std::process::exit(0)
        }
        if !d.show {
            #[cfg(windows)]
            stats::watch_frames(false);
            return (resize, NextPulse::After(160), false);
        }
        let p = pointer();
        let in_strip = inside(p, d.strip);
        let mut rect = d.pane;
        let padding = ((GAP + 2) as f32 * d.scale).ceil() as i32;
        rect.0 -= padding;
        rect.1 -= padding;
        rect.2 += padding * 2;
        rect.3 += padding * 2;
        let old = self.open;
        if self.settings && self.hold_until == 0 && !self.open {
            self.entered = 0;
        } else if self.settings
            && (in_strip || inside(p, rect) || now < self.hold_until)
            && !grabbed()
        {
            self.open = true;
            self.left = 0;
        } else if self.settings {
            if self.left == 0 {
                self.left = now
            }
            if now - self.left > 380 || grabbed() {
                self.open = false;
            }
        } else if now < self.hold_until && !grabbed() {
            // Allow time to reach the pane from the tray. Once the pointer
            // arrives, the usual leave delay applies, even with hover off.
            self.open = true;
            self.left = 0;
            if in_strip || (self.extended && inside(p, rect)) {
                self.hold_until = 0;
            }
        } else if d.test {
            let t = now - self.start;
            self.open = t > 550 && t < 14000;
            // Exercise the on-demand inventory and return to the overview
            // within the existing window self-test.
            if (7000..11000).contains(&t) {
                self.dashboard_view = Dashboard::Sensors;
            } else if t >= 11000 {
                self.dashboard_view = Dashboard::Overview;
            }
        } else if grabbed() || (!d.hover && !self.extended) || now < self.delay_until {
            self.open = false;
            self.entered = 0
        } else if in_strip || (self.extended && inside(p, rect)) {
            self.left = 0;
            if self.entered == 0 {
                self.entered = now
            }
            if now - self.entered >= 310 || self.extended {
                self.open = true
            }
        } else {
            self.entered = 0;
            if self.left == 0 {
                self.left = now
            }
            if now - self.left > 240 {
                self.open = false
            }
        }
        if self.open && !self.extended {
            self.dashboard_view = Dashboard::Overview;
            self.extended = true;
            resize = Some(true);
            self.process = 0;
        }
        let moving = self.motion.update(&d, self.open, dt as f32 / 1000.);
        self.progress = self.motion.v[REVEAL_PANEL];
        redraw |= moving;
        if !self.open && self.progress == 0. && self.extended {
            self.settings = false;
            self.extended = false;
            self.tasks = Tasks::default();
            resize = Some(false);
            redraw = true
        }
        let previous = self.stats.val;
        let sensors = d
            .layout
            .items
            .iter()
            .any(|item| item.metric.needs_sensors());
        let details = self.extended && !self.settings;
        #[cfg(windows)]
        stats::watch_frames(!d.test);
        let inventory = details && self.dashboard_view == Dashboard::Sensors;
        match self
            .stats
            .poll(details, sensors, inventory, d.smart.enabled)
        {
            StatsUpdate::Sample => {
                d.smart.observe(&self.stats.data, now);
                self.history.record(&self.stats);
                self.previous = previous;
                self.sample = now;
                self.animate_sample = (self.extended && !self.settings)
                    || d.layout
                        .items
                        .iter()
                        .any(|item| item.style != Style::Number);
                redraw = true;
            }
            StatsUpdate::Inventory => redraw |= inventory,
            StatsUpdate::Idle => {}
        }
        if !self.settings
            && self.open
            && (self.process == 0
                || now - self.process
                    >= if self.tasks.rows.iter().any(|r| r.cpu >= 0.) {
                        990
                    } else {
                        410
                    })
        {
            self.tasks.refresh(d.mem);
            self.process = now;
            redraw = true;
        }
        if self.tasks.poll(d.mem) {
            redraw = true;
        }
        let tween = moving || (self.animate_sample && now - self.sample < 212);
        if redraw || tween || old != self.open {
            dirty();
            cx.notify()
        }
        (
            if grabbed() { None } else { resize },
            if tween || code == 24 || (cfg!(windows) && grabbed()) {
                NextPulse::Frame(self.stats.data.refresh_hz)
            } else if self.extended || self.entered != 0 {
                NextPulse::After(48)
            } else {
                NextPulse::After(100)
            },
            redraw || tween || old != self.open,
        )
    }
}
fn main() {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Some(code) = probe::worker_entry() {
        std::process::exit(code);
    }
    let test = std::env::args().any(|a| a == "--check");
    #[cfg(unix)]
    let _lock = if test {
        None
    } else {
        match instance_lock() {
            Ok(None) => return,
            Ok(lock) => lock,
            Err(e) => {
                eprintln!("LitePulse: {e}");
                None
            }
        }
    };
    #[cfg(windows)]
    unsafe {
        std::panic::set_hook(Box::new(move |e| {
            if test {
                let _ = std::fs::write("panic.log", e.to_string());
            }
        }));
        if !test {
            let lock = CreateMutexW(
                std::ptr::null(),
                0,
                wide(r"Local\LitePulse.Rust.GPUI.2").as_ptr(),
            );
            if !lock.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
                let hw = FindWindowW(std::ptr::null(), wide(TITLE).as_ptr());
                if !hw.is_null() {
                    PostMessageW(hw, REVEAL, 0, 0);
                }
                return;
            }
            #[cfg(target_arch = "x86_64")]
            if !lock.is_null() {
                probe::start_on_launch();
            }
        }
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
    let d = Rc::new(RefCell::new(Desk::new(test)));
    Application::new().run(move |cx: &mut App| {
        #[cfg(windows)]
        let bounds = Bounds::new(
            point(px(0.), px(0.)),
            size(px(d.borrow().sw() as f32), px(d.borrow().sh() as f32)),
        );
        #[cfg(unix)]
        let bounds = d.borrow_mut().frame(cx.primary_display(), false);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            #[cfg(target_os = "linux")]
            window_decorations: Some(gpui::WindowDecorations::Client),
            #[cfg(unix)]
            app_id: Some("LitePulse".into()),
            kind: WindowKind::PopUp,
            titlebar: None,
            is_movable: cfg!(unix),
            is_resizable: false,
            is_minimizable: false,
            focus: false,
            show: cfg!(unix),
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let copy = d.clone();
        cx.open_window(opts, move |window, cx| {
            #[cfg(windows)]
            if let RawWindowHandle::Win32(win) =
                HasWindowHandle::window_handle(&*window).unwrap().as_raw()
            {
                copy.borrow_mut().hwnd = win.hwnd.get();
            }
            #[cfg(unix)]
            window.set_window_title(TITLE);
            cx.new(|cx| Widget::init(copy, window, cx))
        })
        .unwrap();
        #[cfg(windows)]
        {
            let handle = d.borrow().hwnd as HWND;
            d.borrow_mut().setup(handle);
        }
        cx.on_window_closed(|cx| cx.quit()).detach();
    });
    #[cfg(windows)]
    stats::watch_frames(false);
}

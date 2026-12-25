#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]
mod design;
mod desktop;
mod stats;
use desktop::*;
use gpui::{
    App, Application, Bounds, Timer, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions, point, prelude::*, px, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use stats::*;
use std::{cell::RefCell, rc::Rc, time::Duration};
use windows_sys::Win32::{Foundation::*, System::Threading::*, UI::WindowsAndMessaging::*};
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
// Exact critically damped spring updates keep velocity across reversals.
// Indices 0..=4 match the settings switches in display order.
const BACK: usize = 0;
const MODE: usize = 6;
const ALPHA_TAB: usize = 7;
const OPACITY: usize = 8;
const SORT: usize = 9;
const ENTER: usize = 10;
const REVEAL_PANEL: usize = 11;
const COUNT: usize = 12;
struct Motion {
    v: [f32; COUNT],
    speed: [f32; COUNT],
}
impl Motion {
    fn targets(d: &Desk, open: bool) -> [f32; COUNT] {
        let mut v = [0.; COUNT];
        for (i, enabled) in [d.panel, d.gpu, d.net && !d.mini, d.hover, d.lock]
            .into_iter()
            .enumerate()
        {
            v[i] = if enabled { 1. } else { 0. };
        }
        v[MODE] = if !d.mini {
            2.
        } else if d.tiny {
            0.
        } else {
            1.
        };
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

struct Widget {
    motion: Motion,
    animate_sample: bool,
    desk: Rc<RefCell<Desk>>,
    stats: Stats,
    tasks: Tasks,
    settings: bool,
    settings_until: u64,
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
    fn init(d: Rc<RefCell<Desk>>, cx: &mut gpui::Context<Self>) -> Self {
        let now = clock();
        let desk = d.clone();
        cx.spawn(async move |this, cx| {
            Timer::after(Duration::from_millis(20)).await;
            desk.borrow_mut().place(false);
            loop {
                let code = take();
                if code == 99 {
                    if !desk.borrow().test {
                        desk.borrow().tray(false)
                    }
                    std::process::exit(0)
                }
                let Ok((resize, ms, repaint)) = this.update(cx, |v, cx| v.pulse(code, cx)) else {
                    break;
                };
                if let Some(open) = resize {
                    desk.borrow_mut().place(open);
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
                if repaint || resize.is_some() {
                    invalidate(desk.borrow().hwnd)
                }
                Timer::after(Duration::from_millis(ms)).await;
            }
        })
        .detach();
        Self {
            motion: Motion::new(&d.borrow()),
            animate_sample: false,
            desk: d.clone(),
            stats: Stats::new(),
            tasks: Tasks::default(),
            settings: false,
            settings_until: 0,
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
    fn pulse(&mut self, code: i32, cx: &mut gpui::Context<Self>) -> (Option<bool>, u64, bool) {
        let now = clock();
        let dt = now.saturating_sub(self.tick).min(40);
        self.tick = now;
        let mut d = self.desk.borrow_mut();
        let mut redraw = code != 0;
        let mut resize = None;
        if code == 21 || code == 22 {
            self.settings = code == 21 || !self.settings;
            self.settings_until = now + if code == 21 { 3600 } else { 650 };
            d.show = true;
            if !self.settings {
                self.delay_until = now + 500
            }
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
                4 => d.mini = !d.mini,
                5 => d.panel = !d.panel,
                6 => d.gpu = !d.gpu,
                7 => {
                    d.net = d.mini || !d.net;
                    d.mini = false
                }
                10 => {
                    d.mini = true;
                    d.tiny = true
                }
                11 => {
                    d.mini = true;
                    d.tiny = false
                }
                12 => d.mini = false,
                8 => d.hover = !d.hover,
                20 => {
                    d.lock = false;
                    d.show = true
                }
                24 => d.drag_done(),
                150..=200 => d.alpha = code - 100,
                _ => {}
            }
            if matches!(code, 4 | 6 | 7 | 10..=12) {
                self.motion.v[ENTER] = 0.;
                self.motion.speed[ENTER] = 0.;
            }
            if !d.centered {
                d.x += ((old - d.sw()) as f32 * d.scale * 0.5) as i32
            }
            if code == 25 {
                self.settings = true;
                self.settings_until = 0;
                self.left = now.saturating_sub(400);
                self.open = false;
                self.delay_until = now + 640;
                self.entered = 0;
            } else if self.settings && matches!(code,3..=12|150..=200) {
                resize = Some(true);
                self.settings_until = now + 750;
                d.save();
            } else {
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
        if !d.show {
            return (resize, 160, false);
        }
        let p = pointer();
        let in_strip = inside(p, d.strip);
        let mut rect = d.pane;
        rect.1 -= 7;
        rect.3 += 14;
        let old = self.open;
        if self.settings && self.settings_until == 0 && !self.open {
            self.entered = 0;
        } else if self.settings
            && (in_strip || inside(p, rect) || now < self.settings_until)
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
        } else if d.test {
            let t = now - self.start;
            self.open = t > 550 && t < 14000;
            if t > 21000 {
                std::process::exit(0)
            }
        } else if grabbed() || !d.hover || now < self.delay_until {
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
        if now - self.sample >= 990 {
            self.previous = self.stats.val;
            self.sample = now;
            self.stats.read(self.extended || (!d.mini && d.net));
            self.animate_sample = (self.extended && !self.settings)
                || !d.mini
                || (!d.tiny
                    && (0..if d.gpu { 3 } else { 2 })
                        .any(|i| (self.stats.val[i] - self.previous[i]).abs() >= 2.));
            redraw = true;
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
        let tween = moving || (self.animate_sample && now - self.sample < 212);
        if redraw || tween || old != self.open {
            dirty();
            cx.notify()
        }
        (
            if grabbed() { None } else { resize },
            if tween {
                15
            } else if self.extended || self.entered != 0 {
                48
            } else {
                100
            },
            redraw || tween || old != self.open,
        )
    }
}
fn main() {
    unsafe {
        let test = std::env::args().any(|a| a == "--check");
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
        }
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
        let d = Rc::new(RefCell::new(Desk::new(test)));
        Application::new().run(move |cx: &mut App| {
            let sz = size(px(d.borrow().sw() as f32), px(d.borrow().sh() as f32));
            let opts = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    sz,
                ))),
                kind: WindowKind::PopUp,
                titlebar: None,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                focus: false,
                show: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            };
            let copy = d.clone();
            cx.open_window(opts, move |window, cx| {
                if let RawWindowHandle::Win32(win) =
                    HasWindowHandle::window_handle(&*window).unwrap().as_raw()
                {
                    copy.borrow_mut().hwnd = win.hwnd.get();
                }
                cx.new(|cx| Widget::init(copy, cx))
            })
            .unwrap();
            let handle = d.borrow().hwnd as HWND;
            d.borrow_mut().setup(handle);
            cx.on_window_closed(|cx| cx.quit()).detach();
        })
    }
}

#![cfg_attr(windows, windows_subsystem = "windows")]
#![allow(unsafe_op_in_unsafe_fn)]
mod design;
mod desktop;
mod i18n;
mod modules;
mod smart;
mod stats;
mod updates;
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
// Keep the velocity when the user reverses direction mid-transition.
fn spring(value: &mut f32, speed: &mut f32, dest: f32, omega: f32, dt: f32) -> bool {
    if *value == dest && *speed == 0. {
        return false;
    }
    let a = *value - dest;
    let b = *speed + omega * a;
    let decay = (-omega * dt).exp();
    *value = dest + (a + b * dt) * decay;
    *speed = (*speed - b * dt * omega) * decay;
    if (*value - dest).abs() < 0.003 && speed.abs() < 0.15 {
        *value = dest;
        *speed = 0.;
    }
    true
}

const BACK: usize = 0;
const HOVER_OPEN: usize = 1;
const PASSIVE: usize = 2;
const ALPHA_TAB: usize = 3;
const OPACITY: usize = 4;
const SORT: usize = 5;
const REVEAL_PANEL: usize = 6;
#[cfg(windows)]
const STARTUP: usize = 7;
const SETTINGS_TAB: usize = 8;
const PAGE: usize = 9;
const SMART: usize = 10;
const AUTO_CHECK: usize = 11;
const COUNT: usize = 12;
const TOGGLE_SMART: i32 = 32;
const SET_RULE: i32 = 33;
const TOGGLE_STRIP: i32 = 34;
const TOGGLE_UPDATES: i32 = 35;
const CHECK_UPDATES: i32 = 36;
const OPEN_RELEASE: i32 = 37;
const OPEN_SENSORS: i32 = 38;
const TOGGLE_PASSIVE: i32 = 39;
const TOGGLE_HOVER: i32 = 8;
const SETTINGS_HOLD_MS: u64 = 3600;
struct Motion {
    v: [f32; COUNT],
    speed: [f32; COUNT],
}
impl Motion {
    fn targets(d: &Desk, open: bool, appearance: bool) -> [f32; COUNT] {
        let mut v = [0.; COUNT];
        v[BACK] = f32::from(d.panel);
        v[HOVER_OPEN] = f32::from(d.hover_open());
        v[PASSIVE] = f32::from(d.passive);
        v[SMART] = f32::from(d.smart.enabled);
        v[AUTO_CHECK] = f32::from(d.updates.enabled());
        #[cfg(windows)]
        {
            v[STARTUP] = f32::from(d.startup);
        }
        v[SETTINGS_TAB] = f32::from(appearance);
        v[ALPHA_TAB] = [50, 65, 82, 90, 100]
            .iter()
            .position(|n| *n == d.alpha)
            .unwrap_or(2) as f32;
        v[OPACITY] = d.alpha as f32 / 100.;
        v[SORT] = if d.mem { 1. } else { 0. };
        v[REVEAL_PANEL] = if open { 1. } else { 0. };
        v
    }
    fn new(d: &Desk) -> Self {
        Self {
            v: Self::targets(d, false, false),
            speed: [0.; COUNT],
        }
    }
    fn enter_page(&mut self, forward: bool) {
        self.v[PAGE] = if forward { 1. } else { -1. };
        self.speed[PAGE] = 0.;
    }
    fn update(&mut self, d: &Desk, open: bool, appearance: bool, dt: f32) -> bool {
        let targets = Self::targets(d, open, appearance);
        let mut changed = false;
        for (i, dest) in targets.into_iter().enumerate() {
            let omega = match i {
                REVEAL_PANEL if open => 28.,
                REVEAL_PANEL => 38.,
                SETTINGS_TAB | PAGE => 43.,
                _ => 35.,
            };
            let dt = if self.speed[i] == 0. {
                dt.min(0.012)
            } else {
                dt
            };
            changed |= spring(&mut self.v[i], &mut self.speed[i], dest, omega, dt);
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsPage {
    Layout,
    Scene(Scene),
    General,
    Smart,
    Rules,
    #[cfg(all(windows, target_arch = "x86_64"))]
    Fans,
}

impl SettingsPage {
    fn tab(self) -> Self {
        match self {
            Self::Layout | Self::Scene(_) => Self::Layout,
            _ => Self::General,
        }
    }
}

struct Widget {
    motion: Motion,
    animate_sample: bool,
    desk: Rc<RefCell<Desk>>,
    stats: Stats,
    tasks: Tasks,
    drive_page: usize,
    dashboard_view: Dashboard,
    list_scroll: gpui::UniformListScrollHandle,
    settings_page: SettingsPage,
    module_list: design::ModuleList,
    edit: Option<Edit>,
    rule: Option<(String, Option<Scene>)>,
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
        if !d.borrow().test
            && !d.borrow().passive
            && !std::env::args_os().any(|arg| arg == "--startup")
        {
            send(if std::env::args_os().any(|arg| arg == "--sensors") {
                OPEN_SENSORS
            } else {
                OPEN_DETAILS
            });
        }
        #[cfg(windows)]
        let desk = {
            // gpui-lite has no continuous vsync loop. Schedule a native paint
            // for every view change, including tab clicks and hover styles.
            let hwnd = d.borrow().hwnd;
            cx.observe_self(move |_, _| invalidate(hwnd)).detach();
            d.clone()
        };
        #[cfg(windows)]
        cx.spawn(async move |this, cx| {
            Timer::after(Duration::from_millis(20)).await;
            desk.borrow_mut().place(false);
            loop {
                let code = take();
                if code == 99 {
                    if !desk.borrow().test {
                        desk.borrow().remove_tray()
                    }
                    stats::watch_frames(false);
                    std::process::exit(0)
                }
                let Ok((resize, next)) = this.update(cx, |v, cx| v.pulse(code, cx)) else {
                    break;
                };
                if let Some(open) = resize {
                    desk.borrow_mut().place(open);
                    if code == 24 {
                        desk.borrow().save();
                    }
                    let _ = this.update(cx, |_, cx| cx.notify());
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
                    let (resize, next) = v.pulse(code, cx);
                    if let Some(open) = resize {
                        let frame = v.desk.borrow_mut().frame(window.display(cx), open);
                        if code == 24 {
                            v.desk.borrow().save();
                        }
                        window.request_bounds(frame);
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
            list_scroll: Default::default(),
            settings_page: SettingsPage::Layout,
            module_list: Default::default(),
            edit: None,
            rule: None,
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
    fn pulse(&mut self, code: i32, cx: &mut gpui::Context<Self>) -> (Option<bool>, NextPulse) {
        let now = clock();
        let dt = now.saturating_sub(self.tick).min(40);
        self.tick = now;
        let mut d = self.desk.borrow_mut();
        let mut redraw = code != 0;
        let mut resize = None;
        let mut layout_changed = false;
        if code == TOGGLE_UPDATES {
            d.updates.toggle();
        }
        // A tray check can outlast the initial grace period. Extend it before
        // polling so the result gets a full reading interval, even on a slow link.
        if self.settings
            && self.settings_page == SettingsPage::General
            && self.hold_until != 0
            && d.updates.checking_manually()
        {
            self.hold_until = now + SETTINGS_HOLD_MS;
        }
        let change = d.updates.poll(code == CHECK_UPDATES);
        redraw |= change != updates::Change::Idle;
        #[cfg(windows)]
        if change == updates::Change::Notify
            && let Some(tag) = d.updates.available()
        {
            d.notify_update(tag);
        }
        let code = match code {
            // A second launch must not undo tray-only access.
            20 | TOGGLE_HOVER if d.passive => 0,
            CHECK_UPDATES => OPEN_SETTINGS,
            TOGGLE_UPDATES => 0,
            OPEN_RELEASE => {
                if let Some(url) = d.updates.release_url() {
                    cx.open_url(&url);
                }
                0
            }
            _ => code,
        };
        #[cfg(windows)]
        if d.poll_drag() {
            self.hold_until = 0;
            self.settings = false;
            self.open = false;
            self.extended = false;
            self.progress = 0.;
            self.motion.v[REVEAL_PANEL] = 0.;
            self.motion.speed[REVEAL_PANEL] = 0.;
            resize = Some(false);
        }
        #[cfg(windows)]
        if !grabbed() && take_display_change() {
            d.cancel_reflow();
            resize = Some(self.extended);
            redraw = true;
        }
        if matches!(code, 20 | OPEN_DETAILS | OPEN_SENSORS) {
            let page = if code == OPEN_SENSORS {
                Dashboard::Sensors
            } else {
                Dashboard::Overview
            };
            if self.open && (self.settings || self.dashboard_view != page) {
                self.motion.enter_page(page == Dashboard::Sensors);
            }
            d.show = true;
            self.settings = false;
            self.dashboard_view = page;
            if page == Dashboard::Sensors {
                self.list_scroll
                    .scroll_to_item_strict(0, gpui::ScrollStrategy::Top);
            }
            self.hold_until = now
                + if page == Dashboard::Sensors {
                    8000
                } else {
                    3600
                };
            self.left = 0;
            self.delay_until = 0;
            self.process = 0;
        } else if matches!(code, 21 | OPEN_SETTINGS) {
            // The tray menu and strip open General. The gear remembers the last tab.
            self.settings_page = if code == OPEN_SETTINGS {
                SettingsPage::General
            } else if self.settings_page.tab() == SettingsPage::Layout && d.smart.enabled {
                SettingsPage::Scene(d.smart.active)
            } else {
                self.settings_page.tab()
            };
            if self.open && !self.settings {
                self.motion.enter_page(true);
            }
            #[cfg(windows)]
            {
                d.refresh_startup();
                self.motion.v[STARTUP] = f32::from(d.startup);
                self.motion.speed[STARTUP] = 0.;
            }
            d.show = true;
            self.settings = true;
            self.left = 0;
            self.delay_until = 0;
            self.hold_until = now
                + if code == OPEN_SETTINGS {
                    SETTINGS_HOLD_MS
                } else {
                    750
                };
        } else if code != 0 {
            match code {
                1 => d.show = false,
                TOGGLE_STRIP => d.show = !d.show,
                TOGGLE_PASSIVE => d.passive = !d.passive,
                TOGGLE_SMART => {
                    d.smart.toggle();
                    if d.smart.enabled {
                        d.smart.observe(&self.stats.data, now);
                    }
                    // A tray shortcut can change modes while a layout is being edited.
                    if self.settings && self.settings_page.tab() == SettingsPage::Layout {
                        self.settings_page = if d.smart.enabled {
                            SettingsPage::Scene(d.smart.active)
                        } else {
                            SettingsPage::Layout
                        };
                    }
                }
                SET_RULE => {
                    if let Some((app, scene)) = self.rule.take() {
                        d.smart.set_rule(&app, scene, &self.stats.data);
                    }
                }
                #[cfg(windows)]
                9 => d.toggle_startup(),
                5 | 30 | 300..=499 => {
                    let old = d.geometry();
                    let before = d.current_layout().clone();
                    let mut animate = true;
                    if code == 5 {
                        d.panel = !d.panel;
                    } else if code >= 400 {
                        d.module_gap = (code - 400).clamp(GAP_MIN, GAP_MAX);
                    } else if code >= 300 {
                        d.label_size = (code - 300).clamp(LABEL_MIN, LABEL_MAX);
                    } else if let Some(edit) = self.edit.take() {
                        animate = !matches!(edit, Edit::Move(..));
                        let reveal = d.edit_layout(edit);
                        if before.items.len() != d.current_layout().items.len() {
                            self.module_list.layout_changed(&before, d.current_layout());
                        } else if let Some(index) = reveal {
                            self.module_list.scroll.scroll_to_item(index);
                        }
                    }
                    let new = d.geometry();
                    if animate && (old.cells != new.cells || old.inset != new.inset) {
                        d.begin_reflow(&before, &old);
                        layout_changed = true;
                    }
                    if old.outer_size() != new.outer_size() {
                        d.anchor_edit(&old, &new);
                        resize = Some(true);
                    }
                }
                TOGGLE_HOVER => d.hover = !d.hover,
                #[cfg(unix)]
                24 => d.drag_done(),
                150..=200 => d.alpha = code - 100,
                _ => {}
            }
            if code == 25 {
                self.settings = true;
                self.hold_until = 0;
                self.left = now.saturating_sub(400);
                self.open = false;
                self.delay_until = now + 640;
                self.entered = 0;
            } else if self.settings
                && !(code == TOGGLE_PASSIVE && d.passive)
                && matches!(
                    code,
                    TOGGLE_PASSIVE | 5 | TOGGLE_HOVER | 9 | 30 | TOGGLE_SMART | SET_RULE
                        | 150..=200 | 300..=499
                )
            {
                if code == TOGGLE_PASSIVE {
                    resize = Some(true);
                }
                self.hold_until = now + 750;
                if code != 9 {
                    d.save();
                }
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
                // The last pointer sample may be newer than the last frame.
                // Persist a drop only after native placement has snapped it.
                if !matches!(code, 24 | TOGGLE_STRIP) {
                    d.save();
                }
            }
        }
        if d.test && now - self.start > 21000 {
            std::process::exit(0)
        }
        if !d.show {
            d.smart.clear_pending();
            d.scene = d.smart.enabled.then_some(d.smart.active);
            d.advance_reflow(0, &mut resize);
            #[cfg(windows)]
            {
                stats::watch_frames(false);
                if code != 0 {
                    d.sync_tray(None);
                }
            }
            return (resize, NextPulse::After(160));
        }
        let p = pointer();
        let in_strip = !d.passive && inside(p, d.strip);
        let mut rect = d.visible_pane();
        // In passive mode only the explicitly opened pane can keep itself open.
        let padding = if d.passive {
            0
        } else {
            ((GAP + 2) as f32 * d.scale).ceil() as i32
        };
        rect.0 -= padding;
        rect.1 -= padding;
        rect.2 += padding * 2;
        rect.3 += padding * 2;
        let old = self.open;
        // Time spent on the secure desktop should not consume the installer's
        // first look at sensor readings. Normal dismissal applies on interaction.
        #[cfg(all(windows, target_arch = "x86_64"))]
        if self.hold_until != 0
            && !self.settings
            && self.dashboard_view == Dashboard::Sensors
            && probe::status() == Some(probe::Status::Starting)
        {
            self.hold_until = now + 8000;
        }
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
        } else if d.test && !grabbed() {
            let t = now - self.start;
            self.open = t > 550 && t < 14000;
            // Exercise the on-demand inventory and return to the overview
            // within the existing window self-test.
            if (7000..11000).contains(&t) {
                self.dashboard_view = Dashboard::Sensors;
            } else if t >= 11000 {
                self.dashboard_view = Dashboard::Overview;
            }
        } else if grabbed() || (!d.hover_open() && !self.extended) || now < self.delay_until {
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
            // Overview and Settings share a native surface for the whole
            // time the panel is open. A page change only repaints its body.
            #[cfg(windows)]
            d.begin_panel();
            if code != OPEN_SENSORS {
                self.dashboard_view = Dashboard::Overview;
            }
            self.extended = true;
            resize = Some(true);
            self.process = 0;
        }
        let general = self.settings_page.tab() == SettingsPage::General;
        // The time before the click belongs to the previous layout. Paint its
        // exact positions once, even if an earlier transition was interrupted.
        let dt = if layout_changed { 0 } else { dt };
        let reordering = if self.settings && self.open && !general {
            self.module_list.update(d.current_layout(), dt)
        } else {
            self.module_list.cancel_drag();
            false
        };
        // The time spent waiting while idle preceded the interaction.
        // Do not skip the first part of the transition on the first frame.
        let frame_dt = if code != 0 || old != self.open {
            dt.min(12)
        } else {
            dt
        };
        let moving = self
            .motion
            .update(&d, self.open, general, frame_dt as f32 / 1000.);
        self.progress = self.motion.v[REVEAL_PANEL];
        if !self.open && self.progress == 0. && self.extended {
            self.settings = false;
            self.extended = false;
            self.tasks = Tasks::default();
            resize = Some(false);
            redraw = true
        }
        let previous = self.stats.val;
        // On Windows the strip layout controls presentation, not which sensor
        // backends are active. Keep readings ready when the overview opens.
        let sensors = cfg!(windows)
            || d.current_layout()
                .items
                .iter()
                .any(|item| item.metric.needs_sensors());
        let details = self.extended && !self.settings;
        #[cfg(windows)]
        stats::watch_frames(!d.test);
        let inventory = details && self.dashboard_view == Dashboard::Sensors;
        let update = self
            .stats
            .poll(details, sensors, inventory, d.smart.enabled);
        #[cfg(windows)]
        if code != 0 || matches!(update, StatsUpdate::Sample) {
            d.sync_tray(Some(self.stats.val));
        }
        match update {
            StatsUpdate::Sample => {
                d.smart.observe(&self.stats.data, now);
                self.history.record(&self.stats);
                self.previous = previous;
                self.sample = now;
                redraw = true;
            }
            StatsUpdate::Inventory => redraw |= inventory,
            StatsUpdate::Idle => {}
        }
        // A preview pins the editor to one profile. Automatic recognition can
        // keep running without redirecting a drag or a style change mid-edit.
        let scene = match self.settings_page {
            SettingsPage::Scene(scene) if self.settings && self.open => Some(scene),
            _ => d.smart.enabled.then_some(d.smart.active),
        };
        let editing =
            self.settings && self.open && self.settings_page.tab() == SettingsPage::Layout;
        let switched = d.can_switch_scene(scene, editing) && !grabbed() && code != 24;
        if switched {
            d.switch_scene(scene, self.extended);
            self.module_list = Default::default();
            resize = Some(self.extended);
            redraw = true;
        }
        let reflow = d.advance_reflow(if switched { 0 } else { frame_dt }, &mut resize);
        #[cfg(windows)]
        if resize.is_none() && !reflow && self.motion.v[BACK] == 0. {
            d.refresh_contrast(now, cx);
        }
        let show_processes = details && !inventory;
        if show_processes
            && self.open
            && (self.process == 0
                || now - self.process
                    >= if self.tasks.rows.iter().any(|r| r.cpu >= 0.) {
                        990
                    } else {
                        410
                    })
        {
            self.tasks.refresh();
            self.process = now;
        }
        redraw |= self.tasks.poll(d.mem) && show_processes;
        self.animate_sample = now - self.sample < 212
            && ((details && self.dashboard_view == Dashboard::Overview)
                || d.current_layout()
                    .items
                    .iter()
                    .any(|item| item.style != Style::Number));
        let tween = moving || reordering || reflow || self.animate_sample;
        if redraw || tween || old != self.open {
            cx.notify()
        }
        #[cfg(unix)]
        let resize = if grabbed() { None } else { resize };
        (
            resize,
            if tween || code == 24 || (cfg!(windows) && grabbed()) {
                NextPulse::Frame(self.stats.data.refresh_hz)
            } else if self.extended || self.entered != 0 {
                NextPulse::After(48)
            } else {
                NextPulse::After(100)
            },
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
                eprintln!(
                    "{}",
                    tr(
                        "LitePulse 已在运行，可从任务栏托盘打开。切换到新版本请先从托盘退出。",
                        "LitePulse is already running. Use the system tray to open it or quit before switching versions."
                    )
                );
                // The running instance may have started before a language change.
                if let Some(hw) = TITLES
                    .into_iter()
                    .map(|title| FindWindowW(std::ptr::null(), wide(title).as_ptr()))
                    .find(|hw| !hw.is_null())
                {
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
                copy.borrow_mut().attach_window(win.hwnd.get());
            }
            #[cfg(unix)]
            window.set_window_title(window_title());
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

use super::*;
use std::{
    cell::Cell,
    io::Write,
    path::{Path, PathBuf},
    task::{Poll, Waker},
};

#[cfg(windows)]
mod startup;
#[cfg(windows)]
mod win32;
#[cfg(windows)]
pub use win32::*;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;

pub const W: i32 = 810;
pub const H: i32 = 540;
pub const GAP: i32 = 5;
pub const TITLE: &str = "LitePulse · 性能悬浮窗";
pub const OPEN_SETTINGS: i32 = 22;
pub const OPEN_DETAILS: i32 = 31;
thread_local! {
    static CODE: Cell<i32> = const { Cell::new(0) };
    static REQUESTED: Cell<bool> = const { Cell::new(false) };
    static WAKE: Cell<Option<Waker>> = const { Cell::new(None) };
}
pub fn take() -> i32 {
    REQUESTED.set(false);
    CODE.replace(0)
}
pub fn inside((x, y): (i32, i32), (l, t, w, h): (i32, i32, i32, i32)) -> bool {
    x >= l && x < l + w && y >= t && y < t + h
}
pub fn send(code: i32) {
    CODE.set(code);
    request_frame();
}
// Wake a newly started animation without replacing any pending command.
pub fn request_frame() {
    REQUESTED.set(true);
    if let Some(waker) = WAKE.take() {
        waker.wake();
    }
}

pub enum NextPulse {
    Frame(Option<u32>),
    After(u64),
}

impl NextPulse {
    pub async fn wait(self, executor: &gpui::BackgroundExecutor) {
        match self {
            Self::After(ms) => wait_for_input(Timer::after(Duration::from_millis(ms))).await,
            #[cfg(windows)]
            Self::Frame(hz) => wait_for_input(executor.spawn(win32::next_frame(hz))).await,
            #[cfg(unix)]
            Self::Frame(_) => wait_for_input(executor.timer(Duration::from_millis(15))).await,
        }
    }
}

// Commands and the UI loop run on the same thread. Wake a sleeping loop
// immediately on input without polling the idle strip any more often.
async fn wait_for_input(timeout: impl Future) {
    let mut timer = std::pin::pin!(timeout);
    std::future::poll_fn(|cx| {
        if REQUESTED.get() || timer.as_mut().poll(cx).is_ready() {
            WAKE.set(None);
            Poll::Ready(())
        } else {
            WAKE.set(Some(cx.waker().clone()));
            Poll::Pending
        }
    })
    .await
}
#[cfg(windows)]
pub(crate) fn config_path() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join("MixMeter")
        .join("position.ini")
}

#[derive(Copy, Clone)]
struct Area {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

// The render tree uses rem units, so geometry, text and hit targets shrink
// together on high-DPI displays with a small logical work area.
fn panel_zoom(area: Area, dpi: f32) -> f32 {
    let x = (area.right - area.left) as f32 / (W as f32 * dpi);
    let y = (area.bottom - area.top) as f32 / (H as f32 * dpi);
    x.min(y).clamp(0.1, 1.)
}

// Try below and above first, then either side on short displays. If no
// side fits, the open pane temporarily covers the strip.
fn pane_position(
    area: Area,
    (x, y, w, h): (i32, i32, i32, i32),
    (pw, ph, gap): (i32, i32, i32),
) -> (i32, i32) {
    let cx = (x + (w - pw) / 2).min(area.right - pw).max(area.left);
    let cy = (y + (h - ph) / 2).min(area.bottom - ph).max(area.top);
    if y + h + gap + ph <= area.bottom {
        (cx, y + h + gap)
    } else if y - gap - ph >= area.top {
        (cx, y - gap - ph)
    } else if x + w + gap + pw <= area.right {
        (x + w + gap, cy)
    } else if x - gap - pw >= area.left {
        (x - gap - pw, cy)
    } else {
        (cx, cy)
    }
}

pub struct Desk {
    #[cfg(windows)]
    pub hwnd: isize,
    #[cfg(windows)]
    pub startup: bool,
    #[cfg(windows)]
    pub startup_error: bool,
    // The legacy layout is always the manual one, even while previewing a scene.
    pub layout: Layout,
    pub smart: Smart,
    pub scene: Option<Scene>,
    pub label_size: i32,
    pub module_gap: i32,
    pub zoom: f32,
    width_limit: i32,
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
}
impl Desk {
    pub fn new(test: bool) -> Self {
        let data = std::fs::read_to_string(config_path()).unwrap_or_default();
        Self::from_config(test, &data)
    }
    #[cfg(windows)]
    pub fn refresh_startup(&mut self) {
        if !self.test {
            match startup::enabled() {
                Ok(value) => {
                    self.startup = value;
                    self.startup_error = false;
                }
                Err(_) => self.startup_error = true,
            }
        }
    }
    #[cfg(windows)]
    pub fn toggle_startup(&mut self) {
        let wanted = !self.startup;
        if self.test {
            self.startup = wanted;
            return;
        }
        let failed = startup::set_enabled(wanted).is_err();
        self.refresh_startup();
        self.startup_error |= failed || self.startup != wanted;
    }
    fn from_config(test: bool, data: &str) -> Self {
        let mut lines = data.lines();
        let vals: Vec<_> = lines
            .next()
            .unwrap_or_default()
            .trim()
            .split(',')
            .map(|s| s.parse::<i32>().unwrap_or(0))
            .collect();
        let get = |idx: usize, fallback: i32| vals.get(idx).copied().unwrap_or(fallback);
        // Older configurations stored one line per size after the position
        // flags. Import only the active line, preserving custom module styles.
        let (index, style) = if get(3, 1) == 0 {
            (2, Style::Trend)
        } else if get(12, 1) == 0 {
            (1, Style::Ring)
        } else {
            (0, Style::Number)
        };
        let layout = lines
            .clone()
            .nth(index)
            .and_then(Layout::decode)
            .or_else(|| lines.find_map(Layout::decode))
            .unwrap_or_else(|| {
                Layout::from_flags(get(4, 1) != 0, index == 2 && get(5, 1) != 0, style)
            });
        let smart = Smart::read(data);
        Self {
            #[cfg(windows)]
            hwnd: 0,
            #[cfg(windows)]
            startup: false,
            #[cfg(windows)]
            startup_error: false,
            x: get(0, 0)
                + if vals.len() == 11 && get(3, 1) == 1 {
                    if get(4, 1) == 1 { 31 } else { 21 }
                } else {
                    0
                },
            y: get(1, 0),
            centered: get(2, 1) != 0,
            layout,
            scene: smart.enabled.then_some(smart.active),
            smart,
            label_size: get(13, LABEL_DEFAULT).clamp(LABEL_MIN, LABEL_MAX),
            module_gap: get(14, GAP_DEFAULT).clamp(GAP_MIN, GAP_MAX),
            zoom: 1.,
            width_limit: 1920,
            lock: cfg!(windows) && get(6, 0) != 0,
            alpha: get(7, 90).clamp(50, 100),
            panel: get(8, 1) != 0,
            hover: get(9, 1) != 0,
            mem: get(10, 0) != 0,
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
        let _ = self.save_to(&config_path());
    }
    fn save_to(&self, path: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(path.parent().unwrap())?;
        // Preserve the other layouts before the first single-layout save.
        if let Ok(old) = std::fs::read_to_string(path)
            && old
                .lines()
                .skip(1)
                .filter(|s| s.starts_with("0|") || s.starts_with("1|"))
                .nth(1)
                .is_some()
        {
            let backup = path.with_extension("legacy.ini");
            if !backup.exists() {
                std::fs::File::create_new(backup)?.write_all(old.as_bytes())?;
            }
        }
        std::fs::write(path, self.config())
    }
    fn config(&self) -> String {
        // Preserve the legacy position and switches on the first line.
        let a = [
            self.x,
            self.y,
            self.centered as i32,
            1, // Legacy readers should use the first layout line.
            self.layout.has(Metric::Gpu) as i32,
            (self.layout.has(Metric::Down) || self.layout.has(Metric::Up)) as i32,
            self.lock as i32,
            self.alpha,
            self.panel as i32,
            self.hover as i32,
            self.mem as i32,
            1, // Reserved for old settings files.
            1,
            self.label_size,
            self.module_gap,
        ];
        let mut output = format!(
            "{}\n{}",
            a.map(|v| v.to_string()).join(","),
            self.layout.encode()
        );
        self.smart.append_config(&mut output);
        output
    }
    pub fn current_layout(&self) -> &Layout {
        match self.scene {
            Some(scene) => &self.smart.layouts[scene as usize],
            None => &self.layout,
        }
    }
    pub fn edit_layout(&mut self, change: Edit) -> Option<usize> {
        match self.scene {
            Some(scene) => self.smart.layouts[scene as usize].edit(change),
            None => self.layout.edit(change),
        }
    }
    pub fn geometry(&self) -> Geometry {
        self.layout
            .geometry(self.width_limit, self.label_size, self.module_gap)
    }
    pub fn sw(&self) -> i32 {
        self.geometry().width
    }
    pub fn sh(&self) -> i32 {
        self.geometry().height
    }

    fn layout_window(&mut self, area: Area, dpi: f32, open: bool) -> (i32, i32, i32, i32) {
        self.zoom = panel_zoom(area, dpi);
        self.scale = dpi * self.zoom;
        self.width_limit = ((area.right - area.left) as f32 / self.scale).floor() as i32;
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
        let (pw, ph) = (s(W), s(H).min(area.bottom - area.top));
        self.strip = (self.x, self.y, w, sh);
        let (px, py) = pane_position(area, self.strip, (pw, ph, s(GAP)));
        self.top = py >= self.y + sh;
        self.pane = (px, py, pw, ph);
        if open {
            let x = px.min(self.x);
            let y = py.min(self.y);
            (
                x,
                y,
                (px + pw).max(self.x + w) - x,
                (py + ph).max(self.y + sh) - y,
            )
        } else {
            self.strip
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_wakes_an_idle_loop_and_preserves_early_commands() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        use std::task::{Context, Wake};

        #[derive(Default)]
        struct Flag(AtomicBool);
        impl Wake for Flag {
            fn wake(self: Arc<Self>) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let flag = Arc::new(Flag::default());
        let waker = Waker::from(flag.clone());
        let mut cx = Context::from_waker(&waker);
        let mut idle = std::pin::pin!(wait_for_input(std::future::pending::<()>()));
        assert!(idle.as_mut().poll(&mut cx).is_pending());
        send(21);
        assert!(flag.0.load(Ordering::Relaxed));
        assert!(idle.as_mut().poll(&mut cx).is_ready());
        assert_eq!(take(), 21);

        send(30);
        request_frame();
        let mut early = std::pin::pin!(wait_for_input(std::future::pending::<()>()));
        assert!(early.as_mut().poll(&mut cx).is_ready());
        assert_eq!(take(), 30);
        assert!(WAKE.take().is_none());

        let mut frame = std::pin::pin!(wait_for_input(std::future::pending::<()>()));
        assert!(frame.as_mut().poll(&mut cx).is_pending());
        request_frame();
        assert!(frame.as_mut().poll(&mut cx).is_ready());
        assert_eq!(take(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn check_mode_keeps_startup_out_of_user_preferences() {
        let mut desk = Desk::from_config(true, "");
        let original = desk.config();
        desk.toggle_startup();
        assert!(desk.startup && !desk.startup_error);
        desk.toggle_startup();
        assert!(!desk.startup);
        assert_eq!(desk.config(), original);
    }

    #[test]
    fn panel_fits_short_displays_and_offset_monitors() {
        let work = Area {
            left: -1280,
            top: 50,
            right: 0,
            bottom: 770,
        };
        let size = (402, 556, GAP);
        let panel = |x, y| pane_position(work, (x, y, 192, 26), size);
        assert_eq!(panel(-1280, 50), (-1280, 81));
        assert_eq!(panel(-192, 744), (-402, 183));
        assert_eq!(panel(-1280, 400), (-1083, 135));
        assert_eq!(panel(-192, 400), (-599, 135));
        let small = Area {
            left: 0,
            top: 0,
            right: 900,
            bottom: 560,
        };
        assert_eq!(pane_position(small, (220, 280, 465, 44), size), (251, 4));
    }
}
#[cfg(test)]
mod config_tests {
    use super::*;
    #[test]
    fn strip_typography_defaults_migrates_and_round_trips() {
        let mut desk = Desk::from_config(true, "20,10,1,1,1,0,0,65,1,1,0,1,1\n1|ram:2,cpu:3");
        assert_eq!((desk.label_size, desk.module_gap), (15, 6));
        for (size, gap, expected) in [
            (18, 9, (18, 9)),
            (99, -2, (LABEL_MAX, GAP_MIN)),
            (1, 400, (LABEL_MIN, GAP_MAX)),
        ] {
            desk.label_size = size;
            desk.module_gap = gap;
            let saved = Desk::from_config(true, &desk.config());
            assert_eq!((saved.label_size, saved.module_gap), expected);
            assert_eq!(saved.layout, desk.layout);
        }
    }

    #[test]
    fn migrates_legacy_flags_and_keeps_edits() {
        let mut desk = Desk::from_config(true, "42,12,0,1,0,1,0,65,0,1,1,1,0");
        assert_eq!(desk.layout.encode(), "0|cpu:1,ram:1");
        desk.layout.edit(Edit::Toggle(Metric::CpuFan));
        desk.layout.edit(Edit::Split);
        let saved = Desk::from_config(true, &desk.config());
        assert_eq!(desk.layout, saved.layout);
        assert_eq!(
            (saved.x, saved.y, saved.alpha, saved.panel, saved.mem),
            (42, 12, 65, false, true)
        );
    }
    #[test]
    fn imports_active_layout_and_saves_only_one() {
        let layouts = ["1|ram:2,cpu:3", "0|gpu_temp:1", "1|down:3,up:0,gpu:2"];
        for (mini, tiny, index) in [(1, 1, 0), (1, 0, 1), (0, 1, 2), (0, 0, 2)] {
            let data = format!(
                "42,12,0,{mini},1,1,0,65,1,1,1,1,{tiny}\n{}",
                layouts.join("\n")
            );
            let desk = Desk::from_config(true, &data);
            assert_eq!(desk.layout.encode(), layouts[index]);
            let saved = desk.config();
            assert_eq!(saved.lines().count(), 2);
            assert_eq!(Desk::from_config(true, &saved).layout, desk.layout);
        }
    }
    #[test]
    fn keeps_original_file_when_converting_multiple_layouts() {
        let path = std::env::temp_dir().join(format!(
            "litepulse-settings-{}-{}.ini",
            std::process::id(),
            clock()
        ));
        let backup = path.with_extension("legacy.ini");
        let data = "42,12,0,0,1,1,0,65,1,1,1,1,0\n0|gpu:1\n1|ram:0\n0|cpu:2";
        std::fs::File::create_new(&path)
            .unwrap()
            .write_all(data.as_bytes())
            .unwrap();
        let mut desk = Desk::from_config(true, data);
        desk.save_to(&path).unwrap();
        desk.layout.edit(Edit::Toggle(Metric::Ram));
        desk.save_to(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), data);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), desk.config());
        std::fs::remove_file(backup).unwrap();
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn dashboard_fits_high_dpi_work_area() {
        for (w, h, dpi) in [(1280, 680, 1.5), (1024, 720, 1.25), (1920, 1032, 1.)] {
            let scale = dpi
                * panel_zoom(
                    Area {
                        left: 0,
                        top: 0,
                        right: w,
                        bottom: h,
                    },
                    dpi,
                );
            assert!((W as f32 * scale).round() as i32 <= w);
            assert!((H as f32 * scale).round() as i32 <= h);
        }
    }
}

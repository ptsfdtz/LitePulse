//! GPUI provides logical coordinates on macOS and Linux. On Wayland only
//! the compositor knows the global origin, so keep hit testing window-local.
use super::*;
use gpui::{Div, MouseButton, MouseExitEvent, MouseMoveEvent, Pixels, Point, Window, canvas};
use std::{fs::File, sync::OnceLock, time::Instant};

pub(super) fn config_path() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    #[cfg(target_os = "macos")]
    let base = home.join("Library/Application Support/LitePulse");
    #[cfg(target_os = "linux")]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
        .join("litepulse");
    base.join("position.ini")
}

// The kernel releases the advisory lock even after a crash. A read-only home
// should still permit starting the monitor without persistent settings.
pub fn instance_lock() -> std::io::Result<Option<File>> {
    let path = config_path().with_file_name("litepulse.lock");
    std::fs::create_dir_all(path.parent().unwrap())?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

pub fn clock() -> u64 {
    static BOOT: OnceLock<(Instant, u64)> = OnceLock::new();
    let (start, base) = BOOT.get_or_init(|| {
        (
            Instant::now(),
            sysinfo::System::uptime().unwrap_or(0) * 1000,
        )
    });
    base + start.elapsed().as_millis() as u64
}

pub fn wayland() -> bool {
    #[cfg(target_os = "linux")]
    {
        gpui::guess_compositor() == "Wayland"
    }
    #[cfg(target_os = "macos")]
    {
        false
    }
}

thread_local! {
    static POINTER: Cell<(i32,i32)> = const { Cell::new((-32768,-32768)) };
    static PRESS: Cell<Option<Point<Pixels>>> = const { Cell::new(None) };
    static DRAG: Cell<Option<Drag>> = const { Cell::new(None) };
}

#[derive(Clone, Copy)]
struct Drag {
    origin: (i32, i32),
    moved: bool,
    last: u64,
}

fn origin(win: &Window) -> (i32, i32) {
    let p = win.bounds().origin;
    (f32::from(p.x).round() as i32, f32::from(p.y).round() as i32)
}

pub fn strip_interactions(strip: Div) -> Div {
    const DRAG_DISTANCE: f64 = 4.;
    // Listen window-wide so even a fast move off the narrow strip starts a drag.
    // Only hand the gesture to the compositor after crossing the threshold:
    // start_window_move() can consume the release even for a stationary click.
    let moves = canvas(
        |_, _, _| {},
        |_, _, window, _| {
            window.on_mouse_event(|event: &MouseExitEvent, phase, _, _| {
                if phase.capture() && event.pressed_button != Some(MouseButton::Left) {
                    PRESS.set(None);
                }
            });
            window.on_mouse_event(|event: &MouseMoveEvent, phase, window, _| {
                if !phase.capture() {
                    return;
                }
                let Some(start) = PRESS.get() else { return };
                if !event.dragging() {
                    PRESS.set(None);
                } else if (event.position - start).magnitude() >= DRAG_DISTANCE {
                    PRESS.set(None);
                    DRAG.set(Some(Drag {
                        origin: origin(window),
                        // Wayland never reports a change of global origin.
                        moved: wayland(),
                        last: clock(),
                    }));
                    window.start_window_move();
                }
            });
        },
    );
    strip
        .on_mouse_down(MouseButton::Left, |e, _, _| PRESS.set(Some(e.position)))
        .on_mouse_down(MouseButton::Right, |_, _, _| PRESS.set(None))
        .on_mouse_down_out(|_, _, _| PRESS.set(None))
        .on_mouse_up_out(MouseButton::Left, |_, _, _| PRESS.set(None))
        .on_mouse_up(MouseButton::Left, |e, _, _| {
            if let Some(start) = PRESS.take()
                && (e.position - start).magnitude() < DRAG_DISTANCE
            {
                send(31);
            }
        })
        .child(moves.absolute().size_full())
}

pub fn grabbed() -> bool {
    DRAG.get().is_some_and(|d| d.moved)
}

pub fn pointer() -> (i32, i32) {
    POINTER.get()
}

// GPUI schedules repaints from cx.notify() without a native invalidation.
pub fn dirty() {}

impl Desk {
    pub fn drag_done(&mut self) {
        self.x = self.strip.0;
        self.y = self.strip.1;
        self.centered = false;
    }

    pub fn observe_window(&mut self, window: &Window, open: bool) {
        // A compositor may consume mouse-up during a window move. Detect the
        // settled frame instead of waiting indefinitely for a release event.
        if let Some(mut drag) = DRAG.get() {
            let pos = origin(window);
            let now = clock();
            if pos != drag.origin {
                for r in [&mut self.strip, &mut self.pane] {
                    r.0 += pos.0 - drag.origin.0;
                    r.1 += pos.1 - drag.origin.1;
                }
                drag.origin = pos;
                drag.moved = true;
                drag.last = now;
                DRAG.set(Some(drag));
            } else if now - drag.last >= 350 {
                DRAG.set(None);
                if drag.moved {
                    send(24);
                }
            }
        }
        #[cfg(target_os = "linux")]
        if !window.is_window_hovered() {
            POINTER.set((-32768, -32768));
            return;
        }
        let local = window.platform_mouse_position();
        let (x, y, _, _) = self.strip;
        let (x, y) = if open {
            (x.min(self.pane.0), y.min(self.pane.1))
        } else {
            (x, y)
        };
        POINTER.set((
            x + f32::from(local.x).floor() as i32,
            y + f32::from(local.y).floor() as i32,
        ));
    }

    pub fn frame(
        &mut self,
        display: Option<Rc<dyn gpui::PlatformDisplay>>,
        open: bool,
    ) -> Bounds<gpui::Pixels> {
        let bounds = display
            .map(|d| d.bounds())
            .unwrap_or_else(|| Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(720.))));
        let left = f32::from(bounds.origin.x) as i32;
        let top = f32::from(bounds.origin.y) as i32;
        let w = f32::from(bounds.size.width).max(1.) as i32;
        let h = f32::from(bounds.size.height).max(1.) as i32;
        let (x, y, width, height) = if wayland() {
            self.wayland_frame(w, h, open)
        } else {
            let area = Area {
                left,
                top: top + if cfg!(target_os = "macos") { 30 } else { 0 },
                right: left + w,
                bottom: top + h,
            };
            self.layout_window(area, 1., open)
        };
        Bounds::new(
            point(px(x as f32), px(y as f32)),
            size(px(width as f32), px(height as f32)),
        )
    }

    // A Wayland client can't shift the window to make room for the panel.
    // Reserve space below the strip even when it wraps onto several rows.
    fn wayland_frame(&mut self, w: i32, h: i32, open: bool) -> (i32, i32, i32, i32) {
        self.width_limit = w.max(W);
        let full_height = self.sh() + GAP + H;
        self.zoom = (w as f32 / self.width_limit as f32).min(h as f32 / full_height as f32);
        self.scale = self.zoom;
        let s = |n: i32| (n as f32 * self.zoom).floor() as i32;
        self.strip = (0, 0, s(self.sw()), s(self.sh()));
        self.pane = (0, s(self.sh() + GAP), s(W), s(H));
        self.top = true;
        if open {
            (
                0,
                0,
                self.strip.2.max(self.pane.2),
                self.pane.1 + self.pane.3,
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
    fn wayland_expands_in_place_on_short_displays() {
        let mut d = Desk::from_config(true, "");
        for (w, h) in [(720, 480), (1024, 540), (1920, 1080)] {
            let closed = d.wayland_frame(w, h, false);
            let open = d.wayland_frame(w, h, true);
            assert_eq!(d.strip, closed);
            assert!(d.pane.1 >= d.strip.3);
            assert!(open.2 <= w && open.3 <= h);
        }
    }
}

//! Called by the counters worker, only when smart mode is enabled.
#[derive(Default, Debug)]
pub(crate) struct Activity {
    pub app: String,
    pub own_window: bool,
    pub fullscreen: bool,
    pub game_path: bool,
    pub idle_ms: Option<u32>,
}

impl Activity {
    fn from_path(path: &str) -> Self {
        let lower = path.replace('\\', "/").to_lowercase();
        Self {
            app: path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .to_owned(),
            game_path: [
                "/steamapps/common/",
                "/epic games/",
                "/xboxgames/",
                "/gog games/",
            ]
            .iter()
            .any(|dir| lower.contains(dir)),
            ..Self::default()
        }
    }

    #[cfg(windows)]
    pub fn read() -> Self {
        use windows_sys::Win32::{
            Foundation::{CloseHandle, RECT},
            Graphics::Gdi::{
                GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
            },
            System::{
                SystemInformation::GetTickCount,
                Threading::{
                    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
                },
            },
            UI::{
                Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
                WindowsAndMessaging::{
                    GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
                },
            },
        };
        unsafe {
            let mut last = LASTINPUTINFO {
                cbSize: size_of::<LASTINPUTINFO>() as u32,
                dwTime: 0,
            };
            let idle_ms = (GetLastInputInfo(&mut last) != 0)
                .then(|| GetTickCount().wrapping_sub(last.dwTime));
            let foreground = GetForegroundWindow();
            let mut pid = 0;
            GetWindowThreadProcessId(foreground, &mut pid);
            let mut activity = Self {
                own_window: pid == std::process::id(),
                ..Self::default()
            };
            if pid != 0 && !activity.own_window {
                let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if !handle.is_null() {
                    let mut buf = [0u16; 2048];
                    let mut n = buf.len() as u32;
                    let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut n);
                    CloseHandle(handle);
                    if ok != 0 {
                        activity = Self::from_path(&String::from_utf16_lossy(&buf[..n as usize]));
                    }
                }
                let mut rect: RECT = std::mem::zeroed();
                let mut info: MONITORINFO = std::mem::zeroed();
                info.cbSize = size_of::<MONITORINFO>() as u32;
                let monitor = MonitorFromWindow(foreground, MONITOR_DEFAULTTONEAREST);
                if GetWindowRect(foreground, &mut rect) != 0
                    && GetMonitorInfoW(monitor, &mut info) != 0
                {
                    let m = info.rcMonitor;
                    activity.fullscreen = rect.left <= m.left
                        && rect.top <= m.top
                        && rect.right >= m.right
                        && rect.bottom >= m.bottom;
                }
            }
            activity.idle_ms = idle_ms;
            activity
        }
    }

    #[cfg(target_os = "macos")]
    pub fn read() -> Self {
        use objc2_app_kit::NSWorkspace;
        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
        }
        let mut activity = objc2::rc::autoreleasepool(|_| {
            let Some(app) = NSWorkspace::sharedWorkspace().frontmostApplication() else {
                return Self::default();
            };
            if app.processIdentifier() as u32 == std::process::id() {
                return Self {
                    own_window: true,
                    ..Self::default()
                };
            }
            app.executableURL()
                .and_then(|file| file.path())
                .map(|file| Self::from_path(&file.to_string()))
                .unwrap_or_default()
        });
        // Combined session state, any input event.
        let idle = unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) };
        activity.idle_ms = idle.is_finite().then_some((idle * 1000.) as u32);
        activity
    }

    #[cfg(target_os = "linux")]
    pub fn read() -> Self {
        // XWayland's active window can be stale for native Wayland clients.
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return Self::default();
        }
        use x11rb::{
            connection::Connection,
            protocol::{
                screensaver,
                xproto::{AtomEnum, ConnectionExt},
            },
        };
        thread_local! {
            static X11: Option<(x11rb::rust_connection::RustConnection, usize)> = x11rb::connect(None).ok();
        }
        X11.with(|pair| {
            let (conn, screen) = pair.as_ref()?;
            let root = conn.setup().roots.get(*screen)?.root;
            let atom = |name: &[u8]| Some(conn.intern_atom(true, name).ok()?.reply().ok()?.atom);
            let property = |win: u32, name: &[u8], kind: AtomEnum| {
                let value = conn
                    .get_property(false, win, atom(name)?, kind, 0, 64)
                    .ok()?
                    .reply()
                    .ok()?;
                Some(value.value32()?.collect::<Vec<_>>())
            };
            let mut activity = Self::default();
            if let Some(win) = property(root, b"_NET_ACTIVE_WINDOW", AtomEnum::WINDOW)
                .and_then(|p| p.first().copied())
                .filter(|&w| w != 0)
                && let Some(pid) = property(win, b"_NET_WM_PID", AtomEnum::CARDINAL)
                    .and_then(|p| p.first().copied())
            {
                if pid == std::process::id() {
                    return Some(Self {
                        own_window: true,
                        ..Self::default()
                    });
                }
                if let Ok(path) = std::fs::read_link(format!("/proc/{pid}/exe")) {
                    activity = Self::from_path(&path.to_string_lossy());
                }
                if let Some(full) = atom(b"_NET_WM_STATE_FULLSCREEN") {
                    activity.fullscreen = property(win, b"_NET_WM_STATE", AtomEnum::ATOM)
                        .is_some_and(|flags| flags.contains(&full));
                }
            }
            activity.idle_ms = screensaver::query_info(conn, root)
                .ok()
                .and_then(|r| r.reply().ok())
                .map(|info| info.ms_since_user_input);
            Some(activity)
        })
        .unwrap_or_default()
    }
}

#[test]
fn paths_keep_only_basename_and_game_hint() {
    let game = Activity::from_path(r"D:\Steam\SteamApps\Common\Example\bin\Game.exe");
    assert_eq!(game.app, "Game.exe");
    assert!(game.game_path);
    assert!(!Activity::from_path("/Applications/Office.app/Contents/MacOS/Office").game_path);
}

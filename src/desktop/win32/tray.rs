//! Notification area callbacks can re-enter the window procedure. Keep a
//! value snapshot here so a native menu never needs to borrow the GPUI view.
use super::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

pub(super) const CALLBACK: u32 = WM_APP + 43;
const ICON_ID: u32 = 42;
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

#[derive(Clone, Copy, PartialEq)]
struct State {
    show: bool,
    passive: bool,
    hover: bool,
    smart: bool,
    usage: [i16; 3],
}

thread_local! {
    static STATE: Cell<Option<State>> = const { Cell::new(None) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

impl State {
    fn new(d: &Desk, usage: Option<[f32; 3]>) -> Self {
        Self {
            show: d.show,
            passive: d.passive,
            hover: d.hover_open(),
            smart: d.smart.enabled,
            usage: usage.unwrap_or([-1.; 3]).map(|n| {
                if n.is_finite() && n >= 0. {
                    n.round().min(100.) as i16
                } else {
                    -1
                }
            }),
        }
    }

    fn visibility_label(self) -> &'static str {
        if self.show {
            tr("隐藏悬浮条", "Hide bar")
        } else {
            tr("显示悬浮条", "Show bar")
        }
    }

    fn tip(self) -> String {
        let mut tip = String::from("LitePulse");
        if !self.show {
            tip.push_str(tr(" · 悬浮条已隐藏", " · Bar hidden"));
        } else if self.usage != [-1; 3] {
            let [cpu, ram, gpu] = self.usage.map(|n| percent(n as f32));
            tip.push_str(&format!(
                "\nCPU {cpu}   {} {ram}   GPU {gpu}",
                tr("内存", "RAM")
            ));
        }
        if self.passive {
            tip.push_str(tr(" · 无感模式", " · Passive mode"));
        }
        let action = if self.passive {
            tr("查看概览", "Overview")
        } else {
            self.visibility_label()
        };
        if i18n::chinese() {
            format!("{tip}\n左键{action}，右键快捷菜单")
        } else {
            format!("{tip}\nClick: {action} · Right-click: Menu")
        }
    }

    fn primary_action(self) -> i32 {
        if self.passive {
            OPEN_DETAILS
        } else {
            TOGGLE_STRIP
        }
    }

    unsafe fn menu(self) -> HMENU {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return menu;
        }
        for (id, label, checked) in [
            (TOGGLE_STRIP, self.visibility_label(), false),
            (OPEN_DETAILS, tr("查看概览", "Overview"), false),
            (OPEN_SENSORS, tr("查看传感器", "Sensors"), false),
            (OPEN_SETTINGS, tr("打开设置", "Settings"), false),
            (CHECK_UPDATES, tr("检查更新", "Check for updates"), false),
            (0, "", false),
            (TOGGLE_PASSIVE, tr("无感模式", "Passive mode"), self.passive),
            (
                TOGGLE_HOVER,
                tr("悬停展开详情", "Show details on hover"),
                self.hover,
            ),
            (TOGGLE_SMART, tr("智能模式", "Smart mode"), self.smart),
            (0, "", false),
            (99, tr("退出 LitePulse", "Quit LitePulse"), false),
        ] {
            let flags = if id == 0 {
                MF_SEPARATOR
            } else if checked {
                MF_CHECKED
            } else {
                MF_STRING
            };
            let disabled = self.passive && id == TOGGLE_HOVER;
            AppendMenuW(
                menu,
                flags | if disabled { MF_GRAYED } else { 0 },
                id as usize,
                wide(label).as_ptr(),
            );
        }
        SetMenuDefaultItem(menu, self.primary_action() as u32, 0);
        menu
    }
}

fn icon(h: HWND) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = unsafe { zeroed() };
    data.cbSize = size_of_val(&data) as _;
    data.hWnd = h;
    data.uID = ICON_ID;
    data
}

fn shell_text<const N: usize>(text: &str) -> [u16; N] {
    let mut buf = [0u16; N];
    for (slot, unit) in buf[..N - 1].iter_mut().zip(text.encode_utf16()) {
        *slot = unit;
    }
    buf
}

fn set_tip(data: &mut NOTIFYICONDATAW, state: State) {
    data.uFlags |= NIF_TIP | NIF_SHOWTIP;
    data.szTip = shell_text(&state.tip());
}

impl Desk {
    pub(super) fn init_tray(&self) {
        STATE.set(Some(State::new(self, None)));
        unsafe {
            TASKBAR_CREATED.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
            install(self.hwnd as _);
        }
    }

    pub fn sync_tray(&self, usage: Option<[f32; 3]>) {
        let Some(old) = STATE.get() else { return };
        let state = State::new(self, usage);
        STATE.set(Some(state));
        if (old.show, old.passive, old.usage) == (state.show, state.passive, state.usage) {
            return;
        }
        let mut data = icon(self.hwnd as _);
        set_tip(&mut data, state);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }

    pub fn notify_update(&self, tag: &str) {
        let mut data = icon(self.hwnd as _);
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME;
        data.szInfoTitle = shell_text(&format!("LitePulse {tag} {}", tr("已发布", "is available")));
        data.szInfo = shell_text(tr(
            "点击查看更新内容并从 GitHub 下载新版。",
            "Click to see what's new and download the update from GitHub.",
        ));
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }

    pub fn remove_tray(&self) {
        STATE.set(None);
        unsafe { Shell_NotifyIconW(NIM_DELETE, &icon(self.hwnd as _)) };
    }
}

pub(super) fn taskbar_created(message: u32) -> bool {
    message >= 0xc000 && message == TASKBAR_CREATED.get()
}

pub(super) unsafe fn install(h: HWND) {
    let Some(state) = STATE.get() else { return };
    let mut data = icon(h);
    set_tip(&mut data, state);
    data.uFlags |= NIF_ICON | NIF_MESSAGE;
    data.uCallbackMessage = CALLBACK;
    data.hIcon = LoadIconW(GetModuleHandleW(null()), 1usize as _);
    if data.hIcon.is_null() {
        data.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
    }
    if Shell_NotifyIconW(NIM_ADD, &data) != 0 {
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        Shell_NotifyIconW(NIM_SETVERSION, &data);
    }
}

pub(super) unsafe fn handle(h: HWND, w: usize, l: isize) {
    let Some(state) = STATE.get() else { return };
    // Version 4 sends both mouse messages and semantic selections. Handle
    // only one per click, retaining the legacy path if SETVERSION failed.
    let event = l as u16 as u32;
    let id = (l as u32) >> 16;
    let (x, y) = match (id, event) {
        (ICON_ID | 0, NIN_BALLOONUSERCLICK) => {
            send(OPEN_RELEASE);
            return;
        }
        (ICON_ID, NIN_SELECT | NIN_KEYSELECT) | (0, WM_LBUTTONUP) => {
            send(state.primary_action());
            return;
        }
        (ICON_ID, WM_CONTEXTMENU) => (w as i16 as i32, (w >> 16) as i16 as i32),
        (0, WM_RBUTTONUP) => pointer(),
        _ => return,
    };
    let menu = state.menu();
    if menu.is_null() {
        return;
    }
    // The owner must be foreground for outside clicks to dismiss the menu.
    SetForegroundWindow(h);
    let command = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_WORKAREA,
        x,
        y,
        0,
        h,
        null(),
    );
    DestroyMenu(menu);
    PostMessageW(h, WM_NULL, 0, 0);
    if command != 0 {
        send(command);
    } else {
        Shell_NotifyIconW(NIM_SETFOCUS, &icon(h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_selection_toggles_visibility_once() {
        let d = Desk::from_config(true, "");
        STATE.set(Some(State::new(&d, None)));
        for (id, event, expected) in [
            (ICON_ID, WM_LBUTTONUP, 0),
            (ICON_ID, NIN_SELECT, TOGGLE_STRIP),
            (ICON_ID, NIN_KEYSELECT, TOGGLE_STRIP),
            (ICON_ID, NIN_BALLOONUSERCLICK, OPEN_RELEASE),
            (0, NIN_BALLOONUSERCLICK, OPEN_RELEASE),
            (ICON_ID, WM_RBUTTONUP, 0),
            (0, WM_LBUTTONUP, TOGGLE_STRIP),
        ] {
            unsafe { handle(null_mut(), 0, ((id << 16) | event) as isize) };
            assert_eq!(crate::desktop::take(), expected);
        }
        STATE.set(None);
    }

    #[test]
    fn passive_tray_opens_the_overview_and_keeps_the_exit_switch_enabled() {
        let mut d = Desk::from_config(true, "");
        d.passive = true;
        for show in [true, false] {
            d.show = show;
            let state = State::new(&d, None);
            assert!(state.passive && !state.hover);
            assert!(state.tip().contains(tr("无感模式", "Passive mode")));
            assert!(state.tip().contains(tr("查看概览", "Overview")));
            STATE.set(Some(state));
            unsafe {
                for (id, event) in [
                    (ICON_ID, NIN_SELECT),
                    (ICON_ID, NIN_KEYSELECT),
                    (0, WM_LBUTTONUP),
                ] {
                    handle(null_mut(), 0, ((id << 16) | event) as isize);
                    assert_eq!(crate::desktop::take(), OPEN_DETAILS);
                }
                let menu = state.menu();
                assert_eq!(GetMenuDefaultItem(menu, 0, 0), OPEN_DETAILS as u32);
                for id in [TOGGLE_HOVER, TOGGLE_PASSIVE, OPEN_SETTINGS, TOGGLE_STRIP] {
                    let flags = GetMenuState(menu, id as u32, MF_BYCOMMAND);
                    assert_ne!(flags, u32::MAX);
                    assert_eq!(flags & MF_GRAYED != 0, id == TOGGLE_HOVER);
                    assert_eq!(flags & MF_CHECKED != 0, id == TOGGLE_PASSIVE);
                }
                DestroyMenu(menu);
            }
        }
        STATE.set(None);
    }

    #[test]
    fn hidden_tip_drops_stale_samples_and_menu_reflects_preferences() {
        let mut d = Desk::from_config(true, "");
        let sample = Some([0., 68.9, f32::NAN]);
        let visible = State::new(&d, sample);
        assert!(visible.tip().contains("CPU 0%"));
        assert!(visible.tip().contains("69%"));
        assert!(visible.tip().contains("GPU —"));
        d.show = false;
        d.hover = false;
        d.smart.enabled = true;
        let hidden = State::new(&d, sample);
        assert!(!hidden.tip().contains('%'));
        assert_ne!(hidden.visibility_label(), visible.visibility_label());
        for state in [visible, hidden] {
            assert!(state.tip().encode_utf16().count() < 128);
            unsafe {
                let menu = state.menu();
                assert!(!menu.is_null());
                assert_eq!(GetMenuDefaultItem(menu, 0, 0), TOGGLE_STRIP as u32);
                for (id, checked) in [
                    (OPEN_DETAILS, false),
                    (OPEN_SENSORS, false),
                    (OPEN_SETTINGS, false),
                    (CHECK_UPDATES, false),
                    (TOGGLE_PASSIVE, false),
                    (TOGGLE_HOVER, state.hover),
                    (TOGGLE_SMART, state.smart),
                    (99, false),
                ] {
                    let flags = GetMenuState(menu, id as u32, MF_BYCOMMAND);
                    assert_ne!(flags, u32::MAX);
                    assert_eq!(flags & MF_CHECKED != 0, checked);
                }
                DestroyMenu(menu);
            }
        }
    }
}

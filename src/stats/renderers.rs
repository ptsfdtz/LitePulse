//! Discover a Chromium GPU process on the background worker. WMI evaluates
//! the switch on the provider side. No command lines are returned to LitePulse.
use super::super::{
    ft,
    sensors::{connect_service, property, query},
};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::{
    Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
    core::w,
};
use windows_sys::Win32::{
    Foundation::{HANDLE, STILL_ACTIVE},
    Security::{
        GetLengthSid, GetTokenInformation, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER,
        TokenUser,
    },
    System::{
        RemoteDesktop::ProcessIdToSessionId,
        Threading::{
            GetCurrentProcess, GetExitCodeProcess, GetProcessTimes, OpenProcess, OpenProcessToken,
            PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        },
    },
};

pub(super) fn gpu_children(parent: u32) -> Vec<u32> {
    if parent == 0 || unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        return Vec::new();
    }
    let children = discover(parent).unwrap_or_default();
    // All WMI objects are dropped before balancing CoInitializeEx (including S_FALSE).
    unsafe { CoUninitialize() };
    children
}

fn discover(parent: u32) -> Option<Vec<u32>> {
    let mut session = 0;
    if unsafe { ProcessIdToSessionId(std::process::id(), &mut session) } == 0 {
        return None;
    }
    let user = user_sid(unsafe { GetCurrentProcess() })?;
    let root = Process::open(parent, &user)?;
    let mut hosts = vec![root];
    let service = connect_service(r"ROOT\CIMV2")?;
    // A WebView2 host owns a browser process which in turn owns the GPU.
    // Don't follow arbitrary descendants (e.g. a browser opened from another app).
    let webviews = format!(
        "SELECT ProcessId FROM Win32_Process WHERE SessionId = {session} \
         AND ParentProcessId = {parent} AND Name = 'msedgewebview2.exe' \
         AND NOT CommandLine LIKE '% --type=%'"
    );
    query(&service, &webviews, |row| {
        if let Some(pid) = property(row, w!("ProcessId")).and_then(|v| u32::try_from(&v).ok())
            && let Some(host) = Process::open(pid, &user)
            && host.born >= hosts[0].born
            && host.is_webview()
        {
            hosts.push(host);
        }
    })?;
    let scope = hosts
        .iter()
        .map(|host| format!("ParentProcessId = {}", host.pid))
        .collect::<Vec<_>>()
        .join(" OR ");
    let gpu = format!(
        r#"SELECT ProcessId, ParentProcessId FROM Win32_Process
           WHERE SessionId = {session} AND ({scope}) AND (
           CommandLine LIKE '% --type=gpu-process %' OR CommandLine LIKE '% --type=gpu-process'
           OR CommandLine LIKE '% "--type=gpu-process" %' OR CommandLine LIKE '% "--type=gpu-process"')"#
    );
    let mut children = Vec::new();
    query(&service, &gpu, |row| {
        let id = |name| u32::try_from(&property(row, name)?).ok();
        if let Some(pid) = id(w!("ProcessId"))
            && let Some(ppid) = id(w!("ParentProcessId"))
            && let Some(host) = hosts.iter().find(|host| host.pid == ppid)
            && let Some(child) = Process::open(pid, &user)
            && pid != parent
            && pid != ppid
            && matches_host(&host.image, host.born, &child.image, child.born)
        {
            children.push(pid);
        }
    })?;
    children.sort_unstable();
    children.dedup();
    Some(children)
}

fn matches_host(host: &str, born: u64, child: &str, child_born: u64) -> bool {
    let name = child.rsplit('\\').next().unwrap_or_default();
    // Reject stale ParentProcessId values left behind after PID reuse.
    child_born >= born
        && (child.eq_ignore_ascii_case(host)
            || [
                "msedgewebview2.exe",
                "QtWebEngineProcess.exe",
                "CefSharp.BrowserSubprocess.exe",
            ]
            .iter()
            .any(|exe| name.eq_ignore_ascii_case(exe)))
}

struct Process {
    pid: u32,
    born: u64,
    image: String,
    // Keep each parent alive as a process object until the queries finish.
    _handle: OwnedHandle,
}

impl Process {
    fn open(pid: u32, user: &[u8]) -> Option<Self> {
        unsafe {
            let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if raw.is_null() {
                return None;
            }
            let handle = OwnedHandle::from_raw_handle(raw);
            if user_sid(raw)? != user {
                return None;
            }
            let [mut born, mut exit, mut kernel, mut cpu] = std::mem::zeroed();
            let mut status = 0;
            let mut path = [0u16; 1024];
            let mut len = path.len() as u32;
            if GetProcessTimes(raw, &mut born, &mut exit, &mut kernel, &mut cpu) == 0
                || GetExitCodeProcess(raw, &mut status) == 0
                || status != STILL_ACTIVE as u32
                || QueryFullProcessImageNameW(raw, 0, path.as_mut_ptr(), &mut len) == 0
            {
                return None;
            }
            Some(Self {
                pid,
                born: ft(born),
                image: String::from_utf16(&path[..len as usize]).ok()?,
                _handle: handle,
            })
        }
    }

    fn is_webview(&self) -> bool {
        self.image
            .rsplit('\\')
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("msedgewebview2.exe"))
    }
}

fn user_sid(process: HANDLE) -> Option<Vec<u8>> {
    #[repr(C)]
    struct UserBuffer {
        info: TOKEN_USER,
        sid: [u8; SECURITY_MAX_SID_SIZE as usize],
    }
    unsafe {
        let mut raw = std::ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut raw) == 0 {
            return None;
        }
        let token = OwnedHandle::from_raw_handle(raw);
        let mut data: UserBuffer = std::mem::zeroed();
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            std::ptr::from_mut(&mut data).cast(),
            size_of::<UserBuffer>() as u32,
            &mut 0,
        ) == 0
        {
            return None;
        }
        let sid = data.info.User.Sid;
        Some(std::slice::from_raw_parts(sid.cast(), GetLengthSid(sid) as usize).to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_app_dedicated_helper_and_stale_parent() {
        let app = r"C:\apps\app.exe";
        assert!(matches_host(app, 5, r"C:\Apps\APP.exe", 6));
        assert!(matches_host(app, 5, r"C:\Edge\msedgewebview2.exe", 6));
        assert!(!matches_host(app, 5, r"D:\elsewhere\app.exe", 6));
        assert!(!matches_host(app, 5, r"C:\Edge\fake-msedgewebview2.exe", 6));
        assert!(!matches_host(app, 5, app, 4));
        assert!(gpu_children(0).is_empty());
    }

    #[test]
    fn process_identity_must_match_the_current_user() {
        let user = user_sid(unsafe { GetCurrentProcess() }).unwrap();
        let pid = std::process::id();
        assert!(Process::open(pid, &user).is_some());
        assert!(Process::open(pid, &[]).is_none());
    }

    #[test]
    #[ignore = "set LITEPULSE_TEST_PID to a running Chromium/Electron or WebView2 host"]
    fn live_gpu_children() {
        let Ok(target) = std::env::var("LITEPULSE_TEST_PID") else {
            assert!(gpu_children(std::process::id()).is_empty());
            return;
        };
        let pid = target.parse().unwrap();
        let start = std::time::Instant::now();
        let children = gpu_children(pid);
        println!("PID {pid}, GPU PIDs {children:?}, {:?}", start.elapsed());
        assert!(!children.is_empty());
        assert!(!children.contains(&pid));
        if let Ok(expected) = std::env::var("LITEPULSE_TEST_GPU_PID") {
            assert!(children.contains(&expected.parse().unwrap()));
        }
    }
}

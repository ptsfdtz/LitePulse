//! Optional ETW fallback for an already authorized sensor worker. The widget
//! can only signal on/off. The worker selects the foreground PID itself and
//! never opens an RTSS mapping or accepts a target over the pipe.
use super::{Measurement, Monitor, foreground, present::Reading};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Pipes::GetNamedPipeServerProcessId, SystemInformation::GetTickCount64, Threading::*},
};

fn event_name(id: &str) -> Vec<u16> {
    crate::wide(&format!(r"Local\LitePulse.Present.{id}"))
}

const TIMEOUT: Duration = Duration::from_secs(15);
const INTERVAL: Duration = Duration::from_millis(250);
const PACKET: usize = 24;

// GetTickCount64 has the same origin in both processes. A delayed pipe read
// cannot refresh an old measurement or resurrect data from before a hide.
#[derive(Debug, PartialEq, Clone, Copy)]
struct Report {
    tick: u64,
    owner: u32,
    result: Measurement,
}

impl Report {
    fn encode(self) -> [u8; PACKET] {
        let (renderer, ms, error) = match self.result {
            Ok(Some(reading)) => (reading.pid, reading.ms, 0),
            Ok(None) => (0, 0., 0),
            Err(code) => (0, 0., code),
        };
        let mut bytes = [0; PACKET];
        bytes[..8].copy_from_slice(&self.tick.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.owner.to_le_bytes());
        bytes[12..16].copy_from_slice(&renderer.to_le_bytes());
        bytes[16..20].copy_from_slice(&ms.to_le_bytes());
        bytes[20..].copy_from_slice(&error.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8; PACKET]) -> Option<Self> {
        let tick = u64::from_le_bytes(bytes[..8].try_into().ok()?);
        let owner = u32::from_le_bytes(bytes[8..12].try_into().ok()?);
        let pid = u32::from_le_bytes(bytes[12..16].try_into().ok()?);
        let ms = f32::from_le_bytes(bytes[16..20].try_into().ok()?);
        let error = u32::from_le_bytes(bytes[20..].try_into().ok()?);
        let result = match (pid, error) {
            (0, 0) if ms == 0. => Ok(None),
            (0, code) if owner != 0 && ms == 0. => Err(code),
            (_, 0) if owner != 0 && pid != 0 && (0.001..=1000.).contains(&ms) => {
                Ok(Some(Reading {
                    pid,
                    fps: 1000. / ms,
                    ms,
                }))
            }
            _ => return None,
        };
        Some(Self {
            tick,
            owner,
            result,
        })
    }

    fn current(self, pid: u32, since: u64, now: u64) -> Option<Measurement> {
        (self.owner == pid && self.tick >= since && now.checked_sub(self.tick)? <= 1000)
            .then_some(self.result)
    }
}

struct Receiver {
    event: OwnedHandle,
    since: Option<u64>,
    last: Option<Report>,
}

static RECEIVER: Mutex<Option<Receiver>> = Mutex::new(None);

pub(super) fn pause() {
    if let Some(receiver) = RECEIVER.lock().unwrap().as_mut()
        && receiver.since.take().is_some()
    {
        unsafe { ResetEvent(receiver.event.as_raw_handle()) };
        receiver.last = None;
    }
}

pub(super) fn fallback(pid: u32, local: Measurement) -> Measurement {
    if local != Err(ERROR_ACCESS_DENIED) {
        pause();
        return local;
    }
    let mut state = RECEIVER.lock().unwrap();
    let Some(receiver) = state.as_mut() else {
        return local;
    };
    let now = unsafe { GetTickCount64() };
    if receiver.since.is_none() {
        if unsafe { SetEvent(receiver.event.as_raw_handle()) } == 0 {
            return local;
        }
        receiver.since = Some(now);
        // A delayed packet can share the resume tick. Wait for a new
        // report before showing a reading or a tracing permission error.
        receiver.last = None;
        return Ok(None);
    }
    receiver
        .last
        .and_then(|r| r.current(pid, receiver.since?, now))
        // A foreground change invalidates the old measurement, not the
        // worker's authorization. Wait for the matching PID or disconnect.
        .unwrap_or(Ok(None))
}

// The sensor launch owns the pipe and the reader thread. No blocking reads
// are performed on the widget or performance-counter threads.
pub(crate) fn receive(pipe: &mut File, id: &str) -> io::Result<()> {
    let handle = unsafe { CreateEventW(std::ptr::null(), 1, 0, event_name(id).as_ptr()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    let event = unsafe { OwnedHandle::from_raw_handle(handle) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    {
        let mut state = RECEIVER.lock().unwrap();
        if state.is_some() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        *state = Some(Receiver {
            event,
            since: None,
            last: None,
        });
    }
    let result = read_reports(pipe);
    pause();
    *RECEIVER.lock().unwrap() = None;
    result
}

fn read_reports(pipe: &mut File) -> io::Result<()> {
    let mut last = Instant::now();
    let mut bytes = [0; PACKET];
    let mut offset = 0;
    while last.elapsed() < TIMEOUT {
        match pipe.read(&mut bytes[offset..]) {
            Ok(0) => {}
            Ok(n) => {
                offset += n;
                if offset == PACKET {
                    let report = Report::decode(&bytes).ok_or(io::ErrorKind::InvalidData)?;
                    if let Some(receiver) = RECEIVER.lock().unwrap().as_mut() {
                        receiver.last = Some(report);
                    }
                    offset = 0;
                    last = Instant::now();
                }
                continue;
            }
            Err(e)
                if matches!(
                    e.raw_os_error().map(|n| n as u32),
                    Some(ERROR_NO_DATA | ERROR_PIPE_LISTENING)
                ) => {}
            Err(e) => return Err(e),
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(io::ErrorKind::TimedOut.into())
}

fn open_event(id: &str) -> io::Result<OwnedHandle> {
    // ShellExecuteEx may return after this process has already connected.
    let started = Instant::now();
    let name = event_name(id);
    loop {
        let raw = unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr()) };
        if !raw.is_null() {
            return Ok(unsafe { OwnedHandle::from_raw_handle(raw) });
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::NotFound || started.elapsed() >= TIMEOUT {
            return Err(err);
        }
        thread::sleep(Duration::from_millis(100));
    }
}

pub(crate) fn serve(mut pipe: File, id: &str) -> io::Result<()> {
    let event = open_event(id)?;
    let mut widget = 0;
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut widget) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut monitor = Monitor::default();
    loop {
        // Wake on demand and periodically check for a disconnected reader.
        // Dropping Monitor stops the trace on hide, RTSS takeover or exit.
        let mut report = Report {
            tick: unsafe { GetTickCount64() },
            owner: 0,
            result: Ok(None),
        };
        match unsafe { WaitForSingleObject(event.as_raw_handle(), 0) } {
            WAIT_OBJECT_0 => {
                let (window, pid) = foreground();
                if pid != 0 && pid != widget && pid != std::process::id() {
                    let result = monitor.measure(pid);
                    if foreground().0 == window {
                        report.owner = pid;
                        report.result = result;
                    }
                } else {
                    monitor.trace = None;
                }
                pipe.write_all(&report.encode())?;
                thread::sleep(INTERVAL);
            }
            WAIT_TIMEOUT => {
                monitor = Monitor::default();
                pipe.write_all(&report.encode())?;
                if unsafe { WaitForSingleObject(event.as_raw_handle(), 1000) } == WAIT_FAILED {
                    return Err(io::Error::last_os_error());
                }
            }
            _ => return Err(io::Error::last_os_error()),
        }
    }
}

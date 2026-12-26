//! Foreground app only. Prefer fresh RTSS data when available, otherwise
//! measure successful DirectX submissions using Windows' real-time ETW API.
use crate::tr;
#[path = "present.rs"]
mod present;
#[cfg(target_arch = "x86_64")]
#[path = "frame_relay.rs"]
mod relay;
#[cfg(target_arch = "x86_64")]
pub(super) use relay::{receive, serve};
#[path = "renderers.rs"]
mod renderers;
use crate::stats::Worker;
use crate::wide;
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ACCESS_DENIED},
    System::{Memory::*, SystemInformation::GetTickCount},
    UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
};

// WMI discovery can outlast a sample. Keep it off the UI and counters
// threads, and discard responses for a window that lost focus.
#[derive(Default)]
struct Targets {
    ids: Vec<u32>,
    requested: Option<Instant>,
    discovery: Option<Worker<u32, (u32, Vec<u32>)>>,
}

impl Targets {
    fn update(&mut self, owner: u32) -> &[u32] {
        if self.ids.first() != Some(&owner) {
            self.ids = vec![owner];
            self.requested = None;
        }
        let worker = self.discovery.get_or_insert_with(|| {
            Worker::new(|| (), |_, parent| (parent, renderers::gpu_children(parent)))
        });
        if let Some((_, children)) = worker
            .results
            .try_iter()
            .filter(|(pid, _)| *pid == owner)
            .last()
        {
            self.ids = target_ids(owner, children);
        }
        if self
            .requested
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(5))
        {
            worker.request(owner);
            self.requested = Some(Instant::now());
        }
        &self.ids
    }
}

fn target_ids(owner: u32, mut children: Vec<u32>) -> Vec<u32> {
    children.retain(|&pid| pid != 0 && pid != owner && pid != std::process::id());
    children.sort_unstable();
    children.dedup();
    children.truncate(present::MAX_TARGETS - 1);
    children.insert(0, owner);
    children
}

#[derive(Default)]
struct Monitor {
    trace: Option<present::Trace>,
    error: Option<(u32, Instant)>,
    targets: Targets,
}

type Measurement = Result<Option<present::Reading>, u32>;

impl Monitor {
    fn measure(&mut self, pid: u32) -> Measurement {
        if let Some((code, at)) = self.error {
            if at.elapsed() < Duration::from_secs(15) {
                return Err(code);
            }
            self.error = None;
        }
        let result = (|| {
            if self.trace.is_none() {
                self.trace = Some(present::Trace::start()?);
            }
            self.trace
                .as_mut()
                .unwrap()
                .sample(self.targets.update(pid))
        })();
        if let Err(code) = result {
            self.trace = None;
            self.error = Some((code, Instant::now()));
        }
        result
    }

    fn pause(&mut self) {
        self.trace = None;
        #[cfg(target_arch = "x86_64")]
        relay::pause();
    }
}

fn foreground() -> (windows_sys::Win32::Foundation::HWND, u32) {
    let window = unsafe { GetForegroundWindow() };
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    (window, pid)
}

static MONITOR: std::sync::LazyLock<Mutex<Monitor>> = std::sync::LazyLock::new(Mutex::default);
static ENABLED: AtomicBool = AtomicBool::new(false);

// Hiding the widget and process::exit can both stop the sample queue.
// End the ETW session without waiting for another sample.
pub(crate) fn watch_frames(enabled: bool) {
    if ENABLED.swap(enabled, Ordering::AcqRel) && !enabled {
        *MONITOR.lock().unwrap() = Monitor::default();
        #[cfg(target_arch = "x86_64")]
        relay::pause();
    }
}

pub(super) fn sample(sample: &mut crate::stats::Sample) {
    let mut monitor = MONITOR.lock().unwrap();
    if !ENABLED.load(Ordering::Acquire) {
        return;
    }
    let (window, pid) = foreground();
    sample.frame_status = tr("等待前台 DirectX 画面", "Waiting for DirectX frames");
    if pid == 0 || pid == std::process::id() {
        monitor.pause();
        return;
    }
    let reading = if let Some((fps, ms)) = rtss(pid) {
        monitor.pause();
        Some((fps, ms, "RTSS", pid))
    } else {
        let result = monitor.measure(pid);
        #[cfg(target_arch = "x86_64")]
        let result = relay::fallback(pid, result);
        match result {
            Ok(Some(frame)) => {
                let source = if frame.pid == pid {
                    tr("DirectX 提交帧率", "DirectX frame submissions")
                } else {
                    tr("DirectX · GPU 子进程", "DirectX · GPU child process")
                };
                Some((frame.fps, Some(frame.ms), source, frame.pid))
            }
            Ok(None) => None,
            Err(code) => {
                sample.frame_status = if code == ERROR_ACCESS_DENIED {
                    tr(
                        "缺少 Windows 跟踪权限",
                        "Windows tracing permission required",
                    )
                } else {
                    tr(
                        "Windows 帧率跟踪不可用",
                        "Windows frame tracking unavailable",
                    )
                };
                None
            }
        }
    };
    if let Some((fps, ms, source, renderer)) = reading
        && window == unsafe { GetForegroundWindow() }
    {
        sample.fps = Some(fps);
        sample.frame_ms = ms;
        sample.frame_status = source;
        sample.frame_pid = Some(renderer);
    }
}

fn rtss(pid: u32) -> Option<(f32, Option<f32>)> {
    unsafe {
        let mapping = OpenFileMappingW(FILE_MAP_READ, 0, wide("RTSSSharedMemoryV2").as_ptr());
        if mapping.is_null() {
            return None;
        }
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        CloseHandle(mapping);
        if view.Value.is_null() {
            return None;
        }
        let mut region = std::mem::zeroed::<MEMORY_BASIC_INFORMATION>();
        let mut result = None;
        if VirtualQuery(
            view.Value,
            &mut region,
            size_of::<MEMORY_BASIC_INFORMATION>(),
        ) != 0
            && region.State == MEM_COMMIT
            && region.Protect == PAGE_READONLY
        {
            // The writer can update the mapping at any time. Only read aligned
            // DWORDs from the mapped region, without borrowing it as a slice.
            result = parse(pid, GetTickCount(), region.RegionSize, |offset| {
                if !offset.is_multiple_of(4) || offset.checked_add(4)? > region.RegionSize {
                    return None;
                }
                Some(view.Value.byte_add(offset).cast::<u32>().read_volatile())
            });
        }
        UnmapViewOfFile(view);
        result
    }
}

fn parse(
    pid: u32,
    now: u32,
    size: usize,
    word: impl Fn(usize) -> Option<u32>,
) -> Option<(f32, Option<f32>)> {
    // RTSS_SHARED_MEMORY and RTSS_SHARED_MEMORY_APP_ENTRY in the SDK:
    // https://github.com/CXWorld/CapFrameX/blob/46f7632635c42618b958417e90d0a9fd4fa02134/source/CapFrameX.RTSSInterface/Include/RTSSSharedMemory.h#L310-L449
    const SIGNATURE: u32 = u32::from_be_bytes(*b"RTSS");
    if pid == 0 || word(0)? != SIGNATURE || word(4)? >> 16 != 2 {
        return None;
    }
    let stride = word(8)? as usize;
    let base = word(12)? as usize;
    let count = word(16)? as usize;
    if base < 36
        || stride < 284
        || count > 1024
        || base.checked_add(count.checked_mul(stride)?)? > size
    {
        return None;
    }
    for i in 0..count {
        let entry = base + stride * i;
        if word(entry)? != pid {
            continue;
        }
        // PID, char[MAX_PATH], flags, then the four frame counters. Time
        // boundaries are 32-bit ticks in ms. The last frame is in µs.
        let start = word(entry + 268)?;
        let end = word(entry + 272)?;
        let frames = word(entry + 276)?;
        let micros = word(entry + 280)?;
        let elapsed = end.wrapping_sub(start);
        if start == 0
            || frames == 0
            || !(1..=10_000).contains(&elapsed)
            || frames > elapsed * 1000
            || now.wrapping_sub(end) > 3000
            || word(entry)? != pid
            || word(entry + 268)? != start
            || word(entry + 272)? != end
            || word(0)? != SIGNATURE
        {
            return None;
        }
        let fps = frames as f32 * 1000. / elapsed as f32;
        let ms = (1..=10_000_000)
            .contains(&micros)
            .then_some(micros as f32 / 1000.);
        return Some((fps, ms));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an active foreground renderer and Windows ETW permission"]
    fn live_foreground_renderer() {
        // The expected PID is only an assertion. Discovery starts with
        // GetForegroundWindow exactly like the normal widget.
        let Ok(expected) = std::env::var("LITEPULSE_TEST_GPU_PID") else {
            return;
        };
        let expected = expected.parse::<u32>().unwrap();
        let mut observed = false;
        watch_frames(true);
        for _ in 0..7 {
            let mut data = crate::stats::Sample::default();
            sample(&mut data);
            println!(
                "{}: {:?} {:?} FPS {:?} ms",
                data.frame_status, data.frame_pid, data.fps, data.frame_ms
            );
            if let (Some(pid), Some(fps), Some(ms)) = (data.frame_pid, data.fps, data.frame_ms) {
                observed |= pid == expected && (fps * ms - 1000.).abs() < 0.1;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        watch_frames(false);
        assert!(
            observed,
            "expected an active GPU child matching PID {expected}"
        );
    }

    #[test]
    fn process_filter_keeps_owner_and_only_distinct_renderers_within_etw_limit() {
        let owner = u32::MAX;
        let mut children = vec![0, owner, std::process::id(), 2, 2, 1];
        children.extend(1..=20);
        assert_eq!(
            target_ids(owner, children),
            vec![owner, 1, 2, 3, 4, 5, 6, 7]
        );
        assert_eq!(target_ids(owner, Vec::new()), vec![owner]);
    }

    fn fixture() -> [u32; 160] {
        let mut data = [0; 160];
        data[..5].copy_from_slice(&[0x52545353, 0x20014, 288, 64, 2]);
        data[16] = 7;
        data[88] = 42;
        data[155..159].copy_from_slice(&[800, 1800, 60, 16500]);
        data
    }

    fn read(data: &[u32], now: u32) -> Option<(f32, Option<f32>)> {
        parse(42, now, std::mem::size_of_val(data), |i| {
            data.get(i / 4).copied()
        })
    }

    #[test]
    fn reads_only_the_foreground_process_and_handles_tick_wrap() {
        let mut data = fixture();
        assert_eq!(read(&data, 1820), Some((60., Some(16.5))));
        data[155..159].copy_from_slice(&[u32::MAX - 499, 500, 90, 0]);
        assert_eq!(read(&data, 510), Some((90., None)));
        data[88] = 123;
        assert_eq!(read(&data, 510), None);
    }

    #[test]
    fn rejects_stale_or_invalid_mappings() {
        let data = fixture();
        assert_eq!(read(&data, 5000), None);
        assert_eq!(read(&data[..158], 1820), None);
        for (index, value) in [
            (0, 0xdead),
            (1, 0x10000),
            (2, 24),
            (3, u32::MAX),
            (4, u32::MAX),
            (155, 1800),
            (157, u32::MAX),
        ] {
            let mut bad = data;
            bad[index] = value;
            assert_eq!(read(&bad, 1820), None);
        }
    }
}

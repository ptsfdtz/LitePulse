//! Real-time, memory-only DXGI and D3D9 events. No injection or screen capture.
use std::{
    collections::{HashMap, VecDeque},
    mem::zeroed,
    ptr::null,
    sync::{Arc, Mutex},
    thread,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        System::{Diagnostics::Etw::*, Performance::*, RemoteDesktop::ProcessIdToSessionId},
    },
    core::GUID,
};

const DXGI: GUID = GUID::from_u128(0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9);
const D3D9: GUID = GUID::from_u128(0x783aca0a_790e_4d7f_8451_aa850511c6b9);

fn same_guid(a: GUID, b: GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}

fn ticks() -> i64 {
    let mut value = 0;
    unsafe { QueryPerformanceCounter(&mut value) };
    value
}

pub(super) const MAX_TARGETS: usize = MAX_EVENT_FILTER_PID_COUNT as usize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Reading {
    pub pid: u32,
    pub fps: f32,
    pub ms: f32,
}

#[derive(Default)]
struct Presents {
    // The window owner comes first. Each other PID is one of its renderers.
    targets: Vec<u32>,
    since: i64,
    // Both the thread and the swap-chain address belong to a process.
    pending: HashMap<(u32, u32, u16), (u64, i64)>,
    chains: HashMap<(u32, bool, u64), VecDeque<i64>>,
}

impl Presents {
    fn record(&mut self, header: &EVENT_HEADER, data: &[u8], frequency: i64) {
        let time = header.TimeStamp;
        let pid = header.ProcessId;
        if !self.targets.contains(&pid) || time < self.since || header.EventDescriptor.Version != 0
        {
            return;
        }
        // The session enables only these two providers. The IDs are from
        // Microsoft-Windows-DXGI and Microsoft-Windows-D3D9, manifest v0.
        let id = header.EventDescriptor.Id;
        let dxgi = same_guid(header.ProviderId, DXGI);
        if !dxgi && !same_guid(header.ProviderId, D3D9) {
            return;
        }
        let start = match (dxgi, id) {
            (true, 42 | 55) | (false, 1) => true,
            (true, 43 | 56) | (false, 2) => false,
            _ => return,
        };
        let key = (pid, header.ThreadId, if start { id } else { id - 1 });
        if start {
            self.pending.remove(&key);
            let width = if header.Flags as u32 & EVENT_HEADER_FLAG_32_BIT_HEADER != 0 {
                4
            } else {
                8
            };
            if data.len() < width + 4 || self.pending.len() >= 64 {
                return;
            }
            // DXGI_PRESENT_TEST probes visibility. Bit 0 means DONOTWAIT on D3D9.
            if dxgi && data[width] & 1 != 0 {
                return;
            }
            let mut ptr = [0; 8];
            ptr[..width].copy_from_slice(&data[..width]);
            self.pending.insert(key, (u64::from_le_bytes(ptr), time));
            return;
        }
        let Some((chain, at)) = self.pending.remove(&key) else {
            return;
        };
        // Only S_OK counts. In particular, skip occluded and failed presents.
        if data.get(..4) != Some(&[0, 0, 0, 0]) || at > time || time - at > frequency {
            return;
        }
        let key = (pid, dxgi, chain);
        if self.chains.len() >= 32 && !self.chains.contains_key(&key) {
            self.chains
                .retain(|_, q| q.back().is_some_and(|&t| time - t < frequency));
            if self.chains.len() >= 32 {
                return;
            }
        }
        let q = self.chains.entry(key).or_default();
        if q.back().is_some_and(|&last| last >= at) {
            return;
        }
        while q.len() >= 4096 || q.front().is_some_and(|&t| at - t > frequency) {
            q.pop_front();
        }
        q.push_back(at);
    }

    fn rate(&self, now: i64, frequency: i64) -> Option<Reading> {
        // The OS flushes ETW buffers once per second. A paused game must
        // expire even if the last full second contained many frames.
        // Pick a single busy chain, preferring the window owner in a tie.
        // Summing all chains would include auxiliary windows and compositors.
        let (&(pid, _, _), q) = self
            .chains
            .iter()
            .filter(|(_, q)| {
                q.len() >= 3
                    && now - q[q.len() - 1] <= frequency * 3 / 2
                    && q[q.len() - 1] - q[0] >= frequency / 10
            })
            .max_by_key(|((pid, _, _), q)| {
                (
                    q.len(),
                    Some(pid) == self.targets.first(),
                    q.back().copied(),
                )
            })?;
        let ms = 1000. * (*q.back()? - q[0]) as f64 / (frequency as f64 * (q.len() - 1) as f64);
        Some(Reading {
            pid,
            fps: (1000. / ms) as f32,
            ms: ms as f32,
        })
    }
}

struct Context {
    frequency: i64,
    frames: Mutex<Presents>,
}

unsafe extern "system" fn event(record: *mut EVENT_RECORD) {
    // The consumer thread holds the Arc until ProcessTrace returns. No event
    // data or references into the ETW buffer survive this callback.
    let record = &*record;
    if record.UserContext.is_null() || record.UserData.is_null() {
        return;
    }
    let ctx = &*record.UserContext.cast::<Context>();
    let data =
        std::slice::from_raw_parts(record.UserData.cast::<u8>(), record.UserDataLength as usize);
    if let Ok(mut frames) = ctx.frames.lock() {
        frames.record(&record.EventHeader, data, ctx.frequency);
    }
}

#[repr(C)]
struct Properties {
    trace: EVENT_TRACE_PROPERTIES,
    name: [u16; 128],
}

impl Properties {
    fn new() -> Self {
        let mut p: Self = unsafe { zeroed() };
        p.trace.Wnode.BufferSize = size_of::<Self>() as u32;
        p.trace.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        p.trace.Wnode.ClientContext = 1; // QPC
        p.trace.LoggerNameOffset = size_of::<EVENT_TRACE_PROPERTIES>() as u32;
        p.trace.LogFileMode = EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING;
        p.trace.BufferSize = 16;
        p.trace.FlushTimer = 1;
        p
    }
}

pub(super) struct Trace {
    session: CONTROLTRACE_HANDLE,
    consumer: PROCESSTRACE_HANDLE,
    worker: Option<thread::JoinHandle<()>>,
    context: Arc<Context>,
}

impl Trace {
    pub(super) fn start() -> Result<Self, u32> {
        let mut frequency = 0;
        let mut desktop = 0;
        unsafe {
            if QueryPerformanceFrequency(&mut frequency) == 0
                || frequency <= 0
                || ProcessIdToSessionId(std::process::id(), &mut desktop) == 0
            {
                return Err(GetLastError());
            }
        }
        // The elevated sensor worker can overlap the primary
        // widget. Never reclaim someone else's live session in that case.
        let isolated = cfg!(test) || std::env::args_os().skip(1).any(|a| a == "--sensor-worker");
        let scope = if isolated {
            format!("Process.{}", std::process::id())
        } else {
            desktop.to_string()
        };
        let mut name = crate::wide(&format!("LitePulse.Present.{scope}"));
        let guid = GUID::from_u128(
            0x96b2519c_76ca_43b4_b63f_7b4200000000
                | if isolated {
                    (1u128 << 32) | std::process::id() as u128
                } else {
                    desktop as u128
                },
        );
        let mut p = Properties::new();
        p.trace.Wnode.Guid = guid;
        let mut session = CONTROLTRACE_HANDLE { Value: 0 };
        let mut code = unsafe { StartTraceW(&mut session, name.as_ptr(), &mut p.trace) };
        if code == ERROR_ALREADY_EXISTS {
            // A forced termination can leave a session behind. Verify ownership
            // before reclaiming it. Normal exits stop our handle in Drop.
            let mut old = Properties::new();
            let empty = CONTROLTRACE_HANDLE { Value: 0 };
            let found = unsafe {
                ControlTraceW(
                    empty,
                    name.as_ptr(),
                    &mut old.trace,
                    EVENT_TRACE_CONTROL_QUERY,
                )
            };
            if found == 0 && same_guid(old.trace.Wnode.Guid, guid) {
                unsafe {
                    ControlTraceW(
                        empty,
                        name.as_ptr(),
                        &mut old.trace,
                        EVENT_TRACE_CONTROL_STOP,
                    )
                };
                p = Properties::new();
                p.trace.Wnode.Guid = guid;
                code = unsafe { StartTraceW(&mut session, name.as_ptr(), &mut p.trace) };
            }
        }
        if code != 0 {
            return Err(code);
        }
        let context = Arc::new(Context {
            frequency,
            frames: Mutex::default(),
        });
        let mut trace = Trace {
            session,
            consumer: PROCESSTRACE_HANDLE { Value: u64::MAX },
            worker: None,
            context: context.clone(),
        };
        let mut log: EVENT_TRACE_LOGFILEW = unsafe { zeroed() };
        log.LoggerName = name.as_mut_ptr();
        log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME
            | PROCESS_TRACE_MODE_EVENT_RECORD
            | PROCESS_TRACE_MODE_RAW_TIMESTAMP;
        log.Anonymous2.EventRecordCallback = Some(event);
        log.Context = Arc::as_ptr(&context).cast_mut().cast();
        let consumer = unsafe { OpenTraceW(&mut log) };
        if consumer.Value == u64::MAX {
            return Err(unsafe { GetLastError() });
        }
        trace.consumer = consumer;
        trace.worker = Some(
            thread::Builder::new()
                .name("LitePulse Present".into())
                .spawn(move || {
                    unsafe { ProcessTrace(&consumer, 1, null(), null()) };
                    drop((context, name));
                })
                .map_err(|_| ERROR_NOT_ENOUGH_MEMORY)?,
        );
        Ok(trace)
    }

    pub(super) fn sample(&mut self, targets: &[u32]) -> Result<Option<Reading>, u32> {
        if targets.is_empty() || targets.len() > MAX_TARGETS || targets.contains(&0) {
            return Err(ERROR_INVALID_PARAMETER);
        }
        if self.worker.as_ref().is_none_or(|h| h.is_finished()) {
            return Err(ERROR_INVALID_HANDLE);
        }
        let mut frames = self.context.frames.lock().unwrap();
        if frames.targets == targets {
            return Ok(frames.rate(ticks(), self.context.frequency));
        }
        *frames = Presents {
            targets: targets.to_vec(),
            since: ticks(),
            ..Default::default()
        };
        drop(frames);
        // Ask ETW to discard background processes at the provider. Recheck the
        // PID and timestamp in the callback for buffers queued before a switch.
        let mut filter = EVENT_FILTER_DESCRIPTOR {
            Ptr: targets.as_ptr() as u64,
            Size: size_of_val(targets) as u32,
            Type: EVENT_FILTER_TYPE_PID,
        };
        let mut enable: ENABLE_TRACE_PARAMETERS = unsafe { zeroed() };
        enable.Version = ENABLE_TRACE_PARAMETERS_VERSION_2;
        enable.EnableFilterDesc = &mut filter;
        enable.FilterDescCount = 1;
        for provider in [&DXGI, &D3D9] {
            let code = unsafe {
                EnableTraceEx2(
                    self.session,
                    provider,
                    EVENT_CONTROL_CODE_ENABLE_PROVIDER,
                    TRACE_LEVEL_INFORMATION as u8,
                    2,
                    0,
                    0,
                    &enable,
                )
            };
            if code != 0 {
                return Err(code);
            }
        }
        Ok(None)
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        unsafe {
            ControlTraceW(
                self.session,
                null(),
                &mut Properties::new().trace,
                EVENT_TRACE_CONTROL_STOP,
            );
            if self.consumer.Value != u64::MAX {
                CloseTrace(self.consumer);
            }
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(frames: &mut Presents, pid: u32, t: i64, id: u16, data: &[u8]) {
        let mut h: EVENT_HEADER = unsafe { zeroed() };
        h.ProviderId = if id < 3 { D3D9 } else { DXGI };
        h.ProcessId = pid;
        h.ThreadId = 11;
        h.TimeStamp = t;
        h.EventDescriptor.Id = id;
        h.Flags = if id < 3 {
            EVENT_HEADER_FLAG_32_BIT_HEADER as u16
        } else {
            EVENT_HEADER_FLAG_64_BIT_HEADER as u16
        };
        frames.record(&h, data, 1000);
    }

    #[test]
    fn counts_only_successful_submissions_on_the_dominant_chain() {
        let mut f = Presents {
            targets: vec![9],
            since: 20,
            ..Default::default()
        };
        let mut start = [0; 24];
        for i in 0..=50 {
            let t = 20 + i * 20;
            start[0] = 1;
            send(&mut f, 9, t, 42, &start);
            send(&mut f, 9, t + 1, 43, &[0; 4]);
            if i % 2 == 0 {
                start[0] = 2;
                send(&mut f, 9, t, 55, &start);
                send(&mut f, 9, t + 1, 56, &[0; 4]);
            }
        }
        assert_eq!(
            f.rate(1100, 1000),
            Some(Reading {
                pid: 9,
                fps: 50.,
                ms: 20.
            })
        );
        assert_eq!(f.rate(2600, 1000), None);
    }

    #[test]
    fn ignores_test_occluded_malformed_and_background_events() {
        let mut f = Presents {
            targets: vec![9],
            since: 50,
            ..Default::default()
        };
        let mut test = [0; 24];
        test[8] = 1;
        for (pid, t, data, result) in [
            (9, 20, &[0; 24][..], 0u32),
            (9, 60, &test, 0),
            (9, 80, &[0; 24], 0x087a0001),
            (9, 100, &[0; 3], 0),
            (12, 120, &[0; 24], 0),
        ] {
            send(&mut f, pid, t, 42, data);
            send(&mut f, pid, t + 1, 43, &result.to_le_bytes());
        }
        assert!(f.chains.is_empty());
        // The same bit on a 32-bit D3D9 chain means DONOTWAIT.
        for t in [200, 250, 300] {
            send(&mut f, 9, t, 1, &[5, 0, 0, 0, 1, 0, 0, 0]);
            send(&mut f, 9, t + 1, 2, &[0; 4]);
        }
        assert_eq!(
            f.rate(310, 1000),
            Some(Reading {
                pid: 9,
                fps: 20.,
                ms: 50.
            })
        );
    }

    #[test]
    fn gpu_child_uses_its_own_intervals_even_with_matching_addresses() {
        let mut f = Presents {
            targets: vec![9, 12],
            ..Default::default()
        };
        for i in 0..=50 {
            let t = 100 + i * 20;
            // Same pointer and thread ID in synthetic headers. Owner presents
            // slowly and an unrelated renderer submits twice as fast.
            if i % 5 == 0 {
                send(&mut f, 9, t, 42, &[0; 24]);
            }
            send(&mut f, 12, t, 42, &[0; 24]);
            send(&mut f, 12, t + 1, 43, &[0; 4]);
            if i % 5 == 0 {
                send(&mut f, 9, t + 1, 43, &[0; 4]);
            }
            for at in [t, t + 10] {
                send(&mut f, 99, at, 42, &[0; 24]);
                send(&mut f, 99, at + 1, 43, &[0; 4]);
            }
        }
        assert_eq!(f.chains.len(), 2);
        assert_eq!(
            f.rate(1120, 1000),
            Some(Reading {
                pid: 12,
                fps: 50.,
                ms: 20.
            })
        );
        for t in [2620, 2720, 2820] {
            send(&mut f, 9, t, 42, &[0; 24]);
            send(&mut f, 9, t + 1, 43, &[0; 4]);
        }
        assert_eq!(
            f.rate(2830, 1000),
            Some(Reading {
                pid: 9,
                fps: 10.,
                ms: 100.
            })
        );
    }

    #[test]
    #[ignore = "requires permission to start a real-time Windows ETW session"]
    fn live_present_trace() {
        let mut trace = Trace::start().unwrap();
        let target = std::env::var("LITEPULSE_TEST_PID")
            .ok()
            .and_then(|s| s.parse::<u32>().ok());
        let pid = target.unwrap_or_else(std::process::id);
        let mut targets = super::super::Targets::default();
        assert_eq!(trace.sample(targets.update(pid)), Ok(None));
        if target.is_some() {
            let expected = std::env::var("LITEPULSE_TEST_GPU_PID")
                .ok()
                .map(|s| s.parse::<u32>().unwrap())
                .unwrap_or(pid);
            let mut observed = false;
            for _ in 0..6 {
                thread::sleep(std::time::Duration::from_secs(1));
                let ids = targets.update(pid);
                let frame = trace.sample(ids).unwrap();
                println!("window {pid}, tracked {ids:?}, submitted frames: {frame:?}");
                observed |= frame.is_some_and(|r| r.pid == expected && r.fps > 0. && r.ms > 0.);
            }
            assert!(observed);
        }
        assert_eq!(trace.sample(&[pid + 1]), Ok(None));
    }
}

//! Windows performance counters, processes and firmware.
#![allow(unsafe_op_in_unsafe_fn)]
use super::{
    ByteRates, Machine, Readings, Row, Sample, Tasks, Worker, board_name, core_label, cpu_label,
};
use crate::tr;
use crate::wide;
use std::{collections::HashMap, mem::*, ptr::null_mut, time::Instant};
#[path = "adl.rs"]
mod adl;
#[path = "channels.rs"]
mod channels;
#[path = "coretemp.rs"]
mod coretemp;
#[path = "esp32.rs"]
mod esp32;
#[path = "fans.rs"]
pub(crate) mod fans;
#[path = "frames.rs"]
pub(crate) mod frames;
#[path = "gpu.rs"]
mod gpu;
#[path = "hwinfo.rs"]
mod hwinfo;
#[path = "igcl.rs"]
mod igcl;
#[path = "pdh.rs"]
mod pdh;
#[path = "performance.rs"]
mod performance;
#[cfg(target_arch = "x86_64")]
#[path = "probe.rs"]
pub(crate) mod probe;
#[path = "sensors.rs"]
mod sensors;
#[path = "storage.rs"]
mod storage;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{DEVMODEW, DM_DISPLAYFREQUENCY, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW},
    NetworkManagement::IpHelper::*,
    Storage::FileSystem::*,
    System::{Diagnostics::ToolHelp::*, ProcessStatus::*, SystemInformation::*, Threading::*},
    UI::WindowsAndMessaging::*,
};
fn string(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
}
fn ft(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) + t.dwLowDateTime as u64
}
fn system() -> (u64, u64) {
    unsafe {
        let mut i = zeroed();
        let mut k = zeroed();
        let mut u = zeroed();
        GetSystemTimes(&mut i, &mut k, &mut u);
        (ft(i), ft(k) + ft(u))
    }
}
pub(super) struct ProcessSnapshot {
    rows: Vec<Row>,
    front: String,
}

impl Tasks {
    pub fn refresh(&mut self) {
        let worker = self.processes.get_or_insert_with(|| {
            Worker::new(ProcessSampler::default, |sampler, ()| sampler.sample())
        });
        worker.request(());
    }

    pub fn poll(&mut self, mem: bool) -> bool {
        let Some(snapshot) = self
            .processes
            .as_ref()
            .and_then(|worker| worker.results.try_iter().flatten().last())
        else {
            return false;
        };
        self.rows = snapshot.rows;
        self.front = snapshot.front;
        // The user may have switched columns while the snapshot was in progress.
        self.order(mem);
        true
    }
}

// Keep the CPU baseline on the sampling thread, even when the UI skips a frame.
#[derive(Default)]
struct ProcessSampler {
    prev: HashMap<u32, (u64, u64)>,
    old: u64,
}

impl ProcessSampler {
    fn cpu_usage(&self, id: u32, birth: u64, total: u64, delta: u64) -> f32 {
        match self.prev.get(&id) {
            Some(&(start, old)) if start == birth => {
                (100. * total.saturating_sub(old) as f32 / delta.max(1) as f32).min(100.)
            }
            _ => -1.,
        }
    }

    fn sample(&mut self) -> Option<ProcessSnapshot> {
        unsafe {
            let mut fg = 0;
            GetWindowThreadProcessId(GetForegroundWindow(), &mut fg);
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut e: PROCESSENTRY32W = zeroed();
            e.dwSize = size_of_val(&e) as _;
            if Process32FirstW(snap, &mut e) == 0 {
                CloseHandle(snap);
                return None;
            }
            // Process kernel/user times are in 100 ns ticks, across all groups.
            let now = if GetActiveProcessorGroupCount() > 1 {
                GetTickCount64() * 10_000 * u64::from(GetActiveProcessorCount(ALL_PROCESSOR_GROUPS))
            } else {
                system().1
            };
            let delta = now.saturating_sub(self.old);
            let mut rows = Vec::with_capacity(self.prev.len());
            let mut front = tr("桌面", "Desktop").to_owned();
            let mut map = HashMap::with_capacity(self.prev.len());
            loop {
                let id = e.th32ProcessID;
                let name = string(&e.szExeFile).trim_end_matches(".exe").to_string();
                if id == fg {
                    front = name.clone()
                }
                if id != 0 {
                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
                    let mut cpu = -1.;
                    let mut mb = 0.;
                    if !h.is_null() {
                        let mut c = zeroed();
                        let mut x = zeroed();
                        let mut k = zeroed();
                        let mut u = zeroed();
                        if GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u) != 0 {
                            let total = ft(k) + ft(u);
                            let birth = ft(c);
                            cpu = self.cpu_usage(id, birth, total, delta);
                            map.insert(id, (birth, total));
                        }
                        let mut info: PROCESS_MEMORY_COUNTERS = zeroed();
                        info.cb = size_of_val(&info) as _;
                        if GetProcessMemoryInfo(h, &mut info, info.cb) != 0 {
                            mb = info.WorkingSetSize as f32 / 1048576.;
                        }
                        CloseHandle(h);
                    }
                    rows.push(Row {
                        name,
                        pid: id,
                        cpu,
                        mb,
                    });
                }
                if Process32NextW(snap, &mut e) == 0 {
                    break;
                }
            }
            CloseHandle(snap);
            self.old = now;
            self.prev = map;
            Some(ProcessSnapshot { rows, front })
        }
    }
}

fn drives(temperatures: &mut storage::Temperatures) -> Vec<super::Drive> {
    let mut drives = Vec::new();
    unsafe {
        let mask = GetLogicalDrives();
        for (index, letter) in ('A'..='Z').enumerate() {
            if mask & (1 << index) == 0 {
                continue;
            }
            let root = wide(&format!("{letter}:\\"));
            if GetDriveTypeW(root.as_ptr()) != 3 {
                continue;
            }
            let (mut free, mut total) = (0, 0);
            if GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut total, null_mut()) != 0
                && total > 0
            {
                let mut label = [0u16; 261];
                let name = if GetVolumeInformationW(
                    root.as_ptr(),
                    label.as_mut_ptr(),
                    label.len() as u32,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    0,
                ) != 0
                {
                    string(&label)
                } else {
                    String::new()
                };
                let mount = format!("{letter}:");
                drives.push(super::Drive {
                    temperature: temperatures.get(&mount),
                    mount,
                    name,
                    used: total.saturating_sub(free),
                    total,
                });
            }
        }
    }
    drives
}

fn refresh_hz() -> Option<u32> {
    unsafe {
        let mut mode: DEVMODEW = zeroed();
        mode.dmSize = size_of_val(&mode) as u16;
        // A null device selects the primary display. Values 0 and 1 indicate
        // the hardware's unspecified default, not measured refresh rates.
        (EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut mode) != 0
            && mode.dmFields & DM_DISPLAYFREQUENCY != 0
            && mode.dmDisplayFrequency > 1)
            .then_some(mode.dmDisplayFrequency)
    }
}

impl ByteRates<u64> {
    fn sample(&mut self, sample: &mut Sample) {
        unsafe {
            let mut table = null_mut();
            if GetIfTable2(&mut table) != 0 {
                return;
            }
            let now = Instant::now();
            let rows =
                std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
            let active = rows.iter().filter(|row| {
                row.OperStatus == 1
                    && matches!(
                        row.Type,
                        IF_TYPE_ETHERNET_CSMACD
                            | IF_TYPE_IEEE80211
                            | IF_TYPE_WWANPP
                            | IF_TYPE_WWANPP2
                    )
                    && row.InterfaceAndOperStatusFlags._bitfield & 1 != 0
            });
            // Prefer the default route's interface. When it is a VPN, use
            // the most active underlying physical interface for the label.
            let mut primary = 0;
            GetBestInterface(0, &mut primary);
            if let Some(row) = active.clone().max_by_key(|row| {
                (
                    row.InterfaceIndex == primary,
                    row.InOctets.saturating_add(row.OutOctets),
                )
            }) {
                sample.network = string(if row.Alias[0] != 0 {
                    &row.Alias
                } else {
                    &row.Description
                });
            }
            sample.net = self.update(
                now,
                active.map(|row| (row.InterfaceLuid.Value, (row.InOctets, row.OutOctets))),
            );
            sample.net_total = self.totals();
            FreeMibTable(table.cast());
        }
    }
}
pub(super) struct Sampler {
    last: (u64, u64),
    gpu: gpu::Gpu,
    counters: performance::Counters,
    network: ByteRates<u64>,
    temperatures: storage::Temperatures,
}

impl Sampler {
    pub(super) fn new() -> Self {
        Self {
            last: system(),
            gpu: gpu::Gpu::new(),
            counters: performance::Counters::new(),
            network: ByteRates::default(),
            temperatures: storage::Temperatures::default(),
        }
    }

    pub(super) fn sample(&mut self, (details, sensors): (bool, bool)) -> Sample {
        let mut s = Sample::default();
        let t = system();
        let dt = t.1.saturating_sub(self.last.1);
        if dt > 0 {
            s.cpu = Some(
                (100. - 100. * t.0.saturating_sub(self.last.0) as f32 / dt as f32).clamp(0., 100.),
            );
        }
        self.last = t;
        unsafe {
            let mut m: MEMORYSTATUSEX = zeroed();
            m.dwLength = size_of_val(&m) as _;
            if GlobalMemoryStatusEx(&mut m) != 0 {
                s.gb = (m.ullTotalPhys - m.ullAvailPhys) as f32 / 1073741824.;
                s.total = m.ullTotalPhys as f32 / 1073741824.;
            }
        }
        let gpu = self.gpu.sample(details || sensors);
        s.gpu = self.gpu.name().into();
        s.gpu_load = gpu.load;
        s.gpu_mhz = gpu.mhz;
        s.gpu_voltage = gpu.voltage;
        s.vram_used = gpu.used;
        s.vram_total = gpu.total;
        s.shared = gpu.shared;
        let counters = self.counters.sample(gpu.intel_igpu);
        s.cpu = counters.group_usage.or(s.cpu);
        s.mhz = counters.mhz;
        s.disk = counters.disk;
        self.network.sample(&mut s);
        s.refresh_hz = refresh_hz();
        frames::sample(&mut s);
        s.sensors = Readings {
            gpu_temp: gpu.temperature,
            gpu_fan: gpu.fan,
            cpu_power: counters.cpu_power,
            gpu_power: gpu.power.or(counters.gpu_power),
            ..Default::default()
        };
        if details {
            s.drives = drives(&mut self.temperatures);
        }
        s
    }
}

fn reg(path: &str, key: &str) -> String {
    unsafe {
        use windows_sys::Win32::System::Registry::*;
        let mut buf = [0u16; 256];
        let mut len = 512;
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(path).as_ptr(),
            wide(key).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        );
        string(&buf)
    }
}
fn firmware(key: &str) -> String {
    let value = reg(r"HARDWARE\DESCRIPTION\System\BIOS", key);
    let value = value.trim();
    match value.to_ascii_lowercase().as_str() {
        "to be filled by o.e.m."
        | "default string"
        | "system product name"
        | "base board product name"
        | "base board manufacturer"
        | "n/a"
        | "unknown" => String::new(),
        _ => value.to_owned(),
    }
}
fn ram_info() -> String {
    unsafe {
        let tag = u32::from_be_bytes(*b"RSMB");
        let len = GetSystemFirmwareTable(tag, 0, null_mut(), 0);
        if !(10..1024000).contains(&len) {
            return String::new();
        }
        let mut raw = vec![0; len as usize];
        GetSystemFirmwareTable(tag, 0, raw.as_mut_ptr(), len);
        let mut b = &raw[8..];
        while b.len() > 4 {
            let size = b[1] as usize;
            if size < 4 || size > b.len() {
                break;
            }
            if b[0] == 17 && size > 33 && (b[12] != 0 || b[13] != 0) {
                let s = u16::from_le_bytes([b[32], b[33]]);
                let kind = match b[18] {
                    26 => "DDR4",
                    34 => "DDR5",
                    30 => "LPDDR4",
                    35 => "LPDDR5",
                    _ => "",
                };
                if s > 0 && !kind.is_empty() {
                    return format!("{kind}-{s}");
                }
            }
            b = &b[size..];
            if let Some(pos) = b.windows(2).position(|v| v == [0, 0]) {
                b = &b[pos + 2..]
            } else {
                break;
            }
        }
        String::new()
    }
}

// Query variable-length records across all processor groups, including on
// machines with more than 64 logical CPUs and heterogeneous cores.
fn core_count() -> Option<usize> {
    unsafe {
        let mut bytes = 0;
        GetLogicalProcessorInformationEx(RelationProcessorCore, null_mut(), &mut bytes);
        let mut buf = vec![0u64; (bytes as usize).div_ceil(8)];
        if bytes == 0
            || GetLogicalProcessorInformationEx(
                RelationProcessorCore,
                buf.as_mut_ptr().cast(),
                &mut bytes,
            ) == 0
        {
            return None;
        }
        let mut data = std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), bytes as usize);
        let mut cores = 0;
        while !data.is_empty() {
            let len = u32::from_ne_bytes(data.get(4..8)?.try_into().ok()?) as usize;
            if len < 8 {
                return None;
            }
            data = data.get(len..)?;
            cores += 1;
        }
        Some(cores)
    }
}

pub(super) fn machine() -> Machine {
    let brand = reg(
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    );
    Machine {
        cpu: cpu_label(&brand),
        model: firmware("SystemProductName"),
        board: board_name(
            &firmware("BaseBoardManufacturer"),
            &firmware("BaseBoardProduct"),
        ),
        bios: firmware("BIOSVersion"),
        ram: ram_info(),
        cores: core_label(
            core_count(),
            unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) } as usize,
        ),
    }
}

fn additional(
    (provider, processors): &mut (sensors::Sensors, Option<performance::LogicalProcessors>),
    (gpu, inventory): (String, bool),
) -> super::SensorReport {
    let mut rows = Vec::new();
    let mut channels = channels::Channels::default();
    let wmi = provider.sample(&gpu, inventory.then_some(&mut rows), &mut channels);
    let mut extra = hwinfo::sample(&gpu, inventory.then_some(&mut rows), &mut channels);
    extra.supplement(wmi);
    if inventory || extra.cpu_temp.is_none() || extra.cpu_power.is_none() {
        extra.supplement(coretemp::sample(inventory.then_some(&mut rows)));
    }
    #[cfg(target_arch = "x86_64")]
    probe::supplement(&mut extra, &gpu, inventory.then_some(&mut rows), channels);
    if extra.cpu_temp.is_none()
        && let Some(t) = esp32::cpu_temperature()
    {
        extra.cpu_temp = Some(t);
        if inventory {
            rows.push(super::SensorRow {
                device: "ESP32 Hardware Monitor".into(),
                label: tr("CPU 温度", "CPU temp").into(),
                value: format!("{t:.0} °C"),
                fan_id: None,
            });
        }
    }
    if inventory {
        // A header with an unknown role is still useful as its own RPM row.
        rows.sort_by_key(|row| {
            if row.value.ends_with(" RPM") {
                0
            } else if [" °C", " °F", " ℃"]
                .iter()
                .any(|unit| row.value.ends_with(unit))
            {
                1
            } else {
                2
            }
        });
        processors
            .get_or_insert_with(performance::LogicalProcessors::new)
            .append(&mut rows);
    } else {
        *processors = None;
    }
    super::SensorReport {
        at: Instant::now(),
        readings: extra,
        rows,
    }
}

pub(super) fn sensor_worker() -> super::SensorWorker {
    Worker::new(|| (sensors::Sensors::new(), None), additional)
}

#[cfg(test)]
pub(super) fn sample_additional(gpu: &str) -> Readings {
    let mut state = (sensors::Sensors::new(), None);
    let _ = additional(&mut state, (gpu.into(), true));
    std::thread::sleep(std::time::Duration::from_millis(350));
    let report = additional(&mut state, (gpu.into(), true));
    println!(
        "Sensor channels: {}, logical CPU frequencies: {}, loads: {}",
        report.rows.len(),
        report
            .rows
            .iter()
            .filter(|r| r.label == tr("实际频率", "Effective clock"))
            .count(),
        report
            .rows
            .iter()
            .filter(|r| r.label == tr("占用率", "Usage"))
            .count()
    );
    report.readings
}

#[cfg(test)]
mod process_tests {
    use super::*;
    use std::sync::mpsc;

    fn snapshot(name: &str) -> ProcessSnapshot {
        ProcessSnapshot {
            rows: vec![
                Row {
                    pid: 1,
                    name: name.into(),
                    cpu: 40.,
                    mb: 10.,
                },
                Row {
                    pid: 2,
                    name: "other".into(),
                    cpu: 5.,
                    mb: 100.,
                },
            ],
            front: name.into(),
        }
    }

    #[test]
    fn process_poll_applies_latest_success_and_current_sort() {
        let (worker, _jobs) = Worker::channels();
        let output = worker.output.clone();
        let mut tasks = Tasks {
            processes: Some(worker),
            ..Default::default()
        };
        assert!(!tasks.poll(false));
        output.send(Some(snapshot("old"))).unwrap();
        output.send(Some(snapshot("current"))).unwrap();
        output.send(None).unwrap();
        assert!(tasks.poll(true));
        assert_eq!(tasks.front, "current");
        assert_eq!(tasks.rows[0].pid, 2);
        assert_eq!(tasks.rows[1].name, tasks.front);

        output.send(None).unwrap();
        assert!(!tasks.poll(false));
        assert_eq!(tasks.front, "current");
        output.send(Some(snapshot("next"))).unwrap();
        assert!(tasks.poll(false));
        assert_eq!(tasks.rows[0].pid, 1);
        assert_eq!(tasks.rows[0].name, "next");
        assert!(!tasks.poll(false));
    }

    #[test]
    fn process_refresh_coalesces_pending_work_and_disconnects_on_close() {
        let (worker, jobs) = Worker::channels();
        let output = worker.output.clone();
        let mut tasks = Tasks {
            processes: Some(worker),
            ..Default::default()
        };
        tasks.refresh();
        tasks.refresh();
        assert_eq!(jobs.try_iter().count(), 1);
        drop(tasks);
        assert_eq!(jobs.try_recv(), Err(mpsc::TryRecvError::Disconnected));
        assert!(output.send(Some(snapshot("late"))).is_err());
    }

    #[test]
    fn closing_with_a_running_scan_releases_the_worker_without_another_scan() {
        use std::time::Duration;
        let (started, scans) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let processes = Worker::new(
            move || (started, wait),
            |(started, wait), ()| {
                started.send(()).unwrap();
                wait.recv().unwrap();
                Some(snapshot("late"))
            },
        );
        let mut tasks = Tasks {
            processes: Some(processes),
            ..Default::default()
        };
        tasks.refresh();
        scans.recv_timeout(Duration::from_secs(5)).unwrap();
        tasks.refresh();
        assert!(!tasks.poll(false));
        drop(tasks);
        release.send(()).unwrap();
        assert_eq!(
            scans.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn process_cpu_requires_matching_creation_time() {
        let mut sampler = ProcessSampler::default();
        sampler.prev.insert(7, (10, 200));
        assert_eq!(sampler.cpu_usage(8, 10, 225, 100), -1.);
        assert_eq!(sampler.cpu_usage(7, 11, 225, 100), -1.);
        assert_eq!(sampler.cpu_usage(7, 10, 225, 100), 25.);
        assert_eq!(sampler.cpu_usage(7, 10, 2, 100), 0.);
        assert_eq!(sampler.cpu_usage(7, 10, 225, 0), 100.);
    }
}

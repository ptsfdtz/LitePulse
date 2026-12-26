//! UI-facing snapshots, history and sampling cadence shared by all platforms.
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use self::windows as platform;
#[cfg(windows)]
pub(crate) use self::windows::fans;
#[cfg(windows)]
pub(crate) use self::windows::frames::watch_frames;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use self::windows::probe;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
use self::unix as platform;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(windows, target_os = "linux"))]
mod nvidia;

use platform::Sampler;
use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Default, Copy, Clone)]
pub(crate) struct Readings {
    pub cpu_temp: Option<f32>,
    pub gpu_temp: Option<f32>,
    pub cpu_power: Option<f32>,
    pub gpu_power: Option<f32>,
    pub cpu_fan: Option<f32>,
    pub gpu_fan: Option<f32>,
    pub system_fan: Option<f32>,
    pub system_temp: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct SensorRow {
    pub device: String,
    pub label: String,
    pub value: String,
    #[cfg(windows)]
    pub fan_id: Option<String>,
}

// A named channel can be shown even when its physical location is unknown.
// Only the explicitly matched subset goes into the CPU and GPU cards.
pub(super) struct SensorReport {
    at: Instant,
    readings: Readings,
    rows: Vec<SensorRow>,
}

type SensorWorker = Worker<(String, bool), SensorReport>;

struct Machine {
    cpu: String,
    model: String,
    board: String,
    bios: String,
    ram: String,
    cores: String,
}

fn cpu_label(brand: &str) -> String {
    let brand = brand
        .replace("(R)", "")
        .replace("(TM)", "")
        .replace("(tm)", "");
    let brand = brand.trim();
    if brand.is_empty() {
        std::env::consts::ARCH.to_owned()
    } else {
        brand.to_owned()
    }
}

fn core_label(cores: Option<usize>, logical: usize) -> String {
    let core = crate::tr(" 核", "C");
    let thread = crate::tr(" 线程", "T");
    match (cores.filter(|&n| n > 0), logical) {
        (Some(n), 0) => format!("{n}{core}"),
        (None, 0) => String::new(),
        (Some(n), _) => format!("{n}{core} · {logical}{thread}"),
        (None, _) => format!("{logical}{thread}"),
    }
}

pub(crate) fn gpu_index<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<usize> {
    select_gpu(names, &std::env::var("LITEPULSE_GPU").ok()?)
}

fn select_gpu<'a>(names: impl IntoIterator<Item = &'a str>, selector: &str) -> Option<usize> {
    let key = selector.trim().to_lowercase();
    if key.is_empty() {
        return None;
    }
    let mut names = names.into_iter();
    if let Ok(index) = key.parse::<usize>() {
        return (index < names.count()).then_some(index);
    }
    names.position(|name| name.to_lowercase().contains(&key))
}

fn board_name(maker: &str, model: &str) -> String {
    if model
        .to_ascii_lowercase()
        .starts_with(&maker.to_ascii_lowercase())
    {
        model.to_owned()
    } else {
        format!("{maker} {model}").trim().to_owned()
    }
}
pub fn percent(n: f32) -> String {
    if !n.is_finite() || n < 0. {
        "—".into()
    } else {
        format!("{:.0}%", n.min(100.))
    }
}
pub fn rate(value: Option<f64>) -> String {
    let Some(n) = value else { return "—".into() };
    if n >= 1073741824. {
        format!("{:.1} GB/s", n / 1073741824.)
    } else if n >= 1048576. {
        format!("{:.1} MB/s", n / 1048576.)
    } else if n > 0. && n < 1024. {
        format!("{n:.0} B/s")
    } else {
        format!("{:.0} KB/s", n / 1024.)
    }
}
pub struct Row {
    pub name: String,
    pub pid: u32,
    pub cpu: f32,
    pub mb: f32,
}
#[derive(Default)]
pub struct Tasks {
    pub rows: Vec<Row>,
    #[cfg(windows)]
    processes: Option<Worker<(), Option<platform::ProcessSnapshot>>>,
    #[cfg(unix)]
    processes: Option<Worker<(), Vec<Row>>>,
    pub front: String,
}
impl Tasks {
    pub fn order(&mut self, mem: bool) {
        self.rows.sort_unstable_by(|a, b| {
            let cmp = b.mb.total_cmp(&a.mb);
            if mem {
                cmp
            } else {
                b.cpu.total_cmp(&a.cpu).then(cmp)
            }
        })
    }
}
#[derive(Debug)]
pub struct Drive {
    pub mount: String,
    pub name: String,
    pub temperature: Option<f32>,
    pub used: u64,
    pub total: u64,
}

#[derive(Default)]
struct ByteRates<K> {
    last: HashMap<K, (u64, u64)>,
    time: Option<Instant>,
}
impl<K: Eq + std::hash::Hash> ByteRates<K> {
    fn totals(&self) -> [u64; 2] {
        self.last.values().fold([0u64; 2], |[down, up], &(r, t)| {
            [down.saturating_add(r), up.saturating_add(t)]
        })
    }

    fn update(
        &mut self,
        now: Instant,
        active: impl Iterator<Item = (K, (u64, u64))>,
    ) -> [Option<f64>; 2] {
        let current: HashMap<_, _> = active.collect();
        let previous = std::mem::replace(&mut self.last, current);
        let Some(start) = self.time.replace(now) else {
            return [None; 2];
        };
        let elapsed = now.duration_since(start).as_secs_f64().max(0.01);
        let mut bytes = [0.; 2];
        for (key, &(down, up)) in &self.last {
            if let Some(&(r, t)) = previous.get(key) {
                bytes[0] += down.saturating_sub(r) as f64;
                bytes[1] += up.saturating_sub(t) as f64;
            }
        }
        bytes.map(|n| Some(n / elapsed))
    }
}

#[derive(Default, Debug)]
pub struct Sample {
    pub(crate) activity: Option<crate::smart::Activity>,
    pub cpu: Option<f32>,
    pub mhz: Option<f32>,
    pub fps: Option<f32>,
    pub frame_ms: Option<f32>,
    #[cfg(windows)]
    pub frame_status: &'static str,
    #[cfg(windows)]
    pub frame_pid: Option<u32>,
    pub refresh_hz: Option<u32>,
    pub gb: f32,
    pub total: f32,
    pub net: [Option<f64>; 2],
    pub net_total: [u64; 2],
    pub network: String,
    pub disk: [Option<f64>; 2],
    pub drives: Vec<Drive>,
    pub gpu: String,
    pub gpu_load: Option<f32>,
    pub gpu_mhz: Option<f32>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    pub shared: bool,
    pub sensors: Readings,
}

impl Readings {
    fn supplement(&mut self, extra: Readings) {
        self.cpu_temp = self.cpu_temp.or(extra.cpu_temp);
        self.gpu_temp = self.gpu_temp.or(extra.gpu_temp);
        self.cpu_fan = self.cpu_fan.or(extra.cpu_fan);
        self.gpu_fan = self.gpu_fan.or(extra.gpu_fan);
        self.system_temp = self.system_temp.or(extra.system_temp);
        self.system_fan = self.system_fan.or(extra.system_fan);
        self.cpu_power = self.cpu_power.or(extra.cpu_power);
        self.gpu_power = self.gpu_power.or(extra.gpu_power);
    }
}

// Bound the request queue so a slow provider never queues up a burst of old
// measurements. Optional WMI calls run separately from the strip's counters.
struct Worker<Q, R> {
    requests: SyncSender<Q>,
    results: Receiver<R>,
}

impl<Q: Send + 'static, R: Send + 'static> Worker<Q, R> {
    fn new<S: 'static>(
        init: impl FnOnce() -> S + Send + 'static,
        sample: fn(&mut S, Q) -> R,
    ) -> Self {
        let (requests, jobs) = mpsc::sync_channel(1);
        let (output, results) = mpsc::channel();
        thread::spawn(move || {
            let mut state = init();
            for job in jobs {
                if output.send(sample(&mut state, job)).is_err() {
                    break;
                }
            }
        });
        Self { requests, results }
    }
}

// Keep raw rates so an old peak leaving the window rescales both traces.
// The two channels share a single scale to preserve their relative heights.
fn rate_history(raw: &mut [[f32; 32]; 2], rates: [Option<f64>; 2]) -> [[f32; 32]; 2] {
    for (series, rate) in raw.iter_mut().zip(rates) {
        series.rotate_left(1);
        series[31] = rate.unwrap_or(0.).max(0.) as f32;
    }
    let peak = raw.iter().flatten().copied().fold(0., f32::max);
    if peak > 0. {
        raw.map(|series| series.map(|n| n / peak * 100.))
    } else {
        [[0.; 32]; 2]
    }
}

pub enum StatsUpdate {
    Idle,
    Inventory,
    Sample,
}

pub struct Stats {
    pub hist: [[f32; 32]; 3],
    pub net_hist: [[f32; 32]; 2],
    pub disk_hist: [[f32; 32]; 2],
    net_rates: [[f32; 32]; 2],
    disk_rates: [[f32; 32]; 2],
    pub val: [f32; 3],
    pub data: Sample,
    pub cpu: String,
    pub model: String,
    pub board: String,
    pub bios: String,
    pub ram: String,
    pub cores: String,
    worker: Worker<(bool, bool, bool), Sample>,
    sensors: Option<SensorWorker>,
    extra: Option<SensorReport>,
    inventory: bool,
    next: Instant,
    details: bool,
    sensors_needed: bool,
}
impl Stats {
    pub fn new() -> Self {
        let Machine {
            cpu,
            model,
            board,
            bios,
            ram,
            cores,
        } = platform::machine();
        Self {
            hist: [[0.; 32]; 3],
            net_hist: [[0.; 32]; 2],
            disk_hist: [[0.; 32]; 2],
            net_rates: [[0.; 32]; 2],
            disk_rates: [[0.; 32]; 2],
            val: [-1.; 3],
            data: Sample::default(),
            cpu,
            model,
            board,
            bios,
            ram,
            cores,
            worker: Worker::new(Sampler::new, |sampler, (details, sensors, smart)| {
                let mut data = sampler.sample((details, sensors));
                data.activity = smart.then(crate::smart::Activity::read);
                data
            }),
            sensors: None,
            extra: None,
            inventory: false,
            next: Instant::now(),
            details: false,
            sensors_needed: false,
        }
    }
    pub fn sensor_rows(&self) -> &[SensorRow] {
        self.extra
            .as_ref()
            .filter(|s| s.at.elapsed() < Duration::from_secs(3))
            .map_or(&[], |s| &s.rows)
    }

    pub fn poll(
        &mut self,
        details: bool,
        sensors_needed: bool,
        inventory: bool,
        smart: bool,
    ) -> StatsUpdate {
        let now = Instant::now();
        let sensors_needed = details || sensors_needed;
        if now >= self.next
            || (details && !self.details)
            || (sensors_needed && !self.sensors_needed)
            || (inventory && !self.inventory)
        {
            let _ = self
                .worker
                .requests
                .try_send((details, sensors_needed, smart));
            if (cfg!(windows) && sensors_needed) || inventory {
                let sensors = self.sensors.get_or_insert_with(platform::sensor_worker);
                let _ = sensors
                    .requests
                    .try_send((self.data.gpu.clone(), inventory));
            }
            self.next = now + Duration::from_secs(1);
        }
        self.details = details;
        self.sensors_needed = sensors_needed;
        self.inventory = inventory;
        let extra = self
            .sensors
            .as_ref()
            .and_then(|worker| worker.results.try_iter().last());
        let inventory_ready = extra.is_some();
        if let Some(extra) = extra {
            self.extra = Some(extra);
        }
        let Some(mut data) = self.worker.results.try_iter().last() else {
            // Sensor inventory can finish after the regular counters. Show it
            // immediately without shifting the history a second time.
            return if inventory_ready {
                StatsUpdate::Inventory
            } else {
                StatsUpdate::Idle
            };
        };
        // Some desktops focus the settings popup. Keep the previous app
        // available for rule editing until another application gets focus.
        if !smart {
            data.activity = None;
        } else if let Some(activity) = &mut data.activity
            && activity.own_window
            && let Some(previous) = self.data.activity.take()
        {
            activity.app = previous.app;
        }
        if sensors_needed
            && let Some(extra) = &self.extra
            && extra.at.elapsed() < Duration::from_secs(3)
        {
            data.sensors.supplement(extra.readings);
        }
        self.val = [
            data.cpu.unwrap_or(-1.),
            if data.total > 0. {
                100. * data.gb / data.total
            } else {
                -1.
            },
            data.gpu_load.unwrap_or(-1.),
        ];
        if self.data.total == 0. {
            self.hist[1].fill(self.val[1].max(0.));
        }
        self.net_hist = rate_history(&mut self.net_rates, data.net);
        self.disk_hist = rate_history(&mut self.disk_rates, data.disk);
        self.data = data;
        for (i, h) in self.hist.iter_mut().enumerate() {
            h.rotate_left(1);
            h[31] = self.val[i].max(0.);
        }
        StatsUpdate::Sample
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_selection_uses_valid_indices_or_names_only() {
        let cards = ["Intel Arc", "AMD Radeon", "NVIDIA GeForce"];
        assert_eq!(select_gpu(cards, " 0 "), Some(0));
        assert_eq!(select_gpu(cards, "raDEon"), Some(1));
        assert_eq!(select_gpu(cards, "nvidia"), Some(2));
        for key in ["", "  ", "3", "unavailable"] {
            assert_eq!(select_gpu(cards, key), None);
        }
    }

    #[test]
    fn cpu_names_and_topology_do_not_assume_smt_or_vendor() {
        assert_eq!(cpu_label(" AMD Ryzen(TM) 9 "), "AMD Ryzen 9");
        assert_eq!(cpu_label("Apple M4"), "Apple M4");
        assert_eq!(cpu_label(""), std::env::consts::ARCH);
        assert_eq!(
            core_label(Some(24), 32),
            crate::tr("24 核 · 32 线程", "24C · 32T")
        );
        assert_eq!(core_label(None, 128), crate::tr("128 线程", "128T"));
    }

    #[test]
    fn board_name_avoids_repeating_the_vendor() {
        assert_eq!(board_name("OEM", "oem X100"), "oem X100");
        assert_eq!(board_name("OEM", "X100"), "OEM X100");
        assert_eq!(board_name("", "X100"), "X100");
        assert_eq!(board_name("OEM", ""), "OEM");
    }

    #[test]
    fn rate_history_preserves_channel_ratios_and_expires_peaks() {
        let mut raw = [[0.; 32]; 2];
        assert_eq!(rate_history(&mut raw, [None, Some(0.)]), [[0.; 32]; 2]);
        let first = rate_history(&mut raw, [Some(800.), Some(200.)]);
        assert_eq!([first[0][31], first[1][31]], [100., 25.]);
        for _ in 0..31 {
            let graph = rate_history(&mut raw, [Some(100.), Some(400.)]);
            assert_eq!([graph[0][31], graph[1][31]], [12.5, 50.]);
        }
        let graph = rate_history(&mut raw, [None, None]);
        assert_eq!([graph[0][30], graph[1][30]], [25., 100.]);
        assert_eq!([graph[0][31], graph[1][31]], [0., 0.]);
    }

    #[test]
    fn byte_totals_only_include_current_adapters() {
        let mut net = ByteRates::default();
        net.update(
            Instant::now(),
            [(1, (200, 100)), (2, (500, 800))].into_iter(),
        );
        assert_eq!(net.totals(), [700, 900]);
        net.update(Instant::now(), [(2, (510, 850))].into_iter());
        assert_eq!(net.totals(), [510, 850]);
    }

    #[test]
    fn network_rates_ignore_new_removed_and_reset_interfaces() {
        let now = Instant::now();
        let mut net = ByteRates::default();
        let mut read = |sec, entries: &[(u64, (u64, u64))]| {
            net.update(now + Duration::from_secs(sec), entries.iter().copied())
        };
        assert_eq!(read(0, &[(1, (200, 200))]), [None, None]);
        assert_eq!(
            read(2, &[(1, (500, 600)), (2, (8000, 9000))]),
            [Some(150.), Some(200.)]
        );
        assert_eq!(read(3, &[(2, (0, 0))]), [Some(0.), Some(0.)]);
        assert_eq!(read(4, &[(1, (900, 1900))]), [Some(0.), Some(0.)]);
    }

    #[test]
    fn fallback_keeps_valid_zero_and_independent_sensors() {
        let mut values = Readings {
            gpu_fan: Some(0.),
            cpu_power: Some(35.),
            ..Default::default()
        };
        values.supplement(Readings {
            gpu_fan: Some(1400.),
            cpu_power: Some(27.),
            cpu_temp: Some(60.),
            ..Default::default()
        });
        assert_eq!(values.gpu_fan, Some(0.));
        assert_eq!(values.cpu_power, Some(35.));
        assert_eq!(values.cpu_temp, Some(60.));
    }

    #[test]
    #[ignore = "requires live system performance counters"]
    fn live_sample() {
        let mut sampler = Sampler::new();
        let _ = sampler.sample((true, true));
        thread::sleep(Duration::from_secs(1));
        let s = sampler.sample((true, true));
        #[cfg(windows)]
        let s = {
            let mut combined = s;
            combined
                .sensors
                .supplement(platform::sample_additional(&combined.gpu));
            combined
        };
        println!("{s:#?}");
        assert!(s.total > 0. && s.cpu.is_some());
        #[cfg(windows)]
        assert!(s.mhz.is_some_and(|mhz| mhz > 0.));
        #[cfg(unix)]
        assert!(s.mhz.is_none_or(|mhz| mhz > 0.));
    }
}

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
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender, SyncSender},
    },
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
    // Keep derived laptop readings separate from actual board headers.
    pub dual_fan_mean: Option<f32>,
    pub board_near: Option<f32>,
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

const SENSOR_TTL: Duration = Duration::from_secs(3);

#[cfg_attr(test, derive(Default))]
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
    #[cfg(windows)]
    pub gpu_voltage: Option<f32>,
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
        self.dual_fan_mean = self.dual_fan_mean.or(extra.dual_fan_mean);
        self.board_near = self.board_near.or(extra.board_near);
        self.cpu_power = self.cpu_power.or(extra.cpu_power);
        self.gpu_power = self.gpu_power.or(extra.gpu_power);
    }
}

// One replaceable request per provider. The channel only wakes the worker;
// a slow provider always picks up the latest requested mode, not the first.
type Pending<Q, R> = Arc<Mutex<Option<(Q, Sender<R>)>>>;

struct Worker<Q, R> {
    pending: Pending<Q, R>,
    wake: SyncSender<()>,
    output: Sender<R>,
    results: Receiver<R>,
}

impl<Q: Send + 'static, R: Send + 'static> Worker<Q, R> {
    fn channels() -> (Self, Receiver<()>) {
        let (wake, jobs) = mpsc::sync_channel(1);
        let (output, results) = mpsc::channel();
        let worker = Self {
            pending: Arc::new(Mutex::new(None)),
            wake,
            output,
            results,
        };
        (worker, jobs)
    }

    fn new<S: 'static>(
        init: impl FnOnce() -> S + Send + 'static,
        sample: fn(&mut S, Q) -> R,
    ) -> Self {
        let (worker, jobs) = Self::channels();
        let pending = Arc::downgrade(&worker.pending);
        thread::spawn(move || {
            if pending.strong_count() == 0 {
                return;
            }
            let mut state = init();
            for () in jobs {
                // The owner may have closed while init() or a previous read ran.
                // Release the slot before entering any slow platform API.
                let request = pending
                    .upgrade()
                    .and_then(|slot| slot.lock().unwrap().take());
                if let Some((job, reply)) = request {
                    let _ = reply.send(sample(&mut state, job));
                }
            }
        });
        worker
    }

    fn request(&self, job: Q) {
        *self.pending.lock().unwrap() = Some((job, self.output.clone()));
        let _ = self.wake.try_send(());
    }

    fn invalidate(&mut self) {
        self.pending.lock().unwrap().take();
        // Even a result already in flight belongs to the old view.
        (self.output, self.results) = mpsc::channel();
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

#[derive(Debug, PartialEq, Eq)]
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
    activity_enabled: bool,
}
impl Stats {
    pub fn new() -> Self {
        Self::with_sampler(
            platform::machine(),
            Worker::new(Sampler::new, |sampler, (details, sensors, smart)| {
                let mut data = sampler.sample((details, sensors));
                data.activity = smart.then(crate::smart::Activity::read);
                data
            }),
        )
    }

    fn with_sampler(machine: Machine, worker: Worker<(bool, bool, bool), Sample>) -> Self {
        let Machine {
            cpu,
            model,
            board,
            bios,
            ram,
            cores,
        } = machine;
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
            worker,
            sensors: None,
            extra: None,
            inventory: false,
            next: Instant::now(),
            details: false,
            sensors_needed: false,
            activity_enabled: false,
        }
    }
    pub fn sensor_rows(&self) -> &[SensorRow] {
        self.extra
            .as_ref()
            .filter(|s| s.at.elapsed() < SENSOR_TTL)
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
        let mode_changed = details != self.details
            || sensors_needed != self.sensors_needed
            || smart != self.activity_enabled;
        let inventory_mode_changed = inventory != self.inventory;
        let needs_extra = (cfg!(windows) && sensors_needed) || inventory;
        if mode_changed {
            self.worker.invalidate();
        }
        if !needs_extra {
            // Drop the optional provider when neither the strip nor the pane needs it.
            self.sensors = None;
            self.extra = None;
        } else if inventory_mode_changed {
            if let Some(worker) = &mut self.sensors {
                worker.invalidate();
            }
            self.extra = None;
        }
        if now >= self.next || mode_changed || inventory_mode_changed {
            self.worker.request((details, sensors_needed, smart));
            if needs_extra {
                let sensors = self.sensors.get_or_insert_with(platform::sensor_worker);
                sensors.request((self.data.gpu.clone(), inventory));
            }
            self.next = now + Duration::from_secs(1);
        }
        self.details = details;
        self.sensors_needed = sensors_needed;
        self.inventory = inventory;
        self.activity_enabled = smart;
        if !smart {
            self.data.activity = None;
        }
        // Inventory reports can arrive or expire between two main samples.
        // Repaint the visible list without appending a duplicate history entry.
        let mut rows_changed = false;
        if let Some(extra) = self
            .sensors
            .as_ref()
            .and_then(|worker| worker.results.try_iter().last())
        {
            self.extra = Some(extra);
            rows_changed = true;
        }
        if self
            .extra
            .as_ref()
            .is_some_and(|s| s.at.elapsed() >= SENSOR_TTL)
        {
            self.extra = None;
            rows_changed = true;
        }
        let Some(mut data) = self.worker.results.try_iter().last() else {
            return if inventory && rows_changed {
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
        if sensors_needed {
            let extra = self.extra.as_ref().map(|r| r.readings).unwrap_or_default();
            #[cfg(all(windows, target_arch = "x86_64"))]
            fans::merge(&mut data.sensors, extra);
            #[cfg(not(all(windows, target_arch = "x86_64")))]
            data.sensors.supplement(extra);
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
    fn dropping_during_initialization_cancels_the_waiting_scan() {
        let (started, ready) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let (ran, scans) = mpsc::channel();
        let worker = Worker::new(
            move || {
                started.send(()).unwrap();
                wait.recv().unwrap();
                ran
            },
            |ran, ()| ran.send(()).unwrap(),
        );
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        worker.request(());
        drop(worker);
        release.send(()).unwrap();
        assert_eq!(
            scans.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_slow_provider_runs_only_the_latest_pending_mode() {
        let (started, ready) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let worker = Worker::new(
            move || {
                started.send(()).unwrap();
                wait.recv().unwrap();
            },
            |_, mode| mode,
        );
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        worker.request((true, true));
        worker.request((false, true));
        worker.request((false, false));
        release.send(()).unwrap();
        assert_eq!(
            worker.results.recv_timeout(Duration::from_secs(5)).unwrap(),
            (false, false)
        );
    }

    #[test]
    fn invalidating_an_in_flight_read_keeps_the_worker_available() {
        let (started, ready) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let mut worker = Worker::new(
            move || (started, wait),
            |(started, wait), id| {
                if id == 1 {
                    started.send(()).unwrap();
                    wait.recv().unwrap();
                }
                id
            },
        );
        worker.request(1);
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        worker.request(2);
        worker.invalidate();
        worker.request(3);
        release.send(()).unwrap();
        assert_eq!(
            worker.results.recv_timeout(Duration::from_secs(5)).unwrap(),
            3
        );
    }

    #[test]
    fn toggling_smart_mode_replaces_pending_reads_and_discards_stale_activity() {
        let (worker, _jobs) = Worker::channels();
        let mut stats = Stats::with_sampler(Machine::default(), worker);
        let poll = |s: &mut Stats, smart| s.poll(false, false, false, smart);
        let sample = |app: &str, own_window| Sample {
            activity: Some(crate::smart::Activity {
                app: app.into(),
                own_window,
                ..Default::default()
            }),
            ..Default::default()
        };

        assert_eq!(poll(&mut stats, false), StatsUpdate::Idle);
        let manual = stats.worker.output.clone();
        assert_eq!(poll(&mut stats, true), StatsUpdate::Idle);
        assert!(manual.send(Sample::default()).is_err());
        let (mode, active) = stats.worker.pending.lock().unwrap().take().unwrap();
        assert_eq!(mode, (false, false, true));
        active.send(sample("editor", false)).unwrap();
        assert_eq!(poll(&mut stats, true), StatsUpdate::Sample);

        // The settings window must preserve the active app for rule editing.
        active.send(sample("LitePulse", true)).unwrap();
        assert_eq!(poll(&mut stats, true), StatsUpdate::Sample);
        assert_eq!(stats.data.activity.as_ref().unwrap().app, "editor");

        active.send(sample("stale", false)).unwrap();
        assert_eq!(poll(&mut stats, false), StatsUpdate::Idle);
        assert!(stats.data.activity.is_none());
        assert!(active.send(sample("late", false)).is_err());
        let (mode, _) = stats.worker.pending.lock().unwrap().take().unwrap();
        assert_eq!(mode, (false, false, false));
        assert_eq!(poll(&mut stats, true), StatsUpdate::Idle);
        assert!(stats.data.activity.is_none());
    }

    #[test]
    fn closing_inventory_drops_optional_work_and_keeps_the_strip_updating() {
        let (worker, _main_jobs) = Worker::channels();
        let (optional, _extra_jobs) = Worker::channels();
        let mut stats = Stats::with_sampler(Machine::default(), worker);
        stats.sensors = Some(optional);
        let report = || SensorReport {
            at: Instant::now(),
            readings: Readings::default(),
            rows: vec![SensorRow {
                device: "fixture".into(),
                label: "test".into(),
                value: "1".into(),
                #[cfg(windows)]
                fan_id: None,
            }],
        };
        assert_eq!(stats.poll(true, false, true, false), StatsUpdate::Idle);
        let old_main = stats.worker.output.clone();
        let old_extra = stats.sensors.as_ref().unwrap().output.clone();
        old_extra.send(report()).unwrap();
        assert_eq!(stats.poll(true, false, true, false), StatsUpdate::Inventory);
        assert_eq!(stats.sensor_rows().len(), 1);
        assert_eq!(stats.poll(true, false, true, false), StatsUpdate::Idle);
        stats.extra.as_mut().unwrap().at = Instant::now() - SENSOR_TTL;
        assert_eq!(stats.poll(true, false, true, false), StatsUpdate::Inventory);
        assert_eq!(stats.poll(true, false, true, false), StatsUpdate::Idle);
        assert!(stats.sensor_rows().is_empty());
        assert_eq!(stats.val, [-1.; 3]);
        old_extra.send(report()).unwrap();
        assert_eq!(stats.poll(true, false, true, false), StatsUpdate::Inventory);
        stats.next = Instant::now() + Duration::from_secs(60);
        assert_eq!(stats.poll(false, false, false, false), StatsUpdate::Idle);
        assert!(stats.sensors.is_none());
        assert!(stats.sensor_rows().is_empty());
        assert!(old_extra.send(report()).is_err());
        assert!(old_main.send(Sample::default()).is_err());
        let (mode, reply) = stats.worker.pending.lock().unwrap().take().unwrap();
        assert_eq!(mode, (false, false, false));
        reply
            .send(Sample {
                cpu: Some(42.),
                ..Sample::default()
            })
            .unwrap();
        assert_eq!(stats.poll(false, false, false, false), StatsUpdate::Sample);
        assert_eq!(stats.val[0], 42.);
        assert!(stats.worker.pending.lock().unwrap().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn switching_to_overview_replaces_only_the_pending_inventory_read() {
        let (worker, _main_jobs) = Worker::channels();
        let (optional, _extra_jobs) = Worker::channels();
        let mut stats = Stats::with_sampler(Machine::default(), worker);
        stats.sensors = Some(optional);
        stats.poll(true, true, true, false);
        let old = stats.sensors.as_ref().unwrap().output.clone();
        stats.poll(true, true, false, false);
        assert!(
            old.send(SensorReport {
                at: Instant::now(),
                readings: Readings::default(),
                rows: vec![],
            })
            .is_err()
        );
        let supplemental = stats.sensors.as_ref().unwrap();
        let ((_, inventory), _) = supplemental.pending.lock().unwrap().take().unwrap();
        assert!(!inventory);
    }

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

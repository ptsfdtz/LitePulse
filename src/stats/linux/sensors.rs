//! hwmon reports millidegrees Celsius, microjoules, microwatts and RPM.
use super::{Path, PathBuf, Sample, number, paths, text};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

fn input_channel(file: &Path) -> Option<&str> {
    file.file_name()?.to_str()?.strip_suffix("_input")
}

// Only walk the full hwmon tree while the sensor list is open. Keep anonymous
// channels under their original controller and never infer a CPU/GPU assignment.
pub(super) fn inventory(root: &Path) -> Vec<crate::stats::SensorRow> {
    let mut rows = Vec::new();
    for dir in paths(root) {
        if text(dir.join("device/power/runtime_status")) == "suspended" {
            continue;
        }
        let chip = text(dir.join("name"));
        let id = dir.file_name().unwrap_or_default().to_string_lossy();
        let device = format!("{chip} ({id})");
        for file in paths(&dir) {
            let Some(channel) = input_channel(&file) else {
                continue;
            };
            let kind = channel.trim_end_matches(|c: char| c.is_ascii_digit());
            if kind == channel {
                continue;
            }
            let Ok(n) = text(&file).parse::<i64>() else {
                continue;
            };
            let value = match kind {
                "temp" if (-50_000..=150_000).contains(&n) => format!("{:.1} °C", n as f64 / 1000.),
                "fan" if (0..65535).contains(&n) => format!("{n} RPM"),
                "power" => format!("{:.2} W", n as f64 / 1e6),
                "in" => format!("{:.3} V", n as f64 / 1000.),
                "curr" => format!("{:.3} A", n as f64 / 1000.),
                "freq" => format!("{:.1} MHz", n as f64 / 1e6),
                "humidity" => format!("{:.1} %", n as f64 / 1000.),
                "energy" => format!("{:.2} J", n as f64 / 1e6),
                _ => continue,
            };
            let label = text(dir.join(format!("{channel}_label")));
            rows.push(crate::stats::SensorRow {
                device: device.clone(),
                label: if label.is_empty() {
                    channel.into()
                } else {
                    label
                },
                value,
            });
        }
    }
    rows.sort_by(|a, b| (&a.device, &a.label).cmp(&(&b.device, &b.label)));
    rows
}

fn maximum(files: &[PathBuf], limit: u64) -> Option<f32> {
    files
        .iter()
        .filter_map(number)
        .filter(|&v| v < limit)
        .max()
        .map(|v| v as f32)
}

fn celsius(files: &[PathBuf]) -> Option<f32> {
    maximum(files, 150_001)
        .filter(|&v| v > 0.)
        .map(|v| v / 1000.)
}

// /proc/mounts can also report aliases, RAID or device-mapper volumes.
// Only a direct namespace or partition can be linked unambiguously here.
fn nvme_namespace(name: &str) -> Option<&str> {
    fn digits(s: &str) -> bool {
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
    }
    let name = name.strip_prefix("/dev/").unwrap_or(name);
    let disk = match name.split_once('p') {
        Some((disk, partition)) if digits(partition) => disk,
        _ => name,
    };
    let (device, namespace) = disk.strip_prefix("nvme")?.split_once('n')?;
    (digits(device) && digits(namespace)).then_some(disk)
}

fn nvme_temperature(class: &Path, namespace: &str) -> Option<f32> {
    // Follow the namespace's device link. Its number need not match that of
    // the controller. The NVMe hwmon driver reserves temp1 for Composite.
    // Class devices can expose hwmonN directly below the controller.
    let device = class.join("block").join(namespace).join("device");
    let mut matches = paths(&device)
        .chain(paths(device.join("hwmon")))
        .filter(|dir| {
            dir.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_prefix("hwmon"))
                .is_some_and(|id| id.parse::<u32>().is_ok())
                && text(dir.join("name")) == "nvme"
        });
    let sensor = matches.next()?;
    let label = text(sensor.join("temp1_label"));
    if matches.next().is_some() || !(label.is_empty() || label.eq_ignore_ascii_case("composite")) {
        return None;
    }
    celsius(&[sensor.join("temp1_input")])
}

pub(super) fn drive_temperatures(class: &Path, sample: &mut Sample) {
    let mut readings = BTreeMap::new();
    for drive in &mut sample.drives {
        if let Some(namespace) = nvme_namespace(&drive.name) {
            drive.temperature = *readings
                .entry(namespace)
                .or_insert_with(|| nvme_temperature(class, namespace));
        }
    }
}

#[derive(Default)]
struct Energy(Option<(Instant, u64)>);

impl Energy {
    fn watts(&mut self, now: Instant, microjoules: u64) -> Option<f32> {
        let (time, last) = self.0.replace((now, microjoules))?;
        let duration = now - time;
        // Ignore resets, wraps, and intervals while the panel was closed.
        if duration.is_zero() || duration > Duration::from_secs(3) {
            return None;
        }
        let watts = microjoules.checked_sub(last)? as f64 * 1e-6 / duration.as_secs_f64();
        (watts <= 5000.).then_some(watts as f32)
    }
}

#[derive(Default)]
pub(super) struct Board {
    package: Vec<PathBuf>,
    cores: Vec<PathBuf>,
    socket: Vec<PathBuf>,
    cpu_fans: Vec<PathBuf>,
    system_temp: Vec<PathBuf>,
    system_fans: Vec<PathBuf>,
    power: Vec<PathBuf>,
    rapl: BTreeMap<String, PathBuf>,
    energy: Energy,
}

fn cpu_chip(chip: &str) -> bool {
    matches!(
        chip,
        "coretemp"
            | "k10temp"
            | "k8temp"
            | "zenpower"
            | "cpu_thermal"
            | "cpu-thermal"
            | "x86_pkg_temp"
    )
}

impl Board {
    pub(super) fn new() -> Self {
        Self::discover(Path::new("/sys/class"))
    }

    fn discover(class: &Path) -> Self {
        let mut board = Self::default();
        for dir in paths(class.join("hwmon")) {
            let chip = text(dir.join("name"));
            if matches!(
                chip.as_str(),
                "nvme" | "drivetemp" | "amdgpu" | "radeon" | "nouveau" | "i915" | "xe"
            ) {
                continue;
            }
            let cpu = cpu_chip(&chip);
            for file in paths(&dir) {
                let Some(channel) = input_channel(&file) else {
                    continue;
                };
                let kind = channel.trim_end_matches(|c: char| c.is_ascii_digit());
                if !matches!(kind, "temp" | "fan" | "power") || kind == channel {
                    continue;
                }
                // Accept numbered headers (CPU_FAN2, Chassis Fan #1), while
                // excluding CPU Pump, VRM and SoC channels from CPU metrics.
                let label = text(dir.join(format!("{channel}_label")))
                    .to_ascii_lowercase()
                    .replace([' ', '_', '-', '#'], "");
                let label = label.trim_end_matches(|c: char| c.is_ascii_digit());
                match (kind, label) {
                    ("temp", "packageid" | "tdie") if cpu => board.package.push(file),
                    ("temp", "" | "core" | "tctl" | "tccd" | "tctl/tdie") if cpu => {
                        board.cores.push(file)
                    }
                    (
                        "temp",
                        "cpu" | "cputin" | "cpupackage" | "cputemperature" | "peci" | "peciagent",
                    ) => board.socket.push(file),
                    (
                        "temp",
                        "motherboard"
                        | "mainboard"
                        | "motherboardtemperature"
                        | "system"
                        | "systemtemperature"
                        | "systin",
                    ) => board.system_temp.push(file),
                    ("fan", "cpu" | "cpufan" | "cpufanspeed" | "cpuopt" | "cpuoptfan") => {
                        board.cpu_fans.push(file)
                    }
                    (
                        "fan",
                        "system" | "systemfan" | "sysfan" | "chassis" | "chassisfan" | "chafan"
                        | "casefan",
                    ) => board.system_fans.push(file),
                    ("power", "package" | "packageid") if cpu => board.power.push(file),
                    ("power", "cpu" | "cpupower" | "cpupackage" | "cpupackagepower") => {
                        board.power.push(file)
                    }
                    _ => {}
                }
            }
        }
        for dir in paths(class.join("thermal")) {
            if cpu_chip(&text(dir.join("type"))) {
                board.cores.push(dir.join("temp"));
            }
        }
        for dir in paths(class.join("powercap")) {
            // MSR and MMIO backends can report the same package.
            let name = text(dir.join("name"));
            if name.starts_with("package-") {
                board.rapl.insert(name, dir.join("energy_uj"));
            }
        }
        board
    }

    pub(super) fn sample(&mut self, s: &mut Sample) {
        s.sensors.cpu_temp = celsius(&self.package)
            .or_else(|| celsius(&self.cores))
            .or_else(|| celsius(&self.socket));
        s.sensors.cpu_fan = maximum(&self.cpu_fans, 65535);
        s.sensors.system_fan = maximum(&self.system_fans, 65535);
        s.sensors.system_temp = celsius(&self.system_temp);
        if !self.rapl.is_empty()
            && let Some(uj) = self
                .rapl
                .values()
                .try_fold(0u64, |sum, p| sum.checked_add(number(p)?))
        {
            s.sensors.cpu_power = self.energy.watts(Instant::now(), uj);
        }
        if s.sensors.cpu_power.is_none() {
            s.sensors.cpu_power = maximum(&self.power, 5_000_000_001).map(|v| v * 1e-6);
        }
    }
}

#[derive(Default)]
pub(super) struct Gpu {
    temperatures: Vec<PathBuf>,
    fans: Vec<PathBuf>,
    clocks: Vec<PathBuf>,
    power: Vec<PathBuf>,
    counters: Vec<PathBuf>,
    energy: Energy,
}

impl Gpu {
    pub(super) fn new(device: &Path) -> Self {
        let mut gpu = Self::default();
        for dir in paths(device.join("hwmon")) {
            for file in paths(&dir) {
                let Some(channel) = input_channel(&file) else {
                    continue;
                };
                if channel.starts_with("temp") {
                    let label = text(dir.join(format!("{channel}_label"))).to_ascii_lowercase();
                    if matches!(label.as_str(), "pkg" | "edge" | "gpu" | "core")
                        || (label.is_empty() && channel == "temp1")
                    {
                        gpu.temperatures.push(file);
                    }
                } else if channel.starts_with("fan") {
                    gpu.fans.push(file);
                } else if channel == "freq1" {
                    gpu.clocks.push(file);
                }
            }
            gpu.power
                .extend([dir.join("power1_average"), dir.join("power1_input")]);
            gpu.counters
                .extend([dir.join("energy1_input"), dir.join("energy2_input")]);
        }
        gpu
    }

    pub(super) fn sample(&mut self, s: &mut Sample) {
        s.gpu_mhz = s.gpu_mhz.or_else(|| {
            maximum(&self.clocks, 20_000_000_001)
                .filter(|&v| v > 0.)
                .map(|v| v / 1e6)
        });
        s.sensors.gpu_temp = s.sensors.gpu_temp.or_else(|| celsius(&self.temperatures));
        s.sensors.gpu_fan = s.sensors.gpu_fan.or_else(|| maximum(&self.fans, 65535));
        if s.sensors.gpu_power.is_none() {
            s.sensors.gpu_power = self
                .power
                .iter()
                .find_map(number)
                .filter(|&v| v <= 5_000_000_000)
                .map(|v| v as f32 * 1e-6)
                .or_else(|| {
                    self.energy
                        .watts(Instant::now(), self.counters.iter().find_map(number)?)
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::Drive;
    use std::fs;

    fn write_channels(path: &Path, values: &[(&str, &str)]) {
        fs::create_dir_all(path).unwrap();
        for (file, value) in values {
            fs::write(path.join(file), value).unwrap();
        }
    }

    #[test]
    fn hwmon_matches_cpu_and_gpu_channels_by_source_and_units() {
        let root = std::env::temp_dir().join(format!("litepulse-hwmon-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        for (dir, values) in [
            (
                "hwmon/hwmon0",
                &[
                    ("name", "k10temp"),
                    ("temp1_label", "Tctl"),
                    ("temp1_input", "75000"),
                    ("temp2_label", "Tdie"),
                    ("temp2_input", "60000"),
                ][..],
            ),
            (
                "hwmon/hwmon1",
                &[
                    ("name", "board"),
                    ("temp1_input", "91000"),
                    ("fan1_input", "2800"),
                    ("fan2_label", "CPU Fan"),
                    ("fan2_input", "1250"),
                ],
            ),
            (
                "card/hwmon/hwmon2",
                &[
                    ("name", "amdgpu"),
                    ("temp1_label", "edge"),
                    ("temp1_input", "54000"),
                    ("temp2_label", "junction"),
                    ("temp2_input", "78000"),
                    ("power1_average", "125500000"),
                    ("fan1_input", "0"),
                    ("freq1_input", "1550000000"),
                ],
            ),
        ] {
            write_channels(&root.join(dir), values);
        }
        let mut s = Sample::default();
        Board::discover(&root).sample(&mut s);
        Gpu::new(&root.join("card")).sample(&mut s);
        fs::remove_dir_all(root).unwrap();
        assert_eq!(s.sensors.cpu_temp, Some(60.));
        assert_eq!(s.sensors.cpu_fan, Some(1250.));
        assert_eq!(s.sensors.gpu_temp, Some(54.));
        assert_eq!(s.sensors.gpu_power, Some(125.5));
        assert_eq!(s.sensors.gpu_fan, Some(0.));
        assert_eq!(s.gpu_mhz, Some(1550.));
    }

    #[test]
    fn board_channels_exclude_vrm_pump_and_unlabelled_headers() {
        let root = std::env::temp_dir().join(format!("litepulse-board-{}", std::process::id()));
        let chip = root.join("hwmon/hwmon0");
        write_channels(
            &chip,
            &[
                ("name", "nct6798"),
                ("temp1_label", "SYSTIN"),
                ("temp1_input", "38500"),
                ("temp2_label", "CPUTIN"),
                ("temp2_input", "70000"),
                ("temp3_label", "CPU VRM"),
                ("temp3_input", "84000"),
                ("fan1_label", "CPU Pump"),
                ("fan1_input", "3600"),
                ("fan2_label", "CPU_FAN2"),
                ("fan2_input", "0"),
                ("fan3_label", "CHA_FAN #1"),
                ("fan3_input", "740"),
                ("fan4_input", "2500"),
                ("power1_label", "CPU VRM"),
                ("power1_input", "53000000"),
            ],
        );
        let core = root.join("hwmon/hwmon1");
        write_channels(
            &core,
            &[
                ("name", "coretemp"),
                ("temp1_label", "Package id 0"),
                ("temp1_input", "0"),
                ("temp2_label", "Core 1"),
                ("temp2_input", "41000"),
            ],
        );
        let mut board = Board::discover(&root);
        let mut s = Sample::default();
        board.sample(&mut s);
        assert_eq!(s.sensors.cpu_temp, Some(41.));
        assert_eq!(s.sensors.cpu_fan, Some(0.));
        assert_eq!(s.sensors.cpu_power, None);
        assert_eq!(s.sensors.system_temp, Some(38.5));
        assert_eq!(s.sensors.system_fan, Some(740.));
        fs::write(core.join("temp2_input"), "-1").unwrap();
        board.sample(&mut s);
        fs::remove_dir_all(root).unwrap();
        assert_eq!(s.sensors.cpu_temp, Some(70.));
    }

    #[test]
    fn nvme_temperatures_follow_namespaces_and_ignore_ambiguous_devices() {
        for name in [
            "/dev/mapper/nvme0n1",
            "nvme0n",
            "nvme0n1p",
            "nvme0n1p1x",
            "/dev/sda1",
        ] {
            assert_eq!(nvme_namespace(name), None);
        }
        let root = std::env::temp_dir().join(format!("litepulse-nvme-{}", std::process::id()));
        let first = root.join("block/nvme0n1/device");
        write_channels(
            &first.join("hwmon5"),
            &[
                ("name", "nvme"),
                ("temp1_label", "Composite"),
                ("temp1_input", "39850"),
                ("temp2_input", "69000"),
            ],
        );
        write_channels(
            &root.join("block/nvme12n2/device/hwmon/hwmon2"),
            &[("name", "nvme"), ("temp1_input", "45000")],
        );
        let mut sample = Sample::default();
        for name in ["/dev/nvme0n1p1", "/dev/nvme0n1p12", "nvme12n2", "/dev/dm-0"] {
            sample.drives.push(Drive {
                mount: String::new(),
                name: name.into(),
                temperature: None,
                used: 0,
                total: 1,
            });
        }
        drive_temperatures(&root, &mut sample);
        let values = sample
            .drives
            .iter()
            .map(|d| d.temperature)
            .collect::<Vec<_>>();
        assert_eq!(values, [Some(39.85), Some(39.85), Some(45.), None]);
        write_channels(
            &first.join("hwmon6"),
            &[("name", "nvme"), ("temp1_input", "50000")],
        );
        drive_temperatures(&root, &mut sample);
        fs::remove_dir_all(root).unwrap();
        assert_eq!(sample.drives[0].temperature, None);
    }

    #[test]
    fn rapl_converts_microjoules_and_ignores_reset_or_resume() {
        let mut meter = Energy::default();
        let now = Instant::now();
        assert_eq!(meter.watts(now, 1_000_000), None);
        assert_eq!(
            meter.watts(now + Duration::from_secs(2), 76_000_000),
            Some(37.5)
        );
        assert_eq!(meter.watts(now + Duration::from_secs(3), 20_000), None);
        assert_eq!(meter.watts(now + Duration::from_secs(9), 50_000_000), None);
    }
}

//! The Linux and macOS backends share sysinfo's native CPU, memory,
//! network and process APIs. Kernel/driver counters live in platform modules.
#[cfg(target_os = "linux")]
use super::linux::Hardware;
#[cfg(target_os = "macos")]
use super::macos::Hardware;
use super::{
    ByteRates, Drive, Machine, Row, Sample, Tasks, Worker, board_name, core_label, cpu_label,
};
use crate::tr;
use std::{path::Path, time::Instant};
use sysinfo::{
    DiskRefreshKind, Disks, Motherboard, Networks, ProcessRefreshKind, ProcessesToUpdate, Product,
    System,
};

pub(super) fn sensor_worker() -> super::SensorWorker {
    #[cfg(target_os = "macos")]
    let init = || sysinfo::Components::new().ok();
    #[cfg(target_os = "linux")]
    let init = || ();
    Worker::new(init, |_state, _| {
        #[cfg(target_os = "linux")]
        let rows = super::linux::sensor_rows();
        #[cfg(target_os = "macos")]
        let rows = {
            let mut rows = Vec::new();
            if let Some(components) = _state {
                components.refresh(true);
                for component in components.iter() {
                    if let Some(t) = component
                        .temperature()
                        .filter(|t| (-50.0..=150.0).contains(t))
                    {
                        rows.push(super::SensorRow {
                            device: "Mac".into(),
                            label: component.label().to_owned(),
                            value: format!("{t:.1} °C"),
                        });
                    }
                }
            }
            rows
        };
        super::SensorReport {
            at: Instant::now(),
            readings: Default::default(),
            rows,
        }
    })
}

pub(super) fn machine() -> Machine {
    let mut sys = System::new().ok();
    if let Some(s) = &mut sys {
        s.refresh_cpu_usage();
    }
    let cpus = sys.as_ref().map_or(&[][..], |s| s.cpus());
    let brand = cpus
        .iter()
        .map(|c| c.brand())
        .find(|s| !s.trim().is_empty())
        .unwrap_or("");
    let board = Motherboard::new()
        .ok()
        .map(|m| {
            board_name(
                &m.vendor_name().unwrap_or_default(),
                &m.name().unwrap_or_default(),
            )
        })
        .unwrap_or_default();
    let model = Product::name()
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| System::long_os_version().ok())
        .unwrap_or_default();
    #[cfg(target_os = "linux")]
    let bios = std::fs::read_to_string("/sys/class/dmi/id/bios_version").unwrap_or_default();
    #[cfg(target_os = "macos")]
    let bios = System::long_os_version().unwrap_or_default();
    Machine {
        cpu: cpu_label(brand),
        model,
        board,
        bios: bios.trim().to_owned(),
        ram: if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            tr("统一内存", "Unified memory").into()
        } else {
            String::new()
        },
        cores: core_label(System::physical_core_count().ok(), cpus.len()),
    }
}

impl Tasks {
    pub fn refresh(&mut self, _mem: bool) {
        let worker = self.processes.get_or_insert_with(|| {
            Worker::new(
                || {
                    let mut sys = System::new().ok();
                    if let Some(sys) = &mut sys {
                        sys.refresh_cpu_usage();
                    }
                    (sys, false)
                },
                |(sys, warmed_up), ()| {
                    let Some(sys) = sys else { return Vec::new() };
                    // Threads on Linux are already accounted for by their process.
                    sys.refresh_processes_specifics(
                        ProcessesToUpdate::All,
                        true,
                        ProcessRefreshKind::nothing()
                            .with_cpu()
                            .with_memory()
                            .without_tasks(),
                    );
                    let logical = sys.cpus().len().max(1) as f32;
                    let rows = sys
                        .processes()
                        .values()
                        .map(|p| Row {
                            pid: p.pid().as_u32(),
                            name: p.name().to_string_lossy().into_owned(),
                            cpu: if *warmed_up {
                                (p.cpu_usage() / logical).clamp(0., 100.)
                            } else {
                                -1.
                            },
                            mb: p.memory() as f32 / 1048576.,
                        })
                        .collect();
                    *warmed_up = true;
                    rows
                },
            )
        });
        let _ = worker.requests.try_send(());
    }

    pub fn poll(&mut self, mem: bool) -> bool {
        let Some(rows) = self
            .processes
            .as_ref()
            .and_then(|w| w.results.try_iter().last())
        else {
            return false;
        };
        self.rows = rows;
        self.order(mem);
        true
    }
}

pub(super) struct Sampler {
    sys: Option<System>,
    cpu_ready: bool,
    hardware: Hardware,
    interfaces: Option<Networks>,
    network: ByteRates<String>,
    drives: Option<Disks>,
    #[cfg(target_os = "linux")]
    io: ByteRates<String>,
}

impl Sampler {
    pub(super) fn new() -> Self {
        Self {
            sys: System::new().ok(),
            cpu_ready: false,
            interfaces: Networks::new().ok(),
            network: ByteRates::default(),
            drives: Disks::new().ok(),
            hardware: Hardware::new(),
            #[cfg(target_os = "linux")]
            io: ByteRates::default(),
        }
    }

    pub(super) fn sample(&mut self, (details, sensors): (bool, bool)) -> Sample {
        let mut s = Sample::default();
        if let Some(sys) = &mut self.sys {
            sys.refresh_cpu_all();
            sys.refresh_memory();
            if self.cpu_ready {
                let usage = sys.global_cpu_usage();
                s.cpu = usage.is_finite().then(|| usage.clamp(0., 100.));
            }
            self.cpu_ready = !sys.cpus().is_empty();
            let hz = sys.cpus().iter().map(|c| c.frequency()).filter(|&n| n > 0);
            let count = hz.clone().count();
            s.mhz = (count > 0).then(|| hz.sum::<u64>() as f32 / count as f32);
            s.gb = sys.used_memory() as f32 / 1073741824.;
            s.total = sys.total_memory() as f32 / 1073741824.;
        }
        if let Some(nets) = &mut self.interfaces {
            nets.refresh(true);
            let active = nets.iter().filter_map(|(name, net)| {
                let name = name.to_str()?;
                physical_network(name).then(|| {
                    (
                        name.to_owned(),
                        (net.total_received(), net.total_transmitted()),
                    )
                })
            });
            let rates = self.network.update(Instant::now(), active);
            if let Some((name, _)) = self
                .network
                .last
                .iter()
                .max_by_key(|(_, (rx, tx))| rx.saturating_add(*tx))
            {
                s.network = name.clone();
                s.net = rates;
                s.net_total = self.network.totals();
            }
        }
        if details && let Some(disks) = &mut self.drives {
            disks.refresh_specifics(true, DiskRefreshKind::nothing().with_storage());
            for disk in disks.iter() {
                let mount = disk.mount_point();
                let total = disk.total_space();
                if total == 0 || !show_mount(mount) {
                    continue;
                }
                s.drives.push(Drive {
                    mount: mount.to_string_lossy().into_owned(),
                    name: disk.name().to_string_lossy().into_owned(),
                    temperature: None,
                    used: total.saturating_sub(disk.available_space()),
                    total,
                });
            }
            s.drives.sort_by(|a, b| a.mount.cmp(&b.mount));
            s.drives.dedup_by(|a, b| a.mount == b.mount);
        }
        #[cfg(target_os = "linux")]
        if let Ok(raw) = std::fs::read_to_string("/proc/diskstats") {
            let devices = raw
                .lines()
                .filter_map(disk_bytes)
                .filter(|(name, _)| Path::new("/sys/block").join(name).join("device").exists());
            let rates = self.io.update(Instant::now(), devices);
            if !self.io.last.is_empty() {
                s.disk = rates;
            }
        }
        self.hardware.sample(&mut s, details || sensors);
        s
    }
}

#[cfg(target_os = "linux")]
fn physical_network(name: &str) -> bool {
    Path::new("/sys/class/net")
        .join(name)
        .join("device")
        .exists()
}

#[cfg(target_os = "macos")]
fn physical_network(name: &str) -> bool {
    ["en", "pdp_ip"].iter().any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|n| n.parse::<u32>().is_ok())
    })
}

#[cfg(target_os = "linux")]
fn show_mount(mount: &Path) -> bool {
    ![
        "/proc",
        "/sys",
        "/dev",
        "/snap",
        "/var/lib/docker",
        "/var/lib/containers",
    ]
    .iter()
    .any(|dir| mount.starts_with(dir))
}

#[cfg(target_os = "macos")]
fn show_mount(mount: &Path) -> bool {
    mount == Path::new("/") || mount.starts_with("/Volumes")
}

// Linux diskstats reports 512-byte sectors even on disks with 4 KiB blocks.
// Test /sys/block/<name>/device above to exclude partitions and virtual
// stacks (e.g. LVM/RAID) that would count the same transfers twice.
#[cfg(target_os = "linux")]
fn disk_bytes(line: &str) -> Option<(String, (u64, u64))> {
    let mut fields = line.split_whitespace();
    let name = fields.nth(2)?;
    let read = fields.nth(2)?.parse::<u64>().ok()?.checked_mul(512)?;
    let written = fields.nth(3)?.parse::<u64>().ok()?.checked_mul(512)?;
    Some((name.into(), (read, written)))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[test]
    fn diskstats_uses_sector_fields_and_skips_bad_data() {
        assert_eq!(
            disk_bytes("259 0 nvme0n1 4 2 10 9 8 2 30 4 0 5 7"),
            Some(("nvme0n1".into(), (5120, 15360)))
        );
        assert_eq!(disk_bytes("8 0 sda 10"), None);
        assert_eq!(disk_bytes("8 0 sda 1 0 -1 2 1 0 4"), None);
        assert!(show_mount(Path::new("/home")));
        assert!(!show_mount(Path::new("/snap/core/123")));
    }
}

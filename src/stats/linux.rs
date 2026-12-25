//! Linux hardware counters. All probes run on the sampler thread, without
//! launching vendor tools or requiring access to debugfs or raw devices.
mod drm;
mod sensors;

use super::{Sample, gpu_index, nvidia};
use nvml_wrapper::Nvml;
use std::{
    fs,
    path::{Path, PathBuf},
};

fn paths(dir: impl AsRef<Path>) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
}

fn text(file: impl AsRef<Path>) -> String {
    fs::read_to_string(file)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn number(file: impl AsRef<Path>) -> Option<u64> {
    text(file).parse().ok()
}

pub(super) fn sensor_rows() -> Vec<super::SensorRow> {
    sensors::inventory(Path::new("/sys/class/hwmon"))
}

fn pci_model(ids: &str, vendor: &str, device: &str) -> Option<String> {
    let mut lines = ids.lines();
    let prefix = format!("{vendor}  ");
    lines.find(|line| line.starts_with(&prefix))?;
    let prefix = format!("\t{device}  ");
    let model = lines
        .take_while(|line| line.starts_with(['\t', '#']) || line.is_empty())
        .find_map(|line| line.strip_prefix(&prefix))?;
    // pci.ids often gives a chip codename followed by a marketing name.
    Some(
        model
            .split_once('[')
            .map_or(model, |(_, n)| n.trim_end_matches(']'))
            .to_owned(),
    )
}

fn gpu_name(device: &Path, ids: &str) -> String {
    let vendor = text(device.join("vendor"));
    let vendor = vendor.trim_start_matches("0x");
    let brand = match vendor {
        "1002" => "AMD",
        "8086" => "Intel",
        "10de" => "NVIDIA",
        _ => vendor,
    };
    let id = text(device.join("device"));
    let id = id.trim_start_matches("0x");
    let product = text(device.join("product_name"));
    let model = if !product.is_empty() {
        product
    } else if !id.is_empty() {
        pci_model(ids, vendor, id).unwrap_or_else(|| format!("GPU {id}"))
    } else {
        fs::read_link(device.join("driver"))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default()
    };
    if model.starts_with(brand) {
        model
    } else {
        format!("{brand} {model}")
    }
}

struct Card {
    name: String,
    slot: String,
    device: PathBuf,
    card: PathBuf,
}

fn select_card() -> Option<Card> {
    let ids = [
        "/usr/share/hwdata/pci.ids",
        "/usr/share/misc/pci.ids",
        "/usr/share/pci.ids",
    ]
    .into_iter()
    .find_map(|file| fs::read_to_string(file).ok())
    .unwrap_or_default();
    let mut entries = paths("/sys/class/drm")
        .filter_map(|path| {
            let index = path
                .file_name()?
                .to_str()?
                .strip_prefix("card")?
                .parse::<u32>()
                .ok()?;
            Some((index, path))
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|(index, _)| *index);
    let mut cards = Vec::new();
    for (_, card) in entries {
        let Ok(device) = fs::canonicalize(card.join("device")) else {
            continue;
        };
        let slot = text(device.join("uevent"))
            .lines()
            .find_map(|line| line.strip_prefix("PCI_SLOT_NAME="))
            .unwrap_or_default()
            .to_owned();
        let name = gpu_name(&device, &ids);
        if !name.is_empty() && !matches!(name.as_str(), "simple-framebuffer" | "vkms" | "vgem") {
            cards.push(Card {
                name,
                slot,
                device,
                card,
            });
        }
    }
    // Proprietary NVIDIA drivers can expose NVML without a DRM card node.
    let mut extra: Vec<_> = paths("/proc/driver/nvidia/gpus").collect();
    extra.sort();
    for path in extra {
        let slot = path.file_name()?.to_string_lossy().into_owned();
        if !cards.iter().any(|card| card.slot == slot) {
            let device = Path::new("/sys/bus/pci/devices").join(&slot);
            let name = gpu_name(&device, &ids);
            cards.push(Card {
                name: if name.is_empty() {
                    format!("NVIDIA {slot}")
                } else {
                    name
                },
                slot,
                card: device.clone(),
                device,
            });
        }
    }
    let index = gpu_index(cards.iter().map(|c| c.name.as_str()))
        .or_else(|| {
            cards
                .iter()
                .position(|c| number(c.device.join("boot_vga")) == Some(1))
        })
        .unwrap_or(0);
    cards.into_iter().nth(index)
}

struct Gpu {
    card: Card,
    nvml: Option<Nvml>,
    drm: drm::Tracker,
    sensors: sensors::Gpu,
}

impl Gpu {
    fn new(mut card: Card) -> Self {
        let nvml = card
            .name
            .starts_with("NVIDIA")
            .then(Nvml::init)
            .and_then(Result::ok);
        if let Some(nvml) = &nvml
            && let Ok(device) = nvml.device_by_pci_bus_id(card.slot.as_str())
            && let Ok(name) = device.name()
        {
            card.name = name;
        }
        Self {
            sensors: sensors::Gpu::new(&card.device),
            drm: drm::Tracker::default(),
            card,
            nvml,
        }
    }

    fn sample(&mut self, s: &mut Sample, details: bool) {
        let Card {
            name,
            device,
            slot,
            card,
        } = &self.card;
        s.gpu.clone_from(name);
        s.shared = name.starts_with("Intel") && slot == "0000:00:02.0";
        if text(device.join("power/runtime_status")) == "suspended" {
            // Reading clocks or querying clients can wake a sleeping dGPU.
            self.drm = drm::Tracker::default();
            s.gpu_load = Some(0.);
            return;
        }
        if let Some(nvml) = &self.nvml
            && let Ok(gpu) = nvml.device_by_pci_bus_id(slot.as_str())
        {
            let metrics = nvidia::read(&gpu, details);
            s.gpu_load = metrics.load;
            s.gpu_mhz = metrics.mhz;
            s.vram_used = metrics.used;
            s.vram_total = metrics.total;
            s.sensors.gpu_temp = metrics.temperature;
            s.sensors.gpu_fan = metrics.fan;
            s.sensors.gpu_power = metrics.power;
        }
        if s.gpu_load.is_none() {
            s.gpu_load = number(device.join("gpu_busy_percent"))
                .filter(|&v| v <= 100)
                .map(|v| v as f32);
        }
        if s.gpu_load.is_none() && !slot.is_empty() && self.nvml.is_none() {
            s.gpu_load = self.drm.sample(device, slot);
        }
        if !details {
            return;
        }
        s.vram_used = s
            .vram_used
            .or_else(|| number(device.join("mem_info_vram_used")));
        s.vram_total = s
            .vram_total
            .or_else(|| number(device.join("mem_info_vram_total")).filter(|&v| v > 0));
        self.sensors.sample(s);
        if s.gpu_mhz.is_none() {
            s.gpu_mhz = [
                card.join("gt_act_freq_mhz"),
                card.join("gt/gt0/rps_act_freq_mhz"),
                device.join("tile0/gt0/freq0/act_freq"),
            ]
            .into_iter()
            .find_map(number)
            .filter(|&v| v > 0 && v <= 20_000)
            .map(|v| v as f32);
        }
    }
}

pub(super) struct Hardware {
    gpu: Option<Gpu>,
    board: sensors::Board,
}

impl Hardware {
    pub(super) fn new() -> Self {
        Self {
            gpu: select_card().map(Gpu::new),
            board: sensors::Board::new(),
        }
    }

    pub(super) fn sample(&mut self, sample: &mut Sample, details: bool) {
        if let Some(gpu) = &mut self.gpu {
            gpu.sample(sample, details);
        }
        if details {
            self.board.sample(sample);
            sensors::drive_temperatures(Path::new("/sys/class"), sample);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pci_names_are_scoped_to_vendor_and_ignore_subsystems() {
        let ids =
            "1002  AMD\n\t1256  Navi [Radeon]\n\t\tbeef 1002  Board\n8086  Intel\n\tbeef  Graphics";
        assert_eq!(pci_model(ids, "1002", "1256").as_deref(), Some("Radeon"));
        assert_eq!(pci_model(ids, "1002", "beef"), None);
        assert_eq!(pci_model(ids, "8086", "beef").as_deref(), Some("Graphics"));
    }
}

//! Selectable sensors, kept even when the full inventory is closed.
use super::{
    Readings,
    fans::{self, Role},
    sensors::{Source, fan_role, measured_fan},
};
use crate::stats::SensorRow;

#[derive(Default)]
pub(super) struct Channels {
    pub rows: Vec<SensorRow>,
    pub fans: Vec<fans::Channel>,
    pub temperatures: Vec<fans::Temperature>,
    pairs: std::collections::BTreeMap<String, Pair>,
}

#[derive(Default)]
struct Pair {
    count: usize,
    cpu: Option<f32>,
    gpu: Option<f32>,
    cpu_near: Option<f32>,
    gpu_near: Option<f32>,
    ambiguous_temp: bool,
}

fn controller(device: &str, id: &str) -> String {
    // Identically named HWiNFO groups and multiple ASUS instances are
    // distinct controllers. Use their hardware key, excluding the reading.
    if id.starts_with("/hwinfo/") || id.starts_with("/oem/asus/") {
        return id.rsplit_once('/').map_or(id, |(parent, _)| parent).into();
    }
    device.into()
}

impl Channels {
    pub fn add(
        &mut self,
        source: Source,
        device: &str,
        id: &str,
        kind: &str,
        name: &str,
        value: f32,
    ) -> Option<String> {
        if self.rows.len() >= 512
            || [device, id, name]
                .iter()
                .any(|s| s.trim().is_empty() || s.len() > 1024 || s.chars().any(char::is_control))
        {
            return None;
        }
        let label = name.trim().to_ascii_lowercase();
        let (id, rendered) = match kind {
            "Fan"
                if (0.0..65535.).contains(&value)
                    && measured_fan(&label)
                    && !id.starts_with("temp:")
                    && !self.fans.iter().any(|c| c.id == id) =>
            {
                let pair = self.pairs.entry(controller(device, id)).or_default();
                pair.count += 1;
                match fan_role(source, &label) {
                    Some(Role::Cpu) => pair.cpu = Some(value),
                    Some(Role::Gpu) => pair.gpu = Some(value),
                    _ => {}
                }
                self.fans.push(fans::Channel {
                    id: id.into(),
                    source,
                    label,
                    rpm: value,
                });
                (id.to_owned(), format!("{value:.0} RPM"))
            }
            "Temperature" if source == Source::Board && value > 0. && value <= 150. => {
                let sensor = controller(device, id);
                let id = fans::temperature_id(id);
                if self.temperatures.iter().any(|c| c.id == id) {
                    return None;
                }
                let pair = self.pairs.entry(sensor).or_default();
                pair.ambiguous_temp |= match label.as_str() {
                    "cpu near" => pair.cpu_near.replace(value).is_some(),
                    "dgpu near" | "gpu near" => pair.gpu_near.replace(value).is_some(),
                    _ => false,
                };
                self.temperatures.push(fans::Temperature {
                    id: id.clone(),
                    value,
                });
                (id, format!("{value:.1} °C"))
            }
            _ => return None,
        };
        self.rows.push(SensorRow {
            device: device.into(),
            label: name.into(),
            value: rendered,
            fan_id: Some(id.clone()),
        });
        Some(id)
    }

    pub fn append(&mut self, other: Self) {
        self.rows.extend(other.rows);
        self.fans.extend(other.fans);
        self.temperatures.extend(other.temperatures);
        self.pairs.extend(other.pairs);
    }

    // The background OEM reader can expose a DCIM instance also visible
    // without elevation. Keep one live value and one assignment for each ID.
    #[cfg(target_arch = "x86_64")]
    pub fn include_builtin(
        &mut self,
        other: &Self,
        inventory: Option<&mut Vec<SensorRow>>,
        rows: &[SensorRow],
    ) {
        let seen: std::collections::HashSet<_> =
            self.rows.iter().filter_map(|r| r.fan_id.clone()).collect();
        let unique = |r: &&SensorRow| r.fan_id.as_ref().is_none_or(|id| !seen.contains(id));
        self.fans
            .extend(other.fans.iter().filter(|c| !seen.contains(&c.id)).cloned());
        self.temperatures.extend(
            other
                .temperatures
                .iter()
                .filter(|c| !seen.contains(&c.id))
                .cloned(),
        );
        self.rows.extend(other.rows.iter().filter(unique).cloned());
        if let Some(out) = inventory {
            out.extend(rows.iter().filter(unique).cloned());
        }
    }

    // Never pair across controllers, sampling rounds or providers.
    pub fn derive(&self, readings: &mut Readings) {
        for pair in self.pairs.values() {
            if pair.count == 2
                && let (Some(cpu), Some(gpu)) = (pair.cpu, pair.gpu)
            {
                readings.dual_fan_mean.get_or_insert((cpu + gpu) / 2.);
            }
            if !pair.ambiguous_temp
                && let (Some(cpu), Some(gpu)) = (pair.cpu_near, pair.gpu_near)
            {
                readings.board_near.get_or_insert(cpu.max(gpu));
            }
        }
    }
}

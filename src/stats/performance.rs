use super::pdh::Query;
use crate::stats::SensorRow;
use crate::tr;
use std::collections::BTreeMap;
use std::{mem::*, ptr::*};
use windows_sys::Win32::System::{Power::*, Threading::*};

// This query runs only while the expanded inventory is open. Numeric ordering
// keeps group 0 CPU 10 after CPU 9. Skip the per-group and global subtotals.
pub(super) struct LogicalProcessors {
    query: Query,
    mhz: isize,
    usage: isize,
    energy: isize,
}

impl LogicalProcessors {
    pub(super) fn new() -> Self {
        let query = Query::new();
        let mhz = query.add(r"\Processor Information(*)\Actual Frequency");
        let usage = query.add(r"\Processor Information(*)\% Processor Time");
        let energy = query.add(r"\Energy Meter(*)\Power");
        Self {
            query,
            mhz,
            usage,
            energy,
        }
    }

    pub(super) fn append(&mut self, rows: &mut Vec<SensorRow>) {
        if !self.query.collect() {
            return;
        }
        let mut cpus = BTreeMap::new();
        for (i, counter) in [self.mhz, self.usage].into_iter().enumerate() {
            self.query.array(counter, |name, v| {
                let id = String::from_utf16_lossy(name);
                if let Some((group, cpu)) = id.split_once(',')
                    && let (Ok(group), Ok(cpu)) = (group.parse::<u16>(), cpu.parse::<u16>())
                {
                    cpus.entry((group, cpu)).or_insert([None; 2])[i] = Some(v);
                }
            });
        }
        for ((group, cpu), [mhz, load]) in cpus {
            let device = format!(
                "CPU · {} {group} · {} {cpu}",
                tr("组", "Group"),
                tr("逻辑处理器", "Logical CPU")
            );
            if let Some(n) = mhz.filter(|v| (1.0..=20000.).contains(v)) {
                rows.push(SensorRow {
                    fan_id: None,
                    device: device.clone(),
                    label: tr("实际频率", "Effective clock").into(),
                    value: format!("{n:.0} MHz"),
                });
            }
            if let Some(n) = load {
                rows.push(SensorRow {
                    fan_id: None,
                    device,
                    label: tr("占用率", "Usage").into(),
                    value: format!("{:.1} %", n.min(100.)),
                });
            }
        }
        self.query.array(self.energy, |name, mw| {
            let id = String::from_utf16_lossy(name);
            if id.starts_with("RAPL_") && (0.0..=5_000_000.).contains(&mw) {
                rows.push(SensorRow {
                    fan_id: None,
                    device: "Windows · RAPL".into(),
                    label: id,
                    value: format!("{:.2} W", mw / 1000.),
                });
            }
        });
    }
}

pub(super) struct Counters {
    query: Query,
    group_usage: isize,
    frequency: isize,
    disk: [isize; 2],
    package: isize,
    graphics: isize,
    processors: Vec<PROCESSOR_POWER_INFORMATION>,
}

#[derive(Default, Debug)]
pub(super) struct Performance {
    pub group_usage: Option<f32>,
    pub mhz: Option<f32>,
    pub disk: [Option<f64>; 2],
    pub cpu_power: Option<f32>,
    pub gpu_power: Option<f32>,
}

impl Counters {
    pub fn new() -> Self {
        let query = Query::new();
        let count = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) } as usize;
        let counters = Self {
            // GetSystemTimes covers only the calling thread's group on
            // large machines. Processor Information aggregates all groups.
            group_usage: if unsafe { GetActiveProcessorGroupCount() } > 1 {
                query.add(r"\Processor Information(_Total)\% Processor Time")
            } else {
                0
            },
            frequency: query.add(r"\Processor Information(*)\Actual Frequency"),
            disk: [
                query.add(r"\PhysicalDisk(_Total)\Disk Read Bytes/sec"),
                query.add(r"\PhysicalDisk(_Total)\Disk Write Bytes/sec"),
            ],
            package: query.add(r"\Energy Meter(RAPL_Package0_PKG)\Power"),
            graphics: query.add(r"\Energy Meter(RAPL_Package0_PP1)\Power"),
            processors: vec![unsafe { zeroed() }; count],
            query,
        };
        counters.query.collect();
        counters
    }

    pub fn sample(&mut self, intel_igpu: bool) -> Performance {
        let query = &mut self.query;
        let mut values = Performance::default();
        if query.collect() {
            values.group_usage = query.value(self.group_usage).map(|v| v.min(100.) as f32);
            let mut frequency = Frequency::default();
            query.array(self.frequency, |name, mhz| frequency.add(name, mhz));
            values.mhz = frequency.finish();
            values.disk = self.disk.map(|counter| query.value(counter));
            // Energy Meter reports milliwatts. PP1 covers Intel's integrated
            // graphics, already included in the CPU package figure.
            let watts = |counter| {
                query
                    .value(counter)
                    .filter(|&v| v <= 5_000_000.)
                    .map(|v| (v / 1000.) as f32)
            };
            values.cpu_power = watts(self.package);
            if intel_igpu {
                values.gpu_power = watts(self.graphics);
            }
        }
        if values.mhz.is_none() {
            values.mhz = current_mhz(&mut self.processors);
        }
        values
    }
}

// Prefer the system-wide counter. When a driver only reports individual
// processor frequencies, average them without counting group subtotals too.
#[derive(Default)]
struct Frequency {
    total: Option<f32>,
    sum: f64,
    count: usize,
}

impl Frequency {
    fn add(&mut self, name: &[u16], mhz: f64) {
        if !(1.0..=20_000.0).contains(&mhz) {
            return;
        }
        if name.iter().copied().eq("_Total".encode_utf16()) {
            self.total = Some(mhz as f32);
        } else if !name.is_empty()
            && name
                .iter()
                .all(|&c| c == b',' as u16 || (48..=57).contains(&c))
        {
            self.sum += mhz;
            self.count += 1;
        }
    }

    fn finish(self) -> Option<f32> {
        self.total
            .or_else(|| (self.count > 0).then(|| (self.sum / self.count as f64) as f32))
    }
}

// Older Windows builds lack the Actual Frequency counter.
fn current_mhz(processors: &mut [PROCESSOR_POWER_INFORMATION]) -> Option<f32> {
    if processors.is_empty()
        || unsafe {
            CallNtPowerInformation(
                ProcessorInformation,
                null(),
                0,
                processors.as_mut_ptr().cast(),
                size_of_val(processors) as u32,
            )
        } != 0
    {
        return None;
    }
    let frequencies = processors
        .iter()
        .map(|p| p.CurrentMhz)
        .filter(|n| (1..=20_000).contains(n));
    let n = frequencies.clone().count();
    (n > 0).then(|| frequencies.sum::<u32>() as f32 / n as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequency_handles_hybrid_cores_groups_and_invalid_readings() {
        let read = |total| {
            let mut frequency = Frequency::default();
            for (name, mhz) in [
                ("0,0", 4000.),
                ("0,1", 2500.),
                ("1,0", 2200.),
                ("0,_Total", 3200.),
                ("1,_Total", 2200.),
                ("1,1", 0.),
                ("1,2", u32::MAX as f64),
                ("_Total", total),
            ] {
                frequency.add(&name.encode_utf16().collect::<Vec<_>>(), mhz);
            }
            frequency.finish()
        };
        assert_eq!(read(0.), Some(2900.));
        assert_eq!(read(3400.), Some(3400.));
        assert_eq!(Frequency::default().finish(), None);
    }
}

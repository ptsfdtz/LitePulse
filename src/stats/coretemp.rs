//! Optional Core Temp shared memory. The writer runs independently.
//! https://www.alcpu.com/CoreTemp/developers.html
use super::Readings;
use crate::wide;
use std::mem::{offset_of, size_of};
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0},
    System::{Diagnostics::Debug::ReadProcessMemory, Memory::*, Threading::*},
};

// CoreTempSharedDataEx, 4-byte packing. The original layout ends immediately
// before version and reserves the two bytes occupied by the support flags.
#[repr(C)]
struct Data {
    _load: [u32; 256],
    tj_max: [u32; 128],
    cores: u32,
    packages: u32,
    temperatures: [f32; 256],
    _vid_speed_fsb_multiplier: [f32; 4],
    _name: [u8; 100],
    fahrenheit: u8,
    delta: u8,
    _tdp_supported: u8,
    power_supported: u8,
    version: u32,
    _tdp: [u32; 128],
    power: [f32; 128],
    _multipliers: [f32; 256],
}

const LEGACY_SIZE: usize = offset_of!(Data, version);
const _: () = assert!(LEGACY_SIZE == 2688 && size_of::<Data>() == 4740);

pub(super) fn sample(rows: Option<&mut Vec<crate::stats::SensorRow>>) -> Readings {
    let Some(data) = snapshot() else {
        return Readings::default();
    };
    if let Some(rows) = rows
        && data.topology_valid()
    {
        for pkg in 0..data.packages as usize {
            for i in 0..data.cores as usize {
                let raw = data.temperatures[pkg * data.cores as usize + i];
                if let Some(t) = data.celsius(raw, pkg) {
                    rows.push(crate::stats::SensorRow {
                        fan_id: None,
                        device: format!("Core Temp · CPU {pkg}"),
                        label: format!("{} {i}", crate::tr("核心", "Core")),
                        value: format!("{t:.1} °C"),
                    });
                }
            }
        }
    }
    data.readings()
}

fn snapshot() -> Option<Data> {
    // Keep no handles between polls so a closed provider cannot leave stale
    // telemetry behind. Neither the mapping nor the mutex is created here.
    unsafe {
        let mut mapping =
            OpenFileMappingW(FILE_MAP_READ, 0, wide("CoreTempMappingObjectEx").as_ptr());
        let mut len = size_of::<Data>();
        if mapping.is_null() {
            mapping = OpenFileMappingW(FILE_MAP_READ, 0, wide("CoreTempMappingObject").as_ptr());
            if mapping.is_null() {
                return None;
            }
            len = LEGACY_SIZE;
        }
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, len);
        CloseHandle(mapping);
        if view.Value.is_null() {
            return None;
        }
        // All fields are integers, floats or byte arrays. Initialize the
        // extension to zero when only the original prefix is available.
        let mut data = std::mem::zeroed::<Data>();
        let mut ok = false;
        let mutex = OpenMutexW(
            SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE,
            0,
            wide("CoreTempMutexObject").as_ptr(),
        );
        if !mutex.is_null() {
            let status = WaitForSingleObject(mutex, 10);
            if status == WAIT_OBJECT_0 {
                let mut copied = 0;
                ok = ReadProcessMemory(
                    GetCurrentProcess(),
                    view.Value,
                    (&raw mut data).cast(),
                    len,
                    &mut copied,
                ) != 0
                    && copied == len;
            }
            if matches!(status, WAIT_OBJECT_0 | WAIT_ABANDONED) {
                ReleaseMutex(mutex);
            }
            CloseHandle(mutex);
        }
        UnmapViewOfFile(view);
        (ok && (len == LEGACY_SIZE || data.version == 2)).then_some(data)
    }
}

impl Data {
    fn topology_valid(&self) -> bool {
        (1..=128).contains(&self.packages) && (1..=256 / self.packages).contains(&self.cores)
    }

    fn celsius(&self, raw: f32, pkg: usize) -> Option<f32> {
        let value = match (self.fahrenheit, self.delta) {
            (0, 0) => raw,
            (1, 0) => (raw - 32.) / 1.8,
            (0, 1) if (40..=150).contains(&self.tj_max[pkg]) && raw >= 0. => {
                self.tj_max[pkg] as f32 - raw
            }
            // The SDK doesn't specify the unit of TjMax in Fahrenheit mode.
            _ => return None,
        };
        (value > 0. && value <= 150.).then_some(value)
    }

    fn readings(&self) -> Readings {
        if !self.topology_valid() {
            return Readings::default();
        }
        // Match the other Windows providers' package #0 selection.
        let cpu_temp = self.temperatures[..self.cores as usize]
            .iter()
            .filter_map(|&t| self.celsius(t, 0))
            .reduce(f32::max);
        let watts = self.power[0];
        let cpu_power =
            (self.version == 2 && self.power_supported == 1 && (0.0..=5000.).contains(&watts))
                .then_some(watts);
        Readings {
            cpu_temp,
            cpu_power,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Data {
        let mut data = unsafe { std::mem::zeroed::<Data>() };
        data.packages = 2;
        data.cores = 2;
        data.temperatures[..4].copy_from_slice(&[51., 58., 87., 91.]);
        data
    }

    #[test]
    fn legacy_ignores_reserved_power_flag_and_other_packages() {
        let mut data = fixture();
        data.power_supported = 1;
        let s = data.readings();
        assert_eq!((s.cpu_temp, s.cpu_power), (Some(58.), None));
        data.fahrenheit = 1;
        data.temperatures[..2].copy_from_slice(&[f32::NAN, 122.]);
        assert_eq!(data.readings().cpu_temp, Some(50.));
    }

    #[test]
    fn delta_uses_tj_max_and_ambiguous_units_preserve_valid_power() {
        let mut data = fixture();
        data.version = 2;
        data.power_supported = 1;
        data.power[0] = 21.25;
        data.delta = 1;
        assert_eq!(data.readings().cpu_temp, None);
        data.tj_max[0] = 100;
        assert_eq!(data.readings().cpu_temp, Some(49.));
        data.fahrenheit = 1;
        let s = data.readings();
        assert_eq!((s.cpu_temp, s.cpu_power), (None, Some(21.25)));
        data.power[0] = f32::INFINITY;
        assert_eq!(data.readings().cpu_power, None);
    }

    #[test]
    fn malformed_topology_is_ignored() {
        let mut data = fixture();
        for (cores, packages) in [(0, 1), (1, 0), (129, 2), (1, 129), (u32::MAX, u32::MAX)] {
            data.cores = cores;
            data.packages = packages;
            assert_eq!(data.readings().cpu_temp, None);
        }
    }
}

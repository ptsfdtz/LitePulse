//! Read the system-wide counters published by GPU and block device drivers.
//! Metal's currentAllocatedSize is per process, and its recommended working
//! set is a budget, so neither describes the system's total video memory.
mod smc;

use super::{ByteRates, Sample, gpu_index};
use core_foundation::{
    base::{CFAllocatorRef, CFType, CFTypeRef, TCFType},
    dictionary::{CFDictionary, CFDictionaryRef, CFMutableDictionaryRef},
    number::CFNumber,
    string::{CFString, CFStringRef},
};
use core_graphics::display::CGDisplay;
use std::{cell::OnceCell, ffi::c_char, ptr, time::Instant};
use sysinfo::Components;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFMutableDictionaryRef;
    fn IOServiceGetMatchingServices(port: u32, matching: CFDictionaryRef, iter: *mut u32) -> i32;
    fn IOIteratorNext(iter: u32) -> u32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IORegistryEntryGetRegistryEntryID(entry: u32, id: *mut u64) -> i32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: CFStringRef,
        allocator: CFAllocatorRef,
        options: u32,
    ) -> CFTypeRef;
}

// Both the service iterator and each returned registry entry own a Mach port.
struct IoObject(u32);

impl Drop for IoObject {
    fn drop(&mut self) {
        unsafe { IOObjectRelease(self.0) };
    }
}

impl IoObject {
    fn matching(class: &std::ffi::CStr) -> impl Iterator<Item = Self> {
        let mut iter = 0;
        // The matching call consumes the dictionary, including on failure.
        let iterator = unsafe {
            let query = IOServiceMatching(class.as_ptr());
            if !query.is_null()
                && IOServiceGetMatchingServices(0, query, &mut iter) == 0
                && iter != 0
            {
                Some(Self(iter))
            } else {
                None
            }
        };
        std::iter::from_fn(move || {
            let entry = unsafe { IOIteratorNext(iterator.as_ref()?.0) };
            (entry != 0).then(|| Self(entry))
        })
    }

    fn id(&self) -> Option<u64> {
        let mut id = 0;
        (unsafe { IORegistryEntryGetRegistryEntryID(self.0, &mut id) } == 0).then_some(id)
    }

    fn properties(&self, key: &str) -> Option<Properties> {
        let key = CFString::new(key);
        let raw = unsafe {
            IORegistryEntryCreateCFProperty(self.0, key.as_concrete_TypeRef(), ptr::null(), 0)
        };
        if raw.is_null() {
            return None;
        }
        // The Create rule transfers one reference. Validate property types
        // before reading them because different drivers expose different keys.
        let value = unsafe { CFType::wrap_under_create_rule(raw) };
        value.downcast_into::<CFDictionary>().map(Properties)
    }
}

struct Properties(CFDictionary);

impl Properties {
    fn number(&self, key: &str) -> Option<CFNumber> {
        let key = CFString::new(key);
        let raw = self.0.find(key.as_CFTypeRef())?;
        // IORegistry property-list values are Core Foundation objects.
        unsafe { CFType::wrap_under_get_rule(*raw) }.downcast_into::<CFNumber>()
    }

    fn bytes(&self, key: &str) -> Option<u64> {
        self.number(key)?.to_i64()?.try_into().ok()
    }

    fn reading(&self, key: &str, min: f32, max: f32) -> Option<f32> {
        let value = self.number(key)?.to_f64()? as f32;
        (min..=max).contains(&value).then_some(value)
    }

    fn gpu(&self, sample: &mut Sample) {
        sample.gpu_load = self
            .reading("Device Utilization %", 0., 100.)
            .or_else(|| self.reading("GPU Activity(%)", 0., 100.));
        if sample.shared {
            sample.vram_used = self.bytes("In use system memory");
        } else {
            sample.vram_used = self.bytes("vramUsedBytes");
            sample.vram_total = sample
                .vram_used
                .and_then(|used| used.checked_add(self.bytes("vramFreeBytes")?))
                .filter(|total| *total > 0);
        }
        sample.gpu_mhz = self.reading("Core Clock(MHz)", 1., 20_000.);
        sample.sensors.gpu_temp = self.reading("Temperature(C)", 1., 150.);
        sample.sensors.gpu_fan = self.reading("Fan Speed(RPM)", 0., 65_534.);
        sample.sensors.gpu_power = self.reading("Total Power(W)", 0., 2_000.);
    }
}

struct Gpu {
    name: String,
    shared: bool,
    single: bool,
    service: Option<IoObject>,
}

impl Gpu {
    fn new() -> Option<Self> {
        let devices = metal::Device::all();
        let index = gpu_index(devices.iter().map(|d| d.name()))
            .or_else(|| devices.iter().position(|d| d.is_low_power()))
            .unwrap_or(0);
        let device = devices.get(index)?;
        // Metal and IOKit have independent enumeration order on dual GPU Macs.
        let id = device.registry_id();
        let service = IoObject::matching(c"IOAccelerator").find(|e| e.id() == Some(id));
        Some(Self {
            name: device.name().to_owned(),
            shared: device.has_unified_memory(),
            single: devices.len() == 1 && !device.is_removable(),
            service,
        })
    }
}

fn disk_bytes() -> impl Iterator<Item = (u64, (u64, u64))> {
    IoObject::matching(c"IOBlockStorageDriver").filter_map(|disk| {
        let stats = disk.properties("Statistics")?;
        Some((
            disk.id()?,
            (stats.bytes("Bytes (Read)")?, stats.bytes("Bytes (Write)")?),
        ))
    })
}

// Apple Silicon exposes die sensors via HID. Intel Macs expose PECI via SMC.
// Do not substitute chassis, memory, or power supply temperature.
fn temperatures<'a>(readings: impl Iterator<Item = (&'a str, f32)>) -> [Option<f32>; 2] {
    let mut peaks = [None::<f32>; 2];
    for (label, temp) in readings {
        if !(1.0..=150.0).contains(&temp) {
            continue;
        }
        let index = if label == "PECI CPU"
            || label.starts_with("pACC MTR Temp Sensor")
            || label.starts_with("eACC MTR Temp Sensor")
            || label.starts_with("CPU Core")
        {
            0
        } else if label == "GPU" || label.starts_with("GPU MTR Temp Sensor") {
            1
        } else {
            continue;
        };
        peaks[index] = Some(peaks[index].map_or(temp, |old| old.max(temp)));
    }
    peaks
}

pub(super) struct Hardware {
    gpu: Option<Gpu>,
    disk: ByteRates<u64>,
    components: Option<Components>,
    fans: OnceCell<Option<smc::Fans>>,
}

impl Hardware {
    pub(super) fn new() -> Self {
        Self {
            gpu: Gpu::new(),
            disk: ByteRates::default(),
            components: Components::new().ok(),
            fans: OnceCell::new(),
        }
    }

    pub(super) fn sample(&mut self, sample: &mut Sample, details: bool) {
        if let Some(gpu) = &self.gpu {
            sample.gpu.clone_from(&gpu.name);
            sample.shared = gpu.shared;
            if let Some(stats) = gpu
                .service
                .as_ref()
                .and_then(|s| s.properties("PerformanceStatistics"))
            {
                stats.gpu(sample);
            }
        }
        let mut disks = disk_bytes().peekable();
        if disks.peek().is_some() {
            sample.disk = self.disk.update(Instant::now(), disks);
        } else {
            self.disk = ByteRates::default();
        }
        sample.refresh_hz = CGDisplay::main()
            .display_mode()
            .map(|mode| mode.refresh_rate())
            .filter(|hz| hz.is_finite() && *hz > 1.)
            .map(|hz| hz.round() as u32);
        if !details {
            return;
        }
        if let Some(fans) = self.fans.get_or_init(smc::Fans::open) {
            sample.sensors.system_fan = fans.rpm();
        }
        if let Some(components) = &mut self.components {
            components.refresh(true);
            let [cpu, gpu] = temperatures(
                components
                    .iter()
                    .filter_map(|c| Some((c.label(), c.temperature()?))),
            );
            sample.sensors.cpu_temp = cpu;
            if self.gpu.as_ref().is_some_and(|g| g.single) {
                sample.sensors.gpu_temp = sample.sensors.gpu_temp.or(gpu);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn properties(values: &[(&str, i64)]) -> Properties {
        let pairs: Vec<_> = values
            .iter()
            .map(|&(name, n)| (CFString::new(name), CFNumber::from(n)))
            .collect();
        Properties(CFDictionary::from_CFType_pairs(&pairs).into_untyped())
    }

    #[test]
    fn unified_memory_is_not_discrete_vram() {
        let stats = properties(&[
            ("Device Utilization %", 0),
            ("In use system memory", 933),
            ("vramUsedBytes", 17),
            ("vramFreeBytes", 23),
        ]);
        let mut sample = Sample {
            shared: true,
            ..Sample::default()
        };
        stats.gpu(&mut sample);
        assert_eq!(sample.gpu_load, Some(0.));
        assert_eq!((sample.vram_used, sample.vram_total), (Some(933), None));
        let mut sample = Sample::default();
        stats.gpu(&mut sample);
        assert_eq!((sample.vram_used, sample.vram_total), (Some(17), Some(40)));
    }

    #[test]
    fn missing_and_invalid_driver_fields_stay_unavailable() {
        let stats = properties(&[
            ("Device Utilization %", 255),
            ("GPU Activity(%)", 34),
            ("vramUsedBytes", -1),
            ("Fan Speed(%)", 60),
            ("Temperature(C)", 0),
        ]);
        let mut sample = Sample::default();
        stats.gpu(&mut sample);
        assert_eq!(sample.gpu_load, Some(34.));
        assert_eq!(sample.vram_used, None);
        assert_eq!(sample.sensors.gpu_temp, None);
        assert_eq!(sample.sensors.gpu_fan, None);
    }

    #[test]
    fn selects_only_cpu_and_gpu_thermal_sensors() {
        let values = [
            ("eACC MTR Temp Sensor0", 39.),
            ("pACC MTR Temp Sensor1", 62.),
            ("GPU MTR Temp Sensor1", 44.),
            ("CPU Proximity", 88.),
            ("PECI CPU", f32::NAN),
            ("SSD", 95.),
        ];
        assert_eq!(temperatures(values.into_iter()), [Some(62.), Some(44.)]);
    }
}

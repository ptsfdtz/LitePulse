//! Read-only Intel Graphics Control Library v1. ABI from Intel's igcl_api.h
//! https://github.com/intel/drivers.gpu.control-library/blob/master/include/igcl_api.h
use super::gpu::GpuSample;
use std::{
    ffi::{CStr, c_void},
    mem::{transmute, zeroed},
    ptr::null_mut,
};
use windows::Win32::{Foundation::LUID, Graphics::Dxgi::DXGI_ADAPTER_DESC1};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
};

type Handle = *mut c_void;
type Init = unsafe extern "C" fn(*mut InitArgs, *mut Handle) -> u32;
type Close = unsafe extern "C" fn(Handle) -> u32;
type Enumerate = unsafe extern "C" fn(Handle, *mut u32, *mut Handle) -> u32;
type Properties = unsafe extern "C" fn(Handle, *mut Adapter) -> u32;
type Read = unsafe extern "C" fn(Handle, *mut Telemetry) -> u32;

#[repr(C)]
struct InitArgs {
    size: u32,
    version: u8,
    app_version: u32,
    flags: u32,
    supported_version: u32,
    application_id: [u32; 4],
}

#[repr(C)]
struct Adapter {
    size: u32,
    version: u8,
    id: *mut LUID,
    id_size: u32,
    kind: u32,
    functions: u32,
    driver: u64,
    firmware: [u64; 3],
    vendor: u32,
    device: u32,
    revision_and_topology: [u32; 4],
    name: [u8; 100],
    flags: u32,
    // Version 0 reserves the frequency, subsystem, BDF and Xe fields.
    reserved: [u8; 124],
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Item {
    supported: u8,
    units: u32,
    kind: u32,
    bits: u64,
}

#[repr(C)]
struct Telemetry {
    size: u32,
    version: u8,
    time: Item,
    energy: Item,
    voltage: Item,
    frequency: Item,
    temperature: Item,
    activity: Item,
    engine_activity: [Item; 2],
    gpu_limits: [u8; 5],
    vram: [Item; 7],
    vram_limits: [u8; 5],
    card_energy: Item,
    psu: [[u64; 7]; 5],
    fans: [Item; 5],
    extended: [Item; 9],
}

const _: () = {
    assert!(size_of::<InitArgs>() == 36);
    assert!(size_of::<Adapter>() == 320);
    assert!(size_of::<Item>() == 24);
    assert!(size_of::<Telemetry>() == 1024);
};

const MHZ: u32 = 0;
const CELSIUS: u32 = 5;
const JOULES: u32 = 6;
const SECONDS: u32 = 7;
const RPM: u32 = 9;

impl Item {
    fn value(self, units: u32) -> Option<f64> {
        if self.supported != 1 || self.units != units {
            return None;
        }
        // ctl_data_value_t is a union. Never read an unsupported type as a double.
        let value = match self.kind {
            0 => self.bits as i8 as f64,
            1 => self.bits as u8 as f64,
            2 => self.bits as i16 as f64,
            3 => self.bits as u16 as f64,
            4 => self.bits as i32 as f64,
            5 => self.bits as u32 as f64,
            6 => self.bits as i64 as f64,
            7 => self.bits as f64,
            8 => f32::from_bits(self.bits as u32) as f64,
            9 => f64::from_bits(self.bits),
            _ => return None,
        };
        (value.is_finite() && value >= 0.).then_some(value)
    }
}

#[derive(Default)]
struct Counters {
    time: Option<f64>,
    energy: Option<f64>,
    activity: Option<f64>,
}

impl Counters {
    fn supplement(&mut self, t: &Telemetry, integrated: bool, s: &mut GpuSample) {
        s.temperature = s.temperature.or_else(|| {
            t.temperature
                .value(CELSIUS)
                .filter(|&v| v > 0. && v <= 150.)
                .map(|v| v as f32)
        });
        s.mhz = s.mhz.or_else(|| {
            t.frequency
                .value(MHZ)
                .filter(|v| (1.0..=20_000.).contains(v))
                .map(|v| v as f32)
        });
        s.fan = s.fan.or_else(|| {
            t.fans
                .iter()
                .filter_map(|fan| fan.value(RPM))
                .filter(|&rpm| rpm < 65535.)
                .reduce(f64::max)
                .map(|rpm| rpm as f32)
        });
        let next = Counters {
            time: t.time.value(SECONDS),
            energy: t.energy.value(JOULES),
            activity: t.activity.value(SECONDS),
        };
        let old = std::mem::replace(self, next);
        let Some(dt) = self
            .time
            .zip(old.time)
            .map(|(a, b)| a - b)
            .filter(|dt| (0.05..=5.).contains(dt))
        else {
            return;
        };
        if s.load.is_none()
            && let Some((now, then)) = self.activity.zip(old.activity)
            && (0.0..=dt + 0.002).contains(&(now - then))
        {
            s.load = Some(((now - then) * 100. / dt).min(100.) as f32);
        }
        // On Intel UHD, gpuEnergyCounter can track the entire CPU package.
        // Leave integrated GPU power to Windows' separate PP1 energy meter.
        if !integrated
            && !s.shared
            && s.power.is_none()
            && let Some((now, then)) = self.energy.zip(old.energy)
        {
            let watts = (now - then) / dt;
            s.power = (0.0..=5000.).contains(&watts).then_some(watts as f32);
        }
    }
}

struct Library(HMODULE);

impl Drop for Library {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.0) };
    }
}

pub(super) struct Intel {
    _library: Library,
    close: Close,
    read: Read,
    api: Handle,
    adapter: Handle,
    integrated: bool,
    counters: Counters,
}

impl Intel {
    pub(super) fn new(desc: &DXGI_ADAPTER_DESC1) -> Option<Self> {
        if desc.VendorId != 0x8086 {
            return None;
        }
        // Load only the system driver. Keep the library alive until ctlClose
        // has released the session and all of its borrowed adapter handles.
        unsafe {
            let dll = LoadLibraryExW(
                crate::wide("ControlLib.dll").as_ptr(),
                null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if dll.is_null() {
                return None;
            }
            let library = Library(dll);
            let symbol = |name: &CStr| GetProcAddress(dll, name.as_ptr().cast());
            let init: Init = transmute(symbol(c"ctlInit")?);
            let close: Close = transmute(symbol(c"ctlClose")?);
            let enumerate: Enumerate = transmute(symbol(c"ctlEnumerateDevices")?);
            let properties: Properties = transmute(symbol(c"ctlGetDeviceProperties")?);
            let read: Read = transmute(symbol(c"ctlPowerTelemetryGet")?);
            let mut args = InitArgs {
                size: size_of::<InitArgs>() as u32,
                app_version: 0x0001_0001,
                flags: 1, // CTL_INIT_FLAG_USE_LEVEL_ZERO
                ..zeroed()
            };
            let mut api = null_mut();
            if init(&mut args, &mut api) != 0 || api.is_null() {
                return None;
            }
            let mut intel = Self {
                _library: library,
                close,
                read,
                api,
                adapter: null_mut(),
                integrated: false,
                counters: Counters::default(),
            };
            let mut count = 0;
            if enumerate(api, &mut count, null_mut()) != 0 || !(1..=64).contains(&count) {
                return None;
            }
            let mut adapters = vec![null_mut(); count as usize];
            if enumerate(api, &mut count, adapters.as_mut_ptr()) != 0 {
                return None;
            }
            for adapter in adapters
                .into_iter()
                .take(count as usize)
                .filter(|h| !h.is_null())
            {
                let mut id = LUID::default();
                let mut props = Adapter {
                    size: size_of::<Adapter>() as u32,
                    id: &mut id,
                    id_size: size_of::<LUID>() as u32,
                    ..zeroed()
                };
                if properties(adapter, &mut props) == 0
                    && props.kind == 1
                    && props.vendor == desc.VendorId
                    && props.device == desc.DeviceId
                    && id == desc.AdapterLuid
                {
                    intel.adapter = adapter;
                    intel.integrated = props.flags & 1 != 0;
                    return Some(intel);
                }
            }
            None
        }
    }

    pub(super) fn supplement(&mut self, sample: &mut GpuSample) {
        let mut t = Telemetry {
            size: size_of::<Telemetry>() as u32,
            ..unsafe { zeroed() }
        };
        if unsafe { (self.read)(self.adapter, &mut t) } == 0 {
            self.counters.supplement(&t, self.integrated, sample);
        } else {
            self.counters = Counters::default();
        }
    }
}

impl Drop for Intel {
    fn drop(&mut self) {
        unsafe { (self.close)(self.api) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(units: u32, value: f64) -> Item {
        Item {
            supported: 1,
            units,
            kind: 9,
            bits: value.to_bits(),
        }
    }

    #[test]
    fn telemetry_checks_units_support_and_stopped_fans() {
        let mut t: Telemetry = unsafe { zeroed() };
        t.frequency = item(MHZ, 1300.);
        t.temperature = item(CELSIUS, 67.);
        t.temperature.supported = 0;
        t.fans[0] = item(11, 85.); // Percentage
        t.fans[1] = item(RPM, 0.);
        let mut s = GpuSample::default();
        Counters::default().supplement(&t, true, &mut s);
        assert_eq!((s.mhz, s.temperature, s.fan), (Some(1300.), None, Some(0.)));
        t.temperature.supported = 1;
        t.frequency = item(MHZ, 900.);
        Counters::default().supplement(&t, true, &mut s);
        assert_eq!((s.mhz, s.temperature), (Some(1300.), Some(67.)));
    }

    #[test]
    fn energy_requires_a_discrete_gpu_and_two_valid_measurements() {
        for integrated in [true, false] {
            let mut counters = Counters::default();
            for (time, energy, activity, power, load) in [
                (1., 100., 4., None, None),
                (3., 250., 4.5, Some(75.), Some(25.)),
                (4., 0., 1., None, None),
                (15., 150., 2., None, None),
            ] {
                let t = Telemetry {
                    time: item(SECONDS, time),
                    energy: item(JOULES, energy),
                    activity: item(SECONDS, activity),
                    ..unsafe { zeroed() }
                };
                let mut s = GpuSample::default();
                counters.supplement(&t, integrated, &mut s);
                assert_eq!(s.load, load);
                assert_eq!(s.power, if integrated { None } else { power });
            }
        }
    }
}

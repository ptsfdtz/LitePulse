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
type FanState = unsafe extern "C" fn(Handle, u32, *mut i32) -> u32;
type TempProperties = unsafe extern "C" fn(Handle, *mut TempInfo) -> u32;
type TempState = unsafe extern "C" fn(Handle, *mut f64) -> u32;

#[repr(C)]
struct TempInfo {
    size: u32,
    version: u8,
    kind: u32,
    max_temperature: f64,
}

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
    assert!(size_of::<TempInfo>() == 24);
};

const MHZ: u32 = 0;
const VOLTS: u32 = 3;
const CELSIUS: u32 = 5;
const JOULES: u32 = 6;
const SECONDS: u32 = 7;
const RPM: u32 = 9;
const MILLIVOLTS: u32 = 13;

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
        s.voltage = t
            .voltage
            .value(VOLTS)
            .or_else(|| t.voltage.value(MILLIVOLTS).map(|mv| mv / 1000.))
            .filter(|&v| v > 0. && v <= 5.)
            .map(|v| v as f32);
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

// IGCL returns borrowed handles valid until ctlClose. Discover each list
// once per session, including adapters which expose no sensors at all.
unsafe fn handles(parent: Handle, enumerate: Enumerate) -> Vec<Handle> {
    let mut count = 0;
    if enumerate(parent, &mut count, null_mut()) != 0 || !(1..=64).contains(&count) {
        return Vec::new();
    }
    let mut result = vec![null_mut(); count as usize];
    if enumerate(parent, &mut count, result.as_mut_ptr()) != 0 {
        return Vec::new();
    }
    result.truncate(count as usize);
    result.retain(|h| !h.is_null());
    result
}

#[derive(Default)]
struct DirectSensors {
    fan: Option<FanState>,
    fans: Vec<Handle>,
    temperature: Option<TempState>,
    gpu: Vec<Handle>,
    global: Vec<Handle>,
}

impl DirectSensors {
    unsafe fn discover(dll: HMODULE, adapter: Handle, integrated: bool) -> Self {
        let symbol = |name: &CStr| GetProcAddress(dll, name.as_ptr().cast());
        let enum_fans: Option<Enumerate> = transmute(symbol(c"ctlEnumFans"));
        let enum_temps: Option<Enumerate> = transmute(symbol(c"ctlEnumTemperatureSensors"));
        let properties: Option<TempProperties> = transmute(symbol(c"ctlTemperatureGetProperties"));
        let fan: Option<FanState> = transmute(symbol(c"ctlFanGetState"));
        let temperature: Option<TempState> = transmute(symbol(c"ctlTemperatureGetState"));
        let mut s = Self {
            fan,
            temperature,
            ..Self::default()
        };
        if let (Some(enumerate), Some(_)) = (enum_fans, s.fan) {
            s.fans = handles(adapter, enumerate);
        }
        if let (Some(enumerate), Some(properties), Some(_)) =
            (enum_temps, properties, s.temperature)
        {
            for sensor in handles(adapter, enumerate) {
                let mut info = TempInfo {
                    size: size_of::<TempInfo>() as u32,
                    version: 0,
                    kind: u32::MAX,
                    max_temperature: 0.,
                };
                if properties(sensor, &mut info) == 0 {
                    s.add_temperature(sensor, info.kind, integrated);
                }
            }
        }
        s
    }

    fn add_temperature(&mut self, sensor: Handle, kind: u32, integrated: bool) {
        match kind {
            1 => self.gpu.push(sensor), // CTL_TEMP_SENSORS_GPU
            0 if !integrated => self.global.push(sensor),
            _ => {} // Never substitute VRAM, minimum or shared package sensors.
        }
    }

    fn supplement(&self, sample: &mut GpuSample) {
        if sample.fan.is_none()
            && let Some(read) = self.fan
        {
            // ctl_fan_speed_units_t differs from telemetry's ctl_units_t.
            const FAN_RPM: u32 = 0;
            sample.fan = self
                .fans
                .iter()
                .filter_map(|&h| {
                    let mut rpm = -1;
                    (unsafe { read(h, FAN_RPM, &mut rpm) } == 0 && (0..65535).contains(&rpm))
                        .then_some(rpm as f32)
                })
                .reduce(f32::max);
        }
        if sample.temperature.is_none()
            && let Some(read) = self.temperature
        {
            let hottest = |channels: &[Handle]| {
                channels
                    .iter()
                    .filter_map(|&h| {
                        let mut t = 0.;
                        (unsafe { read(h, &mut t) } == 0 && t > 0. && t <= 150.).then_some(t as f32)
                    })
                    .reduce(f32::max)
            };
            sample.temperature = hottest(&self.gpu).or_else(|| hottest(&self.global));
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
    read: Option<Read>,
    api: Handle,
    adapter: Handle,
    integrated: bool,
    counters: Counters,
    direct: DirectSensors,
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
            let read: Option<Read> = transmute(symbol(c"ctlPowerTelemetryGet"));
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
                direct: DirectSensors::default(),
            };
            for adapter in handles(api, enumerate) {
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
                    intel.direct = DirectSensors::discover(dll, adapter, intel.integrated);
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
        if self
            .read
            .is_some_and(|read| unsafe { read(self.adapter, &mut t) } == 0)
        {
            self.counters.supplement(&t, self.integrated, sample);
        } else {
            self.counters = Counters::default();
        }
        self.direct.supplement(sample);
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
    fn voltage_uses_driver_units_and_excludes_bad_samples() {
        let mut sample = GpuSample::default();
        for (units, value, expected) in [
            (VOLTS, 0.465, Some(0.465)),
            (MILLIVOLTS, 1090., Some(1.09)),
            (MHZ, 1., None),
            (VOLTS, 500., None),
            (VOLTS, f64::NAN, None),
            (VOLTS, 0., None),
        ] {
            let t = Telemetry {
                voltage: item(units, value),
                ..unsafe { zeroed() }
            };
            Counters::default().supplement(&t, true, &mut sample);
            assert_eq!(sample.voltage, expected);
        }
    }

    #[test]
    fn direct_sensors_only_fill_gaps_and_ignore_invalid_channels() {
        unsafe extern "C" fn fan(h: Handle, units: u32, rpm: *mut i32) -> u32 {
            *rpm = h as i32;
            u32::from(units != 0 || *rpm == 4096)
        }
        unsafe extern "C" fn temperature(h: Handle, t: *mut f64) -> u32 {
            *t = h as usize as f64;
            u32::from(*t == 90.)
        }
        for integrated in [false, true] {
            let mut sensors = DirectSensors {
                temperature: Some(temperature),
                fan: Some(fan),
                fans: vec![
                    0usize as Handle,
                    (-1isize) as Handle,
                    65535usize as Handle,
                    4096usize as Handle,
                ],
                ..Default::default()
            };
            for (value, kind) in [(72, 0), (86, 2), (77, 4), (90, 1), (151, 1)] {
                sensors.add_temperature(value as Handle, kind, integrated);
            }
            let mut sample = GpuSample::default();
            sensors.supplement(&mut sample);
            assert_eq!(sample.temperature, (!integrated).then_some(72.));
            assert_eq!(sample.fan, Some(0.));
            sensors.add_temperature(54usize as Handle, 1, integrated);
            sensors
                .fans
                .extend([1200usize as Handle, 900usize as Handle]);
            sample = GpuSample::default();
            sensors.supplement(&mut sample);
            assert_eq!((sample.temperature, sample.fan), (Some(54.), Some(1200.)));
            sample.temperature = Some(43.);
            sample.fan = Some(0.);
            sensors.supplement(&mut sample);
            assert_eq!((sample.temperature, sample.fan), (Some(43.), Some(0.)));
        }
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

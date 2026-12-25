//! Read-only AMD Display Library fallback. See AdapterInfo, ADLPMLogDataOutput
//! and the sensor IDs in https://github.com/GPUOpen-LibrariesAndSDKs/display-library/tree/master/include
use super::gpu::GpuSample;
use std::{
    ffi::{CStr, c_void},
    mem::{transmute, zeroed},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    System::{
        LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        Memory::{GetProcessHeap, HeapAlloc},
    },
};

type Context = *mut c_void;
type Allocate = unsafe extern "system" fn(i32) -> *mut c_void;
type Create = unsafe extern "C" fn(Allocate, i32, *mut Context) -> i32;
type Destroy = unsafe extern "C" fn(Context) -> i32;
type Count = unsafe extern "C" fn(Context, *mut i32) -> i32;
type Enumerate = unsafe extern "C" fn(Context, *mut Adapter, i32) -> i32;
type QueryLog = unsafe extern "C" fn(Context, i32, *mut Log) -> i32;
type Temperature = unsafe extern "C" fn(Context, i32, i32, *mut [i32; 2]) -> i32;
type Fan = unsafe extern "C" fn(Context, i32, i32, *mut [i32; 4]) -> i32;

// ADL requires an allocation callback at initialization. The read APIs used
// here all take caller-owned buffers and do not return allocated objects.
unsafe extern "system" fn allocate(bytes: i32) -> *mut c_void {
    if bytes <= 0 {
        return null_mut();
    }
    unsafe { HeapAlloc(GetProcessHeap(), 0, bytes as usize) }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Adapter {
    size: i32,
    index: i32,
    udid: [u8; 256],
    bus: i32,
    device: i32,
    function: i32,
    vendor: i32,
    names: [[u8; 256]; 2],
    present: i32,
    exists: i32,
    paths: [[u8; 256]; 3],
    display_index: i32,
}

fn select(adapters: &[Adapter], (bus, device, function): (u32, u32, u32)) -> Option<i32> {
    if bus > 255 || device > 31 || function > 7 {
        return None;
    }
    let mut matches = adapters.iter().filter(|a| {
        // ADL versions can return PCI vendor "1002" parsed as decimal.
        matches!(a.vendor, 0x1002 | 1002)
            && a.index >= 0
            && (a.bus, a.device, a.function) == (bus as i32, device as i32, function as i32)
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first.index)
}

#[repr(C)]
struct Log {
    size: i32,
    sensors: [[i32; 2]; 256], // ADLSingleSensorData: supported, value
}

const _: () = {
    assert!(size_of::<Adapter>() == 1572);
    assert!(size_of::<Log>() == 2052);
};

impl Log {
    fn supplement(&self, sample: &mut GpuSample) {
        const EDGE: usize = 8;
        const FAN_RPM: usize = 14;
        if let [1, temp @ 1..=150] = self.sensors[EDGE] {
            sample.temperature.get_or_insert(temp as f32);
        }
        if let [1, rpm @ 0..=65534] = self.sensors[FAN_RPM] {
            sample.fan.get_or_insert(rpm as f32);
        }
    }
}

struct Library(HMODULE);

impl Drop for Library {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.0) };
    }
}

pub(super) struct Amd {
    _library: Library,
    context: Context,
    destroy: Destroy,
    index: i32,
    log: Option<QueryLog>,
    temperature: Option<Temperature>,
    fan: Option<Fan>,
}

impl Amd {
    pub(super) fn new(address: (u32, u32, u32)) -> Option<Self> {
        // Keep all function pointers and the context scoped to the loaded
        // system driver. No adapter index is shared with DXGI.
        unsafe {
            let dll = LoadLibraryExW(
                crate::wide("atiadlxx.dll").as_ptr(),
                null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if dll.is_null() {
                return None;
            }
            let library = Library(dll);
            let symbol = |name: &CStr| GetProcAddress(dll, name.as_ptr().cast());
            let create: Create = transmute(symbol(c"ADL2_Main_Control_Create")?);
            let destroy: Destroy = transmute(symbol(c"ADL2_Main_Control_Destroy")?);
            let count: Count = transmute(symbol(c"ADL2_Adapter_NumberOfAdapters_Get")?);
            let enumerate: Enumerate = transmute(symbol(c"ADL2_Adapter_AdapterInfo_Get")?);
            let mut context = null_mut();
            if create(allocate, 1, &mut context) != 0 || context.is_null() {
                return None;
            }
            let mut driver = Self {
                _library: library,
                context,
                destroy,
                index: -1,
                log: transmute(symbol(c"ADL2_New_QueryPMLogData_Get")),
                temperature: transmute(symbol(c"ADL2_Overdrive5_Temperature_Get")),
                fan: transmute(symbol(c"ADL2_Overdrive5_FanSpeed_Get")),
            };
            let mut n = 0;
            if count(context, &mut n) != 0 || !(1..=250).contains(&n) {
                return None;
            }
            let mut adapters = vec![
                Adapter {
                    size: size_of::<Adapter>() as i32,
                    index: -1,
                    ..zeroed()
                };
                n as usize
            ];
            if enumerate(
                context,
                adapters.as_mut_ptr(),
                size_of_val(adapters.as_slice()) as i32,
            ) != 0
            {
                return None;
            }
            driver.index = select(&adapters, address)?;
            Some(driver)
        }
    }

    pub(super) fn supplement(&mut self, sample: &mut GpuSample) {
        if sample.temperature.is_some() && sample.fan.is_some() {
            return;
        }
        if let Some(read) = self.log {
            let mut log = Log {
                size: size_of::<Log>() as i32,
                sensors: [[0; 2]; 256],
            };
            if unsafe { read(self.context, self.index, &mut log) } == 0 {
                log.supplement(sample);
            }
        }
        // Older drivers expose Overdrive5 only. Temperature is in millidegrees
        // Celsius. Require explicit RPM units and never convert a fan duty cycle.
        if sample.temperature.is_none()
            && let Some(read) = self.temperature
        {
            let mut value = [size_of::<[i32; 2]>() as i32, 0];
            if unsafe { read(self.context, self.index, 0, &mut value) } == 0
                && (1..=150_000).contains(&value[1])
            {
                sample.temperature = Some(value[1] as f32 / 1000.);
            }
        }
        if sample.fan.is_none()
            && let Some(read) = self.fan
        {
            const RPM: i32 = 2;
            let mut value = [size_of::<[i32; 4]>() as i32, RPM, -1, 0];
            if unsafe { read(self.context, self.index, 0, &mut value) } == 0
                && value[1] == RPM
                && (0..65535).contains(&value[2])
            {
                sample.fan = Some(value[2] as f32);
            }
        }
    }
}

impl Drop for Amd {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.context) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_selection_requires_unique_amd_pci_address() {
        let card = Adapter {
            vendor: 1002,
            index: 9,
            bus: 4,
            device: 1,
            function: 2,
            ..unsafe { zeroed() }
        };
        let other = Adapter {
            index: 3,
            function: 0,
            ..card
        };
        assert_eq!(select(&[other, card], (4, 1, 2)), Some(9));
        assert_eq!(select(&[other, card], (4, 1, 1)), None);
        assert_eq!(select(&[card, card], (4, 1, 2)), None);
        assert_eq!(
            select(
                &[Adapter {
                    vendor: 0x8086,
                    ..card
                }],
                (4, 1, 2)
            ),
            None
        );
    }

    #[test]
    fn edge_and_rpm_are_independent_and_keep_wddm_readings() {
        let mut log = Log {
            size: size_of::<Log>() as i32,
            sensors: [[0; 2]; 256],
        };
        log.sensors[8] = [0, 78];
        log.sensors[9] = [1, 88]; // VRAM
        log.sensors[15] = [1, 90]; // Duty cycle
        let mut sample = GpuSample::default();
        log.supplement(&mut sample);
        assert_eq!((sample.temperature, sample.fan), (None, None));
        log.sensors[8] = [1, 52];
        log.sensors[14] = [1, 0];
        log.supplement(&mut sample);
        log.sensors[8] = [1, 85];
        log.sensors[14] = [1, 1200];
        log.supplement(&mut sample);
        assert_eq!((sample.temperature, sample.fan), (Some(52.), Some(0.)));
    }
}

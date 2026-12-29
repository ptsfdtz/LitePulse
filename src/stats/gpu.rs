use super::{pdh::Query, string};
use crate::stats::{gpu_index, nvidia};
use nvml_wrapper::Nvml;
use std::{collections::HashMap, ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use windows::{
    Wdk::Graphics::Direct3D::*,
    Win32::{Foundation::LUID, Graphics::Dxgi::*},
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct GpuSample {
    pub(super) load: Option<f32>,
    pub(super) mhz: Option<f32>,
    pub(super) used: Option<u64>,
    pub(super) total: Option<u64>,
    pub(super) shared: bool,
    pub(super) intel_igpu: bool,
    pub(super) temperature: Option<f32>,
    pub(super) voltage: Option<f32>,
    pub(super) fan: Option<f32>,
    pub(super) power: Option<f32>,
}

pub(super) struct Gpu {
    query: Query,
    engines: isize,
    memory: isize,
    name: String,
    luid: Option<LUID>,
    instance: String,
    capacity: GpuSample,
    nvidia: Option<(Nvml, String)>,
    intel: Option<super::igcl::Intel>,
    amd: Option<super::adl::Amd>,
}

// Keep DXGI's primary-first ordering, excluding software adapters from both
// the default and the indices users can select.
fn selected_adapter() -> Option<(String, DXGI_ADAPTER_DESC1)> {
    let mut adapters: Vec<_> = unsafe {
        let factory = CreateDXGIFactory1::<IDXGIFactory1>().ok()?;
        (0..)
            .map_while(|i| factory.EnumAdapters1(i).ok())
            .filter_map(|adapter| adapter.GetDesc1().ok())
            .filter(|desc| desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
            .map(|desc| {
                (
                    string(&desc.Description)
                        .replace("(R)", "")
                        .replace("(TM)", ""),
                    desc,
                )
            })
            .collect()
    };
    if adapters.is_empty() {
        return None;
    }
    let index = gpu_index(adapters.iter().map(|(name, _)| name.as_str())).unwrap_or(0);
    Some(adapters.swap_remove(index))
}

// Vendor APIs and DXGI use independent indices. Resolve the Windows LUID to its PCI
// address so identical GPUs cannot donate each other's sensors.
fn pci_address(desc: &DXGI_ADAPTER_DESC1) -> Option<(u32, u32, u32)> {
    let mut adapter = D3DKMT_OPENADAPTERFROMLUID {
        AdapterLuid: desc.AdapterLuid,
        ..Default::default()
    };
    let mut address = D3DKMT_ADAPTERADDRESS::default();
    unsafe {
        if D3DKMTOpenAdapterFromLuid(&mut adapter).is_err() {
            return None;
        }
        let status = D3DKMTQueryAdapterInfo(&mut D3DKMT_QUERYADAPTERINFO {
            hAdapter: adapter.hAdapter,
            Type: KMTQAITYPE_ADAPTERADDRESS,
            pPrivateDriverData: (&raw mut address).cast(),
            PrivateDriverDataSize: size_of_val(&address) as u32,
        });
        let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
            hAdapter: adapter.hAdapter,
        });
        if status.is_err() {
            return None;
        }
    }
    Some((
        address.BusNumber,
        address.DeviceNumber,
        address.FunctionNumber,
    ))
}

fn nvidia_driver(desc: &DXGI_ADAPTER_DESC1) -> Option<(Nvml, String)> {
    let (bus, device, function) = pci_address(desc)?;
    let id = format!("00000000:{bus:02X}:{device:02X}.{function:X}");

    // Do not search the current directory or PATH for an optional driver DLL.
    let mut path = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    if len == 0 || len >= path.len() {
        return None;
    }
    let path = PathBuf::from(OsString::from_wide(&path[..len])).join("nvml.dll");
    let nvml = Nvml::builder().lib_path(path.as_os_str()).init().ok()?;
    let pci = nvml
        .device_by_pci_bus_id(id.as_str())
        .ok()?
        .pci_info()
        .ok()?;
    (pci.pci_device_id == (desc.DeviceId << 16 | desc.VendorId)).then_some((nvml, id))
}

fn statistics(
    luid: LUID,
    kind: D3DKMT_QUERYSTATISTICS_TYPE,
) -> Option<D3DKMT_QUERYSTATISTICS_RESULT> {
    let mut request = D3DKMT_QUERYSTATISTICS {
        Type: kind,
        AdapterLuid: luid,
        ..Default::default() // Physical adapter 0, matching PDH's phys_0.
    };
    // The SDK declares a const pointer even though the kernel fills QueryResult.
    unsafe { D3DKMTQueryStatistics(&raw mut request) }
        .is_ok()
        .then_some(request.QueryResult)
}

fn capacity(desc: &DXGI_ADAPTER_DESC1, memory_groups: u64) -> GpuSample {
    // UMA has a single memory group. DXGI can still advertise a small
    // dedicated reservation on these adapters, while actual usage is shared.
    let shared = desc.SharedSystemMemory > 0
        && (desc.DedicatedVideoMemory == 0
            || memory_groups == 1
            || (memory_groups == 0 && desc.DedicatedVideoMemory < 256 * 1024 * 1024));
    let bytes = if shared {
        desc.SharedSystemMemory
    } else {
        desc.DedicatedVideoMemory
    };
    GpuSample {
        shared,
        total: (bytes != 0).then_some(bytes as u64),
        intel_igpu: shared && desc.VendorId == 0x8086,
        ..Default::default()
    }
}

impl GpuSample {
    fn supplement(&mut self, extra: nvidia::Metrics) {
        self.load = self.load.or(extra.load);
        self.mhz = self.mhz.or(extra.mhz);
        self.temperature = self.temperature.or(extra.temperature);
        self.fan = self.fan.or(extra.fan);
        self.power = extra.power;
        if !self.shared && self.used.is_none() && extra.used.is_some() {
            self.used = extra.used;
            self.total = extra.total;
        }
    }

    fn clock(&mut self, node: D3DKMT_NODE_PERFDATA) {
        // WDDM reports the engine clock in Hz. The adapter's MemoryFrequency
        // describes a separate clock and must not substitute for this value.
        self.mhz = (1_000_000..=20_000_000_000)
            .contains(&node.Frequency)
            .then_some((node.Frequency as f64 / 1_000_000.) as f32);
    }

    fn sensors(&mut self, info: D3DKMT_QUERYSTATISTICS_PHYSICAL_ADAPTER_INFORMATION) {
        let data = info.AdapterPerfData;
        // WDDM reports temperature in tenths of °C and Power in tenths of
        // a percentage. Only a provider reporting watts can supply power.
        self.temperature = (1..=1500)
            .contains(&data.Temperature)
            .then_some(data.Temperature as f32 / 10.);
        let fan_present = data.FanRPM > 0 || info.AdapterPerfDataCaps.MaxFanRPM > 0;
        self.fan = (fan_present && data.FanRPM < 65535).then_some(data.FanRPM as f32);
    }
}

#[derive(Default)]
struct EngineLoad<'a> {
    sums: HashMap<&'a [u16], f64>,
    peak: Option<f32>,
}
impl<'a> EngineLoad<'a> {
    fn record(&mut self, instance: &str, name: &'a [u16], value: f64) {
        // Strip "pid_<number>_" and group all processes using the same engine.
        let Some(engine) = name.splitn(3, |&c| c == b'_' as u16).nth(2) else {
            return;
        };
        if instance.is_empty()
            || engine.get(instance.len()) != Some(&(b'_' as u16))
            || !engine
                .iter()
                .zip(instance.bytes())
                .all(|(&a, b)| a <= 127 && (a as u8).eq_ignore_ascii_case(&b))
        {
            return;
        }
        let peak = self.peak.get_or_insert(0.);
        if value > 0. {
            let total = self.sums.entry(engine).or_default();
            *total += value;
            *peak = peak.max(total.min(100.) as f32);
        }
    }
}

impl Gpu {
    pub(super) fn new() -> Self {
        let query = Query::new();
        let engines = query.add(r"\GPU Engine(*)\Utilization Percentage");
        let mut gpu = Self {
            query,
            engines,
            memory: 0,
            name: String::new(),
            luid: None,
            instance: String::new(),
            capacity: GpuSample::default(),
            nvidia: None,
            intel: None,
            amd: None,
        };
        if let Some((name, desc)) = selected_adapter() {
            let luid = desc.AdapterLuid;
            gpu.luid = Some(luid);
            gpu.name = name;
            match desc.VendorId {
                0x10de => gpu.nvidia = nvidia_driver(&desc),
                0x8086 => gpu.intel = super::igcl::Intel::new(&desc),
                0x1002 => gpu.amd = pci_address(&desc).and_then(super::adl::Amd::new),
                _ => {}
            }
            gpu.instance = format!("luid_0x{:08X}_0x{:08X}_phys_0", luid.HighPart, luid.LowPart);
            // NumberOfMemoryGroups occupies the first two bits on WDDM 2.2+.
            let groups = statistics(luid, D3DKMT_QUERYSTATISTICS_ADAPTER)
                .map(|r| unsafe { r.AdapterInformation.Flags.Anonymous.Value & 3 })
                .unwrap_or(0);
            gpu.capacity = capacity(&desc, groups);
            let pool = if gpu.capacity.shared {
                "Shared"
            } else {
                "Dedicated"
            };
            gpu.memory = gpu.query.add(&format!(
                r"\GPU Adapter Memory({})\{pool} Usage",
                gpu.instance
            ));
        }
        gpu.query.collect();
        gpu
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn sample(&mut self, details: bool) -> GpuSample {
        let mut sample = self.capacity;
        if let Some(luid) = self.luid {
            if let Some(r) = statistics(luid, D3DKMT_QUERYSTATISTICS_PHYSICAL_ADAPTER) {
                sample.sensors(unsafe { r.PhysAdapterInformation });
            }
            // QueryNode.NodeId defaults to the adapter's first engine (node 0).
            if let Some(r) = statistics(luid, D3DKMT_QUERYSTATISTICS_NODE) {
                sample.clock(unsafe { r.NodeInformation.NodePerfData });
            }
        }
        // AMD graphics activity can be zero while a video engine is busy.
        // Keep collecting PDH for VRAM and a warm fallback on driver errors.
        if let Some(amd) = &mut self.amd {
            amd.sample(&mut sample, details);
        }
        if self.query.collect() {
            sample.used = self.query.value(self.memory).map(|n| n as u64);
            if sample.load.is_none() {
                let mut load = EngineLoad::default();
                self.query.array(self.engines, |name, value| {
                    load.record(&self.instance, name, value);
                });
                sample.load = load.peak;
            }
        }
        if (details || sample.load.is_none())
            && let Some((nvml, id)) = &self.nvidia
            && let Ok(device) = nvml.device_by_pci_bus_id(id.as_str())
        {
            sample.supplement(nvidia::read(&device, details));
        }
        if (details || sample.load.is_none())
            && let Some(intel) = &mut self.intel
        {
            intel.supplement(&mut sample);
        }
        sample
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busiest_engine_combines_processes_but_not_adapters_or_engines() {
        let names = [
            "pid_1_luid_B_phys_0_eng_1",
            "pid_2_luid_A_phys_0_eng_1",
            "pid_3_luid_A_phys_0_eng_1",
            "pid_3_luid_A_phys_0_eng_2",
        ]
        .map(|n| n.encode_utf16().collect::<Vec<_>>());
        let mut load = EngineLoad::default();
        let instance = "luid_a_phys_0";
        load.record("", &names[0], 95.);
        assert_eq!(load.peak, None);
        load.record(instance, &names[0], 90.);
        assert_eq!(load.peak, None);
        load.record(instance, &names[1], 0.);
        assert_eq!(load.peak, Some(0.));
        load.record(instance, &names[1], 30.);
        load.record(instance, &names[2], 40.);
        load.record(instance, &names[3], 60.);
        assert_eq!(load.peak, Some(70.));
        load.record(instance, &names[2], 40.);
        assert_eq!(load.peak, Some(100.));
    }

    #[test]
    fn uma_and_discrete_memory_use_matching_pools() {
        let desc = DXGI_ADAPTER_DESC1 {
            VendorId: 0x8086,
            DedicatedVideoMemory: 512 << 20,
            SharedSystemMemory: 8 << 30,
            ..Default::default()
        };
        let uma = capacity(&desc, 1);
        assert!(uma.shared && uma.intel_igpu);
        assert_eq!(uma.total, Some(8 << 30));
        let discrete = capacity(&desc, 2);
        assert!(!discrete.shared && !discrete.intel_igpu);
        assert_eq!(discrete.total, Some(512 << 20));
        for vendor in [0x1002, 0x10de, 0x5143] {
            let other = DXGI_ADAPTER_DESC1 {
                VendorId: vendor,
                ..desc
            };
            let uma = capacity(&other, 1);
            assert!(uma.shared && !uma.intel_igpu);
            assert_eq!(uma.total, Some(8 << 30));
            let discrete = capacity(&other, 2);
            assert!(!discrete.shared && !discrete.intel_igpu);
            assert_eq!(discrete.total, Some(512 << 20));
        }
    }

    #[test]
    fn driver_fills_missing_fields_without_mixing_memory_pools() {
        let nvml = || nvidia::Metrics {
            load: Some(50.),
            temperature: Some(65.),
            power: Some(130.),
            fan: Some(1230.),
            used: Some(3 << 30),
            total: Some(6 << 30),
            ..Default::default()
        };
        let mut gpu = GpuSample {
            load: Some(60.),
            fan: Some(0.),
            shared: true,
            total: Some(8 << 30),
            ..Default::default()
        };
        gpu.supplement(nvml());
        assert_eq!((gpu.load, gpu.fan), (Some(60.), Some(0.)));
        assert_eq!((gpu.temperature, gpu.power), (Some(65.), Some(130.)));
        assert_eq!((gpu.used, gpu.total), (None, Some(8 << 30)));
        gpu.shared = false;
        gpu.supplement(nvml());
        assert_eq!((gpu.used, gpu.total), (Some(3 << 30), Some(6 << 30)));
    }

    #[test]
    fn gpu_clock_uses_the_live_node_frequency_in_hertz() {
        let mut node = D3DKMT_NODE_PERFDATA {
            MaxFrequency: 2_000_000_000,
            ..Default::default()
        };
        let mut sample = GpuSample::default();
        sample.clock(node);
        assert_eq!(sample.mhz, None);
        node.Frequency = 1_125_000_000;
        sample.clock(node);
        assert_eq!(sample.mhz, Some(1125.));
    }

    #[test]
    fn unsupported_readings_are_distinct_from_a_stopped_fan() {
        let mut info = D3DKMT_QUERYSTATISTICS_PHYSICAL_ADAPTER_INFORMATION::default();
        let mut sample = GpuSample::default();
        sample.sensors(info);
        assert_eq!((sample.temperature, sample.fan), (None, None));
        info.AdapterPerfData.Temperature = 512;
        info.AdapterPerfDataCaps.MaxFanRPM = 3000;
        sample.sensors(info);
        assert_eq!((sample.temperature, sample.fan), (Some(51.2), Some(0.)));
        info.AdapterPerfData.FanRPM = 1450;
        sample.sensors(info);
        assert_eq!(sample.fan, Some(1450.));
    }
}

//! Optional local WMI providers. COM objects stay on the sampling thread.
pub(super) use super::Readings;
use super::{channels::Channels, fans::Role};
use crate::stats::SensorRow;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use windows::{
    Win32::System::{
        Com::*,
        Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
        Variant::{VARIANT, VT_I2, VT_I4, VT_R4, VT_R8, VT_UI2, VT_UI4},
        Wmi::*,
    },
    core::{BSTR, PCWSTR, w},
};

pub(super) struct Sensors {
    initialized: bool,
    providers: Vec<Provider>,
    retry: Instant,
}

impl Sensors {
    pub(super) fn new() -> Self {
        Self {
            initialized: unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok(),
            providers: Vec::new(),
            retry: Instant::now(),
        }
    }

    pub(super) fn sample(
        &mut self,
        gpu_name: &str,
        mut rows: Option<&mut Vec<SensorRow>>,
        channels: &mut Channels,
    ) -> Readings {
        if !self.initialized {
            return Readings::default();
        }
        let mut values = Readings::default();
        if Instant::now() >= self.retry {
            // Refresh hardware identities when external monitors restart.
            self.providers = [
                (r"ROOT\LibreHardwareMonitor", None),
                (r"ROOT\OpenHardwareMonitor", None),
                (r"ROOT\Hardware", Some("NumericSensor")),
                (r"ROOT\dcim\sysman", Some("DCIM_NumericSensor")),
            ]
            .into_iter()
            .filter_map(|(ns, class)| Provider::connect(ns, class))
            .collect();
            self.retry = Instant::now() + Duration::from_secs(30);
        }
        self.providers.retain_mut(|p| {
            let start = rows.as_ref().map_or(0, |r| r.len());
            let mut poll = Channels::default();
            if let Some(sample) = p.sample(gpu_name, rows.as_deref_mut(), &mut poll) {
                channels.append(poll);
                values.supplement(sample);
                true
            } else {
                // Don't publish half a namespace if WMI timed out mid-query.
                if let Some(rows) = &mut rows {
                    rows.truncate(start);
                }
                false
            }
        });
        values
    }
}

impl Drop for Sensors {
    fn drop(&mut self) {
        self.providers.clear();
        if self.initialized {
            unsafe { CoUninitialize() };
        }
    }
}

pub(super) fn property(row: &IWbemClassObject, name: PCWSTR) -> Option<VARIANT> {
    let mut value = VARIANT::default();
    unsafe { row.Get(name, 0, &mut value, None, None) }.ok()?;
    Some(value)
}

fn string(row: &IWbemClassObject, name: PCWSTR) -> Option<String> {
    BSTR::try_from(&property(row, name)?)
        .ok()
        .map(|s| s.to_string())
}

pub(super) fn query(
    service: &IWbemServices,
    sql: &str,
    mut visit: impl FnMut(&IWbemClassObject),
) -> Option<()> {
    let results = unsafe {
        service.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from(sql),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )
    }
    .ok()?;
    loop {
        let mut rows = [const { None }; 16];
        let mut count = 0;
        let status = unsafe { results.Next(500, &mut rows, &mut count) };
        if status.is_err() || status.0 == WBEM_S_TIMEDOUT.0 {
            return None;
        }
        for row in rows.iter().flatten() {
            visit(row);
        }
        if status.0 == WBEM_S_FALSE.0 || count == 0 {
            return Some(());
        }
    }
}

struct Provider {
    service: IWbemServices,
    gpus: Vec<(String, String)>,
    numeric: Option<&'static str>,
    open_hardware: bool,
    devices: Option<HashMap<String, String>>,
}

pub(super) fn connect_service(namespace: &str) -> Option<IWbemServices> {
    let empty = BSTR::new();
    let service = unsafe {
        let locator: IWbemLocator =
            CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
        let service = locator
            .ConnectServer(
                &BSTR::from(namespace),
                &empty,
                &empty,
                &empty,
                WBEM_FLAG_CONNECT_USE_MAX_WAIT.0,
                &empty,
                None,
            )
            .ok()?;
        CoSetProxyBlanket(
            &service,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
        .ok()?;
        service
    };
    Some(service)
}

impl Provider {
    fn connect(namespace: &str, numeric: Option<&'static str>) -> Option<Self> {
        let service = connect_service(namespace)?;
        let mut gpus = Vec::new();
        if numeric.is_some() {
            return Some(Self {
                service,
                gpus,
                numeric,
                open_hardware: false,
                devices: None,
            });
        }
        query(
            &service,
            "SELECT Identifier, Name, HardwareType FROM Hardware",
            |row| {
                if let Some(kind) = string(row, w!("HardwareType"))
                    && kind.to_ascii_lowercase().starts_with("gpu")
                    && let Some(id) = string(row, w!("Identifier"))
                    && let Some(name) = string(row, w!("Name"))
                {
                    gpus.push((id, model_key(&name)));
                }
            },
        )?;
        Some(Self {
            service,
            gpus,
            numeric,
            open_hardware: namespace.ends_with("OpenHardwareMonitor"),
            devices: None,
        })
    }

    fn sample(
        &mut self,
        gpu_name: &str,
        mut rows: Option<&mut Vec<SensorRow>>,
        channels: &mut Channels,
    ) -> Option<Readings> {
        if let Some(class) = self.numeric {
            let mut scan = Scan::default();
            let mut found = false;
            // RateUnits and DeviceID are optional. Ask for the available fields
            // so normal sampling and the expanded inventory agree on units.
            let sql = format!("SELECT * FROM {class}");
            query(&self.service, &sql, |row| {
                let number = |name| {
                    let v = property(row, name)?;
                    if !matches!(v.vt(), VT_I2 | VT_UI2 | VT_I4 | VT_UI4) {
                        return None;
                    }
                    i32::try_from(&v).ok()
                };
                let (Some(raw), Some(unit), Some(scale)) = (
                    number(w!("CurrentReading")),
                    number(w!("BaseUnits")),
                    number(w!("UnitModifier")),
                ) else {
                    return;
                };
                let rate = number(w!("RateUnits")).unwrap_or(0);
                let reading = if rate == 0 {
                    cim_reading(unit, scale, raw)
                } else {
                    None
                };
                if rows.is_none() && reading.is_none() {
                    return;
                }
                let names = [w!("ElementName"), w!("Name")].map(|key| string(row, key));
                let provider = if class == "NumericSensor" {
                    "IPMI"
                } else {
                    "DCIM"
                };
                let mut fan_id = None;
                if let Some((kind, value)) = reading
                    && let Some(name) = names.iter().flatten().find(|n| !n.trim().is_empty())
                {
                    found = true;
                    let key = string(row, w!("DeviceID")).filter(|s| !s.trim().is_empty());
                    if let Some(key) = key {
                        // Keep the very same ID if only the elevated OEM
                        // worker has access to this Dell namespace.
                        let id = if provider == "DCIM" {
                            format!("/oem/dell/{key}")
                        } else {
                            format!("/wmi/{provider}/{key}")
                        };
                        fan_id = channels.add(Source::Board, provider, &id, kind, name, value);
                    }
                    if !assigned_fan(kind, &fan_id) {
                        scan.record(Source::Board, kind, &name.to_ascii_lowercase(), value);
                    }
                }
                if let Some(rows) = &mut rows
                    && let Some(label) = names.into_iter().flatten().find(|n| !n.trim().is_empty())
                    && let Some(value) = numeric_value(unit, scale, raw, rate)
                {
                    found = true;
                    rows.push(SensorRow {
                        fan_id,
                        device: provider.into(),
                        label,
                        value,
                    });
                }
            })?;
            return found.then(|| scan.finish());
        }
        let gpu = matching_gpu(&self.gpus, gpu_name);
        let mut scan = Scan::for_gpu(gpu_name, &self.gpus);
        let mut found = false;
        // Only fetch non-GPU device names for the expanded inventory, once
        // per provider connection. The ordinary poll keeps the filtered WQL.
        if rows.is_some() && self.devices.is_none() {
            let mut devices = HashMap::new();
            if query(
                &self.service,
                "SELECT Identifier, Name FROM Hardware",
                |row| {
                    if let (Some(id), Some(name)) =
                        (string(row, w!("Identifier")), string(row, w!("Name")))
                        && !name.trim().is_empty()
                    {
                        devices.insert(id, name);
                    }
                },
            )
            .is_some()
            {
                self.devices = Some(devices);
            }
        }
        let sql = if rows.is_some() {
            "SELECT Identifier, Parent, Name, SensorType, Value FROM Sensor"
        } else {
            "SELECT Identifier, Parent, Name, SensorType, Value FROM Sensor \
             WHERE SensorType='Temperature' OR SensorType='Power' OR SensorType='Fan'"
        };
        query(&self.service, sql, |row| {
            let (Some(parent), Some(name), Some(kind), Some(value)) = (
                string(row, w!("Parent")),
                string(row, w!("Name")),
                string(row, w!("SensorType")),
                property(row, w!("Value")),
            ) else {
                return;
            };
            if matches!(value.vt(), VT_R4 | VT_R8)
                && let Ok(value) = f64::try_from(&value)
            {
                found = true;
                let provider = if self.open_hardware { "OHM" } else { "LHM" };
                let fan_id = if matches!(kind.as_str(), "Fan" | "Temperature")
                    && let Some(source) = Scan::source(&parent, gpu)
                    && (source == Source::Board || kind == "Fan")
                    && let Some(id) = string(row, w!("Identifier")).filter(|s| !s.is_empty())
                {
                    channels.add(
                        source,
                        &format!("{provider} · {parent}"),
                        &format!("/wmi/{provider}/{id}"),
                        &kind,
                        &name,
                        value as f32,
                    )
                } else {
                    None
                };
                if !assigned_fan(&kind, &fan_id) {
                    scan.add(
                        &parent,
                        gpu,
                        &kind,
                        &name.to_ascii_lowercase(),
                        value as f32,
                    );
                }
                if let Some(rows) = &mut rows
                    && !name.trim().is_empty()
                    && let Some(value) = monitor_value(&kind, value, self.open_hardware)
                {
                    let device = self
                        .devices
                        .as_ref()
                        .and_then(|devices| devices.get(&parent))
                        .unwrap_or(&parent);
                    rows.push(SensorRow {
                        fan_id,
                        device: format!("{provider} · {device}"),
                        label: name,
                        value,
                    });
                }
            }
        })?;
        // A namespace may remain registered after its monitor has closed.
        found.then(|| scan.finish())
    }
}

pub(super) fn assigned_fan(kind: &str, id: &Option<String>) -> bool {
    kind == "Fan"
        && id
            .as_ref()
            .is_some_and(|id| super::fans::assignments().role(id).is_some())
}

fn quantity(value: f64, unit: &str) -> String {
    let text = if value != 0. && value.abs() < 0.001 {
        format!("{value:.2e}")
    } else {
        let rendered = format!("{value:.3}");
        rendered
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    };
    if unit.is_empty() {
        text
    } else {
        format!("{text} {unit}")
    }
}

// LHM and OHM use the same type names but OHM reports throughput in MiB/s.
// Released LHM 0.9.6 and OHM use GiB for Data and MiB for SmallData.
fn monitor_value(kind: &str, value: f64, open_hardware: bool) -> Option<String> {
    if !value.is_finite() || value.abs() >= f32::MAX as f64 {
        return None;
    }
    let unit = match kind {
        "Temperature" if !(-273.15..=250.).contains(&value) => return None,
        "Fan" if !(0.0..65535.).contains(&value) => return None,
        "Voltage" => "V",
        "Current" => "A",
        "Power" => "W",
        "Clock" => "MHz",
        "Temperature" => "°C",
        "Control" | "Level" | "Load" | "Humidity" => "%",
        "Frequency" => "Hz",
        "Fan" => "RPM",
        "Flow" => "L/h",
        "Factor" => "×",
        "Data" => "GiB",
        "SmallData" => "MiB",
        "Throughput" if open_hardware => "MiB/s",
        "Throughput" => {
            return Some(if value >= 1_073_741_824. {
                quantity(value / 1_073_741_824., "GiB/s")
            } else if value >= 1_048_576. {
                quantity(value / 1_048_576., "MiB/s")
            } else if value >= 1024. {
                quantity(value / 1024., "KiB/s")
            } else {
                quantity(value, "B/s")
            });
        }
        "TimeSpan" => "s",
        "Timing" => "ns",
        "Energy" => "mWh",
        "Noise" => "dBA",
        "Conductivity" => "µS/cm",
        _ => "",
    };
    Some(quantity(value, unit))
}

// BaseUnits and RateUnits match the DMTF CIM_NumericSensor value maps.
// Preserve the reported units in the inventory, including rates, even when
// they are unsuitable for the dedicated CPU/GPU cards.
fn numeric_value(unit: i32, exponent: i32, raw: i32, rate: i32) -> Option<String> {
    const UNITS: [&str; 67] = [
        "", "", "°C", "°F", "K", "V", "A", "W", "J", "C", "VA", "nit", "lm", "lx", "cd", "kPa",
        "psi", "N", "CFM", "RPM", "Hz", "s", "min", "h", "d", "wk", "mil", "in", "ft", "in³",
        "ft³", "m", "cm³", "m³", "L", "fl oz", "rad", "sr", "rev", "cycles", "g", "oz", "lb",
        "ft·lb", "oz·in", "G", "Gb", "H", "F", "Ω", "S", "mol", "Bq", "ppm", "dB", "dBA", "dBC",
        "Gy", "Sv", "K", "bit", "B", "word", "dword", "qword", "%", "Pa",
    ];
    const RATES: [&str; 10] = [
        "", "/µs", "/ms", "/s", "/min", "/h", "/d", "/wk", "/mo", "/yr",
    ];
    let unit = UNITS.get(unit as usize)?;
    let rate = RATES.get(rate as usize)?;
    let value = cim_value(exponent, raw)?;
    Some(quantity(value, &format!("{unit}{rate}")))
}

fn cim_value(exponent: i32, raw: i32) -> Option<f64> {
    if !(-9..=9).contains(&exponent) || matches!(raw, -1 | 65535 | i32::MIN | i32::MAX) {
        return None;
    }
    Some(raw as f64 * 10f64.powi(exponent))
}

// CIM_NumericSensor uses a decimal exponent and DMTF BaseUnits. Never infer
// current RPM from a requested speed or the SMBIOS nominal speed.
fn cim_reading(unit: i32, exponent: i32, raw: i32) -> Option<(&'static str, f32)> {
    let value = cim_value(exponent, raw)? as f32;
    match unit {
        2 => Some(("Temperature", value)),
        3 => Some(("Temperature", (value - 32.) / 1.8)),
        4 => Some(("Temperature", value - 273.15)),
        19 => Some(("Fan", value)),
        _ => None,
    }
}

pub(super) fn model_key(name: &str) -> String {
    let key: String = name
        .to_ascii_lowercase()
        .replace("(r)", "")
        .replace("(tm)", "")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    // Some providers omit the vendor prefix. Keep all model qualifiers,
    // including Ti, XT, Laptop and memory variants.
    for (vendor, product) in [
        ("nvidia", "geforce"),
        ("amd", "radeon"),
        ("ati", "radeon"),
        ("intel", "arc"),
        ("intel", "uhdgraphics"),
        ("intel", "hdgraphics"),
        ("intel", "iris"),
    ] {
        if let Some(model) = key.strip_prefix(vendor)
            && model.starts_with(product)
        {
            return model.to_owned();
        }
    }
    key
}

fn matching_gpu<'a>(gpus: &'a [(String, String)], gpu_name: &str) -> Option<&'a str> {
    let key = model_key(gpu_name);
    let mut matches = gpus
        .iter()
        .filter(|(_, name)| !key.is_empty() && name == &key);
    let first = matches.next()?;
    // The WMI provider does not expose DXGI LUIDs for identical GPUs.
    matches.next().is_none().then_some(first.0.as_str())
}

// Intel Arc can also be a discrete card. Only trust an explicit integrated
// device identity in that case, never just the vendor or "Arc" prefix.
pub(super) fn known_igpu(key: &str) -> bool {
    [
        "uhdgraphics",
        "hdgraphics",
        "irisxegraphics",
        "irisplusgraphics",
        "irisprographics",
        "irisgraphics",
        "intelintegratedgraphics",
    ]
    .iter()
    .any(|prefix| key.starts_with(prefix))
}

// Normalise board labels such as CPU_FAN2, CPU Fan #2 and CPU-FAN 2 without
// dropping qualifiers like "Pump", "Distance to TjMax" or "VRM".
fn numbered(label: &str, names: &[&str]) -> bool {
    let compact = label.replace([' ', '_', '-', '#'], "");
    names.contains(&compact.trim_end_matches(|c: char| c.is_ascii_digit()))
}

const CPU_FANS: &[&str] = &[
    "cpu",
    "cpufan",
    "cpufanspeed",
    "cpuopt",
    "cpuoptfan",
    "cpuoptionalfan",
    "fancpu",
    "processorfan",
    "cpu风扇",
    "处理器风扇",
];
const CASE_FANS: &[&str] = &[
    "system",
    "systemfan",
    "sysfan",
    "chassis",
    "chassisfan",
    "chafan",
    "casefan",
    "fansys",
    "fansystem",
    "fanchassis",
    "系统风扇",
    "机箱风扇",
];
const GPU_FANS: &[&str] = &[
    "gpu",
    "gpufan",
    "dgpufan",
    "vgafan",
    "fangpu",
    "fanvga",
    "graphicsfan",
    "graphicscardfan",
    "显卡风扇",
    "gpu风扇",
    "独显风扇",
];

pub(super) fn measured_fan(label: &str) -> bool {
    ![
        "%",
        "target",
        "control",
        "pwm",
        "duty",
        "limit",
        "requested",
        "nominal",
        "design",
        "pump",
        "水泵",
        "maximum",
        "minimum",
        "目标",
        "上限",
        "下限",
        "控制",
    ]
    .iter()
    .any(|word| label.contains(word))
        && !label
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|s| matches!(s, "max" | "min"))
}

// A fan index may precede or follow "fan". Only trust a bare "Fan #1"
// on a GPU device that has already been matched to the selected adapter.
pub(super) fn fan_role(source: Source, label: &str) -> Option<Role> {
    if !measured_fan(label) {
        return None;
    }
    let compact = label
        .trim_start_matches("fan speed sensor:")
        .replace([' ', '_', '-', '#'], "");
    let name = compact
        .trim_end_matches("(rpm)")
        .trim_end_matches("rpm")
        .trim_end_matches("speed")
        .trim_end_matches("转速");
    let name = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let before_fan = name
        .strip_suffix("fan")
        .map(|s| s.trim_end_matches(|c: char| c.is_ascii_digit()));
    match source {
        Source::Cpu | Source::IntelCpu | Source::Board
            if CPU_FANS.contains(&name) || before_fan == Some("cpu") =>
        {
            Some(Role::Cpu)
        }
        Source::Board | Source::Gpu
            if GPU_FANS.contains(&name) || matches!(before_fan, Some("gpu" | "dgpu" | "vga")) =>
        {
            Some(Role::Gpu)
        }
        Source::Gpu if name == "fan" => Some(Role::Gpu),
        Source::Board if CASE_FANS.contains(&name) => Some(Role::Case),
        _ => None,
    }
}

fn core_temperature(label: &str) -> bool {
    let label = label.strip_prefix("cpu ").unwrap_or(label);
    matches!(label, "core max" | "ia cores" | "cores" | "ccds max (tdie)")
        || label
            .strip_prefix("ccd")
            .and_then(|s| s.strip_suffix(" (tdie)"))
            .is_some_and(|s| s.parse::<u16>().is_ok())
        || numbered(label, &["core", "pcore", "ecore", "lpecore"])
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    IntelCpu,
    Cpu,
    Board,
    Gpu,
}

#[derive(Default)]
pub(super) struct Scan {
    values: Readings,
    hottest_core: Option<f32>,
    average: Option<f32>,
    board_package: Option<f32>,
    board_cpu: Option<f32>,
    system_fallback: Option<f32>,
    intel_gt: bool,
    gt_temp: Option<f32>,
    gt_power: Option<f32>,
}

impl Scan {
    pub(super) fn new(intel_gt: bool) -> Self {
        Self {
            intel_gt,
            ..Self::default()
        }
    }

    fn for_gpu(name: &str, gpus: &[(String, String)]) -> Self {
        let selected = matching_gpu(gpus, name);
        let integrated = |id: &str| id.starts_with("/gpu-intel-integrated/");
        // Older OHM builds report GT only under /intelcpu and have no
        // separate GPU node. Reject conflicting or duplicate iGPU nodes.
        let intel_gt = match selected {
            Some(id) => integrated(id),
            None => {
                known_igpu(&model_key(name))
                    && !gpus
                        .iter()
                        .any(|(id, key)| integrated(id) || known_igpu(key))
            }
        };
        Self::new(intel_gt)
    }

    fn source(parent: &str, gpu: Option<&str>) -> Option<Source> {
        Some(match parent.split('/').nth(1) {
            Some("intelcpu") if parent == "/intelcpu/0" => Source::IntelCpu,
            Some("intelcpu" | "amdcpu" | "genericcpu") => Source::Cpu,
            Some(
                "lpc"
                | "motherboard"
                | "mainboard"
                | "ec"
                | "embeddedcontroller"
                | "embedded-controller"
                | "acpi"
                | "superio"
                | "controller"
                | "asuswmi",
            ) => Source::Board,
            _ if gpu == Some(parent) => Source::Gpu,
            _ => return None,
        })
    }

    fn add(&mut self, parent: &str, gpu: Option<&str>, kind: &str, name: &str, value: f32) {
        if let Some(source) = Self::source(parent, gpu) {
            self.record(source, kind, name, value);
        }
    }

    // LHM/OHM WMI types already mean °C, W and RPM. HWiNFO verifies and
    // converts units before handing off to this same label classifier.
    pub(super) fn record(&mut self, source: Source, kind: &str, name: &str, value: f32) {
        if !value.is_finite() || value < 0. {
            return;
        }
        let cpu = matches!(source, Source::IntelCpu | Source::Cpu);
        let board = source == Source::Board;
        let gpu = source == Source::Gpu;
        let gt = self.intel_gt && source == Source::IntelCpu;
        let mut label = name.trim();
        if board && kind == "Temperature" {
            label = label.trim_start_matches("temperature sensor:").trim();
        }
        let target = match (kind, label) {
            ("Temperature", _) if value == 0. || value > 150. => return,
            (
                "Temperature",
                "cpu package"
                | "cpu package temperature"
                | "package"
                | "core (tdie)"
                | "core (tctl/tdie)"
                | "cpu (tdie)"
                | "cpu (tctl/tdie)"
                | "cpu die (average)",
            ) if cpu => &mut self.values.cpu_temp,
            ("Temperature", label) if cpu && core_temperature(label) => &mut self.hottest_core,
            (
                "Temperature",
                "core temperatures" | "core average" | "cpu core average" | "ccds average (tdie)",
            ) if cpu => &mut self.average,
            (
                "Temperature",
                "cpu package" | "cpu (peci)" | "cpu peci" | "cpu package (peci)" | "peci 0"
                | "peci 0 calibrated",
            ) if board => &mut self.board_package,
            (
                "Temperature",
                "cpu" | "cpu core" | "cpu cores" | "cpu temperature" | "cputin" | "cpu calibrated",
            ) if board => &mut self.board_cpu,
            ("Temperature", label)
                if board
                    && numbered(
                        label
                            .trim_end_matches(" temp")
                            .trim_end_matches(" temperature"),
                        &["cpu", "processor"],
                    ) =>
            {
                &mut self.board_cpu
            }
            ("Temperature", label)
                if board
                    && numbered(
                        label,
                        &[
                            "motherboard",
                            "mainboard",
                            "motherboardtemperature",
                            "motherboardtemp",
                            "mainboardtemperature",
                            "mainboardtemp",
                            "systemboard",
                            "systemboardtemp",
                            "systemboardtemperature",
                            "mbtemp",
                            "mbtemperature",
                            "主板",
                            "主板温度",
                        ],
                    ) =>
            {
                &mut self.values.system_temp
            }
            ("Temperature", label)
                if board
                    && numbered(
                        label,
                        &[
                            "system",
                            "systemtemperature",
                            "systemtemp",
                            "boardtemp",
                            "boardtemperature",
                            "系统温度",
                            "systin",
                        ],
                    ) =>
            {
                &mut self.system_fallback
            }
            (
                "Temperature",
                "cpu gt cores"
                | "gt cores"
                | "cpu gt cores (graphics)"
                | "gt cores (graphics)"
                | "cpu graphics"
                | "igpu temperature",
            ) if gt => &mut self.gt_temp,
            ("Power", _) if value > 5000. => return,
            (
                "Power",
                "cpu package"
                | "package"
                | "cpu package power"
                | "package power"
                | "cpu package power (smu)",
            ) if cpu => &mut self.values.cpu_power,
            (
                "Power",
                "cpu graphics"
                | "cpu graphics power"
                | "gt cores power"
                | "cpu gt cores power"
                | "gt cores power (graphics)",
            ) if gt => &mut self.gt_power,
            ("Fan", _) if value >= 65535. => return,
            ("Fan", label) => match fan_role(source, label) {
                Some(Role::Cpu) => &mut self.values.cpu_fan,
                Some(Role::Gpu) => &mut self.values.gpu_fan,
                Some(Role::Case) => &mut self.values.system_fan,
                _ => return,
            },
            ("Temperature", "gpu core" | "gpu temperature" | "gpu core temperature") if gpu => {
                &mut self.values.gpu_temp
            }
            (
                "Power",
                "gpu package"
                | "gpu power"
                | "gpu total"
                | "gpu total board power"
                | "total graphics power",
            ) if gpu => &mut self.values.gpu_power,
            _ => return,
        };
        *target = Some(target.unwrap_or(value).max(value));
    }

    pub(super) fn finish(mut self) -> Readings {
        self.values.cpu_temp = self
            .values
            .cpu_temp
            .or(self.hottest_core)
            .or(self.average)
            .or(self.board_package)
            .or(self.board_cpu);
        self.values.system_temp = self.values.system_temp.or(self.system_fallback);
        self.values.gpu_temp = self.values.gpu_temp.or(self.gt_temp);
        self.values.gpu_power = self.values.gpu_power.or(self.gt_power);
        self.values
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_preserves_monitor_units_and_supported_zeroes() {
        for (kind, value, expected) in [
            ("Fan", 0., "0 RPM"),
            ("Control", 70., "70 %"),
            ("Clock", 1875., "1875 MHz"),
            ("Frequency", 60., "60 Hz"),
            ("Voltage", 1.234, "1.234 V"),
            ("Temperature", 42.5, "42.5 °C"),
            ("Energy", 2048., "2048 mWh"),
            ("Throughput", 1048576., "1 MiB/s"),
        ] {
            assert_eq!(monitor_value(kind, value, false).as_deref(), Some(expected));
        }
        assert_eq!(
            monitor_value("Throughput", 1., true).as_deref(),
            Some("1 MiB/s")
        );
        assert_eq!(monitor_value("Fan", 65535., false), None);
        assert_eq!(monitor_value("Voltage", f64::NAN, false), None);
    }

    #[test]
    fn numeric_inventory_applies_exponents_and_rate_units_once() {
        assert_eq!(numeric_value(5, -3, 12080, 0).as_deref(), Some("12.08 V"));
        assert_eq!(numeric_value(19, 0, 0, 0).as_deref(), Some("0 RPM"));
        assert_eq!(numeric_value(61, 0, 1024, 3).as_deref(), Some("1024 B/s"));
        assert_eq!(numeric_value(3, -1, 750, 0).as_deref(), Some("75 °F"));
        assert_eq!(numeric_value(7, 0, 65535, 0), None);
        assert_eq!(numeric_value(2, -100, 1, 0), None);
    }

    #[test]
    fn numeric_sensors_require_units_and_match_component_names() {
        assert_eq!(cim_reading(2, -1, 425), Some(("Temperature", 42.5)));
        assert_eq!(cim_reading(3, 0, 122), Some(("Temperature", 50.)));
        assert_eq!(cim_reading(19, 0, 0), Some(("Fan", 0.)));
        assert_eq!(cim_reading(19, 0, 65535), None);
        assert_eq!(cim_reading(0, 0, 65), None);
        let mut scan = Scan::default();
        scan.record(Source::Board, "Temperature", "cpu1 temp", 64.);
        scan.record(Source::Board, "Temperature", "cpu vrm temp", 77.);
        assert_eq!(scan.finish().cpu_temp, Some(64.));
    }

    #[test]
    #[ignore = "requires the local Windows Management Instrumentation service"]
    fn local_wmi_query() {
        let sensors = Sensors::new();
        assert!(sensors.initialized);
        let service = connect_service(r"ROOT\CIMV2").unwrap();
        let mut found = false;
        query(&service, "SELECT Name FROM Win32_Processor", |row| {
            found |= string(row, w!("Name")).is_some_and(|name| !name.is_empty());
        })
        .unwrap();
        assert!(found);
    }

    #[test]
    fn package_precedes_cores_and_does_not_include_distance_to_tjmax() {
        let mut scan = Scan::default();
        let cpu = "/intelcpu/0";
        scan.add(cpu, None, "Temperature", "p-core #1", 75.);
        scan.add(cpu, None, "Temperature", "core #2 distance to tjmax", 90.);
        assert_eq!(scan.hottest_core, Some(75.));
        scan.add(cpu, None, "Temperature", "cpu package", 67.);
        scan.add(cpu, None, "Power", "cpu package", 42.);
        scan.add(cpu, None, "Power", "cpu platform", 80.);
        scan.add("/lpc/0", None, "Control", "cpu fan", 70.);
        assert_eq!(scan.values.cpu_fan, None);
        scan.add("/lpc/0", None, "Fan", "cpu fan", 1260.);
        let values = scan.finish();
        assert_eq!(values.cpu_temp, Some(67.));
        assert_eq!(values.cpu_power, Some(42.));
        assert_eq!(values.cpu_fan, Some(1260.));
    }

    #[test]
    fn amd_package_and_die_sensor_labels() {
        let mut scan = Scan::default();
        let cpu = "/amdcpu/0";
        scan.add(cpu, None, "Temperature", "core (tctl/tdie)", 62.);
        scan.add(cpu, None, "Power", "package", 39.5);
        scan.add(cpu, None, "Power", "package", f32::NAN);
        scan.add("/lpc/0", None, "Fan", "cpu fan", 65535.);
        let values = scan.finish();
        assert_eq!(values.cpu_temp, Some(62.));
        assert_eq!(values.cpu_power, Some(39.5));
        assert_eq!(values.cpu_fan, None);
    }

    #[test]
    fn amd_ccds_are_a_fallback_for_missing_die_temperature() {
        let mut scan = Scan::default();
        for (label, temp) in [
            ("ccd1 (tdie)", 58.),
            ("ccd2 (tdie)", 64.),
            ("core (tctl)", 87.),
        ] {
            scan.add("/amdcpu/0", None, "Temperature", label, temp);
        }
        assert_eq!(scan.finish().cpu_temp, Some(64.));
    }

    #[test]
    fn board_cpu_is_a_fallback_and_chassis_channels_stay_separate() {
        let mut scan = Scan::default();
        let board = "/lpc/nct6798d/0";
        for (label, rpm) in [
            ("cpu fan #2", 1300.),
            ("cpu optional fan", 1600.),
            ("cpu pump fan", 2600.),
            ("system fan #4", 790.),
            ("cha_fan2", 980.),
            ("chassis fan #2 / pump", 3500.),
            ("fan #1", 4100.),
        ] {
            scan.add(board, None, "Fan", label, rpm);
        }
        scan.add(board, None, "Temperature", "system #1", 32.);
        scan.add(board, None, "Temperature", "cpu package", 56.);
        scan.add("/intelcpu/0", None, "Temperature", "cpu core #1", 47.);
        scan.add("/gpu-amd/0", None, "Fan", "cpu fan", 4700.);
        scan.add("/hdd/0", None, "Temperature", "system", 62.);
        let v = scan.finish();
        assert_eq!((v.cpu_temp, v.system_temp), (Some(47.), Some(32.)));
        assert_eq!((v.cpu_fan, v.system_fan), (Some(1600.), Some(980.)));
    }

    #[test]
    fn intel_graphics_fallback_never_targets_a_discrete_gpu() {
        let cpu = "/intelcpu/0";
        let mut scan = Scan::for_gpu("Intel(R) Iris(R) Xe Graphics", &[]);
        scan.add(cpu, None, "Temperature", "gt cores", 52.);
        scan.add(cpu, None, "Power", "cpu graphics", 4.5);
        let v = scan.finish();
        assert_eq!((v.gpu_temp, v.gpu_power), (Some(52.), Some(4.5)));
        for name in ["Intel Arc A770", "AMD Radeon RX 6800", ""] {
            let mut scan = Scan::for_gpu(name, &[]);
            scan.add(cpu, None, "Temperature", "gt cores", 52.);
            scan.add(cpu, None, "Power", "cpu graphics", 4.5);
            let v = scan.finish();
            assert_eq!((v.gpu_temp, v.gpu_power), (None, None));
        }
    }

    #[test]
    fn integrated_arc_requires_identity_and_precedes_gt_estimates() {
        let model = "Intel(R) Arc(TM) Graphics";
        let intel = "/gpu-intel-integrated/0";
        let gpus = vec![(intel.to_owned(), model_key(model))];
        let mut scan = Scan::for_gpu(model, &gpus);
        let gpu = matching_gpu(&gpus, model);
        scan.add("/intelcpu/0", gpu, "Temperature", "cpu gt cores", 59.);
        scan.add("/intelcpu/0", gpu, "Power", "cpu graphics", 9.);
        scan.add(intel, gpu, "Temperature", "gpu core", 53.);
        let v = scan.finish();
        assert_eq!((v.gpu_temp, v.gpu_power), (Some(53.), Some(9.)));
    }

    #[test]
    fn model_aliases_preserve_distinct_variants() {
        assert_eq!(model_key("AMD Radeon RX 6800"), model_key("Radeon RX 6800"));
        assert_eq!(model_key("Intel(R) Arc(TM) A770"), model_key("Arc A770"));
        assert_eq!(
            model_key("NVIDIA GeForce RTX 3070"),
            model_key("GeForce RTX 3070")
        );
        assert_ne!(
            model_key("NVIDIA GeForce RTX 3070 Ti"),
            model_key("GeForce RTX 3070")
        );
    }

    #[test]
    fn gpu_requires_a_unique_model_match_and_keeps_stopped_fans() {
        let intel = "/gpu-intel-integrated/0";
        let amd = "/gpu-amd/0";
        let mut gpus = vec![
            (intel.into(), model_key("Intel(R) UHD Graphics")),
            (amd.into(), model_key("AMD Radeon RX 6800")),
        ];
        let selected = matching_gpu(&gpus, "Intel UHD Graphics");
        assert_eq!(selected, Some(intel));
        let mut scan = Scan::default();
        scan.add(amd, selected, "Temperature", "gpu core", 88.);
        scan.add(intel, selected, "Temperature", "gpu hot spot", 64.);
        scan.add(intel, selected, "Temperature", "gpu core", 46.);
        scan.add(intel, selected, "Power", "gpu power", 6.5);
        scan.add(intel, selected, "Power", "gpu power", f32::INFINITY);
        scan.add(intel, selected, "Fan", "gpu fan", 0.);
        let values = scan.finish();
        assert_eq!(values.gpu_temp, Some(46.));
        assert_eq!(values.gpu_power, Some(6.5));
        assert_eq!(values.gpu_fan, Some(0.));
        gpus.push(("/gpu-amd/1".into(), model_key("AMD Radeon RX 6800")));
        assert_eq!(matching_gpu(&gpus, "AMD Radeon RX 6800"), None);
    }
}

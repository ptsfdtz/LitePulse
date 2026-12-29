//! Decode a single sample from the Windows sensor worker and resolve its readings.
use super::super::sensors::Scan;
use super::{Channels, Readings, SensorRow, Source, builtin_prefix, tr};
use std::time::Instant;

pub(super) struct Frame {
    pub(super) at: Instant,
    pub(super) readings: Readings,
    // The selected adapter is only known when the widget consumes the frame.
    gt_temp: Option<f32>,
    gt_power: Option<f32>,
    pub(super) rows: Vec<SensorRow>,
    pub(super) channels: Channels,
}

impl Frame {
    pub(super) fn for_adapter(&self, igpu: bool) -> Readings {
        // Resolve fan roles only after taking manual assignments into account.
        let mut builtin = Readings {
            cpu_fan: None,
            gpu_fan: None,
            system_fan: None,
            ..self.readings
        };
        if igpu {
            builtin.gpu_temp = builtin.gpu_temp.or(self.gt_temp);
            builtin.gpu_power = builtin.gpu_power.or(self.gt_power);
        }
        builtin
    }
}

pub(super) fn parse(frame: &str) -> Option<Frame> {
    let mut scan = Scan::default();
    let mut intel = Scan::new(true);
    let mut rows = Vec::new();
    let mut channels = Channels::default();
    let mut ppt: Option<f32> = None;
    for line in frame.split('|').take(512) {
        let mut fields = line.split('\t');
        let source = match fields.next()? {
            "CPU" => Source::Cpu,
            "GPU" => Source::Gpu,
            "Board" => Source::Board,
            _ => return None,
        };
        let (device, id, kind, name, raw) = (
            fields.next()?,
            fields.next()?,
            fields.next()?,
            fields.next()?,
            fields.next()?,
        );
        if fields.next().is_some()
            || [device, id, name]
                .iter()
                .any(|s| s.is_empty() || s.len() > 512 || s.chars().any(char::is_control))
        {
            return None;
        }
        let value = raw.parse::<f32>().ok()?;
        let label = name.trim().to_ascii_lowercase();
        let device = format!("{}{device}", builtin_prefix());
        let fan_id = channels.add(source, &device, id, kind, name, value);
        let rendered = match kind {
            "Temperature" if value > 0. && value <= 150. => {
                scan.record(source, kind, &label, value);
                format!("{value:.1} °C")
            }
            "Power" if (0.0..=5000.).contains(&value) && !label.contains("limit") => {
                // Individual rails belong in the inventory only. Never add
                // them to the package reading or use them in place of it.
                if source == Source::Cpu {
                    match label.as_str() {
                        "cpu package" | "package" | "cpu ppt" if value == 0. => continue,
                        "cpu package" | "package" => scan.record(source, kind, &label, value),
                        "cpu ppt" => ppt = Some(ppt.unwrap_or(value).max(value)),
                        _ => {}
                    }
                }
                format!("{value:.1} W")
            }
            "Voltage" if value > 0. && value <= 60. => format!("{value:.3} V"),
            "Current" if (0.0..=5000.).contains(&value) => format!("{value:.2} A"),
            "Clock" if value > 0. && value <= 20000. => format!("{value:.1} MHz"),
            "Control" if (0.0..=100.).contains(&value) => format!("{value:.1} %"),
            "Fan" if fan_id.is_some() => {
                scan.record(source, kind, &label, value);
                format!("{value:.0} RPM")
            }
            _ => continue,
        };
        if source == Source::Cpu && id.starts_with("/intelcpu/0/") {
            intel.record(Source::IntelCpu, kind, &label, value);
        }
        let label = match kind {
            "Voltage" if source == Source::Cpu && id.starts_with("/intelcpu/") => {
                format!("{name} VID")
            }
            "Control" => format!("{} · {name}", tr("控制量", "Control")),
            _ => name.into(),
        };
        rows.push(SensorRow {
            device,
            label,
            value: rendered,
            fan_id,
        });
    }
    let mut readings = scan.finish();
    let gt = intel.finish();
    readings.cpu_power = readings.cpu_power.or(ppt);
    channels.derive(&mut readings);
    (!rows.is_empty()).then(|| Frame {
        at: Instant::now(),
        readings,
        gt_temp: gt.gpu_temp,
        gt_power: gt.gpu_power,
        rows,
        channels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_channels_do_not_offer_multi_fan_configuration() {
        let frame = parse(concat!(
            "Board\tIO\t/fan/0\tFan\tFan #1\t900|",
            "Board\tIO\t/fan/0\tFan\tFan #1\t901"
        ))
        .unwrap();
        assert_eq!(frame.channels.fans.len(), 1);
    }

    #[test]
    fn reads_package_system_and_fans_without_guessing_header_numbers() {
        let f = parse(concat!(
            "CPU\tRyzen\t/amdcpu/0/temperature/0\tTemperature\tCore (Tctl/Tdie)\t44.5|",
            "Board\tNuvoton\t/lpc/0/temperature/2\tTemperature\tSystem\t33|",
            "Board\tNuvoton\t/lpc/0/temperature/3\tTemperature\tAUX 0\t86.5|",
            "Board\tNuvoton\t/lpc/0/temperature/4\tTemperature\tCPU\t36|",
            "Board\tNuvoton\t/lpc/0/fan/2\tFan\tFan #3\t901|",
            "Board\tNuvoton\t/lpc/0/fan/0\tFan\tCPU Fan\t0"
        ))
        .unwrap();
        assert_eq!(f.readings.cpu_temp, Some(44.5));
        assert_eq!(f.readings.system_temp, Some(33.));
        assert_eq!(f.channels.fans.len(), 2);
        assert_eq!(f.channels.fans[1].label, "cpu fan");
        assert_eq!(f.channels.fans[1].rpm, 0.);
        assert_eq!(f.rows[4].fan_id.as_deref(), Some("/lpc/0/fan/2"));
        assert!(parse("CPU\tCPU\t/id\tTemperature\tCore (Tdie)\t0").is_none());
        assert!(parse("Board\tIO\t/id\tFan\tFan #1\t65535").is_none());
        assert!(parse("Board\tIO\t/id\tFan\tFan #1\tNaN").is_none());
        assert!(parse("bad").is_none());
    }

    #[test]
    fn package_power_beats_ppt_and_only_supplements_existing_watts() {
        let ppt = "CPU\tRyzen\t/amdcpu/0/power/5\tPower\tCPU PPT\t45.25";
        let package = "CPU\tRyzen\t/amdcpu/0/power/0\tPower\tPackage\t38.5";
        assert_eq!(parse(ppt).unwrap().readings.cpu_power, Some(45.25));
        for frame in [format!("{ppt}|{package}"), format!("{package}|{ppt}")] {
            let f = parse(&frame).unwrap();
            assert_eq!(f.readings.cpu_power, Some(38.5));
            let mut prior = Readings {
                cpu_power: Some(42.),
                ..Default::default()
            };
            prior.supplement(f.readings);
            assert_eq!(prior.cpu_power, Some(42.));
        }
        let intel = parse("CPU\tIntel\t/id\tPower\tCPU Package\t15").unwrap();
        assert_eq!(intel.rows[0].value, "15.0 W");
        assert_eq!(intel.readings.cpu_power, Some(15.));
        assert!(parse("CPU\tCPU\t/id\tPower\tCPU PPT Limit\t75").is_none());
        for name in ["Core #1 (SMU)", "CPU Cores", "GPU PPT"] {
            let f = parse(&format!("CPU\tCPU\t/id\tPower\t{name}\t75")).unwrap();
            assert_eq!(f.readings.cpu_power, None);
            assert_eq!(f.rows[0].value, "75.0 W");
        }
        for raw in ["NaN", "inf", "0", "-1", "5001"] {
            assert!(parse(&format!("CPU\tCPU\t/id\tPower\tPackage\t{raw}")).is_none());
        }
        let board = parse("Board\tIO\t/id\tPower\tPackage\t80").unwrap();
        assert_eq!(board.readings.cpu_power, None);
    }

    #[test]
    fn detail_channels_keep_units_and_never_invent_fan_speeds() {
        let f = parse(concat!(
            "CPU\tIntel\t/intelcpu/0/voltage/0\tVoltage\tCPU Core\t1.075|",
            "CPU\tIntel\t/intelcpu/0/clock/0\tClock\tBus Speed\t99.8|",
            "Board\tIO\t/id1\tCurrent\tVcore\t4.5|",
            "Board\tIO\t/id2\tControl\tCPU Fan\t75|",
            "Board\tIO\t/id3\tFan\tCPU Fan Target\t1700"
        ))
        .unwrap();
        assert_eq!(f.rows[0].label, "CPU Core VID");
        assert_eq!(
            f.rows.iter().map(|r| r.value.as_str()).collect::<Vec<_>>(),
            ["1.075 V", "99.8 MHz", "4.50 A", "75.0 %"]
        );
        assert!(f.channels.fans.is_empty());
        assert_eq!(f.readings.cpu_fan, None);
        for (kind, raw) in [
            ("Control", "101"),
            ("Clock", "-1"),
            ("Current", "inf"),
            ("Voltage", "NaN"),
        ] {
            assert!(parse(&format!("Board\tIO\t/id\t{kind}\tSensor\t{raw}")).is_none());
        }
    }

    #[test]
    fn cpu_graphics_channels_only_supplement_the_integrated_adapter() {
        let f = parse(concat!(
            "CPU\tIntel\t/intelcpu/0/power/1\tPower\tCPU Graphics\t4.5|",
            "CPU\tIntel\t/intelcpu/0/temperature/3\tTemperature\tGT Cores\t50|",
            "CPU\tIntel\t/intelcpu/0/temperature/4\tTemperature\tCPU Package\t64"
        ))
        .unwrap();
        let gpu = f.for_adapter(true);
        assert_eq!(
            (gpu.cpu_temp, gpu.gpu_temp, gpu.gpu_power),
            (Some(64.), Some(50.), Some(4.5))
        );
        let discrete = f.for_adapter(false);
        assert_eq!((discrete.gpu_temp, discrete.gpu_power), (None, None));
        assert_eq!(gpu.cpu_power, None);
    }
}

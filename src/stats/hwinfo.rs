//! Optional HWiNFO SM2 shared memory. Only copy while holding the writer's mutex.
use super::{
    channels::Channels,
    sensors::{Readings, Scan, Source, assigned_fan, known_igpu, model_key},
};
use crate::{stats::SensorRow, wide};
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0},
    System::{Diagnostics::Debug::ReadProcessMemory, Memory::*, Threading::*},
};

pub(super) fn sample(
    gpu_name: &str,
    rows: Option<&mut Vec<SensorRow>>,
    channels: &mut Channels,
) -> Readings {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    snapshot()
        .and_then(|data| parse_poll(&data, gpu_name, now, rows, channels))
        .unwrap_or_default()
}

fn snapshot() -> Option<Vec<u8>> {
    unsafe {
        let mapping = OpenFileMappingW(FILE_MAP_READ, 0, wide(r"Global\HWiNFO_SENS_SM2").as_ptr());
        if mapping.is_null() {
            return None;
        }
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        CloseHandle(mapping);
        if view.Value.is_null() {
            return None;
        }
        let mut data = None;
        let mutex = OpenMutexW(
            SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE,
            0,
            wide(r"Global\HWiNFO_SM2_MUTEX").as_ptr(),
        );
        if !mutex.is_null() {
            let status = WaitForSingleObject(mutex, 10);
            let mut region = std::mem::zeroed::<MEMORY_BASIC_INFORMATION>();
            if status == WAIT_OBJECT_0
                && VirtualQuery(
                    view.Value,
                    &mut region,
                    size_of::<MEMORY_BASIC_INFORMATION>(),
                ) != 0
            {
                // Copy via Windows so incomplete or inaccessible mappings fail safely.
                let mut buf = vec![0u8; region.RegionSize.min(4 << 20)];
                let mut copied = 0;
                if ReadProcessMemory(
                    GetCurrentProcess(),
                    view.Value,
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                    &mut copied,
                ) != 0
                    && copied == buf.len()
                {
                    data = Some(buf);
                }
            }
            if matches!(status, WAIT_OBJECT_0 | WAIT_ABANDONED) {
                ReleaseMutex(mutex);
            }
            CloseHandle(mutex);
        }
        UnmapViewOfFile(view);
        data
    }
}

fn word(data: &[u8], offset: usize) -> Option<usize> {
    Some(u32::from_le_bytes(data.get(offset..offset + 4)?.try_into().ok()?) as usize)
}

fn terminated(field: &[u8]) -> &[u8] {
    let end = field.iter().position(|&c| c == 0).unwrap_or(field.len());
    &field[..end]
}

fn string(field: &[u8]) -> String {
    String::from_utf8_lossy(terminated(field))
        .trim()
        .to_ascii_lowercase()
}

const MAX_CHANNELS: usize = 1024;

// Prefer the original, case-preserving name. Fall back to the UTF-8 display
// name if the original uses an unrepresentable local code page.
fn display_name(record: &[u8], start: usize, utf8: usize) -> String {
    let original = &record[start..start + 128];
    let local = &record[start + 128..start + 256];
    let name = [
        original,
        record.get(utf8..utf8 + 128).unwrap_or_default(),
        local,
    ]
    .into_iter()
    .filter_map(|s| std::str::from_utf8(terminated(s)).ok())
    .map(str::trim)
    .find(|s| !s.is_empty());
    if let Some(name) = name {
        return name.replace(char::is_control, " ");
    }
    // Older layouts lack a UTF-8 field. Keep the readable parts even if a
    // symbol in the local code page (e.g. a trademark) cannot be decoded.
    String::from_utf8_lossy(terminated(original))
        .trim()
        .replace(char::is_control, " ")
}

fn unit_bytes(row: &[u8]) -> &[u8] {
    row.get(444..460)
        .filter(|u| u[0] != 0)
        .unwrap_or(&row[268..284])
}

fn channel(groups: &std::slice::ChunksExact<'_, u8>, row: &[u8]) -> Option<SensorRow> {
    if word(row, 0)? == 0 {
        return None; // SENSOR_TYPE_NONE
    }
    let group = groups.clone().nth(word(row, 4)?)?;
    let n = f64::from_le_bytes(row[284..292].try_into().ok()?);
    if !n.is_finite() || n.abs() > f32::MAX as f64 {
        return None;
    }
    let device = display_name(group, 8, 264);
    let label = display_name(row, 12, 316);
    if device.is_empty() || label.is_empty() {
        return None;
    }
    let bytes = terminated(unit_bytes(row));
    let unit = match std::str::from_utf8(bytes) {
        Ok(s) => s.trim().replace(char::is_control, " "),
        // Legacy ANSI units may include single-byte ° and µ.
        Err(_) => bytes
            .iter()
            .copied()
            .map(char::from)
            .filter(|c| !c.is_control())
            .collect(),
    };
    let mut value = if n == 0. {
        "0".to_owned()
    } else if (0.001..1e12).contains(&n.abs()) {
        format!("{n:.3}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    } else {
        format!("{n:.3e}")
    };
    if !unit.is_empty() {
        value.push(' ');
        value.push_str(&unit);
    }
    Some(SensorRow {
        fan_id: None,
        device,
        label,
        value,
    })
}

// Motherboard groups frequently use the board model followed by the
// monitoring chip or embedded controller, rather than "Motherboard".
fn board(group: &str) -> bool {
    matches!(
        group,
        "system" | "system sensors" | "acpi" | "acpi thermal zones" | "acpi thermal zone"
    ) || group
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| {
            matches!(
                part,
                "board"
                    | "motherboard"
                    | "mainboard"
                    | "nuvoton"
                    | "ite"
                    | "fintek"
                    | "winbond"
                    | "ec"
                    | "lpc"
                    | "dptf"
                    | "esif"
                    | "superio"
            )
        })
        || group.contains("embedded controller")
        || group.contains("super i/o")
}

// SM2 uses packed little-endian records. Version 2 appends UTF-8 display
// strings, so use the declared strides and the original English names.
fn parse_poll(
    data: &[u8],
    gpu_name: &str,
    now: u64,
    inventory: Option<&mut Vec<SensorRow>>,
    channels: &mut Channels,
) -> Option<Readings> {
    if !matches!(data.get(..4)?, b"SiWH" | b"HWiS") || !matches!(word(data, 4)?, 1 | 2) {
        return None;
    }
    let poll = u64::from_le_bytes(data.get(12..20)?.try_into().ok()?);
    if poll > now.saturating_add(2) || now.saturating_sub(poll) > 15 {
        return None;
    }
    let section = |offset, min_size, start| {
        let base = word(data, offset)?;
        let size = word(data, offset + 4)?;
        let count = word(data, offset + 8)?;
        if base < start || size < min_size {
            return None;
        }
        let end = base.checked_add(size.checked_mul(count)?)?;
        Some((data.get(base..end)?.chunks_exact(size), end))
    };
    let header = if word(data, 8)? == 0 { 44 } else { 48 };
    let (groups, end) = section(20, 264, header)?;
    let (rows, _) = section(32, 316, end)?;
    let raw_groups = groups.clone();
    let mut poll = Channels::default();
    let inventory = inventory.map(|out| (out, groups.clone(), rows.clone()));
    let groups: Vec<_> = groups.map(|g| string(&g[8..136])).collect();
    let key = model_key(gpu_name);
    let is_gpu = |group: &str| {
        ["gpu [#", "igpu [#", "dgpu [#"]
            .iter()
            .any(|prefix| group.starts_with(prefix))
    };
    // Some drivers append a board partner's name after a second colon.
    let models = groups
        .iter()
        .enumerate()
        .filter(|(_, name)| is_gpu(name))
        .map(|(i, name)| (i, model_key(name.split(':').nth(1).unwrap_or(""))))
        .collect::<Vec<_>>();
    let mut cards = models
        .iter()
        .filter(|(_, model)| !key.is_empty() && model == &key);
    let gpu = cards
        .next()
        .map(|(i, _)| *i)
        .filter(|_| cards.next().is_none());
    let intel_gt = match gpu {
        Some(i) => {
            !groups[i].starts_with("dgpu ")
                && (known_igpu(&key)
                    || (groups[i].starts_with("igpu ") && groups[i].contains("intel")))
        }
        None => {
            known_igpu(&key)
                && !models
                    .iter()
                    .any(|(i, k)| known_igpu(k) || groups[*i].starts_with("igpu "))
        }
    };
    let mut scan = Scan::new(intel_gt);
    let sources: Vec<_> = groups
        .iter()
        .enumerate()
        .map(|(i, group)| {
            if group.starts_with("cpu [#0]") {
                Some(if group.contains("intel") {
                    Source::IntelCpu
                } else {
                    Source::Cpu
                })
            } else if gpu == Some(i) {
                Some(Source::Gpu)
            } else if !is_gpu(group) && !group.starts_with("cpu [#") && board(group) {
                Some(Source::Board)
            } else {
                None
            }
        })
        .collect();
    for row in rows {
        let kind = word(row, 0)?;
        if !matches!(kind, 1 | 3 | 5) {
            continue;
        }
        let index = word(row, 4)?;
        let source = match *sources.get(index)? {
            Some(source) => source,
            // An OEM group may be named only by its model. Keep its RPM
            // channels available without promoting unrelated temperatures.
            None if kind == 3
                && !is_gpu(&groups[index])
                && !groups[index].starts_with("cpu [#") =>
            {
                Source::Board
            }
            None => continue,
        };
        let label = string(&row[12..140]);
        // v2 supplies a UTF-8 unit. v1 may encode the degree sign as ANSI 0xb0.
        let unit = unit_bytes(row);
        let unit = string(unit.strip_prefix(&[0xb0]).unwrap_or(unit));
        let mut v = f64::from_le_bytes(row[284..292].try_into().ok()?) as f32;
        let kind = match kind {
            1 => {
                match unit.as_str() {
                    "c" | "°c" | "℃" => {}
                    "f" | "°f" | "℉" => v = (v - 32.) / 1.8,
                    _ => continue,
                }
                "Temperature"
            }
            3 if unit == "rpm" => "Fan",
            5 => {
                match unit.as_str() {
                    "w" => {}
                    "mw" => v /= 1000.,
                    _ => continue,
                }
                "Power"
            }
            _ => continue,
        };
        let id = if kind == "Fan" || (kind == "Temperature" && source == Source::Board) {
            let group = raw_groups.clone().nth(index)?;
            // The group index changes when hardware is added. SM2 exposes a
            // stable sensor ID + instance and a reading ID within that group.
            let key = format!(
                "/hwinfo/{:x}/{}/{}",
                word(group, 0)?,
                word(group, 4)?,
                word(row, 8)?
            );
            let device = format!("HWiNFO · {}", display_name(group, 8, 264));
            poll.add(source, &device, &key, kind, &display_name(row, 12, 316), v)
        } else {
            None
        };
        if !assigned_fan(kind, &id) {
            scan.record(source, kind, &label, v);
        }
    }
    // No inventory is published if validation of a subsequent record failed.
    // The cap applies only to the list, never to the primary sensor scan.
    if let Some((out, groups, rows)) = inventory {
        out.extend(
            rows.filter_map(|row| channel(&groups, row))
                .take(MAX_CHANNELS),
        );
    }
    channels.append(poll);
    Some(scan.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(
        data: &[u8],
        gpu: &str,
        now: u64,
        rows: Option<&mut Vec<SensorRow>>,
    ) -> Option<Readings> {
        parse_poll(data, gpu, now, rows, &mut Channels::default())
    }

    fn mapping(groups: &[&str], rows: &[(u8, u8, &str, &str, f64)]) -> Vec<u8> {
        let start = 48 + groups.len() * 392;
        let mut data = vec![0; start + rows.len() * 460];
        data[..4].copy_from_slice(b"SiWH");
        data[4] = 2;
        data[8] = 1;
        data[12] = 100;
        for (i, n) in [
            48u32,
            392,
            groups.len() as u32,
            start as u32,
            460,
            rows.len() as u32,
        ]
        .into_iter()
        .enumerate()
        {
            data[20 + 4 * i..24 + 4 * i].copy_from_slice(&n.to_le_bytes());
        }
        for (i, group) in groups.iter().enumerate() {
            let start = 48 + i * 392 + 8;
            data[start..start + group.len()].copy_from_slice(group.as_bytes());
        }
        for (row, &(group, kind, name, unit, value)) in
            data[start..].chunks_exact_mut(460).zip(rows)
        {
            row[0] = kind;
            row[4] = group;
            row[12..12 + name.len()].copy_from_slice(name.as_bytes());
            row[268..268 + unit.len()].copy_from_slice(unit.as_bytes());
            row[284..292].copy_from_slice(&value.to_le_bytes());
        }
        data
    }

    fn fixture() -> Vec<u8> {
        let groups = ["CPU [#0]: AMD", "iGPU [#0]: Intel(R) UHD Graphics", "Board"];
        let rows = [
            (0, 1, "CPU Package", "°F", 122f64),
            (0, 5, "CPU Package Power", "W", 32.5),
            (2, 3, "CPU Fan", "RPM", 1150.),
            (2, 3, "Chassis Fan", "RPM", 2000.),
            (1, 1, "GPU Temperature", "°C", 49.),
            (1, 3, "GPU Fan", "RPM", 0.),
            (1, 5, "GPU Power", "W", 5.),
            (1, 3, "GPU Fan", "%", 63.),
        ];
        mapping(&groups, &rows)
    }

    #[test]
    fn respects_units_and_adapter() {
        let data = fixture();
        let v = parse(&data, "Intel UHD Graphics", 103, None).unwrap();
        assert_eq!(
            (v.cpu_temp, v.cpu_power, v.cpu_fan),
            (Some(50.), Some(32.5), Some(1150.))
        );
        assert_eq!(
            (v.gpu_temp, v.gpu_power, v.gpu_fan),
            (Some(49.), Some(5.), Some(0.))
        );
        assert_eq!(parse(&data, "Other GPU", 103, None).unwrap().gpu_fan, None);
        assert_eq!(v.system_fan, Some(2000.));
    }

    #[test]
    fn intel_gt_fallback_requires_the_selected_integrated_gpu() {
        let groups = [
            "CPU [#0]: Intel Core i7: Enhanced",
            "iGPU [#0]: Intel(R) UHD Graphics 770",
            "GPU [#1]: NVIDIA GeForce RTX 3070: MSI",
        ];
        let rows = [
            (0, 1, "GT Cores", "°C", 49.),
            (0, 5, "GT Cores Power", "mW", 2125.),
            (0, 1, "Core 0", "°C", 42.),
            (0, 1, "P-core 1", "°C", 51.),
            (0, 1, "Core 1 Distance to TjMAX", "°C", 75.),
            (1, 1, "GPU Hot Spot Temperature", "°C", 96.),
            (2, 3, "GPU Fan 2", "RPM", 1430.),
        ];
        let data = mapping(&groups, &rows);
        let v = parse(&data, "Intel UHD Graphics 770", 101, None).unwrap();
        assert_eq!(
            (v.cpu_temp, v.gpu_temp, v.gpu_power),
            (Some(51.), Some(49.), Some(2.125))
        );
        assert_eq!(v.gpu_fan, None);
        let v = parse(&data, "GeForce RTX 3070", 101, None).unwrap();
        assert_eq!(
            (v.gpu_temp, v.gpu_power, v.gpu_fan),
            (None, None, Some(1430.))
        );
        let duplicate = mapping(
            &[groups[0], groups[1], "iGPU [#1]: UHD Graphics 770"],
            &rows,
        );
        let v = parse(&duplicate, "UHD Graphics 770", 101, None).unwrap();
        assert_eq!((v.gpu_temp, v.gpu_power, v.gpu_fan), (None, None, None));
    }

    #[test]
    fn motherboard_channels_respect_units_and_identity() {
        let data = mapping(
            &[
                "MSI (Nuvoton NCT6798D)",
                "S.M.A.R.T.: Disk",
                "GPU [#0]: RTX",
            ],
            &[
                (0, 1, "CPU (PECI)", "°F", 140.),
                (0, 1, "CPU", "°C", 72.),
                (0, 1, "Motherboard", "°C", 37.),
                (0, 1, "System #2", "°C", 53.),
                (0, 1, "CPU VRM", "°C", 87.),
                (0, 3, "CPU_FAN2", "RPM", 1275.),
                (0, 3, "CPU Pump", "RPM", 3600.),
                (0, 3, "SYS_FAN1", "RPM", 0.),
                (0, 3, "Chassis Fan", "%", 75.),
                (1, 1, "System", "°C", 80.),
                (2, 3, "CPU Fan", "RPM", 3200.),
            ],
        );
        let v = parse(&data, "RTX", 101, None).unwrap();
        assert_eq!((v.cpu_temp, v.system_temp), (Some(60.), Some(37.)));
        assert_eq!(
            (v.cpu_fan, v.system_fan, v.gpu_fan),
            (Some(1275.), Some(0.), None)
        );
    }

    #[test]
    fn amd_chiplet_temperature_stays_with_its_cpu() {
        let mut data = fixture();
        let row = &mut data[48 + 3 * 392..];
        let label = b"CPU CCD1 (Tdie)";
        row[12..12 + label.len()].copy_from_slice(label);
        assert_eq!(parse(&data, "", 101, None).unwrap().cpu_temp, Some(50.));
        data[48 + 3 * 392 + 4] = 2; // Same label under the motherboard
        assert_eq!(parse(&data, "", 101, None).unwrap().cpu_temp, None);
    }

    #[test]
    fn inventory_preserves_raw_units_case_and_other_devices() {
        let cpu = "CPU [#0]: Intel Core i7-13620H: Enhanced";
        let data = mapping(
            &[cpu, "GPU [#0]: Intel(R) UHD Graphics", "S.M.A.R.T.: NVMe"],
            &[
                (0, 1, "CPU Package", "°F", 122.),
                (0, 1, "GT Cores", "°C", 48.),
                (0, 5, "GT Cores Power", "mW", 2230.),
                (0, 2, "Core VIDs", "V", 0.945),
                (1, 6, "GPU Clock", "MHz", 1150.),
                (2, 7, "Drive Remaining Life", "%", 99.),
                (2, 8, "Read Errors", "", 0.),
                (2, 8, "Unavailable", "MB", f64::NAN),
                (2, 0, "Unused", "", 123.),
            ],
        );
        let mut rows = Vec::new();
        let v = parse(&data, "Intel UHD Graphics", 102, Some(&mut rows)).unwrap();
        assert_eq!(
            (v.cpu_temp, v.gpu_temp, v.gpu_power),
            (Some(50.), Some(48.), Some(2.23))
        );
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[0].device, cpu);
        assert_eq!(rows[0].value, "122 °F");
        assert_eq!(rows[2].value, "2230 mW");
        assert_eq!(rows[3].label, "Core VIDs");
        assert_eq!(rows[3].value, "0.945 V");
        assert_eq!(rows[4].value, "1150 MHz");
        assert_eq!(rows[5].device, "S.M.A.R.T.: NVMe");
        assert_eq!(rows[6].value, "0");
    }

    #[test]
    fn inventory_supports_legacy_units_and_utf8_fallback_names() {
        let mut data = mapping(&["Board"], &[(0, 1, "", " C", 32.)]);
        let row = &mut data[48 + 392..];
        row[268] = 0xb0;
        let name = "主板温度".as_bytes();
        row[316..316 + name.len()].copy_from_slice(name);
        let mut rows = Vec::new();
        parse(&data, "", 101, Some(&mut rows)).unwrap();
        assert_eq!(rows[0].label, "主板温度");
        assert_eq!(rows[0].value, "32 °C");
    }

    #[test]
    fn inventory_limit_does_not_hide_a_late_package_sensor() {
        let mut source = vec![(0, 6, "Clock", "MHz", 1600.); MAX_CHANNELS + 1];
        source.push((0, 1, "CPU Package", "°C", 64.));
        let data = mapping(&["CPU [#0]: Intel"], &source);
        let mut rows = Vec::new();
        let v = parse(&data, "", 101, Some(&mut rows)).unwrap();
        assert_eq!(rows.len(), MAX_CHANNELS);
        assert_eq!(v.cpu_temp, Some(64.));
    }

    #[test]
    fn rejects_stale_truncated_and_corrupt_mappings() {
        let mut data = fixture();
        let mut rows = Vec::new();
        assert!(parse(&data, "", 140, Some(&mut rows)).is_none());
        assert!(parse(&data[..data.len() - 1], "", 101, Some(&mut rows)).is_none());
        let last = data.len() - 460;
        data[last + 4] = 42; // invalid group after otherwise valid readings
        assert!(parse(&data, "", 101, Some(&mut rows)).is_none());
        data[36..44].fill(255);
        assert!(parse(&data, "", 101, Some(&mut rows)).is_none());
        assert!(rows.is_empty());
    }
}

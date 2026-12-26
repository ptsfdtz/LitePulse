//! Read an existing ESP32 Hardware Monitor v1 sample without starting its agent.
use std::{
    fs::File,
    io::Read,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MAX_AGE: Duration = Duration::from_secs(35);
const MAX_BYTES: u64 = 256;

pub(super) fn cpu_temperature() -> Option<f32> {
    let root = PathBuf::from(std::env::var_os("ProgramData")?);
    if !root.is_absolute() {
        return None;
    }
    let file = File::open(root.join(r"ESP32HardwareMonitor\temperature.txt")).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    read_sample(file, metadata.modified().ok()?, SystemTime::now())
}

fn read_sample(file: impl Read, modified: SystemTime, now: SystemTime) -> Option<f32> {
    if now.duration_since(modified).ok()? > MAX_AGE {
        return None;
    }
    let mut line = String::new();
    let bytes = file.take(MAX_BYTES + 1).read_to_string(&mut line).ok()?;
    if bytes as u64 > MAX_BYTES {
        return None;
    }
    let (stamp, values) = line
        .trim_end_matches(['\r', '\n'])
        .strip_prefix("VERSION=1;TIMESTAMP=")?
        .split_once(";CPU_TEMP=")?;
    let age = now
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs()
        .checked_sub(stamp.parse().ok()?)?;
    if age > MAX_AGE.as_secs() {
        return None;
    }
    // The agent writes integer degrees or NA independently for each device.
    let (cpu, gpu) = values.split_once(";GPU_TEMP=")?;
    if gpu != "NA" && gpu.parse::<u8>().is_err() {
        return None;
    }
    let degrees = cpu.parse::<u8>().ok()?;
    (1..150).contains(&degrees).then_some(f32::from(degrees))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(line: &str, modified: u64) -> Option<f32> {
        let at = |s| UNIX_EPOCH + Duration::from_secs(s);
        read_sample(line.as_bytes(), at(modified), at(100))
    }

    #[test]
    fn requires_fresh_file_and_measurement() {
        let line = "VERSION=1;TIMESTAMP=65;CPU_TEMP=46;GPU_TEMP=53\r\n";
        assert_eq!(sample(line, 65), Some(46.0));
        assert_eq!(sample(line, 64), None);
        assert_eq!(sample(line, 101), None);
        assert_eq!(sample(&line.replace("65", "64"), 100), None);
        assert_eq!(sample(&line.replace("65", "101"), 100), None);
    }

    #[test]
    fn accepts_only_cpu_from_a_single_v1_record() {
        let line = "VERSION=1;TIMESTAMP=100;CPU_TEMP=46;GPU_TEMP=NA";
        assert_eq!(sample(line, 100), Some(46.0));
        for value in ["NA", "0", "150", "-1", "NaN", "46;CPU_TEMP=53"] {
            let bad = format!("VERSION=1;TIMESTAMP=100;CPU_TEMP={value};GPU_TEMP=53");
            assert_eq!(sample(&bad, 100), None);
        }
        assert_eq!(sample(&line.replace("VERSION=1", "VERSION=2"), 100), None);
        assert_eq!(sample(&format!("{line}\n{line}"), 100), None);
        assert_eq!(sample(&format!("{line}{}", "\n".repeat(256)), 100), None);
    }
}

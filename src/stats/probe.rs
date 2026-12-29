//! Windows x64. The primary widget starts the sensor worker by default.
//! Only the worker requests elevation, and the widget receives readings only.
use super::{
    Readings,
    channels::Channels,
    fans, frames,
    sensors::{Scan, Source, fan_role, known_igpu, model_key},
};
use crate::tr;
use crate::{stats::SensorRow, wide};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::{null, null_mut},
    sync::{LazyLock, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::System::Com::CoCreateGuid;
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::{
        CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, OPEN_EXISTING, PIPE_ACCESS_INBOUND,
        SECURITY_ANONYMOUS, SECURITY_SQOS_PRESENT,
    },
    System::{Pipes::*, Registry::*, Threading::*},
    UI::Shell::*,
};

const HELPER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/LitePulse.Sensors.exe"));
const FRAME_LIMIT: usize = 196608;
const MAX_AGE: Duration = Duration::from_secs(3);

struct Frame {
    at: Instant,
    readings: Readings,
    // The selected adapter is only known when the widget consumes the frame.
    gt_temp: Option<f32>,
    gt_power: Option<f32>,
    rows: Vec<SensorRow>,
    channels: Channels,
}

impl Frame {
    fn for_adapter(&self, igpu: bool) -> Readings {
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

fn parse(frame: &str) -> Option<Frame> {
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

pub(crate) fn builtin_prefix() -> &'static str {
    tr("内置 · ", "Built-in · ")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Starting,
    NeedsAuthorization,
    Failed(&'static str),
}

enum Session {
    Unavailable(Status),
    Live(Box<Frame>),
}

impl Session {
    fn begin_retry(&mut self) -> bool {
        // Only a cancelled launch is safe to repeat. The frame relay can
        // still be running after an authorized sensor provider fails.
        if !matches!(self, Self::Unavailable(Status::NeedsAuthorization)) {
            return false;
        }
        *self = Self::Unavailable(Status::Starting);
        true
    }
}

static SESSION: Mutex<Session> = Mutex::new(Session::Unavailable(Status::Starting));
static PAWN: LazyLock<bool> = LazyLock::new(|| unsafe {
    let mut key = null_mut();
    let path = wide(r"SYSTEM\CurrentControlSet\Services\PawnIO");
    if RegOpenKeyExW(
        HKEY_LOCAL_MACHINE,
        path.as_ptr(),
        0,
        KEY_QUERY_VALUE,
        &mut key,
    ) != 0
    {
        return false;
    }
    RegCloseKey(key);
    true
});

// Built-in and optional monitor channels are published together for Settings.
static SELECTABLE: Mutex<Option<(Instant, Vec<SensorRow>)>> = Mutex::new(None);

pub(crate) fn has_channels() -> bool {
    SELECTABLE
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|(at, rows)| at.elapsed() < MAX_AGE && !rows.is_empty())
}

pub(crate) fn status() -> Option<Status> {
    match &*SESSION.lock().unwrap() {
        Session::Unavailable(status) => Some(*status),
        Session::Live(f) if f.at.elapsed() < MAX_AGE => None,
        Session::Live(_) => Some(Status::Starting),
    }
}

fn fan_rows(at: Instant, rows: &[SensorRow]) -> Vec<SensorRow> {
    if at.elapsed() >= MAX_AGE {
        return Vec::new();
    }
    let mut rows = rows.to_vec();
    rows.sort_by(|a, b| a.fan_id.cmp(&b.fan_id));
    rows.dedup_by(|a, b| a.fan_id == b.fan_id);
    rows
}

pub(crate) fn fan_channels() -> Vec<SensorRow> {
    SELECTABLE
        .lock()
        .unwrap()
        .as_ref()
        .map(|(at, rows)| fan_rows(*at, rows))
        .unwrap_or_default()
}

// If no case header was resolved, retain access to the raw active speeds.
pub(crate) fn board_fans() -> Option<String> {
    let state = SESSION.lock().unwrap();
    let Session::Live(frame) = &*state else {
        return None;
    };
    if frame.at.elapsed() >= MAX_AGE {
        return None;
    }
    let mut active = frame.channels.fans.iter().filter(|fan| {
        fan.source == Source::Board && fan.rpm > 0. && fan_role(fan.source, &fan.label).is_none()
    });
    let first = active.next()?.rpm;
    Some(match active.next() {
        None => format!("{first:.0} RPM"),
        Some(second) => match active.count() {
            0 => format!("{first:.0} / {:.0} RPM", second.rpm),
            more => format!("{} {}", more + 2, tr("路运转", "fans running")),
        },
    })
}

fn stopped(result: io::Result<()>) -> Status {
    match result {
        Err(e) if e.raw_os_error() == Some(ERROR_CANCELLED as i32) => Status::NeedsAuthorization,
        _ if *PAWN => Status::Failed(tr(
            "PawnIO 未返回读数，请检查驱动和权限",
            "No PawnIO data. Check driver and permissions.",
        )),
        _ => Status::Failed(tr(
            "HAWK 未返回读数，请检查硬件和权限",
            "No HAWK data. Check hardware and permissions.",
        )),
    }
}

// The primary widget makes one automatic attempt after acquiring the instance lock.
pub(crate) fn start_on_launch() {
    thread::spawn(|| {
        let status = stopped(stream(false));
        if report_requested() {
            let _ = writeln!(io::stderr(), "LitePulse sensors: {status:?}");
        }
        *SESSION.lock().unwrap() = Session::Unavailable(status);
    });
}

fn report_requested() -> bool {
    std::env::args_os().any(|arg| arg == "--sensor-report")
}

pub(crate) fn retry_authorization() {
    if SESSION.lock().unwrap().begin_retry() {
        start_on_launch();
    }
}

pub(super) fn supplement(
    readings: &mut Readings,
    gpu: &str,
    rows: Option<&mut Vec<SensorRow>>,
    mut channels: Channels,
) {
    channels.derive(readings);
    let igpu = known_igpu(&model_key(gpu));
    let state = SESSION.lock().unwrap();
    if let Session::Live(f) = &*state
        && f.at.elapsed() < MAX_AGE
    {
        readings.supplement(f.for_adapter(igpu));
        channels.include_builtin(&f.channels, rows, &f.rows);
    }
    drop(state);
    // An OEM dGPU fan should not be attributed to an integrated adapter.
    let gpu_fan = readings.gpu_fan;
    fans::apply(readings, &channels.fans, &channels.temperatures);
    if (gpu.is_empty() || igpu) && !fans::assignments().gpu_selected() {
        readings.gpu_fan = gpu_fan;
    }
    *SELECTABLE.lock().unwrap() = Some((Instant::now(), channels.rows));
}

fn guid() -> io::Result<String> {
    let id = unsafe { CoCreateGuid() }.map_err(io::Error::other)?;
    Ok(format!("{:032x}", id.to_u128()))
}

fn server(id: &str) -> io::Result<File> {
    let name = wide(&format!(r"\\.\pipe\LitePulse-{id}"));
    let h = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            FRAME_LIMIT as u32,
            0,
            null(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_handle(h) })
}

fn launch(id: &str, relay: bool, check: bool) -> io::Result<OwnedHandle> {
    // Ask Windows to elevate this exact LitePulse executable, never a file
    // extracted into a user-writable directory. No startup task or service.
    let exe: Vec<u16> = std::env::current_exe()?
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let mode = if check {
        "pawnio-test"
    } else if *PAWN {
        "pawnio"
    } else {
        "hawk"
    };
    let flag = if relay { " --frames" } else { "" };
    let args = wide(&format!("--sensor-worker {mode} {id}{flag}"));
    let verb = wide("runas");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: verb.as_ptr(),
        lpFile: exe.as_ptr(),
        lpParameters: args.as_ptr(),
        ..unsafe { std::mem::zeroed() }
    };
    if unsafe { ShellExecuteExW(&mut info) } == 0 || info.hProcess.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(info.hProcess) })
}

fn stream(check: bool) -> io::Result<()> {
    let id = guid()?;
    let mut pipe = server(&id)?;
    // The PawnIO-only check never requests tracing. A failure to open
    // the optional frame channel must not disable hardware monitoring.
    let relay = if check {
        None
    } else {
        server(&format!("{id}-frames")).ok()
    };
    let process = launch(&id, relay.is_some(), check)?;
    if let Some(mut output) = relay {
        thread::spawn(move || {
            let _ = frames::receive(&mut output, &id);
        });
    }
    let result = receive(&mut pipe, &process, check);
    // Closing the only reader makes the probe leave its sampling loop and
    // dispose the hardware session, including on widget termination.
    drop(pipe);
    // A live ETW relay can outlast a failed sensor provider. It terminates
    // when the widget closes its reader, independently of the sensor pipe.
    if !check {
        return result.map(|_| ());
    }
    let handle = process.as_raw_handle();
    if unsafe { WaitForSingleObject(handle, 5000) } != WAIT_OBJECT_0 {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Sensor worker is still shutting down",
        ));
    }
    let frames = result?;
    let mut code = 0;
    if unsafe { GetExitCodeProcess(handle, &mut code) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if frames != 3 || code != 0 {
        return Err(io::Error::other(format!(
            "Received {frames}/3 samples. Worker status: {code}"
        )));
    }
    Ok(())
}

fn receive(pipe: &mut File, process: &OwnedHandle, check: bool) -> io::Result<usize> {
    let report = !check && report_requested();
    let mut pending = Vec::new();
    let mut last = Instant::now();
    let mut chunk = [0; 8192];
    // A named pipe server is already listening at creation. PIPE_NOWAIT
    // bounds the wait even when the worker fails before connecting.
    let mut frames = 0;
    'session: loop {
        if last.elapsed().as_secs() >= 15 {
            break;
        }
        if unsafe { WaitForSingleObject(process.as_raw_handle(), 150) } != WAIT_TIMEOUT {
            break;
        }
        loop {
            let n = match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e)
                    if matches!(
                        e.raw_os_error().map(|code| code as u32),
                        Some(ERROR_NO_DATA | ERROR_PIPE_LISTENING)
                    ) =>
                {
                    break;
                }
                Err(e) => return Err(e),
            };
            pending.extend_from_slice(&chunk[..n]);
            while let Some(end) = pending.iter().position(|&b| b == b'\n') {
                let text = std::str::from_utf8(&pending[..end])
                    .unwrap_or("")
                    .trim_end_matches('\r');
                if let Some(f) = parse(text) {
                    if check {
                        let mut resolved = f.readings;
                        fans::apply(&mut resolved, &f.channels.fans, &f.channels.temperatures);
                        for row in &f.rows {
                            println!("{}\t{}\t{}", row.device, row.label, row.value);
                        }
                        if !f.channels.fans.is_empty()
                            || resolved.cpu_fan.is_some()
                            || resolved.gpu_fan.is_some()
                        {
                            println!(
                                "Resolved RPM: CPU {:?}, GPU {:?}, case {:?}",
                                resolved.cpu_fan, resolved.gpu_fan, resolved.system_fan
                            );
                        }
                        frames += 1;
                        if frames == 3 {
                            break 'session;
                        }
                    } else {
                        if report && frames < 3 {
                            let _ = writeln!(io::stderr(), "LitePulse sensors: {:?}", f.readings);
                            let _ =
                                writeln!(io::stderr(), "Fan channels: {}", f.channels.fans.len());
                            for row in &f.rows {
                                let _ = writeln!(
                                    io::stderr(),
                                    "{}\t{}\t{}",
                                    row.device,
                                    row.label,
                                    row.value
                                );
                            }
                            frames += 1;
                        }
                        *SESSION.lock().unwrap() = Session::Live(Box::new(f));
                    }
                    last = Instant::now();
                }
                pending.drain(..=end);
            }
            if pending.len() > FRAME_LIMIT {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
    }
    Ok(frames)
}

// Never allow the named pipe server to impersonate the elevated writer.
fn relay_frames(id: &str) -> io::Result<()> {
    let path = wide(&format!(r"\\.\pipe\LitePulse-{id}-frames"));
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_WRITE,
            0,
            null(),
            OPEN_EXISTING,
            SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
            null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    frames::serve(unsafe { File::from_raw_handle(handle) }, id)
}

fn run_helper(base: &Path, mode: &str, id: &str) -> io::Result<i32> {
    // Use a fresh directory under an administrator-controlled parent. The
    // CLR must never resolve an adjacent untrusted DLL or application config.
    let dir = base.join(format!("LitePulse-{}", guid()?));
    fs::create_dir(&dir)?;
    let exe = dir.join("LitePulse.Sensors.exe");
    let result = (|| {
        fs::write(&exe, HELPER)?;
        let status = Command::new(&exe)
            .args([mode, id])
            .current_dir(&dir)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        Ok(status.code().unwrap_or(1))
    })();
    let _ = fs::remove_file(exe);
    let _ = fs::remove_dir(dir);
    result
}

pub(crate) fn worker_entry() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    match args.next()?.to_str()? {
        "--sensor-notices" => {
            print!("{}", include_str!("../../windows-sensors/NOTICES.txt"));
            return Some(0);
        }
        "--check-pawnio" if args.next().is_none() => {
            if !*PAWN {
                eprintln!("PawnIO is not installed.");
                return Some(1);
            }
            if let Err(e) = stream(true) {
                eprintln!("LitePulse: {e}");
                return Some(1);
            }
            return Some(0);
        }
        "--sensor-worker" => (),
        _ => return None,
    }
    let mode = args.next().unwrap_or_default();
    let id = args.next().unwrap_or_default();
    let relay = match args.next() {
        None => false,
        Some(arg) if arg == "--frames" => true,
        _ => return Some(2),
    };
    let (Some(mode @ ("pawnio" | "hawk" | "pawnio-test")), Some(id)) = (mode.to_str(), id.to_str())
    else {
        return Some(2);
    };
    if args.next().is_some()
        || id.len() != 32
        || !id.bytes().all(|b| b.is_ascii_hexdigit())
        || unsafe { IsUserAnAdmin() } == 0
    {
        return Some(2);
    }
    let mut path = [0u16; 260];
    if unsafe {
        SHGetFolderPathW(
            null_mut(),
            CSIDL_PROGRAM_FILES as i32,
            null_mut(),
            0,
            path.as_mut_ptr(),
        )
    } != 0
    {
        return Some(1);
    }
    let n = path.iter().position(|&x| x == 0).unwrap_or(path.len());
    let base = PathBuf::from(OsString::from_wide(&path[..n]));
    if !base.is_absolute() {
        return Some(1);
    }
    let relay = relay.then(|| {
        let id = id.to_owned();
        thread::spawn(move || relay_frames(&id))
    });
    let code = run_helper(&base, mode, id).unwrap_or(1);
    if let Some(thread) = relay {
        let _ = thread.join();
    }
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_cancelled_launch_allows_one_manual_retry() {
        let cancelled = || stopped(Err(io::Error::from_raw_os_error(ERROR_CANCELLED as i32)));
        let mut session = Session::Unavailable(cancelled());
        assert!(session.begin_retry());
        assert!(matches!(session, Session::Unavailable(Status::Starting)));
        assert!(!session.begin_retry());
        session = Session::Unavailable(cancelled());
        assert!(session.begin_retry());

        for exit in [Ok(()), Err(io::ErrorKind::BrokenPipe.into())] {
            assert!(!Session::Unavailable(stopped(exit)).begin_retry());
        }
        let frame =
            parse("CPU\tIntel\t/intelcpu/0/temperature/16\tTemperature\tCPU Package\t54").unwrap();
        assert_eq!(frame.readings.cpu_temp, Some(54.));
        assert!(!Session::Live(Box::new(frame)).begin_retry());
    }

    #[test]
    fn settings_list_only_fresh_unique_channels_and_keep_stopped_fans() {
        let frame = parse(concat!(
            "Board\tIO\t/temperature/0\tTemperature\tSystem\t36|",
            "Board\tIO\t/fan/1\tFan\tFan #2\t1255|",
            "Board\tIO\t/fan/0\tFan\tFan #1\t0|",
            "Board\tIO\t/fan/1\tFan\tFan #2\t1255"
        ))
        .unwrap();
        let rows = fan_rows(frame.at, &frame.channels.rows);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].value, "0 RPM");
        assert_eq!(rows[1].label, "Fan #2");
        assert_eq!(rows[1].value, "1255 RPM");
        assert_eq!(rows[2].fan_id.as_deref(), Some("temp:/temperature/0"));
        assert!(fan_rows(frame.at - MAX_AGE, &rows).is_empty());
    }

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

    #[test]
    fn packed_helper_can_load_and_connect_without_elevation() {
        let id = guid().unwrap();
        let mut pipe = server(&id).unwrap();
        let job = thread::spawn(move || run_helper(&std::env::temp_dir(), "check", &id));
        let mut buf = [0; 32];
        let mut reply = vec![];
        for _ in 0..200 {
            if let Ok(n) = pipe.read(&mut buf)
                && n > 0
            {
                reply.extend_from_slice(&buf[..n]);
                if reply.ends_with(b"\n") {
                    break;
                }
            }
            if job.is_finished() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(job.join().unwrap().unwrap(), 0);
        assert_eq!(reply, b"READY\r\n");
    }
}

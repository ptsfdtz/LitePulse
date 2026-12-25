#![allow(unsafe_op_in_unsafe_fn)]
use super::wide;
use std::{collections::HashMap, mem::*, ptr::*, time::Instant};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    NetworkManagement::IpHelper::*,
    Storage::FileSystem::*,
    System::{
        Diagnostics::ToolHelp::*, Performance::*, ProcessStatus::*, SystemInformation::*,
        Threading::*,
    },
    UI::WindowsAndMessaging::*,
};
fn string(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
}
fn ft(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) + t.dwLowDateTime as u64
}
fn system() -> (u64, u64) {
    unsafe {
        let mut i = zeroed();
        let mut k = zeroed();
        let mut u = zeroed();
        GetSystemTimes(&mut i, &mut k, &mut u);
        (ft(i), ft(k) + ft(u))
    }
}
pub fn percent(n: f32) -> String {
    if n < 0. {
        "—".into()
    } else {
        format!("{:.0}%", n.min(100.))
    }
}
pub fn rate(n: f64) -> String {
    if n >= 1073741824. {
        format!("{:.1} GB/s", n / 1073741824.)
    } else if n >= 1048576. {
        format!("{:.1} MB/s", n / 1048576.)
    } else {
        format!("{:.0} KB/s", n / 1024.)
    }
}
pub struct Row {
    pub name: String,
    pub pid: u32,
    pub cpu: f32,
    pub mb: f32,
}
#[derive(Default)]
pub struct Tasks {
    pub rows: Vec<Row>,
    prev: HashMap<u32, (u64, u64)>,
    old: u64,
    pub front: String,
    pub disks: Vec<(String, f32, f32)>,
}
impl Tasks {
    pub fn order(&mut self, mem: bool) {
        self.rows.sort_unstable_by(|a, b| {
            let cmp = b.mb.total_cmp(&a.mb);
            if mem {
                cmp
            } else {
                b.cpu.total_cmp(&a.cpu).then(cmp)
            }
        })
    }
    pub fn refresh(&mut self, mem: bool) {
        unsafe {
            let mut fg = 0;
            GetWindowThreadProcessId(GetForegroundWindow(), &mut fg);
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return;
            }
            let now = system().1;
            let delta = now.saturating_sub(self.old).max(1);
            self.old = now;
            self.rows.clear();
            self.front = "桌面".into();
            let mut e: PROCESSENTRY32W = zeroed();
            e.dwSize = size_of_val(&e) as _;
            let mut ok = Process32FirstW(snap, &mut e);
            let mut map = HashMap::with_capacity(self.prev.len());
            while ok != 0 {
                let id = e.th32ProcessID;
                let name = string(&e.szExeFile).trim_end_matches(".exe").to_string();
                if id == fg {
                    self.front = name.clone()
                }
                if id != 0 {
                    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
                    let mut cpu = -1.;
                    let mut mb = 0.;
                    if !h.is_null() {
                        let mut c = zeroed();
                        let mut x = zeroed();
                        let mut k = zeroed();
                        let mut u = zeroed();
                        if GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u) != 0 {
                            let total = ft(k) + ft(u);
                            if let Some(&(birth, old)) = self.prev.get(&id) {
                                if birth == ft(c) {
                                    cpu = 100. * total.saturating_sub(old) as f32 / delta as f32;
                                }
                            }
                            map.insert(id, (ft(c), total));
                        }
                        let mut info: PROCESS_MEMORY_COUNTERS = zeroed();
                        info.cb = size_of_val(&info) as _;
                        if GetProcessMemoryInfo(h, &mut info, info.cb) != 0 {
                            mb = info.WorkingSetSize as f32 / 1048576.;
                        }
                        CloseHandle(h);
                    }
                    self.rows.push(Row {
                        name,
                        pid: id,
                        cpu,
                        mb,
                    });
                }
                ok = Process32NextW(snap, &mut e)
            }
            CloseHandle(snap);
            self.prev = map;
            self.order(mem);
            self.disks.clear();
            for i in b'C'..=b'Z' {
                let root = wide(&format!("{}:\\", i as char));
                if GetDriveTypeW(root.as_ptr()) != 3 {
                    continue;
                }
                let (mut free, mut size) = (0, 0);
                if GetDiskFreeSpaceExW(root.as_ptr(), &mut free, &mut size, null_mut()) != 0
                    && size > 0
                {
                    self.disks.push((
                        format!("{}:", i as char),
                        free as f32 / 1073741824.,
                        size as f32 / 1073741824.,
                    ));
                    if self.disks.len() == 2 {
                        break;
                    }
                }
            }
        }
    }
}
pub struct Stats {
    pub hist: [[f32; 32]; 3],
    pub val: [f32; 3],
    pub gb: f32,
    pub total: f32,
    pub net: [f64; 2],
    last: (u64, u64),
    query: isize,
    counter: isize,
    buf: Vec<u64>,
    lan: HashMap<u32, (u64, u64)>,
    ts: Instant,
    pub cpu: String,
    pub gpu: String,
    pub model: String,
    pub ram: String,
    pub cores: String,
}
fn reg(path: &str, key: &str) -> String {
    unsafe {
        use windows_sys::Win32::System::Registry::*;
        let mut buf = [0u16; 256];
        let mut len = 512;
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(path).as_ptr(),
            wide(key).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        );
        string(&buf)
    }
}
fn ram_info() -> String {
    unsafe {
        let tag = u32::from_be_bytes(*b"RSMB");
        let len = GetSystemFirmwareTable(tag, 0, null_mut(), 0);
        if !(10..1024000).contains(&len) {
            return String::new();
        }
        let mut raw = vec![0; len as usize];
        GetSystemFirmwareTable(tag, 0, raw.as_mut_ptr(), len);
        let mut b = &raw[8..];
        while b.len() > 4 {
            let size = b[1] as usize;
            if size < 4 || size > b.len() {
                break;
            }
            if b[0] == 17 && size > 33 && (b[12] != 0 || b[13] != 0) {
                let s = u16::from_le_bytes([b[32], b[33]]);
                let kind = match b[18] {
                    26 => "DDR4",
                    34 => "DDR5",
                    30 => "LPDDR4",
                    35 => "LPDDR5",
                    _ => "",
                };
                if s > 0 && !kind.is_empty() {
                    return format!("{kind}-{s}");
                }
            }
            b = &b[size..];
            if let Some(pos) = b.windows(2).position(|v| v == [0, 0]) {
                b = &b[pos + 2..]
            } else {
                break;
            }
        }
        String::new()
    }
}
impl Stats {
    pub fn new() -> Self {
        unsafe {
            let mut q = 0;
            let mut c = 0;
            if PdhOpenQueryW(null(), 0, &mut q) == 0 {
                PdhAddEnglishCounterW(
                    q,
                    wide(r"\GPU Engine(*)\Utilization Percentage").as_ptr(),
                    0,
                    &mut c,
                );
                PdhCollectQueryData(q);
            }
            let cpu = reg(
                r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
                "ProcessorNameString",
            )
            .replace("13th Gen ", "")
            .replace("(R)", "")
            .replace("(TM)", "");
            let model = reg(r"HARDWARE\DESCRIPTION\System\BIOS", "SystemProductName");
            let mut d: DISPLAY_DEVICEW = zeroed();
            d.cb = size_of_val(&d) as _;
            EnumDisplayDevicesW(null(), 0, &mut d, 0);
            let gpu = string(&d.DeviceString).replace("(R)", "");
            let mut a: [SYSTEM_LOGICAL_PROCESSOR_INFORMATION; 256] = zeroed();
            let mut n = size_of_val(&a) as u32;
            let mut cores = String::new();
            if GetLogicalProcessorInformation(a.as_mut_ptr(), &mut n) != 0 {
                let nodes = a[..n as usize / size_of_val(&a[0])]
                    .iter()
                    .filter(|p| p.Relationship == 0);
                cores = format!(
                    "{} 核 · {} 线程",
                    nodes.clone().count(),
                    nodes.map(|p| p.ProcessorMask.count_ones()).sum::<u32>()
                );
            }
            let mut s = Self {
                hist: [[0.; 32]; 3],
                val: [-1.; 3],
                gb: 0.,
                total: 0.,
                net: [0.; 2],
                last: system(),
                query: q,
                counter: c,
                buf: Vec::new(),
                lan: HashMap::new(),
                ts: Instant::now(),
                cpu,
                gpu,
                model,
                ram: ram_info(),
                cores,
            };
            s.read(true);
            s.hist[1].fill(s.val[1]);
            s
        }
    }
    unsafe fn gpu_load(&mut self) -> f32 {
        if self.counter == 0 || PdhCollectQueryData(self.query) != 0 {
            return -1.;
        }
        let mut n = 0;
        let mut size = (self.buf.len() * 8) as u32;
        let mut status = PdhGetFormattedCounterArrayW(
            self.counter,
            0x8200,
            &mut size,
            &mut n,
            self.buf.as_mut_ptr().cast(),
        );
        if status == 0x800007d2 && size > 0 && size < 16_777_216 {
            self.buf.resize(size as usize / 8 + 512, 0);
            size = (self.buf.len() * 8) as u32;
            status = PdhGetFormattedCounterArrayW(
                self.counter,
                0x8200,
                &mut size,
                &mut n,
                self.buf.as_mut_ptr().cast(),
            )
        }
        if status != 0 || n as usize * size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>() > self.buf.len() * 8
        {
            return -1.;
        }
        let mut sums: HashMap<&[u16], f64> = HashMap::new();
        let mut peak: f64 = 0.;
        for v in std::slice::from_raw_parts(
            self.buf.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(),
            n as usize,
        ) {
            if v.FmtValue.CStatus > 1 || v.szName.is_null() {
                continue;
            }
            let x = v.FmtValue.Anonymous.doubleValue;
            if x <= 0. {
                continue;
            }
            let mut len = 0;
            while *v.szName.add(len) != 0 {
                len += 1
            }
            let name = std::slice::from_raw_parts(v.szName, len);
            if let Some(p) = name.windows(5).position(|s| s == [95, 108, 117, 105, 100]) {
                let slot = sums.entry(&name[p..]).or_default();
                *slot += x;
                peak = peak.max(*slot);
            }
        }
        peak.min(100.) as f32
    }
    pub fn read(&mut self, net: bool) {
        unsafe {
            let t = system();
            let dt = t.1.saturating_sub(self.last.1);
            if dt > 0 {
                self.val[0] = (100. - 100. * t.0.saturating_sub(self.last.0) as f32 / dt as f32)
                    .clamp(0., 100.)
            }
            self.last = t;
            let mut m: MEMORYSTATUSEX = zeroed();
            m.dwLength = size_of_val(&m) as _;
            if GlobalMemoryStatusEx(&mut m) != 0 {
                self.gb = (m.ullTotalPhys - m.ullAvailPhys) as f32 / 1073741824.;
                self.total = m.ullTotalPhys as f32 / 1073741824.;
                self.val[1] = 100. * self.gb / self.total
            }
            self.val[2] = self.gpu_load();
            if net {
                let mut table = null_mut();
                if GetIfTable2(&mut table) == 0 {
                    let dt = self.ts.elapsed().as_secs_f64().max(0.01);
                    self.ts = Instant::now();
                    self.net = [0.; 2];
                    for row in std::slice::from_raw_parts(
                        (*table).Table.as_ptr(),
                        (*table).NumEntries as usize,
                    ) {
                        if row.OperStatus != 1
                            || !matches!(row.Type, 6 | 71)
                            || row.InterfaceAndOperStatusFlags._bitfield & 1 == 0
                        {
                            continue;
                        }
                        if let Some((r, t)) = self
                            .lan
                            .insert(row.InterfaceIndex, (row.InOctets, row.OutOctets))
                        {
                            self.net[0] += row.InOctets.saturating_sub(r) as f64 / dt;
                            self.net[1] += row.OutOctets.saturating_sub(t) as f64 / dt
                        }
                    }
                    FreeMibTable(table.cast());
                }
            } else {
                self.lan.clear()
            }
            for (i, h) in self.hist.iter_mut().enumerate() {
                h.rotate_left(1);
                h[31] = self.val[i].max(0.)
            }
        }
    }
}
impl Drop for Stats {
    fn drop(&mut self) {
        unsafe {
            if self.query != 0 {
                PdhCloseQuery(self.query);
            }
        }
    }
}

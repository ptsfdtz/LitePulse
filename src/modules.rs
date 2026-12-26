//! Stable metric IDs are written to position.ini. Append new entries without
//! changing existing IDs, so older builds can skip unknown modules.
use crate::stats::Stats;
use crate::tr;
use Metric::*;
pub const LABEL_MIN: i32 = 12;
pub const LABEL_MAX: i32 = 20;
pub const LABEL_DEFAULT: i32 = 15;
pub const GAP_MIN: i32 = 4;
pub const GAP_MAX: i32 = 24;
pub const GAP_DEFAULT: i32 = 6;
pub const INDICATOR_SIZE: i32 = 18;
pub const INDICATOR_GAP: i32 = 5;
pub const TREND_WIDTH: i32 = 44;
pub const LABEL_VALUE_GAP: i32 = 4;
// Includes the widest normal MB/s reading ("1023.9 MB/s") at 14 px.
const RATE_WIDTH: i32 = 81;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    Cpu,
    Gpu,
    Ram,
    RamGb,
    CpuTemp,
    GpuTemp,
    CpuMhz,
    GpuMhz,
    CpuPower,
    GpuPower,
    CpuFan,
    GpuFan,
    Vram,
    VramPercent,
    Read,
    Write,
    Down,
    Up,
    Fps,
    Frame,
    SystemTemp,
    SystemFan,
}

pub const METRICS: [Metric; 22] = [
    Cpu,
    Gpu,
    Ram,
    RamGb,
    CpuTemp,
    GpuTemp,
    CpuMhz,
    GpuMhz,
    CpuPower,
    GpuPower,
    CpuFan,
    GpuFan,
    Vram,
    VramPercent,
    Read,
    Write,
    Down,
    Up,
    Fps,
    Frame,
    SystemTemp,
    SystemFan,
];

impl Metric {
    // ID, settings title, compact label, fixed width for the 14 px reading.
    pub fn info(self) -> (&'static str, &'static str, &'static str, i32) {
        match self {
            Cpu => ("cpu", tr("CPU 占用", "CPU usage"), "CPU", 36),
            Gpu => ("gpu", tr("GPU 占用", "GPU usage"), "GPU", 36),
            Ram => ("ram", tr("内存占用", "RAM usage"), "RAM", 36),
            RamGb => ("ram_gb", tr("已用内存", "RAM used"), "RAM", 66),
            CpuTemp => ("cpu_temp", tr("CPU 温度", "CPU temp"), "CPU", 45),
            GpuTemp => ("gpu_temp", tr("GPU 温度", "GPU temp"), "GPU", 45),
            CpuMhz => ("cpu_clock", tr("CPU 频率", "CPU clock"), "CPU", 68),
            GpuMhz => ("gpu_clock", tr("GPU 频率", "GPU clock"), "GPU", 75),
            CpuPower => ("cpu_w", tr("CPU 功耗", "CPU power"), "CPU", 61),
            GpuPower => ("gpu_w", tr("GPU 功耗", "GPU power"), "GPU", 61),
            CpuFan => ("cpu_fan", tr("CPU 风扇", "CPU fan"), "CPU", 80),
            GpuFan => ("gpu_fan", tr("GPU 风扇", "GPU fan"), "GPU", 80),
            Vram => ("vram", tr("已用显存", "VRAM used"), "VRAM", 66),
            VramPercent => ("vram_pct", tr("显存占用", "VRAM usage"), "VRAM", 36),
            Read => ("read", tr("磁盘读取", "Disk read"), "R", RATE_WIDTH),
            Write => ("write", tr("磁盘写入", "Disk write"), "W", RATE_WIDTH),
            Down => ("down", tr("下载速度", "Download"), "↓", RATE_WIDTH),
            Up => ("up", tr("上传速度", "Upload"), "↑", RATE_WIDTH),
            Fps => ("fps", tr("游戏帧率", "Frame rate"), "FPS", 43),
            Frame => ("frame", tr("帧时间", "Frame time"), tr("帧", "FT"), 66),
            SystemTemp => ("system_temp", tr("主板温度", "Board temp"), "SYS", 45),
            SystemFan => ("system_fan", tr("系统风扇", "System fan"), "SYS", 80),
        }
    }
    pub fn is_rate(self) -> bool {
        matches!(self, Read | Write | Down | Up)
    }
    pub fn strip_label_size(self, size: f32) -> f32 {
        size + if matches!(self, Up | Down) { 2. } else { 0. }
    }
    pub fn needs_sensors(self) -> bool {
        matches!(
            self,
            CpuTemp
                | GpuTemp
                | CpuPower
                | GpuPower
                | CpuFan
                | GpuFan
                | GpuMhz
                | Vram
                | VramPercent
                | SystemTemp
                | SystemFan
        )
    }
    pub fn title(self, stats: &Stats) -> &'static str {
        let s = stats.data.sensors;
        match self {
            SystemFan if s.system_fan.is_none() && s.dual_fan_mean.is_some() => {
                tr("双扇均速", "Fan average")
            }
            SystemTemp if s.system_temp.is_none() && s.board_near.is_some() => {
                tr("近区最高温", "Zone max")
            }
            _ => self.info().1,
        }
    }

    pub fn short_title(self, stats: &Stats) -> &'static str {
        let s = stats.data.sensors;
        match self {
            SystemFan if s.system_fan.is_none() && s.dual_fan_mean.is_some() => "AVG",
            SystemTemp if s.system_temp.is_none() && s.board_near.is_some() => "MAX",
            _ => self.info().2,
        }
    }

    pub fn value(self, stats: &Stats) -> Option<f32> {
        let d = &stats.data;
        let s = d.sensors;
        match self {
            Cpu => d.cpu,
            Gpu => d.gpu_load,
            Ram => (d.total > 0.).then(|| 100. * d.gb / d.total),
            RamGb => (d.total > 0.).then_some(d.gb),
            CpuTemp => s.cpu_temp,
            GpuTemp => s.gpu_temp,
            CpuMhz => d.mhz,
            GpuMhz => d.gpu_mhz,
            CpuPower => s.cpu_power,
            GpuPower => s.gpu_power,
            CpuFan => s.cpu_fan,
            GpuFan => s.gpu_fan,
            SystemTemp => s.system_temp.or(s.board_near),
            SystemFan => s.system_fan.or(s.dual_fan_mean),
            Vram => d.vram_used.map(|v| v as f32 / (1 << 30) as f32),
            VramPercent => {
                Some(100. * d.vram_used? as f32 / d.vram_total.filter(|n| *n > 0)? as f32)
            }
            Read => d.disk[0].map(|n| n as f32),
            Write => d.disk[1].map(|n| n as f32),
            Down => d.net[0].map(|n| n as f32),
            Up => d.net[1].map(|n| n as f32),
            Fps => d.fps,
            Frame => d.frame_ms,
        }
    }
    pub fn label(self, stats: &Stats) -> String {
        let Some(n) = self.value(stats) else {
            return match self {
                CpuTemp | GpuTemp | SystemTemp => "— °C",
                CpuPower | GpuPower => "— W",
                CpuFan | GpuFan | SystemFan => "— RPM",
                CpuMhz => "— GHz",
                GpuMhz => "— MHz",
                RamGb | Vram => "— GB",
                Frame => "— ms",
                _ => "—",
            }
            .into();
        };
        match self {
            Cpu | Gpu | Ram | VramPercent => crate::stats::percent(n),
            RamGb | Vram => format!("{n:.1} GB"),
            CpuTemp | GpuTemp | SystemTemp => format!("{n:.0} °C"),
            CpuMhz => frequency(n),
            GpuMhz => format!("{n:.0} MHz"),
            CpuPower | GpuPower => format!("{n:.1} W"),
            CpuFan | GpuFan | SystemFan => format!("{n:.0} RPM"),
            Read | Write | Down | Up => crate::stats::rate(Some(n as f64)),
            Fps => format!("{n:.0}"),
            Frame => format!("{n:.1} ms"),
        }
    }
}

pub fn frequency(mhz: f32) -> String {
    format!("{:.2} GHz", mhz / 1000.)
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Style {
    Number,
    Ring,
    Bars,
    Trend,
}
pub const STYLES: [Style; 4] = [Style::Number, Style::Ring, Style::Bars, Style::Trend];

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Module {
    pub metric: Metric,
    pub style: Style,
}

impl Module {
    pub fn leading(self) -> i32 {
        if matches!(self.style, Style::Ring | Style::Bars) {
            INDICATOR_SIZE + INDICATOR_GAP
        } else {
            0
        }
    }

    pub fn trailing(self) -> i32 {
        if self.style == Style::Trend {
            TREND_WIDTH
        } else {
            0
        }
    }

    pub(crate) fn width(self, label_size: i32, padding: i32) -> i32 {
        // Scale the label's 13-unit advance independently of the 14-unit reading.
        let advance = match self.metric {
            Vram | VramPercent => 38,
            Ram | RamGb => 30,
            Fps => 24,
            SystemTemp | SystemFan => 30, // Allow for MAX and AVG on dual-fan laptops.
            metric if metric.is_rate() => 14,
            Frame => 15,
            _ => 27,
        };
        let label = (advance * label_size + 12) / 13;
        label + self.metric.info().3 + self.leading() + self.trailing() + padding + LABEL_VALUE_GAP
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub items: Vec<Module>,
    pub split: bool,
}

#[derive(Clone, Copy)]
pub enum Edit {
    Toggle(Metric),
    Style(usize, Style),
    Move(usize, usize),
    Split,
}

impl Layout {
    pub fn from_flags(gpu: bool, net: bool, style: Style) -> Self {
        let mut metrics = vec![Cpu, Ram];
        if gpu {
            metrics.push(Gpu);
        }
        if net {
            metrics.extend([Down, Up]);
        }
        Self {
            split: false,
            items: metrics
                .into_iter()
                .map(|metric| Module { metric, style })
                .collect(),
        }
    }
    pub fn has(&self, metric: Metric) -> bool {
        self.items.iter().any(|item| item.metric == metric)
    }
    // Return the index of an added or moved module so the editor can reveal it.
    pub fn edit(&mut self, change: Edit) -> Option<usize> {
        match change {
            Edit::Toggle(metric) => {
                if let Some(i) = self.items.iter().position(|m| m.metric == metric) {
                    if self.items.len() > 1 {
                        self.items.remove(i);
                    }
                } else {
                    self.items.push(Module {
                        metric,
                        style: Style::Number,
                    });
                    return Some(self.items.len() - 1);
                }
            }
            Edit::Style(i, style) => self.items.get_mut(i)?.style = style,
            Edit::Move(from, to) => {
                if from != to && from < self.items.len() && to < self.items.len() {
                    let item = self.items.remove(from);
                    self.items.insert(to, item);
                    return Some(to);
                }
            }
            Edit::Split => self.split = !self.split,
        }
        None
    }
    pub fn encode(&self) -> String {
        let list = self
            .items
            .iter()
            .map(|m| format!("{}:{}", m.metric.info().0, m.style as usize))
            .collect::<Vec<_>>()
            .join(",");
        format!("{}|{list}", self.split as u8)
    }
    pub fn decode(line: &str) -> Option<Self> {
        let (split, list) = line.split_once('|')?;
        if !matches!(split, "0" | "1") {
            return None;
        }
        let mut result = Self {
            items: Vec::new(),
            split: split == "1",
        };
        for entry in list.split(',') {
            let Some((id, kind)) = entry.split_once(':') else {
                continue;
            };
            if let Some(&metric) = METRICS.iter().find(|m| m.info().0 == id)
                && let Ok(i) = kind.parse::<usize>()
                && let Some(&style) = STYLES.get(i)
                && !result.has(metric)
            {
                result.items.push(Module { metric, style });
            }
        }
        (!result.items.is_empty()).then_some(result)
    }
    pub fn geometry(&self, limit: i32, label_size: i32, module_gap: i32) -> Geometry {
        let height = 36;
        // In split mode part of the requested spacing is outside the capsules.
        let gap = if self.split { (module_gap + 2) / 4 } else { 0 };
        let padding = module_gap - gap;
        let (mut x, mut y, mut width) = (0, 0, 0);
        let mut cells = Vec::with_capacity(self.items.len());
        for item in &self.items {
            let w = item.width(label_size, padding);
            if x != 0 && x + w > limit {
                x = 0;
                y += height + 4;
            }
            cells.push((x, y, w));
            width = width.max(x + w);
            x += w + gap;
        }
        Geometry {
            cells,
            label_size,
            padding,
            inset: (0, 0),
            width,
            height: y + height,
            row_height: height,
        }
    }

    // Reuse the measured cells so docking never changes typography or spacing.
    pub fn wrap_side(
        &self,
        mut normal: Geometry,
        module_gap: i32,
        height_limit: i32,
        columns: i32,
    ) -> Geometry {
        let stride = normal.row_height + 4;
        let rows = (height_limit.saturating_add(4) / stride).max(1);
        let count = self.items.len() as i32;
        let requested = if columns > 0 {
            columns
        } else {
            normal.side_columns()
        };
        let mut columns = requested.max((count + rows - 1) / rows);
        let limit = normal.width;
        let gap = module_gap - normal.padding;
        loop {
            let (mut x, mut y, mut col, mut width) = (0, 0, 0, 0);
            for cell in &mut normal.cells {
                if col == columns || x + cell.2 > limit {
                    x = 0;
                    y += stride;
                    col = 0;
                }
                (cell.0, cell.1) = (x, y);
                width = width.max(x + cell.2);
                x += cell.2 + gap;
                col += 1;
            }
            // Wide charts can force an extra line even with enough columns.
            if y + normal.row_height <= height_limit || columns >= count {
                normal.width = width;
                normal.height = y + normal.row_height;
                return normal;
            }
            columns += 1;
        }
    }
}

pub struct Geometry {
    pub cells: Vec<(i32, i32, i32)>,
    pub label_size: i32,
    pub padding: i32,
    // Outside the entire group of cells, independent of the per-module gap.
    pub inset: (i32, i32),
    pub width: i32,
    pub height: i32,
    pub row_height: i32,
}

impl Geometry {
    pub fn outer_size(&self) -> (i32, i32) {
        (
            self.width + 2 * self.inset.0,
            self.height + 2 * self.inset.1,
        )
    }

    pub fn side_columns(&self) -> i32 {
        let rows = (self.height + 4) / (self.row_height + 4);
        self.cells.len().div_ceil(2 * rows as usize).max(1) as i32
    }
}

#[derive(Default)]
pub struct History([[f32; 32]; METRICS.len()]);
impl History {
    pub fn record(&mut self, stats: &Stats) {
        for metric in METRICS {
            let line = &mut self.0[metric as usize];
            line.rotate_left(1);
            line[31] = metric.value(stats).unwrap_or_default();
        }
    }
    pub fn normalized(&self, metric: Metric, stats: &Stats) -> [f32; 32] {
        let raw = self.0[metric as usize];
        let max = match metric {
            Cpu | Gpu | Ram | VramPercent | CpuTemp | GpuTemp | SystemTemp => 100.,
            Vram => stats.data.vram_total.unwrap_or(0) as f32 / (1 << 30) as f32,
            RamGb => stats.data.total,
            _ => raw.iter().copied().fold(0., f32::max),
        };
        raw.map(|x| {
            if max > 0. {
                (100. * x / max).clamp(0., 100.)
            } else {
                0.
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disk_letters_keep_existing_ids_and_read_write_order() {
        let layout = Layout::decode("0|read:0,write:3").unwrap();
        assert_eq!(layout.items[0].metric.info().2, "R");
        assert_eq!(layout.items[1].metric.info().2, "W");
        assert_eq!(layout.encode(), "0|read:0,write:3");
    }

    #[test]
    fn all_rate_modules_share_label_and_reading_columns() {
        for style in STYLES {
            for size in LABEL_MIN..=LABEL_MAX {
                for gap in [GAP_MIN, GAP_DEFAULT, GAP_MAX] {
                    let columns = |metric: Metric| {
                        let item = Module { metric, style };
                        let width = item.width(size, gap);
                        let start = width - metric.info().3 - item.trailing();
                        (width, start)
                    };
                    for metric in [Read, Write, Up, Down] {
                        assert!(metric.is_rate());
                        assert_eq!(columns(metric), columns(Down));
                    }
                }
            }
        }
    }

    #[test]
    fn layout_edits_round_trip_and_keep_one_module() {
        let mut layout = Layout::from_flags(false, false, Style::Ring);
        layout.edit(Edit::Toggle(Cpu));
        layout.edit(Edit::Toggle(Ram));
        assert!(layout.has(Ram));
        layout.edit(Edit::Toggle(CpuTemp));
        assert_eq!(layout.items[1].style, Style::Number);
        layout.edit(Edit::Style(1, Style::Bars));
        layout.edit(Edit::Move(1, 0));
        layout.edit(Edit::Split);
        assert_eq!(
            layout.items[0],
            Module {
                metric: CpuTemp,
                style: Style::Bars
            }
        );
        assert_eq!(Layout::decode(&layout.encode()), Some(layout));
        let parsed = Layout::decode("1|unknown:2,ram:3,ram:0,cpu:10").unwrap();
        assert_eq!(parsed.items.len(), 1);
        assert_eq!(Layout::decode("0|oops"), None);
    }
    #[test]
    fn moving_modules_preserves_styles_and_intervening_order() {
        let mut layout = Layout::decode("0|cpu:0,ram:1,gpu:2,down:3,up:0").unwrap();
        let original = layout.clone();
        assert_eq!(layout.edit(Edit::Move(1, 4)), Some(4));
        assert_eq!(layout.encode(), "0|cpu:0,gpu:2,down:3,up:0,ram:1");
        assert_eq!(Layout::decode(&layout.encode()), Some(layout.clone()));
        assert_eq!(layout.edit(Edit::Move(4, 1)), Some(1));
        assert_eq!(layout, original);

        for (from, to) in [(2, 2), (5, 0), (0, 5)] {
            assert_eq!(layout.edit(Edit::Move(from, to)), None);
            assert_eq!(layout, original);
        }
    }
    #[test]
    fn all_metrics_wrap_without_clipping() {
        for style in STYLES {
            let mut layout = Layout {
                items: METRICS.map(|metric| Module { metric, style }).to_vec(),
                split: false,
            };
            for split in [true, false] {
                layout.split = split;
                let g = layout.geometry(800, LABEL_DEFAULT, GAP_DEFAULT);
                assert!(g.width <= 800 && g.height > g.row_height);
                for (x, y, w) in g.cells {
                    assert!(x + w <= g.width && y + g.row_height <= g.height);
                }
            }
        }
    }

    #[test]
    fn side_wrap_preserves_each_cell_from_first_contact_to_one_column() {
        let mut layout = Layout::decode("1|cpu:0,gpu:0,ram:0,cpu_fan:3,up:2").unwrap();
        for split in [true, false] {
            layout.split = split;
            let normal = || layout.geometry(1920, 17, 9);
            let original = normal();
            assert_eq!(original.side_columns(), 3);
            for (requested, columns) in [(-1, 3), (0, 3), (2, 2), (1, 1)] {
                let geo = layout.wrap_side(normal(), 9, 800, requested);
                assert_eq!((geo.label_size, geo.padding), (17, original.padding));
                assert_eq!(geo.cells.len(), original.cells.len());
                for (i, &(x, y, w)) in geo.cells.iter().enumerate() {
                    assert_eq!(w, original.cells[i].2);
                    assert_eq!(y, (i / columns) as i32 * (geo.row_height + 4));
                    if i % columns == 0 {
                        assert_eq!(x, 0);
                    } else {
                        let (left, _, prev) = geo.cells[i - 1];
                        assert_eq!(x - left - prev + geo.padding, 9);
                    }
                    assert!(x + w <= geo.width && y + geo.row_height <= geo.height);
                }
            }
        }
    }

    #[test]
    fn side_wrap_adds_columns_when_wide_charts_force_an_extra_row() {
        let layout = Layout::decode("0|cpu:0,gpu:0,ram:0,cpu_fan:3").unwrap();
        let normal = || layout.geometry(240, LABEL_DEFAULT, GAP_DEFAULT);
        assert_eq!(normal().side_columns(), 1);
        let two = layout.wrap_side(normal(), GAP_DEFAULT, 116, 1);
        assert_eq!(two.height, 116);
        let three = layout.wrap_side(normal(), GAP_DEFAULT, 76, 1);
        assert_eq!(three.cells, normal().cells);
        assert_eq!(three.height, 76);
        assert!(three.width <= 240);
    }
}

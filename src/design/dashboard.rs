use super::*;

#[cfg(windows)]
fn local_time() -> [u16; 6] {
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    [
        t.wMonth,
        t.wDay,
        t.wDayOfWeek,
        t.wHour,
        t.wMinute,
        t.wSecond,
    ]
}

#[cfg(unix)]
fn local_time() -> [u16; 6] {
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t = std::mem::zeroed();
        libc::localtime_r(&now, &mut t);
        [
            t.tm_mon + 1,
            t.tm_mday,
            t.tm_wday,
            t.tm_hour,
            t.tm_min,
            t.tm_sec,
        ]
        .map(|n| n as u16)
    }
}

fn label(v: &str) -> &str {
    if v.is_empty() { "—" } else { v }
}

fn clock_card() -> Div {
    let [month, day, week, h, m, s] = local_time();
    let weekday = ["日", "一", "二", "三", "四", "五", "六"][week as usize];
    let minutes = clock() / 60_000;
    let uptime = format!(
        "{} 天 {:02} 时 {:02} 分",
        minutes / 1440,
        minutes / 60 % 24,
        minutes % 60
    );
    card(16., 52., 170., 116.)
        .child(glyph(16., 15., 16., Icon::Clock, MINT))
        .child(row_text(
            39.,
            11.,
            126.,
            24.,
            format!("{month} 月 {day} 日   周{weekday}"),
            12.,
            FAINT,
            true,
            false,
        ))
        .child(row_text(
            15.,
            32.,
            104.,
            48.,
            format!("{h:02}:{m:02}"),
            36.,
            INK,
            true,
            false,
        ))
        .child(row_text(
            117.,
            32.,
            38.,
            48.,
            format!("{s:02}"),
            20.,
            MINT,
            true,
            false,
        ))
        .child(text(
            16.,
            81.,
            140.,
            format!("运行 {uptime}"),
            11.5,
            FAINT,
            false,
            false,
        ))
}

fn meter(x: f32, y: f32, w: f32, n: f32, c: u32) -> Div {
    let track = bar(x, y, w, 6., 0x304052);
    if n > 0. {
        track.child(bar(0., 0., w * (n / 100.).min(1.), 6., c))
    } else {
        track
    }
}

fn header(kind: Icon, title: &str, c: u32) -> Div {
    box_at(15., 11., 110., 24.)
        .child(glyph(0., 3., 18., kind, c))
        .child(row_text(26., 0., 82., 24., title, 14., INK, true, false))
}

fn field(x: f32, y: f32, w: f32, title: &str, value: impl Into<String>, color: u32) -> Div {
    box_at(x, y, w, 22.)
        .child(row_text(0., 0., 50., 22., title, 12., FAINT, false, false))
        .child(row_text(
            50.,
            0.,
            w - 50.,
            22.,
            value,
            13.,
            color,
            true,
            true,
        ))
}

fn memory_card(stats: &Stats, p: f32) -> Div {
    let d = &stats.data;
    let used = if d.total > 0. {
        format!("{:.1} / {:.1} GB", d.gb, d.total)
    } else {
        "—".into()
    };
    let free = if d.total > 0. {
        format!("可用 {:.1} GB", d.total - d.gb)
    } else {
        "—".into()
    };
    card(196., 52., 204., 116.)
        .child(header(Icon::Memory, "内存", BLUE))
        .child(row_text(
            116.,
            11.,
            72.,
            24.,
            percent(stats.val[1]),
            16.,
            BLUE,
            true,
            true,
        ))
        .child(meter(16., 43., 172., p * stats.val[1], BLUE))
        .child(field(16., 55., 172., "已用", used, INK))
        .child(text(
            16.,
            81.,
            86.,
            label(&stats.ram),
            11.5,
            FAINT,
            false,
            false,
        ))
        .child(text(98., 81., 90., free, 11.5, FAINT, false, true))
}

impl Widget {
    pub(super) fn dashboard(&self, mut root: Div, d: &Desk, cx: &mut Context<Self>) -> Div {
        let overview = self.dashboard_view == Dashboard::Overview;
        if overview {
            root = root.child(
                box_at(506., 10., 108., 32.)
                    .rounded(unit(10.))
                    .bg(rgb(0x1c2a3a))
                    .hover(|s| s.bg(rgb(HOVER)))
                    .cursor_pointer()
                    .child(glyph(12., 7., 18., Icon::Board, MINT))
                    .child(row_center(32., 0., 64., 32., "传感器", 13., INK))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.dashboard_view = Dashboard::Sensors;
                            this.list_page = 0;
                            dirty();
                            cx.notify();
                        }),
                    ),
            );
        }
        let switch = box_at(624., 10., 124., 32.)
            .rounded(unit(10.))
            .bg(rgb(0x1c2a3a))
            .hover(|s| s.bg(rgb(HOVER)))
            .cursor_pointer()
            .child(glyph(
                12.,
                7.,
                18.,
                if !overview {
                    Icon::Back
                } else {
                    Icon::Processes
                },
                BLUE,
            ));
        let switch = if !overview {
            switch.child(row_center(33., 0., 82., 32., "返回概览", 13., INK))
        } else {
            switch
                .child(row_center(34., 0., 36., 32., "进程", 13., INK))
                .child(
                    box_at(75., 6., 39., 20.)
                        .rounded(unit(7.))
                        .bg(rgb(0x2c4056))
                        .child(row_center(
                            0.,
                            0.,
                            39.,
                            20.,
                            self.tasks.rows.len().to_string(),
                            13.,
                            0xc8dffb,
                        )),
                )
        };
        root = root
            .child(bar(149., 18., 1., 16., GRID))
            .child(row_text(
                164.,
                10.,
                330.,
                32.,
                if self.dashboard_view == Dashboard::Sensors {
                    "传感器"
                } else if self.stats.model.is_empty() {
                    "系统监控"
                } else {
                    &self.stats.model
                },
                12.5,
                FAINT,
                false,
                false,
            ))
            .child(switch.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dashboard_view = if this.dashboard_view == Dashboard::Overview {
                        Dashboard::Processes
                    } else {
                        Dashboard::Overview
                    };
                    this.list_page = 0;
                    dirty();
                    cx.notify()
                }),
            ))
            .child(
                key(764., 13., Icon::Settings, INK)
                    .on_mouse_down(MouseButton::Left, |_, _, _| send(21)),
            );
        match self.dashboard_view {
            Dashboard::Processes => return self.process_list(root, d, cx),
            Dashboard::Sensors => return self.sensor_list(root, cx),
            Dashboard::Overview => {}
        }
        let s = &self.stats;
        #[cfg(windows)]
        let context = ("前台", label(&self.tasks.front));
        #[cfg(unix)]
        let context = ("架构", std::env::consts::ARCH);
        let board = card(410., 52., 384., 116.)
            .child(header(Icon::Board, "主板", VIOLET))
            .child(row_text(
                93.,
                11.,
                275.,
                24.,
                label(&s.board),
                13.,
                INK,
                true,
                true,
            ))
            .child(bar(16., 43., 352., 1., GRID))
            .child(field(
                16.,
                52.,
                352.,
                if cfg!(target_os = "macos") {
                    "系统"
                } else {
                    "BIOS"
                },
                label(&s.bios),
                INK,
            ))
            .child(field(16., 81., 352., context.0, context.1, INK));
        root.child(clock_card())
            .child(memory_card(s, self.progress))
            .child(board)
            .child(self.processor(false))
            .child(self.processor(true))
            .child(self.storage(cx))
            .child(self.power())
            .child(self.network())
    }

    fn processor(&self, gpu: bool) -> Div {
        let s = &self.stats;
        let d = &s.data;
        let (x, i, kind, title, name, clock, temp, fan, color) = if gpu {
            (
                410.,
                2,
                Icon::Gpu,
                "GPU",
                &d.gpu,
                GpuMhz,
                GpuTemp,
                GpuFan,
                GOLD,
            )
        } else {
            (
                16.,
                0,
                Icon::Cpu,
                "CPU",
                &s.cpu,
                CpuMhz,
                CpuTemp,
                CpuFan,
                MINT,
            )
        };
        let interp = self.interpolation();
        let n = s.val[i];
        let shown = if n < 0. || self.previous[i] < 0. {
            n
        } else {
            self.previous[i] + (n - self.previous[i]) * interp
        };
        let info = if gpu {
            let hz = d.refresh_hz.map(|n| format!("{n} Hz")).unwrap_or_default();
            d.fps.map_or(hz.clone(), |f| format!("{f:.0} FPS   {hz}"))
        } else {
            s.cores.clone()
        };
        let mut a = card(x, 178., 384., 199.)
            .child(header(kind, title, color))
            .child(row_text(
                81.,
                11.,
                287.,
                24.,
                label(name),
                13.,
                FAINT,
                true,
                true,
            ))
            .child(box_at(19., 46., 116., 116.).child(gauge(shown * self.progress, color, true)))
            .child(row_center(19., 78., 116., 40., percent(shown), 28., INK))
            .child(
                row_text(19., 117., 116., 22., "占用率", 12., FAINT, false, false).justify_center(),
            )
            .child(row_center(7., 160., 140., 24., info, 12., color))
            .child(bar(151., 51., 1., 128., GRID));
        let frequency_title = if cfg!(target_os = "macos") && !gpu {
            "参考频率"
        } else {
            "频率"
        };
        let fan_row = if !gpu && d.sensors.cpu_fan.is_none() && d.sensors.system_fan.is_some() {
            ("系统风扇", SystemFan)
        } else {
            ("风扇", fan)
        };
        for (j, (title, item)) in [(frequency_title, clock), ("温度", temp), fan_row]
            .into_iter()
            .enumerate()
        {
            let y = 47. + j as f32 * 28.;
            let valid = item.value(s).is_some();
            a = a.child(field(
                168.,
                y,
                199.,
                title,
                if valid { item.label(s) } else { "—".into() },
                if valid { INK } else { FAINT },
            ));
        }
        if gpu {
            a = a
                .child(text(
                    168.,
                    135.,
                    60.,
                    if d.shared { "共享显存" } else { "显存" },
                    12.,
                    FAINT,
                    false,
                    false,
                ))
                .child(text(
                    226.,
                    135.,
                    141.,
                    capacity(d.vram_used, d.vram_total),
                    12.5,
                    INK,
                    true,
                    true,
                ))
                .child(meter(
                    168.,
                    167.,
                    199.,
                    VramPercent.value(s).unwrap_or(0.) * self.progress,
                    color,
                ));
        } else {
            a = a.child(box_at(168., 135., 199., 41.).child(graph(
                s.hist[i],
                color,
                self.progress,
                interp,
            )));
        }
        a
    }

    fn storage(&self, cx: &mut Context<Self>) -> Div {
        let s = &self.stats;
        let drives = &s.data.drives;
        let pages = drives.len().max(1);
        let current = self.drive_page % pages;
        let mut a = card(16., 387., 312., 137.).child(header(Icon::Disk, "磁盘", VIOLET));
        if let Some(drive) = drives.get(current) {
            let drive_label = match drive.temperature {
                Some(t) => format!("{}  {t:.0} °C  {}", drive.mount, drive.name),
                None => format!("{}  {}", drive.mount, drive.name),
            };
            let n = 100. * drive.used as f32 / drive.total as f32;
            a = a
                .child(row_text(
                    85.,
                    11.,
                    if pages > 1 { 125. } else { 210. },
                    24.,
                    drive_label,
                    12.,
                    FAINT,
                    true,
                    false,
                ))
                .child(text(16., 41., 32., "已用", 12., FAINT, false, false))
                .child(text(
                    48.,
                    41.,
                    188.,
                    capacity(Some(drive.used), Some(drive.total)),
                    13.,
                    INK,
                    true,
                    false,
                ))
                .child(text(238., 41., 58., percent(n), 12.5, VIOLET, true, true))
                .child(meter(
                    16.,
                    68.,
                    280.,
                    n * self.progress,
                    if n > 90. { RED } else { VIOLET },
                ));
        } else {
            a = a.child(text(
                16.,
                43.,
                280.,
                "磁盘空间   —",
                12.,
                FAINT,
                false,
                false,
            ));
        }
        if pages > 1 {
            a = a.child(row_center(
                238.,
                10.,
                36.,
                26.,
                format!("{}/{}", current + 1, pages),
                11.,
                FAINT,
            ));
            for (prev, x, kind) in [
                (true, 212., Icon::ChevronLeft),
                (false, 274., Icon::ChevronRight),
            ] {
                a = a.child(key(x, 10., kind, INK).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.drive_page = (current + if prev { pages - 1 } else { 1 }) % pages;
                        dirty();
                        cx.notify();
                    }),
                ));
            }
        }
        for (i, title) in ["读取", "写入"].into_iter().enumerate() {
            let x = 16. + 146. * i as f32;
            let c = if i == 0 { VIOLET } else { BLUE };
            a = a
                .child(row_text(x, 80., 38., 22., title, 12., FAINT, false, false))
                .child(box_at(x + 46., 82., 86., 18.).child(graph(
                    s.disk_hist[i],
                    c,
                    self.progress,
                    self.interpolation(),
                )))
                .child(text(
                    x,
                    101.,
                    133.,
                    rate(s.data.disk[i]),
                    14.,
                    INK,
                    true,
                    false,
                ));
        }
        a
    }

    fn power(&self) -> Div {
        let mut a = card(338., 387., 150., 137.).child(header(Icon::Power, "功耗", GOLD));
        for (i, (label, item)) in [("CPU", CpuPower), ("GPU", GpuPower)]
            .into_iter()
            .enumerate()
        {
            let y = 47. + i as f32 * 43.;
            a = a
                .child(row_text(
                    16.,
                    y,
                    36.,
                    22.,
                    label,
                    12.,
                    accent(item),
                    true,
                    false,
                ))
                .child(row_text(
                    51.,
                    y,
                    83.,
                    22.,
                    item.label(&self.stats),
                    15.,
                    INK,
                    true,
                    true,
                ));
        }
        a.child(bar(16., 78., 118., 1., GRID))
    }

    fn network(&self) -> Div {
        let s = &self.stats;
        let data = &s.data;
        let mut a = card(498., 387., 296., 137.)
            .child(header(Icon::Network, "网络", BLUE))
            .child(row_text(
                102.,
                11.,
                178.,
                24.,
                label(&data.network),
                12.,
                FAINT,
                false,
                true,
            ));
        for (i, title) in ["下载", "上传"].into_iter().enumerate() {
            let y = 40. + i as f32 * 45.;
            let color = [MINT, BLUE][i];
            let total = if data.net[i].is_some() {
                capacity(Some(data.net_total[i]), None)
            } else {
                "—".into()
            };
            a = a
                .child(row_text(16., y, 38., 20., title, 12., color, true, false))
                .child(row_text(
                    58.,
                    y,
                    113.,
                    20.,
                    rate(data.net[i]),
                    13.5,
                    INK,
                    true,
                    false,
                ))
                .child(row_text(
                    16.,
                    y + 20.,
                    38.,
                    18.,
                    "累计",
                    12.,
                    FAINT,
                    false,
                    false,
                ))
                .child(row_text(
                    58.,
                    y + 20.,
                    113.,
                    18.,
                    total,
                    12.,
                    FAINT,
                    false,
                    false,
                ))
                .child(box_at(178., y + 3., 102., 31.).child(graph(
                    s.net_hist[i],
                    color,
                    self.progress,
                    self.interpolation(),
                )));
        }
        a
    }

    fn sensor_list(&self, root: Div, cx: &mut Context<Self>) -> Div {
        const ROWS: usize = 12;
        let s = &self.stats;
        let mut summary = Vec::new();
        for (device, metrics) in [
            (
                s.cpu.as_str(),
                &[Cpu, CpuMhz, CpuTemp, CpuFan, CpuPower][..],
            ),
            (
                s.data.gpu.as_str(),
                &[Gpu, GpuMhz, GpuTemp, GpuFan, GpuPower, Vram],
            ),
            (s.board.as_str(), &[SystemTemp, SystemFan]),
        ] {
            for &metric in metrics {
                if metric.value(s).is_some() {
                    summary.push(SensorRow {
                        #[cfg(windows)]
                        fan_id: None,
                        device: label(device).to_owned(),
                        label: metric.info().1.into(),
                        value: metric.label(s),
                    });
                }
            }
        }
        for drive in &s.data.drives {
            if let Some(t) = drive.temperature {
                summary.push(SensorRow {
                    #[cfg(windows)]
                    fan_id: None,
                    device: format!("{}  {}", drive.mount, drive.name),
                    label: "磁盘温度".into(),
                    value: format!("{t:.0} °C"),
                });
            }
        }
        let channels = s.sensor_rows();
        let count = summary.len() + channels.len();
        let pages = count.div_ceil(ROWS).max(1);
        let page = self.list_page.min(pages - 1);
        let mut list = card(16., 52., 778., 472.)
            .child(row_text(
                22., 0., 290., 48., "设备", 13., FAINT, true, false,
            ))
            .child(row_text(
                328.,
                0.,
                250.,
                48.,
                "传感器",
                13.,
                FAINT,
                true,
                false,
            ))
            .child(row_text(
                594.,
                0.,
                160.,
                48.,
                "当前值",
                13.,
                FAINT,
                true,
                true,
            ))
            .child(bar(20., 47., 738., 1., GRID));
        for (i, row) in summary
            .iter()
            .chain(channels)
            .skip(page * ROWS)
            .take(ROWS)
            .enumerate()
        {
            let y = 51. + i as f32 * 31.;
            list = list
                .child(row_text(
                    22.,
                    y,
                    290.,
                    31.,
                    &row.device,
                    12.,
                    FAINT,
                    false,
                    false,
                ))
                .child(row_text(
                    328., y, 250., 31., &row.label, 13., INK, false, false,
                ))
                .child(row_text(
                    594., y, 160., 31., &row.value, 13., MINT, true, true,
                ));
        }
        list = list.child(row_text(
            22.,
            428.,
            400.,
            44.,
            format!("共 {count} 项读数"),
            12.,
            FAINT,
            false,
            false,
        ));
        root.child(self.list_navigation(list, page, pages, cx))
    }

    fn process_list(&self, root: Div, d: &Desk, cx: &mut Context<Self>) -> Div {
        const ROWS: usize = 12;
        let pages = self.tasks.rows.len().div_ceil(ROWS).max(1);
        let page = self.list_page.min(pages - 1);
        let mut list = card(16., 52., 778., 472.)
            .child(row_text(
                22.,
                0.,
                280.,
                48.,
                "进程名称",
                13.,
                FAINT,
                true,
                false,
            ))
            .child(row_text(313., 0., 90., 48., "PID", 13., FAINT, true, true))
            .child(bar(20., 47., 738., 1., GRID));
        for (mem, x, title) in [(false, 450., "CPU"), (true, 610., "内存")] {
            let active = d.mem == mem;
            let weight = if mem {
                self.motion.v[SORT]
            } else {
                1. - self.motion.v[SORT]
            };
            let color = blend(FAINT, if mem { BLUE } else { MINT }, weight);
            let mut heading = box_at(x, 0., 148., 48.)
                .child(row_text(0., 0., 130., 48., title, 13., color, true, true));
            if active {
                heading = heading.child(glyph(134., 17., 14., Icon::Down, color));
            }
            list = list.child(heading.cursor_pointer().on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    let mut d = this.desk.borrow_mut();
                    d.mem = mem;
                    d.save();
                    this.list_page = 0;
                    this.tasks.order(mem);
                    dirty();
                    cx.notify()
                }),
            ));
        }
        for (i, row) in self
            .tasks
            .rows
            .iter()
            .skip(ROWS * page)
            .take(ROWS)
            .enumerate()
        {
            let y = 51. + i as f32 * 31.;
            let cpu = if row.cpu < 0. {
                "—".into()
            } else {
                format!("{:.1}%", row.cpu)
            };
            let ram = if row.mb == 0. {
                "—".into()
            } else if row.mb < 1024. {
                format!("{:.0} MB", row.mb)
            } else {
                format!("{:.2} GB", row.mb / 1024.)
            };
            list = list
                .child(row_text(
                    22.,
                    y,
                    286.,
                    31.,
                    &row.name,
                    13.,
                    if row.name == self.tasks.front {
                        MINT
                    } else {
                        INK
                    },
                    true,
                    false,
                ))
                .child(row_text(
                    313.,
                    y,
                    90.,
                    31.,
                    row.pid.to_string(),
                    12.,
                    FAINT,
                    false,
                    true,
                ))
                .child(row_text(
                    450.,
                    y,
                    130.,
                    31.,
                    cpu,
                    13.,
                    if d.mem { INK } else { MINT },
                    true,
                    true,
                ))
                .child(row_text(
                    610.,
                    y,
                    130.,
                    31.,
                    ram,
                    13.,
                    if d.mem { BLUE } else { INK },
                    true,
                    true,
                ));
        }
        list = list.child(row_text(
            22.,
            428.,
            400.,
            44.,
            if cfg!(windows) {
                format!("前台    {}", self.tasks.front)
            } else {
                "CPU 占用按全部逻辑处理器折算".to_owned()
            },
            12.,
            FAINT,
            false,
            false,
        ));
        root.child(self.list_navigation(list, page, pages, cx))
    }

    fn list_navigation(
        &self,
        mut list: Div,
        page: usize,
        pages: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        list = list.child(bar(20., 427., 738., 1., GRID)).child(row_center(
            664.,
            428.,
            56.,
            44.,
            format!("{} / {pages}", page + 1),
            12.,
            FAINT,
        ));
        for (prev, x, kind) in [
            (true, 632., Icon::ChevronLeft),
            (false, 726., Icon::ChevronRight),
        ] {
            list = list.child(key(x, 437., kind, INK).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.list_page = if prev {
                        page.saturating_sub(1)
                    } else {
                        (page + 1).min(pages - 1)
                    };
                    dirty();
                    cx.notify();
                }),
            ));
        }
        list
    }
}

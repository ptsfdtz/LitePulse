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
    let minutes = clock() / 60_000;
    let (days, hours, mins) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    let (date, uptime) = if i18n::chinese() {
        let weekday = ["日", "一", "二", "三", "四", "五", "六"][week as usize];
        (
            format!("{month} 月 {day} 日   周{weekday}"),
            format!("运行 {days} 天 {hours:02} 时 {mins:02} 分"),
        )
    } else {
        let weekday = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][week as usize];
        let month = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ][month as usize - 1];
        (
            format!("{weekday}, {month} {day}"),
            format!("Uptime {days}d {hours:02}h {mins:02}m"),
        )
    };
    card(16., 52., 170., 116.)
        .child(glyph(16., 15., 16., Icon::Clock, SKY))
        .child(row_text(39., 11., 126., 24., date, 12., FAINT, true, false))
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
            SKY,
            true,
            false,
        ))
        .child(text(16., 81., 140., uptime, 11.5, FAINT, false, false))
}

fn meter(x: f32, y: f32, w: f32, n: f32, c: u32) -> Div {
    let track = bar(x, y, w, 6., TRACK);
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
        format!("{} {:.1} GB", tr("可用", "Free"), d.total - d.gb)
    } else {
        "—".into()
    };
    card(196., 52., 204., 116.)
        .child(header(Icon::Memory, tr("内存", "Memory"), accent(Ram)))
        .child(row_text(
            116.,
            11.,
            72.,
            24.,
            percent(stats.val[1]),
            16.,
            accent(Ram),
            true,
            true,
        ))
        .child(meter(16., 43., 172., p * stats.val[1], accent(Ram)))
        .child(field(16., 55., 172., tr("已用", "Used"), used, INK))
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
    fn switch_dashboard(&mut self, page: Dashboard) {
        self.dashboard_view = page;
        self.list_scroll
            .scroll_to_item_strict(0, gpui::ScrollStrategy::Top);
        self.motion.enter_page(page != Dashboard::Overview);
        request_frame();
    }

    pub(super) fn dashboard(&self, mut root: Div, d: &Desk, cx: &mut Context<Self>) -> Div {
        let overview = self.dashboard_view == Dashboard::Overview;
        if overview {
            root = root.child(
                box_at(506., 10., 108., 32.)
                    .rounded(unit(10.))
                    .bg(rgb(CONTROL))
                    .hover(|s| s.bg(rgb(HOVER)))
                    .cursor_pointer()
                    .child(glyph(12., 7., 18., Icon::Board, SKY))
                    .child(row_center(
                        32.,
                        0.,
                        64.,
                        32.,
                        tr("传感器", "Sensors"),
                        13.,
                        INK,
                    ))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| {
                            this.switch_dashboard(Dashboard::Sensors);
                        }),
                    ),
            );
        }
        let switch = box_at(624., 10., 124., 32.)
            .rounded(unit(10.))
            .bg(rgb(CONTROL))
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
            switch.child(row_center(
                33.,
                0.,
                82.,
                32.,
                tr("返回概览", "Overview"),
                13.,
                INK,
            ))
        } else {
            switch
                .child(row_center(34., 0., 36., 32., tr("进程", "Tasks"), 13., INK))
                .child(
                    box_at(75., 6., 39., 20.)
                        .rounded(unit(7.))
                        .bg(rgb(HOVER))
                        .child(row_center(
                            0.,
                            0.,
                            39.,
                            20.,
                            self.tasks.rows.len().to_string(),
                            13.,
                            INK,
                        )),
                )
        };
        let subtitle = if self.dashboard_view == Dashboard::Sensors {
            tr("传感器", "Sensors")
        } else if self.stats.model.is_empty() {
            tr("系统监控", "System monitor")
        } else {
            &self.stats.model
        };
        let mut subtitle_width = 330.;
        if overview
            && d.updates.enabled()
            && let Some(tag) = d.updates.available()
        {
            subtitle_width = 178.;
            root = root.child(
                button(
                    350.,
                    11.,
                    144.,
                    format!("{} {tag}", tr("新版", "Update")),
                    true,
                )
                .on_mouse_down(MouseButton::Left, |_, _, _| send(OPEN_RELEASE)),
            );
        }
        let subtitle_text = |text: &str| {
            row_text(
                164.,
                10.,
                subtitle_width,
                32.,
                text,
                12.5,
                FAINT,
                false,
                false,
            )
        };
        #[cfg(all(windows, target_arch = "x86_64"))]
        let subtitle = match probe::status()
            .filter(|_| self.dashboard_view != Dashboard::Processes && !d.test)
        {
            Some(probe::Status::NeedsAuthorization) => button(
                164.,
                11.,
                178.,
                tr("硬件采集未授权 · 重新授权", "Sensor access · Retry"),
                true,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| {
                    probe::retry_authorization();
                    cx.notify();
                }),
            ),
            Some(probe::Status::Starting) => {
                subtitle_text(tr("正在启动硬件采集…", "Starting sensor access…"))
            }
            Some(probe::Status::Failed(message)) => subtitle_text(message),
            None => subtitle_text(subtitle),
        };
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        let subtitle = subtitle_text(subtitle);
        root = root
            .child(bar(149., 18., 1., 16., GRID))
            .child(subtitle)
            .child(switch.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.switch_dashboard(if this.dashboard_view == Dashboard::Overview {
                        Dashboard::Processes
                    } else {
                        Dashboard::Overview
                    });
                }),
            ))
            .child(
                key(764., 13., Icon::Settings, INK)
                    .on_mouse_down(MouseButton::Left, |_, _, _| send(21)),
            );
        let body = self.page_body();
        root.child(match self.dashboard_view {
            Dashboard::Processes => self.process_list(body, d, cx),
            Dashboard::Sensors => self.sensor_list(body, cx),
            Dashboard::Overview => self.overview(body, cx),
        })
    }

    fn overview(&self, root: Div, cx: &mut Context<Self>) -> Div {
        let s = &self.stats;
        #[cfg(windows)]
        let context = (tr("前台", "Active"), label(&self.tasks.front));
        #[cfg(unix)]
        let context = (tr("架构", "Arch"), std::env::consts::ARCH);
        let board_fan = SystemFan.value(s).map(|_| {
            let label = if s.data.sensors.system_fan.is_some() {
                tr("机箱扇", "Case fan")
            } else {
                tr("双扇均速", "Fan avg")
            };
            (label, SystemFan.label(s))
        });
        #[cfg(all(windows, target_arch = "x86_64"))]
        let board_fan =
            board_fan.or_else(|| probe::board_fans().map(|rpm| (tr("风扇", "Fan"), rpm)));
        let board_temp = SystemTemp.value(s);
        let board = card(410., 52., 384., 116.)
            .child(header(Icon::Board, tr("主板", "Board"), accent(SystemTemp)))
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
                if board_temp.is_some() { 163. } else { 352. },
                if cfg!(target_os = "macos") {
                    tr("系统", "System")
                } else {
                    "BIOS"
                },
                label(&s.bios),
                INK,
            ))
            .child(field(
                16.,
                81.,
                if board_fan.is_some() { 163. } else { 352. },
                context.0,
                context.1,
                INK,
            ))
            .when_some(board_temp, |card, temp| {
                card.child(field(
                    201.,
                    52.,
                    167.,
                    if s.data.sensors.system_temp.is_some() {
                        tr("温度", "Temp")
                    } else {
                        tr("近区最高", "Zone max")
                    },
                    format!("{temp:.0} °C"),
                    INK,
                ))
            })
            .when_some(board_fan, |card, (title, rpm)| {
                card.child(field(201., 81., 167., title, rpm, INK))
            });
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
                accent(Gpu),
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
                accent(Cpu),
            )
        };
        let interp = self.interpolation();
        let n = s.val[i];
        let shown = if n < 0. || self.previous[i] < 0. {
            n
        } else {
            self.previous[i] + (n - self.previous[i]) * interp
        };
        let (info, info_color) = if gpu {
            let hz = d.refresh_hz.map(|n| format!("{n} Hz")).unwrap_or_default();
            if let Some(f) = d.fps {
                (format!("{f:.0} FPS   {hz}"), accent(Fps))
            } else if cfg!(windows) {
                (format!("— FPS   {hz}"), accent(Fps))
            } else {
                (hz, color)
            }
        } else {
            (s.cores.clone(), color)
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
            .child(box_at(19., 46., 116., 116.).child(gauge(shown * self.progress, color, None)))
            .child(row_center(19., 78., 116., 40., percent(shown), 28., INK))
            .child(
                row_text(
                    19.,
                    117.,
                    116.,
                    22.,
                    tr("占用率", "Usage"),
                    12.,
                    FAINT,
                    false,
                    false,
                )
                .justify_center(),
            )
            .child(row_center(7., 160., 140., 24., info, 12., info_color))
            .child(bar(151., 51., 1., 128., GRID));
        let frequency_title = if cfg!(target_os = "macos") && !gpu {
            tr("参考频率", "Base")
        } else {
            tr("频率", "Clock")
        };
        let fan_row = if !gpu && d.sensors.cpu_fan.is_none() && d.sensors.system_fan.is_some() {
            (tr("系统风扇", "Sys fan"), SystemFan)
        } else {
            (tr("风扇", "Fan"), fan)
        };
        for (j, (title, item)) in [
            (frequency_title, clock),
            (tr("温度", "Temp"), temp),
            fan_row,
        ]
        .into_iter()
        .enumerate()
        {
            let y = 47. + j as f32 * 28.;
            let valid = item.value(s).is_some();
            let missing = if cfg!(windows) && matches!(item, CpuFan | GpuFan) {
                tr("暂无转速", "No RPM data")
            } else {
                "—"
            };
            a = a.child(field(
                168.,
                y,
                199.,
                title,
                if valid { item.label(s) } else { missing.into() },
                if valid { INK } else { FAINT },
            ));
        }
        if gpu {
            a = a
                .child(text(
                    168.,
                    135.,
                    60.,
                    if d.shared {
                        tr("共享显存", "Shared")
                    } else {
                        tr("显存", "VRAM")
                    },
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
        let mut a =
            card(16., 387., 312., 137.).child(header(Icon::Disk, tr("磁盘", "Disk"), accent(Read)));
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
                .child(text(
                    16.,
                    41.,
                    32.,
                    tr("已用", "Used"),
                    12.,
                    FAINT,
                    false,
                    false,
                ))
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
                .child(text(
                    238.,
                    41.,
                    58.,
                    percent(n),
                    12.5,
                    accent(Read),
                    true,
                    true,
                ))
                .child(meter(
                    16.,
                    68.,
                    280.,
                    n * self.progress,
                    if n > 90. { RED } else { accent(Read) },
                ));
        } else {
            a = a.child(text(
                16.,
                43.,
                280.,
                tr("磁盘空间   —", "Disk space   —"),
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
                        cx.notify();
                    }),
                ));
            }
        }
        for (i, metric) in [Read, Write].into_iter().enumerate() {
            let x = 16. + 146. * i as f32;
            let c = accent(metric);
            a = a
                .child(row_text(
                    x,
                    80.,
                    20.,
                    22.,
                    metric.info().2,
                    13.,
                    c,
                    true,
                    false,
                ))
                .child(box_at(x + 24., 82., 108., 18.).child(graph(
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
        let mut a =
            card(338., 387., 150., 137.).child(header(Icon::Power, tr("功耗", "Power"), GOLD));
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
            .child(header(Icon::Network, tr("网络", "Network"), BLUE))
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
        for (i, title) in [tr("下载", "Down"), tr("上传", "Up")]
            .into_iter()
            .enumerate()
        {
            let y = 40. + i as f32 * 45.;
            let color = accent([Down, Up][i]);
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
                    tr("累计", "Total"),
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
        let s = &self.stats;
        let mut summary = Vec::new();
        #[cfg(all(windows, target_arch = "x86_64"))]
        if probe::status().is_none()
            && [CpuFan, GpuFan, SystemFan]
                .iter()
                .all(|metric| metric.value(s).is_none())
            && !s
                .sensor_rows()
                .iter()
                .any(|row| row.value.ends_with(" RPM"))
        {
            summary.push(SensorRow {
                device: label(&s.board).to_owned(),
                label: tr("风扇转速", "Fan speed").into(),
                value: tr("未检测到转速反馈", "No RPM feedback").into(),
                fan_id: None,
            });
        }
        #[cfg(windows)]
        if !s.data.frame_status.is_empty() {
            let display = match (s.data.fps, s.data.frame_ms) {
                (Some(fps), Some(ms)) => format!("{fps:.0} FPS · {ms:.1} ms"),
                (Some(fps), None) => format!("{fps:.0} FPS"),
                _ => "—".into(),
            };
            summary.push(SensorRow {
                device: tr("前台应用 · 帧率与帧时间", "Active app · FPS and frame time").into(),
                label: match s.data.frame_pid {
                    Some(pid) => format!("{} · PID {pid}", s.data.frame_status),
                    None => s.data.frame_status.into(),
                },
                value: display,
                fan_id: None,
            });
        }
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
                        label: metric.title(s).into(),
                        value: metric.label(s),
                    });
                }
            }
        }
        #[cfg(windows)]
        if let Some(volts) = s.data.gpu_voltage {
            summary.push(SensorRow {
                device: label(&s.data.gpu).to_owned(),
                label: tr("GPU 电压", "GPU voltage").into(),
                value: format!("{volts:.3} V"),
                fan_id: None,
            });
        }
        for drive in &s.data.drives {
            if let Some(t) = drive.temperature {
                summary.push(SensorRow {
                    #[cfg(windows)]
                    fan_id: None,
                    device: format!("{}  {}", drive.mount, drive.name),
                    label: tr("磁盘温度", "Disk temperature").into(),
                    value: format!("{t:.0} °C"),
                });
            }
        }
        let count = summary.len() + s.sensor_rows().len();
        let list = card(16., 52., 778., 472.)
            .child(row_text(
                22.,
                0.,
                290.,
                48.,
                tr("设备", "Device"),
                13.,
                FAINT,
                true,
                false,
            ))
            .child(row_text(
                328.,
                0.,
                250.,
                48.,
                tr("传感器", "Sensors"),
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
                tr("当前值", "Current"),
                13.,
                FAINT,
                true,
                true,
            ))
            .child(bar(20., 47., 738., 1., GRID));
        let widget = cx.entity();
        let rows = gpui::uniform_list("sensor-rows", count, move |range, _, cx| {
            let channels = widget.read(cx).stats.sensor_rows();
            range
                .map(|i| {
                    // A sample may expire between render and layout. Preserve row
                    // height until the next refresh instead of indexing stale data.
                    let row = if i < summary.len() {
                        &summary[i]
                    } else if let Some(row) = channels.get(i - summary.len()) {
                        row
                    } else {
                        return table_row();
                    };
                    table_row()
                        .child(row_text(
                            22.,
                            0.,
                            290.,
                            ROW_HEIGHT,
                            &row.device,
                            12.,
                            FAINT,
                            false,
                            false,
                        ))
                        .child(row_text(
                            328., 0., 250., ROW_HEIGHT, &row.label, 13., INK, false, false,
                        ))
                        .child(row_text(
                            594., 0., 160., ROW_HEIGHT, &row.value, 13., MINT, true, true,
                        ))
                })
                .collect()
        });
        root.child(list.child(self.scroll_rows(rows, 13)))
    }

    fn process_list(&self, root: Div, d: &Desk, cx: &mut Context<Self>) -> Div {
        let count = self.tasks.rows.len();
        let mut list = card(16., 52., 778., 472.)
            .child(row_text(
                22.,
                0.,
                280.,
                48.,
                tr("进程名称", "Process name"),
                13.,
                FAINT,
                true,
                false,
            ))
            .child(row_text(313., 0., 90., 48., "PID", 13., FAINT, true, true))
            .child(bar(20., 47., 738., 1., GRID));
        for (mem, x, title) in [(false, 450., "CPU"), (true, 610., tr("内存", "Memory"))] {
            let active = d.mem == mem;
            let weight = if mem {
                self.motion.v[SORT]
            } else {
                1. - self.motion.v[SORT]
            };
            let color = blend(FAINT, accent(if mem { Ram } else { Cpu }), weight);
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
                    this.list_scroll
                        .scroll_to_item_strict(0, gpui::ScrollStrategy::Top);
                    this.tasks.order(mem);
                    cx.notify()
                }),
            ));
        }
        let widget = cx.entity();
        let mem = d.mem;
        let rows = gpui::uniform_list("process-rows", count, move |range, _, cx| {
            let tasks = &widget.read(cx).tasks;
            range
                .map(|i| {
                    tasks
                        .rows
                        .get(i)
                        .map_or_else(table_row, |row| process_row(row, &tasks.front, mem))
                })
                .collect()
        });
        let front = if cfg!(windows) {
            format!("{}    {}", tr("前台", "Active app"), self.tasks.front)
        } else {
            tr(
                "CPU 占用按全部逻辑处理器折算",
                "CPU usage is averaged across all logical processors",
            )
            .to_owned()
        };
        root.child(
            list.child(self.scroll_rows(rows, 12))
                .child(bar(20., 427., 738., 1., GRID))
                .child(row_text(
                    22., 428., 550., 44., front, 12., FAINT, false, false,
                ))
                .child(row_text(
                    588.,
                    428.,
                    166.,
                    44.,
                    if i18n::chinese() {
                        format!("共 {count} 个进程")
                    } else if count == 1 {
                        "1 process".into()
                    } else {
                        format!("{count} processes")
                    },
                    12.,
                    FAINT,
                    false,
                    true,
                )),
        )
    }

    fn scroll_rows(&self, rows: gpui::UniformList, visible: usize) -> Div {
        let height = ROW_HEIGHT * visible as f32;
        let scroll = self.list_scroll.0.borrow().base_handle.clone();
        box_at(0., 51., 778., height)
            .overflow_hidden()
            .child(
                rows.size_full()
                    .line_height(unit(16.))
                    .track_scroll(self.list_scroll.clone()),
            )
            .child(
                box_at(766., 0., 3., height).child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            if let Some(thumb) =
                                scroll_thumb(bounds, scroll.offset().y, scroll.max_offset().height)
                            {
                                window.paint_quad(
                                    gpui::fill(thumb, rgb(SCROLL)).corner_radii(px(2.)),
                                );
                            }
                        },
                    )
                    .size_full(),
                ),
            )
    }
}

const ROW_HEIGHT: f32 = 31.;

fn table_row() -> Div {
    div().relative().w_full().h(unit(ROW_HEIGHT))
}

fn process_row(row: &Row, front: &str, mem: bool) -> Div {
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
    table_row()
        .child(row_text(
            22.,
            0.,
            286.,
            ROW_HEIGHT,
            &row.name,
            13.,
            if row.name == front { MINT } else { INK },
            true,
            false,
        ))
        .child(row_text(
            313.,
            0.,
            90.,
            ROW_HEIGHT,
            row.pid.to_string(),
            12.,
            FAINT,
            false,
            true,
        ))
        .child(row_text(
            450.,
            0.,
            130.,
            ROW_HEIGHT,
            cpu,
            13.,
            if mem { INK } else { accent(Cpu) },
            true,
            true,
        ))
        .child(row_text(
            610.,
            0.,
            130.,
            ROW_HEIGHT,
            ram,
            13.,
            if mem { accent(Ram) } else { INK },
            true,
            true,
        ))
}

fn scroll_thumb(
    track: Bounds<gpui::Pixels>,
    offset: gpui::Pixels,
    max: gpui::Pixels,
) -> Option<Bounds<gpui::Pixels>> {
    let height = track.size.height;
    if height <= px(0.) || max <= px(0.) {
        return None;
    }
    let thumb = (height * (height / (height + max)))
        .max(px(18.))
        .min(height);
    let progress = (-offset / max).clamp(0., 1.);
    Some(Bounds::new(
        track.origin + point(px(0.), (height - thumb) * progress),
        size(track.size.width, thumb),
    ))
}

#[test]
fn dashboard_scroll_thumb_handles_short_long_and_shrinking_lists() {
    let track = Bounds::new(point(px(8.), px(60.)), size(px(3.), px(372.)));
    assert_eq!(scroll_thumb(track, px(0.), px(0.)), None);
    let middle = scroll_thumb(track, px(-186.), px(372.)).unwrap();
    assert_eq!(middle.top(), px(153.));
    assert_eq!(middle.size.height, px(186.));
    let top = scroll_thumb(track, px(12.), px(20000.)).unwrap();
    assert_eq!(top.top(), track.top());
    assert_eq!(top.size.height, px(18.));
    let bottom = scroll_thumb(track, px(-22000.), px(20000.)).unwrap();
    assert_eq!(bottom.bottom(), track.bottom());
}

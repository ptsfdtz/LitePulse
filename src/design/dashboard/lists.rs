use super::*;

impl Widget {
    pub(super) fn sensor_list(&self, root: Div, cx: &mut Context<Self>) -> Div {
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

    pub(super) fn process_list(&self, root: Div, d: &Desk, cx: &mut Context<Self>) -> Div {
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

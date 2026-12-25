use super::*;

fn edit(control: Div, change: Edit, cx: &mut Context<Widget>) -> Div {
    control.cursor_pointer().on_mouse_down(
        MouseButton::Left,
        cx.listener(move |this, _, _, _| {
            this.edit = Some(change);
            send(30);
        }),
    )
}

impl Widget {
    pub(super) fn options(&self, mut root: Div, d: &Desk, cx: &mut Context<Self>) -> Div {
        for (i, title) in ["模块编排", "外观与行为"].into_iter().enumerate() {
            let appearance = i == 1;
            root = root.child(
                button(
                    299. + i as f32 * 108.,
                    11.,
                    103.,
                    title,
                    appearance == self.appearance,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.appearance = appearance;
                        dirty();
                        cx.notify()
                    }),
                ),
            );
        }
        root = root
            .child(
                button(610., 11., 96., "查看概览", false)
                    .on_mouse_down(MouseButton::Left, |_, _, _| send(31)),
            )
            .child(
                button(716., 11., 78., "完成", true)
                    .on_mouse_down(MouseButton::Left, |_, _, _| send(25)),
            );
        if self.appearance {
            return self.appearance_panel(root, d, cx);
        }
        let layout = &d.layout;
        let count = layout.items.len();
        let pages = count.div_ceil(MODULE_ROWS);
        let page = self.module_page.min(pages - 1);
        let mut chosen = card(16., 54., 477., 470.)
            .child(row_text(
                16.,
                0.,
                64.,
                50.,
                "已选模块",
                14.,
                INK,
                true,
                false,
            ))
            .child(
                box_at(81., 15., 27., 20.)
                    .rounded(unit(7.))
                    .bg(rgb(0x28394c))
                    .child(row_center(
                        0.,
                        0.,
                        27.,
                        20.,
                        count.to_string(),
                        12.,
                        0xc0d1e7,
                    )),
            )
            .child(row_text(
                28.,
                43.,
                110.,
                28.,
                "指标与当前值",
                11.5,
                FAINT,
                false,
                false,
            ))
            .child(
                row_text(142., 43., 204., 28., "显示样式", 11.5, FAINT, false, false)
                    .justify_center(),
            )
            .child(
                row_text(363., 43., 98., 28., "排序与移除", 11.5, FAINT, false, false)
                    .justify_center(),
            );
        if pages > 1 {
            chosen = chosen.child(row_center(
                387.,
                0.,
                43.,
                50.,
                format!("{} / {}", page + 1, pages),
                12.,
                FAINT,
            ));
            for (target, x, kind) in [
                (page.saturating_sub(1), 356., Icon::ChevronLeft),
                ((page + 1).min(pages - 1), 435., Icon::ChevronRight),
            ] {
                chosen = chosen.child(if target == page {
                    glyph(x + 5., 17., 16., kind, 0x55667b)
                } else {
                    key(x, 12., kind, INK).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.module_page = target;
                            dirty();
                            cx.notify();
                        }),
                    )
                });
            }
        }
        // Limit spacing on short pages and keep all controls on one centerline.
        let start = page * MODULE_ROWS;
        let items = &layout.items[start..count.min(start + MODULE_ROWS)];
        let step = (384. / items.len() as f32).floor().min(64.);
        for (j, item) in items.iter().enumerate() {
            let i = j + start;
            let y = 71. + j as f32 * step;
            let mid = y + step * 0.5;
            let color = accent(item.metric);
            chosen = chosen
                .child(bar(16., y, 445., 1., GRID))
                .child(bar(16., mid - 13., 3., 26., color))
                .child(row_text(
                    28.,
                    mid - 19.,
                    110.,
                    20.,
                    item.metric.info().1,
                    13.,
                    INK,
                    true,
                    false,
                ))
                .child(row_text(
                    28.,
                    mid + 1.,
                    110.,
                    18.,
                    item.metric.label(&self.stats),
                    12.,
                    color,
                    false,
                    false,
                ));
            for (k, style) in STYLES.into_iter().enumerate() {
                let label = ["数字", "圆环", "分段", "曲线"][k];
                let active = item.style == style;
                let choice = box_at(142. + k as f32 * 52., mid - 15., 48., 30.)
                    .rounded(unit(8.))
                    .bg(rgb(if active {
                        blend(CARD, color, 0.16)
                    } else {
                        0x1d2a3b
                    }))
                    .hover(move |s| s.bg(rgb(blend(CARD, color, 0.24))))
                    .child(row_center(
                        0.,
                        0.,
                        48.,
                        30.,
                        label,
                        12.,
                        if active { color } else { FAINT },
                    ));
                chosen = chosen.child(edit(choice, Edit::Style(i, style), cx));
            }
            for (x, kind, tint, enabled, action) in [
                (
                    363.,
                    Icon::Up,
                    INK,
                    i > 0,
                    Edit::Move(i, i.saturating_sub(1)),
                ),
                (399., Icon::Down, INK, i + 1 < count, Edit::Move(i, i + 1)),
                (
                    435.,
                    Icon::Remove,
                    RED,
                    count > 1,
                    Edit::Toggle(item.metric),
                ),
            ] {
                chosen = chosen.child(if enabled {
                    edit(key(x, mid - 13., kind, tint), action, cx)
                } else {
                    glyph(x + 5., mid - 8., 16., kind, 0x55667b)
                });
            }
        }

        let mut library = card(503., 54., 291., 470.)
            .child(row_text(
                15.,
                0.,
                115.,
                50.,
                "可选指标",
                14.,
                INK,
                true,
                false,
            ))
            .child(row_text(
                129.,
                0.,
                147.,
                50.,
                "点击添加或移除",
                11.5,
                FAINT,
                false,
                true,
            ));
        let metrics = METRICS
            .into_iter()
            .filter(|&metric| !cfg!(unix) || !matches!(metric, Fps | Frame) || layout.has(metric));
        let pitch = 410. / metrics.clone().count().div_ceil(2) as f32;
        let height = pitch - 6.;
        for (i, metric) in metrics.enumerate() {
            let c = accent(metric);
            let active = layout.has(metric);
            let x = 15. + 134. * (i % 2) as f32;
            let y = 51. + pitch * (i / 2) as f32;
            let tile = box_at(x, y, 127., height)
                .rounded(unit(9.))
                .bg(rgb(if active {
                    blend(CARD, c, 0.13)
                } else {
                    0x202d3e
                }))
                .hover(move |style| style.bg(rgb(blend(CARD, c, 0.21))))
                .child(row_text(
                    11.,
                    0.,
                    88.,
                    height,
                    metric.info().1,
                    12.5,
                    if active { c } else { INK },
                    active,
                    false,
                ))
                .child(glyph(
                    101.,
                    (height - 16.) / 2.,
                    16.,
                    if active { Icon::Check } else { Icon::Plus },
                    if active { c } else { FAINT },
                ));
            library = library.child(if active && count == 1 {
                tile
            } else {
                edit(tile, Edit::Toggle(metric), cx)
            });
        }
        root.child(chosen).child(library)
    }

    fn appearance_panel(&self, root: Div, d: &Desk, cx: &mut Context<Self>) -> Div {
        let v = &self.motion.v;
        let panel = |x, title: &str| {
            card(x, 54., 384., 375.)
                .child(row_text(18., 0., 348., 52., title, 15., INK, true, false))
                .child(bar(18., 52., 348., 1., GRID))
        };
        let mut style = panel(16., "悬浮条外观")
            .child(bar(18., 150., 348., 1., GRID))
            .child(bar(18., 248., 348., 1., GRID))
            .child(row_text(
                18.,
                66.,
                164.,
                24.,
                "模块排列",
                13.5,
                INK,
                true,
                false,
            ));
        for (i, name) in ["连续胶囊", "独立胶囊"].into_iter().enumerate() {
            let active = d.layout.split == (i == 1);
            let b = button(18. + i as f32 * 178., 100., 170., name, active);
            style = style.child(if active { b } else { edit(b, Edit::Split, cx) });
        }
        style = style
            .child(row_text(
                18.,
                164.,
                164.,
                24.,
                "不透明度",
                13.5,
                INK,
                true,
                false,
            ))
            .child(
                box_at(18., 195., 348., 38.)
                    .bg(rgb(PANEL))
                    .rounded(unit(12.)),
            )
            .child(
                box_at(22. + v[ALPHA_TAB] * 68., 199., 68., 30.)
                    .bg(rgb(0x214940))
                    .rounded(unit(9.)),
            );
        for (i, n) in [50, 65, 82, 90, 100].into_iter().enumerate() {
            style = style.child(
                row_center(
                    22. + i as f32 * 68.,
                    195.,
                    68.,
                    38.,
                    format!("{n}%"),
                    12.5,
                    if d.alpha == n { MINT } else { FAINT },
                )
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, _, _| send(100 + n)),
            );
        }
        let mut actions = panel(410., "交互").child(bar(18., 213., 348., 1., GRID));
        for (i, (cmd, title, description, mid)) in [
            (5, "深色底板", "关闭后，文字保留深色描边", 311.),
            (8, "悬停展开详情", "鼠标停在小条上时显示仪表盘", 133.),
            #[cfg(windows)]
            (3, "鼠标穿透", "点击托盘图标即可解除", 294.),
        ]
        .into_iter()
        .enumerate()
        {
            let on = v[i];
            let toggle = box_at(18., mid - 34., 348., 68.)
                .cursor_pointer()
                .child(row_text(0., 10., 284., 24., title, 13.5, INK, true, false))
                .child(row_text(
                    0.,
                    36.,
                    284.,
                    22.,
                    description,
                    12.,
                    FAINT,
                    false,
                    false,
                ))
                .child(bar(306., 22., 42., 24., blend(0x425165, MINT, on)))
                .child(bar(
                    309. + on * 18.,
                    25.,
                    18.,
                    18.,
                    blend(INK, 0x0d3428, on),
                ))
                .on_mouse_down(MouseButton::Left, move |_, _, _| send(cmd));
            if i == 0 {
                style = style.child(toggle)
            } else {
                actions = actions.child(toggle)
            }
        }
        #[cfg(unix)]
        {
            actions = actions
                .child(row_text(
                    18.,
                    270.,
                    348.,
                    24.,
                    "点击小条打开概览",
                    13.5,
                    INK,
                    true,
                    false,
                ))
                .child(row_text(
                    18.,
                    296.,
                    348.,
                    22.,
                    if wayland() {
                        "Wayland 桌面环境负责窗口位置和层级"
                    } else {
                        "点击概览右上角的齿轮打开设置"
                    },
                    12.,
                    FAINT,
                    false,
                    false,
                ));
        }
        let mut bottom = card(16., 439., 778., 85.)
            .child(row_text(
                18.,
                18.,
                294.,
                24.,
                "窗口位置",
                14.,
                INK,
                true,
                false,
            ))
            .child(row_text(
                18.,
                44.,
                330.,
                22.,
                "拖动小条改变位置，单击打开概览",
                12.,
                FAINT,
                false,
                false,
            ));
        let mut x = 638.;
        for (cmd, name) in [(99, "退出 LitePulse"), (1, "隐藏小条"), (2, "顶部居中")] {
            #[cfg(unix)]
            if cmd == 1 || (cmd == 2 && wayland()) {
                continue;
            }
            let mut action = button(x, 27.5, 122., name, false);
            if cmd == 99 {
                action = action.bg(rgb(0x482730)).hover(|s| s.bg(rgb(0x66303f)))
            }
            bottom =
                bottom.child(action.on_mouse_down(MouseButton::Left, move |_, _, _| send(cmd)));
            x -= 131.;
        }
        root.child(style).child(actions).child(bottom)
    }
}

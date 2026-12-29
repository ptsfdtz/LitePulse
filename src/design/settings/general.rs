use super::*;

fn pixel_stepper(x: f32, mid: f32, value: i32, min: i32, max: i32, command: i32) -> Div {
    let mut control = box_at(x, mid - 18., 130., 36.)
        .rounded(unit(12.))
        .bg(rgb(PANEL))
        .child(row_center(
            37.,
            0.,
            56.,
            36.,
            format!("{value} px"),
            14.,
            SKY,
        ));
    for (left, icon, target) in [(3., Icon::Remove, value - 1), (93., Icon::Plus, value + 1)] {
        let enabled = (min..=max).contains(&target);
        let key = box_at(left, 3., 34., 30.)
            .rounded(unit(9.))
            .bg(rgb(if enabled { CONTROL } else { CARD }))
            .child(glyph(
                8.,
                6.,
                18.,
                icon,
                if enabled { INK } else { DISABLED },
            ));
        control = control.child(if enabled {
            key.cursor_pointer()
                .hover(|s| s.bg(rgb(HOVER)))
                .on_mouse_down(MouseButton::Left, move |_, _, _| send(command + target))
        } else {
            key
        });
    }
    control
}

impl Widget {
    pub(super) fn general_panel(&self, root: Div, d: &Desk, cx: &mut Context<Self>) -> Div {
        let v = &self.motion.v;
        let (height, header) = (375., 51.);
        let names = [
            tr("模块排列", "Layout"),
            tr("文字配色", "Text color"),
            tr("不透明度", "Opacity"),
            tr("字母大小", "Label size"),
            tr("模块间距", "Spacing"),
        ];
        let step = (height - header) / names.len() as f32;
        let mid = |i: usize| header + (i as f32 + 0.5) * step;
        let panel = |x, title: &str| {
            card(x, 54., 384., height)
                .child(row_text(
                    18., 0., 348., header, title, 15., INK, true, false,
                ))
                .child(bar(18., header, 348., 1., GRID))
        };
        let divider = |i: usize| bar(18., header + i as f32 * step, 348., 1., GRID);
        let mut style = panel(16., tr("悬浮条外观", "Bar appearance"));
        for (i, name) in names.into_iter().enumerate() {
            if i > 0 {
                style = style.child(divider(i));
            }
            style = style.child(row_text(
                18.,
                mid(i) - 15.,
                78.,
                30.,
                name,
                14.,
                INK,
                true,
                false,
            ));
        }
        for (i, name) in [tr("连续胶囊", "Joined"), tr("独立胶囊", "Separate")]
            .into_iter()
            .enumerate()
        {
            let active = d.current_layout().split == (i == 1);
            let b = button(98. + i as f32 * 138., mid(0) - 15., 130., name, active);
            style = style.child(if active { b } else { edit(b, Edit::Split, cx) });
        }
        for (i, (mode, name)) in [
            (InkMode::Auto, tr("自动", "Auto")),
            (InkMode::Light, tr("浅色字", "Light")),
            (InkMode::Dark, tr("深色字", "Dark")),
        ]
        .into_iter()
        .enumerate()
        {
            let active = d.ink == mode;
            let choice = button(98. + i as f32 * 92., mid(1) - 15., 84., name, active);
            style = style.child(choice.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    let mut desk = this.desk.borrow_mut();
                    if desk.ink != mode {
                        desk.ink = mode;
                        desk.save();
                        cx.notify();
                    }
                }),
            ));
        }
        let alpha_y = mid(2) - 18.;
        style = style
            .child(pixel_stepper(
                236.,
                mid(3),
                d.label_size,
                LABEL_MIN,
                LABEL_MAX,
                300,
            ))
            .child(pixel_stepper(
                236.,
                mid(4),
                d.module_gap,
                GAP_MIN,
                GAP_MAX,
                400,
            ))
            .child(
                box_at(98., alpha_y, 268., 36.)
                    .bg(rgb(PANEL))
                    .rounded(unit(12.)),
            )
            .child(
                box_at(102. + v[ALPHA_TAB] * 52., alpha_y + 3., 52., 30.)
                    .bg(rgb(SELECTED))
                    .rounded(unit(9.)),
            );
        for (i, n) in [50, 65, 82, 90, 100].into_iter().enumerate() {
            style = style.child(
                row_center(
                    102. + i as f32 * 52.,
                    alpha_y,
                    52.,
                    36.,
                    format!("{n}%"),
                    12.5,
                    if d.alpha == n { SKY } else { FAINT },
                )
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, _, _| send(100 + n)),
            );
        }
        #[cfg(windows)]
        let (startup, tint) = if d.startup_error {
            (
                tr(
                    "开机自启动 · 设置失败，点击重试",
                    "Startup failed · Click to retry",
                ),
                RED,
            )
        } else {
            (tr("开机自启动", "Launch at sign-in"), INK)
        };
        let mut actions = panel(410., tr("功能开关", "Behavior"));
        #[cfg(all(windows, target_arch = "x86_64"))]
        if probe::has_channels() || !fans::assignments().automatic() {
            let open = box_at(244., 10.5, 122., 30.)
                .rounded(unit(9.))
                .bg(rgb(CONTROL))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(HOVER)))
                .child(row_center(
                    8.,
                    0.,
                    84.,
                    30.,
                    tr("传感器配置", "Sensors"),
                    13.,
                    INK,
                ))
                .child(glyph(94., 7., 16., Icon::ChevronRight, BLUE))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.switch_settings(SettingsPage::Fans)),
                );
            actions = actions.child(open);
        }
        let action_rows = [
            (TOGGLE_SMART, tr("智能模式", "Smart mode"), v[SMART], INK),
            (5, tr("显示底板", "Show background"), v[BACK], INK),
            #[cfg(windows)]
            (
                TOGGLE_PASSIVE,
                tr("无感模式", "Passive mode"),
                v[PASSIVE],
                INK,
            ),
            (
                TOGGLE_HOVER,
                tr("悬停展开详情", "Show details on hover"),
                v[HOVER_OPEN],
                INK,
            ),
            #[cfg(windows)]
            (9, startup, v[STARTUP], tint),
            if d.updates.save_failed {
                (
                    TOGGLE_UPDATES,
                    tr("自动检查更新 · 保存失败", "Auto-check · Save failed"),
                    v[AUTO_CHECK],
                    RED,
                )
            } else {
                (
                    TOGGLE_UPDATES,
                    tr("自动检查更新", "Check for updates automatically"),
                    v[AUTO_CHECK],
                    INK,
                )
            },
        ];
        let step = (height - header) / action_rows.len() as f32;
        let mid = |i: usize| header + (i as f32 + 0.5) * step;
        for (i, (cmd, title, on, color)) in action_rows.into_iter().enumerate() {
            if i > 0 {
                actions = actions.child(bar(18., header + i as f32 * step, 348., 1., GRID));
            }
            let hit_height = step - 2.;
            let center = hit_height * 0.5;
            let toggle = box_at(18., mid(i) - center, 348., hit_height)
                .child(row_text(
                    0., 0., 284., hit_height, title, 14., color, true, false,
                ))
                .child(bar(306., center - 12., 42., 24., blend(TRACK, SKY, on)))
                .child(bar(
                    309. + on * 18.,
                    center - 9.,
                    18.,
                    18.,
                    blend(INK, PANEL, on),
                ));
            actions = actions.child(if d.passive && cmd == TOGGLE_HOVER {
                toggle.opacity(0.48)
            } else {
                toggle
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, _, _| send(cmd))
            });
        }
        let title = if d.smart.enabled {
            format!(
                "{}  ·  {}",
                d.smart.active.label(),
                tr("场景配置", "Scenes")
            )
        } else {
            tr("场景配置", "Scenes").to_owned()
        };
        actions = actions.child(
            box_at(122., mid(0) - 16., 182., 32.)
                .rounded(unit(9.))
                .bg(rgb(CONTROL))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(HOVER)))
                .child(row_center(
                    0.,
                    0.,
                    164.,
                    32.,
                    title,
                    13.,
                    if d.smart.enabled { SKY } else { INK },
                ))
                .child(glyph(157., 8., 16., Icon::ChevronRight, BLUE))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.switch_settings(SettingsPage::Smart);
                    }),
                ),
        );
        root.child(style)
            .child(actions)
            .child(window_actions(&d.updates))
    }
}

fn window_actions(updates: &updates::Updates) -> Div {
    let (status, color) = if updates.checking() {
        (
            tr("正在检查更新…", "Checking for updates…").to_owned(),
            FAINT,
        )
    } else if updates.failed() {
        (
            tr("检查失败，请重试", "Check failed · Try again").to_owned(),
            RED,
        )
    } else if let Some(tag) = updates.available() {
        (
            format!("{} {tag}", tr("发现新版本", "Update available")),
            MINT,
        )
    } else if updates.checked() {
        (tr("暂无新版本", "No updates available").to_owned(), FAINT)
    } else {
        (
            tr("GitHub 正式版", "Stable releases on GitHub").to_owned(),
            FAINT,
        )
    };
    let mut footer = card(16., 439., 778., 85.)
        .child(row_text(
            18.,
            17.,
            198.,
            26.,
            format!("LitePulse v{}", updates::CURRENT),
            15.,
            INK,
            true,
            false,
        ))
        .child(row_text(
            18., 43., 198., 24., status, 12.5, color, false, false,
        ))
        .child(bar(536., 24., 1., 37., GRID));
    let check = if updates.checking() {
        row_center(
            222.,
            27.5,
            148.,
            30.,
            tr("检查中…", "Checking…"),
            12.5,
            DISABLED,
        )
        .rounded(unit(9.))
        .bg(rgb(CONTROL))
    } else {
        button(222., 27.5, 148., tr("检查更新", "Check for updates"), false)
            .on_mouse_down(MouseButton::Left, |_, _, _| send(CHECK_UPDATES))
    };
    footer = footer.child(check);
    if updates.available().is_some() {
        footer = footer.child(
            button(380., 27.5, 134., tr("查看新版", "View release"), true)
                .on_mouse_down(MouseButton::Left, |_, _, _| send(OPEN_RELEASE)),
        );
    }
    #[cfg(windows)]
    let footer = footer.child(
        button(558., 27.5, 96., tr("隐藏", "Hide"), false)
            .on_mouse_down(MouseButton::Left, |_, _, _| send(1)),
    );
    footer.child(
        colored_button(
            664.,
            27.5,
            96.,
            tr("退出", "Quit"),
            (blend(CARD, RED, 0.16), blend(CARD, RED, 0.25), INK),
        )
        .on_mouse_down(MouseButton::Left, |_, _, _| send(99)),
    )
}

#[test]
fn window_actions_build_without_duplicate_hover() {
    let _ = window_actions(&updates::Updates::default());
}

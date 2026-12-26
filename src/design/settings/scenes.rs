use super::*;

const ROW_HEIGHT: f32 = 62.;
const TEXT_X: f32 = 60.;
const COUNT_RIGHT: f32 = 382.;

fn identity(scene: Scene) -> (Icon, u32) {
    match scene {
        Scene::Office => (Icon::Office, BLUE),
        Scene::Game => (Icon::Game, VIOLET),
        Scene::Develop => (Icon::Code, MINT),
        Scene::Create => (Icon::Pen, GOLD),
        Scene::Transfer => (Icon::Down, SKY),
        Scene::Idle => (Icon::Moon, 0xb2bffc),
    }
}

fn summary(layout: &Layout, count_x: f32) -> Div {
    const SEPARATOR: &str = " · ";
    let mut line = String::new();
    for item in &layout.items {
        let name = match item.metric {
            Cpu | Gpu | Fps | Read | Write => item.metric.info().2,
            Ram => tr("内存", "Memory"),
            Down => tr("下载", "Down"),
            Up => tr("上传", "Up"),
            Vram => tr("显存", "VRAM"),
            other => other.info().1,
        };
        if !line.is_empty() {
            line.push_str(SEPARATOR);
        }
        line.push_str(name);
    }
    line_box(TEXT_X, 31., count_x - TEXT_X - 6., 22., 12., FAINT).child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let style = window.text_style();
                let size = style.font_size.to_pixels(window.rem_size());
                let shape = |text: gpui::SharedString| {
                    let run = style.to_run(text.len());
                    window.text_system().shape_line(text, size, &[run], None)
                };
                // Keep whole names when the count column limits the preview.
                let mut preview = shape(line.into());
                if preview.width > bounds.size.width {
                    let limit = bounds.size.width - shape("…".into()).width;
                    let end = preview
                        .text
                        .rmatch_indices(SEPARATOR)
                        .map(|(i, _)| i)
                        .find(|&i| preview.x_for_index(i) <= limit)
                        .unwrap_or(0);
                    preview = shape(format!("{}…", &preview.text[..end]).into());
                }
                let _ = preview.paint(bounds.origin, bounds.size.height, window, cx);
            },
        )
        .size_full(),
    )
}

fn navigate(control: Div, page: SettingsPage, cx: &mut Context<Widget>) -> Div {
    control.on_mouse_down(
        MouseButton::Left,
        cx.listener(move |this, _, _, _| {
            this.switch_settings(page);
        }),
    )
}

fn set_rule(control: Div, app: &str, scene: Option<Scene>, cx: &mut Context<Widget>) -> Div {
    let app = app.to_owned();
    control.on_mouse_down(
        MouseButton::Left,
        cx.listener(move |this, _, _, _| {
            this.rule = Some((app.clone(), scene));
            send(SET_RULE);
        }),
    )
}

impl Widget {
    pub(super) fn smart_panel(&self, root: Div, d: &Desk, cx: &mut Context<Self>) -> Div {
        let smart = &d.smart;
        let count_width = if crate::i18n::chinese() { 64. } else { 80. };
        let count_x = COUNT_RIGHT - count_width;
        let mut layouts = card(16., 54., 434., 470.)
            .child(row_text(
                18.,
                0.,
                120.,
                60.,
                tr("场景布局", "Scenes"),
                16.,
                INK,
                true,
                false,
            ))
            .child(navigate(
                button(316., 15., 100., tr("返回设置", "Settings"), false),
                SettingsPage::General,
                cx,
            ));
        for (index, scene) in SCENES.into_iter().enumerate() {
            let (icon, color) = identity(scene);
            let layout = &smart.layouts[index];
            let current = smart.enabled && smart.active == scene;
            let mut row = box_at(10., 60. + index as f32 * 66., 414., ROW_HEIGHT)
                .rounded(unit(11.))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(blend(CARD, color, 0.15))))
                .child(
                    box_at(9., (ROW_HEIGHT - 38.) / 2., 38., 38.)
                        .rounded(unit(11.))
                        .bg(rgb(blend(CARD, color, 0.12)))
                        .child(glyph(8., 8., 22., icon, color)),
                )
                .child(row_text(
                    TEXT_X,
                    7.,
                    70.,
                    24.,
                    scene.label(),
                    14.,
                    INK,
                    true,
                    false,
                ))
                .child(summary(layout, count_x))
                .child(
                    line_box(count_x, 0., count_width, ROW_HEIGHT, 12.5, FAINT)
                        .justify_center()
                        .child(format!(
                            "{} {}",
                            layout.items.len(),
                            tr(
                                "个模块",
                                if layout.items.len() == 1 {
                                    "module"
                                } else {
                                    "modules"
                                }
                            )
                        )),
                )
                .child(glyph(
                    386.,
                    (ROW_HEIGHT - 18.) / 2.,
                    18.,
                    Icon::ChevronRight,
                    FAINT,
                ));
            if current {
                row = row.bg(rgb(blend(CARD, color, 0.075))).child(
                    row_center(134., 9., 54., 20., tr("使用中", "Active"), 11.5, color)
                        .rounded(unit(6.))
                        .bg(rgb(blend(CARD, color, 0.16))),
                );
            }
            layouts = layouts.child(navigate(row, SettingsPage::Scene(scene), cx));
        }

        let on = self.motion.v[SMART];
        let status = if smart.enabled {
            format!(
                "{}  ·  {}",
                tr("当前场景", "Active scene"),
                smart.active.label()
            )
        } else {
            tr("已关闭  ·  使用手动布局", "Off  ·  Manual layout").to_string()
        };
        let mode = card(460., 54., 334., 98.)
            .child(
                box_at(0., 0., 334., 56.)
                    .cursor_pointer()
                    .child(row_text(
                        18.,
                        0.,
                        208.,
                        56.,
                        tr("智能模式", "Smart mode"),
                        16.,
                        INK,
                        true,
                        false,
                    ))
                    .child(bar(274., 16., 42., 24., blend(TRACK, SKY, on)))
                    .child(bar(277. + on * 18., 19., 18., 18., blend(INK, PANEL, on)))
                    .on_mouse_down(MouseButton::Left, |_, _, _| send(TOGGLE_SMART)),
            )
            .child(row_text(
                18.,
                50.,
                298.,
                26.,
                status,
                14.,
                if smart.enabled { SKY } else { FAINT },
                true,
                false,
            ));
        let mut rules = card(460., 162., 334., 362.)
            .child(row_text(
                18.,
                0.,
                154.,
                60.,
                tr("应用规则", "App rules"),
                15.,
                INK,
                true,
                false,
            ))
            .child(navigate(
                button(
                    202.,
                    15.,
                    114.,
                    format!("{}  {}", tr("管理规则", "Manage"), smart.rules.len()),
                    false,
                ),
                SettingsPage::Rules,
                cx,
            ))
            .child(bar(18., 60., 298., 1., GRID));
        let app = self
            .stats
            .data
            .activity
            .as_ref()
            .filter(|a| smart.enabled && !a.app.is_empty())
            .map(|a| a.app.as_str());
        if let Some(app) = app {
            let selected = smart.rules.get(&app.to_lowercase()).copied();
            rules = rules
                .child(row_text(
                    18.,
                    80.,
                    298.,
                    24.,
                    tr("前台应用", "Active app"),
                    12.5,
                    FAINT,
                    false,
                    false,
                ))
                .child(row_text(18., 108., 298., 28., app, 15., INK, true, false))
                .child(set_rule(
                    button(
                        18.,
                        161.,
                        298.,
                        tr("自动识别", "Auto-detect"),
                        selected.is_none(),
                    ),
                    app,
                    None,
                    cx,
                ));
            for (i, scene) in SCENES.into_iter().enumerate() {
                let x = 18. + (i % 3) as f32 * 102.;
                let y = 201. + (i / 3) as f32 * 40.;
                rules = rules.child(set_rule(
                    button(x, y, 94., scene.label(), selected == Some(scene)),
                    app,
                    Some(scene),
                    cx,
                ));
            }
            rules = rules.child(row_text(
                18.,
                302.,
                298.,
                24.,
                tr(
                    "指定场景后，该应用在前台时优先使用此布局",
                    "The selected scene applies while this app is active.",
                ),
                12.5,
                FAINT,
                false,
                false,
            ));
        } else {
            let hint = if smart.enabled {
                tr("暂未识别到前台应用", "No active app detected")
            } else {
                tr(
                    "开启智能模式后可指定应用场景",
                    "Turn on smart mode to assign scenes",
                )
            };
            rules = rules
                .child(glyph(151., 170., 32., Icon::Processes, FAINT))
                .child(row_center(14., 215., 306., 38., hint, 14., INK));
        }
        root.child(layouts).child(mode).child(rules)
    }
}

pub(super) fn rules(d: &Desk, cx: &mut Context<Widget>) -> Div {
    let panel = card(16., 54., 778., 470.)
        .child(row_text(
            18.,
            0.,
            240.,
            60.,
            tr("应用规则", "App rules"),
            16.,
            INK,
            true,
            false,
        ))
        .child(navigate(
            button(630., 15., 130., tr("返回智能模式", "Smart mode"), false),
            SettingsPage::Smart,
            cx,
        ));
    if d.smart.rules.is_empty() {
        return panel
            .child(row_center(
                0.,
                182.,
                778.,
                40.,
                tr("尚未指定应用场景", "No app rules yet"),
                16.,
                INK,
            ))
            .child(row_center(
                0.,
                228.,
                778.,
                30.,
                tr(
                    "在智能模式中为前台应用选择场景，即可添加规则",
                    "To add a rule, select a scene for the active app in smart mode.",
                ),
                13.,
                FAINT,
            ));
    }
    let mut list = box_at(0., 60., 778., 398.)
        .id("app-rules")
        .overflow_y_scroll();
    for (i, (app, &scene)) in d.smart.rules.iter().enumerate() {
        let (icon, color) = identity(scene);
        let row = box_at(0., i as f32 * 56., 778., 56.)
            .child(bar(18., 0., 742., 1., GRID))
            .child(row_text(18., 0., 430., 56., app, 14., INK, true, false))
            .child(glyph(474., 18., 20., icon, color))
            .child(row_text(
                505.,
                0.,
                110.,
                56.,
                scene.label(),
                14.,
                color,
                true,
                false,
            ))
            .child(set_rule(
                button(630., 13., 130., tr("恢复自动识别", "Reset to auto"), false),
                app,
                None,
                cx,
            ));
        list = list.child(row);
    }
    panel.child(list)
}

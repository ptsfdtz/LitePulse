use super::*;

pub(super) fn fan_panel(test: bool, cx: &mut Context<Widget>) -> Div {
    use fans::Role;
    let channels = probe::fan_channels();
    let assignments = fans::assignments();
    let count = channels.len();
    // Keep the back button and manual reset available even if a device disappears.
    let back = box_at(18., 12., 106., 30.)
        .rounded(unit(9.))
        .bg(rgb(CONTROL))
        .hover(|s| s.bg(rgb(HOVER)))
        .cursor_pointer()
        .child(glyph(10., 7., 16., Icon::Back, BLUE))
        .child(row_center(
            29.,
            0.,
            70.,
            30.,
            tr("返回设置", "Settings"),
            13.,
            INK,
        ))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, _| this.switch_settings(SettingsPage::General)),
        );
    let mut panel = card(16., 54., 778., 470.)
        .child(back)
        .child(bar(142., 18., 1., 18., GRID))
        .child(row_text(
            160.,
            0.,
            88.,
            54.,
            tr("传感器配置", "Sensors"),
            15.,
            INK,
            true,
            false,
        ))
        .child(count_badge(250., 16., count))
        .child(bar(18., 53., 742., 1., GRID));
    panel = if assignments.automatic() {
        panel.child(row_text(
            612.,
            0.,
            148.,
            54.,
            tr("自动识别", "Auto-detect"),
            12.5,
            SKY,
            true,
            true,
        ))
    } else {
        panel.child(
            button(657., 12., 103., tr("恢复自动", "Reset to auto"), false).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    fans::choose(None, this.desk.borrow().test);
                    cx.notify();
                }),
            ),
        )
    };
    if count == 0 {
        return panel.child(row_center(
            18.,
            54.,
            742.,
            400.,
            tr("等待传感器读数", "Waiting for sensor readings"),
            13.,
            FAINT,
        ));
    }
    const VISIBLE: usize = 7;
    let hint = if count > VISIBLE {
        tr(
            "滚动查看更多通道，再次点击可取消",
            "Scroll for more · Click again to clear",
        )
    } else {
        tr(
            "仅更改显示用途，再次点击可取消",
            "Display only · Click again to clear",
        )
    };
    panel = panel
        .child(row_text(
            300., 0., 308., 54., hint, 12.5, FAINT, false, false,
        ))
        .child(row_text(
            18.,
            54.,
            161.,
            37.,
            tr("传感器通道", "Sensor channel"),
            12.5,
            FAINT,
            true,
            false,
        ))
        .child(row_text(
            190.,
            54.,
            220.,
            37.,
            tr("控制器", "Controller"),
            12.5,
            FAINT,
            true,
            false,
        ))
        .child(row_text(
            420.,
            54.,
            94.,
            37.,
            tr("实时读数", "Reading"),
            12.5,
            FAINT,
            true,
            true,
        ))
        .child(row_center(
            536.,
            54.,
            224.,
            37.,
            tr("显示用途", "Display as"),
            12.5,
            FAINT,
        ));
    // Keep the immutable snapshot for this frame. A newly attached device
    // must not redirect a click to a different channel at the same index.
    let widget = cx.entity_id();
    let step = 52.;
    let list = gpui::uniform_list("fan-channels", count, move |range, _, _| {
        range
            .map(|index| {
                let channel = &channels[index];
                let id = channel.fan_id.as_deref().unwrap_or_default();
                let current = assignments.role(id);
                let device = channel.device.trim_start_matches(probe::builtin_prefix());
                let mut row = div()
                    .relative()
                    .w_full()
                    .h(unit(step))
                    .child(bar(18., 0., 742., 1., GRID))
                    .child(
                        row_text(18., 5., 161., 22., &channel.label, 13., INK, true, false)
                            .text_ellipsis(),
                    )
                    .child(
                        row_text(190., 5., 220., 22., device, 12., FAINT, false, false)
                            .text_ellipsis(),
                    )
                    // Two controllers may publish identical names and values.
                    .child(
                        row_text(
                            18.,
                            26.,
                            392.,
                            20.,
                            channel_path(id),
                            11.5,
                            FAINT,
                            false,
                            false,
                        )
                        .text_ellipsis(),
                    )
                    .child(row_text(
                        420.,
                        0.,
                        94.,
                        step,
                        &channel.value,
                        13.,
                        INK,
                        true,
                        true,
                    ));
                for &role in fans::roles(id) {
                    let (x, width, label, color) = match role {
                        Role::Cpu => (536., 70., tr("CPU 风扇", "CPU fan"), SKY),
                        Role::Gpu => (613., 70., tr("GPU 风扇", "GPU fan"), VIOLET),
                        Role::Case => (690., 70., tr("机箱风扇", "Case fan"), BLUE),
                        Role::Board => (594., 108., tr("主板温度", "Board temp"), MINT),
                    };
                    let active = current == Some(role);
                    let id = id.to_owned();
                    let control = row_center(
                        x,
                        (step - 30.) / 2.,
                        width,
                        30.,
                        label,
                        12.5,
                        if active { color } else { INK },
                    )
                    .rounded(unit(8.))
                    .cursor_pointer()
                    .bg(rgb(if active {
                        blend(CARD, color, 0.16)
                    } else {
                        CONTROL
                    }))
                    .hover(move |style| style.bg(rgb(blend(CARD, color, 0.24))))
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        fans::choose(Some((&id, role)), test);
                        cx.notify(widget);
                    });
                    row = row.child(control);
                }
                row
            })
            .collect()
    });
    panel.child(
        box_at(0., 91., 778., step * VISIBLE as f32)
            .overflow_hidden()
            .child(list.size_full().line_height(unit(16.))),
    )
}

fn channel_path(id: &str) -> String {
    // Keep the provider at the front and the channel number at the end.
    let limit = if id.is_ascii() { 48 } else { 30 };
    if id.chars().count() <= limit {
        return id.to_owned();
    }
    let head = id.char_indices().nth(12).unwrap().0;
    let tail = id.char_indices().rev().nth(limit - 14).unwrap().0;
    format!("{}…{}", &id[..head], &id[tail..])
}

#[test]
fn reopening_settings_keeps_the_tab_but_leaves_fan_details() {
    use SettingsPage::*;
    assert_eq!(Fans.tab(), General);
    assert_eq!(General.tab(), General);
    assert_eq!(Layout.tab(), Layout);
}

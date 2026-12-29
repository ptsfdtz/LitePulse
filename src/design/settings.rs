use super::*;
use gpui::{Pixels, Point, ScrollHandle};
mod scenes;

const LIST_HEIGHT: f32 = 384.;

fn row_step(count: usize) -> f32 {
    (LIST_HEIGHT / count as f32).floor().clamp(48., 64.)
}

fn scroll_limit(count: usize) -> f32 {
    (count as f32 * row_step(count) - LIST_HEIGHT).max(0.)
}

#[derive(Default)]
pub(crate) struct ModuleList {
    pub(crate) scroll: ScrollHandle,
    drag: Option<ModuleDrag>,
    motion: Option<RowMotion>,
    animating: bool,
}

struct ModuleDrag {
    from: usize,
    start: Point<Pixels>,
    position: Point<Pixels>,
    grab_y: Pixels,
    started: bool,
}

impl ModuleDrag {
    fn track(&mut self, position: Point<Pixels>) {
        self.position = position;
        self.started |= (position - self.start).magnitude() >= 4.;
    }

    fn active_in(&self, bounds: Bounds<Pixels>) -> bool {
        self.started && bounds.contains(&self.position)
    }

    fn scroll_delta(&self, bounds: Bounds<Pixels>, dt: u64) -> Pixels {
        if !self.active_in(bounds) {
            return px(0.);
        }
        // Accelerate towards the edge within the outer 5% of the viewport.
        let edge = bounds.size.height * 0.05;
        let up = (bounds.top() + edge - self.position.y).max(px(0.));
        let down = (self.position.y - bounds.bottom() + edge).max(px(0.));
        (up - down) * (dt as f32 / 60.)
    }
}

// Keep positions in row units and index by metric, not by list index.
// The same animation survives the remove/insert on mouse-up.
struct RowMotion {
    lifted: Option<Metric>,
    position: [f32; METRICS.len()],
    speed: [f32; METRICS.len()],
    height: f32,
    height_speed: f32,
    omega: f32,
}

impl RowMotion {
    fn new(layout: &Layout) -> Self {
        let mut position = [0.; METRICS.len()];
        for (i, item) in layout.items.iter().enumerate() {
            position[item.metric as usize] = i as f32;
        }
        Self {
            lifted: None,
            position,
            speed: [0.; METRICS.len()],
            height: row_step(layout.items.len()),
            height_speed: 0.,
            omega: 52.,
        }
    }

    fn retarget(&mut self, old: &Layout, new: &Layout, scroll_top: f32) -> f32 {
        self.lifted = None;
        let step = row_step(new.items.len());
        let ratio = row_step(old.items.len()) / step;
        // Compensate for scrolling in row units so the first frame keeps
        // the previous screen positions, even when appending from the top.
        let end = scroll_limit(new.items.len());
        let next_top = if new.items.len() > old.items.len() {
            end
        } else {
            scroll_top.min(end)
        };
        let shift = (next_top - scroll_top) / step;
        // Give a long scroll more time without slowing single-row edits.
        self.omega = 52. / shift.abs().clamp(1., 6.).sqrt();
        let mut bottom = 0.;
        for (i, item) in new.items.iter().enumerate() {
            let id = item.metric as usize;
            if old.has(item.metric) {
                self.position[id] = self.position[id] * ratio + shift;
                self.speed[id] *= ratio;
            } else {
                // Slide in below the last visible row, even during a rapid re-add.
                self.position[id] = (i as f32 + shift + 0.16).max(bottom);
                self.speed[id] = 0.;
            }
            bottom = self.position[id] + self.height / step;
        }
        next_top
    }

    fn update(&mut self, layout: &Layout, preview: Option<(usize, f32)>, dt: f32) -> bool {
        let mut moving = spring(
            &mut self.height,
            &mut self.height_speed,
            row_step(layout.items.len()),
            self.omega,
            dt,
        );
        for (i, item) in layout.items.iter().enumerate() {
            let id = item.metric as usize;
            let mut target = i as f32;
            if let Some((from, y)) = preview {
                let to = y.round() as usize;
                if i == from {
                    moving |= self.lifted != Some(item.metric) || self.position[id] != y;
                    self.lifted = Some(item.metric);
                    self.position[id] = y;
                    self.speed[id] = 0.;
                    continue;
                } else if from < i && i <= to {
                    target -= 1.;
                } else if to <= i && i < from {
                    target += 1.;
                }
            }
            moving |= spring(
                &mut self.position[id],
                &mut self.speed[id],
                target,
                self.omega,
                dt,
            );
        }
        moving
    }
}

impl ModuleList {
    pub(crate) fn layout_changed(&mut self, old: &Layout, new: &Layout) {
        self.drag = None;
        let viewport = self.scroll.bounds().size.height;
        let mut offset = self.scroll.offset();
        let top = if viewport > px(0.) {
            (-offset.y / viewport * LIST_HEIGHT).clamp(0., scroll_limit(old.items.len()))
        } else {
            0.
        };
        let next_top = self
            .motion
            .get_or_insert_with(|| RowMotion::new(old))
            .retarget(old, new, top);
        // Set the offset exactly once. A deferred scroll_to_item would compare
        // the new child bounds with the previous frame's viewport.
        if next_top != top {
            offset.y = -viewport * (next_top / LIST_HEIGHT);
            self.scroll.set_offset(offset);
        }
    }

    pub(crate) fn cancel_drag(&mut self) {
        self.drag = None;
        self.motion = None;
        self.animating = false;
    }

    fn offset(&self) -> Pixels {
        // Wheel input may arrive before GPUI clamps the offset in prepaint.
        self.scroll
            .offset()
            .y
            .clamp(-self.scroll.max_offset().height, px(0.))
    }

    // Use measured logical pixels to account for panel zoom and fractional DPI.
    fn position(&self, drag: &ModuleDrag, count: usize) -> Option<f32> {
        let bounds = self.scroll.bounds();
        if !drag.active_in(bounds) || drag.from >= count {
            return None;
        }
        let step = self.scroll.bounds_for_item(drag.from)?.size.height;
        if step <= px(0.) {
            return None;
        }
        let top = (drag.position.y - bounds.top() - drag.grab_y)
            .clamp(px(0.), (bounds.size.height - step).max(px(0.)));
        Some(((top - self.offset()) / step).clamp(0., (count - 1) as f32))
    }

    pub(crate) fn update(&mut self, layout: &Layout, dt: u64) -> bool {
        let mut changed = false;
        let preview = self.drag.as_ref().and_then(|drag| {
            let delta = drag.scroll_delta(self.scroll.bounds(), dt);
            let mut offset = self.scroll.offset();
            let next = (offset.y + delta).clamp(-self.scroll.max_offset().height, px(0.));
            if next != offset.y {
                offset.y = next;
                self.scroll.set_offset(offset);
                changed = true;
            }
            self.position(drag, layout.items.len())
                .map(|y| (drag.from, y))
        });
        if preview.is_some() && self.motion.is_none() {
            self.motion = Some(RowMotion::new(layout));
            changed = true;
        }
        if let Some(motion) = &mut self.motion {
            let dt = if self.animating { dt } else { dt.min(12) };
            changed |= motion.update(layout, preview, dt as f32 / 1000.);
            if !changed && preview.is_none() {
                self.motion = None;
                self.animating = false;
                return true;
            }
        }
        self.animating = changed;
        changed
    }
}

fn count_badge(x: f32, y: f32, count: usize) -> Div {
    box_at(x, y, 28., 22.)
        .rounded(unit(7.))
        .bg(rgb(HOVER))
        .child(row_center(0., 0., 28., 22., count.to_string(), 13., INK))
}

fn edit(control: Div, change: Edit, cx: &mut Context<Widget>) -> Div {
    control.cursor_pointer().on_mouse_down(
        MouseButton::Left,
        cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.edit = Some(change);
            send(30);
        }),
    )
}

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
    fn switch_settings(&mut self, page: SettingsPage) {
        let page = if page == SettingsPage::Layout && self.desk.borrow().smart.enabled {
            SettingsPage::Scene(self.desk.borrow().smart.active)
        } else {
            page
        };
        if self.settings_page == page {
            return;
        }
        if self.settings_page.tab() == page.tab() {
            self.motion.enter_page(page != page.tab());
        }
        self.settings_page = page;
        request_frame();
    }

    pub(super) fn options(&self, mut root: Div, d: &Desk, cx: &mut Context<Self>) -> Div {
        let tab = self.motion.v[SETTINGS_TAB];
        root = root
            .child(
                box_at(299., 11., 211., 30.)
                    .rounded(unit(9.))
                    .bg(rgb(CONTROL)),
            )
            .child(
                box_at(299. + 108. * tab, 11., 103., 30.)
                    .rounded(unit(9.))
                    .bg(rgb(SELECTED)),
            );
        for (i, title) in [tr("排版", "Layout"), tr("设置", "Settings")]
            .into_iter()
            .enumerate()
        {
            let page = if i == 1 {
                SettingsPage::General
            } else {
                SettingsPage::Layout
            };
            let weight = if i == 1 { tab } else { 1. - tab };
            root = root.child(
                row_center(
                    299. + i as f32 * 108.,
                    11.,
                    103.,
                    30.,
                    title,
                    13.,
                    blend(INK, SKY, weight),
                )
                .rounded(unit(9.))
                .cursor_pointer()
                .hover(|s| s.bg(rgba(0xffffff0a)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, _| {
                        this.switch_settings(page);
                    }),
                ),
            );
        }
        root = root
            .child(
                button(610., 11., 96., tr("查看概览", "Overview"), false)
                    .on_mouse_down(MouseButton::Left, |_, _, _| send(OPEN_DETAILS)),
            )
            .child(
                button(716., 11., 78., tr("完成", "Done"), true)
                    .on_mouse_down(MouseButton::Left, |_, _, _| send(25)),
            );
        let body = self.page_body();
        match self.settings_page {
            SettingsPage::Layout | SettingsPage::Scene(_) => {}
            SettingsPage::General => return root.child(self.appearance_panel(body, d, cx)),
            SettingsPage::Smart => return root.child(self.smart_panel(body, d, cx)),
            SettingsPage::Rules => return root.child(body.child(scenes::rules(d, cx))),
            #[cfg(all(windows, target_arch = "x86_64"))]
            SettingsPage::Fans => return root.child(body.child(fan_panel(d.test, cx))),
        }
        // During the closing animation the strip can already be returning to
        // the detected scene. Keep the editor showing the profile it edited.
        let layout = match self.settings_page {
            SettingsPage::Scene(scene) => &d.smart.layouts[scene as usize],
            _ => d.current_layout(),
        };
        let count = layout.items.len();
        root = root.on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, _| {
            let list = &mut this.module_list;
            let Some(drag) = &mut list.drag else { return };
            if event.dragging() {
                drag.track(event.position);
                if !drag.started {
                    return;
                }
            } else {
                list.drag = None;
            }
            // Coalesce pointer events into the next display frame.
            if !list.animating {
                request_frame();
            }
        }));
        let mut chosen = self.chosen_modules(layout, cx);
        if let SettingsPage::Scene(scene) = self.settings_page {
            for (i, title) in [tr("连续胶囊", "Joined"), tr("独立胶囊", "Separate")]
                .into_iter()
                .enumerate()
            {
                let selected = layout.split == (i == 1);
                let control = button(128. + i as f32 * 78., 10., 73., title, selected);
                chosen = chosen.child(if selected {
                    control
                } else {
                    edit(control, Edit::Split, cx)
                });
            }
            chosen = chosen.child(
                button(
                    293.,
                    10.,
                    168.,
                    format!(
                        "{}{}",
                        scene.label(),
                        tr("布局  ·  切换场景", "  ·  Switch scene")
                    ),
                    true,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.switch_settings(SettingsPage::Smart)),
                ),
            );
        }

        let mut library = card(503., 54., 291., 470.).child(row_text(
            15.,
            0.,
            115.,
            50.,
            tr("可选指标", "Add metrics"),
            15.,
            INK,
            true,
            false,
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
                    CONTROL
                }))
                .hover(move |style| style.bg(rgb(blend(CARD, c, 0.21))))
                .child(row_text(
                    11.,
                    0.,
                    88.,
                    height,
                    metric.title(&self.stats),
                    13.5,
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
        root.child(body.child(chosen).child(library))
    }

    fn chosen_modules(&self, layout: &Layout, cx: &mut Context<Self>) -> Div {
        let count = layout.items.len();
        let step = row_step(count);
        let mut chosen = card(16., 54., 477., 470.)
            .child(row_text(
                16.,
                0.,
                68.,
                50.,
                tr("已选模块", "Modules"),
                15.,
                INK,
                true,
                false,
            ))
            .child(count_badge(86., 14., count))
            .child(row_text(
                28.,
                43.,
                110.,
                28.,
                tr("指标与当前值", "Metric and value"),
                12.5,
                FAINT,
                false,
                false,
            ))
            .child(
                row_text(
                    142.,
                    43.,
                    204.,
                    28.,
                    tr("显示样式", "Display style"),
                    12.5,
                    FAINT,
                    false,
                    false,
                )
                .justify_center(),
            )
            .child(
                row_text(
                    354.,
                    43.,
                    70.,
                    28.,
                    tr("拖动排序", "Reorder"),
                    12.5,
                    FAINT,
                    false,
                    false,
                )
                .justify_center(),
            )
            .child(
                row_text(
                    418.,
                    43.,
                    52.,
                    28.,
                    tr("移除", "Remove"),
                    12.5,
                    FAINT,
                    false,
                    false,
                )
                .justify_center(),
            );

        let list = &self.module_list;
        let mut rows = box_at(0., 71., 477., LIST_HEIGHT)
            .id("chosen-modules")
            .line_height(unit(16.))
            .overflow_y_scroll()
            .track_scroll(&list.scroll)
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseUpEvent, _, _| {
                    let list = &mut this.module_list;
                    let Some(drag) = &mut list.drag else { return };
                    drag.track(event.position);
                    if !drag.started {
                        list.drag = None;
                        return;
                    }
                    // A quick release can precede the next display frame.
                    list.update(this.desk.borrow().current_layout(), 0);
                    let drag = list.drag.take().unwrap();
                    if let Some(y) = list.position(&drag, count)
                        && drag.from != y.round() as usize
                    {
                        this.edit = Some(Edit::Move(drag.from, y.round() as usize));
                        send(30);
                    } else {
                        request_frame();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    if this.module_list.drag.take().is_some() {
                        request_frame();
                    }
                }),
            );

        // Only the fixed slots participate in GPUI's scrolling and hit geometry.
        // Paint the lifted row last, clipped to the same viewport.
        let mut overlay = None;
        let height = list.motion.as_ref().map_or(step, |m| m.height);
        let mid = height / 2.;
        for (i, item) in layout.items.iter().enumerate() {
            let color = accent(item.metric);
            let lifted = list
                .motion
                .as_ref()
                .is_some_and(|m| m.lifted == Some(item.metric));
            let y = list
                .motion
                .as_ref()
                .map_or(i as f32, |m| m.position[item.metric as usize]);
            let mut slot = box_at(0., i as f32 * step, 477., step);
            let mut row = box_at(0., (y - i as f32) * step, 477., height);
            if lifted {
                let top =
                    list.offset() + list.scroll.bounds().size.height * (y * step / LIST_HEIGHT);
                row = row.top(top).child(
                    box_at(9., 1., 454., height - 1.)
                        .rounded(unit(9.))
                        .bg(rgb(blend(CARD, color, 0.16))),
                );
            } else {
                row = row.child(bar(16., 0., 445., 1., GRID));
            }
            if count > 1 {
                row = row.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let list = &mut this.module_list;
                        let Some(bounds) = list.scroll.bounds_for_item(i) else {
                            return;
                        };
                        let painted_top = bounds.top() + bounds.size.height * (y - i as f32);
                        list.drag = Some(ModuleDrag {
                            from: i,
                            start: event.position,
                            position: event.position,
                            grab_y: event.position.y - painted_top - list.offset(),
                            started: false,
                        });
                    }),
                );
            }
            row = row
                .child(bar(16., mid - 14., 3., 28., color))
                .child(row_text(
                    28.,
                    mid - 20.,
                    110.,
                    21.,
                    item.metric.title(&self.stats),
                    14.,
                    INK,
                    true,
                    false,
                ))
                .child(row_text(
                    28.,
                    mid,
                    110.,
                    20.,
                    item.metric.label(&self.stats),
                    13.,
                    color,
                    false,
                    false,
                ));
            for (k, style) in STYLES.into_iter().enumerate() {
                let label = [
                    tr("数字", "Value"),
                    tr("圆环", "Ring"),
                    tr("分段", "Bars"),
                    tr("曲线", "Trend"),
                ][k];
                let selected = item.style == style;
                let choice = box_at(142. + k as f32 * 52., mid - 15., 48., 30.)
                    .rounded(unit(8.))
                    .bg(rgb(if selected {
                        blend(CARD, color, 0.16)
                    } else {
                        CONTROL
                    }))
                    .hover(move |s| s.bg(rgb(blend(CARD, color, 0.24))))
                    .child(row_center(
                        0.,
                        0.,
                        48.,
                        30.,
                        label,
                        13.,
                        if selected { color } else { FAINT },
                    ));
                row = row.child(if selected {
                    // Consume the click so it neither starts a drag nor saves a no-op edit.
                    choice
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                } else {
                    edit(choice, Edit::Style(i, style), cx)
                });
            }
            row = if count > 1 {
                let grip = if lifted { color } else { FAINT };
                row.child(glyph(379., mid - 10., 20., Icon::Grip, grip))
                    .child(edit(
                        key(431., mid - 13., Icon::Remove, RED),
                        Edit::Toggle(item.metric),
                        cx,
                    ))
            } else {
                row.child(glyph(379., mid - 10., 20., Icon::Grip, DISABLED))
                    .child(glyph(436., mid - 8., 16., Icon::Remove, DISABLED))
            };
            if lifted {
                overlay = Some(
                    box_at(0., 71., 477., LIST_HEIGHT)
                        .overflow_hidden()
                        .child(row),
                );
            } else {
                slot = slot.child(row);
            }
            rows = rows.child(slot);
        }
        chosen = chosen.child(rows).children(overlay);
        if count as f32 * step > LIST_HEIGHT {
            let scroll = list.scroll.clone();
            chosen = chosen.child(
                box_at(467., 71., 3., LIST_HEIGHT).child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            let height = bounds.size.height;
                            let ratio = height / (height + scroll.max_offset().height);
                            let thumb = Bounds::new(
                                bounds.origin - point(px(0.), scroll.offset().y * ratio),
                                size(bounds.size.width, height * ratio),
                            );
                            window.paint_quad(gpui::fill(thumb, rgb(SCROLL)).corner_radii(px(2.)));
                        },
                    )
                    .size_full(),
                ),
            );
        }
        chosen
    }

    fn appearance_panel(&self, root: Div, d: &Desk, cx: &mut Context<Self>) -> Div {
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
            (
                TOGGLE_HOVER,
                tr("悬停展开详情", "Show details on hover"),
                v[HOVER_OPEN],
                INK,
            ),
            #[cfg(windows)]
            (
                TOGGLE_LOCK,
                tr("鼠标穿透", "Click-through"),
                v[CLICK_THROUGH],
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
                .cursor_pointer()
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
                ))
                .on_mouse_down(MouseButton::Left, move |_, _, _| send(cmd));
            actions = actions.child(toggle);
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

#[cfg(all(windows, target_arch = "x86_64"))]
fn fan_panel(test: bool, cx: &mut Context<Widget>) -> Div {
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

#[cfg(all(windows, target_arch = "x86_64"))]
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

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn reopening_settings_keeps_the_tab_but_leaves_fan_details() {
    use SettingsPage::*;
    assert_eq!(Fans.tab(), General);
    assert_eq!(General.tab(), General);
    assert_eq!(Layout.tab(), Layout);
}

#[test]
fn window_actions_build_without_duplicate_hover() {
    let _ = window_actions(&updates::Updates::default());
}

#[test]
fn module_drag_only_scrolls_near_the_inside_edges() {
    let bounds = Bounds::new(point(px(80.), px(100.)), size(px(477.), px(LIST_HEIGHT)));
    let mut drag = ModuleDrag {
        from: 0,
        start: point(px(120.), px(104.)),
        position: point(px(120.), px(106.)),
        grab_y: px(4.),
        started: false,
    };
    assert!(!drag.active_in(bounds));
    assert_eq!(drag.scroll_delta(bounds, 40), px(0.));
    drag.track(point(px(120.), px(110.)));
    assert!(drag.scroll_delta(bounds, 40) > px(0.));
    drag.track(drag.start);
    assert!(drag.active_in(bounds));
    drag.position.y = px(200.);
    assert_eq!(drag.scroll_delta(bounds, 40), px(0.));
    drag.position.y = px(480.);
    assert!(drag.scroll_delta(bounds, 40) < px(0.));
    drag.position.x = px(600.);
    assert!(!drag.active_in(bounds));
    assert_eq!(drag.scroll_delta(bounds, 40), px(0.));
}

#[test]
fn dragged_row_tracks_pointer_and_neighbors_settle_after_insertion() {
    let mut layout = Layout::from_flags(true, true, Style::Number);
    let mut rows = RowMotion::new(&layout);
    assert!(rows.update(&layout, Some((0, 2.75)), 0.012));
    assert_eq!(rows.position[Cpu as usize], 2.75);
    assert!((0.0..1.0).contains(&rows.position[Ram as usize]));
    assert_eq!(rows.position[Up as usize], 4.);

    layout.edit(Edit::Move(0, 3));
    rows.update(&layout, None, 0.012);
    assert!((2.75..3.0).contains(&rows.position[Cpu as usize]));
    for _ in 0..20 {
        rows.update(&layout, None, 0.012);
    }
    assert!(!rows.update(&layout, None, 0.012));
    for (i, item) in layout.items.iter().enumerate() {
        assert_eq!(rows.position[item.metric as usize], i as f32);
    }
}

#[test]
fn reversing_then_canceling_a_drag_restores_the_original_slots() {
    let layout = Layout::from_flags(true, true, Style::Number);
    let mut rows = RowMotion::new(&layout);
    rows.update(&layout, Some((2, 0.2)), 0.016);
    assert!(rows.position[Ram as usize] > 1.);
    rows.update(&layout, Some((2, 3.8)), 0.016);
    assert_eq!(rows.position[Gpu as usize], 3.8);
    assert!(rows.position[Down as usize] < 3.);
    for _ in 0..16 {
        rows.update(&layout, None, 0.016);
    }
    assert!(!rows.update(&layout, None, 0.016));
    assert_eq!(rows.position, RowMotion::new(&layout).position);
}

#[test]
fn adding_then_removing_mid_motion_keeps_row_geometry_and_velocity() {
    let mut six = Layout::from_flags(true, true, Style::Number);
    six.edit(Edit::Toggle(CpuTemp));
    let mut seven = six.clone();
    seven.edit(Edit::Toggle(GpuTemp));
    let mut list = ModuleList::default();
    list.layout_changed(&six, &seven);
    let rows = list.motion.as_ref().unwrap();
    let id = CpuTemp as usize;
    assert_eq!(rows.lifted, None);
    assert_eq!(rows.height, 64.);
    assert!((rows.position[id] * 54. - 320.).abs() < 0.001);
    assert!(rows.position[GpuTemp as usize] >= rows.position[id] + rows.height / 54.);

    assert!(list.update(&seven, 12));
    let rows = list.motion.as_ref().unwrap();
    let (top, speed) = (rows.position[id] * 54., rows.speed[id] * 54.);
    assert!(top < 320. && speed < 0.);
    list.layout_changed(&seven, &six);
    let rows = list.motion.as_ref().unwrap();
    assert!((rows.position[id] * 64. - top).abs() < 0.001);
    assert!((rows.speed[id] * 64. - speed).abs() < 0.001);
    for _ in 0..25 {
        list.update(&six, 16);
    }
    assert!(list.motion.is_none());
    assert!(!list.update(&six, 16));
}

#[test]
fn scrolling_to_an_append_and_clamping_after_removal_preserve_visible_rows() {
    let mut nine = Layout::from_flags(true, true, Style::Number);
    for metric in [CpuTemp, GpuTemp, CpuMhz, GpuMhz] {
        nine.edit(Edit::Toggle(metric));
    }
    let mut ten = nine.clone();
    ten.edit(Edit::Toggle(CpuPower));
    let mut rows = RowMotion::new(&nine);
    assert_eq!(rows.retarget(&nine, &ten, 24.), 96.);
    let id = GpuMhz as usize;
    assert_eq!(rows.position[id] * 48. - 96., 8. * 48. - 24.);
    assert!(rows.update(&ten, None, 0.012));
    assert!((8.0..9.5).contains(&rows.position[id]));

    let mut rows = RowMotion::new(&ten);
    assert_eq!(rows.retarget(&ten, &nine, 96.), 48.);
    assert_eq!(rows.position[id] * 48. - 48., 8. * 48. - 96.);
    assert!(rows.update(&nine, None, 0.012));
    assert!((7.0..8.0).contains(&rows.position[id]));
}

#[test]
fn appending_from_the_top_does_not_jump_over_rows_on_the_first_frame() {
    let mut all = Layout::from_flags(false, false, Style::Number);
    for metric in METRICS {
        if !all.has(metric) {
            all.edit(Edit::Toggle(metric));
        }
    }
    let mut previous = all.clone();
    previous.items.pop();
    let mut rows = RowMotion::new(&previous);
    let end = rows.retarget(&previous, &all, 0.);
    let step = row_step(all.items.len());
    let first = Cpu as usize;
    rows.update(&all, None, 0.);
    assert_eq!(rows.position[first] * step - end, 0.);
    rows.update(&all, None, 0.016);
    assert!((0. ..step).contains(&(end - rows.position[first] * step)));
    for _ in 0..50 {
        rows.update(&all, None, 0.016);
    }
    assert_eq!(rows.position, RowMotion::new(&all).position);
}

#[test]
fn removal_only_moves_following_rows_and_readd_uses_the_new_slot() {
    let old = Layout::from_flags(true, true, Style::Number);
    let mut layout = old.clone();
    layout.edit(Edit::Toggle(Ram));
    let mut list = ModuleList::default();
    list.layout_changed(&old, &layout);
    assert!(list.update(&layout, 12));
    let rows = list.motion.as_ref().unwrap();
    assert_eq!(rows.position[Cpu as usize], 0.);
    assert!((1.0..2.0).contains(&rows.position[Gpu as usize]));
    let mut added = layout.clone();
    added.edit(Edit::Toggle(Ram));
    list.layout_changed(&layout, &added);
    let rows = list.motion.as_ref().unwrap();
    assert!(rows.position[Ram as usize] >= rows.position[Up as usize] + 1.);
}

#[test]
fn tab_motion_can_reverse_and_stops_requesting_frames() {
    let d = Desk::new(true);
    let mut motion = Motion::new(&d);
    assert!(!motion.update(&d, false, false, 0.016));
    assert!(motion.update(&d, false, true, 0.04));
    let first = motion.v[SETTINGS_TAB];
    assert!(first > 0. && first < 0.2);
    motion.update(&d, false, true, 0.016);
    assert!(motion.v[SETTINGS_TAB] > first);
    motion.enter_page(false);
    for _ in 0..18 {
        motion.update(&d, false, false, 0.016);
        assert!((0.0..=1.0).contains(&motion.v[SETTINGS_TAB]));
    }
    assert_eq!(motion.v[SETTINGS_TAB], 0.);
    assert_eq!(motion.v[PAGE], 0.);
    assert!(!motion.update(&d, false, false, 0.016));
}

use super::*;
use gpui::{Pixels, Point, ScrollHandle};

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

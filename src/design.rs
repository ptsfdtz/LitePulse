use super::*;
use gpui::{Context, Div, FontWeight, MouseButton, PathBuilder, Window, canvas, div, rgb, rgba};
const INK: u32 = 0xf2f6ff;
const FAINT: u32 = 0x9caabd;
const MINT: u32 = 0x62ebc2;
const BLUE: u32 = 0x8dbbff;
const GOLD: u32 = 0xffc080;
const GRID: u32 = 0x2c3544;
const COLORS: [u32; 3] = [MINT, BLUE, GOLD];
const NAMES: [&str; 3] = ["CPU", "RAM", "GPU"];
fn box_at(x: f32, y: f32, w: f32, h: f32) -> Div {
    div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h))
}
fn text(
    x: f32,
    y: f32,
    w: f32,
    t: impl Into<String>,
    s: f32,
    c: u32,
    bold: bool,
    right: bool,
) -> Div {
    let mut el = box_at(x, y, w, 21.)
        .flex()
        .items_center()
        .overflow_hidden()
        .font_family("Segoe UI")
        .text_size(px(s))
        .line_height(px(20.))
        .text_color(rgb(c))
        .whitespace_nowrap();
    if bold {
        el = el.font_weight(FontWeight::SEMIBOLD)
    }
    if right {
        el = el.justify_end()
    }
    el.child(t.into())
}
fn bar(x: f32, y: f32, w: f32, h: f32, c: u32) -> Div {
    box_at(x, y, w, h).rounded(px(h * 0.5)).bg(rgb(c))
}
fn fine(x: f32, y: f32, w: f32, t: impl Into<String>, s: f32, c: u32, r: bool) -> Div {
    let t = t.into();
    let mut group = box_at(x, y, w, 21.);
    for (a, b) in [(-0.9, 0.), (0.9, 0.), (0., -0.9), (0., 1.1)] {
        group = group.child(text(a, b, w, t.clone(), s, 0x0a111d, true, r).opacity(0.82))
    }
    group.child(text(0., 0., w, t, s, c, true, r))
}
fn graph(h: [f32; 32], c: u32, progress: f32, inter: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |rect, _, win, _| {
            let w = f32::from(rect.size.width);
            let height = f32::from(rect.size.height);
            let mut line = PathBuilder::stroke(px(1.7));
            let mut fill = PathBuilder::fill();
            let level = h.iter().fold(12f32, |a, b| a.max(*b)).min(100.);
            for i in 0..32 {
                let v = if i == 0 {
                    h[0]
                } else {
                    h[i - 1] + (h[i] - h[i - 1]) * inter
                };
                let p = rect.origin
                    + point(
                        px(i as f32 * w / 31.),
                        px(height - 2. - (height - 5.) * (v / level).min(1.) * progress),
                    );
                if i == 0 {
                    line.move_to(p);
                    fill.move_to(p)
                } else {
                    line.line_to(p);
                    fill.line_to(p)
                }
            }
            fill.line_to(rect.origin + point(px(w), px(height)));
            fill.line_to(rect.origin + point(px(0.), px(height)));
            fill.close();
            if let Ok(path) = fill.build() {
                win.paint_path(path, rgba((c << 8) | 25));
            }
            if let Ok(path) = line.build() {
                win.paint_path(path, rgb(c));
            }
        },
    )
    .size_full()
}
fn gauge(n: f32, c: u32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |r, _, w, _| {
            let track = rgba((c << 8) | 90);
            for (v, cl, sz) in [
                (1., rgba(0x0b1421dd), 4.),
                (1., track, 2.3),
                ((n / 100.).clamp(0., 1.), rgb(c), 2.7),
            ] {
                if v == 0. {
                    continue;
                }
                let mut path = PathBuilder::stroke(px(sz));
                let segments = (32. * v).ceil().max(1.) as usize;
                for i in 0..=segments {
                    let theta = std::f32::consts::TAU * (i as f32 / segments as f32 * v - 0.25);
                    let pos =
                        r.origin + point(px(8. + 6. * theta.cos()), px(8. + 6. * theta.sin()));
                    if i == 0 {
                        path.move_to(pos)
                    } else {
                        path.line_to(pos)
                    }
                }
                if let Ok(p) = path.build() {
                    w.paint_path(p, cl)
                }
            }
        },
    )
    .size_full()
}
// Consistent anchors at every percentage. Numbers grow to the right.
fn divider(x: f32, mid: f32, height: f32) -> Div {
    bar(x, mid - height * 0.5, 1., height, 0x90a0b6).opacity(0.38)
}
fn strip_value(x: f32, mid: f32, n: f32, small: bool) -> Div {
    let digits = if n.round() >= 100. {
        if small { 11.5 } else { 12. }
    } else if small {
        12.5
    } else {
        13.5
    };
    fine(x, mid - 11., 34., percent(n), digits, INK, false)
}
fn blend(a: u32, b: u32, t: f32) -> u32 {
    let mut out = 0;
    for shift in [0, 8, 16] {
        let x = ((a >> shift) & 255) as f32;
        let y = ((b >> shift) & 255) as f32;
        out |= ((x + (y - x) * t).round() as u32) << shift;
    }
    out
}
impl Widget {
    fn strip(&self, d: &Desk, x: f32, y: f32) -> Div {
        let width = d.sw() as f32;
        let height = d.sh() as f32;
        let mid = height * 0.5;
        let count = if d.gpu { 3 } else { 2 };
        let tiny = d.mini && d.tiny;
        let stride = if tiny {
            64.
        } else if d.mini {
            85.
        } else {
            119.
        };
        let appear = self.motion.v[ENTER];
        let mut root =
            box_at(x, y, width, height).opacity((0.38 + appear * 0.62) * self.motion.v[OPACITY]);
        let back = self.motion.v[BACK];
        if back > 0.001 {
            root = root.child(
                box_at(0., 0., width, height)
                    .rounded(px(height * 0.45))
                    .bg(rgba(0x101724f7))
                    .border_1()
                    .border_color(rgba(0xffffff30))
                    .opacity(back),
            )
        }
        let anim = self.interpolation();
        for i in 0..count {
            let left = i as f32 * stride;
            let color = COLORS[i];
            let n = self.stats.val[i];
            let mut unit = box_at(left, 2. * (1. - appear), stride, height);
            if i > 0 {
                unit = unit.child(divider(
                    0.,
                    mid,
                    if tiny {
                        10.
                    } else if d.mini {
                        12.
                    } else {
                        18.
                    },
                ));
            }
            if !tiny {
                let value = if self.previous[i] >= 0. && n >= 0. {
                    self.previous[i] + (n - self.previous[i]) * anim
                } else {
                    n
                };
                unit = unit.child(box_at(5., mid - 8., 16., 16.).child(gauge(value, color)));
            }
            let tx = if tiny { 5. } else { 24. };
            let vx = if tiny { 32. } else { 52. };
            unit = unit
                .child(fine(tx, mid - 11., 26., NAMES[i], 11., color, false))
                .child(strip_value(vx, mid, n, tiny));
            if !d.mini {
                unit = unit.child(box_at(86., mid - 10., 27., 20.).child(graph(
                    self.stats.hist[i],
                    color,
                    appear,
                    anim,
                )));
            }
            root = root.child(unit);
        }
        if !d.mini && d.net {
            let edge = width - 108.;
            root = root.child(divider(edge, mid, 23.));
            for i in 0..2 {
                let ty = mid - 19. + i as f32 * 16.;
                root = root
                    .child(fine(
                        edge + 12.,
                        ty,
                        15.,
                        if i == 0 { "↓" } else { "↑" },
                        13.,
                        COLORS[i],
                        false,
                    ))
                    .child(fine(
                        edge + 28.,
                        ty,
                        74.,
                        rate(self.stats.data.net[i]),
                        11.5,
                        INK,
                        false,
                    ));
            }
        }
        root
    }
    fn interpolation(&self) -> f32 {
        let t = (clock().saturating_sub(self.sample) as f32 / 204.).min(1.);
        if !self.animate_sample {
            1.
        } else {
            t * t * (3. - 2. * t)
        }
    }

    fn details(&self, d: &Desk, position: (f32, f32), cx: &mut Context<Self>) -> Div {
        let s = &self.stats;
        let p = self.progress;
        let shift = if d.top { -1. } else { 1. } * (1. - p) * 14.;
        let interp = self.interpolation();
        let mut a = box_at(position.0, position.1 + shift, W as f32, H as f32)
            .overflow_hidden()
            .rounded(px(21.))
            .opacity(p)
            .bg(rgba(0x111822fb))
            .border_1()
            .border_color(rgba(0xbad6ff38));
        let minutes = clock() / 60000;
        for (i, h) in [8., 16., 11., 19.].iter().enumerate() {
            a = a.child(bar(19. + i as f32 * 5., 25. - *h / 2., 3., *h, MINT));
        }
        a = a
            .child(text(
                48.,
                14.,
                180.,
                if s.model.is_empty() {
                    "LitePulse"
                } else {
                    &s.model
                },
                16.,
                INK,
                true,
                false,
            ))
            .child(text(
                208.,
                14.,
                173.,
                format!(
                    "运行 {} 天 {:02} 时 {:02} 分",
                    minutes / 1440,
                    minutes / 60 % 24,
                    minutes % 60
                ),
                12.,
                FAINT,
                false,
                true,
            ))
            .child(bar(18., 48., 364., 1., GRID));
        let secondary = [
            s.cores.clone(),
            format!("{:.1} / {:.1} GB", s.data.gb, s.data.total),
            String::from("最忙引擎"),
        ];
        let names = [
            s.cpu.clone(),
            format!("{:.0} GB  {}", s.data.total.round(), s.ram),
            s.data.gpu.clone(),
        ];
        for i in 0..3 {
            let y = 58. + i as f32 * 51.;
            let c = COLORS[i];
            let local = ((p - 0.055 * i as f32) * 1.15).clamp(0., 1.);
            let n = s.val[i];
            let shown = if n < 0. || self.previous[i] < 0. {
                n
            } else {
                self.previous[i] + (n - self.previous[i]) * interp
            };
            a = a.child(
                box_at(18., y + 6. * (1. - local), 364., 44.)
                    .opacity(local)
                    .child(text(0., 8., 39., NAMES[i], 12., c, true, false))
                    .child(text(43., 0., 169., &names[i], 13., INK, true, false))
                    .child(text(
                        43.,
                        18.,
                        172.,
                        &secondary[i],
                        11.5,
                        FAINT,
                        false,
                        false,
                    ))
                    .child(box_at(218., 4., 80., 31.).child(graph(s.hist[i], c, local, interp)))
                    .child(text(302., 8., 62., percent(shown), 19., c, true, true)),
            );
        }
        a = a.child(bar(18., 216., 364., 1., GRID));
        for (i, drive) in s.data.drives.iter().take(2).enumerate() {
            let name = &drive.mount;
            let all = drive.total as f32 / 1073741824.;
            let free = drive.total.saturating_sub(drive.used) as f32 / 1073741824.;
            let x = 18. + i as f32 * 192.;
            a = a
                .child(text(x, 225., 28., name, 13., INK, true, false))
                .child(text(
                    x + 23.,
                    225.,
                    148.,
                    format!("剩余 {free:.0} / {all:.0} GB"),
                    11.5,
                    FAINT,
                    false,
                    true,
                ))
                .child(bar(x, 250., 171., 4., GRID))
                .child(bar(
                    x,
                    250.,
                    171. * (1. - free / all).clamp(0., 1.) * p,
                    4.,
                    if free / all < 0.1 { GOLD } else { BLUE },
                ));
        }
        a = a
            .child(text(18., 264., 36., "前台", 11.5, FAINT, false, false))
            .child(text(
                54.,
                264.,
                123.,
                &self.tasks.front,
                12.5,
                INK,
                true,
                false,
            ))
            .child(text(
                179.,
                264.,
                97.,
                format!("↓ {}", rate(s.data.net[0])),
                12.,
                MINT,
                true,
                true,
            ))
            .child(text(
                282.,
                264.,
                100.,
                format!("↑ {}", rate(s.data.net[1])),
                12.,
                BLUE,
                true,
                true,
            ))
            .child(bar(18., 294., 364., 1., GRID))
            .child(text(
                18.,
                303.,
                140.,
                format!("进程   {}", self.tasks.rows.len()),
                12.,
                FAINT,
                true,
                false,
            ))
            .child(text(148., 303., 56., "PID", 12., FAINT, false, true));
        // Keep hit targets wide and animate only the text and sort arrow.
        let slot = self.motion.v[SORT].clamp(0., 1.);
        for i in 0..2 {
            let mem = i == 1;
            let weight = if mem { slot } else { 1. - slot };
            let label = if mem { "内存" } else { "CPU" };
            let c = blend(FAINT, if mem { BLUE } else { MINT }, weight);
            let tab = box_at(218. + i as f32 * 86., 300., 78., 26.);
            a = a.child(
                tab.cursor_pointer()
                    .child(text(0., 2., 68. - 14. * weight, label, 12., c, true, true))
                    .child(text(55., 2., 13., "↓", 13., c, true, true).opacity(weight))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            let mut d = this.desk.borrow_mut();
                            d.mem = mem;
                            d.save();
                            this.tasks.order(mem);
                            dirty();
                            cx.notify();
                        }),
                    ),
            );
        }
        for (i, row) in self.tasks.rows.iter().take(5).enumerate() {
            let y = 333. + 26. * i as f32;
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
            let light = if row.name == self.tasks.front {
                MINT
            } else {
                INK
            };
            a = a
                .child(text(18., y, 131., &row.name, 12.5, light, true, false))
                .child(text(
                    148.,
                    y,
                    56.,
                    row.pid.to_string(),
                    12.,
                    FAINT,
                    false,
                    true,
                ))
                .child(text(
                    214.,
                    y,
                    72.,
                    cpu,
                    12.5,
                    blend(MINT, INK, slot),
                    true,
                    true,
                ))
                .child(text(
                    294.,
                    y,
                    82.,
                    ram,
                    12.5,
                    blend(INK, BLUE, slot),
                    true,
                    true,
                ));
        }
        a
    }
}
impl Render for Widget {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = self.desk.borrow();
        let mut root = div().relative().size_full().overflow_hidden().bg(rgba(0));
        let (x, y) = if self.extended {
            (d.strip.0.min(d.pane.0), d.strip.1.min(d.pane.1))
        } else {
            (d.strip.0, d.strip.1)
        };
        let pos = |a: i32, b: i32| ((a - x) as f32 / d.scale, (b - y) as f32 / d.scale);
        let strip = pos(d.strip.0, d.strip.1);
        if self.extended {
            let pp = pos(d.pane.0, d.pane.1);
            root = root.child(if self.settings {
                self.options(&d, pp)
            } else {
                self.details(&d, pp, cx)
            })
        }
        root.child(self.strip(&d, strip.0, strip.1))
    }
}

impl Widget {
    fn options(&self, d: &Desk, pos: (f32, f32)) -> Div {
        let p = self.progress;
        let motion = &self.motion.v;
        let mut a = box_at(
            pos.0,
            pos.1 + (1. - p) * if d.top { -14. } else { 14. },
            W as f32,
            H as f32,
        )
        .rounded(px(21.))
        .opacity(p)
        .bg(rgba(0x111822fc))
        .border_1()
        .border_color(rgba(0xbad6ff38))
        .child(text(20., 16., 184., "悬浮窗设置", 16., INK, true, false))
        .child(
            box_at(306., 12., 74., 30.)
                .cursor_pointer()
                .rounded(px(11.))
                .bg(rgb(0x213d3c))
                .child(text(0., 4., 74., "完成", 13., MINT, true, false).justify_center())
                .on_mouse_down(MouseButton::Left, |_, _, _| send(25)),
        )
        .child(
            box_at(20., 56., 360., 40.)
                .rounded(px(14.))
                .bg(rgb(0x1c2634)),
        )
        .child(
            box_at(24. + motion[MODE] * 117., 60., 118., 32.)
                .rounded(px(11.))
                .bg(rgb(0x284941)),
        );
        for (i, title) in ["超小", "精简", "完整"].into_iter().enumerate() {
            let active = (1. - (motion[MODE] - i as f32).abs()).clamp(0., 1.);
            a = a.child(
                box_at(24. + i as f32 * 117., 60., 118., 32.)
                    .cursor_pointer()
                    .child(
                        text(
                            0.,
                            5.,
                            118.,
                            title,
                            13.,
                            blend(FAINT, MINT, active),
                            true,
                            false,
                        )
                        .justify_center(),
                    )
                    .on_mouse_down(MouseButton::Left, move |_, _, _| send(10 + i as i32)),
            );
        }
        for (j, (id, label, tip)) in [
            (5, "深色底板", ""),
            (6, "显示 GPU", ""),
            (7, "显示网速", "完整模式"),
            (8, "悬停展开详情", ""),
            (3, "鼠标穿透", "点击托盘图标解锁"),
        ]
        .into_iter()
        .enumerate()
        {
            let on = motion[j];
            let row = box_at(20., 106. + j as f32 * 40., 360., 40.)
                .cursor_pointer()
                .child(text(0., 9., 158., label, 13.5, INK, false, false))
                .child(text(158., 9., 152., tip, 11.5, FAINT, false, true))
                .child(bar(324., 10., 36., 20., blend(0x435065, MINT, on)))
                .child(bar(
                    327. + 16. * on,
                    13.,
                    14.,
                    14.,
                    blend(INK, 0x12362f, on),
                ))
                .on_mouse_down(MouseButton::Left, move |_, _, _| send(id));
            a = a.child(row);
        }
        a = a
            .child(bar(20., 314., 360., 1., GRID))
            .child(text(
                20.,
                324.,
                200.,
                "内容不透明度",
                12.5,
                FAINT,
                false,
                false,
            ))
            .child(
                box_at(20., 353., 360., 38.)
                    .rounded(px(13.))
                    .bg(rgb(0x1c2634)),
            )
            .child(
                box_at(24. + 70. * motion[ALPHA_TAB], 357., 72., 30.)
                    .rounded(px(10.))
                    .bg(rgb(0x284941)),
            );
        for (i, n) in [50, 65, 82, 90, 100].into_iter().enumerate() {
            let k = (1. - (motion[ALPHA_TAB] - i as f32).abs()).clamp(0., 1.);
            a = a.child(
                box_at(24. + i as f32 * 70., 357., 72., 30.)
                    .cursor_pointer()
                    .child(
                        text(
                            0.,
                            4.,
                            72.,
                            format!("{n}%"),
                            13.,
                            blend(FAINT, MINT, k),
                            true,
                            false,
                        )
                        .justify_center(),
                    )
                    .on_mouse_down(MouseButton::Left, move |_, _, _| send(n + 100)),
            );
        }
        a = a.child(bar(20., 407., 360., 1., GRID));
        for (i, (id, txt)) in [(2, "顶部居中"), (1, "隐藏小条"), (99, "退出 LitePulse")]
            .into_iter()
            .enumerate()
        {
            a = a.child(
                box_at(20. + i as f32 * 123., 421., 114., 33.)
                    .rounded(px(11.))
                    .cursor_pointer()
                    .bg(rgb(if id == 99 { 0x30252d } else { 0x212c3c }))
                    .child(
                        text(
                            0.,
                            5.,
                            114.,
                            txt,
                            13.,
                            if id == 99 { 0xffaa9e } else { INK },
                            true,
                            false,
                        )
                        .justify_center(),
                    )
                    .on_mouse_down(MouseButton::Left, move |_, _, _| send(id)),
            );
        }
        a
    }
}

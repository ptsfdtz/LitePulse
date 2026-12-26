mod dashboard;
mod icons;
mod palette;
mod settings;
mod strip;

use super::*;
use gpui::{
    Context, Div, FontWeight, MouseButton, PathBuilder, Rems, Rgba, Window, canvas, div, rems, rgb,
    rgba,
};
use icons::{Icon, icon};
use modules::Metric::*;
use palette::*;
pub(super) use settings::ModuleList;
pub(crate) const UI_FONT: &str = if cfg!(windows) {
    "Segoe UI"
} else {
    ".SystemUIFont"
};
fn unit(n: f32) -> Rems {
    rems(n / 16.)
}
fn box_at(x: f32, y: f32, w: f32, h: f32) -> Div {
    div()
        .absolute()
        .left(unit(x))
        .top(unit(y))
        .w(unit(w))
        .h(unit(h))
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
    row_text(x, y, w, 22., t, s, c, bold, right)
}

// Use the control's full height as the line box. Text and icons can then
// share a center without font- or DPI-specific top offsets.
fn row_text(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    t: impl Into<String>,
    s: f32,
    c: u32,
    bold: bool,
    right: bool,
) -> Div {
    let mut el = line_box(x, y, w, h, s, c);
    if bold {
        el = el.font_weight(FontWeight::SEMIBOLD)
    }
    if right {
        el = el.justify_end()
    }
    el.child(t.into())
}

fn line_box(x: f32, y: f32, w: f32, h: f32, s: f32, c: u32) -> Div {
    let mut el = box_at(x, y, w, h)
        .flex()
        .items_center()
        .overflow_hidden()
        .font_family(UI_FONT)
        .text_size(unit(s))
        .line_height(unit(h))
        .text_color(rgb(c))
        .whitespace_nowrap();
    el.text_style()
        .get_or_insert_with(Default::default)
        .optical_center = Some(true);
    el
}
fn bar(x: f32, y: f32, w: f32, h: f32, c: u32) -> Div {
    box_at(x, y, w, h).rounded(unit(h * 0.5)).bg(rgb(c))
}
fn graph(h: [f32; 32], c: u32, progress: f32, inter: f32) -> impl IntoElement {
    plot(h, c, progress, inter, rgba(0))
}

fn plot(h: [f32; 32], c: u32, progress: f32, inter: f32, outline: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |rect, _, win, _| {
            let w = f32::from(rect.size.width);
            let height = f32::from(rect.size.height);
            let zoom = f32::from(win.rem_size()) / 16.;
            let mut line = PathBuilder::stroke(px(1.7 * zoom));
            let mut edge = (outline.a > 0.).then(|| PathBuilder::stroke(px(3.7 * zoom)));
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
                        px(height
                            - 2. * zoom
                            - (height - 5. * zoom) * (v / level).min(1.) * progress),
                    );
                for path in [&mut line, &mut fill].into_iter().chain(edge.iter_mut()) {
                    if i == 0 {
                        path.move_to(p);
                    } else {
                        path.line_to(p);
                    }
                }
            }
            fill.line_to(rect.origin + point(px(w), px(height)));
            fill.line_to(rect.origin + point(px(0.), px(height)));
            fill.close();
            if let Ok(path) = fill.build() {
                win.paint_path(path, rgba((c << 8) | 25));
            }
            if let Some(edge) = edge
                && let Ok(path) = edge.build()
            {
                win.paint_path(path, outline);
            }
            if let Ok(path) = line.build() {
                win.paint_path(path, rgb(c));
            }
        },
    )
    .size_full()
}

// The small strip uses a full ring. Large dials have an opening for the label.
fn gauge(n: f32, c: u32, strip: Option<StripColors>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |rect, _, window, _| {
            let width = f32::from(rect.size.width);
            let half = width * 0.5;
            let dial = strip.is_none();
            let stroke = width * if dial { 0.078 } else { 0.155 };
            let radius = half - stroke * 0.64;
            let center = rect.origin + point(px(half), px(half));
            let (start, span) = if dial {
                (135_f32, 270_f32)
            } else {
                (-90., 360.)
            };
            let at = |t: f32| {
                let theta = (start + span * t).to_radians();
                center + point(px(radius * theta.cos()), px(radius * theta.sin()))
            };
            let track = strip.map_or_else(|| blend(GRID, c, 0.12), |s| s.track);
            let outline = strip.map_or(rgba(0), |s| s.outline);
            for (fraction, color, thickness) in [
                (1., outline, stroke * 1.65),
                (1., rgb(track), stroke),
                ((n / 100.).clamp(0., 1.), rgb(c), stroke),
            ] {
                if fraction <= 0. || color.a <= 0. {
                    continue;
                }
                let count = (fraction * if dial { 82. } else { 32. }).ceil() as usize;
                let mut path = PathBuilder::stroke(px(thickness));
                path.move_to(at(0.));
                for i in 1..=count {
                    path.line_to(at(fraction * i as f32 / count as f32));
                }
                if let Ok(p) = path.build() {
                    window.paint_path(p, color);
                }
                if dial {
                    for t in [0., fraction] {
                        let r = px(stroke * 0.5);
                        let bounds = Bounds::new(at(t) - point(r, r), size(px(stroke), px(stroke)));
                        window.paint_quad(gpui::fill(bounds, color).corner_radii(r));
                    }
                }
            }
        },
    )
    .size_full()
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
fn capacity(used: Option<u64>, total: Option<u64>) -> String {
    const MB: u64 = 1 << 20;
    let Some(used) = used else {
        return "—".into();
    };
    let total = total.filter(|n| *n > 0);
    let (unit, size, digits) = match total.unwrap_or(used) {
        n if n < 1024 * MB => ("MB", MB, 0),
        n if n >= 1024 * 1024 * MB => ("TB", 1024 * 1024 * MB, 2),
        n => ("GB", 1024 * MB, if n < 64 * 1024 * MB { 2 } else { 0 }),
    };
    let number = |bytes: u64| format!("{:.*}", digits, bytes as f64 / size as f64);
    match total {
        Some(all) => format!("{} / {} {unit}", number(used), number(all)),
        None => format!("{} {unit}", number(used)),
    }
}

fn glyph(x: f32, y: f32, s: f32, kind: Icon, c: u32) -> Div {
    box_at(x, y, s, s).child(icon(kind, c))
}

fn row_center(x: f32, y: f32, w: f32, h: f32, title: impl Into<String>, s: f32, color: u32) -> Div {
    row_text(x, y, w, h, title, s, color, true, false).justify_center()
}

fn card(x: f32, y: f32, w: f32, h: f32) -> Div {
    box_at(x, y, w, h)
        .rounded(unit(15.))
        .bg(rgb(CARD))
        .overflow_hidden()
}

fn key(x: f32, y: f32, kind: Icon, c: u32) -> Div {
    box_at(x, y, 26., 26.)
        .rounded(unit(8.))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(HOVER)))
        .child(glyph(5., 5., 16., kind, c))
}

fn button(x: f32, y: f32, w: f32, title: impl Into<String>, active: bool) -> Div {
    let colors = if active {
        (SELECTED, SELECTED_HOVER, SKY)
    } else {
        (CONTROL, HOVER, INK)
    };
    colored_button(x, y, w, title, colors)
}

fn colored_button(
    x: f32,
    y: f32,
    w: f32,
    title: impl Into<String>,
    (background, hover, foreground): (u32, u32, u32),
) -> Div {
    box_at(x, y, w, 30.)
        .rounded(unit(9.))
        .cursor_pointer()
        .bg(rgb(background))
        .hover(move |style| style.bg(rgb(hover)))
        .child(row_center(0., 0., w, 30., title, 12.5, foreground))
}

fn brand() -> Div {
    let mut a = box_at(19., 12., 130., 28.);
    for (i, h) in [8., 16., 11., 20.].into_iter().enumerate() {
        a = a.child(bar(i as f32 * 5., 14. - h * 0.5, 3., h, SKY));
    }
    a.child(row_text(
        27.,
        0.,
        95.,
        28.,
        "LitePulse",
        16.,
        INK,
        true,
        false,
    ))
}

fn fine(x: f32, w: f32, h: f32, t: impl Into<String>, s: f32, c: u32) -> Div {
    let t = t.into();
    let mut group = box_at(x, 0., w, h);
    for (a, b) in [(-1., 0.), (1., 0.), (0., -1.), (0., 1.)] {
        group = group.child(row_text(a, b, w, h, t.clone(), s, 0x0a111d, true, false).opacity(0.82))
    }
    group.child(row_text(0., 0., w, h, t, s, c, true, false))
}

impl Widget {
    // Only move the page contents. Header controls stay under the cursor
    // even when a second click reverses a transition.
    fn page_body(&self) -> Div {
        let mut offset = self.motion.v[PAGE];
        if self.settings {
            offset += f32::from(self.appearance) - self.motion.v[SETTINGS_TAB];
        }
        // Keep cards and text at their normal brightness throughout navigation.
        box_at(12. * offset.clamp(-1., 1.), 0., W as f32, H as f32)
    }

    fn interpolation(&self) -> f32 {
        let t = (clock().saturating_sub(self.sample) as f32 / 204.).min(1.);
        if !self.animate_sample {
            1.
        } else {
            t * t * (3. - 2. * t)
        }
    }

    fn panel(&self, d: &Desk, pos: (f32, f32), cx: &mut Context<Self>) -> Div {
        let shift = if d.top { -1. } else { 1. } * (1. - self.progress) * 11.;
        let root = box_at(pos.0, pos.1 + shift, W as f32, H as f32)
            .occlude()
            .rounded(unit(23.))
            .overflow_hidden()
            .opacity(self.progress)
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgba(PANEL_EDGE))
            .child(brand());
        if self.settings {
            self.options(root, d, cx)
        } else {
            self.dashboard(root, d, cx)
        }
    }
}

impl Render for Widget {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = self.desk.borrow();
        window.set_rem_size(px(16. * d.zoom));
        let (x, y) = if self.extended {
            (d.strip.0.min(d.pane.0), d.strip.1.min(d.pane.1))
        } else {
            (d.strip.0, d.strip.1)
        };
        let pos = |a: i32, b: i32| ((a - x) as f32 / d.scale, (b - y) as f32 / d.scale);
        let strip = pos(d.strip.0, d.strip.1);
        let strip = self.strip(&d, strip.0, strip.1);
        #[cfg(unix)]
        let strip = strip_interactions(strip);
        let mut root = div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgba(0))
            .child(strip);
        #[cfg(unix)]
        {
            root = root.on_mouse_down(MouseButton::Right, |_, _, _| send(22));
        }
        if self.extended {
            root = root.child(self.panel(&d, pos(d.pane.0, d.pane.1), cx));
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_and_rate_units_cover_idle_and_missing_counters() {
        const GB: u64 = 1 << 30;
        assert_eq!(capacity(Some(GB / 2), Some(8 * GB)), "0.50 / 8.00 GB");
        assert_eq!(capacity(Some(120 * GB), Some(512 * GB)), "120 / 512 GB");
        assert_eq!(capacity(Some(512 * GB), Some(2048 * GB)), "0.50 / 2.00 TB");
        assert_eq!(capacity(Some(128 << 20), None), "128 MB");
        assert_eq!(capacity(None, Some(8 * GB)), "—");
        assert_eq!(frequency(3289.7), "3.29 GHz");
        assert_eq!(rate(None), "—");
        assert_eq!(rate(Some(0.)), "0 KB/s");
        assert_eq!(rate(Some(256.)), "256 B/s");
        assert_eq!(rate(Some(1572864.)), "1.5 MB/s");
        assert_eq!(rate(Some(GB as f64)), "1.0 GB/s");
    }
}

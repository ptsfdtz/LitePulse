use super::*;
use gpui::{FontFeatures, Pixels, ShapedLine, SharedString, TextStyleRefinement};
use std::sync::LazyLock;

const READING_SIZE: f32 = 14.;
static TABULAR_DIGITS: LazyLock<FontFeatures> =
    LazyLock::new(|| FontFeatures(vec![("tnum".into(), 1)].into()));

fn strip_backdrop(
    bounds: Bounds<gpui::Pixels>,
    row_height: f32,
    zoom: f32,
    light: bool,
) -> gpui::PaintQuad {
    // Use the single-row height for wrapped layouts too. GPUI's Windows
    // shader smooths these corners into the straight edges of the strip.
    let radius = px(row_height * zoom)
        .min(bounds.size.width)
        .min(bounds.size.height)
        * 0.5;
    gpui::fill(bounds, rgb(if light { PAPER } else { SLATE }))
        .corner_radii(radius)
        .border_widths(px(zoom))
        .border_color(rgba(if light { 0x20334e59 } else { 0xc5d5ef54 }))
}

// Measure one fixed example per format in the strip font. This keeps
// the cell's spare space on the outside of the label and reading.
fn reading_template(metric: Metric) -> &'static str {
    match metric {
        Cpu | Gpu | Ram | VramPercent => "100%",
        RamGb | Vram => "9999.9 GB",
        CpuTemp | GpuTemp | SystemTemp => "100 °C",
        CpuMhz => "99.99 GHz",
        GpuMhz => "99999 MHz",
        CpuPower | GpuPower => "9999.9 W",
        CpuFan | GpuFan | SystemFan => "99999 RPM",
        Read | Write | Down | Up => "1023.9 MB/s",
        Fps => "9999",
        Frame => "9999.9 ms",
    }
}

// Only the start of the right-aligned reading depends on the sample.
fn text_origins(
    width: Pixels,
    label: Pixels,
    reserved: Pixels,
    reading: Pixels,
    gap: Pixels,
) -> (Pixels, Pixels) {
    let left = (width - label - gap - reserved).max(px(0.)) / 2.;
    (left, (width - left - reading).max(left + label + gap / 2.))
}

fn strip_text(
    (x, w): (f32, f32),
    h: f32,
    metric: Metric,
    label: &'static str,
    label_size: f32,
    value: SharedString,
    colors: StripColors,
) -> Div {
    let size = metric.strip_label_size(label_size);
    let ink = canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let mut style = window.text_style();
            style.font_features = TABULAR_DIGITS.clone();
            let rem = window.rem_size();
            let height = bounds.size.height;
            let shape = |text: SharedString, size: f32, color: u32| {
                let mut run = style.to_run(text.len());
                run.color = rgb(color).into();
                window
                    .text_system()
                    .shape_line(text, unit(size).to_pixels(rem), &[run], None)
            };
            let label = shape(label.into(), size, colors.label);
            let reading = shape(value, READING_SIZE, colors.value);
            let gap = unit(LABEL_VALUE_GAP as f32).to_pixels(rem);
            let template = reading_template(metric);
            let run = style.to_run(template.len());
            let reserved = window
                .text_system()
                .layout_line(template, reading.font_size, &[run], None)
                .width;
            let (lx, vx) =
                text_origins(bounds.size.width, label.width, reserved, reading.width, gap);
            let dpi = window.scale_factor();
            let mut paint = |line: &ShapedLine, origin, window: &mut Window| {
                if colors.outline.a > 0. {
                    let width = px((f32::from(rem) / 16. * 1.18).max(1. / dpi));
                    let _ = line.paint_outline(
                        origin,
                        height,
                        width,
                        colors.outline.into(),
                        window,
                        cx,
                    );
                }
                let _ = line.paint(origin, height, window, cx);
            };
            paint(&label, bounds.origin + point(lx, px(0.)), window);
            let mut origin = bounds.origin + point(vx, px(0.));
            // The baseline must not follow a slash's descender or change
            // between "— ms" and "1.0 ms". Center a bare dash optically.
            if reading.text.as_ref() != "—"
                && let Some(run) = reading.runs.first()
            {
                let cap = window
                    .text_system()
                    .cap_height(run.font_id, reading.font_size);
                let baseline = origin.y + (height + cap) / 2.;
                // Match GPUI's guard against flooring one pixel low at fractional DPI.
                let baseline = px(((f32::from(baseline) * dpi).round() + 0.001) / dpi);
                origin.y = baseline - (height + reading.ascent - reading.descent) / 2.;
                let style = TextStyleRefinement {
                    optical_center: Some(false),
                    ..Default::default()
                };
                window.with_text_style(Some(style), |window| paint(&reading, origin, window));
            } else {
                paint(&reading, origin, window);
            }
        },
    );
    line_box(x, 0., w, h, size, colors.label)
        .font_weight(FontWeight::SEMIBOLD)
        .child(ink.size_full())
}

fn stack(value: f32, colors: StripColors, side: f32) -> Div {
    let mut result = box_at(0., 0., side, side);
    let thickness = side * 0.125;
    for i in 0..5 {
        let active = value > i as f32 * 20.;
        let y = (side - thickness) * (4 - i) as f32 / 4.;
        if colors.outline.a > 0. {
            let r = side * 0.045;
            result = result.child(
                box_at(-r, y - r, side + 2. * r, thickness + 2. * r)
                    .rounded(unit(thickness * 0.5 + r))
                    .bg(colors.outline),
            );
        }
        result = result.child(bar(
            0.,
            y,
            side,
            thickness,
            if active { colors.label } else { colors.track },
        ));
    }
    result
}

impl Widget {
    pub(super) fn strip(
        &self,
        d: &Desk,
        (x, y): (f32, f32),
        _appearance: gpui::WindowAppearance,
    ) -> Div {
        let geo = d.geometry();
        let h = geo.row_height as f32;
        let layout = d.current_layout();
        let frame = d.strip_frame(layout, &geo);
        let x = x + (frame.origin.0 - d.strip.0 as f32) / d.scale;
        let y = y + (frame.origin.1 - d.strip.1 as f32) / d.scale;
        let (width, height) = frame.outer_size();
        let mut row = box_at(x, y, width, height).overflow_hidden();
        let opacity = self.motion.v[OPACITY].clamp(0.5, 1.);
        let cover = self.motion.v[BACK].clamp(0., 1.) * opacity;
        let light_plate = d.ink == InkMode::Dark;
        let interp = self.interpolation();
        // Paint the fill and outline in one pass so both follow exactly the
        // same antialiased contour, including at fractional display scales.
        if cover > 0.001 {
            let zoom = d.zoom;
            let capsule_height = h + 2. * frame.inset.1;
            row = row.child(
                box_at(0., 0., width, height).opacity(cover).child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            window.paint_quad(strip_backdrop(
                                bounds,
                                capsule_height,
                                zoom,
                                light_plate,
                            ));
                        },
                    )
                    .size_full(),
                ),
            );
        }
        let mut content = box_at(frame.inset.0, frame.inset.1, frame.size.0, frame.size.1)
            .overflow_hidden()
            .opacity(content_opacity(opacity));
        for (m, slot) in frame.cells() {
            let w = slot.width;
            let visible = w * slot.reveal;
            if visible < 1. || slot.opacity <= 0.001 {
                continue;
            }
            let left = slot.left + d.row_offset(&frame, slot.top);
            #[cfg(windows)]
            let bright = d.contrast.dark[m as usize];
            #[cfg(unix)]
            let bright = matches!(
                _appearance,
                gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
            );
            let dark_ink = light_plate || (d.ink == InkMode::Auto && cover < 0.35 && bright);
            let colors = StripColors::new(m, dark_ink, cover);
            let mut cell = box_at(left, slot.top as f32, w, h);
            if !slot.split && slot.left > 0.5 {
                cell = cell.child(bar(0., h * 0.28, 1., h * 0.44, colors.value).opacity(0.32));
            }
            // Missing data may hide a chart, but must not move its label.
            let chart_w = slot.trailing;
            let pad = frame.pad;
            let cy = h / 2.;
            let side = INDICATOR_SIZE as f32;
            if slot.leading > 2. {
                let side = side * slot.leading / (INDICATOR_SIZE + INDICATOR_GAP) as f32;
                let level = if m.value(&self.stats).is_some() {
                    let series = self.history.normalized(m, &self.stats);
                    series[30] + (series[31] - series[30]) * interp
                } else {
                    0.
                };
                let graphic = box_at(pad, cy - side / 2., side, side);
                cell = cell.child(if slot.indicator == Style::Bars {
                    graphic.child(stack(level, colors, side))
                } else {
                    graphic.child(gauge(level, colors.label, Some(colors)))
                });
            }
            // Keep the clip just outside the text to allow for its outline.
            let inset = (pad - 2.).max(0.);
            cell = cell.child(strip_text(
                (
                    slot.leading + inset,
                    w - slot.leading - chart_w - inset * 2.,
                ),
                h,
                m,
                m.short_title(&self.stats),
                frame.label_size,
                m.label(&self.stats).into(),
                colors,
            ));
            if chart_w > 5. && m.value(&self.stats).is_some() {
                let series = self.history.normalized(m, &self.stats);
                cell =
                    cell.child(
                        box_at(w - pad - chart_w + 2., cy - side / 2., chart_w - 4., side)
                            .child(plot(series, colors.label, 1., interp, colors.outline)),
                    );
            }
            if slot.reveal < 1. || slot.lift != 0. {
                let start = if slot.clip_left { visible - w } else { 0. };
                cell = box_at(left, slot.top as f32, visible, h)
                    .overflow_hidden()
                    .opacity(slot.opacity)
                    .child(cell.left(unit(start)).top(unit(slot.lift)));
            }
            content = content.child(cell);
        }
        row.child(content)
    }
}

#[test]
fn changing_readings_keep_the_label_and_right_edge_fixed_and_centered() {
    for scale in [0.75, 1., 1.25, 1.5] {
        let width = px(106. * scale);
        let gap = px(LABEL_VALUE_GAP as f32 * scale);
        for label in [9.25, 15., 31.5].map(|n| px(n * scale)) {
            let reserved = px(70. * scale);
            let expected = (width - label - gap - reserved) / 2.;
            for reading in [12., 27.25, 53., 69.75].map(|n| px(n * scale)) {
                let (left, value_x) = text_origins(width, label, reserved, reading, gap);
                assert_eq!(left, expected);
                assert_eq!(value_x + reading, width - expected);
                assert!(value_x - (left + label) >= gap);
            }
        }
    }
    let origins = |n| text_origins(px(106.), px(15.), px(81.), px(n), px(4.));
    assert_eq!(origins(90.).0, origins(12.).0);
    assert!(origins(90.).1 >= origins(90.).0 + px(17.));
}

#[test]
fn backdrop_curves_scale_with_the_row_and_ignore_extra_rows() {
    for zoom in [0.75, 1., 1.25] {
        for height in [36., 76., 116.] {
            let bounds = Bounds::new(
                point(px(0.), px(0.)),
                size(px(840. * zoom), px(height * zoom)),
            );
            let quad = strip_backdrop(bounds, 36., zoom, false);
            assert_eq!(quad.bounds, bounds);
            assert_eq!(quad.corner_radii, gpui::Corners::all(px(18. * zoom)));
            assert_eq!(quad.border_widths, gpui::Edges::all(px(zoom)));
        }
    }
}

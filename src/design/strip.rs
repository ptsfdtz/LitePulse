use super::*;

fn stack(value: f32, color: u32, side: f32) -> Div {
    let mut result = box_at(0., 0., side, side);
    let thickness = side * 0.125;
    for i in 0..5 {
        let active = value > i as f32 * 20.;
        result = result.child(bar(
            0.,
            (side - thickness) * (4 - i) as f32 / 4.,
            side,
            thickness,
            if active {
                color
            } else {
                blend(0x233041, color, 0.16)
            },
        ));
    }
    result
}

fn pill(x: f32, y: f32, width: f32, height: f32) -> Div {
    box_at(x, y, width, height)
        .rounded(unit(height / 2.))
        .bg(rgba(0x101823f5))
        .border_1()
        .border_color(rgba(0xaacbeb4d))
}

impl Widget {
    pub(super) fn strip(&self, d: &Desk, x: f32, y: f32) -> Div {
        let geo = d.geometry();
        let h = geo.row_height as f32;
        let layout = &d.layout;
        let appear = self.motion.v[ENTER];
        let mut row = box_at(x, y, geo.width as f32, geo.height as f32)
            .opacity((0.38 + 0.62 * appear) * self.motion.v[OPACITY]);
        let back = self.motion.v[BACK];
        let interp = self.interpolation();
        for (idx, (&(left, top, width), item)) in geo.cells.iter().zip(&layout.items).enumerate() {
            let (x, y, w) = (left as f32, top as f32, width as f32);
            if back > 0.001 && (layout.split || left == 0) {
                let end = if layout.split {
                    w
                } else {
                    geo.cells[idx..]
                        .iter()
                        .take_while(|(_, ty, _)| *ty == top)
                        .last()
                        .map_or(w, |(lx, _, lw)| (lx + lw) as f32)
                };
                row = row.child(pill(x, y, end, h).opacity(back));
            }
            let mut cell = box_at(x, y + 2. * (1. - appear), w, h);
            if !layout.split && left != 0 {
                cell = cell.child(bar(0., h * 0.28, 1., h * 0.44, 0x92a6bf).opacity(0.32));
            }
            let m = item.metric;
            let c = accent(m);
            let (_, _, label, value_w) = m.info();
            let value = m.label(&self.stats);
            let pad = geo.padding as f32 / 2.;
            let mut tx = pad;
            let cy = h / 2.;
            let side = INDICATOR_SIZE as f32;
            let series = self.history.normalized(m, &self.stats);
            let level = if m.value(&self.stats).is_none() {
                0.
            } else {
                series[30] + (series[31] - series[30]) * interp
            };
            match item.style {
                Style::Ring | Style::Bars => {
                    let graphic = box_at(tx, cy - side / 2., side, side);
                    cell = cell.child(if item.style == Style::Bars {
                        graphic.child(stack(level, c, side))
                    } else {
                        graphic.child(gauge(level, c, Some(StripColors::new(m, false, back))))
                    });
                    tx += side + INDICATOR_GAP as f32;
                }
                _ => {}
            }
            let chart_w = if item.style == Style::Trend {
                TREND_WIDTH as f32
            } else {
                0.
            };
            let value_x = w - pad - value_w as f32 - chart_w;
            let label_size = m.strip_label_size(geo.label_size as f32);
            let value_size = 14.;
            let label_width = value_x - tx;
            if back < 0.95 {
                cell = cell
                    .child(fine(tx, label_width, h, label, label_size, c))
                    .child(fine(value_x, value_w as f32, h, value, value_size, INK));
            } else {
                cell = cell
                    .child(row_text(
                        tx,
                        0.,
                        label_width,
                        h,
                        label,
                        label_size,
                        c,
                        true,
                        false,
                    ))
                    .child(row_text(
                        value_x,
                        0.,
                        value_w as f32,
                        h,
                        value,
                        value_size,
                        INK,
                        true,
                        false,
                    ));
            }
            if chart_w > 0. && m.value(&self.stats).is_some() {
                cell = cell.child(
                    box_at(w - pad - chart_w + 2., cy - side / 2., chart_w - 4., side)
                        .child(graph(series, c, appear, interp)),
                );
            }
            row = row.child(cell);
        }
        row
    }
}

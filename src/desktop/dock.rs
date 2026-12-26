use super::*;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Edge {
    Start = -1,
    #[default]
    Free = 0,
    End = 1,
}

impl Edge {
    pub(super) fn read(value: i32) -> Self {
        match value {
            -1 => Self::Start,
            1 => Self::End,
            _ => Self::Free,
        }
    }

    fn snap(self, start: i32, end: i32, scale: f32) -> Self {
        // Pull a little farther to detach than to snap, to avoid edge chatter.
        let radius = (12. * scale).round() as i32;
        let threshold = |edge| if self == edge { radius * 2 } else { radius };
        if start <= threshold(Self::Start) {
            Self::Start
        } else if end <= threshold(Self::End) {
            Self::End
        } else {
            Self::Free
        }
    }

    pub(super) fn position(self, pos: i32, start: i32, end: i32) -> i32 {
        match self {
            Self::Start => start,
            Self::End => end,
            Self::Free => pos.max(start).min(end),
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Dock {
    pub x: Edge,
    pub y: Edge,
    pub columns: i32,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Placement {
    pub bounds: (i32, i32, i32, i32),
    pub dock: Dock,
    pub scale: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Drag {
    pub pointer: (i32, i32),
    offset: (f32, f32),
    width: f32,
    origin: Dock,
}

impl Placement {
    pub fn grab(self, (px, py): (i32, i32)) -> Drag {
        let (x, y, w, h) = self.bounds;
        let offset = |delta: i32, size: i32, edge| {
            let n = if edge == Edge::End {
                delta - size
            } else {
                delta
            };
            n as f32 / self.scale
        };
        Drag {
            pointer: (px, py),
            offset: (
                offset(px - x, w, self.dock.x),
                offset(py - y, h, self.dock.y),
            ),
            width: w as f32 / self.scale,
            origin: self.dock,
        }
    }
}

impl Desk {
    pub(super) fn placement(&self) -> Placement {
        Placement {
            bounds: self.strip,
            dock: self.dock,
            scale: self.scale,
        }
    }

    // Measure contact using the width at mouse-down, never last frame's
    // wrapped width. Otherwise the strip repeatedly folds and unfolds in place.
    pub(super) fn drag_horizontal(&mut self, area: Area, drag: Drag, width: i32, max_cols: i32) {
        let dx = (drag.offset.0 * self.scale).round() as i32;
        let from_right = drag.origin.x == Edge::End;
        let original = (drag.width * self.scale).round() as i32;
        let left = if from_right { original + dx } else { dx };
        let right = original - left;
        let start = drag.pointer.0 - area.left;
        let end = area.right - drag.pointer.0;
        let reach = ((area.right - area.left) / 3).min(width / 2).max(1);
        let origin_cols = match drag.origin.columns {
            0 => max_cols,
            n => n.min(max_cols),
        };
        // When re-grabbing a narrow strip, reserve the travel needed to
        // unfold it again. A purely vertical drag must keep its column count.
        let extra = (max_cols - origin_cols) * reach / max_cols;
        let anchor = match drag.origin.x {
            Edge::Start => (left + extra).min(reach),
            Edge::End => width - (right + extra).min(reach),
            Edge::Free => left,
        };
        self.x = drag.pointer.0 - anchor;
        let near = anchor.clamp(1, reach);
        let far = (width - anchor).clamp(1, reach);
        let edge = self.dock.x.snap(start - near, end - far, self.scale);
        let (distance, span, press) = match edge {
            Edge::Start => (start, near, left),
            Edge::End => (end, far, right),
            Edge::Free => {
                self.dock.x = edge;
                self.dock.columns = 0;
                return;
            }
        };
        let n = max_cols as f32;
        let level = if drag.origin.x != edge {
            n * distance as f32 / span.max((12. * self.scale) as i32) as f32
        } else {
            let base = origin_cols as f32 - 0.5;
            if distance < press {
                base * distance as f32 / press.max(1) as f32
            } else {
                base + (n - base) * (distance - press) as f32 / (span - press).max(1) as f32
            }
        };
        // Small reversals inside a column boundary shouldn't start another
        // transition. Crossing several boundaries still takes a single frame.
        let old = self.dock.columns;
        if self.dock.x != edge || old == 0 || level < old as f32 - 1.08 || level > old as f32 + 0.08
        {
            self.dock.columns = (level.floor() as i32 + 1).clamp(1, max_cols);
        }
        self.dock.x = edge;
    }

    pub(super) fn drag_vertical(&mut self, area: Area, drag: Drag, height: i32) {
        let dy = (drag.offset.1 * self.scale).round() as i32;
        let offset = if drag.origin.y == Edge::End {
            dy + height
        } else {
            dy
        };
        self.y = drag.pointer.1 - offset.clamp(0, height - 1);
        self.dock.y =
            self.dock
                .y
                .snap(self.y - area.top, area.bottom - self.y - height, self.scale);
    }

    pub fn anchor_edit(&mut self, old: &Geometry, new: &Geometry) {
        if self.centered {
            return;
        }
        // Grow the backdrop around the readings, or inward at a pinned edge.
        if self.dock.x == Edge::Free && self.scene.is_none() {
            let delta = old.outer_size().0 - new.outer_size().0;
            self.x += (delta as f32 * self.scale * 0.5).round() as i32;
        }
        if self.dock.y == Edge::Free {
            self.y += ((old.inset.1 - new.inset.1) as f32 * self.scale).round() as i32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Area = Area {
        left: -2560,
        top: 40,
        right: 0,
        bottom: 1420,
    };

    fn strip(count: usize, split: bool) -> Desk {
        let mut desk = Desk::from_config(false, "");
        desk.layout = Layout {
            split,
            items: METRICS[..count]
                .iter()
                .enumerate()
                .map(|(i, &metric)| Module {
                    metric,
                    style: STYLES[i % STYLES.len()],
                })
                .collect(),
        };
        desk
    }

    fn center(d: &Desk) -> (i32, i32) {
        (d.x + d.strip.2 / 2, d.y + d.strip.3 / 2)
    }

    fn move_to(d: &mut Desk, mut drag: Drag, pt: (i32, i32), area: Area, dpi: f32) {
        drag.pointer = pt;
        d.drag = Some(drag);
        d.layout_window(area, dpi, false);
        let (x, y, w, h) = d.strip;
        assert!(x >= area.left && x + w <= area.right);
        assert!(y >= area.top && y + h <= area.bottom);
    }

    #[test]
    fn docking_rewraps_whole_cells_and_dragging_back_restores_the_strip() {
        for split in [false, true] {
            let mut d = strip(11, split);
            d.label_size = 17;
            d.module_gap = 9;
            d.layout_window(WORK, 1.25, false);
            let original = d.geometry();
            let scale = d.scale;
            assert_eq!(original.height, original.row_height);
            let middle = center(&d).0;
            let grab = d.placement().grab(center(&d));
            let reach = (d.strip.2 / 2).min((WORK.right - WORK.left) / 3);
            for (x, edge) in [
                (WORK.left + reach, Edge::Start),
                (WORK.right - reach, Edge::End),
            ] {
                move_to(&mut d, grab, (x, 400), WORK, 1.25);
                let geo = d.geometry();
                assert_eq!(d.dock.x, edge);
                assert_eq!(
                    if edge == Edge::Start {
                        d.x
                    } else {
                        d.x + d.strip.2
                    },
                    if edge == Edge::Start {
                        WORK.left
                    } else {
                        WORK.right
                    }
                );
                assert_eq!(geo.height, 2 * geo.row_height + 4);
                assert!(geo.width < original.width);
                assert_eq!(geo.cells.len(), original.cells.len());
                assert_eq!(
                    (geo.label_size, geo.padding, d.scale),
                    (17, original.padding, scale)
                );
                for (i, &(left, top, width)) in geo.cells.iter().enumerate() {
                    assert_eq!(width, original.cells[i].2);
                    assert!(left + width <= geo.width && top + geo.row_height <= geo.height);
                    if left > 0 {
                        let (prev, y, w) = geo.cells[i - 1];
                        assert_eq!((y, left - prev - w + geo.padding), (top, 9));
                    }
                }
                let snapped = d.strip;
                d.layout_window(WORK, 1.25, true);
                assert_eq!(d.strip, snapped);
                let mut restored = Desk::from_config(false, &d.config());
                restored.layout_window(WORK, 1.25, false);
                assert_eq!(restored.strip, snapped);
                move_to(&mut d, grab, (middle, 400), WORK, 1.25);
                assert_eq!(d.dock.x, Edge::Free);
                assert_eq!(d.geometry().cells, original.cells);
            }
        }
    }

    #[test]
    fn snap_has_hysteresis_and_a_second_grab_can_detach_either_edge() {
        let mut d = strip(7, true);
        d.layout_window(WORK, 1., false);
        let grab = d.placement().grab(center(&d));
        let threshold = WORK.left + d.strip.2 / 2;
        for (offset, edge) in [
            (15, Edge::Free),
            (10, Edge::Start),
            (15, Edge::Start),
            (28, Edge::Free),
        ] {
            move_to(&mut d, grab, (threshold + offset, 320), WORK, 1.);
            assert_eq!(d.dock.x, edge);
        }
        for (x, dir) in [(WORK.left, 1), (WORK.right - 1, -1)] {
            move_to(&mut d, grab, (x, 400), WORK, 1.);
            let start = center(&d);
            let second = d.placement().grab(start);
            let edge = d.dock.x;
            move_to(&mut d, second, (start.0, 500), WORK, 1.);
            assert_eq!(d.dock.x, edge);
            assert_eq!(d.dock.columns, 1);
            move_to(&mut d, second, (start.0 + dir * 110, 500), WORK, 1.);
            assert_eq!(d.dock.x, edge);
            assert!(d.dock.columns > 1);
            move_to(
                &mut d,
                second,
                ((WORK.left + WORK.right) / 2, 500),
                WORK,
                1.,
            );
            assert_eq!(d.dock.x, Edge::Free);
        }
    }

    #[test]
    fn pushing_in_and_out_steps_through_columns_without_changing_text_or_gaps() {
        let mut d = strip(11, true);
        d.layout_window(WORK, 1., false);
        let before = d.geometry();
        let grab = d.placement().grab(center(&d));
        let reach = d.strip.2 / 2;
        for (side, sign) in [(WORK.left, 1), (WORK.right, -1)] {
            for col in (1..=6).rev().chain(2..=6) {
                let distance = reach * (2 * col - 1) / 12;
                move_to(&mut d, grab, (side + sign * distance, 500), WORK, 1.);
                assert_eq!(d.dock.columns, col);
                let g = d.geometry();
                assert_eq!(g.cells.len(), 11);
                assert_eq!(g.cells.iter().filter(|c| c.1 == 0).count(), col as usize);
                assert_eq!(
                    (g.label_size, g.padding),
                    (before.label_size, before.padding)
                );
                for (i, &(_, top, w)) in g.cells.iter().enumerate() {
                    assert_eq!(top, (i as i32 / col) * (g.row_height + 4));
                    assert_eq!(w, before.cells[i].2);
                }
                let mut loaded = Desk::from_config(false, &d.config());
                loaded.layout_window(WORK, 1., false);
                assert_eq!(loaded.geometry().cells, g.cells);
            }
            move_to(&mut d, grab, (-1280, 500), WORK, 1.);
            assert_eq!(d.geometry().cells, before.cells);
        }
    }

    #[test]
    fn interrupted_dock_animation_continues_in_bounds_and_finishes_after_release() {
        let mut d = strip(11, false);
        d.layout_window(WORK, 1., false);
        let grab = d.placement().grab(center(&d));
        let frame = |d: &Desk| d.strip_frame(&d.layout, &d.geometry());
        let before = frame(&d);
        move_to(&mut d, grab, (-1, 500), WORK, 1.);
        assert_eq!(frame(&d).size, before.size);
        assert_eq!(frame(&d).origin, before.origin);
        let bounds = d.window_bounds(false);
        assert!(bounds.2 > d.strip.2 && bounds.3 >= d.strip.3);
        assert!(d.advance_reflow(64, &mut Some(false)));
        let mid = frame(&d);
        assert!(mid.size.0 < before.size.0 && mid.outer_size().0 > d.strip.2 as f32);
        assert!(mid.size.1 > before.size.1 && mid.outer_size().1 < d.strip.3 as f32);
        move_to(&mut d, grab, (-1, 503), WORK, 1.);
        assert_eq!(frame(&d).size, mid.size);
        let shifted = frame(&d);
        move_to(&mut d, grab, (-350, 503), WORK, 1.);
        let reverse = frame(&d);
        assert_eq!(reverse.size, shifted.size);
        assert_eq!(reverse.origin, shifted.origin);
        let mut resize = None;
        for _ in 0..20 {
            let f = frame(&d);
            let (x, y, w, h) = d.window_bounds(false);
            assert!(f.origin.0 >= x as f32 && f.origin.1 >= y as f32);
            assert!(f.origin.0 + f.outer_size().0 <= (x + w) as f32 + 0.01);
            assert!(f.origin.1 + f.outer_size().1 <= (y + h) as f32 + 0.01);
            d.advance_reflow(10, &mut resize);
        }
        assert_eq!(resize, Some(false));
        assert!(d.reflow.is_none());
        assert_eq!(d.window_bounds(false), d.strip);
        for item in &d.layout.items {
            let f = frame(&d);
            assert_eq!(f.positions(item.metric).count(), 1);
            assert_eq!(f.positions(item.metric).next().unwrap().reveal, 1.);
        }
    }

    #[test]
    fn high_dpi_corners_keep_scale_and_bottom_edge_during_edits() {
        for (width, height, dpi) in [(1280, 680, 1.5), (1366, 728, 1.), (3840, 2080, 2.)] {
            let area = Area {
                left: -width,
                top: 0,
                right: 0,
                bottom: height,
            };
            let mut d = strip(METRICS.len(), true);
            d.label_size = LABEL_MAX;
            d.module_gap = GAP_MAX;
            for item in &mut d.layout.items {
                item.style = Style::Trend;
            }
            d.layout_window(area, dpi, false);
            let scale = d.scale;
            let grab = d.placement().grab(center(&d));
            move_to(&mut d, grab, (-1, height - 1), area, dpi);
            assert_eq!((d.dock.x, d.dock.y), (Edge::End, Edge::End));
            assert_eq!(d.scale, scale);
            assert_eq!(d.geometry().cells.len(), METRICS.len());
            assert_eq!((d.x + d.strip.2, d.y + d.strip.3), (0, height));
            let next = d.placement().grab(center(&d));
            move_to(&mut d, next, (-width / 2, height / 2), area, dpi);
            assert_eq!((d.dock.x, d.dock.y), (Edge::Free, Edge::Free));
            move_to(&mut d, next, (-1, height - 1), area, dpi);
            d.layout.items.truncate(1);
            d.layout_window(area, dpi, true);
            assert_eq!((d.x + d.strip.2, d.y + d.strip.3), (0, height));
            assert_eq!(d.geometry().height, d.geometry().row_height);
        }
    }

    #[test]
    fn top_and_bottom_keep_horizontal_layout_across_monitors() {
        let mut d = strip(6, false);
        d.layout_window(WORK, 1., false);
        let cells = d.geometry().cells;
        let grab = d.placement().grab(center(&d));
        let area = Area {
            left: 40,
            top: -200,
            right: 2600,
            bottom: 1240,
        };
        move_to(&mut d, grab, (1320, -195), area, 1.5);
        assert_eq!(d.y, area.top);
        assert_eq!(d.geometry().cells, cells);
        move_to(&mut d, grab, (1320, 1237), area, 1.5);
        assert_eq!(d.y + d.strip.3, area.bottom);
        assert_eq!(d.geometry().cells, cells);
        assert_eq!(d.scale, 1.5);
    }
}

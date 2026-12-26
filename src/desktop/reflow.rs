use super::*;

type Rect = (i32, i32, i32, i32);
const DURATION_MS: u64 = 180;
const DOCK_MS: u64 = 160;
const SCENE_MS: u64 = 280;

pub(super) fn union((x, y, w, h): Rect, (a, b, c, d): Rect) -> Rect {
    let left = x.min(a);
    let top = y.min(b);
    (
        left,
        top,
        (x + w).max(a + c) - left,
        (y + h).max(b + d) - top,
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub left: f32,
    pub top: i32,
    pub width: f32,
    pub leading: f32,
    pub trailing: f32,
    pub indicator: Style,
    pub reveal: f32,
    pub clip_left: bool,
    pub split: bool,
    pub lift: f32,
    pub opacity: f32,
}

pub struct StripFrame {
    // The window origin can change when a centered strip grows or shrinks.
    // Keep the strip origin in screen pixels, and its contents in layout units.
    pub origin: (f32, f32),
    // Cell group in layout units, including gaps between wrapped rows.
    pub size: (f32, f32),
    pub inset: (f32, f32),
    pub label_size: f32,
    pub pad: f32,
    pub slots: [Option<Slot>; METRICS.len()],
    align_right: f32,
    rows: Vec<(i32, f32)>,
    outgoing: Vec<(Metric, Slot)>,
}

impl StripFrame {
    pub fn outer_size(&self) -> (f32, f32) {
        (
            self.size.0 + 2. * self.inset.0,
            self.size.1 + 2. * self.inset.1,
        )
    }

    pub fn positions(&self, metric: Metric) -> impl Iterator<Item = Slot> {
        self.slots[metric as usize].into_iter().chain(
            self.outgoing
                .iter()
                .filter_map(move |&(id, slot)| (id == metric).then_some(slot)),
        )
    }

    pub fn cells(&self) -> impl Iterator<Item = (Metric, Slot)> + '_ {
        METRICS
            .into_iter()
            .flat_map(|metric| self.positions(metric).map(move |slot| (metric, slot)))
    }

    // Whole profiles can reverse metric order, or share no metrics. Roll
    // changed readings in separate vertical lanes within each row. Moving the
    // cells horizontally by metric ID would sweep labels across one another.
    fn roll_from(&mut self, from: &Self, t: f32) {
        // Keep total text brightness close to one layer. A small compensation
        // covers the edges of the glyphs clipped at the top and bottom.
        let gain = 1. + 0.4 * t * (1. - t);
        for metric in METRICS {
            let new = &mut self.slots[metric as usize];
            let mut start = (22., 0.);
            for mut old in from.positions(metric) {
                // Reuse a partially visible reading on reversal, even if it
                // was on its way out. Never draw a second copy over it.
                let resting = Slot {
                    lift: 0.,
                    opacity: 1.,
                    ..old
                };
                if Some(resting) == *new {
                    start = (old.lift, old.opacity);
                } else if old.opacity > 0.001 {
                    let end = if old.lift > 0. { 22. } else { -22. };
                    old.lift += (end - old.lift) * t;
                    old.opacity *= (1. - t) * gain;
                    self.outgoing.push((metric, old));
                }
            }
            if let Some(slot) = new {
                slot.lift = start.0 * (1. - t);
                slot.opacity = start.1 + (1. - start.1) * t * gain;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Transition {
    Edit,
    Dock,
    Scene { open: bool },
}

pub(super) struct Reflow {
    from: StripFrame,
    pane: Rect,
    retained: Rect,
    elapsed: u64,
    transition: Transition,
}

impl Reflow {
    fn duration(&self) -> u64 {
        match self.transition {
            Transition::Edit => DURATION_MS,
            Transition::Dock => DOCK_MS,
            Transition::Scene { .. } => SCENE_MS,
        }
    }
    fn progress(&self) -> f32 {
        let t = self.elapsed as f32 / self.duration() as f32;
        // Dragging can cross several column thresholds before one transition
        // settles. Respond immediately instead of easing in again each time.
        if self.transition == Transition::Dock {
            1. - (1. - t).powi(3)
        } else {
            t * t * (3. - 2. * t)
        }
    }
}

impl Desk {
    // Keep row-local coordinates for separators and reflow. Align short
    // rows at paint time so their visible edge follows the dock as well.
    pub fn row_offset(&self, frame: &StripFrame, top: i32) -> f32 {
        if frame.align_right == 0. {
            return 0.;
        }
        frame
            .rows
            .iter()
            .find(|r| r.0 == top)
            .map_or(0., |r| (frame.size.0 - r.1).max(0.) * frame.align_right)
    }

    #[cfg(windows)]
    pub fn cancel_reflow(&mut self) {
        self.reflow = None;
    }

    pub fn window_bounds(&self, open: bool) -> Rect {
        #[cfg(windows)]
        if open && let Some(bounds) = self.panel_bounds {
            return bounds;
        }
        #[cfg(windows)]
        if let Some(bounds) = self.surface_bounds {
            return union(bounds, self.content_bounds(open));
        }
        self.content_bounds(open)
    }

    pub(super) fn content_bounds(&self, open: bool) -> Rect {
        let bounds = if open {
            union(self.strip, self.pane)
        } else {
            self.strip
        };
        self.reflow
            .as_ref()
            .filter(|r| open || r.transition != Transition::Edit)
            .map_or(bounds, |r| union(bounds, r.retained))
    }

    pub fn visible_pane(&self) -> Rect {
        let Some(r) = self
            .reflow
            .as_ref()
            .filter(|r| r.transition != Transition::Dock)
        else {
            return self.pane;
        };
        let t = r.progress();
        let mix = |a: i32, b: i32| a + ((b - a) as f32 * t).round() as i32;
        let (x, y, w, h) = self.pane;
        (mix(r.pane.0, x), mix(r.pane.1, y), w, h)
    }

    pub fn begin_reflow(&mut self, before: &Layout, geometry: &Geometry) {
        // An interrupted transition starts at what is currently visible.
        let from = self.strip_frame(before, geometry);
        let pane = self.visible_pane();
        let retained = self.content_bounds(true);
        let rolling = self
            .reflow
            .as_ref()
            .is_some_and(|r| matches!(r.transition, Transition::Scene { .. }));
        self.reflow = Some(Reflow {
            from,
            pane,
            retained,
            elapsed: 0,
            transition: if rolling {
                Transition::Scene { open: true }
            } else {
                Transition::Edit
            },
        });
    }

    // An interrupted roll already has an incoming and an outgoing row. Do
    // not add a third layer for automatic changes. The caller reads the
    // latest scene again on every tick, so no obsolete requests are queued.
    // Explicit edits must still address the selected layout immediately.
    pub fn can_switch_scene(&self, scene: Option<Scene>, editing: bool) -> bool {
        self.scene != scene
            && (editing
                || !self
                    .reflow
                    .as_ref()
                    .is_some_and(|r| matches!(r.transition, Transition::Scene { .. })))
    }

    pub fn switch_scene(&mut self, scene: Option<Scene>, open: bool) {
        let from = self.strip_frame(self.current_layout(), &self.geometry());
        let pane = self.visible_pane();
        let retained = self.content_bounds(open);
        let previous = self.current_layout().clone();
        self.scene = scene;
        if previous != *self.current_layout() && self.show && self.strip.2 > 0 {
            self.reflow = Some(Reflow {
                from,
                pane,
                retained,
                elapsed: 0,
                transition: Transition::Scene { open },
            });
        }
    }

    // Snapshot only at a wrap boundary. Motion within the same layout
    // translates the entire in-flight animation without resetting its clock.
    pub(super) fn animate_dock(
        &mut self,
        previous: Dock,
        area: Area,
        target: Rect,
        geo: &Geometry,
    ) {
        let (x, y, w, h) = self.strip;
        if w == 0 || x < area.left || y < area.top || x + w > area.right || y + h > area.bottom {
            self.reflow = None;
            return;
        }
        if self
            .reflow
            .as_ref()
            .is_some_and(|r| r.transition != Transition::Dock)
        {
            self.reflow = None;
        }
        if previous.x != self.dock.x || previous.columns != self.dock.columns {
            let next = std::mem::replace(&mut self.dock, previous);
            let before = self.geometry();
            let from = self.strip_frame(self.current_layout(), &before);
            self.dock = next;
            if before.cells != geo.cells || (previous.x != next.x && geo.height > geo.row_height) {
                let left = from.origin.0.floor() as i32;
                let top = from.origin.1.floor() as i32;
                let (width, height) = from.outer_size();
                let right = (from.origin.0 + width * self.scale).ceil() as i32;
                let bottom = (from.origin.1 + height * self.scale).ceil() as i32;
                self.reflow = Some(Reflow {
                    from,
                    pane: self.pane,
                    retained: (
                        left,
                        top,
                        right.min(area.right) - left,
                        bottom.min(area.bottom) - top,
                    ),
                    elapsed: 0,
                    transition: Transition::Dock,
                });
                return;
            }
        }
        if let Some(r) = self.reflow.as_mut() {
            let (l, t, w, h) = r.retained;
            let dx = (target.0 - x).clamp(area.left - l, area.right - l - w);
            let dy = (target.1 - y).clamp(area.top - t, area.bottom - t - h);
            r.retained = (l + dx, t + dy, w, h);
            r.from.origin.0 += dx as f32;
            r.from.origin.1 += dy as f32;
        }
    }

    pub fn advance_reflow(&mut self, dt: u64, resize: &mut Option<bool>) -> bool {
        let Some(reflow) = self.reflow.as_mut() else {
            return false;
        };
        reflow.elapsed += dt;
        if !self.show {
            self.reflow = None;
        } else if reflow.transition == Transition::Dock {
            if reflow.elapsed >= DOCK_MS || *resize == Some(true) {
                self.reflow = None;
                resize.get_or_insert(false);
            }
        } else if let Transition::Scene { ref mut open } = reflow.transition {
            if let Some(extended) = *resize {
                *open = extended;
            }
            let open = *open;
            if reflow.elapsed >= reflow.duration() {
                let old = self.window_bounds(open);
                self.reflow = None;
                if resize.is_none() && self.window_bounds(open) != old {
                    *resize = Some(open);
                }
            }
        } else if *resize == Some(false) || reflow.elapsed >= DURATION_MS {
            // Shrink the native window only once, after the outer cells have
            // moved in. Do not replace an outstanding request to close it.
            let old = self.window_bounds(true);
            self.reflow = None;
            if resize.is_none() && self.window_bounds(true) != old {
                *resize = Some(true);
            }
        }
        true
    }

    pub fn strip_frame(&self, layout: &Layout, geometry: &Geometry) -> StripFrame {
        let mut frame = StripFrame {
            origin: (self.strip.0 as f32, self.strip.1 as f32),
            size: (geometry.width as f32, geometry.height as f32),
            inset: (geometry.inset.0 as f32, geometry.inset.1 as f32),
            label_size: geometry.label_size as f32,
            pad: geometry.padding as f32 / 2.,
            align_right: f32::from(self.dock.x == Edge::End),
            slots: [None; METRICS.len()],
            rows: Vec::new(),
            outgoing: Vec::new(),
        };
        for (item, &(x, y, width)) in layout.items.iter().zip(&geometry.cells) {
            frame.slots[item.metric as usize] = Some(Slot {
                left: x as f32,
                top: y,
                width: width as f32,
                leading: item.leading() as f32,
                trailing: item.trailing() as f32,
                indicator: item.style,
                reveal: 1.,
                clip_left: false,
                split: layout.split,
                lift: 0.,
                opacity: 1.,
            });
            if x == 0 {
                frame.rows.push((y, width as f32));
            } else if let Some(row) = frame.rows.last_mut() {
                row.1 = (x + width) as f32;
            }
        }
        let Some(reflow) = &self.reflow else {
            return frame;
        };
        let from = &reflow.from;
        let t = reflow.progress();
        let mix = |a: f32, b: f32| a + (b - a) * t;
        frame.origin.0 = mix(from.origin.0, frame.origin.0);
        frame.origin.1 = mix(from.origin.1, frame.origin.1);
        frame.size.0 = mix(from.size.0, frame.size.0);
        frame.size.1 = mix(from.size.1, frame.size.1);
        frame.inset.0 = mix(from.inset.0, frame.inset.0);
        frame.inset.1 = mix(from.inset.1, frame.inset.1);
        frame.label_size = mix(from.label_size, frame.label_size);
        frame.pad = mix(from.pad, frame.pad);
        frame.align_right = mix(from.align_right, frame.align_right);
        let old_width = |top| from.rows.iter().find(|r| r.0 == top).map_or(0., |r| r.1);
        if matches!(reflow.transition, Transition::Scene { .. }) {
            frame.roll_from(from, t);
            for (y, width) in &mut frame.rows {
                *width = mix(old_width(*y), *width);
            }
            for &(top, width) in from.rows.iter().skip(frame.rows.len()) {
                frame.rows.push((top, width * (1. - t)));
            }
            return frame;
        }
        // As a cell wraps, clip the outgoing end by exactly as much as the
        // next row reveals. Keep any partial wrap across rapid edits.
        let mut leave = |metric, mut slot: Slot| {
            let edge = if slot.clip_left {
                0.
            } else {
                frame
                    .rows
                    .iter()
                    .find(|r| r.0 == slot.top)
                    .map_or(0., |r| r.1)
            };
            slot.left = mix(slot.left, edge);
            slot.reveal *= 1. - t;
            if reflow.transition != Transition::Dock || slot.width * slot.reveal >= 1. {
                frame.outgoing.push((metric, slot));
            }
        };
        for &(metric, slot) in &from.outgoing {
            if layout.has(metric) {
                leave(metric, slot);
            }
        }
        for item in &layout.items {
            let i = item.metric as usize;
            let Some(slot) = &mut frame.slots[i] else {
                continue;
            };
            if let Some(old) = from.slots[i].filter(|old| old.top == slot.top) {
                slot.left = mix(old.left, slot.left);
                // Interpolate both the capsule and the space occupied by its
                // chart. This keeps adjacent text separated on every frame.
                slot.width = mix(old.width, slot.width);
                if slot.leading == 0. {
                    slot.indicator = old.indicator;
                }
                slot.leading = mix(old.leading, slot.leading);
                slot.trailing = mix(old.trailing, slot.trailing);
                slot.reveal = mix(old.reveal, 1.);
                slot.clip_left = old.clip_left;
            } else {
                // New and wrapped cells enter from the row's edge. Never sweep
                // a label diagonally across the other live readings.
                if let Some(mut old) = from.slots[i] {
                    slot.clip_left = old.top < slot.top;
                    old.clip_left = !slot.clip_left;
                    leave(item.metric, old);
                }
                let edge = if slot.clip_left {
                    0.
                } else {
                    old_width(slot.top)
                };
                slot.left = mix(edge, slot.left);
                slot.reveal = t;
            }
        }
        for (y, width) in &mut frame.rows {
            *width = mix(old_width(*y), *width);
        }
        for &(top, width) in from.rows.iter().skip(frame.rows.len()) {
            frame.rows.push((top, width * (1. - t)));
        }
        frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISPLAY: Area = Area {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1080,
    };

    fn desk(count: usize, split: bool) -> Desk {
        let mut d = Desk::from_config(false, "");
        d.layout = Layout {
            split,
            items: METRICS[..count]
                .iter()
                .map(|&metric| Module {
                    metric,
                    style: Style::Number,
                })
                .collect(),
        };
        d.layout_window(DISPLAY, 1.25, true);
        d
    }

    fn toggle(d: &mut Desk, metric: Metric) {
        let before = d.layout.clone();
        let geo = d.geometry();
        d.layout.edit(Edit::Toggle(metric));
        d.begin_reflow(&before, &geo);
        d.layout_window(DISPLAY, 1.25, true);
    }

    fn frame(d: &Desk) -> StripFrame {
        d.strip_frame(d.current_layout(), &d.geometry())
    }

    #[test]
    fn automatic_switches_keep_a_visible_strip_and_a_stable_anchor() {
        for dock in [
            Dock::default(),
            Dock {
                x: Edge::End,
                y: Edge::End,
                columns: 1,
            },
            Dock {
                x: Edge::Start,
                y: Edge::Start,
                columns: 3,
            },
        ] {
            for centered in [false, true] {
                let mut d = Desk::from_config(false, "0,0,1\n0|cpu:0,ram:0\nsmart=1");
                d.dock = dock;
                d.centered = centered && dock == Dock::default();
                d.x = -365;
                d.y = 940;
                let original = d.layout_window(DISPLAY, 1.25, false);
                let anchor = d.strip;
                for scene in SCENES
                    .into_iter()
                    .skip(1)
                    .chain([Scene::Office])
                    .cycle()
                    .take(60)
                {
                    let before = frame(&d);
                    let old = d.current_layout().clone();
                    d.switch_scene(Some(scene), false);
                    let bounds = d.layout_window(DISPLAY, 1.25, false);
                    #[cfg(windows)]
                    assert_eq!(bounds, original);
                    assert_eq!(frame(&d).origin, before.origin);
                    assert_eq!(frame(&d).outer_size(), before.outer_size());
                    for item in &old.items {
                        let old = before.slots[item.metric as usize].unwrap();
                        assert!(frame(&d).positions(item.metric).any(|s| s == old));
                    }
                    let mut resize = None;
                    for _ in 0..28 {
                        let f = frame(&d);
                        let (w, h) = f.outer_size();
                        assert!(f.origin.0 >= bounds.0 as f32 - 0.51);
                        assert!(f.origin.1 >= bounds.1 as f32 - 0.51);
                        assert!(f.origin.0 + w * d.scale <= (bounds.0 + bounds.2) as f32 + 0.51);
                        assert!(f.origin.1 + h * d.scale <= (bounds.1 + bounds.3) as f32 + 0.51);
                        assert!(
                            f.cells()
                                .any(|(_, s)| s.opacity >= 0.55 && s.lift.abs() <= 11.01)
                        );
                        assert!(d.advance_reflow(10, &mut resize));
                        assert_ne!(resize, Some(true));
                    }
                    #[cfg(windows)]
                    assert_eq!(resize, None);
                    assert!(d.reflow.is_none());
                    assert_eq!(frame(&d).cells().count(), d.current_layout().items.len());
                }
                assert_eq!(d.strip, anchor);
                assert_eq!(d.window_bounds(false), original);
            }
        }
    }

    #[test]
    fn automatic_bursts_only_show_two_layers_and_finish_on_the_latest_scene() {
        let mut d = Desk::from_config(false, "0,0,1\nsmart=1");
        d.layout_window(DISPLAY, 1., false);
        let mut shown = Vec::new();
        for (request, dt) in [
            (Scene::Game, 90),
            (Scene::Office, 90),
            (Scene::Create, 100),
            (Scene::Develop, 280),
        ] {
            assert!(d.can_switch_scene(Some(request), true));
            if d.can_switch_scene(Some(request), false) {
                shown.push(request);
                d.switch_scene(Some(request), false);
                d.layout_window(DISPLAY, 1., false);
            }
            let f = frame(&d);
            assert!(METRICS.iter().all(|&m| f.positions(m).count() <= 2));
            d.advance_reflow(dt, &mut None);
        }
        assert_eq!(shown, [Scene::Game, Scene::Develop]);
        assert_eq!(d.scene, Some(Scene::Develop));
        assert!(d.reflow.is_none());
    }

    #[test]
    fn rapidly_reversing_a_preview_preserves_every_visible_reading() {
        let mut d = Desk::from_config(
            false,
            "0,0,1\nsmart=1\nscene.office=1|cpu:0,ram:0\nscene.game=0|gpu:3",
        );
        d.layout_window(DISPLAY, 1., true);
        for scene in [Scene::Game, Scene::Office].into_iter().cycle().take(20) {
            let before = frame(&d);
            d.switch_scene(Some(scene), true);
            d.layout_window(DISPLAY, 1., true);
            let after = frame(&d);
            assert_eq!(before.origin, after.origin);
            assert_eq!(before.outer_size(), after.outer_size());
            for (metric, slot) in before.cells().filter(|(_, s)| s.opacity > 0.001) {
                assert!(after.positions(metric).any(|s| s == slot));
            }
            d.advance_reflow(110, &mut None);
            assert_eq!(frame(&d).cells().count(), 3);
        }
        let before = frame(&d);
        let old = d.current_layout().clone();
        let geo = d.geometry();
        d.edit_layout(Edit::Toggle(Metric::Read));
        d.begin_reflow(&old, &geo);
        d.layout_window(DISPLAY, 1., true);
        for (metric, slot) in before.cells() {
            assert!(frame(&d).positions(metric).any(|s| s == slot));
        }
        d.advance_reflow(SCENE_MS, &mut None);
        assert_eq!(frame(&d).cells().count(), 3);
        assert!(frame(&d).outgoing.is_empty());
    }

    #[test]
    fn disjoint_and_reversed_profiles_roll_instead_of_crossing_or_disappearing() {
        let mut d = Desk::from_config(
            false,
            "0,0,1\nsmart=1\nscene.office=1|cpu:0,ram:0\nscene.game=1|ram:0,cpu:0\nscene.create=0|gpu:3",
        );
        d.layout_window(DISPLAY, 1., false);
        for scene in [Scene::Game, Scene::Create] {
            d.switch_scene(Some(scene), false);
            d.layout_window(DISPLAY, 1., false);
            d.advance_reflow(SCENE_MS / 2, &mut None);
            let f = frame(&d);
            assert_eq!(f.outgoing.len(), 2);
            assert!(
                f.outgoing
                    .iter()
                    .all(|(_, s)| s.lift == -11. && s.opacity == 0.55)
            );
            assert!(
                f.slots
                    .iter()
                    .flatten()
                    .all(|s| s.lift == 11. && s.opacity == 0.55)
            );
            d.advance_reflow(SCENE_MS / 2, &mut None);
            assert!(frame(&d).outgoing.is_empty());
        }
    }

    fn screen_x(d: &Desk, metric: Metric) -> f32 {
        let f = frame(d);
        let slot = f.slots[metric as usize].unwrap();
        assert_eq!(slot.reveal, 1.);
        f.origin.0 + slot.left * d.scale
    }

    #[test]
    fn backdrop_adds_one_inset_around_the_strip_and_keeps_cells_in_place() {
        for split in [false, true] {
            let mut d = desk(8, split);
            d.centered = false;
            d.panel = false;
            d.x = -1500;
            d.y = 120;
            d.layout_window(DISPLAY, 1., true);
            let original = d.strip;
            let old = d.geometry();
            let change = |d: &mut Desk| {
                let before = d.geometry();
                d.panel = !d.panel;
                d.begin_reflow(&d.layout.clone(), &before);
                d.anchor_edit(&before, &d.geometry());
                d.layout_window(DISPLAY, 1., true);
            };
            change(&mut d);
            assert_eq!(d.geometry().cells, old.cells);
            assert_eq!(d.geometry().padding, old.padding);
            assert_eq!(
                d.strip,
                (
                    original.0 - 10,
                    original.1 - 4,
                    original.2 + 20,
                    original.3 + 8
                )
            );
            assert_eq!(frame(&d).inset, (0., 0.));
            d.advance_reflow(DURATION_MS / 2, &mut None);
            let mid = frame(&d);
            assert_eq!(mid.inset, (5., 2.));
            assert_eq!(mid.origin.0 + mid.inset.0, original.0 as f32);
            assert_eq!(mid.origin.1 + mid.inset.1, original.1 as f32);
            change(&mut d);
            assert_eq!(frame(&d).outer_size(), mid.outer_size());
            d.advance_reflow(DURATION_MS, &mut None);
            assert_eq!(frame(&d).inset, (0., 0.));
            assert_eq!(d.strip, original);
        }
    }

    #[test]
    fn backdrop_insets_a_single_column_on_both_edges_at_fractional_scale() {
        for edge in [Edge::Start, Edge::End] {
            let mut d = desk(11, true);
            d.centered = false;
            d.dock = Dock {
                x: edge,
                y: Edge::End,
                columns: 1,
            };
            d.panel = true;
            d.layout_window(DISPLAY, 1.25, false);
            let f = frame(&d);
            assert_eq!(f.inset, (10., 4.));
            assert_eq!(f.rows.len(), 11);
            assert_eq!(f.outer_size().1, 444.);
            assert_eq!(d.strip.3, 555);
            assert_eq!(d.y + d.strip.3, DISPLAY.bottom);
            for &(top, width) in &f.rows {
                let start = f.inset.0 + d.row_offset(&f, top);
                assert!(start >= 10. && start + width <= f.outer_size().0 - 10.);
                if edge == Edge::End {
                    assert_eq!(start + width, f.outer_size().0 - 10.);
                    assert_eq!(d.x + d.strip.2, DISPLAY.right);
                } else {
                    assert_eq!(start, 10.);
                    assert_eq!(d.x, DISPLAY.left);
                }
            }
        }
    }

    #[test]
    fn right_dock_aligns_each_row_even_with_unequal_widths() {
        let mut d = desk(11, false);
        d.centered = false;
        d.dock.x = Edge::End;
        d.layout_window(DISPLAY, 1.25, false);
        let f = frame(&d);
        assert!(f.rows.len() > 1);
        assert!(f.rows.iter().any(|r| r.1 < f.size.0));
        for &(top, width) in &f.rows {
            assert_eq!(d.row_offset(&f, top) + width, f.size.0);
        }
    }

    #[test]
    fn style_changes_move_neighbors_and_resize_charts_without_overlapping() {
        for split in [false, true] {
            let mut d = desk(11, split);
            for style in [Style::Trend, Style::Bars, Style::Ring, Style::Number] {
                let old = d.layout.clone();
                let geo = d.geometry();
                let start = screen_x(&d, METRICS[5]);
                d.layout.edit(Edit::Style(4, style));
                d.begin_reflow(&old, &geo);
                d.layout_window(DISPLAY, 1.25, true);
                assert_eq!(screen_x(&d, METRICS[5]), start);
                let gap = geo.cells[5].0 - geo.cells[4].0 - geo.cells[4].2;
                let text_width = geo.cells[4].2 - old.items[4].leading() - old.items[4].trailing();
                for _ in 0..9 {
                    d.advance_reflow(10, &mut None);
                    let f = frame(&d);
                    let changed = f.slots[4].unwrap();
                    let next = f.slots[5].unwrap();
                    assert!((next.left - changed.left - changed.width - gap as f32).abs() < 0.001);
                    assert!(
                        (changed.width - changed.leading - changed.trailing - text_width as f32)
                            .abs()
                            < 0.001
                    );
                    assert_eq!(next.reveal, 1.);
                }
                let half = screen_x(&d, METRICS[5]);
                d.advance_reflow(90, &mut None);
                let end = screen_x(&d, METRICS[5]);
                assert!((half - (start + end) * 0.5).abs() < 0.001);
            }
        }
    }

    #[test]
    fn strip_bounds_include_gaps_and_follow_interrupted_wraps() {
        for split in [false, true] {
            let mut d = desk(9, split);
            d.width_limit = d.sw();
            let geo = d.geometry();
            let initial = (geo.width as f32, geo.height as f32);
            assert_eq!(frame(&d).size, initial);
            let before = d.layout.clone();
            d.layout.edit(Edit::Style(0, Style::Trend));
            d.begin_reflow(&before, &geo);
            let wrapped = d.geometry();
            assert!(wrapped.height > 2 * geo.row_height);
            assert_eq!(frame(&d).size, initial);
            d.advance_reflow(DURATION_MS / 2, &mut None);
            let middle = frame(&d).size;
            assert_eq!(middle.0, (geo.width + wrapped.width) as f32 / 2.);
            assert_eq!(middle.1, (geo.height + wrapped.height) as f32 / 2.);
            let previous = std::mem::replace(&mut d.layout, before);
            d.begin_reflow(&previous, &wrapped);
            assert_eq!(frame(&d).size, middle);
            d.advance_reflow(DURATION_MS, &mut None);
            assert_eq!(frame(&d).size, initial);
        }
    }

    #[test]
    fn a_wider_style_pushes_the_last_item_to_the_next_row_without_crossing_neighbors() {
        for split in [false, true] {
            let mut d = desk(9, split);
            d.width_limit = d.sw();
            let last = METRICS[8];
            let before = d.layout.clone();
            let geo = d.geometry();
            d.layout.edit(Edit::Style(0, Style::Trend));
            d.begin_reflow(&before, &geo);
            for _ in 0..18 {
                let f = frame(&d);
                let previous = f.slots[7].unwrap();
                let moved = f.slots[8].unwrap();
                assert!(moved.top > 0 && moved.clip_left);
                let leaving = f.positions(last).find(|slot| slot.top == 0).unwrap();
                assert!(leaving.left >= previous.left + previous.width - 0.001);
                assert!((moved.reveal + leaving.reveal - 1.).abs() < 0.001);
                assert!(leaving.left + leaving.width * leaving.reveal <= f.rows[0].1 + 0.001);
                d.advance_reflow(10, &mut None);
            }
            assert_eq!(frame(&d).positions(last).count(), 1);
        }
    }

    #[test]
    fn removing_a_middle_module_keeps_both_edges_visible_until_settled() {
        for split in [false, true] {
            let mut d = desk(12, split);
            let bounds = d.window_bounds(true);
            let first = screen_x(&d, METRICS[0]);
            let last = screen_x(&d, METRICS[11]);
            toggle(&mut d, METRICS[4]);
            assert_eq!(screen_x(&d, METRICS[0]), first);
            assert_eq!(screen_x(&d, METRICS[11]), last);
            let mut resize = None;
            d.advance_reflow(DURATION_MS / 2, &mut resize);
            assert_eq!(resize, None);
            assert_eq!(d.window_bounds(true), bounds);
            let mid_first = screen_x(&d, METRICS[0]);
            let mid_last = screen_x(&d, METRICS[11]);
            d.advance_reflow(DURATION_MS / 2, &mut resize);
            assert!(first < mid_first && mid_first < screen_x(&d, METRICS[0]));
            assert!(last > mid_last && mid_last > screen_x(&d, METRICS[11]));
            assert_eq!(resize, Some(true));
            assert!(d.window_bounds(true).2 < bounds.2);
            assert!(!d.advance_reflow(16, &mut None));
        }
    }

    #[test]
    fn rapid_edits_continue_from_the_current_frame_and_respect_close() {
        let mut d = desk(5, true);
        toggle(&mut d, METRICS[5]);
        d.advance_reflow(72, &mut None);
        let current = frame(&d);
        let new = current.slots[5].unwrap();
        assert!(new.reveal > 0. && new.reveal < 1.);
        let first = screen_x(&d, METRICS[0]);
        toggle(&mut d, METRICS[1]);
        assert_eq!(screen_x(&d, METRICS[0]), first);
        assert_eq!(frame(&d).slots[5].unwrap().reveal, new.reveal);
        let mut resize = Some(false);
        d.advance_reflow(0, &mut resize);
        assert_eq!(resize, Some(false));
        assert!(d.reflow.is_none());
        assert_eq!(d.window_bounds(false), d.strip);
    }

    #[cfg(windows)]
    #[test]
    fn editor_preserves_the_surface_and_visible_pane_across_rapid_wraps() {
        for dock in [
            Dock::default(),
            Dock {
                x: Edge::Start,
                y: Edge::End,
                columns: 4,
            },
        ] {
            let mut d = desk(5, true);
            d.panel = true;
            d.centered = dock == Dock::default();
            d.dock = dock;
            d.layout_window(DISPLAY, 1.25, true);
            d.begin_panel();
            let bounds = d.layout_window(DISPLAY, 1.25, true);
            let start = d.pane;
            let mut wrapped = false;
            for &metric in METRICS[5..].iter().chain(METRICS[5..].iter().rev()) {
                let before = d.visible_pane();
                toggle(&mut d, metric);
                assert_eq!(d.visible_pane(), before);
                assert_eq!(d.window_bounds(true), bounds);
                assert_eq!(union(bounds, d.content_bounds(true)), bounds);
                assert_eq!(d.pane.0, start.0);
                wrapped |= d.pane.1 != start.1;
                d.advance_reflow(DURATION_MS / 2, &mut None);
                let mid = d.visible_pane();
                assert!((2 * mid.1 - before.1 - d.pane.1).abs() <= 1);
            }
            assert!(wrapped);
            let mut resize = None;
            d.advance_reflow(DURATION_MS, &mut resize);
            assert_eq!(resize, None);
            assert_eq!(d.visible_pane(), start);
            assert_eq!(d.layout_window(DISPLAY, 1.25, false), d.strip);
            assert!(d.panel_bounds.is_none());
        }
    }

    #[test]
    fn wrapped_cells_enter_from_the_row_edge_instead_of_crossing_other_labels() {
        let mut d = desk(22, false);
        let old = frame(&d);
        assert!(old.rows.len() > 1);
        let wrapped = old.slots.iter().position(|s| s.unwrap().top > 0).unwrap();
        // Remove the widest module in the first row so the next one fits.
        let remove = (0..wrapped)
            .max_by_key(|&i| old.slots[i].unwrap().width as i32)
            .unwrap();
        toggle(&mut d, METRICS[remove]);
        let start = frame(&d);
        let slot = start.slots[wrapped].unwrap();
        assert_eq!(slot.top, 0);
        assert_eq!(slot.left, old.rows[0].1);
        assert_eq!(start.outgoing[0].1.reveal, 1.);
        d.advance_reflow(DURATION_MS / 2, &mut None);
        let midway = frame(&d);
        let mid = midway.slots[wrapped].unwrap();
        assert_eq!(mid.reveal, 0.5);
        assert_eq!(
            midway
                .positions(METRICS[wrapped])
                .map(|s| s.reveal)
                .sum::<f32>(),
            1.
        );
        d.advance_reflow(DURATION_MS / 2, &mut None);
        let end = frame(&d).slots[wrapped].unwrap();
        assert!(mid.left >= end.left && mid.left <= slot.left);
        assert_eq!(end.reveal, 1.);
    }
}

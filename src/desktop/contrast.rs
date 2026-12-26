//! Only the transparent margins of a stationary, unbacked strip are sampled.
//! Reading the glyphs themselves would make the foreground oscillate.
use super::*;
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::*;

#[derive(Default)]
pub struct Contrast {
    pub dark: [bool; METRICS.len()],
    next: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Region {
    metric: Metric,
    left: i32,
    right: i32,
    edges: [i32; 2],
}

impl Desk {
    fn regions(&self) -> Vec<Region> {
        let layout = self.current_layout();
        let geo = self.geometry();
        let frame = self.strip_frame(layout, &geo);
        let (x, y, _, _) = self.strip;
        let scale = |v: f32| (v * self.scale).round() as i32;
        layout
            .items
            .iter()
            .zip(geo.cells)
            .map(|(item, (left, top, width))| {
                let start = left as f32 + self.row_offset(&frame, top);
                Region {
                    metric: item.metric,
                    left: x + scale(start),
                    right: x + scale(start + width as f32),
                    edges: [top + 3, top + geo.row_height - 3].map(|v| y + scale(v as f32)),
                }
            })
            .collect()
    }

    fn samples_desktop(&self) -> bool {
        self.ink == InkMode::Auto
            && !self.panel
            && self.show
            && self.strip.2 > 0
            && self.reflow.is_none()
            && !grabbed()
    }

    pub fn refresh_contrast(&mut self, now: u64, cx: &mut gpui::Context<Widget>) {
        if now < self.contrast.next || !self.samples_desktop() {
            return;
        }
        // Never block an animation on a readback or queue additional work.
        self.contrast.next = u64::MAX;
        let regions = self.regions();
        let width = self.strip.2;
        let previous = self.contrast.dark;
        let task = cx.background_executor().spawn(async move {
            let mut dark = previous;
            unsafe {
                let screen = GetDC(null_mut());
                if !screen.is_null() {
                    read_edges(screen, width, &regions, &mut dark);
                    ReleaseDC(null_mut(), screen);
                }
            }
            (regions, dark)
        });
        cx.spawn(async move |this, cx| {
            let (regions, dark) = task.await;
            let _ = this.update(cx, |this, cx| {
                let mut desk = this.desk.borrow_mut();
                desk.contrast.next = clock() + 550;
                // A drag, layout edit or manual colour choice can happen
                // between scheduling the read and receiving its result.
                if dark != previous && desk.samples_desktop() && regions == desk.regions() {
                    desk.contrast.dark = dark;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

// COLORREF is stored in BGR order. Use two thresholds so a moving background
// near middle grey doesn't toggle the colours on every update.
fn use_dark(pixels: impl Iterator<Item = u32>, previous: bool) -> bool {
    let mut total = 0;
    let mut count = 0;
    for pixel in pixels.filter(|&p| p != CLR_INVALID) {
        let [r, g, b, _] = pixel.to_le_bytes().map(u32::from);
        total += 54 * r + 183 * g + 19 * b;
        count += 1;
    }
    if count == 0 {
        previous
    } else {
        total >= count * 256 * if previous { 116 } else { 148 }
    }
}

fn read_edges(source: HDC, width: i32, regions: &[Region], dark: &mut [bool; METRICS.len()]) {
    // Copy two one-pixel lines per row into a reusable bitmap. GetPixel on
    // the desktop directly would synchronise with the GPU for every point.
    unsafe {
        let memory = CreateCompatibleDC(source);
        if memory.is_null() {
            return;
        }
        let bitmap = CreateCompatibleBitmap(source, width, 2);
        if !bitmap.is_null() {
            let old = SelectObject(memory, bitmap);
            if !old.is_null() {
                for row in regions.chunk_by(|a, b| a.edges == b.edges) {
                    let x = row[0].left;
                    let w = row.last().unwrap().right - x;
                    if !row[0]
                        .edges
                        .into_iter()
                        .enumerate()
                        .all(|(i, y)| BitBlt(memory, 0, i as i32, w, 1, source, x, y, SRCCOPY) != 0)
                    {
                        continue;
                    }
                    for r in row {
                        let i = r.metric as usize;
                        let pixels = (0..9).flat_map(|p| {
                            let xx = r.left - x + (r.right - r.left) * (2 * p + 1) / 18;
                            [GetPixel(memory, xx, 0), GetPixel(memory, xx, 1)]
                        });
                        dark[i] = use_dark(pixels, dark[i]);
                    }
                }
                SelectObject(memory, old);
            }
            DeleteObject(bitmap);
        }
        DeleteDC(memory);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_visible_unbacked_auto_strip_can_sample() {
        let mut desk = Desk::from_config(true, "");
        desk.panel = false;
        assert!(!desk.samples_desktop());
        desk.strip = (20, 5, 500, 36);
        assert!(desk.samples_desktop());
        desk.show = false;
        assert!(!desk.samples_desktop());
        desk.show = true;
        desk.panel = true;
        assert!(!desk.samples_desktop());
        desk.panel = false;
        for mode in [InkMode::Light, InkMode::Dark] {
            desk.ink = mode;
            assert!(!desk.samples_desktop());
        }
    }

    #[test]
    fn ink_changes_on_light_or_dark_backgrounds_without_flicker() {
        let white = 0x00ffffff;
        let grey = 0x00808080;
        let green = 0x0000ff00;
        let blue = 0x00ff0000;
        for previous in [false, true] {
            assert!(use_dark([white, green, CLR_INVALID].into_iter(), previous));
            assert!(!use_dark([0, blue, CLR_INVALID].into_iter(), previous));
            for pixels in [[grey, grey], [white, 0], [CLR_INVALID; 2]] {
                assert_eq!(use_dark(pixels.into_iter(), previous), previous);
            }
        }
    }

    #[test]
    fn reads_only_the_margins_and_switches_each_metric_independently() {
        // Exercise the actual GDI copy on an offscreen monochrome test pattern.
        let regions = [
            Region {
                metric: Metric::Cpu,
                left: 5,
                right: 55,
                edges: [3, 33],
            },
            Region {
                metric: Metric::Gpu,
                left: 59,
                right: 99,
                edges: [3, 33],
            },
            Region {
                metric: Metric::Ram,
                left: 49,
                right: 99,
                edges: [43, 73],
            },
        ];
        let mut dark = [false; METRICS.len()];
        unsafe {
            let source = CreateCompatibleDC(null_mut());
            assert!(!source.is_null());
            let bitmap = CreateCompatibleBitmap(source, 100, 76);
            assert!(!bitmap.is_null());
            let old = SelectObject(source, bitmap);
            assert!(!old.is_null());
            for white in [true, false] {
                let (base, ink) = if white {
                    (BLACKNESS, WHITENESS)
                } else {
                    (WHITENESS, BLACKNESS)
                };
                assert_ne!(PatBlt(source, 0, 0, 100, 76, base), 0);
                for r in [regions[0], regions[2]] {
                    for y in r.edges {
                        assert_ne!(PatBlt(source, r.left, y, r.right - r.left, 1, ink), 0);
                    }
                }
                read_edges(source, 94, &regions, &mut dark);
                assert_eq!(dark[Metric::Cpu as usize], white);
                assert_eq!(dark[Metric::Gpu as usize], !white);
                assert_eq!(dark[Metric::Ram as usize], white);
                assert!(!dark[Metric::Fps as usize]);
            }
            SelectObject(source, old);
            DeleteObject(bitmap);
            DeleteDC(source);
        }
    }

    #[test]
    fn samples_stay_in_each_wrapped_margin_in_physical_pixels() {
        let mut desk = Desk::from_config(true, "");
        desk.panel = false;
        desk.centered = false;
        desk.dock.x = Edge::End;
        desk.dock.columns = 1;
        desk.layout = Layout::decode("1|down:3,cpu:1,gpu_w:0,ram:2").unwrap();
        for scale in [1., 1.25, 1.5, 2.] {
            desk.layout_window(
                Area {
                    left: -2560,
                    top: -160,
                    right: 0,
                    bottom: 1280,
                },
                scale,
                false,
            );
            let (x, y, w, h) = desk.strip;
            let regions = desk.regions();
            assert_eq!(regions.len(), desk.layout.items.len());
            for (i, sample) in regions.iter().enumerate() {
                assert_eq!(sample.metric, desk.layout.items[i].metric);
                assert!(sample.left >= x && sample.left < sample.right);
                assert_eq!(sample.right, x + w);
                assert!(sample.edges[0] > y && sample.edges[1] < y + h);
                assert_eq!(
                    sample.edges[0] - y,
                    ((i * 40 + 3) as f32 * scale).round() as i32
                );
                assert_eq!(
                    sample.edges[1] - y,
                    ((i * 40 + 33) as f32 * scale).round() as i32
                );
            }
        }
    }
}

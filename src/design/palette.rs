use super::{Metric, Metric::*};

// Neutral surfaces keep the same metric colours recognisable throughout the UI.
pub(super) const PANEL: u32 = 0x10131a;
pub(super) const PANEL_EDGE: u32 = 0xc5d5ef38;
pub(super) const CARD: u32 = 0x1b202b;
pub(super) const CONTROL: u32 = 0x282f3d;
pub(super) const HOVER: u32 = 0x364255;
pub(super) const GRID: u32 = 0x323b49;
pub(super) const TRACK: u32 = 0x414c5f;
pub(super) const SCROLL: u32 = 0x718299;
pub(super) const SELECTED: u32 = 0x1d4258;
pub(super) const SELECTED_HOVER: u32 = 0x24536c;
pub(super) const INK: u32 = 0xf5f8ff;
pub(super) const FAINT: u32 = 0xb4bfd2;
pub(super) const DISABLED: u32 = 0x788599;

pub(super) const SKY: u32 = 0x79dcff;
pub(super) const GOLD: u32 = 0xffc879;
pub(super) const VIOLET: u32 = 0xc4b5ff;
pub(super) const MINT: u32 = 0x79e8b4;
pub(super) const BLUE: u32 = 0x9bc2ff;
pub(super) const RED: u32 = 0xff95a4;

fn accents(metric: Metric) -> (u32, u32) {
    match metric {
        Cpu | CpuTemp | CpuPower | CpuFan | CpuMhz => (SKY, 0x00496e),
        Gpu | GpuTemp | GpuPower | GpuFan | GpuMhz | Vram | VramPercent => (GOLD, 0x7a3400),
        Ram | RamGb => (VIOLET, 0x502995),
        Fps | Frame | Down | Read => (MINT, 0x005139),
        Up | Write | SystemTemp | SystemFan => (BLUE, 0x1e4385),
    }
}

pub(super) fn accent(metric: Metric) -> u32 {
    accents(metric).0
}

#[derive(Clone, Copy)]
pub(super) struct StripColors {
    pub label: u32,
    pub value: u32,
    pub track: u32,
    pub outline: gpui::Rgba,
}

pub(super) const PAPER: u32 = 0xf5f8fe;
pub(super) const SLATE: u32 = 0x111722;

pub(super) fn content_opacity(opacity: f32) -> f32 {
    // The plate follows the setting exactly. Preserve at least 85% of the
    // foreground so small glyphs and 1–2 px strokes survive at 50%.
    0.70 + 0.30 * opacity.clamp(0.5, 1.)
}

impl StripColors {
    pub fn new(metric: Metric, dark_ink: bool, cover: f32) -> Self {
        let (light, dark) = accents(metric);
        let (label, value, track, edge) = if dark_ink {
            (dark, 0x101827, 0x93a1b8, 0xffffff)
        } else {
            (light, 0xffffff, 0x546176, 0x080e19)
        };
        // Fade the outline out only once the plate can carry the contrast
        // itself. This also covers the middle of a background transition.
        let mut outline = gpui::rgb(edge);
        outline.a = ((0.82 - cover) / 0.25).clamp(0., 1.);
        Self {
            label,
            value,
            track,
            outline,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{design::blend, modules::METRICS};

    fn contrast(a: u32, b: u32) -> f32 {
        let luminance = |color: u32| {
            let [_, r, g, b] = color.to_be_bytes().map(|v| {
                let c = v as f32 / 255.;
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            });
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_and_indicators_survive_the_opposite_desktop_colour() {
        // Model solid pixels of the foreground, keyline and plate in paint
        // order, including opacity values traversed between presets.
        for (dark, plate, desktop) in [(true, PAPER, 0), (false, SLATE, 0xffffff)] {
            for percent in 50..=100 {
                let opacity = percent as f32 / 100.;
                let alpha = content_opacity(opacity);
                for cover in [0., opacity] {
                    let surface = blend(desktop, plate, cover);
                    for metric in METRICS {
                        let colors = StripColors::new(metric, dark, cover);
                        let edge = u32::from(colors.outline) >> 8;
                        let base = blend(surface, edge, colors.outline.a * alpha);
                        for ink in [colors.value, colors.label] {
                            let ratio = contrast(base, blend(base, ink, alpha));
                            assert!(ratio >= 4.5, "{metric:?} {dark} {cover} {percent}% {ratio}");
                        }
                        let track = blend(base, colors.track, alpha);
                        assert!(contrast(track, base) >= 1.5);
                        assert!(contrast(track, blend(track, colors.label, alpha)) >= 3.);
                    }
                }
            }
        }
    }

    #[test]
    fn panel_text_stays_legible_including_selected_controls() {
        for surface in [PANEL, CARD, CONTROL, HOVER] {
            for ink in [INK, FAINT, RED, SKY, BLUE, MINT, VIOLET, GOLD] {
                assert!(contrast(ink, surface) >= 4.5);
            }
        }
        for metric in METRICS {
            let color = accent(metric);
            assert!(contrast(color, blend(CARD, color, 0.24)) >= 4.5);
        }
        assert!(contrast(SKY, SELECTED_HOVER) >= 4.5);
    }
}

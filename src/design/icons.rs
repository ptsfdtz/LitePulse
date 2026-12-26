use gpui::{
    PathBuilder, PathStyle, Pixels, Point, StrokeOptions, canvas, point, prelude::*, px, rgb,
};

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Clock,
    Memory,
    Board,
    Cpu,
    Gpu,
    Disk,
    Power,
    Network,
    Settings,
    Processes,
    Back,
    Plus,
    Grip,
    Down,
    Remove,
    Check,
    ChevronRight,
    ChevronLeft,
    Office,
    Game,
    Code,
    Pen,
    Moon,
}

const STROKE: f32 = 1.5;

pub(super) fn icon(kind: Icon, color: u32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let scale = w.min(h) / 20.;
            if scale <= 0. {
                return;
            }
            let origin = bounds.origin + p((w - 20. * scale) * 0.5, (h - 20. * scale) * 0.5);
            let style = StrokeOptions::default()
                .with_line_width(STROKE * scale)
                .with_miter_limit(2.);
            let mut pen = Pen {
                path: PathBuilder::default().with_style(PathStyle::Stroke(style)),
                dots: None,
            };
            pen.draw(kind);
            for mut builder in [Some(pen.path), pen.dots].into_iter().flatten() {
                builder.scale(scale);
                builder.translate(origin);
                if let Ok(path) = builder.build() {
                    window.paint_path(path, rgb(color));
                }
            }
        },
    )
    .size_full()
}

fn p(x: f32, y: f32) -> Point<Pixels> {
    point(px(x), px(y))
}

fn circle(path: &mut PathBuilder, x: f32, y: f32, radius: f32) {
    let r = p(radius, radius);
    path.move_to(p(x - radius, y));
    path.arc_to(r, px(0.), false, true, p(x + radius, y));
    path.arc_to(r, px(0.), false, true, p(x - radius, y));
    path.close();
}

struct Pen {
    path: PathBuilder,
    dots: Option<PathBuilder>,
}

impl Pen {
    fn dot(&mut self, x: f32, y: f32, radius: f32) {
        circle(
            self.dots.get_or_insert_with(PathBuilder::fill),
            x,
            y,
            radius,
        );
    }

    // GPUI exposes flat stroke caps. Batch round ends with any filled dots.
    fn line(&mut self, points: &[(f32, f32)]) {
        let (x, y) = points[0];
        self.dot(x, y, STROKE * 0.5);
        self.path.move_to(p(x, y));
        for &(x, y) in &points[1..] {
            self.path.line_to(p(x, y));
        }
        let (x, y) = points[points.len() - 1];
        self.dot(x, y, STROKE * 0.5);
    }

    fn rect(&mut self, x: f32, y: f32, right: f32, bottom: f32, r: f32) {
        self.path.move_to(p(x + r, y));
        self.path.line_to(p(right - r, y));
        self.path.curve_to(p(right, y + r), p(right, y));
        self.path.line_to(p(right, bottom - r));
        self.path.curve_to(p(right - r, bottom), p(right, bottom));
        self.path.line_to(p(x + r, bottom));
        self.path.curve_to(p(x, bottom - r), p(x, bottom));
        self.path.line_to(p(x, y + r));
        self.path.curve_to(p(x + r, y), p(x, y));
        self.path.close();
    }

    fn draw(&mut self, kind: Icon) {
        match kind {
            Icon::Office => {
                self.rect(2., 6., 18., 16.5, 2.);
                self.line(&[(7., 5.5), (7., 3.5), (13., 3.5), (13., 5.5)]);
                self.line(&[(2., 9.), (7., 11.), (13., 11.), (18., 9.)]);
                self.line(&[(10., 10.), (10., 12.)]);
            }
            Icon::Game => {
                self.path.move_to(p(6., 5.));
                self.path.line_to(p(14., 5.));
                self.path.curve_to(p(17.5, 8.), p(17., 5.));
                self.path.line_to(p(18.5, 14.));
                self.path.curve_to(p(15., 15.), p(18., 18.));
                self.path.line_to(p(12.5, 12.5));
                self.path.line_to(p(7.5, 12.5));
                self.path.line_to(p(5., 15.));
                self.path.curve_to(p(1.5, 14.), p(2., 18.));
                self.path.line_to(p(2.5, 8.));
                self.path.curve_to(p(6., 5.), p(3., 5.));
                self.line(&[(5., 9.), (8., 9.)]);
                self.line(&[(6.5, 7.5), (6.5, 10.5)]);
                self.dot(12.5, 9.8, 0.9);
                self.dot(14.7, 8., 0.9);
            }
            Icon::Code => {
                self.line(&[(5.5, 6.), (1.5, 10.), (5.5, 14.)]);
                self.line(&[(14.5, 6.), (18.5, 10.), (14.5, 14.)]);
                self.line(&[(12., 3.), (8., 17.)]);
            }
            Icon::Pen => {
                self.line(&[
                    (3., 17.),
                    (4., 12.),
                    (14., 2.),
                    (18., 6.),
                    (8., 16.),
                    (3., 17.),
                ]);
                self.line(&[(11.5, 4.5), (15.5, 8.5)]);
            }
            Icon::Moon => {
                self.path.move_to(p(9., 2.5));
                self.path
                    .arc_to(p(7.6, 7.6), px(0.), true, false, p(17.5, 11.));
                self.path
                    .arc_to(p(6.5, 6.5), px(0.), false, true, p(9., 2.5));
                self.path.close();
            }
            Icon::Clock => {
                circle(&mut self.path, 10., 10., 7.5);
                self.line(&[(10., 5.5), (10., 10.), (13.2, 12.)]);
            }
            Icon::Memory => {
                self.rect(2., 4.5, 18., 13.5, 1.5);
                for x in [6., 10., 14.] {
                    self.line(&[(x, 7.5), (x, 10.5)]);
                }
                for x in [4., 7., 10., 13., 16.] {
                    self.line(&[(x, 13.5), (x, 15.5)]);
                }
            }
            Icon::Board => {
                self.rect(2.5, 2.5, 17.5, 17.5, 2.);
                self.rect(5.5, 5.5, 10.5, 10.5, 1.);
                self.line(&[(14., 5.5), (14., 10.5)]);
                self.line(&[(5.5, 14.), (14., 14.)]);
            }
            Icon::Cpu => {
                self.rect(4.5, 4.5, 15.5, 15.5, 2.);
                self.rect(7.5, 7.5, 12.5, 12.5, 1.);
                for i in [7., 10., 13.] {
                    self.line(&[(i, 2.), (i, 4.5)]);
                    self.line(&[(i, 15.5), (i, 18.)]);
                    self.line(&[(2., i), (4.5, i)]);
                    self.line(&[(15.5, i), (18., i)]);
                }
            }
            Icon::Gpu => {
                self.line(&[(1.5, 3.), (3.5, 3.), (3.5, 17.)]);
                self.rect(3.5, 4.5, 18., 14.5, 1.5);
                circle(&mut self.path, 9., 9.5, 2.5);
                for y in [8., 11.] {
                    self.line(&[(14., y), (15.5, y)]);
                }
                self.line(&[(7., 16.8), (13., 16.8)]);
            }
            Icon::Disk => {
                self.rect(2., 10., 18., 16.5, 2.);
                self.line(&[(2.2, 11.), (5., 3.5), (15., 3.5), (17.8, 11.)]);
                self.dot(5., 13.25, 0.9);
                self.line(&[(12., 13.25), (15., 13.25)]);
            }
            Icon::Power => {
                self.path.move_to(p(11.5, 1.8));
                for (x, y) in [(3.5, 11.), (9.5, 11.), (8.5, 18.2), (16.5, 9.), (10.5, 9.)] {
                    self.path.line_to(p(x, y));
                }
                self.path.close();
            }
            Icon::Network => {
                for (x, y) in [(2., 7.3), (4.6, 10.2), (7.2, 13.)] {
                    self.path.move_to(p(x, y));
                    self.path
                        .curve_to(p(20. - x, y), p(10., y - (10. - x) * 0.8));
                    self.dot(x, y, STROKE * 0.5);
                    self.dot(20. - x, y, STROKE * 0.5);
                }
                self.dot(10., 15.8, 1.1);
            }
            Icon::Settings => {
                for tooth in 0..6 {
                    for (angle, radius) in [(-18., 6.4), (-10., 8.1), (10., 8.1), (18., 6.4)] {
                        let (sin, cos) = (tooth as f32 * 60. + angle).to_radians().sin_cos();
                        let v = p(10. + sin * radius, 10. - cos * radius);
                        if tooth == 0 && angle == -18. {
                            self.path.move_to(v);
                        } else {
                            self.path.line_to(v);
                        }
                    }
                }
                self.path.close();
                circle(&mut self.path, 10., 10., 2.6);
            }
            Icon::Processes => {
                for y in [5., 10., 15.] {
                    self.dot(3.5, y, 1.1);
                    self.line(&[(7.5, y), (17., y)]);
                }
            }
            Icon::Back => {
                self.line(&[(9., 4.), (3., 10.), (9., 16.)]);
                self.line(&[(3., 10.), (17., 10.)]);
            }
            Icon::Plus => {
                self.line(&[(4., 10.), (16., 10.)]);
                self.line(&[(10., 4.), (10., 16.)]);
            }
            Icon::Grip => {
                for x in [7., 13.] {
                    for y in [4., 10., 16.] {
                        self.dot(x, y, 1.6);
                    }
                }
            }
            Icon::Down => {
                self.line(&[(4.5, 11.5), (10., 17.), (15.5, 11.5)]);
                self.line(&[(10., 3.), (10., 17.)]);
            }
            Icon::Remove => self.line(&[(4., 10.), (16., 10.)]),
            Icon::Check => self.line(&[(3.5, 10.), (8., 14.5), (16.5, 5.5)]),
            Icon::ChevronRight => self.line(&[(8., 5.), (13., 10.), (8., 15.)]),
            Icon::ChevronLeft => self.line(&[(12., 5.), (7., 10.), (12., 15.)]),
        }
    }
}

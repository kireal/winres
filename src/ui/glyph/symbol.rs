//! Single-ink symbols for the smooth themes. A 20-unit grid centered on the
//! origin keeps opposing controls symmetric, including at fractional scales.
use super::Glyph;
use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};

pub(super) fn paint(glyph: Glyph, p: &Painter, center: Pos2, size: f32, ink: Color32) {
    let unit = size / 20.;
    let stroke = Stroke::new((1.55 * unit).max(1.15), ink);
    let at = |(x, y): (i8, i8)| center + vec2(x as f32, y as f32) * unit;
    let points = |xy: &[(i8, i8)]| xy.iter().copied().map(at).collect::<Vec<_>>();
    let line = |a, b| {
        p.line_segment([at(a), at(b)], stroke);
    };
    let path = |xy: &[(i8, i8)]| {
        p.line(points(xy), stroke);
    };
    let outline = |xy: &[(i8, i8)]| {
        p.add(Shape::closed_line(points(xy), stroke));
    };
    let frame = |a, b, radius: f32| {
        let rect = Rect::from_min_max(at(a), at(b));
        p.rect_stroke(rect, radius * unit, stroke, StrokeKind::Middle);
    };
    let dot = |xy| {
        p.circle_filled(at(xy), stroke.width * 0.8, ink);
    };
    // egui strokes circles outward. Specify the outer radius to keep small
    // rings clear of their neighbors even at the minimum stroke width.
    let ring = |xy, radius: f32| {
        p.circle_stroke(at(xy), radius * unit - stroke.width, stroke);
    };

    match glyph {
        Glyph::Minimize => line((-8, 0), (8, 0)),
        Glyph::Maximize => frame((-8, -8), (8, 8), 1.5),
        Glyph::Restore => {
            frame((-8, -4), (4, 8), 1.);
            path(&[(-4, -7), (-4, -8), (8, -8), (8, 4), (7, 4)]);
        }
        Glyph::Cpu => {
            frame((-6, -6), (6, 6), 2.);
            if size >= 14. {
                frame((-3, -3), (3, 3), 1.);
            } else {
                p.rect_filled(Rect::from_min_max(at((-2, -2)), at((2, 2))), 0, ink);
            }
            for i in [-4, 0, 4] {
                for side in [-1, 1] {
                    line((i, side * 6), (i, side * 9));
                    line((side * 6, i), (side * 9, i));
                }
            }
        }
        Glyph::Gpu => {
            frame((-8, -6), (9, 5), 2.);
            for x in [-3, 4] {
                ring((x, 0), 2.95);
            }
            line((-8, -8), (-8, 8));
            line((-5, 8), (3, 8));
        }
        Glyph::Ram => {
            frame((-9, -6), (9, 4), 2.);
            for x in [-5, 0, 5] {
                line((x, -3), (x, 1));
            }
            for x in [-6, -2, 2, 6] {
                line((x, 4), (x, 7));
            }
        }
        Glyph::Bolt => outline(&[
            (2, -8),
            (3, -8),
            (1, -1),
            (7, -1),
            (-2, 8),
            (-3, 8),
            (-1, 1),
            (-7, 1),
        ]),
        Glyph::Network => {
            ring((0, 0), 9.5);
            p.add(Shape::ellipse_stroke(center, vec2(3., 8.) * unit, stroke));
            line((-8, 0), (8, 0));
        }
        Glyph::Drive => {
            frame((-9, 0), (9, 7), 2.);
            path(&[(-9, 2), (-6, -7), (6, -7), (9, 2)]);
            dot((5, 4));
            line((-6, 4), (-2, 4));
        }
        Glyph::Task => {
            frame((-9, -7), (9, 7), 2.5);
            path(&[(-5, -3), (-2, 0), (-5, 3)]);
            line((0, 3), (5, 3));
        }
        Glyph::Tree => {
            line((-6, -8), (-6, 6));
            for y in [-2, 6] {
                line((-6, y), (1, y));
                frame((1, y - 2), (8, y + 2), 1.);
            }
        }
        Glyph::Container => {
            outline(&[(0, -9), (8, -5), (8, 5), (0, 9), (-8, 5), (-8, -5)]);
            path(&[(-8, -5), (0, -1), (8, -5)]);
            line((0, -1), (0, 9));
        }
        Glyph::Swarm => {
            frame((-3, -8), (3, -3), 1.);
            line((0, -3), (0, 0));
            path(&[(-6, 3), (-6, 0), (6, 0), (6, 3)]);
            for x in [-6, 6] {
                frame((x - 3, 3), (x + 3, 8), 1.);
            }
        }
        Glyph::Plus => {
            line((-8, 0), (8, 0));
            line((0, -8), (0, 8));
        }
        Glyph::Computer => {
            frame((-9, -7), (9, 4), 2.);
            line((0, 4), (0, 8));
            line((-5, 8), (5, 8));
        }
        Glyph::Edit => {
            outline(&[(-8, 8), (-7, 3), (4, -8), (8, -4), (-3, 7)]);
            line((1, -5), (5, -1));
        }
        Glyph::Talk => {
            outline(&[
                (-5, 8),
                (-5, 5),
                (-7, 4),
                (-9, 1),
                (-9, -3),
                (-7, -6),
                (-4, -7),
                (4, -7),
                (7, -6),
                (9, -3),
                (9, 1),
                (7, 4),
                (4, 5),
                (0, 5),
            ]);
            for x in [-4, 0, 4] {
                dot((x, -1));
            }
        }
        Glyph::Send => {
            outline(&[(-7, -1), (7, -7), (1, 7), (-1, 1)]);
            line((-1, 1), (7, -7));
        }
        Glyph::App => {
            frame((-8, -8), (8, 8), 4.);
            for (x, top) in [(-4, 0), (0, -4), (4, -2)] {
                line((x, top), (x, 4));
            }
        }
        Glyph::Pause => {
            for x in [-4, 4] {
                let bar = Rect::from_min_max(at((x - 2, -8)), at((x + 2, 8)));
                p.rect_filled(bar, unit, ink);
            }
        }
        Glyph::Play => {
            p.add(Shape::convex_polygon(
                points(&[(-6, -8), (8, 0), (-6, 8)]),
                ink,
                Stroke::NONE,
            ));
        }
        Glyph::Pin => {
            outline(&[(-5, -8), (5, -8), (4, -2), (7, 2), (-7, 2), (-4, -2)]);
            line((0, 2), (0, 9));
        }
        Glyph::Settings => {
            // Repeat one tooth around the hub. Keep open space around the bore.
            let mut rim = Vec::with_capacity(32);
            for tooth in 0..8 {
                for (offset, radius) in [(-0.32, 6.5), (-0.17, 9.), (0.17, 9.), (0.32, 6.5)] {
                    let angle = tooth as f32 * std::f32::consts::FRAC_PI_4 + offset;
                    rim.push(center + vec2(angle.cos(), angle.sin()) * (unit * radius));
                }
            }
            p.add(Shape::closed_line(rim, stroke));
            ring((0, 0), 4.25);
        }
        Glyph::GearDown => path(&[(-7, -3), (0, 4), (7, -3)]),
        Glyph::Close => {
            line((-7, -7), (7, 7));
            line((7, -7), (-7, 7));
        }
        Glyph::Expand | Glyph::Shrink => {
            let (a, b) = if glyph == Glyph::Expand {
                (8, 2)
            } else {
                (2, 8)
            };
            for x in [-1, 1] {
                for y in [-1, 1] {
                    path(&[(x * b, y * a), (x * a, y * a), (x * a, y * b)]);
                }
            }
        }
        Glyph::Down | Glyph::Up => {
            let y = if glyph == Glyph::Down { 8 } else { -8 };
            line((0, -y), (0, y));
            path(&[(-7, 0), (0, y), (7, 0)]);
        }
        Glyph::Search => {
            ring((-2, -2), 7.);
            line((2, 2), (8, 8));
        }
        Glyph::Group => {
            outline(&[(0, -8), (8, -3), (0, 2), (-8, -3)]);
            path(&[(-8, 2), (0, 7), (8, 2)]);
        }
        Glyph::List => {
            for y in [-6, 0, 6] {
                dot((-7, y));
                line((-3, y), (8, y));
            }
        }
        Glyph::Time => {
            ring((0, 0), 9.5);
            path(&[(0, -5), (0, 0), (4, 2)]);
        }
        Glyph::Check => path(&[(-8, 0), (-2, 6), (8, -6)]),
        Glyph::ArrowRight | Glyph::ArrowLeft => {
            let x = if glyph == Glyph::ArrowRight { 4 } else { -4 };
            path(&[(-x, -8), (x, 0), (-x, 8)]);
        }
    }
}

//! Classic player-style meters. Columns are elapsed time, newest at right.
use super::style::{blend, field, mono, palette, rgb};
use crate::history::{MAX_INTERVAL, Series};
use eframe::egui::{Align2, Color32, Mesh, Painter, Pos2, Rect, emath::GuiRounding, pos2, vec2};

/// A small seven-segment display for the three primary percentages. Snap
/// the segments together at fractional zoom and keep the unit as real text.
pub(super) fn digits(p: &Painter, at: Pos2, value: &str, size: f32, ink: Color32) -> f32 {
    const MASKS: [u8; 10] = [0x3f, 0x06, 0x5b, 0x4f, 0x66, 0x6d, 0x7d, 0x07, 0x7f, 0x6f];
    const SEGMENTS: [(f32, f32, f32, f32); 7] = [
        (1., 0., 4., 1.),
        (5., 1., 1., 4.),
        (5., 6., 1., 4.),
        (1., 10., 4., 1.),
        (0., 6., 1., 4.),
        (0., 1., 1., 4.),
        (1., 5., 4., 1.),
    ];
    let pal = palette(p.ctx());
    let u = size * 0.05;
    let mut x = at.x + u * 2.5;
    let top = at.y - 5.5 * u;
    let mut mesh = Mesh::default();
    let ppp = p.pixels_per_point();
    let dark = blend(pal.inset, ink, 0.09);
    let mut segment = |x, y, w, h, color| {
        let r = Rect::from_min_size(pos2(x, top + y * u), vec2(w * u, h * u));
        mesh.add_colored_rect(r.round_to_pixels(ppp), color);
    };
    for c in value.bytes() {
        if c == b'.' {
            segment(x, 9.5, 1.5, 1.5, ink);
            x += u * 2.75;
        } else {
            let bits = MASKS[(c - b'0') as usize];
            for (i, (dx, y, w, h)) in SEGMENTS.into_iter().enumerate() {
                let color = if bits & (1 << i) != 0 { ink } else { dark };
                segment(x + dx * u, y, w, h, color);
            }
            x += u * 7.5;
        }
    }
    let screen = Rect::from_min_max(pos2(at.x, top - 2. * u), pos2(x + 7. * u, top + 13. * u));
    field(p, screen, pal.readout_edge, pal.inset);
    p.add(mesh);
    p.text(
        pos2(x + 2.5 * u, at.y + 2. * u),
        Align2::CENTER_CENTER,
        "%",
        mono(7. * u),
        ink,
    );
    screen.right()
}

#[derive(Clone, Copy, Default)]
struct Column {
    integral: f32,
    duration: f32,
    peak: Option<f32>,
}

impl Column {
    fn mean(self) -> f32 {
        if self.duration > 0. {
            self.integral / self.duration
        } else {
            0.
        }
    }
}

/// Match the displayed time axis, including the moving right edge. An
/// interval reading (e.g. CPU) describes the time ending at its timestamp.
/// A gauge (e.g. temperature) belongs at its timestamp, halfway between
/// the adjacent readings' areas of influence. Missing polls own no cells.
pub(super) struct Window<'a> {
    pub series: &'a Series,
    pub seconds: f32,
    pub shift: f32,
    pub interval: bool,
}

impl<'a> Window<'a> {
    fn cpu(series: &'a Series) -> Self {
        Self {
            series,
            seconds: series.seconds,
            shift: 0.,
            interval: true,
        }
    }

    /// Column coordinates grow leftward from the newest sample. A short
    /// peak can overlap two columns. The same span drives painting and hits.
    fn span(&self, i: usize, n: usize) -> Option<Span> {
        let points = &self.series.points;
        let age = points[i].0;
        let at = (age - self.shift).max(0.);
        if self.seconds <= 0. || n == 0 || at > self.seconds {
            return None;
        }
        let previous = i.checked_sub(1).map(|j| points[j]);
        let (newer, older) = if self.interval {
            let start = previous.map_or(age + self.series.leading_step, |p| p.0);
            if start - age <= MAX_INTERVAL {
                (at, (start - self.shift).max(at))
            } else {
                (at, at) // One cap for an isolated reading, no bar across sleep.
            }
        } else {
            let mid = |(stamp, _): (f32, Option<f32>)| (at + (stamp - self.shift).max(0.)) * 0.5;
            let next = points
                .get(i + 1)
                .copied()
                .filter(|p| p.1.is_some() && age - p.0 <= MAX_INTERVAL);
            let prev = previous.filter(|p| p.1.is_some() && p.0 - age <= MAX_INTERVAL);
            (next.map_or(at, mid), prev.map_or(at, mid))
        };
        // Multiply before dividing so exact boundaries stay in their own bin.
        let start = newer * n as f32 / self.seconds;
        let end = older.min(self.seconds) * n as f32 / self.seconds;
        let first = (start as usize).min(n - 1);
        let last = (end.ceil() as usize).clamp(first + 1, n);
        Some(Span {
            start,
            end,
            bins: first..last,
        })
    }

    pub(super) fn covers(&self, i: usize, area: Rect, x: f32) -> bool {
        let n = count(area);
        let fraction = (area.right() - 2. - x) / (area.width() - 4.).max(1.);
        let column = ((fraction * n as f32) as usize).min(n - 1);
        self.span(i, n)
            .is_some_and(|span| span.bins.contains(&column))
    }

    fn collect(&self, columns: &mut [Column], shown: impl Fn(usize, f32) -> f32) {
        for (i, &(_, value)) in self.series.points.iter().enumerate() {
            let Some(value) = value else { continue };
            let Some(span) = self.span(i, columns.len()) else {
                continue;
            };
            let value = shown(i, value);
            for bin in span.bins {
                let col = &mut columns[bin];
                let x = bin as f32;
                let weight = (span.end.min(x + 1.) - span.start.max(x)).max(0.);
                col.integral += weight * value;
                col.duration += weight;
                col.peak = Some(col.peak.unwrap_or_default().max(value));
            }
        }
    }
}

const MAX_COLUMNS: usize = 176;
const MAX_ROWS: usize = 56;

fn count(area: Rect) -> usize {
    ((area.width() - 4.) / 5.5)
        .round()
        .clamp(1., MAX_COLUMNS as f32) as usize
}

struct Span {
    start: f32,
    end: f32,
    bins: std::ops::Range<usize>,
}

pub(super) fn peak_color(ink: Color32) -> Color32 {
    blend(ink, Color32::WHITE, 0.21)
}

/// One cached mesh per trace. Keep the peak at its unquantized height so
/// small changes in, for instance, memory use survive the discrete steps.
pub(super) fn levels(
    area: Rect,
    ppp: f32,
    ink: Color32,
    invert: bool,
    window: Window<'_>,
    shown: impl Fn(usize, f32) -> f32,
) -> Mesh {
    let mut mesh = Mesh::default();
    let r = area.shrink2(vec2(2., 1.5));
    let gap = 0.75_f32.round_to_pixels(ppp).max(1. / ppp);
    let cap = 1.5_f32.round_to_pixels(ppp).max(1. / ppp);
    let height = r.height() - cap;
    if r.width() < gap * 2. || height < 2. * (gap + 1. / ppp) {
        return mesh;
    }
    let n = count(area);
    let mut columns = [Column::default(); MAX_COLUMNS];
    let columns = &mut columns[..n];
    window.collect(columns, shown);
    let rows = (height / 3.15_f32.max(gap + 1. / ppp))
        .floor()
        .clamp(2., MAX_ROWS as f32) as usize;
    let dx = r.width() / n as f32;
    let dy = height / rows as f32;
    let highlight = peak_color(ink);
    let mut colors = [Color32::TRANSPARENT; MAX_ROWS];
    for (i, col) in colors.iter_mut().take(rows).enumerate() {
        let fraction = i as f32 / (rows - 1) as f32;
        *col = blend(rgb(0x07090d), ink, 0.30 + 0.70 * fraction);
    }

    mesh.reserve_vertices(4 * n * (rows + 1));
    mesh.reserve_triangles(2 * n * (rows + 1));
    for (i, col) in columns.iter().rev().enumerate() {
        let x = r.left() + i as f32 * dx + gap * 0.5;
        let mut led = |offset: f32, h: f32, color| {
            let y = if invert {
                r.top() + offset
            } else {
                r.bottom() - offset - h
            };
            let cell = Rect::from_min_size(pos2(x, y), vec2(dx - gap, h));
            mesh.add_colored_rect(cell.round_to_pixels(ppp), color);
        };
        let lit = (col.mean() * rows as f32).floor() as usize;
        for (j, &color) in colors.iter().take(rows).enumerate() {
            led(
                j as f32 * dy,
                dy - gap,
                if j < lit { color } else { rgb(0x10141a) },
            );
        }
        if let Some(peak) = col.peak {
            led(peak.clamp(0., 1.) * height, cap, highlight);
        }
    }
    mesh
}

pub(super) fn paint(p: &Painter, r: Rect, series: &Series) {
    if r.width() < 72. || r.height() < 26. || !p.is_visible() {
        return;
    }
    let p = p.with_clip_rect(r);
    let ppp = p.pixels_per_point();
    let r = r.round_to_pixels(ppp);
    let tall = r.height() >= 36. && r.width() >= 96.;
    let label = if tall {
        50.
    } else if r.width() >= 166. {
        80.
    } else {
        34.
    };
    let plot = r.shrink2(vec2(7., 6.)).with_min_x(r.left() + label + 8.);
    // Even on a compact, non-Retina display, leave at least one physical
    // pixel each for the LED and its gap, plus space for peaks at full scale.
    let gap = 1.0_f32.round_to_pixels(ppp).max(1. / ppp);
    let height = plot.height() - 2. * gap;
    let rows = (height / (gap + 1. / ppp).max(2.8)).floor().clamp(2., 16.) as usize;
    let mut columns = [Column::default(); 120];
    let n = (plot.width() / 6.).round().clamp(4., columns.len() as f32) as usize;
    let columns = &mut columns[..n];
    Window::cpu(series).collect(columns, |_, v| v);
    let top = super::chart::load_scale(series.stats.max);

    let mut mesh = Mesh::default();
    let quads = n * (rows + 1) + 16;
    mesh.reserve_vertices(quads * 4);
    mesh.reserve_triangles(quads * 2);
    let mut quad = |rect: Rect, color| {
        mesh.add_colored_rect(rect.round_to_pixels(ppp), rgb(color));
    };
    // Raised blue-steel lip around a recessed black display.
    quad(r, 0x100f1d);
    quad(Rect::from_min_max(r.min, r.max - vec2(1., 1.)), 0x999bad);
    quad(r.shrink(1.), 0x48495e);
    quad(r.shrink(2.), 0x777b90);
    quad(
        Rect::from_min_max(r.shrink(2.).min, r.shrink(3.).max),
        0x14131b,
    );
    quad(r.shrink(4.), 0x040605);
    let divider = r.left() + label + 3.;
    quad(
        Rect::from_min_max(pos2(divider, plot.top()), pos2(divider + 1., plot.bottom())),
        0x383a42,
    );

    // A single mesh keeps the LED grid crisp even at fractional display scales.
    let leds = [
        0x16bc25, 0x24d81e, 0x4ae915, 0x72f512, 0x9ff918, 0xc2fc18, 0xe5f91a, 0xffdc14, 0xffab16,
        0xff741b, 0xff481f, 0xff2723,
    ];
    let dx = plot.width() / n as f32;
    let dy = height / rows as f32;
    let dot_inset = ((dx - gap) * 0.20)
        .round_to_pixels(ppp)
        .min((dx - gap - 1. / ppp) / 2.);
    for (i, col) in columns.iter().rev().enumerate() {
        let x = plot.left() + dx * i as f32;
        let lit = (col.mean() / top * rows as f32).round() as usize;
        for j in 0..rows {
            let color = if j < lit {
                leds[j * (leds.len() - 1) / (rows - 1)]
            } else {
                0x101410
            };
            let y = plot.bottom() - j as f32 * dy;
            quad(
                Rect::from_min_max(pos2(x, y - dy + gap), pos2(x + dx - gap, y)),
                color,
            );
        }
        if let Some(peak) = col.peak {
            let level = (peak / top * rows as f32).round().min(rows as f32);
            let y = plot.bottom() - level * dy;
            quad(
                Rect::from_min_max(
                    pos2(x + dot_inset, y - gap),
                    pos2(x + dx - gap - dot_inset, y),
                ),
                0xe5f1ec,
            );
        }
    }
    p.add(mesh);

    let label_x = r.left() + label * 0.5 + 3.;
    let y = r.center().y;
    let empty = columns.iter().all(|col| col.peak.is_none());
    let range = if empty {
        "—".into()
    } else {
        format!("0–{top:.0}%")
    };
    let text = |x, y, s: &str, size, color| {
        p.text(pos2(x, y), Align2::CENTER_CENTER, s, mono(size), rgb(color));
    };
    if tall {
        text(label_x, y - 6., "CPU", 12., 0xffc861);
        text(label_x, y + 7., &range, 10., 0xc1c6ce);
    } else {
        text(r.left() + 20., y, "CPU", 11., 0xffc861);
        if label >= 80. {
            text(r.left() + 57., y, &range, 10., 0xc1c6ce);
        }
    }
    if empty {
        text(
            plot.center().x,
            y,
            if plot.width() >= 60. {
                "NO DATA"
            } else {
                "—"
            },
            11.,
            0x91a291,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_weight_time_and_retain_short_peaks() {
        let series = Series {
            seconds: 6.,
            points: vec![(7., Some(99.)), (1., Some(12.)), (0., Some(90.))],
            ..Default::default()
        };
        let mut bars = [Column::default(); 2];
        Window::cpu(&series).collect(&mut bars, |_, v| v);
        assert_eq!(bars[1].peak, Some(12.));
        assert_eq!(bars[0].peak, Some(90.));
        assert!((bars[0].integral / bars[0].duration - 38.).abs() < 0.001);
    }

    #[test]
    fn missing_polls_and_pauses_stay_dark_while_zero_is_observed() {
        let series = Series {
            seconds: 12.,
            points: vec![(12., None), (11., Some(0.)), (10., None), (0., Some(50.))],
            ..Default::default()
        };
        let mut bars = [Column::default(); 12];
        Window::cpu(&series).collect(&mut bars, |_, v| v);
        assert_eq!(bars[11].peak, Some(0.));
        assert!(bars[1..11].iter().all(|col| col.peak.is_none()));
        assert_eq!(bars[0].peak, Some(50.));
        assert_eq!(bars[0].duration, 0.);
    }

    #[test]
    fn gauges_share_time_between_valid_neighbors_only() {
        let series = Series {
            seconds: 10.,
            points: vec![
                (10., Some(0.)),
                (6., Some(60.)),
                (5., None),
                (2., Some(20.)),
                (0., Some(40.)),
            ],
            ..Default::default()
        };
        let gauge = Window {
            interval: false,
            ..Window::cpu(&series)
        };
        let mut bars = [Column::default(); 10];
        gauge.collect(&mut bars, |_, v| v / 100.);
        assert_eq!(bars[0].mean(), 0.4);
        assert_eq!(bars[1].mean(), 0.2);
        assert!(bars[2..6].iter().all(|c| c.peak.is_none()));
        assert!(bars[6..8].iter().all(|c| c.mean() == 0.6));
        assert!(bars[8..].iter().all(|c| c.peak == Some(0.)));
    }

    #[test]
    fn interval_opens_from_the_right_as_the_time_axis_moves() {
        let series = Series {
            seconds: 6.,
            points: vec![(6., None), (2., Some(0.4)), (0., Some(0.8))],
            ..Default::default()
        };
        let mut bars = [Column::default(); 5];
        Window {
            seconds: 5.,
            shift: 1.,
            ..Window::cpu(&series)
        }
        .collect(&mut bars, |_, v| v);
        assert_eq!(bars[0].mean(), 0.8);
        assert!(bars[1..].iter().all(|c| c.peak == Some(0.4)));
        assert!(bars.iter().all(|c| c.duration == 1.));
    }

    #[test]
    fn mirrored_cells_fit_at_fractional_zoom_and_peak_at_both_extremes() {
        let series = Series {
            seconds: 20.,
            points: vec![(20., None), (19., Some(0.)), (1., None), (0., Some(1.))],
            ..Default::default()
        };
        let area = Rect::from_min_size(pos2(3.2, 5.4), vec2(114., 64.));
        let ink = rgb(0x42cdff);
        let high = peak_color(ink);
        for ppp in [0.75, 1., 1.5, 2.] {
            for invert in [false, true] {
                let mesh = levels(area, ppp, ink, invert, Window::cpu(&series), |_, v| v);
                let mut ticks = Vec::new();
                let (quads, extra) = mesh.vertices.as_chunks::<4>();
                assert!(extra.is_empty());
                for quad in quads {
                    let cell = Rect::from_two_pos(quad[0].pos, quad[3].pos);
                    assert!(area.contains_rect(cell) && cell.is_positive());
                    if quad[0].color == high {
                        ticks.push(cell.center());
                    }
                }
                assert_eq!(ticks.len(), 2, "no caps in the gap");
                assert!(ticks[0].x < area.left() + 6. && ticks[1].x > area.right() - 6.);
                assert_eq!(ticks[1].y > ticks[0].y, invert);
                assert!((ticks[0].y - ticks[1].y).abs() > area.height() - 6.);
            }
        }
        let tiny = Rect::from_min_size(area.min, vec2(8., 3.));
        assert!(levels(tiny, 1., ink, false, Window::cpu(&series), |_, v| v).is_empty());
    }
}

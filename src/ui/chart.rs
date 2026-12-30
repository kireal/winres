//! Shared time axis and inspection for curves and LED levels.
//! A missed reading interrupts measurement and hit testing in both styles.
pub(super) mod marker;
use super::{analyzer, format, glyph::Glyph, style::*, theme::GraphStyle};
use crate::history::{History, MAX_INTERVAL, Metric, Series, Stats};
use eframe::egui::{
    epaint::{PathStroke, tessellator::Path},
    *,
};
use std::sync::Arc;

#[derive(Clone)]
pub struct Trace {
    pub name: &'static str,
    pub metric: Metric,
    pub color: Color32,
    pub data: Arc<Series>,
    tween: f32,
    scope: marker::Scope,
}
impl Trace {
    pub fn new(
        h: &History,
        seconds: u64,
        name: &'static str,
        metric: Metric,
        color: Color32,
        tween: f32,
    ) -> Self {
        Self {
            name,
            metric,
            color,
            data: h.series(metric, seconds),
            scope: marker::Scope::Local,
            tween,
        }
    }
    pub(super) fn scope(mut self, scope: marker::Scope) -> Self {
        self.scope = scope;
        self
    }
    pub fn stats(&self) -> Stats {
        self.data.stats
    }
}

// Frequencies that stay close to zero still deserve a visible chart.
// Choose stable steps for the scale so small fluctuations don't rescale it.
pub(super) fn load_scale(high: f32) -> f32 {
    [5.0, 10.0, 20.0, 25.0, 40.0, 50.0, 75.0, 100.0]
        .into_iter()
        .find(|v| *v >= high * 1.05)
        .unwrap_or(100.0)
}

fn scale_max(traces: &[Trace]) -> f32 {
    let high = traces.iter().map(|t| t.stats().max).fold(0.0, f32::max);
    match traces[0].metric {
        Metric::Cpu | Metric::Gpu(_) => load_scale(high),
        Metric::Memory | Metric::Vram(_) | Metric::Commit => 100.0,
        Metric::CpuTemp => (high / 10.).ceil().max(10.) * 10.,
        Metric::CpuPower | Metric::GpuPower | Metric::Power(_) => {
            ((high * 1.10 / 10.0).ceil() * 10.0).max(10.0)
        }
        _ => {
            let y = (high * 1.1).max(1024.0);
            // Rounded binary increments, two intermediate steps per octave.
            let unit = 2f32.powi(y.log2().floor() as i32);
            ((y / unit * 4.0).ceil() * 0.25) * unit
        }
    }
}

fn ordinate(r: Rect, value: f32, top: f32, invert: bool) -> f32 {
    let intensity = (value / top).clamp(0.0, 1.0);
    let h = (r.height() - 4.0) * intensity;
    if invert {
        r.top() + h + 1.5
    } else {
        r.bottom() - h - 1.5
    }
}
fn x_pos(r: Rect, age: f32, seconds: f32) -> f32 {
    // Leave offscreen points at their true position. Clamping two points to
    // the same x bends the cubic and creates a vertical line at the left edge.
    r.right() - 2.0 - (r.width() - 4.0) * age / seconds
}
fn age_at(r: Rect, x: f32, seconds: f32) -> f32 {
    seconds * ((r.right() - 2.0 - x) / (r.width() - 4.0)).clamp(0.0, 1.0)
}
fn region(r: Rect, mirrored: bool, index: usize) -> Rect {
    if !mirrored {
        return r;
    }
    let mid = r.center().y.round();
    if index == 0 {
        r.with_max_y(mid)
    } else {
        r.with_min_y(mid)
    }
}

/// The visible path represents measured intervals. Put a rate at the
/// midpoint of its interval, with the newest plateau extending to Now.
/// A temperature, power or memory reading uses its own timestamp.
fn rate_metric(metric: Metric) -> bool {
    matches!(
        metric,
        Metric::Cpu
            | Metric::Gpu(_)
            | Metric::Download
            | Metric::Upload
            | Metric::Read
            | Metric::Write
    )
}

fn display_age(metric: Metric, points: &[(f32, Option<f32>)], i: usize) -> f32 {
    let end = points[i].0;
    if i > 0 && rate_metric(metric) {
        let delta = points[i - 1].0 - end;
        if delta <= MAX_INTERVAL {
            return end + delta * 0.5;
        }
    }
    end
}

/// Both the mesh and pointer inspection use the same animated time axis.
/// When a new observation arrives, older observations move left while the
/// latest interval opens up from the right edge.
struct Timeline<'a> {
    trace: &'a Trace,
    seconds: f32,
    step: f32,
    shift: f32,
}

impl<'a> Timeline<'a> {
    fn new(trace: &'a Trace) -> Self {
        let data = &trace.data;
        let step = data
            .points
            .iter()
            .rev()
            .nth(1)
            .map(|p| p.0)
            .filter(|&dt| dt <= MAX_INTERVAL)
            .unwrap_or_default();
        let seconds = if step > 0.0 {
            lerp(data.previous_seconds..=data.seconds, trace.tween)
        } else {
            data.seconds
        };
        Self {
            trace,
            seconds,
            step,
            shift: step * (1.0 - trace.tween),
        }
    }

    fn window(&self) -> analyzer::Window<'_> {
        analyzer::Window {
            series: &self.trace.data,
            seconds: self.seconds,
            shift: self.shift,
            interval: rate_metric(self.trace.metric),
        }
    }

    fn age(&self, i: usize) -> f32 {
        let points = &self.trace.data.points;
        let mut age = display_age(self.trace.metric, points, i);
        if i == 0 && rate_metric(self.trace.metric) {
            age += self.trace.data.leading_step * 0.5;
        }
        if i + 1 == points.len() {
            age * self.trace.tween
        } else {
            age - self.shift
        }
    }

    /// At the beginning of a run a valid rate covers the whole interval
    /// following a baseline. Do not extend it backwards over a sleep gap.
    fn start_age(&self, i: usize) -> Option<f32> {
        let points = &self.trace.data.points;
        let prev = points.get(i.checked_sub(1)?)?.0;
        (rate_metric(self.trace.metric) && prev - points[i].0 <= MAX_INTERVAL)
            .then_some(prev - self.shift)
    }

    fn nearest(&self, age: f32, tolerance: f32) -> Option<usize> {
        let points = &self.trace.data.points;
        // Ages are decreasing. Only the two bracketing samples can own this
        // location. Never jump over an unavailable sample to find a reading.
        // A clip guard can land exactly on the left edge on the first frame.
        // Keep it as a neighbour, never as the only candidate at that edge.
        let first = usize::from(
            points
                .first()
                .is_some_and(|p| p.0 > self.trace.data.seconds),
        );
        let (mut lo, mut hi) = (first, points.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.age(mid) > age {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        [lo.checked_sub(1), (lo < points.len()).then_some(lo)]
            .into_iter()
            .flatten()
            .filter(|&i| {
                let (at, value) = points[i];
                let center = self.age(i);
                if i < first || value.is_none() || !(0.0..=self.seconds).contains(&center) {
                    return false;
                }
                // Snap as far as the connected neighbour in the cursor's
                // direction. This adapts to 0.5–5 s cadences and changes of
                // speed. Inside a gap only the endpoint marker is hittable.
                if age > center {
                    let left = if i > 0
                        && points[i - 1].1.is_some()
                        && points[i - 1].0 - at <= MAX_INTERVAL
                    {
                        self.age(i - 1)
                    } else {
                        self.start_age(i).unwrap_or(center)
                    };
                    age <= left + tolerance
                } else {
                    let right = match points.get(i + 1) {
                        None => 0.0,
                        Some((next, Some(_))) if at - next <= MAX_INTERVAL => self.age(i + 1),
                        _ => center,
                    };
                    age >= right - tolerance
                }
            })
            .min_by(|&a, &b| {
                (self.age(a) - age)
                    .abs()
                    .total_cmp(&(self.age(b) - age).abs())
            })
    }
}

fn slope(a: Pos2, b: Pos2) -> f32 {
    let dx = b.x - a.x;
    if dx <= 0.0001 { 0.0 } else { (b.y - a.y) / dx }
}
fn tangent(a: f32, b: f32) -> f32 {
    // Harmonic mean keeps both endpoint derivatives below twice the
    // corresponding secant. A reversal is always a horizontal tangent.
    if a * b <= 0.0 {
        0.0
    } else {
        2.0 * a * b / (a + b)
    }
}
fn cubic(a: Pos2, b: Pos2, left: f32, right: f32, t: f32) -> Pos2 {
    let dx = b.x - a.x;
    let u = 1.0 - t;
    let y = a.y + (b.y - a.y) * t * t * (3.0 - 2.0 * t) + dx * t * u * (left * u - right * t);
    pos2(a.x + dx * t, y.clamp(a.y.min(b.y), a.y.max(b.y)))
}

/// Keep the two extrema of each physical pixel column in time order, plus
/// the endpoints of each run and of long intervals between readings.
fn thin(points: &mut Vec<Pos2>, ppp: f32) {
    if points.len() < 4 {
        return;
    }
    let mut read = 0;
    let mut write = 0;
    while read < points.len() {
        let column = (points[read].x * ppp).floor();
        let (mut low, mut high) = (read, read);
        let first = read;
        read += 1;
        while read < points.len() && (points[read].x * ppp).floor() == column {
            if points[read].y < points[low].y {
                low = read;
            }
            if points[read].y > points[high].y {
                high = read;
            }
            read += 1;
        }
        // A flat plateau may already have been reduced to its endpoints.
        // Do not turn it into a slope between two distant, noisy columns.
        let head = first == 0 || (points[first].x - points[first - 1].x) * ppp > 1.0;
        let tail = read == points.len() || (points[read].x - points[read - 1].x) * ppp > 1.0;
        let (a, b) = (low.min(high), low.max(high));
        if head && first != a {
            points[write] = points[first];
            write += 1;
        }
        points[write] = points[a];
        write += 1;
        if a != b {
            points[write] = points[b];
            write += 1;
        }
        if tail && read - 1 != b {
            points[write] = points[read - 1];
            write += 1;
        }
    }
    points.truncate(write);
}

fn interpolate(samples: &[Pos2], curve: &mut Vec<Pos2>) {
    curve.clear();
    if samples.is_empty() {
        return;
    }
    curve.push(samples[0]);
    let mut left = 0.0;
    for (i, pair) in samples.windows(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        let dx = b.x - a.x;
        let right = samples
            .get(i + 2)
            .map_or(0.0, |&c| tangent(slope(a, b), slope(b, c)));
        if dx > 1.3 && (a.y - b.y).abs() > 0.25 {
            // Resolve steep corners at subpixel scale. Do not oversample
            // flat lines or intervals already smaller than a screen pixel.
            let steps = ((dx * 0.38 + (a.y - b.y).abs().sqrt() * 0.7).ceil() as usize).clamp(3, 36);
            for j in 1..steps {
                curve.push(cubic(a, b, left, right, j as f32 / steps as f32));
            }
        }
        curve.push(b);
        left = right;
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
enum TraceStyle {
    Line,
    Area,
    Levels,
}

impl TraceStyle {
    fn for_series(graphs: GraphStyle, mirrored: bool, count: usize, index: usize) -> Self {
        if count > 1 && !mirrored {
            // Overlays always keep curves. Fill only the first reading.
            return if index == 0 { Self::Area } else { Self::Line };
        }
        match graphs {
            GraphStyle::Curve => Self::Area,
            GraphStyle::Levels => Self::Levels,
        }
    }

    fn columns(self) -> bool {
        self == Self::Levels
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Plot {
    bright: Color32,
    area: Rect,
    scale: f32,
    previous_scale: f32,
    ppp: f32,
    invert: bool,
    style: TraceStyle,
    color: Color32,
}

impl Plot {
    /// The closest timestamp may miss a spike when many readings share one
    /// pixel or column. Check only the connected readings that contribute
    /// to that pixel or column, never across a missing value.
    fn hit(self, trace: &Trace, cursor: Pos2) -> Option<(usize, Pos2)> {
        let timeline = Timeline::new(trace);
        let age = age_at(self.area, cursor.x, timeline.seconds);
        // At the fastest cadence a missed interval is 0.5 s. Keep the
        // middle of that hole clear of both columns' snap targets.
        let limit = if self.style.columns() { 0.125 } else { 0.25 };
        let tolerance = (2.0 * timeline.seconds / (self.area.width() - 4.0)).min(limit);
        let index = timeline.nearest(age, tolerance)?;
        let points = &trace.data.points;
        let mut hit = (index, self.position(&timeline, index, points[index].1?));
        let mut distance = (hit.1.y - cursor.y).abs().min(5.0);
        for direction in [-1, 1] {
            let mut at = index;
            while let Some(i) = at.checked_add_signed(direction)
                && let Some(&(stamp, Some(v))) = points.get(i)
                && (points[at].0 - stamp).abs() <= MAX_INTERVAL
                && stamp <= trace.data.seconds
            {
                let pt = self.position(&timeline, i, v);
                let outside = if self.style.columns() {
                    !timeline.window().covers(i, self.area, cursor.x)
                } else {
                    (pt.x - cursor.x).abs() * self.ppp > 1.0
                };
                if outside || pt.x < self.area.left() + 2.0 {
                    break;
                }
                let dy = (pt.y - cursor.y).abs();
                if dy < distance {
                    hit = (i, pt);
                    distance = dy;
                }
                at = i;
            }
        }
        Some(hit)
    }

    fn normalized(self, timeline: &Timeline<'_>, i: usize, value: f32) -> f32 {
        let t = timeline.trace;
        let points = &t.data.points;
        let normalized = |v: f32| {
            if self.previous_scale == self.scale {
                return v / self.scale;
            }
            let old = (v / self.previous_scale).min(1.0);
            lerp(old..=v / self.scale, t.tween)
        };
        if i + 1 == points.len()
            && timeline.step > 0.0
            && let Some(prev) = points[i - 1].1
        {
            lerp(normalized(prev)..=value / self.scale, t.tween)
        } else {
            normalized(value)
        }
    }

    fn position(self, timeline: &Timeline<'_>, i: usize, value: f32) -> Pos2 {
        let shown = self.normalized(timeline, i, value);
        pos2(
            x_pos(self.area, timeline.age(i), timeline.seconds),
            ordinate(self.area, shown, 1.0, self.invert),
        )
    }

    fn stroke(self, samples: &mut Vec<Pos2>, mesh: &mut Mesh) {
        if samples.is_empty() {
            return;
        }
        if samples.len() == 1 {
            mesh.add_colored_rect(
                Rect::from_center_size(samples[0], vec2(3.0, 3.0)),
                self.color,
            );
        } else {
            if samples.len() > (self.area.width() * self.ppp * 2.0) as usize {
                thin(samples, self.ppp);
            }
            let mut curve = Vec::with_capacity(samples.len().min(600) + 32);
            interpolate(samples, &mut curve);
            let shade = |a: u8| {
                Color32::from_rgba_unmultiplied(self.color.r(), self.color.g(), self.color.b(), a)
            };
            // Reserve together for the fill, two antialiased strokes and
            // the end marker. Sharp corners can still add bevel vertices.
            let fill = if self.style == TraceStyle::Area { 2 } else { 0 };
            mesh.reserve_vertices(curve.len() * (8 + fill) + 8);
            mesh.reserve_triangles(curve.len() * (12 + fill) + 8);
            if self.style == TraceStyle::Area {
                let base = if self.invert {
                    self.area.top()
                } else {
                    self.area.bottom()
                };
                let (light, dark) = (shade(73), shade(7));
                for (i, &pt) in curve.iter().enumerate() {
                    let n = mesh.vertices.len() as u32;
                    mesh.colored_vertex(pt, light);
                    mesh.colored_vertex(pos2(pt.x, base), dark);
                    if i > 0 {
                        mesh.add_triangle(n - 2, n - 1, n);
                        mesh.add_triangle(n, n - 1, n + 1);
                    }
                }
            }
            let mut path = Path::default();
            path.reserve(curve.len());
            path.add_open_points(&curve);
            let width = if self.area.height() >= 140.0 {
                2.15
            } else {
                1.72
            };
            let feather = 1.0 / self.ppp;
            path.stroke_open(feather, &PathStroke::new(width + 2.5, shade(23)), mesh);
            path.stroke_open(feather, &PathStroke::new(width, self.color), mesh);
        }
    }

    fn mesh(self, t: &Trace, first: usize) -> Mesh {
        let timeline = Timeline::new(t);
        if self.style == TraceStyle::Levels {
            return analyzer::levels(
                self.area,
                self.ppp,
                self.color,
                self.invert,
                timeline.window(),
                |i, v| self.normalized(&timeline, i, v),
            );
        }
        let points = &t.data.points;
        let mut mesh = Mesh::default();
        let mut samples = Vec::with_capacity(points.len() - first + 2);
        let r = self.area;
        for (i, &(age, value)) in points.iter().enumerate().skip(first) {
            // Connect the real readings on either side of a missed poll.
            // The source-filtered series keeps its timestamps and holes, so
            // neither statistics nor hover can present a made-up reading.
            let Some(value) = value else { continue };
            let latest = i + 1 == points.len();
            // Interior points of a perfectly flat plateau contribute no
            // geometry. Keep both ends, including either side of a pause.
            if !samples.is_empty()
                && !latest
                && points[i - 1].1 == Some(value)
                && points[i + 1].1 == Some(value)
                && points[i - 1].0 - age <= MAX_INTERVAL
                && age - points[i + 1].0 <= MAX_INTERVAL
            {
                continue;
            }
            let pt = self.position(&timeline, i, value);
            if (samples.is_empty() || points[i - 1].1.is_none())
                && let Some(start) = timeline.start_age(i)
            {
                samples.push(pos2(x_pos(r, start, timeline.seconds), pt.y));
            }
            if samples.last().is_some_and(|p| (p.x - pt.x).abs() < 0.001) {
                samples.pop();
            }
            samples.push(pt);
            if latest && pt.x < r.right() - 2.05 {
                samples.push(pos2(r.right() - 2.0, pt.y));
            }
        }
        self.stroke(&mut samples, &mut mesh);
        // A missing latest reading has no right endpoint to join to.
        if points.last().is_some_and(|p| p.1.is_some())
            && let Some(&pt) = samples.last()
        {
            let marker = Rect::from_center_size(pt, vec2(4.0, 4.0));
            mesh.add_colored_rect(marker, self.color);
            mesh.add_colored_rect(marker.shrink(1.0), self.bright);
        }
        mesh
    }
}

/// Small group charts use the dashboard's stroke and fill. Break paths
/// wherever the selected activity was absent from an observation.
pub(super) fn group_curve(
    p: &Painter,
    area: Rect,
    color: Color32,
    points: impl Iterator<Item = Option<Pos2>>,
) {
    let plot = Plot {
        bright: palette(p.ctx()).bright,
        area,
        color,
        scale: 1.,
        previous_scale: 1.,
        ppp: p.ctx().pixels_per_point(),
        invert: false,
        style: TraceStyle::Area,
    };
    let mut mesh = Mesh::default();
    let mut path = Vec::new();
    for point in points.chain([None]) {
        if let Some(pt) = point {
            path.push(pt);
        } else if !path.is_empty() {
            plot.stroke(&mut path, &mut mesh);
            path.clear();
        }
    }
    if !mesh.vertices.is_empty() {
        p.add(Shape::mesh(mesh));
    }
}

#[derive(Clone)]
struct Cached {
    data: Arc<Series>,
    plot: Plot,
    geometry: Arc<Mesh>,
}

fn draw_trace(
    ui: &Ui,
    p: &Painter,
    r: Rect,
    t: &Trace,
    top: f32,
    invert: bool,
    style: TraceStyle,
) -> Plot {
    let p = p.with_clip_rect(r);
    let id = ui.scope_id().with(("trace", t.metric, invert, style));
    let cache = ui.data(|d| d.get_temp::<Cached>(id));
    let mut previous_scale = cache.as_ref().map_or(top, |c| c.plot.scale);
    if let Some(c) = &cache
        && Arc::ptr_eq(&c.data, &t.data)
    {
        previous_scale = c.plot.previous_scale;
    }
    let plot = Plot {
        bright: palette(p.ctx()).bright,
        area: r,
        scale: top,
        previous_scale,
        ppp: ui.ctx().pixels_per_point(),
        invert,
        style,
        color: t.color,
    };
    // When the axes are stable, translation is the only transformation
    // to old observations. Tessellate them once per reading. Only the final
    // few Hermite segments need fresh tangents on each animation frame.
    let timeline = Timeline::new(t);
    let animated = t.tween < 1.;
    // Level columns stay anchored to the screen while time advances.
    // Translating the cached curve prefix would move the LED grid itself.
    let slide = if animated
        && !style.columns()
        && previous_scale == top
        && t.data.previous_seconds == t.data.seconds
        && timeline.step > 0.
    {
        sliding_boundary(r, &timeline, plot.ppp)
    } else {
        None
    };
    if animated && slide.is_none() {
        let mesh = plot.mesh(t, 0);
        if !mesh.vertices.is_empty() {
            p.add(mesh);
        }
        return plot;
    }
    let geometry = if let Some(c) = cache
        && Arc::ptr_eq(&c.data, &t.data)
        && c.plot == plot
    {
        c.geometry
    } else {
        let final_frame = Trace {
            tween: 1.0,
            ..t.clone()
        };
        let mesh = Arc::new(plot.mesh(&final_frame, 0));
        ui.data_mut(|d| {
            d.insert_temp(
                id,
                Cached {
                    data: t.data.clone(),
                    plot,
                    geometry: mesh.clone(),
                },
            )
        });
        mesh
    };
    if let Some((seam, first)) = slide {
        let drift = (r.width() - 4.) * timeline.shift / timeline.seconds;
        let mut prefix = (*geometry).clone();
        prefix.translate(vec2(drift, 0.0));
        if !prefix.vertices.is_empty() {
            p.with_clip_rect(r.with_max_x(seam)).add(prefix);
        }
        let tail = plot.mesh(t, first);
        if !tail.vertices.is_empty() {
            p.with_clip_rect(r.with_min_x(seam)).add(tail);
        }
    } else if !geometry.vertices.is_empty() {
        p.add(Shape::Mesh(geometry));
    }
    plot
}

/// Split on a device pixel. Keep two guard samples and at least 4 points
/// on both sides of the join, beyond the feathered edge of the stroke.
fn sliding_boundary(area: Rect, timeline: &Timeline<'_>, ppp: f32) -> Option<(f32, usize)> {
    let n = timeline.trace.data.points.len();
    // Pixel reduction depends on the exact X coordinate of each sample.
    // A translation could change the extrema retained near the join.
    if n < 26 || n + 2 > (area.width() * ppp * 2.) as usize {
        return None;
    }
    let pos = |i| x_pos(area, timeline.age(i), timeline.seconds);
    let seam = ((pos(n - 4) - 5.) * ppp).floor() / ppp;
    let mut first = n - 6;
    while first > 2 && pos(first) > seam - 5. {
        first -= 1;
    }
    // A hole near the join can leave the animated tail without the left
    // endpoint or tangent of a bridge. Rebuild the whole line in that case.
    if first <= 3
        || seam <= area.left() + 12.
        || timeline.trace.data.points[first - 2..]
            .iter()
            .any(|p| p.1.is_none())
    {
        return None;
    }
    Some((seam, first - 2))
}

fn axis_start(seconds: u64, width: f32) -> String {
    if width < 210.0 && seconds >= 60 && !seconds.is_multiple_of(60) {
        format!("-{}:{:02}", seconds / 60, seconds % 60)
    } else {
        format!("-{}", format::span(seconds))
    }
}

pub(super) fn hover_age(age: f32) -> String {
    let tenths = (age * 10.0).round() as u64;
    let seconds = tenths / 10;
    if age < 0.1 {
        "Latest sample".into()
    } else if seconds < 60 {
        format!("{age:.1} s ago")
    } else if tenths.is_multiple_of(10) {
        format!("{} ago", format::span(seconds))
    } else {
        format!("{}m {:02}.{}s ago", seconds / 60, seconds % 60, tenths % 10)
    }
}

/// Keep a visible gap distinct from the pointer leaving the plot.
#[derive(Clone, Copy)]
pub(super) enum Inspection {
    Sample { index: usize, age: f32 },
    Gap { age: f32 },
}

impl Inspection {
    pub(super) fn label(self) -> String {
        match self {
            Self::Sample { age, .. } => hover_age(age),
            Self::Gap { .. } => "No sample".into(),
        }
    }

    pub(super) fn value(self, trace: &Trace) -> Option<f32> {
        // Traces in a panel share timestamps, including empty readings.
        let Self::Sample { index, age } = self else {
            return None;
        };
        let &(at, value) = trace.data.points.get(index)?;
        value.filter(|_| age == at)
    }

    // CPU load and temperature have separate plots over the same samples.
    // A missing sensor must not erase a real value in the other row.
    pub(super) fn with_sibling(self, hovered: &Trace, sibling: &Trace) -> Self {
        if let Self::Gap { age } = self
            && let Some(index) = Timeline::new(sibling).nearest(age, 0.)
            && hovered
                .data
                .points
                .get(index)
                .is_some_and(|p| p.1.is_none())
        {
            return Self::Sample {
                index,
                age: sibling.data.points[index].0,
            };
        }
        self
    }
}

pub(super) fn inspect_pointer(ui: &Ui, area: Rect) -> Option<Pos2> {
    if !ui.is_visible() || !ui.rect_contains_pointer(area) {
        return None;
    }
    let in_detail = ui.layer_id().order == Order::Foreground;
    ui.input(|i| {
        // A press opens a dashboard panel. Within a detail view allow
        // scrubbing with a held mouse button or a finger.
        if !in_detail && (i.pointer.any_down() || i.pointer.any_released()) {
            return None;
        }
        i.pointer.hover_pos().filter(|p| area.contains(*p))
    })
}

// Geometry depends only on the chart and its series count. The cursor, selected
// sample, units and age must never resize the card or flip it across the plot.
pub(super) fn readout_rect(screen: Rect, plot: Rect, rows: usize) -> Rect {
    let safe = screen.shrink(6.);
    let size = vec2(230., 36. + rows as f32 * 22.).min(safe.size().max(Vec2::ZERO));
    let gap = 9.;
    let origin = if plot.right() + gap + size.x <= safe.right() {
        pos2(plot.right() + gap, plot.top())
    } else if plot.left() - gap - size.x >= safe.left() {
        pos2(plot.left() - gap - size.x, plot.top())
    } else if plot.top() - gap - size.y >= safe.top() {
        pos2(plot.center().x - size.x * 0.5, plot.top() - gap - size.y)
    } else {
        pos2(plot.center().x - size.x * 0.5, plot.bottom() + gap)
    };
    Rect::from_min_size(origin.round().max(safe.min).min(safe.max - size), size)
}

pub fn graph(ui: &Ui, plot: Rect, traces: &[Trace], mirrored: bool, axis: bool) {
    let pal = palette(ui.ctx());
    let Some(selected) = draw_graph(ui, plot, traces, mirrored, axis) else {
        return;
    };
    if marker::current(ui.ctx()).is_some() {
        return;
    }
    let card = readout_rect(ui.ctx().content_rect(), plot, traces.len());
    // Paint only. No floating window to steal input or request a sizing pass.
    // Dashboard cards stay behind a detail dialog even on its opening frame.
    let layer = LayerId::new(Order::Middle, ui.scope_id().with("chart-readout"));
    let mut p = ui.ctx().layer_painter(layer);
    p.set_opacity(ui.opacity());
    let x = card.left() + 12.;
    panel(&p, card, pal.readout_edge, pal.raised);
    Glyph::Time.paint(&p, pos2(x + 6., card.top() + 15.), 13., pal.muted);
    left(
        &p,
        x + 21.,
        card.top() + 15.,
        selected.label(),
        mono(12.),
        pal.text,
    );
    hline(&p, x, card.top() + 28., card.width() - 24., pal.edge);
    for (i, trace) in traces.iter().enumerate() {
        let value = selected.value(trace);
        let y = card.top() + 41. + i as f32 * 22.;
        fill(&p, rect(x, y - 3., 6., 6.), trace.color);
        let label = left(&p, x + 13., y, trace.name, sans(13.), pal.bright);
        let start = label.right() + 6.;
        let r = rect(start, y - 11., card.right() - 12. - start, 22.);
        fit(
            &p,
            r,
            &format::metric(trace.metric, value),
            mono(13.),
            if value.is_some() {
                trace.color
            } else {
                pal.muted
            },
            true,
        );
    }
}

pub(super) fn draw_graph(
    ui: &Ui,
    r: Rect,
    traces: &[Trace],
    mirrored: bool,
    axis: bool,
) -> Option<Inspection> {
    paint_graph(ui, r, traces, mirrored, axis, true)
}

/// Layout previews share the actual graph renderer and sample cache. The
/// pointer belongs to the drag controls, so skip inspection and markers.
pub(super) fn preview(ui: &Ui, r: Rect, traces: &[Trace]) {
    paint_graph(ui, r, traces, traces.len() == 2, false, false);
}

fn paint_graph(
    ui: &Ui,
    r: Rect,
    traces: &[Trace],
    mirrored: bool,
    axis: bool,
    inspect: bool,
) -> Option<Inspection> {
    let pal = palette(ui.ctx());
    if r.width() < 8.0 || r.height() < 8.0 || traces.is_empty() {
        return None;
    }
    let p = ui.painter().with_clip_rect(r);
    let region_r = if axis {
        r.with_max_y(r.bottom() - 20.0)
    } else {
        r
    };
    let g = region_r.shrink(1.0);
    if pal.id.light() {
        p.rect_filled(region_r, 5., pal.inset);
    } else {
        fill(&p, region_r, pal.inset);
    }
    let secs = traces[0].data.seconds;
    let scale_width = if axis {
        let first = left(
            &p,
            g.left(),
            r.bottom() - 8.0,
            axis_start(secs.round() as u64, g.width()),
            mono(12.0),
            pal.muted,
        );
        let last = right(
            &p,
            g.right(),
            r.bottom() - 8.0,
            "Now",
            mono(12.0),
            pal.muted,
        );
        g.width() - 2.0 * (first.width().max(last.width()) + 5.0)
    } else {
        0.0
    };
    // Keep grid lines and the mirrored baseline out of the empty-state label.
    if traces.iter().all(|t| t.stats().count == 0) {
        center(
            &p,
            g.center().x,
            g.center().y,
            "Waiting for data",
            sans(12.5),
            pal.muted,
        );
        return None;
    }
    let rows = if g.height() > 110.0 { 5 } else { 3 };
    let cols = if matches!(pal.id, Skin::Cascade | Skin::Studio) {
        1
    } else {
        (g.width() / 48.0).round().max(4.0) as usize
    };
    for i in 1..cols {
        vline(
            &p,
            g.left() + g.width() * i as f32 / cols as f32,
            g.top(),
            g.height(),
            pal.grid_x,
        );
    }
    for i in 1..rows {
        let y = g.top() + g.height() * i as f32 / rows as f32;
        hline(&p, g.left(), y, g.width(), pal.grid_y);
        if pal.id == Skin::Expanse {
            for x in [g.left(), g.right() - 4.] {
                hline(&p, x, y, 4., pal.axis);
            }
        }
    }
    if mirrored {
        hline(&p, g.left(), g.center().y, g.width(), pal.axis);
    }
    let top = scale_max(traces);
    let cursor = if inspect {
        inspect_pointer(ui, g)
    } else {
        None
    };
    let mut plots = Vec::new();
    let mut peak: Option<(&Trace, Plot)> = None;
    for (i, t) in traces.iter().enumerate() {
        let plot = draw_trace(
            ui,
            &p,
            region(g, mirrored, i),
            t,
            top,
            mirrored && i == 1,
            TraceStyle::for_series(pal.graphs, mirrored, traces.len(), i),
        );
        if let Some(spike) = t.data.spike
            && peak.is_none_or(|(prior, _)| spike.value > prior.stats().max)
        {
            peak = Some((t, plot));
        }
        if cursor.is_some() {
            plots.push(plot);
        }
    }
    if !inspect {
        return None;
    }
    let mut reserved = Rect::NOTHING;
    {
        let label = match traces[0].metric {
            Metric::Cpu | Metric::Gpu(_) | Metric::Memory | Metric::Vram(_) | Metric::Commit => {
                format!("0–{top:.0}%")
            }
            Metric::CpuTemp => format!("0–{top:.0}°C"),
            Metric::Power(_) | Metric::CpuPower | Metric::GpuPower => format!("0–{top:.0} W"),
            _ => {
                let (n, u) = format::rate_parts(top as u64);
                let n = if n.contains('.') {
                    n.trim_end_matches('0').trim_end_matches('.')
                } else {
                    &n
                };
                format!("0–{n} {u}")
            }
        };
        let font = mono(if g.width() < 190. { 11.0 } else { 12.0 });
        let scale = axis.then(|| p.layout_no_wrap(label.clone(), font, pal.muted));
        if let Some(scale) = scale
            && scale.size().x <= scale_width
        {
            let start = pos2(g.center().x, r.bottom() - 8.) - scale.size() * 0.5;
            p.galley(start, scale, pal.muted);
        } else if g.height() > 24.0 && g.width() > 60.0 {
            let max = label.strip_prefix("0–").unwrap_or(&label);
            let font = mono(10.5);
            let galley = p.layout_no_wrap(max.to_owned(), font, pal.muted);
            let rect = Rect::from_min_size(g.min + vec2(2., 1.), galley.size() + vec2(6., 2.));
            if rect.right() <= g.right() {
                reserved = rect.expand(1.);
                p.rect_filled(rect, 1., pal.base.gamma_multiply(207. / 255.));
                p.galley(rect.min + vec2(3., 1.), galley, pal.muted);
            }
        }
    }
    let marker_hit = peak.and_then(|(t, plot)| marker::show(ui, &p, g, reserved, cursor, t, plot));
    let cursor = cursor?;
    let hit = marker_hit.or_else(|| {
        plots
            .iter()
            .zip(traces)
            .filter_map(|(plot, t)| {
                let (i, pt) = plot.hit(t, cursor)?;
                Some((i, t.data.points[i].0, pt))
            })
            .min_by(|a, b| a.2.distance_sq(cursor).total_cmp(&b.2.distance_sq(cursor)))
    });
    let Some((index, age, pt)) = hit else {
        let age = age_at(g, cursor.x, Timeline::new(&traces[0]).seconds);
        return Some(Inspection::Gap { age });
    };
    let selected = Inspection::Sample { index, age };
    if marker_hit.is_some() {
        return Some(selected);
    }
    vline(&p, pt.x, g.top(), g.height(), pal.text);
    for (plot, t) in plots.iter().zip(traces) {
        if let Some(v) = selected.value(t) {
            // Mixed GPU charts put load at the interval midpoint and memory
            // at the actual sample timestamp. Mark each on its own curve.
            let pt = plot.position(&Timeline::new(t), index, v);
            if g.contains(pt) {
                fill(&p, rect(pt.x - 3.0, pt.y - 3.0, 7.0, 7.0), pal.inset);
                fill(&p, rect(pt.x - 2.0, pt.y - 2.0, 5.0, 5.0), t.color);
            }
        }
    }
    Some(selected)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_trace(
        metric: Metric,
        points: Vec<(f32, Option<f32>)>,
        seconds: f32,
        previous_seconds: f32,
        tween: f32,
    ) -> Trace {
        let pal = Skin::Night.palette();
        Trace {
            name: "test",
            metric,
            color: pal.accent,
            tween,
            scope: marker::Scope::Local,
            data: Arc::new(Series {
                points,
                seconds,
                previous_seconds,
                ..Default::default()
            }),
        }
    }

    #[test]
    fn theme_columns_apply_to_single_and_mirrored_plots_only() {
        for skin in Skin::ALL {
            let base = match skin {
                Skin::Winamp => TraceStyle::Levels,
                _ => TraceStyle::Area,
            };
            assert_eq!(
                TraceStyle::for_series(skin.graph_style(), false, 1, 0),
                base
            );
            for i in 0..2 {
                assert_eq!(TraceStyle::for_series(skin.graph_style(), true, 2, i), base);
            }
            for n in [2, 3] {
                assert_eq!(
                    TraceStyle::for_series(skin.graph_style(), false, n, 0),
                    TraceStyle::Area
                );
                for i in 1..n {
                    assert_eq!(
                        TraceStyle::for_series(skin.graph_style(), false, n, i),
                        TraceStyle::Line
                    );
                }
            }
        }
    }

    #[test]
    fn both_halves_of_a_split_peak_select_the_same_reading_without_crossing_gaps() {
        let plot = Plot {
            bright: Skin::Winamp.palette().bright,
            area: rect(0., 0., 114., 85.), // 20 columns of 12 seconds each
            scale: 100.,
            previous_scale: 100.,
            ppp: 2.,
            invert: false,
            style: TraceStyle::Levels,
            color: Skin::Winamp.palette().accent,
        };
        let mut points: Vec<_> = (0..=480)
            .rev()
            .map(|i| (i as f32 * 0.5, Some(10.)))
            .collect();
        let spike = 480 - 24;
        points[spike] = (11.75, Some(88.)); // covers 11.75 to 12.50 seconds ago
        let mut trace = test_trace(Metric::Cpu, points, 240., 240., 1.);
        let cursor = |age| {
            pos2(
                x_pos(plot.area, age, 240.),
                ordinate(plot.area, 88., 100., false),
            )
        };
        for age in [5., 21.] {
            assert_eq!(plot.hit(&trace, cursor(age)).unwrap().0, spike);
        }
        assert_ne!(plot.hit(&trace, cursor(25.)).unwrap().0, spike);
        Arc::get_mut(&mut trace.data).unwrap().points[480 - 32].1 = None;
        assert_ne!(plot.hit(&trace, cursor(21.)).unwrap().0, spike);
        assert!(plot.hit(&trace, cursor(16.25)).is_none());
    }

    #[test]
    fn split_readout_preserves_load_during_a_temperature_gap() {
        let trace = |metric, middle| {
            test_trace(
                metric,
                vec![(2., Some(40.)), (1., middle), (0., Some(42.))],
                5.,
                5.,
                1.,
            )
        };
        let temp = trace(Metric::CpuTemp, None);
        let load = trace(Metric::Cpu, Some(65.));
        let gap = Inspection::Gap { age: 1.1 };
        let sample = gap.with_sibling(&temp, &load);
        assert_eq!(sample.value(&load), Some(65.));
        assert_eq!(sample.value(&temp), None);
        assert_eq!(sample.label(), "1.0 s ago");
        assert_eq!(gap.with_sibling(&temp, &temp).label(), "No sample");
    }

    #[test]
    fn scrolling_prefix_and_rebuilt_curve_agree_at_the_join() {
        let pal = Skin::Night.palette();
        let area = rect(18., 20., 354., 74.);
        for metric in [Metric::Memory, Metric::Upload] {
            let points = (0..=120)
                .rev()
                .map(|i| (i as f32 * 0.5, Some((i * 37 % 105) as f32)))
                .collect();
            let mut trace = test_trace(metric, points, 60., 60., 1.);
            let target = trace.clone();
            let final_timeline = Timeline::new(&target);
            for tween in [0., 0.25, 0.6, 0.92] {
                trace.tween = tween;
                let time = Timeline::new(&trace);
                for ppp in [1., 1.5, 2.25] {
                    let (seam, first) = sliding_boundary(area, &time, ppp).unwrap();
                    assert_eq!((seam * ppp).round(), seam * ppp);
                    assert!(x_pos(area, time.age(first + 2), time.seconds) < seam - 4.);
                    assert!(x_pos(area, time.age(117), time.seconds) > seam + 4.);
                    let plot = Plot {
                        bright: Skin::Night.palette().bright,
                        area,
                        scale: 120.,
                        previous_scale: 120.,
                        ppp,
                        invert: false,
                        style: TraceStyle::Area,
                        color: pal.accent,
                    };
                    let drift = (area.width() - 4.) * time.shift / time.seconds;
                    for (i, &(_, value)) in
                        trace.data.points.iter().enumerate().take(118).skip(first)
                    {
                        let a = plot.position(&time, i, value.unwrap());
                        let b = plot.position(&final_timeline, i, value.unwrap());
                        assert!(
                            (a.x - b.x - drift).abs() < 0.0001 && a.y == b.y,
                            "{a:?} vs {b:?} {drift} {tween}"
                        );
                    }
                }
                assert!(sliding_boundary(area.with_max_x(48.), &time, 1.).is_none());
            }
        }
    }

    #[test]
    fn a_missed_reading_near_the_animation_join_keeps_both_endpoints() {
        let pal = Skin::Night.palette();
        let area = rect(0., 0., 404., 78.);
        let points = (0..=60).rev().map(|i| (i as f32, Some(23.))).collect();
        let mut t = test_trace(Metric::Memory, points, 60., 60., 0.5);
        let (_, first) = sliding_boundary(area, &Timeline::new(&t), 1.).unwrap();
        let points = &mut Arc::get_mut(&mut t.data).unwrap().points;
        for p in &mut points[first - 1..59] {
            p.1 = None;
        }
        let plot = Plot {
            bright: Skin::Night.palette().bright,
            area,
            scale: 50.,
            previous_scale: 50.,
            ppp: 1.,
            invert: false,
            style: TraceStyle::Area,
            color: pal.memory,
        };
        for tween in [0., 0.4, 0.9, 1.] {
            t.tween = tween;
            assert!(sliding_boundary(area, &Timeline::new(&t), 1.).is_none());
            let mesh = plot.mesh(&t, 0);
            assert!(covers_x(&mesh, 382.));
            assert!(plot.hit(&t, pos2(382., 20.)).is_none());
        }
    }

    #[test]
    fn missing_endpoints_dont_gain_a_current_marker_or_a_stale_reading() {
        let pal = Skin::Night.palette();
        let area = rect(0., 0., 304., 68.);
        let plot = Plot {
            bright: Skin::Night.palette().bright,
            area,
            scale: 100.,
            previous_scale: 100.,
            ppp: 1.,
            invert: false,
            style: TraceStyle::Area,
            color: pal.warning,
        };
        let t = test_trace(
            Metric::CpuPower,
            vec![
                (10., None),
                (8., Some(20.)),
                (4., None),
                (2., Some(40.)),
                (0., None),
            ],
            10.,
            10.,
            1.,
        );
        let mesh = plot.mesh(&t, 0);
        assert!(covers_x(&mesh, 150.));
        assert!(!covers_x(&mesh, 5.) && !covers_x(&mesh, 295.));
        assert!(mesh.vertices.iter().all(|v| v.color != pal.bright));
        assert_eq!(Timeline::new(&t).nearest(0., 0.1), None);
    }

    #[test]
    fn every_part_of_a_five_second_rate_interval_has_a_tooltip() {
        let points = (0..=7)
            .rev()
            .map(|i| (i as f32 * 5.0, Some(i as f32)))
            .collect();
        let mut trace = test_trace(Metric::Cpu, points, 30.0, 30.0, 1.0);
        let time = Timeline::new(&trace);
        assert_eq!(time.nearest(4.99, 0.0), Some(7));
        assert_eq!(time.nearest(5.01, 0.0), Some(6));
        let area = rect(10.0, 10.0, 304.0, 80.0);
        assert!(x_pos(area, time.age(0), time.seconds) < area.left());
        assert!(x_pos(area, time.age(1), time.seconds) < area.left());
        assert!(x_pos(area, time.age(0), time.seconds) < x_pos(area, time.age(1), time.seconds));
        for tween in [0.0, 0.25, 0.5, 0.75, 1.0] {
            trace.tween = tween;
            let time = Timeline::new(&trace);
            for i in 0..=600 {
                let age = i as f32 / 20.0;
                let hit = time.nearest(age, 0.0).unwrap();
                assert!(time.age(hit) <= 30.0 && hit > 0);
            }
        }
    }

    #[test]
    fn gaps_never_acquire_an_interpolated_reading() {
        let points = vec![
            (20.0, Some(1.0)),
            (15.0, None),
            (10.0, Some(2.0)),
            (0.0, Some(3.0)),
        ];
        let trace = test_trace(Metric::Memory, points.clone(), 20.0, 10.0, 0.5);
        let time = Timeline::new(&trace);
        assert_eq!(time.seconds, 20.0);
        for age in [19.0, 15.0, 11.0, 9.0, 4.0, 1.0] {
            assert_eq!(time.nearest(age, 0.1), None);
        }
        assert_eq!(time.nearest(10.0, 0.1), Some(2));
        let rate = test_trace(Metric::Read, points, 20.0, 10.0, 1.0);
        let time = Timeline::new(&rate);
        assert_eq!(time.nearest(14.0, 0.0), Some(2)); // known interval following baseline
        assert_eq!(time.nearest(16.0, 0.0), None);
        assert_eq!(time.nearest(5.0, 0.0), None);
    }

    fn covers_x(mesh: &Mesh, x: f32) -> bool {
        mesh.indices.as_chunks::<3>().0.iter().any(|triangle| {
            let xs = triangle.map(|i| mesh.vertices[i as usize].pos.x);
            xs.iter().any(|&left| left <= x) && xs.iter().any(|&right| x <= right)
        })
    }

    #[test]
    fn chart_joins_measured_points_over_pauses_and_delays_without_fake_hits() {
        let pal = Skin::Night.palette();
        let area = rect(0., 0., 504., 85.);
        for metric in [
            Metric::Cpu,
            Metric::Memory,
            Metric::Gpu((4, 0)),
            Metric::Vram((4, 0)),
            Metric::CpuPower,
            Metric::Read,
            Metric::Write,
            Metric::Upload,
            Metric::Download,
        ] {
            // A blank resume baseline and a delayed poll are different kinds
            // of missing history. Both used to leave vertical cuts in the fill.
            let trace = test_trace(
                metric,
                vec![
                    (50., Some(30.)),
                    (45., Some(35.)),
                    (40., None),
                    (39.5, Some(25.)),
                    (34.5, Some(30.)),
                    (10., Some(15.)),
                    (5., Some(25.)),
                    (0., Some(30.)),
                ],
                50.,
                50.,
                1.,
            );
            let plot = Plot {
                bright: Skin::Night.palette().bright,
                area,
                scale: 50.,
                previous_scale: 50.,
                ppp: 1.5,
                invert: matches!(metric, Metric::Upload | Metric::Write),
                style: TraceStyle::Area,
                color: pal.accent,
            };
            let mesh = plot.mesh(&trace, 0);
            assert!(mesh.is_valid());
            for x in 2..502 {
                assert!(
                    covers_x(&mesh, x as f32 + 0.5),
                    "{metric:?} missing column {x}"
                );
            }
            for age in [42., 20.] {
                let x = x_pos(area, age, 50.);
                assert!(plot.hit(&trace, pos2(x, area.center().y)).is_none());
            }
        }
    }

    #[test]
    fn growing_window_keeps_the_previous_positions_and_hit_testing_in_sync() {
        let values = |n| {
            (0..=n)
                .rev()
                .map(|i| (i as f32 * 5.0, Some(50.0)))
                .collect()
        };
        let old = test_trace(Metric::Read, values(2), 10.0, 5.0, 1.0);
        let mut next = test_trace(Metric::Read, values(3), 15.0, 10.0, 0.0);
        let old_time = Timeline::new(&old);
        let start = Timeline::new(&next);
        assert_eq!(old_time.seconds, start.seconds);
        for i in 0..3 {
            assert_eq!(old_time.age(i), start.age(i));
        }
        next.tween = 0.5;
        let time = Timeline::new(&next);
        assert_eq!(time.seconds, 12.5);
        let area = rect(10.0, 10.0, 304.0, 80.0);
        for i in 0..4 {
            let x = x_pos(area, time.age(i), time.seconds);
            let age = age_at(area, x, time.seconds);
            assert_eq!(time.nearest(age, 0.01), Some(i));
        }
    }

    #[test]
    fn jitter_at_rollover_does_not_leave_a_hole_in_the_previous_frame() {
        let pal = Skin::Night.palette();
        use crate::telemetry::Sample;
        use std::time::{Duration, Instant};
        for window in [30, 900, 1800, 3600] {
            let mut history = History::default();
            let mut sample = Sample::default();
            sample.host.cpu_valid = true;
            sample.host.memory.total = 100;
            let at = Instant::now();
            let last = window / 5;
            for i in 0..=last {
                history.push(at + Duration::from_millis(i * 5_002), &sample);
            }
            let previous = [Metric::Memory, Metric::Cpu]
                .map(|metric| Trace::new(&history, window, "test", metric, pal.accent, 1.0));
            history.push(at + Duration::from_millis((last + 1) * 5_002), &sample);
            for old in previous {
                let new = Trace::new(&history, window, "test", old.metric, pal.accent, 0.0);
                let a = Timeline::new(&old);
                let b = Timeline::new(&new);
                assert_eq!(new.stats().count, last as usize);
                assert_eq!(a.seconds, b.seconds);
                assert!(b.age(0) >= b.seconds);
                for i in 0..old.data.points.len() {
                    // One f32 step near an hour is ~0.244 milliseconds.
                    let tolerance = (window as f32 * f32::EPSILON).max(0.0002);
                    assert!((a.age(i) - b.age(i)).abs() <= tolerance);
                }
                assert!(b.nearest(b.seconds, 0.0).is_some());
            }
        }
    }

    #[test]
    fn curves_hit_every_peak_without_overshoot() {
        let samples = [
            pos2(0., 5.),
            pos2(42., 8.),
            pos2(49., 88.),
            pos2(54., 89.),
            pos2(100., 8.),
            pos2(138., 8.),
            pos2(175., 94.),
        ];
        let mut curve = vec![];
        interpolate(&samples, &mut curve);
        for pair in samples.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            assert!(curve.contains(&a) && curve.contains(&b));
            let mut previous = a.y;
            for p in curve.iter().filter(|p| p.x >= a.x && p.x <= b.x) {
                assert!((a.y.min(b.y)..=a.y.max(b.y)).contains(&p.y));
                assert!((p.y - previous) * (b.y - a.y) >= -0.0001);
                previous = p.y;
            }
        }
    }
    #[test]
    fn rates_have_width_on_the_interval_that_just_ended() {
        let points = [(5.0, Some(8.0)), (0.0, Some(100.0))];
        assert_eq!(display_age(Metric::Read, &points, 1), 2.5);
        assert_eq!(display_age(Metric::Upload, &points, 1), 2.5);
        assert_eq!(display_age(Metric::Memory, &points, 1), 0.0);
    }
    #[test]
    fn reduction_preserves_extrema_in_original_order() {
        let mut dense: Vec<Pos2> = (0..250)
            .map(|i| pos2(i as f32 / 100.0, (i * 17 % 91) as f32))
            .collect();
        dense[61].y = 1234.0;
        dense[55].y = -1.0;
        thin(&mut dense, 1.0);
        assert!(dense.len() <= 12);
        assert!(dense.windows(2).all(|p| p[0].x < p[1].x));
        assert!(dense.iter().any(|p| p.y == 1234.0));
        assert!(dense.iter().any(|p| p.y == -1.0));
    }

    #[test]
    fn long_ranges_preserve_both_extrema_in_every_device_column() {
        for seconds in [1800, 3600] {
            let n = seconds * 2;
            let points: Vec<_> = (0..=n)
                .map(|i| pos2(0.2 + i as f32 * 289.0 / n as f32, (i * 79 % 103) as f32))
                .collect();
            for ppp in [1.0, 1.5, 2.0] {
                let extrema = |samples: &[Pos2]| {
                    let mut bins = vec![(f32::INFINITY, f32::NEG_INFINITY); 580];
                    for pt in samples {
                        let bin = &mut bins[(pt.x * ppp) as usize];
                        *bin = (bin.0.min(pt.y), bin.1.max(pt.y));
                    }
                    bins
                };
                let mut reduced = points.clone();
                thin(&mut reduced, ppp);
                assert_eq!(extrema(&points), extrema(&reduced));
                assert_eq!(points.first(), reduced.first());
                assert_eq!(points.last(), reduced.last());
                assert!(reduced.windows(2).all(|w| w[0].x < w[1].x));
                assert!(reduced.len() <= 2 * (290. * ppp) as usize + 2);
            }
        }
    }

    #[test]
    fn dense_chart_bridges_missing_data_but_hover_only_reaches_measured_points() {
        let pal = Skin::Night.palette();
        for seconds in [1800, 3600] {
            let n = seconds * 2;
            let points = (0..=n).map(|i| ((n - i) as f32 * 0.5, Some(10.))).collect();
            let mut trace = test_trace(Metric::Memory, points, seconds as f32, seconds as f32, 1.);
            let plot = Plot {
                bright: Skin::Night.palette().bright,
                area: rect(0., 0., 304., 96.),
                scale: 100.,
                previous_scale: 100.,
                ppp: 1.5,
                invert: false,
                style: TraceStyle::Area,
                color: pal.accent,
            };
            let spike = n / 2 + 3;
            Arc::get_mut(&mut trace.data).unwrap().points[spike].1 = Some(98.);
            let mut cursor = plot.position(&Timeline::new(&trace), spike, 98.);
            cursor.x = plot.area.center().x;
            assert_eq!(plot.hit(&trace, cursor).unwrap().0, spike);
            cursor.y = ordinate(plot.area, 10., 100., false);
            assert_eq!(plot.hit(&trace, cursor).unwrap().0, n / 2);

            let points = &mut Arc::get_mut(&mut trace.data).unwrap().points;
            points[spike - 1].1 = None;
            for p in &mut points[n / 4 - 100..n / 4 + 100] {
                p.1 = None;
            }
            cursor.y = ordinate(plot.area, 98., 100., false);
            assert_eq!(plot.hit(&trace, cursor).unwrap().0, n / 2);
            cursor.x = 77.; // center of the longer gap
            assert!(plot.hit(&trace, cursor).is_none());
            let mesh = plot.mesh(&trace, 0);
            assert!(
                mesh.vertices.len() < 128,
                "flat spans have no interior bends"
            );
            assert!(covers_x(&mesh, cursor.x));
        }
    }

    #[test]
    fn long_time_labels_are_compact_and_keep_subsecond_precision() {
        assert_eq!(axis_start(1799, 180.), "-29:59");
        assert_eq!(axis_start(1799, 310.), "-29m 59s");
        assert_eq!(axis_start(1800, 180.), "-30m");
        assert_eq!(axis_start(3600, 180.), "-1h");
        assert_eq!(hover_age(0.0), "Latest sample");
        assert_eq!(hover_age(59.5), "59.5 s ago");
        assert_eq!(hover_age(3128.0), "52m 08s ago");
        assert_eq!(hover_age(3128.5), "52m 08.5s ago");
        assert_eq!(hover_age(3599.99), "1h ago");
    }
}

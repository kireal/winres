//! A single measured peak per panel. Use the path's exact animated
//! coordinate even when several thousand samples occupy a few pixels.
use super::*;
use crate::history::Spike;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Scope {
    Local,
    Remote,
    Swarm,
}

#[derive(Clone, Copy)]
pub(in crate::ui) struct Highlight {
    pub spike: Spike,
    pub scope: Scope,
    pub plot: Rect,
    pub age: f32,
    pub foreground: bool,
}

fn key() -> Id {
    Id::unique("winres-chart-peak")
}
pub(in crate::ui) fn reset(ctx: &Context) {
    ctx.data_mut(|d| d.remove::<Highlight>(key()));
}
pub(in crate::ui) fn current(ctx: &Context) -> Option<Highlight> {
    ctx.data(|d| d.get_temp(key()))
}

fn label_bounds(area: Rect, point: Pos2, size: Vec2, reserved: Rect, invert: bool) -> Option<Rect> {
    let safe = area.shrink(2.);
    if size.x > safe.width() || size.y > safe.height() {
        return None;
    }
    let left = (point.x - size.x * 0.5).clamp(safe.left(), safe.right() - size.x);
    let top = (point.y - size.y * 0.5).clamp(safe.top(), safe.bottom() - size.y);
    let space = 10.;
    let above = pos2(left, point.y - size.y - space);
    let below = pos2(left, (point.y + space).max(reserved.bottom() + 2.));
    // Keep negative peaks away from the mirrored chart’s center line.
    // Prefer the same side while a point scrolls past the plot midpoint.
    [
        if invert { below } else { above },
        pos2(point.x - size.x - space, top),
        pos2(point.x + space, top),
        if invert { above } else { below },
    ]
    .into_iter()
    .map(|origin| Rect::from_min_size(origin.round(), size))
    .find(|r| safe.contains_rect(*r) && !r.intersects(reserved))
}

pub(super) fn show(
    ui: &Ui,
    p: &Painter,
    bounds: Rect,
    reserved: Rect,
    cursor: Option<Pos2>,
    trace: &Trace,
    plot: Plot,
) -> Option<(usize, f32, Pos2)> {
    let pal = palette(ui.ctx());
    let spike = trace.data.spike?;
    let index = spike.index;
    let age = trace.data.points[index].0;
    let point = plot.position(&Timeline::new(trace), index, spike.value);
    // Suppress an off-screen guard point and peaks dwarfed by a
    // second trace on the same axis.
    if !bounds.contains(point) || spike.value < plot.scale * 0.24 || bounds.height() < 22. {
        return None;
    }
    let color = trace.color;
    let font = mono(if bounds.width() < 180. { 10.5 } else { 11.5 });
    let galley = p.layout_no_wrap(format::metric(trace.metric, Some(spike.value)), font, color);
    let label = label_bounds(
        bounds,
        point,
        galley.size() + vec2(9., 4.),
        reserved,
        plot.invert,
    );
    let hot = cursor.is_some_and(|pt| {
        pt.distance_sq(point) <= 64. || label.is_some_and(|r| r.expand(2.).contains(pt))
    });
    let ink = if hot { pal.bright } else { color };
    if let Some(label) = label {
        p.line_segment(
            [point, label.clamp(point)],
            Stroke::new(1., blend(pal.edge, ink, 0.85)),
        );
        field(
            p,
            label,
            blend(pal.edge, ink, if hot { 0.90 } else { 0.48 }),
            blend(pal.inset, color, 0.09),
        );
        p.galley(
            (label.center() - galley.size() * 0.5).round(),
            galley,
            color,
        );
    }
    let box_size = if hot { 9. } else { 7. };
    let marker = Rect::from_center_size(point, Vec2::splat(box_size));
    fill(p, marker.expand(1.), pal.inset);
    fill(p, marker, ink);
    fill(p, marker.shrink(2.), pal.inset);
    if !hot {
        return None;
    }
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            key(),
            Highlight {
                spike,
                scope: trace.scope,
                plot: bounds,
                age,
                foreground: ui.layer_id().order == Order::Foreground,
            },
        )
    });
    Some((index, age, point))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn peak_labels_avoid_borders_peak_and_scale() {
        for w in [145., 205., 460.] {
            let g = rect(0., 0., w, 64.);
            let reserved = rect(1., 1., 57., 15.);
            for pt in [
                pos2(5., 4.),
                pos2(w * 0.5, 3.),
                pos2(w * 0.5, 59.),
                pos2(w - 2., 7.),
            ] {
                let r = label_bounds(g, pt, vec2(74., 17.), reserved, false).unwrap();
                assert!(
                    g.contains_rect(r) && !r.intersects(reserved) && !r.expand(4.).contains(pt)
                );
            }
        }
        assert!(
            label_bounds(
                rect(0., 0., 30., 10.),
                pos2(3., 3.),
                vec2(70., 14.),
                Rect::NOTHING,
                false
            )
            .is_none()
        );
    }
}

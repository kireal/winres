use super::{editor::Draft, *};
use crate::{
    history::Metric,
    ui::{chart, format as fmt},
};

/// Keep the same vertical budget as the full six-tile dashboard. Take
/// toolbar space from the graphs only when both rows need it.
struct Grid {
    area: Rect,
    top: f32,
    bottom: f32,
    gap: f32,
    count: usize,
}

impl Grid {
    fn bar(&self) -> f32 {
        34. + if self.count < Instrument::ALL.len() {
            36.
        } else {
            0.
        }
    }

    fn height(&self, tiles: Tiles) -> f32 {
        if self.count == 0 {
            return self.bar();
        }
        let normal = tiles.height(self.top, self.bottom, self.gap);
        (normal + self.bar() + self.gap).min(self.top + self.bottom + self.gap)
    }

    fn cells(&self, tiles: Tiles) -> Vec<(usize, Rect)> {
        let bar = self.bar() + self.gap;
        let r = self
            .area
            .with_min_y(self.area.top() + bar)
            .with_max_y(self.area.top() + self.height(tiles));
        let first = (self.top - bar).max((r.height() - self.gap) * 0.5).round();
        tiles.cells(r, first, self.gap)
    }

    fn grip(&self, r: Rect) -> Rect {
        if self.count == 1 {
            return rect(r.center().x - 24., r.bottom() - 11., 48., 12.);
        }
        let x = if r.right() >= self.area.right() - 1. {
            r.left() + 5.
        } else {
            r.right() - 5.
        };
        rect(x - 7., r.center().y - 20., 14., 40.)
    }

    // Compare the pointer to the handle positions for the three legal
    // sizes. The last column grows leftwards, a lone chart grows down.
    fn resize(&self, mut draft: Draft, index: usize, pos: Pos2) -> Draft {
        draft.selected = index;
        let mut best = draft;
        let mut distance = f32::INFINITY;
        for size in Size::ALL {
            draft.layout.0[index].size = size;
            let cells = self.cells(draft.layout);
            let (_, r) = cells.iter().find(|(i, _)| *i == index).unwrap();
            let d = self.grip(*r).center().distance_sq(pos);
            if d < distance {
                distance = d;
                best = draft;
            }
        }
        best
    }
}

impl Editor {
    pub fn show(
        &mut self,
        ui: &Ui,
        dashboard: &Dashboard<'_>,
        area: Rect,
        top: f32,
        bottom: f32,
        gap: f32,
    ) -> (f32, Option<Finish>) {
        let count = self.draft.layout.0.iter().filter(|t| t.visible).count();
        let grid = Grid {
            area,
            top,
            bottom,
            gap,
            count,
        };
        let cells = grid.cells(self.draft.layout);
        let mut view = self.draft;
        let mut dragging = None;
        // Always hit-test the original positions, even while showing the
        // prospective result. Otherwise a wider neighbor can move the
        // destination away from the pointer on every other frame.
        for &(i, r) in &cells {
            let kind = self.draft.layout.0[i].kind;
            let drag = ui
                .interact(
                    r,
                    ui.scope_id().with(("move-tile", kind)),
                    Sense::click_and_drag(),
                )
                .on_hover_cursor(CursorIcon::Grab);
            if drag.clicked() || drag.gained_focus() {
                view.selected = i;
            }
            let vertical = count == 1;
            let cursor = if vertical {
                CursorIcon::ResizeVertical
            } else {
                CursorIcon::ResizeHorizontal
            };
            let grip = ui
                .interact(
                    grid.grip(r),
                    ui.scope_id().with(("resize-tile", kind)),
                    Sense::drag(),
                )
                .on_hover_cursor(cursor)
                .on_hover_text("Drag to resize");
            for (response, resize) in [(&drag, false), (&grip, true)] {
                let held = response.dragged_by(PointerButton::Primary);
                if !(held || response.drag_stopped_by(PointerButton::Primary)) {
                    continue;
                }
                let Some(pos) = ui.ctx().pointer_interact_pos() else {
                    continue;
                };
                let label;
                if resize {
                    view = grid.resize(self.draft, i, pos);
                    label = format!("Size {}", view.layout.0[i].size.label());
                } else if let Some((slot, &(to, _))) = cells
                    .iter()
                    .enumerate()
                    .find(|(_, (_, r))| r.expand(gap * 0.5).contains(pos))
                {
                    view.move_to(i, to);
                    label = format!("Position {} of {count}", slot + 1);
                } else {
                    label = "Release to cancel".into();
                }
                if held {
                    ui.ctx()
                        .set_cursor_icon(if resize { cursor } else { CursorIcon::Grabbing });
                    drag_label(ui, pos, kind, &label);
                    dragging = Some(kind);
                }
            }
        }
        let height = grid.height(view.layout);
        let mut next = view;
        let preview = if view.layout == self.layout() {
            cells
        } else {
            grid.cells(view.layout)
        };
        for (i, r) in preview {
            let tile = view.layout.0[i];
            let moving = dragging == Some(tile.kind);
            tile.preview(ui, dashboard, r, i == view.selected, moving);
            let grip = grid.grip(r);
            let grip_size = if count == 1 {
                vec2(32., 3.)
            } else {
                vec2(3., 26.)
            };
            let pal = palette(ui.ctx());
            let ink = if moving || ui.rect_contains_pointer(grip) {
                pal.accent
            } else {
                pal.muted
            };
            fill(
                ui.painter(),
                Rect::from_center_size(grip.center(), grip_size),
                ink,
            );
            view.controls(ui, i, r, &mut next);
        }
        if dragging.is_none() {
            self.change(next);
        }
        let finish = self.toolbar(ui, area);
        if count < Instrument::ALL.len() {
            self.restore_bar(ui, rect(area.left(), area.top() + 38., area.width(), 32.));
        }
        (height, finish)
    }
}

fn drag_label(ui: &Ui, pos: Pos2, kind: Instrument, label: &str) {
    let pal = palette(ui.ctx());
    let (title, glyph, ink) = kind.style(&pal);
    let p = ui
        .ctx()
        .layer_painter(LayerId::new(Order::Tooltip, Id::unique("tile-drag")));
    let at = pos + vec2(14., 14.);
    let max = ui.ctx().content_rect().max - vec2(172., 60.);
    let tag = rect(at.x.min(max.x), at.y.min(max.y), 166., 54.);
    field(&p, tag, ink, pal.raised);
    glyph.paint(&p, tag.min + vec2(20., 17.), 16., ink);
    left(
        &p,
        tag.left() + 36.,
        tag.top() + 17.,
        title,
        sans(14.),
        pal.bright,
    );
    left(
        &p,
        tag.left() + 12.,
        tag.top() + 37.,
        label,
        mono(12.),
        pal.text,
    );
}

impl Draft {
    fn controls(&self, ui: &Ui, i: usize, r: Rect, next: &mut Draft) {
        let tile = self.layout.0[i];
        let id = tile.kind.key();
        let pal = palette(ui.ctx());
        let y = r.bottom() - 23.;
        for (step, offset, icon, hint) in [
            (-1, 10., Glyph::ArrowLeft, "Move earlier   ⇧←"),
            (1, 40., Glyph::ArrowRight, "Move later   ⇧→"),
        ] {
            let cell = rect(r.left() + offset, y - 13., 26., 26.);
            if let Some(to) = self.neighbor(i, step) {
                if button(ui, cell, &format!("move-{step}-{id}"), icon, false, hint) {
                    next.move_to(i, to);
                }
            } else {
                icon.paint(ui.painter(), cell.center(), 15., pal.dim);
            }
        }
        let x = r.center().x - 40.;
        left(ui.painter(), x, y, "Size", sans(12.5), pal.text);
        field(
            ui.painter(),
            rect(x + 30., y - 14., 84., 28.),
            pal.edge,
            pal.inset,
        );
        for (n, size) in Size::ALL.into_iter().enumerate() {
            let cell = rect(x + 32. + n as f32 * 27., y - 12., 26., 24.);
            if choice(ui, cell, id, size.label(), tile.size == size) {
                next.layout.0[i].size = size;
                next.selected = i;
            }
        }
        if button(
            ui,
            rect(r.right() - 36., y - 13., 26., 26.),
            &format!("hide-{id}"),
            Glyph::Close,
            false,
            "Hide tile   Delete",
        ) {
            next.hide(i);
        }
    }
}

impl Tile {
    fn preview(self, ui: &Ui, dashboard: &Dashboard<'_>, r: Rect, selected: bool, moving: bool) {
        let p = ui.painter();
        let pal = palette(ui.ctx());
        let (title, glyph, ink) = self.kind.style(&pal);
        let edge = if selected {
            ink
        } else if ui.rect_contains_pointer(r) {
            blend(pal.edge, ink, 0.6)
        } else {
            pal.edge
        };
        panel(
            p,
            r,
            edge,
            if moving {
                blend(pal.panel, ink, 0.14)
            } else {
                pal.panel
            },
        );
        if selected {
            panel_focus(p, r, Stroke::new(if moving { 2.5 } else { 1. }, ink));
        }
        let y = r.top() + 21.;
        for dx in [12., 17.] {
            for dy in [-5., 0., 5.] {
                fill(p, rect(r.left() + dx, y + dy - 1., 2., 2.), pal.muted);
            }
        }
        glyph.paint(p, pos2(r.left() + 37., y), 19., ink);
        let name = left(p, r.left() + 52., y, title, pal.display(21.), pal.bright);
        let plot = r
            .shrink2(vec2(13., 0.))
            .with_min_y(r.top() + 38.)
            .with_max_y(r.bottom() - 43.);
        let value = rect(
            name.right() + 5.,
            y - 11.,
            plot.right() - name.right() - 5.,
            22.,
        );
        let (metric, extra) = match self.kind {
            Instrument::Cpu => (Metric::Cpu, None),
            Instrument::Gpu => (dashboard.gpu_metric(), None),
            Instrument::Memory => (Metric::Memory, None),
            Instrument::Power => (Metric::Power(dashboard.data.power_reading().0), None),
            Instrument::Network => (Metric::Download, Some((Metric::Upload, pal.upload))),
            Instrument::Disk => (Metric::Read, Some((Metric::Write, pal.warning))),
        };
        let trace = dashboard.trace(title, metric, ink);
        let latest =
            |t: &chart::Trace| fmt::metric(t.metric, t.data.points.last().and_then(|p| p.1));
        let mut reading = latest(&trace);
        if let Some((other, color)) = extra {
            let second = dashboard.trace(title, other, color);
            let (first, second_label) = if self.kind == Instrument::Network {
                ("↓", "↑")
            } else {
                ("R", "W")
            };
            reading = format!("{first} {reading}");
            let both = format!("{reading}   {second_label} {}", latest(&second));
            if p.layout_no_wrap(both.clone(), mono(12.5), ink).size().x <= value.width() {
                reading = both;
            }
            chart::preview(ui, plot, &[trace, second]);
        } else {
            chart::preview(ui, plot, &[trace]);
        }
        fit(
            p,
            value,
            &reading,
            mono(if value.width() < 105. { 11. } else { 12.5 }),
            ink,
            true,
        );
    }
}

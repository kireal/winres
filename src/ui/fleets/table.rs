use super::*;
use crate::{history::percent, swarm::fleets::Worker};
use std::cmp::Ordering;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Column {
    #[default]
    Worker,
    State,
    Progress,
    Cpu,
    Memory,
    Age,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Filter {
    #[default]
    All,
    State(State),
    Stale,
}

#[derive(Default)]
pub(super) struct Table {
    filter: Filter,
    column: Column,
    descending: bool,
}

fn name(w: &Worker) -> &str {
    w.label.as_deref().unwrap_or(&w.id)
}

fn memory(w: &Worker) -> Option<f32> {
    w.reading()
        .memory
        .and_then(|[used, total]| percent(used, total))
}

impl Table {
    fn order<'a>(&self, f: &'a Snapshot, now: u64) -> Vec<&'a Worker> {
        let mut workers: Vec<_> = f
            .workers
            .iter()
            .filter(|w| match self.filter {
                Filter::All => true,
                Filter::State(s) => s == w.state,
                Filter::Stale => !f.worker_fresh(w, now),
            })
            .collect();
        workers.sort_by(|a, b| {
            let numeric = |w: &Worker| match self.column {
                Column::Cpu => w.cpu_pct,
                Column::Progress => w.progress_pct,
                _ => memory(w),
            };
            let order = match self.column {
                Column::Worker => name(a).to_lowercase().cmp(&name(b).to_lowercase()),
                Column::State => a.state.cmp(&b.state),
                Column::Age => f.worker_time(b).cmp(&f.worker_time(a)),
                _ => match (numeric(a), numeric(b)) {
                    (Some(v), Some(w)) => v.total_cmp(&w),
                    (None, Some(_)) => return Ordering::Greater,
                    (Some(_), None) => return Ordering::Less,
                    _ => Ordering::Equal,
                },
            };
            (if self.descending {
                order.reverse()
            } else {
                order
            })
            .then_with(|| a.id.cmp(&b.id))
        });
        workers
    }

    fn filters(&mut self, ui: &Ui, r: Rect, f: &Snapshot, s: &Summary) -> f32 {
        let pal = palette(ui.ctx());
        // Two digits cover all 32 worker slots. Keep every state at the
        // same x coordinate when a host expires or a count returns to zero.
        use State::*;
        let states = [
            Running,
            Pending,
            Interrupted,
            Failed,
            Unknown,
            Done,
            Terminated,
        ];
        let entries = std::iter::once((Filter::All, "All", f.workers.len()))
            .chain(states.into_iter().map(|key| {
                (
                    Filter::State(key),
                    key.label(),
                    s.states.get(&key).copied().unwrap_or(0),
                )
            }))
            .chain([(Filter::Stale, "Stale", s.stale)]);
        let total: usize = entries.clone().map(|(_, title, _)| title.len() + 4).sum();
        let step = r.width() / total as f32;
        let mut x = r.left();
        for (filter, title, count) in entries {
            let w = (title.len() + 4) as f32 * step;
            let area = rect(x, r.top(), w - 2., 27.);
            let response = click(ui, area, ("fleet-state", filter));
            let p = ui.painter();
            let tint = if self.filter == filter {
                field(p, area, pal.active_edge, pal.active_bg);
                pal.accent
            } else if response.hovered() || response.has_focus() {
                field(p, area, pal.edge, pal.raised);
                pal.bright
            } else if count == 0 {
                pal.dim
            } else {
                pal.text
            };
            center(
                p,
                area.center().x,
                area.center().y,
                format!("{title} {count}"),
                sans(if r.width() < 780. { 11.5 } else { 13. }),
                tint,
            );
            if response.clicked() {
                self.filter = filter;
            }
            x += w;
        }
        r.top() + 37.
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        id: &str,
        f: &Snapshot,
        s: &Summary,
        now: u64,
    ) {
        let pal = palette(ui.ctx());
        let y = self.filters(ui, r, f, s);
        let p = ui.painter();
        let head = rect(r.left(), y, r.width(), 32.);
        fill(p, head, pal.raised);
        let cells = columns(head);
        for (cell, (column, title)) in cells.iter().zip([
            (Column::Worker, "Worker"),
            (Column::State, "State"),
            (Column::Progress, "Progress"),
            (Column::Cpu, "CPU"),
            (Column::Memory, "Memory"),
            (Column::Age, "Age"),
        ]) {
            let res = click(ui, *cell, ("fleet-col", column));
            let active = column == self.column;
            let text = left(
                p,
                cell.left(),
                cell.center().y,
                title,
                sans(13.),
                if active || res.hovered() {
                    pal.bright
                } else {
                    pal.text
                },
            );
            if active {
                let icon = if self.descending {
                    Glyph::Down
                } else {
                    Glyph::Up
                };
                icon.paint(
                    p,
                    pos2(text.right() + 12., text.center().y),
                    10.,
                    pal.secondary,
                );
                hline(
                    p,
                    cell.left(),
                    cell.bottom() - 1.,
                    cell.width(),
                    pal.secondary,
                );
            }
            if res.clicked() {
                self.descending = if active {
                    !self.descending
                } else {
                    !matches!(column, Column::Worker | Column::State)
                };
                self.column = column;
            }
        }
        let workers = self.order(f, now);
        let body = r.with_min_y(head.bottom());
        if workers.is_empty() {
            center(
                p,
                body.center().x,
                body.center().y,
                if f.workers.is_empty() {
                    "No workers in this report."
                } else {
                    "No workers match this filter."
                },
                sans(15.),
                pal.muted,
            );
            return;
        }
        let height = body.height() / (body.height() / 53.).round().max(1.);
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt(("fleet-table", id, self.filter))
                .max_rect(body)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(body);
        child.spacing_mut().item_spacing.y = 0.;
        child.spacing_mut().scroll.dormant_handle_opacity = 0.72;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(&mut child, height, workers.len(), |ui, range| {
                let top = ui.cursor().top();
                for (offset, index) in range.enumerate() {
                    let area = rect(
                        body.left(),
                        top + offset as f32 * height,
                        body.width(),
                        height,
                    );
                    draw(ui, area, f, workers[index], now);
                }
            });
    }
}

fn columns(r: Rect) -> [Rect; 6] {
    let mut x = r.left() + 13.;
    let w = r.width() - 19.;
    [0.245, 0.155, 0.17, 0.12, 0.19, 0.12].map(|portion| {
        let width = w * portion;
        let cell = rect(x, r.top(), width - 10., r.height());
        x += width;
        cell
    })
}

fn draw(ui: &Ui, area: Rect, f: &Snapshot, w: &Worker, now: u64) {
    let pal = palette(ui.ctx());
    let p = ui.painter();
    let at = f.worker_time(w);
    let fresh = f.worker_fresh(w, now);
    let active = fresh && w.state == State::Running;
    let tint = if fresh {
        color(w.state).color(&pal)
    } else {
        pal.muted
    };
    let res = ui.interact(area, ui.scope_id().with(&w.id), Sense::hover());
    if res.hovered() {
        fill(p, area, blend(pal.panel, tint, 0.08));
    }
    let [who, state, progress, cpu, ram, since] = columns(area);
    let y = area.center().y;
    hline(p, area.left(), area.bottom() - 1., area.width(), pal.line);
    let label = |r: Rect, dy: f32, text: &str, font: FontId, color| {
        fit(
            p,
            rect(r.left(), y + dy - 10., r.width(), 20.),
            text,
            font,
            color,
            false,
        );
    };
    if let Some(title) = &w.label {
        label(who, -9., title, sans(14.), pal.bright);
        label(who, 10., &w.id, mono(11.5), pal.muted);
    } else {
        label(who, 0., &w.id, mono(12.5), pal.bright);
    }
    fill(p, rect(state.left(), y - 3., 6., 6.), tint);
    label(
        state.with_min_x(state.left() + 12.),
        0.,
        w.state.label(),
        sans(12.5),
        tint,
    );
    let value = if active { pal.text } else { pal.muted };
    if let Some(progress_pct) = w.progress_pct {
        label(
            progress,
            -8.,
            &format!("{progress_pct:.0}%"),
            mono(13.),
            if fresh { pal.bright } else { pal.muted },
        );
        segmented(
            p,
            rect(progress.left(), y + 6., progress.width() - 12., 7.),
            progress_pct,
            tint,
            6.,
        );
    } else {
        label(progress, 0., fmt::DASH, mono(13.), pal.muted);
    }
    label(
        cpu,
        if w.cpus.is_some() { -9. } else { 0. },
        &fmt::percent(w.cpu_pct),
        mono(13.),
        if active && w.cpu_pct.is_some() {
            pal.accent
        } else {
            pal.muted
        },
    );
    if let Some(n) = w.cpus {
        label(cpu, 10., &format!("{n} vCPU"), sans(11.5), pal.muted);
    }
    if let Some([used, total]) = w.reading().memory {
        label(ram, -8., &fmt::pair(used, total), mono(12.), value);
        segmented(
            p,
            rect(ram.left(), y + 6., ram.width() - 13., 7.),
            percent(used, total).unwrap_or_default(),
            if active { pal.memory } else { pal.muted },
            6.,
        );
    } else {
        let text = w
            .total_ram_bytes
            .map_or_else(|| fmt::DASH.to_owned(), |n| format!("— / {}", fmt::gb(n)));
        label(ram, 0., &text, mono(12.), pal.muted);
    }
    label(
        since,
        if fresh { 0. } else { -9. },
        &age(at, now),
        mono(12.),
        if fresh { pal.text } else { pal.warning },
    );
    if !fresh {
        label(since, 10., "Stale", sans(12.), pal.warning);
    }
    res.on_hover_text(format!(
        "{} · {}\nLast reported {} local",
        name(w),
        w.id,
        crate::archive::local_stamp(at as i64, true)
    ));
}

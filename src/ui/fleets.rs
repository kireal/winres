//! Private, local snapshots. The personal Swarm stays mounted while this
//! sheet is open. No reported identity can become a machine or job target.
mod table;
#[cfg(test)]
mod tests;

use super::{format as fmt, glyph::Glyph, reader::Reader, style::*, tree};
use crate::swarm::fleets::{self, Fleets, Snapshot, State, Summary};
use eframe::egui::*;
use std::time::Duration;

#[derive(Default)]
pub(super) struct Panel {
    reader: Reader<Fleets>,
    selected: String,
    table: table::Table,
    pub(super) trees: Option<tree::Panel>,
}

fn age(at: u64, now: u64) -> String {
    let sec = now.saturating_sub(at) / 1000;
    match sec {
        0..60 => format!("{sec}s"),
        60..3600 => format!("{}m", sec / 60),
        3600..86400 => format!("{}h {}m", sec / 3600, sec % 3600 / 60),
        _ => format!("{}d", sec / 86400),
    }
}

fn color(state: State) -> Tone {
    match state {
        State::Running => Tone::Live,
        State::Pending => Tone::Warning,
        State::Done => Tone::Info,
        State::Failed | State::Interrupted => Tone::Error,
        State::Unknown | State::Terminated => Tone::Neutral,
    }
}

impl Panel {
    pub(super) fn tasks() -> Self {
        Self {
            trees: Some(tree::Panel::tasks()),
            ..Default::default()
        }
    }

    pub(super) fn with_trees(grouped: bool) -> Self {
        Self {
            trees: Some(if grouped {
                tree::Panel::launchers()
            } else {
                tree::Panel::default()
            }),
            ..Default::default()
        }
    }
    #[cfg(test)]
    pub(super) fn empty_fixture() -> Self {
        Self {
            reader: Reader::fixture(Fleets::new()),
            ..Default::default()
        }
    }

    fn update(&mut self, ctx: &Context, private: bool) {
        self.reader.poll(ctx, Duration::from_secs(2), move || {
            fleets::load().map(|data| if private { mask(data) } else { data })
        });
    }

    pub(super) fn snapshot_ready(&mut self, ctx: &Context, private: bool) -> bool {
        if !self.reader.ready() {
            self.update(ctx, private);
        }
        self.reader.ready()
    }

    /// Returns true only on explicit navigation back to the personal dashboard.
    pub(super) fn show(&mut self, ui: &mut Ui, r: Rect, y: f32, private: bool) -> bool {
        let pal = palette(ui.ctx());
        let p = ui.painter();
        self.reader.refresh_button(ui, r, y);
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        self.update(ui.ctx(), private);
        let Some(fleets) = self.reader.contents(ui, r, "Reading fleet reports…") else {
            return false;
        };
        let now = fleets::now_ms();
        let area = r.with_min_y(r.top() + 10.);
        let side = area.with_max_x(area.left() + (area.width() * 0.198).clamp(180., 235.));
        let main = area.with_min_x(side.right() + 19.);
        let prior = self.selected.clone();
        // A private PNG has no user selection. An inserted name can renumber
        // its masked keys, so always show the newest observation on export.
        if private || !fleets.contains_key(&self.selected) {
            self.selected = fleets
                .iter()
                .max_by_key(|(_, f)| {
                    (
                        self.trees.is_some() && f.workers.iter().any(|w| w.processes.is_some()),
                        f.observed_ms,
                    )
                })
                .map(|(name, _)| name.clone())
                .unwrap_or_default();
        }
        if self.selected != prior {
            self.table = table::Table::default();
            if !prior.is_empty() && self.trees.is_some() {
                self.trees = Some(tree::Panel::default());
            }
        }
        let modes = rect(r.right() - 450., y - 15., 292., 30.);
        if !fleets.is_empty() {
            let current = tree::View::current(self.trees.as_ref());
            let next = current.tabs(ui, modes, &tree::VIEWS, true);
            if next != current {
                next.select(&mut self.trees);
                ui.ctx().request_repaint();
            }
        }
        let caption = rect(
            r.left() + 138.,
            y - 13.,
            modes.left() - r.left() - 150.,
            26.,
        );
        if let Some(fleet) = fleets.get(&self.selected)
            && let Some(panel) = &mut self.trees
        {
            fit(
                p,
                caption,
                &format!("{}  ·  Private", self.selected),
                sans(14.),
                pal.text,
                false,
            );
            let inputs = fleet
                .workers
                .iter()
                .map(|w| {
                    let fresh = fleet.worker_fresh(w, now);
                    let status = if !fresh {
                        ("Stale".into(), Tone::Warning)
                    } else if w.processes.is_none() {
                        ("No tree reported".into(), Tone::Neutral)
                    } else {
                        (w.state.label().to_owned(), color(w.state))
                    };
                    tree::Input {
                        id: tree::Source::Worker(w.id.clone()),
                        host: None,
                        title: w.label.as_ref().unwrap_or(&w.id).clone(),
                        state: status,
                        capacity: w.cpus.map(f32::from),
                        eligible: true,
                        contributes: fresh && w.state == State::Running,
                        memory: w.total_ram_bytes,
                        data: tree::Data::Report(fleet.observed_ms, w.processes.as_deref()),
                    }
                })
                .collect();
            panel.show(ui, r, inputs, true);
            return false;
        }
        fit(
            p,
            caption,
            if caption.width() < 234. {
                "Private"
            } else {
                "Agent reports  ·  Private to this PC"
            },
            sans(13.),
            pal.muted,
            false,
        );
        if selector(ui, side, fleets, now, &mut self.selected) {
            return true;
        }
        if self.selected != prior {
            self.table = table::Table::default();
        }
        if let Some(fleet) = fleets.get(&self.selected) {
            let summary = fleet.summary(now);
            let body = overview(ui, main, &self.selected, fleet, &summary, now);
            self.table
                .show(ui, body, &self.selected, fleet, &summary, now);
        } else {
            empty(ui, main);
        }
        false
    }
}

// Redact before selecting, sorting or preparing hover text for an export.
fn mask(data: Fleets) -> Fleets {
    data.into_values()
        .enumerate()
        .map(|(i, mut f)| {
            f.label = None;
            let mut sessions = std::collections::HashMap::new();
            let mut links = std::collections::HashMap::new();
            let mut labels = std::collections::HashMap::new();
            for (n, w) in f.workers.iter_mut().enumerate() {
                w.id = format!("Worker {:02}", n + 1);
                w.label = None;
                if let Some(tasks) = &mut w.processes {
                    let parents =
                        tree::masked_parents(tasks.iter().map(|t| (t.pid, t.ppid, t.start_ticks)));
                    for (i, t) in tasks.iter_mut().enumerate() {
                        t.name = format!("Process {:03}", i + 1);
                        t.pid = i as u32 + 100;
                        t.ppid = parents[i];
                        t.start_ticks = 1;
                        t.command_hint = None;
                        if let Some(label) = &mut t.task_label {
                            let next = labels.len() + 1;
                            let n = *labels.entry(label.clone()).or_insert(next);
                            *label = format!("Task {n:02}");
                        }
                        if let Some(label) = &mut t.ssh_link {
                            let next = links.len() + 1;
                            let n = *links.entry(label.clone()).or_insert(next);
                            *label = format!("link-{n}");
                        }
                        if let Some(run) = &mut t.launcher {
                            let next = sessions.len() + 1;
                            let n = *sessions.entry(run.clone()).or_insert(next);
                            run.agent = format!("Agent {n:02}");
                            run.session = format!("Run {n:02}");
                        }
                    }
                }
            }
            (format!("Fleet {}", i + 1), f)
        })
        .collect()
}

fn selector(ui: &mut Ui, r: Rect, fleets: &Fleets, now: u64, current: &mut String) -> bool {
    let pal = palette(ui.ctx());
    let p = ui.painter();
    let x = r.left();
    let y = r.top();
    vline(p, r.right() + 8., y, r.height(), pal.edge);
    let home = r.with_max_y(y + 51.);
    let back = click(ui, home, "personal-swarm");
    field(
        p,
        home,
        if back.hovered() { pal.accent } else { pal.edge },
        pal.inset,
    );
    Glyph::Computer.paint(p, pos2(x + 21., y + 25.), 20., pal.accent);
    left(p, x + 41., y + 17., "Personal", sans(14.5), pal.bright);
    left(p, x + 41., y + 35., "This PC + SSH", sans(12.), pal.muted);
    Glyph::ArrowRight.paint(p, pos2(r.right() - 16., y + 25.), 12., pal.muted);
    if back
        .on_hover_text("Open your personal Swarm. Saved SSH hosts may connect.")
        .clicked()
    {
        return true;
    }
    left(p, x + 4., y + 77., "REPORTED", mono(12.5), pal.muted);
    right(
        p,
        r.right() - 6.,
        y + 77.,
        fleets.len(),
        mono(12.5),
        pal.secondary,
    );
    let area = r.with_min_y(y + 94.);
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt("fleet-list")
            .max_rect(area)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(area);
    child.spacing_mut().item_spacing.y = 4.;
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            for (name, fleet) in fleets {
                let (row, _) = ui.allocate_exact_size(vec2(area.width() - 5., 60.), Sense::hover());
                let res = click(ui, row, ("fleet", name));
                let p = ui.painter();
                let active = current == name;
                if active || res.hovered() || res.has_focus() {
                    field(
                        p,
                        row,
                        if active {
                            blend(pal.edge, pal.secondary, 0.6)
                        } else {
                            pal.edge
                        },
                        if active {
                            blend(pal.panel, pal.secondary, 0.13)
                        } else {
                            pal.raised
                        },
                    );
                }
                let fresh = fleet.fresh(fleet.observed_ms, now);
                let top = row.top();
                fill(
                    p,
                    rect(x + 11., top + 16., 7., 7.),
                    if fresh { pal.accent } else { pal.warning },
                );
                let title = rect(x + 26., top + 8., row.width() - 33., 22.);
                fit(
                    p,
                    title,
                    name,
                    sans(14.),
                    if active { pal.secondary } else { pal.bright },
                    false,
                );
                let count = fleet.workers.len();
                let status = if fresh {
                    age(fleet.observed_ms, now)
                } else {
                    "Stale".into()
                };
                fit(
                    p,
                    title.translate(vec2(0., 21.)),
                    &format!(
                        "{count} worker{} · {status}",
                        if count == 1 { "" } else { "s" }
                    ),
                    sans(12.5),
                    if fresh { pal.muted } else { pal.warning },
                    false,
                );
                if res.on_hover_text(name).clicked() {
                    current.clone_from(name);
                }
            }
        });
    false
}

fn empty(ui: &Ui, r: Rect) {
    let pal = palette(ui.ctx());
    let p = ui.painter();
    let Pos2 { x, y } = r.center();
    Glyph::Swarm.paint(p, pos2(x, y - 82.), 38., pal.secondary);
    center(p, x, y - 32., "NO FLEETS YET", pal.display(28.), pal.bright);
    center(
        p,
        x,
        y + 2.,
        "Ask an agent to send a snapshot from its launcher to this PC.",
        sans(14.),
        pal.muted,
    );
    let cmd = r"Get-Content -Raw fleet.json | .\WinRes.exe swarm sync demo";
    let area = Rect::from_center_size(pos2(x, y + 51.), vec2(556., 42.));
    let target = click(ui, area, "copy-fleet-command");
    field(
        p,
        area,
        if target.hovered() {
            pal.accent
        } else {
            pal.edge
        },
        pal.inset,
    );
    center(p, x - 23., y + 51., cmd, mono(13.), pal.accent);
    let copied = ui
        .data(|d| d.get_temp::<f64>(target.id))
        .is_some_and(|until| ui.input(|i| i.time < until));
    center(
        p,
        area.right() - 33.,
        y + 51.,
        if copied { "Copied" } else { "Copy" },
        sans(13.),
        if copied { pal.accent } else { pal.text },
    );
    let id = target.id;
    if target
        .on_hover_text("Copy PowerShell command for the WinRes folder")
        .clicked()
    {
        ui.ctx().copy_text(cmd.to_owned());
        let now = ui.input(|i| i.time);
        ui.data_mut(|d| d.insert_temp(id, now + 1.5));
        ui.ctx().request_repaint_after(Duration::from_millis(1500));
    }
    center(
        p,
        x,
        y + 103.,
        "Reports update here automatically. WinRes never contacts the provider.",
        sans(13.),
        pal.muted,
    );
}

fn overview(ui: &Ui, r: Rect, name: &str, f: &Snapshot, s: &Summary, now: u64) -> Rect {
    let pal = palette(ui.ctx());
    let p = ui.painter();
    let x = r.left();
    let y = r.top();
    let fresh = f.fresh(f.observed_ms, now);
    let status = if fresh { pal.accent } else { pal.warning };
    let badge = rect(r.right() - 174., y + 4., 174., 29.);
    field(
        p,
        badge,
        blend(pal.edge, status, 0.4),
        blend(pal.inset, status, 0.07),
    );
    let ago = age(f.observed_ms, now);
    center(
        p,
        badge.center().x,
        badge.center().y,
        format!("{} · {ago} ago", if fresh { "Updated" } else { "STALE" }),
        mono(12.5),
        status,
    );
    let title = rect(x, y + 2., badge.left() - x - 12., 30.);
    fit(
        p,
        title,
        f.label.as_deref().unwrap_or(name),
        sans(21.),
        pal.bright,
        false,
    );
    ui.interact(title, ui.scope_id().with("fleet-title"), Sense::hover())
        .on_hover_text(format!(
            "{} · {name}",
            f.label.as_deref().unwrap_or("Fleet")
        ));
    let metrics = rect(x, y + 47., r.width(), 88.);
    field(p, metrics, pal.edge, pal.inset);
    let c = s.totals.coverage;
    let d = s.totals.reading;
    let running = c.active.count_ones();
    let coverage = |mask: u32| match mask.count_ones() {
        0 => "No readings".into(),
        n => format!("{n}/{running} reporting"),
    };
    let seen = f.workers.len() - s.stale;
    let n = f.workers.len();
    let metrics_text = [
        (
            "WORKERS",
            n.to_string(),
            format!("{seen} fresh · {} stale", s.stale),
            pal.secondary,
        ),
        (
            "RUNNING",
            s.states
                .get(&State::Running)
                .copied()
                .unwrap_or(0)
                .to_string(),
            format!("{running} fresh"),
            if fresh { pal.accent } else { pal.muted },
        ),
        ("CPU", fmt::percent(d.cpu), coverage(c.cpu), pal.network),
        (
            "MEMORY",
            fmt::percent(
                d.memory
                    .and_then(|[used, total]| crate::history::percent(used, total)),
            ),
            coverage(c.memory),
            pal.memory,
        ),
    ];
    let width = metrics.width() / 4.;
    for (i, (title, value, note, tint)) in metrics_text.into_iter().enumerate() {
        let sx = x + i as f32 * width;
        let sy = metrics.top();
        if i > 0 {
            vline(p, sx, sy + 14., 60., pal.edge);
        }
        left(p, sx + 15., sy + 18., title, mono(12.), pal.muted);
        left(p, sx + 15., sy + 44., value, pal.display(32.), tint);
        left(p, sx + 15., sy + 69., note, sans(12.5), pal.muted);
        let hint = match i {
            2 => d
                .capacity
                .map(|n| format!("Weighted across {n} reporting vCPUs")),
            3 => d
                .memory
                .map(|[used, total]| format!("{} in use", fmt::pair(used, total))),
            _ => None,
        };
        if let Some(hint) = hint {
            ui.interact(
                rect(sx, sy, width, metrics.height()),
                ui.scope_id().with(("fleet-metric", i)),
                Sense::hover(),
            )
            .on_hover_text(hint);
        }
    }
    let note = if fresh {
        format!(
            "Only fresh running workers contribute load. Readings expire after {}.",
            fmt::span(f.ttl_seconds)
        )
    } else {
        "Report expired. Rows show the last known states. A stale worker may still be running."
            .into()
    };
    hline(p, x, r.bottom() - 33., r.width(), pal.line);
    fit(
        p,
        r.with_min_y(r.bottom() - 27.),
        &note,
        sans(12.5),
        if fresh { pal.muted } else { pal.warning },
        false,
    );
    r.with_min_y(metrics.bottom() + 10.)
        .with_max_y(r.bottom() - 35.)
}

//! Current task assignments have stronger identity than the historical
//! app samples. Keep them separate from the time controls and SQLite.
use super::*;
use crate::{
    process::tree::Totals as Cost,
    ui::tree::{
        Source,
        brief::{self, Job, Snapshot},
    },
};
use std::{fmt::Write, sync::Arc};

#[derive(Default)]
pub(super) struct View {
    pub frozen: Option<Arc<Snapshot>>,
    selected: Option<Source>,
    ram: bool,
    pub(super) open: Option<Id>,
    scope: Option<Scope>,
    copied: Option<f64>,
    show_all: bool,
    reveal: bool,
}

const TOP: usize = 5;

struct Scope {
    data: Arc<Snapshot>,
    host: Option<usize>,
    ram: bool,
    jobs: Vec<(usize, Cost)>,
    other: Cost,
    other_partial: bool,
    total: Cost,
    support: Cost,
    partial: bool,
}

impl Scope {
    fn new(data: &Arc<Snapshot>, host: Option<usize>, ram: bool) -> Self {
        let mut jobs = Vec::new();
        let mut total = Cost::default();
        let mut support = Cost::default();
        let (live, expected) = data.coverage();
        let mut partial = host.map_or(data.partial || live < expected, |i| data.hosts[i].partial);
        for (i, job) in data.jobs.iter().enumerate() {
            if let Some(cost) = job.cost(host) {
                if job.support {
                    support.add(cost);
                } else {
                    total.add(cost);
                    partial |= data.partial_for(job, host);
                    jobs.push((i, cost));
                }
            }
        }
        jobs.sort_by(|a, b| brief::compare(b.1, a.1, ram));
        let mut other = Cost::default();
        let mut other_partial = false;
        for &(i, cost) in jobs.iter().skip(TOP) {
            other.add(cost);
            other_partial |= data.partial_for(&data.jobs[i], host);
        }
        Self {
            data: data.clone(),
            host,
            ram,
            jobs,
            other,
            other_partial,
            total,
            support,
            partial,
        }
    }

    fn job(&self, rank: usize) -> (&Job, Cost) {
        let (i, cost) = self.jobs[rank];
        (&self.data.jobs[i], cost)
    }

    fn coverage(&self) -> String {
        if let Some(i) = self.host {
            return if self.data.hosts[i].measured {
                "Measured"
            } else {
                "No reading"
            }
            .into();
        }
        let (n, all) = self.data.coverage();
        format!("{n}/{all} {} measured", fmt::hosts(all))
    }

    fn text(&self) -> String {
        let noun = if self.jobs.len() == 1 {
            "task"
        } else {
            "tasks"
        };
        let mut text = format!(
            "Task report · {} · {} local\n{} · {} {noun} · {}\n",
            self.data.scope(self.host),
            self.data.when,
            self.coverage(),
            self.jobs.len(),
            brief::amounts(self.total, self.partial)
        );
        for &(i, cost) in &self.jobs {
            let job = &self.data.jobs[i];
            let _ = write!(text, "\n{} · {}", job.name, job.agent);
            let commands = job.commands_on(self.host);
            if commands > 1 {
                let _ = write!(text, " ({commands} similar commands)");
            } else if !job.reported {
                text.push_str(" (estimated task)");
            }
            if !job.session.is_empty() {
                let _ = write!(text, " · {}", job.session);
            }
            let _ = writeln!(
                text,
                " · {}",
                brief::amounts(cost, self.data.partial_for(job, self.host))
            );
            if self.host.is_none() {
                for (&i, &part) in &job.hosts {
                    let h = &self.data.hosts[i];
                    let _ = writeln!(text, "  {} · {}", h.name, brief::amounts(part, h.partial));
                }
            }
        }
        if self.support.count > 0 {
            let _ = writeln!(
                text,
                "\nAgent overhead (excluded) · {}",
                brief::amounts(self.support, self.partial)
            );
        }
        text.push_str("\nCurrent tasks only. Unreported labels are estimates. ~ partial · — unavailable. Shared memory may count more than once.");
        text
    }
}

impl View {
    pub fn show(&mut self, ui: &mut Ui, r: Rect, y: f32, guide: &Byte, data: Arc<Snapshot>) {
        let pal = palette(ui.ctx());
        let frozen = self.frozen.is_some();
        if action(
            ui,
            rect(r.right() - 267., y - 14., 100., 28.),
            if frozen { "Resume" } else { "Freeze" },
            if frozen { Glyph::Play } else { Glyph::Pause },
        ) {
            self.frozen = (!frozen).then(|| data.clone());
            ui.ctx().request_repaint();
        }
        let side = r
            .with_max_x(r.left() + (r.width() * 0.21).clamp(172., 225.))
            .with_min_y(r.top() + 10.);
        let main = r.with_min_x(side.right() + 14.).with_min_y(side.top());
        self.hosts(ui, side, &data);
        let host = self
            .selected
            .as_ref()
            .and_then(|id| data.hosts.iter().position(|h| &h.id == id && h.eligible));
        if self.selected.is_some() && host.is_none() {
            center(
                ui.painter(),
                main.center().x,
                main.center().y,
                "Machine unavailable. Select another host.",
                sans(15.),
                pal.muted,
            );
            return;
        }
        // Snapshots are immutable. Hovering and scrolling can reuse the
        // same ranking and totals until a new reading or a change of scope.
        let scope = self
            .scope
            .take()
            .filter(|s| s.host == host && s.ram == self.ram && Arc::ptr_eq(&s.data, &data))
            .unwrap_or_else(|| Scope::new(&data, host, self.ram));
        let now = ui.input(|i| i.time);
        let copied = self.copied.is_some_and(|t| t > now);
        if action(
            ui,
            rect(r.right() - 158., y - 14., 116., 28.),
            if copied { "Copied" } else { "Copy text" },
            if copied { Glyph::Check } else { Glyph::List },
        ) {
            ui.ctx().copy_text(scope.text());
            self.copied = Some(now + 1.5);
            ui.ctx().request_repaint_after(Duration::from_millis(1510));
        }
        let p = ui.painter().clone();
        let summary = main.with_max_y(main.top() + 73.);
        field(&p, summary, pal.line, pal.inset);
        let title = if frozen { "Frozen" } else { "Live" };
        let tag = right(
            &p,
            summary.right() - 14.,
            summary.top() + 18.,
            format!("{title}  ·  {}  ·  {}", data.when, scope.coverage()),
            mono(12.),
            if scope.partial {
                pal.warning
            } else {
                pal.muted
            },
        );
        fit(
            &p,
            rect(
                main.left() + 14.,
                main.top() + 5.,
                tag.left() - main.left() - 22.,
                26.,
            ),
            data.scope(host),
            sans(15.),
            pal.bright,
            false,
        );
        let n = scope.jobs.len();
        let label = if n == 1 {
            "1 task".into()
        } else {
            format!("{n} tasks")
        };
        let parts = [
            (label, pal.bright),
            (
                format!("{} cores", brief::value(scope.total, scope.partial, true)),
                pal.accent,
            ),
            (brief::value(scope.total, scope.partial, false), pal.memory),
        ];
        for (i, (value, ink)) in parts.iter().enumerate() {
            left(
                &p,
                main.left() + 14. + i as f32 * main.width() / 3.,
                summary.top() + 48.,
                value,
                pal.display(25.),
                *ink,
            );
        }
        let note = main.with_min_y(main.bottom() - 80.);
        let mut list = main
            .with_min_y(summary.bottom() + 10.)
            .with_max_y(note.top() - 10.);
        // Retain the task as the scope changes, even if it drops below
        // the first five rows. Never substitute a different machine's cost.
        let footer = (n > TOP + 1).then(|| list.with_min_y(list.bottom() - 35.));
        if let Some(r) = footer {
            list.set_bottom(r.top());
        }
        let selected = self
            .open
            .and_then(|id| scope.jobs.iter().position(|(i, _)| data.jobs[*i].id == id));
        if let Some(i) = selected {
            // User navigation can reveal a task, live changes in rank
            // must never switch the footer action or move the scrollbar.
            self.show_all |= self.reveal && footer.is_some() && i >= TOP;
            let (job, cost) = scope.job(i);
            let key = host.map_or(job.id, |i| job.id.with(&data.hosts[i].id));
            list = data.history.show(
                ui,
                list,
                key,
                &format!("{}  ·  {}", job.agent, job.name),
                cost,
                data.partial_for(job, host),
            );
        } else {
            self.open = None;
        }
        let header = list.with_max_y(list.top() + 34.);
        self.rows(ui, header, list.bottom(), footer, &scope, selected);
        field(&p, note, pal.edge, pal.inset);
        let x = note.left() + 62.;
        guide.avatar(&p, rect(note.left() + 10., note.center().y - 20., 40., 40.));
        let tip = if n > 0 {
            data.describe(scope.job(selected.unwrap_or(0)).0, host, self.ram)
        } else if host.is_some_and(|i| !data.hosts[i].measured) || data.coverage().0 == 0 {
            "No live task readings. Missing machines are excluded.".into()
        } else {
            "No measured agent tasks here. Ordinary apps appear in Usage.".into()
        };
        let line = rect(x, note.top() + 8., note.right() - x - 10., 41.);
        let text = p.layout(tip.clone(), sans(13.5), pal.bright, line.width());
        p.with_clip_rect(line)
            .galley(line.left_top(), text, pal.bright);
        let mut help = "~ partial  ·  — unavailable".to_owned();
        if scope.support.count > 0 {
            help = format!(
                "Agent overhead excluded  ·  {}",
                brief::amounts(scope.support, scope.partial)
            );
        }
        fit(
            &p,
            rect(x, note.bottom() - 29., line.width(), 22.),
            &help,
            sans(12.),
            pal.muted,
            false,
        );
        self.scope = Some(scope);
        ui.interact(note,ui.scope_id().with("task-explanation"),Sense::hover()).on_hover_text(format!("{tip}\n{help}\nTotals cover measured tasks. Shared memory may count more than once."));
    }

    fn hosts(&mut self, ui: &mut Ui, r: Rect, data: &Snapshot) {
        let pal = palette(ui.ctx());
        let p = ui.painter();
        fill(p, r, pal.inset);
        left(
            p,
            r.left() + 12.,
            r.top() + 17.,
            "REPORT ON",
            mono(12.),
            pal.muted,
        );
        let body = r.with_min_y(r.top() + 34.);
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(body)
                .id_salt("report-machines")
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(body);
        let mut items = Vec::new();
        if data.swarm {
            items.push((None, "Personal Swarm", true));
        }
        for h in data.hosts.iter().filter(|h| h.eligible) {
            items.push((data.swarm.then_some(&h.id), h.name.as_str(), h.measured));
        }
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(&mut child, |ui| {
                for (id, label, live) in items {
                    let (row, res) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 35.), Sense::click());
                    let p = ui.painter();
                    let active = self.selected.as_ref() == id;
                    if active || res.hovered() {
                        fill(
                            p,
                            row,
                            if active {
                                blend(pal.raised, pal.accent, 0.13)
                            } else {
                                pal.raised
                            },
                        );
                    }
                    let tint = if !live {
                        pal.warning
                    } else if active {
                        pal.accent
                    } else {
                        pal.text
                    };
                    let icon = if id.is_none() && data.swarm {
                        Glyph::Swarm
                    } else {
                        Glyph::Computer
                    };
                    icon.paint(p, pos2(row.left() + 17., row.center().y), 15., tint);
                    fit(
                        p,
                        row.with_min_x(row.left() + 33.)
                            .with_max_x(row.right() - 9.),
                        label,
                        sans(13.),
                        tint,
                        false,
                    );
                    if res.on_hover_text(label).clicked() {
                        self.selected = id.cloned();
                        self.reveal = true;
                        self.copied = None;
                        self.show_all = false;
                    }
                }
            });
    }
}

fn columns(r: Rect) -> [Rect; 4] {
    let cell = |x, w| rect(x, r.top(), w, r.height());
    let end = r.right() - 12.;
    let cpu = end - 215.;
    let agent = r.left() + (cpu - r.left()) * 0.59;
    [
        cell(r.left() + 9., agent - r.left() - 17.),
        cell(agent, cpu - agent - 6.),
        cell(cpu, 96.),
        cell(cpu + 102., 113.),
    ]
}

impl View {
    fn rows(
        &mut self,
        ui: &mut Ui,
        header: Rect,
        bottom: f32,
        footer: Option<Rect>,
        scope: &Scope,
        selected: Option<usize>,
    ) {
        let pal = palette(ui.ctx());
        let reveal = std::mem::take(&mut self.reveal);
        let p = ui.painter();
        fill(p, header, pal.inset);
        for (i, label) in ["Task", "Agent", "CPU cores", "RAM"]
            .into_iter()
            .enumerate()
        {
            let cell = columns(header.with_max_x(header.right() - 8.))[i];
            let selected = i >= 2 && self.ram == (i == 3);
            if i >= 2 && click(ui, cell, ("order-report", i)).clicked() {
                self.ram = i == 3;
                self.reveal = true;
                ui.ctx().request_repaint();
            }
            if selected {
                let text = p.layout_no_wrap(label.into(), sans(13.), pal.accent);
                Glyph::Down.paint(
                    p,
                    pos2(cell.right() - text.size().x - 9., cell.center().y),
                    11.,
                    pal.accent,
                );
            }
            fit(
                p,
                cell,
                label,
                sans(13.),
                if selected { pal.accent } else { pal.muted },
                i >= 2,
            );
        }
        let body = header.with_min_y(header.bottom()).with_max_y(bottom);
        if scope.jobs.is_empty() {
            center(
                p,
                body.center().x,
                body.center().y,
                "No measured tasks",
                sans(14.),
                pal.muted,
            );
            return;
        }
        let mut lines = Vec::new();
        if let Some(footer) = footer {
            let cells = columns(footer.with_max_x(footer.right() - 8.));
            field(p, footer, pal.line, pal.inset);
            let res = click(ui, footer, ("all-report-tasks", self.show_all));
            let label = if self.show_all {
                "Show top 5".into()
            } else {
                format!("Other ({})  ·  Show all", scope.jobs.len() - TOP)
            };
            fit(
                p,
                cells[0].with_max_x(cells[1].right()),
                &label,
                sans(13.),
                if res.hovered() {
                    pal.bright
                } else {
                    pal.network
                },
                false,
            );
            if !self.show_all {
                for (i, cpu, tint) in [(2, true, pal.accent), (3, false, pal.memory)] {
                    fit(
                        p,
                        cells[i],
                        &brief::value(scope.other, scope.other_partial, cpu),
                        mono(13.),
                        tint,
                        true,
                    );
                }
            }
            if res.clicked() {
                self.show_all = !self.show_all;
                if self.show_all {
                    self.reveal = true;
                } else if selected.is_some_and(|i| i >= TOP) {
                    self.open = None;
                }
                ui.ctx().request_repaint();
            }
        }
        let n = if self.show_all || footer.is_none() {
            scope.jobs.len()
        } else {
            TOP
        };
        for i in 0..n {
            let (job, t) = scope.job(i);
            lines.push((job, scope.host, t, false));
            if scope.host.is_none() && self.open == Some(job.id) {
                for (&i, &cost) in &job.hosts {
                    lines.push((job, Some(i), cost, true));
                }
            }
        }
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(body)
                .id_salt(("reported-tasks", &self.selected, self.ram, self.show_all))
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(body);
        child.spacing_mut().item_spacing.y = 0.;
        let height = 44.;
        let mut scroll = ScrollArea::vertical().auto_shrink([false, false]);
        if reveal && let Some(i) = selected {
            // Scroll only enough to fit the selected task and its machines.
            let end = i + 1 + lines.len() - n;
            let first = (end as f32 - body.height() / height)
                .ceil()
                .clamp(0., i as f32);
            scroll = scroll.vertical_scroll_offset(first * height);
        }
        scroll.show_rows(&mut child, height, lines.len(), |ui, range| {
            let top = ui.cursor().top();
            for i in range.clone() {
                let (job, host, cost, sub) = lines[i];
                let row = rect(
                    body.left(),
                    top + (i - range.start) as f32 * height,
                    body.width() - 8.,
                    height,
                );
                let p = ui.painter();
                let cells = columns(row);
                let open = self.open == Some(job.id);
                if sub {
                    let source = &scope.data.hosts[host.unwrap()].id;
                    let res = click(ui, row, ("report-host", job.id, source));
                    fill(p, row, if res.hovered() { pal.raised } else { pal.inset });
                    if res
                        .on_hover_text("Show this task on this machine")
                        .clicked()
                    {
                        self.selected = Some(source.clone());
                        self.reveal = true;
                        self.copied = None;
                        self.show_all = false;
                        ui.ctx().request_repaint();
                    }
                    let cell = cells[0].with_max_x(cells[1].right());
                    Glyph::Computer.paint(
                        p,
                        pos2(cell.left() + 26., cell.center().y),
                        15.,
                        pal.secondary,
                    );
                    fit(
                        p,
                        cell.with_min_x(cell.left() + 42.),
                        scope.data.scope(host),
                        sans(13.),
                        pal.text,
                        false,
                    );
                } else {
                    let res = click(ui, row, ("report-task", job.id));
                    if res.hovered() || open {
                        fill(p, row, blend(pal.panel, pal.network, 0.08));
                    }
                    let mut name = cells[0];
                    let icon = if open { Glyph::Down } else { Glyph::ArrowRight };
                    icon.paint(p, pos2(name.left() + 5., name.center().y), 11., pal.network);
                    name.set_left(name.left() + 18.);
                    let mut location = if scope.host.is_some() {
                        String::new()
                    } else if job.hosts.len() == 1 {
                        scope.data.hosts[*job.hosts.keys().next().unwrap()]
                            .name
                            .clone()
                    } else {
                        format!("{} hosts", job.hosts.len())
                    };
                    let commands = job.commands_on(scope.host);
                    if commands > 1 {
                        location = if location.is_empty() {
                            format!("{commands} commands")
                        } else {
                            format!("{commands} commands  ·  {location}")
                        };
                    }
                    for (cell, title, subtitle, tint) in [
                        (name, &job.name, &location, pal.bright),
                        (cells[1], &job.agent, &job.session, pal.secondary),
                    ] {
                        let dy = if subtitle.is_empty() { 0. } else { -8. };
                        fit(
                            p,
                            cell.translate(vec2(0., dy)),
                            title,
                            sans(14.),
                            tint,
                            false,
                        );
                        fit(
                            p,
                            cell.translate(vec2(0., 10.)),
                            subtitle,
                            sans(11.5),
                            pal.muted,
                            false,
                        );
                    }
                    if res
                        .on_hover_text(format!(
                            "{}\n{}",
                            if job.reported {
                                "Reported task"
                            } else if commands > 1 {
                                "Similar commands grouped by agent and activity"
                            } else {
                                "Estimated from this process family"
                            },
                            scope.data.describe(job, host, self.ram)
                        ))
                        .clicked()
                    {
                        self.open = (!open).then_some(job.id);
                        self.reveal = !open;
                        ui.ctx().request_repaint();
                    }
                }
                let partial = scope.data.partial_for(job, host);
                for (j, metric, tint) in [(2, true, pal.accent), (3, false, pal.memory)] {
                    let cell = cells[j];
                    let resource = if metric { cost.cpu } else { cost.memory as f32 };
                    let all = if sub { job.total } else { scope.total };
                    let divisor = if metric { all.cpu } else { all.memory as f32 };
                    let dy = if divisor > 0. { -4. } else { 0. };
                    fit(
                        p,
                        cell.translate(vec2(0., dy)),
                        &brief::value(cost, partial, metric),
                        mono(13.),
                        if sub { pal.text } else { tint },
                        true,
                    );
                    if divisor > 0. && brief::known(cost, !metric) {
                        segmented(
                            p,
                            rect(cell.right() - 80., cell.center().y + 9., 80., 3.),
                            100. * resource / divisor,
                            tint,
                            5.,
                        );
                    }
                }
                hline(p, row.left(), row.bottom() - 1., row.width(), pal.line);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn task_report_text_projects_one_machine_and_separates_support() {
        let data = Arc::new(brief::fixture());
        let all = Scope::new(&data, None, false);
        assert_eq!(all.job(0).0.name, "Load files");
        assert_eq!((all.total.cpu, all.total.memory), (10., 14 << 30));
        assert_eq!(all.support.cpu, 15.);
        let text = all.text();
        assert!(text.contains("2/3 hosts measured") && text.contains("~10.00 cores"));
        assert!(text.contains("GPU worker · 6.00 cores · 3.00 GiB"));
        assert!(text.contains("Agent overhead (excluded)") && !text.contains("Background"));
        let local = Scope::new(&data, Some(0), true);
        assert_eq!(local.job(0).0.name, "Compile");
        assert!(!local.partial);
        let text = local.text();
        assert!(text.contains("This PC") && text.contains("3.00 cores · 10.00 GiB"));
        assert!(!text.contains("GPU worker") && !text.contains("Test"));
        let remote = Scope::new(&data, Some(1), true);
        assert_eq!(all.total.memory, local.total.memory + remote.total.memory);
        assert_eq!(all.total.cpu, local.total.cpu + remote.total.cpu);
        assert!(!remote.text().contains("This PC") && !remote.text().contains("overhead"));
        let absent = Scope::new(&data, Some(2), true);
        assert!(absent.text().contains("No reading") && !absent.text().contains("0.00 cores"));
    }

    #[test]
    fn long_report_keeps_the_tail_and_exports_every_task_in_the_chosen_scope() {
        use crate::ui::{
            Dialog,
            tests::{click_label, fixture, labels, render},
        };
        let (ctx, mut app) = fixture();
        app.private = true;
        let size = vec2(960., 630.);
        app.dialog = Some(Dialog::Report);
        let mut data = brief::fixture();
        for i in 0..12 {
            let mut job = brief::fixture().jobs.remove(1);
            job.id = Id::unique(("extra-task", i));
            job.name = format!("Compile {i}");
            data.jobs.push(job);
        }
        let data = Arc::new(data);
        assert!(
            Scope::new(&data, Some(0), false)
                .text()
                .contains("Compile 11")
        );
        app.report.open_tasks();
        app.report.tasks.as_mut().unwrap().frozen = Some(data);
        let frame = |app: &mut crate::ui::App| render(&ctx, app, size, vec![]);
        let has = |out: &FullOutput, label: &str| labels(out).any(|(s, _)| s == label);
        frame(&mut app);
        let out = frame(&mut app);
        assert!(has(&out, "15 tasks") && !has(&out, "Compile 11"));
        let position = |out: &FullOutput, name: &str| {
            labels(out)
                .filter(|(s, _)| *s == name)
                .last()
                .unwrap_or_else(|| panic!("missing {name}"))
                .1
        };
        let rest = "Other (10)  ·  Show all";
        let fixed = [position(&out, "CPU cores"), position(&out, "RAM")];
        let footer = position(&out, rest).left_top();
        click_label(&ctx, &mut app, size, "Compile 1");
        let expanded = frame(&mut app);
        let fifth = position(&expanded, "Compile 1");
        assert!(fifth.top() > fixed[0].bottom() && fifth.bottom() < footer.y);
        let view = app.report.tasks.as_mut().unwrap();
        let mut snapshot = view.frozen.take().unwrap();
        view.scope = None;
        // Demote the selected row one position, as a new sample might.
        let data = Arc::get_mut(&mut snapshot).unwrap();
        data.jobs.swap(5, 6);
        view.frozen = Some(snapshot);
        let tick = frame(&mut app);
        assert!(has(&tick, rest) && !has(&tick, "Show top 5"));
        click_label(&ctx, &mut app, size, rest);
        assert!(has(&frame(&mut app), "Compile 1"));
        click_label(&ctx, &mut app, size, "Show top 5");
        click_label(&ctx, &mut app, size, "Load files");
        for metric in ["RAM", "CPU cores"] {
            crate::ui::tests::click_at(&ctx, &mut app, size, position(&out, metric).center());
            let next = frame(&mut app);
            assert_eq!(
                fixed,
                [position(&next, "CPU cores"), position(&next, "RAM")]
            );
            // RAM puts this task below the first five. Keep it and the footer visible.
            assert_eq!(position(&next, "Show top 5").left_top(), footer);
            let task = position(&next, "Load files");
            assert!(task.top() >= fixed[0].bottom() && task.bottom() < footer.y);
            let view = app.report.tasks.as_ref().unwrap();
            assert!(view.open.is_some());
            assert_eq!(view.scope.as_ref().unwrap().ram, metric == "RAM");
        }
        click_label(&ctx, &mut app, size, "Show top 5");
        click_label(&ctx, &mut app, size, rest);
        assert!(has(&frame(&mut app), "Show top 5"));
        // The same host appears under single-machine jobs. Click the sidebar.
        let out = frame(&mut app);
        let pos = labels(&out)
            .find(|(s, r)| *s == "GPU worker" && r.left() < 230.)
            .unwrap()
            .1
            .center();
        for pressed in [true, false] {
            render(
                &ctx,
                &mut app,
                size,
                vec![
                    eframe::egui::Event::PointerMoved(pos),
                    eframe::egui::Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        let out = frame(&mut app);
        assert!(has(&out, "2 tasks") && !has(&out, "Show top 5"));
        click_label(&ctx, &mut app, size, "Copy text");
        assert!(has(&frame(&mut app), "Copied"));
    }
}

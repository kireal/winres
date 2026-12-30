//! A declaration can join branches on several hosts in this panel only.
//! Unreported families keep the host and process birth as their identity.
use super::*;
use crate::{
    archive::cli::jobs::{self, TreeJob},
    process::tree::{Declaration, Origin, Part, Run, Work},
    ui::reader::Reader,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    time::{Duration, Instant},
};

pub(super) type Id = (Origin, Option<Source>);
pub(super) type Runs = BTreeSet<Id>;

#[derive(Default)]
pub(super) struct Branches {
    title: String,
    pub parts: Vec<Part>,
    pub missing: BTreeSet<Option<String>>,
}

pub(super) struct Group {
    id: Id,
    title: String,
    pub run: Run,
    pub visible: Vec<Visible>,
    usage: Usage,
}

#[derive(Default)]
pub(super) struct Groups {
    pub read_board: bool,
    pub all_hosts: bool,
    /// Longest wait for the other hosts after a first new sample.
    pub pace: Duration,
    waiting: Option<Instant>,
    from_dashboard: bool,
    reader: Reader<Vec<TreeJob>>,
    jobs: Vec<TreeJob>,
    // Pin each declaration to the first matching process birth. In
    // particular a recycled PID must never inherit an existing group.
    bound: HashMap<String, (Source, Key)>,
    hosts: Vec<(Source, Option<f32>, bool)>,
    pub items: Vec<Group>,
    pub tasks: analytics::View,
    pub usage: usage::View,
    collapsed: bool,
    compact: bool,
    overrides: HashMap<Id, bool>,
    query: String,
}

impl Groups {
    pub fn expanded(&self) -> Self {
        // Opening the sheet must keep both sides of the handoff visible
        // while the first board read is in flight. Keep the birth pins too.
        Self {
            from_dashboard: true,
            jobs: self.jobs.clone(),
            bound: self.bound.clone(),
            tasks: self.tasks.expanded(),
            usage: self.usage.expanded(),
            ..Default::default()
        }
    }

    pub fn resume(&mut self, sheet: Self) {
        if !sheet.from_dashboard || self.all_hosts != sheet.all_hosts {
            return;
        }
        // Keep the claims and process births observed while the sheet
        // owned the sampler. A later process can reuse the same PID.
        if self.bound != sheet.bound || self.jobs != sheet.jobs {
            self.hosts.clear();
        }
        if sheet.reader.ready() {
            self.reader = sheet.reader;
            self.jobs = sheet.jobs;
        }
        self.bound = sheet.bound;
        self.tasks.resume_history(sheet.tasks);
        self.usage.history = sheet.usage.history;
    }

    pub fn closed(&self, i: usize) -> bool {
        let group = &self.items[i];
        // One desktop app can have dozens of helpers. Keep other runs
        // visible on the dashboard and open cross-host paths first.
        let single = self.compact && self.items.len() > 1 && group.run.hosts == 1;
        self.overrides
            .get(&group.id)
            .copied()
            .unwrap_or(self.collapsed || single)
    }

    pub fn toggle(&mut self, i: usize) {
        self.overrides
            .insert(self.items[i].id.clone(), !self.closed(i));
    }

    pub fn set_all(&mut self, closed: bool) {
        self.collapsed = closed;
        self.overrides.clear();
    }

    pub fn failed(&self) -> bool {
        self.read_board && matches!(self.reader.latest(), Some(Err(_)))
    }

    fn poll(&mut self, ctx: &Context) -> bool {
        if !self.read_board {
            return false;
        }
        let failed = self.failed();
        self.reader
            .poll(ctx, Duration::from_secs(3), jobs::tree_jobs);
        let availability_changed = self.failed() != failed;
        let Some(result) = self.reader.latest() else {
            return false;
        };
        let Ok(jobs) = result else {
            // An unreadable board withdraws its claims, not the recorded
            // process births. A retry must never adopt a recycled PID.
            let changed = availability_changed || !self.jobs.is_empty();
            self.jobs.clear();
            return changed;
        };
        if jobs.is_empty() {
            self.bound.clear();
        }
        if *jobs == self.jobs {
            return availability_changed;
        }
        self.jobs.clone_from(jobs);
        self.bound
            .retain(|id, _| jobs.iter().any(|job| &job.id == id));
        true
    }

    fn bindings(&mut self, m: &Machine, forest: &Forest) -> HashMap<Key, Declaration> {
        let Some(host) = m.host else {
            return HashMap::new();
        };
        let mut registered = HashMap::<Key, Option<Declaration>>::new();
        for j in self.jobs.iter().filter(|j| j.host == host) {
            let Some(node) = forest
                .nodes
                .iter()
                .find(|n| n.task.pid == j.pid && n.task.name == j.name)
            else {
                continue;
            };
            let key = node.task.key();
            if key.1 == 0 || (m.id == Source::Local && key.1 / 1000 > j.started_ms as u64) {
                continue;
            }
            let pinned = self
                .bound
                .entry(j.id.clone())
                .or_insert_with(|| (m.id.clone(), key));
            if pinned.0 != m.id || pinned.1 != key {
                continue;
            }
            let link = Declaration {
                launcher: j.launcher.clone(),
                task_label: Some(j.task.clone()),
                command_hint: j.command_hint.clone(),
                ssh_link: j.ssh_link.clone(),
            };
            registered
                .entry(key)
                .and_modify(|prior| {
                    if prior.as_ref() != Some(&link) {
                        *prior = None;
                    }
                })
                .or_insert(Some(link));
        }
        registered
            .into_iter()
            .filter_map(|(key, tag)| Some((key, tag?)))
            .collect()
    }

    // Every rebuild joins all hosts. Wait for one sample from each instead
    // of repeating the work as they arrive. A slow host cannot hold back
    // the others for more than one interval.
    fn samples_due(&mut self, ctx: &Context, machines: &[Machine], frozen: bool) -> bool {
        if !machines.iter().any(|m| m.fresh) {
            return false;
        }
        let since = *self.waiting.get_or_insert_with(Instant::now);
        let mut live = machines
            .iter()
            .filter(|m| m.contributes && m.forest.is_some());
        // Freezing must settle on the samples already held.
        if frozen || live.all(|m| m.fresh) {
            return true;
        }
        let left = self.pace.saturating_sub(since.elapsed());
        if !left.is_zero() {
            ctx.request_repaint_after(left);
        }
        left.is_zero()
    }

    pub fn refresh(
        &mut self,
        ctx: &Context,
        machines: &mut [Machine],
        filter: &Filter,
        selected: Option<&Source>,
        frozen: bool,
        board: Option<&Totals>,
    ) {
        let changed = !frozen && self.poll(ctx);
        let hosts = machines.iter().enumerate().map(|(i, m)| {
            let factor = match board {
                Some(totals) if !filter.tasks => totals.share(i, 1.),
                _ => m.capacity.map(|c| c / 100.),
            };
            (&m.id, factor, m.contributes)
        });
        if !changed
            && !machines.iter().any(|m| m.dirty)
            && self.hosts.len() == hosts.len()
            && hosts
                .clone()
                .zip(&self.hosts)
                .all(|((id, c, live), old)| id == &old.0 && c == old.1 && live == old.2)
            && !self.samples_due(ctx, machines, frozen)
        {
            return;
        }
        self.waiting = None;
        self.hosts.clear();
        self.hosts
            .extend(hosts.map(|(id, c, live)| (id.clone(), c, live)));
        let mut groups = BTreeMap::<Id, Branches>::new();
        let mut missing = Vec::new();
        let needle = filter.query.trim().to_lowercase();
        self.compact = board.is_some();
        if filter.focus.is_none() && needle != self.query {
            self.query = needle.clone();
            self.set_all(false);
        }
        for (machine, m) in machines.iter_mut().enumerate() {
            m.dirty = false;
            m.fresh = false;
            let factor = self.hosts[machine].1;
            if !filter.tasks && board.is_some() && factor.is_none() {
                continue;
            }
            let Some(forest) = m.forest.as_ref() else {
                continue;
            };
            let jobs = self.bindings(m, forest);
            if filter.tasks
                && let Some(host) = m.host
            {
                for job in self.jobs.iter().filter(|j| j.host == host) {
                    if !jobs
                        .iter()
                        .any(|(&(pid, _), d)| pid == job.pid && job.launcher == d.launcher)
                    {
                        missing.push((job.launcher.clone(), job.task.clone()));
                    }
                }
            }
            for (origin, forest) in forest.by_launcher(&jobs) {
                let (title, source) = match &origin {
                    Origin::Reported(run) => (format!("{}  ·  {}", run.agent, run.session), None),
                    Origin::Agent((pid, _), name) => (
                        format!("{name}  ·  {}  ·  PID {pid}", m.title),
                        Some(m.id.clone()),
                    ),
                    Origin::Ssh((pid, _)) => (
                        format!("SSH  ·  {}  ·  PID {pid}", m.title),
                        Some(m.id.clone()),
                    ),
                };
                groups
                    .entry((origin, source))
                    .or_insert_with(|| Branches {
                        title,
                        ..Default::default()
                    })
                    .parts
                    .push(Part {
                        machine,
                        forest,
                        factor,
                        active: m.contributes,
                    });
            }
        }
        self.overrides.retain(|id, _| groups.contains_key(id));
        if filter.tasks {
            self.items.clear();
            // A declared participant can be missing before a first scan or
            // after a disconnect. Keep the measured portion identifiable.
            for job in &self.jobs {
                let machine = machines.iter().find(|m| m.host == Some(job.host));
                if machine.map_or(self.all_hosts, |m| m.forest.is_none()) {
                    missing.push((job.launcher.clone(), job.task.clone()));
                }
            }
            for (owner, task) in missing {
                // An empty run is still useful. The task view can explain
                // why an active board entry has no measured cost yet.
                groups
                    .entry((Origin::Reported(owner), None))
                    .or_default()
                    .missing
                    .insert(Some(task));
            }
            self.tasks.refresh(
                groups,
                machines,
                &needle,
                filter.order,
                filter.usage.then_some(&mut self.usage),
            );
            return;
        }
        let focus = filter.focus.map(|key| {
            (
                machines
                    .iter()
                    .position(|m| Some(&m.id) == selected)
                    .unwrap_or(usize::MAX),
                key,
            )
        });
        self.items = groups
            .into_iter()
            .filter_map(|(id, Branches { title, parts, .. })| {
                if filter.run.as_ref().is_some_and(|runs| !runs.contains(&id)) {
                    return None;
                }
                let all = needle.is_empty()
                    || title.to_lowercase().contains(&needle)
                    || parts
                        .iter()
                        .any(|b| machines[b.machine].title.to_lowercase().contains(&needle));
                let run = Run::join(parts);
                let usage = Usage::of(&run);
                let query = if all || (needle == "mixed" && usage.work == Work::Mixed) {
                    ""
                } else {
                    &needle
                };
                let visible = run.visible(filter.order, query, focus, |i, k| {
                    machines[i].folds.is_closed(k)
                });
                (!visible.is_empty()).then_some(Group {
                    id,
                    title,
                    run,
                    visible,
                    usage,
                })
            })
            .collect();
        self.items.sort_by(|a, b| {
            a.usage
                .compare(&b.usage, filter.order)
                .then_with(|| a.title.cmp(&b.title))
        });
    }
}

struct Usage {
    hosts: usize,
    active: usize,
    count: usize,
    cpu: f32,
    cpu_count: usize,
    ram: u64,
    ram_count: usize,
    partial: bool,
    work: Work,
}

impl Usage {
    fn of(run: &Run) -> Self {
        let t = run.forest.totals();
        Self {
            hosts: run.hosts,
            active: run.active,
            partial: run.forest.partial,
            count: t.count,
            cpu: t.cpu,
            cpu_count: t.cpu_count,
            ram: t.memory,
            ram_count: t.memory_count,
            work: t.work,
        }
    }

    pub fn compare(&self, other: &Self, order: Order) -> std::cmp::Ordering {
        match order {
            Order::Cpu => (other.cpu_count > 0)
                .cmp(&(self.cpu_count > 0))
                .then_with(|| other.cpu.total_cmp(&self.cpu)),
            Order::Memory => (other.ram_count > 0)
                .cmp(&(self.ram_count > 0))
                .then_with(|| other.ram.cmp(&self.ram)),
            Order::Name => std::cmp::Ordering::Equal,
        }
    }

    fn value(&self, n: usize, text: String) -> String {
        if n == 0 {
            fmt::DASH.into()
        } else if n < self.count || self.partial {
            format!("~{text}")
        } else {
            text
        }
    }
}

impl Group {
    pub fn header(&self, ui: &Ui, r: Rect, closed: bool, compact: bool) -> bool {
        let pal = palette(ui.ctx());
        let usage = &self.usage;
        let p = ui.painter();
        let res = click(ui, r, ("launcher", &self.id));
        let tag = match self.id.0 {
            Origin::Reported(_) if self.run.hop.iter().any(Option::is_some) => "SSH",
            Origin::Reported(_) => "Reported",
            Origin::Agent(..) => "Process tree",
            Origin::Ssh(..) => "Unlinked",
        };
        fill(
            p,
            r,
            blend(
                pal.panel,
                pal.network,
                if res.hovered() { 0.20 } else { 0.11 },
            ),
        );
        hline(p, r.left(), r.bottom() - 1., r.width(), pal.edge);
        let y = r.center().y;
        let x = r.left() + 18.;
        if closed {
            Glyph::ArrowRight.paint(p, pos2(x, y), 11., pal.network);
        } else {
            Glyph::Down.paint(p, pos2(x, y), 11., pal.network);
        }
        let hosts = usage.hosts;
        let count = if usage.active < hosts {
            format!("{}/{} active", usage.active, hosts)
        } else if hosts == 1 {
            "1 host".to_owned()
        } else {
            format!("{hosts} hosts")
        };
        let measures = if compact {
            let pct = usage.value(usage.cpu_count, fmt::percent(Some(usage.cpu)));
            right(p, r.right() - 6., y, pct, mono(12.), pal.accent).left() - 10.
        } else {
            let ram = usage.value(usage.ram_count, fmt::sized(usage.ram));
            let cores = usage.value(usage.cpu_count, format!("{:.2} cores", usage.cpu));
            let columns = rows::columns(r, true);
            fit(p, columns[5], &ram, mono(12.5), pal.memory, true);
            fit(p, columns[4], &cores, mono(12.5), pal.accent, true);
            columns[4].left() - 8.
        };
        let noun = if usage.count == 1 {
            "process"
        } else {
            "processes"
        };
        let info = if compact {
            if hosts == 1 && usage.active == 1 {
                String::new()
            } else {
                count
            }
        } else if r.width() < 800. {
            format!("{count}  ·  {} {noun}", usage.count)
        } else {
            format!("{tag}  ·  {count}  ·  {} {noun}", usage.count)
        };
        let mut right_edge = right(p, measures, y, info, mono(12.), pal.muted).left() - 9.;
        if right_edge - x > if compact { 210. } else { 250. } {
            right_edge = crate::ui::activity::tag(p, right_edge, y, usage.work);
        }
        fit(
            p,
            rect(x + 15., y - 11., right_edge - x - 15., 22.),
            &self.title,
            sans(if compact { 13. } else { 14.5 }),
            pal.network,
            false,
        );
        let basis = match &self.id.0 {
            Origin::Reported(_) => "The same agent and session were reported for this run.",
            Origin::Agent(..) => "This host's descendants share a launcher process.",
            Origin::Ssh(..) => "No shared session was reported for this SSH branch.",
        };
        res.on_hover_text(format!(
            "{}\n{basis}\nClick to expand or collapse the run",
            self.title
        ))
        .clicked()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::activity::Activity;
    use crate::process::tree::Launcher;

    impl Panel {
        pub(in crate::ui) fn test_declarations(&mut self, jobs: Vec<TreeJob>) {
            self.groups.jobs = jobs;
            self.invalidate();
        }
    }

    fn job(i: u8) -> TreeJob {
        TreeJob {
            id: format!("job-{i}"),
            host: [i; 32],
            pid: 10,
            name: "claude".into(),
            started_ms: 10,
            task: "Load records".into(),
            command_hint: None,
            ssh_link: None,
            launcher: Launcher {
                agent: "Claude".into(),
                session: "training-47".into(),
            },
        }
    }
    fn machine(i: u8, start: u64) -> Machine {
        let mut m = Machine::new(if i == 0 {
            Source::Local
        } else {
            Source::Peer(i.into())
        });
        let tasks=serde_json::from_value::<Vec<Task>>(serde_json::json!([
            {"name":"claude","pid":10,"ppid":1,"start_ticks":start,"cpu_pct":0,"memory_bytes":50},
            {"name":"data-loader","pid":11,"ppid":10,"start_ticks":start+100,"cpu_pct":50,"memory_bytes":100}
        ])).unwrap();
        m.update(Input {
            id: m.id.clone(),
            host: Some([i; 32]),
            title: "Same label".into(),
            state: ("LIVE".into(), Tone::Live),
            capacity: Some(4. * (1. + f32::from(i))),
            memory: Some(1000),
            eligible: true,
            contributes: true,
            data: Data::Remote(Some(Arc::new(Forest::new(tasks, false)))),
        });
        m
    }

    #[test]
    fn a_failed_board_read_cannot_rebind_a_reused_pid() {
        let ctx = Context::default();
        let mut groups = Groups {
            read_board: true,
            reader: Reader::fixture(vec![job(1)]),
            ..Default::default()
        };
        let links = |groups: &mut Groups, start| {
            let m = machine(1, start);
            groups.bindings(&m, m.forest.as_deref().unwrap()).len()
        };
        assert!(groups.poll(&ctx));
        assert_eq!(links(&mut groups, 30), 1);
        for _ in 0..2 {
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(Err("temporarily unavailable")).unwrap();
            groups.reader = Reader::pending(rx);
            assert!(groups.poll(&ctx));
            assert_eq!(links(&mut groups, 30), 0);
            groups.reader = Reader::fixture(vec![job(1)]);
            assert!(groups.poll(&ctx));
            assert_eq!(links(&mut groups, 35), 0);
            assert_eq!(links(&mut groups, 30), 1);
        }
        groups.reader = Reader::fixture(vec![]);
        assert!(groups.poll(&ctx));
        assert!(groups.bound.is_empty());
    }

    #[test]
    fn a_new_lease_while_expanded_cannot_attach_to_a_recycled_pid_on_return() {
        let ctx = Context::default();
        let mut dashboard = Groups::default();
        let mut sheet = dashboard.expanded();
        sheet.read_board = true;
        sheet.reader = Reader::fixture(vec![job(1)]);
        assert!(sheet.poll(&ctx));
        let original = machine(1, 30);
        assert_eq!(
            sheet
                .bindings(&original, original.forest.as_deref().unwrap())
                .len(),
            1
        );
        dashboard.resume(sheet);
        let reused = machine(1, 35);
        assert!(
            dashboard
                .bindings(&reused, reused.forest.as_deref().unwrap())
                .is_empty()
        );
        assert_eq!(
            dashboard
                .bindings(&original, original.forest.as_deref().unwrap())
                .len(),
            1
        );
    }

    #[test]
    fn a_shared_run_counts_each_machine_once_and_rejects_pid_reuse() {
        let ctx = Context::default();
        let mut machines = [
            machine(0, 10_000),
            machine(1, 30),
            machine(2, 30),
            machine(3, 30),
        ];
        let mut groups = Groups {
            jobs: vec![job(0), job(1)],
            ..Default::default()
        };
        let filter = Filter {
            order: Order::Name,
            ..Default::default()
        };
        groups.refresh(&ctx, &mut machines, &filter, None, false, None);
        // The two unreported copies with the exact same PID, label, start
        // and executable must not join the declared run (or each other).
        assert_eq!(groups.items.len(), 3);
        let usage = &groups.items[0].usage;
        assert_eq!(
            (usage.hosts, usage.count, usage.cpu, usage.ram),
            (2, 4, 6., 300)
        );
        assert_eq!(usage.work, Work::One(Activity::DataLoad));
        machines[1].contributes = false;
        let mut board = Totals::default();
        board.reading.capacity = Some(12.);
        board.capacities[..2].copy_from_slice(&[4., 8.]);
        groups.refresh(&ctx, &mut machines, &filter, None, false, Some(&board));
        let weighted = &groups.items[0].usage;
        assert_eq!(
            weighted.value(weighted.cpu_count, format!("{:.1}", weighted.cpu)),
            "~16.7"
        );
        assert_eq!(weighted.ram, 150);
        machines[1] = machine(1, 35);
        groups.refresh(&ctx, &mut machines, &filter, None, false, None);
        assert_eq!(groups.items[0].run.hosts, 1);
        assert_eq!(groups.items[0].run.machine[0], 0);
        assert_eq!(groups.items.len(), 4);
    }

    #[test]
    fn staggered_hosts_share_one_rebuild_without_hiding_a_disconnect() {
        let ctx = Context::default();
        let sample = |m: &mut Machine, cpu: f32| {
            let mut tasks: Vec<_> = m
                .forest
                .iter()
                .flat_map(|f| f.nodes.iter().map(|n| n.task.clone()))
                .collect();
            tasks[1].cpu_pct = Some(cpu);
            m.update(Input {
                id: m.id.clone(),
                host: m.host,
                title: m.title.clone(),
                state: m.state.clone(),
                capacity: m.capacity,
                memory: m.memory,
                eligible: true,
                contributes: true,
                data: Data::Remote(Some(Arc::new(Forest::new(tasks, false)))),
            });
        };
        let mut machines = [machine(0, 10_000), machine(1, 30)];
        let filter = Filter {
            tasks: true,
            grouped: true,
            ..Default::default()
        };
        let mut groups = Groups {
            jobs: vec![job(0), job(1)],
            pace: Duration::from_secs(60),
            ..Default::default()
        };
        let read = |groups: &mut Groups, machines: &mut [Machine], frozen| {
            groups.refresh(&ctx, machines, &filter, None, frozen, None);
            groups.tasks.summary()
        };
        let first = read(&mut groups, &mut machines, false);
        // One early host waits. Both samples then arrive in one rebuild.
        sample(&mut machines[0], 100.);
        assert_eq!(read(&mut groups, &mut machines, false), first);
        assert!(machines[0].fresh);
        sample(&mut machines[1], 100.);
        let next = read(&mut groups, &mut machines, false);
        assert_ne!(next, first);
        assert!(machines.iter().all(|m| !m.fresh && !m.dirty));
        // A host that never answers cannot hold the others past the pace.
        sample(&mut machines[0], 50.);
        assert_eq!(read(&mut groups, &mut machines, false), next);
        groups.pace = Duration::ZERO;
        let late = read(&mut groups, &mut machines, false);
        assert_ne!(late, next);
        groups.pace = Duration::from_secs(60);
        // Freezing settles on the samples in hand, then nothing moves.
        sample(&mut machines[1], 10.);
        assert_eq!(read(&mut groups, &mut machines, false), late);
        let frozen = read(&mut groups, &mut machines, true);
        assert_ne!(frozen, late);
        assert_eq!(read(&mut groups, &mut machines, true), frozen);
        // Losing a host or changing the view applies at once.
        machines[1].contributes = false;
        let lost = read(&mut groups, &mut machines, false);
        assert!(lost.contains('~'), "{lost}");
        sample(&mut machines[0], 20.);
        machines[0].dirty = true;
        assert_ne!(read(&mut groups, &mut machines, false), lost);
    }

    #[test]
    fn tasks_distinguish_a_missing_branch_from_a_wholly_unmeasured_run() {
        let ctx = Context::default();
        let mut machines = [machine(0, 10_000), machine(1, 30), machine(2, 70)];
        let mut separate = job(2);
        separate.launcher.session = "independent".into();
        let mut groups = Groups {
            jobs: vec![job(0), job(1), separate],
            ..Default::default()
        };
        let filter = Filter {
            tasks: true,
            grouped: true,
            ..Default::default()
        };
        groups.refresh(&ctx, &mut machines, &filter, None, false, None);
        assert!(
            groups
                .tasks
                .summary()
                .starts_with("2 tasks  ·  3 hosts  ·  12.00 cores")
        );
        assert_eq!(groups.tasks.unavailable, 0);
        // An old sample is still inspectable in the tree, but contributes
        // neither CPU nor RAM to the current task.
        machines[1].contributes = false;
        groups.refresh(&ctx, &mut machines, &filter, None, false, None);
        assert!(
            groups
                .tasks
                .summary()
                .starts_with("2 tasks  ·  2 hosts  ·  ~8.00 cores  ·  ~300")
        );
        assert_eq!(groups.tasks.unavailable, 0);
        machines[0].forest = None;
        machines[0].dirty = true;
        groups.refresh(&ctx, &mut machines, &filter, None, false, None);
        assert!(
            groups
                .tasks
                .summary()
                .starts_with("1 task  ·  1 host  ·  ~6.00 cores  ·  ~150")
        );
        assert_eq!(groups.tasks.unavailable, 1);
        // No snapshot exists on either host. Keep one warning per run.
        machines[1].forest = None;
        machines[1].dirty = true;
        groups.refresh(&ctx, &mut machines, &filter, None, false, None);
        assert_eq!(groups.tasks.unavailable, 1);
        machines[0] = machine(0, 10_000);
        machines[1] = machine(1, 30);
        groups.refresh(&ctx, &mut machines, &filter, None, false, None);
        assert_eq!(groups.tasks.unavailable, 0);
        assert!(!groups.tasks.summary().contains('~'));
    }

    #[test]
    fn ambiguous_wrong_host_wrong_name_and_post_start_declarations_do_not_link() {
        let mut groups = Groups {
            jobs: vec![job(0), job(1)],
            ..Default::default()
        };
        let mut other = job(1);
        other.id.push('x');
        other.launcher.session = "different".into();
        groups.jobs.push(other);
        let mut wrong = job(2);
        wrong.name = "other".into();
        groups.jobs.push(wrong);
        groups.jobs.push(job(4));
        let mut machines = [
            machine(0, 11_000),
            machine(1, 30),
            machine(2, 30),
            machine(3, 30),
        ];
        groups.refresh(
            &Context::default(),
            &mut machines,
            &Filter::default(),
            None,
            false,
            None,
        );
        assert_eq!(groups.items.len(), 4);
        assert!(
            groups
                .items
                .iter()
                .all(|g| matches!(g.id.0, Origin::Agent(..)))
        );
    }
}

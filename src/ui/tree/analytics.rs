//! The user-facing unit is a task. Its children here are machines, never
//! executable names. A separate action opens the underlying run tree.
use super::*;
use crate::process::tree::{Assignment, Origin, Run, Totals as Cost, Work};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Task(groups::Id, Option<String>),
    Dispatch(Source, crate::process::tree::Key, Option<&'static str>),
    Activity(String, String),
    Shared(groups::Id),
    Other,
}

struct TaskRow {
    id: Key,
    run: Option<groups::Runs>,
    // One host per inferred command, independent of its worker count.
    commands: Vec<usize>,
    title: String,
    agent: String,
    session: String,
    location: String,
    cost: Assignment,
    partial: bool,
}

#[derive(Default)]
pub(super) struct View {
    snapshot: std::sync::OnceLock<Arc<brief::Snapshot>>,
    history: trend::History,
    pub(super) report: Option<Id>,
    rows: Vec<TaskRow>,
    open: Option<Key>,
    chart_host: Option<Source>,
    total: Cost,
    partial: bool,
    hosts: usize,
    pub inspect: bool,
    pub unavailable: usize,
    pub lost_hosts: usize,
    unreported: BTreeSet<Source>,
    reveal: bool,
}

pub(super) fn measure(t: Cost, partial: bool, cpu: bool) -> String {
    let n = if cpu { t.cpu_count } else { t.memory_count };
    if n == 0 {
        return fmt::DASH.to_owned();
    }
    let value = if cpu {
        if t.cpu > 0. && t.cpu < 0.01 {
            "<0.01".into()
        } else {
            format!("{:.2}", t.cpu)
        }
    } else {
        fmt::sized(t.memory)
    };
    if partial || n < t.count {
        format!("~{value}")
    } else {
        value
    }
}

pub(super) fn activity_name(cost: &Assignment, origin: &Origin) -> &'static str {
    if cost.background {
        return "Other agent use";
    }
    if cost.shared {
        return "Shared overhead";
    }
    match cost.activity() {
        Work::One(activity) => activity.label(),
        Work::Mixed => "Mixed work",
        Work::Unknown if cost.runtime.is_some() => cost.runtime.unwrap(),
        Work::Unknown if matches!(origin, Origin::Ssh(_)) => "SSH session",
        Work::Unknown => "Agent activity",
    }
}

pub(super) fn owner_name(origin: &Origin) -> (&str, &str) {
    match origin {
        Origin::Reported(run) => (run.agent.as_str(), run.session.as_str()),
        Origin::Agent(_, agent) => (
            match agent.to_ascii_lowercase().trim_end_matches(".exe") {
                "claude" | "claude-agent" | "claude-code" => "Claude",
                "agy" | "antigravity" => "Agy",
                "codex" | "codex (aperitif)" | "codex-cli" | "codex-app-server" | "codexcli" => {
                    "Codex"
                }
                _ => agent.as_str(),
            },
            "",
        ),
        Origin::Ssh(_) => ("SSH", ""),
    }
}

impl View {
    pub fn expanded(&self) -> Self {
        Self {
            open: self.open.clone(),
            chart_host: self.chart_host.clone(),
            history: self.history.clone(),
            reveal: self.open.is_some(),
            unreported: self.unreported.clone(),
            ..Default::default()
        }
    }

    pub(super) fn resume_history(&mut self, sheet: Self) {
        self.history = sheet.history;
        self.snapshot.take();
    }

    pub fn close_detail(&mut self) {
        self.open = None;
        self.chart_host = None;
        self.reveal = false;
    }

    fn count(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| !r.cost.background && !r.cost.shared)
            .count()
    }

    pub fn refresh(
        &mut self,
        groups: BTreeMap<groups::Id, groups::Branches>,
        machines: &[Machine],
        query: &str,
        order: Order,
        usage: Option<&mut usage::View>,
    ) {
        let mut collector = usage.as_ref().map(|_| usage::Collector::default());
        self.snapshot.take();
        self.rows.clear();
        self.partial = false;
        self.total = Cost::default();
        self.unavailable = 0;
        // A disconnected SSH peer loses its live forest. Remember just
        // the source until a new sample arrives, never the old costs.
        self.unreported.retain(|id| {
            machines
                .iter()
                .any(|m| &m.id == id && (!m.contributes || m.forest.is_none()))
        });
        self.lost_hosts = if query.is_empty() {
            self.unreported.len()
        } else {
            0
        };
        let mut other = Assignment::default();
        let mut similar = BTreeMap::<(String, String), usize>::new();
        other.background = true;
        let mut assistants = BTreeSet::new();
        let mut other_partial = false;
        let mut hosts = BTreeSet::new();
        for (id, group) in groups {
            let mut parts = group.parts;
            let mut missing = group.missing;
            let incomplete = !missing.is_empty() || parts.iter().any(|p| !p.active);
            if let Some(out) = &mut collector {
                out.partial |= incomplete;
            }
            for part in parts.iter().filter(|part| !part.active) {
                for node in &part.forest.nodes {
                    if node.task.launcher.is_some() {
                        missing.insert(node.task.task_label.clone());
                    }
                }
            }
            parts.retain(|part| part.active);
            if parts.is_empty() {
                if query.is_empty() && matches!(id.0, Origin::Reported(_)) {
                    self.unavailable += 1;
                }
                continue;
            }
            let (owner, session) = owner_name(&id.0);
            let run = Run::join(parts);
            let assignments = run.assignments(|i| machines[i].capacity.map(|c| c / 100.));
            if let Some(out) = &mut collector {
                out.add(&id.0, &run, &assignments, incomplete || run.forest.partial);
            }
            // A bare, unreported SSH connection or an idle login shell has
            // no identifiable work. It remains visible under Process trees.
            if matches!(id.0, Origin::Ssh(_))
                && run.forest.nodes.iter().all(|n| {
                    matches!(
                        n.activity,
                        Some(
                            crate::process::activity::Activity::Ssh
                                | crate::process::activity::Activity::Shell
                        )
                    )
                })
            {
                continue;
            }
            for cost in assignments {
                let absent = cost.dispatch.is_none()
                    && !cost.background
                    && !cost.shared
                    && missing.remove(&cost.label);
                let partial = absent
                    || cost
                        .hosts
                        .keys()
                        .any(|&i| machines[i].forest.as_ref().is_some_and(|f| f.partial));
                if cost.dispatch.is_some() {
                    self.unreported
                        .extend(cost.hosts.keys().map(|&i| machines[i].id.clone()));
                }
                let session = if cost.dispatch.is_some() || cost.background {
                    ""
                } else {
                    session
                };
                let kind = activity_name(&cost, &id.0);
                let title = cost.label.as_deref().unwrap_or(kind);
                if !query.is_empty()
                    && ![title, owner, session, kind]
                        .iter()
                        .any(|v| v.to_lowercase().contains(query))
                    && !cost
                        .hosts
                        .keys()
                        .any(|&i| machines[i].title.to_lowercase().contains(query))
                {
                    continue;
                }
                self.total.add(cost.totals);
                self.partial |= partial;
                hosts.extend(cost.hosts.keys().copied());
                if cost.background {
                    assistants.insert(owner.to_owned());
                    other_partial |= partial;
                    other.totals.add(cost.totals);
                    for (i, c) in cost.hosts {
                        other.hosts.entry(i).or_default().add(c);
                    }
                    continue;
                }
                // Fold indistinguishable, unreported commands for display.
                // Their original launchers stay separate in the tree. A
                // matching name never links sessions or reassigns a process.
                if let Some(dispatch) = cost.dispatch
                    && !matches!(id.0, Origin::Reported(_))
                {
                    let kind = (owner.to_owned(), title.to_owned());
                    if let Some(&index) = similar.get(&kind) {
                        let row = &mut self.rows[index];
                        row.id = Key::Activity(kind.0, kind.1);
                        row.run.as_mut().unwrap().insert(id.clone());
                        row.commands.push(dispatch.machine);
                        row.partial |= partial;
                        row.cost.totals.add(cost.totals);
                        for (host, part) in cost.hosts {
                            row.cost.hosts.entry(host).or_default().add(part);
                        }
                        continue;
                    }
                    similar.insert(kind, self.rows.len());
                }
                let key = if let Some(dispatch) = cost.dispatch {
                    // A board report on a sibling can change the containing
                    // run without changing the selected command.
                    Key::Dispatch(
                        machines[dispatch.machine].id.clone(),
                        dispatch.key,
                        dispatch.worker,
                    )
                } else if cost.shared {
                    Key::Shared(id.clone())
                } else {
                    Key::Task(id.clone(), cost.label.clone())
                };
                self.rows.push(TaskRow {
                    id: key,
                    run: Some(groups::Runs::from([id.clone()])),
                    commands: cost.dispatch.iter().map(|d| d.machine).collect(),
                    title: title.to_owned(),
                    agent: owner.to_owned(),
                    session: session.to_owned(),
                    location: location(&cost, machines),
                    cost,
                    partial,
                });
            }
            if query.is_empty() && !missing.is_empty() {
                self.unavailable += 1;
            }
        }
        if let (Some(view), Some(collection)) = (usage, collector) {
            view.refresh(collection, machines, query);
        }
        self.hosts = hosts.len();
        for row in self.rows.iter_mut().filter(|r| r.commands.len() > 1) {
            row.location = location(&row.cost, machines);
        }
        // A whole reported run can go missing even as independent runs
        // continue reporting. Only the aggregate loses precision in that case.
        self.partial |= self.unavailable + self.lost_hosts > 0;
        self.rows.sort_by(|a, b| {
            let x = a.cost.totals;
            let y = b.cost.totals;
            match order {
                Order::Cpu => (y.cpu_count > 0)
                    .cmp(&(x.cpu_count > 0))
                    .then_with(|| y.cpu.total_cmp(&x.cpu)),
                Order::Memory => (y.memory_count > 0)
                    .cmp(&(x.memory_count > 0))
                    .then_with(|| y.memory.cmp(&x.memory)),
                Order::Name => std::cmp::Ordering::Equal,
            }
            .then_with(|| a.title.cmp(&b.title))
            .then_with(|| a.id.cmp(&b.id))
        });
        if other.totals.count > 0 {
            let agent = if assistants.len() > 2 {
                format!("{} agents", assistants.len())
            } else {
                assistants.into_iter().collect::<Vec<_>>().join(" + ")
            };
            self.rows.push(TaskRow {
                id: Key::Other,
                run: None,
                commands: vec![],
                title: "Other agent use".into(),
                agent,
                session: String::new(),
                location: location(&other, machines),
                cost: other,
                partial: other_partial,
            });
        }
        self.history.record(machines, |frame| {
            let open = self.rows.iter().find(|r| self.open.as_ref() == Some(&r.id));
            // A machine or RAM sort in Reports can surface a task far down
            // the dashboard. Keep its trace within the same bounded history.
            let report = self
                .report
                .and_then(|id| self.rows.iter().find(|r| r.chart_key() == id));
            let tracked = report
                .into_iter()
                .chain(open)
                .chain(self.rows.iter().take(48));
            for row in tracked.clone() {
                frame.add(row.chart_key(), row.cost.totals, row.partial);
            }
            for row in tracked {
                let key = row.chart_key();
                for (i, (&host, &t)) in row.cost.hosts.iter().enumerate() {
                    let m = &machines[host];
                    if i >= 16
                        && self.report != Some(key)
                        && self.chart_host.as_ref() != Some(&m.id)
                    {
                        continue;
                    }
                    frame.add(
                        key.with(&m.id),
                        t,
                        m.forest.as_ref().is_some_and(|f| f.partial),
                    );
                }
            }
        });
    }

    pub fn summary(&self) -> String {
        let tasks = self.count();
        let noun = if tasks == 1 { "task" } else { "tasks" };
        let machines = if self.hosts == 1 { "host" } else { "hosts" };
        format!(
            "{tasks} {noun}  ·  {} {machines}  ·  {} cores  ·  {}",
            self.hosts,
            measure(self.total, self.partial, true),
            measure(self.total, self.partial, false)
        )
    }
}

impl TaskRow {
    fn chart_key(&self) -> Id {
        Id::unique(("brief-task", &self.id))
    }
}

fn location(cost: &Assignment, machines: &[Machine]) -> String {
    let mut active = cost.hosts.keys().copied().collect::<Vec<_>>();
    active.sort_by(|i, j| {
        cost.hosts[j]
            .cpu
            .total_cmp(&cost.hosts[i].cpu)
            .then_with(|| machines[*i].title.cmp(&machines[*j].title))
    });
    let primary = &machines[active[0]].title;
    match active.len() {
        1 => primary.clone(),
        2 => format!("{primary} + {}", machines[active[1]].title),
        n => format!("{primary} + {} more", n - 1),
    }
}

mod draw;
#[cfg(test)]
mod tests;

impl View {
    pub(super) fn snapshot(
        &self,
        machines: &[Machine],
        swarm: bool,
        failed: bool,
    ) -> Arc<brief::Snapshot> {
        self.snapshot
            .get_or_init(|| {
                let hosts = machines
                    .iter()
                    .map(|m| brief::Host {
                        id: m.id.clone(),
                        name: m.title.clone(),
                        eligible: m.eligible,
                        measured: m.contributes
                            && m.forest.as_ref().is_some_and(|f| !f.nodes.is_empty()),
                        partial: m.forest.as_ref().is_some_and(|f| f.partial),
                    })
                    .collect();
                let jobs = self
                    .rows
                    .iter()
                    .map(|row| brief::Job {
                        id: row.chart_key(),
                        commands: row.commands.clone(),
                        name: row.title.clone(),
                        agent: row.agent.clone(),
                        session: row.session.clone(),
                        reported: row.cost.label.is_some(),
                        support: row.cost.shared || row.cost.background,
                        partial: row.partial,
                        total: row.cost.totals,
                        hosts: row.cost.hosts.clone(),
                    })
                    .collect();
                let ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as i64;
                let when = format!(
                    "{}:{:02}",
                    crate::archive::local_stamp(ms, true),
                    ms / 1000 % 60
                );
                Arc::new(brief::Snapshot {
                    history: self.history.clone(),
                    hosts,
                    jobs,
                    partial: self.partial || failed,
                    swarm,
                    when,
                })
            })
            .clone()
    }
}

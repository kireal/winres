//! A short ranking of resource consumers. The grouping here is a display
//! category only. It cannot connect SSH branches or change task attribution.
use super::*;
use crate::process::tree::{Launcher, Origin, Run, Totals as Cost};
use std::collections::{BTreeMap, BTreeSet, HashSet};

mod draw;

const LIMIT: usize = 5;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
enum Owner {
    Run(Launcher),
    App(String),
    Ssh,
}

impl Owner {
    fn title(&self) -> String {
        match self {
            Self::Run(run) => format!("{}  ·  {}", run.agent, run.session),
            Self::App(app) => app.clone(),
            Self::Ssh => "SSH sessions".into(),
        }
    }
}

#[derive(Default)]
struct Costs {
    total: Cost,
    // The detail of a group is a breakdown by host and activity.
    details: BTreeMap<(usize, String), Cost>,
    partial: bool,
}

impl Costs {
    fn add(&mut self, host: usize, activity: &str, t: Cost, partial: bool) {
        self.total.add(t);
        self.details
            .entry((host, activity.to_owned()))
            .or_default()
            .add(t);
        self.partial |= partial;
    }
}

struct Row {
    id: Owner,
    title: String,
    location: String,
    costs: Costs,
    score: f32,
}

impl Row {
    fn key(&self) -> Id {
        Id::unique(("usage-group", &self.id))
    }
    fn detail_key(&self, host: &Source, activity: &str) -> Id {
        self.key().with((host, activity))
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Sort {
    #[default]
    Combined,
    Cpu,
    Ram,
}

#[derive(Default)]
pub(super) struct View {
    pub(super) history: trend::History,
    activity: Option<(Source, String)>,
    rows: Vec<Row>,
    total: Cost,
    partial: bool,
    sort: Sort,
    open: Option<Owner>,
    all: bool,
    details_expanded: bool,
    query: String,
    reset: bool,
    pub inspect: bool,
    pub expected_hosts: Option<usize>,
}

fn share(cpu: bool, t: Cost, total: Cost) -> f32 {
    let (n, d) = if cpu {
        (t.cpu, total.cpu)
    } else {
        (t.memory as f32, total.memory as f32)
    };
    if d > 0. { n / d } else { 0. }
}

// Tasks and Usage consume one partition of the same observation. Byte
// can then explain tasks without another tree traversal or board read.
#[derive(Default)]
pub(super) struct Collector {
    map: BTreeMap<Owner, Costs>,
    claimed: HashSet<(usize, Key)>,
    pub partial: bool,
}

impl Collector {
    pub fn add(
        &mut self,
        origin: &Origin,
        run: &Run,
        jobs: &[crate::process::tree::Assignment],
        partial: bool,
    ) {
        let owner = match origin {
            Origin::Reported(run) => Owner::Run(run.clone()),
            Origin::Agent(..) => Owner::App(analytics::owner_name(origin).0.into()),
            Origin::Ssh(_) => Owner::Ssh,
        };
        let costs = self.map.entry(owner).or_default();
        for (&machine, n) in run.machine.iter().zip(&run.forest.nodes) {
            self.claimed.insert((machine, n.task.key()));
        }
        for job in jobs {
            let name = job.label.as_deref().unwrap_or_else(|| {
                if job.background {
                    "App & helpers"
                } else {
                    analytics::activity_name(job, origin)
                }
            });
            for (&host, &t) in &job.hosts {
                costs.add(host, name, t, partial);
            }
        }
    }
    fn finish(self, machines: &[Machine]) -> BTreeMap<Owner, Costs> {
        let Self {
            mut map, claimed, ..
        } = self;
        // Cover ordinary apps too. Never charge a helper already included in
        // an agent's run a second time via its parent application.
        for (host, m) in machines.iter().enumerate().filter(|(_, m)| m.contributes) {
            let Some(forest) = &m.forest else {
                continue;
            };
            let factor = m.capacity.map(|c| c / 100.);
            for (i, n) in forest.nodes.iter().enumerate() {
                if claimed.contains(&(host, n.task.key())) {
                    continue;
                }
                let app = m
                    .apps
                    .get(i)
                    .and_then(|a| a.as_deref())
                    .unwrap_or(&n.task.name);
                let costs = map.entry(Owner::App(app.to_owned())).or_default();
                costs.add(
                    host,
                    &n.task.name,
                    Cost::on_host(n, factor, true),
                    forest.partial,
                );
            }
        }
        map
    }
}

impl View {
    pub fn expanded(&self) -> Self {
        Self {
            history: self.history.clone(),
            activity: self.activity.clone(),
            open: self.open.clone(),
            all: self.all,
            sort: self.sort,
            ..Default::default()
        }
    }

    pub fn refresh(&mut self, groups: Collector, machines: &[Machine], query: &str) {
        let changed = self.query != query;
        if changed {
            self.query = query.to_owned();
            self.open = None;
            self.activity = None;
            self.all = false;
            self.details_expanded = false;
        }
        let old = self
            .rows
            .drain(..)
            .map(|r| (r.id, r.score))
            .collect::<BTreeMap<_, _>>();
        self.total = Cost::default();
        self.partial =
            machines.iter().any(|m| m.contributes && m.forest.is_none()) || groups.partial;
        for (id, costs) in groups.finish(machines) {
            let title = id.title();
            if !query.is_empty()
                && !title.to_lowercase().contains(query)
                && !costs.details.keys().any(|(i, d)| {
                    d.to_lowercase().contains(query)
                        || machines[*i].title.to_lowercase().contains(query)
                })
            {
                continue;
            }
            let hosts = costs
                .details
                .keys()
                .map(|(i, _)| *i)
                .collect::<BTreeSet<_>>();
            let location = if hosts.len() == 1 {
                machines[*hosts.first().unwrap()].title.clone()
            } else {
                format!("{} hosts", hosts.len())
            };
            self.total.add(costs.total);
            self.partial |= costs.partial;
            self.rows.push(Row {
                id,
                title,
                location,
                costs,
                score: 0.,
            });
        }
        for row in &mut self.rows {
            let impact = share(true, row.costs.total, self.total).max(share(
                false,
                row.costs.total,
                self.total,
            ));
            // Smooth only rank. Missing groups vanish immediately, and values
            // and bar lengths always describe the current observation.
            row.score = if !changed && let Some(prev) = old.get(&row.id) {
                0.6 * prev + 0.4 * impact
            } else {
                impact
            };
        }
        self.sort_rows();
        // Only retain summaries of the leading groups and the open group.
        // A large process list cannot make this history grow without bound.
        self.history.record(machines, |frame| {
            let open = self.rows.iter().find(|r| self.open.as_ref() == Some(&r.id));
            for row in open.into_iter().chain(self.rows.iter().take(48)) {
                frame.add(row.key(), row.costs.total, row.costs.partial);
            }
            for row in open.into_iter().chain(self.rows.iter().take(LIMIT)) {
                for (index, ((i, activity), t)) in row.costs.details.iter().enumerate() {
                    let machine = &machines[*i];
                    if index < 20
                        || self
                            .activity
                            .as_ref()
                            .is_some_and(|(host, a)| *host == machine.id && a == activity)
                    {
                        frame.add(
                            row.detail_key(&machine.id, activity),
                            *t,
                            machine.forest.as_ref().is_some_and(|f| f.partial),
                        );
                    }
                }
            }
        });
    }

    fn sort_rows(&mut self) {
        self.rows.sort_by(|a, b| {
            let (x, y) = (a.costs.total, b.costs.total);
            match self.sort {
                Sort::Combined => b.score.total_cmp(&a.score),
                Sort::Cpu => y
                    .cpu
                    .total_cmp(&x.cpu)
                    .then_with(|| (y.cpu_count > 0).cmp(&(x.cpu_count > 0))),
                Sort::Ram => y
                    .memory
                    .cmp(&x.memory)
                    .then_with(|| (y.memory_count > 0).cmp(&(x.memory_count > 0))),
            }
            .then_with(|| a.id.cmp(&b.id))
        });
    }

    fn rest(&self, limit: usize) -> Cost {
        let mut rest = Cost::default();
        for row in self.rows.iter().skip(limit) {
            rest.add(row.costs.total);
        }
        rest
    }

    pub fn back(&mut self) -> bool {
        if self.activity.take().is_some()
            || std::mem::take(&mut self.details_expanded)
            || self.open.take().is_some()
            || std::mem::take(&mut self.all)
        {
            self.reset = true;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests;

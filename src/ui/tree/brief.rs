//! Byte and the task report consume the same assignments as Tasks. This
//! projection deliberately has no paths, command hints or process IDs.
use super::*;
use crate::process::tree::Totals as Cost;
use std::collections::BTreeMap;

pub(in crate::ui) struct Host {
    pub id: Source,
    pub name: String,
    pub eligible: bool,
    pub measured: bool,
    pub partial: bool,
}

pub(in crate::ui) struct Job {
    pub id: Id,
    pub commands: Vec<usize>,
    pub name: String,
    pub agent: String,
    pub session: String,
    pub reported: bool,
    pub support: bool,
    pub partial: bool,
    pub total: Cost,
    pub hosts: BTreeMap<usize, Cost>,
}

#[derive(Default)]
pub(in crate::ui) struct Snapshot {
    pub history: trend::History,
    pub hosts: Vec<Host>,
    pub jobs: Vec<Job>,
    pub partial: bool,
    pub swarm: bool,
    pub when: String,
}

impl Job {
    pub fn commands_on(&self, host: Option<usize>) -> usize {
        host.map_or(self.commands.len(), |i| {
            self.commands.iter().filter(|&&m| m == i).count()
        })
    }

    pub fn cost(&self, host: Option<usize>) -> Option<Cost> {
        match host {
            Some(i) => self.hosts.get(&i).copied(),
            None => Some(self.total),
        }
    }

    pub fn lead(&self, ram: bool) -> Option<usize> {
        self.hosts
            .iter()
            .filter(|(_, cost)| known(**cost, ram))
            .max_by(|a, b| compare(*a.1, *b.1, ram))
            .map(|(&i, _)| i)
    }
}

pub fn known(t: Cost, ram: bool) -> bool {
    if ram {
        t.memory_count > 0
    } else {
        t.cpu_count > 0
    }
}

pub fn compare(a: Cost, b: Cost, ram: bool) -> std::cmp::Ordering {
    known(a, ram).cmp(&known(b, ram)).then_with(|| {
        if ram {
            a.memory.cmp(&b.memory)
        } else {
            a.cpu.total_cmp(&b.cpu)
        }
    })
}

pub fn value(t: Cost, partial: bool, cpu: bool) -> String {
    analytics::measure(t, partial, cpu)
}

pub fn amounts(t: Cost, partial: bool) -> String {
    format!(
        "{} cores · {}",
        analytics::measure(t, partial, true),
        analytics::measure(t, partial, false)
    )
}

impl Snapshot {
    pub fn partial_for(&self, job: &Job, host: Option<usize>) -> bool {
        host.map_or(job.partial, |i| self.hosts[i].partial)
    }

    pub fn scope(&self, host: Option<usize>) -> &str {
        host.map_or(
            if self.swarm {
                "Personal Swarm"
            } else {
                "This PC"
            },
            |i| &self.hosts[i].name,
        )
    }

    pub fn describe(&self, job: &Job, host: Option<usize>, ram: bool) -> String {
        let Some(total) = job.cost(host) else {
            return String::new();
        };
        let amount = amounts(total, self.partial_for(job, host)).replace(" · ", " and ");
        let commands = job.commands_on(host);
        let label = if commands > 1 {
            format!("{} ({}, {commands} commands)", job.name, job.agent)
        } else if job.agent.is_empty() {
            job.name.clone()
        } else {
            format!("{} ({})", job.name, job.agent)
        };
        let place = if let Some(i) =
            host.or_else(|| (job.hosts.len() == 1).then(|| *job.hosts.keys().next().unwrap()))
        {
            format!("on {}", self.hosts[i].name)
        } else {
            format!("across {} hosts", job.hosts.len())
        };
        let mut text = format!("{label} uses {amount} {place}.");
        if host.is_none()
            && job.hosts.len() > 1
            && let Some(i) = job.lead(ram)
        {
            let fraction = if ram {
                job.hosts[&i].memory as f64 / total.memory as f64
            } else {
                f64::from(job.hosts[&i].cpu / total.cpu)
            };
            if fraction.is_finite() {
                let resource = if ram { "RAM" } else { "CPU" };
                text.push_str(&format!(
                    " {} accounts for {:.0}% of its {resource}.",
                    self.hosts[i].name,
                    fraction * 100.
                ));
            }
        }
        text
    }
}

impl Panel {
    pub(in crate::ui) fn task_snapshot(&self) -> Arc<Snapshot> {
        self.groups
            .tasks
            .snapshot(&self.machines, self.groups.all_hosts, self.groups.failed())
    }
}

impl App {
    pub(in crate::ui) fn track_report_task(&mut self, task: Option<Id>) {
        for panel in [
            &mut self.local_tree,
            &mut self.card_tree,
            &mut self.task_feed,
        ]
        .into_iter()
        .flatten()
        {
            panel.groups.tasks.report = task;
        }
    }

    // Prefer the visible, unfiltered table. Otherwise use an on-demand task
    // view backed by the same watches, without changing the user's filters.
    pub(in crate::ui) fn task_snapshot(&mut self, ctx: &Context, swarm: bool) -> Arc<Snapshot> {
        let visible = if swarm {
            self.card_tree.as_ref()
        } else {
            self.local_tree.as_ref()
        };
        if let Some(panel) = visible
            && panel.is_tasks()
            && !panel.frozen
            && panel.filter.query.trim().is_empty()
            && !panel.machines.is_empty()
        {
            self.task_feed = None;
            return panel.task_snapshot();
        }
        let mut feed = self
            .task_feed
            .take()
            .filter(|p| p.groups.all_hosts == swarm)
            .unwrap_or_else(|| {
                let mut panel = Panel::tasks();
                if let Some(source) = visible {
                    panel.groups = source.groups.expanded();
                }
                panel
            });
        feed.groups.read_board = !self.private && self.capture.is_none();
        feed.groups.all_hosts = swarm;
        feed.groups.pace = std::time::Duration::from_millis(self.schedule.millis);
        let mut inputs = vec![self.local_input(ctx)];
        if swarm {
            self.swarm.tree_inputs(&mut inputs);
        }
        feed.observe(inputs);
        feed.groups
            .refresh(ctx, &mut feed.machines, &feed.filter, None, false, None);
        let data = feed.task_snapshot();
        self.task_feed = Some(feed);
        data
    }
}

impl Snapshot {
    pub fn coverage(&self) -> (usize, usize) {
        let mut live = 0;
        let mut expected = 0;
        for h in self.hosts.iter().filter(|h| h.eligible) {
            live += usize::from(h.measured);
            expected += 1;
        }
        (live, expected)
    }
}

#[cfg(test)]
pub(in crate::ui) fn fixture() -> Snapshot {
    let hosts = ["This PC", "GPU worker", "Offline", "Nested"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| Host {
            id: if i == 0 {
                Source::Local
            } else {
                Source::Peer(i as u64)
            },
            name: name.into(),
            eligible: i != 3,
            measured: i < 2,
            partial: false,
        })
        .collect();
    let job = |name: &str, agent: &str, parts: &[(usize, f32, u64)], support: bool| {
        let mut total = Cost::default();
        let hosts = parts
            .iter()
            .map(|&(i, cpu, ram)| {
                let cost = Cost {
                    cpu,
                    memory: ram << 30,
                    count: 1,
                    cpu_count: 1,
                    memory_count: 1,
                    ..Default::default()
                };
                total.add(cost);
                (i, cost)
            })
            .collect();
        Job {
            id: Id::unique(name),
            commands: vec![],
            name: name.to_owned(),
            agent: agent.into(),
            session: "run-7".into(),
            support,
            reported: true,
            partial: false,
            total,
            hosts,
        }
    };
    Snapshot {
        history: Default::default(),
        hosts,
        jobs: vec![
            job("Load files", "Claude", &[(0, 2., 1), (1, 6., 3)], false),
            job("Compile", "Codex", &[(0, 1., 9)], false),
            job("Test", "Claude", &[(1, 1., 1)], false),
            job("Background", "Claude", &[(0, 15., 30)], true),
        ],
        partial: false,
        swarm: true,
        when: "12/01 09:13:44".into(),
    }
}

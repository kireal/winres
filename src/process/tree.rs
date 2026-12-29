//! One forest per machine and observation. Never match a PID in another
//! machine, infer an owner from a name, or bridge a gap with a previous row.
use super::{
    Row,
    activity::{self, Activity, agent_tool},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

mod launcher;
mod run;
mod summary;
pub use launcher::{Declaration, Launcher, Origin};
pub use run::{Hop, Part, Run, valid_link};
pub use summary::Assignment;

/// The clock origin and units can differ between hosts. Only compare birth
/// stamps from the same host. PID alone is not a process instance.
pub type Key = (u32, u64);

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub pid: u32,
    pub ppid: u32,
    pub start_ticks: u64,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launcher: Option<Launcher>,
    #[serde(rename = "task", skip_serializing_if = "Option::is_none")]
    pub task_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh_link: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_pct: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    // Only the local process sampler supplies these. Keep the SSH and
    // fleet payloads unchanged, including their strict field validation.
    #[serde(skip)]
    pub disk_bps: Option<u64>,
    #[serde(skip)]
    pub watts: Option<f32>,
}

impl Task {
    pub fn key(&self) -> Key {
        (self.pid, self.start_ticks)
    }

    pub fn valid(&self) -> bool {
        self.validate().is_ok()
    }

    /// Name the field to correct. Never repeat a submitted value.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.pid == 0 || self.start_ticks == 0 || self.pid == self.ppid {
            return Err(
                "Give each process a positive pid, a different ppid (0 for a root) and positive start_ticks.",
            );
        }
        if !(1..=63).contains(&self.name.len())
            || self.name.trim() != self.name
            || !crate::agent_data::valid_label(&self.name)
            || self.name.contains(['/', '\\', '|'])
        {
            return Err("Use an executable name of up to 63 bytes without a path.");
        }
        if !self.launcher.as_ref().is_none_or(Launcher::valid) {
            return Err(
                "Use launcher agent and session labels of 1–48 characters without slashes, backslashes or vertical bars.",
            );
        }
        if self.launcher.is_none() && (self.task_label.is_some() || self.ssh_link.is_some()) {
            return Err("Add a launcher to each process with a task or ssh_link.");
        }
        if self
            .task_label
            .as_deref()
            .is_some_and(|s| s.trim() != s || !crate::agent_data::valid_label(s))
        {
            return Err("Use a process task label of up to 120 printable characters.");
        }
        if !self.ssh_link.as_deref().is_none_or(valid_link) {
            return Err(
                "Use an ssh_link of 1–48 ASCII letters, digits, dots, hyphens or underscores.",
            );
        }
        if !self
            .command_hint
            .as_deref()
            .is_none_or(|token| activity::valid_command(&self.name, token))
        {
            return Err("Use a command_hint recognized for that executable or omit it.");
        }
        if !self.cpu_pct.is_none_or(|n| (0.0..=100.0).contains(&n)) {
            return Err("Report process cpu_pct as 0–100 percent of the entire worker.");
        }
        if self.memory_bytes.is_some_and(|n| n > (1 << 55)) {
            return Err("Process memory_bytes is too large. Report bytes.");
        }
        Ok(())
    }
}

impl From<&Row> for Task {
    fn from(r: &Row) -> Self {
        Self {
            pid: r.pid,
            ppid: r.parent_pid,
            start_ticks: r.started,
            name: r.name.clone(),
            launcher: None,
            task_label: None,
            command_hint: None,
            ssh_link: None,
            cpu_pct: r.rates_valid.then_some(r.cpu),
            memory_bytes: Some(r.memory),
            disk_bps: r.disk_specific.then(|| r.read.saturating_add(r.write)),
            watts: r.numeric(super::Column::Power).map(|w| w as f32),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Work {
    #[default]
    Unknown,
    One(Activity),
    Mixed,
}

impl Work {
    pub fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unknown, a) | (a, Self::Unknown) => a,
            (a, b) if a == b => a,
            _ => Self::Mixed,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Totals {
    pub count: usize,
    pub cpu: f32,
    pub memory: u64,
    pub cpu_count: usize,
    pub memory_count: usize,
    pub disk_bps: u64,
    pub disk_count: usize,
    pub watts: f32,
    pub power_count: usize,
    pub work: Work,
}

impl Totals {
    pub(crate) fn on_host(node: &Node, factor: Option<f32>, active: bool) -> Self {
        let mut t = Self::own(&node.task, node.activity);
        if !active {
            t.memory = 0;
            t.memory_count = 0;
            t.disk_bps = 0;
            t.disk_count = 0;
            t.watts = 0.;
            t.power_count = 0;
        }
        if let Some(scale) = factor.filter(|_| active) {
            t.cpu *= scale;
        } else {
            t.cpu = 0.;
            t.cpu_count = 0;
        }
        t
    }

    fn own(task: &Task, activity: Option<Activity>) -> Self {
        Self {
            work: activity
                .filter(|a| a.is_work())
                .map_or(Work::Unknown, Work::One),
            count: 1,
            cpu: task.cpu_pct.unwrap_or_default(),
            memory: task.memory_bytes.unwrap_or_default(),
            cpu_count: usize::from(task.cpu_pct.is_some()),
            memory_count: usize::from(task.memory_bytes.is_some()),
            disk_bps: task.disk_bps.unwrap_or_default(),
            disk_count: usize::from(task.disk_bps.is_some()),
            watts: task.watts.unwrap_or_default(),
            power_count: usize::from(task.watts.is_some()),
        }
    }

    pub fn add(&mut self, other: Self) {
        self.count += other.count;
        self.cpu += other.cpu;
        self.memory = self.memory.saturating_add(other.memory);
        self.cpu_count += other.cpu_count;
        self.memory_count += other.memory_count;
        self.disk_bps = self.disk_bps.saturating_add(other.disk_bps);
        self.disk_count += other.disk_count;
        self.watts += other.watts;
        self.power_count += other.power_count;
        self.work = self.work.merge(other.work);
    }
}

#[derive(Debug)]
pub struct Node {
    pub task: Task,
    pub activity: Option<Activity>,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub totals: Totals,
}

impl Node {
    fn matches(&self, needle: &str) -> bool {
        let task = &self.task;
        task.name.to_lowercase().contains(needle)
            || task.pid.to_string() == needle
            || task
                .command_hint
                .as_deref()
                .is_some_and(|hint| hint.contains(needle))
            || self
                .activity
                .is_some_and(|a| a.label().to_lowercase().contains(needle))
    }
}

#[derive(Debug)]
pub struct Forest {
    pub nodes: Vec<Node>,
    // Every parent precedes its children, independent of sampler order.
    ordered: Vec<usize>,
    pub partial: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Order {
    #[default]
    Cpu,
    Memory,
    Name,
}

#[derive(Default)]
pub struct Folds {
    pub closed: bool,
    changed: HashSet<Key>,
}

impl Folds {
    pub fn set_all(&mut self, closed: bool) {
        self.closed = closed;
        self.changed.clear();
    }
    pub fn is_closed(&self, key: Key) -> bool {
        self.closed != self.changed.contains(&key)
    }
    pub fn toggle(&mut self, key: Key) {
        if !self.changed.remove(&key) {
            self.changed.insert(key);
        }
    }
    pub fn retain(&mut self, forest: &Forest) {
        if !self.changed.is_empty() {
            let keys = forest
                .nodes
                .iter()
                .map(|n| n.task.key())
                .collect::<HashSet<_>>();
            self.changed.retain(|key| keys.contains(key));
        }
    }
}

#[derive(Debug)]
pub struct Visible {
    pub index: usize,
    pub depth: usize,
    // Whether there is another sibling at each displayed indent level.
    pub rails: u32,
    pub matched: bool,
    pub expanded: bool,
    pub locked: bool,
}

impl Forest {
    pub fn totals(&self) -> Totals {
        let mut total = Totals::default();
        for &i in self
            .ordered
            .iter()
            .take_while(|&&i| self.nodes[i].parent.is_none())
        {
            total.add(self.nodes[i].totals);
        }
        total
    }

    pub fn new(tasks: impl IntoIterator<Item = Task>, partial: bool) -> Self {
        let mut by_pid = HashMap::new();
        let mut nodes: Vec<_> = tasks
            .into_iter()
            .enumerate()
            .map(|(i, task)| {
                by_pid.insert(task.pid, i);
                let activity = activity::classify(&task.name, task.command_hint.as_deref());
                Node {
                    totals: Totals::own(&task, activity),
                    activity,
                    task,
                    parent: None,
                    children: Vec::new(),
                }
            })
            .collect();
        for i in 0..nodes.len() {
            let task = &nodes[i].task;
            if task.ppid != 0
                && let Some(&p) = by_pid.get(&task.ppid)
                && i != p
                && nodes[p].task.start_ticks > 0
                && nodes[p].task.start_ticks <= task.start_ticks
            {
                nodes[i].parent = Some(p);
            }
        }
        Self::assemble(nodes, partial, |_| true)
    }

    fn assemble(mut nodes: Vec<Node>, partial: bool, detach: impl Fn(usize) -> bool) -> Self {
        // PID reuse, partial reports and orphaned workers are ordinary. A
        // malformed cycle must not hide a branch or double-count its rows.
        // Walk iteratively even for a single, arbitrarily deep chain.
        let mut seen = vec![0; nodes.len()];
        let mut path = Vec::<usize>::new();
        for i in 0..nodes.len() {
            let mut next = Some(i);
            while let Some(j) = next {
                if seen[j] != 0 {
                    if seen[j] == i + 1 {
                        for &k in path.iter().rev() {
                            if detach(k) {
                                nodes[k].parent = None;
                            }
                            if k == j {
                                break;
                            }
                        }
                    }
                    break;
                }
                seen[j] = i + 1;
                path.push(j);
                next = nodes[j].parent;
            }
            path.clear();
        }
        let mut ordered = Vec::with_capacity(nodes.len());
        for i in 0..nodes.len() {
            if let Some(p) = nodes[i].parent {
                nodes[p].children.push(i);
            } else {
                ordered.push(i);
            }
        }
        let mut cursor = 0;
        while cursor < ordered.len() {
            let i = ordered[cursor];
            ordered.extend_from_slice(&nodes[i].children);
            cursor += 1;
        }
        for &i in ordered.iter().rev() {
            if let Some(p) = nodes[i].parent {
                let totals = nodes[i].totals;
                nodes[p].totals.add(totals);
            }
        }
        Self {
            nodes,
            ordered,
            partial,
        }
    }

    /// A filter keeps the complete path to each hit and that hit's own
    /// descendants. Unrelated siblings stay hidden. Totals always describe
    /// the unfiltered branch so folding cannot change a reading.
    pub fn visible(
        &self,
        order: Order,
        folds: &Folds,
        query: &str,
        agents: bool,
        focus: Option<Key>,
    ) -> Vec<Visible> {
        let needle = query.trim().to_lowercase();
        let filtering = agents || !needle.is_empty() || focus.is_some();
        self.select(
            order,
            |_, key| folds.is_closed(key),
            filtering,
            true,
            |_, node| {
                let task = &node.task;
                if let Some(key) = focus {
                    key == task.key()
                } else if agents {
                    agent_tool(&task.name)
                } else {
                    node.matches(&needle)
                }
            },
        )
    }

    /// The dashboard has room for the paths to the ranked processes.
    /// Identity matching here is confined to a single host and sample.
    pub fn paths(&self, folds: &Folds, leaders: &[(u32, String)]) -> Vec<Visible> {
        self.select(
            Order::Cpu,
            |_, key| folds.is_closed(key),
            true,
            false,
            |_, node| {
                let task = &node.task;
                leaders
                    .iter()
                    .any(|(pid, name)| *pid == task.pid && *name == task.name)
            },
        )
    }

    fn select(
        &self,
        order: Order,
        closed: impl Fn(usize, Key) -> bool,
        filtering: bool,
        descendants: bool,
        matches: impl Fn(usize, &Node) -> bool,
    ) -> Vec<Visible> {
        let mut hits = vec![false; self.nodes.len()];
        let mut keep = vec![!filtering; self.nodes.len()];
        let mut open = vec![false; self.nodes.len()];
        if filtering {
            for &i in &self.ordered {
                hits[i] = matches(i, &self.nodes[i]);
                keep[i] = hits[i] || (descendants && self.nodes[i].parent.is_some_and(|p| keep[p]));
            }
            for &i in self.ordered.iter().rev() {
                if (hits[i] || open[i])
                    && let Some(p) = self.nodes[i].parent
                {
                    keep[p] = true;
                    open[p] = true;
                }
            }
        }
        let mut stack = Vec::new();
        let mut siblings = Vec::new();
        let mut push =
            |ids: &[usize], depth: usize, rails: u32, stack: &mut Vec<(usize, usize, u32)>| {
                siblings.clear();
                siblings.extend(ids.iter().copied().filter(|&i| keep[i]));
                // Push the least busy first so the top of the stack is the busiest.
                siblings.sort_unstable_by(|&a, &b| {
                    let (a, b) = (&self.nodes[a], &self.nodes[b]);
                    match order {
                        Order::Cpu => (a.totals.cpu_count > 0)
                            .cmp(&(b.totals.cpu_count > 0))
                            .then_with(|| a.totals.cpu.total_cmp(&b.totals.cpu)),
                        Order::Memory => (a.totals.memory_count > 0)
                            .cmp(&(b.totals.memory_count > 0))
                            .then_with(|| a.totals.memory.cmp(&b.totals.memory)),
                        Order::Name => b.task.name.cmp(&a.task.name),
                    }
                    .then_with(|| b.task.pid.cmp(&a.task.pid))
                });
                for (position, &index) in siblings.iter().enumerate() {
                    let bit = if position > 0 {
                        1u32.checked_shl(depth as u32).unwrap_or(0)
                    } else {
                        0
                    };
                    stack.push((index, depth, rails | bit));
                }
            };
        let roots = self
            .ordered
            .partition_point(|&i| self.nodes[i].parent.is_none());
        push(&self.ordered[..roots], 0, 0, &mut stack);
        let mut out = Vec::new();
        while let Some((i, depth, rails)) = stack.pop() {
            let node = &self.nodes[i];
            let expanded = open[i] || !closed(i, node.task.key());
            out.push(Visible {
                index: i,
                depth,
                rails,
                matched: hits[i],
                expanded,
                locked: open[i],
            });
            if expanded && !node.children.is_empty() {
                push(&node.children, depth + 1, rails, &mut stack);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;

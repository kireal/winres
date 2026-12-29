//! Each node contributes its own readings once. Task identity is structural
//! or declared. Activity evidence only chooses a caption after partitioning.
use super::*;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dispatch {
    pub machine: usize,
    // Pools are anchored to their parent and worker kind. A worker can
    // exit or change order while the pool continues to do the same job.
    pub key: Key,
    pub worker: Option<&'static str>,
}

#[derive(Default)]
pub struct Assignment {
    pub label: Option<String>,
    pub dispatch: Option<Dispatch>,
    pub shared: bool,
    pub background: bool,
    pub runtime: Option<&'static str>,
    pub totals: Totals,
    pub hosts: BTreeMap<usize, Totals>,
    roots: Work,
    unknown_root: bool,
    hints: Work,
    operations: Vec<(Activity, f32)>,
}

impl Assignment {
    fn add(
        &mut self,
        machine: usize,
        n: &Node,
        factor: Option<f32>,
        command_root: bool,
        hint: Option<Activity>,
    ) {
        let own = Totals::on_host(n, factor, true);
        self.totals.add(own);
        self.hosts.entry(machine).or_default().add(own);
        if command_root {
            self.unknown_root |= own.work == Work::Unknown;
            self.roots = self.roots.merge(own.work);
            if n.task.command_hint.is_some() {
                self.hints = self.hints.merge(own.work);
            }
            if self.dispatch.is_some() {
                self.runtime = activity::runtime(&n.task.name);
            }
        }
        if let Work::One(kind) = hint.map_or(own.work, Work::One) {
            if let Some((_, cpu)) = self.operations.iter_mut().find(|v| v.0 == kind) {
                *cpu += own.cpu;
            } else {
                self.operations.push((kind, own.cpu));
            }
        }
    }

    pub fn activity(&self) -> Work {
        // A supervised training command takes priority over a pool of
        // loaders. A bare interpreter cannot tell us the intent of a script.
        if !self.unknown_root && matches!(self.hints, Work::One(_)) && self.roots == self.hints {
            return self.hints;
        }
        if self.dispatch.is_some() {
            if self.roots != Work::Unknown {
                return self.roots;
            }
            if matches!(self.runtime, Some("Python job" | "Node job")) {
                return Work::Unknown;
            }
        }
        // Count unknown CPU in the denominator. An idle git helper beside
        // an expensive, unidentified command is not evidence for VCS.
        if self.totals.cpu > 0. {
            for &(kind, cpu) in &self.operations {
                if cpu >= self.totals.cpu * 0.6 {
                    return Work::One(kind);
                }
            }
        }
        if self.totals.work == Work::Mixed {
            Work::Mixed
        } else {
            Work::Unknown
        }
    }
}

// The index in Dispatch is local to this run, never a cross-host PID.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Owner<'a> {
    #[default]
    Unknown,
    Named(&'a str),
    ReportedRun,
    Dispatch(usize, Option<&'static str>),
    Shared,
}

fn carrier(n: &Node) -> bool {
    matches!(
        n.activity,
        Some(Activity::Agent | Activity::Shell | Activity::Ssh)
    ) || n.task.name.eq_ignore_ascii_case("agent")
        || n.task.name.eq_ignore_ascii_case("disclaimer")
}

fn command(n: &Node, parent: Option<&Node>) -> bool {
    if carrier(n) {
        return false;
    }
    n.activity.is_some_and(Activity::is_work)
        || activity::runtime(&n.task.name).is_some()
        || parent.is_some_and(|p| matches!(p.activity, Some(Activity::Shell | Activity::Ssh)))
}

fn pool(name: &str) -> Option<&'static str> {
    let name = name.strip_suffix(".exe").unwrap_or(name);
    [
        "pt_data_worker",
        "data-loader",
        "data_loader",
        "dataloader",
        "rustc",
        "swift-frontend",
    ]
    .into_iter()
    .find(|worker| worker.eq_ignore_ascii_case(name))
}

impl Run {
    fn owners(&self) -> Vec<Owner<'_>> {
        let nodes = &self.forest.nodes;
        // An inferred tree edge is a navigation aid, not accounting evidence.
        let parent = |i: usize| {
            nodes[i]
                .parent
                .filter(|_| self.hop[i] != Some(Hop::SameRun))
        };
        let mut owners = vec![Owner::Unknown; nodes.len()];
        // A command and its worker pool are one dispatch. Adjacent commands
        // under the same shell can be entirely different tasks.
        for &i in &self.forest.ordered {
            let n = &nodes[i];
            let inherited = parent(i).map_or(Owner::Unknown, |p| owners[p]);
            owners[i] = if let Some(label) = &n.task.task_label {
                Owner::Named(label)
            } else if n.task.launcher.is_some() && !matches!(inherited, Owner::Named(_)) {
                Owner::ReportedRun
            } else if inherited != Owner::Unknown {
                inherited
            } else if command(n, parent(i).map(|p| &nodes[p])) {
                // A launcher can fork the workers directly. Only coalesce
                // known pool executables with exactly the same local parent.
                if let Some(p) = parent(i)
                    && self.machine[p] == self.machine[i]
                    && let Some(worker) = pool(&n.task.name)
                {
                    Owner::Dispatch(p, Some(worker))
                } else {
                    Owner::Dispatch(i, None)
                }
            } else {
                Owner::Unknown
            };
        }
        // Only attribute a common wrapper when its children agree. A
        // sibling with no evidence never inherits another branch's label.
        for &i in self.forest.ordered.iter().rev() {
            // An assistant's own footprint is independent of the number
            // of commands currently running, even with just one child.
            if owners[i] != Owner::Unknown
                || !carrier(&nodes[i])
                || nodes[i].activity == Some(Activity::Agent)
            {
                continue;
            }
            let mut kids = nodes[i]
                .children
                .iter()
                .copied()
                .filter(|&c| parent(c) == Some(i))
                .map(|c| owners[c]);
            let Some(first) = kids.next() else {
                continue;
            };
            owners[i] = if kids.all(|x| x == first) {
                first
            } else {
                Owner::Shared
            };
        }
        owners
    }

    /// Input is restricted to active hosts. Use the same CPU conversion as
    /// the global tree. Preserve RAM when a host's CPU capacity is unknown.
    pub fn assignments(&self, factor: impl Fn(usize) -> Option<f32>) -> Vec<Assignment> {
        let nodes = &self.forest.nodes;
        let owners = self.owners();
        let mut output = BTreeMap::new();
        let mut commands = vec![None; nodes.len()];
        for &i in &self.forest.ordered {
            let node = &nodes[i];
            let owner = owners[i];
            let item = output.entry(owner).or_insert_with(|| Assignment {
                label: if let Owner::Named(name) = owner {
                    Some(name.to_owned())
                } else {
                    None
                },
                dispatch: if let Owner::Dispatch(root, worker) = owner {
                    Some(Dispatch {
                        machine: self.machine[root],
                        key: nodes[root].task.key(),
                        worker,
                    })
                } else {
                    None
                },
                shared: owner == Owner::Shared,
                background: owner == Owner::Unknown,
                ..Default::default()
            });
            let ancestor = node
                .parent
                .filter(|&p| self.hop[i] != Some(Hop::SameRun) && owners[p] == owner)
                .and_then(|p| commands[p]);
            // Once membership is known, even an unknown executable can
            // provide competing evidence against an incidental helper.
            let root = ancestor.is_none() && !carrier(node);
            commands[i] = ancestor.or(root.then_some(i));
            // A supervised train.py owns its loader pool's evidence. An
            // unrelated hint on a sibling gets only that sibling's weight.
            let hint = commands[i].and_then(|c| {
                nodes[c].task.command_hint.as_ref()?;
                nodes[c].activity
            });
            let machine = self.machine[i];
            item.add(machine, node, factor(machine), root, hint);
        }
        output.into_values().collect()
    }
}

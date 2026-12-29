//! A display tree for one run. Host trees are complete before we join them.
//! Cross-host links use reports only. Never interpret a PID on a second host.
use super::*;

pub fn valid_link(s: &str) -> bool {
    (1..=48).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub struct Part {
    pub machine: usize,
    pub forest: Forest,
    // Host percentage to cores (sheet) or share of Swarm CPU (card).
    pub factor: Option<f32>,
    pub active: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hop {
    // A distinct, matching connection label on the two supervised processes.
    Reported,
    // Just one client and one SSH session within the declared run.
    SameRun,
}

pub struct Run {
    pub forest: Forest,
    pub machine: Vec<usize>,
    pub hop: Vec<Option<Hop>>,
    pub hosts: usize,
    pub active: usize,
}

fn client(name: &str) -> bool {
    name.eq_ignore_ascii_case("ssh") || name.eq_ignore_ascii_case("ssh.exe")
}

#[derive(Default)]
struct Endpoints {
    clients: Vec<usize>,
    targets: Vec<usize>,
}

impl Run {
    /// Each part belongs to the same explicit agent/session pair. Unreported
    /// agent and SSH families are single-host even when their PIDs match.
    pub fn join(parts: Vec<Part>) -> Self {
        let hosts = parts.len();
        let mut nodes = Vec::new();
        let mut machine = Vec::new();
        let mut roots = Vec::new();
        let mut active = 0;
        let mut partial = false;
        for part in parts {
            let offset = nodes.len();
            if hosts > 1 {
                roots.resize(offset + part.forest.nodes.len(), 0);
                for &i in &part.forest.ordered {
                    roots[offset + i] = part.forest.nodes[i]
                        .parent
                        .map_or(offset + i, |p| roots[offset + p]);
                }
            }
            partial |= part.forest.partial;
            active += usize::from(part.active);
            for mut n in part.forest.nodes {
                n.parent = n.parent.map(|p| p + offset);
                n.children.clear();
                // Leave the host-relative measurements in Task untouched.
                n.totals = Totals::on_host(&n, part.factor, part.active);
                nodes.push(n);
                machine.push(part.machine);
            }
        }
        let mut hop = vec![None; nodes.len()];
        if hosts > 1 {
            Self::connect(&mut nodes, &machine, &roots, &mut hop);
        }
        // A cyclic report can invalidate its own cross-host links. Preserve
        // every validated local parent even in a malformed chain of hops.
        let forest = Forest::assemble(nodes, partial, |i| hop[i].is_some());
        // If a report formed a cycle the shared builder detached its links.
        for (edge, node) in hop.iter_mut().zip(&forest.nodes) {
            if node.parent.is_none() {
                *edge = None;
            }
        }
        Self {
            forest,
            machine,
            hop,
            hosts,
            active,
        }
    }

    fn connect(nodes: &mut [Node], machine: &[usize], roots: &[usize], hop: &mut [Option<Hop>]) {
        let mut links = HashMap::<Option<String>, Endpoints>::new();
        // A tag on a Python child denotes its server-side branch, including
        // the shell and sshd-session above it when the sampler saw them.
        for (i, n) in nodes.iter().enumerate() {
            let key = n.task.ssh_link.clone();
            if client(&n.task.name) {
                links.entry(key).or_default().clients.push(i);
            } else if key.is_some() {
                links.entry(key).or_default().targets.push(roots[i]);
            } else if n.parent.is_none() && launcher::server(&n.task.name) {
                links.entry(None).or_default().targets.push(i);
            }
        }
        // A launcher may annotate both an SSH daemon and its supervised
        // child. They identify one target when the root and label agree.
        for endpoints in links.values_mut() {
            endpoints.targets.sort_unstable();
            endpoints.targets.dedup();
        }
        let mut claimed = HashMap::<usize, usize>::new();
        for (name, endpoints) in &links {
            if name.is_some() {
                for &root in &endpoints.targets {
                    *claimed.entry(root).or_default() += 1;
                }
            }
        }
        for (name, endpoints) in links {
            let ([out], [root]) = (endpoints.clients.as_slice(), endpoints.targets.as_slice())
            else {
                continue;
            };
            if machine[*out] == machine[*root]
                || claimed.get(root).copied().unwrap_or(0) != usize::from(name.is_some())
            {
                continue;
            }
            nodes[*root].parent = Some(*out);
            hop[*root] = Some(if name.is_some() {
                Hop::Reported
            } else {
                Hop::SameRun
            });
        }
    }

    pub fn visible(
        &self,
        order: Order,
        needle: &str,
        focus: Option<(usize, Key)>,
        closed: impl Fn(usize, Key) -> bool,
    ) -> Vec<Visible> {
        if let Some((host, key)) = focus {
            return self.forest.select(
                order,
                |i, k| closed(self.machine[i], k),
                true,
                true,
                |i, n| self.machine[i] == host && n.task.key() == key,
            );
        }
        // Search the entire run. Preserve the other side of the handoff
        // even when only a remote descendant matches.
        let search = !needle.is_empty();
        if search && !self.forest.nodes.iter().any(|n| n.matches(needle)) {
            return Vec::new();
        }
        let mut rows = self.forest.select(
            order,
            |i, k| !search && closed(self.machine[i], k),
            false,
            false,
            |_, _| false,
        );
        if search {
            for r in &mut rows {
                r.matched = self.forest.nodes[r.index].matches(needle);
                r.locked = true;
            }
        }
        rows
    }
}

//! Partition a host's processes before combining any declared sessions.
//! SSH is a local family boundary. A client and a server are never joined
//! just because their names, ports, timestamps or PIDs happen to agree.
use super::*;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(deny_unknown_fields)]
pub struct Launcher {
    pub agent: String,
    pub session: String,
}

impl Launcher {
    pub(super) fn valid(&self) -> bool {
        [&self.agent, &self.session].iter().all(|s| {
            s.trim() == s.as_str()
                && s.chars().count() <= 48
                && crate::agent_data::valid_label(s)
                && !s.contains(['/', '\\', '|'])
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Origin {
    Reported(Launcher),
    Agent(Key, String),
    Ssh(Key),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Declaration {
    pub launcher: Launcher,
    pub task_label: Option<String>,
    pub command_hint: Option<String>,
    pub ssh_link: Option<String>,
}

pub(super) fn server(name: &str) -> bool {
    ["sshd", "sshd-session", "sshd.exe", "sshd-session.exe"]
        .iter()
        .any(|s| s.eq_ignore_ascii_case(name))
}

impl Forest {
    pub fn by_launcher(&self, jobs: &HashMap<Key, Declaration>) -> Vec<(Origin, Forest)> {
        let mut anchors: Vec<Option<usize>> = vec![None; self.nodes.len()];
        let mut reports = HashMap::<usize, Option<&Launcher>>::new();
        let declared = |t: &Task| {
            t.launcher
                .as_ref()
                .or_else(|| jobs.get(&t.key()).map(|j| &j.launcher))
                .cloned()
        };
        // Find the highest local agent. Without one, show each standalone
        // SSH client or server-side command as its own unlinked family.
        for &i in &self.ordered {
            let node = &self.nodes[i];
            let t = &node.task;
            let parent = node.parent.map(|p| &self.nodes[p]);
            let inherited = node
                .parent
                .and_then(|p| anchors[p])
                .filter(|&root| !agent_tool(&t.name) || agent_tool(&self.nodes[root].task.name));
            let boundary = parent.is_some_and(|p| server(&p.task.name)) && !server(&t.name);
            anchors[i] = inherited.or_else(|| {
                if agent_tool(&t.name)
                    || t.name.eq_ignore_ascii_case("ssh")
                    || t.name.eq_ignore_ascii_case("ssh.exe")
                {
                    Some(i)
                } else if boundary {
                    // Include an unshared daemon in the displayed path. A
                    // listener with several logins cannot belong to one job.
                    node.parent
                        .filter(|&p| self.nodes[p].children.len() == 1)
                        .or(Some(i))
                } else {
                    None
                }
            });
            if let Some(root) = anchors[i]
                && root != i
                && anchors[root].is_none()
            {
                // A sole session's daemon is part of this branch, even
                // without a report. Shared listeners stay outside it.
                anchors[root] = Some(root);
            }
            if let Some(root) = anchors[i]
                && let Some(tag) = t
                    .launcher
                    .as_ref()
                    .or_else(|| jobs.get(&t.key()).map(|j| &j.launcher))
            {
                reports
                    .entry(root)
                    .and_modify(|old| {
                        if *old != Some(tag) {
                            *old = None;
                        }
                    })
                    .or_insert(Some(tag));
            }
        }
        // Promote a declaration to its launcher only if every declaration
        // inside that family agrees. Conflicting subtrees stay separate.
        let mut owner = vec![None; self.nodes.len()];
        let mut partitions = std::collections::BTreeMap::<Origin, Vec<Task>>::new();
        for &i in &self.ordered {
            let n = &self.nodes[i];
            let t = &n.task;
            let tag = declared(t).or_else(|| reports.get(&i).copied().flatten().cloned());
            let origin = tag
                .map(Origin::Reported)
                .or_else(|| {
                    n.parent.and_then(|p| {
                        owner[p].clone().filter(|k| {
                            matches!(k, Origin::Reported(_)) || anchors[i] == anchors[p]
                        })
                    })
                })
                .or_else(|| {
                    anchors[i].map(|root| {
                        let task = &self.nodes[root].task;
                        if agent_tool(&task.name) {
                            Origin::Agent(task.key(), task.name.clone())
                        } else {
                            Origin::Ssh(task.key())
                        }
                    })
                });
            if let Some(key) = origin {
                owner[i] = Some(key.clone());
                let mut task = t.clone();
                if t.launcher.is_none()
                    && let Some(link) = jobs.get(&t.key())
                {
                    task.launcher = Some(link.launcher.clone());
                    task.task_label.clone_from(&link.task_label);
                    task.ssh_link.clone_from(&link.ssh_link);
                    if task.command_hint.is_none() {
                        task.command_hint.clone_from(&link.command_hint);
                    }
                }
                partitions.entry(key).or_default().push(task);
            }
        }
        partitions
            .into_iter()
            .map(|(k, tasks)| (k, Forest::new(tasks, self.partial)))
            .collect()
    }
}

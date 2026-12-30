//! Only the owner-enabled, authenticated viewer can request this projection.
//! The browser navigates one bounded response. No remote input reaches egui.
use super::*;
use crate::{
    history::Plot,
    ui::{App, Dialog},
};
use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize)]
struct Dashboard {
    theme: crate::ui::Skin,
    #[serde(skip_serializing_if = "Option::is_none")]
    theme_revision: Option<String>,
    interval: u64,
    paused: bool,
    scope: &'static str,
    tab: &'static str,
    hosts: Vec<Machine>,
    swarm: Machine,
    coverage: [u32; 5],
    process_hosts: u32,
    gap_ms: u32,
}

#[derive(Serialize)]
struct Machine {
    id: u64,
    name: String,
    chip: String,
    state: &'static str,
    guest: bool,
    live: bool,
    cores: Option<f32>,
    memory: Option<[u64; 2]>,
    space: Option<[u64; 2]>,
    plot: Plot,
    tasks: Vec<Task>,
    containers: Option<Vec<Task>>,
}

#[derive(Serialize)]
struct Task {
    name: String,
    cpu: Option<f32>,
    ram: Option<u64>,
    host: Option<usize>,
}

fn label(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(64)
        .collect()
}
fn task(name: &str, cpu: Option<f32>, ram: Option<u64>) -> Task {
    // Keep executable labels only. Never expose raw process rows or paths.
    Task {
        name: label(name.rsplit(['/', '\\']).next().unwrap_or("")),
        cpu,
        ram,
        host: None,
    }
}

impl Machine {
    fn new(
        name: String,
        chip: String,
        state: &'static str,
        reading: Option<Reading>,
        plot: Plot,
    ) -> Self {
        let live = reading.is_some();
        let row = reading.unwrap_or_default();
        Self {
            id: 0,
            name,
            chip,
            state,
            guest: false,
            live,
            cores: row.capacity,
            memory: row.memory,
            space: row.system_space,
            plot,
            tasks: vec![],
            containers: None,
        }
    }
}

impl App {
    pub(in crate::ui) fn dashboard_payload(&self, ctx: &Context) -> Option<Vec<u8>> {
        self.dashboard_for(self.status(ctx).1)
    }

    pub(super) fn dashboard_for(&self, state: &'static str) -> Option<Vec<u8>> {
        if !self.can_mirror() {
            return None;
        }
        let now = Instant::now();
        let instant = history_time();
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis() as u64;
        let graph = |h: &History| h.viewer_plot(None, instant, wall);
        let view = &self.swarm;
        let gpu = self
            .sample
            .adapter(self.selected_adapter)
            .map(|g| (g.luid, g.physical_index));
        let mut local = Machine::new(
            "This PC".into(),
            label(&view.chip),
            state,
            view.local_data(state),
            self.history.viewer_plot(gpu, instant, wall),
        );
        if !self.private && !self.schedule.paused && local.live {
            if !self.table.stale {
                let mut rows: Vec<_> = self
                    .table
                    .active()
                    .iter()
                    .filter(|r| r.rates_valid)
                    .collect();
                let order = |a: &&crate::process::Row, b: &&crate::process::Row| {
                    b.cpu
                        .total_cmp(&a.cpu)
                        .then_with(|| b.memory.cmp(&a.memory))
                        .then_with(|| a.pid.cmp(&b.pid))
                };
                if rows.len() > 32 {
                    rows.select_nth_unstable_by(32, order);
                    rows.truncate(32);
                }
                rows.sort_unstable_by(order);
                local.tasks = rows
                    .into_iter()
                    .map(|r| task(&r.name, Some(r.cpu), Some(r.memory)))
                    .collect();
            }
            if self.table.pane == Pane::Containers
                && self
                    .containers
                    .engines
                    .iter()
                    .any(|e| e.status.is_none() || !e.rows.is_empty())
            {
                local.containers = Some(
                    self.containers
                        .engines
                        .iter()
                        .flat_map(|e| &e.rows)
                        .take(256)
                        .map(|r| task(&r.name, r.cpu_pct, r.memory))
                        .collect(),
                );
            }
        }
        let mut hosts = vec![local];
        for (i, peer) in view.peers.iter().enumerate() {
            let reading = view
                .enabled
                .then(|| peer.data(now, self.schedule.paused))
                .flatten();
            let state = if !view.enabled {
                "Not monitoring"
            } else {
                peer.state(now, self.schedule.paused).0
            };
            let chip = peer
                .model
                .as_deref()
                .map(label)
                .unwrap_or_else(|| reading.map_or("", |r| r.platform.label()).into());
            let name = if self.private {
                format!("Host {}", i + 1)
            } else {
                label(peer.watch.host.name())
            };
            let mut host = Machine::new(
                name,
                chip,
                state,
                reading,
                if view.enabled {
                    graph(&peer.history)
                } else {
                    Plot::default()
                },
            );
            host.id = peer.viewer_id;
            host.guest = peer.watch.nested;
            if host.live
                && !self.private
                && !self.schedule.paused
                && let Some(rows) = peer.watch.processes()
            {
                host.tasks = rows
                    .iter()
                    .take(5)
                    .map(|r| task(&r.name, Some(r.cpu), Some(r.rss)))
                    .collect();
            }
            hosts.push(host);
        }
        if let Some(Dialog::Machine(i)) = self.dialog
            && !self.private
            && !self.schedule.paused
            && let Some(host) = hosts.get_mut(i)
            && host.live
            && let Some(list) = view.container_detail.current()
        {
            host.containers = Some(
                list.iter()
                    .take(256)
                    .map(|r| task(&r.name, r.cpu, r.memory))
                    .collect(),
            );
        }
        let totals = view.fresh_totals(view.byte_revision(self.private).3);
        let c = totals.coverage;
        let live = view.enabled && c.active != 0;
        let (count, total) = view.coverage();
        let state = if !view.enabled {
            "Not monitoring"
        } else if self.schedule.paused {
            "Paused"
        } else if !live {
            "Waiting"
        } else if count < total {
            "Partial"
        } else {
            "Live"
        };
        let mut swarm = Machine::new(
            "Swarm".into(),
            format!("{} of {total} hosts", c.active.count_ones()),
            state,
            live.then_some(totals.reading),
            if view.enabled {
                graph(&view.board.history)
            } else {
                Plot::default()
            },
        );
        if live && !self.private && !self.schedule.paused {
            swarm.tasks = view
                .board
                .ranked
                .iter()
                .filter(|r| hosts.get(r.host).is_some_and(|h| h.live && !h.guest))
                .map(|r| Task {
                    host: Some(r.host),
                    ..task(&r.process.name, Some(r.share), Some(r.process.rss))
                })
                .collect();
        }
        let dashboard = Dashboard {
            theme: self.theme.id,
            theme_revision: self.theme.local_revision(),
            interval: self.schedule.millis,
            paused: self.schedule.paused,
            scope: if view.combined() { "swarm" } else { "local" },
            tab: match self.table.pane {
                Pane::Swarm => "swarm",
                Pane::Containers => "containers",
                Pane::Processes => "processes",
            },
            hosts,
            swarm,
            coverage: [
                c.cpu.count_ones(),
                c.memory.count_ones(),
                c.disk.count_ones(),
                c.network.count_ones(),
                total as u32,
            ],
            process_hosts: if live && !self.private && !self.schedule.paused {
                (view.board.ranked_hosts & c.cpu).count_ones()
            } else {
                0
            },
            gap_ms: (crate::history::MAX_INTERVAL * 1000.) as u32,
        };
        serde_json::to_vec(&dashboard)
            .ok()
            .filter(|bytes| bytes.len() <= 1024 * 1024)
    }
}

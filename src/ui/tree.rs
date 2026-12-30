//! The desktop tree uses an independent forest for each source. Only the
//! current sheet retains it. There is no joined process namespace.
mod analytics;
pub(super) mod brief;
mod draw;
mod groups;
mod inline;
mod rows;
mod toolbar;
pub(super) use toolbar::{VIEWS, View};
pub(super) mod trend;
mod usage;
use super::{Dialog, swarm};
use crate::swarm::aggregate::Totals;

fn search_id(inline: bool) -> Id {
    Id::unique(("tree-filter", inline))
}
pub(super) fn surrender(m: &mut Memory) {
    for id in [false, true].map(search_id) {
        m.surrender_focus(id);
    }
}
pub(super) fn typing(m: &Memory) -> bool {
    [false, true]
        .map(search_id)
        .into_iter()
        .any(|id| m.has_focus(id) || m.had_focus_last_frame(id))
}

#[derive(Clone, Copy)]
enum LayoutKind<'a> {
    Sheet { fleet: bool },
    Local,
    Card(&'a Totals),
}

use super::{App, Pane, Table, format as fmt, glyph::Glyph, style::*};
use crate::process::tree::{Folds, Forest, Key, Order, Task, Visible};
use eframe::egui::*;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Source {
    Local,
    Peer(u64),
    Worker(String),
}

pub(super) enum Data<'a> {
    Local(&'a Table),
    Remote(Option<Arc<Forest>>),
    Report(u64, Option<&'a [Task]>),
}

pub(super) struct Input<'a> {
    pub id: Source,
    pub host: Option<[u8; 32]>,
    pub title: String,
    pub state: (String, Tone),
    pub capacity: Option<f32>,
    pub eligible: bool,
    pub contributes: bool,
    pub memory: Option<u64>,
    pub data: Data<'a>,
}

struct Machine {
    id: Source,
    host: Option<[u8; 32]>,
    title: String,
    state: (String, Tone),
    capacity: Option<f32>,
    eligible: bool,
    contributes: bool,
    memory: Option<u64>,
    forest: Option<Arc<Forest>>,
    // Bundle names from the same local sample, indexed like the forest.
    apps: Vec<Option<Arc<str>>>,
    revision: Option<u64>,
    observed: Option<std::time::Instant>,
    folds: Folds,
    visible: Vec<Visible>,
    dirty: bool,
    // Only the sample changed. Combined views can wait for other hosts.
    fresh: bool,
    leaders: Vec<(u32, String)>,
}

#[derive(Default, Clone, PartialEq)]
struct Filter {
    query: String,
    agents: bool,
    top: bool,
    grouped: bool,
    tasks: bool,
    usage: bool,
    run: Option<Arc<groups::Runs>>,
    focus: Option<Key>,
    order: Order,
}

struct Previous {
    source: Option<Source>,
    filter: Filter,
    offset: f32,
}

#[derive(Default)]
pub(super) struct Panel {
    groups: groups::Groups,
    selected: Option<Source>,
    machines: Vec<Machine>,
    filter: Filter,
    frozen: bool,
    reset_scroll: bool,
    offset: f32,
    restore: Option<f32>,
    previous: Option<Previous>,
    saved_tree: Option<Previous>,
    focus_search: bool,
}

impl Machine {
    fn new(id: Source) -> Self {
        Self {
            id,
            host: None,
            title: String::new(),
            state: (String::new(), Tone::Neutral),
            capacity: None,
            eligible: true,
            contributes: false,
            memory: None,
            revision: None,
            observed: None,
            forest: None,
            apps: Vec::new(),
            folds: Folds::default(),
            visible: Vec::new(),
            dirty: true,
            fresh: false,
            leaders: Vec::new(),
        }
    }

    fn update(&mut self, input: Input<'_>) {
        self.dirty |= self.title != input.title || self.host != input.host;
        self.host = input.host;
        if self.contributes != input.contributes || self.eligible != input.eligible {
            self.observed = Some(std::time::Instant::now());
        }
        self.title = input.title;
        self.state = input.state;
        self.dirty |= self.eligible != input.eligible;
        self.eligible = input.eligible;
        self.contributes = input.contributes;
        self.capacity = input.capacity;
        self.memory = input.memory;
        let present = self.forest.is_some();
        // Local tables and reports are rebuilt once per observation. The
        // SSH worker already built its tree away from the UI thread.
        self.forest = match input.data {
            Data::Local(table) => {
                if self.revision == Some(table.revision) {
                    return;
                }
                self.revision = Some(table.revision);
                let system = Arc::<str>::from("Windows services");
                self.apps = table
                    .rows
                    .iter()
                    .map(|row| {
                        row.application
                            .clone()
                            .or_else(|| row.system_service.then(|| system.clone()))
                    })
                    .collect();
                Some(Arc::new(Forest::new(
                    table.rows.iter().map(Task::from),
                    false,
                )))
            }
            Data::Report(stamp, tasks) => {
                if self.revision == Some(stamp) {
                    return;
                }
                self.revision = Some(stamp);
                tasks.map(|tasks| Arc::new(Forest::new(tasks.iter().cloned(), false)))
            }
            Data::Remote(sample) => {
                if sample.is_none() && self.forest.is_none() {
                    return;
                }
                if let (Some(last), Some(now)) = (&self.forest, &sample)
                    && Arc::ptr_eq(last, now)
                {
                    return;
                }
                sample
            }
        };
        self.observed = Some(std::time::Instant::now());
        if let Some(forest) = &self.forest {
            self.folds.retain(forest);
        } else {
            self.visible.clear();
        }
        self.dirty |= present != self.forest.is_some();
        self.fresh = true;
    }

    fn refresh(&mut self, f: &Filter) {
        if (self.dirty || self.fresh)
            && let Some(forest) = &self.forest
        {
            self.visible = if f.top {
                forest.paths(&self.folds, &self.leaders)
            } else {
                forest.visible(f.order, &self.folds, &f.query, f.agents, f.focus)
            };
            self.dirty = false;
            self.fresh = false;
        }
    }

    fn count(&self) -> usize {
        self.forest.as_ref().map_or(0, |f| f.nodes.len())
    }
}

impl Panel {
    // Carry only the selected view across the scope switch. Hosts, search
    // filters and chart history belong to the original set of machines.
    pub(super) fn for_scope(&self, swarm: bool) -> Self {
        if self.is_usage() {
            Self::usage()
        } else if self.is_tasks() {
            Self::tasks()
        } else if swarm {
            Self::top()
        } else {
            Self::default()
        }
    }

    pub(super) fn usage() -> Self {
        let mut panel = Self::tasks();
        panel.filter.usage = true;
        panel
    }

    pub(super) fn is_usage(&self) -> bool {
        self.filter.usage
    }

    pub(super) fn tasks() -> Self {
        let mut panel = Self::launchers();
        panel.filter.tasks = true;
        panel
    }

    pub(super) fn is_tasks(&self) -> bool {
        self.filter.tasks
    }

    fn set_tasks(&mut self, tasks: bool) {
        self.filter = Filter {
            grouped: true,
            tasks,
            order: self.filter.order,
            ..Default::default()
        };
        self.previous = None;
        self.selected = None;
        self.invalidate();
    }

    fn inspect_run(&mut self, run: groups::Runs) {
        self.previous = Some(Previous {
            source: None,
            filter: self.filter.clone(),
            offset: self.offset,
        });
        self.filter = Filter {
            grouped: true,
            run: Some(Arc::new(run)),
            ..Default::default()
        };
        self.groups.set_all(false);
        self.invalidate();
    }

    pub(super) fn launchers() -> Self {
        Self {
            filter: Filter {
                grouped: true,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    pub(super) fn top() -> Self {
        Self {
            filter: Filter {
                top: true,
                ..Default::default()
            },
            ..Default::default()
        }
    }
    pub(super) fn toggle_grouping(&mut self) {
        if self.filter.tasks {
            self.set_tasks(false);
            return;
        }
        if self.previous.as_ref().is_some_and(|v| v.filter.grouped) {
            self.back();
            return;
        }
        self.previous = None;
        self.filter.grouped = !self.filter.grouped;
        if self.filter.grouped {
            // The grouped view is global, even when entered from a host sheet.
            self.selected = None;
        }
        self.filter.top = false;
        self.filter.agents = false;
        self.filter.focus = None;
        self.invalidate();
    }
    pub(super) fn focus_search(&mut self) {
        if self.filter.run.is_some() && self.filter.focus.is_some() {
            self.back();
        }
        self.back();
        self.focus_search = true;
        self.invalidate();
    }
    fn invalidate(&mut self) {
        self.reset_scroll = true;
        for m in &mut self.machines {
            m.dirty = true;
        }
    }
    pub(super) fn focused(source: Source, focus: Option<Key>) -> Self {
        Self {
            selected: Some(source),
            filter: Filter {
                focus,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    pub(super) fn wants(&self, id: &Source) -> bool {
        !self.frozen && (self.filter.grouped || self.selected.as_ref().is_none_or(|s| s == id))
    }

    // A click is a temporary drill-down. Returning should preserve the
    // worker, query, grouping and scroll position that led to this branch.
    pub(super) fn back(&mut self) -> bool {
        if self.filter.usage && self.groups.usage.back() {
            return true;
        }
        let had_focus = self.filter.focus.take().is_some();
        if had_focus && self.filter.run.is_some() {
            self.selected = None;
            self.invalidate();
            return true;
        }
        if !had_focus && self.filter.run.is_none() {
            return false;
        }
        if let Some(previous) = self.previous.take() {
            self.filter = previous.filter;
            self.selected = previous.source;
            self.restore = Some(previous.offset);
        }
        self.invalidate();
        true
    }

    fn focus_branch(&mut self, source: Source, key: Key) {
        if self.filter.focus == Some(key) && self.selected.as_ref() == Some(&source) {
            self.back();
            return;
        }
        if self.filter.focus.is_none() && self.filter.run.is_none() {
            self.previous = Some(Previous {
                source: self.selected.clone(),
                filter: self.filter.clone(),
                offset: self.offset,
            });
        }
        self.selected = Some(source);
        self.filter = Filter {
            focus: Some(key),
            grouped: self.filter.grouped,
            run: self.filter.run.clone(),
            order: self.filter.order,
            ..Default::default()
        };
        self.invalidate();
    }

    fn observe(&mut self, inputs: Vec<Input<'_>>) {
        // A stable host list is the common case. Reuse its storage and
        // avoid re-matching each machine on every egui repaint.
        if self
            .machines
            .iter()
            .map(|m| &m.id)
            .eq(inputs.iter().map(|i| &i.id))
        {
            for (machine, input) in self.machines.iter_mut().zip(inputs) {
                machine.update(input);
            }
            return;
        }
        let mut previous = std::mem::take(&mut self.machines);
        self.reset_scroll |= previous.is_empty();
        self.machines = inputs
            .into_iter()
            .map(|input| {
                let mut m = previous
                    .iter()
                    .position(|m| m.id == input.id)
                    .map(|i| previous.swap_remove(i))
                    .unwrap_or_else(|| Machine::new(input.id.clone()));
                m.update(input);
                m
            })
            .collect();
    }

    pub(super) fn show(&mut self, ui: &mut Ui, r: Rect, inputs: Vec<Input<'_>>, fleet: bool) {
        if !self.frozen && (self.machines.is_empty() || !ui.input(|i| i.pointer.primary_down())) {
            self.observe(inputs);
        }
        self.draw(ui, r, fleet);
    }
}

impl App {
    pub(super) fn show_tree(&mut self, ui: &mut Ui, r: Rect, title_end: f32, y: f32) {
        let pal = palette(ui.ctx());
        let swarm = self.table.pane == Pane::Swarm;
        let label = if swarm { "Personal Swarm" } else { "This PC" };
        left(
            ui.painter(),
            title_end + 18.,
            y,
            format!("{label}  ·  Private"),
            sans(13.),
            pal.muted,
        );
        if swarm::pill(
            ui,
            rect(r.right() - 171., y - 14., 126., 28.),
            "Task report",
            Glyph::Talk,
            pal.secondary,
            "See task costs across the dashboard or on one machine",
        ) {
            self.report.open_tasks();
            self.dialog = Some(Dialog::Report);
        }
        let mut panel = self.tree.take().unwrap_or_default();
        panel.groups.read_board = !self.private && self.capture.is_none();
        if !panel.frozen {
            panel.groups.usage.expected_hosts = swarm.then(|| self.swarm.coverage().1);
        }
        panel.groups.all_hosts = swarm;
        panel.groups.pace = std::time::Duration::from_millis(self.schedule.millis);
        let mut inputs = vec![self.local_input(ui.ctx())];
        if swarm {
            self.swarm.tree_inputs(&mut inputs);
        }
        panel.show(ui, r, inputs, false);
        self.tree = Some(panel);
    }
    fn local_input(&self, ctx: &Context) -> Input<'_> {
        let (color, state) = self.status(ctx);
        Input {
            id: Source::Local,
            host: Some(crate::archive::cli::jobs::tree_host("local")),
            title: "This PC".into(),
            capacity: crate::swarm::Reading::from(&self.sample.host).capacity,
            eligible: true,
            contributes: !self.table.stale && state == "LIVE",
            state: if self.table.stale {
                ("Last reading".into(), Tone::Warning)
            } else {
                (state.into(), color)
            },
            memory: Some(self.sample.host.memory.total),
            data: Data::Local(&self.table),
        }
    }
}

// Preserve topology in private exports, removing every original ID and
// timestamp. Check birth order before discarding it.
pub(super) fn masked_parents(rows: impl Iterator<Item = (u32, u32, u64)> + Clone) -> Vec<u32> {
    let map: std::collections::HashMap<_, _> = rows
        .clone()
        .enumerate()
        .map(|(i, (pid, _, start))| (pid, (i as u32 + 100, start)))
        .collect();
    rows.map(|(_, ppid, birth)| {
        map.get(&ppid)
            .filter(|(_, start)| ppid > 0 && *start > 0 && *start <= birth)
            .map_or(0, |(id, _)| *id)
    })
    .collect()
}

#[cfg(test)]
mod tests;

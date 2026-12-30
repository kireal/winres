//! Both dashboard entry points retain the surrounding graphs. Host rows,
//! history and the list's grouping preference are independent of the tree.
use super::*;
use crate::ui::{tabs, tree::rows::headers};

use super::toolbar::{Tool, menu_item, more, more_button};

impl View {
    // Keep every target stationary, including when no tree sampler is active.
    fn header(self, ui: &Ui, r: Rect) -> (Self, bool) {
        let pal = palette(ui.ctx());
        let p = ui.painter();
        let y = r.top() + 14.;
        let (title, icon, hint) = match self {
            Self::Usage => ("ACTIVITY", Glyph::App, "Expand usage"),
            Self::Tasks => ("ACTIVITY", Glyph::App, "Expand tasks"),
            Self::Tree => ("TREES", Glyph::Tree, "Expand process trees"),
            Self::List => ("PROCESSES", Glyph::Task, "Browse all processes by machine"),
        };
        let compact = r.width() < 356.;
        let expand = rect(r.right() - 27., y - 13., 27., 26.);
        let menu_w = if compact { 52. } else { 59. };
        let more = rect(expand.left() - menu_w - 3., y - 13., menu_w, 26.);
        let width = if compact { 48. } else { 61. };
        let tabs = rect(more.left() - 2. * width - 5., y - 14., 2. * width, 28.);
        icon.paint(p, pos2(r.left() + 10., y), 20., pal.secondary);
        left(
            p,
            r.left() + 28.,
            y,
            title,
            pal.display(if compact { 20. } else { 22. }),
            pal.bright,
        );
        let mut next = self.tabs(ui, tabs, &VIEWS[2..], false);
        let tint = if matches!(self, Self::Tree | Self::List) {
            pal.secondary
        } else {
            pal.muted
        };
        more_button(ui, more, tint).show(|ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            for (view, name, icon) in [
                (Self::Tree, "Process trees", Glyph::Tree),
                (Self::List, "Top processes", Glyph::List),
            ] {
                if menu_item(ui, name, icon, self == view, name) {
                    next = view;
                }
            }
        });
        let res = click(ui, expand, "open-full-tree");
        let hot = res.hovered() || res.has_focus();
        if hot {
            field(p, expand, pal.edge, pal.raised);
        }
        Glyph::Expand.paint(
            p,
            expand.center(),
            15.,
            if hot { pal.bright } else { pal.muted },
        );
        (next, res.on_hover_text(hint).clicked())
    }
}

impl App {
    pub(in crate::ui) fn toggle_tree(&mut self) {
        match self.table.pane {
            Pane::Processes => {
                if View::current(self.local_tree.as_ref()) == View::Tree {
                    self.local_tree = None;
                } else {
                    View::Tree.select(&mut self.local_tree);
                }
            }
            Pane::Swarm if self.swarm.combined() && !self.table.expanded => {
                if self.card_tree.take().is_none() {
                    self.card_tree = Some(Panel::top());
                }
            }
            Pane::Swarm => self.dialog = Some(Dialog::Tree),
            Pane::Containers => (),
        }
    }

    pub(in crate::ui) fn processes(&mut self, ui: &mut Ui, area: Rect) {
        let pal = palette(ui.ctx());
        panel(ui.painter(), area, pal.edge, pal.panel);
        let inner = area.shrink(2.);
        let h = if inner.height() < 245. { 42. } else { 52. };
        let bar = inner.with_max_y(inner.top() + h);
        let y = bar.center().y;
        let current = self.local_tree.as_ref();
        let covered = self.dialog == Some(Dialog::Tree);
        let count = match current {
            None => self.table.count(),
            Some(t) if !t.frozen && !covered => self.table.rows.len().to_string(),
            Some(t) => t
                .machines
                .first()
                .map_or(self.table.rows.len(), Machine::count)
                .to_string(),
        };
        let unit = if current.is_some_and(|t| t.frozen) {
            "frozen"
        } else if self.table.stale {
            "last reading"
        } else if current.is_none() && self.table.grouped {
            "groups"
        } else {
            "processes"
        };
        let (pane, x) = tabs::show(ui, bar, Pane::Processes, &count, unit);
        self.table.pane = pane;
        let full = tabs::expand(ui, bar, &mut self.table.expanded);
        let menu = rect(full.left() - 70., y - 15., 62., 30.);
        let width = if bar.width() < 1100. { 244. } else { 292. };
        let modes = rect(menu.left() - width - 7., y - 15., width, 30.);
        let search = rect(x + 9., y - 15., modes.left() - x - 19., 30.);
        let active = View::current(current);
        let next = active.tabs(ui, modes, &VIEWS, false);
        let tool = more(ui, menu, current, Some(self.table.grouped));
        if active != next {
            next.select(&mut self.local_tree);
            ui.ctx().request_repaint();
        }
        match tool {
            Some(Tool::Apps) => {
                if self.local_tree.take().is_none() || !self.table.grouped {
                    self.table.toggle_grouping();
                }
            }
            Some(tool) => self.local_tree.get_or_insert_default().tool(tool),
            None => {}
        }

        let body = inner.with_min_y(bar.bottom());
        let Some(mut tree) = self.local_tree.take() else {
            self.table.search_bar(ui, search);
            if let Some(row) = self.table.show(ui, body, &mut self.icons) {
                self.dialog = Some(Dialog::Process(row));
            }
            return;
        };
        tree.groups.read_board = !covered && !self.private && self.capture.is_none();
        let before = tree.filter.clone();
        if !covered
            && !tree.frozen
            && (tree.machines.is_empty() || !ui.input(|i| i.pointer.primary_down()))
        {
            tree.observe(vec![self.local_input(ui.ctx())]);
        }
        tree.search_bar(ui, search, true);
        let mut list = body;
        if !tree.is_tasks() {
            let header = body.with_max_y(body.top() + 30.);
            headers(ui, header, &mut tree.filter.order, tree.filter.grouped);
            list.set_top(header.bottom());
        }
        if before != tree.filter {
            tree.invalidate();
        }
        tree.list(ui, list, LayoutKind::Local);
        self.open_group_detail(&mut tree);
        self.local_tree = Some(tree);
    }

    pub(in crate::ui) fn swarm_processes(&mut self, ui: &mut Ui, area: Rect) {
        let pal = palette(ui.ctx());
        let p = ui.painter().clone();
        let r = area.shrink2(vec2(14., 9.));
        let y = r.top() + 14.;
        panel(&p, area, pal.edge, pal.panel);
        let mode = View::current(self.card_tree.as_ref());
        let (next, expand) = mode.header(ui, r);
        if mode != next {
            match next {
                View::List => self.card_tree = None,
                View::Tree => match &mut self.card_tree {
                    Some(tree) => tree.set_tasks(false),
                    None => self.card_tree = Some(Panel::top()),
                },
                View::Usage | View::Tasks => {
                    let tree = self.card_tree.get_or_insert_with(Panel::tasks);
                    tree.set_tasks(true);
                    tree.filter.usage = next == View::Usage;
                }
            }
            ui.ctx().request_repaint();
        }
        if expand {
            self.tree = Some(
                self.card_tree
                    .as_ref()
                    .map_or_else(Panel::default, |tree| Panel {
                        groups: tree.groups.expanded(),
                        filter: Filter {
                            agents: tree.filter.agents,
                            grouped: tree.filter.grouped,
                            tasks: tree.filter.tasks,
                            usage: tree.filter.usage,
                            order: tree.filter.order,
                            ..Default::default()
                        },
                        ..Default::default()
                    }),
            );
            self.dialog = Some(Dialog::Tree);
        }
        let Some(mut tree) = self.card_tree.take() else {
            if let Some(idx) = self.swarm.top_processes(ui, area) {
                self.dialog = Some(Dialog::Machine(idx));
            }
            return;
        };
        let covered = self.dialog == Some(Dialog::Tree);
        tree.groups.read_board = !covered && !self.private && self.capture.is_none();
        tree.groups.all_hosts = true;
        tree.groups.pace = std::time::Duration::from_millis(self.schedule.millis);
        tree.groups.usage.expected_hosts = Some(self.swarm.coverage().1);
        let before = tree.filter.clone();
        let y = y + 30.;
        if !tree.is_tasks() {
            let mut x = r.left();
            for (label, w, top, agents, grouped) in [
                ("Top 5", 49., true, false, false),
                ("Agents", 56., false, true, false),
                ("Groups", 59., false, false, true),
                ("All", 33., false, false, false),
            ] {
                if choice(
                    ui,
                    rect(x, y - 12., w, 24.),
                    "card-filter",
                    label,
                    tree.filter.top == top
                        && tree.filter.agents == agents
                        && tree.filter.grouped == grouped,
                ) {
                    tree.filter.top = top;
                    tree.filter.agents = agents;
                    tree.filter.grouped = grouped;
                }
                x += w + 2.;
            }
            let cpu = right(&p, r.right() - 14., y, "Swarm CPU", sans(12.), pal.accent);
            ui.interact(cpu, ui.scope_id().with("branch-share"), Sense::hover())
            .on_hover_text("Each branch includes all its children as a share of total Swarm CPU capacity. ~ indicates partial coverage.");
        }
        let (totals, ranked) = self.swarm.tree_ranking();
        if !covered && (tree.machines.is_empty() || !ui.input(|i| i.pointer.primary_down())) {
            let mut inputs = vec![self.local_input(ui.ctx())];
            self.swarm.tree_inputs(&mut inputs);
            tree.observe(inputs);
            if tree.filter.top {
                for (host, m) in tree.machines.iter_mut().enumerate() {
                    let mut leaders = ranked.iter().filter(|r| r.host == host).map(|r| &r.process);
                    if !leaders
                        .clone()
                        .map(|p| (p.pid, &p.name))
                        .eq(m.leaders.iter().map(|(id, s)| (*id, s)))
                    {
                        m.leaders = leaders.by_ref().map(|p| (p.pid, p.name.clone())).collect();
                        m.dirty = true;
                    }
                }
            }
        }
        if before != tree.filter {
            tree.invalidate();
        }
        let body = r.with_min_y(if tree.is_tasks() { y - 9. } else { y + 17. });
        if let Some((source, key)) = tree.list(ui, body, LayoutKind::Card(&totals)) {
            let mut panel = if tree.filter.grouped {
                Panel::launchers()
            } else {
                Panel::default()
            };
            panel.groups = tree.groups.expanded();
            panel.focus_branch(source, key);
            self.tree = Some(panel);
            self.dialog = Some(Dialog::Tree);
        }
        self.open_group_detail(&mut tree);
        self.card_tree = Some(tree);
    }

    pub(in crate::ui) fn close_tree(&mut self) {
        // The covered panel skipped these samples. Bring the history back
        // without inheriting the detail sheet's selection or scroll position.
        if let Some(sheet) = self.tree.take()
            && let Some(panel) = self.local_tree.as_mut().or(self.card_tree.as_mut())
            && !panel.frozen
        {
            panel.groups.resume(sheet.groups);
        }
    }

    // Small local panes and the Swarm card open the same detail window.
    fn open_group_detail(&mut self, tree: &mut Panel) {
        let usage = std::mem::take(&mut tree.groups.usage.inspect);
        if !usage && !std::mem::take(&mut tree.groups.tasks.inspect) {
            return;
        }
        let mut expanded = if usage {
            Panel::usage()
        } else {
            Panel::tasks()
        };
        expanded.groups = tree.groups.expanded();
        expanded.filter.order = tree.filter.order;
        if usage {
            tree.groups.usage.back();
        } else {
            tree.groups.tasks.close_detail();
        }
        if tree.frozen {
            expanded.frozen = true;
            for m in &tree.machines {
                expanded.machines.push(Machine {
                    title: m.title.clone(),
                    host: m.host,
                    capacity: m.capacity,
                    eligible: m.eligible,
                    contributes: m.contributes,
                    forest: m.forest.clone(),
                    apps: m.apps.clone(),
                    observed: m.observed,
                    ..Machine::new(m.id.clone())
                });
            }
        }
        self.tree = Some(expanded);
        self.dialog = Some(Dialog::Tree);
    }
}

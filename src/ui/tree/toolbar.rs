//! Shared navigation for the local table, task sheets and reported fleets.
//! Only window size determines the controls' hit boxes. Counts and drill-downs
//! live in the space to their left.
use super::*;
use crate::ui::tabs;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::ui) enum View {
    List,
    Tree,
    Usage,
    Tasks,
}

impl View {
    pub(in crate::ui) fn current(tree: Option<&Panel>) -> Self {
        match tree {
            None => Self::List,
            Some(t) if t.is_usage() => Self::Usage,
            Some(t) if t.is_tasks() => Self::Tasks,
            Some(_) => Self::Tree,
        }
    }

    pub(in crate::ui) fn tabs(self, ui: &Ui, r: Rect, views: &[Self], fleet: bool) -> Self {
        let pal = palette(ui.ctx());
        let p = ui.painter();
        let mut next = self;
        field(p, r, pal.line, pal.inset);
        let width = r.width() / views.len() as f32;
        for (i, &view) in views.iter().enumerate() {
            let (label, hint) = match view {
                Self::List if fleet => ("Workers", "Show the worker list"),
                Self::List => ("Process", "Show the process list and application groups"),
                Self::Tree => ("Tree", "Follow process parents and compare branches"),
                Self::Usage => ("Usage", "Compare apps and agents by CPU and RAM"),
                Self::Tasks => ("Tasks", "Compare tasks by CPU and RAM"),
            };
            let cell = rect(r.left() + i as f32 * width, r.top(), width, r.height());
            let res = click(ui, cell, ("activity-view", view));
            let fg = if view == self {
                field(p, cell, pal.alt_edge, pal.alt_bg);
                pal.secondary
            } else if res.hovered() || res.has_focus() {
                fill(p, cell.shrink(1.), pal.raised);
                pal.bright
            } else {
                pal.muted
            };
            center(p, cell.center().x, cell.center().y, label, sans(13.), fg);
            if res.on_hover_text(hint).clicked() {
                next = view;
            }
        }
        next
    }

    pub(in crate::ui) fn select(self, panel: &mut Option<Panel>) {
        if self == Self::List {
            *panel = None;
        } else {
            panel.get_or_insert_default().switch(self);
        }
    }
}

pub(in crate::ui) const VIEWS: [View; 4] = [View::List, View::Tree, View::Usage, View::Tasks];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Tool {
    Apps,
    Agents,
    Launcher,
    Freeze,
    Expand,
    Collapse,
}

pub(super) fn more_button(ui: &Ui, r: Rect, color: Color32) -> Popup<'_> {
    let pal = palette(ui.ctx());
    let res = click(ui, r, "activity-more");
    let popup = Popup::menu(&res).gap(4.).width(175.);
    let hot = res.hovered() || res.has_focus() || popup.is_open();
    let fg = if hot { pal.bright } else { color };
    let p = ui.painter();
    if hot {
        field(p, r, pal.edge, pal.raised);
    }
    center(p, r.center().x - 6., r.center().y, "More", sans(13.), fg);
    Glyph::GearDown.paint(p, pos2(r.right() - 8., r.center().y), 9., fg);
    popup
}

pub(super) fn menu_item(ui: &mut Ui, label: &str, icon: Glyph, checked: bool, hint: &str) -> bool {
    let pal = palette(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(171., 30.), Sense::hover());
    let res = click(ui, r, ("activity-tool", label));
    let p = ui.painter();
    let y = r.center().y;
    if res.hovered() || res.has_focus() {
        fill(p, r, pal.edge);
    }
    icon.paint(p, pos2(r.left() + 15., y), 16., pal.secondary);
    left(p, r.left() + 30., y, label, sans(13.), pal.bright);
    if checked {
        Glyph::Check.paint(p, pos2(r.right() - 13., y), 13., pal.accent);
    }
    if res.on_hover_text(hint).clicked() {
        ui.close();
        return true;
    }
    false
}

pub(super) fn more(ui: &Ui, r: Rect, panel: Option<&Panel>, apps: Option<bool>) -> Option<Tool> {
    let pal = palette(ui.ctx());
    let tree = panel.filter(|p| !p.is_tasks());
    let frozen = panel.is_some_and(|p| p.frozen);
    let agents = tree.is_some_and(|p| p.filter.agents);
    let grouped = tree.is_some_and(|p| p.filter.grouped);
    let apps_on = panel.is_none() && apps == Some(true);
    let color = if frozen {
        pal.warning
    } else if apps_on || agents || grouped {
        pal.secondary
    } else {
        pal.muted
    };
    let mut action = None;
    more_button(ui, r, color).show(|ui| {
        ui.spacing_mut().item_spacing.y = 2.;
        let mut item = |tool, label, icon, checked, hint| {
            let enabled = match tool {
                Tool::Freeze => panel.is_some(),
                Tool::Expand | Tool::Collapse => tree.is_some(),
                _ => true,
            };
            ui.add_enabled_ui(enabled, |ui| {
                if menu_item(ui, label, icon, checked, hint) {
                    action = Some(tool);
                }
            });
        };
        if apps.is_some() {
            item(
                Tool::Apps,
                "Group apps",
                Glyph::Group,
                apps_on,
                "Group applications with their helpers in Process",
            );
        }
        item(
            Tool::Agents,
            "Agent tools",
            Glyph::Task,
            agents,
            "Show agent tools with their parents and children in Tree",
        );
        item(
            Tool::Launcher,
            "By launcher",
            Glyph::Tree,
            grouped,
            "Group agent and SSH branches in Tree",
        );
        if apps.is_some() {
            item(
                Tool::Freeze,
                "Freeze",
                Glyph::Pause,
                frozen,
                "Hold this view while monitoring continues. Click again to resume.",
            );
        }
        item(
            Tool::Expand,
            "Expand all",
            Glyph::Expand,
            false,
            "Open every branch",
        );
        item(
            Tool::Collapse,
            "Collapse all",
            Glyph::Shrink,
            false,
            "Paths to matches stay open",
        );
    });
    action
}

impl Panel {
    fn switch(&mut self, next: View) {
        if next == View::current(Some(self)) {
            return;
        }
        if self.filter.run.is_some() {
            // Return to the exact breakdown that launched this run.
            if self.filter.focus.is_some() {
                self.back();
            }
            self.back();
            if next == View::Tasks {
                return;
            }
        }
        if !self.is_tasks() {
            self.saved_tree = Some(self.previous.take().unwrap_or_else(|| Previous {
                source: self.selected.take(),
                filter: std::mem::take(&mut self.filter),
                offset: self.offset,
            }));
        }
        self.selected = None;
        self.restore = None;
        if next == View::Tree {
            if let Some(saved) = self.saved_tree.take() {
                self.filter = saved.filter;
                self.selected = saved.source;
                self.restore = Some(saved.offset);
            } else {
                self.filter = Filter::default();
            }
        } else {
            self.filter = Filter {
                grouped: true,
                tasks: true,
                usage: next == View::Usage,
                order: self.filter.order,
                ..Default::default()
            };
        }
        self.invalidate();
    }

    pub(super) fn tool(&mut self, action: Tool) {
        match action {
            Tool::Apps => unreachable!("handled by the process list"),
            Tool::Freeze => self.frozen = !self.frozen,
            Tool::Agents | Tool::Launcher => {
                let tree = !self.is_tasks();
                let agents = action == Tool::Agents && !(tree && self.filter.agents);
                let grouped = action == Tool::Launcher && !(tree && self.filter.grouped);
                self.filter = Filter {
                    agents,
                    grouped,
                    order: self.filter.order,
                    ..Default::default()
                };
                let previous = self.previous.take().or(self.saved_tree.take());
                if action == Tool::Launcher {
                    self.selected = None;
                } else if let Some(prior) = previous {
                    self.selected = prior.source;
                }
                self.restore = None;
                self.invalidate();
            }
            Tool::Expand | Tool::Collapse => {
                let closed = action == Tool::Collapse;
                if self.filter.grouped {
                    self.groups.set_all(closed);
                }
                for m in &mut self.machines {
                    if self.selected.as_ref().is_none_or(|id| *id == m.id) {
                        m.folds.set_all(closed && !self.filter.grouped);
                        m.dirty = true;
                    }
                }
                self.reset_scroll = true;
            }
        }
    }

    pub(super) fn toolbar(&mut self, ui: &mut Ui, bar: Rect, fleet: bool) {
        let pal = palette(ui.ctx());
        let y = bar.center().y;
        let freeze = rect(bar.right() - 104., y - 15., 104., 30.);
        let menu = rect(freeze.left() - 75., y - 15., 67., 30.);
        let mut end = menu.left();
        if !fleet {
            let tabs = rect(end - 224., y - 15., 216., 30.);
            let next = View::current(Some(self)).tabs(ui, tabs, &VIEWS[1..], false);
            self.switch(next);
            end = tabs.left();
        }
        if let Some(tool) = more(ui, menu, Some(self), None) {
            self.tool(tool);
        }
        let (label, icon, tint) = if self.frozen {
            ("Resume", Glyph::Play, pal.warning)
        } else {
            ("Freeze", Glyph::Pause, pal.accent)
        };
        if swarm::pill(
            ui,
            freeze,
            label,
            icon,
            tint,
            "Hold this view while monitoring continues",
        ) {
            self.tool(Tool::Freeze);
            ui.ctx().request_repaint();
        }
        self.search_bar(
            ui,
            rect(bar.left(), y - 15., end - bar.left() - 10., 30.),
            false,
        );
    }

    pub(super) fn search_bar(&mut self, ui: &mut Ui, search: Rect, inline: bool) {
        let pal = palette(ui.ctx());
        if self.filter.run.is_some() || self.filter.focus.is_some() {
            let back = search.with_max_x((search.left() + 76.).min(search.right()));
            let context = if let Some((pid, _)) = self.filter.focus {
                format!("PID {pid}")
            } else if self.filter.run.as_ref().is_some_and(|runs| runs.len() > 1) {
                "Contributing launchers and their other tasks".to_owned()
            } else {
                "Full run including the launcher and its other tasks".to_owned()
            };
            if swarm::pill(
                ui,
                back,
                "Back",
                Glyph::ArrowLeft,
                pal.accent,
                "Return to the previous view  [Esc]",
            ) {
                self.back();
            }
            if search.right() - back.right() > 55. {
                fit(
                    ui.painter(),
                    search.with_min_x(back.right() + 10.),
                    &context,
                    sans(13.5),
                    pal.muted,
                    false,
                );
            }
        } else {
            let hint = if self.filter.usage {
                "App, agent, task or host"
            } else if self.filter.tasks {
                "Task, agent, activity or machine"
            } else if self.filter.agents {
                "Agent tools"
            } else if self.filter.grouped {
                "Launcher, host, process or activity"
            } else {
                "Process, PID or activity"
            };
            let field = tabs::Search {
                id: search_id(inline),
                hint,
                limit: 128,
                preset: self.filter.agents,
            };
            if field
                .show(ui, search, &mut self.filter.query, &mut self.focus_search)
                .changed()
            {
                self.filter.agents = false;
            }
        }
    }
}

use super::rows::{Action, Display, draw_row, headers, section};
use super::*;

impl Panel {
    pub(super) fn draw(&mut self, ui: &mut Ui, r: Rect, fleet: bool) {
        let pal = palette(ui.ctx());
        let before = self.filter.clone();
        self.toolbar(ui, r.with_max_y(r.top() + 54.), fleet);
        let body = r.with_min_y(r.top() + 55.).with_max_y(r.bottom() - 33.);
        let multiple = self.machines.len() > 1
            || self
                .selected
                .as_ref()
                .is_some_and(|id| !self.machines.iter().any(|m| m.id == *id));
        let main = if multiple && !self.filter.grouped {
            let side = body.with_max_x(body.left() + (r.width() * 0.185).clamp(162., 220.));
            self.sidebar(ui, side, fleet);
            body.with_min_x(side.right() + 16.)
        } else {
            body
        };
        if !self.filter.tasks {
            headers(
                ui,
                main.with_max_y(main.top() + 34.),
                &mut self.filter.order,
                self.filter.grouped,
            );
        }
        if self.filter != before {
            self.invalidate();
        }
        let list = if self.filter.tasks {
            main
        } else {
            main.with_min_y(main.top() + 35.)
        };
        self.list(ui, list, LayoutKind::Sheet { fleet });
        let p = ui.painter();
        let y = r.bottom() - 10.;
        hline(p, r.left(), y - 16., r.width(), pal.edge);
        if self.filter.usage {
            let note = if self.groups.failed() {
                "Agent board unavailable"
            } else if self.frozen {
                "Frozen snapshot"
            } else {
                "Sampled processes only   ·   ~ partial   ·   — unavailable"
            };
            left(p, r.left(), y, note, sans(12.5), pal.muted);
            return;
        }
        if self.filter.tasks {
            let summary = left(
                p,
                r.left(),
                y,
                self.groups.tasks.summary(),
                mono(12.),
                pal.text,
            );
            let missing = self.groups.tasks.unavailable;
            let hosts = self.groups.tasks.lost_hosts;
            let warning;
            let note = if self.groups.failed() {
                "Board unavailable"
            } else if self.frozen {
                "Frozen snapshot"
            } else if hosts > 0 && missing > 0 {
                "Missing host and task readings"
            } else if hosts > 0 {
                let noun = if hosts == 1 { "host" } else { "hosts" };
                warning = format!("{hosts} {noun} without live readings");
                &warning
            } else if missing > 0 {
                let noun = if missing == 1 { "run" } else { "runs" };
                warning = format!("{missing} reported {noun} with missing tasks");
                &warning
            } else {
                "Active hosts only   ·   ~ partial   ·   — unavailable"
            };
            fit(
                p,
                r.with_min_x(summary.right() + 10.)
                    .with_min_y(y - 10.)
                    .with_max_y(y + 10.),
                note,
                sans(12.5),
                if self.groups.failed() || missing + hosts > 0 {
                    pal.warning
                } else {
                    pal.muted
                },
                true,
            );
            return;
        }
        let help = if self.filter.grouped && self.groups.failed() {
            "Agent board unavailable  ·  Showing local branches"
        } else if self.filter.grouped {
            "Linked by label   ·   Inferred from one SSH pair   ·   ~ partial"
        } else if fleet {
            "Branches include reported children.  ~ partial   ·   — unavailable"
        } else {
            "Branches include children.  ~ partial   ·   — unavailable"
        };
        left(p, r.left(), y, help, sans(12.5), pal.muted);
        right(
            p,
            r.right(),
            y,
            if self.frozen {
                "Frozen snapshot  ·  Resume for updates"
            } else {
                "Click a name to focus its branch"
            },
            sans(12.5),
            if self.frozen { pal.warning } else { pal.muted },
        );
    }

    fn sidebar(&mut self, ui: &mut Ui, side: Rect, fleet: bool) {
        let pal = palette(ui.ctx());
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt("tree-hosts")
                .max_rect(side)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(side);
        child.spacing_mut().item_spacing.y = 4.;
        let mut change = None;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(&mut child, |ui| {
                let total = self.machines.len();
                let all = if fleet { "All workers" } else { "All machines" };
                let (area, _) =
                    ui.allocate_exact_size(vec2(side.width() - 6., 48.), Sense::hover());
                let p = ui.painter();
                let on = self.selected.is_none();
                let res = click(ui, area, "all-machines");
                field(
                    p,
                    area,
                    if on || res.hovered() {
                        pal.secondary
                    } else {
                        pal.edge
                    },
                    if on {
                        blend(pal.panel, pal.secondary, 0.14)
                    } else {
                        pal.inset
                    },
                );
                Glyph::Swarm.paint(
                    p,
                    pos2(area.left() + 19., area.center().y),
                    18.,
                    pal.secondary,
                );
                left(
                    p,
                    area.left() + 36.,
                    area.center().y,
                    all,
                    sans(13.5),
                    pal.bright,
                );
                right(
                    p,
                    area.right() - 10.,
                    area.center().y,
                    total,
                    mono(13.),
                    pal.secondary,
                );
                if res.clicked() {
                    change = Some(None);
                }
                for m in &self.machines {
                    let (area, _) =
                        ui.allocate_exact_size(vec2(side.width() - 6., 52.), Sense::hover());
                    let p = ui.painter();
                    let on = self.selected.as_ref() == Some(&m.id);
                    let res = click(ui, area, ("machine", &m.id));
                    if on || res.hovered() || res.has_focus() {
                        field(
                            p,
                            area,
                            if on { pal.secondary } else { pal.edge },
                            if on {
                                blend(pal.panel, pal.secondary, 0.12)
                            } else {
                                pal.raised
                            },
                        );
                    }
                    let top = rect(area.left() + 25., area.top() + 6., area.width() - 33., 20.);
                    fill(
                        p,
                        rect(area.left() + 10., top.center().y - 3., 6., 6.),
                        m.state.1.color(&pal),
                    );
                    fit(
                        p,
                        top,
                        &m.title,
                        sans(14.),
                        if on { pal.secondary } else { pal.text },
                        false,
                    );
                    let info = if self.frozen {
                        "Frozen".to_owned()
                    } else if m.forest.is_some() {
                        format!("{}  ·  {}", m.state.0, m.count())
                    } else {
                        m.state.0.clone()
                    };
                    fit(
                        p,
                        top.translate(vec2(0., 19.)),
                        &info,
                        sans(12.),
                        pal.muted,
                        false,
                    );
                    let hint = match &m.id {
                        Source::Worker(id) if id != &m.title => format!("{}  ·  {id}", m.title),
                        _ => m.title.clone(),
                    };
                    if res.on_hover_text(hint).clicked() {
                        change = Some(Some(m.id.clone()));
                    }
                }
            });
        if let Some(key) = change {
            self.back();
            self.selected = key;
            self.restore = None;
            self.invalidate();
        }
        vline(
            ui.painter(),
            side.right() + 4.,
            side.top(),
            side.height(),
            pal.edge,
        );
    }

    pub(super) fn list(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        mode: LayoutKind<'_>,
    ) -> Option<(Source, Key)> {
        let pal = palette(ui.ctx());
        let card = matches!(mode, LayoutKind::Card(_));
        let local = matches!(mode, LayoutKind::Local);
        let fleet = matches!(mode, LayoutKind::Sheet { fleet: true });
        let offset = usize::from(!local);
        let mut sections = Vec::new();
        let filtering = self.filter.top
            || self.filter.focus.is_some()
            || self.filter.agents
            || !self.filter.query.trim().is_empty();
        let mut count = 0;
        let weight = |i| match mode {
            LayoutKind::Card(totals) => totals.share(i, 1.),
            _ => None,
        };
        let include = |m: &Machine, i| {
            self.selected.as_ref().is_none_or(|id| id == &m.id) && (!card || weight(i).is_some())
        };
        if self.filter.grouped {
            let board = match mode {
                LayoutKind::Card(totals) => Some(totals),
                _ => None,
            };
            self.groups.refresh(
                ui.ctx(),
                &mut self.machines,
                &self.filter,
                self.selected.as_ref(),
                self.frozen,
                board,
            );
            if self.filter.usage {
                let reset = std::mem::take(&mut self.reset_scroll);
                self.groups.usage.show(ui, r, card, &self.machines, reset);
                return None;
            }
            if self.filter.tasks {
                let before = self.filter.order;
                let reset = std::mem::take(&mut self.reset_scroll)
                    .then(|| self.restore.take().unwrap_or_default());
                let (run, offset) = self.groups.tasks.show(
                    ui,
                    r,
                    card,
                    &self.machines,
                    &mut self.filter.order,
                    reset,
                );
                self.offset = offset;
                if let Some(id) = run {
                    self.inspect_run(id);
                }
                if self.filter.order != before {
                    self.invalidate();
                }
                return None;
            }
            for (i, group) in self.groups.items.iter().enumerate() {
                sections.push((i, count));
                count += 1;
                if !self.groups.closed(i) {
                    count += group.visible.len();
                }
            }
        } else {
            for (i, m) in self.machines.iter_mut().enumerate() {
                if !include(m, i) {
                    continue;
                }
                m.refresh(&self.filter);
                if m.visible.is_empty()
                    && (filtering || (self.selected.is_none() && m.forest.is_none()))
                {
                    continue;
                }
                sections.push((i, count));
                count += offset + m.visible.len();
            }
        }
        if count == 0 {
            let label = if fleet
                && self
                    .machines
                    .iter()
                    .any(|m| Some(&m.id) == self.selected.as_ref() && m.forest.is_none())
            {
                "No process tree was reported for this worker."
            } else if self.filter.run.is_some() {
                "This run is no longer in the current readings."
            } else if self.filter.focus.is_some() {
                "Focused process no longer present"
            } else if self.filter.grouped {
                if self.groups.failed() {
                    "Agent board unavailable"
                } else if card {
                    "No launcher groups in this sample"
                } else {
                    "No matching agent, SSH or reported branches in this sample."
                }
            } else if card {
                if self.filter.agents {
                    "No agent tools in this sample"
                } else {
                    "Waiting for process trees…"
                }
            } else if self
                .selected
                .as_ref()
                .is_some_and(|id| !self.machines.iter().any(|m| m.id == *id))
            {
                "This machine is no longer in the latest sample."
            } else if filtering {
                "No matching processes in the current samples."
            } else if fleet {
                "No processes reported. Include processes on a worker in the next snapshot."
            } else {
                "Waiting for process samples…"
            };
            center(
                ui.painter(),
                r.center().x,
                r.center().y,
                label,
                sans(14.),
                pal.muted,
            );
            return None;
        }
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt("tree-rows")
                .max_rect(r)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(r);
        child.spacing_mut().item_spacing.y = 0.;
        child.spacing_mut().scroll.dormant_handle_opacity = 0.72;
        let mut scroll = ScrollArea::vertical().auto_shrink([false, false]);
        if std::mem::take(&mut self.reset_scroll) {
            scroll = scroll.vertical_scroll_offset(self.restore.take().unwrap_or_default());
        }
        let mut action = None;
        let mut toggle_group = None;
        let height = if card {
            25.
        } else if local {
            // Fit whole rows at the top of the list, like the process table.
            r.height() / (r.height() / 30.).round().max(1.)
        } else {
            35.
        };
        let output = scroll.show_rows(&mut child, height, count, |ui, range| {
            let top = ui.cursor().top();
            let area = |i: usize| {
                rect(
                    r.left(),
                    top + (i - range.start) as f32 * height,
                    r.width() - 8.,
                    height,
                )
            };
            for (i, start) in sections {
                if self.filter.grouped {
                    let group = &self.groups.items[i];
                    let closed = self.groups.closed(i);
                    if range.contains(&start) && group.header(ui, area(start), closed, card) {
                        toggle_group = Some(i);
                    }
                    if closed {
                        continue;
                    }
                    for n in (start + 1).max(range.start)
                        ..(start + 1 + group.visible.len()).min(range.end)
                    {
                        let row = &group.visible[n - start - 1];
                        let machine = group.run.machine[row.index];
                        let display = Display {
                            weight: card.then_some(1.),
                            global: true,
                            hop: group.run.hop[row.index],
                            paths: false,
                        };
                        if let Some(a) = draw_row(
                            ui,
                            area(n),
                            &self.machines[machine],
                            &group.run.forest,
                            row,
                            display,
                        ) {
                            action = Some((machine, a));
                        }
                    }
                    continue;
                }
                let machine = &self.machines[i];
                let forest = machine.forest.as_deref();
                let visible = &machine.visible;
                if !local && range.contains(&start) {
                    if card {
                        let bar = area(start);
                        fill(ui.painter(), bar, pal.raised);
                        fit(
                            ui.painter(),
                            bar.shrink2(vec2(8., 1.)),
                            &machine.title,
                            sans(12.5),
                            pal.secondary,
                            false,
                        );
                    } else {
                        section(
                            ui,
                            area(start),
                            machine,
                            self.frozen,
                            &self.filter,
                            forest,
                            visible.len(),
                        );
                    }
                }
                let Some(forest) = forest else {
                    continue;
                };
                for n in (start + offset).max(range.start)
                    ..(start + offset + visible.len()).min(range.end)
                {
                    let row = &visible[n - start - offset];
                    if let Some(a) = draw_row(
                        ui,
                        area(n),
                        machine,
                        forest,
                        row,
                        Display {
                            weight: weight(i),
                            paths: self.filter.top,
                            ..Default::default()
                        },
                    ) {
                        action = Some((i, a));
                    }
                }
            }
        });
        self.offset = output.state.clamped_offset().y;
        if let Some(index) = toggle_group {
            self.groups.toggle(index);
            ui.ctx().request_repaint();
        }
        if let Some((i, a)) = action {
            let m = &mut self.machines[i];
            match a {
                Action::Fold(key) => {
                    m.folds.toggle(key);
                    m.dirty = true;
                }
                Action::Focus(key) => {
                    let source = m.id.clone();
                    if card {
                        return Some((source, key));
                    }
                    self.focus_branch(source, key);
                }
            }
            ui.ctx().request_repaint();
        }
        None
    }
}

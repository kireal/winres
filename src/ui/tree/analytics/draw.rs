//! Render the same ordered task list in the dashboard card and the full sheet.
use super::*;
use crate::ui::activity;

enum Action {
    None,
    Toggle,
    Tree(groups::Runs),
}

fn headings(ui: &Ui, area: Rect, card: bool, order: &mut Order) -> Rect {
    let pal = palette(ui.ctx());
    let p = ui.painter().clone();
    let h = if card { 25. } else { 34. };
    let header = area.with_max_y(area.top() + h);
    if !card {
        fill(&p, header, pal.inset);
    }
    let cols = columns(header.with_max_x(header.right() - 8.), card);
    for (name, i, sort) in [
        ("Task", 0, Some(Order::Name)),
        ("Agent", 1, None),
        ("Runs on", 2, None),
        ("CPU cores", 3, Some(Order::Cpu)),
        ("RAM", 4, Some(Order::Memory)),
    ] {
        if card && (i == 1 || i == 2) {
            continue;
        }
        let mut cell = cols[i];
        let mut ink = pal.muted;
        if let Some(sort) = sort {
            let res = click(ui, cell, ("task-sort", i));
            let help = match sort {
                Order::Cpu => "Sum of CPU cores in use across contributing machines",
                Order::Memory => {
                    "Summed process memory across active hosts. Shared pages can count more than once."
                }
                Order::Name => "Sort by task name",
            };
            if res.hovered() {
                ink = pal.bright;
            }
            if res.on_hover_text(help).clicked() {
                *order = sort;
            }
            if *order == sort {
                ink = pal.accent;
                let x = if i == 0 {
                    cell.left() + 40.
                } else {
                    cell.right()
                        - p.layout_no_wrap(name.into(), sans(if card { 11.5 } else { 13. }), ink)
                            .size()
                            .x
                        - 8.
                };
                let glyph = if i == 0 { Glyph::Up } else { Glyph::Down };
                glyph.paint(&p, pos2(x, cell.center().y), 10., ink);
                if i == 0 {
                    cell.set_right(cell.right() - 13.);
                }
            }
        }
        fit(
            &p,
            cell,
            name,
            sans(if card { 11.5 } else { 13. }),
            ink,
            i > 2,
        );
    }

    header
}

impl TaskRow {
    fn draw_host(
        &self,
        p: &Painter,
        r: Rect,
        cells: &[Rect; 6],
        machine: usize,
        machines: &[Machine],
    ) -> Cost {
        let pal = palette(p.ctx());
        let y = r.center().y;
        let cost = self.cost.hosts[&machine];
        let x = cells[0].left() + 10.;
        vline(p, x, r.top(), r.height(), pal.edge);
        hline(p, x, y, 11., pal.edge);
        Glyph::Computer.paint(p, pos2(x + 24., y), 16., pal.secondary);
        fit(
            p,
            r.with_min_x(x + 40.).with_max_x(cells[2].left() - 12.),
            &machines[machine].title,
            sans(13.5),
            pal.text,
            false,
        );
        if cost.cpu_count > 0 && self.cost.totals.cpu > 0. {
            let pct = 100. * cost.cpu / self.cost.totals.cpu;
            let text = format!("{} of measured CPU", fmt::percent(Some(pct)));
            fit(
                p,
                cells[2].translate(vec2(0., -6.)),
                &text,
                sans(12.),
                pal.muted,
                false,
            );
            segmented(
                p,
                rect(cells[2].left(), y + 7., cells[2].width().min(155.), 4.),
                pct,
                pal.accent,
                5.,
            );
        }

        cost
    }

    fn draw_task(
        &self,
        ui: &mut Ui,
        r: Rect,
        cells: &[Rect; 6],
        machines: &[Machine],
        card: bool,
        open: bool,
    ) -> Action {
        let pal = palette(ui.ctx());
        let p = ui.painter().clone();
        let y = r.center().y;
        let res = click(ui, r, ("assignment", &self.id));
        if open || res.hovered() {
            fill(
                &p,
                r,
                blend(
                    pal.panel,
                    pal.network,
                    if res.hovered() { 0.13 } else { 0.08 },
                ),
            );
        }
        let x = cells[0].left();
        let icon = if open { Glyph::Down } else { Glyph::ArrowRight };
        icon.paint(
            &p,
            pos2(x + 6., if card { y - 8. } else { y }),
            11.,
            pal.network,
        );
        let mut name = cells[0].with_min_x(x + 20.);
        let grouped = format!("{} commands", self.commands.len());
        let (evidence, tint) = if self.commands.len() > 1 {
            (grouped.as_str(), pal.warning)
        } else if self.cost.label.is_some() {
            ("Reported", pal.network)
        } else if self.cost.shared {
            ("Shared", pal.muted)
        } else if self.cost.background {
            ("Unassigned", pal.muted)
        } else if self.cost.activity() == Work::Unknown {
            ("Unknown purpose", pal.muted)
        } else {
            ("Inferred", pal.warning)
        };
        if card {
            name = name.translate(vec2(0., -9.));
            let info = format!("{}  ·  {}", self.agent, self.location);
            let mut second = r.with_min_x(x + 20.).translate(vec2(0., 10.));
            if second.width() > 285. {
                let badge = right(&p, second.right() - 4., y + 10., evidence, sans(11.5), tint);
                second.set_right(badge.left() - 8.);
            }
            fit(&p, second, &info, sans(12.), pal.secondary, false);
        } else {
            if self.cost.label.is_some() && name.width() > 230. {
                name.set_right(activity::tag(&p, name.right(), y, self.cost.activity()));
            }
            fit(
                &p,
                name.translate(vec2(0., 10.)),
                evidence,
                sans(11.5),
                tint,
                false,
            );
            name = name.translate(vec2(0., -8.));
            let dy = if self.session.is_empty() { 0. } else { -8. };
            fit(
                &p,
                cells[1].translate(vec2(0., dy)),
                &self.agent,
                sans(14.),
                pal.secondary,
                false,
            );
            if !self.session.is_empty() {
                fit(
                    &p,
                    cells[1].translate(vec2(0., 10.)),
                    &self.session,
                    mono(11.),
                    pal.muted,
                    false,
                );
            }
            fit(&p, cells[2], &self.location, sans(13.5), pal.text, false);
            if open
                && let Some(run) = &self.run
                && swarm::pill(
                    ui,
                    cells[5].shrink2(vec2(0., 11.)),
                    "Run tree",
                    Glyph::Tree,
                    pal.network,
                    "Open the contributing launchers’ process trees",
                )
            {
                return Action::Tree(run.clone());
            }
        }
        fit(
            &p,
            name,
            &self.title,
            sans(if card { 13.5 } else { 14.5 }),
            pal.bright,
            false,
        );
        let res = res.on_hover_ui(|ui| {
            let evidence = if self.commands.len() > 1 {
                "Similar commands grouped by agent and activity. They can be independent."
            } else if self.cost.label.is_some() {
                "Reported task"
            } else if self.cost.background {
                "Unassigned agent and helper costs"
            } else if self.cost.shared {
                "Common to several branches"
            } else {
                "Estimated from this process family"
            };
            let mut names = self
                .cost
                .hosts
                .keys()
                .map(|&j| machines[j].title.as_str())
                .collect::<Vec<_>>();
            names.sort();
            let detail = format!(
                "{}  ·  {}\n{evidence}\n{}\nClick for usage by machine",
                self.agent,
                self.title,
                names.join(", ")
            );

            ui.label(detail);
            if self.partial {
                ui.label("Some machines or processes have missing readings.");
            }
        });
        if res.clicked() {
            Action::Toggle
        } else {
            Action::None
        }
    }
}

impl View {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        card: bool,
        machines: &[Machine],
        order: &mut Order,
        reset: Option<f32>,
    ) -> (Option<groups::Runs>, f32) {
        let pal = palette(ui.ctx());
        let p = ui.painter().clone();
        let compact = area.height() < 216.;
        let mut area = area;
        if !card
            && let Some(row) = self
                .rows
                .iter()
                .find(|row| Some(&row.id) == self.open.as_ref())
        {
            let mut label = format!("{}  ·  {}", row.agent, row.title);
            let key = row.chart_key();
            let (key, cost, partial) = if let Some(id) = &self.chart_host {
                let host = machines.iter().position(|m| &m.id == id);
                if let Some(i) = host
                    && let Some(&t) = row.cost.hosts.get(&i)
                {
                    let m = &machines[i];
                    label.push_str(&format!("  ·  {}", m.title));
                    (
                        key.with(id),
                        t,
                        m.forest.as_ref().is_some_and(|f| f.partial),
                    )
                } else {
                    label.push_str("  ·  No reading for this machine");
                    (key.with(id), Cost::default(), true)
                }
            } else {
                (key, row.cost.totals, row.partial)
            };
            area = self.history.show(ui, area, key, &label, cost, partial);
        }
        let header = headings(ui, area, card, order);
        let mut body = area.with_min_y(header.bottom());
        if self.rows.is_empty() {
            center(
                &p,
                body.center().x,
                body.center().y,
                if self.unavailable + self.lost_hosts > 0 {
                    "No live readings for these tasks"
                } else {
                    "No matching active tasks"
                },
                sans(14.),
                pal.muted,
            );
            return (None, 0.);
        }
        if card && body.height() >= 155. {
            let footer = body.with_min_y(body.bottom() - 26.);
            body.set_bottom(footer.top());
            hline(&p, footer.left(), footer.top(), footer.width(), pal.edge);
            let cells = columns(footer.with_max_x(footer.right() - 8.), true);
            let count = self.count();
            let mut text = if count == 1 {
                "1 task".to_owned()
            } else {
                format!("{count} tasks")
            };
            let missing = self.unavailable + self.lost_hosts;
            if missing > 0 {
                text.push_str("  ·  Partial");
            }
            fit(
                &p,
                cells[0],
                &text,
                sans(12.),
                if missing > 0 { pal.warning } else { pal.muted },
                false,
            );
            for (i, cpu, color) in [(3, true, pal.accent), (4, false, pal.memory)] {
                fit(
                    &p,
                    cells[i],
                    &measure(self.total, self.partial, cpu),
                    mono(12.),
                    color,
                    true,
                );
            }
        }
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt("task-costs")
                .max_rect(body)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(body);
        child.spacing_mut().item_spacing.y = 0.;
        child.spacing_mut().scroll.dormant_handle_opacity = 0.72;
        let mut scroll = ScrollArea::vertical().auto_shrink([false, false]);
        if let Some(y) = reset {
            scroll = scroll.vertical_scroll_offset(y);
        }
        let reveal = std::mem::take(&mut self.reveal);
        let mut lines = Vec::with_capacity(self.rows.len());
        for (i, row) in self.rows.iter().enumerate() {
            lines.push((i, None));
            if !card && self.open.as_ref() == Some(&row.id) {
                if reveal {
                    scroll = scroll.vertical_scroll_offset(i as f32 * 50.);
                }
                let mut machines = row.cost.hosts.iter().collect::<Vec<_>>();
                machines.sort_by(|a, b| b.1.cpu.total_cmp(&a.1.cpu));
                lines.extend(machines.into_iter().map(|(&m, _)| (i, Some(m))));
            }
        }
        let height = if card { 48. } else { 50. };
        let mut drill = None;
        let output = scroll.show_rows(&mut child, height, lines.len(), |ui, range| {
            let top = ui.cursor().top();
            for n in range.clone() {
                let r = rect(
                    body.left(),
                    top + (n - range.start) as f32 * height,
                    body.width() - 8.,
                    height,
                );
                let (i, host) = lines[n];
                let item = &self.rows[i];
                let open = !card && self.open.as_ref() == Some(&item.id);
                let cells = columns(r, card);
                let y = r.center().y;
                let p = ui.painter().clone();
                let t = if let Some(machine) = host {
                    let source = &machines[machine].id;
                    let active = self.chart_host.as_ref() == Some(source);
                    let res = click(ui, r, ("task-host", &item.id, source));
                    let tint = if active || res.hovered() {
                        blend(pal.panel, pal.network, 0.13)
                    } else {
                        blend(pal.panel, pal.secondary, 0.04)
                    };
                    fill(&p, r, tint);
                    if active {
                        fill(
                            &p,
                            rect(r.left(), r.top() + 2., 3., r.height() - 4.),
                            pal.network,
                        );
                    }
                    if res
                        .on_hover_text(
                            "Click to graph this machine. Click again for the whole task.",
                        )
                        .clicked()
                    {
                        self.chart_host = (!active).then(|| source.clone());
                        ui.ctx().request_repaint();
                    }
                    item.draw_host(&p, r, &cells, machine, machines)
                } else {
                    match item.draw_task(ui, r, &cells, machines, card, open) {
                        Action::Tree(run) => drill = Some(run),
                        Action::Toggle => {
                            self.open = (!open).then(|| item.id.clone());
                            self.chart_host = None;
                            self.reveal = !open && !card;
                            self.inspect = card || (!open && compact);
                            ui.ctx().request_repaint();
                        }
                        Action::None => {}
                    }
                    item.cost.totals
                };
                let dy = if card {
                    -9.
                } else if host.is_none() {
                    -4.
                } else {
                    0.
                };
                for (i, cpu, color) in [(3, true, pal.accent), (4, false, pal.memory)] {
                    let partial = host.map_or(item.partial, |i| {
                        machines[i].forest.as_ref().is_some_and(|f| f.partial)
                    });
                    let text = measure(t, partial, cpu);
                    let font = mono(if card { 12. } else { 13. });
                    fit(
                        &p,
                        cells[i].translate(vec2(0., dy)),
                        &text,
                        font,
                        if host.is_none() { color } else { pal.text },
                        true,
                    );
                }
                if !card && host.is_none() {
                    for (i, v, total, color) in [
                        (3, t.cpu, self.total.cpu, pal.accent),
                        (4, t.memory as f32, self.total.memory as f32, pal.memory),
                    ] {
                        if total > 0. {
                            let w = cells[i].width().min(80.);
                            segmented(
                                &p,
                                rect(cells[i].right() - w, y + 9., w, 3.),
                                100. * v / total,
                                color,
                                5.,
                            );
                        }
                    }
                }
                hline(&p, r.left(), r.bottom() - 1., r.width(), pal.line);
            }
        });
        (drill, output.state.clamped_offset().y)
    }
}

fn columns(r: Rect, card: bool) -> [Rect; 6] {
    let cell = |left, right| r.with_min_x(left).with_max_x(right);
    let margin = if card { 3. } else { 12. };
    let right = r.right() - margin;
    let button = if card {
        Rect::NOTHING
    } else {
        cell(right - 63., right)
    };
    let ram_end = if card { right } else { right - 80. };
    let ram = cell(ram_end - if card { 81. } else { 101. }, ram_end);
    let cpu = cell(ram.left() - if card { 81. } else { 111. }, ram.left() - 8.);
    let left = r.left() + margin;
    let width = cpu.left() - left - 9.;
    let title = cell(left, left + if card { width } else { width * 0.42 - 9. });
    let agent = cell(left + width * 0.42, left + width * 0.64 - 9.);
    let host = cell(left + width * 0.64, left + width);
    [title, agent, host, cpu, ram, button]
}

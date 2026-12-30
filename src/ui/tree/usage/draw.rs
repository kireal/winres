use super::analytics::measure;
use super::*;

struct Line<'a> {
    label: &'a str,
    location: &'a str,
    cost: Cost,
    partial: bool,
    owner: Option<&'a Owner>,
    host: Option<usize>,
}

fn columns(r: Rect, card: bool, multiple: bool) -> [Rect; 4] {
    let w = r.width();
    let pad = if card { 3. } else { 12. };
    let end = r.right() - pad;
    let value = if card {
        81.
    } else {
        (w * 0.23).clamp(130., 340.)
    };
    let cell = |l, h| r.with_min_x(l).with_max_x(h);
    let cpu = end - 2. * value;
    let host = if multiple && card && w >= 370. {
        cpu - 82.
    } else if multiple && !card {
        cpu - (w * 0.17).min(210.)
    } else {
        cpu
    };
    [
        cell(r.left() + pad, host - 7.),
        cell(host, cpu - 8.),
        cell(cpu, end - value - 8.),
        cell(end - value, end),
    ]
}

fn numbers(
    p: &Painter,
    cols: &[Rect; 4],
    cost: Cost,
    partial: bool,
    total: Option<Cost>,
    card: bool,
) {
    let pal = palette(p.ctx());
    for (i, cpu, color) in [(2, true, pal.accent), (3, false, pal.memory)] {
        let area = cols[i];
        let value = measure(cost, partial, cpu);
        fit(
            p,
            if card && total.is_some() {
                area.translate(vec2(0., -3.))
            } else {
                area
            },
            &value,
            mono(if card { 12. } else { 13. }),
            color,
            true,
        );
        if let Some(total) = total {
            let width = area.width() - if cpu { 71. } else { 97. };
            if card || width > 30. {
                let y = area.center().y;
                let track = if card {
                    rect(area.right() - 62., y + 8., 62., 3.)
                } else {
                    rect(area.left() + 5., y - 3., width - 10., 6.)
                };
                p.rect_filled(track, 2., pal.edge);
                let fraction = share(cpu, cost, total);
                if fraction > 0. {
                    p.rect_filled(
                        track.with_max_x(track.left() + (track.width() * fraction).max(1.)),
                        2.,
                        color,
                    );
                }
            }
        }
    }
}

impl View {
    pub fn show(&mut self, ui: &mut Ui, area: Rect, card: bool, machines: &[Machine], reset: bool) {
        let pal = palette(ui.ctx());
        let p = ui.painter().clone();
        let multiple = machines.len() > 1;
        let mut selected = self
            .open
            .as_ref()
            .and_then(|id| self.rows.iter().position(|r| &r.id == id));
        if selected.is_none() {
            self.open = None;
            self.activity = None;
            self.details_expanded = false;
        }
        let compact = area.height() < 216.;
        let mut area = area;
        if !card && let Some(i) = selected {
            let row = &self.rows[i];
            let chosen = row.costs.details.iter().find(|((h, a), _)| {
                self.activity
                    .as_ref()
                    .is_some_and(|(id, name)| *id == machines[*h].id && name == a)
            });
            let (key, label, t, partial) = if let Some(((h, a), &t)) = chosen {
                let m = &machines[*h];
                (
                    row.detail_key(&m.id, a),
                    format!("{}  ·  {a}  ·  {}", row.title, m.title),
                    t,
                    m.forest.as_ref().is_some_and(|f| f.partial),
                )
            } else if let Some((id, a)) = &self.activity {
                let host = machines
                    .iter()
                    .find(|m| &m.id == id)
                    .map_or("Missing machine", |m| &m.title);
                (
                    row.detail_key(id, a),
                    format!("{}  ·  {a}  ·  {host}  ·  No reading", row.title),
                    Cost::default(),
                    true,
                )
            } else {
                (
                    row.key(),
                    format!("{}  ·  {}", row.title, row.location),
                    row.costs.total,
                    row.costs.partial,
                )
            };
            area = self.history.show(ui, area, key, &label, t, partial);
        }
        let inner = area.with_max_x(area.right() - 8.);
        let header = inner.with_max_y(area.top() + if card { 25. } else { 34. });
        let cols = columns(header, card, multiple);
        let detail = selected.is_some();
        let back = detail || self.all;
        if !card {
            fill(&p, header, pal.inset);
        }
        // Keep the sort buttons usable in a breakdown. Back gets its own
        // target in the spare part of the name column.
        let mut first = cols[0].with_max_x((cols[0].left() + 95.).min(cols[0].right()));
        if back {
            let button = cols[0]
                .with_min_x(cols[0].right() - 58.)
                .shrink2(vec2(0., 2.));
            first.set_right(first.right().min(button.left() - 6.));
            if button.left() - first.right() > 95. {
                let caption = header
                    .with_min_x(first.right() + 8.)
                    .with_max_x(button.left() - 8.);
                let name = selected.map_or("All groups", |i| self.rows[i].title.as_str());
                fit(&p, caption, name, sans(13.), pal.bright, false);
            }
            if swarm::pill(
                ui,
                button,
                "Back",
                Glyph::ArrowLeft,
                pal.accent,
                "Return to usage  [Esc]",
            ) {
                self.back();
                ui.ctx().request_repaint();
            }
        }
        if cols[1].width() > 0. {
            fit(
                &p,
                cols[1],
                "Runs on",
                sans(if card { 11.5 } else { 13. }),
                pal.muted,
                false,
            );
        }
        for (i, order, title, hint) in [
            (
                0,
                Sort::Combined,
                "Top usage",
                "Rank by the larger share of measured CPU or RAM. Ranking changes gradually. Readings are live.",
            ),
            (
                2,
                Sort::Cpu,
                "CPU cores",
                "Sort by current CPU cores in use",
            ),
            (
                3,
                Sort::Ram,
                "RAM",
                "Sort by summed process memory. Shared pages can count more than once.",
            ),
        ] {
            let mut cell = if i == 0 { first } else { cols[i] };
            let res = click(ui, cell, ("usage-order", i));
            let active = self.sort == order;
            let color = if active {
                pal.accent
            } else if res.hovered() {
                pal.bright
            } else {
                pal.muted
            };
            if active {
                let x = if i == 0 {
                    cell.left() + if card { 67. } else { 76. }
                } else {
                    cell.right()
                        - p.layout_no_wrap(title.into(), sans(if card { 11.5 } else { 13. }), color)
                            .size()
                            .x
                        - 8.
                };
                Glyph::Down.paint(&p, pos2(x, cell.center().y), 10., color);
                if i == 0 {
                    cell.set_right(cell.right() - 13.);
                }
            }
            fit(
                &p,
                cell,
                title,
                sans(if card { 11.5 } else { 13. }),
                color,
                i > 0,
            );
            if res.on_hover_text(hint).clicked() {
                self.sort = order;
                self.sort_rows();
                selected = self
                    .open
                    .as_ref()
                    .and_then(|id| self.rows.iter().position(|r| &r.id == id));
                self.reset = true;
                ui.ctx().request_repaint();
            }
        }
        let mut body = area.with_min_y(header.bottom());
        if self.rows.is_empty() {
            center(
                &p,
                body.center().x,
                body.center().y,
                if self.query.is_empty() {
                    "Waiting for live readings…"
                } else {
                    "No matching groups"
                },
                sans(14.),
                pal.muted,
            );
            return;
        }
        let selected = selected.map(|i| &self.rows[i]);
        let total = selected.map_or(self.total, |r| r.costs.total);
        let partial = selected.map_or(self.partial, |r| r.costs.partial);
        if body.height() >= 184. {
            let footer = inner.with_min_y(body.bottom() - if card { 24. } else { 29. });
            body.set_bottom(footer.top());
            hline(&p, footer.left(), footer.top(), footer.width(), pal.edge);
            let cells = columns(footer, card, multiple);
            let participants = machines
                .iter()
                .filter(|m| m.contributes && m.forest.as_ref().is_some_and(|f| !f.nodes.is_empty()))
                .count();
            let measured;
            let incomplete = self.expected_hosts.is_some_and(|n| participants < n);
            let partial = partial || !detail && incomplete;
            let label = if detail {
                "Group total"
            } else if !self.query.is_empty() {
                "Matching groups"
            } else if let Some(n) = self.expected_hosts.filter(|_| incomplete) {
                measured = format!("{participants}/{n} live hosts");
                &measured
            } else if multiple {
                let noun = if participants == 1 { "host" } else { "hosts" };
                measured = format!("{participants} live {noun}");
                &measured
            } else {
                "Measured total"
            };
            if detail
                && self.activity.is_some()
                && click(ui, footer, "show-group-total")
                    .on_hover_text("Show history for the whole group")
                    .clicked()
            {
                self.activity = None;
                ui.ctx().request_repaint();
            }
            fit(
                &p,
                cells[0],
                label,
                sans(if card { 11.5 } else { 13. }),
                if partial { pal.warning } else { pal.muted },
                false,
            );
            numbers(&p, &cells, total, partial, None, card);
        }
        let mut lines = Vec::new();
        let tail;
        let min_height = if detail { 20. } else { 24. };
        let limit = LIMIT.min(
            ((body.height() / min_height) as usize)
                .saturating_sub(1)
                .max(2),
        );
        if let Some(row) = selected {
            for ((host, label), cost) in &row.costs.details {
                lines.push(Line {
                    label,
                    location: &machines[*host].title,
                    cost: *cost,
                    partial: machines[*host].forest.as_ref().is_some_and(|f| f.partial),
                    owner: None,
                    host: Some(*host),
                });
            }
            lines.sort_by(|a, b| match self.sort {
                Sort::Ram => b.cost.memory.cmp(&a.cost.memory),
                Sort::Cpu => b.cost.cpu.total_cmp(&a.cost.cpu),
                Sort::Combined => {
                    let score = |t| share(true, t, total).max(share(false, t, total));
                    score(b.cost).total_cmp(&score(a.cost))
                }
            });
            if !self.details_expanded
                && lines.len() > limit + 1
                && !lines[limit..].iter().any(|l| {
                    self.activity
                        .as_ref()
                        .is_some_and(|(id, a)| *id == machines[l.host.unwrap()].id && a == l.label)
                })
            {
                let mut rest = Cost::default();
                let mut incomplete = false;
                tail = format!("Other ({})", lines.len() - limit);
                for line in lines.drain(limit..) {
                    rest.add(line.cost);
                    incomplete |= line.partial;
                }
                lines.push(Line {
                    label: &tail,
                    location: "",
                    cost: rest,
                    partial: incomplete,
                    owner: None,
                    host: None,
                });
            }
        } else {
            let limit = if self.all || self.rows.len() == limit + 1 {
                self.rows.len()
            } else {
                limit
            };
            for row in self.rows.iter().take(limit) {
                lines.push(Line {
                    label: &row.title,
                    location: &row.location,
                    cost: row.costs.total,
                    partial: row.costs.partial,
                    owner: Some(&row.id),
                    host: None,
                });
            }
            if self.rows.len() > limit {
                tail = format!("Other ({})", self.rows.len() - limit);
                lines.push(Line {
                    label: &tail,
                    location: "",
                    cost: self.rest(limit),
                    partial: self.rows[limit..].iter().any(|r| r.costs.partial),
                    owner: None,
                    host: None,
                });
            }
        }
        let height = (body.height() / 6.).floor().clamp(min_height, 44.);
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt("usage")
                .max_rect(body)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(body);
        child.spacing_mut().item_spacing.y = 0.;
        let mut scroll = ScrollArea::vertical().auto_shrink([false, false]);
        if std::mem::take(&mut self.reset) || reset {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show_rows(&mut child, height, lines.len(), |ui, range| {
            let p = ui.painter().clone();
            let top = ui.cursor().top();
            for i in range.clone() {
                let line = &lines[i];
                let r = rect(
                    inner.left(),
                    top + (i - range.start) as f32 * height,
                    inner.width(),
                    height,
                );
                let cells = columns(r, card, multiple);
                let y = r.center().y;
                let mut name = cells[0];
                let stacked =
                    multiple && card && cells[1].width() <= 0. && !line.location.is_empty();
                let tail = line.owner.is_none() && line.location.is_empty();
                let res = if let Some(host) = line.host {
                    let source = &machines[host].id;
                    let active = self
                        .activity
                        .as_ref()
                        .is_some_and(|(id, a)| id == source && a == line.label);
                    let res = click(ui, r, ("breakdown", source, line.label));
                    if active || res.hovered() {
                        fill(
                            &p,
                            r,
                            blend(pal.panel, pal.network, if active { 0.14 } else { 0.08 }),
                        );
                    }
                    if active {
                        fill(
                            &p,
                            rect(r.left(), r.top() + 2., 3., r.height() - 4.),
                            pal.network,
                        );
                    }
                    Glyph::Time.paint(
                        &p,
                        pos2(name.left() + 7., y),
                        14.,
                        if active { pal.network } else { pal.muted },
                    );
                    name.set_left(name.left() + 21.);
                    if res.clicked() {
                        self.activity = (!active).then(|| (source.clone(), line.label.to_owned()));
                        ui.ctx().request_repaint();
                    }
                    res
                } else {
                    let res = click(ui, r, ("usage", line.owner));
                    if res.hovered() {
                        fill(&p, r, blend(pal.panel, pal.network, 0.095));
                    }
                    Glyph::ArrowRight.paint(&p, pos2(name.left() + 6., y), 11., pal.network);
                    name.set_left(name.left() + 19.);
                    if res.clicked() {
                        if let Some(key) = line.owner {
                            self.open = Some(key.clone());
                        } else if detail {
                            self.details_expanded = true;
                        } else {
                            self.all = true;
                        }
                        self.reset = true;
                        self.inspect = card || (line.owner.is_some() && compact);
                    }
                    res
                };
                fit(
                    &p,
                    if stacked {
                        name.translate(vec2(0., -7.))
                    } else {
                        name
                    },
                    line.label,
                    sans(if card { 13. } else { 14.5 }),
                    if tail { pal.muted } else { pal.bright },
                    false,
                );
                if stacked {
                    fit(
                        &p,
                        name.translate(vec2(0., 7.)),
                        line.location,
                        sans(11.),
                        pal.secondary,
                        false,
                    );
                } else if cells[1].width() > 0. {
                    fit(
                        &p,
                        cells[1],
                        line.location,
                        sans(if card { 11.5 } else { 13. }),
                        pal.secondary,
                        false,
                    );
                }
                numbers(&p, &cells, line.cost, line.partial, Some(total), card);
                let info = if tail {
                    if detail {
                        "Show all contributors"
                    } else {
                        "Show all groups"
                    }
                } else if detail {
                    "Click to graph this activity on this machine. Click again for the whole group."
                } else if matches!(line.owner, Some(Owner::Run(_))) {
                    "Reported run and its helpers"
                } else {
                    "Grouped by app or tool, across independent processes"
                };
                let count = line.cost.count;
                let noun = if count == 1 { "process" } else { "processes" };
                res.on_hover_text(format!(
                    "{}  {}\n{info}  ·  {count} {noun}",
                    line.label, line.location
                ));
                hline(&p, r.left(), r.bottom() - 1., r.width(), pal.line);
            }
        });
    }
}

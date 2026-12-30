use super::*;
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Column {
    #[default]
    Name,
    Cpu,
    Memory,
    Disk,
    Network,
}

impl Column {
    const ALL: [Self; 5] = [
        Self::Name,
        Self::Cpu,
        Self::Memory,
        Self::Disk,
        Self::Network,
    ];
    fn info(self, pal: &Palette) -> (&'static str, Glyph, Color32, &'static str) {
        match self {
            Self::Name => (
                "Machine",
                Glyph::Computer,
                pal.secondary,
                "Sort by name. This PC always stays first.",
            ),
            Self::Cpu => (
                "CPU",
                Glyph::Cpu,
                pal.accent,
                "Total CPU use. The sparkline covers the last minute.",
            ),
            Self::Memory => (
                "Memory",
                Glyph::Ram,
                pal.memory,
                "Used and physical memory. Sort by percentage used.",
            ),
            Self::Disk => (
                "Disk I/O",
                Glyph::Drive,
                pal.danger,
                "Read and write rates. Sort by combined disk activity.",
            ),
            Self::Network => (
                "Network",
                Glyph::Network,
                pal.network,
                "Receive and send rates. Sort by combined traffic.",
            ),
        }
    }
    fn value(self, r: Reading) -> Option<f64> {
        let sum = |[a, b]: [u64; 2]| a as f64 + b as f64;
        match self {
            Self::Name => None,
            Self::Cpu => r.cpu.map(f64::from),
            Self::Memory => r
                .memory
                .and_then(|[used, total]| percent(used, total))
                .map(f64::from),
            Self::Disk => r.disk.map(sum),
            Self::Network => r.network.map(sum),
        }
    }
}

fn layout(area: Rect) -> [Rect; 6] {
    let end = area.right() - 9.;
    let w = end - area.left() - 13. - 82.;
    let mut x = area.left() + 13.;
    [0.227, 0.167, 0.23, 0.188, 0.188, 0.].map(|fraction| {
        let width = if fraction == 0. {
            end - x
        } else {
            w * fraction
        };
        let cell = rect(x, area.top(), width - 9., area.height());
        x += width;
        cell
    })
}

fn cpu_plot(p: &Painter, r: Rect, h: &History) {
    let pal = palette(p.ctx());
    if r.width() < 18. {
        return;
    }
    let trace = h.series(Metric::Cpu, 60);
    let p = p.with_clip_rect(r.intersect(p.clip_rect()));
    let mut prev = None;
    let mut last = None;
    hline(&p, r.left(), r.bottom() - 1., r.width(), pal.line);
    for (age, cpu) in &trace.points {
        let Some(pct) = cpu else {
            prev = None;
            continue;
        };
        let pos = pos2(
            r.right() - 3. - (*age / trace.seconds) * (r.width() - 5.),
            r.bottom() - 2. - (r.height() - 4.) * pct.clamp(0., 100.) / 100.,
        );
        if let Some((a, t)) = prev
            && t - age <= crate::history::MAX_INTERVAL
        {
            p.line_segment([a, pos], Stroke::new(1.45, pal.accent));
        }
        prev = Some((pos, *age));
        last = Some(pos);
    }
    if let Some(pos) = last {
        fill(&p, Rect::from_center_size(pos, vec2(3., 3.)), pal.accent);
    }
}

fn io_pair(p: &Painter, cell: Rect, values: Option<[u64; 2]>, network: bool) {
    let pal = palette(p.ctx());
    let labels = if network {
        [("↓", pal.network), ("↑", pal.upload)]
    } else {
        [("R", pal.danger), ("W", pal.warning)]
    };
    for (i, (name, color)) in labels.into_iter().enumerate() {
        let y = cell.center().y + if i == 0 { -10. } else { 10. };
        left(p, cell.left(), y, name, mono(13.), color);
        let text = values
            .map(|v| fmt::rate(v[i]))
            .unwrap_or_else(|| fmt::DASH.into());
        fit(
            p,
            rect(cell.left() + 19., y - 10., cell.width() - 24., 20.),
            &text,
            mono(12.5),
            if values.is_some() {
                pal.text
            } else {
                pal.muted
            },
            false,
        );
    }
}

fn counters(p: &Painter, cells: &[Rect; 6], data: Reading, history: &History) {
    let pal = palette(p.ctx());
    let y = cells[1].center().y;
    let cpu = cells[1];
    let cap = left(
        p,
        cpu.left(),
        y,
        fmt::percent(data.cpu),
        mono(14.),
        if data.cpu.is_some() {
            pal.accent
        } else {
            pal.muted
        },
    );
    if data.cpu.is_some() {
        cpu_plot(
            p,
            rect(
                cap.right() + 10.,
                y - 15.,
                cpu.right() - cap.right() - 17.,
                30.,
            ),
            history,
        );
    }
    let ram = cells[2];
    if let Some([used, total]) = data.memory {
        let bar = rect(ram.left(), y + 6., ram.width() - 14., 9.);
        let pct = percent(used, total).unwrap_or_default();
        let sz = if ram.width() > 190. { 13.5 } else { 12.5 };
        fit(
            p,
            rect(ram.left(), y - 20., ram.width() - 7., 20.),
            &fmt::pair(used, total),
            mono(sz),
            pal.text,
            false,
        );
        segmented(p, bar, pct, pal.memory, 6.);
    } else {
        left(p, ram.left(), y, fmt::DASH, mono(13.), pal.muted);
    }
    io_pair(p, cells[3], data.disk, false);
    io_pair(p, cells[4], data.network, true);
}

impl View {
    fn sort_by(&mut self, column: Column) {
        self.descending = if column == self.column {
            !self.descending
        } else {
            column != Column::Name
        };
        self.column = column;
    }

    pub fn cycle_sort(&mut self, reverse: bool) {
        let columns = Column::ALL;
        let i = columns
            .iter()
            .position(|&item| item == self.column)
            .unwrap();
        self.sort_by(if reverse {
            self.column
        } else {
            columns[(i + 1) % columns.len()]
        });
    }

    pub(super) fn rebuild(&mut self) {
        let q = self.filter.trim().to_lowercase();
        self.order = vec![0];
        let peers = &self.peers;
        self.order
            .extend(peers.iter().enumerate().filter_map(|(i, peer)| {
                let h = &peer.watch.host;
                (q.is_empty()
                    || h.name().to_lowercase().contains(&q)
                    || h.address().to_lowercase().contains(&q))
                .then_some(i + 1)
            }));
        let col = self.column;
        let descending = self.descending;
        let paused = self.paused;
        let now = Instant::now();
        let value = |peer: &Peer| peer.data(now, paused).and_then(|r| col.value(r));
        self.order[1..].sort_by(|&a, &b| {
            let (a, b) = (&peers[a - 1], &peers[b - 1]);
            let names = || {
                a.watch
                    .host
                    .name()
                    .to_lowercase()
                    .cmp(&b.watch.host.name().to_lowercase())
            };
            let order = if col == Column::Name {
                names()
            } else {
                match (value(a), value(b)) {
                    (Some(x), Some(y)) => x.total_cmp(&y),
                    (None, Some(_)) => return Ordering::Greater,
                    (Some(_), None) => return Ordering::Less,
                    (None, None) => return names(),
                }
            };
            (if descending { order.reverse() } else { order }).then_with(names)
        });
        if self.selected.is_some_and(|s| !self.order.contains(&s)) {
            self.selected = None;
        }
    }

    /// Fleets are a separate feature that needs an agent to publish a report.
    /// Offer them once there is one to open, or a saved file to repair.
    fn check_fleets(&mut self, ui: &Ui) {
        if !self.persist {
            return;
        }
        self.fleet_reports
            .poll(ui.ctx(), std::time::Duration::from_secs(5), || {
                fleets::load().map(|f| !f.is_empty())
            });
        // Never move a neighboring button under a click.
        if let Some(found) = self.fleet_reports.latest()
            && !ui.input(|i| i.pointer.any_down() || i.pointer.any_released())
        {
            self.show_fleets = !matches!(found, Ok(false));
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, r: Rect, expanded: &mut bool) -> Action {
        let pal = palette(ui.ctx());
        self.check_fleets(ui);
        let y = r.center().y;
        let count = self.peers.len() + 1;
        let (switch, tabs_end) =
            super::super::tabs::show(ui, r, Pane::Swarm, &count.to_string(), fmt::hosts(count));
        let mut action = if switch != Pane::Swarm {
            Action::Pane(switch)
        } else {
            Action::None
        };
        let enlarge = super::super::tabs::expand(ui, r, expanded);
        let manage = rect(enlarge.left() - 40., y - 15., 32., 30.);
        // Preserve the tabs, labels and a usable search field at snap widths.
        let before = |next: Rect, wide: f32, compact: f32| {
            let w = if r.width() >= 1150. { wide } else { compact };
            let gap = if r.width() < 1000. { 4. } else { 8. };
            rect(next.left() - w - gap, y - 15., w, 30.)
        };
        let add = before(manage, 105., 76.);
        if button(
            ui,
            manage,
            "manage-swarm",
            Glyph::Settings,
            false,
            "Manage saved SSH hosts",
        ) | pill(
            ui,
            add,
            "Add Host",
            Glyph::Plus,
            pal.secondary,
            "Add a Mac, Linux host or Windows PC via WSL",
        ) {
            self.edit(None);
            action = Action::Manage;
        }
        let report = before(add, 91., 64.);
        if pill(
            ui,
            report,
            "Report",
            Glyph::Time,
            pal.accent,
            "Replay saved activity and compare hosts  [Ctrl+R]",
        ) {
            action = Action::Report;
        }
        let agents = before(report, 90., 64.);
        if pill(
            ui,
            agents,
            "Agents",
            Glyph::Group,
            pal.network,
            "View self-reported jobs and active reservations",
        ) {
            action = Action::Agents;
        }
        let mut next = agents;
        if self.show_fleets {
            next = before(agents, 85., 59.);
            if pill(
                ui,
                next,
                "Fleets",
                Glyph::Swarm,
                pal.warning,
                "Monitor separate fleets reported by agents on this PC",
            ) {
                action = Action::Fleets;
            }
        }
        let trees = before(next, 82., 54.);
        if pill(
            ui,
            trees,
            "Trees",
            Glyph::Tree,
            pal.accent,
            "View live process trees on this PC and connected hosts",
        ) {
            action = Action::Trees;
        }
        let width = (r.width() * 0.22)
            .clamp(195., 310.)
            .min(trees.left() - tabs_end - 14.);
        let field = super::super::tabs::Search {
            id: search_id(),
            hint: "Filter remote hosts",
            limit: 256,
            preset: false,
        };
        let search = rect(trees.left() - width - 9., y - 15., width, 30.);
        if field
            .show(ui, search, &mut self.filter, &mut self.focus_search)
            .changed()
        {
            self.selected = None;
        }
        action
    }

    fn header(&mut self, ui: &Ui, r: Rect) {
        let pal = palette(ui.ctx());
        let p = ui.painter();
        fill(p, r, pal.raised);
        for (col, cell) in Column::ALL.into_iter().zip(layout(r)) {
            let (label, icon, color, hint) = col.info(&pal);
            let response = click(ui, cell, ("swarm-column", col));
            let selected = col == self.column;
            let y = r.center().y;
            icon.paint(p, pos2(cell.left() + 8., y), 14., color);
            let text = left(
                p,
                cell.left() + 22.,
                y,
                label,
                sans(13.),
                if selected || response.hovered() {
                    pal.bright
                } else {
                    pal.text
                },
            );
            if selected {
                let glyph = if self.descending {
                    Glyph::Down
                } else {
                    Glyph::Up
                };
                glyph.paint(p, pos2(text.right() + 14., y), 10., pal.secondary);
                hline(
                    p,
                    cell.left(),
                    r.bottom() - 1.,
                    cell.width() - 8.,
                    pal.secondary,
                );
            }
            if response.on_hover_text(hint).clicked() {
                self.sort_by(col);
            }
        }
    }

    fn one_row(
        &mut self,
        ui: &Ui,
        row: Rect,
        idx: usize,
        local: (&'static str, Tone),
        history: &History,
    ) -> Action {
        let pal = palette(ui.ctx());
        let p = ui.painter();
        let cells = layout(row);
        let y = row.center().y;
        let host = cells[0];
        let peer = idx.checked_sub(1).map(|i| &self.peers[i]);
        let primary = peer.map_or("This PC", |p| p.watch.host.name());
        let response = click(
            ui,
            row.with_max_x(cells[5].left() - 3.),
            ("swarm-peer", idx),
        );
        let hot = response.hovered() || response.has_focus() || self.selected == Some(idx);
        let tint = if idx == 0 { pal.accent } else { pal.secondary };
        let base = if idx == 0 {
            pal.selected
        } else if idx % 2 == 1 {
            pal.panel
        } else {
            pal.stripe
        };
        fill(p, row, if hot { blend(base, tint, 0.095) } else { base });
        if hot || idx == 0 {
            fill(
                p,
                rect(row.left(), row.top() + 3., 3., row.height() - 6.),
                tint,
            );
        }
        hline(p, row.left(), row.bottom() - 1., row.width(), pal.line);
        Glyph::Computer.paint(p, pos2(host.left() + 11., y), 22., tint);
        let offset = if row.height() < 42. { 9. } else { 10. };
        let name = rect(host.left() + 35., y - offset - 11., host.width() - 38., 22.);
        fit(p, name, primary, sans(14.5), pal.bright, false);
        let description = name.translate(vec2(0., offset * 2.));
        let now = Instant::now();
        let (label, color) = peer.map_or(local, |p| p.state(now, self.paused));
        let color = color.color(&pal);
        fill(
            p,
            rect(description.left(), description.center().y - 3., 6., 6.),
            color,
        );
        let hardware = match peer {
            None if !self.chip.is_empty() => Some(self.chip.as_str()),
            None if local.0 == "LIVE" => Some("This PC"),
            Some(Peer {
                model: Some(model), ..
            }) => Some(model.as_ref()),
            Some(Peer {
                status: Status::Live(_, data),
                ..
            }) => Some(data.platform.label()),
            _ => None,
        };
        // Name any other state before the hardware, which may be cut short.
        let detail = match hardware {
            Some(name) if peer.is_some() && label != "Live" => format!("{label} · {name}"),
            name => name.unwrap_or(label).to_owned(),
        };
        fit(
            p,
            description.with_min_x(description.left() + 12.),
            &detail,
            sans(12.),
            if color == pal.accent {
                pal.muted
            } else {
                color
            },
            false,
        );
        let mut retry = false;
        if let Some(peer) = peer {
            if let Some(data) = peer.data(now, self.paused) {
                counters(p, &cells, data, &peer.history);
            } else {
                let info = Rect::from_min_max(cells[1].min, cells[5].left_bottom());
                fit(
                    p,
                    info,
                    &peer.hint(self.paused),
                    sans(13.),
                    pal.muted,
                    false,
                );
            }
            let address = if self.sharing {
                peer.watch.host.name()
            } else {
                peer.watch.host.address()
            };
            let note = peer.hint(self.paused);
            if response
                .on_hover_text(format!(
                    "{address} · {label}\n{}\n{note}\nClick for graphs and top processes.",
                    hardware.unwrap_or("Hardware unknown")
                ))
                .clicked()
            {
                self.selected = Some(idx);
                return Action::Inspect(idx);
            }
            let edit = rect(cells[5].right() - 32., y - 14., 30., 28.);
            let res = click(ui, edit, ("swarm-edit", idx));
            Glyph::Edit.paint(
                p,
                edit.center(),
                15.,
                if res.hovered() {
                    pal.secondary
                } else {
                    pal.muted
                },
            );
            if res.on_hover_text("Edit or remove this host").clicked() {
                self.edit(Some(idx - 1));
                return Action::Manage;
            }
            if !self.paused && (peer.held || matches!(peer.status, Status::Trouble(..))) {
                let connect = edit.translate(vec2(-37., 0.));
                let res = click(ui, connect, ("swarm-retry", idx));
                field(
                    p,
                    connect,
                    if res.hovered() {
                        pal.secondary
                    } else {
                        pal.edge
                    },
                    pal.raised,
                );
                Glyph::Play.paint(p, connect.center(), 14., pal.accent);
                retry = res.on_hover_text("Connect over SSH now").clicked();
            }
        } else {
            let data = self.local_data(local.0).unwrap_or_default();
            counters(p, &cells, data, history);
            if response
                .on_hover_text("Local readings. Click to compare all four graphs.")
                .clicked()
            {
                self.selected = Some(0);
                return Action::Inspect(0);
            }
        }
        if retry {
            self.retry(idx - 1);
        }
        Action::None
    }

    pub(in crate::ui) fn show(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        expanded: &mut bool,
        local: (&'static str, Tone),
        history: &History,
    ) -> Action {
        let pal = palette(ui.ctx());
        panel(ui.painter(), r, pal.edge, pal.panel);
        let inner = r.shrink(2.);
        let compact = inner.height() < 245.;
        let bar = inner.with_max_y(inner.top() + if compact { 42. } else { 52. });
        let mut action = self.toolbar(ui, bar, expanded);
        let header = rect(
            inner.left(),
            bar.bottom(),
            inner.width(),
            if compact { 27. } else { 31. },
        );
        self.header(ui, header);
        // Don't move a row during a click or while the pointer is held down.
        if self.order.is_empty()
            || !ui.input(|i| i.pointer.primary_down() || i.pointer.primary_released())
            || self.order.iter().any(|i| *i > self.peers.len())
        {
            self.rebuild();
        }
        let body = inner.with_min_y(header.bottom());
        // Keep the reference row in place as the remote list scrolls.
        // Even a snapped window can show This PC and two other machines.
        let visible_rows = if body.height() < 192. {
            3.
        } else {
            (body.height() / 78.).ceil().max(4.)
        };
        let row_h = (body.height() / visible_rows).max(38.);
        let pinned = body.with_max_y(body.top() + row_h);
        let a = self.one_row(ui, pinned, 0, local, history);
        if !matches!(a, Action::None) {
            action = a;
        }
        let area = body.with_min_y(pinned.bottom());
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt("swarm-rows")
                .max_rect(area)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(area);
        child.spacing_mut().item_spacing.y = 0.;
        // A slim handle remains visible whenever more machines are offscreen.
        // Floating keeps data columns aligned with the pinned local row.
        let scroll = &mut child.spacing_mut().scroll;
        scroll.floating_width = 3.5;
        scroll.foreground_color = true;
        scroll.dormant_handle_opacity = 0.72;
        scroll.active_handle_opacity = 0.88;
        let last = self.order.len() == 1;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(&mut child, |ui| {
                for pos in 1..self.order.len() {
                    let idx = self.order[pos];
                    let (row, _) =
                        ui.allocate_exact_size(vec2(area.width(), row_h), Sense::hover());
                    if self.scroll_to && self.selected == Some(idx) {
                        ui.scroll_to_rect(row, None);
                    }
                    if !ui.is_rect_visible(row) {
                        continue;
                    }
                    let a = self.one_row(ui, row, idx, local, history);
                    if !matches!(a, Action::None) {
                        action = a;
                    }
                }
                self.scroll_to = false;
                if last {
                    let height = area.height().max(39.);
                    let (empty, _) =
                        ui.allocate_exact_size(vec2(area.width(), height), Sense::hover());
                    let p = ui.painter();
                    let y = empty.center().y;
                    let msg = if let Some(e) = self.error {
                        e
                    } else if !self.filter.trim().is_empty() {
                        "No remote hosts match this filter."
                    } else {
                        "Add a Mac, Linux host or Windows PC via WSL to compare live activity."
                    };
                    let x = empty.center().x;
                    if height >= 102. && self.error.is_none() {
                        Glyph::Swarm.paint(p, pos2(x, y - 31.), 27., pal.secondary);
                        center(
                            p,
                            x,
                            y,
                            if self.peers.is_empty() {
                                "Monitor another host"
                            } else {
                                "Check the filter"
                            },
                            sans(15.5),
                            pal.bright,
                        );
                        center(p, x, y + 25., msg, sans(13.5), pal.muted);
                    } else {
                        center(
                            p,
                            x,
                            y,
                            msg,
                            sans(13.),
                            if self.error.is_some() {
                                pal.danger
                            } else {
                                pal.muted
                            },
                        );
                    }
                }
            });
        action
    }
}

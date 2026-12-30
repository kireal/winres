use super::*;
use chart::{Trace, draw_graph};

// Use the same timestamped reading as the row. A chart gap must not
// blank a still-fresh value, or borrow a missing counter from an older one.
pub(super) fn readout(data: Reading, metric: Metric) -> Option<f32> {
    match metric {
        Metric::Cpu => data.cpu,
        Metric::Memory => data.memory.and_then(|[used, total]| percent(used, total)),
        Metric::Read => data.disk.map(|v| v[0] as f32),
        Metric::Write => data.disk.map(|v| v[1] as f32),
        Metric::Download => data.network.map(|v| v[0] as f32),
        Metric::Upload => data.network.map(|v| v[1] as f32),
        _ => None,
    }
}

fn card(ui: &Ui, area: Rect, icon: Glyph, name: &str, traces: &[Trace], current: Option<Reading>) {
    let pal = palette(ui.ctx());
    let p = ui.painter();
    let color = traces[0].color;
    panel(p, area, pal.edge, pal.inset);
    let r = area.shrink(14.);
    let y = r.top() + 10.;
    icon.paint(p, pos2(r.left() + 10., y), 19., color);
    let title = left(p, r.left() + 28., y, name, pal.display(21.), pal.bright);
    let plot = r.with_min_y(y + 43.);
    let selected = draw_graph(ui, plot, traces, traces.len() > 1, true);
    let stamp = selected.map(|s| s.label()).unwrap_or_else(|| {
        if current.is_some() {
            "Latest"
        } else {
            "Waiting"
        }
        .to_owned()
    });
    fit(
        p,
        rect(
            title.right() + 8.,
            y - 10.,
            r.right() - title.right() - 8.,
            20.,
        ),
        &stamp,
        mono(12.),
        pal.muted,
        true,
    );
    let width = r.width() / traces.len() as f32;
    for (i, t) in traces.iter().enumerate() {
        let x = r.left() + i as f32 * width;
        let v = match selected {
            Some(s) => s.value(t),
            None => current.and_then(|v| readout(v, t.metric)),
        };
        let label = if traces.len() > 1 { t.name } else { "Use" };
        let txt = left(p, x, y + 24., label, sans(12.5), pal.muted);
        fit(
            p,
            rect(
                txt.right() + 8.,
                y + 14.,
                x + width - txt.right() - 10.,
                20.,
            ),
            &fmt::metric(t.metric, v),
            mono(13.),
            t.color,
            false,
        );
    }
}

// The live table is separate from optional process digests. A closed or paused session
// must not redisplay any previous process names.
fn processes(ui: &Ui, area: Rect, peer: &Peer, now: Instant, paused: bool) {
    let pal = palette(ui.ctx());
    let p = ui.painter();
    panel(p, area, pal.edge, pal.inset);
    let r = area.shrink2(vec2(15., 7.));
    let y = r.top() + 12.;
    let l = r.left();
    let pid = l + r.width() * 0.47;
    let compact = r.width() < 500.;
    let cpu = r.right() - if compact { 83. } else { 151. };
    let mem = r.right();
    Glyph::Task.paint(p, pos2(l + 9., y), 18., pal.secondary);
    let title = left(p, l + 27., y, "TOP PROCESSES", pal.display(21.), pal.bright);
    if !compact {
        right(p, pid, y, "PID", sans(12.), pal.muted);
    }
    let grouped = peer
        .data(now, paused)
        .is_some_and(|r| r.platform == Platform::LinuxGroup);
    right(
        p,
        cpu,
        y,
        if compact {
            "CPU"
        } else if grouped {
            "CPU · quota"
        } else {
            "CPU · host"
        },
        sans(12.),
        pal.muted,
    );
    right(
        p,
        mem,
        y,
        if compact { "RAM" } else { "Resident RAM" },
        sans(12.),
        pal.muted,
    );
    hline(p, l, y + 16., r.width(), pal.line);
    let list = peer.watch.processes();
    let tasks = list.as_deref().unwrap_or_default();
    let current = peer.data(now, paused);
    let message = if paused {
        Some("Resume sampling to see processes.")
    } else if peer.held {
        Some("Connect to see processes.")
    } else if current.is_none() {
        Some(if matches!(peer.status, Status::Trouble(..)) {
            "Process readings are unavailable while this host is offline."
        } else {
            "Waiting for a fresh host reading…"
        })
    } else if list.is_none() {
        Some("Waiting for the next sample…")
    } else if tasks.is_empty() {
        Some("Waiting for CPU deltas or visible processes…")
    } else {
        None
    };
    if let Some(message) = message {
        if compact {
            fit(
                p,
                r.with_min_y(y + 17.),
                message,
                sans(12.5),
                pal.muted,
                false,
            );
            return;
        }
        center(
            p,
            r.center().x,
            r.center().y + 14.,
            message,
            sans(13.5),
            pal.muted,
        );
        return;
    }
    let hint = "Share of host CPU between process scans, about every 2–5 seconds. RAM shows resident size.";
    ui.interact(title, ui.scope_id().with("remote-tasks"), Sense::hover())
        .on_hover_text(hint);
    let dy = (r.height() - 29.) / 5.;
    let bar_x = pid + 33.;
    let bar_width = (cpu - 74. - bar_x).max(1.);
    for (i, task) in tasks.iter().enumerate() {
        let y = r.top() + 29. + (i as f32 + 0.5) * dy;
        if i % 2 == 1 {
            fill(
                p,
                rect(l - 6., y - dy * 0.5, r.width() + 12., dy),
                blend(pal.inset, pal.raised, 0.50),
            );
        }
        if compact {
            fit(
                p,
                rect(l, y - dy / 2., cpu - l - 62., dy),
                &task.name,
                sans(13.),
                pal.text,
                false,
            );
            right(
                p,
                cpu,
                y,
                fmt::percent(Some(task.cpu)),
                mono(12.),
                pal.accent,
            );
            right(p, mem, y, fmt::sized(task.rss), mono(12.), pal.memory);
            continue;
        }
        right(p, l + 12., y, i + 1, mono(12.), pal.muted);
        fit(
            p,
            rect(l + 28., y - dy * 0.5, pid - l - 125., dy),
            &task.name,
            sans(13.5),
            pal.text,
            false,
        );
        right(p, pid, y, task.pid, mono(12.5), pal.muted);
        let bar = rect(bar_x, y - 2.5, bar_width, 5.);
        fill(p, bar, pal.edge);
        if task.cpu > 0. {
            fill(
                p,
                bar.with_max_x(bar_x + (bar_width * task.cpu / 100.).max(1.)),
                pal.accent,
            );
        }
        right(
            p,
            cpu,
            y,
            fmt::percent(Some(task.cpu)),
            mono(13.),
            pal.accent,
        );
        right(p, mem, y, fmt::sized(task.rss), mono(13.), pal.memory);
    }
}

impl View {
    pub(in crate::ui) fn details(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        idx: usize,
        history: &History,
        window: u64,
        local: (Tone, &str),
    ) -> Action {
        let pal = palette(ui.ctx());
        let p = &ui.painter().clone();
        let x = r.left();
        let y = r.top() + 20.;
        let remote = idx != 0;
        let containers = if remote {
            self.peers
                .get(idx - 1)
                .is_some_and(|p| p.watch.host.containers)
        } else {
            self.local_containers
        };
        let switch_right = r.right() - if remote { 348. } else { 0. };
        let switch = rect(switch_right - 132., y - 15., 132., 30.);
        self.container_switch(ui, idx, switch, containers);
        let error = self.container_error(idx);
        let peer = idx.checked_sub(1).and_then(|i| self.peers.get(i));
        let name = peer.map_or("This PC", |p| p.watch.host.name());
        let hint = peer.map_or("This PC contributes local readings to Swarm.".into(), |p| {
            p.hint(self.paused)
        });
        let now = Instant::now();
        let state = peer.map(|p| p.state(now, self.paused));
        let current = peer.map_or_else(|| self.local_data(local.1), |p| p.data(now, self.paused));
        let hint = if let Some([free, _]) = current.and_then(|r| r.system_space) {
            format!("{} free · {hint}", fmt::sized(free))
        } else {
            hint
        };
        let color = state.map_or(local.0, |s| s.1).color(&pal);
        fill(p, rect(x, y - 4., 8., 8.), color);
        let mut start = x + 17.;
        if let Some((label, _)) = state.filter(|s| s.0 != "Live") {
            start = left(p, start, y, label, sans(14.), color).right() + 11.;
        }
        fit(
            p,
            rect(start, y - 12., switch.left() - start - 13., 24.),
            name,
            sans(17.),
            pal.bright,
            false,
        );
        fit(
            p,
            rect(x, y + 11., r.width(), 23.),
            error.unwrap_or(&hint),
            sans(13.),
            if error.is_some() {
                pal.danger
            } else {
                pal.muted
            },
            false,
        );
        let mut start = false;
        let mut stop = false;
        if let Some(peer) = peer {
            let edit = rect(r.right() - 90., y - 15., 90., 30.);
            if pill(
                ui,
                edit,
                "Edit",
                Glyph::Edit,
                pal.secondary,
                "Edit this saved SSH host",
            ) {
                self.edit(Some(idx - 1));
                return Action::Manage;
            }
            let retry = peer.held || matches!(peer.status, Status::Trouble(..));
            let connect = rect(edit.left() - 239., y - 15., 104., 30.);
            let disconnect = rect(edit.left() - 126., y - 15., 117., 30.);
            start = ui
                .add_enabled_ui(!self.paused && retry, |ui| {
                    pill(
                        ui,
                        connect,
                        "Connect",
                        Glyph::Play,
                        pal.accent,
                        "Connect over SSH now",
                    )
                })
                .inner;
            stop = ui
                .add_enabled_ui(!self.paused && !peer.held, |ui| {
                    pill(
                        ui,
                        disconnect,
                        "Disconnect",
                        Glyph::Pause,
                        pal.warning,
                        "Disconnect until you reconnect or restart WinRes",
                    )
                })
                .inner;
        }
        let h = peer.map_or(history, |p| &p.history);
        let mut area = r.with_min_y(y + 45.);
        if peer.is_some() || containers {
            let table = area.with_min_y(area.bottom() - (area.height() * 0.31).clamp(146., 182.));
            let middle = table.center().x;
            if let Some(peer) = peer {
                let left = if containers {
                    table.with_max_x(middle - 6.)
                } else {
                    table
                };
                processes(ui, left, peer, now, self.paused);
            }
            if containers {
                let right = if peer.is_some() {
                    table.with_min_x(middle + 6.)
                } else {
                    table
                };
                let wsl = peer.is_some_and(|p| p.watch.host.source == config::Source::WindowsWsl);
                self.container_detail
                    .show(ui, right, idx, self.paused, current.is_some(), wsl);
            }
            area = area.with_max_y(table.top() - 12.);
        }
        let width = (area.width() - 12.) / 2.;
        let height = (area.height() - 12.) / 2.;
        let trace = |name, metric, color| {
            Trace::new(h, window, name, metric, color, 1.).scope(if peer.is_some() {
                chart::marker::Scope::Remote
            } else {
                chart::marker::Scope::Local
            })
        };
        let cell = |col: f32, row: f32| {
            rect(
                area.left() + col * (width + 12.),
                area.top() + row * (height + 12.),
                width,
                height,
            )
        };
        card(
            ui,
            cell(0., 0.),
            Glyph::Cpu,
            "CPU",
            &[trace("CPU", Metric::Cpu, pal.accent)],
            current,
        );
        card(
            ui,
            cell(1., 0.),
            Glyph::Ram,
            "MEMORY",
            &[trace("Memory", Metric::Memory, pal.memory)],
            current,
        );
        card(
            ui,
            cell(0., 1.),
            Glyph::Drive,
            "DISK I/O",
            &[
                trace("Read", Metric::Read, pal.danger),
                trace("Write", Metric::Write, pal.warning),
            ],
            current,
        );
        card(
            ui,
            cell(1., 1.),
            Glyph::Network,
            "NETWORK",
            &[
                trace("Down", Metric::Download, pal.network),
                trace("Up", Metric::Upload, pal.upload),
            ],
            current,
        );
        if start {
            self.retry(idx - 1);
        } else if stop {
            self.disconnect(idx - 1);
        }
        Action::None
    }
}

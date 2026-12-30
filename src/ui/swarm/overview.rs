//! The aggregate dashboard shares the local graph renderer and history
//! picker. Names are held only for the visible, current process ranking.
use super::*;
use crate::swarm::{
    TopProcess,
    aggregate::{Ranked, Stream, Timeline, Totals},
};
use chart::{Trace, draw_graph};

#[derive(Default)]
pub(super) struct Board {
    previous_pane: Option<Pane>,
    revision: u64,
    continuity: u64,
    pub(super) ranking_enabled: bool,
    local: Stream,
    local_top: Vec<TopProcess>,
    timeline: Timeline,
    pub(super) history: History,
    totals: Totals,
    at: Option<Instant>,
    changed: Option<Instant>,
    pub(super) ranked: Vec<Ranked>,
    pub(super) ranked_hosts: u32,
}

impl Board {
    pub(super) fn consume(&mut self, at: Instant, row: Option<Reading>) {
        if let Some(row) = row {
            self.local.push(at, row);
        } else {
            self.local.clear();
        }
    }
    pub(super) fn record(&mut self, host: &HostSample, ready: bool) {
        self.local_top.clear();
        if !ready {
            self.local.clear();
            return;
        }
        if !self.ranking_enabled || !host.processes_valid {
            return;
        }
        self.local_top = TopProcess::local(host);
    }

    fn clear_ranking(&mut self) {
        if !self.ranked.is_empty() {
            self.revision = self.revision.wrapping_add(1);
        }
        self.ranked.clear();
        self.local_top.clear();
        self.ranked_hosts = 0;
    }

    pub(super) fn suspend(&mut self) {
        self.clear_ranking();
        self.timeline = Timeline::default();
        self.changed = None;
    }

    pub(super) fn reset_sources(&mut self) {
        self.suspend();
        // Edits can renumber hosts while paused. Old coverage bits no
        // longer identify the same machines, even before the next frame.
        self.continuity = self.continuity.wrapping_add(1);
        self.totals = Totals::default();
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn advance(&mut self, peers: &[Peer], period: Duration) -> Option<Duration> {
        let now = history_time();
        let empty = Stream::default();
        let mut streams = [&empty; config::MAX_HOSTS + 1];
        streams[0] = &self.local;
        for (i, p) in peers.iter().enumerate() {
            if !p.watch.nested && !p.held {
                streams[i + 1] = &p.stream;
            }
        }
        let Some(frame) = self.timeline.advance(&streams[..=peers.len()], now, period) else {
            return self.timeline.wait();
        };
        if frame.discontinuous {
            self.continuity = self.continuity.wrapping_add(1);
        }
        let smooth = !frame.discontinuous && self.totals.coverage == frame.totals.coverage;
        if frame.discontinuous
            && let Some(old) = self.at
            && frame.at > old
        {
            self.history
                .push(old + (frame.at - old) / 2, &Sample::default());
        }
        self.totals = frame.totals;
        self.revision = self.revision.wrapping_add(1);
        self.history.push(frame.at, &sample(self.totals.reading));
        self.at = Some(frame.at);
        self.changed = smooth.then(Instant::now);
        if self.ranking_enabled {
            let lists: Vec<_> = peers.iter().map(|peer| peer.watch.processes()).collect();
            let mut all = vec![self.local_top.as_slice()];
            all.extend(lists.iter().map(|list| list.as_deref().unwrap_or_default()));
            self.ranked_hosts = all.iter().enumerate().fold(0u32, |mask, (i, entries)| {
                if entries.is_empty() {
                    mask
                } else {
                    mask | (1 << i)
                }
            }) & self.totals.coverage.cpu;
            self.ranked = aggregate::rank(&self.totals, &all, &self.ranked);
        }
        None
    }
}

impl View {
    fn host_name(&self, index: usize) -> &str {
        index
            .checked_sub(1)
            .and_then(|i| self.peers.get(i))
            .map_or("This PC", |peer| peer.watch.host.name())
    }

    pub(super) fn contributors(&self, mask: u32) -> String {
        // Coverage bits keep original slot numbers, including holes for
        // excluded guests and hosts disconnected earlier in the list.
        (0..=self.peers.len())
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| self.host_name(i))
            .collect::<Vec<_>>()
            .join("  ·  ")
    }
    pub fn combined(&self) -> bool {
        self.board.previous_pane.is_some()
    }

    pub fn enter_combined(&mut self, prior: Pane) {
        self.board.previous_pane.get_or_insert(prior);
    }

    pub fn leave_combined(&mut self) -> Pane {
        self.board.clear_ranking();
        self.board.previous_pane.take().unwrap_or(Pane::Processes)
    }

    pub fn rankings(&mut self, visible: bool) {
        let enabled = visible && (self.combined() || self.exploring);
        if self.board.ranking_enabled && !enabled {
            self.board.clear_ranking();
        }
        self.board.ranking_enabled = enabled;
    }

    pub fn combined_history(&self) -> &History {
        &self.board.history
    }
    pub fn combined_age(&self) -> u64 {
        self.board.history.elapsed_seconds()
    }
    pub fn coverage(&self) -> (usize, usize) {
        (
            self.board.totals.coverage.active.count_ones() as usize,
            self.peers
                .iter()
                .filter(|peer| !peer.held && !peer.watch.nested)
                .count()
                + 1,
        )
    }
    pub fn transition_at(&self) -> Option<Instant> {
        self.board.changed
    }
}
fn animated(trace: &Trace, current: Option<f32>, tween: f32) -> Option<f32> {
    let end = current?;
    let prior = trace
        .data
        .points
        .iter()
        .rev()
        .nth(1)
        .filter(|p| p.0 <= crate::history::MAX_INTERVAL)
        .and_then(|p| p.1)
        .unwrap_or(end);
    Some(lerp(prior..=end, tween))
}

struct Display<'a> {
    view: &'a View,
    window: u64,
    tween: f32,
}

impl Display<'_> {
    fn graph(&self, ui: &Ui, area: Rect, metric: Metric) {
        let pal = palette(ui.ctx());
        let board = &self.view.board;
        let summary = board.totals;
        let h = &board.history;
        let d = summary.reading;
        let c = summary.coverage;
        let (title, glyph, color, mask, hint) = match metric {
            Metric::Cpu => (
                "CPU",
                Glyph::Cpu,
                pal.accent,
                c.cpu,
                "Busy logical CPUs divided by available CPUs, including fractional limits.",
            ),
            Metric::Memory => (
                "MEMORY",
                Glyph::Ram,
                pal.memory,
                c.memory,
                "Used RAM divided by physical RAM or reported memory limits.",
            ),
            Metric::Read => (
                "DISK I/O",
                Glyph::Drive,
                pal.danger,
                c.disk,
                "Read and write rates summed across reporting hosts.",
            ),
            _ => (
                "NETWORK",
                Glyph::Network,
                pal.network,
                c.network,
                "Interface rates summed by direction. Transfers within Swarm count at each end.",
            ),
        };
        let p = &ui.painter().with_clip_rect(area.expand(1.));
        panel(p, area, pal.edge, pal.panel);
        let r = area.shrink2(vec2(if area.width() < 335. { 12. } else { 16. }, 10.));
        let x = r.left();
        let y = r.top() + 13.;
        glyph.paint(p, pos2(x + 11., y), 22., color);
        let title = left(p, x + 30., y, title, pal.display(23.), pal.bright);
        let count = mask.count_ones() as usize;
        let all = self.view.coverage().1;
        if count != all {
            let header = rect(
                title.right() + 5.,
                y - 12.,
                (r.right() - title.right() - 5.).max(0.),
                24.,
            );
            fit(
                p,
                header,
                &format!("{count}/{all} {}", fmt::hosts(all)),
                mono(12.),
                pal.warning,
                true,
            );
        }
        let tip = ui.interact(
            r.with_max_y(y + 12.),
            ui.scope_id().with(("combined", metric)),
            Sense::hover(),
        );
        if tip.hovered() {
            let names = self.view.contributors(mask);
            tip.on_hover_text(format!("{hint}\n{names}"));
        }
        let make = |metric, name, color| {
            Trace::new(h, self.window, name, metric, color, self.tween)
                .scope(chart::marker::Scope::Swarm)
        };
        let pair = match metric {
            Metric::Read => Some([
                make(Metric::Read, "Read", pal.danger),
                make(Metric::Write, "Write", pal.warning),
            ]),
            Metric::Download => Some([
                make(Metric::Download, "Down", pal.network),
                make(Metric::Upload, "Up", pal.upload),
            ]),
            _ => None,
        };
        let value_y = y + if pair.is_some() { 25. } else { 32. };
        let plot = r.with_min_y(value_y + if pair.is_some() { 19. } else { 24. });
        if let Some(pair) = pair {
            let selected = draw_graph(ui, plot, &pair, true, true);
            let width = r.width() / 2.;
            for (idx, trace) in pair.iter().enumerate() {
                let x = x + idx as f32 * width;
                let v = match selected {
                    Some(hit) => hit.value(trace),
                    None => animated(trace, detail::readout(d, trace.metric), self.tween),
                };
                let text = left(p, x, value_y, trace.name, sans(12.5), pal.muted);
                let slot = rect(
                    text.right() + 5.,
                    value_y - 10.,
                    x + width - text.right() - 7.,
                    20.,
                );
                fit(
                    p,
                    slot,
                    &fmt::metric(trace.metric, v),
                    mono(if width < 140. { 12. } else { 13.5 }),
                    trace.color,
                    false,
                );
            }
        } else {
            let trace = make(
                metric,
                if metric == Metric::Cpu {
                    "CPU"
                } else {
                    "Memory"
                },
                color,
            );
            let selected = draw_graph(ui, plot, std::slice::from_ref(&trace), false, true);
            let value = match selected {
                Some(hit) => hit.value(&trace),
                None => animated(&trace, detail::readout(d, metric), self.tween),
            };
            let big = left(p, x, value_y, fmt::percent(value), pal.display(35.), color);
            let label = if let Some(hit) = selected {
                hit.label()
            } else if metric == Metric::Cpu {
                d.capacity.map_or_else(
                    || "Waiting".to_owned(),
                    |n| format!("{} CPUs", fmt::cores(n)),
                )
            } else {
                d.memory.map_or_else(
                    || "Waiting".to_owned(),
                    |[used, total]| fmt::pair(used, total),
                )
            };
            fit(
                p,
                rect(
                    big.right() + 6.,
                    value_y - 11.,
                    r.right() - big.right() - 6.,
                    22.,
                ),
                &label,
                mono(12.5),
                pal.text,
                true,
            );
        }
    }
}

impl View {
    pub(in crate::ui) fn top_processes(&self, ui: &Ui, area: Rect) -> Option<usize> {
        let pal = palette(ui.ctx());
        let p = &ui.painter().with_clip_rect(area.expand(1.));
        let r = area.shrink2(vec2(14., 9.));
        let board = &self.board;
        let x = r.left();
        let y = r.top() + 14.;
        let coverage = board.ranked_hosts.count_ones();
        let count = self.coverage().1;
        let end = r.right() - 11.;
        let cpu = end - 89.;
        let h = y + 33.5;
        let label = if coverage as usize != count {
            format!("Process  ·  {coverage}/{count} {}", fmt::hosts(count))
        } else {
            "Process / Host".to_owned()
        };
        fit(
            p,
            rect(x + 3., h - 10., cpu - x - 80., 20.),
            &label,
            sans(11.5),
            if coverage as usize != count {
                pal.warning
            } else {
                pal.muted
            },
            false,
        );
        right(p, cpu, h, "Swarm CPU", sans(11.5), pal.muted);
        right(p, end, h, "RAM", sans(11.5), pal.muted);
        ui.interact(r.with_min_y(h-10.).with_max_y(h+8.),ui.scope_id().with("rank-hint"),Sense::hover())
          .on_hover_text("CPU shows the share of total Swarm capacity. Close readings keep their order. Memory uses the local footprint or remote resident size. Click a row to inspect its host.");
        let top = h + 14.;
        hline(p, x, top, r.width(), pal.edge);
        if board.ranked.is_empty() {
            let msg = if self.paused {
                "Resume to see processes."
            } else if board.totals.coverage.active == 0 {
                "Waiting for live hosts…"
            } else {
                "Waiting for process samples…"
            };
            center(
                p,
                r.center().x,
                r.center().y + 20.,
                msg,
                sans(13.),
                pal.muted,
            );
        }
        let dy = (r.bottom() - top) / 5.;
        for (i, item) in board.ranked.iter().enumerate() {
            let task = &item.process;
            let row = rect(x, top + i as f32 * dy, r.width(), dy);
            let response = click(ui, row, ("rank", item.host, task.pid));
            let y = row.center().y;
            if response.hovered() || response.has_focus() {
                fill(p, row, blend(pal.panel, pal.secondary, 0.09));
            }
            if i > 0 {
                hline(p, x, row.top(), row.width(), pal.line);
            }
            let label = rect(x + 3., y - 20., cpu - x - 84., 20.);
            crate::ui::activity::name(p, label, &task.name, pal.bright);
            let host = self.host_name(item.host);
            let location = format!("{host}  ·  {}", task.pid);
            fit(
                p,
                label.translate(vec2(0., 20.)),
                &location,
                sans(12.),
                if item.host == 0 {
                    pal.accent
                } else {
                    pal.muted
                },
                false,
            );
            right(
                p,
                cpu,
                y - 6.,
                fmt::percent(Some(item.share)),
                mono(13.),
                pal.accent,
            );
            right(p, end, y - 6., fmt::sized(task.rss), mono(12.), pal.memory);
            let bar = rect(cpu - 50., y + 10., end - cpu + 50., 4.);
            fill(p, bar, pal.edge);
            if item.share > 0. {
                fill(
                    p,
                    bar.with_max_x(bar.left() + (bar.width() * item.share / 100.).max(1.)),
                    pal.accent,
                );
            }
            if response
                .on_hover_text(format!(
                    "{} on {host}\nPID {}  ·  {} of host CPU\nClick to inspect this host.",
                    task.name,
                    task.pid,
                    fmt::percent(Some(task.cpu))
                ))
                .clicked()
            {
                return Some(item.host);
            }
        }
        None
    }
}

impl View {
    pub fn overview_graphs(
        &self,
        ui: &Ui,
        panels: Rect,
        gap: f32,
        seconds: u64,
        tween: f32,
    ) -> Rect {
        let display = Display {
            view: self,
            window: seconds,
            tween,
        };
        let width = panels.width() - 2. * gap;
        let right = (width * 0.345).max(326.).round();
        let half = ((width - right) * 0.5).round();
        let upper = ((panels.height() - gap) * 0.54).round();
        let next = panels.top() + upper + gap;
        for (x, w, a, b) in [
            (panels.left(), half, Metric::Cpu, Metric::Read),
            (
                panels.left() + half + gap,
                width - right - half,
                Metric::Memory,
                Metric::Download,
            ),
        ] {
            display.graph(ui, rect(x, panels.top(), w, upper), a);
            display.graph(ui, rect(x, next, w, panels.bottom() - next), b);
        }
        panels.with_min_x(panels.right() - right)
    }

    pub(in crate::ui) fn tree_ranking(&self) -> (Totals, &[Ranked]) {
        let totals = if self.paused {
            Totals::default()
        } else {
            self.fresh_totals(self.byte_revision(false).3)
        };
        (totals, &self.board.ranked)
    }
}

impl View {
    pub(in crate::ui) fn byte_revision(&self, private: bool) -> (u64, bool, bool, u32) {
        let now = Instant::now();
        let valid = self.peers.iter().enumerate().fold(1u32, |mask, (i, peer)| {
            if !peer.watch.nested && peer.data(now, self.paused).is_some() {
                mask | (1 << (i + 1))
            } else {
                mask
            }
        });
        (self.board.revision, self.paused, private, valid)
    }

    pub(super) fn fresh_totals(&self, valid: u32) -> Totals {
        // A pause or disconnect may precede the next aggregate frame. Never
        // revive a delayed host from the dashboard’s frozen totals.
        if self.board.totals.coverage.active & !valid == 0 {
            self.board.totals
        } else {
            Totals::default()
        }
    }

    /// Look through the five leaders already available on each contributing
    /// host, before the dashboard truncates to the five largest Swarm shares.
    /// Only a live Byte question needs this pass. No extra polling or cache.
    pub(in crate::ui) fn byte_app_share(
        &self,
        private: bool,
        matches: impl Fn(&str) -> bool,
    ) -> (Option<f32>, usize) {
        if private || self.paused || !self.board.ranking_enabled {
            return (None, 0);
        }
        let totals = self.fresh_totals(self.byte_revision(private).3);
        let mut sum = None;
        let mut hosts = 0;
        let mut account = |host, tasks: &[TopProcess]| {
            if totals.coverage.cpu & (1u32 << host) == 0 || tasks.is_empty() {
                return;
            }
            hosts += 1;
            // Like the archive, combine helpers of the same name within
            // this host and bound timer rounding at one host's capacity.
            let cpu = tasks
                .iter()
                .take(5)
                .filter(|t| t.cpu.is_finite() && matches(&t.name))
                .map(|t| t.cpu.max(0.))
                .reduce(|a, b| a + b);
            if let Some(share) = cpu.and_then(|pct| totals.share(host, pct.min(100.))) {
                *sum.get_or_insert(0.) += share;
            }
        };
        account(0, &self.board.local_top);
        for (i, peer) in self.peers.iter().enumerate() {
            if totals.coverage.cpu & (1 << (i + 1)) != 0
                && let Some(tasks) = peer.watch.processes()
            {
                account(i + 1, &tasks);
            }
        }
        (sum, hosts)
    }

    pub(in crate::ui) fn byte_snapshot(&self, private: bool) -> crate::ui::byte::swarm::Snapshot {
        use crate::ui::byte::swarm::{Host as ByteHost, Snapshot};
        let now = Instant::now();
        let name = |index: usize| {
            if private {
                if index == 0 {
                    "This PC".into()
                } else {
                    format!("Host {index}")
                }
            } else {
                self.host_name(index)
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(48)
                    .collect()
            }
        };
        let revision = self.byte_revision(private);
        let totals = self.fresh_totals(revision.3);
        let hosts = (0..=self.peers.len())
            .filter_map(|index| {
                let mut reading = if index == 0 {
                    (totals.coverage.active & 1 != 0).then_some(self.local)?
                } else {
                    let peer = &self.peers[index - 1];
                    if peer.watch.nested {
                        return None;
                    }
                    peer.data(now, self.paused)?
                };
                let bit = 1 << index;
                if totals.coverage.active & bit == 0 {
                    return None;
                }
                if totals.coverage.cpu & bit == 0 {
                    reading.cpu = None;
                }
                if totals.coverage.memory & bit == 0 {
                    reading.memory = None;
                }
                Some(ByteHost {
                    name: name(index),
                    reading,
                })
            })
            .collect();
        let process = if private || self.paused {
            None
        } else {
            self.board
                .ranked
                .iter()
                .filter(|p| p.share >= 0.1 && totals.coverage.cpu & (1 << p.host) != 0)
                .max_by(|a, b| a.share.total_cmp(&b.share))
                .map(|p| {
                    let task: String = p
                        .process
                        .name
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(48)
                        .collect();
                    format!("{:.1}% · {task} on {}", p.share, name(p.host))
                })
        };
        Snapshot {
            revision,
            at: self.board.at,
            continuity: self.board.continuity,
            totals,
            expected: 1 + self.peers.iter().filter(|p| !p.watch.nested).count(),
            excluded: self.peers.iter().filter(|p| p.watch.nested).count(),
            contributors: (0..=self.peers.len())
                .filter(|i| totals.coverage.active & (1 << i) != 0)
                .map(name)
                .collect::<Vec<_>>()
                .join(" · "),
            hosts,
            process,
            process_hosts: (self.board.ranked_hosts & totals.coverage.cpu).count_ones(),
        }
    }
}

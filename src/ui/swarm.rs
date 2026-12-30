//! Swarm owns remote readings. Background sampling is a separate opt-in.
//! Remote processes never enter the local process table or Byte’s journal.
mod browser;
mod containers;
mod detail;
mod editor;
mod list;
mod overview;
#[cfg(test)]
mod tests;
mod trees;

use super::{Pane, chart, format as fmt, glyph::Glyph, reader::Reader, style::*};
use crate::{
    history::{History, Metric, percent},
    swarm::{
        Failure, Monitor, Platform, Reading, Status, Watch, aggregate,
        config::{self, Host},
        fleets, history_time,
    },
    telemetry::{Sample, host::HostSample},
};
use eframe::egui::*;
use std::time::{Duration, Instant};

const STALE: Duration = Duration::from_secs(7);

pub(super) enum Action {
    None,
    Manage,
    Report,
    Agents,
    Fleets,
    Trees,
    Inspect(usize),
    Pane(Pane),
}

fn search_id() -> Id {
    Id::unique("swarm-filter")
}
fn address_id() -> Id {
    Id::unique("swarm-address")
}
fn name_id() -> Id {
    Id::unique("swarm-name")
}

pub(super) fn typing(m: &Memory) -> bool {
    [search_id(), address_id(), name_id()]
        .into_iter()
        .any(|id| m.has_focus(id) || m.had_focus_last_frame(id))
}
pub(super) fn surrender(m: &mut Memory) {
    for id in [search_id(), address_id(), name_id()] {
        m.surrender_focus(id);
    }
}

pub(super) fn pill(
    ui: &Ui,
    r: Rect,
    label: &str,
    glyph: Glyph,
    color: Color32,
    hint: &str,
) -> bool {
    let pal = palette(ui.ctx());
    let res = click(ui, r, ("swarm-action", label));
    let hot = res.has_focus() || res.hovered();
    let p = ui.painter();
    field(
        p,
        r,
        if hot { color } else { pal.edge },
        if hot {
            blend(pal.panel, color, 0.15)
        } else {
            pal.raised
        },
    );
    let fg = if hot { pal.bright } else { pal.text };
    if r.width() < 80. {
        center(p, r.center().x, r.center().y, label, sans(13.), fg);
    } else {
        glyph.paint(p, pos2(r.left() + 18., r.center().y), 17., color);
        left(p, r.left() + 34., r.center().y, label, sans(13.), fg);
    }
    res.on_hover_text(hint).clicked()
}

fn sample(data: Reading) -> Sample {
    let mut out = Sample::default();
    let host = &mut out.host;
    if let Some(cpu) = data.cpu {
        host.cpu_valid = true;
        host.cpu_pct = cpu;
    }
    if let Some([used, total]) = data.memory {
        host.memory.used = used;
        host.memory.total = total;
    }
    if let Some([down, up]) = data.network {
        host.network.valid = true;
        host.network.down_bps = down;
        host.network.up_bps = up;
    }
    if let Some([read, write]) = data.disk {
        host.disk.valid = true;
        host.disk.read_bps = read;
        host.disk.write_bps = write;
    }
    out
}

struct Peer {
    // A viewer may keep a detail open across host edits. Slot, CPU and
    // label aren't identities. This in-memory number carries no login data.
    viewer_id: u64,
    watch: Watch,
    status: Status,
    history: History,
    held: bool,
    stream: aggregate::Stream,
    model: Option<std::sync::Arc<str>>,
    stale_after: Duration,
}
impl Peer {
    fn new(host: Host) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Self {
            viewer_id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            watch: Watch::new(host),
            status: Status::Connecting,
            history: History::default(),
            held: false,
            stream: aggregate::Stream::default(),
            model: None,
            stale_after: STALE,
        }
    }
    fn restart(&mut self) {
        self.stream.clear();
        self.watch = Watch::new(self.watch.host.clone());
        self.status = Status::Connecting;
        self.held = false;
    }
    fn activate(&mut self, stamp: Instant) {
        // Authentication and trust failures require a deliberate retry.
        if !self.held && !matches!(self.status, Status::Trouble(_, None)) {
            if matches!(self.status, Status::Live(..)) {
                // Break the trace on resume. A paused chart keeps its last value.
                self.history.push(stamp, &Sample::default());
            }
            self.restart();
        }
    }
    // A covered window can receive a disconnect and a fresh reading in
    // one batch. Let the caller invalidate any old detail reader in between.
    fn receive(&mut self) -> bool {
        let mut disconnected = false;
        for (stamp, status) in self.watch.take() {
            disconnected |= matches!(status, Status::Trouble(..) | Status::Connecting);
            if let Some(model) = self.watch.model() {
                self.model = Some(model);
            }
            self.record(stamp, status);
        }
        disconnected
    }
    fn record(&mut self, stamp: Instant, incoming: Status) {
        if incoming == self.status {
            return;
        }
        match incoming {
            Status::Live(_, reading) => {
                self.stream.push(stamp, reading);
                self.history.push(stamp, &sample(reading));
            }
            _ if matches!(self.status, Status::Live(..)) => {
                self.history.push(stamp, &Sample::default());
                if matches!(incoming, Status::Measuring) {
                    self.stream.interrupt();
                    // A late response is a hole in the chart.
                    // Keep the timestamped row in place until its stale limit.
                    return;
                }
            }
            _ => (),
        }
        if !matches!(incoming, Status::Live(..)) {
            self.stream.clear();
        }
        self.status = incoming;
    }
    fn data(&self, now: Instant, paused: bool) -> Option<Reading> {
        if let Status::Live(at, data) = self.status
            && !self.held
            && (paused || now.saturating_duration_since(at) < self.stale_after)
        {
            Some(data)
        } else {
            None
        }
    }
    fn state(&self, now: Instant, paused: bool) -> (&'static str, Tone) {
        if self.held {
            return ("Disconnected", Tone::Neutral);
        }
        if paused && !matches!(self.status, Status::Trouble(..)) {
            return ("Paused", Tone::Warning);
        }
        match self.status {
            Status::Connecting => ("Connecting", Tone::Neutral),
            Status::Measuring => ("Sampling", Tone::Info),
            Status::Live(at, _) if now.saturating_duration_since(at) >= self.stale_after => {
                ("Delayed", Tone::Warning)
            }
            Status::Live(..) => ("Live", Tone::Live),
            Status::Trouble(e, _) => (
                e.title(),
                if matches!(
                    e,
                    Failure::ChangedKey | Failure::CheckKey | Failure::Agent | Failure::Login
                ) {
                    Tone::Error
                } else {
                    Tone::Warning
                },
            ),
        }
    }
    fn hint(&self, paused: bool) -> String {
        if self.held {
            return "Disconnected for this session. Choose Connect to resume.".into();
        }
        if paused {
            return if let Status::Trouble(error, _) = self.status {
                format!("Paused. {}", error.advice())
            } else if matches!(self.status, Status::Live(..)) {
                "SSH stopped. Values are frozen until sampling resumes.".into()
            } else {
                "SSH stopped. Resume to connect.".into()
            };
        }
        match self.status {
            Status::Connecting => "Waiting for SSH. Your key manager may ask for approval.".into(),
            Status::Measuring => "Waiting for two consecutive readings.".into(),
            Status::Live(at, data) => {
                let source = match data.platform {
                    Platform::Mac => "macOS · System counters over SSH.",
                    Platform::Windows => "Windows · Host performance counters via WSL.",
                    Platform::Linux => "Linux · Host counters from /proc and /sys.",
                    Platform::LinuxGroup => {
                        "Linux · CPU, memory and disk use the visible cgroup v2 counters."
                    }
                };
                let context = if self.watch.nested {
                    " Guest excluded from Swarm totals."
                } else {
                    ""
                };
                let age = at.elapsed();
                if age >= self.stale_after {
                    format!(
                        "Delayed. Last sample {}s ago. {source}{context}",
                        age.as_secs()
                    )
                } else {
                    format!("{source}{context} Last sample {}s ago.", age.as_secs())
                }
            }
            Status::Trouble(e, Some(next)) => format!(
                "{} Retrying in {}s.",
                e.advice(),
                next.saturating_duration_since(Instant::now()).as_secs() + 1
            ),
            Status::Trouble(e, None) => e.advice().into(),
        }
    }
}

pub(super) struct View {
    pub sink: crate::archive::Sink,
    persist: bool,
    revision: Option<config::Revision>,
    last_check: Instant,
    pub background: bool,
    pub local_containers: bool,
    pub wsl_running: bool,
    container_detail: containers::Panel,
    pub mirrored: bool,
    pub exploring: bool,
    pub sharing: bool,
    monitor: Monitor,
    peers: Vec<Peer>,
    local: Reading,
    chip: String,
    error: Option<&'static str>,
    form: editor::Form,
    filter: String,
    focus_search: bool,
    selected: Option<usize>,
    scroll_to: bool,
    order: Vec<usize>,
    column: list::Column,
    descending: bool,
    active: bool,
    trees_enabled: bool,
    paused: bool,
    visible: bool,
    enabled: bool,
    changed: bool,
    board: overview::Board,
    fleet_reports: Reader<bool>,
    pub show_fleets: bool,
}

impl View {
    pub fn new(interactive: bool) -> Self {
        // Captures and in-memory fixtures never load names, save changes or
        // start SSH. This includes exports that omit the --private flag.
        let revision = if interactive {
            config::revision()
        } else {
            None
        };
        let result = if interactive {
            config::load()
        } else {
            Ok(Vec::new())
        };
        let error = result.as_ref().err().copied();
        let peers = result
            .unwrap_or_default()
            .into_iter()
            .map(Peer::new)
            .collect();
        Self {
            sink: crate::archive::Sink::default(),
            persist: interactive,
            revision,
            last_check: Instant::now(),
            background: false,
            local_containers: false,
            wsl_running: false,
            container_detail: containers::Panel::default(),
            mirrored: false,
            exploring: false,
            sharing: false,
            monitor: Monitor::default(),
            peers,
            local: Reading::default(),
            chip: String::new(),
            error,
            form: editor::Form::default(),
            filter: String::new(),
            focus_search: false,
            selected: None,
            scroll_to: false,
            order: vec![],
            column: list::Column::default(),
            descending: false,
            active: false,
            trees_enabled: false,
            paused: false,
            visible: false,
            enabled: false,
            // Classify nested guests on first sync, even when paused.
            changed: true,
            board: overview::Board::default(),
            fleet_reports: Reader::default(),
            show_fleets: false,
        }
    }

    pub fn monitoring_in_background(&self) -> bool {
        self.background && self.active && !self.visible && self.peers.iter().any(|p| !p.held)
    }

    /// Pick up CLI edits on normal app wakes, including while covered.
    /// Avoid a timer just for settings and keep hit targets still mid-click.
    pub fn reload_if_changed(&mut self, ctx: &Context) -> bool {
        if !self.persist
            || self.last_check.elapsed() < Duration::from_secs(1)
            || ctx.input(|i| i.pointer.any_down() || i.pointer.any_released())
        {
            return false;
        }
        self.last_check = Instant::now();
        let revision = config::revision();
        if revision == self.revision {
            return false;
        }
        self.revision = revision;
        let saved = config::load();
        self.error = saved.as_ref().err().copied();
        self.replace_hosts(saved.unwrap_or_default())
    }

    fn replace_hosts(&mut self, saved: Vec<Host>) -> bool {
        let old = self.hosts();
        if old == saved {
            return false;
        }
        // Per-host display choices do not move slots. Keep the open detail,
        // SSH stream and chart history while accepting a CLI opt-in or revocation.
        if saved.len() == old.len()
            && old.iter().zip(&saved).all(|(a, b)| {
                a.address() == b.address() && a.label() == b.label() && a.source == b.source
            })
        {
            for (p, h) in self.peers.iter_mut().zip(saved) {
                p.watch.host.containers = h.containers;
            }
            return false;
        }
        self.form.reconcile(&old, &saved);
        let mut previous = std::mem::take(&mut self.peers);
        for host in saved {
            // Keep existing graphs, declined prompts, disconnected state
            // and active SSH sessions when another row changes.
            let peer = if let Some(i) = previous.iter().position(|p| {
                p.watch.host.address() == host.address() && p.watch.host.source == host.source
            }) {
                let mut peer = previous.swap_remove(i);
                peer.watch.host = host;
                peer
            } else {
                Peer::new(host)
            };
            self.peers.push(peer);
        }
        self.selected = None;
        self.order.clear();
        self.scroll_to = false;
        self.board.reset_sources();
        self.changed = true;
        true
    }
    pub fn save_monitoring(
        &self,
        previous: (crate::archive::Mode, bool),
        mode: crate::archive::Mode,
    ) -> Result<(), &'static str> {
        if self.persist {
            super::Preferences::save_monitoring(previous, mode, self.background)?;
        }
        Ok(())
    }
    pub fn stop(&mut self) {
        self.container_detail.stop();
        self.monitor.stop();
    }

    pub fn record_intervals(
        &mut self,
        batch: std::collections::VecDeque<(Instant, Option<Reading>)>,
    ) {
        for (at, row) in batch {
            self.board.consume(at, row);
        }
    }
    pub fn record_local(&mut self, host: &HostSample, ready: bool) {
        self.local = Reading::from(host);
        self.board.record(host, ready);
        if !ready {
            self.local.cpu = None;
            self.local.disk = None;
            self.local.network = None;
        }
        if self.chip != host.cpu_name {
            self.chip.clone_from(&host.cpu_name);
        }
    }

    fn local_data(&self, status: &str) -> Option<Reading> {
        matches!(status, "LIVE" | "PAUSED").then_some(self.local)
    }

    pub fn sync(
        &mut self,
        ctx: &Context,
        visible: bool,
        paused: bool,
        millis: u64,
        detail: Option<usize>,
    ) {
        // The selected pane continues monitoring while the window is covered,
        // just like the dashboard. Use the same sleep-inclusive history clock.
        let enabled = visible || self.background;
        let active = enabled && !paused;
        if !visible && self.visible && self.combined() {
            self.leave_combined();
        }
        if !enabled && self.enabled {
            self.board = overview::Board::default();
            for peer in &mut self.peers {
                peer.history = History::default();
                peer.stream.clear();
                if !matches!(peer.status, Status::Trouble(_, None)) {
                    peer.watch = Watch::new(peer.watch.host.clone());
                    peer.status = Status::Connecting;
                }
            }
        }
        if active != self.active {
            if active {
                for peer in &mut self.peers {
                    peer.activate(history_time());
                }
            } else if enabled {
                // Pausing cannot resurrect readings already marked delayed.
                for peer in &mut self.peers {
                    if matches!(peer.status, Status::Live(at, _) if at.elapsed() >= peer.stale_after)
                    {
                        peer.history.push(history_time(), &Sample::default());
                        peer.status = Status::Measuring;
                    }
                }
            }
            self.active = active;
            self.changed = true;
        }
        self.visible = visible;
        self.enabled = enabled;
        self.paused = paused;
        if self.changed {
            for i in 0..self.peers.len() {
                self.peers[i].watch.nested = self.peers[i]
                    .watch
                    .host
                    .nested_in(self.peers.iter().map(|p| &p.watch.host));
            }
        }
        let mut changed_query = false;
        let period = Duration::from_millis(millis);
        let repaint = visible && active && ctx.input(|i| i.viewport().visible() != Some(false));
        for (i, peer) in self.peers.iter_mut().enumerate() {
            peer.stale_after = aggregate::freshness(period);
            changed_query |= peer.watch.configure(
                millis,
                repaint,
                (repaint || (self.mirrored && (visible || self.exploring) && active))
                    && !peer.held
                    && (detail == Some(i) || (self.board.ranking_enabled && !peer.watch.nested)),
            );
        }
        if std::mem::take(&mut self.changed) && self.persist {
            let desired = if active {
                self.peers
                    .iter()
                    .filter(|p| !p.held)
                    .map(|p| {
                        let mut watch = p.watch.clone();
                        watch.sink = self.sink.clone();
                        watch
                    })
                    .collect()
            } else {
                Vec::new()
            };
            self.monitor.set(ctx, desired);
        }
        if changed_query && active && self.persist {
            self.monitor.wake();
        }
        if active && !self.peers.is_empty() {
            for peer in &mut self.peers {
                if !peer.held && peer.receive() {
                    self.container_detail.disconnected(&peer.watch.host);
                }
            }
            if repaint {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        }
        if active {
            if let Some(delay) = self.board.advance(&self.peers, period)
                && repaint
            {
                ctx.request_repaint_after(delay);
            }
        } else {
            self.board.suspend();
            if paused {
                self.board.consume(history_time(), None);
            }
        }
    }

    fn retry(&mut self, index: usize) {
        self.peers[index].restart();
        self.changed = true;
    }
    fn disconnect(&mut self, index: usize) {
        let peer = &mut self.peers[index];
        peer.restart();
        peer.held = true;
        peer.history = History::default();
        self.changed = true;
    }
    pub fn focus(&mut self) {
        self.focus_search = true;
    }
    pub fn clear_filter(&mut self) -> bool {
        let was = !self.filter.is_empty();
        self.filter.clear();
        self.selected = None;
        was
    }
    pub fn navigate(&mut self, delta: isize) {
        let current = self
            .selected
            .and_then(|i| self.order.iter().position(|&v| v == i));
        let next = current
            .map(|i| i.saturating_add_signed(delta))
            .unwrap_or(0)
            .min(self.order.len().saturating_sub(1));
        self.selected = self.order.get(next).copied();
        self.scroll_to = true;
    }
    pub fn selection(&self) -> Option<usize> {
        self.selected.filter(|i| self.order.contains(i))
    }
    fn hosts(&self) -> Vec<Host> {
        self.peers.iter().map(|p| p.watch.host.clone()).collect()
    }
    fn save(&self, proposed: &[Host]) -> Result<(), &'static str> {
        if let Some(e) = self.error {
            return Err(e);
        }
        if self.persist {
            config::save(&self.hosts(), proposed)
        } else {
            Ok(())
        }
    }
}

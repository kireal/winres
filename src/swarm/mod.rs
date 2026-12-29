//! Host measurements, optional visible rankings and sparse, explicitly
//! enabled process history share the same paced SSH connection.
pub mod aggregate;
pub mod config;
pub(crate) mod containers;
pub mod fleets;
#[cfg(test)]
mod linux_tests;
mod protocol;
mod ssh;

use crate::telemetry::host::HostSample;
use config::Host;
use eframe::egui;
use ssh::Session;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Linux,
    LinuxGroup,
    #[default]
    Windows,
}

impl Platform {
    pub fn label(self) -> &'static str {
        match self {
            Self::Mac => "macOS",
            Self::Linux | Self::LinuxGroup => "Linux",
            Self::Windows => "Windows",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TopProcess {
    pub pid: u32,
    pub name: String,
    pub cpu: f32,
    pub rss: u64,
}

impl TopProcess {
    pub fn local(host: &HostSample) -> Vec<Self> {
        // Reuse the local process sample. Only clone the five names that
        // could appear in the ranking, even on a machine with many tasks.
        let mut tasks: Vec<_> = host
            .processes
            .iter()
            .filter(|p| p.rates_valid && p.cpu_pct.is_finite())
            .collect();
        let by_load = |a: &&crate::telemetry::host::ProcessSample,
                       b: &&crate::telemetry::host::ProcessSample| {
            b.cpu_pct
                .total_cmp(&a.cpu_pct)
                .then_with(|| b.memory.cmp(&a.memory))
                .then_with(|| a.pid.cmp(&b.pid))
        };
        if tasks.len() > 5 {
            tasks.select_nth_unstable_by(5, by_load);
            tasks.truncate(5);
        }
        tasks
            .into_iter()
            .map(|p| TopProcess {
                pid: p.pid,
                name: p.name.clone(),
                cpu: p.cpu_pct,
                rss: p.memory,
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Query {
    period: Duration,
    detail: Option<u64>,
    tree: Option<u64>,
    archive: bool,
}

impl Default for Query {
    fn default() -> Self {
        Self {
            period: Duration::from_secs(2),
            detail: None,
            tree: None,
            archive: false,
        }
    }
}

type Ranking = (u64, Arc<[TopProcess]>);
type Tree = Result<Arc<crate::process::tree::Forest>, ()>;
type TreeReply = (u64, Tree);

/// Host or scoped utilization, RAM (used, total), disk (read, write)
/// and network (in, out). Sizes in bytes and rates in bytes per second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub platform: Platform,
    /// Logical CPU capacity, including fractional container quotas.
    pub capacity: Option<f32>,
    /// Available and total bytes on the host's system volume.
    pub system_space: Option<[u64; 2]>,
    pub cpu: Option<f32>,
    pub memory: Option<[u64; 2]>,
    pub disk: Option<[u64; 2]>,
    pub network: Option<[u64; 2]>,
}

impl From<&HostSample> for Reading {
    fn from(h: &HostSample) -> Self {
        Self {
            platform: Platform::Windows,
            system_space: crate::platform::system_volume().and_then(|drive| {
                h.disk
                    .drives
                    .iter()
                    .find(|d| d.total > 0 && d.name.eq_ignore_ascii_case(drive))
                    .map(|d| [d.total.saturating_sub(d.used), d.total])
            }),
            capacity: (!h.cores.is_empty())
                .then_some(h.cores.len() as f32)
                .or_else(|| (h.physical_cores > 0).then_some(h.physical_cores as f32)),
            cpu: h.cpu_valid.then_some(h.cpu_pct),
            memory: (h.memory.total > 0).then_some([h.memory.used, h.memory.total]),
            disk: h.disk.valid.then_some([h.disk.read_bps, h.disk.write_bps]),
            network: h
                .network
                .valid
                .then_some([h.network.down_bps, h.network.up_bps]),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Agent,
    ChangedKey,
    CheckKey,
    Client,
    Config,
    Format,
    Login,
    Offline,
    Refused,
    Resolve,
    Sampler,
    Windows,
    Slow,
    Timeout,
    Unsupported,
}
impl Failure {
    pub fn title(self) -> &'static str {
        match self {
            Self::Agent => "Key locked",
            Self::ChangedKey => "Key changed",
            Self::CheckKey => "Verify key",
            Self::Client => "SSH error",
            Self::Config => "SSH config",
            Self::Format => "Unreadable",
            Self::Login => "Login failed",
            Self::Offline => "Offline",
            Self::Refused => "SSH refused",
            Self::Resolve => "No address",
            Self::Sampler => "Sampler failed",
            Self::Windows => "WSL unavailable",
            Self::Slow => "Slow link",
            Self::Timeout => "No response",
            Self::Unsupported => "Unsupported",
        }
    }
    pub fn advice(self) -> &'static str {
        match self {
            Self::Agent => "The SSH agent declined. Unlock or approve the key, then retry.",
            Self::ChangedKey => {
                "The host key changed. Verify the machine’s identity before reconnecting."
            }
            Self::CheckKey => "Verify the host’s SSH fingerprint in a terminal first, then retry.",
            Self::Client => "Could not start or communicate with the system SSH client.",
            Self::Config => "Check the SSH configuration and its permissions in a terminal.",
            Self::Format => "Unexpected sampler output. Check that SSH opens a standard shell.",
            Self::Login => "Check the login name, SSH key and SSH server permissions.",
            Self::Offline => "Check sleep, the network, VPN and firewall settings.",
            Self::Refused => "Check Remote Login on macOS or the SSH service on Linux.",
            Self::Resolve => "Check the SSH alias, DNS name or VPN connection.",
            Self::Windows => {
                "Check the WSL SSH alias, Windows interop, /mnt/c and Windows performance counters."
            }
            Self::Sampler => {
                "The Mac could not verify or run the temporary sampler. Check the host’s execution policy."
            }
            Self::Slow => "No consecutive readings. Check the network or VPN, then retry.",
            Self::Timeout => "The host did not start sampling. Check the SSH agent and try again.",
            Self::Unsupported => "Use macOS 13 or later, or Linux with /proc, awk, timeout and dd.",
        }
    }
    fn automatic(self) -> bool {
        matches!(self, Self::Offline | Self::Refused | Self::Resolve)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Status {
    #[default]
    Connecting,
    Measuring,
    Live(Instant, Reading),
    Trouble(Failure, Option<Instant>),
}

/// Use the same Windows monotonic timeline for local samples and Swarm.
pub(crate) fn history_time() -> Instant {
    Instant::now()
}

#[derive(Default)]
struct Inbox {
    latest: Status,
    pending: VecDeque<(Instant, Status)>,
    query: Query,
    generation: u64,
    repaint: bool,
    processes: Option<Arc<[TopProcess]>>,
    tree: Option<Tree>,
    model: Option<Arc<str>>,
}

impl Inbox {
    fn push(&mut self, at: Instant, status: Status) -> bool {
        if status == self.latest {
            return false;
        }
        self.latest = status;
        // A covered window can go without UI frames for minutes. Keep at
        // most an hour and cap state transitions as well as the history.
        const SPAN: Duration = Duration::from_secs(crate::history::MAX_SECONDS);
        const MAX_EVENTS: usize = crate::history::MAX_SECONDS as usize * 2 + 2;
        while self
            .pending
            .front()
            .is_some_and(|(t, _)| at.saturating_duration_since(*t) > SPAN)
            || self.pending.len() >= MAX_EVENTS
        {
            self.pending.pop_front();
        }
        self.pending.push_back((at, status));
        true
    }
}

#[derive(Clone)]
pub struct Watch {
    pub host: Host,
    pub nested: bool,
    state: Arc<Mutex<Inbox>>,
    pub sink: crate::archive::Sink,
}
impl Watch {
    pub fn new(host: Host) -> Self {
        Self {
            host,
            nested: false,
            state: Arc::default(),
            sink: crate::archive::Sink::default(),
        }
    }
    fn inbox(&self) -> std::sync::MutexGuard<'_, Inbox> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn status(&self) -> Status {
        self.inbox().latest
    }
    pub fn configure(&self, millis: u64, repaint: bool, inspect: bool) -> bool {
        let mut inbox = self.inbox();
        // This PC drains buffered readings on its own cadence. Only a
        // visible Swarm needs a new frame for each remote update.
        inbox.repaint = repaint;
        let previous = inbox.query;
        inbox.query.period = Duration::from_millis(millis.clamp(500, 5000));
        if inspect != previous.detail.is_some() {
            inbox.generation = inbox.generation.wrapping_add(1);
            inbox.query.detail = inspect.then_some(inbox.generation);
            inbox.processes = None;
        }
        inbox.query != previous
    }
    // A separate generation prevents a late tree response from populating a
    // new view, even when the ordinary ranking was enabled the entire time.
    pub fn request_tree(&self, enabled: bool) -> bool {
        let mut inbox = self.inbox();
        if inbox.query.tree.is_some() == enabled {
            return false;
        }
        inbox.generation = inbox.generation.wrapping_add(1);
        inbox.query.tree = enabled.then_some(inbox.generation);
        inbox.tree = None;
        true
    }
    pub fn tree(&self) -> Option<Tree> {
        self.inbox().tree.clone()
    }
    pub fn processes(&self) -> Option<Arc<[TopProcess]>> {
        self.inbox().processes.clone()
    }
    pub fn model(&self) -> Option<Arc<str>> {
        self.inbox().model.clone()
    }
    pub(crate) fn take(&self) -> VecDeque<(Instant, Status)> {
        std::mem::take(&mut self.inbox().pending)
    }
    fn publish(&self, status: Status, ctx: &egui::Context) {
        self.publish_frame(status, None, None, ctx);
    }
    fn publish_frame(
        &self,
        status: Status,
        ranking: Option<Ranking>,
        tree: Option<TreeReply>,
        ctx: &egui::Context,
    ) {
        let mut inbox = self.inbox();
        // Drop a late response even if the same host was just reopened.
        if !matches!(status, Status::Live(..)) || inbox.query.detail.is_none() {
            inbox.processes = None;
        } else if let Some((id, list)) = ranking
            && inbox.query.detail == Some(id)
        {
            // Keep the most recent visible scan across cheap summary ticks.
            inbox.processes = Some(list);
        }
        if !matches!(status, Status::Live(..)) || inbox.query.tree.is_none() {
            inbox.tree = None;
        } else if let Some((generation, data)) = tree
            && inbox.query.tree == Some(generation)
        {
            inbox.tree = Some(data);
        }
        let changed = inbox.push(history_time(), status) && inbox.repaint;
        drop(inbox);
        if changed {
            ctx.request_repaint();
        }
    }
    #[cfg(test)]
    pub(crate) fn send_test_status(&self, status: Status) {
        self.publish(status, &egui::Context::default());
    }
    #[cfg(test)]
    pub(crate) fn send_test_tree(&self, status: Status, text: &str) -> bool {
        let generation = self.inbox().query.tree;
        let Some(id) = generation else {
            return false;
        };
        self.publish_frame(
            status,
            None,
            Some((id, protocol::tree(text).map(Arc::new))),
            &egui::Context::default(),
        );
        true
    }
    #[cfg(test)]
    pub(crate) fn send_test_ranking(&self, status: Status, row: TopProcess) {
        let generation = self.inbox().query.detail.unwrap();
        self.publish_frame(
            status,
            Some((generation, vec![row].into())),
            None,
            &egui::Context::default(),
        );
    }
    fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }
}

fn reconnect_delay(attempt: u8) -> Duration {
    Duration::from_secs((5_u64 << attempt.min(4)).min(60))
}

struct Slot {
    watch: Watch,
    session: Option<Session>,
    retries: u8,
    track: crate::archive::Track,
}
impl Slot {
    fn new(watch: Watch) -> Self {
        Self {
            track: watch.sink.remote(&watch.host, watch.nested),
            watch,
            session: None,
            retries: 0,
        }
    }
    fn fail(&mut self, now: Instant, failure: Failure, ctx: &egui::Context) {
        self.session = None;
        self.track.pause(failure.title());
        let next = failure
            .automatic()
            .then(|| now + reconnect_delay(self.retries));
        self.retries = self.retries.saturating_add(1);
        self.watch.publish(Status::Trouble(failure, next), ctx);
    }
    fn poll(&mut self, now: Instant, ctx: &egui::Context) {
        if self.session.is_none() {
            if let Status::Trouble(_, next) = self.watch.status()
                && next.is_none_or(|at| now < at)
            {
                return;
            }
            self.watch.publish(Status::Connecting, ctx);
            match Session::connect(&self.watch.host) {
                Ok(session) => self.session = Some(session),
                Err(e) => {
                    self.fail(now, e, ctx);
                    return;
                }
            }
        }
        let session = self.session.as_mut().unwrap();
        let mut query = self.watch.inbox().query;
        query.archive = self.track.processes();
        session.configure(query);
        let last_frame = session.last_frame();
        match session.poll(now) {
            Err(e) => self.fail(now, e, ctx),
            Ok(Some(sample)) => {
                self.retries = 0;
                self.track.record(
                    sample,
                    query.period.as_millis() as u64,
                    session.take_digest(),
                );
                self.watch.publish_frame(
                    Status::Live(now, sample),
                    session.take_ranking(),
                    session.take_tree(),
                    ctx,
                );
            }
            Ok(None) if last_frame != session.last_frame() => {
                if last_frame.is_none() {
                    let model = session.take_model();
                    self.track.model(model.clone());
                    self.watch.inbox().model = model;
                } else {
                    self.track.pause("delayed");
                }
                self.track.baseline();
                self.watch.publish(Status::Measuring, ctx)
            }
            _ => (),
        }
    }
}

fn sync_slots(slots: &mut Vec<Slot>, desired: Vec<Watch>) {
    slots.retain(|s| desired.iter().any(|w| w.same(&s.watch)));
    for w in desired {
        if let Some(slot) = slots.iter_mut().find(|s| s.watch.same(&w)) {
            if slot.watch.nested != w.nested {
                slot.track.pause("scope changed");
                slot.track = w.sink.remote(&w.host, w.nested);
                slot.track.model(w.model());
                slot.watch.nested = w.nested;
            }
            if slot.watch.host != w.host {
                slot.track.rename(w.host.name());
                slot.watch.host = w.host;
            }
        } else {
            slots.push(Slot::new(w));
        }
    }
}

fn run(rx: mpsc::Receiver<Vec<Watch>>, ctx: egui::Context) {
    let mut slots: Vec<Slot> = Vec::new();
    let mut clock = Instant::now();
    loop {
        let msg = if slots.is_empty() {
            rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        } else {
            let now = Instant::now();
            let wait = slots
                .iter()
                .filter_map(|s| s.session.as_ref().map(|session| session.wake_in(now)))
                .fold(Duration::from_secs(1), Duration::min);
            rx.recv_timeout(wait)
        };
        match msg {
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(mut requested) => {
                // Only the latest selection matters after rapid tab changes.
                while let Ok(next) = rx.try_recv() {
                    requested = next;
                }
                sync_slots(&mut slots, requested);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => (),
        }
        let checked = Instant::now();
        let slept =
            checked.saturating_duration_since(clock).as_secs_f32() > crate::history::MAX_INTERVAL;
        clock = checked;
        for slot in &mut slots {
            if slept && slot.session.take().is_some() {
                slot.track.pause("asleep");
                slot.watch.publish(Status::Connecting, &ctx);
            }
            slot.poll(Instant::now(), &ctx);
        }
    }
}

#[derive(Default)]
pub struct Monitor {
    worker: Option<thread::JoinHandle<()>>,
    tx: Option<mpsc::Sender<Vec<Watch>>>,
    current: Vec<Watch>,
}

impl Monitor {
    pub fn wake(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(self.current.clone());
        }
    }
    pub fn set(&mut self, ctx: &egui::Context, watches: Vec<Watch>) {
        if self.current.len() == watches.len()
            && self
                .current
                .iter()
                .zip(&watches)
                .all(|(a, b)| a.same(b) && a.host == b.host && a.nested == b.nested)
            && self.worker.as_ref().is_none_or(|w| !w.is_finished())
        {
            return;
        }
        if self.tx.is_none() && !watches.is_empty() {
            let (tx, rx) = mpsc::channel();
            let context = ctx.clone();
            if let Ok(handle) = thread::Builder::new()
                .name("WinRes Swarm".into())
                .spawn(move || run(rx, context))
            {
                self.worker = Some(handle);
                self.tx = Some(tx);
            }
        }
        if !self
            .tx
            .as_ref()
            .is_some_and(|tx| tx.send(watches.clone()).is_ok())
        {
            for w in &watches {
                w.publish(Status::Trouble(Failure::Client, None), ctx);
            }
            self.stop();
        }
        self.current = watches;
    }
    pub fn stop(&mut self) {
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.current.clear();
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordinary_network_issues_back_off_but_keys_never_retry_automatically() {
        let ctx = egui::Context::default();
        let mut slot = Slot::new(Watch::new(Host::new("studio.local", "").unwrap()));
        let now = Instant::now();
        for seconds in [5, 10, 20, 40, 60, 60] {
            slot.fail(now, Failure::Offline, &ctx);
            assert_eq!(
                slot.watch.status(),
                Status::Trouble(Failure::Offline, Some(now + Duration::from_secs(seconds)))
            );
        }
        for problem in [
            Failure::Agent,
            Failure::ChangedKey,
            Failure::CheckKey,
            Failure::Login,
            Failure::Format,
            Failure::Timeout,
            Failure::Slow,
        ] {
            slot.fail(now, problem, &ctx);
            assert_eq!(slot.watch.status(), Status::Trouble(problem, None));
        }
    }
    #[test]
    fn late_results_cannot_reach_a_new_host_or_retry() {
        let a = Watch::new(Host::new("studio.local", "").unwrap());
        let b = Watch::new(Host::new("laptop.local", "").unwrap());
        let retry = Watch::new(a.host.clone());
        let mut slots = Vec::new();
        sync_slots(&mut slots, vec![a.clone(), b.clone()]);
        slots[1].retries = 1;
        sync_slots(&mut slots, vec![retry.clone(), b.clone()]);
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[0].retries, 1);
        a.publish(Status::Measuring, &egui::Context::default());
        assert_eq!(retry.status(), Status::Connecting);
        sync_slots(&mut slots, vec![]);
        assert!(slots.is_empty());
    }
    #[test]
    fn background_updates_are_limited_by_time_and_count() {
        let mut inbox = Inbox::default();
        let start = Instant::now();
        for i in 0..9000 {
            let at = start + Duration::from_millis(i);
            let status = Status::Live(at, Reading::default());
            assert!(inbox.push(at, status));
            assert!(!inbox.push(at, status));
        }
        assert_eq!(
            inbox.pending.len(),
            crate::history::MAX_SECONDS as usize * 2 + 2
        );
        inbox.push(start + Duration::from_secs(3700), Status::Connecting);
        assert_eq!(inbox.pending.len(), 1);
    }

    #[test]
    fn host_summary_preserves_unavailable_fields() {
        let mut h = HostSample::default();
        assert_eq!(Reading::from(&h), Reading::default());
        h.cpu_valid = true;
        h.network.valid = true;
        assert_eq!(Reading::from(&h).network, Some([0, 0]));
        assert_eq!(Reading::from(&h).cpu, Some(0.));
    }
}

#[cfg(test)]
mod rankings {
    use super::*;
    #[test]
    fn background_samples_are_buffered_without_requesting_an_extra_frame() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let ctx = egui::Context::default();
        let count = Arc::new(AtomicUsize::new(0));
        let n = count.clone();
        ctx.set_request_repaint_callback(move |_| {
            n.fetch_add(1, Ordering::Relaxed);
        });
        let watch = Watch::new(Host::new("test", "").unwrap());
        watch.configure(500, false, false);
        // Consecutive calls to the Windows clock can return the same instant.
        // Simulate twelve polls at the configured cadence and a duplicate of each.
        let start = Instant::now();
        for n in 0..12 {
            let sample = Status::Live(start + Duration::from_millis(n * 500), Reading::default());
            watch.publish(sample, &ctx);
            watch.publish(sample, &ctx);
        }
        assert_eq!(count.load(Ordering::Relaxed), 0);
        assert_eq!(watch.take().len(), 12);
        watch.configure(500, true, false);
        watch.publish(Status::Measuring, &ctx);
        assert!(count.load(Ordering::Relaxed) > 0);
    }

    #[test]
    fn a_closed_or_disconnected_tree_drops_late_results() {
        let ctx = egui::Context::default();
        let watch = Watch::new(Host::new("office", "Office").unwrap());
        assert!(watch.request_tree(true));
        assert!(!watch.request_tree(true));
        let old = watch.inbox().query.tree.unwrap();
        let live = Status::Live(Instant::now(), Reading::default());
        let tree = Arc::new(protocol::tree("|1,0,1,-,0,agent").unwrap());
        watch.publish_frame(live, None, Some((old, Ok(tree.clone()))), &ctx);
        watch.publish_frame(live, None, None, &ctx);
        assert!(watch.tree().unwrap().is_ok());
        assert!(watch.request_tree(false));
        assert!(watch.tree().is_none());
        watch.request_tree(true);
        watch.publish_frame(live, None, Some((old, Ok(tree))), &ctx);
        assert!(watch.tree().is_none());
        let current = watch.inbox().query.tree.unwrap();
        watch.publish_frame(live, None, Some((current, Err(()))), &ctx);
        assert!(watch.tree().unwrap().is_err());
        watch.publish(Status::Measuring, &ctx);
        assert!(watch.tree().is_none());
    }

    #[test]
    fn late_process_reply_cannot_cross_view_generations() {
        let ctx = egui::Context::default();
        let watch = Watch::new(Host::new("office", "Office").unwrap());
        watch.configure(500, true, true);
        let old = watch.inbox().query.detail.unwrap();
        let tasks: Arc<[TopProcess]> = vec![TopProcess {
            pid: 4,
            name: "worker".into(),
            cpu: 12.,
            rss: 256,
        }]
        .into();
        let live = Status::Live(Instant::now(), Reading::default());
        watch.publish_frame(live, Some((old, tasks.clone())), None, &ctx);
        assert!(watch.processes().is_some());
        watch.publish_frame(live, None, None, &ctx);
        assert!(watch.processes().is_some());
        watch.configure(500, true, false);
        assert!(watch.processes().is_none());
        watch.configure(5000, true, true);
        assert_eq!(watch.inbox().query.period, Duration::from_secs(5));
        watch.publish_frame(live, Some((old, tasks)), None, &ctx);
        assert!(watch.processes().is_none());
    }
}

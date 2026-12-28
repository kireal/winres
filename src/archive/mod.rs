//! Persistent history for the local, read-only CLI. Producers never touch
//! SQLite, wait for disk I/O, or buffer a backlog of process tables.
pub mod analysis;
pub mod cli;
mod stats;
mod store;
mod summary;

use crate::{
    swarm::{Reading, TopProcess, config::Host, history_time},
    telemetry::host::HostSample,
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(crate) const DIGEST: Duration = Duration::from_millis(4900);
const MAX_INTERVAL_MS: i64 = 7_500;
const MINUTE: i64 = 60_000;
const DAY: i64 = 86_400_000;
const OK: u8 = 1;
const LOCKED: u8 = 2;
const FAILED: u8 = 3;
const CLEARING: u8 = 1;
const CLEARED: u8 = 2;
const CLEAR_FAILED: u8 = 3;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum Mode {
    #[default]
    Off,
    Load,
    Processes,
}
impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Load => "load",
            Self::Processes => "processes",
        }
    }
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "off" => Self::Off,
            "load" => Self::Load,
            "processes" => Self::Processes,
            _ => return None,
        })
    }
}

// Reserve # followed by digits for numeric selection, including leading
// zeroes. Another host can have a literal "#1" as its display name.
fn matches_host(filter: &str, id: i64, name: &str) -> bool {
    if let Some(n) = filter.strip_prefix('#')
        && !n.is_empty()
        && n.bytes().all(|c| c.is_ascii_digit())
    {
        return n.parse::<i64>() == Ok(id);
    }
    filter == name.to_lowercase()
}

fn location() -> Option<PathBuf> {
    Some(crate::support_dir().ok()?.join("History/swarm.sqlite3"))
}

pub(crate) fn local_stamp(ms: i64, date: bool) -> String {
    let Some(t) = crate::platform::timestamp(ms, true) else {
        return "—".into();
    };
    let clock = format!("{:02}:{:02}", t.wHour, t.wMinute);
    if date {
        format!("{:02}/{:02} {clock}", t.wMonth, t.wDay)
    } else {
        clock
    }
}

fn utc() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Device {
    // The stable key is hashed for matching, not anonymity. Display names
    // can include a host name or IP when no custom label was set.
    key: String,
    name: String,
    model: Option<Arc<str>>,
    nested: bool,
}
impl Device {
    fn local() -> Self {
        Self {
            key: "local".into(),
            name: "This PC".into(),
            model: None,
            nested: false,
        }
    }
    fn remote(host: &Host, nested: bool) -> Self {
        Self {
            key: host.history_key(),
            name: host.name().to_owned(),
            nested,
            model: None,
        }
    }
}

struct Observation {
    device: Arc<Device>,
    since: Instant,
    at: i64,
    span: i64,
    period: i64,
    data: Reading,
    processes: Option<Arc<[TopProcess]>>,
}

enum Message {
    Record(Observation),
    State(Arc<Device>, &'static str),
    Configure(Mode),
    Clear { boundary: Instant, at: i64 },
    Stop,
}

struct Health {
    state: AtomicU8,
    clearing: AtomicU8,
    mode: AtomicU8,
    dropped: AtomicU64,
    queued: AtomicUsize,
}

impl Health {
    fn failure(&self, e: store::Fault) {
        self.state.store(
            if e == store::Fault::Locked {
                LOCKED
            } else {
                FAILED
            },
            Ordering::Release,
        );
    }
}

#[derive(Default, Clone)]
pub struct Sink(Option<(mpsc::Sender<Message>, Arc<Health>)>);

impl Sink {
    fn mode(&self) -> Mode {
        let Some((_, h)) = &self.0 else {
            return Mode::Off;
        };
        if h.state.load(Ordering::Relaxed) >= LOCKED {
            return Mode::Off;
        }
        match h.mode.load(Ordering::Acquire) {
            1 => Mode::Load,
            2 => Mode::Processes,
            _ => Mode::Off,
        }
    }
    fn post(&self, msg: Message) {
        let Some((tx, state)) = &self.0 else { return };
        // Reserve space only for observations. Commands and disconnects
        // must always be ordered with their readings, even on a busy SSD.
        let reading = matches!(msg, Message::Record(_));
        if reading && state.queued.fetch_add(1, Ordering::Relaxed) >= 256 {
            state.queued.fetch_sub(1, Ordering::Relaxed);
            state.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        if tx.send(msg).is_err() && reading {
            state.queued.fetch_sub(1, Ordering::Relaxed);
        }
    }
    pub fn local(&self) -> Track {
        Track::new(self.clone(), Device::local())
    }
    pub fn remote(&self, host: &Host, nested: bool) -> Track {
        Track::new(self.clone(), Device::remote(host, nested))
    }
}

pub enum ClearStatus {
    Clearing,
    Cleared,
    Failed,
}

struct Worker {
    handle: thread::JoinHandle<()>,
    done: mpsc::Receiver<()>,
}

impl Worker {
    fn finish(self, budget: Duration) {
        // A slow final checkpoint must not indefinitely block the UI. On
        // timeout the writer can still finish until the process exits.
        if self.done.recv_timeout(budget).is_ok() || self.handle.is_finished() {
            let _ = self.handle.join();
        }
    }
}

pub struct Recorder {
    pub sink: Sink,
    worker: Option<Worker>,
    pub mode: Mode,
}

impl Recorder {
    pub fn new(interactive: bool, mode: Mode) -> Self {
        Self::start(if interactive { location() } else { None }, mode)
    }
    fn start(path: Option<PathBuf>, mode: Mode) -> Self {
        let Some(path) = path else {
            return Self {
                sink: Sink::default(),
                worker: None,
                mode,
            };
        };
        let (tx, rx) = mpsc::channel();
        let state = Arc::new(Health {
            state: AtomicU8::new(0),
            clearing: AtomicU8::new(0),
            mode: AtomicU8::new(mode as u8),
            dropped: AtomicU64::new(0),
            queued: AtomicUsize::new(0),
        });
        let health = state.clone();
        let (finish, done) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("WinRes history".into())
            .spawn(move || {
                store::run(path, rx, &health, mode);
                let _ = finish.send(());
            })
            .ok()
            .map(|handle| Worker { handle, done });
        if worker.is_none() {
            state.state.store(FAILED, Ordering::Release);
        }
        Self {
            sink: Sink(Some((tx, state))),
            worker,
            mode,
        }
    }

    pub fn problem(&self) -> Option<&'static str> {
        let (_, s) = self.sink.0.as_ref()?;
        match s.state.load(Ordering::Acquire) {
            LOCKED => Some("Another WinRes window is recording this PC."),
            FAILED => Some("History is unavailable. Check disk space and folder permissions."),
            _ if s.dropped.load(Ordering::Relaxed) > 0 => {
                Some("History missed some readings while storage was busy.")
            }
            _ => None,
        }
    }

    pub fn set(&mut self, mode: Mode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        if let Some((_, h)) = &self.sink.0 {
            h.mode.store(mode as u8, Ordering::Release);
            self.sink.post(Message::Configure(mode));
        }
    }
    pub fn clear(&self) {
        if let Some((tx, h)) = &self.sink.0 {
            h.clearing.store(CLEARING, Ordering::Release);
            if tx
                .send(Message::Clear {
                    boundary: history_time(),
                    at: utc(),
                })
                .is_err()
            {
                h.clearing.store(CLEAR_FAILED, Ordering::Release);
            }
        }
    }
    pub fn clear_status(&self) -> Option<ClearStatus> {
        let (_, health) = self.sink.0.as_ref()?;
        match health.clearing.load(Ordering::Acquire) {
            CLEARING => Some(ClearStatus::Clearing),
            CLEARED => Some(ClearStatus::Cleared),
            CLEAR_FAILED => Some(ClearStatus::Failed),
            _ => None,
        }
    }
    pub fn dismiss_clear_status(&self) {
        if let Some((_, h)) = &self.sink.0 {
            let _ = h
                .clearing
                .compare_exchange(CLEARED, 0, Ordering::Relaxed, Ordering::Relaxed);
        }
    }
    pub fn stop(&mut self) {
        if let Some(worker) = self.worker.take() {
            if let Some((tx, h)) = &self.sink.0 {
                h.mode.store(0, Ordering::Release);
                let _ = tx.send(Message::Stop);
            }
            worker.finish(Duration::from_millis(1200));
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop();
    }
}

/// One tracker per actual monitoring session. Stopping, reconnecting or
/// sleeping always breaks interval continuity, including inside a minute.
pub struct Track {
    sink: Sink,
    device: Arc<Device>,
    last: Option<(Instant, i64)>,
    digest: Option<Instant>,
    active: bool,
}

impl Track {
    fn new(sink: Sink, device: Device) -> Self {
        Self {
            sink,
            device: Arc::new(device),
            last: None,
            digest: None,
            active: false,
        }
    }
    pub fn processes(&self) -> bool {
        self.sink.mode() == Mode::Processes
    }
    pub fn rename(&mut self, name: &str) {
        Arc::make_mut(&mut self.device).name = name.into();
    }
    pub fn model(&mut self, model: Option<Arc<str>>) {
        Arc::make_mut(&mut self.device).model = model;
    }
    pub fn baseline(&mut self) {
        self.last = Some((history_time(), utc()));
    }
    pub fn pause(&mut self, reason: &'static str) {
        self.last = None;
        self.digest = None;
        if self.active && self.sink.mode() != Mode::Off {
            self.sink.post(Message::State(self.device.clone(), reason));
        }
        self.active = false;
    }
    pub fn record(&mut self, data: Reading, period: u64, processes: Option<Arc<[TopProcess]>>) {
        let mode = self.sink.mode();
        if mode == Mode::Off {
            self.last = None;
            self.active = false;
            return;
        }
        let now = history_time();
        let at = utc();
        let previous = self.last.replace((now, at));
        let span = previous.map_or(0, |(last, wall)| {
            let elapsed = now.saturating_duration_since(last).as_millis() as i64;
            let delta = at - wall;
            if (1..=MAX_INTERVAL_MS).contains(&elapsed)
                && (1..=MAX_INTERVAL_MS).contains(&delta)
                && (delta - elapsed).abs() < 2_000
            {
                delta
            } else {
                0
            }
        });
        self.sink.post(Message::Record(Observation {
            device: self.device.clone(),
            since: previous.map_or(now, |(last, _)| last),
            at,
            span,
            period: period as i64,
            data,
            processes: if mode == Mode::Processes {
                processes
            } else {
                None
            },
        }));
        self.active = true;
    }
    pub fn local(&mut self, host: &HostSample, period: u64, ready: bool) {
        if !ready {
            if self.active {
                self.pause("interrupted");
            }
            self.baseline();
            return;
        }
        if self.sink.mode() == Mode::Off {
            self.last = None;
            return;
        }
        if self.device.model.as_deref() != Some(&host.cpu_name) {
            self.model(Some(Arc::from(host.cpu_name.as_str())));
        }
        let tasks = if self.processes()
            && host.processes_valid
            && self.digest.is_none_or(|at| at.elapsed() >= DIGEST)
        {
            self.digest = Some(Instant::now());
            Some(TopProcess::local(host).into())
        } else {
            None
        };
        self.record(Reading::from(host), period, tasks);
    }
}

impl Drop for Track {
    fn drop(&mut self) {
        self.pause("disconnected");
    }
}

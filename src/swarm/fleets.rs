//! A launcher reports a whole fleet at once. This is a local observation,
//! never an SSH destination, a process lease or a recorder session.
pub mod cli;

use super::{
    Reading,
    aggregate::{MAX_SOURCES, Totals},
};
use crate::{agent_data, process::tree::Task};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_FLEETS: usize = 8;
const INPUT_LIMIT: usize = 64 * 1024;
const STORE_LIMIT: usize = MAX_FLEETS * INPUT_LIMIT;
const CLOCK_SKEW_MS: u64 = 30_000;
const INVALID: &str =
    "Cannot read private fleet reports. Check Fleets/reports.json and its permissions.";
const WRITE: &str = "Cannot save fleet reports. Check the Fleets folder permissions.";

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn valid_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name != "personal"
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn valid_label(s: &str) -> bool {
    s.trim() == s && s.chars().count() <= 48 && agent_data::valid_label(s)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Ord, PartialOrd, Hash)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Running,
    Pending,
    Interrupted,
    Failed,
    Unknown,
    Done,
    Terminated,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Pending => "Pending",
            Self::Interrupted => "Interrupted",
            Self::Failed => "Failed",
            Self::Unknown => "Unknown",
            Self::Done => "Done",
            Self::Terminated => "Terminated",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Worker {
    pub id: String,
    pub label: Option<String>,
    pub state: State,
    pub observed_ms: Option<u64>,
    pub progress_pct: Option<f32>,
    pub cpus: Option<u16>,
    pub cpu_pct: Option<f32>,
    pub used_ram_bytes: Option<u64>,
    pub total_ram_bytes: Option<u64>,
    /// Only the processes the launcher explicitly chose to report.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub processes: Option<Vec<Task>>,
}

impl Worker {
    fn validate(&self, observed_ms: u64) -> Result<(), &'static str> {
        if !(1..=64).contains(&self.id.len())
            || !self
                .id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            return Err(
                "Use a stable worker id of 1–64 ASCII letters, digits, dots, hyphens or underscores.",
            );
        }
        if self.label.as_deref().is_some_and(|s| !valid_label(s)) {
            return Err("Use a short worker label of up to 48 printable characters.");
        }
        if let Some(rows) = &self.processes {
            let mut seen = std::collections::HashSet::new();
            if rows.len() > 256 {
                return Err("Each worker may report up to 256 processes.");
            }
            for row in rows {
                row.validate()?;
                if !seen.insert(row.pid) {
                    return Err("Report each pid once per worker.");
                }
            }
        }
        if self
            .observed_ms
            .is_some_and(|ms| !(1_000_000_000_000..=observed_ms).contains(&ms))
        {
            return Err(
                "Worker observed_ms must be Unix milliseconds no later than the fleet observation.",
            );
        }
        if self.cpus == Some(0)
            || [self.cpu_pct, self.progress_pct]
                .into_iter()
                .flatten()
                .any(|n| !(0.0..=100.0).contains(&n))
        {
            return Err("Use positive whole cpus and percentages between 0 and 100.");
        }
        if self
            .total_ram_bytes
            .is_some_and(|n| !(1..=u64::MAX / MAX_SOURCES as u64).contains(&n))
            || self
                .used_ram_bytes
                .is_some_and(|used| self.total_ram_bytes.is_none_or(|total| used > total))
        {
            return Err("Provide a positive total_ram_bytes at least as large as used_ram_bytes.");
        }
        Ok(())
    }

    pub fn reading(&self) -> Reading {
        Reading {
            capacity: self.cpus.map(f32::from),
            cpu: self.cpu_pct,
            memory: self
                .used_ram_bytes
                .zip(self.total_ram_bytes)
                .map(|(used, total)| [used, total]),
            ..Reading::default()
        }
    }
}

fn default_ttl() -> u64 {
    300
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub schema_version: u8,
    pub label: Option<String>,
    pub observed_ms: u64,
    #[serde(default = "default_ttl")]
    pub ttl_seconds: u64,
    pub workers: Vec<Worker>,
}

impl Snapshot {
    fn validate(&self) -> Result<(), &'static str> {
        if self.schema_version != 1 {
            return Err("Use fleet schema_version 1.");
        }
        if self.label.as_deref().is_some_and(|s| !valid_label(s)) {
            return Err("Use a short fleet label of up to 48 printable characters.");
        }
        if !(1_000_000_000_000..10_000_000_000_000).contains(&self.observed_ms)
            || !(10..=86_400).contains(&self.ttl_seconds)
        {
            return Err("Use Unix milliseconds for observed_ms and 10–86400 for ttl_seconds.");
        }
        if self.workers.len() > MAX_SOURCES {
            return Err("A fleet can have up to 32 workers.");
        }
        for (i, worker) in self.workers.iter().enumerate() {
            worker.validate(self.observed_ms)?;
            if self.workers[..i].iter().any(|other| other.id == worker.id) {
                return Err("Each worker needs a unique id within the fleet.");
            }
        }
        Ok(())
    }

    // Use observation time, never the file modification or import time.
    pub fn fresh(&self, at: u64, now: u64) -> bool {
        at <= now.saturating_add(CLOCK_SKEW_MS) && now.saturating_sub(at) < self.ttl_seconds * 1000
    }

    pub fn worker_time(&self, w: &Worker) -> u64 {
        w.observed_ms.unwrap_or(self.observed_ms)
    }

    pub fn worker_fresh(&self, w: &Worker, now: u64) -> bool {
        self.fresh(self.observed_ms, now) && self.fresh(self.worker_time(w), now)
    }

    pub fn summary(&self, now: u64) -> Summary {
        let mut rows = [None; MAX_SOURCES];
        let mut states = BTreeMap::new();
        let mut stale = 0;
        for (i, worker) in self.workers.iter().enumerate() {
            *states.entry(worker.state).or_insert(0) += 1;
            if !self.worker_fresh(worker, now) {
                stale += 1;
            } else if worker.state == State::Running {
                rows[i] = Some(worker.reading());
            }
        }
        Summary {
            states,
            stale,
            totals: Totals::combine(&rows),
        }
    }
}

pub struct Summary {
    pub states: BTreeMap<State, usize>,
    pub stale: usize,
    pub totals: Totals,
}

pub type Fleets = BTreeMap<String, Snapshot>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    version: u8,
    fleets: Fleets,
}

fn path() -> Result<PathBuf, &'static str> {
    let root = crate::support_dir().map_err(|_| INVALID)?;
    if root.try_exists().map_err(|_| INVALID)? && crate::platform::check_dir(&root).is_err() {
        return Err(INVALID);
    }
    // A fleet refresh can flush to disk while the user is editing a host.
    // Give it its own directory lock, independent of settings and History.
    Ok(root.join("Fleets/reports.json"))
}

fn read(path: &Path) -> Result<Fleets, &'static str> {
    match crate::platform::check_dir(path.parent().ok_or(INVALID)?) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Fleets::new()),
        Ok(()) => {}
        _ => return Err(INVALID),
    }
    let Some(bytes) = agent_data::read(path, STORE_LIMIT).map_err(|_| INVALID)? else {
        return Ok(Fleets::new());
    };
    let saved: Saved = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    if saved.version != 1
        || saved.fleets.len() > MAX_FLEETS
        || saved
            .fleets
            .iter()
            .any(|(name, f)| !valid_name(name) || f.validate().is_err())
    {
        return Err(INVALID);
    }
    Ok(saved.fleets)
}

pub fn load() -> Result<Fleets, &'static str> {
    read(&path()?)
}

//! Agent claims are separate from the telemetry database. Hold the History
//! directory lock across placement and commit, never the recorder's lock.
use crate::{
    agent_data::{self, valid_label},
    config_lock::ConfigLock,
};
use serde::{Deserialize, Serialize};
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

const TTL: i64 = 120_000;
// A declaration without a hold blocks nobody. Let it outlast a long build
// that keeps the agent from checking in.
const LOG_TTL: i64 = 2 * 60 * 60 * 1000;
const DAY: i64 = 86_400_000;
const LIMIT: usize = 128;
const BYTES: usize = 512 * 1024;
const VERSION: u8 = 1;
const INVALID: &str = "Cannot read a valid private agent board.";
const WRITE: &str = "Cannot save the private agent board.";
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Job {
    pub agent: String,
    pub session: String,
    pub task: String,
    pub why: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_minutes: Option<usize>,
}

// Windows uptime spans sleep. Use it for expiry and run the conservative
// wall-clock/uptime check below to reject claims from a previous boot.
fn ticks() -> Result<i64> {
    // SAFETY: no pointers or handles are involved.
    let ms = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
    i64::try_from(ms).map_err(|_| "Cannot read the clock for agent reservations.")
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Lease {
    pub(super) id: String,
    pub(super) host_id: i64,
    pub(super) need: [f64; 3],
    pub(super) job: Job,
    pub(super) process: Option<String>,
    pub(super) pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) command_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) ssh_link: Option<String>,
    pub(super) created_ms: i64,
    pub(super) started_ms: Option<i64>,
    pub(super) updated_ms: i64,
    pub(super) expires_ms: i64,
    pub(super) finished_ms: Option<i64>,
    // Only the private file stores the stable key. A displayed host ID can
    // be reused after clearing history.
    #[serde(default)]
    boot: Option<String>,
    #[serde(default)]
    start_tick: Option<i64>,
    #[serde(default)]
    budget: [Option<f64>; 2],
    #[serde(skip)]
    key: [u8; 32],
    #[serde(skip)]
    heartbeat: i64,
    #[serde(skip)]
    expired: bool,
}

impl Lease {
    pub(super) fn key(&self) -> &[u8; 32] {
        &self.key
    }

    pub(super) fn active(&self) -> bool {
        self.finished_ms.is_none() && !self.expired
    }

    pub(super) fn log_only(&self) -> bool {
        self.need == [0.; 3]
    }

    fn ttl(&self) -> i64 {
        if self.log_only() { LOG_TTL } else { TTL }
    }

    fn valid(&self) -> bool {
        let job = &self.job;
        self.id.len() == 32
            && self
                .id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            && job
                .duration_minutes
                .is_none_or(|d| (1..=10_080).contains(&d))
            && self.host_id > 0
            && self
                .budget
                .iter()
                .flatten()
                .all(|n| n.is_finite() && *n >= 0.)
            && self.start_tick.is_none_or(|n| n >= 0)
            && self.need.iter().all(|v| (0.0..=1e9).contains(v))
            && [&job.agent, &job.session, &job.task, &job.why]
                .iter()
                .all(|s| valid_label(s))
            && self.process.as_deref().is_none_or(valid_label)
            && self
                .ssh_link
                .as_deref()
                .is_none_or(|token| self.pid.is_some() && crate::process::tree::valid_link(token))
            && self.command_hint.as_deref().is_none_or(|token| {
                self.pid.is_some()
                    && self
                        .process
                        .as_deref()
                        .is_some_and(|name| crate::process::activity::valid_command(name, token))
            })
            && self.started_ms.is_some() == self.process.is_some()
            && self.pid.is_none_or(|p| p > 0 && self.process.is_some())
            && (0..=self.updated_ms).contains(&self.created_ms)
            && self
                .started_ms
                .is_none_or(|s| (self.created_ms..=self.updated_ms).contains(&s))
            && match self.finished_ms {
                Some(t) => t == self.updated_ms && t == self.expires_ms,
                None => [TTL, self.ttl()]
                    .iter()
                    .any(|t| self.updated_ms.checked_add(*t) == Some(self.expires_ms)),
            }
    }
}

fn random_id() -> Result<String> {
    let mut bytes = [0u8; 16];
    crate::platform::random(&mut bytes).map_err(|_| WRITE)?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved<T> {
    version: u8,
    entries: Vec<([u8; 32], i64, T)>,
}

fn decode(bytes: &[u8], now: i64, current: i64, current_boot: Option<&str>) -> Result<Vec<Lease>> {
    if bytes.len() > BYTES {
        return Err(INVALID);
    }
    let saved: Saved<Lease> = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if saved.version != VERSION || saved.entries.len() > LIMIT {
        return Err(INVALID);
    }
    let mut entries = Vec::new();
    for (key, heartbeat, mut entry) in saved.entries {
        if heartbeat < 0 || !entry.valid() || entries.iter().any(|e: &Lease| e.id == entry.id) {
            return Err(INVALID);
        }
        let ttl = entry.ttl();
        if entry.finished_ms.is_none() {
            entry.expires_ms = entry.updated_ms.saturating_add(ttl);
        }
        let elapsed = current.saturating_sub(heartbeat);
        // A sandbox can withhold the boot UUID from either client. In that
        // case compare the two estimates of boot time, allowing five seconds
        // for clock drift. Equal uptimes alone do not identify the same boot.
        let same_boot = match (entry.boot.as_deref(), current_boot) {
            (Some(saved), Some(current)) => saved == current,
            _ => now.saturating_sub(entry.updated_ms).abs_diff(elapsed) <= 5_000,
        };
        let recent = if same_boot {
            elapsed < DAY + if entry.finished_ms.is_some() { 0 } else { ttl }
        } else {
            entry.expires_ms > now.saturating_sub(DAY)
        };
        if recent {
            entry.key = key;
            entry.heartbeat = heartbeat;
            entry.expired = !same_boot || !(0..ttl).contains(&elapsed);
            entries.push(entry);
        }
    }
    entries.sort_by_key(|e| std::cmp::Reverse(e.updated_ms));
    Ok(entries)
}

/// Pending and recently started jobs may not be in the measurements yet.
/// Once running, keep a floor on committed capacity without subtracting
/// declared use again from already busy CPUs or consumed memory.
#[derive(Default)]
pub(super) struct Holds {
    pub total: [f64; 3],
    pub pending: [f64; 3],
    budget: [Option<f64>; 2],
}
impl Holds {
    pub fn available(&self, i: usize, observed: f64, capacity: Option<f64>) -> f64 {
        let after_pending = observed - self.pending[i];
        // The first active RAM or disk claim defines the allocatable
        // amount. Existing OS, files and other workloads are outside it.
        let ceiling = if i == 0 {
            capacity
        } else {
            self.budget[i - 1].map(|n| capacity.unwrap_or(n).min(n))
        };
        let after_all = ceiling.unwrap_or(observed) - self.total[i];
        after_pending.min(after_all).max(0.)
    }
}

pub(super) struct Started<'a> {
    pub name: &'a str,
    pub pid: Option<u32>,
    pub command_hint: Option<&'a str>,
    pub ssh_link: Option<&'a str>,
}

impl Started<'_> {
    fn attach(self, entry: &mut Lease) {
        entry.process = Some(self.name.to_owned());
        entry.pid = self.pid;
        entry.command_hint = self.command_hint.map(str::to_owned);
        entry.ssh_link = self.ssh_link.map(str::to_owned);
    }
}

pub(super) struct Book {
    lock: Option<ConfigLock>,
    path: PathBuf,
    pub(super) now: i64,
    tick: i64,
    entries: Vec<Lease>,
}

impl Book {
    pub(super) fn open(archive_path: &Path, now_ms: i64, exclusive: bool) -> Result<Self> {
        Self::open_at(archive_path, || Ok((now_ms, ticks()?)), exclusive)
    }

    pub(super) fn edit(archive_path: &Path) -> Result<Self> {
        Self::open_at(archive_path, || Ok((super::utc(), ticks()?)), true)
    }

    fn open_at(
        archive_path: &Path,
        clock: impl FnOnce() -> Result<(i64, i64)>,
        exclusive: bool,
    ) -> Result<Self> {
        let dir = archive_path.parent().ok_or(INVALID)?;
        let path = dir.join("leases.json");
        match dir.symlink_metadata() {
            Err(e) if !exclusive && e.kind() == ErrorKind::NotFound => {
                return Ok(Self {
                    lock: None,
                    path,
                    now: clock()?.0,
                    tick: 0,
                    entries: vec![],
                });
            }
            _ => crate::platform::check_dir(dir).map_err(|_| INVALID)?,
        };
        let lock = exclusive
            .then(|| ConfigLock::acquire_for(dir, std::time::Duration::from_secs(2)))
            .transpose()
            .map_err(|_| "Cannot lock the agent board. Retry.")?;
        // Use the time after acquiring the lock. Waiting cannot renew a
        // claim that expired in the meantime.
        let bytes = agent_data::read(&path, BYTES).map_err(|_| INVALID)?;
        let (now_ms, tick) = clock()?;
        if !(0..=i64::MAX - LOG_TTL).contains(&now_ms) {
            return Err(INVALID);
        }
        let entries = bytes
            .as_deref()
            .map(|data| decode(data, now_ms, tick, None))
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            lock,
            path,
            now: now_ms,
            tick,
            entries,
        })
    }

    pub(super) fn list(&self) -> &[Lease] {
        &self.entries
    }

    pub(super) fn holds(&self, key: &[u8; 32]) -> Holds {
        let mut sum = Holds::default();
        for entry in &self.entries {
            if entry.key != *key || !entry.active() {
                continue;
            }
            // Allow for the five-second recorder flush and several sensor cycles.
            let warming = entry
                .start_tick
                .is_none_or(|at| self.tick.saturating_sub(at) < 30_000);
            for (ceiling, amount) in sum.budget.iter_mut().zip(entry.budget) {
                if let Some(amount) = amount {
                    *ceiling = Some(ceiling.unwrap_or(amount).min(amount));
                }
            }
            for (i, n) in entry.need.iter().enumerate() {
                sum.total[i] += n;
                if warming {
                    sum.pending[i] += n;
                }
            }
        }
        sum
    }

    pub(super) fn reserve(
        &mut self,
        key: [u8; 32],
        host_id: i64,
        need: [f64; 3],
        available: [Option<f64>; 2],
        job: Job,
    ) -> Result<Lease> {
        let mut entry = self.new_entry(key, host_id, need, job)?;
        let held = self.holds(&key);
        for i in 0..2 {
            if need[i + 1] > 0. {
                // Preserve the same ceiling for overlapping claims. A job
                // may take minutes to allocate memory or write its output.
                let ceiling = held.budget[i].or(available[i]).ok_or(INVALID)?;
                if held.total[i + 1] + need[i + 1] > ceiling {
                    return Err("Insufficient capacity for this hold.");
                }
                entry.budget[i] = Some(ceiling);
            }
        }
        self.save(entry)
    }

    pub(super) fn record(
        &mut self,
        key: [u8; 32],
        host_id: i64,
        job: Job,
        process: Started<'_>,
    ) -> Result<Lease> {
        let mut entry = self.new_entry(key, host_id, [0.; 3], job)?;
        entry.started_ms = Some(self.now);
        entry.start_tick = Some(self.tick);
        process.attach(&mut entry);
        self.save(entry)
    }

    fn new_entry(&self, key: [u8; 32], host_id: i64, need: [f64; 3], job: Job) -> Result<Lease> {
        let id = random_id()?;
        if self.entries.iter().any(|entry| entry.id == id) {
            return Err(WRITE);
        }
        let mut entry = Lease {
            key,
            heartbeat: self.tick,
            boot: None,
            start_tick: None,
            budget: [None; 2],
            expired: false,
            id,
            host_id,
            need,
            job,
            created_ms: self.now,
            updated_ms: self.now,
            expires_ms: 0,
            started_ms: None,
            finished_ms: None,
            process: None,
            pid: None,
            command_hint: None,
            ssh_link: None,
        };
        entry.expires_ms = self.now + entry.ttl();
        Ok(entry)
    }

    pub(super) fn start(&mut self, id: &str, process: Started<'_>) -> Result<Option<Lease>> {
        if self
            .entries
            .iter()
            .any(|e| e.id.eq_ignore_ascii_case(id) && e.started_ms.is_some())
        {
            return Ok(None);
        }
        self.change(id, false, |entry| {
            entry.started_ms = Some(entry.updated_ms);
            entry.start_tick = Some(entry.heartbeat);
            process.attach(entry);
        })
    }

    pub(super) fn renew(&mut self, id: &str) -> Result<Option<Lease>> {
        self.change(id, false, |_| {})
    }

    pub(super) fn finish(&mut self, id: &str) -> Result<Option<Lease>> {
        self.change(id, true, |entry| {
            entry.finished_ms = Some(entry.updated_ms);
            entry.expires_ms = entry.updated_ms;
        })
    }

    fn change(
        &mut self,
        id: &str,
        closing: bool,
        edit: impl FnOnce(&mut Lease),
    ) -> Result<Option<Lease>> {
        let Some(mut entry) = self
            .entries
            .iter()
            .find(|e| {
                e.id.eq_ignore_ascii_case(id) && e.finished_ms.is_none() && (closing || e.active())
            })
            .cloned()
        else {
            return Ok(None);
        };
        entry.updated_ms = self.now.max(entry.updated_ms);
        entry.expires_ms = entry.updated_ms + entry.ttl();
        entry.heartbeat = self.tick;
        edit(&mut entry);
        self.save(entry).map(Some)
    }

    fn save(&mut self, entry: Lease) -> Result<Lease> {
        if self.lock.is_none() {
            return Err(WRITE);
        }
        if !entry.valid() {
            return Err(
                "Check the job fields. Use 1–120 printable characters per label and a positive PID.",
            );
        }
        let mut next = self.entries.clone();
        next.retain(|e| e.id != entry.id);
        if next.len() == LIMIT {
            let (i, _) = next
                .iter()
                .enumerate()
                // A quiet log entry must not block a reservation for hours.
                .filter(|(_, e)| {
                    !e.active() || e.log_only() && self.tick.saturating_sub(e.heartbeat) >= TTL
                })
                .min_by_key(|(_, e)| (e.active(), e.updated_ms))
                .ok_or("The agent board is full.")?;
            next.remove(i);
        }
        let index = next.partition_point(|e| e.updated_ms > entry.updated_ms);
        next.insert(index, entry.clone());
        self.replace(next)?;
        Ok(entry)
    }

    pub(super) fn clear_inactive(&mut self) -> Result<()> {
        let next = self
            .entries
            .iter()
            .filter(|e| e.active())
            .cloned()
            .collect();
        self.replace(next)
    }

    fn replace(&mut self, next: Vec<Lease>) -> Result<()> {
        if self.lock.is_none() {
            return Err(WRITE);
        }
        // WinRes 0.6.0 and earlier reject the whole board unless every open entry has the
        // short expiry. Keep writing it and derive the longer one on load.
        let entries = next
            .iter()
            .map(|e| {
                let mut e = e.clone();
                if e.finished_ms.is_none() {
                    e.expires_ms = e.updated_ms + TTL;
                }
                (e.key, e.heartbeat, e)
            })
            .collect();
        let saved = Saved {
            version: VERSION,
            entries,
        };
        let bytes = serde_json::to_vec(&saved).map_err(|_| WRITE)?;
        if bytes.len() > BYTES {
            return Err(WRITE);
        }
        agent_data::replace(&self.path, &bytes).map_err(|_| WRITE)?;
        self.entries = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};

    const NOW: i64 = 200 * DAY;
    const KEY: [u8; 32] = [42; 32];
    const NEED: [f64; 3] = [1.5, 8., 20.];
    const FREE: [Option<f64>; 2] = [Some(16.), Some(40.)];

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("mr-agent-{}", random_id().unwrap()));
            crate::platform::ensure_dir(&dir).unwrap();
            Self(dir.join("history.sqlite3"))
        }
        fn open(&self, offset: i64) -> Book {
            Book::open_at(&self.0, || Ok((NOW + offset, NOW + offset.max(0))), true).unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(self.0.parent().unwrap()).unwrap();
        }
    }
    fn started<'a>(name: &'a str, pid: Option<u32>, command_hint: Option<&'a str>) -> Started<'a> {
        Started {
            name,
            pid,
            command_hint,
            ssh_link: None,
        }
    }

    fn job() -> Job {
        Job {
            agent: "Agent A".into(),
            session: "Session B".into(),
            task: "Check charts".into(),
            why: "Verify rows".into(),
            duration_minutes: None,
        }
    }

    #[test]
    fn tree_declarations_require_an_active_process_with_a_pid() {
        use super::super::jobs::active_launchers;
        let f = Fixture::new();
        let id = f.open(0).reserve(KEY, 1, NEED, FREE, job()).unwrap().id;
        f.open(0)
            .record(KEY, 1, job(), started("worker", None, None))
            .unwrap();
        assert!(active_launchers(&f.open(0)).is_empty());
        let mut b = f.open(1);
        assert!(
            b.start(&id, started("python3", Some(1122), Some("bad.py")))
                .is_err()
        );
        b.start(&id, started("python3", Some(1122), Some("load_data.py")))
            .unwrap()
            .unwrap();
        drop(b);
        let live = active_launchers(&f.open(2));
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].launcher.session, "Session B");
        assert_eq!(live[0].host, KEY);
        assert_eq!(live[0].pid, 1122);
        assert_eq!(live[0].command_hint.as_deref(), Some("load_data.py"));
        f.open(3).finish(&id).unwrap().unwrap();
        assert!(active_launchers(&f.open(4)).is_empty());
        f.open(5)
            .record(KEY, 1, job(), started("ssh", Some(55), None))
            .unwrap();
        assert_eq!(active_launchers(&f.open(6)).len(), 1);
        assert_eq!(active_launchers(&f.open(5 + LOG_TTL - 1)).len(), 1);
        assert!(active_launchers(&f.open(5 + LOG_TTL)).is_empty());
    }

    #[test]
    fn a_log_entry_outlasts_a_long_build_and_stays_readable_by_the_last_release() {
        let f = Fixture::new();
        let log = f
            .open(0)
            .record(KEY, 1, job(), started("cargo", Some(55), None))
            .unwrap();
        let hold = f.open(0).reserve(KEY, 1, NEED, FREE, job()).unwrap();
        assert_eq!(log.expires_ms, NOW + LOG_TTL);
        assert_eq!(hold.expires_ms, NOW + TTL);
        let raw: Saved<Lease> =
            serde_json::from_slice(&fs::read(f.open(1).path.clone()).unwrap()).unwrap();
        assert!(
            raw.entries
                .iter()
                .all(|(_, _, e)| e.expires_ms == e.updated_ms + TTL)
        );
        let later = f.open(10 * 60_000);
        let find = |b: &Book, id: &str| b.list().iter().find(|e| e.id == id).unwrap().clone();
        assert!(find(&later, &log.id).active() && !find(&later, &hold.id).active());
        assert_eq!(find(&later, &log.id).expires_ms, NOW + LOG_TTL);
        assert_eq!(later.holds(&KEY).total, [0.; 3]);
        drop(later);
        let renewed = f.open(LOG_TTL - 1).renew(&log.id).unwrap().unwrap();
        assert_eq!(renewed.expires_ms, NOW + 2 * LOG_TTL - 1);
        assert!(!find(&f.open(2 * LOG_TTL - 1), &log.id).active());
    }

    #[test]
    fn a_board_full_of_quiet_logs_still_accepts_a_reservation() {
        let f = Fixture::new();
        let mut b = f.open(0);
        for _ in 0..LIMIT {
            b.record(KEY, 1, job(), started("cargo", None, None))
                .unwrap();
        }
        assert!(b.reserve(KEY, 1, NEED, FREE, job()).is_err());
        drop(b);
        let mut b = f.open(TTL);
        b.reserve(KEY, 1, NEED, FREE, job()).unwrap();
        assert_eq!(b.list().len(), LIMIT);
        assert_eq!(b.holds(&KEY).total, NEED);
    }

    #[test]
    fn placement_and_save_share_one_lock_and_readers_create_nothing() {
        let f = Fixture::new();
        let mut read = Book::open(&f.0, NOW, false).unwrap();
        assert!(read.list().is_empty() && read.reserve(KEY, 1, NEED, FREE, job()).is_err());
        assert_eq!(fs::read_dir(f.0.parent().unwrap()).unwrap().count(), 0);
        let mut first = f.open(0);
        assert_eq!(first.holds(&KEY).total, [0.; 3]);
        std::thread::scope(|s| {
            s.spawn(|| assert!(ConfigLock::acquire(f.0.parent().unwrap()).is_err()));
        });
        let lease = first.reserve(KEY, 1, NEED, FREE, job()).unwrap();
        crate::platform::open_file(&first.path, false).unwrap();
        assert!(serde_json::to_value(&lease).unwrap().get("key").is_none());
        drop(first);
        let mut next = f.open(-1);
        assert_eq!(next.holds(&KEY).total, NEED);
        assert_eq!(next.list()[0].key(), &KEY);
        assert_eq!(next.holds(&[1; 32]).total, [0.; 3]);
        next.reserve(KEY, 2, NEED, FREE, job()).unwrap();
        assert_eq!(next.holds(&KEY).total, [3., 16., 40.]);
        assert!(!f.0.exists());
    }

    #[test]
    fn started_jobs_hold_resources_until_finish_or_expiry_and_cannot_be_revived() {
        let f = Fixture::new();
        let id = f.open(0).reserve(KEY, 1, NEED, FREE, job()).unwrap().id;
        let run = f
            .open(1_000)
            .start(&id, started("cargo", Some(123), None))
            .unwrap()
            .unwrap();
        assert_eq!(run.started_ms, Some(NOW + 1_000));
        assert!(
            f.open(1_001)
                .start(&id, started("other", None, None))
                .unwrap()
                .is_none()
        );
        let live = f.open(45_000).renew(&id).unwrap().unwrap();
        assert_eq!(
            (live.pid, live.process.as_deref()),
            (Some(123), Some("cargo"))
        );
        assert_eq!(live.expires_ms, NOW + 45_000 + TTL);
        assert_eq!(f.open(45_000 + TTL - 1).holds(&KEY).total, NEED);
        let mut stale = f.open(45_000 + TTL);
        assert_eq!(stale.holds(&KEY).total, [0.; 3]);
        assert!(stale.renew(&id).unwrap().is_none());
        assert!(
            stale
                .start(&id, started("cargo", None, None))
                .unwrap()
                .is_none()
        );
        assert_eq!(stale.list().len(), 1);
        assert!(stale.list()[0].finished_ms.is_none());
        let tracked = stale
            .record(KEY, 1, job(), started("python", None, None))
            .unwrap();
        assert_eq!(tracked.started_ms, Some(tracked.created_ms));
        assert_eq!(stale.holds(&KEY).total, [0.; 3]);
        let done = stale.finish(&tracked.id).unwrap().unwrap();
        assert_eq!(done.finished_ms, Some(done.updated_ms));
        assert!(stale.renew(&done.id).unwrap().is_none());
        drop(stale);
        assert_eq!(f.open(45_000 + TTL + DAY - 1).list().len(), 2);
        assert!(f.open(45_000 + TTL + DAY).list().is_empty());
    }

    #[test]
    fn closing_a_late_job_never_reinstates_capacity() {
        let f = Fixture::new();
        let id = f.open(0).reserve(KEY, 1, NEED, FREE, job()).unwrap().id;
        let mut late = f.open(TTL + 1_000);
        assert!(late.renew(&id).unwrap().is_none());
        assert!(late.finish(&id).unwrap().unwrap().finished_ms.is_some());
        assert_eq!(late.holds(&KEY).total, [0.; 3]);
        assert!(late.renew(&id).unwrap().is_none());
        assert!(late.finish(&id).unwrap().is_none());
    }

    #[test]
    fn warmup_protects_the_launch_then_running_claims_use_a_capacity_floor() {
        let f = Fixture::new();
        let need = [4., 8., 10.];
        let id = f.open(0).reserve(KEY, 1, need, FREE, job()).unwrap().id;
        f.open(1000)
            .start(&id, started("cargo", None, None))
            .unwrap()
            .unwrap();
        let pending = f.open(30_999).holds(&KEY);
        assert_eq!(pending.pending, need);
        assert_eq!(pending.available(0, 8., Some(8.)), 4.);
        let mut now = f.open(31_000);
        let active = now.holds(&KEY);
        assert_eq!(active.pending, [0.; 3]);
        assert_eq!(active.available(0, 4., Some(8.)), 4.);
        assert_eq!(active.available(0, 8., Some(8.)), 4.);
        assert_eq!(active.available(1, 8., Some(16.)), 8.);
        assert_eq!(active.available(2, 30., Some(40.)), 30.);
        assert_eq!(active.available(0, 2., None), 0.);
        now.reserve(KEY, 1, [1., 2., 1.], FREE, job()).unwrap();
        let both = now.holds(&KEY);
        assert_eq!(both.available(0, 4., Some(8.)), 3.);
        assert_eq!(both.available(1, 8., Some(16.)), 6.);
    }

    #[test]
    fn a_slow_memory_or_disk_ramp_cannot_offer_the_same_space_twice() {
        let f = Fixture::new();
        let first = f
            .open(0)
            .reserve(KEY, 1, [1., 32., 60.], [Some(34.), Some(70.)], job())
            .unwrap();
        f.open(1)
            .start(&first.id, started("model", None, None))
            .unwrap();
        let mut late = f.open(31_000);
        let usage = late.holds(&KEY);
        assert_eq!(usage.available(1, 30., Some(64.)), 2.);
        assert_eq!(usage.available(2, 60., Some(1024.)), 10.);
        let next = late
            .reserve(KEY, 1, [0., 2., 10.], [Some(30.), Some(60.)], job())
            .unwrap();
        assert_eq!(late.holds(&KEY).available(1, 30., Some(64.)), 0.);
        late.finish(&first.id).unwrap();
        assert_eq!(late.holds(&KEY).available(1, 34., Some(64.)), 32.);
        late.finish(&next.id).unwrap();
        assert_eq!(late.holds(&KEY).available(1, 45., Some(64.)), 45.);
    }

    #[test]
    fn clock_rollback_does_not_cancel_or_permanently_extend_a_claim() {
        let f = Fixture::new();
        let mut b = f.open(0);
        let lease = b.reserve(KEY, 1, NEED, FREE, job()).unwrap();
        let mut saved: Saved<Lease> = serde_json::from_slice(&fs::read(&b.path).unwrap()).unwrap();
        saved.entries[0].2.boot = Some("known".into());
        let bytes = serde_json::to_vec(&saved).unwrap();
        let back = NOW - DAY;
        let id = Some("known");
        let active =
            |elapsed| decode(&bytes, back, lease.heartbeat + elapsed, id).unwrap()[0].active();
        assert!(active(TTL - 1));
        assert!(!active(TTL));
        assert!(!active(-1));
        assert!(decode(&bytes, NOW + 2 * DAY, lease.heartbeat + 1, id).unwrap()[0].active());
        assert!(!decode(&bytes, NOW, lease.heartbeat + 1, Some("new")).unwrap()[0].active());
    }

    #[test]
    fn clients_without_boot_identifiers_share_live_jobs_but_never_extend_them() {
        let f = Fixture::new();
        let mut book = f.open(0);
        let lease = book.reserve(KEY, 1, NEED, FREE, job()).unwrap();
        let mut entries: Saved<Lease> =
            serde_json::from_slice(&fs::read(&book.path).unwrap()).unwrap();
        for (saved, current) in [(Some("host"), None), (None, Some("host")), (None, None)] {
            entries.entries[0].2.boot = saved.map(str::to_owned);
            let bytes = serde_json::to_vec(&entries).unwrap();
            let active = |wall, elapsed| {
                decode(&bytes, NOW + wall, lease.heartbeat + elapsed, current).unwrap()[0].active()
            };
            assert!(active(44_999, 45_000));
            assert!(active(TTL - 1, TTL - 1));
            assert!(!active(TTL - 1, TTL));
            assert!(!active(1, -1));
            assert!(!active(900_000, 1));
        }
    }

    #[test]
    fn private_board_rejects_invalid_data_and_failed_edits_leave_no_claim() {
        let f = Fixture::new();
        let mut b = f.open(0);
        let path = b.path.clone();
        for bad in [
            " ".into(),
            "a\nb".into(),
            "a\u{202e}".into(),
            "x".repeat(121),
        ] {
            assert!(
                b.reserve(
                    KEY,
                    1,
                    NEED,
                    FREE,
                    Job {
                        agent: bad,
                        ..job()
                    }
                )
                .is_err()
            );
        }
        assert!(b.reserve(KEY, 1, [f64::NAN; 3], FREE, job()).is_err());
        assert!(b.record(KEY, 1, job(), started("", None, None)).is_err());
        assert!(!path.exists());
        fs::create_dir(&path).unwrap();
        assert!(b.reserve(KEY, 1, NEED, FREE, job()).is_err());
        assert!(b.list().is_empty());
        fs::remove_dir(&path).unwrap();
        let lease = b.reserve(KEY, 1, NEED, FREE, job()).unwrap();
        assert!(b.start(&lease.id, started("cargo", Some(0), None)).is_err());
        assert!(b.list()[0].started_ms.is_none());
        drop(b);
        let link = path.with_extension("link");
        fs::hard_link(&path, &link).unwrap();
        assert!(Book::open(&f.0, NOW, false).is_err());
        fs::remove_file(link).unwrap();
        for payload in [r#"{"version":2,"entries":[]}"#, "invalid"] {
            fs::write(&path, payload).unwrap();
            assert!(Book::open(&f.0, NOW, true).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), payload);
        }
        fs::remove_file(&path).unwrap();
        fs::write(&f.0, b"preserve").unwrap();
        fs::hard_link(&f.0, &path).unwrap();
        assert!(Book::open(&f.0, NOW, true).is_err());
    }

    #[test]
    fn next_write_reclaims_interrupted_staging_but_rejects_links() {
        let f = Fixture::new();
        let mut b = f.open(0);
        let tmp = b.path.with_extension("json.tmp");
        File::options()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .unwrap();
        b.reserve(KEY, 1, NEED, FREE, job()).unwrap();
        assert!(!tmp.exists());
        fs::hard_link(&b.path, &tmp).unwrap();
        let original = fs::read(&b.path).unwrap();
        assert!(b.reserve(KEY, 1, NEED, FREE, job()).is_err());
        assert_eq!(fs::read(&b.path).unwrap(), original);
        assert!(tmp.exists());
    }

    #[test]
    fn full_board_never_evicts_live_claims() {
        let f = Fixture::new();
        let mut b = f.open(0);
        let lease = b.reserve(KEY, 1, NEED, FREE, job()).unwrap();
        b.entries = (0..LIMIT)
            .map(|i| Lease {
                id: format!("{i:032x}"),
                ..lease.clone()
            })
            .collect();
        // Remove the artificial resource requirements to exercise the
        // record-count limit independently from the capacity limit.
        for e in &mut b.entries {
            e.need = [0.; 3];
            e.budget = [None; 2];
        }
        assert!(b.reserve(KEY, 1, NEED, FREE, job()).is_err());
        let old = b.entries[60].id.clone();
        b.finish(&old).unwrap();
        b.reserve(KEY, 1, NEED, FREE, job()).unwrap();
        drop(b);
        let reloaded = f.open(0);
        assert_eq!(reloaded.list().len(), LIMIT);
        assert!(reloaded.list().iter().all(|e| e.id != old));
    }
}

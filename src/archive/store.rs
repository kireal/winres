//! The sensor threads enqueue observations. A single writer batches all
//! machines into one transaction and replaces the open minute idempotently.
use super::{stats::Accumulator, *};
use rusqlite::{Connection, OpenFlags, Statement, Transaction, params};
use std::{
    collections::HashMap,
    fs::{self, File},
    path::Path,
};

const APP_ID: i64 = 0x4d52_5331;
const VERSION: i64 = 1;
const FLUSH: Duration = Duration::from_secs(5);
// Readers judge freshness by the latest reading, so save that on every
// flush. Rewrite the growing minute on every second one, with room for
// timer and clock rounding. A closed minute never waits.
const HISTORY_MS: i64 = 9_500;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Fault {
    Locked,
    Storage,
    Schema,
}
impl From<std::io::Error> for Fault {
    fn from(_: std::io::Error) -> Self {
        Self::Storage
    }
}
impl From<rusqlite::Error> for Fault {
    fn from(_: rusqlite::Error) -> Self {
        Self::Storage
    }
}

fn connection(path: &Path, writer: bool) -> Result<Connection, Fault> {
    let dir = path.parent().ok_or(Fault::Storage)?;
    crate::platform::check_dir(dir)?;
    crate::platform::open_file(path, false)?;
    for ext in ["sqlite3-wal", "sqlite3-shm", "sqlite3-journal"] {
        let side = path.with_extension(ext);
        match crate::platform::open_file(&side, false) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(Fault::Storage),
            _ => (),
        }
    }
    let flags = if writer {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let mut db = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    db.busy_timeout(Duration::from_millis(if writer { 1_500 } else { 500 }))?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON;")?;
    let app: i64 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if writer
        && app == 0
        && version == 0
        && db.query_row("SELECT COUNT(*) FROM sqlite_schema", [], |r| {
            r.get::<_, i64>(0)
        })? == 0
    {
        // Most changes touch only one minute and five leaders. Smaller
        // pages substantially reduce write-ahead log traffic on idle PCs.
        // Never rewrite an existing database just to change its page size.
        db.pragma_update(None, "page_size", 1024)?;
        let tx = db.transaction()?;
        tx.execute_batch(include_str!("schema.sql"))?;
        tx.commit()?;
    } else if app != APP_ID || version != VERSION {
        return Err(Fault::Schema);
    }
    if writer {
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA secure_delete=FAST; PRAGMA synchronous=NORMAL; PRAGMA wal_autocheckpoint=256; PRAGMA journal_size_limit=1048576;")?;
        // Earlier archives indexed last_seen_ms, which moves on every write.
        db.execute_batch(
            "DROP INDEX IF EXISTS sessions_by_host;
            CREATE INDEX IF NOT EXISTS sessions_by_start ON sessions(host,started_ms);",
        )?;
    } else {
        db.execute_batch("PRAGMA query_only=ON; BEGIN;")?;
    }
    Ok(db)
}

pub(super) fn reader(path: &Path) -> Result<Connection, Fault> {
    connection(path, false)
}

pub(super) fn token(key: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(key.as_bytes()).into()
}

fn integer(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

// Prepare once per transaction and reuse across hosts, including when a
// flush spans two adjacent minutes. No long-lived statement cache needed.
struct Batch<'db> {
    session: Statement<'db>,
    latest: Statement<'db>,
    load: Statement<'db>,
    process: Statement<'db>,
}
impl<'db> Batch<'db> {
    fn open(tx: &'db Transaction<'_>) -> Result<Self, Fault> {
        Ok(Self {
            session: tx.prepare("UPDATE sessions SET last_seen_ms=?,ended_ms=?,reason=? WHERE id=?")?,
            latest: tx.prepare("INSERT OR REPLACE INTO latest VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")?,
            load: tx.prepare(include_str!("write-load.sql"))?,
            process: tx.prepare("INSERT INTO processes VALUES(?,?,?,?,?,?,?,?,?,?)
                    ON CONFLICT DO UPDATE SET name=excluded.name, appearances=excluded.appearances,
                    last_ms=excluded.last_ms, cpu_pct_sum=excluded.cpu_pct_sum, peak_pct=excluded.peak_pct,
                    peak_memory=excluded.peak_memory")?,
        })
    }
}

struct Machine {
    device: Arc<Device>,
    id: Option<i64>,
    session: Option<i64>,
    start: i64,
    history: Accumulator,
    at: i64,
    period: i64,
    latest: Reading,
    state: &'static str,
    // The latest reading and the accumulated history are saved separately.
    dirty: bool,
    unsaved: bool,
    saved: i64,
}

impl Machine {
    fn new(obs: &Observation) -> Self {
        Self {
            device: obs.device.clone(),
            id: None,
            session: None,
            start: obs.at - obs.span,
            history: Accumulator::default(),
            at: obs.at,
            period: obs.period,
            latest: obs.data,
            state: "live",
            dirty: true,
            unsaved: true,
            saved: 0,
        }
    }
    fn history_due(&self, now: i64) -> bool {
        let closed_minute = || {
            let first = self.history.buckets.first_key_value();
            first.is_some_and(|(start, _)| start + MINUTE <= self.history.last)
        };
        // A pause or disconnect also ends the stored session.
        (self.dirty && self.state != "live")
            || (self.unsaved
                && (self.session.is_none()
                    // Also recover when the calendar clock moves backwards.
                    || !(0..HISTORY_MS).contains(&(now - self.saved))
                    || closed_minute()))
    }
    fn record(&mut self, obs: Observation) {
        if self.state != "live" {
            // A state change is flushed before the next observation.
            self.session = None;
            self.start = obs.at - obs.span;
            self.history = Accumulator::default();
        }
        if self.device != obs.device || self.latest.platform != obs.data.platform {
            self.id = None;
        }
        self.at = obs.at;
        self.period = obs.period;
        self.latest = obs.data;
        self.state = "live";
        self.history.observe(&obs);
        self.device = obs.device;
        self.dirty = true;
        self.unsaved = true;
    }
    fn flush(
        &mut self,
        tx: &Transaction<'_>,
        run: i64,
        batch: &mut Batch<'_>,
        history: bool,
    ) -> Result<(), Fault> {
        let d = self.latest;
        let id = match self.id {
            Some(id) => id,
            None => {
                let platform = match d.platform {
                    crate::swarm::Platform::Mac => "macos",
                    crate::swarm::Platform::Linux => "linux",
                    crate::swarm::Platform::LinuxGroup => "linux_cgroup",
                    crate::swarm::Platform::Windows => "windows",
                };
                let id=tx.query_row("INSERT INTO hosts(token,name,platform,model,first_ms)
                    VALUES(?1,?2,?3,?4,?5) ON CONFLICT(token) DO UPDATE SET
                    name=excluded.name, platform=excluded.platform, model=excluded.model RETURNING id",
                    params![token(&self.device.key), self.device.name,platform,self.device.model.as_deref(),self.at],
                    |r|r.get(0))?;
                self.id = Some(id);
                id
            }
        };
        let session = match self.session {
            Some(s) => s,
            None => {
                tx.execute("INSERT INTO sessions(host,run,nested,started_ms,last_seen_ms) VALUES(?,?,?,?,?)",
                    params![id,run,self.device.nested,self.start,self.at])?;
                let s = tx.last_insert_rowid();
                self.session = Some(s);
                s
            }
        };
        batch.latest.execute(params![
            id,
            run,
            session,
            self.state,
            self.at,
            self.period,
            d.capacity,
            d.cpu,
            d.memory.map(|v| integer(v[1].saturating_sub(v[0]))),
            d.memory.map(|v| integer(v[1])),
            d.system_space.map(|v| integer(v[0])),
            d.system_space.map(|v| integer(v[1])),
            d.disk.map(|v| integer(v[0])),
            d.disk.map(|v| integer(v[1])),
            d.network.map(|v| integer(v[0])),
            d.network.map(|v| integer(v[1]))
        ])?;
        if !history {
            return Ok(());
        }
        let reason = (self.state != "live").then_some(self.state);
        batch
            .session
            .execute(params![self.at, reason.map(|_| self.at), reason, session])?;
        for (bucket, s) in &self.history.buckets {
            if s.observed > 0 {
                batch.load.execute(params![
                    id,
                    bucket,
                    session,
                    MINUTE,
                    s.start,
                    s.end,
                    s.observed,
                    s.cpu_ms,
                    s.busy,
                    s.capacity,
                    s.peak_cpu,
                    s.hot_ms,
                    s.ram_ms,
                    s.available_sum,
                    s.available_min.map(integer),
                    s.ram_total,
                    s.volume_min.map(integer),
                    s.volume_total.map(integer),
                    s.space_ms,
                    s.disk_ms,
                    s.disk[0].round() as i64,
                    s.disk[1].round() as i64,
                    s.net_ms,
                    s.network[0].round() as i64,
                    s.network[1].round() as i64,
                    s.digests
                ])?;
            }
            if !s.tasks.is_empty() {
                // Each active minute only adds names. Its number of occupied
                // ranks cannot shrink. Replace their values in place to avoid
                // deleting and rebuilding the time index on every flush.
                for (i, (name, t)) in s.leaders().into_iter().enumerate() {
                    batch.process.execute(params![
                        id,
                        bucket,
                        session,
                        (i + 1) as i64,
                        name,
                        t.seen,
                        t.at,
                        t.cpu_sum,
                        t.peak_cpu,
                        integer(t.peak_mem)
                    ])?;
                }
            }
        }
        Ok(())
    }
}

// A child being spawned can briefly hold another descriptor for the same
// open file. Unlock explicitly so a finished run stops appearing live and
// a replacement writer can start without waiting for the child to exec.
struct WriterLock(File);

impl Drop for WriterLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

struct Writer {
    db: Connection,
    _lock: WriterLock,
    run: i64,
    machines: HashMap<String, Machine>,
    last_cleanup: i64,
    last_prune: i64,
}

impl Writer {
    // Clear ordinary table contents inside the transaction even when a
    // later VACUUM cannot run. Keep routine updates on the low-I/O setting.
    const RESET: &str = "PRAGMA secure_delete=ON;
        DELETE FROM processes; DELETE FROM load; DELETE FROM latest;
        DELETE FROM sessions; DELETE FROM hosts; DELETE FROM runs;
        PRAGMA secure_delete=FAST;";
    fn reclaim(db: &Connection) {
        // Only the delete transaction determines whether a reset happened.
        // Compaction can fail separately (for example, a full disk). Keep
        // the committed run and cutoff, and attempt both maintenance steps.
        let _ = db.execute_batch("VACUUM");
        let _ = db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)");
    }

    fn acquire(path: &Path) -> Result<(Connection, WriterLock), Fault> {
        let dir = path.parent().ok_or(Fault::Storage)?;
        if dir.parent().is_some_and(Path::is_symlink) {
            return Err(Fault::Storage);
        }
        crate::platform::ensure_dir(dir)?;
        let lock = crate::platform::open_file(&dir.join("writer.lock"), true)?;
        lock.try_lock().map_err(|e| match e {
            fs::TryLockError::WouldBlock => Fault::Locked,
            _ => Fault::Storage,
        })?;
        let lock = WriterLock(lock);
        crate::platform::open_file(path, true)?;
        Ok((connection(path, true)?, lock))
    }

    fn start_run(db: &Connection, now: i64) -> Result<i64, Fault> {
        db.execute(
            "INSERT INTO runs(started_ms,heartbeat_ms,version) VALUES(?,?,?)",
            params![now, now, env!("CARGO_PKG_VERSION")],
        )?;
        Ok(db.last_insert_rowid())
    }

    fn open(path: &Path, now: i64) -> Result<Self, Fault> {
        let (db, lock) = Self::acquire(path)?;
        let run = Self::start_run(&db, now)?;
        Ok(Self {
            db,
            _lock: lock,
            run,
            machines: HashMap::new(),
            last_cleanup: 0,
            last_prune: 0,
        })
    }

    fn record(&mut self, obs: Observation) {
        self.machines
            .entry(obs.device.key.clone())
            .or_insert_with(|| Machine::new(&obs))
            .record(obs)
    }

    fn flush(&mut self, now: i64, dropped: u64, finish: bool) -> Result<(), Fault> {
        let due = |m: &Machine| m.history_due(now) || (finish && m.unsaved);
        if !finish && !self.machines.values().any(|m| m.dirty || due(m)) {
            return Ok(());
        }
        let tx = self.db.transaction()?;
        {
            let mut batch = Batch::open(&tx)?;
            for machine in self.machines.values_mut() {
                let history = due(machine);
                if machine.dirty || history {
                    machine.flush(&tx, self.run, &mut batch, history)?;
                }
                if history {
                    machine.saved = now;
                    machine.unsaved = false;
                }
            }
        }
        tx.execute(
            "UPDATE runs SET heartbeat_ms=?,dropped=?,ended_ms=? WHERE id=?",
            params![now, integer(dropped), finish.then_some(now), self.run],
        )?;
        if finish {
            tx.execute("UPDATE sessions SET ended_ms=last_seen_ms,reason='closed' WHERE run=? AND ended_ms IS NULL",[self.run])?;
        }
        if now - self.last_prune >= 60 * MINUTE {
            tx.execute(
                "DELETE FROM processes WHERE bucket_ms < ?1 AND last_ms < ?1",
                [now - 7 * DAY],
            )?;
            self.last_prune = now;
        }
        if now.div_euclid(DAY) != self.last_cleanup.div_euclid(DAY) {
            // Archive full UTC days only. A long run may span many days.
            let cutoff = now.div_euclid(DAY) * DAY;
            tx.execute(include_str!("compact.sql"), [cutoff - 30 * DAY])?;
            tx.execute(
                "DELETE FROM load WHERE bucket_ms<? AND width_ms=60000",
                [cutoff - 30 * DAY],
            )?;
            self.last_cleanup = now;
        }
        tx.commit()?;
        for s in self.machines.values_mut() {
            s.dirty = false;
            if s.unsaved {
                continue;
            }
            s.history
                .buckets
                .retain(|start, _| *start + MINUTE > s.history.last.max(now - MINUTE));
        }
        if finish {
            self.db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        }
        Ok(())
    }
    fn clear_stopped(path: &Path) -> Result<(), Fault> {
        // Never create a run when clearing a stopped archive, even if the
        // delete transaction fails after opening the database.
        let (mut db, _lock) = Self::acquire(path)?;
        let tx = db.transaction()?;
        tx.execute_batch(Self::RESET)?;
        tx.commit()?;
        Self::reclaim(&db);
        Ok(())
    }

    fn clear(&mut self, now: i64) -> Result<(), Fault> {
        let tx = self.db.transaction()?;
        tx.execute_batch(Self::RESET)?;
        let run = Self::start_run(&tx, now)?;
        tx.commit()?;
        self.run = run;
        self.machines.clear();
        Self::reclaim(&self.db);
        Ok(())
    }
}

// The reader can be running before the first writer, a second app window
// can own the lock, and storage can recover. Retry without collecting a
// backlog or losing the ability to turn recording off.
pub(super) fn run(path: PathBuf, rx: mpsc::Receiver<Message>, health: &Health, mut mode: Mode) {
    let mut writer = None;
    let mut cleared_at = None;
    let mut next = Instant::now();
    let mut delay = 1;
    loop {
        if mode != Mode::Off && writer.is_none() && Instant::now() >= next {
            match Writer::open(&path, utc()) {
                Ok(db) => {
                    writer = Some(db);
                    health.state.store(OK, Ordering::Release);
                    next = Instant::now() + FLUSH;
                }
                Err(e) => {
                    health.failure(e);
                    next = Instant::now() + Duration::from_secs(delay);
                    delay = (delay * 2).min(60);
                }
            }
        }
        let msg = if mode == Mode::Off {
            rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        } else {
            rx.recv_timeout(next.saturating_duration_since(Instant::now()))
        };
        let dropped = health.dropped.load(Ordering::Relaxed);
        let mut urgent = false;
        match msg {
            Ok(Message::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(mut db) = writer.take()
                    && let Err(e) = db.flush(utc(), dropped, true)
                {
                    health.failure(e);
                }
                return;
            }
            Ok(Message::Configure(new)) => {
                mode = new;
                if new == Mode::Off {
                    health.state.store(OK, Ordering::Release);
                    if let Some(mut db) = writer.take()
                        && let Err(e) = db.flush(utc(), dropped, true)
                    {
                        health.failure(e);
                    }
                } else if writer.is_none() {
                    next = Instant::now();
                    delay = 1;
                }
            }
            Ok(Message::Clear { boundary, at }) => {
                let result = if let Some(db) = writer.as_mut() {
                    db.clear(at)
                } else if path.try_exists().unwrap_or(true) {
                    Writer::clear_stopped(&path)
                } else {
                    Ok(())
                };
                match result {
                    Ok(()) => {
                        cleared_at = Some(boundary);
                        health.dropped.store(0, Ordering::Relaxed);
                        health.clearing.store(CLEARED, Ordering::Release);
                        if writer.is_none() {
                            health.state.store(OK, Ordering::Release);
                            next = Instant::now();
                        }
                    }
                    Err(e) => {
                        // Failed destructive commands are never replayed automatically.
                        health.clearing.store(CLEAR_FAILED, Ordering::Release);
                        health.failure(e);
                        writer = None;
                        next = Instant::now() + FLUSH;
                    }
                }
            }
            Ok(Message::Record(mut obs)) => {
                health.queued.fetch_sub(1, Ordering::Relaxed);
                // Only retain complete intervals after a clear. The shared
                // monotonic clock also covers late messages and clock changes.
                if let Some(db) = writer.as_mut()
                    && cleared_at.is_none_or(|cut| obs.since >= cut)
                {
                    if mode != Mode::Processes {
                        obs.processes = None;
                    }
                    urgent = db
                        .machines
                        .get(&obs.device.key)
                        .is_none_or(|s| s.state != "live");
                    db.record(obs);
                }
            }
            Ok(Message::State(device, reason)) => {
                if let Some(s) = writer
                    .as_mut()
                    .and_then(|db| db.machines.get_mut(&device.key))
                {
                    s.state = reason;
                    s.dirty = true;
                    urgent = true;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => (),
        }
        if (urgent || Instant::now() >= next)
            && let Some(db) = writer.as_mut()
        {
            match db.flush(utc(), dropped, false) {
                Ok(()) => {
                    delay = 1;
                    if Instant::now() >= next {
                        next = Instant::now() + FLUSH;
                    }
                }
                Err(e) => {
                    health.failure(e);
                    writer = None;
                    next = Instant::now() + Duration::from_secs(delay);
                    delay = (delay * 2).min(60);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

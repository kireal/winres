use super::*;
use crate::archive::cli;
use serde_json::Value;
use std::sync::atomic::AtomicUsize;

const BASE: i64 = 21_000 * DAY;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!(
            "winres-archive-{}-{}-{}",
            std::process::id(),
            utc(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().canonicalize().unwrap().join(name);
        crate::platform::ensure_dir(&dir).unwrap();
        Self(dir.join("history.sqlite3"))
    }
    fn query(&self, args: &str, now: i64, code: i32) -> Value {
        let args = format!("{args} --json")
            .split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>();
        let (status, response) = cli::result(&args, Some(&self.0), now);
        assert_eq!(status, code, "{args:?} {response}");
        serde_json::from_str(&response).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(self.0.parent().unwrap()).unwrap();
    }
}

fn observation(at: i64, span: i64, pct: f32) -> Observation {
    Observation {
        since: history_time(),
        device: Arc::new(Device {
            key: "ssh:private-target".into(),
            name: "Studio".into(),
            model: Some("Apple M4".into()),
            nested: false,
        }),
        at,
        span,
        period: 1000,
        data: Reading {
            capacity: Some(10.),
            cpu: Some(pct),
            memory: Some([4 << 30, 16 << 30]),
            system_space: Some([31 << 30, 128 << 30]),
            disk: Some([1000, 2000]),
            network: Some([3000, 500]),
            ..Reading::default()
        },
        processes: Some(
            vec![TopProcess {
                pid: 1,
                name: "Renderer".into(),
                rss: 512 << 20,
                cpu: pct / 2.,
            }]
            .into(),
        ),
    }
}

#[test]
fn utc_split_keeps_additive_units_and_no_gap_or_clock_double_charge() {
    let mut stats = Accumulator::default();
    stats.observe(&observation(BASE + 1500, 2000, 50.));
    let a = &stats.buckets[&(BASE - MINUTE)];
    let b = &stats.buckets[&BASE];
    assert_eq!((a.observed, b.observed), (500, 1500));
    assert_eq!(a.disk, [500., 1000.]);
    assert_eq!(b.network, [4500., 750.]);
    assert_eq!(a.digests, 0);
    assert_eq!(b.digests, 1);
    assert_eq!(a.busy, 2500.);
    assert_eq!(b.capacity, 15000.);
    stats.observe(&observation(BASE + 1000, 1000, 95.));
    stats.observe(&observation(BASE + 52000, 1000, 80.));
    let b = &stats.buckets[&BASE];
    assert_eq!((b.observed, b.hot_ms), (2500, 1000));
}

#[test]
fn simultaneous_reader_sees_consistent_latest_and_weighted_current_minute() {
    let f = Fixture::new();
    let mut db = Writer::open(&f.0, BASE).unwrap();
    assert!(matches!(Writer::open(&f.0, BASE), Err(Fault::Locked)));
    assert_eq!(
        db.db
            .query_row("PRAGMA page_size", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1024
    );
    db.record(observation(BASE + 1000, 1000, 10.));
    db.flush(BASE + 1000, 0, false).unwrap();
    let snap = reader(&f.0).unwrap();
    let old = || {
        snap.query_row("select observed_ms from load", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(old(), 1000);
    db.record(observation(BASE + 4000, 3000, 90.));
    // Late enough to rewrite the current minute with the latest reading.
    db.flush(BASE + 11_000, 0, false).unwrap();
    assert_eq!(old(), 1000);
    drop(snap);
    let report = f.query("load --since 1m", BASE + 4000, 0);
    let h = &report["hosts"][0];
    assert_eq!(h["latest"]["fresh"], true);
    assert_eq!(h["load"]["observed_s"], 4.);
    assert_eq!(h["load"]["avg_cpu_pct"], 70.);
    assert_eq!(h["load"]["avg_spare_cores"], 3.);
    assert_eq!(h["load"]["cpu_at_least_80_s"], 3.);
    assert_eq!(h["load"]["avg_read_bps"], 1000);
    assert_eq!(h["load"]["avg_up_bps"], 500);
    assert_eq!(h["latest"]["available_ram_bytes"], 12_i64 << 30);
    assert_eq!(h["latest"]["free_disk_bytes"], 31_i64 << 30);
    assert_eq!(h["load"]["min_available_ram_bytes"], 12_i64 << 30);
    assert!(!report.to_string().contains("private-target"));
    let top = f.query("top --since 1m", BASE + 4000, 0);
    assert_eq!(top["hosts"][0]["processes"][0]["appearances"], 2);
    assert_eq!(top["hosts"][0]["processes"][0]["peak_cpu_pct"], 45.);
    f.query(
        "place --cores 1 --disk-gib 31 --ram-gib 12",
        BASE + 4_100,
        0,
    );
    f.query("place --cores 2", BASE + 4_100, 2);
    f.query("place --ram-gib 13", BASE + 4_100, 2);
    f.query("place --disk-gib 32", BASE + 4_100, 2);
    f.query("place", BASE + 42_000, 2);
    let output = f.query("top --private", BASE + 4000, 0).to_string();
    assert!(
        !output.contains("Studio") && !output.contains("Renderer") && !output.contains("Apple")
    );
    db.flush(BASE + 5000, 0, true).unwrap();
    drop(db);
    assert_eq!(
        f.query("now", BASE + 5001, 0)["hosts"][0]["latest"]["fresh"],
        false
    );
    f.query("place", BASE + 5001, 2);
}

#[test]
fn restarting_within_one_minute_preserves_both_runs_and_null_metrics() {
    let f = Fixture::new();
    for (i, load) in [(1i64, 25.), (2, 75.)] {
        let at = BASE + i * 1000;
        let mut db = Writer::open(&f.0, at - 1000).unwrap();
        let mut obs = observation(at, 1000, load);
        obs.data.disk = None;
        obs.data.network = Some([0, 0]);
        obs.data.system_space = None;
        obs.processes = None;
        db.record(obs);
        db.flush(at, 0, true).unwrap();
    }
    let now = BASE + 2100;
    let r = f.query("load --host Studio", now, 0);
    let row = &r["hosts"][0]["load"];
    assert_eq!(row["session_count"], 2);
    assert_eq!(row["avg_cpu_pct"], 50.);
    assert_eq!(row["observed_s"], 2.);
    assert!(row["avg_read_bps"].is_null());
    assert_eq!(row["avg_down_bps"], 0);
    assert!(row["min_free_disk_bytes"].is_null());
    assert_eq!(f.query("runs", now, 0)["runs"].as_array().unwrap().len(), 2);
    f.query("top", now, 2);
    f.query("report --by day", now, 0);
    f.query("place", now, 2);
}

#[test]
fn rolling_history_compacts_closed_days_and_preserves_weekly_totals() {
    let f = Fixture::new();
    let mut db = Writer::open(&f.0, BASE).unwrap();
    for i in 1..=120 {
        db.record(observation(
            BASE + i * 1000,
            1000,
            if i <= 60 { 80. } else { 20. },
        ));
    }
    db.flush(BASE + 120000, 0, false).unwrap();
    let before = f.query("report --by hour", BASE + 121000, 0);
    let a = &before["hosts"][0]["buckets"][0];
    assert_eq!(a["avg_cpu_pct"], 50.);
    assert_eq!(a["observed_s"], 120.);
    assert_eq!(a["coarsest_bucket_s"], 60);
    let later = BASE + 32 * DAY;
    db.flush(later, 0, true).unwrap();
    let after = f.query("report --since 40d --by hour", later, 0);
    let b = &after["hosts"][0]["buckets"][0];
    for key in [
        "avg_cpu_pct",
        "avg_down_bps",
        "observed_s",
        "cpu_at_least_80_s",
        "peak_cpu_pct",
    ] {
        assert_eq!(a[key], b[key], "{key}");
    }
    assert_eq!(b["coarsest_bucket_s"], 3600);
    assert_eq!(
        db.db
            .query_row("SELECT COUNT(*) FROM processes", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    db.clear(later).unwrap();
    let restarted = f.query("runs", later, 0);
    assert_eq!(restarted["runs"].as_array().unwrap().len(), 1);
    assert_eq!(restarted["runs"][0]["state"], "active");
    f.query("now", later, 2);
    assert_eq!(
        db.db
            .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
}

#[test]
fn failed_clear_while_off_keeps_the_original_run_and_nothing_else() {
    let f = Fixture::new();
    let mut db = Writer::open(&f.0, BASE).unwrap();
    db.record(observation(BASE + 1000, 1000, 65.));
    db.flush(BASE + 1000, 0, true).unwrap();
    db.db
        .execute_batch(
            "CREATE TRIGGER deny_reset BEFORE DELETE ON runs
         BEGIN SELECT RAISE(ABORT, 'blocked'); END;",
        )
        .unwrap();
    drop(db);
    let runs = f.query("runs", BASE + 2000, 0);
    let load = f.query("load", BASE + 2000, 0);
    assert_eq!(Writer::clear_stopped(&f.0), Err(Fault::Storage));
    assert_eq!(f.query("runs", BASE + 2000, 0), runs);
    assert_eq!(f.query("load", BASE + 2000, 0), load);
}

#[test]
fn committed_clear_survives_failed_vacuum_without_an_interrupted_run() {
    let f = Fixture::new();
    let mut db = Writer::open(&f.0, BASE).unwrap();
    db.record(observation(BASE + 1000, 1000, 98.));
    db.flush(BASE + 1000, 0, false).unwrap();
    // VACUUM needs an extra attached database. Limit just our disposable
    // connection so only the post-commit maintenance step fails.
    // SAFETY: the live, idle connection is exclusively owned by this test.
    unsafe {
        rusqlite::ffi::sqlite3_limit(db.db.handle(), rusqlite::ffi::SQLITE_LIMIT_ATTACHED, 0);
    }
    assert!(db.db.execute_batch("VACUUM").is_err());
    db.clear(BASE + 2000).unwrap();
    assert_eq!(
        db.db
            .query_row("PRAGMA secure_delete", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
    db.record(observation(BASE + 3000, 1000, 10.));
    db.flush(BASE + 3000, 0, false).unwrap();
    let runs = f.query("runs", BASE + 3500, 0);
    assert_eq!(runs["runs"].as_array().unwrap().len(), 1);
    assert_eq!(runs["runs"][0]["state"], "active");
    assert_eq!(runs["runs"][0]["started_ms"], BASE + 2000);
    let load = f.query("load", BASE + 3500, 0);
    assert_eq!(load["hosts"][0]["load"]["peak_cpu_pct"], 10.);
}

#[test]
fn clear_rejects_queued_samples_and_intervals_spanning_the_reset() {
    let f = Fixture::new();
    let mut recorder = Recorder::start(Some(f.0.clone()), Mode::Processes);
    let old = history_time() - Duration::from_secs(1);
    let health = recorder.sink.0.as_ref().unwrap().1.clone();
    recorder.clear();
    let cut = utc();
    for at in [cut - 1000, cut + 1000] {
        let mut late = observation(at, 3000, 99.);
        late.since = old;
        recorder.sink.post(Message::Record(late));
    }
    wait_for(|| health.clearing.load(Ordering::Acquire) == CLEARED);
    recorder
        .sink
        .post(Message::Record(observation(cut + 2000, 1000, 18.)));
    recorder.stop();
    let now = cut + 3000;
    let load = f.query("load", now, 0);
    assert_eq!(load["hosts"][0]["load"]["observed_s"], 1.);
    assert_eq!(load["hosts"][0]["load"]["peak_cpu_pct"], 18.);
    let top = f.query("top", now, 0);
    assert_eq!(top["hosts"][0]["processes"][0]["appearances"], 1);
    assert!(top["hosts"][0].get("latest").is_none());
    let sessions = f.query("sessions", now, 0);
    assert!(sessions["hosts"][0].get("latest").is_none());
    assert_eq!(
        sessions["hosts"][0]["sessions"][0]["started_ms"],
        cut + 1000
    );
}

#[test]
fn cli_rejects_unbounded_or_unknown_options_and_never_creates_a_database() {
    let f = Fixture::new();
    f.query("now", BASE, 3);
    assert!(!f.0.exists());
    for arg in [
        "unknown",
        "load --since 0m",
        "top --since 8d",
        "place --cores NaN",
        "report --by minute --since 50d",
        "runs --host test",
        "now --since 7d",
        "load --disk-gib 4",
    ] {
        f.query(arg, BASE, 1);
    }
    assert!(!f.0.exists());
}

#[test]
fn schema_guard_private_files_and_link_refusal() {
    let f = Fixture::new();
    let writer = Writer::open(&f.0, BASE).unwrap();
    for path in [
        &f.0,
        &f.0.with_file_name("writer.lock"),
        &f.0.with_extension("sqlite3-wal"),
        &f.0.with_extension("sqlite3-shm"),
    ] {
        crate::platform::open_file(path, false).unwrap();
    }
    writer.db.execute_batch("PRAGMA user_version=999;").unwrap();
    drop(writer);
    f.query("now", BASE, 4);
    assert!(matches!(Writer::open(&f.0, BASE), Err(Fault::Schema)));
    let other = Fixture::new();
    fs::hard_link(&f.0, &other.0).unwrap();
    assert!(matches!(Writer::open(&other.0, BASE), Err(Fault::Storage)));
    other.query("now", BASE, 3);
}

#[test]
fn writer_modes_do_not_leak_hidden_processes_and_shutdown_flushes() {
    let f = Fixture::new();
    let mut recorder = Recorder::start(Some(f.0.clone()), Mode::Load);
    recorder
        .sink
        .post(Message::Record(observation(BASE + 1000, 1000, 10.)));
    recorder.stop();
    assert!(recorder.problem().is_none());
    f.query("top", BASE + 1001, 2);
    let row = f.query("load", BASE + 1001, 0);
    assert_eq!(row["hosts"][0]["load"]["avg_cpu_pct"], 10.);
    let quiet = Fixture::new();
    let mut recorder = Recorder::start(Some(quiet.0.clone()), Mode::Off);
    recorder.stop();
    assert!(!quiet.0.exists());
}

#[test]
fn a_duplicate_descriptor_cannot_keep_a_finished_writer_active() {
    let f = Fixture::new();
    let mut writer = Writer::open(&f.0, BASE).unwrap();
    writer.record(observation(BASE + 1_000, 1_000, 35.));
    writer.flush(BASE + 1_000, 0, false).unwrap();
    // Simulate the descriptor briefly held by a concurrent child launch.
    let duplicate = writer._lock.0.try_clone().unwrap();
    assert_eq!(f.query("now", BASE + 1_000, 0)["writer_active"], true);
    drop(writer);
    assert_eq!(f.query("now", BASE + 1_001, 0)["writer_active"], false);
    assert_eq!(
        f.query("runs", BASE + 1_001, 0)["runs"][0]["state"],
        "interrupted"
    );
    let next = Writer::open(&f.0, BASE + 1_002).unwrap();
    drop(duplicate);
    assert!(matches!(
        Writer::open(&f.0, BASE + 1_003),
        Err(Fault::Locked)
    ));
    drop(next);
}

#[test]
fn history_is_batched_while_latest_stays_fresh_and_closed_minutes_do_not_wait() {
    let f = Fixture::new();
    let mut db = Writer::open(&f.0, BASE).unwrap();
    let step = |db: &mut Writer, at| {
        db.record(observation(at, 5000, 50.));
        db.flush(at, 0, false).unwrap();
        let snap = reader(&f.0).unwrap();
        let get = |sql| snap.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        (
            get("SELECT at_ms FROM latest") - BASE,
            get("SELECT sum(observed_ms) FROM load"),
        )
    };
    assert_eq!(step(&mut db, BASE + 5_000), (5_000, 5_000));
    assert_eq!(step(&mut db, BASE + 10_000), (10_000, 5_000));
    assert_eq!(step(&mut db, BASE + 15_000), (15_000, 15_000));
    for i in 4..=11 {
        step(&mut db, BASE + i * 5_000);
    }
    // The previous flush wrote 55 s. The minute closes before 10 s pass.
    assert_eq!(step(&mut db, BASE + 60_000), (60_000, 60_000));
    assert_eq!(step(&mut db, BASE + 65_000), (65_000, 60_000));
    // A disconnect saves the pending seconds and ends the session.
    let m = db.machines.values_mut().next().unwrap();
    m.state = "disconnected";
    m.dirty = true;
    db.flush(BASE + 66_000, 0, false).unwrap();
    let q = f.query("sessions --since 1h", BASE + 66_000, 0);
    assert_eq!(q["hosts"][0]["sessions"][0]["reason"], "disconnected");
    let q = f.query("load --since 5m", BASE + 66_000, 0);
    assert_eq!(q["hosts"][0]["load"]["observed_s"], 65.);
    // A clean stop also saves what the last flush postponed.
    db.record(observation(BASE + 75_000, 5000, 50.));
    db.flush(BASE + 75_000, 0, false).unwrap();
    db.record(observation(BASE + 80_000, 5000, 50.));
    db.flush(BASE + 80_000, 0, false).unwrap();
    db.flush(BASE + 81_000, 0, true).unwrap();
    let q = f.query("load --since 5m", BASE + 81_000, 0);
    assert_eq!(q["hosts"][0]["load"]["observed_s"], 75.);
}

#[test]
fn an_older_archive_swaps_its_session_index_and_keeps_its_rows() {
    let f = Fixture::new();
    let mut db = Writer::open(&f.0, BASE).unwrap();
    db.record(observation(BASE + 1000, 1000, 10.));
    db.flush(BASE + 1000, 0, true).unwrap();
    db.db
        .execute_batch(
            "DROP INDEX sessions_by_start;
            CREATE INDEX sessions_by_host ON sessions(host,last_seen_ms);",
        )
        .unwrap();
    drop(db);
    let db = Writer::open(&f.0, BASE + 2000).unwrap();
    let names: String = db
        .db
        .query_row(
            "SELECT group_concat(name) FROM sqlite_schema WHERE name LIKE 'sessions_by_%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(names, "sessions_by_start");
    let q = f.query("load --since 1m", BASE + 2000, 0);
    assert_eq!(q["hosts"][0]["load"]["observed_s"], 1.);
}

#[test]
fn one_program_keeps_its_private_alias_on_every_host() {
    let f = Fixture::new();
    let mut db = Writer::open(&f.0, BASE).unwrap();
    for (host, names) in [("a", ["alpha", "beta"]), ("b", ["gamma", "alpha"])] {
        let mut obs = observation(BASE + 1000, 1000, 10.);
        Arc::make_mut(&mut obs.device).key = host.into();
        obs.processes = Some(
            names
                .iter()
                .zip([9., 5.])
                .map(|(name, cpu)| TopProcess {
                    pid: 1,
                    name: (*name).into(),
                    rss: 1 << 20,
                    cpu,
                })
                .collect(),
        );
        db.record(obs);
    }
    db.flush(BASE + 1000, 0, false).unwrap();
    let q = f.query("top --private", BASE + 1000, 0);
    let mut found: Vec<Vec<&str>> = (0..2)
        .map(|h| {
            let rows = q["hosts"][h]["processes"].as_array().unwrap();
            rows.iter().map(|p| p["name"].as_str().unwrap()).collect()
        })
        .collect();
    // Host IDs follow the writer's map, so either host can come first.
    found.sort_by_key(|names| names[0] != "Process 1");
    let shared: Vec<_> = found[0].iter().filter(|n| found[1].contains(n)).collect();
    assert_eq!(shared.len(), 1);
    let all: std::collections::HashSet<_> = found.iter().flatten().collect();
    assert_eq!(all.len(), 3);
}

#[test]
fn aggregate_weights_observed_capacity_and_excludes_offline_hosts_from_now() {
    let f = Fixture::new();
    let mut writer = Writer::open(&f.0, BASE).unwrap();
    let mut small = observation(BASE + 2_000, 2_000, 100.);
    small.data.capacity = Some(2.);
    small.data.memory = Some([2 << 30, 2 << 30]);
    let mut large = observation(BASE + 2_000, 1_000, 0.);
    large.device = Arc::new(Device::local());
    large.data.capacity = Some(8.);
    large.data.memory = Some([0, 16 << 30]);
    large.data.network = None;
    writer.record(small);
    writer.record(large);
    writer.flush(BASE + 2_000, 0, false).unwrap();
    let q = f.query("load --since 1m", BASE + 2_000, 0);
    assert_eq!(q["swarm_latest"]["cpu_pct"], 20.);
    assert_eq!(q["swarm_latest"]["cpus"], 10.);
    assert_eq!(q["swarm_latest"]["free_disk_bytes"], 62i64 << 30);
    assert_eq!(q["swarm_latest"]["contributors"]["network"], 1);
    assert_eq!(q["swarm_latest"]["read_bps"], 2000);
    assert_eq!(q["swarm"]["read_bytes"], 3000);
    assert_eq!(q["swarm"]["avg_cpu_pct"], 33.333333);
    assert_eq!(q["swarm"]["avg_ram_used_pct"], 20.);
    let r = f.query("report --since 1m --by minute", BASE + 2_000, 0);
    assert!(r["hosts"][0].get("latest").is_none());
    assert_eq!(q["swarm"], r["swarm"]);
    assert_eq!(r["swarm_buckets"][0]["avg_cpu_pct"], 33.333333);
    let p = f.query("place --cores 6 --since 1m", BASE + 2_000, 0);
    assert_eq!(p["hosts"].as_array().unwrap().len(), 1);
    assert_eq!(p["hosts"][0]["name"], "This PC");
    let s = writer.machines.get_mut("local").unwrap();
    s.state = "paused";
    s.dirty = true;
    writer.flush(BASE + 2_500, 0, false).unwrap();
    let q = f.query("load", BASE + 2_500, 0);
    assert_eq!(q["swarm_latest"]["cpu_pct"], 100.);
    assert_eq!(q["swarm"]["avg_cpu_pct"], 33.333333);
    f.query("place --cores 1", BASE + 2_500, 2);
    assert_eq!(
        f.query("runs", BASE + 2_500, 0)["runs"][0]["state"],
        "active"
    );
    drop(writer);
    assert_eq!(
        f.query("runs", BASE + 3_000, 0)["runs"][0]["state"],
        "interrupted"
    );
    let q = f.query("now", BASE + 3_000, 0);
    assert_eq!(q["swarm_latest"]["fresh_hosts"], 0);
    assert!(q["swarm_latest"]["cpu_pct"].is_null());
}

#[test]
fn task_appearances_and_peaks_match_same_name_helpers() {
    let f = Fixture::new();
    let mut db = Writer::open(&f.0, BASE).unwrap();
    let mut one = observation(BASE + 1000, 1000, 60.);
    let mut rows = one.processes.take().unwrap().to_vec();
    rows.push(TopProcess {
        pid: 2,
        cpu: 20.,
        rss: 512 << 20,
        name: "/tmp/Renderer".into(),
    });
    one.processes = Some(rows.into());
    db.record(one);
    db.flush(BASE + 1000, 0, false).unwrap();
    let p = f.query("top", BASE + 1001, 0);
    let r = &p["hosts"][0]["processes"][0];
    assert_eq!(r["appearances"], 1);
    assert_eq!(r["mean_pct_when_seen"], 50.);
    assert_eq!(r["peak_cpu_pct"], 50.);
    assert_eq!(r["peak_memory_bytes"], 1 << 30);
    assert!(!p.to_string().contains("/tmp/"));
}

#[test]
fn saturated_data_queue_preserves_control_order() {
    let (tx, rx) = mpsc::channel();
    let health = Arc::new(Health {
        state: AtomicU8::new(OK),
        clearing: AtomicU8::new(0),
        mode: AtomicU8::new(2),
        dropped: AtomicU64::new(0),
        queued: AtomicUsize::new(0),
    });
    let sink = Sink(Some((tx, health.clone())));
    for i in 0..300 {
        sink.post(Message::Record(observation(BASE + i, 1, 0.)));
    }
    sink.post(Message::Configure(Mode::Off));
    sink.post(Message::Clear {
        boundary: history_time(),
        at: utc(),
    });
    assert_eq!(health.dropped.load(Ordering::Relaxed), 44);
    let mut records = rx.try_iter();
    assert!(matches!(
        records.nth(256),
        Some(Message::Configure(Mode::Off))
    ));
    assert!(matches!(records.next(), Some(Message::Clear { .. })));
}

#[test]
#[ignore = "compares SQLite journal traffic for synthetic active minutes"]
fn measure_history_io() {
    for hosts in [1, 3, 13] {
        for size in [1024, 2048, 4096] {
            let f = Fixture::new();
            let mut db = Writer::open(&f.0, BASE).unwrap();
            db.db.execute_batch(&format!("PRAGMA journal_mode=DELETE; PRAGMA page_size={size}; VACUUM; PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")).unwrap();
            let start = Instant::now();
            let steps = 120;
            for tick in 1..=steps {
                let at = BASE + tick * 5000;
                for host in 0..hosts {
                    let mut sample = observation(at, 5000, (tick % 100) as f32);
                    Arc::make_mut(&mut sample.device).key = format!("host-{host}");
                    sample.processes = Some(
                        (1..=5)
                            .map(|pid| TopProcess {
                                pid,
                                name: format!("worker-{pid}"),
                                rss: 1 << 29,
                                cpu: pid as f32,
                            })
                            .collect::<Vec<_>>()
                            .into(),
                    );
                    db.record(sample);
                }
                db.flush(at, 0, false).unwrap();
            }
            let ms = start.elapsed().as_secs_f64() * 1000. / steps as f64;
            let wal = fs::metadata(f.0.with_extension("sqlite3-wal"))
                .unwrap()
                .len();
            eprintln!(
                "{hosts} hosts / {size} byte pages: {ms:.3} ms, {:.1} KiB journal per flush",
                wal as f64 / 1024. / steps as f64
            );
        }
    }
}

#[test]
#[ignore = "writes a compressed hour of synthetic history to a private temporary database"]
fn profile_hour_at_maximum_sampling_rate() {
    let f = Fixture::new();
    let start = Instant::now();
    let mut db = Writer::open(&f.0, BASE).unwrap();
    let hosts: Vec<_> = (0..=crate::swarm::config::MAX_HOSTS)
        .map(|n| {
            Arc::new(Device {
                key: format!("fixture-{n}"),
                name: format!("Host {n}"),
                model: None,
                nested: false,
            })
        })
        .collect();
    let tasks: Arc<[_]> = (0..5)
        .map(|i| TopProcess {
            pid: i + 1,
            cpu: 5.,
            name: format!("Synthetic process {i}"),
            rss: 1 << 30,
        })
        .collect();
    for tick in 1..=7200 {
        let at = BASE + tick * 500;
        for host in &hosts {
            let mut obs = observation(at, 500, (tick % 100) as f32);
            obs.period = 500;
            obs.device = host.clone();
            obs.processes = (tick % 10 == 0).then(|| tasks.clone());
            db.record(obs);
        }
        if tick % 10 == 0 {
            db.flush(at, 0, false).unwrap();
        }
    }
    let now = BASE + 60 * MINUTE;
    let elapsed = start.elapsed();
    let start = Instant::now();
    let q = f.query("load --since 60m", now, 0);
    let load = start.elapsed();
    let start = Instant::now();
    let top = f.query("top --since 60m", now, 0);
    let leaders = start.elapsed();
    assert_eq!(q["hosts"].as_array().unwrap().len(), hosts.len());
    assert_eq!(q["swarm"]["observed_host_hours"], 13.);
    assert_eq!(q["swarm"]["avg_cpu_pct"], 49.5);
    assert_eq!(top["hosts"][0]["processes"][0]["appearances"], 720);
    db.flush(now, 0, true).unwrap();
    drop(db);
    println!(
        "13 hosts, 93,600 observations, 9,360 digests · {elapsed:?} write · {load:?} load · {leaders:?} top · {} bytes",
        f.0.metadata().unwrap().len()
    );
}

#[track_caller]
fn wait_for(mut condition: impl FnMut() -> bool) {
    // A failed clear waits one full flush interval before reopening.
    // Give the worker time to actually open SQLite after that timer fires.
    let deadline = Instant::now() + FLUSH + Duration::from_secs(5);
    while !condition() {
        assert!(
            Instant::now() < deadline,
            "writer did not reach expected state"
        );
        thread::sleep(Duration::from_millis(15));
    }
}

#[test]
fn locked_writer_reopens_and_does_not_repeat_a_failed_clear() {
    let f = Fixture::new();
    let at = utc();
    let mut blocker = Writer::open(&f.0, at - 1000).unwrap();
    blocker.record(observation(at, 1000, 99.));
    blocker.flush(at, 0, false).unwrap();
    let mut recorder = Recorder::start(Some(f.0.clone()), Mode::Load);
    let health = recorder.sink.0.as_ref().unwrap().1.clone();
    wait_for(|| health.state.load(Ordering::Acquire) == LOCKED);
    recorder.clear();
    wait_for(|| health.clearing.load(Ordering::Acquire) == CLEAR_FAILED);
    drop(blocker);
    wait_for(|| health.state.load(Ordering::Acquire) == OK);
    assert_eq!(
        f.query("load", utc(), 0)["hosts"][0]["load"]["peak_cpu_pct"],
        99.
    );
    recorder.set(Mode::Off);
    recorder.clear();
    wait_for(|| health.clearing.load(Ordering::Acquire) == CLEARED);
    f.query("now", utc(), 2);
    f.query("runs", utc(), 2);
    f.query("sessions", utc(), 2);
    recorder.stop();
}
#[test]
fn two_connections_in_one_minute_keep_guest_history_out_of_physical_capacity() {
    let f = Fixture::new();
    let mut recorder = Recorder::start(Some(f.0.clone()), Mode::Processes);
    let at = utc() - 5000;
    let a = observation(at + 1000, 1000, 90.);
    let dev = a.device.clone();
    recorder.sink.post(Message::Record(a));
    recorder.sink.post(Message::State(dev, "disconnected"));
    let mut b = observation(at + 3000, 1000, 10.);
    Arc::make_mut(&mut b.device).nested = true;
    recorder.sink.post(Message::Record(b));
    recorder.stop();
    let sessions = f.query("sessions --host #1", at + 5000, 0);
    let list = &sessions["hosts"][0]["sessions"];
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(list[0]["reason"], "closed");
    assert_eq!(list[0]["nested"], true);
    assert_eq!(list[1]["reason"], "disconnected");
    let q = f.query("load", at + 5000, 0);
    let h = &q["hosts"][0];
    assert_eq!(h["nested"], true);
    assert_eq!(h["load"]["run_count"], 1);
    assert_eq!(h["load"]["session_count"], 2);
    assert_eq!(h["load"]["avg_cpu_pct"], 50.);
    assert_eq!(q["swarm"]["avg_cpu_pct"], 90.);
    assert_eq!(
        f.query("report --since 1m --by minute", at + 5000, 0)["swarm"]["avg_cpu_pct"],
        90.
    );
}

#[test]
fn off_and_on_split_runs_without_recording_a_paused_gap() {
    let f = Fixture::new();
    let mut recorder = Recorder::start(Some(f.0.clone()), Mode::Processes);
    let t = utc() - 5000;
    recorder
        .sink
        .post(Message::Record(observation(t + 1000, 1000, 45.)));
    recorder.set(Mode::Off);
    recorder
        .sink
        .post(Message::Record(observation(t + 2000, 1000, 97.)));
    recorder.set(Mode::Load);
    recorder
        .sink
        .post(Message::Record(observation(t + 4000, 1000, 25.)));
    recorder.stop();
    let q = f.query("load", utc(), 0);
    assert_eq!(q["hosts"][0]["load"]["observed_s"], 2.);
    assert_eq!(q["hosts"][0]["load"]["run_count"], 2);
    assert_eq!(q["hosts"][0]["load"]["avg_cpu_pct"], 35.);
    let t = f.query("top", utc(), 0);
    assert_eq!(t["hosts"][0]["processes"][0]["appearances"], 1);
    let (_, human) = cli::result(&["load".into()], Some(&f.0), utc());
    assert!(human.contains("35.0%") && human.contains("31.0 GiB"));
}

#[test]
fn agents_can_require_coverage_per_resource_and_ignore_unrequested_counters() {
    let f = Fixture::new();
    let mut db = Writer::open(&f.0, BASE).unwrap();
    let mut point = observation(BASE + 1, 0, 15.);
    Arc::make_mut(&mut point.device).name = "Help".into();
    db.record(point);
    db.flush(BASE + 1, 0, false).unwrap();
    let initial = f.query("top --host help", BASE + 10, 0);
    assert_eq!(initial["hosts"][0]["processes"][0]["name"], "Renderer");
    f.query("place --cores 1", BASE + 20, 2);
    let mut first = observation(BASE + 30000, 30000, 10.);
    first.data.system_space = None;
    db.record(first);
    db.flush(BASE + 30000, 0, false).unwrap();
    f.query(
        "place --since 1m --min-coverage 45 --cores 5",
        BASE + 30000,
        0,
    );
    f.query("place --since 1m --disk-gib 1", BASE + 30000, 2);
    f.query("place --since 1m --min-coverage 51", BASE + 30000, 2);
    db.record(observation(BASE + 60000, 30000, 50.));
    db.flush(BASE + 60000, 0, false).unwrap();
    let placed = f.query(
        "place --host #1 --since 1m --disk-gib 5 --min-coverage 50",
        BASE + 60000,
        0,
    );
    assert_eq!(placed["hosts"][0]["load"]["space_observed_s"], 30.);
    f.query(
        "place --since 1m --disk-gib 1 --min-coverage 51",
        BASE + 60000,
        2,
    );
    f.query(
        "place --since 1m --ram-gib 1 --min-coverage 95",
        BASE + 60000,
        0,
    );
}

#[test]
fn retrospective_report_uses_the_requested_exclusive_utc_boundary() {
    let f = Fixture::new();
    let mut db = Writer::open(&f.0, BASE).unwrap();
    db.record(observation(BASE + DAY, 2000, 25.));
    db.record(observation(BASE + DAY + 2000, 2000, 75.));
    db.flush(BASE + DAY + 2000, 0, true).unwrap();
    let later = BASE + 4 * DAY;
    let cmd = "report --until 2027-07-02 --since 7d --by day";
    let report = f.query(cmd, later, 0);
    assert_eq!(report["as_of_ms"], later);
    assert_eq!(report["window"]["end_ms"], BASE + DAY);
    assert_eq!(report["swarm"]["avg_cpu_pct"], 25.);
    assert_eq!(report["hosts"][0]["buckets"][0]["start_ms"], BASE);
    let (_, human) = cli::result(
        &cmd.split_whitespace().map(String::from).collect::<Vec<_>>(),
        Some(&f.0),
        later,
    );
    assert!(human.contains("2027-07-02 00:00:00Z") && human.contains("25.0%"));
    for bad in [
        "report --until 2027-07-06",
        "report --until 2027-02-29",
        "report --until 2026-01-01 --by minute --since 1m",
        "load --until 2027-07-01",
        "place --min-coverage 101",
        "place --min-coverage NaN",
    ] {
        f.query(bad, later, 1);
    }
}

#[test]
fn stalled_final_write_has_a_bounded_shutdown_wait() {
    let (finish, done) = mpsc::channel();
    let (resume, blocked) = mpsc::channel();
    let handle = thread::spawn(move || {
        let _ = blocked.recv_timeout(Duration::from_secs(3));
        let _ = finish.send(());
    });
    let before = Instant::now();
    Worker { handle, done }.finish(Duration::from_millis(25));
    assert!(before.elapsed() < Duration::from_secs(2));
    resume.send(()).unwrap();
}

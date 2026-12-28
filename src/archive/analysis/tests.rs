use super::*;
use Detail::{Load, WithApps};
use rusqlite::params;

fn fixture() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("../schema.sql")).unwrap();
    db.execute_batch(
        "
        INSERT INTO runs VALUES(1,0,0,NULL,'test',0);
        INSERT INTO hosts VALUES
          (1,X'01','Studio','macos',NULL,0),
          (2,X'02','Compute','windows',NULL,0),
          (3,X'03','Nested','linux',NULL,0);
        INSERT INTO sessions VALUES
          (1,1,1,0,0,0,NULL,NULL),
          (2,2,1,0,0,0,NULL,NULL),
          (3,1,1,1,0,0,NULL,NULL),
          (4,1,1,0,0,0,NULL,NULL),
          (5,3,1,1,0,0,NULL,NULL);
    ",
    )
    .unwrap();
    db
}

fn load(db: &Connection, session: i64, minute: i64, span: i64, cores: i64, pct: i64) {
    db.execute(
        "
        INSERT INTO load SELECT host,?2,id,60000,?2,?2+?3,?3,?3,?3*?4*?5/100.,?3*?4,?5,0,
          ?3,?3*8589934592,8589934592,?3*17179869184,21474836480,42949672960,?3,
          ?3,?3,?3,?3,?3,?3*2,0 FROM sessions WHERE id=?1",
        params![session, minute * MINUTE, span, cores, pct],
    )
    .unwrap();
}

fn process(db: &Connection, session: i64, minute: i64, rank: i64, name: &str, seen: i64, cpu: i64) {
    db.execute(
        "
        INSERT INTO processes SELECT host,?2,id,?3,?4,?5,?2+55000,?5*?6,?6,?6*1024
        FROM sessions WHERE id=?1",
        params![session, minute * MINUTE, rank, name, seen, cpu],
    )
    .unwrap();
}

fn report(db: &Connection, minutes: usize) -> Report {
    query(
        db,
        minutes as i64 * MINUTE + 20_000,
        minutes,
        DEFAULT_NEED,
        None,
        WithApps,
        false,
    )
    .unwrap()
}

#[test]
fn uses_closed_utc_minutes_measured_core_time_and_session_membership() {
    let db = fixture();
    load(&db, 1, 0, MINUTE, 4, 25);
    load(&db, 2, 0, MINUTE, 12, 75);
    load(&db, 3, 0, MINUTE, 24, 100); // nested in Studio
    load(&db, 5, 0, MINUTE, 12, 100); // only nested
    load(&db, 1, 2, 20_000, 4, 99); // still open
    let r = report(&db, 2);
    assert_eq!((r.start_ms, r.end_ms), (0, 2 * MINUTE));
    assert_eq!(r.hosts.len(), 2);
    assert_eq!(r.swarm.avg_cpu_pct, Some(62.5));
    assert_eq!(r.swarm.coverage_pct, 50.);
    assert_eq!(r.swarm.observed_core_hours, 16. / 60.);
    assert_eq!(r.swarm.busy_core_hours, 10. / 60.);
    assert_eq!(r.swarm.spare_core_hours, 6. / 60.);
    let p = &r.hosts[0].points;
    assert_eq!(p.len(), 2);
    assert_eq!(p[0].avg_cpu_pct, Some(25.));
    assert_eq!(p[0].disk_bps, Some(2000.));
    assert_eq!(p[0].network_bps, Some(3000.));
    assert_eq!(p[1].avg_cpu_pct, None);
    assert_eq!(p[1].disk_bps, None);
    assert_eq!(p[1].coverage_pct, 0.);
    for host in ["#1", "STUDIO"] {
        let only = query(&db, MINUTE, 1, DEFAULT_NEED, Some(host), WithApps, false).unwrap();
        assert_eq!(only.swarm.avg_cpu_pct, Some(25.));
    }
    assert!(
        query(&db, MINUTE, 1, DEFAULT_NEED, Some("#3"), WithApps, false)
            .unwrap()
            .hosts
            .is_empty()
    );
}

#[test]
fn historical_fit_uses_minima_and_resource_coverage_before_binning() {
    let db = fixture();
    for i in 0..6 {
        load(&db, 1, i, MINUTE, 8, if i == 1 { 51 } else { 50 });
    }
    db.execute_batch(
        "
        UPDATE load SET space_ms=48000 WHERE bucket_ms=0;
        UPDATE load SET space_ms=47999 WHERE bucket_ms=120000;
        UPDATE load SET min_available_ram=8589934591 WHERE bucket_ms=180000;
        UPDATE load SET ram_ms=0,min_available_ram=NULL WHERE bucket_ms=240000;
        UPDATE load SET cpu_ms=0,busy_core_ms=0,capacity_core_ms=0,peak_pct=NULL
          WHERE bucket_ms=300000;
    ",
    )
    .unwrap();
    let r = report(&db, 1440);
    let h = &r.hosts[0];
    assert_eq!((r.step_minutes, h.points.len()), (5, 288));
    assert_eq!((h.summary.fit_minutes, h.summary.eligible_minutes), (1, 3));
    assert_eq!(
        (h.points[0].fit_minutes, h.points[0].eligible_minutes),
        (1, 3)
    );
    assert_eq!(h.points[0].profile_fit, [1, 0, 0]);
    assert_eq!(h.points[0].ram_coverage_pct, 80.);
    assert_eq!(h.points[1].cpu_coverage_pct, 0.);
    assert_eq!(h.points[1].avg_cpu_pct, None);
    let cpu_only = query(&db, 6 * MINUTE, 6, [4., 0., 0.], None, WithApps, false).unwrap();
    assert_eq!(
        (cpu_only.swarm.fit_minutes, cpu_only.swarm.eligible_minutes),
        (4, 5)
    );
    let week = report(&db, 10_080);
    assert_eq!((week.step_minutes, week.hosts[0].points.len()), (60, 168));
    assert_eq!(week.hosts[0].points[0].fit_minutes, 1);
}

#[test]
fn exact_names_count_once_per_host_minute_with_per_host_cpu_and_private_aliases() {
    let db = fixture();
    load(&db, 1, 0, 30_000, 4, 20);
    load(&db, 4, 0, 30_000, 4, 40);
    process(&db, 1, 0, 1, "python3.12", 2, 10);
    process(&db, 4, 0, 1, "python3.12", 1, 40);
    process(&db, 2, 0, 1, "python3.12", 1, 8); // baseline with no measured CPU
    process(&db, 2, 0, 2, "Python", 2, 6);
    process(&db, 3, 0, 1, "Nested Worker", 12, 99);
    process(&db, 4, 2, 1, "Current", 12, 99); // ongoing minute
    let r = report(&db, 2);
    assert_eq!(r.apps.len(), 2);
    let app = &r.apps[0];
    assert_eq!(app.name, "python3.12");
    assert_eq!(app.appearances, 4);
    assert_eq!(app.hosts.len(), 2);
    assert_eq!(
        (app.hosts[0].minutes, app.hosts[0].mean_pct_when_seen),
        (1, 20.)
    );
    assert_eq!(app.hosts[0].peak_memory_bytes, 40 * 1024);
    assert_eq!(app.hosts[1].mean_pct_when_seen, 8.);
    assert_eq!(r.hosts[1].summary.avg_cpu_pct, None);
    assert_eq!(r.hosts[0].summary.avg_cpu_pct, Some(30.));
    assert_eq!(r.hosts[0].points[0].app_minutes, [1, 0]);
    let samples = &r.hosts[0].points[0].app_samples;
    assert_eq!(samples[0].mean_cpu(), Some(20.));
    assert_eq!(samples[0].peak_memory_bytes, 40 * 1024);
    assert_eq!(samples[1].mean_cpu(), None);
    assert_eq!(r.hosts[1].points[0].app_samples[0].mean_cpu(), Some(8.));
    assert!(r.swarm.app_samples.is_empty());
    assert_eq!(r.hosts[1].points[1].app_minutes, [0, 0]);
    assert_eq!(r.swarm.app_minutes, [2, 1]);
    assert_eq!(r.swarm.process_minutes, 2);
    let masked = query(&db, 2 * MINUTE, 2, DEFAULT_NEED, None, WithApps, true).unwrap();
    let json = serde_json::to_string(&masked).unwrap();
    for raw in [
        "Studio",
        "Compute",
        "python3.12",
        "Python",
        "Current",
        "Nested Worker",
    ] {
        assert!(!json.contains(raw));
    }
    assert_eq!(masked.apps[0].name, "Process 1");
    assert_eq!(
        masked.hosts[0].points[0].leader.as_deref(),
        Some("Process 1")
    );
    assert_eq!(masked.events[0].leaders, ["Process 1"]);
}

#[test]
fn cpu_and_disk_highlights_require_coverage_and_keep_coincident_leaders() {
    let db = fixture();
    for i in 0..6 {
        load(&db, 1, i, MINUTE, 8, if i == 5 { 45 } else { 25 });
    }
    load(&db, 1, 6, 47_999, 8, 100); // high but partial
    load(&db, 1, 8, MINUTE, 8, 99); // gap
    load(&db, 4, 9, MINUTE, 8, 100); // reconnect
    db.execute_batch(
        "
        UPDATE load SET read_bytes=180000 WHERE bucket_ms=180000;
        UPDATE load SET read_bytes=900000 WHERE bucket_ms=360000;
    ",
    )
    .unwrap();
    process(&db, 1, 3, 1, "Writer", 1, 2);
    process(&db, 1, 5, 1, "Compute", 1, 22);
    let r = report(&db, 10);
    assert_eq!(r.events.len(), 2);
    let jump = &r.events[0];
    assert_eq!(jump.kind, Kind::CpuJump);
    assert_eq!(
        (jump.at_ms, jump.value, jump.baseline),
        (5 * MINUTE, 45., Some(25.))
    );
    assert_eq!(jump.leaders, ["Compute"]);
    let peak = &r.events[1];
    assert_eq!(peak.kind, Kind::DiskPeak);
    assert_eq!((peak.at_ms, peak.value), (3 * MINUTE, 4000.));
    assert_eq!(peak.leaders, ["Writer"]);
    // Separate the baseline and the jump despite otherwise continuous coverage.
    db.execute("UPDATE load SET session=4 WHERE bucket_ms=300000", [])
        .unwrap();
    assert!(
        report(&db, 10)
            .events
            .iter()
            .all(|e| e.kind != Kind::CpuJump)
    );
}

#[test]
fn bounds_rankings_without_losing_the_peak_outside_the_top_eight() {
    let db = fixture();
    for m in 0..9 {
        process(&db, 1, m, 1, &format!("Job {m}"), 10 - m, m + 1);
    }
    let report = query(&db, 9 * MINUTE, 9, DEFAULT_NEED, None, WithApps, true).unwrap();
    assert_eq!(report.apps.len(), 8);
    let p = &report.hosts[0].points[8];
    assert_eq!(p.app_minutes, [0; 8]);
    assert_eq!(p.process_minutes, 1);
    assert_eq!(p.leader.as_deref(), Some("Process 9"));
    for minutes in [0, 10_081, usize::MAX] {
        assert!(
            query(
                &db,
                9 * MINUTE,
                minutes,
                DEFAULT_NEED,
                None,
                WithApps,
                false
            )
            .is_err()
        );
    }
    assert!(
        query(
            &db,
            9 * MINUTE,
            9,
            [f64::NAN, 0., 0.],
            None,
            WithApps,
            false
        )
        .is_err()
    );
}

#[test]
fn load_only_keeps_the_same_coverage_and_masks_host_names_without_ranking_apps() {
    let db = fixture();
    load(&db, 1, 0, MINUTE, 4, 25);
    process(&db, 2, 0, 1, "Private", 2, 8);
    let full = report(&db, 1);
    let load = query(&db, MINUTE, 1, DEFAULT_NEED, None, Load, true).unwrap();
    assert_eq!(load.hosts.len(), full.hosts.len());
    assert_eq!(load.swarm.cpu_coverage_pct, full.swarm.cpu_coverage_pct);
    assert!(load.hosts.iter().all(|h| h.name.starts_with("Host ")));
    assert!(load.apps.is_empty() && load.events.iter().all(|e| e.leaders.is_empty()));
}

#[test]
#[ignore = "creates a week of synthetic activity in a temporary SQLite file"]
fn profile_week_at_full_capacity() {
    let db = Connection::open("").unwrap();
    db.execute_batch("PRAGMA page_size=1024;").unwrap();
    db.execute_batch(include_str!("../schema.sql")).unwrap();
    db.execute_batch(
        "
        INSERT INTO runs VALUES(1,0,604800000,604800000,'test',0);
        WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<13)
        INSERT INTO hosts SELECT i,randomblob(32),'Host '||i,'macos',NULL,0 FROM n;
        INSERT INTO sessions SELECT id,id,1,0,0,604800000,604800000,'end' FROM hosts;
        WITH RECURSIVE t(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM t WHERE i<10079)
        INSERT INTO load SELECT id,i*60000,id,60000,i*60000,(i+1)*60000,60000,60000,
          (i+id*3)%100*6000,600000,(i+id*3)%100,0,60000,2.5e14,9878424780,1.1e15,
          53945524820,858993459200,60000,60000,4000+i*123,9000,60000,1234,5566,12
          FROM hosts CROSS JOIN t;
        WITH r(j) AS (VALUES(1),(2),(3),(4),(5))
        INSERT INTO processes SELECT host,bucket_ms,session,j,
          CASE j WHEN 1 THEN 'Python' WHEN 2 THEN 'WindowServer'
                 ELSE 'Build helper '||((bucket_ms/60000+j*2+host)%32) END,
          13-j,bucket_ms+59000,55.0-j*1.5,20.0-j,333333333 FROM load CROSS JOIN r;
        PRAGMA query_only=ON;
    ",
    )
    .unwrap();
    for minutes in [10_080, 1440, 60] {
        let start = std::time::Instant::now();
        let r = query(
            &db,
            604_800_000,
            minutes,
            DEFAULT_NEED,
            None,
            WithApps,
            false,
        )
        .unwrap();
        println!(
            "13 hosts, {minutes} minutes, five leaders per minute · {:?}",
            start.elapsed()
        );
        assert_eq!(r.hosts.len(), 13);
        assert_eq!(r.swarm.process_minutes, 13 * minutes);
        assert_eq!(r.apps[0].appearances, 12 * 13 * minutes);
        let start = std::time::Instant::now();
        let load = query(&db, 604_800_000, minutes, DEFAULT_NEED, None, Load, false).unwrap();
        println!("Load only · {:?}", start.elapsed());
        assert_eq!(load.swarm.spare_core_hours, r.swarm.spare_core_hours);
        assert!(load.apps.is_empty());
    }
}

#[test]
fn memory_comparisons_require_both_halves_and_one_peak_per_minute_and_host() {
    let db = fixture();
    for i in 0..6 {
        process(&db, 1, i, 1, "App", 1, if i < 3 { 10 } else { 30 });
        process(&db, 2, i, 1, "App", 1, if i == 2 { 0 } else { 10 });
    }
    process(&db, 4, 0, 1, "App", 2, 16);
    process(&db, 4, 4, 1, "App", 2, 22);
    let r = report(&db, 6);
    let m = r.apps[0].hosts[0].memory_comparison.as_ref().unwrap();
    assert_eq!((m.first_minutes, m.second_minutes), (3, 3));
    assert_eq!(
        (m.first_mean_peak_bytes, m.second_mean_peak_bytes),
        (12 * 1024, 30 * 1024)
    );
    assert!(r.apps[0].hosts[1].memory_comparison.is_none());
}

#[test]
fn a_partial_minute_a_reconnect_and_a_gap_keep_their_positions() {
    let db = fixture();
    load(&db, 1, 0, 30_000, 4, 10);
    load(&db, 4, 0, 30_000, 4, 10);
    load(&db, 4, 1, 47_999, 4, 10);
    load(&db, 4, 3, MINUTE, 4, 95);
    load(&db, 4, 4, MINUTE, 4, 10);
    let v = fit_history(&db, 1, 4 * MINUTE + 19_000, [2., 8., 0.]).unwrap();
    assert_eq!(v, [Some(true), None, None, Some(false)]);
}

use super::*;

fn sample(id: &str, us: u64, bytes: u64) -> Engine {
    Engine {
        name: "Local Linux".into(),
        rows: vec![Container {
            id: id.into(),
            name: "Worker".into(),
            image: "example.local/worker:tag".into(),
            status: "Up 1 hour".into(),
            cpu_usec: Some(us),
            read: Some(bytes),
            write: Some(23),
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn counter_deltas_are_per_cpu_and_use_real_elapsed_time() {
    let mut state = Baseline::default();
    let now = Instant::now();
    let mut first = [sample("a", 5_000, 500)];
    state.update(now, &mut first);
    let r = &first[0].rows[0];
    assert_eq!((r.read, r.write, r.cpu_pct), (None, None, None));
    let mut next = [sample("a", 5_005_000, 3_000)];
    state.update(now + Duration::from_millis(2_500), &mut next);
    let r = &next[0].rows[0];
    assert_eq!(
        (r.read, r.write, r.cpu_pct),
        (Some(1_000), Some(0), Some(200.))
    );
}

#[test]
fn latency_in_another_engine_does_not_distort_rates() {
    let now = Instant::now();
    let mut state = Baseline::default();
    let mut first = [sample("a", 0, 0), sample("b", 0, 0)];
    first[0].sampled_at = Some(now);
    first[1].sampled_at = Some(now + Duration::from_secs(2));
    state.update(now + Duration::from_secs(2), &mut first);
    assert_eq!(state.delay(), Duration::from_secs(1));
    let mut next = [sample("a", 3_000_000, 300), sample("b", 1_000_000, 100)];
    next[0].sampled_at = Some(now + Duration::from_secs(3));
    next[1].sampled_at = Some(now + Duration::from_secs(3));
    state.update(now + Duration::from_secs(4), &mut next);
    for engine in &next {
        let r = &engine.rows[0];
        assert_eq!((r.cpu_pct, r.read), (Some(100.), Some(100)));
    }
    assert_eq!(state.delay(), INTERVAL);
}

#[test]
fn missing_and_reset_counters_new_id_or_gap_do_not_invent_rates() {
    let mut state = Baseline::default();
    let now = Instant::now();
    for (time, id, value) in [(0, "a", 500), (1, "b", 510), (2, "b", 100), (33, "b", 600)] {
        let mut engines = [sample(id, value, value)];
        engines[0].rows[0].write = None;
        state.update(now + Duration::from_secs(time), &mut engines);
        let r = &engines[0].rows[0];
        assert_eq!((r.read, r.write, r.cpu_pct), (None, None, None));
    }
    state.update(now + Duration::from_secs(34), &mut []);
    let mut returned = [sample("b", 900, 900)];
    state.update(now + Duration::from_secs(35), &mut returned);
    assert_eq!(returned[0].rows[0].read, None);
}

#[test]
fn duplicated_endpoints_keep_the_first_row_and_preserve_empty_engines() {
    let mut engines = vec![
        sample("a", 1, 2),
        sample("a", 3, 5),
        Engine::default(),
        sample("b", 1, 2),
    ];
    deduplicate(&mut engines);
    assert_eq!(engines.len(), 3);
    assert_eq!(engines[0].rows[0].read, Some(2));
    assert!(engines[1].rows.is_empty());
    assert_eq!(engines[2].rows[0].id, "b");
}

#[test]
fn snapshot_privacy_masks_all_identifiers_and_messages() {
    let mut engines = [sample("sensitive-id", 42, 22)];
    engines[0].status = Some("extra detail".into());
    anonymize(&mut engines);
    for s in [
        "Local Linux",
        "Worker",
        "example.local",
        "Up 1 hour",
        "sensitive-id",
        "extra detail",
    ] {
        assert!(!format!("{engines:?}").contains(s));
    }
}

#[test]
fn paused_or_hidden_monitor_discards_late_responses_without_launching_a_worker() {
    let ctx = egui::Context::default();
    let (tx, rx) = mpsc::sync_channel(1);
    let mut monitor = Monitor {
        pending: Some(rx),
        ..Default::default()
    };
    assert!(monitor.poll(&ctx, false, true, false).is_none());
    assert!(monitor.discard);
    assert!(
        tx.send(Snapshot {
            at: Instant::now(),
            engines: vec![sample("hidden", 2, 3)],
            idle: wsl::Idle::default()
        })
        .is_ok()
    );
    assert!(monitor.poll(&ctx, false, true, false).is_none());
    assert!(monitor.pending.is_none() && monitor.loading());
    assert!(run("docker.exe", &[], Duration::ZERO).is_none());
}

#[test]
#[ignore = "Opt in to two local read-only Docker snapshots"]
fn live_container_snapshots() {
    let mut state = Baseline::default();
    let mut idle = wsl::Idle::default();
    for round in 0..2 {
        if round != 0 {
            thread::sleep(Duration::from_secs(1));
        }
        let start = Instant::now();
        let mut engines = collect(true, &mut idle);
        state.update(Instant::now(), &mut engines);
        let rows: Vec<_> = engines.iter().flat_map(|e| &e.rows).collect();
        let count = |f: fn(&Container) -> bool| rows.iter().filter(|r| f(r)).count();
        println!(
            "{} sources, {} containers, {} CPU timers, {} memory, {} task counts, {} CPU rates, {} I/O rates in {:?}",
            engines.len(),
            rows.len(),
            count(|r| r.cpu_usec.is_some()),
            count(|r| r.memory.is_some()),
            count(|r| r.pids.is_some()),
            count(|r| r.cpu_pct.is_some()),
            count(|r| r.read.is_some() && r.write.is_some()),
            start.elapsed()
        );
        assert!(rows.iter().all(|r| r.id.len() == 64
            && !r.name.is_empty()
            && r.cpu_pct.is_none_or(f32::is_finite)));
    }
}

#[test]
fn a_disconnected_worker_reports_a_failure() {
    let (tx, rx) = mpsc::sync_channel(1);
    let mut monitor = Monitor {
        pending: Some(rx),
        ..Default::default()
    };
    drop(tx);
    let result = monitor
        .poll(&egui::Context::default(), true, false, false)
        .unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].status.as_deref(), Some("Container check failed"));
}

use super::*;
use crate::telemetry::{gpu::GpuAdapter, host::ProcessSample};

fn fixture() -> Sample {
    let mut s = Sample::default();
    s.host.cpu_valid = true;
    s.host.cpu_pct = 90.;
    s.host.memory.used = 3 << 30;
    s.host.memory.total = 8 << 30;
    s.host.processes_valid = true;
    s.host.processes.push(ProcessSample {
        pid: 1,
        name: "work.exe".into(),
        cpu_pct: 25.,
        rates_valid: true,
        disk_specific: true,
        write_bps: 1 << 20,
        ..Default::default()
    });
    s.host.disk.valid = true;
    s.host.disk.write_bps = 1 << 20;
    s.host.network.valid = true;
    s.host.network.down_bps = 1024;
    s.power.cpu_watts = Some(72.);
    s
}

#[test]
fn one_hour_is_bounded_and_uses_the_correct_time_horizon() {
    let mut journal = Journal::default();
    let start = Instant::now();
    let mut s = fixture();
    for i in 0..=8_400 {
        s.host.cpu_pct = if i <= 2400 {
            95.
        } else if i <= 6600 {
            55.
        } else {
            10.
        };
        journal.push(start + Duration::from_millis(i * 500), &s, i != 0);
    }
    assert!(journal.records.len() <= 7202);
    let hour = journal.report(3600);
    assert_eq!(hour.covered, 3600.);
    assert_eq!(hour.network, Some((3_686_400, 0)));
    assert_eq!(hour.energy, Some((Rail::Package, 72.)));
    assert_eq!(hour.disk, Some((0, 3600 << 20)));
    assert_eq!(journal.report(900).cpu, Some(10.));
    assert_eq!(journal.report(1800).cpu, Some(32.5));
    assert!(hour.cpu.unwrap() > 32.5);
    assert!(matches!(hour.findings[0].pattern,Pattern::Busy{seconds} if seconds==600.));
}

#[test]
fn baseline_sleep_and_pause_are_not_activity_or_energy() {
    let mut journal = Journal::default();
    let start = Instant::now();
    let s = fixture();
    for &(at, ready) in &[
        (0, false),
        (5, true),
        (10, true),
        (15, true),
        (20, false),
        (22, true),
        (27, true),
        (90, true),
        (95, true),
        (100, true),
    ] {
        journal.push(start + Duration::from_secs(at), &s, ready);
    }
    let r = journal.report(900);
    assert_eq!(r.covered, 32.);
    assert_eq!(r.energy, Some((Rail::Package, 0.64)));
    assert_eq!(r.memory_delta, None);
    assert!(!r.partial(Power));
    assert!(
        !r.findings
            .iter()
            .any(|f| matches!(f.pattern, Pattern::Busy { .. }))
    );
    assert_eq!(r.disk, Some((0, 32 * 1_048_576)));
}

#[test]
fn throughput_burst_uses_only_prior_duration_and_matching_process_io() {
    let mut journal = Journal::default();
    let start = Instant::now();
    let mut s = fixture();
    for i in 0..=68 {
        if i == 65 {
            s.host.disk.write_bps = 64 << 20;
            s.host.processes[0].write_bps = 63 << 20;
        }
        journal.push(start + Duration::from_secs(i), &s, i != 0);
    }
    let r = journal.report(900);
    let f = r.findings.iter().find(|f| f.topic == Write).unwrap();
    assert!(matches!(f.pattern,Pattern::Burst{multiple} if multiple==64.0));
    assert_eq!(f.age, 3.);
    assert_eq!(f.actor.as_ref().unwrap().name.as_ref(), "work.exe");
    assert_eq!(f.actor.as_ref().unwrap().value, (63 << 20) as f64);
    assert!(
        r.findings
            .iter()
            .find(|f| f.topic == Download)
            .unwrap()
            .actor
            .is_none()
    );
}

#[test]
fn missing_rails_and_devices_are_never_merged() {
    let mut journal = Journal::default();
    let start = Instant::now();
    let mut s = fixture();
    s.gpu.adapters.push(GpuAdapter {
        luid: 1,
        usage_pct: Some(99.),
        ..Default::default()
    });
    for i in 0..8 {
        if i == 5 {
            s.power.total_watts = Some(198.);
            s.gpu.adapters[0].luid = 2;
            s.gpu.adapters[0].usage_pct = Some(5.);
        }
        s.host.network.valid = i != 3;
        s.host.disk.valid = i != 2 && i != 6;
        journal.push(start + Duration::from_secs(i), &s, i > 0);
    }
    let r = journal.report(900);
    assert_eq!(r.covered, 7.);
    assert_eq!(r.energy, Some((Rail::System, 198. * 3. / 3600.)));
    assert_eq!(r.gpu, Some(5.));
    assert_eq!(r.network, Some((6 * 1024, 0)));
    assert_eq!(r.disk, Some((0, 5 << 20)));
    for (topic, seconds) in [
        (Gpu, 3.),
        (Power, 3.),
        (Download, 6.),
        (Upload, 6.),
        (Read, 5.),
        (Write, 5.),
    ] {
        assert_eq!(r.duration(topic), seconds);
        assert!(r.partial(topic));
    }
    assert_eq!(r.duration(Cpu), 7.);
    assert!(!r.partial(Cpu));
    let power = r.findings.iter().find(|f| f.topic == Power).unwrap();
    assert_eq!((power.rail, power.value), (Rail::System, 198.0));
}

#[test]
fn redaction_hides_process_names_and_preserves_memory_change() {
    let mut from = Journal::default();
    let start = Instant::now();
    let mut s = fixture();
    s.host.disk.read_bps = 1 << 20;
    s.host.processes[0].read_bps = 1 << 20;
    s.gpu.adapters.push(GpuAdapter {
        usage_pct: Some(95.),
        ..Default::default()
    });
    s.gpu.adapters[0].processes.insert(
        1,
        crate::telemetry::gpu::ProcessGpu {
            usage_pct: Some(80.),
            ..Default::default()
        },
    );
    for i in 0..=32 {
        if i == 31 {
            s.host.memory.used += 1 << 30;
        }
        from.push(start + Duration::from_secs(i), &s, i > 0);
    }
    let mut journal = Journal::default();
    journal.append(from, true);
    let report = journal.report(900);
    assert!(
        report
            .findings
            .iter()
            .chain(report.peaks.iter().flatten())
            .all(|f| f.actor.is_none() && f.busy_leader.is_none())
    );
    assert!(report.cpu_leader.is_none() && report.gpu_leader.is_none());
    assert!(report.read_leader.is_none() && report.write_leader.is_none());
    assert_eq!(report.peak(Gpu).unwrap().value, 95.);
    assert_eq!(report.disk, Some((32 << 20, 32 << 20)));
    assert!(
        report
            .findings
            .iter()
            .any(|f| matches!(f.pattern,Pattern::MemoryChange{bytes} if bytes==1<<30))
    );
}

#[test]
fn mixed_rates_use_elapsed_seconds_and_clip_the_window_boundary() {
    let start = Instant::now();
    let mut journal = Journal::default();
    let mut s = fixture();
    journal.push(start, &s, false);
    s.host.cpu_pct = 10.;
    journal.push(start + Duration::from_secs(5), &s, true);
    s.host.cpu_pct = 80.;
    journal.push(start + Duration::from_secs(6), &s, true);
    let r = journal.report(3);
    assert_eq!(r.covered, 3.);
    assert_eq!(r.cpu, Some(100. / 3.));
}

#[test]
fn missing_metrics_differ_from_measured_zero_and_ignore_rounding_noise() {
    let mut journal = Journal::default();
    let start = Instant::now();
    let mut s = Sample::default();
    journal.push(start, &s, false);
    journal.push(start + Duration::from_millis(5), &s, true);
    s.host.network.valid = true;
    journal.push(start + Duration::from_millis(1005), &s, true);
    let r = journal.report(900);
    assert_eq!(r.duration(Download), 1.);
    assert_eq!(r.network, Some((0, 0)));
    assert!(!r.partial(Download));
    assert_eq!(r.disk, None);
    assert_eq!(r.energy, None);
    assert_eq!(r.cpu, None);
    assert_eq!(r.duration(Read), 0.);
    assert!(r.partial(Read));
}

#[test]
fn busy_age_tracks_run_end_while_actor_tracks_peak() {
    let start = Instant::now();
    let mut journal = Journal::default();
    let mut s = fixture();
    for t in 0..=24 {
        s.host.cpu_pct = if t == 4 { 99. } else { 90. };
        s.host.processes[0].name = if t == 4 { "peak.exe" } else { "other.exe" }.into();
        journal.push(start + Duration::from_secs(t), &s, t > 0);
    }
    let ongoing = journal.report(900);
    let event = &ongoing.findings[0];
    assert_eq!(event.pattern, Pattern::Busy { seconds: 24. });
    assert_eq!((event.age, event.value), (0., 99.));
    assert_eq!(event.actor.as_ref().unwrap().name.as_ref(), "peak.exe");
    let leader = event.busy_leader.as_ref().unwrap();
    assert_eq!((&*leader.name, leader.seconds), ("other.exe", 23.));
    s.host.cpu_pct = 5.;
    for t in 25..=39 {
        journal.push(start + Duration::from_secs(t), &s, true);
    }
    assert_eq!(journal.report(900).findings[0].age, 15.);
}

#[test]
fn trends_split_intervals_at_real_minute_boundaries() {
    let start = Instant::now();
    let mut journal = Journal::default();
    let mut s = fixture();
    s.gpu.adapters.push(GpuAdapter::default());
    // The 58..63 interval overlaps the first minute by two seconds.
    for t in (0..=55)
        .step_by(5)
        .chain((58..=118).step_by(5))
        .chain([120])
    {
        s.host.cpu_pct = if t <= 58 {
            10.
        } else if t == 63 {
            70.
        } else {
            90.
        };
        s.gpu.adapters[0].usage_pct = Some(100. - s.host.cpu_pct);
        journal.push(start + Duration::from_secs(t), &s, t > 0);
    }
    let r = journal.report(900);
    assert_eq!(r.cpu_trend, Some((12., 89.)));
    assert_eq!(r.gpu_trend, Some((88., 11.)));
    assert!(journal.report(115).cpu_trend.is_some());
    assert!(journal.report(114).cpu_trend.is_none());
}

#[test]
fn trends_require_fifty_five_seconds_per_metric_in_each_minute() {
    let start = Instant::now();
    let mut journal = Journal::default();
    let mut s = fixture();
    s.gpu.adapters.push(GpuAdapter::default());
    for t in 0..=180 {
        s.host.cpu_pct = if t <= 120 { 70. } else { 40. };
        s.host.cpu_valid = !(61..=65).contains(&t);
        s.gpu.adapters[0].usage_pct = (!(121..=126).contains(&t)).then_some(50.);
        journal.push(start + Duration::from_secs(t), &s, t > 0);
    }
    let r = journal.report(900);
    assert_eq!(r.cpu_trend, Some((70., 40.)));
    assert_eq!(r.gpu_trend, None);
}

#[test]
fn energy_with_the_same_label_still_requires_the_same_boards() {
    let start = Instant::now();
    let mut journal = Journal::default();
    let mut s = fixture();
    for i in 0..2 {
        s.gpu.adapters.push(GpuAdapter {
            luid: i + 1,
            usage_pct: Some(20.),
            dedicated: true,
            power_w: Some(25.),
            ..Default::default()
        });
    }
    for i in 0..=4 {
        if i == 3 {
            s.gpu.adapters[1].physical_index = 1;
        }
        journal.push(start + Duration::from_secs(i), &s, i > 0);
    }
    let r = journal.report(900);
    assert_eq!(r.duration(Gpu), 4.);
    assert_eq!(r.duration(Power), 2.);
    assert_eq!(r.energy, Some((Rail::Components, 244. / 3600.)));
}

#[test]
fn memory_endpoints_must_be_comparable_throughout_the_window() {
    let start = Instant::now();
    let check = |pause, changed_capacity, gap_ms: u64| {
        let mut s = fixture();
        let mut journal = Journal::default();
        journal.push(start, &s, false);
        s.host.memory.used += 1 << 30;
        if changed_capacity {
            s.host.memory.total *= 2;
        }
        journal.push(start + Duration::from_secs(2), &s, !pause);
        s.host.memory.total = 8 << 30;
        journal.push(start + Duration::from_millis(2000 + gap_ms), &s, true);
        journal.report(900).memory_delta
    };
    assert_eq!(check(false, false, 7500), Some(1 << 30));
    assert_eq!(check(false, false, 7501), None);
    assert_eq!(check(true, false, 1000), None);
    assert_eq!(check(false, true, 1000), None);
}

#[test]
fn repeated_actor_names_share_storage_across_metrics_and_inbox_batches() {
    let start = Instant::now();
    let s = fixture();
    let mut journal = Journal::default();
    journal.push(start, &s, true);
    journal.push(start + Duration::from_secs(1), &s, true);
    let mut inbox = Journal::default();
    inbox.push(start + Duration::from_secs(2), &s, true);
    journal.append(inbox, false);
    let first = journal.records[0].actor(Cpu).unwrap().name.clone();
    for observation in &journal.records {
        for topic in [Cpu, Write] {
            assert!(Arc::ptr_eq(&first, &observation.actor(topic).unwrap().name));
        }
    }
}

#[test]
fn leaders_use_observed_seconds_not_sample_count_or_peak_size() {
    let start = Instant::now();
    let mut j = Journal::default();
    let mut s = fixture();
    s.gpu.adapters.push(GpuAdapter {
        usage_pct: Some(34.),
        ..Default::default()
    });
    s.gpu.adapters[0].processes.insert(
        1,
        crate::telemetry::gpu::ProcessGpu {
            usage_pct: Some(8.),
            ..Default::default()
        },
    );
    for (t, name) in [
        (0, "start"),
        (5, "steady"),
        (6, "spike"),
        (7, "spike"),
        (8, "spike"),
        (50, "sleep"),
        (55, "steady"),
    ] {
        s.host.processes[0].name = name.into();
        s.host.processes[0].cpu_pct = if name == "steady" { 17. } else { 79. };
        j.push(start + Duration::from_secs(t), &s, t > 0);
    }
    let report = j.report(900);
    let leader = report.cpu_leader.unwrap();
    assert_eq!((&*leader.name, leader.seconds), ("steady", 10.));
    assert_eq!(report.gpu_leader.unwrap().seconds, 10.);
    assert_eq!(j.report(3).cpu_leader.unwrap().seconds, 3.);
}

#[test]
fn peak_temperatures_skip_gaps_and_previous_graphics_cards() {
    let start = Instant::now();
    let mut j = Journal::default();
    let mut s = fixture();
    s.gpu.adapters.push(GpuAdapter::default());
    for (t, board, cpu, gpu) in [
        (0, 1, 93., 88.),
        (1, 1, 63., 74.),
        (2, 2, 61., 48.),
        (50, 2, 99., 99.),
        (55, 2, 52., 39.),
    ] {
        s.gpu.adapters[0].luid = board;
        s.gpu.adapters[0].temp_c = Some(gpu);
        s.power.cpu_temp_c = Some(cpu);
        j.push(start + Duration::from_secs(t), &s, t > 0);
    }
    let report = j.report(900);
    assert_eq!(
        (report.cpu_peak_c, report.gpu_peak_c),
        (Some(63.), Some(48.))
    );
    assert_eq!(j.report(5).cpu_peak_c, Some(52.));
}

#[test]
fn dropout_preserves_previous_gpu_and_energy_only_for_measured_intervals() {
    let start = Instant::now();
    let mut j = Journal::default();
    let mut s = fixture();
    s.gpu.adapters.push(GpuAdapter {
        luid: 42,
        dedicated: true,
        power_w: Some(108.),
        usage_pct: Some(91.),
        temp_c: Some(57.),
        vram_total: 8 << 30,
        vram_used: Some(4 << 30),
        ..Default::default()
    });
    for t in 0..=30 {
        j.push(start + Duration::from_secs(t), &s, t > 0);
    }
    s.gpu.adapters[0].power_w = None;
    j.push(start + Duration::from_secs(31), &s, true);
    assert_eq!(j.report(900).energy, Some((Rail::Components, 1.5)));
    s.gpu.adapters.clear();
    s.power.cpu_watts = None;
    j.push(start + Duration::from_secs(32), &s, true);
    let report = j.report(900);
    assert_eq!(report.covered, 32.);
    assert_eq!(report.gpu, Some(91.));
    assert_eq!(report.gpu_peak_c, Some(57.));
    assert_eq!(report.peak(Vram).unwrap().value, 50.);
    assert_eq!(report.duration(Gpu), 31.);
    assert_eq!(report.duration(Power), 30.);
    assert!(report.partial(Gpu) && report.partial(Power));
    assert_eq!(report.energy, Some((Rail::Components, 1.5)));
    assert_eq!(report.peak(Power).unwrap().rail, Rail::Components);
    assert_eq!(
        report.findings.iter().find(|f| f.topic == Gpu).unwrap().age,
        1.
    );
    assert_eq!(j.report(2).energy, Some((Rail::Package, 72. / 3600.)));
    assert_eq!(j.report(1).energy, None);
    assert_eq!(j.report(1).gpu, None);
}

#[test]
fn energy_selection_uses_clipped_time_and_skips_sleep_and_pause() {
    let start = Instant::now();
    let mut j = Journal::default();
    let mut s = fixture();
    for t in [0, 5, 10, 15, 20, 25, 30] {
        j.push(start + Duration::from_secs(t), &s, t > 0);
    }
    s.power.total_watts = Some(180.);
    // Large numbers of fast samples still only cover five seconds.
    for i in 1..=10 {
        j.push(start + Duration::from_millis(30_000 + i * 500), &s, true);
    }
    assert_eq!(j.report(900).energy, Some((Rail::Package, 0.6)));
    assert_eq!(j.report(16).duration(Power), 11.);
    assert_eq!(j.report(15).energy, Some((Rail::System, 0.25)));
    s.power.total_watts = Some(999.);
    s.gpu.adapters.push(GpuAdapter {
        usage_pct: Some(100.),
        ..Default::default()
    });
    j.push(start + Duration::from_secs(60), &s, true);
    j.push(start + Duration::from_secs(65), &s, false);
    let report = j.report(900);
    assert_eq!(report.gpu, None);
    assert_eq!(report.duration(Power), 30.);
    assert_eq!(report.energy, Some((Rail::Package, 0.6)));
    assert_eq!(j.report(30).energy, None);
}

#[test]
fn energy_matches_only_contributing_boards_regardless_of_adapter_order() {
    let start = Instant::now();
    let mut j = Journal::default();
    let mut s = fixture();
    for id in 0..3 {
        s.gpu.adapters.push(GpuAdapter {
            luid: id,
            dedicated: id > 0,
            power_w: Some(54.),
            usage_pct: Some(id as f32 * 10.),
            ..Default::default()
        });
    }
    for t in 0..=3 {
        j.push(start + Duration::from_secs(t), &s, t > 0);
        s.gpu.adapters.rotate_left(1);
    }
    let report = j.report(900);
    assert_eq!(report.gpu, Some(0.));
    assert_eq!(report.duration(Gpu), 1.);
    assert_eq!(report.energy, Some((Rail::Components, 0.15)));
    assert_eq!(report.duration(Power), 3.);
}

#[test]
fn identical_rail_and_board_still_require_the_same_meter() {
    let start = Instant::now();
    let mut j = Journal::default();
    let mut s = fixture();
    s.power.cpu_source = Some("Windows RAPL package");
    s.gpu.adapters.push(GpuAdapter {
        dedicated: true,
        power_w: Some(108.),
        power_source: Some("HWiNFO board"),
        ..Default::default()
    });
    for t in 0..=6 {
        if t == 5 {
            s.gpu.adapters[0].power_w = Some(32.);
            s.gpu.adapters[0].power_source = Some("HWiNFO ASIC");
        }
        if t == 6 {
            s.power.cpu_source = Some("Windows CPU rails");
        }
        j.push(start + Duration::from_secs(t), &s, t > 0);
    }
    let report = j.report(900);
    assert_eq!(report.duration(Power), 4.);
    assert_eq!(report.energy, Some((Rail::Components, 0.2)));
    assert_eq!(j.report(2).duration(Power), 1.);

    for t in 7..=10 {
        s.power.total_source = Some(if t == 10 {
            "Battery discharge"
        } else {
            "PSU input"
        });
        s.power.total_watts = Some(if t == 10 { 50. } else { 240. });
        j.push(start + Duration::from_secs(t), &s, true);
    }
    let report = j.report(4);
    assert_eq!(report.duration(Power), 3.);
    assert_eq!(report.energy, Some((Rail::System, 0.2)));
}

#[test]
fn busy_leader_is_weighted_within_one_run_and_independent_of_absolute_peak() {
    let start = Instant::now();
    let mut j = Journal::default();
    let mut s = fixture();
    for (t, name, pct) in [
        (0, "baseline", 100.),
        (5, "long", 90.),
        (10, "long", 90.),
        (15, "long", 90.),
        (16, "short", 94.),
        (17, "short", 90.),
        (18, "short", 90.),
        (19, "short", 90.),
        (20, "short", 90.),
        (21, "paused", 100.),
        (26, "outside", 99.),
        (31, "outside", 90.),
        (36, "outside", 90.),
        (41, "outside", 40.),
    ] {
        s.host.processes[0].name = name.into();
        s.host.cpu_pct = pct;
        j.push(start + Duration::from_secs(t), &s, t != 0 && t != 21);
    }
    let report = j.report(900);
    let f = &report.findings[0];
    assert_eq!(f.pattern, Pattern::Busy { seconds: 20. });
    assert_eq!((f.age, f.value), (21., 94.));
    assert_eq!(&*f.actor.as_ref().unwrap().name, "short");
    let leader = f.busy_leader.as_ref().unwrap();
    assert_eq!((&*leader.name, leader.seconds), ("long", 15.));
    let peak = report.peak(Cpu).unwrap();
    assert_eq!((peak.age, peak.value), (15., 99.));
    assert_eq!(&*peak.actor.as_ref().unwrap().name, "outside");
    assert!(peak.busy_leader.is_none());
    assert_eq!(&*report.cpu_leader.unwrap().name, "outside");
}

#[test]
fn process_disk_bytes_use_rates_and_actual_time_at_both_cadences() {
    for step_ms in [500, 5_000] {
        let mut j = Journal::default();
        let start = Instant::now();
        let mut s = fixture();
        s.host.disk.write_bps = 12 << 20;
        s.host.disk.read_bps = 15 << 20;
        s.host.processes[0].write_bps = 10 << 20;
        s.host.processes.push(ProcessSample {
            pid: 2,
            name: "reader.exe".into(),
            rates_valid: true,
            disk_specific: true,
            read_bps: 11 << 20,
            ..Default::default()
        });
        for i in 0..=60_000 / step_ms {
            j.push(start + Duration::from_millis(i * step_ms), &s, i > 0);
        }
        let report = j.report(900);
        let read = report.read_leader.unwrap();
        let write = report.write_leader.unwrap();
        assert_eq!((&*read.name, read.bytes), ("reader.exe", 660 << 20));
        assert_eq!((&*write.name, write.bytes), ("work.exe", 600 << 20));
        assert_eq!(j.report(3).write_leader.unwrap().bytes, 30 << 20);
    }
}

#[test]
fn disk_leaders_exclude_gaps_generic_io_and_unobserved_intervals() {
    let mut j = Journal::default();
    let start = Instant::now();
    let mut s = fixture();
    for t in [0, 5, 6, 7, 8, 9, 10, 11, 12, 50, 55] {
        let p = &mut s.host.processes[0];
        let steady = t == 5 || t == 55;
        p.name = if steady { "steady" } else { "spike" }.into();
        p.write_bps = (if steady { 10 } else { 35 }) << 20;
        p.disk_specific = t != 8;
        p.rates_valid = t != 9;
        s.host.disk.valid = t != 10;
        s.host.processes_valid = t != 11;
        j.push(start + Duration::from_secs(t), &s, t > 0 && t != 12);
    }
    let leader = j.report(900).write_leader.unwrap();
    assert_eq!((&*leader.name, leader.bytes), ("steady", 100 << 20));
    // After t=7 there is only one valid measurement, from t=50 to t=55.
    assert_eq!(j.report(48).write_leader.unwrap().bytes, 50 << 20);
    assert!(j.report(900).read_leader.is_none());
}

#[test]
fn absolute_peak_is_independent_of_a_later_smaller_burst() {
    let start = Instant::now();
    let mut j = Journal::default();
    let mut s = fixture();
    for t in 0..=66 {
        let (name, mib) = match t {
            1 => ("early", 500),
            66 => ("late", 10),
            _ => ("steady", 1),
        };
        s.host.disk.write_bps = mib << 20;
        s.host.processes[0].name = name.into();
        s.host.processes[0].write_bps = mib << 20;
        j.push(start + Duration::from_secs(t), &s, t > 0);
    }
    let report = j.report(900);
    let burst = report.findings.iter().find(|f| f.topic == Write).unwrap();
    assert!(matches!(burst.pattern, Pattern::Burst { .. }));
    assert_eq!(burst.value, 10. * MIB);
    assert_eq!(&*burst.actor.as_ref().unwrap().name, "late");
    let peak = report.peak(Write).unwrap();
    assert_eq!(peak.pattern, Pattern::Peak);
    assert_eq!((peak.value, peak.age), (500. * MIB, 65.));
    assert_eq!(&*peak.actor.as_ref().unwrap().name, "early");
    assert_eq!(report.write_leader.unwrap().bytes, 500 << 20);
}

#[test]
fn tiny_relative_blips_rank_below_large_ram_changes_but_sustained_transfers_win() {
    let start = Instant::now();
    for step_ms in [500, 5_000] {
        for sustained in [false, true] {
            let mut j = Journal::default();
            let mut s = fixture();
            s.host.cpu_pct = 5.;
            s.host.memory.total = 32 << 30;
            for i in 0..=60_000 / step_ms {
                let t = i * step_ms;
                if t == 60_000 {
                    s.host.memory.used += 10 << 30;
                    s.host.network.down_bps = 1 << 19;
                }
                if sustained && t > 50_000 {
                    s.host.network.down_bps = 50 << 20;
                }
                j.push(start + Duration::from_millis(t), &s, t > 0);
            }
            let report = j.report(900);
            let burst = report
                .findings
                .iter()
                .find(|f| f.topic == Download)
                .unwrap();
            assert!(matches!(burst.pattern, Pattern::Burst { .. }));
            assert_eq!(
                report.findings[0].topic,
                if sustained { Download } else { Memory }
            );
        }
    }
}

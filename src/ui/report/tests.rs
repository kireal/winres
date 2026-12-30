use super::*;
use crate::ui::{
    Dialog,
    tests::{click_label, designs, fixture, guide_navigation::check_avatar, key, labels, render},
};
use eframe::egui::Event as Input;

fn sample(hosts: usize, minutes: usize, step: usize) -> Report {
    let u = Usage {
        avg_cpu_pct: Some(25.),
        avg_spare_cores: Some(6.),
        min_available_ram_gib: Some(12.),
        min_free_disk_gib: Some(64.),
        disk_bps: Some(4096.),
        network_bps: Some(2048.),
        coverage_pct: 100.,
        cpu_coverage_pct: 100.,
        ram_coverage_pct: 100.,
        disk_coverage_pct: 100.,
        network_coverage_pct: 100.,
        observed_core_hours: 8.,
        busy_core_hours: 2.,
        spare_core_hours: 6.,
        fit_minutes: step,
        eligible_minutes: step,
        process_minutes: step,
        app_minutes: vec![1, 0],
        app_samples: vec![
            analysis::AppSamples {
                appearances: 3,
                sum_cpu_pct: 46.5,
                peak_memory_bytes: 9 << 20,
            },
            Default::default(),
        ],
        leader: Some("cargo".into()),
        ..Default::default()
    };
    let mut points = vec![u.clone(); minutes / step];
    points[1] = Usage::default();
    let mut data = Report {
        start_ms: 1_800_000_000_000,
        minutes,
        step_minutes: step,
        need: Profile::RustBuild.need(),
        swarm: u.clone(),
        apps: ["cargo", "python"]
            .into_iter()
            .map(|name| analysis::App {
                name: name.into(),
                appearances: 1,
                ..Default::default()
            })
            .collect(),
        hosts: (1..=hosts)
            .map(|i| Host {
                id: i as i64,
                name: format!("Test host {i}"),
                summary: u.clone(),
                points: points.clone(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    data.end_ms = data.start_ms + minutes as i64 * 60_000;
    data.events.push(Event {
        host: hosts as i64,
        at_ms: data.start_ms + 37 * 60_000,
        kind: Kind::CpuJump,
        value: 80.,
        baseline: Some(25.),
        leaders: vec!["cargo".into()],
    });
    data
}

fn loaded(data: Report) -> State {
    let mut state = State {
        minutes: data.minutes,
        ..Default::default()
    };
    state.replay.select_latest(&data);
    state.result = Some(Ok(data));
    state
}

const TRACKS: [(&str, Metric); 5] = [
    ("Free RAM", Metric::Ram),
    ("Network", Metric::Network),
    ("Disk I/O", Metric::Disk),
    ("Job fit", Metric::Fit(Profile::RustBuild)),
    ("Apps", Metric::AppCpu),
];

#[test]
fn report_footers_follow_the_theme_across_history_and_frozen_tasks() {
    let (ctx, mut app) = fixture();
    let size = vec2(1100., 720.);
    app.private = true;
    app.byte.enabled = false;
    app.dialog = Some(Dialog::Report);
    app.report = loaded(sample(4, 60, 1));

    let check = |app: &mut crate::ui::App, edge: f32| {
        let frame = render(&ctx, app, size, vec![]);
        let (_, r) = check_avatar(&ctx, &frame, app.theme.id, edge);
        assert!(r.center().y > size.y * 0.6, "expected the footer portrait");
        if !app.report.is_tasks() && app.report.replay.metric.is_app() {
            let picker = labels(&frame).find(|(s, _)| *s == "cargo").unwrap().1;
            assert!(
                frame.shapes.iter().any(|s| {
                    matches!(&s.shape, Shape::Rect(field)
                    if field.rect.contains_rect(picker)
                        && field.rect.height() < 32.
                        && field.fill == app.theme.raised)
                }),
                "the app picker must use the active theme"
            );
        }
    };
    for theme in designs() {
        app.theme = theme;
        app.theme.install(&ctx);
        // The guide follows theme changes even while the readings are frozen.
        if app.report.is_tasks() {
            check(&mut app, 40.);
            click_label(&ctx, &mut app, size, "History");
        }
        for (label, metric) in TRACKS.into_iter().chain([("CPU", Metric::Cpu)]) {
            click_label(&ctx, &mut app, size, label);
            assert_eq!(app.report.replay.metric, metric);
            check(&mut app, 48.);
        }
        click_label(&ctx, &mut app, size, "Tasks now");
        assert!(app.report.tasks_live());
        check(&mut app, 40.);
        click_label(&ctx, &mut app, size, "Freeze");
        assert!(!app.report.tasks_live());
        check(&mut app, 40.);
    }
}

#[test]
fn frozen_replay_supports_motion_keys_gaps_and_clicks_without_requerying() {
    let size = vec2(1100., 720.);
    let (ctx, mut app) = fixture();
    app.dialog = Some(Dialog::Report);
    app.report = loaded(sample(4, 60, 1));
    let frame = |app: &mut crate::ui::App, events| render(&ctx, app, size, events);
    frame(&mut app, vec![]);
    assert!(!app.can_mirror());
    assert_eq!(app.report.replay.bin, 59);
    frame(&mut app, vec![key(Key::ArrowLeft), key(Key::ArrowDown)]);
    assert_eq!((app.report.replay.bin, app.report.replay.host), (58, 1));
    let out = frame(&mut app, vec![]);
    let y = labels(&out)
        .find(|(s, _)| *s == "Test host 1")
        .unwrap()
        .1
        .center()
        .y
        + 7.;
    frame(&mut app, vec![Input::PointerMoved(pos2(530., y))]);
    assert_eq!(app.report.replay.host, 0);
    assert!((23..35).contains(&app.report.replay.bin));
    for (label, metric) in TRACKS {
        click_label(&ctx, &mut app, size, label);
        assert_eq!(app.report.replay.metric, metric);
        if matches!(metric, Metric::Fit(_)) {
            let bin = app.report.replay.bin;
            click_label(&ctx, &mut app, size, "python-heavy");
            assert_eq!(app.report.replay.bin, bin);
            assert_eq!(app.report.replay.metric, Metric::Fit(Profile::PythonHeavy));
            assert!(app.report.result.is_some() && app.report.pending.is_none());
        }
    }
    app.report.replay.seek(1, 0);
    let out = frame(&mut app, vec![]);
    assert!(labels(&out).any(|(s, _)| s.contains("No readings")));
    click_label(&ctx, &mut app, size, "Replay");
    assert!(app.report.replay.next.is_some());
    click_label(&ctx, &mut app, size, "Pause");
    assert!(app.report.replay.next.is_none());
    let out = frame(&mut app, vec![]);
    let jump = labels(&out)
        .find(|(s, _)| s.starts_with("CPU jump"))
        .unwrap()
        .0;
    click_label(&ctx, &mut app, size, jump);
    assert_eq!(app.report.replay.metric, Metric::Cpu);
    assert_eq!((app.report.replay.host, app.report.replay.bin), (3, 37));
    let out = frame(&mut app, vec![]);
    assert!(labels(&out).any(|(s, _)| s.contains("cargo")));
    assert!(app.report.pending.is_none());
    frame(&mut app, vec![key(Key::Escape)]);
    assert!(app.dialog.is_none() && app.report.result.is_none());
}

#[test]
fn weekly_replay_reveals_offscreen_hosts_and_survives_missing_names() {
    for (count, size) in [
        (1, vec2(960., 630.)),
        (13, vec2(960., 630.)),
        (20, vec2(1760., 930.)),
    ] {
        let (ctx, mut app) = fixture();
        app.dialog = Some(Dialog::Report);
        let mut data = sample(count, 10080, 60);
        data.events.push(Event {
            host: count as i64,
            at_ms: data.start_ms + 125 * 60_000,
            kind: Kind::DiskPeak,
            value: 450_000_000.,
            baseline: None,
            leaders: Vec::new(),
        });
        data.apps.clear();
        for host in &mut data.hosts {
            host.points.last_mut().unwrap().coverage_pct = 0.;
        }
        app.report = loaded(data);
        assert_eq!(app.report.replay.bin, 166);
        click_label(&ctx, &mut app, size, "Apps");
        let out = render(&ctx, &mut app, size, vec![]);
        assert!(labels(&out).any(|(s, _)| s.contains("No saved names")));
        for prefix in ["CPU jump", "Peak I/O"] {
            assert!(
                out.shapes.iter().any(|shape| {
                    matches!(&shape.shape, Shape::Text(t)
                    if t.galley.text().starts_with(prefix)
                        && t.galley.text().ends_with(&format!("Test host {count}"))
                        && !t.galley.elided)
                }),
                "truncated {prefix} host at {size:?}"
            );
        }
        let disk = labels(&out)
            .find(|(s, _)| s.starts_with("Peak I/O"))
            .unwrap()
            .0;
        click_label(&ctx, &mut app, size, disk);
        assert_eq!(app.report.replay.metric, Metric::Disk);
        assert_eq!(app.report.replay.bin, 2);
        let jump = labels(&out)
            .find(|(s, _)| s.starts_with("CPU jump"))
            .unwrap()
            .0;
        click_label(&ctx, &mut app, size, jump);
        assert_eq!(app.report.replay.bin, 0);
        assert_eq!(app.report.replay.host, count - 1);
        let out = render(&ctx, &mut app, size, vec![]);
        assert!(labels(&out).any(|(s, r)| s == format!("Test host {count}")
            && r.bottom() < size.y
            && r.top() > 0.));
        assert!(out.shapes.iter().all(|s| s.clip_rect.is_finite()));
    }
}

#[test]
fn late_read_cannot_reopen_dismissed_data_or_override_new_range() {
    let (tx, rx) = mpsc::channel();
    let mut state = State {
        pending: Some(rx),
        ..Default::default()
    };
    state.dismiss();
    assert!(state.pending.is_some());
    tx.send(Ok(sample(1, 60, 1))).unwrap();
    state.poll();
    assert!(state.pending.is_none() && state.result.is_none());
    let (tx, rx) = mpsc::channel();
    state.pending = Some(rx);
    state.discard = false;
    state.invalidate();
    tx.send(Err("old range")).unwrap();
    state.poll();
    assert!(state.pending.is_none() && state.result.is_none());
}

#[test]
fn snapshot_waits_for_report_or_closes_on_timeout_without_saving() {
    let (ctx, mut app) = fixture();
    let (tx, rx) = mpsc::channel();
    app.dialog = Some(Dialog::Report);
    app.report.pending = Some(rx);
    crate::ui::tests::check_delayed_snapshot(&ctx, &mut app, || {
        tx.send(Ok(sample(2, 60, 1))).unwrap();
    });
    let (_tx, rx) = mpsc::channel();
    app.report.invalidate();
    app.report.pending = Some(rx);
    app.capture = Some(crate::ui::Capture {
        deadline: std::time::Instant::now() - Duration::from_secs(11),
        destination: Some("unused".into()),
    });
    let out = ctx.run_logic(&RawInput::default(), |ctx| app.screenshot(ctx));
    let mut commands = out.viewport_commands.values().flatten();
    assert!(matches!(commands.next(), Some(ViewportCommand::Close)));
    assert!(commands.next().is_none());
    assert!(app.capture.unwrap().destination.is_none());
}

#[test]
fn refresh_follows_app_and_host_across_reordered_and_missing_rows() {
    let mut state = loaded(sample(4, 60, 1));
    state.replay.metric = Metric::App;
    state.replay.app = 1;
    state.replay.host = 2;
    let mut reload = |data| {
        state.invalidate();
        let (tx, rx) = mpsc::channel();
        state.pending = Some(rx);
        tx.send(Ok(data)).unwrap();
        state.poll();
        assert_eq!(state.replay.metric, Metric::App);
        (state.replay.app, state.replay.host)
    };
    assert_eq!(reload(sample(4, 60, 1)), (1, 2));
    let mut day = sample(4, 1440, 5);
    day.hosts.swap(2, 1);
    day.apps.swap(0, 1);
    assert_eq!(reload(day), (0, 1));
    let mut missing = sample(1, 60, 1);
    missing.apps.clear();
    assert_eq!(reload(missing), (0, 0));
}

#[test]
fn missing_minutes_are_distinct_from_measured_zeros() {
    let u = Usage {
        fit_minutes: 0,
        eligible_minutes: 1,
        process_minutes: 1,
        app_minutes: vec![0],
        ..Default::default()
    };
    for m in [Metric::Fit(Profile::RustBuild), Metric::App] {
        assert_eq!(m.label(&u, 0), "0/1");
        assert_eq!(m.value(&Usage::default(), 0), None);
    }
}

#[test]
fn app_picker_changes_the_track_and_keeps_a_frozen_cursor() {
    let (ctx, mut app) = fixture();
    let size = vec2(960., 630.);
    app.dialog = Some(Dialog::Report);
    app.report = loaded(sample(4, 60, 1));
    click_label(&ctx, &mut app, size, "Apps");
    let cursor = app.report.replay.bin;
    let output = render(&ctx, &mut app, size, vec![]);
    assert!(labels(&output).any(|(s, _)| s == "15.5%"));
    assert!(labels(&output).any(|(s, _)| s.ends_with("1 appearance")));
    assert!(
        labels(&output).any(
            |(s, _)| s.contains("15.5% host CPU when listed") && s.contains("9.0 MiB peak RAM")
        )
    );
    click_label(&ctx, &mut app, size, "RAM");
    assert_eq!(app.report.replay.metric, Metric::AppMemory);
    let output = render(&ctx, &mut app, size, vec![]);
    assert!(labels(&output).any(|(s, _)| s == "9.0 MiB"));
    click_label(&ctx, &mut app, size, "Seen");
    assert_eq!(app.report.replay.metric, Metric::App);
    click_label(&ctx, &mut app, size, "CPU %");
    assert_eq!(app.report.replay.metric, Metric::AppCpu);
    click_label(&ctx, &mut app, size, "cargo");
    click_label(&ctx, &mut app, size, "python");
    assert_eq!(app.report.replay.app, 1);
    assert_eq!(app.report.replay.bin, cursor);
    let output = render(&ctx, &mut app, size, vec![]);
    assert!(labels(&output).any(|(s, _)| s.contains("python") && s.contains("Unlisted")));
    assert!(!app.can_mirror());
}

#[test]
fn history_toolbar_buttons_fit_next_to_search_and_open_the_intended_sheet() {
    for size in [vec2(960., 630.), vec2(1300., 720.), vec2(1760., 930.)] {
        for (label, dialog) in [
            ("Trees", Dialog::Tree),
            ("Fleets", Dialog::Fleets),
            ("Report", Dialog::Report),
            ("Agents", Dialog::Agents),
        ] {
            let (ctx, mut app) = fixture();
            app.table.pane = crate::ui::Pane::Swarm;
            app.byte.enabled = true;
            render(&ctx, &mut app, size, vec![]);
            let frame = render(&ctx, &mut app, size, vec![]);
            assert!(!labels(&frame).any(|(s, _)| s == "Fleets"));
            app.swarm.show_fleets = true;
            let frame = render(&ctx, &mut app, size, vec![]);
            let bounds = |name: &str| {
                labels(&frame)
                    .find(|(s, _)| *s == name)
                    .unwrap_or_else(|| panic!("Missing {name} at {size:?}"))
                    .1
            };
            assert!(bounds("Trees").right() < bounds("Fleets").left());
            assert!(bounds("Fleets").right() < bounds("Agents").left());
            assert!(bounds("Agents").right() < bounds("Report").left());
            assert!(bounds("Report").right() < bounds("Add Host").left());
            // Switch via an egui pointer release. The fixture has no
            // connection to a real recorder or the user's preferences.
            let pt = bounds(label).center();
            let input = |pressed| {
                vec![
                    Input::PointerMoved(pt),
                    Input::PointerButton {
                        pos: pt,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ]
            };
            render(&ctx, &mut app, size, input(true));
            // Seed the destination before the frame that opens the modal.
            if label == "Report" {
                app.report = loaded(sample(4, 60, 1));
            } else if label == "Fleets" {
                app.fleets = Some(crate::ui::fleets::Panel::empty_fixture());
            } else if label == "Agents" {
                app.agents = Some(crate::ui::agents::Board::empty_fixture());
            }
            render(&ctx, &mut app, size, input(false));
            assert_eq!(app.dialog, Some(dialog));
            assert!(!app.can_mirror());
        }
    }
}

#[test]
fn an_empty_archive_offers_settings_without_turning_on_recording() {
    for size in [vec2(960., 630.), vec2(1760., 930.)] {
        let (ctx, mut app) = fixture();
        render(&ctx, &mut app, size, vec![]);
        app.report.result = Some(Err(analysis::NO_HISTORY));
        let mut shortcut = key(Key::R);
        if let Input::Key { modifiers, .. } = &mut shortcut {
            modifiers.ctrl = true;
            modifiers.command = true;
        }
        render(&ctx, &mut app, size, vec![shortcut]);
        assert_eq!(app.dialog, Some(Dialog::Report));
        let frame = render(&ctx, &mut app, size, vec![]);
        assert!(labels(&frame).any(|(s, _)| s == "No history saved yet"));
        click_label(&ctx, &mut app, size, "History settings");
        assert_eq!(
            app.dialog,
            Some(Dialog::Recording {
                from_settings: false
            })
        );
        assert_eq!(app.recorder.mode, crate::archive::Mode::Off);
    }
}

#[test]
fn tasks_now_works_from_this_pc_and_returns_to_the_same_history_cursor() {
    let size = vec2(960., 630.);
    let (ctx, mut app) = fixture();
    app.private = true;
    app.dialog = Some(Dialog::Report);
    app.report = loaded(sample(4, 60, 1));
    app.report.replay.seek(20, 2);
    click_label(&ctx, &mut app, size, "Tasks now");
    let out = render(&ctx, &mut app, size, vec![]);
    assert!(app.report.tasks_live() && !app.can_mirror());
    assert!(labels(&out).any(|(t, _)| t == "TASK REPORT"));
    assert!(labels(&out).any(|(t, _)| t == "This PC"));
    assert!(!labels(&out).any(|(t, _)| t == "Replay" || t == "Personal Swarm"));
    click_label(&ctx, &mut app, size, "History");
    assert!(!app.report.is_tasks());
    assert_eq!((app.report.replay.bin, app.report.replay.host), (20, 2));
    assert!(app.task_feed.is_none());
}

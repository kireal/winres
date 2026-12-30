//! In-memory exercises. No SSH, preferences or saved machine names.
use super::*;
use crate::ui::{
    App, Dialog,
    tests::{click_at, click_label, designs, fixture, key, labels, render},
};

fn host(name: &str, label: &str) -> Peer {
    Peer::new(Host::new(name, label).unwrap())
}
fn reading(cpu: f32) -> Reading {
    Reading {
        platform: Platform::Mac,
        capacity: Some(10.),
        system_space: Some([64 << 30, 256 << 30]),
        cpu: Some(cpu),
        memory: Some([6 << 30, 8 << 30]),
        disk: Some([7612, 42]),
        network: Some([741, 0]),
    }
}

#[test]
fn leaving_pausing_and_resuming_cannot_mix_measurements_or_restore_stale_data() {
    let ctx = Context::default();
    let mut v = View::new(false);
    v.peers = vec![host("desk", ""), host("laptop", "")];
    v.sync(&ctx, true, false, 2000, None);
    let now = Instant::now();
    let live = Status::Live(now, reading(42.));
    let late = Status::Live(now - STALE, reading(91.));
    v.peers[0].watch.send_test_status(live);
    v.peers[1].watch.send_test_status(late);
    v.sync(&ctx, true, false, 2000, None);
    assert_eq!(v.peers[0].data(now, false), Some(reading(42.)));
    assert_eq!(v.peers[1].state(now, false).0, "Delayed");
    assert!(v.peers[1].data(now, false).is_none());
    let previous = v.peers[0].watch.clone();
    v.sync(&ctx, true, true, 2000, None);
    previous.send_test_status(late);
    v.sync(&ctx, true, true, 2000, None);
    assert_eq!(v.peers[0].data(now + STALE, true), Some(reading(42.)));
    assert!(v.peers[1].data(now, true).is_none());
    v.sync(&ctx, true, false, 2000, None);
    assert_eq!(v.peers[0].status, Status::Connecting);
    assert_eq!(
        v.peers[0]
            .history
            .series(Metric::Cpu, 60)
            .points
            .last()
            .unwrap()
            .1,
        None
    );
    v.peers[0].watch.send_test_status(live);
    v.sync(&ctx, true, false, 2000, None);
    v.sync(&ctx, false, false, 2000, None);
    assert!(v.peers[0].history.series(Metric::Cpu, 60).points.is_empty());
    v.sync(&ctx, true, true, 2000, None);
    assert_eq!(v.peers[0].data(now, true), None);
}

#[test]
fn switching_views_does_not_restart_a_held_or_declined_connection() {
    let ctx = Context::default();
    let mut v = View::new(false);
    v.peers = vec![host("desk", ""), host("laptop", "")];
    v.sync(&ctx, true, false, 2000, None);
    let denied = Status::Trouble(Failure::Agent, None);
    v.peers[0].watch.send_test_status(denied);
    v.disconnect(1);
    v.sync(&ctx, true, false, 2000, None);
    v.sync(&ctx, true, true, 2000, None);
    assert_eq!(v.peers[0].state(Instant::now(), true).0, "Key locked");
    assert!(v.peers[0].hint(true).contains("agent"));
    v.sync(&ctx, false, false, 2000, None);
    v.sync(&ctx, true, false, 2000, None);
    assert_eq!(v.peers[0].status, denied);
    assert_eq!(v.peers[1].state(Instant::now(), false).0, "Disconnected");
    v.retry(0);
    v.retry(1);
    v.sync(&ctx, true, false, 2000, None);
    assert!(
        v.peers
            .iter()
            .all(|p| !p.held && p.status == Status::Connecting)
    );
}

#[test]
fn this_pc_stays_first_and_missing_values_sort_last_in_both_directions() {
    let mut v = View::new(false);
    v.peers = vec![host("studio", "B"), host("air", "A"), host("lab", "C")];
    let now = Instant::now();
    v.peers[0].status = Status::Live(now, reading(12.));
    v.peers[1].status = Status::Live(now, reading(77.));
    v.rebuild();
    assert_eq!(v.order, [0, 2, 1, 3]);
    v.cycle_sort(false);
    assert_eq!(v.column, list::Column::Cpu);
    v.rebuild();
    assert_eq!(v.order, [0, 2, 1, 3]);
    v.cycle_sort(true);
    v.rebuild();
    assert_eq!(v.order, [0, 1, 2, 3]);
    v.navigate(1);
    v.navigate(1);
    assert_eq!(v.selection(), Some(1));
    v.filter = "AIR".into();
    v.rebuild();
    assert_eq!(v.order, [0, 2]);
    assert_eq!(v.selection(), None);
    v.filter = "missing".into();
    v.rebuild();
    assert_eq!(v.order, [0]);
}

#[test]
fn keyboard_changes_panes_and_never_toggles_swarm_while_typing() {
    let (ctx, mut app) = fixture();
    let size = vec2(1180., 766.);
    let frame = |app: &mut App, events| render(&ctx, app, size, events);
    frame(&mut app, vec![]);
    frame(&mut app, vec![key(Key::M)]);
    assert_eq!(app.table.pane, Pane::Swarm);
    frame(&mut app, vec![key(Key::Slash)]);
    frame(
        &mut app,
        vec![key(Key::M), key(Key::C), Event::Text("mc".into())],
    );
    assert_eq!(app.table.pane, Pane::Swarm);
    assert_eq!(app.swarm.filter, "mc");
    frame(&mut app, vec![key(Key::Escape)]);
    frame(&mut app, vec![]);
    assert!(app.swarm.filter.is_empty());
    frame(&mut app, vec![key(Key::ArrowDown)]);
    frame(&mut app, vec![key(Key::Enter)]);
    assert_eq!(app.dialog, Some(Dialog::Machine(0)));
    frame(&mut app, vec![]);
    frame(&mut app, vec![key(Key::Escape)]);
    frame(&mut app, vec![key(Key::C)]);
    assert_eq!(app.table.pane, Pane::Containers);
    frame(&mut app, vec![key(Key::M)]);
    frame(&mut app, vec![key(Key::M)]);
    assert_eq!(app.table.pane, Pane::Processes);
}

#[test]
fn tabs_stay_in_place_across_clicks_grouping_and_filtered_counts() {
    for size in [vec2(960., 630.), vec2(1760., 930.)] {
        let (ctx, mut app) = fixture();
        app.byte.enabled = true;
        app.table.filter = "Worker".into();
        let positions = |app: &mut App| {
            let out = render(&ctx, app, size, vec![]);
            ["Processes", "Containers", "Swarm"].map(|label| {
                labels(&out)
                    .filter(|(s, _)| *s == label)
                    .map(|(_, r)| r.center())
                    .last()
                    .unwrap()
            })
        };
        for _ in 0..3 {
            positions(&mut app);
        }
        let initial = positions(&mut app);
        assert!(initial[0].x < initial[1].x && initial[1].x < initial[2].x);
        assert!(initial.iter().all(|p| (p.y - initial[0].y).abs() < 1.));
        app.table.toggle_grouping();
        for (label, pane) in [
            ("Containers", Pane::Containers),
            ("Containers", Pane::Containers),
            ("Swarm", Pane::Swarm),
            ("Processes", Pane::Processes),
            ("Swarm", Pane::Swarm),
            ("Containers", Pane::Containers),
            ("Processes", Pane::Processes),
        ] {
            click_label(&ctx, &mut app, size, label);
            assert_eq!(app.table.pane, pane);
            assert_eq!(positions(&mut app), initial);
        }
        assert!(app.table.grouped);
        assert_eq!(app.table.filter, "Worker");
    }
}

#[test]
fn settings_add_by_enter_open_a_row_and_remove_only_after_confirmation() {
    let (ctx, mut app) = fixture();
    let size = vec2(1180., 766.);
    app.dialog = Some(Dialog::Settings);
    click_label(&ctx, &mut app, size, "Swarm");
    assert_eq!(app.dialog, Some(Dialog::Swarm));
    for _ in 0..3 {
        render(&ctx, &mut app, size, vec![]);
    }
    assert!(ctx.memory(|m| m.has_focus(address_id())));
    render(
        &ctx,
        &mut app,
        size,
        vec![Event::Text("studio.local".into())],
    );
    render(&ctx, &mut app, size, vec![key(Key::Enter)]);
    assert_eq!(app.dialog, None);
    assert_eq!(app.table.pane, Pane::Swarm);
    assert_eq!(
        app.swarm.hosts(),
        vec![Host::new("studio.local", "").unwrap()]
    );
    assert!(!app.swarm.persist);
    click_label(&ctx, &mut app, size, "studio.local");
    assert_eq!(app.dialog, Some(Dialog::Machine(1)));
    click_label(&ctx, &mut app, size, "Edit");
    assert_eq!(app.dialog, Some(Dialog::Swarm));
    render(&ctx, &mut app, size, vec![]);
    let out = render(&ctx, &mut app, size, vec![]);
    let pos = labels(&out)
        .find(|(s, _)| *s == "Remove")
        .unwrap()
        .1
        .center();
    click_at(&ctx, &mut app, size, pos);
    let out = render(&ctx, &mut app, size, vec![]);
    assert!(labels(&out).any(|(s, r)| s == "Cancel" && r.contains(pos)));
    click_at(&ctx, &mut app, size, pos);
    assert_eq!(app.swarm.peers.len(), 1);
    assert!(labels(&render(&ctx, &mut app, size, vec![])).any(|(s, _)| s == "Remove"));
    click_label(&ctx, &mut app, size, "Remove");
    assert_eq!(app.swarm.peers.len(), 1);
    click_label(&ctx, &mut app, size, "Remove Host");
    assert!(app.swarm.peers.is_empty());
    click_label(&ctx, &mut app, size, "Open Swarm");
    assert_eq!(app.dialog, None);
}

#[test]
fn compact_swarm_keeps_host_warnings_and_editor_actions_in_view() {
    let size = vec2(960., 630.);
    for theme in designs() {
        let (ctx, mut app) = fixture();
        app.theme = theme;
        app.theme.install(&ctx);
        app.private = true;
        app.table.pane = Pane::Swarm;
        app.swarm.show_fleets = true;
        app.swarm.peers = (1..=5)
            .map(|i| host(&format!("build-{i}"), &format!("Build {i}")))
            .collect();
        render(&ctx, &mut app, size, vec![]);
        app.swarm.peers[1].status = Status::Trouble(Failure::CheckKey, None);

        // A text galley can exist even when the scroll area's scissor cuts
        // through the last row. Check the painted extent before clicking.
        let visible = |out: &FullOutput, text: &str| {
            out.shapes
                .iter()
                .find_map(|s| {
                    let Shape::Text(t) = &s.shape else {
                        return None;
                    };
                    let r = Rect::from_min_size(t.pos, t.galley.size());
                    (t.galley.text() == text && s.clip_rect.contains_rect(r)).then_some(r)
                })
                .unwrap_or_else(|| panic!("clipped or missing {text}"))
        };
        let out = render(&ctx, &mut app, size, vec![]);
        let warning = visible(&out, "Verify key");
        assert!(visible(&out, "Build 2").bottom() <= warning.top());
        click_at(&ctx, &mut app, size, warning.center());
        assert_eq!(app.dialog, Some(Dialog::Machine(2)));
        click_label(&ctx, &mut app, size, "Containers");
        assert!(app.swarm.peers[1].watch.host.containers);
        let out = render(&ctx, &mut app, size, vec![]);
        let offline = visible(
            &out,
            "Process readings are unavailable while this host is offline.",
        );
        let waiting = visible(&out, "Waiting for the host…");
        assert_eq!(offline.center().y, waiting.center().y);
        click_label(&ctx, &mut app, size, "Edit");
        assert_eq!(app.dialog, Some(Dialog::Swarm));
        click_label(&ctx, &mut app, size, "Windows via WSL");
        let out = render(&ctx, &mut app, size, vec![]);
        assert!(visible(&out, "SSH  ·  build-4").bottom() < visible(&out, "Open Swarm").top());
        click_label(&ctx, &mut app, size, "Save & connect");
        let saved = &app.swarm.peers[1].watch.host;
        assert_eq!(saved.source, config::Source::WindowsWsl);
        assert!(!saved.containers, "a different source needs a new opt-in");
    }
}

#[test]
fn small_and_large_windows_keep_the_actions_and_metrics_visible() {
    for size in [
        vec2(960., 630.),
        vec2(1300., 800.),
        vec2(1760., 930.),
        vec2(3440., 1392.),
    ] {
        let (ctx, mut app) = fixture();
        app.table.pane = Pane::Swarm;
        app.byte.enabled = true;
        app.swarm.record_local(&app.sample.host, true);
        app.swarm.peers = (0..config::MAX_HOSTS)
            .map(|n| host(&format!("studio-{n}"), "Long display name with many spaces"))
            .collect();
        for _ in 0..3 {
            render(&ctx, &mut app, size, vec![]);
        }
        let out = render(&ctx, &mut app, size, vec![]);
        for expected in [
            "13",
            "This PC",
            "Add Host",
            "Processes",
            "Containers",
            "Machine",
            "CPU",
            "Memory",
            "Disk I/O",
            "Network",
        ] {
            assert!(
                labels(&out).any(|(name, r)| name == expected && r.is_finite()),
                "missing {expected} at {size:?}"
            );
        }
    }
}

#[test]
fn a_host_without_live_readings_says_so_in_its_row_and_detail() {
    for size in [vec2(960., 630.), vec2(1760., 930.)] {
        let (ctx, mut app) = fixture();
        app.table.pane = Pane::Swarm;
        app.table.expanded = true;
        let now = Instant::now();
        let mut states = vec![];
        let old = now.checked_sub(Duration::from_secs(60)).unwrap();
        for (name, status) in [
            ("Alpha", Status::Live(now, reading(18.))),
            ("Bravo", Status::Live(old, reading(18.))),
            ("Delta", Status::Trouble(Failure::Offline, None)),
        ] {
            let mut peer = host(&name.to_lowercase(), name);
            peer.model = Some("M4 Pro".into());
            app.swarm.peers.push(peer);
            states.push(status);
        }
        // Opening the pane starts every connection afresh.
        render(&ctx, &mut app, size, vec![]);
        for (peer, status) in app.swarm.peers.iter_mut().zip(states) {
            peer.status = status;
        }
        let out = render(&ctx, &mut app, size, vec![]);
        for text in ["M4 Pro", "Delayed · M4 Pro", "Offline · M4 Pro"] {
            assert!(labels(&out).any(|(s, _)| s == text), "missing {text}");
        }
        assert!(labels(&out).any(|(s, _)| s.starts_with("Delayed. Last sample 60s ago.")));
        for (idx, state) in [(1, None), (2, Some("Delayed")), (3, Some("Offline"))] {
            app.dialog = Some(Dialog::Machine(idx));
            render(&ctx, &mut app, size, vec![]);
            let out = render(&ctx, &mut app, size, vec![]);
            for word in ["Live", "Delayed", "Offline"] {
                let shown = labels(&out).any(|(s, _)| s == word);
                assert_eq!(shown, state == Some(word), "{word} for host {idx}");
            }
        }
    }
}

#[test]
fn sleep_inclusive_remote_history_cannot_treat_pre_sleep_values_as_recent() {
    let start = Instant::now();
    let mut peer = host("studio", "");
    peer.record(start, Status::Live(start, reading(90.)));
    peer.record(start + Duration::from_secs(1800), Status::Connecting);
    peer.record(
        start + Duration::from_secs(1802),
        Status::Live(start + Duration::from_secs(3), reading(10.)),
    );
    let recent = peer.history.series(Metric::Cpu, 60);
    assert_eq!(recent.stats.count, 1);
    assert_eq!(recent.points.last().unwrap().1, Some(10.));
    assert_eq!(peer.history.series(Metric::Cpu, 3600).stats.count, 2);
}

#[test]
fn a_single_late_ack_holds_the_row_but_does_not_invent_a_graph_value() {
    let mut peer = host("studio", "");
    let at = Instant::now();
    assert!(peer.hint(true).contains("Resume to connect"));
    peer.record(at, Status::Live(at, reading(18.)));
    peer.record(at + Duration::from_secs(4), Status::Measuring);
    assert_eq!(
        peer.data(at + Duration::from_secs(6), false),
        Some(reading(18.))
    );
    assert_eq!(peer.data(at + STALE, false), None);
    assert_eq!(
        peer.history
            .series(Metric::Cpu, 60)
            .points
            .last()
            .unwrap()
            .1,
        None
    );
}

#[test]
fn a_covered_view_drains_every_worker_sample_once_and_drops_disconnected_backlogs() {
    let mut peer = host("studio", "");
    let at = Instant::now();
    for i in 0..60 {
        peer.watch.send_test_status(Status::Live(
            at + Duration::from_secs(i * 2),
            reading(i as f32),
        ));
    }
    peer.receive();
    peer.receive();
    let cpu = peer.history.series(Metric::Cpu, 300);
    assert_eq!(cpu.stats.count, 60);
    assert_eq!(cpu.points.last().unwrap().1, Some(59.));
    let mut view = View::new(false);
    view.peers.push(peer);
    let previous = view.peers[0].watch.clone();
    previous.send_test_status(Status::Measuring);
    view.disconnect(0);
    previous.send_test_status(Status::Live(at, reading(11.)));
    view.retry(0);
    view.peers[0].receive();
    assert!(
        view.peers[0]
            .history
            .series(Metric::Cpu, 300)
            .points
            .is_empty()
    );
}

#[test]
fn a_held_reading_matches_the_row_in_the_machine_dialog_without_filling_chart_gaps() {
    let (ctx, mut app) = fixture();
    let size = vec2(1180., 766.);
    app.table.pane = Pane::Swarm;
    app.swarm.peers = vec![host("studio", "Studio")];
    app.swarm.sync(&ctx, true, false, 2000, None);
    let watch = app.swarm.peers[0].watch.clone();
    watch.send_test_status(Status::Live(Instant::now(), reading(47.5)));
    watch.send_test_status(Status::Measuring);
    app.dialog = Some(Dialog::Machine(1));
    for _ in 0..3 {
        render(&ctx, &mut app, size, vec![]);
    }
    let out = render(&ctx, &mut app, size, vec![]);
    let expected = fmt::percent(Some(47.5));
    let cpu_card = Rect::from_min_max(pos2(150., 180.), pos2(585., 430.));
    assert!(labels(&out).any(|(name, r)| name == expected && cpu_card.contains(r.center())));
    assert!(labels(&out).any(|(name, r)| name == expected && r.center().y > 430.));
    let history = app.swarm.peers[0].history.series(Metric::Cpu, 60);
    assert_eq!(history.points.last().unwrap().1, None);
}

#[test]
fn a_stopped_local_sampler_cannot_show_old_values_as_latest_in_its_dialog() {
    let (ctx, mut app) = fixture();
    let size = vec2(1180., 766.);
    app.table.pane = Pane::Swarm;
    app.swarm.local = reading(47.5);
    for status in ["STOPPED", "STARTING", "DELAYED", "RESUMING"] {
        assert!(app.swarm.local_data(status).is_none());
    }
    for status in ["LIVE", "PAUSED"] {
        assert_eq!(app.swarm.local_data(status), Some(reading(47.5)));
    }
    app.dialog = Some(Dialog::Machine(0));
    for _ in 0..3 {
        render(&ctx, &mut app, size, vec![]);
    }
    let out = render(&ctx, &mut app, size, vec![]);
    assert_eq!(app.status(&ctx).1, "STOPPED");
    assert_eq!(labels(&out).filter(|(s, _)| *s == "Waiting").count(), 4);
    assert!(!labels(&out).any(|(s, _)| s == fmt::percent(Some(47.5))));
}

fn scope_click(ctx: &Context, app: &mut App, size: Vec2, caption: &str) {
    for _ in 0..2 {
        render(ctx, app, size / ctx.zoom_factor(), vec![]);
    }
    let frame = render(ctx, app, size / ctx.zoom_factor(), vec![]);
    let pos = labels(&frame)
        .find(|(s, r)| *s == caption && r.center().y < 75.)
        .unwrap_or_else(|| {
            panic!(
                "No {caption} in header at {size:?} zoom {}",
                ctx.zoom_factor()
            )
        })
        .1
        .center();
    for pressed in [true, false] {
        render(
            ctx,
            app,
            size / ctx.zoom_factor(),
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
}

#[test]
fn top_switch_works_in_small_and_large_windows_and_restores_prior_pane() {
    for size in [vec2(740., 480.), vec2(960., 630.), vec2(1760., 930.)] {
        let (ctx, mut app) = fixture();
        app.table.expanded = true;
        app.swarm.peers.push(host("test", "Lab"));
        scope_click(&ctx, &mut app, size, "Swarm");
        assert!(!app.table.expanded && app.swarm.combined());
        assert!(app.swarm.board.ranking_enabled);
        assert_eq!(app.table.pane, Pane::Swarm);
        let frame = render(&ctx, &mut app, size / ctx.zoom_factor(), vec![]);
        for expected in ["PROCESSES", "CPU", "MEMORY", "NETWORK", "DISK I/O"] {
            assert!(
                labels(&frame).any(|(s, r)| s == expected && r.is_finite()),
                "{expected} at {size:?}"
            );
        }
        app.table.expanded = true;
        scope_click(&ctx, &mut app, size, "Swarm");
        assert!(app.swarm.combined() && !app.table.expanded);
        scope_click(&ctx, &mut app, size, "This PC");
        assert_eq!(app.table.pane, Pane::Processes);
        assert!(!app.swarm.combined() && !app.swarm.active);
    }
}
#[test]
fn background_opt_in_preserves_connections_across_views_until_pause() {
    let (ctx, mut app) = fixture();
    let size = vec2(1320., 820.);
    app.swarm.peers = vec![host("desk", "Office")];
    app.dialog = Some(Dialog::Recording {
        from_settings: false,
    });
    assert!(!app.swarm.background);
    click_label(&ctx, &mut app, size, "While WinRes is open");
    click_label(&ctx, &mut app, size, "Load + processes");
    assert!(app.swarm.background);
    assert_eq!(app.recorder.mode, crate::archive::Mode::Processes);
    assert!(app.swarm.monitoring_in_background());
    app.dialog = None;
    let watch = app.swarm.peers[0].watch.clone();
    watch.send_test_status(Status::Live(Instant::now(), reading(28.)));
    scope_click(&ctx, &mut app, size, "Swarm");
    scope_click(&ctx, &mut app, size, "This PC");
    assert!(app.swarm.active && !app.swarm.board.ranking_enabled);
    assert!(matches!(app.swarm.peers[0].status, Status::Live(..)));
    watch.send_test_status(Status::Live(Instant::now(), reading(38.)));
    app.sync_swarm(&ctx);
    assert_eq!(
        app.swarm.peers[0].data(Instant::now(), false),
        Some(reading(38.))
    );
    app.schedule.paused = true;
    app.sync_swarm(&ctx);
    assert!(!app.swarm.active);
    app.schedule.paused = false;
    app.sync_swarm(&ctx);
    assert_eq!(app.swarm.peers[0].status, Status::Connecting);
    app.dialog = Some(Dialog::Recording {
        from_settings: false,
    });
    click_label(&ctx, &mut app, size, "Only in Swarm");
    assert!(!app.swarm.active && !app.swarm.background);
}

#[test]
fn nested_guests_and_disconnected_hosts_stay_in_list_but_not_in_totals() {
    let ctx = Context::default();
    let mut view = View::new(false);
    view.peers = vec![
        host("dev@orb", ""),
        host("dev@work", "Guest"),
        host("work", "PC"),
        host("other", ""),
    ];
    view.peers[2].watch.host.source = config::Source::WindowsWsl;
    view.peers[3].held = true;
    view.sync(&ctx, true, true, 500, None);
    assert_eq!(view.coverage(), (0, 2));
    assert_eq!(view.contributors(0b1001), "This PC  ·  PC");
    view.enter_combined(Pane::Processes);
    view.rankings(true);
    view.sync(&ctx, true, false, 500, None);
    let now = Instant::now();
    for p in &view.peers {
        p.watch.send_test_status(Status::Live(now, reading(95.)));
    }
    view.record_intervals([(history_time(), Some(reading(5.)))].into());
    view.sync(&ctx, true, false, 500, None);
    assert_eq!(view.coverage(), (2, 2));
    assert_eq!(view.peers.len(), 4);
    assert!(
        view.peers[0].watch.nested && view.peers[1].watch.nested && !view.peers[2].watch.nested
    );
    assert!(view.peers[0].hint(false).contains("excluded"));
    assert_eq!(view.peers[1].data(now, false), Some(reading(95.)));
    view.disconnect(2);
    view.sync(&ctx, true, false, 500, None);
    assert_eq!(view.coverage(), (1, 1));
}

#[test]
fn editing_while_paused_drops_coverage_for_the_old_host_slots() {
    let ctx = Context::default();
    let mut view = View::new(false);
    view.peers = vec![host("one", ""), host("two", "")];
    view.enter_combined(Pane::Processes);
    view.sync(&ctx, true, false, 500, None);
    for peer in &view.peers {
        peer.watch
            .send_test_status(Status::Live(Instant::now(), reading(70.)));
    }
    view.record_intervals([(history_time(), Some(reading(5.)))].into());
    view.sync(&ctx, true, false, 500, None);
    assert_eq!(view.coverage(), (3, 3));
    view.sync(&ctx, true, true, 500, None);
    assert_eq!(view.coverage(), (3, 3));
    view.remove(0).unwrap();
    view.sync(&ctx, true, true, 500, None);
    assert_eq!(view.coverage(), (0, 2));
    view.sync(&ctx, true, false, 500, None);
    view.record_intervals([(history_time(), Some(reading(8.)))].into());
    view.sync(&ctx, true, false, 500, None);
    assert_eq!(view.coverage(), (1, 2));
}

#[test]
fn combined_ranking_sees_local_processes_before_the_table_takes_ownership() {
    use crate::swarm::TopProcess;
    use crate::telemetry::Update;
    use eframe::App as _;
    for private in [false, true] {
        let (ctx, mut app) = fixture();
        app.private = private;
        app.swarm.enter_combined(Pane::Processes);
        app.table.pane = Pane::Swarm;
        if !private {
            app.swarm.peers.push(host("test", "Lab"));
        }
        app.sync_swarm(&ctx);
        let mut sample = app.sample.clone();
        sample.host.processes.truncate(1);
        sample.host.processes[0].name = "Compiler".into();
        sample.host.processes[0].pid = 7890;
        sample.host.processes[0].cpu_pct = 55.;
        app.monitor.send_test_sample(Update {
            data: sample,
            at: Instant::now(),
            time: std::time::SystemTime::now(),
            ready: true,
        });
        if !private {
            app.swarm.peers[0].watch.send_test_ranking(
                Status::Live(Instant::now(), reading(32.)),
                TopProcess {
                    pid: 34,
                    name: "Remote task".into(),
                    cpu: 30.,
                    rss: 1024,
                },
            );
        }
        app.logic(&ctx, &mut eframe::Frame::_new_kittest());
        // The table still owns the complete sample after the ranking is taken.
        assert!(app.sample.host.processes.is_empty());
        let frame = render(&ctx, &mut app, vec2(1760., 930.), vec![]);
        let y = |label: &str| {
            labels(&frame)
                .find(|(s, _)| *s == label)
                .map(|(_, r)| r.top())
        };
        if private {
            assert!(y("Process 001").is_some());
            assert!(y("Compiler").is_none());
            assert!(!labels(&frame).any(|(s, _)| s.contains("7890")));
        } else {
            let local = y("Compiler").expect("local leader absent from Swarm");
            assert!(local < y("Remote task").expect("remote leader missing"));
        }
    }
}

#[test]
fn external_edits_keep_existing_sessions_and_never_reassign_a_saved_slot() {
    let mut view = View::new(false);
    view.peers = vec![host("one", "A"), host("two", "B"), host("third", "C")];
    view.disconnect(2);
    let original = view.peers[1].watch.clone();
    view.edit(Some(1));
    let mut hosts = view.hosts();
    hosts.remove(0);
    hosts.push(Host::new("fourth", "D").unwrap());
    assert!(view.replace_hosts(hosts.clone()));
    assert!(view.peers[1].held);
    original.send_test_status(Status::Live(Instant::now(), reading(28.)));
    view.peers[0].receive();
    assert!(matches!(view.peers[0].status, Status::Live(..)));
    assert!(!view.replace_hosts(hosts.clone()));
    // The in-progress edit still addresses "two" in its new position.
    view.commit().unwrap();
    assert_eq!(view.hosts(), hosts);
    view.edit(Some(0));
    hosts.remove(0);
    assert!(view.replace_hosts(hosts.clone()));
    assert!(view.commit().is_err());
    assert_eq!(view.hosts(), hosts);
}

#[test]
fn byte_snapshot_uses_weighted_totals_and_excludes_missing_and_overlapping_hosts() {
    for millis in [500, 5000] {
        let ctx = Context::default();
        let mut view = View::new(false);
        view.peers = vec![
            host("dev@work", "Guest secret"),
            host("work", "Build"),
            host("gone", "Missing"),
            host("late", "Delayed"),
        ];
        view.peers[1].watch.host.source = config::Source::WindowsWsl;
        view.peers[2].held = true;
        view.enter_combined(Pane::Processes);
        view.sync(&ctx, true, false, millis, None);
        let local = Reading {
            capacity: Some(2.),
            ..reading(100.)
        };
        view.local = local;
        view.record_intervals([(history_time(), Some(local))].into());
        view.peers[0]
            .watch
            .send_test_status(Status::Live(Instant::now(), reading(99.)));
        view.peers[1].watch.send_test_status(Status::Live(
            Instant::now(),
            Reading {
                capacity: Some(8.),
                network: None,
                ..reading(0.)
            },
        ));
        view.peers[3].record(
            history_time() - Duration::from_secs(10),
            Status::Live(Instant::now() - Duration::from_secs(10), reading(100.)),
        );
        view.sync(&ctx, true, false, millis, None);
        let snapshot = view.byte_snapshot(false);
        assert_eq!(snapshot.totals.reading.cpu, Some(20.));
        assert_eq!(snapshot.totals.reading.capacity, Some(10.));
        assert_eq!(snapshot.totals.coverage.active, 0b101);
        assert_eq!(snapshot.totals.coverage.network, 1);
        assert_eq!((snapshot.expected, snapshot.excluded), (4, 1));
        assert_eq!(snapshot.contributors, "This PC · Build");
        assert_eq!(snapshot.hosts.len(), 2);
        assert!(!snapshot.contributors.contains("secret"));
        assert!(view.byte_snapshot(true).contributors.contains("Host 2"));
        assert!(!view.byte_snapshot(true).contributors.contains("Build"));
        // Disconnect can happen before another combined frame, including at pause.
        let old_revision = view.byte_revision(false);
        view.peers[1].held = true;
        assert_ne!(view.byte_revision(false), old_revision);
        assert_eq!(view.byte_snapshot(false).totals.coverage.active, 0);
    }
}

#[test]
fn byte_live_cpu_uses_one_denominator_for_different_host_capacities() {
    let ctx = Context::default();
    let mut view = View::new(false);
    view.peers = vec![host("small", "Small"), host("large", "Large")];
    view.enter_combined(Pane::Processes);
    view.rankings(true);
    view.sync(&ctx, true, false, 5000, None);
    for (index, (capacity, cpu)) in [(2., 50.), (8., 25.)].into_iter().enumerate() {
        view.peers[index].watch.send_test_ranking(
            Status::Live(
                Instant::now(),
                Reading {
                    capacity: Some(capacity),
                    ..reading(75.)
                },
            ),
            crate::swarm::TopProcess {
                pid: 99,
                name: "python".into(),
                cpu,
                rss: 100,
            },
        );
    }
    view.sync(&ctx, true, false, 5000, None);
    // 1 + 2 logical cores over a total of 10 reporting cores.
    assert_eq!(
        view.byte_app_share(false, |name| name == "python"),
        (Some(30.), 2)
    );
    view.peers[1].held = true;
    assert_eq!(view.byte_app_share(false, |_| true), (None, 0));
}

#[test]
fn byte_private_snapshot_and_pause_never_expose_process_identities() {
    let ctx = Context::default();
    let mut view = View::new(false);
    view.peers = vec![host("worker", "Secret host")];
    view.enter_combined(Pane::Processes);
    view.rankings(true);
    view.sync(&ctx, true, false, 500, None);
    view.peers[0].watch.send_test_ranking(
        Status::Live(Instant::now(), reading(70.)),
        crate::swarm::TopProcess {
            pid: 999,
            name: "Secret task".into(),
            cpu: 20.,
            rss: 1024,
        },
    );
    view.sync(&ctx, true, false, 500, None);
    let snapshot = view.byte_snapshot(false);
    assert!(
        snapshot
            .process
            .as_ref()
            .unwrap()
            .contains("Secret task on Secret host")
    );
    assert!(!snapshot.process.unwrap().contains("999"));
    assert_eq!(
        view.byte_app_share(false, |n| n == "Secret task"),
        (Some(20.), 1)
    );
    assert_eq!(view.byte_app_share(false, |_| false), (None, 1));
    assert_eq!(view.byte_app_share(true, |_| true), (None, 0));
    let private = view.byte_snapshot(true);
    assert!(private.process.is_none());
    assert_eq!(private.contributors, "Host 1");
    assert_eq!(private.hosts[0].name, "Host 1");
    view.sync(&ctx, true, true, 500, None);
    assert_eq!(view.byte_app_share(false, |_| true), (None, 0));
    assert!(view.byte_snapshot(false).process.is_none());
    assert_eq!(view.byte_snapshot(false).totals.coverage.active, 2);
}

#[test]
fn byte_follows_top_switch_in_dock_and_dialog_with_reactions_disabled() {
    for size in [vec2(1760., 930.), vec2(960., 630.)] {
        let (ctx, mut app) = fixture();
        app.byte.enabled = true;
        app.byte_reactions = false;
        app.schedule.millis = 5000;
        scope_click(&ctx, &mut app, size, "Swarm");
        if size.x < 1300. {
            app.dialog = Some(Dialog::Guide);
        }
        for _ in 0..3 {
            render(
                &ctx,
                &mut app,
                size / ctx.zoom_factor(),
                vec![Event::PointerGone],
            );
        }
        let frame = render(&ctx, &mut app, size / ctx.zoom_factor(), vec![]);
        assert!(
            labels(&frame).any(|(s, _)| s == "Swarm guide"),
            "missing Swarm guide at {size:?}"
        );
        assert!(labels(&frame).any(|(s, _)| s == "LIVE READINGS"));
        assert!(!labels(&frame).any(|(s, _)| s == "APP PATTERNS" || s == "Avg load"));
        assert_eq!(app.schedule.millis, 5000);
        app.dialog = None;
        scope_click(&ctx, &mut app, size, "This PC");
        if size.x < 1300. {
            app.dialog = Some(Dialog::Guide);
        }
        for _ in 0..3 {
            render(
                &ctx,
                &mut app,
                size / ctx.zoom_factor(),
                vec![Event::PointerGone],
            );
        }
        let frame = render(&ctx, &mut app, size / ctx.zoom_factor(), vec![]);
        assert!(labels(&frame).any(|(s, _)| s == "Activity guide"));
        assert!(labels(&frame).any(|(s, _)| s == "APP PATTERNS"));
    }
}

#[test]
fn dashboard_shares_bounded_display_data_and_respects_local_privacy() {
    let (ctx, mut app) = fixture();
    app.history.push(history_time(), &app.sample);
    app.swarm.record_local(&app.sample.host, true);
    let mut peer = host("qa-account@lab.local", "Test Studio");
    peer.model = Some("Apple M4".into());
    peer.status = Status::Live(Instant::now(), reading(21.));
    peer.history.push(history_time(), &sample(reading(21.)));
    app.swarm.peers = vec![peer];
    let read = |app: &App| -> serde_json::Value {
        let bytes = app
            .dashboard_for(if app.schedule.paused {
                "PAUSED"
            } else {
                "LIVE"
            })
            .unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("qa-account"));
        serde_json::from_slice(&bytes).unwrap()
    };
    // The fixture has no sampler. A stopped real sampler exposes no old leaders.
    let stopped: serde_json::Value =
        serde_json::from_slice(&app.dashboard_payload(&ctx).unwrap()).unwrap();
    assert!(!stopped["hosts"][0]["live"].as_bool().unwrap());
    assert!(stopped["hosts"][0]["tasks"].as_array().unwrap().is_empty());
    app.table.pane = Pane::Containers;
    assert!(app.containers.engines.is_empty());
    let local = read(&app);
    assert!(local["hosts"][0]["containers"].is_null());
    app.table.pane = Pane::Processes;
    assert_eq!(local["hosts"][0]["plot"]["points"][0][1], 66.5);
    let tasks = local["hosts"][0]["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 32);
    assert!(
        tasks
            .iter()
            .all(|task| task.get("pid").is_none() && task.get("path").is_none())
    );
    assert_eq!(local["hosts"][1]["state"], "Not monitoring");
    assert_eq!(local["hosts"][1]["live"], false);
    assert!(
        local["hosts"][1]["plot"]["points"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(!app.swarm.enabled);
    app.swarm.enabled = true;
    app.dialog = Some(Dialog::Machine(1));
    let visible = read(&app);
    assert_eq!(visible["hosts"][1]["name"], "Test Studio");
    assert_eq!(visible["hosts"][1]["chip"], "Apple M4");
    assert_eq!(visible["hosts"][1]["plot"]["points"][0][1], 21.);
    assert!(visible["hosts"][1]["containers"].is_null());
    app.private = true;
    let hidden = read(&app);
    assert_eq!(hidden["hosts"][1]["name"], "Host 1");
    assert!(!hidden.to_string().contains("Test Studio"));
    assert!(hidden["hosts"][0]["tasks"].as_array().unwrap().is_empty());
    app.private = false;
    app.schedule.paused = true;
    let paused = read(&app);
    assert_eq!(paused["paused"], true);
    assert!(paused["hosts"][0]["tasks"].as_array().unwrap().is_empty());
    for dialog in [
        Dialog::Settings,
        Dialog::Swarm,
        Dialog::Viewer,
        Dialog::Recording {
            from_settings: false,
        },
        Dialog::Guide,
    ] {
        app.dialog = Some(dialog);
        assert!(app.dashboard_payload(&ctx).is_none());
    }
}

#[test]
fn viewer_identity_follows_the_actual_peer_across_duplicate_labels_and_reordering() {
    let (_, mut app) = fixture();
    let first = Host::new("user@one.test", "Studio").unwrap();
    let second = Host::new("user@two.test", "Studio").unwrap();
    let snapshot = |app: &App| -> Vec<u64> {
        let bytes = app.dashboard_for("LIVE").unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains(".test"));
        let data: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(data["theme"], app.theme.key.key());
        data["hosts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_u64().unwrap())
            .collect()
    };
    app.swarm.replace_hosts(vec![first.clone(), second.clone()]);
    for peer in &mut app.swarm.peers {
        peer.model = Some("Apple M4".into());
    }
    let initial = snapshot(&app);
    assert_ne!(initial[1], initial[2]);
    app.swarm.replace_hosts(vec![second.clone(), first.clone()]);
    assert_eq!(snapshot(&app), vec![0, initial[2], initial[1]]);
    app.swarm.replace_hosts(vec![second.clone()]);
    app.swarm.replace_hosts(vec![second, first]);
    assert_ne!(snapshot(&app)[2], initial[1]);
}

#[test]
fn compact_swarm_card_keeps_technical_views_in_the_more_menu() {
    let (ctx, mut app) = fixture();
    app.private = true;
    app.set_dashboard(true);
    let size = vec2(960., 630.);
    render(&ctx, &mut app, size, vec![]);
    render(&ctx, &mut app, size, vec![key(Key::G)]);
    assert!(app.card_tree.as_ref().unwrap().is_tasks());
    click_label(&ctx, &mut app, size, "More");
    let out = render(&ctx, &mut app, size, vec![]);
    assert!(labels(&out).any(|(s, _)| s == "Top processes"));
    assert!(labels(&out).any(|(s, _)| s == "Process trees"));
    render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    let out = render(&ctx, &mut app, size, vec![]);
    assert!(app.card_tree.as_ref().unwrap().is_tasks());
    assert!(!labels(&out).any(|(s, _)| s == "Top processes"));
    click_label(&ctx, &mut app, size, "More");
    click_label(&ctx, &mut app, size, "Process trees");
    let out = render(&ctx, &mut app, size, vec![]);
    let bounds = |label: &str| labels(&out).find(|(s, _)| *s == label).unwrap().1;
    assert!(bounds("TREES").right() < bounds("Tasks").left());
    click_label(&ctx, &mut app, size, "Tasks");
    assert!(app.card_tree.as_ref().unwrap().is_tasks());
    click_label(&ctx, &mut app, size, "More");
    click_label(&ctx, &mut app, size, "Top processes");
    assert!(app.card_tree.is_none());
}

#[test]
fn swarm_expand_stays_in_one_place_and_preserves_the_selected_view() {
    let (ctx, mut app) = fixture();
    app.private = true;
    app.set_dashboard(true);
    let size = vec2(960., 630.);
    render(&ctx, &mut app, size, vec![]);
    let out = render(&ctx, &mut app, size, vec![]);
    let expand = labels(&out).find(|(s, _)| *s == "More").unwrap().1.center() + vec2(49., 0.);
    for (name, title) in [
        ("Top processes", "PROCESS TREES"),
        ("Usage", "USAGE"),
        ("Tasks", "TASKS"),
        ("Process trees", "PROCESS TREES"),
    ] {
        if name == "Process trees" {
            click_label(&ctx, &mut app, size, "More");
        }
        if name != "Top processes" {
            click_label(&ctx, &mut app, size, name);
        }
        render(&ctx, &mut app, size, vec![]);
        click_at(&ctx, &mut app, size, expand);
        assert_eq!(app.dialog, Some(Dialog::Tree));
        render(&ctx, &mut app, size, vec![]);
        let out = render(&ctx, &mut app, size, vec![]);
        assert!(
            labels(&out).any(|(s, _)| s == title),
            "missing {title} from {name}"
        );
        render(&ctx, &mut app, size, vec![key(Key::Escape)]);
        assert!(app.dialog.is_none());
    }
}

#[test]
fn personal_dashboard_toggles_in_place_and_requests_only_visible_tree_sources() {
    let (ctx, mut app) = fixture();
    app.private = true;
    app.set_dashboard(true);
    app.swarm.peers = vec![
        host("lab", "Lab"),
        host("dev@orb", "Nested"),
        host("other", "Held"),
    ];
    app.swarm.peers[2].held = true;
    let size = vec2(1320., 850.);
    render(&ctx, &mut app, size, vec![]);
    let watches = app
        .swarm
        .peers
        .iter()
        .map(|p| p.watch.clone())
        .collect::<Vec<_>>();
    let send = |i: usize| {
        watches[i].send_test_tree(
            Status::Live(Instant::now(), reading(80.)),
            "|401,0,101,5,10,claude|402,401,102,60,200,python3",
        )
    };
    assert!(!send(0));
    click_label(&ctx, &mut app, size, "More");
    click_label(&ctx, &mut app, size, "Process trees");
    assert!(send(0));
    assert!(!send(1) && !send(2));
    app.swarm
        .record_intervals([(history_time(), Some(reading(10.)))].into());
    click_label(&ctx, &mut app, size, "Groups");
    let out = render(&ctx, &mut app, size, vec![]);
    assert!(labels(&out).any(|(s, _)| matches!(s, "PROCESS TREES" | "TREES")));
    for expected in ["CPU", "NETWORK", "DISK I/O", "claude", "python3", "Lab"] {
        assert!(
            labels(&out).any(|(s, _)| s == expected),
            "missing {expected}"
        );
    }
    assert!(app.card_tree.is_some() && !app.can_mirror());
    render(&ctx, &mut app, size, vec![key(Key::T)]);
    assert!(app.card_tree.is_none() && app.can_mirror());
    assert!(watches[0].tree().is_none() && !send(0));
    click_label(&ctx, &mut app, size, "Trees");
    assert_eq!(app.dialog, Some(Dialog::Tree));
    assert!(send(0) && send(1) && !send(2));
    for tab in ["Usage", "Tasks"] {
        click_label(&ctx, &mut app, size, tab);
        assert!(send(0) && !send(1) && !send(2));
    }
    click_label(&ctx, &mut app, size, "Tree");
    assert!(send(0) && send(1) && !send(2));
    let source = app.swarm.tree_id(1).unwrap();
    app.tree = Some(crate::ui::tree::Panel::focused(source, None));
    render(&ctx, &mut app, size, vec![]);
    assert!(send(0) && !send(1));
    click_label(&ctx, &mut app, size, "Freeze");
    assert!(!send(0));
    click_label(&ctx, &mut app, size, "Resume");
    assert!(send(0));
    app.dialog = None;
    render(&ctx, &mut app, size, vec![]);
    assert!(!send(0));
}

#[test]
fn dashboard_groups_follow_an_agent_onto_another_machine_without_host_sections() {
    use crate::{
        archive::cli::jobs::{TreeJob, tree_host},
        process::tree::Launcher,
        telemetry::host::ProcessSample,
    };
    let (ctx, mut app) = fixture();
    app.private = true;
    app.set_dashboard(true);
    app.swarm.peers = vec![host("gpu", "GPU worker")];
    let size = vec2(1760., 930.);
    app.sample.host.processes = [
        (401, 1, "claude"),
        (402, 401, "ssh"),
        (403, 1, "codex"),
        (404, 403, "helper"),
    ]
    .into_iter()
    .map(|(pid, parent_pid, name)| ProcessSample {
        pid,
        parent_pid,
        name: name.into(),
        started: u64::from(pid - 300),
        cpu_pct: 1.,
        rates_valid: true,
        memory: 1 << 20,
        ..Default::default()
    })
    .collect();
    app.table.update(&mut app.sample.clone(), false);
    click_label(&ctx, &mut app, size, "Tasks");
    assert!(app.card_tree.as_ref().unwrap().is_tasks());
    click_label(&ctx, &mut app, size, "More");
    click_label(&ctx, &mut app, size, "Process trees");
    let watch = app.swarm.peers[0].watch.clone();
    assert!(watch.send_test_tree(
        Status::Live(Instant::now(), reading(80.)),
        "|401,0,101,5,10,sshd-session|402,401,102,60,200,python3"
    ));
    app.swarm
        .record_intervals([(history_time(), Some(reading(10.)))].into());
    let job = |host, name: &str| TreeJob {
        task: "Load records".into(),
        id: name.into(),
        host,
        pid: 402,
        name: name.into(),
        started_ms: 10,
        launcher: Launcher {
            agent: "Claude".into(),
            session: "data-42".into(),
        },
        ssh_link: Some("load-1".into()),
        command_hint: (name == "python3").then(|| "load_data.py".into()),
    };
    app.card_tree.as_mut().unwrap().test_declarations(vec![
        job(tree_host("local"), "ssh"),
        job(tree_host(&watch.host.history_key()), "python3"),
    ]);
    render(&ctx, &mut app, size, vec![]);
    render(&ctx, &mut app, size, vec![]);
    let frame = render(&ctx, &mut app, size, vec![]);
    let rows = labels(&frame).collect::<Vec<_>>();
    let row = |label| {
        rows.iter()
            .find(|(s, _)| *s == label)
            .unwrap_or_else(|| {
                panic!(
                    "Missing {label} in {:?}",
                    rows.iter().map(|v| v.0).collect::<Vec<_>>()
                )
            })
            .1
    };
    let chain = ["claude", "ssh", "sshd-session", "python3"].map(row);
    for pair in chain.windows(2) {
        assert!(pair[1].left() > pair[0].left());
        assert!((pair[1].center().y - pair[0].center().y - 25.).abs() < 1.);
    }
    assert!(rows.iter().any(|(s, _)| s.contains("data-42")));
    assert!(rows.iter().any(|(s, _)| s.contains("codex")));
    assert!(!rows.iter().any(|(s, _)| *s == "helper"));
    assert!((row("GPU worker").center().y - chain[2].center().y).abs() < 1.);
    click_label(&ctx, &mut app, size, "python3");
    assert_eq!(app.dialog, Some(Dialog::Tree));
    let frame = render(&ctx, &mut app, size, vec![]);
    for label in [
        "Branch cores",
        "Host",
        "Linked",
        "claude",
        "ssh",
        "sshd-session",
        "python3",
        "Data load",
    ] {
        assert!(labels(&frame).any(|(s, _)| s == label), "Missing {label}");
    }
    render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    assert_eq!(app.dialog, Some(Dialog::Tree));
    render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    assert_eq!(app.dialog, None);
    assert!(app.card_tree.is_some());
}

#[test]
fn a_task_opens_host_costs_before_showing_any_processes() {
    use crate::{
        archive::cli::jobs::{TreeJob, tree_host},
        process::tree::Launcher,
    };
    let (ctx, mut app) = fixture();
    app.private = true;
    app.set_dashboard(true);
    app.swarm.peers = vec![
        host("dispatch", "Coordinator"),
        host("compute", "GPU worker"),
    ];
    let size = vec2(1280., 790.);
    click_label(&ctx, &mut app, size, "Tasks");
    let jobs = app
        .swarm
        .peers
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut sample = reading(60.);
            sample.capacity = Some([4., 24.][i]);
            let data = if i == 0 {
                "|401,0,101,0,0,claude|402,401,102,50,1073741824,ssh"
            } else {
                "|401,0,101,0,0,sshd-session|402,401,102,50,3221225472,python3"
            };
            assert!(
                p.watch
                    .send_test_tree(Status::Live(Instant::now(), sample), data)
            );
            TreeJob {
                id: format!("assignment-{i}"),
                task: "Prepare images".into(),
                host: tree_host(&p.watch.host.history_key()),
                pid: 402,
                name: ["ssh", "python3"][i].into(),
                started_ms: 7,
                launcher: Launcher {
                    agent: "Claude".into(),
                    session: "prep-42".into(),
                },
                ssh_link: Some("load-worker".into()),
                command_hint: (i == 1).then(|| "load_data.py".into()),
            }
        })
        .collect();
    app.card_tree.as_mut().unwrap().test_declarations(jobs);
    let draw = |app: &mut App| {
        render(&ctx, app, size, vec![]);
        render(&ctx, app, size, vec![])
    };
    let has = |out: &FullOutput, label: &str| labels(out).any(|(s, _)| s == label);
    let out = draw(&mut app);
    assert_eq!(
        labels(&out).filter(|(s, _)| *s == "Prepare images").count(),
        1
    );
    for text in ["ACTIVITY", "Tasks", "14.00", "4.00 GiB"] {
        assert!(has(&out, text), "missing {text}");
    }
    assert!(labels(&out).any(|(s, _)| s.contains("GPU worker + Coordinator")));
    assert!(!has(&out, "ssh") && !has(&out, "python3") && !app.can_mirror());
    click_label(&ctx, &mut app, size, "Prepare images");
    assert_eq!(app.dialog, Some(Dialog::Tree));
    let out = draw(&mut app);
    for text in ["Runs on", "12.00", "2.00", "Run tree", "prep-42"] {
        assert!(has(&out, text), "missing {text}");
    }
    assert!(!has(&out, "python3") && has(&out, "14.00 cores"));
    click_label(&ctx, &mut app, size, "GPU worker");
    let out = draw(&mut app);
    assert!(has(&out, "12.00 cores") && !has(&out, "14.00 cores"));
    // Coordinator also has an overhead row. Click the host's CPU reading.
    click_label(&ctx, &mut app, size, "2.00");
    assert!(has(&draw(&mut app), "2.00 cores"));
    click_label(&ctx, &mut app, size, "2.00");
    assert!(has(&draw(&mut app), "14.00 cores"));
    click_label(&ctx, &mut app, size, "Run tree");
    let out = draw(&mut app);
    for text in [
        "Back",
        "Full run including the launcher and its other tasks",
        "Linked",
        "claude",
        "ssh",
        "sshd-session",
        "python3",
    ] {
        assert!(has(&out, text), "missing {text}");
    }
    // Both the original card and the sheet retain their Tasks tab.
    assert_eq!(labels(&out).filter(|(s, _)| *s == "Tasks").count(), 2);
    assert!(!has(&out, "By launcher"));
    click_label(&ctx, &mut app, size, "python3");
    let out = draw(&mut app);
    assert!(has(&out, "PID 402"));
    render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    assert!(has(&draw(&mut app), "Back"));
    click_label(&ctx, &mut app, size, "Back");
    let out = draw(&mut app);
    assert!(has(&out, "12.00") && !has(&out, "python3"));
    click_label(&ctx, &mut app, size, "Prepare images");
    let out = draw(&mut app);
    assert!(!has(&out, "12.00"));
    render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    assert!(app.dialog.is_none());
    assert!(app.card_tree.as_ref().unwrap().is_tasks());
}

#[test]
fn usage_follows_the_dashboard_scope_and_opens_per_host_costs() {
    for size in [vec2(960., 630.), vec2(1760., 930.)] {
        let (ctx, mut app) = fixture();
        app.private = true;
        app.swarm.peers = vec![
            host("gpu", "Worker A"),
            host("build", "Worker B"),
            host("dev@orb", "Nested"),
            host("offline", "Offline"),
        ];
        click_label(&ctx, &mut app, size, "Usage");
        assert!(app.local_tree.as_ref().unwrap().is_usage());
        app.set_dashboard(true);
        render(&ctx, &mut app, size, vec![]);
        assert!(app.local_tree.is_none() && app.card_tree.as_ref().unwrap().is_usage());
        let send = |peer: &Peer, cores: f32| {
            let mut sample = reading(60.);
            sample.capacity = Some(cores);
            peer.watch.send_test_tree(
                Status::Live(Instant::now(), sample),
                "|10,1,10,0,0,claude|11,10,11,50,1073741824,python3",
            )
        };
        assert!(send(&app.swarm.peers[0], 4.));
        assert!(send(&app.swarm.peers[1], 24.));
        assert!(!send(&app.swarm.peers[2], 10.));
        render(&ctx, &mut app, size, vec![]);
        let out = render(&ctx, &mut app, size, vec![]);
        for value in [
            "ACTIVITY",
            "Usage",
            "Claude",
            "2 hosts",
            "14.00",
            "2.00 GiB",
            "2/4 live hosts",
        ] {
            assert!(
                labels(&out).any(|(s, _)| s == value),
                "missing {value} at {size:?}"
            );
        }
        assert!(!app.can_mirror());
        assert!(!labels(&out).any(|(s, _)| s == "python3"));
        click_label(&ctx, &mut app, size, "Claude");
        let out = render(&ctx, &mut app, size, vec![]);
        for value in [
            "Back",
            "Worker A",
            "Worker B",
            "2.00",
            "12.00",
            "14.00 cores",
            "Group total",
        ] {
            assert!(
                labels(&out).any(|(s, _)| s == value),
                "missing {value} at {size:?}"
            );
        }
        // Both peers use PID 11. The two identically named activities
        // have independent host identities, costs and graph histories.
        for (cell, machine, cpu) in [
            ("12.00", "Worker B", "12.00 cores"),
            ("2.00", "Worker A", "2.00 cores"),
        ] {
            click_label(&ctx, &mut app, size, cell);
            let out = render(&ctx, &mut app, size, vec![]);
            assert!(labels(&out).any(|(s, _)| s.contains("Python job") && s.contains(machine)));
            assert!(labels(&out).any(|(s, _)| s == cpu));
            assert!(labels(&out).any(|(s, _)| s == "1.00 GiB"));
            assert!(
                !labels(&out).any(|(s, _)| matches!(s, "14.00 cores" | "PC I/O" | "PC power ~"))
            );
        }
        click_label(&ctx, &mut app, size, "Back");
        assert!(labels(&render(&ctx, &mut app, size, vec![])).any(|(s, _)| s == "14.00 cores"));
        click_label(&ctx, &mut app, size, "Back");
        render(&ctx, &mut app, size, vec![key(Key::Escape)]);
        assert!(app.dialog.is_none());
        app.set_dashboard(false);
        let out = render(&ctx, &mut app, size, vec![]);
        assert!(app.card_tree.is_none() && app.local_tree.as_ref().unwrap().is_usage());
        assert!(!labels(&out).any(|(s, _)| s == "Claude"));
        assert!(!send(&app.swarm.peers[0], 4.));
        click_label(&ctx, &mut app, size, "Process");
        assert!(app.can_mirror());
        app.set_dashboard(true);
        click_label(&ctx, &mut app, size, "Usage");
        assert!(app.card_tree.as_ref().unwrap().is_usage());
    }
}

#[test]
fn byte_and_report_share_usage_tasks_without_charging_another_machine() {
    use crate::{
        archive::cli::jobs::{TreeJob, tree_host},
        process::tree::Launcher,
    };
    for size in [vec2(960., 630.), vec2(1440., 870.)] {
        let (ctx, mut app) = fixture();
        app.private = true;
        app.byte.enabled = true;
        app.set_dashboard(true);
        app.swarm.peers = vec![
            host("cpu", "Dispatcher"),
            host("worker", "GPU worker"),
            host("dev@orb", "Nested"),
            host("held", "Held"),
        ];
        app.swarm.peers[3].held = true;
        click_label(&ctx, &mut app, size, "Usage");
        let watches = app
            .swarm
            .peers
            .iter()
            .map(|p| p.watch.clone())
            .collect::<Vec<_>>();
        let send = |i: usize| {
            let mut sample = reading(60.);
            sample.capacity = Some([4., 24., 12., 12.][i]);
            let data = if i == 0 {
                "|401,0,101,0,0,claude|402,401,102,50,1073741824,ssh"
            } else {
                "|401,0,101,0,0,sshd-session|402,401,102,50,3221225472,python3"
            };
            watches[i].send_test_tree(Status::Live(Instant::now(), sample), data)
        };
        assert!(send(0) && send(1) && !send(2) && !send(3));
        let jobs = (0..2)
            .map(|i| TreeJob {
                id: format!("job-{i}"),
                task: "Prepare images".into(),
                host: tree_host(&watches[i].host.history_key()),
                pid: 402,
                name: ["ssh", "python3"][i].into(),
                started_ms: 7,
                launcher: Launcher {
                    agent: "Claude".into(),
                    session: "prep-42".into(),
                },
                ssh_link: Some("join".into()),
                command_hint: None,
            })
            .collect();
        app.card_tree.as_mut().unwrap().test_declarations(jobs);
        if size.x < 1300. {
            app.dialog = Some(Dialog::Guide);
        }
        let draw = |app: &mut App| {
            render(&ctx, app, size, vec![]);
            render(&ctx, app, size, vec![])
        };
        let sees = |out: &FullOutput, text: &str| labels(out).any(|(s, _)| s.contains(text));
        let out = draw(&mut app);
        assert!(app.byte.wants_tasks() && !app.can_mirror());
        assert!(
            app.task_feed.is_none(),
            "Usage already owns the task partition"
        );
        for label in [
            "TASKS BY HOST",
            "Prepare images",
            "14.00 cores",
            "4.00 GiB",
            "Task report",
            "2/3 hosts",
        ] {
            assert!(sees(&out, label), "missing {label} at {size:?}");
        }
        click_label(&ctx, &mut app, size, "Task RAM");
        assert!(sees(&draw(&mut app), "75% of its RAM"));
        click_label(&ctx, &mut app, size, "By host");
        let out = draw(&mut app);
        assert!(sees(&out, "GPU worker leads") && sees(&out, "12.00 cores"));
        click_label(&ctx, &mut app, size, "Task report");
        assert_eq!(app.dialog, Some(Dialog::Report));
        let out = draw(&mut app);
        assert!(app.report.tasks_live() && !app.can_mirror());
        assert!(sees(&out, "2/3 hosts measured") && sees(&out, "14.00 cores"));
        assert!(send(0) && send(1) && !send(2) && !send(3));
        click_label(&ctx, &mut app, size, "Freeze");
        assert!(!app.report.tasks_live() && !send(0) && !send(1));
        click_label(&ctx, &mut app, size, "GPU worker");
        let out = draw(&mut app);
        assert!(sees(&out, "12.00 cores") && sees(&out, "3.00 GiB") && !sees(&out, "14.00 cores"));
        click_label(&ctx, &mut app, size, "Dispatcher");
        let out = draw(&mut app);
        assert!(sees(&out, "2.00 cores") && sees(&out, "1.00 GiB"));
        click_label(&ctx, &mut app, size, "Personal Swarm");
        click_label(&ctx, &mut app, size, "Prepare images");
        let out = draw(&mut app);
        assert!(sees(&out, "12.00") && sees(&out, "2.00"));
        click_label(&ctx, &mut app, size, "12.00");
        let out = draw(&mut app);
        assert!(sees(&out, "Claude  ·  Prepare images") && !sees(&out, "14.00 cores"));
        assert!(labels(&out).any(|(s, _)| s == "12.00 cores"));
        click_label(&ctx, &mut app, size, "Personal Swarm");
        let out = draw(&mut app);
        assert!(sees(&out, "Claude  ·  Prepare images") && sees(&out, "14.00 cores"));
        click_label(&ctx, &mut app, size, "Resume");
        assert!(send(1));
        let out = draw(&mut app);
        assert!(sees(&out, "1/3 hosts measured") && !sees(&out, "14.00 cores"));
        render(&ctx, &mut app, size, vec![key(Key::Escape)]);
        assert!(app.dialog.is_none());
        app.set_dashboard(false);
        let out = draw(&mut app);
        assert!(!sees(&out, "Prepare images") && !sees(&out, "GPU worker"));
    }
}

#[test]
fn compact_card_actions_and_usage_costs_keep_the_same_alignment() {
    for size in [vec2(960., 630.), vec2(1360., 850.), vec2(1500., 850.)] {
        let (ctx, mut app) = fixture();
        app.byte.enabled = size.x == 1360.;
        app.private = true;
        app.set_dashboard(true);
        app.swarm.peers = vec![host("build", "Build host")];
        let draw = |app: &mut App| {
            render(&ctx, app, size, vec![]);
            render(&ctx, app, size, vec![])
        };
        let bounds = |out: &FullOutput, label: &str| {
            labels(out)
                .find(|(s, _)| *s == label)
                .unwrap_or_else(|| panic!("missing {label} at {size:?}"))
                .1
        };
        let out = draw(&mut app);
        let controls = |out: &FullOutput| ["Usage", "Tasks", "More"].map(|name| bounds(out, name));
        let buttons = controls(&out);
        assert!(buttons[0].left() > bounds(&out, "PROCESSES").right() + 12.);
        assert!(
            buttons
                .windows(2)
                .all(|pair| pair[0].right() < pair[1].left()
                    && (pair[0].center().y - pair[1].center().y).abs() < 1.)
        );
        click_label(&ctx, &mut app, size, "Usage");
        assert!(app.swarm.peers[0].watch.send_test_tree(
            Status::Live(Instant::now(), reading(50.)),
            "|12,1,11,0,0,claude|13,12,12,50,1073741824,pytest"
        ));
        let out = draw(&mut app);
        let cpu = bounds(&out, "CPU cores").right();
        for name in ["Usage", "Tasks"] {
            if name == "Tasks" {
                click_label(&ctx, &mut app, size, name);
            }
            let out = draw(&mut app);
            assert_eq!(controls(&out), buttons);
            assert!(bounds(&out, "ACTIVITY").right() < buttons[0].left());
            assert!(
                !labels(&out)
                    .any(|(s, _)| matches!(s, "Tree" | "List" | "Process trees" | "Top processes"))
            );
            assert!((cpu - bounds(&out, "5.00").right()).abs() < 1.);
            let ram = bounds(&out, "1.00 GiB").right();
            assert!(ram > cpu + 60. && (ram - bounds(&out, "RAM").right()).abs() < 1.);
        }
        click_label(&ctx, &mut app, size, "More");
        click_label(&ctx, &mut app, size, "Process trees");
        let trees = draw(&mut app);
        assert_eq!(controls(&trees), buttons);
        assert!(bounds(&trees, "TREES").right() < buttons[0].left());
        click_label(&ctx, &mut app, size, "More");
        click_label(&ctx, &mut app, size, "Top processes");
        assert_eq!(controls(&draw(&mut app)), buttons);
        assert!(app.card_tree.is_none());
    }
}

#[test]
fn compact_swarm_search_keeps_room_for_a_query() {
    for size in [vec2(960., 630.), vec2(960., 830.), vec2(1300., 850.)] {
        let (ctx, mut app) = fixture();
        app.byte.enabled = true;
        app.table.pane = Pane::Swarm;
        render(&ctx, &mut app, size, vec![]);
        let out = render(&ctx, &mut app, size, vec![]);
        let field = ctx.read_response(search_id()).unwrap().rect;
        let trees = labels(&out).find(|(s, _)| *s == "Trees").unwrap().1;
        assert!(
            field.width() >= 55. && field.right() < trees.left(),
            "{size:?} {field:?}"
        );
    }
}

#[test]
fn the_dashboard_switch_carries_the_view_but_no_machine_readings() {
    use crate::ui::tree::{VIEWS, View as Mode};
    let (ctx, mut app) = fixture();
    app.private = true;
    let size = vec2(1360., 850.);
    for mode in VIEWS {
        mode.select(&mut app.local_tree);
        app.set_dashboard(true);
        render(&ctx, &mut app, size, vec![]);
        assert_eq!(Mode::current(app.card_tree.as_ref()), mode);
        assert!(app.local_tree.is_none());
        app.set_dashboard(false);
        render(&ctx, &mut app, size, vec![]);
        assert_eq!(Mode::current(app.local_tree.as_ref()), mode);
        assert!(app.card_tree.is_none());
    }
}

#[test]
fn connecting_cannot_turn_the_same_click_into_disconnect() {
    let (ctx, mut app) = fixture();
    let size = vec2(960., 630.);
    app.table.pane = Pane::Swarm;
    app.swarm.peers = vec![host("studio", "Demo")];
    app.swarm.peers[0].held = true;
    app.dialog = Some(Dialog::Machine(1));
    let buttons = |app: &mut App| {
        let out = render(&ctx, app, size, vec![]);
        ["Connect", "Disconnect", "Edit"]
            .map(|title| labels(&out).filter(|(s, _)| *s == title).last().unwrap().1)
    };
    render(&ctx, &mut app, size, vec![]);
    let fixed = buttons(&mut app);
    for i in [0, 0, 1, 1] {
        click_at(&ctx, &mut app, size, fixed[i].center());
        assert_eq!(buttons(&mut app), fixed);
        assert_eq!(app.swarm.peers[0].held, i == 1);
    }
}

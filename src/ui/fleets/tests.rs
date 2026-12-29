use super::*;
use crate::ui::{
    Dialog, Pane,
    tests::{check_delayed_snapshot, click_label, fixture, key, labels, render},
};
use serde_json::json;
use std::sync::mpsc;

fn samples() -> Fleets {
    let now = fleets::now_ms();
    serde_json::from_value(json!({
        "batch":{"schema_version":1,"observed_ms":now-1000,"workers":[{"id":"no-metrics","state":"running"}]},
        "night":{"schema_version":1,"observed_ms":now-400000,"workers":[{"id":"old","state":"running","cpu_pct":100,"cpus":2}]},
        "spot":{"schema_version":1,"label":"Training","observed_ms":now,"workers":[
            {"id":"i-alpha","label":"Shard A","state":"running","cpus":4,"cpu_pct":25},
            {"id":"i-beta","label":"Shard B","state":"running","cpus":4,"cpu_pct":100,"observed_ms":now-310000},
            {"id":"i-gamma","label":"Shard C","state":"pending"}
        ]}
    })).unwrap()
}

#[test]
fn export_waits_for_reports_and_redacts_all_display_names() {
    let (ctx, mut app) = fixture();
    let (tx, rx) = mpsc::channel();
    app.dialog = Some(Dialog::Fleets);
    app.fleets = Some(Panel {
        reader: Reader::pending(rx),
        ..Default::default()
    });
    let masked = mask(samples());
    let data = serde_json::to_string(&masked).unwrap();
    for word in [
        "batch",
        "spot",
        "Training",
        "i-alpha",
        "Shard",
        "no-metrics",
    ] {
        assert!(!data.contains(word));
    }
    assert_eq!(masked["Fleet 3"].workers[0].id, "Worker 01");
    check_delayed_snapshot(&ctx, &mut app, || tx.send(Ok(masked)).unwrap());
}

#[test]
fn filters_sort_and_selection_stay_inside_the_private_sheet() {
    for size in [vec2(960., 630.), vec2(1760., 930.)] {
        let (ctx, mut app) = fixture();
        app.dialog = Some(Dialog::Fleets);
        app.fleets = Some(Panel {
            reader: Reader::fixture(samples()),
            ..Default::default()
        });
        render(&ctx, &mut app, size, vec![]);
        let frame = render(&ctx, &mut app, size, vec![]);
        let has = |f: &FullOutput, expected: &str| labels(f).any(|(s, _)| s == expected);
        for word in [
            "Training",
            "Running 2",
            "1 fresh",
            "25.0%",
            "Stale 1",
            "i-alpha",
            "i-beta",
        ] {
            assert!(has(&frame, word), "missing {word} at {size:?}");
        }
        assert!(!app.can_mirror());
        click_label(&ctx, &mut app, size, "Stale 1");
        let frame = render(&ctx, &mut app, size, vec![]);
        assert!(has(&frame, "i-beta") && !has(&frame, "i-alpha"));
        let pos =
            |out: &FullOutput, s: &str| labels(out).find(|(t, _)| *t == s).unwrap().1.center();
        let mut fresh = samples();
        fresh.get_mut("spot").unwrap().workers[1].observed_ms = None;
        app.fleets.as_mut().unwrap().reader = Reader::fixture(fresh);
        let empty = render(&ctx, &mut app, size, vec![]);
        assert!(has(&empty, "No workers match this filter."));
        assert_eq!(pos(&frame, "Age"), pos(&empty, "Age"));
        assert_eq!(pos(&frame, "Stale 1"), pos(&empty, "Stale 0"));
        app.fleets.as_mut().unwrap().reader = Reader::fixture(samples());
        click_label(&ctx, &mut app, size, "Running 2");
        click_label(&ctx, &mut app, size, "Age");
        let frame = render(&ctx, &mut app, size, vec![]);
        let y = |id: &str| labels(&frame).find(|(s, _)| *s == id).unwrap().1.top();
        assert!(y("i-beta") < y("i-alpha"));
        assert!(!has(&frame, "i-gamma"));
        click_label(&ctx, &mut app, size, "batch");
        let frame = render(&ctx, &mut app, size, vec![]);
        assert!(has(&frame, "no-metrics") && has(&frame, "No readings"));
        click_label(&ctx, &mut app, size, "night");
        let frame = render(&ctx, &mut app, size, vec![]);
        assert!(has(&frame, "old") && has(&frame, "0 fresh"));
        assert!(!app.swarm.combined());
        assert!(!app.can_mirror());
        click_label(&ctx, &mut app, size, "Personal");
        assert!(app.swarm.combined() && app.table.pane == Pane::Swarm);
        assert!(app.dialog.is_none() && app.fleets.is_none());
    }
}

#[test]
fn removal_or_first_open_shows_how_to_submit_a_report() {
    let (ctx, mut app) = fixture();
    let size = vec2(960., 630.);
    app.dialog = Some(Dialog::Fleets);
    app.fleets = Some(Panel::empty_fixture());
    render(&ctx, &mut app, size, vec![]);
    let frame = render(&ctx, &mut app, size, vec![]);
    assert!(labels(&frame).any(
        |(s, _)| s.starts_with("Get-Content -Raw ") && s.contains(r".\WinRes.exe swarm sync ")
    ));
    render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    assert!(app.dialog.is_none() && app.fleets.is_none());
}

#[test]
fn refresh_preserves_the_selected_fleet_and_handles_renumbered_private_exports() {
    let size = vec2(960., 630.);
    for private in [false, true] {
        let (ctx, mut app) = fixture();
        app.dialog = Some(Dialog::Fleets);
        app.private = private;
        let reports = samples();
        let view = |data| Reader::fixture(if private { mask(data) } else { data });
        app.fleets = Some(Panel {
            reader: view(reports.clone()),
            ..Panel::default()
        });
        render(&ctx, &mut app, size, vec![]);
        let selected = |app: &crate::ui::App| app.fleets.as_ref().unwrap().selected.clone();
        assert_eq!(selected(&app), if private { "Fleet 3" } else { "spot" });
        if !private {
            click_label(&ctx, &mut app, size, "night");
        }
        let mut next = reports.clone();
        next.insert("aaa".to_owned(), reports["batch"].clone());
        app.fleets.as_mut().unwrap().reader = view(next.clone());
        render(&ctx, &mut app, size, vec![]);
        assert_eq!(selected(&app), if private { "Fleet 4" } else { "night" });
        next.remove("night");
        app.fleets.as_mut().unwrap().reader = view(next);
        render(&ctx, &mut app, size, vec![]);
        assert_eq!(selected(&app), if private { "Fleet 3" } else { "spot" });
    }
}

#[test]
fn launcher_sheet_keeps_host_identity_and_redacts_process_and_session_fields() {
    let mut fleets = samples();
    let spot = fleets.get_mut("spot").unwrap();
    for w in &mut spot.workers[..2] {
        w.processes = Some(
            serde_json::from_value(json!([
                {"name":"claude","pid":8888,"ppid":0,"start_ticks":92,
                 "launcher":{"agent":"Claude","session":"run-47"},"task":"Private job","ssh_link":"dispatch-gpu"},
                {"name":"python3","command_hint":"load_data.py","pid":9910,"ppid":8888,
                 "start_ticks":93,"cpu_pct":75,"memory_bytes":1234}
            ]))
            .unwrap(),
        );
    }
    let masked = mask(fleets.clone());
    let data = serde_json::to_string(&masked).unwrap();
    for secret in [
        "claude",
        "run-47",
        "dispatch-gpu",
        "Private job",
        "Claude",
        "load_data.py",
        "python3",
        "command_hint",
        "8888",
        "9910",
    ] {
        assert!(!data.contains(secret));
    }
    let tasks = |i: usize| masked["Fleet 3"].workers[i].processes.as_ref().unwrap();
    assert_eq!(tasks(0)[0].launcher, tasks(1)[0].launcher);
    assert!(tasks(0)[0].ssh_link.is_some());
    assert_eq!(tasks(0)[0].ssh_link, tasks(1)[0].ssh_link);
    assert_eq!(tasks(0)[1].ppid, tasks(0)[0].pid);
    let (ctx, mut app) = fixture();
    let size = vec2(1260., 790.);
    app.dialog = Some(Dialog::Fleets);
    app.fleets = Some(Panel {
        reader: Reader::fixture(fleets),
        ..Panel::with_trees(true)
    });
    render(&ctx, &mut app, size, vec![]);
    let frame = render(&ctx, &mut app, size, vec![]);
    for label in [
        "Claude  ·  run-47",
        "Data load",
        "Shard A",
        "Shard B",
        "~3.00 cores",
    ] {
        assert!(labels(&frame).any(|(s, _)| s == label), "missing {label}");
    }
    assert!(!app.can_mirror());
    click_label(&ctx, &mut app, size, "Workers");
    assert!(app.fleets.as_ref().unwrap().trees.is_none());
    click_label(&ctx, &mut app, size, "Tree");
    assert!(app.fleets.as_ref().unwrap().trees.is_some());
}

#[test]
fn task_headers_reorder_live_work_without_closing_the_machine_breakdown() {
    let mut data = samples();
    let spot = data.get_mut("spot").unwrap();
    let readings = [
        ("Validate", 75, 1000),
        ("Load", 25, 3000),
        ("Compile", 10, 2000),
    ];
    for (w, (task, cpu, ram)) in spot.workers.iter_mut().zip(readings) {
        w.observed_ms = None;
        w.state = State::Running;
        w.cpus = Some(4);
        w.processes = Some(
            serde_json::from_value(json!([{
                "name":"python3","pid":1,"ppid":0,"start_ticks":21,
                "cpu_pct":cpu,"memory_bytes":ram,
                "launcher":{"agent":"Claude","session":"pipeline"},
                "task":task
            }]))
            .unwrap(),
        );
    }
    let (ctx, mut app) = fixture();
    let size = vec2(1260., 790.);
    app.dialog = Some(Dialog::Fleets);
    app.fleets = Some(Panel {
        reader: Reader::fixture(data),
        ..Panel::tasks()
    });
    let positions = |app: &mut crate::ui::App| {
        let out = render(&ctx, app, size, vec![]);
        [
            "Task",
            "CPU cores",
            "RAM",
            "Workers",
            "Usage",
            "Tasks",
            "More",
        ]
        .map(|s| {
            labels(&out)
                .filter(|(t, _)| *t == s)
                .last()
                .unwrap_or_else(|| panic!("missing {s}"))
                .1
        })
    };
    render(&ctx, &mut app, size, vec![]);
    let fixed = positions(&mut app);
    click_label(&ctx, &mut app, size, "Validate");
    assert_eq!(positions(&mut app), fixed);
    for (column, order) in [
        ("RAM", ["Load", "Compile", "Validate"]),
        ("Task", ["Compile", "Load", "Validate"]),
        ("CPU cores", ["Validate", "Load", "Compile"]),
    ] {
        click_label(&ctx, &mut app, size, column);
        let out = render(&ctx, &mut app, size, vec![]);
        let pos = |text: &str| labels(&out).find(|(s, _)| *s == text).unwrap().1.top();
        assert!(
            pos(order[0]) < pos(order[1]) && pos(order[1]) < pos(order[2]),
            "{column}"
        );
        assert!(labels(&out).any(|(s, _)| s == "Run tree"));
        assert_eq!(positions(&mut app), fixed);
    }
}

#[test]
fn compare_runs_then_follow_a_gpu_task_and_return_to_the_same_search() {
    let mut data = samples();
    let spot = data.get_mut("spot").unwrap();
    for (i, w) in spot.workers.iter_mut().enumerate() {
        w.observed_ms = None;
        w.state = State::Running;
        w.cpus = Some(4);
        w.label = Some(["Coordinator", "GPU worker", "Shard C"][i].into());
        let mut launcher = json!({"name":"claude","pid":20,"ppid":0,"start_ticks":40,
                                  "cpu_pct":1,"memory_bytes":200});
        if i != 2 {
            launcher["launcher"] = json!({"agent":"Claude","session":"run-47"});
        } else {
            launcher["cpu_pct"] = json!(90);
        }
        if i == 1 {
            launcher["name"] = json!("sshd-session");
        }
        let mut list = vec![launcher];
        if i == 0 {
            list.push(json!({"name":"ssh","pid":44,"ppid":20,"start_ticks":41,"cpu_pct":0,"memory_bytes":10,
                             "launcher":{"agent":"Claude","session":"run-47"},"ssh_link":"gpu-01"}));
        }
        if i == 1 {
            list[0]["ssh_link"] = json!("gpu-01");
            list.push(json!({"name":"python3","pid":44,"ppid":20,"start_ticks":41,
                             "command_hint":"load_data.py","cpu_pct":50,"memory_bytes":400}));
        }
        w.processes = Some(serde_json::from_value(json!(list)).unwrap());
    }
    let (ctx, mut app) = fixture();
    let size = vec2(1260., 790.);
    app.dialog = Some(Dialog::Fleets);
    app.fleets = Some(Panel {
        reader: Reader::fixture(data),
        ..Panel::with_trees(true)
    });
    let has = |f: &FullOutput, expected: &str| labels(f).any(|(s, _)| s == expected);
    let run = "Claude  ·  run-47";
    let unlinked = "claude  ·  Shard C  ·  PID 20";
    click_label(&ctx, &mut app, size, "More");
    click_label(&ctx, &mut app, size, "Collapse all");
    let out = render(&ctx, &mut app, size, vec![]);
    let pos = |text: &str| labels(&out).find(|(s, _)| *s == text).unwrap().1.top();
    assert!(pos(unlinked) < pos(run));
    assert!(!has(&out, "python3"));
    click_label(&ctx, &mut app, size, run);
    let out = render(&ctx, &mut app, size, vec![]);
    assert!(has(&out, "python3"));
    click_label(&ctx, &mut app, size, "More");
    click_label(&ctx, &mut app, size, "Collapse all");
    render(&ctx, &mut app, size, vec![key(Key::Slash)]);
    let out = render(&ctx, &mut app, size, vec![Event::Text("Data load".into())]);
    for expected in [run, "claude", "python3", "2.08 cores"] {
        assert!(has(&out, expected), "missing {expected}");
    }
    assert!(!has(&out, unlinked));
    click_label(&ctx, &mut app, size, "python3");
    let out = render(&ctx, &mut app, size, vec![]);
    let back = "Back";
    assert!(has(&out, back) && has(&out, "PID 44") && has(&out, run));
    for name in [
        "Coordinator",
        "GPU worker",
        "ssh",
        "Linked",
        "claude",
        "python3",
    ] {
        assert!(has(&out, name), "missing global ancestor or label {name}");
    }
    click_label(&ctx, &mut app, size, back);
    let out = render(&ctx, &mut app, size, vec![]);
    assert!(has(&out, run) && has(&out, "claude") && !has(&out, unlinked));
    click_label(&ctx, &mut app, size, "python3");
    render(&ctx, &mut app, size, vec![key(Key::Escape)]);
    let out = render(&ctx, &mut app, size, vec![]);
    assert!(has(&out, run) && app.dialog == Some(Dialog::Fleets));
}

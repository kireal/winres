use super::*;
use crate::telemetry::host::ProcessSample;
use crate::ui::tests::{click_label, fixture, labels, render};

fn group_inputs(rows: Vec<Task>, host: usize) -> Machine {
    let mut m = Machine::new(Source::Peer(host as u64));
    m.title = format!("Host {host}");
    m.capacity = Some(8.);
    m.contributes = true;
    m.forest = Some(Arc::new(Forest::new(rows, false)));
    m
}

fn process(pid: u32, parent: u32, name: &str, cpu: f32, mem: u64) -> Task {
    Task {
        pid,
        ppid: parent,
        start_ticks: u64::from(pid),
        name: name.into(),
        cpu_pct: Some(cpu),
        memory_bytes: Some(mem),
        disk_bps: None,
        watts: None,
        launcher: None,
        task_label: None,
        ssh_link: None,
        command_hint: None,
    }
}

fn read(groups: &mut groups::Groups, machines: &mut [Machine], query: &str) {
    let filter = Filter {
        usage: true,
        tasks: true,
        grouped: true,
        query: query.into(),
        ..Default::default()
    };
    for m in machines.iter_mut() {
        m.dirty = true;
    }
    groups.refresh(&Context::default(), machines, &filter, None, false, None);
}

#[test]
fn reported_runs_and_app_helpers_partition_usage_even_with_repeated_pids() {
    let mut groups = groups::Groups::default();
    let mut hosts = [0, 1, 2].map(|i| {
        let mut worker = process(3, 2, "python3", 50., 100);
        worker.launcher = Some(Launcher {
            agent: "Claude".into(),
            session: if i < 2 { "session A" } else { "session B" }.into(),
        });
        worker.task_label = Some("Prepare shards".into());
        let mut host = group_inputs(
            vec![
                process(2, 1, "claude", 5., 20),
                worker,
                process(4, 3, "data-loader", 10., 80),
                process(5, 1, "Browser", 5., 50),
                process(6, 5, "Renderer", 10., 70),
            ],
            i,
        );
        host.apps = vec![
            None,
            Some("Python".into()),
            None,
            Some("Browser".into()),
            Some("Browser".into()),
        ];
        host
    });
    read(&mut groups, &mut hosts, "");
    let v = &groups.usage;
    assert_eq!(v.rows.len(), 3);
    assert_eq!((v.total.count, v.total.memory), (15, 960));
    assert!((v.total.cpu - 19.2).abs() < 0.001);
    let first = v
        .rows
        .iter()
        .find(|r| r.title.ends_with("session A"))
        .unwrap();
    assert_eq!(first.costs.total.memory, 400);
    assert_eq!(first.location, "2 hosts");
    assert_eq!(
        first.costs.details[&(1, "Prepare shards".to_owned())].memory,
        180
    );
    hosts[0].contributes = false;
    read(&mut groups, &mut hosts, "session a");
    let v = &groups.usage;
    assert_eq!(v.rows.len(), 1);
    assert!(v.partial && v.rows[0].costs.partial);
    assert_eq!((v.total.count, v.total.memory), (3, 200));
    assert_eq!(v.rows[0].location, "Host 1");
}

#[test]
fn compact_ranking_keeps_ram_heavy_apps_and_accounts_for_the_tail() {
    let mut groups = groups::Groups::default();
    let mut rows = (2..=31)
        .map(|pid| process(pid, 1, &format!("tool-{pid}"), 1., 10))
        .collect::<Vec<_>>();
    rows.push(process(32, 1, "memory hog", 0., 1500));
    rows.push(process(33, 1, "cpu hog", 52., 100));
    let mut hosts = [group_inputs(rows.clone(), 1)];
    read(&mut groups, &mut hosts, "");
    let v = &mut groups.usage;
    assert_eq!(v.rows[0].title, "memory hog");
    assert_eq!(v.rows[1].title, "cpu hog");
    assert_eq!((v.rest(LIMIT).count, v.rest(LIMIT).memory), (27, 270));
    v.sort = Sort::Cpu;
    v.sort_rows();
    assert_eq!(v.rows[0].title, "cpu hog");
    v.sort = Sort::Ram;
    v.sort_rows();
    assert_eq!(v.rows[0].title, "memory hog");
    rows.pop();
    hosts[0] = group_inputs(rows, 1);
    read(&mut groups, &mut hosts, "");
    assert_eq!(groups.usage.total.count, 31);
    assert!(!groups.usage.rows.iter().any(|r| r.title == "cpu hog"));
}

#[test]
fn usage_shows_the_system_group_only_in_the_summary_and_keeps_a_way_back() {
    let (ctx, mut app) = fixture();
    app.private = true;
    let size = vec2(1320., 820.);
    app.sample.host.processes = (1..=50)
        .map(|pid| ProcessSample {
            pid,
            started: u64::from(pid),
            name: format!("Worker-{pid}"),
            system_service: pid <= 40,
            rates_valid: true,
            memory: 1 << 20,
            cpu_pct: 1.,
            ..Default::default()
        })
        .collect();
    app.table.update(&mut app.sample.clone(), false);
    click_label(&ctx, &mut app, size, "Usage");
    render(&ctx, &mut app, size, vec![]);
    let panel = app.local_tree.as_mut().unwrap();
    panel.machines[0].contributes = true;
    panel.frozen = true;
    let out = render(&ctx, &mut app, size, vec![]);
    let has = |out: &FullOutput, text: &str| labels(out).any(|(s, _)| s == text);
    let header = |out: &FullOutput| {
        ["Top usage", "CPU cores", "RAM"]
            .map(|title| labels(out).filter(|(s, _)| *s == title).last().unwrap().1)
    };
    let fixed = header(&out);
    assert!(has(&out, "Windows services") && has(&out, "Other (6)"));
    assert!(!has(&out, "Worker-1"));
    click_label(&ctx, &mut app, size, "Other (6)");
    assert!(has(&render(&ctx, &mut app, size, vec![]), "All groups"));
    click_label(&ctx, &mut app, size, "Back");
    click_label(&ctx, &mut app, size, "Windows services");
    let out = render(&ctx, &mut app, size, vec![]);
    assert_eq!(header(&out), fixed);
    assert!(has(&out, "Worker-1") && has(&out, "Other (35)"));
    click_label(&ctx, &mut app, size, "Other (35)");
    assert!(!has(&render(&ctx, &mut app, size, vec![]), "Other (35)"));
    click_label(&ctx, &mut app, size, "Back");
    click_label(&ctx, &mut app, size, "Back");
    click_label(&ctx, &mut app, size, "Tasks");
    assert!(!app.local_tree.as_ref().unwrap().is_usage());
    click_label(&ctx, &mut app, size, "Usage");
    assert!(app.local_tree.as_ref().unwrap().is_usage());
}

#[test]
fn local_group_charts_include_only_the_selected_members_with_optional_meters() {
    for size in [vec2(960., 630.), vec2(1560., 940.)] {
        let (ctx, mut app) = fixture();
        app.private = true;
        app.sample.host.processes = [
            (5, "Editor", "Editor", 18.),
            (6, "Renderer", "Editor", 7.),
            (9, "Other", "Separate", 55.),
        ]
        .into_iter()
        .map(|(pid, name, bundle, cpu_pct)| ProcessSample {
            pid,
            started: 100 + u64::from(pid),
            name: name.into(),
            application: Some(bundle.into()),
            memory: 1 << 30,
            rates_valid: true,
            cpu_pct,
            disk_specific: true,
            read_bps: 2048,
            write_bps: 1024,
            ..Default::default()
        })
        .collect();
        app.table.update(&mut app.sample.clone(), false);
        let has = |out: &FullOutput, t: &str| labels(out).any(|(s, _)| s == t);
        click_label(&ctx, &mut app, size, "Usage");
        render(&ctx, &mut app, size, vec![]);
        let panel = app.local_tree.as_mut().unwrap();
        panel.machines[0].contributes = true;
        panel.frozen = true;
        click_label(&ctx, &mut app, size, "Editor");
        render(&ctx, &mut app, size, vec![]);
        let out = render(&ctx, &mut app, size, vec![]);
        for s in [
            "8.00 cores",
            "2.00 GiB",
            "PC I/O",
            "6.0 KiB/s",
            "PC power ~",
            "16.25 W",
            "Renderer",
        ] {
            assert!(has(&out, s), "missing {s} at {size:?} in {:?}", app.dialog);
        }
        click_label(&ctx, &mut app, size, "Renderer");
        let out = render(&ctx, &mut app, size, vec![]);
        for s in ["2.24 cores", "1.00 GiB", "3.0 KiB/s", "4.55 W"] {
            assert!(has(&out, s), "missing {s} at {size:?}");
        }
        click_label(&ctx, &mut app, size, "Renderer");
        assert!(has(&render(&ctx, &mut app, size, vec![]), "8.00 cores"));
    }
}

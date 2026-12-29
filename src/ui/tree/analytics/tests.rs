use super::*;
use crate::process::tree::{Launcher, Part};

fn sample(reported: bool) -> (Machine, BTreeMap<groups::Id, groups::Branches>) {
    let mut tasks: Vec<Task> = serde_json::from_value(serde_json::json!([
        {"name":"claude", "pid":1,"ppid":0,"start_ticks":1,"cpu_pct":5,"memory_bytes":250},
        {"name":"pytest", "pid":2,"ppid":1,"start_ticks":2,"cpu_pct":25,"memory_bytes":500},
        {"name":"cargo", "pid":3,"ppid":1,"start_ticks":3,"cpu_pct":50,"memory_bytes":1000}
    ]))
    .unwrap();
    if reported {
        tasks[2].launcher = Some(Launcher {
            agent: "Claude".into(),
            session: "run-9".into(),
        });
        tasks[2].task_label = Some("Compile".into());
    }
    let mut m = Machine::new(Source::Peer(11));
    m.title = "Linux".into();
    m.capacity = Some(8.);
    m.contributes = true;
    let forest = Arc::new(Forest::new(tasks, false));
    let mut groups = BTreeMap::new();
    for (origin, forest) in forest.by_launcher(&Default::default()) {
        let source = (!matches!(origin, Origin::Reported(_))).then_some(m.id.clone());
        let mut branches = groups::Branches::default();
        branches.parts.push(Part {
            machine: 0,
            forest,
            active: true,
            factor: Some(0.08),
        });
        if reported {
            branches.missing.insert(Some("Compile".into()));
        }
        groups.insert((origin, source), branches);
    }
    m.forest = Some(forest);
    (m, groups)
}

#[test]
fn reporting_a_sibling_keeps_the_open_command_and_marks_only_the_affected_task_partial() {
    let mut view = View::default();
    let (m, groups) = sample(false);
    view.refresh(groups, &[m], "", Order::Cpu, None);
    assert_eq!(view.count(), 2);
    assert_eq!(view.rows.len(), 3);
    let test = view.rows.iter().find(|r| r.title == "Test").unwrap();
    let initial = test.run.clone();
    view.open = Some(test.id.clone());
    for reported in [true, false] {
        let (m, groups) = sample(reported);
        view.refresh(groups, &[m], "", Order::Cpu, None);
        let test = view
            .rows
            .iter()
            .find(|r| Some(&r.id) == view.open.as_ref())
            .unwrap();
        assert!(!test.partial);
        assert_eq!(test.title, "Test");
        assert_eq!(test.run != initial, reported);
        assert_eq!(view.partial, reported);
        assert_eq!(view.unavailable, 0);
        if reported {
            assert!(
                view.rows
                    .iter()
                    .find(|r| r.title == "Compile")
                    .unwrap()
                    .partial
            );
        }
        assert_eq!(view.total.memory, 1750);
        assert_eq!(view.total.count, 3);
    }
}

#[test]
fn a_disconnected_host_loses_its_charges_and_recovers_on_the_next_live_tree() {
    let mut view = View::default();
    let (mut m, groups) = sample(false);
    view.refresh(groups, std::slice::from_ref(&m), "", Order::Cpu, None);
    m.contributes = false;
    m.forest = None;
    view.refresh(BTreeMap::new(), &[m], "", Order::Cpu, None);
    assert_eq!(
        (view.count(), view.total.memory, view.lost_hosts),
        (0, 0, 1)
    );
    assert!(view.partial);
    let (m, groups) = sample(false);
    view.refresh(groups, &[m], "", Order::Cpu, None);
    assert_eq!(
        (view.count(), view.total.memory, view.lost_hosts),
        (2, 1750, 0)
    );
    assert!(!view.partial);
}

#[test]
fn repeated_commands_share_a_caption_without_combining_launchers_or_reported_work() {
    let mut hosts = vec![];
    for i in 0..2 {
        let mut m = Machine::new(Source::Peer(40 + i));
        m.title = format!("Machine {i}");
        m.capacity = Some(10.);
        m.contributes = true;
        let tasks: Vec<Task> = serde_json::from_value(serde_json::json!([
            {"name":"claude", "pid":1,"ppid":0,"start_ticks":1,"cpu_pct":1,"memory_bytes":10},
            {"name":"python3", "pid":2,"ppid":1,"start_ticks":2,"cpu_pct":10,"memory_bytes":100},
            {"name":"python3", "pid":3,"ppid":1,"start_ticks":3,"cpu_pct":20,"memory_bytes":200},
            {"name":"codex", "pid":4,"ppid":0,"start_ticks":4,"cpu_pct":1,"memory_bytes":10},
            {"name":"python3", "pid":5,"ppid":4,"start_ticks":5,"cpu_pct":5,"memory_bytes":70},
            {"name":"python3", "pid":6,"ppid":0,"start_ticks":6,"cpu_pct":5,"memory_bytes":20,
              "launcher":{"agent":"Claude","session":format!("run-{i}")},"task":"Python job"}
        ]))
        .unwrap();
        m.forest = Some(Arc::new(Forest::new(tasks, false)));
        hosts.push(m);
    }
    let mut panel = Panel::tasks();
    panel.machines = hosts;
    let ctx = Context::default();
    panel
        .groups
        .refresh(&ctx, &mut panel.machines, &panel.filter, None, false, None);
    let tasks = &panel.groups.tasks;
    assert_eq!(tasks.count(), 4);
    let row = &tasks.rows[0];
    assert_eq!(
        (&*row.title, &*row.agent, row.commands.len()),
        ("Python job", "Claude", 4)
    );
    assert_eq!((row.cost.totals.cpu, row.cost.totals.memory), (6., 600));
    assert_eq!((tasks.total.count, tasks.total.memory), (12, 820));
    let runs = row.run.clone().unwrap();
    assert_eq!(runs.len(), 2);
    let data = panel.task_snapshot();
    assert_eq!(data.jobs[0].commands_on(Some(0)), 2);
    assert!(
        data.describe(&data.jobs[0], None, false)
            .contains("4 commands")
    );
    panel.inspect_run(runs);
    panel
        .groups
        .refresh(&ctx, &mut panel.machines, &panel.filter, None, false, None);
    assert_eq!(panel.groups.items.len(), 2);
    assert!(panel.groups.items.iter().all(|g| g.run.hosts == 1));
    assert!(panel.back() && panel.is_tasks());
}

#[test]
fn report_chart_follows_a_low_ranked_task_without_opening_the_dashboard() {
    let tasks: Vec<Task> = serde_json::from_value(serde_json::Value::Array(
        (1..=52)
            .map(|pid| {
                serde_json::json!({
                    "name": "python3", "pid": pid, "ppid": 0, "start_ticks": pid,
                    "cpu_pct": 1, "memory_bytes": 10,
                    "launcher": {"agent": "Claude", "session": "long"},
                    "task": format!("job-{pid}")
                })
            })
            .collect(),
    ))
    .unwrap();
    let mut m = Machine::new(Source::Local);
    m.capacity = Some(4.);
    m.contributes = true;
    m.forest = Some(Arc::new(Forest::new(tasks, false)));
    let mut panel = Panel::tasks();
    panel.machines.push(m);
    let ctx = Context::default();
    let start = std::time::Instant::now();
    let refresh = |panel: &mut Panel, n| {
        panel.machines[0].observed = Some(start + std::time::Duration::from_secs(n));
        panel.machines[0].dirty = true;
        panel
            .groups
            .refresh(&ctx, &mut panel.machines, &panel.filter, None, false, None);
    };
    refresh(&mut panel, 0);
    let data = panel.task_snapshot();
    assert_eq!(data.jobs.len(), 52);
    let id = data.jobs.last().unwrap().id;
    assert_eq!(data.history.samples(id), 0);
    panel.groups.tasks.report = Some(id);
    refresh(&mut panel, 1);
    refresh(&mut panel, 2);
    let data = panel.task_snapshot();
    assert!(panel.groups.tasks.open.is_none());
    assert_eq!(data.history.samples(id), 2);
    assert_eq!(data.history.samples(id.with(&Source::Local)), 2);
}

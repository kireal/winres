use super::*;

fn task(pid: u32, ppid: u32, name: &str, cpu: f32) -> Task {
    Task {
        pid,
        ppid,
        name: name.into(),
        launcher: None,
        task_label: None,
        command_hint: None,
        ssh_link: None,
        start_ticks: 100 + u64::from(pid),
        cpu_pct: Some(cpu),
        memory_bytes: Some(1024),
        disk_bps: None,
        watts: None,
    }
}
fn sample() -> Forest {
    Forest::new(
        [
            task(60, 50, "Python", 4.),
            task(40, 1, "claude", 0.),
            task(35, 1, "Terminal", 0.),
            task(50, 41, "zsh", 1.),
            task(1, 0, "launchd", 0.),
            task(41, 40, "agent", 0.),
            task(7, 1, "browser", 3.),
            task(85, 50, "worker", 2.),
        ],
        false,
    )
}
fn pids(f: &Forest, folds: &Folds, query: &str, agents: bool) -> Vec<u32> {
    f.visible(Order::Cpu, folds, query, agents, None)
        .iter()
        .map(|r| f.nodes[r.index].task.pid)
        .collect()
}

#[test]
fn hierarchy_keeps_edges_sorts_siblings_and_totals_each_process_once() {
    let f = sample();
    let mut folds = Folds::default();
    let rows = f.visible(Order::Cpu, &folds, "", false, None);
    assert_eq!(pids(&f, &folds, "", false), [1, 40, 41, 50, 60, 85, 7, 35]);
    assert_eq!(
        rows.iter().map(|r| r.depth).collect::<Vec<_>>(),
        [0, 1, 2, 3, 4, 4, 1, 1]
    );
    let n = &f.nodes[rows[1].index];
    assert_eq!(
        (n.totals.cpu, n.totals.memory, n.totals.count),
        (7., 5120, 5)
    );
    assert_eq!(f.nodes[rows[0].index].totals.cpu, 10.);
    folds.toggle(n.task.key());
    assert_eq!(pids(&f, &folds, "", false), [1, 40, 7, 35]);
    assert_eq!(pids(&f, &folds, "PYTHON", false), [1, 40, 41, 50, 60]);
    assert_eq!(pids(&f, &folds, "50", false), [1, 40, 41, 50, 60, 85]);
    assert_eq!(
        pids(&f, &Folds::default(), "", true),
        [1, 40, 41, 50, 60, 85]
    );
    assert_eq!(f.nodes[rows[1].index].totals.count, 5);
    folds.closed = true;
    folds.retain(&Forest::new([], false));
    assert!(folds.is_closed(n.task.key()));
}

#[test]
fn orphans_reused_ids_and_cycles_never_merge_unrelated_work() {
    let mut old = task(9, 4, "old-worker", 1.);
    old.start_ticks = 99;
    let mut a = task(21, 22, "cycle-a", 2.);
    a.start_ticks = 500;
    let mut b = task(22, 21, "cycle-b", 3.);
    b.start_ticks = 500;
    let f = Forest::new(
        [
            task(4, 0, "new-parent", 8.),
            old,
            task(17, 15, "orphan", 4.),
            a,
            b,
            task(30, 30, "self", 1.),
        ],
        true,
    );
    assert!(
        f.partial
            && f.nodes
                .iter()
                .all(|n| n.parent.is_none() && n.totals.count == 1)
    );
    assert_eq!(pids(&f, &Folds::default(), "", false).len(), 6);
    let first = Forest::new([task(9, 0, "new", 3.)], false);
    assert!(
        first
            .visible(Order::Cpu, &Folds::default(), "", false, Some((9, 99)))
            .is_empty()
    );
}

#[test]
fn unknown_counters_stay_distinct_from_a_measured_zero() {
    let mut child = task(2, 1, "cold", 0.);
    child.cpu_pct = None;
    child.memory_bytes = None;
    let f = Forest::new([task(1, 0, "parent", 0.), child], false);
    assert_eq!(f.nodes[1].totals.cpu_count, 0);
    assert_eq!(f.nodes[0].totals.cpu_count, 1);
    assert_eq!(f.nodes[0].totals.memory_count, 1);
    assert_eq!(f.nodes[0].totals.cpu, 0.);
    assert_eq!(f.nodes[0].totals.count, 2);
}

#[test]
fn deep_walk_does_not_recurse_or_build_a_copy_of_every_ancestor_path() {
    let f = Forest::new(
        (1..=16_384).rev().map(|pid| task(pid, pid - 1, "tool", 0.)),
        false,
    );
    let rows = f.visible(Order::Name, &Folds::default(), "16384", false, None);
    assert_eq!(rows.len(), 16_384);
    assert_eq!(rows.last().unwrap().depth, 16_383);
    assert_eq!(f.nodes[rows[0].index].totals.count, 16_384);
}

fn declaration(session: &str, hint: Option<&str>) -> Declaration {
    Declaration {
        task_label: None,
        launcher: Launcher {
            agent: "Claude".into(),
            session: session.into(),
        },
        command_hint: hint.map(str::to_owned),
        ssh_link: None,
    }
}

#[test]
fn only_a_declared_session_can_join_the_client_and_the_remote_command() {
    let local = Forest::new(
        [
            task(1, 0, "launchd", 1.),
            task(2, 1, "claude", 2.),
            task(3, 2, "agent", 3.),
            task(4, 3, "zsh", 4.),
            task(5, 4, "ssh", 5.),
            task(6, 1, "claude", 6.),
        ],
        false,
    );
    let remote = Forest::new(
        [
            task(2, 1, "sshd-session", 2.),
            task(3, 2, "bash", 3.),
            task(4, 3, "python3", 4.),
            task(5, 4, "data-loader", 5.),
        ],
        false,
    );
    let client = local.by_launcher(&HashMap::from([((5, 105), declaration("run-1", None))]));
    let server = remote.by_launcher(&HashMap::from([(
        (4, 104),
        declaration("run-1", Some("load_data.py")),
    )]));
    assert_eq!(client.len(), 2);
    assert!(matches!(&client[1].0, Origin::Agent((6, 106), _)));
    assert_eq!(server.len(), 1);
    assert_eq!(client[0].0, server[0].0);
    assert_eq!(
        pids(&client[0].1, &Folds::default(), "", false),
        [2, 3, 4, 5]
    );
    assert_eq!(
        pids(&server[0].1, &Folds::default(), "DATA LOAD", false),
        [2, 3, 4, 5]
    );
    assert_eq!(server[0].1.nodes[2].activity, Some(Activity::DataLoad));
    assert_eq!(server[0].1.totals().work, Work::One(Activity::DataLoad));
    assert_eq!(client[0].1.totals().work, Work::Unknown);
    let anonymous = remote.by_launcher(&HashMap::new());
    assert!(matches!(&anonymous[0].0, Origin::Ssh(_)));
    assert_eq!(
        anonymous[0]
            .1
            .nodes
            .iter()
            .find(|n| n.task.pid == 4)
            .unwrap()
            .activity,
        None
    );
}

#[test]
fn concurrent_launches_and_shared_ssh_listeners_do_not_claim_each_others_children() {
    let forest = Forest::new(
        [
            task(1, 0, "claude", 1.),
            task(2, 1, "ssh", 2.),
            task(3, 1, "ssh", 3.),
            task(4, 1, "zsh", 4.),
            task(5, 0, "sshd", 5.),
            task(6, 5, "bash", 6.),
            task(7, 5, "bash", 7.),
            task(8, 6, "rustc", 8.),
            task(9, 7, "pytest", 9.),
        ],
        false,
    );
    let groups = forest.by_launcher(&HashMap::from([
        ((2, 102), declaration("a", None)),
        ((3, 103), declaration("b", None)),
        ((8, 108), declaration("a", None)),
    ]));
    assert_eq!(groups.len(), 4);
    let members = groups
        .iter()
        .map(|(_, f)| pids(f, &Folds::default(), "", false))
        .collect::<Vec<_>>();
    assert_eq!(members, [vec![6, 8, 2], vec![3], vec![1, 4], vec![7, 9]]);
    assert_eq!(
        groups.iter().map(|(_, f)| f.totals().count).sum::<usize>(),
        8
    );
    assert_eq!(groups[0].1.totals().work, Work::One(Activity::Build));
    assert_eq!(forest.totals().work, Work::Mixed);
}

#[test]
fn top_paths_reject_a_reused_pid_with_a_new_name_and_omit_unranked_descendants() {
    let f = sample();
    let mut folds = Folds::default();
    folds.set_all(true);
    let paths = f.paths(&folds, &[(50, "zsh".into()), (7, "another".into())]);
    assert_eq!(
        paths
            .iter()
            .map(|v| f.nodes[v.index].task.pid)
            .collect::<Vec<_>>(),
        [1, 40, 41, 50]
    );
    assert!(
        paths
            .iter()
            .take(3)
            .all(|v| v.locked && v.expanded && !v.matched)
    );
    assert!(paths.last().unwrap().matched);
    assert_eq!(f.totals().count, 8);
}

#[test]
fn worker_hints_and_launcher_labels_are_bounded_and_cannot_hold_an_argument_list() {
    let mut t = task(2, 0, "python3", 50.);
    t.launcher = Some(declaration("session", None).launcher);
    t.command_hint = Some("train.py".into());
    assert!(t.valid());
    assert_eq!(
        Forest::new([t.clone()], false).totals().work,
        Work::One(Activity::Training)
    );
    for invalid in ["train.py --input data", "/tmp/train.py", "build", ""] {
        t.command_hint = Some(invalid.into());
        assert!(!t.valid());
    }
    t.command_hint = None;
    for invalid in ["", " ", "run/05", "task\n", &"x".repeat(49)] {
        t.launcher.as_mut().unwrap().session = invalid.to_owned();
        assert!(!t.valid());
    }
}

fn tagged(mut t: Task, link: &str) -> Task {
    t.launcher = Some(declaration("one-run", None).launcher);
    t.ssh_link = Some(link.into());
    assert!(t.valid());
    t
}

fn part<const N: usize>(machine: usize, capacity: u16, tasks: [Task; N]) -> Part {
    Part {
        machine,
        factor: Some(f32::from(capacity) / 100.),
        active: true,
        forest: Forest::new(tasks, false),
    }
}

#[test]
fn a_global_tree_follows_parallel_dispatches_and_preserves_host_bounded_identity() {
    // Same PIDs and birth stamps on every host. Only the labels identify
    // which outgoing SSH process launched which server-side branch.
    let worker = |host, link, executable| {
        part(
            host,
            8,
            [
                task(1, 0, "sshd-session", 0.),
                task(2, 1, "bash", 0.),
                tagged(task(3, 2, executable, 50.), link),
            ],
        )
    };
    let run = Run::join(vec![
        worker(2, "two", "rustc"),
        part(
            0,
            4,
            [
                task(1, 0, "claude", 25.),
                tagged(task(2, 1, "ssh", 0.), "one"),
                tagged(task(3, 1, "ssh", 0.), "two"),
            ],
        ),
        worker(1, "one", "data-loader"),
    ]);
    let output = |rows: Vec<Visible>| {
        rows.into_iter()
            .map(|r| {
                (
                    run.machine[r.index],
                    run.forest.nodes[r.index].task.pid,
                    r.depth,
                )
            })
            .collect::<Vec<_>>()
    };
    let rows = run.visible(Order::Cpu, "", None, |_, _| false);
    assert_eq!(run.hosts, 3);
    assert_eq!(
        run.hop.iter().flatten().copied().collect::<Vec<_>>(),
        [Hop::Reported; 2]
    );
    let total = run.forest.nodes[rows[0].index].totals;
    assert_eq!(
        (total.count, total.cpu, total.memory, total.work),
        (9, 9., 9 * 1024, Work::Mixed)
    );
    let path = output(run.visible(Order::Cpu, "", Some((1, (3, 103))), |_, _| false));
    assert_eq!(
        path,
        [(0, 1, 0), (0, 2, 1), (1, 1, 2), (1, 2, 3), (1, 3, 4)]
    );
    let folded = output(run.visible(Order::Cpu, "", None, |host, key| {
        host == 0 && key == (2, 102)
    }));
    assert_eq!(folded.len(), 6);
    assert!(!folded.iter().any(|(m, _, _)| *m == 1));
    assert!(folded.contains(&(2, 3, 4)));
    assert_eq!(run.forest.totals().cpu, 9.);
    let matched = run.visible(Order::Cpu, "data load", None, |_, _| true);
    assert_eq!(matched.iter().filter(|r| r.matched).count(), 1);
    assert_eq!(output(matched), output(rows));
    assert!(
        run.visible(Order::Cpu, "pytest", None, |_, _| false)
            .is_empty()
    );
}

#[test]
fn only_a_single_untagged_pair_can_suggest_a_hop_inside_one_declared_run() {
    let server = || part(4, 8, [task(1, 0, "sshd", 0.), task(2, 1, "sh", 1.)]);
    let client = || task(1, 0, "ssh", 1.);
    let run = Run::join(vec![part(0, 4, [client()]), server()]);
    assert_eq!(run.hop, [None, Some(Hop::SameRun), None]);
    assert_eq!(run.forest.nodes[0].totals.count, 3);
    for parts in [
        vec![part(0, 4, [client(), task(2, 0, "ssh", 1.)]), server()],
        vec![part(0, 4, [tagged(client(), "unmatched")]), server()],
        vec![
            part(0, 4, [client()]),
            part(
                1,
                8,
                [
                    task(1, 0, "sshd", 0.),
                    tagged(task(2, 1, "sh", 1.), "unmatched"),
                ],
            ),
        ],
        vec![
            part(
                0,
                4,
                [tagged(client(), "a"), tagged(task(2, 0, "ssh", 1.), "a")],
            ),
            part(1, 8, [tagged(task(1, 0, "sshd", 0.), "a")]),
        ],
    ] {
        let run = Run::join(parts);
        assert!(run.hop.iter().all(Option::is_none));
        assert_eq!(run.forest.totals().count, run.forest.nodes.len());
    }
}

#[test]
fn a_multi_hop_chain_keeps_local_edges_even_if_the_report_closes_a_loop() {
    let relay = |machine, entry, exit| {
        part(
            machine,
            4,
            [
                tagged(task(1, 0, "sshd-session", 0.), entry),
                task(2, 1, "bash", 0.),
                tagged(task(3, 2, "ssh", 25.), exit),
            ],
        )
    };
    let run = Run::join(vec![
        relay(0, "a", "b"),
        relay(1, "b", "c"),
        relay(2, "c", "d"),
    ]);
    assert_eq!(run.forest.nodes[0].totals.count, 9);
    assert_eq!(run.forest.nodes[0].totals.cpu, 3.);
    let run = Run::join(vec![
        relay(0, "a", "b"),
        relay(1, "b", "c"),
        relay(2, "c", "a"),
    ]);
    assert!(run.hop.iter().all(Option::is_none));
    for i in [0, 3, 6] {
        assert_eq!(run.forest.nodes[i].totals.count, 3);
        assert_eq!(run.forest.nodes[i + 2].parent, Some(i + 1));
    }
    assert_eq!(run.forest.totals().count, 9);
}

#[test]
fn task_summaries_partition_agents_and_shared_work_without_double_counting() {
    let label = |pid, parent, name, cpu, task_name: &str| {
        let mut t = task(pid, parent, name, cpu);
        t.launcher = Some(declaration("one-session", None).launcher);
        t.task_label = Some(task_name.into());
        if name == "cargo" {
            t.command_hint = Some("build".into());
        }
        assert!(t.valid());
        t
    };
    let run = Run::join(vec![
        part(
            0,
            4,
            [
                task(1, 0, "claude", 25.),
                task(2, 1, "zsh", 5.),
                label(3, 2, "cargo", 20., "Compile"),
                task(4, 3, "rustc", 25.),
                label(5, 1, "pytest", 25., "Test suite"),
            ],
        ),
        part(
            1,
            8,
            [
                label(3, 0, "cargo", 25., "Compile"),
                task(4, 3, "rustc", 25.),
            ],
        ),
    ]);
    let jobs = run.assignments(|i| Some([0.04, 0.08][i]));
    assert_eq!(jobs.len(), 3);
    let compile = jobs
        .iter()
        .find(|j| j.label.as_deref() == Some("Compile"))
        .unwrap();
    assert_eq!(compile.hosts.len(), 2);
    assert_eq!(compile.totals.cpu, 6.);
    assert_eq!(compile.totals.count, 5);
    assert_eq!(compile.activity(), Work::One(Activity::Build));
    let agent = jobs.iter().find(|j| j.background).unwrap();
    assert_eq!((agent.totals.cpu, agent.totals.count), (1., 1));
    let mut total = Totals::default();
    for job in jobs {
        total.add(job.totals);
    }
    assert_eq!((total.count, total.cpu, total.memory), (7, 8., 7 * 1024));
    assert_eq!(run.forest.totals().cpu, total.cpu);
}

#[test]
fn a_training_command_and_thirty_loader_children_are_a_single_inferred_assignment() {
    let mut root = task(1, 0, "python3", 1.);
    root.command_hint = Some("train.py".into());
    let forest = Forest::new(
        std::iter::once(root).chain((2..=31).map(|i| task(i, 1, "pt_data_worker", 2.))),
        false,
    );
    let run = Run::join(vec![Part {
        machine: 0,
        active: true,
        factor: Some(0.08),
        forest,
    }]);
    let jobs = run.assignments(|_| Some(0.08));
    assert_eq!(jobs.len(), 1);
    assert!(jobs[0].label.is_none() && !jobs[0].shared);
    assert_eq!(jobs[0].activity(), Work::One(Activity::Training));
    assert_eq!(jobs[0].totals.count, 31);
    assert!((jobs[0].totals.cpu - 4.88).abs() < 0.001);
    let unknown = run.assignments(|_| None);
    assert_eq!(unknown[0].totals.cpu_count, 0);
    assert_eq!(unknown[0].totals.memory, 31 * 1024);
}

#[test]
fn one_declared_build_does_not_own_an_unrelated_test_or_interpreter() {
    let mut build = task(3, 2, "cargo", 1.);
    build.launcher = Some(declaration("session-a", None).launcher);
    build.task_label = Some("Build server".into());
    let run = Run::join(vec![part(
        0,
        8,
        [
            task(1, 0, "claude", 1.),
            task(2, 1, "zsh", 1.),
            build,
            task(4, 3, "rustc", 34.),
            task(5, 2, "pytest", 12.),
            task(6, 2, "python3", 44.),
            task(7, 6, "git", 0.),
            task(8, 1, "Claude Helper", 1.),
        ],
    )]);
    let jobs = run.assignments(|_| Some(0.08));
    let find = |pid| {
        jobs.iter()
            .find(|j| j.dispatch.is_some_and(|d| d.key.0 == pid))
            .unwrap()
    };
    let build = jobs.iter().find(|j| j.label.is_some()).unwrap();
    assert_eq!(build.label.as_deref(), Some("Build server"));
    assert_eq!(build.totals.count, 2);
    assert_eq!(build.activity(), Work::One(Activity::Build));
    assert_eq!(find(5).activity(), Work::One(Activity::Test));
    assert_eq!(
        (find(6).runtime, find(6).activity()),
        (Some("Python job"), Work::Unknown)
    );
    assert_eq!(jobs.iter().find(|j| j.shared).unwrap().totals.count, 1);
    assert_eq!(jobs.iter().find(|j| j.background).unwrap().totals.count, 2);
    assert_eq!(jobs.iter().map(|j| j.totals.count).sum::<usize>(), 8);
    assert!(
        (jobs.iter().map(|j| j.totals.cpu).sum::<f32>() - run.forest.totals().cpu).abs() < 0.001
    );
}

#[test]
fn work_labels_are_advisory_and_worker_pools_remain_together() {
    let mut loader = task(3, 2, "python3", 80.);
    loader.command_hint = Some("load_data.py".into());
    let mut trainer = task(2, 1, "python3", 5.);
    trainer.command_hint = Some("train.py".into());
    let run = Run::join(vec![part(
        7,
        4,
        [task(1, 0, "agy", 0.), trainer.clone(), loader.clone()],
    )]);
    let jobs = run.assignments(|_| Some(0.04));
    let main = jobs.iter().find(|j| j.dispatch.is_some()).unwrap();
    assert_eq!(main.activity(), Work::One(Activity::Training));
    assert_eq!(main.totals.count, 2);
    trainer.command_hint = None;
    let run = Run::join(vec![part(7, 4, [task(1, 0, "agy", 0.), trainer, loader])]);
    let jobs = run.assignments(|_| Some(0.04));
    let main = jobs.iter().find(|j| j.dispatch.is_some()).unwrap();
    assert_eq!(main.activity(), Work::Unknown);
    assert_eq!(main.runtime, Some("Python job"));
    let mut git = task(2, 1, "git", 0.);
    git.command_hint = Some("status".into());
    let mut root = task(1, 0, "codex", 1.);
    root.launcher = Some(declaration("one-run", None).launcher);
    root.task_label = Some("Process images".into());
    for name in ["python3", "trainer"] {
        let run = Run::join(vec![part(
            0,
            24,
            [root.clone(), git.clone(), task(3, 1, name, 83.)],
        )]);
        let jobs = run.assignments(|_| Some(0.24));
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].activity(), Work::Unknown);
    }
    let mut training = task(3, 1, "python3", 5.);
    training.command_hint = Some("train.py".into());
    let run = Run::join(vec![part(
        0,
        24,
        [
            root,
            git,
            training,
            task(4, 3, "data-loader", 70.),
            task(5, 1, "rg", 3.),
        ],
    )]);
    assert_eq!(
        run.assignments(|_| Some(0.24))[0].activity(),
        Work::One(Activity::Training)
    );
    let forest = Forest::new(
        [task(1, 0, "codex", 1.), task(2, 1, "sh", 0.)]
            .into_iter()
            .chain((3..=32).map(|pid| task(pid, 2, "pt_data_worker", 2.))),
        false,
    );
    let run = Run::join(vec![Part {
        machine: 3,
        active: true,
        factor: Some(0.04),
        forest,
    }]);
    let jobs = run.assignments(|_| Some(0.04));
    assert_eq!(jobs.len(), 2);
    let main = jobs.iter().find(|j| j.dispatch.is_some()).unwrap();
    assert_eq!(main.totals.count, 31);
    let run = Run::join(vec![part(
        3,
        4,
        [
            task(1, 0, "codex", 1.),
            task(2, 1, "sh", 0.),
            task(32, 2, "pt_data_worker", 2.),
        ],
    )]);
    let next = run.assignments(|_| Some(0.04));
    assert_eq!(next.iter().find_map(|j| j.dispatch), main.dispatch);
}

#[test]
fn an_agent_keeps_its_cost_and_a_nested_declaration_preserves_the_parent_job() {
    let mut child = task(3, 2, "pytest", 10.);
    child.launcher = Some(declaration("session-2", None).launcher);
    child.task_label = Some("Validate".into());
    for (name, expected) in [("zsh", 2), ("python3", 1)] {
        let run = Run::join(vec![part(
            0,
            8,
            [
                task(1, 0, "claude", 10.),
                task(2, 1, name, 75.),
                child.clone(),
            ],
        )]);
        let jobs = run.assignments(|_| Some(0.08));
        assert_eq!(jobs.iter().find(|j| j.background).unwrap().totals.count, 1);
        assert_eq!(
            jobs.iter()
                .find(|j| j.label.is_some())
                .unwrap()
                .totals
                .count,
            expected
        );
        if name == "python3" {
            let parent = jobs.iter().find(|j| j.dispatch.is_some()).unwrap();
            assert_eq!(parent.totals.cpu, 6.);
            assert_eq!(parent.runtime, Some("Python job"));
        }
    }
}

#[test]
fn navigation_by_an_inferred_hop_cannot_reassign_remote_usage() {
    let mut ssh = task(1, 0, "ssh", 1.);
    ssh.launcher = Some(declaration("same", None).launcher);
    ssh.task_label = Some("Local task".into());
    let mut server = task(1, 0, "sshd-session", 0.);
    server.launcher = ssh.launcher.clone();
    let run = Run::join(vec![
        part(0, 4, [ssh]),
        part(1, 24, [server, task(2, 1, "python3", 90.)]),
    ]);
    assert_eq!(run.hop[1], Some(Hop::SameRun));
    let jobs = run.assignments(|i| Some([0.04, 0.24][i]));
    assert_eq!(jobs.len(), 2);
    let local = jobs.iter().find(|j| j.label.is_some()).unwrap();
    assert_eq!(local.totals.count, 1);
    assert_eq!(local.hosts.len(), 1);
    assert!((local.totals.cpu - 0.04).abs() < 0.001);
    let run = Run::join(vec![
        part(0, 4, [tagged(task(1, 0, "ssh", 1.), "one")]),
        part(
            1,
            8,
            [
                tagged(task(2, 0, "sshd-session", 0.), "one"),
                tagged(task(3, 2, "python3", 90.), "one"),
            ],
        ),
    ]);
    assert_eq!(run.hop[1], Some(Hop::Reported));
}

#[test]
fn standalone_helpers_have_no_agent_tasks_and_fleet_metadata_takes_precedence() {
    let f = Forest::new([task(1, 0, "agent", 5.), task(2, 1, "shell", 0.)], false);
    assert!(f.by_launcher(&HashMap::new()).is_empty());
    let run = Run::join(vec![part(
        0,
        4,
        [task(1, 0, "Claude", 0.), task(2, 1, "Claude Helper", 0.)],
    )]);
    let jobs = run.assignments(|_| Some(0.04));
    assert!(jobs.iter().all(|j| j.background));
    let mut node = tagged(task(1, 0, "python3", 5.), "correct");
    node.command_hint = Some("train.py".into());
    node.task_label = Some("Fine tune".into());
    let tree = Forest::new([node.clone()], false);
    let parts = tree.by_launcher(&HashMap::from([(node.key(), declaration("board", None))]));
    assert_eq!(parts[0].1.nodes[0].task, node);
}

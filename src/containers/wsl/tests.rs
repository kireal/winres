use super::*;
use std::cell::Cell;

#[test]
fn names_accept_redirected_unicode_and_utf8_without_guessing_from_errors() {
    let names = "\u{feff}Distro-24.04\r\nLab_2\nlab_2\r\nDocker-Desktop\ndocker-desktop-data\n";
    let wide: Vec<_> = names.encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(distributions(&wide).unwrap(), ["Distro-24.04", "Lab_2"]);
    assert_eq!(distributions(names.as_bytes()), distributions(&wide));
    assert!(distributions(&wide[..wide.len() - 1]).is_none());
    assert_eq!(distributions(b""), Some(vec![]));
    for invalid in [
        "--help",
        "No running distributions.",
        "Lab\nERROR: not installed",
    ] {
        assert!(distributions(invalid.as_bytes()).is_none());
    }
}

#[test]
fn never_dispatch_to_a_distribution_missing_from_the_fresh_list() {
    let lists = Cell::new(0);
    let engines = query_running(&mut Idle::default(), Instant::now, |args, _| {
        if args == ["--list", "--running", "--quiet"] {
            lists.set(lists.get() + 1);
            return Some(if lists.get() == 1 {
                b"First\nSecond\n".to_vec()
            } else {
                b"First\n".to_vec()
            });
        }
        assert_eq!(
            &args[..5],
            ["--distribution", "First", "--cd", "/", "--exec"]
        );
        assert_eq!(args.last(), Some(&DOCKER));
        Some(b"ok\n".to_vec())
    });
    assert_eq!(lists.get(), 2);
    assert_eq!(engines.len(), 1);
    assert_eq!(engines[0].name, "WSL · First · Docker");
    assert!(engines[0].rows.is_empty() && engines[0].status.is_none());
}

#[test]
fn payload_preserves_only_formatted_fields_and_cumulative_stats() {
    let now = Instant::now();
    let id = "ac".repeat(32);
    let text = format!(
        "ok\n{id}\tweb\tlab/app:v3\tUp 3 hours (healthy)\t1200\t7000\t1750\t8192\t3\tio rbytes=10 wbytes=20 wbytes=40 rbytes=30\n"
    );
    let engine = parse("Distro", &text, now);
    assert_eq!(engine.sampled_at, Some(now));
    assert_eq!(engine.rows.len(), 1);
    let c = &engine.rows[0];
    assert_eq!(c.id, id);
    assert_eq!(c.name, "web");
    assert_eq!(c.image, "lab/app:v3");
    assert_eq!(c.status, "Up 3 hours (healthy)");
    assert_eq!(
        (c.cpu_usec, c.memory, c.limit, c.pids),
        (Some(1200), Some(5250), Some(8192), Some(3))
    );
    assert_eq!((c.read, c.write), (Some(40), Some(60)));
    let incomplete = parse("Distro", &format!("{text}truncated"), now);
    assert!(incomplete.status.is_some() && incomplete.rows.is_empty());
    assert!(incomplete.sampled_at.is_none());
}

#[test]
fn missing_cgroup_is_distinct_from_idle_and_unlimited() {
    let prefix = format!("{}\tapp\tdemo:1\tUp 2 minutes", "b".repeat(64));
    let unavailable = row(&format!("{prefix}\t\t\t\t\t\t")).unwrap();
    assert!(
        unavailable.cpu_usec.is_none()
            && unavailable.memory.is_none()
            && unavailable.read.is_none()
    );
    let idle = row(&format!("{prefix}\t0\t0\t0\tmax\t1\tio")).unwrap();
    assert_eq!(
        (idle.cpu_usec, idle.limit, idle.read, idle.write),
        (Some(0), None, Some(0), Some(0))
    );
    assert!(row(&prefix).is_none());
    assert!(io_bytes("io rbytes=44").is_none());
    assert!(io_bytes("io rbytes=18446744073709551615 wbytes=0 rbytes=1 wbytes=1").is_none());
    assert_eq!(memory_used("300", "299"), Some(1));
    for bad in ["", "300", "301", "-10"] {
        assert_eq!(memory_used("300", bad), Some(300));
    }
    assert_eq!(memory_used("", "20"), None);
}

#[test]
fn idle_suppresses_exec_only_while_still_running_and_for_one_minute() {
    let mut idle = Idle::default();
    let start = Instant::now();
    let lists = Cell::new(0);
    let commands = Cell::new(0);
    let poll = |idle: &mut Idle, age, active| {
        query_running(
            idle,
            || start + Duration::from_secs(age),
            |args, _| {
                if args == LIST {
                    lists.set(lists.get() + 1);
                    return Some(if active {
                        b"Lab\n".to_vec()
                    } else {
                        Vec::new()
                    });
                }
                commands.set(commands.get() + 1);
                Some(b"inactive\n".to_vec())
            },
        )
    };
    assert!(poll(&mut idle, 0, true).is_empty());
    assert!(poll(&mut idle, 59, true).is_empty());
    assert_eq!((lists.get(), commands.get()), (2, 1));
    assert!(poll(&mut idle, 60, true).is_empty());
    assert_eq!(commands.get(), 2);
    assert!(poll(&mut idle, 61, false).is_empty());
    assert!(idle.until.is_empty());
    assert!(poll(&mut idle, 62, true).is_empty());
    assert_eq!(commands.get(), 3);
}

#[test]
fn list_failures_are_visible_and_engine_failures_do_not_enter_cooldown() {
    let mut idle = Idle::default();
    let now = Instant::now();
    idle.until.insert("Old".into(), now + IDLE_INTERVAL);
    let failed = query_running(&mut idle, || now, |_, _| None);
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].name, "WSL");
    assert!(failed[0].status.is_some() && idle.until.is_empty());
    let dispatched = Cell::new(false);
    let relist_failed = query_running(
        &mut idle,
        || now,
        |args, _| {
            if args == LIST {
                return (!dispatched.get()).then(|| b"One\nTwo\n".to_vec());
            }
            assert!(!dispatched.replace(true));
            Some(b"ok\n".to_vec())
        },
    );
    assert!(dispatched.get());
    assert_eq!(relist_failed.len(), 1);
    assert_eq!(relist_failed[0].name, "WSL");
    assert!(relist_failed[0].status.is_some());
    for reply in [None, Some("failed\n"), Some("nocli\n"), Some("ok\n")] {
        let engines = query_running(
            &mut idle,
            || now,
            |args, _| {
                if args == LIST {
                    Some(b"Lab\n".to_vec())
                } else {
                    reply.map(|v| v.as_bytes().to_vec())
                }
            },
        );
        assert_eq!(engines.len(), 1);
        assert_eq!(engines[0].sampled_at.is_some(), reply == Some("ok\n"));
        if reply == Some("failed\n") {
            assert_eq!(engines[0].status.as_deref(), Some("Docker query failed"));
        }
        assert!(idle.until.is_empty());
    }
}

#[test]
fn multi_distro_budget_marks_partial_poll_and_gives_deferred_targets_priority() {
    let start = Instant::now();
    let time = Cell::new(start);
    let mut idle = Idle::default();
    let poll = |idle: &mut Idle| {
        query_running(
            idle,
            || time.get(),
            |args, timeout| {
                if args == LIST {
                    return Some(b"One\nTwo\nThree\nFour\n".to_vec());
                }
                time.set(time.get() + timeout);
                Some(b"ok\n".to_vec())
            },
        )
    };
    let first = poll(&mut idle);
    assert_eq!(time.get(), start + POLL_BUDGET);
    assert_eq!(first.len(), 4);
    assert_eq!(first[0].sampled_at, Some(start + QUERY_TIMEOUT));
    assert_eq!(first[1].sampled_at, Some(start + QUERY_TIMEOUT * 2));
    assert_eq!(first[3].name, "WSL");
    assert!(first[3].status.is_some());
    let second = poll(&mut idle);
    assert_eq!(second[0].name, "WSL · Four · Docker");
}

use super::*;

fn args(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_owned).collect()
}
const DETAILS: &str = "--agent worker --session s1 --task compile --why smoke";
const ID: &str = "0123456789abcdeffedcba9876543210";

#[test]
fn reserve_requires_intent_and_start_without_claim_only_records() {
    let a = args(&format!(
        "reserve {DETAILS} --duration 20h --profile rust-build --cores 2 --ram-gib 10 --private --json"
    ));
    let request = Request::parse(&a, 0).unwrap();
    assert_eq!(request.duration, Some(1200));
    assert_eq!(request.opt.need, [2., 10., 20.]);
    assert_eq!(request.opt.coverage, 80.);
    assert!(request.opt.private && request.opt.json);
    assert_eq!(request.job.unwrap().session, "s1");
    let a = args(&format!(
        "start --host #4 --process cargo --pid 12 {DETAILS}"
    ));
    let request = Request::parse(&a, 0).unwrap();
    assert_eq!(request.pid, Some(12));
    assert_eq!(request.opt.host.as_deref(), Some("#4"));
    assert_eq!(request.opt.need, [0.; 3]);
    assert!(request.id.is_none());
    let a = args(&format!("start {ID} --process cargo"));
    let request = Request::parse(&a, 0).unwrap();
    assert!(request.job.is_none());
    assert_eq!(request.id, Some(ID));
}

#[test]
fn invalid_operations_are_rejected_before_storage_access() {
    for s in [
        "reserve --cores 1 --session s --task hi --agent z",
        &format!("reserve {DETAILS} --agent surprise --cores 1"),
        &format!("reserve {DETAILS}"),
        "resolve --duration 0h --cores 2",
        "resolve --duration 8d --cores 2",
        "resolve --duration 1h --cores NaN",
        "resolve --ram-gib 1",
        "resolve --duration 1h",
        "board --agent z",
        "board --host #1",
        "finish",
        "renew bad-id",
        &format!("finish {ID} --pid 123"),
        &format!("start {ID}"),
        &format!("start {ID} --host #2 --process cargo"),
        &format!("start {ID} --process cargo --pid 0"),
        &format!("start {ID} --process cargo --command-hint test"),
        &format!("start {ID} --process cargo --pid 77 --command-hint train.py"),
        &format!("start {ID} --process cargo --pid 77 --command-hint test --command-hint test"),
        &format!("renew {ID} --command-hint test"),
        &format!("start {ID} --process cargo {DETAILS}"),
        &format!("start --host #1 --host #2 --process cargo {DETAILS}"),
        "start --host #1 --process cargo",
        &format!("start --host #1 --process cargo --cores 2 {DETAILS}"),
    ] {
        assert_eq!(command(&args(s), None, 0).unwrap().unwrap_err().0, 1, "{s}");
    }
}

#[test]
fn numeric_host_is_unambiguous_even_if_labels_collide() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE hosts(id INTEGER, token BLOB);")
        .unwrap();
    let mut targets = Targets(HashMap::new());
    for (i, name) in ["Desk", "desk", "#1", "Lab"].into_iter().enumerate() {
        let key = [(i + 1) as u8; 32];
        db.execute(
            "INSERT INTO hosts VALUES(?,?)",
            rusqlite::params![i as i64 + 1, key],
        )
        .unwrap();
        targets.0.insert(
            key,
            Destination {
                name: name.into(),
                nested: false,
                target: String::new(),
                source: "ssh",
            },
        );
    }
    assert_eq!(identify(&db, "desk", &targets).unwrap_err().0, 1);
    assert_eq!(identify(&db, "#1", &targets).unwrap(), Some(1));
    assert_eq!(identify(&db, "#01", &targets).unwrap(), Some(1));
    assert_eq!(identify(&db, "lab", &targets).unwrap(), Some(4));
    assert_eq!(identify(&db, "missing", &targets).unwrap(), None);
}

#[test]
fn an_absent_history_directory_is_an_empty_board_without_creating_it() {
    let p = std::env::temp_dir().join(format!("winres-no-board-{}", std::process::id()));
    let file = p.join("swarm.sqlite3");
    let (code, text) = command(&args("board --json"), Some(&file), 0)
        .unwrap()
        .unwrap();
    assert_eq!(code, 0);
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["jobs"],
        json!([])
    );
    assert!(!p.exists());
}

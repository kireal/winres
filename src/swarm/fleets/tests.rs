use super::*;
use std::fs;

const NOW: u64 = 1_800_000_000_000;

fn report(workers: Value) -> Value {
    json!({"schema_version":1,"observed_ms":NOW,"label":"Night shift","workers":workers})
}

fn submit(body: &Value) -> Result<Snapshot, Failure> {
    decode(body.to_string().as_bytes(), || NOW)
}

#[test]
fn a_utf8_file_from_a_windows_editor_is_valid_input() {
    let mut data = b"\xef\xbb\xbf".to_vec();
    data.extend(serde_json::to_vec(&report(json!([]))).unwrap());
    data.extend_from_slice(b"\r\n");
    assert!(decode(&data[..], || NOW).is_ok());
}

#[test]
fn totals_include_only_fresh_running_measurements_and_keep_coverage() {
    let mut f = submit(&report(json!([
        {"id":"w-1","state":"running","cpus":2,"cpu_pct":100,"used_ram_bytes":2,"total_ram_bytes":8},
        {"id":"w-2","state":"running","cpus":6,"cpu_pct":0,"used_ram_bytes":0,"total_ram_bytes":16},
        {"id":"w-3","state":"running","cpu_pct":98},
        {"id":"w-4","state":"running","cpus":20,"total_ram_bytes":128},
        {"id":"w-5","state":"done","cpus":32,"cpu_pct":100},
        {"id":"w-6","state":"running","observed_ms":NOW-300000,"cpus":40,"cpu_pct":50},
        {"id":"w-7","state":"interrupted","cpus":40,"cpu_pct":80}
    ]))).unwrap();
    let s = f.summary(NOW);
    assert_eq!(s.states[&State::Running], 5);
    assert_eq!(s.stale, 1);
    assert_eq!(s.totals.reading.cpu, Some(25.));
    assert_eq!(s.totals.reading.capacity, Some(8.));
    assert_eq!(s.totals.reading.memory, Some([2, 24]));
    assert_eq!(s.totals.coverage.active.count_ones(), 4);
    assert_eq!(s.totals.coverage.cpu.count_ones(), 2);
    assert_eq!(s.totals.coverage.memory.count_ones(), 2);
    assert_eq!(f.summary(NOW + 300000).totals.reading, Reading::default());
    assert_eq!(f.summary(NOW + 300000).stale, 7);
    f.workers.clear();
    assert_eq!(f.summary(NOW).totals.reading, Reading::default());
}

#[test]
fn full_coverage_includes_slots_above_the_ssh_limit() {
    for n in [20, 32, 33] {
        let body = report(
            (0..n)
                .map(|i| json!({"id":i.to_string(),"state":"running","cpu_pct":i,"cpus":1}))
                .collect(),
        );
        let f = submit(&body);
        if n > 32 {
            assert!(f.is_err());
        } else {
            let totals = f.unwrap().summary(NOW).totals;
            assert_eq!(totals.coverage.cpu.count_ones(), n);
            assert_eq!(totals.reading.cpu, Some((n - 1) as f32 / 2.));
        }
    }
}

#[test]
fn malformed_or_unbounded_reports_are_rejected_as_one_unit() {
    let w = json!({"id":"worker-a","state":"running"});
    let valid = report(json!([w]));
    for (key, value) in [
        ("id", json!("")),
        ("id", json!("bad/name")),
        ("label", json!("a\u{202e}b")),
        ("state", json!("typo")),
        ("progress_pct", json!(101)),
        ("cpu_pct", json!(-1)),
        ("cpus", json!(0)),
        ("used_ram_bytes", json!(100)),
        ("total_ram_bytes", json!(0)),
        ("observed_ms", json!(NOW + 1)),
        ("address", json!("host")),
    ] {
        let mut body = valid.clone();
        body["workers"][0][key] = value;
        assert!(submit(&body).is_err(), "{key}");
    }
    for (key, value) in [
        ("observed_ms", json!(NOW / 1000)),
        ("observed_ms", json!(NOW + 30001)),
        ("schema_version", json!(2)),
        ("token", json!("secret")),
        ("ttl_seconds", json!(0)),
        ("label", json!("a\nb")),
        ("workers", json!([w, w])),
    ] {
        let mut body = valid.clone();
        body[key] = value;
        assert!(submit(&body).is_err(), "{key}");
    }
    assert!(decode(vec![b' '; INPUT_LIMIT + 1].as_slice(), || NOW).is_err());
    for text in [
        "sync",
        "sync personal",
        "sync ../x",
        "sync x y",
        "sync --bad",
        "list x",
        "show x --dry-run",
        "forget --all",
        "forget x --force",
    ] {
        let args: Vec<_> = text.split_whitespace().map(str::to_owned).collect();
        assert!(Request::parse(&args).is_err(), "{text}");
    }
}

#[test]
fn a_rejected_process_names_the_field_to_correct_without_repeating_it() {
    let row = json!({"pid":7,"ppid":0,"start_ticks":1,"name":"python3",
        "launcher":{"agent":"Claude","session":"build-47"},"task":"Compile"});
    let send = |rows: Value| {
        submit(&report(
            json!([{"id":"w-1","state":"running","processes":rows}]),
        ))
    };
    assert!(send(json!([row])).is_ok());
    for (key, value, expected) in [
        ("cpu_pct", json!(180), "cpu_pct"),
        ("memory_bytes", json!(1_u64 << 60), "memory_bytes"),
        (
            "launcher",
            json!({"agent":"Claude","session":"feature/build-47"}),
            "session",
        ),
        ("launcher", Value::Null, "launcher"),
        ("task", json!("secret\nlabel"), "task label"),
        ("ssh_link", json!("gpu 1"), "ssh_link"),
        ("command_hint", json!("--secret"), "command_hint"),
        ("name", json!("/bin/secret"), "executable name"),
        ("pid", json!(0), "pid"),
    ] {
        let mut bad = row.clone();
        bad[key] = value;
        let (code, text) = send(json!([bad])).unwrap_err();
        assert_eq!(code, 1);
        assert!(text.contains(expected), "{key}: {text}");
        assert!(!text.contains("secret") && !text.contains("256"), "{text}");
    }
    assert!(send(json!([row, row])).unwrap_err().1.contains("once"));
    let many: Vec<_> = (1..=257)
        .map(|pid| json!({"pid":pid,"ppid":0,"start_ticks":1,"name":"sh"}))
        .collect();
    assert!(send(json!(many)).unwrap_err().1.contains("256"));
}

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        Self(
            std::env::temp_dir()
                .join(format!(
                    "mr-fleets-{}-{:?}-{}",
                    std::process::id(),
                    std::thread::current().id(),
                    now_ms()
                ))
                .join("reports.json"),
        )
    }
    fn run(&self, cmd: &str, value: &Value) -> Result<Value, Failure> {
        let args: Vec<_> = cmd.split_whitespace().map(str::to_owned).collect();
        Request::parse(&args)?.run(&self.0, value.to_string().as_bytes(), || NOW)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

#[test]
fn previews_replays_and_forgetting_are_scoped_to_one_fleet() {
    let f = Fixture::new();
    let before = report(json!([{"id":"one","label":"Shard","state":"pending"}]));
    let mut next = report(json!([{"id":"two","label":"Shard","state":"running"}]));
    let no = &Value::Null;
    let preview = f.run("sync spot --dry-run", &before).unwrap();
    assert_eq!(preview["would_change"], true);
    assert_eq!(preview["changed"], false);
    assert_eq!(f.run("list", no).unwrap()["fleets"], json!([]));
    assert_eq!(f.run("forget spot", no).unwrap()["changed"], false);
    assert!(!f.0.parent().unwrap().exists());
    let saved = f.run("sync spot", &before).unwrap();
    assert_eq!(saved["fleet"], preview["fleet"]);
    crate::platform::check_dir(f.0.parent().unwrap()).unwrap();
    crate::platform::open_file(&f.0, false).unwrap();
    let original = fs::read(&f.0).unwrap();
    assert_eq!(f.run("sync spot", &before).unwrap()["changed"], false);
    assert_eq!(f.run("sync spot", &next).unwrap_err(), CONFLICT);
    assert_eq!(fs::read(&f.0).unwrap(), original);
    f.run("sync other", &before).unwrap();
    next["observed_ms"] = json!(NOW + 1);
    let r = f.run("sync spot", &next).unwrap();
    assert_eq!(r["added"], 1);
    assert_eq!(r["removed"], 1);
    assert_eq!(f.run("sync spot", &before).unwrap_err(), CONFLICT);
    for cmd in [
        "show spot --private",
        "list --private",
        "sync spot --private",
    ] {
        let r = f.run(cmd, &next).unwrap();
        for text in [human(&r), r.to_string()] {
            for value in ["Night shift", "Shard", "two", "spot", "other"] {
                assert!(!text.contains(value), "{text}");
            }
        }
    }
    assert_eq!(
        f.run("forget spot --dry-run", no).unwrap()["would_change"],
        true
    );
    assert_eq!(
        f.run("show spot", no).unwrap()["fleet"]["workers"][0]["id"],
        "two"
    );
    assert_eq!(f.run("forget spot", no).unwrap()["changed"], true);
    assert_eq!(f.run("forget spot", no).unwrap()["changed"], false);
    assert_eq!(f.run("show spot", no).unwrap_err().0, 2);
    assert_eq!(
        f.run("show other", no).unwrap()["fleet"]["workers"][0]["id"],
        "one"
    );
}

#[test]
fn damaged_or_linked_reports_are_never_overwritten() {
    let f = Fixture::new();
    let data = report(json!([]));
    f.run("sync spot", &data).unwrap();
    fs::write(&f.0, b"invalid").unwrap();
    assert_eq!(f.run("sync spot", &data).unwrap_err().0, 3);
    assert_eq!(fs::read(&f.0).unwrap(), b"invalid");
    let link = f.0.with_extension("original");
    fs::rename(&f.0, &link).unwrap();
    fs::hard_link(&link, &f.0).unwrap();
    assert_eq!(f.run("sync spot", &data).unwrap_err().0, 3);
    assert!(f.0.is_file());
    assert_eq!(fs::read(&link).unwrap(), b"invalid");
}

#[test]
fn linked_staging_files_are_never_reclaimed() {
    let f = Fixture::new();
    let data = report(json!([]));
    f.run("sync spot", &data).unwrap();
    let original = fs::read(&f.0).unwrap();
    let tmp = f.0.with_extension("json.tmp");
    let other = f.0.with_extension("original");
    fs::write(&other, b"untouched").unwrap();
    fs::hard_link(&other, &tmp).unwrap();
    assert_eq!(f.run("forget spot", &Value::Null).unwrap_err().0, 3);
    assert_eq!(fs::read(&f.0).unwrap(), original);
    assert_eq!(fs::read(&tmp).unwrap(), b"untouched");
    assert_eq!(fs::read(&other).unwrap(), b"untouched");
}

#[test]
fn worker_trees_are_optional_private_and_scoped_to_one_machine() {
    let f = Fixture::new();
    let a = json!({"pid":7769,"ppid":0,"name":"private-launcher","start_ticks":100,"launcher":{"agent":"private-agent","session":"private-run"}});
    let b = json!({"pid":8887,"ppid":7769,"name":"python3","command_hint":"load_data.py","start_ticks":101,"cpu_pct":12.0,"memory_bytes":100});
    let mut data = report(json!([
        {"id":"a","state":"running","processes":[b,a]},
        {"id":"b","state":"running","processes":[a]},
        {"id":"c","state":"pending"}
    ]));
    assert_eq!(f.run("sync demo", &data).unwrap()["changed"], true);
    data["workers"][0]["processes"] = json!([a, b]);
    assert_eq!(f.run("sync demo", &data).unwrap()["changed"], false);
    let view = f.run("show demo", &Value::Null).unwrap();
    assert_eq!(view["fleet"]["workers"][0]["processes"][1], b);
    assert!(view["fleet"]["workers"][2].get("processes").is_none());
    let private = f.run("show demo --private", &Value::Null).unwrap();
    assert_eq!(private["fleet"]["workers"][0]["process_count"], 2);
    for secret in [
        "7769",
        "8887",
        "python3",
        "load_data.py",
        "private-agent",
        "private-run",
        "private-launcher",
        "start_ticks",
        "ppid",
        "processes",
    ] {
        assert!(!private.to_string().contains(secret));
    }
    for (field, value) in [
        ("pid", json!(7769)),
        ("pid", json!(0)),
        ("ppid", json!(8887)),
        ("name", json!("/tmp/X")),
        ("start_ticks", json!(0)),
        ("cpu_pct", json!(101)),
        ("argv", json!("ignored")),
        ("command_hint", json!("load_data.py --input photo")),
        ("command_hint", json!("test")),
        ("launcher", json!({"agent":"Test","session":"run","arg":1})),
        ("launcher", json!({"agent":"Test","session":"/tmp/file"})),
    ] {
        let mut bad = data.clone();
        bad["workers"][0]["processes"][1][field] = value;
        assert!(submit(&bad).is_err(), "{field}");
    }
    data["workers"][0]["processes"] = (1..=257)
        .map(|pid| json!({"pid":pid,"ppid":0,"name":"worker","start_ticks":10}))
        .collect();
    assert!(submit(&data).is_err());
}

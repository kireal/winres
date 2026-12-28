use super::*;
use std::fs;

fn parse(args: &str) -> Result<Request, &'static str> {
    cli::parse(
        &args
            .split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>(),
    )
}

#[test]
fn controls_are_explicit_and_reject_invalid_settings() {
    let req = parse("enable --https-host Host.Example.org --port 9100 --json").unwrap();
    assert_eq!(req.action, Action::Enable);
    assert_eq!(req.port, Some(9100));
    assert_eq!(req.https_host.as_deref(), Some("host.example.org"));
    assert_eq!(parse("--json").unwrap().action, Action::Status);
    assert_eq!(
        parse("configure --local-only")
            .unwrap()
            .https_host
            .as_deref(),
        Some("")
    );
    for s in [
        "configure",
        "enable --port 0",
        "enable --port 1023",
        "enable --port 65536",
        "configure --https-host https://host.test",
        "enable --port 8123 --port 8124",
        "enable --https-host *.example.org",
        "enable --local-only --https-host host.test",
        "enable --bind 0.0.0.0",
        "disable --port 8181",
        "status --local-only",
        "copy-link extra",
        "link",
    ] {
        assert!(parse(s).is_err(), "{s}");
    }
}

struct Temp(PathBuf);
impl Temp {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!("mr-ipc-{tag}-{}", std::process::id()));
        crate::platform::ensure_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn one_pipe_owner_per_profile_restarts_and_preserves_files() {
    let dir = Temp::new("a");
    let ctx = Context::default();
    let path = dir.0.join("viewer");
    fs::write(&path, b"preserve").unwrap();
    let first = Control::bind(&ctx, &dir.0).unwrap();
    assert!(Control::bind(&ctx, &dir.0).is_err());
    drop(first);
    drop(Control::bind(&ctx, &dir.0).unwrap());
    assert_eq!(fs::read(path).unwrap(), b"preserve");
}

#[test]
fn local_round_trip_checks_action_again_on_the_app_side() {
    let dir = Temp::new("b");
    let server = Control::bind(&Context::default(), &dir.0).unwrap();
    let path = dir.0.clone();
    let peer = thread::spawn(move || {
        let req = parse("status").unwrap();
        let Reply::Viewer(status) = exchange(&path, &Command::Viewer(req)).unwrap().unwrap() else {
            panic!()
        };
        assert!(status.enabled);
        assert_eq!(status.port, 8787);
        let mut invalid = parse("enable").unwrap();
        invalid.https_host = Some("invalid address".into());
        assert!(exchange(&path, &Command::Viewer(invalid)).unwrap().is_err());
    });
    let mut seen = vec![];
    let end = Instant::now() + BUDGET;
    while !peer.is_finished() && Instant::now() < end {
        if let Some(pending) = server.take() {
            pending.handle(|req| {
                let Command::Viewer(req) = req else { panic!() };
                seen.push(req.action);
                Ok(Reply::Viewer(Status {
                    enabled: true,
                    watching: false,
                    private_view: false,
                    port: 8787,
                    https_host: None,
                    changed: false,
                }))
            });
        }
        thread::sleep(Duration::from_millis(2));
    }
    peer.join().unwrap();
    assert_eq!(seen, [Action::Status]);
}

#[test]
fn rejects_truncated_or_oversized_messages() {
    for bytes in [&[0, 2, 123][..], &[0, 0], &[8, 1]] {
        let dir = Temp::new("malformed");
        let name = pipe_name(&dir.0).unwrap();
        let mut rx = endpoint(&name).unwrap();
        let mut tx = client(&name).unwrap();
        tx.write_all(bytes).unwrap();
        drop(tx);
        assert!(receive::<Request>(&mut rx, Duration::from_millis(200)).is_err());
    }
}

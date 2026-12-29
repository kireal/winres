//! One system OpenSSH child per explicitly selected host. The destination
//! is a single validated argument after --. No local shell and no user input
//! in the command sent to the remote host.
use super::{
    Failure, Query, Ranking, Reading, TreeReply,
    config::{Host, Source},
    protocol::{Decoder, split_frame},
};
use std::{
    io::{self, Read, Write},
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

// Each argument is fixed at compile time. The dispatcher starts only the
// sampler for the detected OS. User input is never part of this command.
const REMOTE: &str = concat!(
    "/bin/sh -c '",
    include_str!("dispatch.sh"),
    "' macres '",
    include_str!("../../assets/swarm.sha256"),
    "' '",
    include_str!("../../assets/swarm.b64"),
    "' '",
    include_str!(concat!(env!("OUT_DIR"), "/collect-linux.awk")),
    "'"
);
// A WSL SSH session normally reports its guest Linux counters. Only
// opt-in Windows sources run the Windows PowerShell sampler.
const WINDOWS: &str = concat!(
    "/bin/sh -c '",
    include_str!("dispatch-wsl.sh"),
    "' macres '",
    include_str!("collect-windows.ps1"),
    "'"
);
const READY_TIMEOUT: Duration = Duration::from_secs(45);
const SAMPLE_TIMEOUT: Duration = Duration::from_secs(11);
const MAX_LINE: usize = 1024;
const MAX_TREE_LINE: usize = MAX_LINE + super::protocol::TREE_LIMIT * 144;
const MAX_BANNER: usize = 8192;
const MAX_ERROR: usize = 4096;

// The SSH server hands the command to the account's login shell. A
// multiline single-quoted script is not portable there (notably in tcsh),
// and fish can transform paired backslashes before /bin/sh sees them.
// Quote just those bytes with POSIX printf %b. Only the fixed collectors
// ever reach this function. Keep stdin untouched for the request bytes.
fn login_line(script: &'static str) -> String {
    let mut line = String::with_capacity(script.len() + 2000);
    line.push_str(r#"/bin/sh -c 'exec /bin/sh -c "$(printf %b "$1")"' macres '"#);
    for ch in script.chars() {
        match ch {
            '\n' => line.push_str(r"\0012"),
            '\'' => line.push_str(r"\0047"),
            '!' => line.push_str(r"\0041"),
            '\\' => line.push_str(r"\0134"),
            _ => line.push(ch),
        }
    }
    line.push('\'');
    line
}

fn command(host: &Host) -> Option<Command> {
    command_for(
        host,
        match host.source {
            Source::Auto => REMOTE,
            Source::WindowsWsl => WINDOWS,
        },
    )
}

pub(super) fn command_for(host: &Host, remote: &'static str) -> Option<Command> {
    // No PATH lookup or command interpreter. A missing Windows OpenSSH
    // client affects this host only. The worker reports a local error.
    let mut cmd = Command::new(crate::platform::system_dir()?.join(r"OpenSSH\ssh.exe"));
    cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    cmd.args(["-T", "-a", "-x", "-S", "none"]);
    for option in [
        "BatchMode=yes",
        "StrictHostKeyChecking=yes",
        "UpdateHostKeys=no",
        "ConnectTimeout=5",
        "ConnectionAttempts=1",
        "ServerAliveInterval=5",
        "ServerAliveCountMax=2",
        "ClearAllForwardings=yes",
        "PermitLocalCommand=no",
        "ControlMaster=no",
        "ControlPersist=no",
        "RemoteCommand=none",
        "LogLevel=ERROR",
    ] {
        cmd.args(["-o", option]);
    }
    cmd.args(["--", host.address()]).arg(login_line(remote));
    cmd.env("LC_ALL", "C");
    Some(cmd)
}

fn read_pipe(pipe: &mut (impl Read + AsRawHandle), buf: &mut [u8]) -> io::Result<usize> {
    match crate::platform::available(pipe) {
        Ok(0) => Ok(0),
        Ok(n) => {
            let len = n.min(buf.len());
            pipe.read(&mut buf[..len])
        }
        // poll() checks the exit status after draining any diagnostic data.
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(0),
        Err(e) => Err(e),
    }
}

fn classify(stderr: &[u8], code: Option<i32>) -> Failure {
    // SSH errors may contain usernames, addresses and identity paths.
    // Return only a fixed local message.
    let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    if code == Some(72) {
        Failure::Sampler
    } else if text.contains("identification has changed") || text.contains("offending ") {
        Failure::ChangedKey
    } else if text.contains("host key verification failed") || text.contains("host key is known") {
        Failure::CheckKey
    } else if text.contains("agent refused") || text.contains("signing failed") {
        Failure::Agent
    } else if text.contains("permission denied")
        || text.contains("authentication failed")
        || text.contains("too many authentication")
    {
        Failure::Login
    } else if text.contains("could not resolve hostname")
        || text.contains("name or service not known")
    {
        Failure::Resolve
    } else if text.contains("connection refused") {
        Failure::Refused
    } else if text.contains("bad configuration") || text.contains("bad owner or permissions") {
        Failure::Config
    } else if matches!(code, Some(71 | 126 | 127))
        || text.contains("command not found")
        || text.contains("no such file or directory")
    {
        Failure::Unsupported
    } else {
        Failure::Offline
    }
}

pub(super) struct Session {
    child: Child,
    source: Source,
    line: Vec<u8>,
    banner: usize,
    errors: Vec<u8>,
    decoder: Decoder,
    received: Option<Instant>,
    query: Query,
    anchor: Option<Instant>,
    outstanding: Option<(Instant, Query)>,
    ranking: Option<Ranking>,
    tree: Option<TreeReply>,
    archive: Option<std::sync::Arc<[super::TopProcess]>>,
    last_digest: Option<Instant>,
    last_table: Option<Instant>,
    model: Option<std::sync::Arc<str>>,
    interrupted: u8,
    started: Instant,
}

impl Session {
    pub fn connect(host: &Host) -> Result<Self, Failure> {
        let mut session =
            Self::start(command(host).ok_or(Failure::Client)?).map_err(|_| Failure::Client)?;
        session.source = host.source;
        Ok(session)
    }

    fn start(mut cmd: Command) -> io::Result<Self> {
        let child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let session = Self {
            child,
            source: Source::Auto,
            line: vec![],
            banner: 0,
            errors: vec![],
            decoder: Decoder::default(),
            received: None,
            query: Query::default(),
            anchor: None,
            outstanding: None,
            ranking: None,
            tree: None,
            archive: None,
            last_digest: None,
            last_table: None,
            model: None,
            interrupted: 0,
            started: Instant::now(),
        };
        Ok(session)
    }

    fn read_errors(&mut self) -> Result<(), Failure> {
        let mut bytes = [0; MAX_ERROR];
        let n = read_pipe(self.child.stderr.as_mut().unwrap(), &mut bytes)
            .map_err(|_| Failure::Client)?;
        if self.received.is_some() {
            // Drain stderr during sampling, without retaining shell messages.
            return Ok(());
        }
        self.errors.extend_from_slice(&bytes[..n]);
        if self.errors.len() > MAX_ERROR {
            self.errors.drain(..self.errors.len() - MAX_ERROR);
        }
        Ok(())
    }

    pub fn last_frame(&self) -> Option<Instant> {
        self.received
    }

    pub fn configure(&mut self, query: Query) {
        self.query = query;
    }

    pub fn take_ranking(&mut self) -> Option<Ranking> {
        self.ranking.take()
    }
    pub fn take_tree(&mut self) -> Option<TreeReply> {
        self.tree.take()
    }
    pub fn take_digest(&mut self) -> Option<std::sync::Arc<[super::TopProcess]>> {
        self.archive.take()
    }
    pub fn take_model(&mut self) -> Option<std::sync::Arc<str>> {
        self.model.take()
    }

    // Wake when the next request is due. A prompt reply can be collected
    // quickly without polling every idle connection at the same rate.
    pub fn wake_in(&self, now: Instant) -> Duration {
        match (self.anchor, self.outstanding) {
            (None, _) if now.saturating_duration_since(self.started) >= Duration::from_secs(2) => {
                Duration::from_millis(250)
            }
            (None, _) => Duration::from_millis(80),
            (_, Some((sent, _)))
                if now.saturating_duration_since(sent) >= Duration::from_millis(200) =>
            {
                Duration::from_millis(100)
            }
            (_, Some((_, query))) if query.tree.is_some() && !self.line.is_empty() => {
                Duration::from_millis(10)
            }
            (_, Some(_)) => Duration::from_millis(20),
            (Some(at), None) => (at + self.query.period).saturating_duration_since(now),
        }
    }

    fn request_if_due(&mut self, now: Instant) -> Result<(), Failure> {
        if self.outstanding.is_none() && self.anchor.is_some_and(|at| now >= at + self.query.period)
        {
            let mut request = self.query;
            // At fast chart rates, keep the last visible ranking between
            // process scans. Use the same scan for the archive if it is due.
            let visible = request.detail.is_some() || request.tree.is_some();
            let scan_due = self
                .last_table
                .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_millis(1900));
            if !scan_due {
                request.detail = None;
                request.tree = None;
            }
            request.archive &= (!visible || scan_due)
                && self.last_digest.is_none_or(|prior| {
                    now.saturating_duration_since(prior) >= crate::archive::DIGEST
                });
            if request.archive {
                self.last_digest = Some(now);
            }
            let byte = if request.tree.is_some() {
                self.last_table = Some(now);
                b'p'
            } else if request.detail.is_some() || request.archive {
                self.last_table = Some(now);
                // 'h' keeps numeric CPU baselines across light requests.
                if !visible || self.query.period < Duration::from_secs(2) || self.query.archive {
                    b'h'
                } else {
                    b't'
                }
            } else {
                b's'
            };
            self.child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(&[byte])
                .map_err(|_| Failure::Offline)?;
            // Measure from the write, so network latency does not add an
            // extra round trip to each period. Never queue another request.
            if let Some(previous) = self.anchor {
                // A shorter period can be selected halfway through a slow
                // interval. Accept the actual elapsed span for that one tick.
                request.period = request
                    .period
                    .max(now.saturating_duration_since(previous))
                    .min(Duration::from_secs(5));
            }
            self.outstanding = Some((now, request));
            self.anchor = Some(now);
        }
        Ok(())
    }

    fn handle_line(&mut self, now: Instant) -> Result<Option<Reading>, Failure> {
        let data = std::mem::take(&mut self.line);
        if self.received.is_none()
            && !matches!(data.get(..4), Some(b"MR1 " | b"LR1 " | b"LC1 " | b"WR1 "))
        {
            self.banner += data.len() + 1;
            if self.banner > MAX_BANNER {
                return Err(Failure::Format);
            }
            return Ok(None);
        }
        let request = self.outstanding.take();
        if data.starts_with(b"WR1 ") != (self.source == Source::WindowsWsl) {
            return Err(Failure::Format);
        }
        if self.received.is_some() != request.is_some() {
            return Err(Failure::Format);
        }
        let query = request.map(|(_, q)| q).unwrap_or_default();
        let text = std::str::from_utf8(&data)
            .or_else(|_| {
                let core = data.split(|&b| b == b'|').next().unwrap_or_default();
                std::str::from_utf8(core)
            })
            .map_err(|_| Failure::Format)?;
        let text = if self.received.is_none()
            && let Some((frame, brand)) = text.trim_end_matches('\r').split_once('~')
        {
            self.model = super::protocol::model(brand).map_err(|_| Failure::Format)?;
            frame
        } else {
            text
        };
        let text = text.trim_end_matches('\r');
        let (text, extension) = if query.tree.is_some() {
            text.split_once("|P1")
                .map_or((text, None), |(frame, tree)| (frame, Some(tree)))
        } else {
            (text, None)
        };
        // A malformed extended suffix may lack its marker. Keep the
        // normal cap on the core line without dropping healthy counters.
        let (text, extension) = if text.len() > MAX_LINE {
            let core = text.split('|').next().unwrap_or_default();
            if query.tree.is_none() || core.len() > MAX_LINE {
                return Err(Failure::Format);
            }
            (core, None)
        } else {
            (text, extension)
        };
        // The ranking is optional. Bad or unsolicited task data can never
        // make healthy host measurements disappear.
        let (aggregate, tasks) = split_frame(text, query.detail.is_some() || query.archive)
            .unwrap_or_else(|_| (text.split('|').next().unwrap_or_default(), Vec::new()));
        let row = self
            .decoder
            .parse_at(aggregate, query.period)
            .map_err(|_| Failure::Format)?;
        self.errors.clear();
        let delayed = request
            .is_some_and(|(at, _)| now.saturating_duration_since(at) >= Duration::from_secs(2));
        let prior = self.received.replace(now);
        let row = if delayed { None } else { row };
        self.tree = query.tree.filter(|_| row.is_some()).map(|generation| {
            let result = extension
                .ok_or(())
                .and_then(super::protocol::tree)
                .map(std::sync::Arc::new);
            (generation, result)
        });
        if row.is_some() && (query.detail.is_some() || query.archive) {
            let tasks: std::sync::Arc<[_]> = tasks.into();
            self.ranking = query.detail.map(|id| (id, tasks.clone()));
            self.archive = query.archive.then_some(tasks);
        } else {
            self.ranking = None;
            self.archive = None;
        }
        // Start a new cadence after a stall. A delayed response cannot
        // cause an immediate burst of requests to catch up.
        if row.is_none() {
            self.anchor = Some(now);
        }
        if prior.is_some() && row.is_none() {
            self.interrupted += 1;
            if self.interrupted >= 3 {
                return Err(Failure::Slow);
            }
        } else {
            self.interrupted = 0;
        }
        Ok(row)
    }

    pub fn poll(&mut self, now: Instant) -> Result<Option<Reading>, Failure> {
        self.read_errors()?;
        if let Some(status) = self.child.try_wait().map_err(|_| Failure::Client)? {
            self.read_errors()?;
            if self.received.is_none()
                && self.source == Source::WindowsWsl
                && matches!(status.code(), Some(71 | 72 | 126 | 127))
            {
                return Err(Failure::Windows);
            }
            if self.received.is_some() {
                return Err(Failure::Offline);
            }
            if status.success() {
                return Err(Failure::Unsupported);
            }
            return Err(classify(&self.errors, status.code()));
        }
        // Drain a large tree in bounded chunks. Waiting one poll per 2 KiB
        // would turn a healthy host with many workers into a delayed sample.
        let mut buf = [0; 16 * 1024];
        let mut row = None;
        loop {
            let n = read_pipe(self.child.stdout.as_mut().unwrap(), &mut buf)
                .map_err(|_| Failure::Client)?;
            if n == 0 {
                break;
            }
            let mut chunk = &buf[..n];
            while !chunk.is_empty() {
                let limit = if self.outstanding.is_some_and(|(_, q)| q.tree.is_some()) {
                    MAX_TREE_LINE
                } else {
                    MAX_LINE
                };
                let end = chunk
                    .iter()
                    .position(|&c| c == b'\n')
                    .unwrap_or(chunk.len());
                if self.line.len() + end > limit {
                    return Err(Failure::Format);
                }
                self.line.extend_from_slice(&chunk[..end]);
                if end == chunk.len() {
                    break;
                }
                if row.is_some() {
                    return Err(Failure::Format);
                }
                row = self.handle_line(now)?;
                chunk = &chunk[end + 1..];
            }
            if row.is_some() || self.outstanding.is_none() {
                break;
            }
        }
        match self.received {
            None if now.saturating_duration_since(self.started) >= READY_TIMEOUT => {
                Err(Failure::Timeout)
            }
            Some(last) if now.saturating_duration_since(last) >= SAMPLE_TIMEOUT => {
                Err(Failure::Offline)
            }
            _ => {
                if row.is_none() {
                    self.request_if_due(now)?;
                }
                Ok(row)
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.child.stdin.take();
        // Only ever act on this owned child. Reap it on all exits, including
        // host removal, sleep, a pause and normal app exit.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// Only tests use Git for Windows to exercise the fixed POSIX collectors
// locally. Neither Git nor a local shell is needed by the app.
#[cfg(test)]
pub(super) fn test_shell() -> Command {
    let root =
        std::path::PathBuf::from(std::env::var_os("ProgramFiles").unwrap()).join(r"Git\usr\bin");
    let mut cmd = Command::new(root.join("sh.exe"));
    cmd.env("PATH", &root)
        .env_remove("BASH_ENV")
        .env_remove("ENV")
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_arguments_deliver_the_exact_collector_before_any_sample() {
        for script in [REMOTE, WINDOWS, crate::swarm::containers::SCRIPT] {
            let line = login_line(script);
            assert!(line.len() < 64 * 1024);
            assert!(!line.contains(['\n', '!']) && !line.contains(r"\\"));
            // Compare bytes without running a sampler or contacting a host.
            let echo = line.replacen("exec /bin/sh -c", "printf %s", 1);
            {
                // Feed the fixed command exactly as received by the remote
                // shell. Local MSYS sh -c truncates long Windows arguments.
                let mut shell = test_shell()
                    .arg("-f")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap();
                shell
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(echo.as_bytes())
                    .unwrap();
                let result = shell.wait_with_output().unwrap();
                assert!(
                    result.status.success(),
                    "collector echo failed {}: {}",
                    result.status,
                    String::from_utf8_lossy(&result.stderr)
                        .chars()
                        .take(280)
                        .collect::<String>()
                );
                assert!(
                    result.stdout == script.as_bytes(),
                    "altered collector script"
                );
            }
        }
    }

    #[test]
    fn destinations_never_change_the_remote_command_or_add_flags() {
        let args = |name| {
            command(&Host::new(name, "").unwrap())
                .unwrap()
                .get_args()
                .map(|s| s.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        let a = args("alice@studio.local");
        let b = args("192.0.2.31");
        assert_eq!(a.len(), b.len());
        assert_eq!(&a[..a.len() - 2], &b[..b.len() - 2]);
        assert_eq!(a[a.len() - 3], "--");
        assert_eq!(a[a.len() - 2], "alice@studio.local");
        assert_eq!(a.last(), b.last());
        for required in [
            "-a",
            "-T",
            "-x",
            "StrictHostKeyChecking=yes",
            "BatchMode=yes",
            "ClearAllForwardings=yes",
            "UpdateHostKeys=no",
            "PermitLocalCommand=no",
        ] {
            assert!(a.iter().any(|arg| arg == required), "{required}");
        }
        assert_eq!(a.last().unwrap(), &login_line(REMOTE));
        assert!(REMOTE.starts_with("/bin/sh -c '"));
        assert_eq!(REMOTE.matches('\'').count(), 8);
        // Conservative UTF-16 budget including argument quotes and an
        // extra escape for every double quote. Include a maximum address.
        let dest = "d".repeat(255);
        let command_line = command(&Host::new(&dest, "").unwrap()).unwrap();
        let units = std::iter::once(command_line.get_program())
            .chain(command_line.get_args())
            .map(|arg| {
                let v = arg.to_string_lossy();
                v.encode_utf16().count() + v.matches('"').count() + 3
            })
            .sum::<usize>();
        assert!(
            units < 32767,
            "OpenSSH command line would exceed Windows limit: {units}"
        );
        assert_eq!(WINDOWS.matches('\'').count(), 4);
        assert!(WINDOWS.len() < 8192);
        let mut host = Host::new("worker", "").unwrap();
        host.source = Source::WindowsWsl;
        assert_eq!(
            command(&host).unwrap().get_args().last().unwrap(),
            std::ffi::OsStr::new(&login_line(WINDOWS))
        );
    }

    #[test]
    fn verification_identity_and_connectivity_failures_remain_distinct() {
        for (error, kind) in [
            (
                "WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\nHost key verification failed.",
                Failure::ChangedKey,
            ),
            ("Host key verification failed.", Failure::CheckKey),
            (
                "signing failed: agent refused operation\nPermission denied (publickey)",
                Failure::Agent,
            ),
            ("Permission denied (publickey).", Failure::Login),
            (
                "connect to host desk port 22: Connection refused",
                Failure::Refused,
            ),
            ("Could not resolve hostname studio", Failure::Resolve),
            ("Operation timed out", Failure::Offline),
        ] {
            assert_eq!(classify(error.as_bytes(), Some(255)), kind);
        }
        assert_eq!(classify(b"", Some(71)), Failure::Unsupported);
        assert_eq!(classify(b"permission denied", Some(72)), Failure::Sampler);
    }

    #[test]
    #[ignore = "Exercise both full collectors with WINRES_TEST_WSL_DISTRO already running"]
    fn live_wsl_process_trees() {
        let Ok(distro) = std::env::var("WINRES_TEST_WSL_DISTRO") else {
            return;
        };
        let wsl = crate::platform::system_dir().unwrap().join("wsl.exe");
        let running = Command::new(&wsl)
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .args(["--list", "--running", "--quiet"])
            .output()
            .unwrap();
        let names = String::from_utf16_lossy(
            &running
                .stdout
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&b| u16::from_le_bytes(b))
                .collect::<Vec<_>>(),
        );
        assert!(
            running.status.success()
                && !distro.is_empty()
                && names
                    .trim_start_matches('\u{feff}')
                    .lines()
                    .any(|d| d.trim() == distro),
            "select an already running WSL distribution"
        );
        for (script, source) in [(REMOTE, Source::Auto), (WINDOWS, Source::WindowsWsl)] {
            let mut cmd = Command::new(&wsl);
            cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
                .args([
                    "-d",
                    &distro,
                    "--exec",
                    "/bin/sh",
                    "-c",
                    &login_line(script),
                ]);
            let mut stream = Session::start(cmd).unwrap();
            stream.source = source;
            stream.configure(Query {
                period: Duration::from_secs(1),
                tree: Some(11),
                detail: Some(4),
                archive: false,
            });
            let deadline = Instant::now() + Duration::from_secs(35);
            let mut trees = 0;
            while trees < 2 {
                let now = Instant::now();
                assert!(
                    now < deadline,
                    "missing complete process tree for {source:?}"
                );
                if let Some(reading) = stream.poll(now).unwrap()
                    && let Some((generation, tree)) = stream.take_tree()
                {
                    let tree = tree.expect("published collector must supply a valid tree");
                    assert_eq!(generation, 11);
                    assert!(tree.nodes.iter().any(|n| n.parent.is_some()));
                    assert!(reading.memory.is_some() && reading.capacity.is_some());
                    if trees > 0 {
                        assert!(tree.nodes.iter().any(|n| n.task.cpu_pct.is_some()));
                        assert!(!stream.take_ranking().unwrap().1.is_empty());
                    }
                    assert!(stream.take_digest().is_none());
                    println!(
                        "{:?} tree, {} tasks, {:?} CPUs",
                        reading.platform,
                        tree.nodes.len(),
                        reading.capacity
                    );
                    trees += 1;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            stream.configure(Query::default());
            stream.child.stdin.take();
            assert!(stream.child.wait().unwrap().success());
        }
    }

    #[test]
    fn large_tree_arrives_in_chunks_only_on_an_explicit_request() {
        let mut cmd = test_shell();
        cmd.arg("-c").arg(
            r#"printf 'LR1 0 100 60 10 20 0B 0B 0B 0B\n'
            test "$(dd bs=1 count=1 2>/dev/null)" = p || exit 1
            printf 'LR1 1 101 90 10 20 4K 0B 0B 8K|10,4,100,python|P1+|1,0,20,-,90,claude'
            awk 'BEGIN {for(i=2;i<=4096;i++) printf "|%d,1,25,0,100,python",i; print ""}'
            read line"#,
        );
        let mut session = Session::start(cmd).unwrap();
        session.configure(Query {
            period: Duration::from_secs(1),
            detail: Some(3),
            archive: true,
            tree: Some(4),
        });
        let end = Instant::now() + Duration::from_secs(4);
        loop {
            if let Some(row) = session.poll(Instant::now()).unwrap() {
                assert_eq!(row.cpu, Some(10.));
                let (generation, forest) = session.take_tree().unwrap();
                assert_eq!(generation, 4);
                let forest = forest.unwrap();
                assert!(forest.partial);
                assert_eq!(forest.nodes[0].totals.count, 4096);
                assert_eq!(session.take_ranking().unwrap().1.len(), 1);
                let digest = session.take_digest().unwrap();
                assert_eq!(digest.len(), 1);
                assert_eq!(digest[0].name, "python");
                break;
            }
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn real_pipes_accept_a_banner_fragmented_frames_and_one_byte_requests() {
        let mut cmd = test_shell();
        cmd.arg("-c").arg(
            r#"printf 'hello\nMR1 0 100 60 10 20 0B 0B 0B 0B\n'
            read -r -N 1 req && test "$req" = s || exit 1
            printf 'MR1 1 10'
            printf '2 90 10 20 4K 0B 0B 8K\n'
            read line"#,
        );
        let mut session = Session::start(cmd).unwrap();
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(row) = session.poll(Instant::now()).unwrap() {
                assert_eq!(row.cpu, Some(10.));
                assert_eq!(row.disk, Some([0, 4096]));
                break;
            }
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            session.poll(Instant::now() + Duration::from_secs(15)),
            Err(Failure::Offline)
        );
    }

    #[test]
    fn startup_warnings_do_not_turn_a_later_disconnect_into_a_login_error() {
        let mut cmd = test_shell();
        cmd.args([
            "-c",
            r#"echo 'permission denied' >&2
            echo 'MR1 0 50 70 10 20 0B 0B 0B 0B'
            read -r -N 1 req && test "$req" = s || exit 1
            echo 'command not found' >&2
            exit 255"#,
        ]);
        let mut session = Session::start(cmd).unwrap();
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            if let Err(error) = session.poll(Instant::now()) {
                assert_eq!(error, Failure::Offline);
                assert!(session.last_frame().is_some());
                assert!(session.errors.is_empty());
                break;
            }
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn delayed_delivery_is_a_baseline_even_if_the_remote_interval_looks_normal() {
        let mut cmd = test_shell();
        cmd.args(["-c", "while read ack; do :; done"]);
        let mut session = Session::start(cmd).unwrap();
        let now = Instant::now();
        for (seq, time) in [(0, 0), (1, 6), (2, 8)] {
            session.line = format!("MR1 {seq} {} 75 10 20 4K 0B 8K 0B", 100 + seq * 2).into_bytes();
            if seq != 0 {
                session.outstanding = Some((
                    now + Duration::from_secs(if seq == 1 { 2 } else { 8 }),
                    Query::default(),
                ));
            }
            let value = session
                .handle_line(now + Duration::from_secs(time))
                .unwrap();
            assert_eq!(value.is_some(), seq == 2);
        }
    }

    #[test]
    fn a_persistently_slow_link_reports_a_problem_without_waiting_forever() {
        let mut cmd = test_shell();
        cmd.args(["-c", "while read ack; do :; done"]);
        let mut session = Session::start(cmd).unwrap();
        let now = Instant::now();
        for n in 0..=3 {
            session.line =
                format!("MR1 {} {} 75 10 20 4K 0B 8K 0B", n * 2, 100 + n * 4).into_bytes();
            if n != 0 {
                session.outstanding = Some((now + Duration::from_secs(n * 4), Query::default()));
            }
            let outcome = session.handle_line(now + Duration::from_secs(n * 4));
            assert_eq!(outcome, if n < 3 { Ok(None) } else { Err(Failure::Slow) });
        }
    }

    #[test]
    fn oversized_input_and_unresponsive_children_are_bounded() {
        let mut cmd = test_shell();
        cmd.args(["-c", "printf '%01200d' 1; read line"]);
        let mut s = Session::start(cmd).unwrap();
        let end = Instant::now() + Duration::from_secs(3);
        while s.poll(Instant::now()) != Err(Failure::Format) {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut cmd = test_shell();
        cmd.args(["-c", "read line"]);
        let mut s = Session::start(cmd).unwrap();
        assert_eq!(
            s.poll(Instant::now() + Duration::from_secs(46)),
            Err(Failure::Timeout)
        );
    }
}

#[cfg(test)]
mod requests {
    use super::*;
    fn fixture() -> Session {
        let mut cmd = test_shell();
        cmd.args(["-c", "while read line; do :; done"]);
        Session::start(cmd).unwrap()
    }
    #[test]
    fn an_incomplete_tree_backs_off_instead_of_waking_every_host_at_100_hz() {
        let mut session = fixture();
        let now = Instant::now();
        session.anchor = Some(now);
        let mut query = session.query;
        query.tree = Some(1);
        session.outstanding = Some((now, query));
        session.line.extend_from_slice(b"LR1 1");
        assert_eq!(session.wake_in(now), Duration::from_millis(10));
        assert_eq!(
            session.wake_in(now + Duration::from_secs(1)),
            Duration::from_millis(100)
        );
    }

    #[test]
    fn tree_payloads_are_optional_and_isolated_from_other_counters() {
        let mut s = fixture();
        s.source = Source::WindowsWsl;
        let now = Instant::now();
        s.line = b"WR1 0 10 - 400 800 - - - - C8 F10,20".to_vec();
        assert!(s.handle_line(now).unwrap().is_none());
        for (i, suffix) in [
            "|P1|20,0,11,-,-,agent|31,20,15,30,45,worker",
            "|P1|30,0,2,-,5,a|30,0,2,-,5,b",
            "|P1|30,0,2,101,5,x",
            "|P1|30,0,2,50,5,/path",
            "",
            "|P1|30,0,2,50,5,unsolicited",
        ]
        .into_iter()
        .enumerate()
        {
            let seq = i + 1;
            let at = now + Duration::from_secs(seq as u64 * 2);
            s.configure(Query {
                period: Duration::from_secs(2),
                detail: Some(2),
                archive: false,
                tree: (i != 5).then_some(9),
            });
            s.request_if_due(at).unwrap();
            s.line = format!(
                "WR1 {seq} {} 70 310 800 - - - - C8 -|31,30,45,worker{suffix}",
                10 + 2 * seq
            )
            .into_bytes();
            assert_eq!(s.handle_line(at).unwrap().unwrap().cpu, Some(30.));
            if i == 5 {
                assert!(s.take_tree().is_none());
            } else {
                assert_eq!(s.take_ranking().unwrap().1.len(), 1);
                let (_, result) = s.take_tree().unwrap();
                if i == 0 {
                    assert_eq!(result.unwrap().nodes[1].parent, Some(0));
                } else {
                    assert!(result.is_err());
                }
            }
        }
    }

    #[test]
    fn one_request_at_a_time_retimes_without_restarting_or_over_scanning() {
        let mut s = fixture();
        let now = Instant::now();
        s.line = b"MR1 0 10 - 400 800 - - - - C8 F10,20~Apple M3".to_vec();
        assert!(s.handle_line(now).unwrap().is_none());
        assert_eq!(s.take_model().as_deref(), Some("Apple M3"));
        let mut query = Query {
            period: Duration::from_millis(500),
            detail: Some(4),
            tree: None,
            archive: true,
        };
        s.configure(query);
        for i in 1..=13 {
            let t = now + Duration::from_millis(500 * i);
            s.request_if_due(t).unwrap();
            let (_, sent) = s.outstanding.unwrap();
            assert_eq!(sent.detail.is_some(), [1, 5, 9, 13].contains(&i));
            assert_eq!(sent.archive, [1, 13].contains(&i));
            s.request_if_due(t + Duration::from_secs(8)).unwrap();
            assert_eq!(s.outstanding.unwrap().0, t);
            s.line = format!(
                "MR1 {i} {} 60 400 800 10B 20B - - C8 F7,20",
                10. + i as f64 * 0.5
            )
            .into_bytes();
            if sent.detail.is_some() {
                s.line.extend(b"|32,20,23,Task");
            }
            assert_eq!(s.handle_line(t).unwrap().unwrap().cpu, Some(40.));
            assert_eq!(s.take_ranking().is_some(), sent.detail.is_some());
            assert_eq!(s.take_digest().is_some(), sent.archive);
        }
        let prior = s.anchor.unwrap();
        query.period = Duration::from_secs(5);
        query.detail = None;
        s.configure(query);
        s.request_if_due(prior + Duration::from_secs(4)).unwrap();
        assert!(s.outstanding.is_none());
        query.period = Duration::from_millis(500);
        s.configure(query);
        s.request_if_due(prior + Duration::from_secs(4)).unwrap();
        assert_eq!(s.outstanding.unwrap().1.period, Duration::from_secs(4));
        s.line = b"MR1 14 20.5 70 300 800 - - - - C8 -".to_vec();
        assert_eq!(
            s.handle_line(prior + Duration::from_secs(4))
                .unwrap()
                .unwrap()
                .cpu,
            Some(30.)
        );
    }
    #[test]
    fn documented_windows_exchange_round_trips_in_the_live_decoder() {
        let frames: Vec<_> = include_str!("../../docs/SwarmProtocol.md")
            .lines()
            .filter(|line| line.starts_with("WR1 "))
            .collect();
        assert_eq!(frames.len(), 3);
        let mut s = fixture();
        let now = Instant::now();
        s.source = Source::WindowsWsl;
        s.line = frames[0].as_bytes().to_vec();
        assert_eq!(s.handle_line(now).unwrap(), None);
        assert_eq!(s.take_model().as_deref(), Some("Example CPU"));
        for (i, frame) in frames[1..].iter().enumerate() {
            let t = now + Duration::from_secs(2 + 2 * i as u64);
            s.outstanding = Some((
                t,
                Query {
                    period: Duration::from_secs(2),
                    detail: Some(1),
                    tree: None,
                    archive: true,
                },
            ));
            s.line = frame.as_bytes().to_vec();
            let r = s.handle_line(t).unwrap().unwrap();
            let tasks = s.take_ranking().unwrap().1;
            if i == 0 {
                assert!(tasks.is_empty());
            } else {
                assert_eq!(r.cpu, Some(37.5));
                assert_eq!(r.network, Some([1024, 128]));
                assert_eq!(r.disk, Some([0, 512]));
                assert_eq!(r.system_space, Some([79_999_998_976, 512_000_000_000]));
                assert_eq!(tasks[0].name, "worker");
                assert_eq!(tasks[0].cpu, 12.5);
            }
        }
    }
    #[test]
    fn windows_requires_explicit_source_and_bad_leaders_do_not_erase_load() {
        let mut s = fixture();
        let t = Instant::now();
        let baseline = b"WR1 0 1 - 2 4 - - - - C32 F80,120~Ryzen";
        s.line = baseline.to_vec();
        assert_eq!(s.handle_line(t), Err(Failure::Format));
        s.source = Source::WindowsWsl;
        s.line = baseline.to_vec();
        s.handle_line(t).unwrap();
        for (i, suffix) in [b"|45,50,90,/tmp/unknown".as_slice(), b"|\xff"]
            .into_iter()
            .enumerate()
        {
            s.outstanding = Some((
                t,
                Query {
                    detail: Some(1),
                    ..Query::default()
                },
            ));
            s.line = format!("WR1 {} {} 65 2 4 4K 0B 0B 0B C32 F80,120", i + 1, i + 2).into_bytes();
            s.line.extend(suffix);
            let frame = s.handle_line(t).unwrap().unwrap();
            assert_eq!(frame.cpu, Some(35.));
            assert_eq!(frame.capacity, Some(32.));
            assert!(s.take_ranking().unwrap().1.is_empty());
        }
        let mut linux = fixture();
        linux.source = Source::WindowsWsl;
        linux.line = b"LR1 0 1 - 2 4 - - - - C16 -".to_vec();
        assert_eq!(linux.handle_line(t), Err(Failure::Format));
    }
}

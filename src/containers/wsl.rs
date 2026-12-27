//! Inspect local Docker daemons in distributions reported running by WSL.
//! Distribution names are separate command arguments. No name, image, PID
//! or other data from a container is interpolated into executable code.

use super::{Container, Engine, run};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

const LIST: &[&str] = &["--list", "--running", "--quiet"];
const LIST_TIMEOUT: Duration = Duration::from_millis(1_200);
const QUERY_TIMEOUT: Duration = Duration::from_millis(2_000);
const POLL_BUDGET: Duration = Duration::from_secs(6);
const IDLE_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct Idle {
    until: HashMap<String, Instant>,
    resume: usize,
}

impl Idle {
    pub(super) fn clear(&mut self) {
        self.until.clear();
        self.resume = 0;
    }

    fn unavailable(&mut self) -> Vec<Engine> {
        self.clear();
        vec![notice("Running distributions unavailable")]
    }
}

fn notice(message: &str) -> Engine {
    Engine {
        name: "WSL".into(),
        status: Some(message.into()),
        ..Engine::default()
    }
}

pub(super) fn collect(idle: &mut Idle) -> Vec<Engine> {
    let mut path = [0u16; 512];
    // SAFETY: path is writable for the given capacity. Ignore failure and
    // size-only returns. Never search the working directory or user PATH.
    let len = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    if len == 0 || len >= path.len() {
        return idle.unavailable();
    }
    let Ok(mut exe) = String::from_utf16(&path[..len]) else {
        return idle.unavailable();
    };
    exe.push_str(r"\wsl.exe");
    query_running(idle, Instant::now, |args, timeout| run(&exe, args, timeout))
}

fn query_running(
    idle: &mut Idle,
    now: impl Fn() -> Instant,
    execute: impl Fn(&[&str], Duration) -> Option<Vec<u8>>,
) -> Vec<Engine> {
    let deadline = now() + POLL_BUDGET;
    let remaining = || deadline.saturating_duration_since(now());
    let running = || execute(LIST, LIST_TIMEOUT.min(remaining())).and_then(|v| distributions(&v));
    let Some(mut names) = running() else {
        return idle.unavailable();
    };
    let listed_at = now();
    idle.until
        .retain(|name, until| *until > listed_at && names.contains(name));
    names.retain(|name| !idle.until.contains_key(name));
    if names.is_empty() {
        idle.resume = 0;
        return Vec::new();
    }
    // Rotate only if a slow set of distributions exhausted the previous
    // deadline. Remember a position, never an unverified target to execute.
    let start = std::mem::take(&mut idle.resume) % names.len();
    names.rotate_left(start);
    let mut engines = Vec::new();
    for (i, name) in names.into_iter().enumerate() {
        // A previous Linux command may have taken seconds. Recheck the
        // running list immediately before the next dispatch.
        if i > 0 && !remaining().is_zero() {
            let Some(current) = running() else {
                if !remaining().is_zero() {
                    return idle.unavailable();
                }
                idle.resume = start + i;
                engines.push(notice("Some distributions deferred until next refresh"));
                break;
            };
            idle.until.retain(|n, _| current.contains(n));
            if !current.contains(&name) {
                continue;
            }
        }
        let timeout = QUERY_TIMEOUT.min(remaining());
        if timeout.is_zero() {
            idle.resume = start + i;
            engines.push(notice("Some distributions deferred until next refresh"));
            break;
        }
        let bytes = execute(
            &[
                "--distribution",
                &name,
                "--cd",
                "/",
                "--exec",
                "/usr/bin/env",
                "-i",
                "PATH=/usr/bin:/bin",
                "LC_ALL=C",
                "HOME=/proc/self",
                "/bin/sh",
                "-c",
                DOCKER,
            ],
            timeout,
        );
        let finished = now();
        let text = bytes
            .as_deref()
            .and_then(|b| std::str::from_utf8(b).ok())
            .unwrap_or_default();
        if text.trim_end_matches(['\r', '\n']) == "inactive" {
            idle.until.insert(name, finished + IDLE_INTERVAL);
            continue;
        }
        engines.push(parse(&name, text, finished));
    }
    engines
}

fn distributions(bytes: &[u8]) -> Option<Vec<String>> {
    // Redirected wsl.exe output is normally UTF-16LE. WSL_UTF8 can change it.
    let decoded = if bytes.starts_with(&[0xff, 0xfe]) || bytes.contains(&0) {
        let (pairs, tail) = bytes.as_chunks::<2>();
        if !tail.is_empty() {
            return None;
        }
        char::decode_utf16(pairs.iter().copied().map(u16::from_le_bytes))
            .collect::<Result<String, _>>()
            .ok()
    } else {
        std::str::from_utf8(bytes).ok().map(str::to_owned)
    };
    let text = decoded?;
    let mut names = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let name = line.trim_end_matches('\r');
        if name.is_empty()
            || name.eq_ignore_ascii_case("docker-desktop")
            || name.eq_ignore_ascii_case("docker-desktop-data")
        {
            continue;
        }
        // Fail closed on help, error and installation messages.
        if !name.starts_with(char::is_alphanumeric)
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            return None;
        }
        if !names.iter().any(|s: &String| s.eq_ignore_ascii_case(name)) {
            names.push(name.to_owned());
        }
    }
    Some(names)
}

// A socket alone may be listening for systemd activation. Verify dockerd's
// live PID first. An empty environment, explicit Unix socket and /proc/self
// as config directory keep user contexts and registry settings out of scope.
// One CLI request per distribution. All stats use shell builtins to read
// cgroup v2 for either the systemd or cgroupfs driver, with no per-row exec.
const DOCKER: &str = r#"
exec 2>/dev/null
set -f
[ -S /run/docker.sock ] && [ -e /run/docker.pid ] || { echo inactive; exit 0; }
read -r pid </run/docker.pid
case "$pid" in ''|*[!0-9]*) echo failed; exit 0;; esac
[ -d "/proc/$pid" ] || { echo inactive; exit 0; }
read -r comm <"/proc/$pid/comm" || { echo failed; exit 0; }
[ "$comm" = dockerd ] || { echo inactive; exit 0; }
[ -x /usr/bin/docker ] || { echo nocli; exit 0; }
rows=$(/usr/bin/docker --config /proc/self --host unix:///run/docker.sock ps \
    --filter status=running --no-trunc --format '{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.Status}}') ||
    { echo failed; exit 0; }
echo ok
[ -n "$rows" ] || exit 0
tab=$(printf '\t')
while IFS="$tab" read -r id name image status; do
    case "$id" in ''|*[!0-9a-f]*) continue;; esac
    [ "${#id}" -eq 64 ] || continue
    dir=/sys/fs/cgroup/system.slice/docker-$id.scope
    [ -d "$dir" ] || dir=/sys/fs/cgroup/docker/$id
    cpu= mem= inactive= max= pids=
    if [ -r "$dir/cpu.stat" ]; then
        while read -r key number; do
            if [ "$key" = usage_usec ]; then cpu=$number; break; fi
        done <"$dir/cpu.stat"
    fi
    [ ! -r "$dir/memory.current" ] || read -r mem <"$dir/memory.current"
    if [ -r "$dir/memory.stat" ]; then
        while read -r key number; do
            if [ "$key" = inactive_file ]; then inactive=$number; break; fi
        done <"$dir/memory.stat"
    fi
    [ ! -r "$dir/memory.max" ] || read -r max <"$dir/memory.max"
    [ ! -r "$dir/pids.current" ] || read -r pids <"$dir/pids.current"
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t' "$id" "$name" "$image" "$status" "$cpu" "$mem" "$inactive" "$max" "$pids"
    if [ -r "$dir/io.stat" ]; then
        {
            printf 'io'
            while read -r device fields; do
                for pair in $fields; do
                    case "$pair" in rbytes=*|wbytes=*) printf ' %s' "$pair";; esac
                done
            done
        } <"$dir/io.stat"
    fi
    printf '\n'
done <<ROWS
$rows
ROWS
"#;

fn parse(name: &str, text: &str, finished: Instant) -> Engine {
    let mut lines = text.lines();
    let status = match lines.next() {
        Some("ok") => {
            let mut engine = Engine {
                name: format!("WSL · {name} · Docker"),
                ..Engine::default()
            };
            match lines.map(row).collect::<Option<_>>() {
                Some(rows) => {
                    engine.rows = rows;
                    engine.sampled_at = Some(finished);
                }
                None => engine.status = Some("Incomplete Docker response".into()),
            }
            return engine;
        }
        Some("nocli") => "Docker CLI unavailable",
        Some("failed") => "Docker query failed",
        _ => "WSL query unavailable",
    };
    Engine {
        name: format!("WSL · {name}"),
        status: Some(status.to_owned()),
        ..Engine::default()
    }
}

fn row(line: &str) -> Option<Container> {
    let mut fields = line.split('\t');
    let [id, name, image, status, cpu, mem, inactive, limit, pids] =
        std::array::from_fn(|_| fields.next().unwrap_or_default());
    let io = fields.next()?;
    if fields.next().is_some()
        || id.len() != 64
        || !id.bytes().all(|b| b.is_ascii_hexdigit())
        || [name, image, status]
            .iter()
            .any(|v| v.is_empty() || v.contains(char::is_control))
    {
        return None;
    }
    let (read, write) = io_bytes(io).unzip();
    Some(Container {
        id: id.to_owned(),
        name: name.to_owned(),
        image: image.to_owned(),
        status: status.to_owned(),
        cpu_usec: cpu.parse().ok(),
        memory: memory_used(mem, inactive),
        limit: limit.parse().ok(),
        pids: pids.parse().ok(),
        read,
        write,
        ..Container::default()
    })
}

fn memory_used(current: &str, inactive: &str) -> Option<u64> {
    // As in Docker CLI on cgroup v2, subtract reclaimable inactive file
    // pages only if the two independently sampled counters are consistent.
    let bytes = current.parse::<u64>().ok()?;
    let cache = inactive.parse::<u64>().unwrap_or_default();
    Some(if cache < bytes { bytes - cache } else { bytes })
}

fn io_bytes(io: &str) -> Option<(u64, u64)> {
    let mut words = io.split_ascii_whitespace();
    if words.next()? != "io" {
        return None;
    }
    let (mut read, mut write) = (0u64, 0u64);
    let mut balance = 0i64;
    for word in words {
        let (key, value) = word.split_once('=')?;
        let target = match key {
            "rbytes" => {
                balance += 1;
                &mut read
            }
            "wbytes" => {
                balance -= 1;
                &mut write
            }
            _ => return None,
        };
        *target = target.checked_add(value.parse().ok()?)?;
    }
    (balance == 0).then_some((read, write))
}

#[cfg(test)]
mod tests;

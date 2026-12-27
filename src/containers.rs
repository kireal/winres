//! Read-only container snapshots. Work is scheduled only from the container view.
#[cfg(test)]
mod tests;
mod windows;
mod wsl;

use eframe::egui;
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    ptr::null_mut,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::{Pipes::PeekNamedPipe, Threading::CREATE_NO_WINDOW};

const INTERVAL: Duration = Duration::from_secs(5);
const MAX_OUTPUT: usize = 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub struct Engine {
    pub sampled_at: Option<Instant>,
    pub name: String,
    pub status: Option<String>,
    pub rows: Vec<Container>,
}

#[derive(Clone, Debug, Default)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    pub status: String,
    pub cpu_usec: Option<u64>,
    pub memory: Option<u64>,
    pub limit: Option<u64>,
    pub pids: Option<u64>,
    // Collected as cumulative byte counters, converted to bytes/s before display.
    pub read: Option<u64>,
    pub write: Option<u64>,
    pub cpu_pct: Option<f32>,
}

/// Query only fixed local programs. Never rely on shell interpretation,
/// the working directory, PATH, or a selected remote Docker context.
fn run(program: &str, args: &[&str], timeout: Duration) -> Option<Vec<u8>> {
    if !Path::new(program).is_absolute() {
        return None;
    }
    let mut command = Command::new(program);
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("DOCKER_"))
        {
            command.env_remove(key);
        }
    }
    let start = Instant::now();
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    // Drain as we wait. Waiting for exit before reading deadlocks on large
    // listings. Reading until EOF can hang on a stalled CLI or inherited handle.
    let result = (|| {
        let mut pipe = child.stdout.take()?;
        let mut bytes = Vec::new();
        let mut buf = [0; 16 * 1024];
        while start.elapsed() < timeout {
            let finished = child.try_wait().ok()?;
            let mut available = 0;
            // SAFETY: The owned child stdout is a Windows pipe with no other
            // readers. The only output parameter points to a live DWORD.
            let ready = unsafe {
                PeekNamedPipe(
                    pipe.as_raw_handle(),
                    null_mut(),
                    0,
                    null_mut(),
                    &mut available,
                    null_mut(),
                )
            };
            if ready != 0 && available != 0 {
                if bytes.len() + available as usize > MAX_OUTPUT {
                    return None;
                }
                let size = buf.len().min(available as usize);
                let n = pipe.read(&mut buf[..size]).ok()?;
                if n == 0 {
                    return None;
                }
                bytes.extend_from_slice(&buf[..n]);
            } else if let Some(status) = finished {
                return status.success().then_some(bytes);
            } else {
                thread::sleep(Duration::from_millis(12));
            }
        }
        None
    })();
    if result.is_none() {
        // Only this short-lived CLI belongs to us. Never signal a daemon,
        // container or distribution.
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn collect(wsl_running: bool, idle: &mut wsl::Idle) -> Vec<Engine> {
    let mut engines = if wsl_running {
        wsl::collect(idle)
    } else {
        idle.clear();
        Vec::new()
    };
    // Prefer local Linux cgroup counters if the same Docker engine has
    // exposed an additional Windows pipe. Keep genuine empty engines.
    engines.extend(windows::collect());
    deduplicate(&mut engines);
    engines
}

fn deduplicate(engines: &mut Vec<Engine>) {
    let mut seen = HashSet::new();
    engines.retain_mut(|engine| {
        let empty = engine.rows.is_empty();
        engine.rows.retain(|r| seen.insert(r.id.clone()));
        empty || !engine.rows.is_empty()
    });
}

#[derive(Default, Copy, Clone)]
struct Counters {
    at: Option<Instant>,
    cpu: Option<u64>,
    read: Option<u64>,
    write: Option<u64>,
}

#[derive(Default)]
struct Baseline {
    warming: bool,
    at: Option<Instant>,
    previous: HashMap<(String, String), Counters>,
}

impl Baseline {
    fn update(&mut self, at: Instant, engines: &mut [Engine]) {
        self.warming = self.at.is_none()
            && engines
                .iter()
                .flat_map(|e| &e.rows)
                .any(|r| r.cpu_usec.is_some() || r.read.is_some() || r.write.is_some());
        self.at = Some(at);
        let mut next = HashMap::new();
        for engine in engines {
            for row in &mut engine.rows {
                let key = (engine.name.clone(), row.id.clone());
                let last = self.previous.get(&key).copied().unwrap_or_default();
                let when = engine.sampled_at.unwrap_or(at);
                let elapsed = last
                    .at
                    .and_then(|t| when.checked_duration_since(t))
                    .filter(|dt| *dt >= Duration::from_millis(100) && *dt <= INTERVAL * 3);
                let current = Counters {
                    at: Some(when),
                    cpu: row.cpu_usec,
                    read: row.read,
                    write: row.write,
                };
                next.insert(key, current);
                let rate = |value: Option<u64>, before: Option<u64>| {
                    Some(value?.checked_sub(before?)? as f64 / elapsed?.as_secs_f64())
                };
                // One fully occupied virtual CPU is 1,000,000 microseconds/s.
                row.cpu_pct = row
                    .cpu_pct
                    .or_else(|| rate(current.cpu, last.cpu).map(|us| (us / 1e4) as f32));
                row.read = rate(current.read, last.read).map(|v| v.round() as u64);
                row.write = rate(current.write, last.write).map(|v| v.round() as u64);
            }
        }
        self.previous = next;
    }

    fn delay(&self) -> Duration {
        if self.warming {
            Duration::from_secs(1)
        } else {
            INTERVAL
        }
    }
}

fn anonymize(engines: &mut [Engine]) {
    let mut index = 0;
    for (num, engine) in engines.iter_mut().enumerate() {
        engine.name = format!("Environment {:02}", num + 1);
        if engine.status.is_some() {
            engine.status = Some("Unavailable".into());
        }
        for row in &mut engine.rows {
            index += 1;
            row.name = format!("Container {index:02}");
            row.id = format!("{index:012x}");
            row.image = format!("image-{index:02}");
            row.status = "Running".into();
        }
    }
}

fn worker_error() -> Vec<Engine> {
    vec![Engine {
        name: "Containers".into(),
        status: Some("Container check failed".into()),
        ..Default::default()
    }]
}

struct Snapshot {
    at: Instant,
    engines: Vec<Engine>,
    idle: wsl::Idle,
}

#[derive(Default)]
pub struct Monitor {
    idle: wsl::Idle,
    pending: Option<Receiver<Snapshot>>,
    discard: bool,
    baseline: Baseline,
}

impl Monitor {
    pub fn loading(&self) -> bool {
        self.baseline.at.is_none()
    }

    /// Single-flight background collector. A closed, minimized or paused
    /// view cannot launch a command or apply a late result.
    pub fn poll(
        &mut self,
        ctx: &egui::Context,
        active: bool,
        wsl_running: bool,
        private: bool,
    ) -> Option<Vec<Engine>> {
        if !active {
            if self.baseline.at.is_some() {
                self.baseline = Baseline::default();
            }
            if let Some(rx) = &self.pending
                && !matches!(rx.try_recv(), Err(TryRecvError::Empty))
            {
                self.pending = None;
            }
            self.discard = self.pending.is_some();
            return None;
        }
        if let Some(rx) = &self.pending {
            // Do not move the row being clicked. The result stays queued
            // until pointer release, including on very slow samples.
            if ctx.input(|i| i.pointer.primary_down()) {
                return None;
            }
            let Snapshot {
                at: when,
                mut engines,
                idle,
            } = match rx.try_recv() {
                Ok(update) => update,
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_secs(1));
                    return None;
                }
                Err(TryRecvError::Disconnected) => Snapshot {
                    at: Instant::now(),
                    engines: worker_error(),
                    idle: wsl::Idle::default(),
                },
            };
            self.pending = None;
            if !std::mem::take(&mut self.discard) {
                self.idle = idle;
                self.baseline.update(when, &mut engines);
                if private {
                    anonymize(&mut engines);
                }
                ctx.request_repaint_after(self.baseline.delay());
                return Some(engines);
            }
        }
        if let Some(when) = self.baseline.at {
            let remaining = self.baseline.delay().saturating_sub(when.elapsed());
            if !remaining.is_zero() {
                ctx.request_repaint_after(remaining);
                return None;
            }
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let wake = ctx.clone();
        let mut idle = std::mem::take(&mut self.idle);
        if thread::Builder::new()
            .name("winres-containers".into())
            .spawn(move || {
                let engines = collect(wsl_running, &mut idle);
                if tx
                    .send(Snapshot {
                        at: Instant::now(),
                        engines,
                        idle,
                    })
                    .is_ok()
                {
                    wake.request_repaint();
                }
            })
            .is_err()
        {
            self.baseline = Baseline {
                at: Some(Instant::now()),
                ..Default::default()
            };
            ctx.request_repaint_after(INTERVAL);
            return Some(worker_error());
        }
        self.pending = Some(rx);
        ctx.request_repaint_after(Duration::from_secs(1));
        None
    }
}

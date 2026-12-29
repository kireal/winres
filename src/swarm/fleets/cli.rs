//! Agent snapshots are submitted locally on stdin. These commands never
//! open the live host list, history database, viewer or agent board.
use super::*;
use crate::config_lock::ConfigLock;
use serde_json::{Value, json};
use std::{
    fmt::Write as _,
    io::{self, IsTerminal, Read},
    time::Duration,
};

type Failure = (i32, &'static str);
const SYNTAX: Failure = (1, "Check the fleet command. Run winres swarm --help.");
const BUSY: Failure = (3, "Fleet reports are busy. Retry.");
const LIMIT: Failure = (
    1,
    "WinRes can monitor up to eight reported fleets. Forget a finished fleet first.",
);
const CONFLICT: Failure = (
    3,
    "A report at the same or a later time already exists. Check winres swarm show before retrying.",
);

struct Request<'a> {
    action: &'a str,
    name: Option<&'a str>,
    private: bool,
    dry_run: bool,
    json: bool,
}

impl<'a> Request<'a> {
    fn parse(args: &'a [String]) -> Result<Self, Failure> {
        let mut req = Self {
            action: &args[0],
            name: None,
            private: false,
            dry_run: false,
            json: false,
        };
        for arg in &args[1..] {
            match arg.as_str() {
                "--json" => req.json = true,
                "--private" => req.private = true,
                "--dry-run" if matches!(req.action, "sync" | "forget") => req.dry_run = true,
                name if req.action != "list" && req.name.is_none() && valid_name(name) => {
                    req.name = Some(name)
                }
                _ => return Err(SYNTAX),
            }
        }
        if req.action != "list" && req.name.is_none() {
            return Err((
                1,
                "Give a fleet name of 1–32 lowercase letters, digits or hyphens. Personal is reserved.",
            ));
        }
        Ok(req)
    }

    fn report(&self, name: &str, fleet: &Snapshot, now: u64, details: bool) -> Value {
        let s = fleet.summary(now);
        let r = s.totals.reading;
        let c = s.totals.coverage;
        let mut item = json!({
            "observed_ms":fleet.observed_ms, "ttl_seconds":fleet.ttl_seconds,
            "age_seconds":now.saturating_sub(fleet.observed_ms) / 1000,
            "fresh":fleet.fresh(fleet.observed_ms, now),
            "worker_count":fleet.workers.len(), "states":s.states, "stale_workers":s.stale,
            "fresh_running":c.active.count_ones(), "cpu_pct":r.cpu, "measured_cpus":r.capacity,
            "used_ram_bytes":r.memory.map(|m| m[0]), "total_ram_bytes":r.memory.map(|m| m[1]),
            "contributors":{"cpu": c.cpu.count_ones(), "ram":c.memory.count_ones()}
        });
        if !self.private {
            item["name"] = json!(name);
            item["label"] = json!(fleet.label);
        }
        if details {
            item["workers"] = fleet
                .workers
                .iter()
                .map(|w| {
                    let mut row = json!(w);
                    if self.private {
                        let map = row.as_object_mut().unwrap();
                        map.remove("id");
                        map.remove("label");
                        map.remove("processes");
                    }
                    if let Some(tasks) = &w.processes {
                        row["process_count"] = json!(tasks.len());
                    }
                    row["observed_ms"] = json!(fleet.worker_time(w));
                    row["fresh"] = json!(fleet.worker_fresh(w, now));
                    row
                })
                .collect();
        }
        item
    }

    fn open(&self, path: &Path) -> Result<(Option<ConfigLock>, Fleets), Failure> {
        let mut guard = None;
        if !self.dry_run && matches!(self.action, "sync" | "forget") {
            let dir = path.parent().ok_or((3, WRITE))?;
            if self.action == "sync" {
                crate::platform::ensure_dir(dir).map_err(|_| (3, WRITE))?;
            }
            match ConfigLock::acquire_for(dir, Duration::from_secs(2)) {
                Ok(lock) => guard = Some(lock),
                Err(e) if self.action == "forget" && e.kind() == io::ErrorKind::NotFound => {
                    return Ok((None, Fleets::new()));
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Err(BUSY),
                Err(_) => return Err((3, WRITE)),
            }
        }
        Ok((guard, read(path).map_err(|e| (3, e))?))
    }

    fn run(
        &self,
        path: &Path,
        input: impl Read,
        clock: impl Fn() -> u64,
    ) -> Result<Value, Failure> {
        // Finish reading the pipe before checking the clock or taking the
        // lock. Another launcher can still publish while this one is writing.
        let next = if self.action == "sync" {
            Some(decode(input, &clock)?)
        } else {
            None
        };
        let (_guard, mut fleets) = self.open(path)?;
        let now = clock();
        let mut out = json!({"schema_version":1,"command":self.action,"as_of_ms":now});
        if self.action == "list" {
            out["fleets"] = fleets
                .iter()
                .map(|(name, f)| self.report(name, f, now, false))
                .collect();
            return Ok(out);
        }
        let name = self.name.ok_or(SYNTAX)?;
        if self.action == "show" {
            let fleet = fleets
                .get(name)
                .ok_or((2, "Unknown fleet. Check winres swarm list."))?;
            out["fleet"] = self.report(name, fleet, now, true);
            return Ok(out);
        }
        let old = fleets.get(name);
        if let Some(snapshot) = &next {
            if let Some(prior) = old {
                if snapshot != prior && snapshot.observed_ms <= prior.observed_ms {
                    return Err(CONFLICT);
                }
            } else if fleets.len() >= MAX_FLEETS {
                return Err(LIMIT);
            }
            out["fleet"] = self.report(name, snapshot, now, false);
        }
        if !self.private {
            out["name"] = json!(name);
        }
        let difference = old != next.as_ref();
        let count = |a: Option<&Snapshot>, b: Option<&Snapshot>| {
            a.map_or(0, |a| {
                a.workers
                    .iter()
                    .filter(|w| b.is_none_or(|b| !b.workers.iter().any(|other| other.id == w.id)))
                    .count()
            })
        };
        out["added"] = json!(count(next.as_ref(), old));
        out["removed"] = json!(count(old, next.as_ref()));
        out["dry_run"] = json!(self.dry_run);
        out["would_change"] = json!(difference);
        out["changed"] = json!(difference && !self.dry_run);
        if difference {
            if let Some(snapshot) = next {
                fleets.insert(name.to_owned(), snapshot);
            } else {
                fleets.remove(name);
            }
            let bytes =
                serde_json::to_vec(&Saved { version: 1, fleets }).map_err(|_| (3, WRITE))?;
            if bytes.len() > STORE_LIMIT {
                return Err((1, "The saved fleet reports are too large."));
            }
            if !self.dry_run {
                agent_data::replace(path, &bytes).map_err(|_| (3, WRITE))?;
            }
        }
        Ok(out)
    }
}

fn decode(input: impl Read, clock: impl FnOnce() -> u64) -> Result<Snapshot, Failure> {
    let mut bytes = Vec::new();
    input
        .take(INPUT_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| (1, "Cannot read a fleet report from stdin."))?;
    if bytes.len() > INPUT_LIMIT {
        return Err((1, "Limit each report to 64 KiB."));
    }
    // Windows text editors can write a UTF-8 signature.
    let input = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let mut report: Snapshot = serde_json::from_slice(input).map_err(|_| {
        (
            1,
            "Expected one valid fleet snapshot on stdin. Check fields, states and types.",
        )
    })?;
    report.validate().map_err(|e| (1, e))?;
    if report.observed_ms > clock().saturating_add(CLOCK_SKEW_MS) {
        return Err((
            1,
            "The fleet observation is in the future. Check the clock and use Unix milliseconds.",
        ));
    }
    report.workers.sort_by(|a, b| a.id.cmp(&b.id));
    for w in &mut report.workers {
        if let Some(tasks) = &mut w.processes {
            tasks.sort_by_key(|task| task.pid);
        }
    }
    Ok(report)
}

fn human(out: &Value) -> String {
    let mut text = String::new();
    if let Some(changed) = out["changed"].as_bool() {
        let action = if changed {
            if out["command"] == "forget" {
                "Forgot local report"
            } else {
                "Saved report"
            }
        } else if out["would_change"] == true {
            "Preview only, would change"
        } else {
            "No change"
        };
        let _ = writeln!(
            text,
            "{action} · {} workers added · {} removed",
            out["added"], out["removed"]
        );
    }
    let pct = |v: &Value| {
        v.as_f64()
            .map_or_else(|| "—".into(), |v| format!("{v:.1}%"))
    };
    let ram = |v: &Value| match (v["used_ram_bytes"].as_u64(), v["total_ram_bytes"].as_u64()) {
        (Some(used), Some(total)) => format!("{:.1}%", 100. * used as f64 / total as f64),
        _ => "—".into(),
    };
    for f in out["fleets"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(out.get("fleet"))
    {
        let name = f["name"].as_str().unwrap_or("Fleet");
        let state = if f["fresh"] == true {
            "reported"
        } else {
            "STALE"
        };
        let _ = writeln!(
            text,
            "{name} · {state} {}s ago · {} workers · {} fresh running · {} stale · CPU {} · RAM {}",
            f["age_seconds"],
            f["worker_count"],
            f["fresh_running"],
            f["stale_workers"],
            pct(&f["cpu_pct"]),
            ram(f)
        );
        for w in f["workers"].as_array().into_iter().flatten() {
            let id = w["id"].as_str().unwrap_or("Worker");
            let name = w["label"]
                .as_str()
                .map_or_else(|| id.to_owned(), |label| format!("{label} ({id})"));
            let status = w["state"].as_str().unwrap_or("unknown");
            let stale = if w["fresh"] == true { "" } else { " (stale)" };
            let _ = writeln!(
                text,
                "  {name}\t{status}{stale}\tprogress {}\tCPU {}\tRAM {}",
                pct(&w["progress_pct"]),
                pct(&w["cpu_pct"]),
                ram(w)
            );
        }
    }
    if text.is_empty() {
        "No agent-reported fleets.".into()
    } else {
        text.trim_end().into()
    }
}

pub fn command(args: &[String]) -> Option<(i32, String)> {
    if !matches!(args.first()?.as_str(), "list" | "sync" | "show" | "forget")
        || args.iter().any(|a| matches!(a.as_str(), "--help" | "-h"))
    {
        return None;
    }
    let result = Request::parse(args).and_then(|req| {
        if req.action == "sync" && io::stdin().is_terminal() {
            return Err((
                1,
                "Pipe a JSON snapshot to winres swarm sync NAME on stdin.",
            ));
        }
        let data = req.run(&path().map_err(|e| (3, e))?, io::stdin().lock(), now_ms)?;
        Ok(if req.json {
            data.to_string()
        } else {
            human(&data)
        })
    });
    Some(match result {
        Ok(text) => (0, text),
        Err(failure @ (code, error)) if args.iter().any(|a| a == "--json") => {
            let reason = match failure {
                CONFLICT => "conflict",
                BUSY => "busy",
                LIMIT => "limit",
                (1, _) => "invalid_input",
                (2, _) => "not_found",
                _ => "storage",
            };
            (
                code,
                json!({"schema_version":1,"exit_code":code,"reason":reason,"error":error})
                    .to_string(),
            )
        }
        Err((code, error)) => (code, error.into()),
    })
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

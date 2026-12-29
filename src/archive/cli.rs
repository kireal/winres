//! Headless Swarm queries. Explicit host edits are routed to config before opening SQLite.
//! Read the SQLite snapshot once. Never open SSH from a query.
use super::{DAY, MINUTE, analysis, location, store, summary, utc};
use rusqlite::{Connection, params, types::ValueRef};
use serde_json::{Value, json};
use std::{collections::HashMap, fs::File, io::Write, path::Path};

pub(crate) mod findings;
pub(crate) mod jobs;
mod leases;
mod options;
mod output;
pub(crate) use analysis::Profile;
use options::{Action, Options, USAGE};
use output::human;

fn rows(db: &Connection, sql: &str, args: impl rusqlite::Params) -> rusqlite::Result<Vec<Value>> {
    let mut statement = db.prepare(sql)?;
    let names = statement
        .column_names()
        .map(|n| n.to_string())
        .collect::<Vec<_>>();
    statement
        .query_map(args, |r| {
            let mut map = serde_json::Map::new();
            for (i, key) in names.iter().enumerate() {
                let v = match r.get_ref(i)? {
                    ValueRef::Integer(v) => json!(v),
                    ValueRef::Real(v) => json!(v),
                    ValueRef::Text(v) => json!(String::from_utf8_lossy(v)),
                    _ => Value::Null,
                };
                map.insert(key.clone(), v);
            }
            Ok(Value::Object(map))
        })?
        .collect()
}

fn active(path: &Path) -> bool {
    let Some(dir) = path.parent() else {
        return false;
    };
    let Ok(lock) = File::open(dir.join("writer.lock")) else {
        return false;
    };
    match lock.try_lock_shared() {
        Ok(()) => {
            // A short status probe must not hold up the next recorder.
            let _ = lock.unlock();
            false
        }
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(_) => false,
    }
}

const HOSTS: &str = "SELECT h.id,h.name,h.platform,h.model,l.run,l.session,s.nested,l.state,l.at_ms,l.period_ms,
    l.cpus,l.cpu_pct,l.available_ram AS available_ram_bytes,l.total_ram AS total_ram_bytes,
    l.free_disk AS free_disk_bytes,l.total_disk AS total_disk_bytes,
    l.read_bps,l.write_bps,l.down_bps,l.up_bps,r.ended_ms
    FROM hosts h JOIN latest l ON l.host=h.id JOIN runs r ON r.id=l.run JOIN sessions s ON s.id=l.session ORDER BY h.id";
const SESSIONS: &str = "SELECT id AS session,run,nested,started_ms,last_seen_ms,ended_ms,reason
    FROM sessions WHERE host=?1 AND last_seen_ms>=?2 AND started_ms<=?3 ORDER BY started_ms DESC";
const TOP: &str = "SELECT name,sum(appearances) AS appearances,max(last_ms) AS last_ms,
    round(sum(cpu_pct_sum)/sum(appearances),3) AS mean_pct_when_seen,
    round(max(peak_pct),3) AS peak_cpu_pct,max(peak_memory) AS peak_memory_bytes
    FROM processes WHERE host=?1 AND bucket_ms>=?2-60000 AND last_ms>=?2 AND last_ms<=?3
    GROUP BY name ORDER BY sum(cpu_pct_sum) DESC,max(peak_memory) DESC,name LIMIT 10";
const RUNS: &str = "SELECT id AS run,started_ms,heartbeat_ms,ended_ms,version,dropped
    FROM runs WHERE heartbeat_ms>=? AND started_ms<=? ORDER BY started_ms DESC";

fn query(db: &Connection, opt: &Options, now: i64, writer: bool) -> Result<Value, &'static str> {
    let book = if opt.action == Action::Place
        && let Some(file) = db.path().filter(|s| !s.is_empty())
    {
        Some(leases::Book::open(Path::new(file), now, false)?)
    } else {
        None
    };
    // SQLite may normalize paths such as /var -> /private/var. Check the
    // active profile even when its spelling differs from SQLite's.
    let saved = if book.is_some()
        && let (Some(db_path), Some(profile)) = (db.path().map(Path::new), location())
        && (db_path == profile || profile.canonicalize().ok().as_deref() == Some(db_path))
    {
        Some(jobs::Targets::load().map_err(|(_, message)| message)?)
    } else {
        None
    };
    snapshot(db, opt, now, writer, book.as_ref(), saved.as_ref(), None)
        .map_err(|_| "Cannot query history. Check that the database is readable and retry.")
}

fn snapshot(
    db: &Connection,
    opt: &Options,
    now: i64,
    writer: bool,
    book: Option<&leases::Book>,
    targets: Option<&jobs::Targets>,
    cached: Option<&jobs::Preflight>,
) -> rusqlite::Result<Value> {
    let as_of = now;
    let now = opt.until.unwrap_or(now);
    let from = now - opt.since;
    let mut out = json!({"schema_version":1,"command":opt.action.name(),"as_of_ms":as_of,"writer_active":writer});
    if opt.action.analysis() {
        findings::populate(&mut out, db, opt, now)?;
        return Ok(out);
    }
    if let Some(previous) = cached {
        out["window"] = previous.window.clone();
    } else if opt.action != Action::Now {
        out["window"] = json!({"start_ms":from,"end_ms":now,"seconds":opt.since/1000});
    }
    let last_run: i64 = db.query_row("SELECT coalesce(max(id),0) FROM runs", [], |r| r.get(0))?;
    if opt.action == Action::Runs {
        let mut runs = rows(db, RUNS, params![from, now])?;
        for r in &mut runs {
            r["state"] = json!(if !r["ended_ms"].is_null() {
                "closed"
            } else if writer && r["run"].as_i64() == Some(last_run) {
                "active"
            } else {
                "interrupted"
            });
        }
        out["runs"] = Value::Array(runs);
        return Ok(out);
    }
    let mut hosts = vec![];
    // The same program keeps one alias on every host in a private report.
    let mut aliases = HashMap::<String, usize>::new();
    let mut aggregate = summary::History::default();
    for mut current in rows(db, HOSTS, [])? {
        let id = current["id"].as_i64().unwrap_or_default();
        let (name, nested) = if let Some(targets) = targets {
            let Some(dest) = targets.get(&jobs::key(db, id)?) else {
                continue;
            };
            (dest.name.as_str(), dest.nested || current["nested"] == 1)
        } else {
            (
                current["name"].as_str().unwrap_or_default(),
                current["nested"] == 1,
            )
        };
        if let Some(filter) = &opt.host
            && !super::matches_host(filter, id, name)
        {
            continue;
        }
        let mut entry = json!({"id":id,"name":if opt.private{format!("Host {id}")}else{name.into()},"platform":current["platform"]});
        entry["nested"] = json!(nested);
        if opt.action == Action::Place && nested && opt.host.is_none() {
            continue;
        }
        if opt.action == Action::Place && nested {
            out["guest"] = true.into();
            // Only `place` can list explicitly requested nested machines.
            // They have no preflight data because they cannot be reserved.
            if cached.is_some() {
                continue;
            }
        }
        if !opt.private {
            entry["processor"] = current["model"].take();
        }
        if matches!(opt.action, Action::Now | Action::Load | Action::Place) {
            let age = now.saturating_sub(current["at_ms"].as_i64().unwrap_or_default());
            let limit = 6_000 + current["period_ms"].as_i64().unwrap_or(5000) * 2;
            let same_run = writer
                && current["ended_ms"].is_null()
                && current["run"].as_i64() == Some(last_run);
            let fresh = same_run && current["state"] == "live" && (0..=limit).contains(&age);
            if opt.action == Action::Place && !fresh {
                continue;
            }
            if !same_run {
                current["state"] = json!("historical");
            } else if !fresh && current["state"] == "live" {
                current["state"] = json!("stale");
            }
            current["fresh"] = json!(fresh);
            current["age_seconds"] = json!(age as f64 / 1000.);
            let spare = current["cpu_pct"]
                .as_f64()
                .zip(current["cpus"].as_f64())
                .map(|(load, cores)| ((100. - load) * cores * 10.).floor() / 1000.);
            current["spare_cores"] = json!(spare);
            if let Some(map) = current.as_object_mut() {
                for key in ["name", "id", "platform", "model", "ended_ms", "nested"] {
                    map.remove(key);
                }
            }
            entry["latest"] = current;
        }
        if opt.action == Action::Sessions {
            let mut sessions = rows(db, SESSIONS, params![id, from, now])?;
            if sessions.is_empty() {
                continue;
            }
            for s in &mut sessions {
                s["nested"] = json!(s["nested"] == 1);
                if s["reason"].is_null() {
                    s["reason"] = json!(if writer && s["run"] == last_run {
                        "active"
                    } else {
                        "interrupted"
                    });
                }
            }
            entry["sessions"] = Value::Array(sessions);
        } else if opt.action == Action::Top {
            let mut top = rows(db, TOP, params![id, from, now])?;
            if top.is_empty() {
                continue;
            }
            if opt.private {
                for t in &mut top {
                    let next = aliases.len() + 1;
                    let name = t["name"].as_str().unwrap_or_default().to_owned();
                    let n = *aliases.entry(name).or_insert(next);
                    t["name"] = json!(format!("Process {n}"));
                }
            }
            entry["processes"] = Value::Array(top);
        } else if opt.action != Action::Now {
            let width = if opt.action == Action::Report {
                opt.width
            } else {
                0
            };
            let select = |guests: bool| {
                rows(
                    db,
                    include_str!("load.sql"),
                    params![id, from, now, width, guests],
                )
            };
            // A machine's older nested sessions cannot supply the recent
            // coverage needed to place work on a standalone host.
            let mut load = if let Some(cache) = cached {
                let Some(load) = cache.load(db, id, &entry["latest"])? else {
                    // Only an eligible host can have changed identity during preflight.
                    if cache.considered(id) {
                        out["retry"] = true.into();
                    }
                    continue;
                };
                vec![load]
            } else {
                select(opt.action != Action::Place || nested)?
            };
            if opt.action != Action::Place && load.iter().any(|r| r["all_nested"] == 0) {
                if load.iter().any(|r| r["any_nested"] == 1) {
                    aggregate.add(&select(false)?, width > 0);
                } else {
                    aggregate.add(&load, width > 0);
                }
            }
            for row in &mut load {
                if let Some(stats) = row.as_object_mut() {
                    stats.remove("all_nested");
                    stats.remove("any_nested");
                }
            }
            if opt.action == Action::Report {
                if load.is_empty() {
                    continue;
                }
                entry["buckets"] = Value::Array(load);
            } else {
                if load.is_empty() && entry["latest"]["fresh"] != true {
                    continue;
                }
                entry["load"] = load.pop().unwrap_or_default();
                if opt.action == Action::Place {
                    let held = if let Some(book) = book.filter(|b| !b.list().is_empty()) {
                        book.holds(&jobs::key(db, id)?)
                    } else {
                        leases::Holds::default()
                    };
                    if held.total != [0.; 3] {
                        let amounts =
                            |v: [f64; 3]| json!({"cores":v[0],"ram_gib":v[1],"disk_gib":v[2]});
                        entry["reserved"] = amounts(held.total);
                        entry["reserved"]["pending"] = amounts(held.pending);
                    }
                    let Some(free) = placement(&entry, opt, &held) else {
                        continue;
                    };
                    entry["spare_cores"] = json!(free.cores);
                    entry["available_ram_gib"] = json!(free.ram);
                    entry["free_disk_gib"] = json!(free.disk);
                }
            }
        }
        hosts.push(entry);
    }
    if opt.action == Action::Place {
        hosts.sort_by(|a, b| {
            b["spare_cores"]
                .as_f64()
                .partial_cmp(&a["spare_cores"].as_f64())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        out["requirements"] = opt.requirements();
    }
    if opt.action == Action::Report {
        out["bucket_seconds"] = json!(opt.width / 1000);
    }
    if matches!(opt.action, Action::Report | Action::Load) {
        aggregate.finish(&mut out, opt.action == Action::Report);
    }
    if matches!(opt.action, Action::Now | Action::Load) {
        out["swarm_latest"] = summary::now(&hosts);
    }
    out["hosts"] = Value::Array(hosts);
    Ok(out)
}

const GIB: f64 = 1_073_741_824.;

struct Headroom {
    cores: f64,
    ram: Option<f64>,
    disk: Option<f64>,
}

fn placement(entry: &Value, opt: &Options, held: &leases::Holds) -> Option<Headroom> {
    let live = &entry["latest"];
    let load = &entry["load"];
    let required_seconds = opt.since as f64 / 1000. * opt.coverage / 100.;
    if live["fresh"] != true || load["cpu_observed_s"].as_f64()? < required_seconds {
        return None;
    }
    let spare = held.available(
        0,
        live["spare_cores"]
            .as_f64()?
            .min(load["avg_spare_cores"].as_f64()?),
        live["cpus"].as_f64(),
    );
    if spare < opt.need[0] {
        return None;
    }
    let mut free = Headroom {
        cores: spare,
        ram: None,
        disk: None,
    };
    for (i, slot, current, minimum, total, covered) in [
        (
            1,
            &mut free.ram,
            "available_ram_bytes",
            "min_available_ram_bytes",
            "total_ram_bytes",
            "ram_observed_s",
        ),
        (
            2,
            &mut free.disk,
            "free_disk_bytes",
            "min_free_disk_bytes",
            "total_disk_bytes",
            "space_observed_s",
        ),
    ] {
        if let (Some(current), Some(minimum), Some(seconds)) = (
            live[current].as_f64(),
            load[minimum].as_f64(),
            load[covered].as_f64(),
        ) && seconds >= required_seconds
        {
            *slot = Some(held.available(
                i,
                current.min(minimum) / GIB,
                live[total].as_f64().map(|n| n / GIB),
            ));
        }
        if slot.unwrap_or_default() < opt.need[i] {
            return None;
        }
    }
    Some(free)
}

pub(super) fn result(args: &[String], path: Option<&Path>, now: i64) -> (i32, String) {
    let json = args.iter().any(|arg| arg == "--json");
    let error = |code: i32, message: &str| {
        (
            code,
            if json {
                json!({"schema_version":1,"error":message,"exit_code":code}).to_string()
            } else {
                message.to_string()
            },
        )
    };
    if args.first().is_some_and(|v| v == "help")
        || args.iter().any(|v| matches!(v.as_str(), "--help" | "-h"))
    {
        return (0, USAGE.to_string());
    }
    if let Some(result) = jobs::command(args, path, now) {
        return result.unwrap_or_else(|(code, message)| error(code, message));
    }
    let opt = match Options::parse(args, now) {
        Ok(opt) => opt,
        Err(e) => return error(1, e),
    };
    let Some(path) = path else {
        return error(3, "WinRes history folder is unavailable.");
    };
    if matches!(path.try_exists(), Ok(false)) {
        return error(3, super::analysis::NO_HISTORY);
    }
    let db = match store::reader(path) {
        Ok(db) => db,
        Err(store::Fault::Schema) => {
            return error(
                4,
                "Unknown WinRes history schema. Check the installed version.",
            );
        }
        Err(_) => {
            return error(
                3,
                "Cannot read history. Open WinRes, check Settings → History and let it sample.",
            );
        }
    };
    let data = match query(&db, &opt, now, active(path)) {
        Ok(data) => data,
        Err(message) => return error(3, message),
    };
    let empty = data
        .get("hosts")
        .or_else(|| data.get("runs"))
        .and_then(Value::as_array)
        .is_none_or(|v| v.is_empty())
        || (opt.action == Action::Apps && data["apps"].as_array().is_none_or(Vec::is_empty));
    let text = if opt.json {
        data.to_string()
    } else if empty && !opt.action.analysis() {
        if opt.action == Action::Place {
            "No fresh hosts match the capacity requirements.".to_owned()
        } else {
            "No recorded observations match this query.".to_owned()
        }
    } else {
        human(&data)
    };
    (if empty { 2 } else { 0 }, text)
}

pub fn command() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    let flag = args.next()?;
    match flag.to_str()? {
        "swarm" => {}
        "--help" | "-h" | "help" => {
            println!("{USAGE}");
            return Some(0);
        }
        "--version" | "-V" => {
            println!("WinRes {}", env!("CARGO_PKG_VERSION"));
            return Some(0);
        }
        v if !v.starts_with('-') => {
            eprintln!("Unknown command. Run winres --help.");
            return Some(1);
        }
        _ => return None,
    }
    let values = args
        .map(|a| a.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let (code, text) = crate::swarm::fleets::cli::command(&values)
        .or_else(|| crate::swarm::config::cli::command(&values))
        .unwrap_or_else(|| result(&values, location().as_deref(), utc()));
    if code > 0 && !values.iter().any(|a| a == "--json") {
        let _ = writeln!(std::io::stderr(), "{text}");
    } else {
        let _ = writeln!(std::io::stdout(), "{text}");
    }
    Some(code)
}

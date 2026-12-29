//! Cooperative scheduling. Only explicit lifecycle commands write the board.
//! These commands never run jobs, initiate SSH or alter measurements.
use super::{
    Connection, Options, Path, Value, active, json,
    leases::{Book, Job, Lease, Started},
    location,
    output::stamp,
    snapshot, store, utc,
};
use crate::{
    agent_data::valid_label,
    swarm::config::{self, Source},
};
use std::{collections::HashMap, fmt::Write as _};

mod duration;
#[cfg(test)]
mod tests;

type Failure = (i32, &'static str);
const READ: Failure = (
    3,
    "Cannot read saved Swarm data. Check Settings → History and retry.",
);
const SYNTAX: Failure = (1, "Check the job arguments. Run winres swarm --help.");

pub(super) fn key(db: &Connection, id: i64) -> rusqlite::Result<[u8; 32]> {
    db.query_row("SELECT token FROM hosts WHERE id=?1", [id], |row| {
        row.get(0)
    })
}

// A saved label can change between two recorder batches. Only the
// current configuration may name a destination for live placement.
pub(super) struct Destination {
    pub name: String,
    pub nested: bool,
    target: String,
    source: &'static str,
}

pub(super) struct Targets(HashMap<[u8; 32], Destination>);

impl Targets {
    pub fn load() -> Result<Self, Failure> {
        let hosts = config::load().map_err(|s| (3, s))?;
        let mut targets = HashMap::from([(
            store::token("local"),
            Destination {
                name: "This PC".into(),
                nested: false,
                target: "local".into(),
                source: "local",
            },
        )]);
        for host in &hosts {
            let dest = Destination {
                name: host.name().into(),
                nested: host.nested_in(hosts.iter()),
                target: host.address().into(),
                source: match host.source {
                    Source::Auto => "ssh",
                    Source::WindowsWsl => "windows-wsl",
                },
            };
            targets.insert(store::token(&host.history_key()), dest);
        }
        Ok(Self(targets))
    }

    pub fn get(&self, key: &[u8; 32]) -> Option<&Destination> {
        self.0.get(key)
    }
}

fn identify(db: &Connection, who: &str, targets: &Targets) -> Result<Option<i64>, Failure> {
    let mut stmt = db.prepare("SELECT id,token FROM hosts").map_err(|_| READ)?;
    let mut rows = stmt.query([]).map_err(|_| READ)?;
    let mut found = None;
    while let Some(row) = rows.next().map_err(|_| READ)? {
        let id: i64 = row.get(0).map_err(|_| READ)?;
        let token = row.get(1).map_err(|_| READ)?;
        let Some(destination) = targets.get(&token) else {
            continue;
        };
        if super::super::matches_host(who, id, &destination.name) && found.replace(id).is_some() {
            return Err((1, "Ambiguous host. Choose its #ID."));
        }
    }
    Ok(found)
}

fn history(path: &Path) -> Result<Connection, Failure> {
    store::reader(path).map_err(|e| match e {
        store::Fault::Schema => (4, "Unknown WinRes history format."),
        _ => READ,
    })
}

struct Request<'a> {
    verb: &'a str,
    id: Option<&'a str>,
    job: Option<Job>,
    duration: Option<usize>,
    process: Option<&'a str>,
    command_hint: Option<&'a str>,
    ssh_link: Option<&'a str>,
    pid: Option<u32>,
    clear_inactive: bool,
    opt: Options,
}

impl<'a> Request<'a> {
    fn parse(args: &'a [String], now: i64) -> Result<Self, Failure> {
        let verb = args[0].as_str();
        let mut id = None;
        let mut duration = None;
        let mut process = None;
        let mut command_hint = None;
        let mut ssh_link = None;
        let mut pid = None;
        let mut clear_inactive = false;
        let mut fields = [None; 4];
        let creating = matches!(verb, "resolve" | "reserve");
        let mut placement = vec!["place".to_owned()];
        let mut args = args[1..].iter().map(String::as_str);
        while let Some(flag) = args.next() {
            let mut value = || {
                args.next()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or(SYNTAX)
            };
            match flag {
                "--json" | "--private" => placement.push(flag.to_owned()),
                "--clear-inactive" if verb == "board" && !clear_inactive => clear_inactive = true,
                "--duration" if creating && duration.is_none() => {
                    let time = super::options::interval(value()?)
                        .filter(|&n| n <= 7 * super::DAY)
                        .ok_or((1, "Choose a duration from 1m through 7d."))?;
                    duration = Some((time / super::MINUTE) as usize);
                }
                "--agent" | "--session" | "--task" | "--why"
                    if matches!(verb, "reserve" | "start") =>
                {
                    let idx = match flag {
                        "--agent" => 0,
                        "--session" => 1,
                        "--task" => 2,
                        _ => 3,
                    };
                    if fields[idx].replace(value()?).is_some() {
                        return Err(SYNTAX);
                    }
                }
                "--process" if verb == "start" && process.is_none() => process = Some(value()?),
                "--ssh-link" if verb == "start" && ssh_link.is_none() => ssh_link = Some(value()?),
                "--command-hint" if verb == "start" && command_hint.is_none() => {
                    command_hint = Some(value()?)
                }
                "--pid" if verb == "start" && pid.is_none() => {
                    pid = Some(
                        value()?
                            .parse::<u32>()
                            .ok()
                            .filter(|&n| n > 0)
                            .ok_or(SYNTAX)?,
                    )
                }
                "--host"
                    if (creating || verb == "start")
                        && !placement.iter().any(|x| x == "--host") =>
                {
                    placement.extend([flag.to_owned(), value()?.to_owned()])
                }
                "--cores" | "--ram-gib" | "--disk-gib" | "--since" | "--min-coverage"
                | "--profile"
                    if creating =>
                {
                    placement.extend([flag.to_owned(), value()?.to_owned()]);
                }
                s if matches!(verb, "start" | "renew" | "finish")
                    && id.is_none()
                    && s.len() == 32
                    && s.bytes().all(|b| b.is_ascii_hexdigit()) =>
                {
                    id = Some(s)
                }
                _ => return Err(SYNTAX),
            }
        }

        if creating && !placement.iter().any(|f| f == "--min-coverage") {
            placement.extend(["--min-coverage".into(), "80".into()]);
        }
        let opt = Options::parse(&placement, now).map_err(|e| (1, e))?;
        if creating && opt.need == [0.; 3] {
            return Err((
                1,
                "Request a workload profile or positive CPU, RAM or disk amount.",
            ));
        }
        if verb == "resolve" && duration.is_none() {
            return Err((
                1,
                "Provide --duration, for example 20h. Use place for current capacity.",
            ));
        }
        let logging = verb == "start" && id.is_none();
        if verb == "start" && (process.is_none() || logging != opt.host.is_some()) {
            return Err((
                1,
                "Use start ID --process NAME or start --host NAME with process and job details.",
            ));
        }
        if let Some(token) = ssh_link
            && (pid.is_none() || !crate::process::tree::valid_link(token))
        {
            return Err((
                1,
                "Use --pid with a non-secret --ssh-link of 1–48 letters, digits, dots, dashes or underscores.",
            ));
        }
        if let Some(token) = command_hint
            && (pid.is_none()
                || !crate::process::activity::valid_command(process.ok_or(SYNTAX)?, token))
        {
            return Err((
                1,
                "Use --pid with a recognized --command-hint for this executable. Omit paths and arguments.",
            ));
        }
        if matches!(verb, "renew" | "finish") && id.is_none() {
            return Err((1, "Provide an active job ID from winres swarm board."));
        }
        if fields
            .iter()
            .flatten()
            .chain(process.iter())
            .any(|s| !valid_label(s))
        {
            return Err((1, "Use short plain labels up to 120 characters."));
        }
        let job = if verb == "reserve" || logging {
            let [Some(agent), Some(session), Some(task), Some(why)] = fields else {
                return Err((
                    1,
                    "Provide --agent, --session, --task and --why. Use labels without secrets.",
                ));
            };
            Some(Job {
                agent: agent.into(),
                session: session.into(),
                task: task.into(),
                why: why.into(),
                duration_minutes: duration,
            })
        } else {
            if fields.iter().any(Option::is_some) {
                return Err(SYNTAX);
            }
            None
        };
        Ok(Self {
            verb,
            id,
            job,
            duration,
            process,
            command_hint,
            ssh_link,
            pid,
            clear_inactive,
            opt,
        })
    }
}

// Never attach an agent to a sampled PID by name, or infer process exit.
fn entry(l: &Lease, private: bool, targets: Option<&Targets>) -> Value {
    let state = if l.finished_ms.is_some() {
        "finished"
    } else if !l.active() {
        "unconfirmed"
    } else if l.started_ms.is_some() {
        "started"
    } else {
        "reserved"
    };
    let [cores, ram, disk] = l.need;
    let mut row = json!({"state":state,"host_id_at_claim":l.host_id,"created_ms":l.created_ms,"started_ms":l.started_ms,"updated_ms":l.updated_ms,"expires_ms":l.expires_ms,"finished_ms":l.finished_ms,
        "cores":cores,"ram_gib":ram,"disk_gib":disk});
    if !private {
        row["id"] = json!(l.id);
        row["job"] = json!(l.job);
        row["process"] = json!(l.process);
        row["pid"] = json!(l.pid);
        if let Some(label) = &l.ssh_link {
            row["ssh_link"] = json!(label);
        }
        if let Some(token) = &l.command_hint {
            row["command_hint"] = json!(token);
            row["activity"] = json!(
                crate::process::activity::classify(
                    l.process.as_deref().unwrap_or_default(),
                    Some(token)
                )
                .map(|a| a.label())
            );
        }
        if let Some(target) = targets.and_then(|t| t.get(l.key())) {
            row["host"] = json!(target.name);
        }
    }
    row
}

fn board(book: &Book, private: bool) -> Vec<Value> {
    let targets = if !private && !book.list().is_empty() {
        Targets::load().ok()
    } else {
        None
    };
    book.list()
        .iter()
        .map(|l| entry(l, private, targets.as_ref()))
        .collect()
}

pub(crate) fn read_board(private: bool) -> Result<Vec<Value>, &'static str> {
    let path = location().ok_or(READ.1)?;
    let now = utc();
    Ok(board(&Book::open(&path, now, false)?, private))
}

// The desktop can group declarations by agent and session. Use the same
// destination key as placement, never a mutable label or recorder slot.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct TreeJob {
    pub id: String,
    pub host: [u8; 32],
    pub pid: u32,
    pub name: String,
    pub started_ms: i64,
    pub task: String,
    pub command_hint: Option<String>,
    pub ssh_link: Option<String>,
    pub launcher: crate::process::tree::Launcher,
}

pub(crate) fn tree_host(key: &str) -> [u8; 32] {
    store::token(key)
}

pub(crate) fn tree_jobs() -> Result<Vec<TreeJob>, &'static str> {
    let path = location().ok_or(READ.1)?;
    let book = Book::open(&path, utc(), false)?;
    Ok(active_launchers(&book))
}

pub(super) fn active_launchers(book: &Book) -> Vec<TreeJob> {
    book.list()
        .iter()
        .filter(|l| l.active())
        .filter_map(|l| {
            Some(TreeJob {
                id: l.id.clone(),
                host: *l.key(),
                pid: l.pid?,
                name: l.process.clone()?,
                started_ms: l.started_ms?,
                task: l.job.task.clone(),
                command_hint: l.command_hint.clone(),
                ssh_link: l.ssh_link.clone(),
                launcher: crate::process::tree::Launcher {
                    agent: l.job.agent.clone(),
                    session: l.job.session.clone(),
                },
            })
        })
        .collect()
}

pub(super) fn command(
    args: &[String],
    path: Option<&Path>,
    now: i64,
) -> Option<Result<(i32, String), Failure>> {
    if !matches!(
        args.first()?.as_str(),
        "resolve" | "reserve" | "board" | "start" | "renew" | "finish"
    ) {
        return None;
    }
    Some(Request::parse(args, now).and_then(|request| {
        let opt_json = request.opt.json;
        let (code, data) = run(request, path.ok_or(READ)?, now)?;
        Ok((
            code,
            if opt_json {
                data.to_string()
            } else {
                human(&data)
            },
        ))
    }))
}

// The historical scan can cover thirty days. A check-in or finish must
// never have to wait for it. Include the host's first observation so a
// cleared archive cannot reuse evidence from an earlier generation.
pub(super) struct Preflight {
    pub window: Value,
    hosts: HashMap<i64, Prior>,
}

struct Prior {
    key: [u8; 32],
    generation: i64,
    session: Value,
    load: Value,
    history: Option<duration::Evidence>,
}

impl Preflight {
    pub fn considered(&self, id: i64) -> bool {
        self.hosts.contains_key(&id)
    }

    pub fn load(
        &self,
        db: &Connection,
        id: i64,
        latest: &Value,
    ) -> rusqlite::Result<Option<Value>> {
        let Some(previous) = self.hosts.get(&id) else {
            return Ok(None);
        };
        if previous.key != key(db, id)?
            || previous.generation != generation(db, id)?
            || previous.session != latest["session"]
        {
            return Ok(None);
        }
        Ok(Some(previous.load.clone()))
    }
}

fn generation(db: &Connection, id: i64) -> rusqlite::Result<i64> {
    db.query_row("SELECT first_ms FROM hosts WHERE id=?1", [id], |row| {
        row.get(0)
    })
}

fn trials(
    db: &Connection,
    id: i64,
    now: i64,
    need: [f64; 3],
    minutes: usize,
) -> Result<duration::Evidence, Failure> {
    let history = super::analysis::fit_history(db, id, now, need).map_err(|_| READ)?;
    Ok(duration::Evidence::count(&history, minutes))
}

fn preflight(path: &Path, now: i64, req: &Request<'_>) -> Result<Preflight, Failure> {
    let db = history(path)?;
    let targets = Targets::load()?;
    let opt = &req.opt;
    let mut placement =
        snapshot(&db, opt, now, active(path), None, Some(&targets), None).map_err(|_| READ)?;
    let mut hosts = HashMap::new();
    for h in placement["hosts"].as_array_mut().into_iter().flatten() {
        let id = h["id"].as_i64().ok_or(READ)?;
        if h["nested"] == true {
            continue;
        }
        hosts.insert(
            id,
            Prior {
                key: key(&db, id).map_err(|_| READ)?,
                generation: generation(&db, id).map_err(|_| READ)?,
                session: h["latest"]["session"].take(),
                load: h["load"].take(),
                history: req
                    .duration
                    .map(|minutes| trials(&db, id, now, opt.need, minutes))
                    .transpose()?,
            },
        );
    }
    Ok(Preflight {
        window: placement["window"].take(),
        hosts,
    })
}

fn run(req: Request<'_>, path: &Path, now: i64) -> Result<(i32, Value), Failure> {
    let private = req.opt.private;
    let cache = (req.verb == "reserve")
        .then(|| preflight(path, now, &req))
        .transpose()?;
    let mut book = if matches!(req.verb, "board" | "resolve") && !req.clear_inactive {
        Book::open(path, now, false)
    } else {
        Book::edit(path)
    }
    .map_err(|s| (3, s))?;
    let mut out = json!({"schema_version":1,"command":req.verb,"as_of_ms":book.now});
    if req.duration.is_some() {
        out["history_end_ms"] = json!(now.div_euclid(super::MINUTE) * super::MINUTE);
    }
    let started = || -> Result<Started<'_>, Failure> {
        Ok(Started {
            name: req.process.ok_or(SYNTAX)?,
            pid: req.pid,
            command_hint: req.command_hint,
            ssh_link: req.ssh_link,
        })
    };
    let lease = match req.verb {
        "board" => {
            if req.clear_inactive {
                book.clear_inactive().map_err(|s| (3, s))?;
                out["cleared_inactive"] = true.into();
            }
            out["jobs"] = json!(board(&book, private));
            return Ok((0, out));
        }
        "reserve" | "resolve" => {
            // Keep the expensive recent and duration queries out of the
            // lock. Recheck current measurements, identity, session,
            // user configuration and all active claims before committing.
            let db = history(path)?;
            let saved = Targets::load()?;
            let selected = resolve(
                &db,
                &req,
                &book,
                &saved,
                cache.as_ref(),
                active(path),
                &mut out,
            )?;
            let Some((id, token)) = selected else {
                return Ok((2, out));
            };
            let Some(job) = req.job else {
                return Ok((0, out));
            };
            // Seed the first claim from the same live and recent minima
            // used for placement. A brief surplus cannot raise the budget.
            let free = [
                out["selected"]["available_ram_gib"].as_f64(),
                out["selected"]["free_disk_gib"].as_f64(),
            ];
            book.reserve(token, id, req.opt.need, free, job)
                .map_err(|s| (3, s))?
        }
        "start" if req.id.is_none() => {
            let db = history(path)?;
            let who = req.opt.host.as_ref().ok_or(SYNTAX)?;
            let id = identify(&db, who, &Targets::load()?)?
                .ok_or((2, "Unknown host. Check winres swarm now."))?;
            let token = key(&db, id).map_err(|_| READ)?;
            book.record(token, id, req.job.ok_or(SYNTAX)?, started()?)
                .map_err(|s| (3, s))?
        }
        _ => {
            let id = req.id.ok_or(SYNTAX)?;
            match req.verb {
                "start" => book.start(id, started()?),
                "renew" => book.renew(id),
                _ => book.finish(id),
            }
            .map_err(|s| (3, s))?
            .ok_or((
                2,
                "No matching job for this transition. Check winres swarm board.",
            ))?
        }
    };
    out["job_id"] = json!(lease.id);
    out["entry"] = entry(&lease, private, None);
    Ok((0, out))
}

type Selected = Option<(i64, [u8; 32])>;

fn resolve(
    db: &Connection,
    req: &Request<'_>,
    book: &Book,
    saved: &Targets,
    cache: Option<&Preflight>,
    writer: bool,
    out: &mut Value,
) -> Result<Selected, Failure> {
    let opt = &req.opt;
    let now = book.now;
    let wanted = opt
        .host
        .as_deref()
        .map(|who| identify(db, who, saved))
        .transpose()?
        .flatten();
    let mut placement =
        snapshot(db, opt, now, writer, Some(book), Some(saved), cache).map_err(|_| READ)?;
    out["requirements"] = opt.requirements();
    out["recent_window"] = placement["window"].take();
    out["duration_minutes"] = json!(req.duration);
    let mut candidates = vec![];
    // Only current config determines destinations. Display names, historical
    // labels and numeric slots must never be treated as SSH endpoints.
    for h in placement["hosts"].as_array().into_iter().flatten() {
        if h["nested"] == true {
            continue;
        }
        let id = h["id"].as_i64().ok_or(READ)?;
        if wanted.is_some_and(|w| w != id) {
            continue;
        }
        let token = key(db, id).map_err(|_| READ)?;
        let Some(dest) = saved.get(&token) else {
            continue;
        };
        let (target, source) = (&dest.target, dest.source);
        let mut item = json!({"id":id,"name":h["name"],"platform":h["platform"],"source":source,
            "spare_cores":h["spare_cores"],"available_ram_gib":h["available_ram_gib"],
            "free_disk_gib":h["free_disk_gib"],"reserved":h["reserved"]});
        if !opt.private {
            item["target"] = json!(target);
        }
        let (verdict, rank) = if let Some(duration) = req.duration {
            let evidence = if let Some(cache) = cache {
                cache.hosts.get(&id).and_then(|p| p.history).ok_or(READ)?
            } else {
                trials(db, id, now, opt.need, duration)?
            };
            item["history"] = json!(evidence);
            (evidence.verdict(), evidence.rank())
        } else {
            ("match", 0.)
        };
        item["verdict"] = json!(verdict);
        candidates.push((verdict == "match", rank, id, token, item));
    }
    // Stable sort preserves live placement's headroom order for equal support.
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)));
    let selected = candidates.first().filter(|v| v.0);
    out["selected"] = selected.map_or(Value::Null, |v| v.4.clone());
    let result = selected.map(|v| (v.2, v.3));
    out["candidates"] = Value::Array(candidates.into_iter().map(|v| v.4).collect());
    if result.is_none() {
        out["reason"] = json!(if placement["guest"] == true && wanted.is_some() {
            "A nested guest cannot be a job destination. Choose a non-nested host."
        } else if placement["retry"] == true {
            "A host or its recording session changed during placement. Retry with a fresh snapshot."
        } else if opt.host.is_some() && wanted.is_none() {
            "Unknown current host. Check winres swarm hosts and winres swarm now."
        } else if out["candidates"].as_array().is_none_or(Vec::is_empty) {
            "No fresh non-nested host meets the requested resources after active reservations."
        } else {
            "No host has three assessed windows and sustained fit in at least 80% of all full windows."
        });
    }
    Ok(result)
}

fn human(data: &Value) -> String {
    let mut s = String::new();
    if let Some(reason) = data["reason"].as_str() {
        let _ = writeln!(s, "{reason}");
    }
    if let Some(list) = data["candidates"].as_array() {
        if let Some(m) = data["duration_minutes"].as_u64() {
            let _ = writeln!(
                s,
                "Historical fit · {m}-minute windows · no guarantee of future capacity"
            );
        }
        for h in list {
            let mark = if data["selected"]["id"] == h["id"] {
                "Selected"
            } else {
                "Candidate"
            };
            let target = h["target"]
                .as_str()
                .or_else(|| h["name"].as_str())
                .unwrap_or("");
            let _ = write!(
                s,
                "{mark}   #{} {target}   {}   {:.2} spare CPUs",
                h["id"],
                h["source"].as_str().unwrap_or(""),
                h["spare_cores"].as_f64().unwrap_or_default()
            );
            for (key, label) in [("available_ram_gib", "RAM"), ("free_disk_gib", "disk")] {
                if let Some(n) = h[key].as_f64() {
                    let _ = write!(s, "   {n:.2} GiB {label}");
                }
            }
            let _ = write!(s, "   {}", h["verdict"].as_str().unwrap_or(""));
            if let Some(e) = h.get("history") {
                if let Some(pct) = e["matched_pct"].as_f64() {
                    let _ = write!(s, "   {pct:.1}% fit");
                }
                let _ = write!(
                    s,
                    "   {} matched, {} failed, {} unknown   longest fit {} min",
                    e["matched"], e["failed"], e["unknown"], e["longest_fit_minutes"]
                );
            }
            s.push('\n');
        }
    }
    if let Some(id) = data["job_id"].as_str() {
        let _ = writeln!(s, "Job {id}");
        if data["entry"]["finished_ms"].is_null() {
            let holds = ["cores", "ram_gib", "disk_gib"]
                .iter()
                .any(|key| data["entry"][key].as_f64().is_some_and(|n| n > 0.));
            let expires = stamp(data["entry"]["expires_ms"].as_i64().unwrap_or_default());
            let _ = if holds {
                writeln!(s, "Renew every 45s. Expires {expires}. Finish to release.")
            } else {
                writeln!(
                    s,
                    "Log only. Finish when done. Expires {expires} unless renewed."
                )
            };
        } else {
            s.push_str("Finished. Any capacity hold was released.");
        }
    }
    if let Some(rows) = data["jobs"].as_array() {
        s.push_str("Agent board · self-reported jobs · unconfirmed jobs may still be running\n");
        if rows.is_empty() {
            s.push_str("No recent jobs.");
        }
        for j in rows {
            let _ = writeln!(
                s,
                "{}   #{} {}   {}   last update {}   {} CPUs / {} GiB RAM / {} GiB disk",
                j["state"].as_str().unwrap_or(""),
                j["host_id_at_claim"],
                j["host"].as_str().unwrap_or(""),
                j["id"].as_str().unwrap_or(""),
                stamp(j["updated_ms"].as_i64().unwrap_or_default()),
                j["cores"],
                j["ram_gib"],
                j["disk_gib"]
            );
            if let Some(job) = j.get("job") {
                let _ = writeln!(
                    s,
                    "  {} · session {} · {} · {}",
                    job["agent"].as_str().unwrap_or(""),
                    job["session"].as_str().unwrap_or(""),
                    job["task"].as_str().unwrap_or(""),
                    job["why"].as_str().unwrap_or("")
                );
            }
            if let Some(minutes) = j["job"]["duration_minutes"].as_u64() {
                let _ = writeln!(
                    s,
                    "  Requested duration {}",
                    super::findings::duration(minutes as usize)
                );
            }
            if let Some(name) = j["process"].as_str() {
                let _ = writeln!(
                    s,
                    "  {name}   reported PID {}   started {}",
                    j["pid"]
                        .as_u64()
                        .map_or_else(|| "—".into(), |n| n.to_string()),
                    stamp(j["started_ms"].as_i64().unwrap_or_default())
                );
            }
        }
    }
    s.trim_end().to_owned()
}

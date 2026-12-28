//! Compact views of the same closed-minute report used by Swarm Replay.
//! Keep its per-chart bins out of agent responses.
use super::analysis::{Detail, Event, Kind, Report, Usage};
use super::{Action, Connection, MINUTE, Options, Value, analysis, json, output::stamp};
use std::fmt::Write;

fn host_name(report: &Report, id: i64) -> &str {
    report
        .hosts
        .iter()
        .find(|h| h.id == id)
        .map_or("Unknown host", |h| &h.name)
}

pub(crate) fn duration(minutes: usize) -> String {
    if minutes.is_multiple_of(1440) {
        format!("{}d", minutes / 1440)
    } else if minutes.is_multiple_of(60) {
        format!("{}h", minutes / 60)
    } else {
        format!("{minutes}m")
    }
}

pub(crate) fn recap(report: &Report) -> String {
    let span = duration(report.minutes);
    let Some(v) = report.swarm.avg_cpu_pct else {
        return format!("No measured CPU capacity in the past {span}. Gaps are unknown.");
    };
    let mut line = format!(
        "{span} · Swarm CPU averaged {v:.1}% with {:.0}% CPU coverage.",
        report.swarm.cpu_coverage_pct
    );
    if let Some((name, peak)) = report
        .hosts
        .iter()
        .filter_map(|host| host.summary.peak_cpu_pct.map(|peak| (&host.name, peak)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
    {
        let _ = write!(line, " Highest CPU sample on {name} at {peak:.1}%.");
    }
    line
}

pub(crate) fn efficiency(report: &Report) -> String {
    let span = duration(report.minutes);
    let s = &report.swarm;
    let Some(cpu) = s.avg_cpu_pct else {
        return format!("No measured CPU capacity for {span}. I can’t count gaps as idle.");
    };
    format!(
        "{span} · {cpu:.1}% CPU used. {:.2} busy and {:.2} spare core-hours at {:.0}% CPU coverage.",
        s.busy_core_hours, s.spare_core_hours, s.cpu_coverage_pct
    )
}

pub(crate) fn apps(report: &Report) -> String {
    let span = duration(report.minutes);
    match report.apps.first() {
        Some(app) => format!(
            "{span} · {} appeared most often among saved CPU leaders ({} appearance{} on {} host{}). Short jobs may be missed.",
            app.name,
            app.appearances,
            if app.appearances == 1 { "" } else { "s" },
            app.hosts.len(),
            if app.hosts.len() == 1 { "" } else { "s" },
        ),
        None => format!(
            "No sampled leaders for {span}. Check Load + processes in History. Quiet or brief jobs may be missed."
        ),
    }
}

fn event_line(report: &Report, e: &Event, local: bool) -> String {
    let name = host_name(report, e.host);
    let time = if local {
        format!("{} local", crate::archive::local_stamp(e.at_ms, true))
    } else {
        stamp(e.at_ms)
    };
    let what = match e.kind {
        Kind::CpuJump => {
            let mut label = format!("CPU {:.1}%", e.value);
            if let Some(base) = e.baseline {
                let _ = write!(label, " vs {:.1}% over the prior 5 min", base);
            }
            label
        }
        Kind::DiskPeak if e.value < 1024. => format!("disk peak {:.1} B/s", e.value),
        Kind::DiskPeak if e.value < 1_048_576. => format!("disk peak {:.1} KiB/s", e.value / 1024.),
        Kind::DiskPeak => format!("disk peak {:.2} MiB/s", e.value / 1_048_576.),
    };
    let context = match e.leaders.first() {
        Some(name) => format!("CPU leaders included {name}. Cause unknown."),
        None => "No sampled CPU leaders then.".to_owned(),
    };
    format!("{time} · {name} {what}. {context}")
}

pub(crate) fn strongest(report: &Report, kind: Kind, local: bool) -> String {
    let score = |e: &Event| e.value - e.baseline.unwrap_or_default();
    if let Some(e) = report
        .events
        .iter()
        .filter(|e| e.kind == kind)
        .max_by(|a, b| score(a).total_cmp(&score(b)))
    {
        return event_line(report, e, local);
    }
    let span = duration(report.minutes);
    match kind {
        Kind::CpuJump if report.minutes < 6 => {
            format!("{span} · Choose at least 6m to compare a minute with the previous five.")
        }
        Kind::CpuJump => format!(
            "{span} · No qualifying CPU jump. I need a rise of 20 points over the previous five well-covered minutes."
        ),
        Kind::DiskPeak => {
            format!("{span} · No positive disk rate in a minute with at least 80% disk coverage.")
        }
    }
}

fn usage(s: &Usage) -> Value {
    json!({
        "avg_cpu_pct":s.avg_cpu_pct,
        "cpu_coverage_pct":s.cpu_coverage_pct, "coverage_pct":s.coverage_pct,
        "ram_coverage_pct":s.ram_coverage_pct, "space_coverage_pct":s.space_coverage_pct,
        "disk_coverage_pct":s.disk_coverage_pct,
        "observed_core_hours":s.observed_core_hours, "busy_core_hours":s.busy_core_hours,
        "spare_core_hours":s.spare_core_hours,
    })
}

pub(super) fn populate(
    out: &mut Value,
    db: &Connection,
    opt: &Options,
    now: i64,
) -> rusqlite::Result<()> {
    let cmd = opt.action;
    let detail = if cmd == Action::Efficiency {
        Detail::Load
    } else {
        Detail::WithApps
    };
    let r = analysis::query(
        db,
        now,
        (opt.since / MINUTE) as usize,
        opt.need,
        opt.host.as_deref(),
        detail,
        opt.private,
    )?;
    out["window"] = json!({"start_ms":r.start_ms, "end_ms":r.end_ms, "seconds":opt.since/1000});
    out["swarm"] = usage(&r.swarm);
    out["swarm"]["hosts_contributing"] = r.hosts.len().into();
    out["swarm"]["peak_host_cpu_pct"] = json!(r.swarm.peak_cpu_pct);
    out["hosts"] = Value::Array(r.hosts.iter().map(|h| {
        let mut host = json!({"id":h.id,"name":h.name,"platform":h.platform,"summary":usage(&h.summary)});
        host["summary"]["peak_cpu_pct"] = json!(h.summary.peak_cpu_pct);
        if cmd == Action::Efficiency {
            host["summary"]["fit_minutes"] = h.summary.fit_minutes.into();
            host["summary"]["eligible_minutes"] = h.summary.eligible_minutes.into();
        } else {
            host["summary"]["process_minutes"] = h.summary.process_minutes.into();
        }
        host
    }).collect());
    if cmd == Action::Efficiency {
        out["requirements"] = opt.requirements();
    }
    if cmd != Action::Efficiency {
        out["sampled_leaders_only"] = true.into();
    }
    if matches!(cmd, Action::Apps | Action::Explain) {
        out["apps"] = json!(r.apps);
    }
    if matches!(cmd, Action::Anomalies | Action::Explain) {
        out["events"] = Value::Array(
            r.events
                .iter()
                .filter(|e| cmd == Action::Explain || e.kind == Kind::CpuJump)
                .map(|e| {
                    let mut event = json!(e);
                    event["unit"] = match e.kind {
                        Kind::CpuJump => "host_cpu_pct",
                        Kind::DiskPeak => "bytes_per_second",
                    }
                    .into();
                    event["description"] = event_line(&r, e, false).into();
                    event
                })
                .collect(),
        );
    }
    out["summary"] = if r.hosts.is_empty() {
        "No non-nested hosts with observations in this window.".into()
    } else {
        match cmd {
            Action::Efficiency => efficiency(&r),
            Action::Apps => apps(&r),
            Action::Anomalies => strongest(&r, Kind::CpuJump, false),
            Action::Explain => recap(&r),
            _ => unreachable!(),
        }
    }
    .into();
    Ok(())
}

/// Byte submits a closed set of workload requests. Only these constants
/// and checked counts reach the same placement checks as the CLI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Workload {
    Profile(super::Profile),
    Agents(u16),
}

pub(crate) fn place(target: Workload) -> String {
    let Some(path) = super::location() else {
        return "The WinRes history folder is unavailable.".into();
    };
    let Ok(db) = super::store::reader(&path) else {
        return "I need recent saved load to suggest a host. Check Settings → History.".into();
    };
    placement(&db, target, super::utc(), super::active(&path))
}

fn placement(db: &Connection, target: Workload, now: i64, writer: bool) -> String {
    let (label, need) = match target {
        Workload::Profile(p) => (p.name().to_owned(), p.need()),
        Workload::Agents(n) => (
            format!("{n} agent{}", if n == 1 { "" } else { "s" }),
            [n as f64, 2. * n as f64, 0.],
        ),
    };
    let mut opt = Options::parse(&["place".into()], now).expect("default placement");
    opt.need = need;
    opt.coverage = 80.;
    let data = match super::query(db, &opt, now, writer) {
        Ok(data) => data,
        Err(message) => return message.into(),
    };
    let [cores, ram, disk] = need;
    let mut needs = format!(
        "{cores} core{}, {ram} GiB RAM",
        if cores == 1. { "" } else { "s" }
    );
    if disk > 0. {
        let _ = write!(needs, ", {disk} GiB disk");
    }
    let first = &data["hosts"][0];
    if let Some(name) = first["name"].as_str() {
        let time = crate::archive::local_stamp(now, false);
        format!(
            "{label} · {name} fit {needs} at {time} local and over 15m. Check tools and GPU. No reservation."
        )
    } else {
        format!("{label} · No fresh host fits {needs} with 80% coverage over 15m.")
    }
}

/// Compare two whole UTC days using a single consistent read transaction.
pub(crate) fn yesterday(question: &str) -> String {
    let end = super::utc().div_euclid(super::DAY) * super::DAY;
    let read = || {
        let path = super::location()?;
        let db = super::store::reader(&path).ok()?;
        analysis::query(
            &db,
            end,
            2 * 1440,
            analysis::DEFAULT_NEED,
            None,
            Detail::Load,
            false,
        )
        .ok()
    };
    let Some(report) = read() else {
        return "I can’t read the previous two UTC days. Check Settings → History.".into();
    };
    compare(&report, question)
}

fn compare(report: &Report, question: &str) -> String {
    let mut matches = report.hosts.iter().filter(|h| {
        let label = h.name.to_lowercase();
        !label.is_empty()
            && question.match_indices(&label).any(|(i, _)| {
                !question[..i].ends_with(char::is_alphanumeric)
                    && !question[i + label.len()..].starts_with(char::is_alphanumeric)
            })
    });
    let Some(host) = matches.next() else {
        return "Ask with a saved display name, e.g. “Studio yesterday”. CPU load is recorded. Job speed needs timings.".into();
    };
    if matches.next().is_some() {
        return "More than one host matched. Use the report to compare individual hosts.".into();
    }
    let day = |hours: &[Usage]| {
        let coverage = hours.iter().map(|h| h.cpu_coverage_pct).sum::<f64>() / hours.len() as f64;
        let observed = hours.iter().map(|h| h.observed_core_hours).sum::<f64>();
        let busy = hours.iter().map(|h| h.busy_core_hours).sum::<f64>();
        (coverage >= 80. && observed > 0.).then_some(100. * busy / observed)
    };
    let (before, yesterday) = host.points.split_at(host.points.len() / 2);
    match (day(before), day(yesterday)) {
        (Some(old), Some(new)) => format!(
            "{} averaged {new:.1}% CPU yesterday UTC vs {old:.1}% the day before. Job speed needs timings.",
            host.name
        ),
        _ => format!(
            "{} needs ≥80% CPU coverage on both previous UTC days to compare load. Speed needs job timings.",
            host.name
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{human, query};
    use super::*;

    // One private machine with 15 complete minutes. The last minute jumps
    // from 25% to 55%, with a coincident disk peak.
    const NOW: i64 = 15 * MINUTE;

    fn fixture() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("../schema.sql")).unwrap();
        db.execute_batch("
            INSERT INTO runs VALUES(1,0,900000,NULL,'test',0);
            INSERT INTO hosts VALUES(1,X'AB','Studio','macos','M5',0);
            INSERT INTO sessions VALUES(1,1,1,0,0,900000,NULL,NULL);
            INSERT INTO latest VALUES(1,1,1,'live',900000,5000,10,55,12884901888,17179869184,32212254720,64424509440,10,20,30,40);
            WITH RECURSIVE ticks(t) AS (SELECT 0 UNION ALL SELECT t+60000 FROM ticks WHERE t<840000)
            INSERT INTO load SELECT 1,t,1,60000,t,t+60000,60000,60000,
                CASE WHEN t=840000 THEN 330000 ELSE 150000 END,600000,
                CASE WHEN t=840000 THEN 55 ELSE 25 END,0,
                60000,12884901888*60000,12884901888,17179869184*60000,32212254720,64424509440,60000,
                60000,CASE WHEN t=840000 THEN 62914560 ELSE 0 END,0,60000,0,0,1 FROM ticks;
            INSERT INTO processes SELECT 1,bucket_ms,1,1,'Renderer',1,bucket_ms+15000,20,20,1048576 FROM load;
        ").unwrap();
        db
    }

    fn query_at(db: &Connection, cmd: &str) -> Value {
        let args = cmd.split_whitespace().map(String::from).collect::<Vec<_>>();
        let opt = Options::parse(&args, NOW).unwrap();
        query(db, &opt, NOW + 1000, true).unwrap()
    }

    #[test]
    fn compact_results_identify_samples_preserve_windows_and_mask_derived_strings() {
        let db = fixture();
        let apps = query_at(&db, "apps --since 15m --host Studio");
        assert_eq!(apps["window"]["end_ms"], NOW);
        assert_eq!(apps["apps"][0]["appearances"], 15);
        assert_eq!(apps["apps"][0]["hosts"][0]["mean_pct_when_seen"], 20.);
        assert!(human(&apps).contains("20.0% mean CPU"));
        let explain = query_at(&db, "explain --host #1");
        assert_eq!(explain["events"].as_array().unwrap().len(), 2);
        assert!(human(&explain).contains("disk peak 1.00 MiB/s"));
        let anomalies = query_at(&db, "anomalies --since 15m");
        assert_eq!(anomalies["events"].as_array().unwrap().len(), 1);
        assert_eq!(anomalies["events"][0]["kind"], "cpu_jump");
        assert_eq!(anomalies["events"][0]["baseline"], 25.);
        assert!(human(&anomalies).contains("Cause unknown"));
        for action in ["apps", "explain", "anomalies", "efficiency"] {
            let private = query_at(
                &db,
                &format!("{action} --private --host Studio --since 15m"),
            );
            let text = format!("{private} {}", human(&private));
            assert!(text.contains("Host 1"));
            for key in ["Studio", "Renderer", "M5", "points"] {
                assert!(!text.contains(key), "{key} in {text}");
            }
            let absent = query_at(&db, &format!("{action} --host Other"));
            assert_eq!(absent["hosts"], json!([]));
        }
    }

    #[test]
    fn comparing_days_requires_coverage_and_a_clear_host_match() {
        let mut report = Report::default();
        let mut host = analysis::Host {
            name: "Studio".into(),
            ..Default::default()
        };
        host.points = (0..48)
            .map(|n| Usage {
                cpu_coverage_pct: 100.,
                observed_core_hours: 10.,
                busy_core_hours: if n < 24 { 4. } else { 6. },
                ..Default::default()
            })
            .collect();
        report.hosts.push(host);
        let q = "was studio faster yesterday?";
        let line = compare(&report, q);
        assert!(
            line.contains("60.0% CPU") && line.contains("40.0%") && line.contains("timings"),
            "{line}"
        );
        assert!(compare(&report, "was studiodsk busy yesterday?").contains("display name"));
        report.hosts[0].points[..5].fill(Usage::default());
        assert!(compare(&report, q).contains("80% CPU coverage"));
        report.hosts.push(report.hosts[0].clone());
        assert!(compare(&report, q).contains("More than one host"));
    }

    #[test]
    fn historical_fit_and_fresh_placement_have_distinct_eligibility() {
        let db = fixture();
        let fit = query_at(&db, "efficiency --since 15m --profile rust-build");
        assert_eq!(fit["hosts"][0]["summary"]["fit_minutes"], 15);
        assert_eq!(fit["hosts"][0]["summary"]["eligible_minutes"], 15);
        assert!(human(&fit).contains("15 of 15 measured minutes fit"));
        let heavy = query_at(&db, "efficiency --since 15m --profile python-heavy");
        assert_eq!(heavy["hosts"][0]["summary"]["fit_minutes"], 0);
        let place = query_at(&db, "place --profile rust-build");
        assert_eq!(place["hosts"][0]["name"], "Studio");
        assert!(human(&place).contains("rust-build"));
        let too_big = query_at(&db, "place --profile python-heavy");
        assert_eq!(too_big["hosts"], json!([]));
        assert!(placement(&db, Workload::Agents(4), NOW, true).contains("Studio"));
        assert!(placement(&db, Workload::Agents(4), NOW, false).contains("No fresh"));
        assert!(placement(&db, Workload::Agents(4), NOW + MINUTE, true).contains("No fresh"));
        assert!(placement(&db, Workload::Agents(5), NOW, true).contains("No fresh"));
    }
}

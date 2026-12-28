//! Exact retained executable names. The ranking counts appearances, not
//! CPU time. Keep percentages host-specific, including in the Swarm view.
use super::{App, AppHost, AppSamples, MINUTE, MemoryComparison, Report, SqlResult};
use rusqlite::{Connection, params};
use std::collections::HashMap;

// Rank only the chosen hosts. Bind their integer IDs as a single parameter
// to include every match even if multiple labels compare equal.
const TOP: &str = "
    SELECT p.name, sum(p.appearances) AS seen
    FROM processes p JOIN sessions s ON s.id=p.session
    WHERE p.host IN (SELECT value FROM json_each(?1)) AND bucket_ms>=?2 AND bucket_ms<?3
        AND NOT s.nested
    GROUP BY p.name ORDER BY seen DESC,p.name LIMIT 8";

const SAMPLES: &str = "
    SELECT bucket_ms,p.name,appearances,cpu_pct_sum,peak_pct,peak_memory
    FROM processes p JOIN sessions s ON s.id=p.session
    WHERE p.host=?1 AND bucket_ms>=?2 AND bucket_ms<?3 AND NOT s.nested
    ORDER BY bucket_ms";

const COINCIDENT: &str = "
    SELECT p.name FROM processes p JOIN sessions s ON s.id=p.session
    WHERE p.host=?1 AND bucket_ms=?2 AND NOT s.nested
    GROUP BY p.name ORDER BY sum(cpu_pct_sum) DESC,p.name LIMIT 5";

#[derive(Clone, Default)]
struct Memory {
    last: Option<(i64, u64)>,
    minutes: usize,
    sum: u128,
}

impl Memory {
    fn observe(&mut self, minute: i64, bytes: u64) {
        if bytes == 0 {
            return;
        }
        let previous = match self.last {
            Some((at, peak)) if at == minute => peak,
            _ => {
                self.minutes += 1;
                0
            }
        };
        self.sum += bytes.saturating_sub(previous) as u128;
        self.last = Some((minute, previous.max(bytes)));
    }

    fn compare([a, b]: [Self; 2]) -> Option<MemoryComparison> {
        (a.minutes >= 3 && b.minutes >= 3).then(|| MemoryComparison {
            first_minutes: a.minutes,
            second_minutes: b.minutes,
            first_mean_peak_bytes: (a.sum / a.minutes as u128) as u64,
            second_mean_peak_bytes: (b.sum / b.minutes as u128) as u64,
        })
    }
}

pub(super) fn collect(db: &Connection, report: &mut Report) -> SqlResult<()> {
    let ids = report.hosts.iter().map(|h| h.id).collect::<Vec<_>>();
    let args = params![
        serde_json::json!(ids).to_string(),
        report.start_ms,
        report.end_ms
    ];
    report.apps = db
        .prepare(TOP)?
        .query_map(args, |row| {
            Ok(App {
                name: row.get(0)?,
                appearances: row.get::<_, u32>(1)? as usize,
                hosts: vec![],
            })
        })?
        .collect::<SqlResult<_>>()?;
    if report.apps.is_empty() {
        return Ok(());
    }
    let count = report.apps.len();
    report.swarm.app_minutes.resize(count, 0);
    let mut samples = db.prepare(SAMPLES)?;
    for h in &mut report.hosts {
        h.summary.app_minutes.resize(count, 0);
        h.summary.app_samples.resize(count, AppSamples::default());
        for p in &mut h.points {
            p.app_minutes.resize(count, 0);
            p.app_samples.resize(count, AppSamples::default());
        }
        // Scan chronologically. Multiple sessions can report the same
        // process in one minute, so count that minute only once.
        let mut stats = vec![(AppHost::default(), None, <[Memory; 2]>::default()); count];
        let mut last_minute = None;
        let mut highest = 0.;
        let mut rows = samples.query([h.id, report.start_ms, report.end_ms])?;
        while let Some(row) = rows.next()? {
            let at: i64 = row.get(0)?;
            let name = row.get_ref(1)?.as_str()?;
            let peak: f64 = row.get(4)?;
            let index = ((at - report.start_ms) / MINUTE) as usize / report.step_minutes;
            let p = &mut h.points[index];
            if last_minute != Some(at) {
                p.process_minutes += 1;
                h.summary.process_minutes += 1;
                last_minute = Some(at);
            }
            if p.leader.is_none() || peak > highest {
                p.leader = Some(name.to_owned());
                highest = peak;
            }
            let Some(i) = report.apps.iter().position(|a| a.name == name) else {
                continue;
            };
            let (app, last, ram) = &mut stats[i];
            if *last != Some(at) {
                p.app_minutes[i] += 1;
                app.minutes += 1;
                *last = Some(at);
            }
            let appearances = row.get::<_, u32>(2)? as usize;
            let cpu = row.get::<_, f64>(3)?;
            app.peak_cpu_pct = app.peak_cpu_pct.max(peak);
            let bytes = row.get::<_, i64>(5)?.max(0) as u64;
            for sample in [&mut p.app_samples[i], &mut h.summary.app_samples[i]] {
                sample.appearances += appearances;
                sample.sum_cpu_pct += cpu;
                sample.peak_memory_bytes = sample.peak_memory_bytes.max(bytes);
            }
            let half = usize::from((at - report.start_ms) / MINUTE >= (report.minutes / 2) as i64);
            ram[half].observe(at, bytes);
        }
        report.swarm.process_minutes += h.summary.process_minutes;
        for (i, (mut app, _, ram)) in stats.into_iter().enumerate() {
            let sample = &h.summary.app_samples[i];
            if let Some(mean) = sample.mean_cpu() {
                app.id = h.id;
                app.memory_comparison = Memory::compare(ram);
                app.appearances = sample.appearances;
                app.mean_pct_when_seen = mean;
                app.peak_memory_bytes = sample.peak_memory_bytes;
                h.summary.app_minutes[i] = app.minutes;
                report.swarm.app_minutes[i] += app.minutes;
                report.apps[i].hosts.push(app);
            }
        }
    }
    let mut at_event = db.prepare(COINCIDENT)?;
    for event in &mut report.events {
        event.leaders = at_event
            .query_map([event.host, event.at_ms], |r| r.get(0))?
            .collect::<SqlResult<_>>()?;
    }
    Ok(())
}

pub(super) fn mask(report: &mut Report) {
    // Reuse each alias everywhere in a report, including coincident
    // leaders and bin peaks outside the eight most frequent names.
    let mut aliases = HashMap::new();
    let mut alias = |name: &mut String| {
        let rank = aliases.len() + 1;
        *name = aliases
            .entry(std::mem::take(name))
            .or_insert_with(|| format!("Process {rank}"))
            .clone();
    };
    for app in &mut report.apps {
        alias(&mut app.name);
    }
    for h in &mut report.hosts {
        h.name = format!("Host {}", h.id);
        for name in h.points.iter_mut().filter_map(|p| p.leader.as_mut()) {
            alias(name);
        }
    }
    for event in &mut report.events {
        for name in &mut event.leaders {
            alias(name);
        }
    }
}

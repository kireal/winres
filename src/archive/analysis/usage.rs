//! Keep raw time and capacity weights through aggregation. A missing
//! resource must not dilute the readings we did receive.
use super::{Event, Host, Kind, MINUTE, Report, SqlResult, Usage};
use rusqlite::{Connection, Row};
use std::collections::VecDeque;

const GIB: f64 = 1_073_741_824.;
const HOUR: f64 = 3_600_000.;
const COVERED: f64 = 48_000.; // at least 80% of a whole minute

// Combine disconnected sessions in the same minute before checking fit.
// Do not use a new connection to complete an earlier session's baseline.
const MINUTES: &str = "
    SELECT bucket_ms, CASE WHEN min(session)=max(session) THEN min(session) END,
        total(observed_ms), total(cpu_ms), total(busy_core_ms), total(capacity_core_ms),
        max(peak_pct), total(ram_ms), min(min_available_ram), total(space_ms), min(min_free_disk),
        total(disk_ms), total(read_bytes)+total(write_bytes),
        total(network_ms), total(down_bytes)+total(up_bytes)
    FROM load l JOIN sessions s ON l.session=s.id
    WHERE l.host=?1 AND bucket_ms>=?2 AND bucket_ms<?3 AND width_ms=60000 AND NOT s.nested
    GROUP BY bucket_ms ORDER BY bucket_ms";

#[derive(Clone, Default)]
pub(super) struct Totals {
    observed: f64,
    cpu: f64,
    busy: f64,
    capacity: f64,
    peak: Option<f64>,
    ram_ms: f64,
    ram: Option<f64>,
    space_ms: f64,
    disk: Option<f64>,
    disk_ms: f64,
    io: f64,
    network_ms: f64,
    network: f64,
    eligible: usize,
    fit: usize,
    profile_fit: [usize; 3],
}

fn ratio(n: f64, d: f64) -> Option<f64> {
    if d > 0. { Some(n / d) } else { None }
}

impl Totals {
    fn minute(r: &Row<'_>, need: [f64; 3]) -> SqlResult<Self> {
        let mut m = Self {
            observed: r.get(2)?,
            cpu: r.get(3)?,
            busy: r.get(4)?,
            capacity: r.get(5)?,
            peak: r.get(6)?,
            ram_ms: r.get(7)?,
            ram: r.get::<_, Option<f64>>(8)?.map(|v| v / GIB),
            space_ms: r.get(9)?,
            disk: r.get::<_, Option<f64>>(10)?.map(|v| v / GIB),
            disk_ms: r.get(11)?,
            io: r.get(12)?,
            network_ms: r.get(13)?,
            network: r.get(14)?,
            ..Self::default()
        };
        if m.cpu >= COVERED
            && m.capacity > 0.
            && (need[1] == 0. || m.ram_ms >= COVERED && m.ram.is_some())
            && (need[2] == 0. || m.space_ms >= COVERED && m.disk.is_some())
        {
            m.eligible = 1;
            let meets = |need: [f64; 3]| {
                usize::from(
                    (m.capacity - m.busy) / m.cpu >= need[0]
                        && m.ram.unwrap_or_default() >= need[1]
                        && m.disk.unwrap_or_default() >= need[2],
                )
            };
            m.fit = meets(need);
            if m.ram_ms >= COVERED && m.space_ms >= COVERED {
                m.profile_fit = super::Profile::ALL.map(|profile| meets(profile.need()));
            }
        }
        Ok(m)
    }

    fn add(&mut self, m: &Self) {
        self.observed += m.observed;
        self.cpu += m.cpu;
        self.busy += m.busy;
        self.capacity += m.capacity;
        self.peak = self.peak.into_iter().chain(m.peak).reduce(f64::max);
        self.ram_ms += m.ram_ms;
        self.space_ms += m.space_ms;
        self.ram = self.ram.into_iter().chain(m.ram).reduce(f64::min);
        self.disk = self.disk.into_iter().chain(m.disk).reduce(f64::min);
        self.disk_ms += m.disk_ms;
        self.io += m.io;
        self.network_ms += m.network_ms;
        self.network += m.network;
        self.eligible += m.eligible;
        self.fit += m.fit;
        for (acc, count) in self.profile_fit.iter_mut().zip(m.profile_fit) {
            *acc += count;
        }
    }

    pub(super) fn usage(&self, minutes: usize) -> Usage {
        let pct = |ms| {
            ratio(100. * ms, minutes as f64 * MINUTE as f64)
                .unwrap_or_default()
                .min(100.)
        };
        Usage {
            avg_cpu_pct: ratio(self.busy * 100., self.capacity),
            peak_cpu_pct: self.peak,
            avg_spare_cores: ratio(self.capacity - self.busy, self.cpu),
            min_available_ram_gib: self.ram,
            min_free_disk_gib: self.disk,
            disk_bps: ratio(self.io * 1000., self.disk_ms),
            network_bps: ratio(self.network * 1000., self.network_ms),
            coverage_pct: pct(self.observed),
            cpu_coverage_pct: pct(self.cpu),
            ram_coverage_pct: pct(self.ram_ms),
            disk_coverage_pct: pct(self.disk_ms),
            space_coverage_pct: pct(self.space_ms),
            network_coverage_pct: pct(self.network_ms),
            observed_core_hours: self.capacity / HOUR,
            busy_core_hours: self.busy / HOUR,
            spare_core_hours: (self.capacity - self.busy) / HOUR,
            fit_minutes: self.fit,
            profile_fit: self.profile_fit,
            eligible_minutes: self.eligible,
            ..Usage::default()
        }
    }
}

pub(super) fn collect(
    db: &Connection,
    host: &mut Host,
    report: &mut Report,
    swarm: &mut Totals,
) -> SqlResult<()> {
    let mut statement = db.prepare(MINUTES)?;
    let mut rows = statement.query([host.id, report.start_ms, report.end_ms])?;
    let step = report.step_minutes;
    let mut bins = vec![Totals::default(); report.minutes.div_ceil(step)];
    let mut total = Totals::default();
    let mut jump = None;
    let mut peak = None;
    let mut highest = 0.;
    let mut change = 0.;
    let mut history = VecDeque::<(f64, f64)>::new();
    let mut previous = None;
    while let Some(r) = rows.next()? {
        let at: i64 = r.get(0)?;
        let session: Option<i64> = r.get(1)?;
        let m = Totals::minute(r, report.need)?;
        bins[((at - report.start_ms) / MINUTE) as usize / step].add(&m);
        total.add(&m);

        let event = |kind, value, baseline| Event {
            host: host.id,
            at_ms: at,
            kind,
            value,
            baseline,
            leaders: vec![],
        };
        if m.disk_ms >= COVERED {
            let rate = m.io * 1000. / m.disk_ms;
            if rate > highest {
                highest = rate;
                peak = Some(event(Kind::DiskPeak, rate, None));
            }
        }

        if previous != Some((at - MINUTE, session)) || session.is_none() {
            history.clear();
        }
        previous = Some((at, session));
        if m.cpu < COVERED || m.capacity <= 0. || session.is_none() {
            history.clear();
            continue;
        }
        if history.len() == 5 {
            let (busy, capacity) = history
                .iter()
                .fold((0., 0.), |(b, c), (x, y)| (b + x, c + y));
            let baseline = 100. * busy / capacity;
            let value = 100. * m.busy / m.capacity;
            let delta = value - baseline;
            if delta >= 20. && delta > change {
                change = delta;
                jump = Some(event(Kind::CpuJump, value, Some(baseline)));
            }
            history.pop_front();
        }
        history.push_back((m.busy, m.capacity));
    }
    swarm.add(&total);
    host.summary = total.usage(report.minutes);
    host.points = bins
        .into_iter()
        .enumerate()
        .map(|(i, b)| b.usage(step.min(report.minutes - i * step)))
        .collect();
    report.events.extend(jump);
    report.events.extend(peak);
    Ok(())
}

/// Same resource test as the Replay tracks, without fetching processes.
/// Keep gaps inside the recorded span. Time before the first reading does
/// not provide historical trials. All returned slots are closed UTC minutes.
pub(crate) fn fit_history(
    db: &Connection,
    host: i64,
    now: i64,
    need: [f64; 3],
) -> SqlResult<Vec<Option<bool>>> {
    let end = now.div_euclid(MINUTE) * MINUTE;
    let begin = end - 30 * super::super::DAY;
    let mut statement = db.prepare(MINUTES)?;
    let mut rows = statement.query([host, begin, end])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let at: i64 = row.get(0)?;
        let remaining = ((end - at) / MINUTE) as usize;
        if out.is_empty() {
            out.resize(remaining, None);
        }
        if remaining > 0 {
            let m = Totals::minute(row, need)?;
            let index = out.len() - remaining;
            out[index] = (m.eligible > 0).then_some(m.fit > 0);
        }
    }
    Ok(out)
}

use super::{MINUTE, Observation, Reading, TopProcess};
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
pub(super) struct Task {
    pub seen: i64,
    pub at: i64,
    pub cpu_sum: f64,
    pub peak_cpu: f32,
    pub peak_mem: u64,
}

#[derive(Default)]
pub(super) struct Stats {
    pub start: i64,
    pub end: i64,
    pub observed: i64,
    pub cpu_ms: i64,
    pub busy: f64,
    pub capacity: f64,
    pub peak_cpu: Option<f32>,
    pub hot_ms: i64,
    pub ram_ms: i64,
    pub available_sum: f64,
    pub available_min: Option<u64>,
    pub ram_total: f64,
    pub space_ms: i64,
    pub volume_min: Option<u64>,
    pub volume_total: Option<u64>,
    pub disk_ms: i64,
    pub disk: [f64; 2],
    pub net_ms: i64,
    pub network: [f64; 2],
    pub digests: i64,
    pub tasks: HashMap<String, Task>,
}

impl Stats {
    fn add(&mut self, from: i64, end: i64, data: Reading) {
        // Bound duplicate or overlapping samples, even across a clock step.
        let from = from.max(self.end);
        if from >= end {
            return;
        }
        if self.observed == 0 {
            self.start = from;
        }
        self.end = end;
        let dt = end - from;
        self.observed += dt;
        if let Some((pct, cores)) = data.cpu.zip(data.capacity) {
            self.cpu_ms += dt;
            let cap = f64::from(cores) * dt as f64;
            self.capacity += cap;
            self.busy += f64::from(pct) * cap / 100.;
            self.peak_cpu = Some(self.peak_cpu.unwrap_or_default().max(pct));
            if pct >= 80. {
                self.hot_ms += dt;
            }
        }
        if let Some([used, total]) = data.memory {
            let available = total.saturating_sub(used);
            self.ram_ms += dt;
            self.available_sum += available as f64 * dt as f64;
            self.available_min = Some(self.available_min.unwrap_or(u64::MAX).min(available));
            self.ram_total += total as f64 * dt as f64;
        }
        if let Some([available, total]) = data.system_space {
            self.space_ms += dt;
            self.volume_min = Some(self.volume_min.unwrap_or(u64::MAX).min(available));
            self.volume_total = Some(total);
        }
        for (values, totals, covered) in [
            (data.disk, &mut self.disk, &mut self.disk_ms),
            (data.network, &mut self.network, &mut self.net_ms),
        ] {
            if let Some(bytes) = values {
                *covered += dt;
                for i in 0..2 {
                    totals[i] += bytes[i] as f64 * dt as f64 / 1000.;
                }
            }
        }
    }

    fn digest(&mut self, at: i64, rows: &[TopProcess]) {
        if rows.is_empty() {
            return;
        }
        self.digests += 1;
        let mut totals = HashMap::<String, (f32, u64)>::with_capacity(5);
        for row in rows.iter().take(5) {
            // Store sampled executable names only. Total same-name helpers
            // within a single observation without counting it twice.
            let name: String = row
                .name
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .chars()
                .filter(|c| {
                    !c.is_control()
                        && !matches!(*c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
                .take(63)
                .collect();
            if name.trim().is_empty() {
                continue;
            }
            let entry = totals.entry(name).or_default();
            entry.0 = (entry.0 + row.cpu).min(100.);
            entry.1 = entry.1.saturating_add(row.rss);
        }
        for (name, (cpu, rss)) in totals {
            let task = self.tasks.entry(name).or_default();
            task.seen += 1;
            task.at = at;
            task.cpu_sum += f64::from(cpu);
            task.peak_cpu = task.peak_cpu.max(cpu);
            task.peak_mem = task.peak_mem.max(rss);
        }
    }

    pub fn leaders(&self) -> Vec<(&String, &Task)> {
        let mut entries: Vec<_> = self.tasks.iter().collect();
        entries.sort_unstable_by(|(a, x), (b, y)| {
            y.cpu_sum
                .total_cmp(&x.cpu_sum)
                .then_with(|| y.peak_mem.cmp(&x.peak_mem))
                .then_with(|| a.cmp(b))
        });
        entries.truncate(5);
        entries
    }
}

#[derive(Default)]
pub(super) struct Accumulator {
    pub buckets: BTreeMap<i64, Stats>,
    pub last: i64,
}

impl Accumulator {
    pub fn observe(&mut self, obs: &Observation) {
        // Never charge time while paused or asleep. Each fraction of a
        // boundary interval contributes only to the UTC minute it overlaps.
        if obs.at <= self.last {
            return;
        }
        let mut from = (obs.at - obs.span).max(self.last);
        self.last = obs.at;
        // A baseline is a valid point-in-time process observation even
        // when we cannot account for any elapsed CPU or I/O yet.
        if from == obs.at
            && let Some(rows) = &obs.processes
            && !rows.is_empty()
        {
            let bucket = obs.at.div_euclid(MINUTE) * MINUTE;
            let b = self.buckets.entry(bucket).or_default();
            if b.observed == 0 {
                b.start = obs.at;
                b.end = obs.at;
            }
            b.digest(obs.at, rows);
        }
        while from < obs.at {
            let bucket = from.div_euclid(MINUTE) * MINUTE;
            let end = obs.at.min(bucket + MINUTE);
            let b = self.buckets.entry(bucket).or_default();
            b.add(from, end, obs.data);
            if end == obs.at
                && let Some(rows) = &obs.processes
            {
                b.digest(end, rows);
            }
            from = end;
        }
    }
}

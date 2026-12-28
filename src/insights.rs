//! Byte's local activity journal. One compact observation per real interval,
//! capped at an hour. No paths, command lines, persisted log or model calls.
//! Durations, traffic and energy are time-weighted, never sample-counted.
use crate::history::percent;
use crate::telemetry::{Rail, Sample};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

const HOUR: Duration = Duration::from_secs(3600);
const MAX_GAP: Duration = Duration::from_millis(7500);
const MAX_RECORDS: usize = 7204;
const MIB: f64 = 1_048_576.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Topic {
    Cpu,
    Gpu,
    Memory,
    Vram,
    Download,
    Upload,
    Read,
    Write,
    Power,
}
use Topic::*;

impl Topic {
    const ALL: [Self; 9] = [Cpu, Gpu, Memory, Vram, Download, Upload, Read, Write, Power];
    pub fn title(self) -> &'static str {
        match self {
            Cpu => "CPU",
            Gpu => "GPU",
            Memory => "Memory",
            Vram => "VRAM",
            Download => "Download",
            Upload => "Upload",
            Read => "Disk read",
            Write => "Disk write",
            Power => "Power",
        }
    }
    pub fn threshold(self) -> Option<f64> {
        match self {
            Cpu => Some(80.),
            Gpu => Some(85.),
            Memory => Some(85.),
            Vram => Some(90.),
            _ => None,
        }
    }
    pub fn transfer(self) -> bool {
        matches!(self, Read | Write | Download | Upload)
    }
    fn event_floor(self) -> f64 {
        match self {
            Download | Upload => MIB * 0.5,
            Read | Write => MIB * 8.,
            _ => f64::INFINITY,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Actor {
    pub name: Arc<str>,
    pub value: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pattern {
    Peak,
    /// Longest uninterrupted interval above the metric's threshold.
    Busy {
        seconds: f32,
    },
    /// Relative to the weighted mean during the previous 60 observed seconds.
    Burst {
        multiple: f32,
    },
    MemoryChange {
        bytes: i64,
    },
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub topic: Topic,
    pub pattern: Pattern,
    /// Seconds since the end of a busy run, otherwise since the event.
    /// The value and actor of a busy run refer to its peak.
    pub age: f32,
    pub value: f64,
    pub actor: Option<Actor>,
    /// The process name leading for the most time during this busy run.
    /// Its peak sample may have had a different leader.
    pub busy_leader: Option<Leader>,
    pub rail: Rail,
    priority: f32,
}

/// Time for which this executable name led the individual process readings.
/// This is not cumulative CPU time or a sum over all instances of an app.
#[derive(Clone, Debug)]
pub struct Leader {
    pub name: Arc<str>,
    pub seconds: f64,
}

/// Bytes counted only while this executable led disk-specific process rates.
/// Process and physical-disk counters can differ, e.g. due to caching.
#[derive(Clone, Debug)]
pub struct DiskLeader {
    pub name: Arc<str>,
    pub bytes: u64,
}

#[derive(Clone, Copy)]
struct Total<'a> {
    name: &'a Arc<str>,
    amount: f64,
}
impl Total<'_> {
    fn timed(self) -> Leader {
        Leader {
            name: self.name.clone(),
            seconds: self.amount,
        }
    }
    fn bytes(self) -> DiskLeader {
        DiskLeader {
            name: self.name.clone(),
            bytes: self.amount.floor() as u64,
        }
    }
}

#[derive(Default)]
struct Leaders<'a> {
    totals: BTreeMap<&'a Arc<str>, f64>,
    top: Option<Total<'a>>,
}
impl<'a> Leaders<'a> {
    fn add(&mut self, name: &'a Arc<str>, amount: f64) {
        let sum = self.totals.entry(name).or_default();
        *sum += amount;
        // Keep a borrowed snapshot of the current leader so extending a
        // record-long run never needs to rescan or clone the whole map.
        if self
            .top
            .is_none_or(|top| *sum > top.amount || (*sum == top.amount && name > top.name))
        {
            self.top = Some(Total { name, amount: *sum });
        }
    }
}

#[derive(Default)]
pub struct Report {
    pub cpu_leader: Option<Leader>,
    pub gpu_leader: Option<Leader>,
    pub read_leader: Option<DiskLeader>,
    pub write_leader: Option<DiskLeader>,
    pub cpu_peak_c: Option<f32>,
    pub gpu_peak_c: Option<f32>,
    pub cpu_latest_c: Option<f32>,
    pub gpu_latest_c: Option<f32>,
    pub latest_power: Option<(Rail, f64, Option<&'static str>)>,
    pub energy_source: Option<&'static str>,
    pub covered: f64,
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
    /// Mean utilization in the previous minute, then the latest minute.
    pub cpu_trend: Option<(f64, f64)>,
    pub gpu_trend: Option<(f64, f64)>,
    pub network: Option<(u64, u64)>,
    pub disk: Option<(u64, u64)>,
    pub energy: Option<(Rail, f64)>,
    pub memory_delta: Option<i64>,
    pub findings: Vec<Finding>,
    measured: [f64; Topic::ALL.len()],
    peaks: [Option<Finding>; Topic::ALL.len()],
}

impl Report {
    /// Time in seconds with valid data from the selected source.
    pub fn duration(&self, topic: Topic) -> f64 {
        self.measured[topic as usize]
    }

    pub fn partial(&self, topic: Topic) -> bool {
        self.duration(topic) + 0.01 < self.covered
    }

    /// Highest positive reading, even if a different episode was highlighted.
    pub fn peak(&self, topic: Topic) -> Option<&Finding> {
        self.peaks[topic as usize].as_ref()
    }
}

type Board = (u64, u32);
type Source = Option<&'static str>;

/// Inline a single GPU. For multiple cards the canonical order is independent
/// of which one Windows currently lists first.
#[derive(Eq, Hash, PartialEq)]
enum Boards {
    None,
    One((Board, Source)),
    Multiple(Vec<(Board, Source)>),
}

/// A rail label alone cannot distinguish PSU input from battery discharge,
/// or a full board reading from the ASIC sensor on the same graphics card.
#[derive(Eq, Hash, PartialEq)]
struct Meter {
    rail: Rail,
    host: Source,
    boards: Boards,
}
impl Meter {
    fn capture(s: &Sample, rail: Rail) -> Self {
        let host = match rail {
            Rail::System => s.power.total_source,
            Rail::Package | Rail::Components => s.power.cpu_source,
            _ => None,
        };
        let boards = if matches!(rail, Rail::Components | Rail::Graphics) {
            let mut ids = s
                .gpu
                .adapters
                .iter()
                .filter(|g| g.dedicated)
                .map(|g| ((g.luid, g.physical_index), g.power_source));
            match (ids.next(), ids.next()) {
                (Some(first), Some(second)) => {
                    let mut all = vec![first, second];
                    all.extend(ids);
                    all.sort_unstable();
                    Boards::Multiple(all)
                }
                (Some(first), None) => Boards::One(first),
                _ => Boards::None,
            }
        } else {
            Boards::None
        };
        Self { rail, host, boards }
    }
}

struct Observation {
    at: Instant,
    baseline: bool,
    values: [Option<f64>; 9],
    actors: [Option<Actor>; 7],
    cpu_c: Option<f32>,
    gpu_c: Option<f32>,
    meter: Meter,
    memory: Option<(u64, u64)>,
    gpu: Option<Board>,
}

impl Observation {
    fn capture(at: Instant, s: &Sample, ready: bool, previous: Option<&Self>) -> Self {
        let h = &s.host;
        let gpu = s.gpu.adapters.first();
        let (rail, watts) = s.power_reading();
        let mut values = [None; 9];
        let mut actors: [Option<Actor>; 7] = std::array::from_fn(|_| None);
        if ready {
            let disk = &h.disk;
            let net = &h.network;
            values = [
                h.cpu_valid.then_some(h.cpu_pct as f64),
                gpu.and_then(|g| g.usage_pct).map(f64::from),
                percent(h.memory.used, h.memory.total).map(f64::from),
                gpu.and_then(|g| percent(g.vram_used?, g.vram_total))
                    .map(f64::from),
                net.valid.then_some(net.down_bps as f64),
                net.valid.then_some(net.up_bps as f64),
                disk.valid.then_some(disk.read_bps as f64),
                disk.valid.then_some(disk.write_bps as f64),
                watts.map(f64::from),
            ];
            // Attribute an observation to the busiest *single* matching
            // process. The caller never infers causation or a process's
            // direction of network flow from its combined send/receive count.
            let mut best: [Option<(&str, f64)>; 7] = [None; 7];
            if h.processes_valid {
                for p in &h.processes {
                    if p.pid == 0 || p.name.is_empty() {
                        continue;
                    }
                    let mut consider = |i: usize, value: f64| {
                        if value.is_finite() && value > 0. && best[i].is_none_or(|(_, v)| value > v)
                        {
                            best[i] = Some((&p.name, value));
                        }
                    };
                    consider(2, p.memory as f64);
                    if p.rates_valid {
                        consider(0, p.cpu_pct as f64);
                        if let Some(rate) = p.network_bps {
                            consider(6, rate as f64);
                        }
                        if p.disk_specific {
                            consider(4, p.read_bps as f64);
                            consider(5, p.write_bps as f64);
                        }
                    }
                    if let Some(g) = gpu.and_then(|g| g.processes.get(&p.pid)) {
                        if let Some(load) = g.usage_pct {
                            consider(1, load as f64);
                        }
                        if let Some(mem) = g.vram_used {
                            consider(3, mem as f64);
                        }
                    }
                }
            }
            for (i, top) in best.into_iter().enumerate() {
                if let Some((name, value)) = top {
                    // The same app often leads several metrics across many
                    // samples. Keep the strings tied to the bounded journal.
                    let name = previous
                        .and_then(|r| r.shared_name(name))
                        .or_else(|| {
                            actors[..i]
                                .iter()
                                .flatten()
                                .find(|a| a.name.as_ref() == name)
                                .map(|a| a.name.clone())
                        })
                        .unwrap_or_else(|| Arc::from(name));
                    actors[i] = Some(Actor { name, value });
                }
            }
        }
        Self {
            at,
            baseline: !ready,
            values,
            actors,
            cpu_c: s.power.cpu_temp_c.filter(|v| v.is_finite()),
            gpu_c: gpu.and_then(|g| g.temp_c).filter(|v| v.is_finite()),
            meter: Meter::capture(s, rail),
            memory: (h.memory.total > 0).then_some((h.memory.used, h.memory.total)),
            gpu: gpu.map(|g| (g.luid, g.physical_index)),
        }
    }

    fn value(&self, topic: Topic) -> Option<f64> {
        self.values[topic as usize].filter(|v| v.is_finite() && *v >= 0.)
    }

    fn shared_name(&self, name: &str) -> Option<Arc<str>> {
        self.actors
            .iter()
            .flatten()
            .find(|a| a.name.as_ref() == name)
            .map(|a| a.name.clone())
    }

    fn actor(&self, topic: Topic) -> Option<&Actor> {
        let index = match topic {
            Cpu => 0,
            Gpu => 1,
            Memory => 2,
            Vram => 3,
            Read => 4,
            Write => 5,
            _ => return None,
        };
        self.actors[index].as_ref()
    }
}

/// Use the latest observed primary GPU. For energy, favor the broadest
/// meter with at least half as much measured time as the best-covered one.
/// A short outage or a fleeting new meter cannot erase a long history.
/// Within a scope prefer more time, then the most recent reading.
fn sources<'a>(
    intervals: impl Iterator<Item = (&'a Observation, Duration, Duration)>,
) -> (Option<Board>, Option<&'a Meter>) {
    let mut gpu = None;
    let mut coverage = HashMap::new();
    for (r, _, dt) in intervals {
        if dt.is_zero() {
            continue;
        }
        if r.gpu_c.is_some() || r.value(Gpu).is_some() || r.value(Vram).is_some() {
            gpu = r.gpu;
        }
        if r.value(Power).is_some() {
            let (observed, last) = coverage.entry(&r.meter).or_insert((Duration::ZERO, r.at));
            *observed += dt;
            *last = r.at;
        }
    }
    let longest = coverage
        .values()
        .map(|&(dt, _)| dt)
        .max()
        .unwrap_or_default();
    let meter = coverage
        .into_iter()
        .filter(|(_, (dt, _))| *dt * 2 >= longest)
        .max_by_key(|(meter, (dt, last))| {
            let scope = match meter.rail {
                Rail::System => 3,
                Rail::Components => 2,
                Rail::Package | Rail::Graphics => 1,
                Rail::Unavailable => 0,
            };
            (scope, *dt, *last)
        })
        .map(|(meter, _)| meter);
    (gpu, meter)
}

#[derive(Default)]
pub struct Journal {
    records: VecDeque<Observation>,
}

impl Journal {
    fn trim(&mut self) {
        if let Some(end) = self.records.back().map(|r| r.at) {
            // Keep a boundary timestamp just outside the hour so the
            // first partial interval can be clipped to the requested span.
            while self.records.len() > MAX_RECORDS
                || self
                    .records
                    .get(1)
                    .is_some_and(|r| end.saturating_duration_since(r.at) >= HOUR)
            {
                self.records.pop_front();
            }
        }
    }

    pub fn push(&mut self, at: Instant, s: &Sample, ready: bool) {
        let observation = Observation::capture(at, s, ready, self.records.back());
        self.records.push_back(observation);
        self.trim();
    }

    pub fn append(&mut self, mut other: Self, private: bool) {
        if private {
            for r in &mut other.records {
                r.actors = std::array::from_fn(|_| None);
            }
        } else if let (Some(previous), Some(first)) =
            (self.records.back(), other.records.front_mut())
        {
            // The UI usually receives a one-record batch, so share names
            // across that boundary too. Subsequent records share on capture.
            for actor in first.actors.iter_mut().flatten() {
                if let Some(name) = previous.shared_name(&actor.name) {
                    actor.name = name;
                }
            }
        }
        self.records.append(&mut other.records);
        self.trim();
    }

    pub fn latest(&self) -> Option<Instant> {
        self.records.back().map(|r| r.at)
    }
    /// Match the chart's actual observation. A nearby sample, or another
    /// GPU at the same timestamp, is never evidence about the selected peak.
    pub(crate) fn spike_actor(&self, spike: &crate::history::Spike) -> Option<&Actor> {
        use crate::history::Metric;
        let index = self.records.partition_point(|row| row.at < spike.at);
        let row = self.records.get(index)?;
        if row.at != spike.at || row.baseline {
            return None;
        }
        let topic = match spike.metric {
            Metric::Cpu => Cpu,
            Metric::Gpu(id) if row.gpu == Some(id) => Gpu,
            Metric::Read => Read,
            Metric::Write => Write,
            Metric::Download => Download,
            Metric::Upload => Upload,
            _ => return None,
        };
        if row.value(topic)? as f32 != spike.value {
            return None;
        }
        if matches!(topic, Download | Upload) {
            // nettop exposes an independently sampled combined rate, never
            // the contributor to just one direction. Ignore background noise.
            return row.actors[6]
                .as_ref()
                .filter(|a| a.value >= spike.value as f64 * 0.10);
        }
        row.actor(topic)
    }

    pub fn report(&self, seconds: u64) -> Report {
        let Some(end) = self.latest() else {
            return Report::default();
        };
        let selected = self.records.back().unwrap();
        let window = Duration::from_secs(seconds.min(3600));
        let mut report = Report {
            cpu_latest_c: selected.cpu_c,
            gpu_latest_c: selected.gpu_c,
            latest_power: selected
                .value(Power)
                .map(|w| (selected.meter.rail, w, selected.meter.host)),
            ..Default::default()
        };
        let age = |r: &Observation| end.saturating_duration_since(r.at);
        let start = self
            .records
            .partition_point(|r| age(r) >= window)
            .saturating_sub(1);
        // Both source selection and integration see exactly the same clipped
        // intervals. Keep zero-duration entries to mark interruptions.
        let intervals = || {
            let mut prev = None;
            self.records.range(start..).map(move |r| {
                let now = age(r);
                let elapsed = prev
                    .replace(r.at)
                    .map_or(Duration::ZERO, |last| r.at.saturating_duration_since(last));
                let dt = if r.baseline || elapsed > MAX_GAP {
                    Duration::ZERO
                } else {
                    elapsed.min(window.saturating_sub(now))
                };
                (r, now, dt)
            })
        };
        let (gpu, meter) = sources(intervals());
        report.energy_source = meter.and_then(|m| m.host);
        let mut accum: [Track; 9] = std::array::from_fn(|_| Track::default());
        let mut cpu_minutes = Minutes::default();
        let mut gpu_minutes = Minutes::default();
        let mut ram = RamSpan::default();
        for (r, now, dt) in intervals() {
            // RAM levels are instantaneous, so an in-window baseline is a
            // valid starting value even though it supplies no rate interval.
            if now <= window {
                ram.observe(r);
            }
            if dt.is_zero() {
                for t in &mut accum {
                    t.gap();
                }
                continue;
            }
            let now = now.as_secs_f64();
            let dt = dt.as_secs_f64();
            report.covered += dt;
            if let Some(c) = r.cpu_c {
                report.cpu_peak_c = Some(report.cpu_peak_c.map_or(c, |v| v.max(c)));
            }
            if r.gpu == gpu
                && let Some(c) = r.gpu_c
            {
                report.gpu_peak_c = Some(report.gpu_peak_c.map_or(c, |v| v.max(c)));
            }
            for topic in Topic::ALL {
                let idx = topic as usize;
                // Do not blend board identities or different electrical scopes.
                let same_source = match topic {
                    Gpu | Vram => r.gpu == gpu,
                    Power => Some(&r.meter) == meter,
                    _ => true,
                };
                if same_source && let Some(v) = r.value(topic) {
                    accum[idx].record(topic, r, v, dt);
                    if now < 120.0 {
                        match topic {
                            Cpu => cpu_minutes.record(v, now, dt),
                            Gpu => gpu_minutes.record(v, now, dt),
                            _ => {}
                        }
                    }
                } else {
                    accum[idx].gap();
                }
            }
        }
        report.measured = std::array::from_fn(|i| accum[i].duration);
        report.cpu_leader = accum[Cpu as usize].leaders.top.map(Total::timed);
        report.gpu_leader = accum[Gpu as usize].leaders.top.map(Total::timed);
        report.read_leader = accum[Read as usize].leaders.top.map(Total::bytes);
        report.write_leader = accum[Write as usize].leaders.top.map(Total::bytes);
        report.cpu = accum[Cpu as usize].average();
        report.gpu = accum[Gpu as usize].average();
        report.cpu_trend = cpu_minutes.trend();
        report.gpu_trend = gpu_minutes.trend();
        let integral = |t: Topic| {
            let track = &accum[t as usize];
            (track.duration > 0.).then_some(track.integral)
        };
        // Each pair uses a single validity flag at capture, so both integrals
        // cover exactly the same periods, even if a counter went missing.
        let pair = |a, b| Some((integral(a)?.round() as u64, integral(b)?.round() as u64));
        report.network = pair(Download, Upload);
        report.disk = pair(Read, Write);
        report.energy = meter
            .zip(integral(Power))
            .map(|(m, ws)| (m.rail, ws / 3600.0));
        if let Some((delta, span)) = ram.change(selected)
            && let Some((last, cap)) = selected.memory
        {
            report.memory_delta = Some(delta);
            if span >= Duration::from_secs(30)
                && delta.unsigned_abs() as f64 >= (MIB * 512.).max(cap as f64 * 0.025)
            {
                report.findings.push(Finding {
                    topic: Memory,
                    pattern: Pattern::MemoryChange { bytes: delta },
                    age: 0.,
                    value: last as f64,
                    actor: None,
                    busy_leader: None,
                    rail: Rail::Unavailable,
                    priority: 73.0,
                });
            }
        }
        for topic in Topic::ALL {
            let t = &accum[topic as usize];
            if let Some(peak) = t.peak_finding(topic, end) {
                report
                    .findings
                    .push(t.episode(topic, end).unwrap_or_else(|| peak.clone()));
                report.peaks[topic as usize] = Some(peak);
            }
        }
        report.findings.sort_by(|a, b| {
            b.priority
                .total_cmp(&a.priority)
                .then_with(|| a.age.total_cmp(&b.age))
        });
        report
    }
}

/// Average over [end-120s, end-60s] and [end-60s, end]. Gaps take up
/// real time, and a sample crossing the boundary contributes to both sides.
#[derive(Default)]
struct Minutes {
    weighted: [f64; 2],
    measured: [f64; 2],
}

impl Minutes {
    fn record(&mut self, value: f64, age: f64, dt: f64) {
        let latest = (60. - age).clamp(0., dt);
        let previous = (120. - age).clamp(0., dt) - latest;
        for (i, span) in [previous, latest].into_iter().enumerate() {
            self.weighted[i] += value * span;
            self.measured[i] += span;
        }
    }

    fn trend(&self) -> Option<(f64, f64)> {
        let [before, after] = self.measured;
        // Allow nanosecond rounding from summing fractional intervals.
        (before + 1e-9 >= 55. && after + 1e-9 >= 55.)
            .then(|| (self.weighted[0] / before, self.weighted[1] / after))
    }
}

/// A RAM change describes comparable endpoints across a single observation
/// period. An intermediate capacity change matters even if later reversed.
#[derive(Default)]
struct RamSpan {
    first: Option<(Instant, u64, u64)>,
    last: Option<Instant>,
    interrupted: bool,
}

impl RamSpan {
    fn observe(&mut self, r: &Observation) {
        if self.last.is_some() && r.baseline {
            self.interrupted = true;
        }
        if let Some((used, cap)) = r.memory {
            let (_, _, start_cap) = *self.first.get_or_insert((r.at, used, cap));
            if start_cap != cap
                || self
                    .last
                    .is_some_and(|t| r.at.saturating_duration_since(t) > MAX_GAP)
            {
                self.interrupted = true;
            }
            self.last = Some(r.at);
        }
    }

    fn change(&self, selected: &Observation) -> Option<(i64, Duration)> {
        let (start, first, _) = self.first?;
        let (last, _) = selected.memory?;
        let elapsed = selected.at.saturating_duration_since(start);
        if self.interrupted || elapsed < Duration::from_secs(2) {
            return None;
        }
        let bytes = i64::try_from(i128::from(last) - i128::from(first)).ok()?;
        Some((bytes, elapsed))
    }
}

#[derive(Clone, Copy)]
struct Peak<'a> {
    at: &'a Observation,
    value: f64,
}
#[derive(Default)]
struct Baseline {
    samples: VecDeque<(f64, f64)>,
    seconds: f64,
    weighted: f64,
}
impl Baseline {
    fn push(&mut self, v: f64, dt: f64) {
        self.samples.push_back((v, dt));
        self.seconds += dt;
        self.weighted += dt * v;
        while self.seconds > 60.000_01 {
            let Some((value, len)) = self.samples.front_mut() else {
                break;
            };
            let removed = (self.seconds - 60.).min(*len);
            self.seconds -= removed;
            self.weighted -= *value * removed;
            *len -= removed;
            if *len < 0.000_001 {
                self.samples.pop_front();
            }
        }
    }
    fn multiple(&self, value: f64) -> Option<f32> {
        if self.seconds < 15.0 || self.weighted < 1.0 {
            return None;
        }
        let factor = value * self.seconds / self.weighted;
        (factor >= 3.).then_some(factor as f32)
    }
}

#[derive(Clone, Copy)]
struct Burst<'a> {
    peak: Peak<'a>,
    multiple: f32,
    bytes: f64,
}

impl Burst<'_> {
    fn priority(self) -> f32 {
        // Ratios against a near-idle baseline can be enormous. A sustained
        // transfer should outrank a tiny blip, even at a much lower ratio.
        let volume = (self.bytes / MIB).max(1.).log2().min(9.) as f32;
        64. + self.multiple.log2().min(4.) + 2. * volume
    }
}

#[derive(Default)]
struct Track<'a> {
    integral: f64,
    duration: f64,
    peak: Option<Peak<'a>>,
    leaders: Leaders<'a>,
    run: f64,
    run_peak: Option<Peak<'a>>,
    run_leaders: Leaders<'a>,
    longest: f64,
    longest_peak: Option<Peak<'a>>,
    longest_end: Option<Instant>,
    longest_leader: Option<Total<'a>>,
    baseline: Baseline,
    burst: Option<Burst<'a>>,
    spike: Option<Burst<'a>>,
}
impl<'a> Track<'a> {
    fn end_run(&mut self) {
        self.run = 0.0;
        self.run_peak = None;
        self.run_leaders = Leaders::default();
    }
    fn gap(&mut self) {
        self.end_run();
        self.burst = None;
        self.baseline = Baseline::default();
    }
    fn average(&self) -> Option<f64> {
        if self.duration > 0. {
            Some(self.integral / self.duration)
        } else {
            None
        }
    }
    fn record(&mut self, topic: Topic, at: &'a Observation, value: f64, dt: f64) {
        self.duration += dt;
        self.integral += value * dt;
        let point = Peak { at, value };
        if self.peak.is_none_or(|p| value >= p.value) {
            self.peak = Some(point);
        }
        let actor = at.actor(topic);
        if let Some(actor) = actor {
            match topic {
                Cpu | Gpu if value > 0. => self.leaders.add(&actor.name, dt),
                Read | Write => self.leaders.add(&actor.name, actor.value * dt),
                _ => {}
            }
        }
        if topic
            .threshold()
            .is_some_and(|threshold| value >= threshold)
        {
            self.run += dt;
            if let Some(actor) = actor {
                self.run_leaders.add(&actor.name, dt);
            }
            if self.run_peak.is_none_or(|p| value >= p.value) {
                self.run_peak = Some(point);
            }
            if self.run >= self.longest {
                self.longest = self.run;
                self.longest_peak = self.run_peak;
                self.longest_end = Some(at.at);
                self.longest_leader = self.run_leaders.top;
            }
        } else if self.run > 0. {
            self.end_run();
        }
        if topic.transfer() {
            if value >= topic.event_floor()
                && let Some(multiple) = self.baseline.multiple(value)
            {
                let current = self.burst.get_or_insert(Burst {
                    peak: point,
                    multiple,
                    bytes: 0.,
                });
                current.bytes += value * dt;
                if value > current.peak.value
                    || (value == current.peak.value && multiple > current.multiple)
                {
                    current.peak = point;
                    current.multiple = multiple;
                }
                if self.spike.is_none_or(|best| {
                    current.peak.value > best.peak.value
                        || (current.peak.value == best.peak.value && current.bytes >= best.bytes)
                }) {
                    self.spike = Some(*current);
                }
            } else {
                self.burst = None;
            }
            self.baseline.push(value, dt);
        }
    }

    fn peak_finding(&self, topic: Topic, end: Instant) -> Option<Finding> {
        let peak = self.peak?;
        if peak.value <= 0.0 {
            return None;
        }
        let priority = match topic {
            Cpu => 36. + peak.value as f32 * 0.28,
            Gpu => 29. + peak.value as f32 * 0.33,
            Memory | Vram => 20. + peak.value as f32 * 0.38,
            Power => 31.,
            _ => {
                let magnitude = (peak.value / topic.event_floor()).max(0.001).log2() as f32;
                (38. + 5. * magnitude).clamp(8., 66.)
            }
        };
        Some(Finding {
            topic,
            pattern: Pattern::Peak,
            priority,
            age: end.saturating_duration_since(peak.at.at).as_secs_f32(),
            value: peak.value,
            actor: peak.at.actor(topic).cloned(),
            busy_leader: None,
            rail: peak.at.meter.rail,
        })
    }

    fn episode(&self, topic: Topic, end: Instant) -> Option<Finding> {
        let (point, pattern, priority, at) = if self.longest >= 20. {
            let bonus = (self.longest as f32 / 60.0).min(8.);
            (
                self.longest_peak?,
                Pattern::Busy {
                    seconds: self.longest as f32,
                },
                90. + bonus,
                self.longest_end?,
            )
        } else {
            let burst = self.spike?;
            (
                burst.peak,
                Pattern::Burst {
                    multiple: burst.multiple,
                },
                burst.priority(),
                burst.peak.at.at,
            )
        };
        Some(Finding {
            topic,
            pattern,
            priority,
            age: end.saturating_duration_since(at).as_secs_f32(),
            value: point.value,
            actor: point.at.actor(topic).cloned(),
            busy_leader: self.longest_leader.map(Total::timed),
            rail: point.at.meter.rail,
        })
    }
}

#[cfg(test)]
mod tests;

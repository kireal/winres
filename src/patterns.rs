//! Process patterns for the current run. Only live process instances are
//! retained, keyed by Windows PID and creation time. No paths or command lines.
use crate::telemetry::{Sample, host::ProcessSample};
use std::{
    collections::{BinaryHeap, HashMap, VecDeque},
    time::Instant,
};

pub const WINDOWS: [u64; 3] = [900, 1800, 3600];
pub type Reports = [Report; WINDOWS.len()];

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub covered: f64,
    /// Some process identities could not be followed in this window.
    pub partial: bool,
    pub findings: Vec<Finding>,
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub name: String,
    pub pid: u32,
    pub started: u64,
    pub observed: f64,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    MemoryGrowth { from: u64, to: u64 },
    CpuGrowth { from: f64, to: f64 },
    SustainedCpu { mean: f64 },
    CpuBursts { count: u32, peak: f64 },
    LargeMemory { bytes: u64, percent: f64 },
    SustainedGpu { mean: f64 },
    HeavyWrites { bytes: u64 },
    HeavyNetwork { bytes: u64 },
}

const HOUR: f64 = WINDOWS[WINDOWS.len() - 1] as f64;
const MAX_GAP: f64 = 7.5;
const SLOT: f64 = 30.;
const MAX_PROCESSES: usize = 2048;
const MIB: f64 = 1_048_576.;
const MIN_TREND: f64 = 180.;
const MIN_LOAD: f64 = 60.;
const CPU_FLOOR: f32 = 3.;
const GPU_FLOOR: f32 = 15.;
const BUSY_SHARE: f64 = 0.75;
const BURST_HIGH: f32 = 12.;
const REARM: f64 = 4.;

/// One short bin instead of 30–60 individual samples per live process.
/// Percentages and bytes of working set are integrated over measured time.
/// Durations for optional meters exclude unavailable readings, including
/// generic file/device I/O when Windows can't separate disk writes.
#[derive(Default)]
struct Bin {
    index: u32,
    seconds: f32,
    cpu: f32,
    cpu_busy: f32,
    peak: f32,
    bursts: u32,
    memory: f64,
    gpu: f32,
    gpu_busy: f32,
    gpu_seconds: f32,
    write_seconds: f32,
    net_seconds: f32,
    writes: f64,
    network: f64,
}

impl Bin {
    fn start(&self) -> f64 {
        f64::from(self.index) * SLOT
    }

    fn add(&mut self, p: &ProcessSample, gpu: Option<f32>, duration: f64, burst: bool) {
        let dt = duration as f32;
        self.seconds += dt;
        self.memory += p.memory as f64 * duration;
        self.cpu += p.cpu_pct * dt;
        if p.cpu_pct > CPU_FLOOR {
            self.cpu_busy += dt;
        }
        self.peak = self.peak.max(p.cpu_pct);
        self.bursts += u32::from(burst);
        if let Some(usage) = gpu {
            self.gpu_seconds += dt;
            self.gpu += usage * dt;
            if usage >= GPU_FLOOR {
                self.gpu_busy += dt;
            }
        }
        if p.disk_specific {
            self.write_seconds += dt;
            self.writes += p.write_bps as f64 * duration;
        }
        if let Some(bps) = p.network_bps {
            self.net_seconds += dt;
            self.network += bps as f64 * duration;
        }
    }
}

#[derive(Default)]
struct Process {
    name: String,
    started: u64,
    seen: f64,
    last: f64,
    continuous_since: u32,
    quiet: f64,
    bins: VecDeque<Bin>,
}

impl Process {
    fn record(&mut self, from: f64, end: f64, p: &ProcessSample, gpu: Option<f32>) {
        // A busy process fluctuating around a threshold is one episode.
        // Require actual calm before another rise, including after a gap.
        if self.last != from {
            self.quiet = 0.;
            self.continuous_since = (from / SLOT) as u32;
            // Keep measured traffic across pauses and transient missing
            // rates, even if the gap began and ended within a single bin.
            if let Some(b) = self.bins.back_mut()
                && b.index == self.continuous_since
            {
                *b = Bin {
                    index: b.index,
                    write_seconds: b.write_seconds,
                    net_seconds: b.net_seconds,
                    writes: b.writes,
                    network: b.network,
                    ..Bin::default()
                };
            }
        }
        self.last = end;
        let mut burst = self.quiet >= REARM && p.cpu_pct >= BURST_HIGH;
        if p.cpu_pct <= CPU_FLOOR {
            self.quiet += end - from;
        } else if burst || self.quiet < REARM {
            self.quiet = 0.;
        }
        while self
            .bins
            .front()
            .is_some_and(|b| b.start() + SLOT <= end - HOUR)
        {
            self.bins.pop_front();
        }
        // A single reading can straddle a bin boundary. Split its integral
        // but never count a single rising edge twice.
        let mut cursor = from;
        while cursor < end {
            let index = (cursor / SLOT) as u32;
            let until = end.min((f64::from(index) + 1.) * SLOT);
            if self.bins.back().is_none_or(|b| b.index != index) {
                self.bins.push_back(Bin {
                    index,
                    ..Bin::default()
                });
            }
            self.bins
                .back_mut()
                .unwrap()
                .add(p, gpu, until - cursor, burst);
            cursor = until;
            burst = false;
        }
    }
}

#[derive(Default)]
pub struct Tracker {
    origin: Option<Instant>,
    previous: Option<f64>,
    now: f64,
    ram: u64,
    // Adjacent valid intervals coalesce, even when cadence changes.
    spans: VecDeque<(f64, f64)>,
    live: HashMap<u32, Process>,
    limited_at: Option<f64>,
    selected: BinaryHeap<(bool, u32, usize)>,
}

impl Tracker {
    pub fn push(&mut self, at: Instant, sample: &Sample, ready: bool) {
        let origin = *self.origin.get_or_insert(at);
        let now = at.duration_since(origin).as_secs_f64();
        if now < self.now {
            return;
        }
        self.now = now;
        let h = &sample.host;
        self.ram = h.memory.total;
        while self
            .spans
            .front()
            .is_some_and(|&(_, end)| end <= now - HOUR)
        {
            self.spans.pop_front();
        }
        // A resume baseline begins a new valid interval. A failed process
        // query has no baseline, so the next sample only primes the rates.
        let previous = self.previous.take();
        if ready && !h.processes_valid {
            return;
        }
        self.previous = Some(now);
        let Some(from) = previous.filter(|&v| ready && now > v && now - v <= MAX_GAP) else {
            return;
        };
        if let Some((_, end)) = self.spans.back_mut()
            && *end == from
        {
            *end = now;
        } else {
            self.spans.push_back((from, now));
        }
        let limited = h.processes.len() > MAX_PROCESSES;
        if limited {
            self.limited_at = Some(now);
            // Windows may reorder rows. Keep existing identities, then fill
            // any remaining places by lowest PID, with bounded scratch space.
            self.selected.clear();
            for (i, p) in h.processes.iter().enumerate() {
                let new = self
                    .live
                    .get(&p.pid)
                    .is_none_or(|old| old.started != p.started);
                let key = (new, p.pid, i);
                if self.selected.len() < MAX_PROCESSES {
                    self.selected.push(key);
                } else if self.selected.peek().is_some_and(|&worst| key < worst) {
                    *self.selected.peek_mut().unwrap() = key;
                }
            }
        }
        let mut observe = |p: &ProcessSample| {
            if p.pid == 0 {
                return;
            }
            if !p.rates_valid || p.name.is_empty() || !(0.0..=100.0).contains(&p.cpu_pct) {
                if let Some(process) = self.live.get_mut(&p.pid)
                    && process.started == p.started
                {
                    process.seen = now;
                }
                return;
            }
            let process = self.live.entry(p.pid).or_default();
            if process.started != p.started
                || process.name.is_empty()
                || (p.started == 0 && process.name != p.name)
            {
                *process = Process {
                    name: p.name.clone(),
                    started: p.started,
                    ..Process::default()
                };
            } else if process.name != p.name {
                // A temporary Windows fallback label is not a new process.
                process.name.clone_from(&p.name);
            }
            process.seen = now;
            if process.last == now {
                return;
            }
            let gpu = sample
                .gpu
                .processes
                .get(&p.pid)
                .and_then(|g| g.usage_pct)
                .filter(|v| (0.0..=100.0).contains(v));
            process.record(from, now, p, gpu);
        };
        if limited {
            for &(_, _, i) in &self.selected {
                observe(&h.processes[i]);
            }
        } else {
            h.processes.iter().for_each(observe);
        }
        self.live.retain(|_, process| process.seen == now);
    }

    pub fn report(&self, seconds: u64) -> Report {
        let cutoff = (self.now - (seconds as f64).min(HOUR)).max(0.);
        let covered = self
            .spans
            .iter()
            .map(|&(a, b)| (b - a.max(cutoff)).max(0.))
            .sum();
        let mut report = Report {
            covered,
            partial: self.limited_at.is_some_and(|at| at > cutoff),
            findings: Vec::new(),
        };
        let Some(&(_, end)) = self.spans.back().filter(|(_, end)| *end == self.now) else {
            return report;
        };
        let mut candidates = Vec::new();
        for (&pid, process) in &self.live {
            if process.last != end {
                continue;
            }
            let mut observations = Summary::default();
            // Exclude any partly expired bin. Inferring a fraction of its
            // traffic or bursts could report an event outside the window.
            let first = process.bins.partition_point(|b| b.start() < cutoff);
            for b in process.bins.range(first..) {
                observations.add(b, process.continuous_since, end);
            }
            observations.detect(self.ram, |kind, observed, score| {
                candidates.push(Candidate {
                    process,
                    pid,
                    kind,
                    observed,
                    score,
                })
            });
        }
        candidates.sort_unstable_by(|a, b| b.score.total_cmp(&a.score).then(a.pid.cmp(&b.pid)));
        // Named and metric-specific questions must still find results left
        // off the short overview. Apply presentation limits in the UI.
        report.findings = candidates
            .into_iter()
            .map(|candidate| Finding {
                name: candidate.process.name.clone(),
                pid: candidate.pid,
                started: candidate.process.started,
                observed: candidate.observed,
                kind: candidate.kind,
            })
            .collect();
        report
    }
}

struct Candidate<'a> {
    process: &'a Process,
    pid: u32,
    kind: Kind,
    observed: f64,
    score: f64,
}

#[derive(Default)]
struct Means {
    seconds: f64,
    cpu: f64,
    ram: f64,
}

impl Means {
    fn include(&mut self, bin: &Bin, seconds: f64) {
        let fraction = seconds / f64::from(bin.seconds);
        self.seconds += seconds;
        self.cpu += f64::from(bin.cpu) * fraction;
        self.ram += bin.memory * fraction;
    }

    fn cpu(&self) -> f64 {
        (self.cpu / self.seconds).min(100.)
    }

    fn ram(&self) -> f64 {
        self.ram / self.seconds
    }
}

#[derive(Default)]
struct Summary {
    whole: Means,
    recent: Means,
    thirds: [Means; 3],
    third: f64,
    cpu_busy: f64,
    bursts: u32,
    peak: f64,
    gpu_seconds: f64,
    gpu_busy: f64,
    gpu: f64,
    writes: f64,
    write_seconds: f64,
    network: f64,
    net_seconds: f64,
}

impl Summary {
    fn add(&mut self, bin: &Bin, continuous_since: u32, end: f64) {
        // Byte totals can span separate measurements. A load or growth
        // trend must not bridge an unobserved pause, failed query or sleep.
        self.writes += bin.writes;
        self.write_seconds += f64::from(bin.write_seconds);
        self.network += bin.network;
        self.net_seconds += f64::from(bin.net_seconds);
        if bin.index < continuous_since {
            return;
        }
        let dt = f64::from(bin.seconds);
        if self.whole.seconds == 0. {
            // The process can have started halfway through its first bin.
            self.third = (end - (bin.start() + SLOT).min(end) + dt) / 3.;
        }
        let early = (self.third - self.whole.seconds).clamp(0., dt);
        let late = (self.whole.seconds + dt - 2. * self.third).clamp(0., dt);
        self.thirds[0].include(bin, early);
        self.thirds[1].include(bin, (dt - early - late).max(0.));
        self.thirds[2].include(bin, late);
        self.whole.include(bin, dt);
        if bin.start() >= end - 60. {
            self.recent.include(bin, dt);
        }
        self.cpu_busy += f64::from(bin.cpu_busy);
        self.bursts += bin.bursts;
        self.peak = self.peak.max(f64::from(bin.peak));
        self.gpu_seconds += f64::from(bin.gpu_seconds);
        self.gpu_busy += f64::from(bin.gpu_busy);
        self.gpu += f64::from(bin.gpu);
    }

    fn detect(&self, total_ram: u64, mut emit: impl FnMut(Kind, f64, f64)) {
        use Kind::*;
        let observed = self.whole.seconds;
        // Compare averages across all thirds, not a possibly anomalous first
        // and last reading. A larger working set alone cannot establish a leak.
        if observed >= MIN_TREND && self.thirds.iter().all(|v| v.seconds > 0.) {
            let [first, middle, last] = &self.thirds;
            let rising = |a: f64, b: f64, c: f64, recent: f64| {
                let delta = c - a;
                b >= a + 0.2 * delta && b <= c - 0.2 * delta && recent >= a + 0.6 * delta
            };
            let (from, to) = (first.ram(), last.ram());
            let delta = to - from;
            if delta >= 96. * MIB
                && (delta >= from * 0.1 || delta >= 256. * MIB)
                && rising(from, middle.ram(), to, self.recent.ram())
            {
                emit(
                    MemoryGrowth {
                        from: from.round() as u64,
                        to: to.round() as u64,
                    },
                    observed,
                    5. + (delta / (96. * MIB)).log2(),
                );
            }
            let (from, to) = (first.cpu(), last.cpu());
            let delta = to - from;
            if to >= 4.
                && delta >= 3.
                && (delta >= from * 0.3 || delta >= 8.)
                && rising(from, middle.cpu(), to, self.recent.cpu())
            {
                emit(CpuGrowth { from, to }, observed, 5. + (delta / 3.).log2());
            }
        }
        if observed >= MIN_LOAD {
            let mean = self.whole.cpu();
            if self.cpu_busy >= observed * BUSY_SHARE {
                if mean >= 5. {
                    emit(SustainedCpu { mean }, observed, 3. + (mean / 5.).log2());
                }
            } else if self.bursts >= 3 {
                emit(
                    CpuBursts {
                        count: self.bursts,
                        peak: self.peak,
                    },
                    observed,
                    3. + (f64::from(self.bursts.min(30)) / 3.).log2(),
                );
            }
            if self.gpu_seconds >= MIN_LOAD
                && self.gpu_seconds >= 0.8 * observed
                && self.gpu_busy >= self.gpu_seconds * BUSY_SHARE
            {
                let mean = (self.gpu / self.gpu_seconds).min(100.);
                if mean >= 25. {
                    emit(
                        SustainedGpu { mean },
                        self.gpu_seconds,
                        3. + (mean / 25.).log2(),
                    );
                }
            }
        }
        if self.recent.seconds >= 30. && total_ram > 0 {
            let avg = self.recent.ram();
            let percent = avg * 100. / total_ram as f64;
            if percent <= 100. && avg >= 512. * MIB && (percent >= 6. || avg >= 2048. * MIB) {
                emit(
                    LargeMemory {
                        bytes: avg.round() as u64,
                        percent,
                    },
                    self.recent.seconds,
                    2. + (avg / (512. * MIB)).log2(),
                );
            }
        }
        if self.write_seconds >= 15.
            && self.writes >= 512. * MIB
            && self.writes >= MIB * self.write_seconds
        {
            emit(
                HeavyWrites {
                    bytes: self.writes.round() as u64,
                },
                self.write_seconds,
                2. + (self.writes / (512. * MIB)).log2(),
            );
        }
        if self.net_seconds >= 15.
            && self.network >= 256. * MIB
            && self.network >= 0.25 * MIB * self.net_seconds
        {
            emit(
                HeavyNetwork {
                    bytes: self.network.round() as u64,
                },
                self.net_seconds,
                2. + (self.network / (256. * MIB)).log2(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::gpu::ProcessGpu;
    use std::time::Duration;

    const MB: u64 = 1 << 20;

    fn sample(count: u32) -> Sample {
        let mut s = Sample::default();
        s.host.processes_valid = true;
        s.host.memory.total = 16 * 1024 * MB;
        s.host.processes = (1..=count)
            .map(|pid| ProcessSample {
                pid,
                name: format!("job{pid}.exe"),
                started: 1000 + u64::from(pid),
                memory: 64 * MB,
                rates_valid: true,
                ..Default::default()
            })
            .collect();
        s
    }

    impl Report {
        fn for_pid(&self, pid: u32) -> impl Iterator<Item = Kind> + '_ {
            self.findings
                .iter()
                .filter(move |f| f.pid == pid)
                .map(|f| f.kind)
        }
    }

    #[test]
    fn finds_a_nonleader_rising_in_both_metrics_but_not_an_isolated_spike() {
        let start = Instant::now();
        let mut tracker = Tracker::default();
        let mut s = sample(3);
        for t in 0..=300 {
            let p = &mut s.host.processes;
            p[0].cpu_pct = 45.;
            p[0].memory = 2048 * MB;
            p[1].cpu_pct = 1. + t as f32 / 30.;
            p[1].memory = (64 + t) * MB;
            p[2].cpu_pct = if t == 205 { 40. } else { 0. };
            p[2].memory = if t == 205 { 1800 * MB } else { 50 * MB };
            tracker.push(start + Duration::from_secs(t), &s, t != 0);
        }
        let r = tracker.report(900);
        assert_eq!(r.covered, 300.);
        assert!(
            r.for_pid(2)
                .any(|k| matches!(k, Kind::MemoryGrowth { from, to }
            if (110..120).contains(&(from/MB)) && (310..320).contains(&(to/MB))))
        );
        assert!(
            r.for_pid(2)
                .any(|k| matches!(k, Kind::CpuGrowth { from, to }
            if (2.5..2.9).contains(&from) && (9.1..9.5).contains(&to)))
        );
        assert!(r.for_pid(3).next().is_none());
    }

    #[test]
    fn means_use_elapsed_time_and_gpu_requires_measured_coverage() {
        let start = Instant::now();
        let mut tracker = Tracker::default();
        let mut s = sample(3);
        tracker.push(start, &s, false);
        for i in 0..24 {
            for dt in [1, 5] {
                s.host.processes[0].cpu_pct = if dt == 1 { 4. } else { 12. };
                s.host.processes[0].memory = 1024 * MB;
                for pid in [2, 3] {
                    s.gpu.processes.insert(
                        pid,
                        ProcessGpu {
                            usage_pct: (pid == 2 || i < 15).then_some(42.),
                            ..Default::default()
                        },
                    );
                }
                tracker.push(start + Duration::from_secs(i * 5 + dt), &s, true);
            }
        }
        let r = tracker.report(900);
        assert!(
            r.for_pid(1)
                .any(|k| matches!(k, Kind::SustainedCpu { mean } if (mean - 10.4).abs() < 1e-5))
        );
        assert!(
            r.for_pid(1)
                .any(|k| matches!(k, Kind::LargeMemory { bytes, percent }
            if bytes == 1024 * MB && percent == 6.25))
        );
        assert_eq!(r.for_pid(2).next(), Some(Kind::SustainedGpu { mean: 42. }));
        assert!(r.for_pid(3).next().is_none());
    }

    #[test]
    fn bursts_rearm_only_after_calm_and_a_reused_pid_starts_fresh() {
        let mut s = sample(1);
        let start = Instant::now();
        let mut tracker = Tracker::default();
        for t in 0..=180 {
            s.host.processes[0].cpu_pct = match t % 60 {
                14 | 16 | 18 => 21.,
                15 => 10.,
                17 => 0.,
                _ => 1.,
            };
            tracker.push(start + Duration::from_secs(t), &s, t != 0);
        }
        assert_eq!(
            tracker.report(900).for_pid(1).next(),
            Some(Kind::CpuBursts {
                count: 3,
                peak: 21.
            })
        );
        s.host.processes[0].started += 1;
        tracker.push(start + Duration::from_secs(181), &s, true);
        assert!(tracker.report(900).findings.is_empty());
        s.host.processes.clear();
        tracker.push(start + Duration::from_secs(182), &s, true);
        assert!(tracker.live.is_empty());
    }

    #[test]
    fn unsupported_rates_pauses_missing_queries_and_sleep_are_never_integrated() {
        let mut s = sample(2);
        for p in &mut s.host.processes {
            p.write_bps = 100 * MB;
            p.cpu_pct = 15.;
        }
        s.host.processes[1].disk_specific = true;
        s.host.processes[1].network_bps = Some(50 * MB);
        let start = Instant::now();
        let mut tracker = Tracker::default();
        for t in [0, 5, 10, 15, 20, 25, 30, 100, 105, 110, 115, 120] {
            s.host.processes_valid = t != 110;
            tracker.push(start + Duration::from_secs(t), &s, t != 0 && t != 15);
        }
        let r = tracker.report(900);
        assert_eq!(r.covered, 35.);
        assert!(r.for_pid(1).next().is_none());
        assert!(
            r.for_pid(2)
                .any(|k| k == Kind::HeavyWrites { bytes: 3500 * MB })
        );
        assert!(
            r.for_pid(2)
                .any(|k| k == Kind::HeavyNetwork { bytes: 1750 * MB })
        );
        assert!(r.findings.iter().all(|f| f.observed == 35.));
    }

    #[test]
    fn all_windows_expire_old_activity_but_keep_every_named_result() {
        let start = Instant::now();
        let mut tracker = Tracker::default();
        let mut s = sample(12);
        for p in &mut s.host.processes[1..] {
            p.name = "batch.exe".into();
            p.cpu_pct = 7.;
            p.memory = 1024 * MB;
        }
        for t in (0..=3660).step_by(5) {
            let p = &mut s.host.processes[0];
            p.network_bps = Some(if [5, 1200, 2200].contains(&t) {
                100 * MB
            } else {
                0
            });
            tracker.push(start + Duration::from_secs(t), &s, t != 0);
        }
        for (seconds, bytes) in [(900, 0), (1800, 500 * MB), (3600, 1000 * MB)] {
            let r = tracker.report(seconds);
            assert_eq!(r.covered, seconds as f64);
            assert_eq!(
                r.for_pid(1).next(),
                (bytes > 0).then_some(Kind::HeavyNetwork { bytes })
            );
            assert_eq!(
                r.findings.iter().filter(|f| f.name == "batch.exe").count(),
                22
            );
        }
        assert!(tracker.live.values().all(|p| p.bins.len() <= 121));
    }

    #[test]
    fn a_bad_row_preserves_measured_bytes_but_restarts_load_in_the_same_bin() {
        let t = Instant::now();
        let mut tracker = Tracker::default();
        let mut s = sample(1);
        for i in 0..=130 {
            let p = &mut s.host.processes[0];
            p.write_bps = 10 * MB;
            p.disk_specific = true;
            p.network_bps = Some(5 * MB);
            p.cpu_pct = if i == 78 { f32::NAN } else { 13. };
            p.rates_valid = i != 76;
            if i == 87 {
                p.name = "Process 1".into();
            } else if i == 88 {
                p.name = "job1.exe".into();
            }
            tracker.push(t + Duration::from_secs(i), &s, i != 0);
        }
        let r = tracker.report(900);
        assert_eq!(r.findings.len(), 2);
        assert!(r.findings.iter().all(|f| f.observed == 128.));
        assert!(
            r.for_pid(1)
                .any(|k| k == Kind::HeavyWrites { bytes: 1280 * MB })
        );
        assert!(
            r.for_pid(1)
                .any(|k| k == Kind::HeavyNetwork { bytes: 640 * MB })
        );
        for i in 131..=138 {
            tracker.push(t + Duration::from_secs(i), &s, true);
        }
        assert!(
            tracker
                .report(900)
                .findings
                .iter()
                .any(|f| f.observed == 60. && matches!(f.kind, Kind::SustainedCpu { mean: 13. }))
        );
    }

    #[test]
    fn rising_usage_and_sustained_usage_can_both_answer_direct_questions() {
        let t = Instant::now();
        let mut tracker = Tracker::default();
        let mut s = sample(1);
        for i in (0..=300).step_by(5) {
            let p = &mut s.host.processes[0];
            p.cpu_pct = 5. + i as f32 / 20.;
            p.memory = (1024 + i * 4) * MB;
            tracker.push(t + Duration::from_secs(i), &s, i != 0);
        }
        let r = tracker.report(900);
        assert!(r.for_pid(1).any(|k| matches!(k, Kind::CpuGrowth { .. })));
        assert!(r.for_pid(1).any(|k| matches!(k, Kind::SustainedCpu { .. })));
        assert!(r.for_pid(1).any(|k| matches!(k, Kind::MemoryGrowth { .. })));
        assert!(r.for_pid(1).any(|k| matches!(k, Kind::LargeMemory { .. })));
    }

    #[test]
    fn trickle_traffic_is_not_heavy_even_when_the_absolute_total_is_large() {
        let t = Instant::now();
        let mut tracker = Tracker::default();
        let mut s = sample(1);
        s.host.processes[0].network_bps = Some(MB / 8);
        s.host.processes[0].write_bps = MB / 4;
        s.host.processes[0].disk_specific = true;
        for i in (0..=3600).step_by(5) {
            tracker.push(t + Duration::from_secs(i), &s, i != 0);
        }
        assert!(tracker.report(3600).findings.is_empty());
    }

    #[test]
    fn overload_keeps_existing_identities_and_marks_only_affected_windows() {
        let t = Instant::now();
        let mut tracker = Tracker::default();
        let mut s = sample(MAX_PROCESSES as u32 + 1);
        let extra = s.host.processes.remove(0);
        tracker.push(t, &s, false);
        tracker.push(t + Duration::from_secs(5), &s, true);
        assert!(!tracker.report(900).partial);
        s.host.processes.reverse();
        s.host.processes.insert(0, extra);
        tracker.push(t + Duration::from_secs(10), &s, true);
        assert!(tracker.report(900).partial);
        assert_eq!(tracker.live.len(), MAX_PROCESSES);
        assert!(!tracker.live.contains_key(&1));
        assert!(tracker.live.contains_key(&(MAX_PROCESSES as u32 + 1)));
        tracker.push(t + Duration::from_secs(910), &s, false);
        assert!(!tracker.report(900).partial);
        assert!(tracker.report(1800).partial);
    }

    #[test]
    #[ignore = "manual synthetic hot-path measurement"]
    fn measure_hour_at_half_second_cadence() {
        let mut s = sample(512);
        for p in &mut s.host.processes {
            p.cpu_pct = if p.pid < 5 { 7. } else { 0.01 };
            p.disk_specific = true;
            p.network_bps = Some(0);
            if p.pid % 8 == 0 {
                s.gpu.processes.insert(
                    p.pid,
                    ProcessGpu {
                        usage_pct: Some(0.),
                        ..Default::default()
                    },
                );
            }
        }
        let start = Instant::now();
        let mut tracker = Tracker::default();
        for i in 0..=7200 {
            tracker.push(start + Duration::from_millis(i * 500), &s, i != 0);
        }
        let per_tick = start.elapsed() / 7200;
        let bins = tracker
            .live
            .values()
            .map(|p| p.bins.capacity())
            .sum::<usize>()
            * size_of::<Bin>();
        let start = Instant::now();
        for _ in 0..32 {
            std::hint::black_box(WINDOWS.map(|w| tracker.report(w)));
        }
        eprintln!(
            "512 jobs, 1 hour: {per_tick:?} per tick, {bins} allocated bin bytes, {:?} per three reports",
            start.elapsed() / 32
        );
    }
}

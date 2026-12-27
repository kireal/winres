//! Time-based history. Sampling speed can change while a graph is open.
//! Missing counters remain gaps and different power scopes never mix.
use crate::telemetry::{Rail, Sample};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::Instant,
};

pub type AdapterId = (u64, u32);
pub(crate) const MAX_INTERVAL: f32 = 7.5;
const MAX_SECONDS: u64 = 900;
// At 500 ms include both previous-frame endpoints, one clip guard and the
// newest observation sliding in from the right.
const MAX_RECORDS: usize = MAX_SECONDS as usize * 2 + 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Metric {
    Cpu,
    CpuTemp,
    Memory,
    Commit,
    Gpu(AdapterId),
    Vram(AdapterId),
    Power(Rail),
    CpuPower,
    GpuPower,
    Download,
    Upload,
    Read,
    Write,
}
#[derive(Clone, Debug)]
struct Adapter {
    id: AdapterId,
    load: Option<f32>,
    memory: Option<f32>,
}

struct Record {
    at: Instant,
    cpu: Option<f32>,
    cpu_temp: Option<f32>,
    temp_source: Option<&'static str>,
    system_source: Option<&'static str>,
    memory: Option<f32>,
    commit: Option<f32>,
    gpus: Vec<Adapter>,
    power: (Rail, Option<f32>),
    cpu_w: Option<f32>,
    gpu_w: Option<f32>,
    network_valid: bool,
    disk_valid: bool,
    down: f32,
    up: f32,
    read: f32,
    write: f32,
}

pub fn percent(used: u64, total: u64) -> Option<f32> {
    (total > 0).then(|| ((used as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32)
}

impl Record {
    fn from_sample(at: Instant, data: &Sample) -> Self {
        let h = &data.host;
        let m = &h.memory;
        Self {
            at,
            cpu: h.cpu_valid.then_some(h.cpu_pct),
            cpu_temp: data.power.cpu_temp_c,
            temp_source: data.power.temp_source,
            system_source: data.power.total_source,
            network_valid: h.network.valid,
            disk_valid: h.disk.valid,
            memory: percent(m.used, m.total),
            commit: percent(m.commit_used, m.commit_limit),
            gpus: data
                .gpu
                .adapters
                .iter()
                .map(|g| Adapter {
                    id: (g.luid, g.physical_index),
                    load: g.usage_pct,
                    memory: g.vram_used.and_then(|v| percent(v, g.vram_total)),
                })
                .collect(),
            power: data.power_reading(),
            cpu_w: data.power.cpu_watts,
            gpu_w: data.board_watts(),
            down: h.network.down_bps as f32,
            up: h.network.up_bps as f32,
            read: h.disk.read_bps as f32,
            write: h.disk.write_bps as f32,
        }
    }

    fn value(&self, metric: Metric) -> Option<f32> {
        match metric {
            Metric::Cpu => self.cpu,
            Metric::CpuTemp => self.cpu_temp,
            Metric::Memory => self.memory,
            Metric::Commit => self.commit,
            Metric::Gpu(id) => self.gpus.iter().find(|g| g.id == id)?.load,
            Metric::Vram(id) => self.gpus.iter().find(|g| g.id == id)?.memory,
            Metric::Power(rail) => self.power.1.filter(|_| self.power.0 == rail),
            Metric::CpuPower => self.cpu_w,
            Metric::GpuPower => self.gpu_w,
            Metric::Download => self.network_valid.then_some(self.down),
            Metric::Upload => self.network_valid.then_some(self.up),
            Metric::Read => self.disk_valid.then_some(self.read),
            Metric::Write => self.disk_valid.then_some(self.write),
        }
        .filter(|v| v.is_finite() && *v >= 0.0)
    }
}

#[derive(Default)]
pub struct History {
    records: VecDeque<Record>,
    // The timestamp alone positions the oldest retained rate at its midpoint.
    before_first: Option<Instant>,
    // Reuse filtered timestamps and weighted statistics across animation and input frames.
    traces: RefCell<HashMap<(Metric, u64), Arc<Series>>>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub min: f32,
    pub max: f32,
    pub avg: f32,
    weight: f32,
    pub count: usize,
}

impl Stats {
    pub fn add(&mut self, v: f32, weight: f32) {
        self.min = if self.count == 0 { v } else { self.min.min(v) };
        self.max = self.max.max(v);
        self.count += 1;
        self.weight += weight;
        if self.weight > 0.0 {
            self.avg += (v - self.avg) * weight / self.weight;
        } else {
            self.avg = v;
        }
    }
}

/// Oldest first, in seconds before the most recent sample. Drawing includes
/// the previous frame's visible portion plus the segment crossing its left
/// edge. Statistics include only the current window.
#[derive(Default)]
pub struct Series {
    pub points: Vec<(f32, Option<f32>)>,
    pub seconds: f32,
    pub previous_seconds: f32,
    pub(crate) leading_step: f32,
    pub stats: Stats,
}

impl History {
    pub fn push(&mut self, at: Instant, data: &Sample) {
        self.traces.get_mut().clear();
        self.records.push_back(Record::from_sample(at, data));
        self.trim(at);
    }

    pub fn append(&mut self, mut incoming: Self) {
        if incoming.records.is_empty() {
            return;
        }
        self.traces.get_mut().clear();
        // A complete window may already have accumulated in the sampling
        // thread while the UI was hidden.
        if incoming.before_first.is_some() {
            self.records.clear();
            self.before_first = incoming.before_first;
        }
        self.records.append(&mut incoming.records);
        self.trim(self.records.back().unwrap().at);
    }

    fn trim(&mut self, end: Instant) {
        let remove = self
            .draw_start(end, MAX_SECONDS as f32)
            .max(self.records.len().saturating_sub(MAX_RECORDS));
        if remove > 0 {
            let prev = self.records[remove - 1].at;
            let dt = self.records[remove].at.duration_since(prev).as_secs_f32();
            self.before_first = (dt <= MAX_INTERVAL).then_some(prev);
            self.records.drain(..remove);
        }
    }

    fn draw_start(&self, end: Instant, window: f32) -> usize {
        // At tween=0 the left edge is still one sample interval farther back.
        // Keep the frame that is sliding out, plus one adjacent point. This
        // matters when 5 s polling jitter moves a sample just past a 30 s cut.
        let age = |r: &Record| end.duration_since(r.at).as_secs_f32();
        let step = self
            .records
            .iter()
            .rev()
            .nth(1)
            .map(age)
            .filter(|dt| *dt <= MAX_INTERVAL)
            .unwrap_or_default();
        let first = self.records.partition_point(|r| age(r) >= window + step);
        let Some(i) = first.checked_sub(1) else {
            return 0;
        };
        if age(&self.records[i]) > window
            && age(&self.records[i]) - age(&self.records[first]) > MAX_INTERVAL
        {
            first
        } else {
            i
        }
    }

    pub fn elapsed_seconds(&self) -> u64 {
        self.records
            .front()
            .zip(self.records.back())
            .map_or(0, |(a, b)| {
                b.at.duration_since(a.at).as_secs().min(MAX_SECONDS)
            })
    }

    pub fn series(&self, metric: Metric, window: u64) -> Arc<Series> {
        let mut traces = self.traces.borrow_mut();
        traces
            .entry((metric, window))
            .or_insert_with(|| Arc::new(self.build_series(metric, window)))
            .clone()
    }

    fn build_series(&self, metric: Metric, window: u64) -> Series {
        let Some(end) = self.records.back().map(|r| r.at) else {
            return Series {
                seconds: 5.0,
                previous_seconds: 5.0,
                ..Default::default()
            };
        };
        let age = |r: &Record| end.duration_since(r.at).as_secs_f32();
        let window = window.clamp(5, MAX_SECONDS) as f32;
        let start = self.records.partition_point(|r| age(r) > window);
        let draw_start = self.draw_start(end, window);
        // A CPU zone and a die sensor can disagree even at the same instant.
        // Likewise, PSU input and output measure different points. Keep the
        // most recent source in view through brief gaps without blending them.
        let source = |r: &Record| match metric {
            Metric::CpuTemp => r.temp_source,
            Metric::Power(Rail::System) => r.system_source,
            _ => None,
        };
        let selected = match metric {
            Metric::CpuTemp | Metric::Power(Rail::System) => self
                .records
                .range(start..)
                .rev()
                .find(|r| r.value(metric).is_some())
                .and_then(source),
            _ => None,
        };
        let reading = |r: &Record| r.value(metric).filter(|_| source(r) == selected);
        let leading_step = draw_start
            .checked_sub(1)
            .map(|i| self.records[i].at)
            .or(self.before_first)
            .map(|at| self.records[draw_start].at.duration_since(at).as_secs_f32())
            .filter(|&dt| dt <= MAX_INTERVAL)
            .unwrap_or_default();
        // Start the plot at the first real observation, while retaining
        // the priming timestamp for interval weights.
        let first = self
            .records
            .iter()
            .take(2)
            .find(|r| r.memory.is_some() || r.cpu.is_some() || r.power.1.is_some())
            .unwrap_or_else(|| self.records.front().unwrap());
        // After trimming, retain the full span of the previous frame. Using
        // just the oldest surviving sample can briefly shrink a 15 min plot.
        let span = self
            .before_first
            .map_or_else(|| age(first), |at| end.duration_since(at).as_secs_f32());
        let step = self.records.iter().rev().nth(1).map_or(0., age);
        let mut result = Series {
            seconds: span.clamp(5.0, window),
            previous_seconds: (span - step).clamp(5.0, window),
            leading_step,
            points: Vec::with_capacity(self.records.len() - draw_start),
            ..Default::default()
        };
        for record in self.records.range(draw_start..start) {
            result.points.push((age(record), reading(record)));
        }
        // Deltas describe the interval ending at a sample. Weight by elapsed
        // time (clipped to the visible range), excluding gaps such as sleep.
        let mut previous = start.checked_sub(1).map(|i| age(&self.records[i]));
        for record in self.records.range(start..) {
            let seconds = age(record);
            let value = reading(record);
            let weight = previous
                .filter(|last| last - seconds <= MAX_INTERVAL)
                .map_or(0.0, |last| (last.min(window) - seconds).max(0.0));
            previous = Some(seconds);
            if let Some(v) = value {
                result.stats.add(v, weight);
            }
            result.points.push((seconds, value));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn temperature_and_system_charts_preserve_gaps_and_separate_sources() {
        let mut data = Sample::default();
        let mut history = History::default();
        let start = Instant::now();
        for (i, (cpu, temp, system, watts)) in [
            (Some("Zone"), Some(41.), Some("PSU output"), Some(101.)),
            (Some("Die"), Some(60.), Some("PSU input"), Some(200.)),
            (Some("Die"), Some(65.), Some("PSU input"), Some(220.)),
            (None, None, None, None),
        ]
        .into_iter()
        .enumerate()
        {
            data.power.temp_source = cpu;
            data.power.cpu_temp_c = temp;
            data.power.total_source = system;
            data.power.total_watts = watts;
            history.push(start + Duration::from_secs(i as u64), &data);
        }
        for (metric, avg) in [(Metric::CpuTemp, 62.5), (Metric::Power(Rail::System), 210.)] {
            let series = history.series(metric, 60);
            assert_eq!(series.stats.count, 2);
            assert_eq!(series.stats.avg, avg);
            assert_eq!(series.points[0].1, None);
            assert_eq!(series.points[3].1, None);
        }
    }

    #[test]
    fn history_respects_time_spans_and_missing_values() {
        let mut data = Sample::default();
        let mut history = History::default();
        let t = Instant::now();
        for (offset, watts) in [(0, None), (2, Some(110.0)), (7, Some(120.0)), (8, None)] {
            data.power.cpu_watts = watts;
            history.push(t + Duration::from_secs(offset), &data);
        }
        let s = history.series(Metric::CpuPower, 60);
        assert_eq!(s.stats.count, 2);
        assert!((s.stats.avg - (110.0 * 2.0 + 120.0 * 5.0) / 7.0).abs() < 0.001);
        assert_eq!(s.points.last(), Some(&(0.0, None)));
        assert_eq!(history.series(Metric::CpuPower, 5).stats.count, 1);
        assert_eq!(
            history.series(Metric::Power(Rail::System), 60).stats.count,
            0
        );
        history.push(t + Duration::from_secs(1_000), &data);
        assert_eq!(history.records.len(), 1);
    }

    #[test]
    fn redraws_reuse_the_same_trace_until_a_sample_arrives() {
        let mut h = History::default();
        let t = Instant::now();
        h.push(t, &Sample::default());
        let before = h.series(Metric::Cpu, 60);
        assert!(Arc::ptr_eq(&before, &h.series(Metric::Cpu, 60)));
        let mut incoming = History::default();
        incoming.push(t + Duration::from_secs(2), &Sample::default());
        h.append(incoming);
        assert!(!Arc::ptr_eq(&before, &h.series(Metric::Cpu, 60)));
    }

    #[test]
    fn offscreen_guard_is_only_geometry_and_partial_weight_is_clipped() {
        let t = Instant::now();
        let mut h = History::default();
        let mut sample = Sample::default();
        sample.host.cpu_valid = true;
        for n in [0, 5, 10, 15, 20, 25, 30, 33] {
            sample.host.cpu_pct = match n {
                0 => 99.0,
                5 => 40.0,
                _ => 10.0,
            };
            h.push(t + Duration::from_secs(n), &sample);
        }
        let s = h.series(Metric::Cpu, 30);
        assert_eq!(s.points[0], (33.0, Some(99.0)));
        assert_eq!(s.points.len(), 8);
        assert_eq!((s.stats.count, s.stats.min, s.stats.max), (7, 10.0, 40.0));
        assert_eq!(s.stats.weight, 30.0);
        assert!((s.stats.avg - 12.0).abs() < 0.001);
    }

    #[test]
    fn full_history_keeps_one_predecessor_across_appends_without_shrinking() {
        let t = Instant::now();
        let mut h = History::default();
        let mut sample = Sample::default();
        sample.host.cpu_valid = true;
        for offset in (0..=910).step_by(5).chain([911]) {
            let mut incoming = History::default();
            incoming.push(t + Duration::from_secs(offset), &sample);
            h.append(incoming);
        }
        let s = h.series(Metric::Cpu, 900);
        assert_eq!(h.elapsed_seconds(), 900);
        assert_eq!(s.seconds, 900.0);
        assert_eq!(s.previous_seconds, 900.0);
        assert_eq!(s.leading_step, 5.0);
        assert_eq!(s.points[0].0, 901.0);
        assert_eq!(s.points[1].0, 896.0);
        assert_eq!(s.stats.count + 1, s.points.len());
        assert_eq!(s.stats.weight, 900.0);
        assert_eq!(s.points.iter().filter(|p| p.0 > 900.0).count(), 1);
    }

    #[test]
    fn zero_capacity_is_not_a_zero_reading() {
        assert_eq!(percent(2, 0), None);
        assert_eq!(percent(6, 12), Some(50.0));
        assert_eq!(percent(120, 100), Some(100.0));
    }
}

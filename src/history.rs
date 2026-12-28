//! Time-based history. Sampling speed can change while a graph is open.
//! Missing counters remain gaps and different power scopes never mix.
mod spike;
mod viewer;
use crate::telemetry::{Rail, Sample};
pub(crate) use spike::Spike;
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};
pub(crate) use viewer::Plot;

pub type AdapterId = (u64, u32);
const MAX_GAP: Duration = Duration::from_millis(7500);
pub(crate) const MAX_INTERVAL: f32 = MAX_GAP.as_secs_f32();
pub(crate) const MAX_SECONDS: u64 = 3600;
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
    fn source(&self, metric: Metric) -> Option<&'static str> {
        match metric {
            Metric::CpuTemp => self.temp_source,
            Metric::Power(Rail::System) => self.system_source,
            _ => None,
        }
    }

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
    traces: RefCell<HashMap<(Metric, u64), TraceCache>>,
}

// The chart's mesh cache still owns the last frame during a new sample.
// Alternate two buffers to reuse 7,200-point vectors without changing a
// snapshot held by a chart. Drop unused metrics/windows on the next tick.
#[derive(Default)]
struct TraceCache {
    current: Arc<Series>,
    spare: Arc<Series>,
    fresh: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub min: f32,
    pub max: f32,
    pub avg: f32,
    weight: f64,
    weighted_sum: f64,
    pub count: usize,
}

impl Stats {
    fn add(&mut self, v: f32, weight: f64) {
        self.min = if self.count == 0 { v } else { self.min.min(v) };
        self.max = self.max.max(v);
        self.count += 1;
        self.weight += weight;
        self.weighted_sum += f64::from(v) * weight;
        self.avg = if self.weight > 0.0 {
            (self.weighted_sum / self.weight) as f32
        } else {
            v
        };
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
    pub(crate) spike: Option<Spike>,
}

impl History {
    // Native charts and the web projection must not combine SMC and HID
    // temperatures or distinct system-power keys, even through missing polls.
    fn selected_source(&self, metric: Metric, start: usize) -> Option<&'static str> {
        match metric {
            Metric::CpuTemp | Metric::Power(Rail::System) => self
                .records
                .range(start..)
                .rev()
                .find(|r| r.value(metric).is_some())
                .and_then(|r| r.source(metric)),
            _ => None,
        }
    }

    /// Keep the CPU detail layout through one missed poll, without carrying
    /// forward an old temperature or crossing a pause in sampling.
    pub(crate) fn recent_temperature_source(&self) -> Option<&'static str> {
        let newest = self.records.back()?.at;
        self.records.iter().rev().take(2).find_map(|row| {
            (newest.duration_since(row.at) <= MAX_GAP && row.value(Metric::CpuTemp).is_some())
                .then_some(row.temp_source.unwrap_or("CPU"))
        })
    }

    fn invalidate(&mut self) {
        self.traces
            .get_mut()
            .retain(|_, trace| std::mem::take(&mut trace.fresh));
    }

    pub fn push(&mut self, at: Instant, data: &Sample) {
        self.invalidate();
        self.records.push_back(Record::from_sample(at, data));
        self.trim(at);
    }

    pub fn append(&mut self, mut incoming: Self) {
        if incoming.records.is_empty() {
            return;
        }
        self.invalidate();
        // A complete window may already have accumulated in the sampling
        // thread while the UI was hidden.
        if self.records.is_empty() || incoming.before_first.is_some() {
            self.records = incoming.records;
            self.before_first = incoming.before_first;
            return;
        }
        // A partial batch can still be thousands of samples. Make room
        // before appending so waking the UI doesn't double the ring buffer.
        let overflow = (self.records.len() + incoming.records.len()).saturating_sub(MAX_RECORDS);
        if overflow > 0 {
            let first = self
                .records
                .get(overflow)
                .unwrap_or(&incoming.records[0])
                .at;
            self.discard_prefix(overflow, first);
        }
        self.records.append(&mut incoming.records);
        self.trim(self.records.back().unwrap().at);
    }

    fn trim(&mut self, end: Instant) {
        let remove = self
            .draw_start(end, Duration::from_secs(MAX_SECONDS))
            .max(self.records.len().saturating_sub(MAX_RECORDS));
        if remove > 0 {
            self.discard_prefix(remove, self.records[remove].at);
        }
    }

    fn discard_prefix(&mut self, remove: usize, first: Instant) {
        let prev = self.records[remove - 1].at;
        self.before_first = (first.duration_since(prev) <= MAX_GAP).then_some(prev);
        self.records.drain(..remove);
    }

    fn draw_start(&self, end: Instant, window: Duration) -> usize {
        // At tween=0 the left edge is still one sample interval farther back.
        // Keep the frame that is sliding out, plus one adjacent point. This
        // matters when 5 s polling jitter moves a sample just past a 30 s cut.
        let age = |r: &Record| end.duration_since(r.at);
        let step = self
            .records
            .iter()
            .rev()
            .nth(1)
            .map(age)
            .filter(|&dt| dt <= MAX_GAP)
            .unwrap_or_default();
        let edge = window + step;
        let first = self.records.partition_point(|r| age(r) >= edge);
        let Some(i) = first.checked_sub(1) else {
            return 0;
        };
        if age(&self.records[i]) > window
            && self.records[first].at.duration_since(self.records[i].at) > MAX_GAP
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
        let window = window.clamp(5, MAX_SECONDS);
        let mut traces = self.traces.borrow_mut();
        let trace = traces.entry((metric, window)).or_default();
        if !trace.fresh {
            std::mem::swap(&mut trace.current, &mut trace.spare);
            if let Some(series) = Arc::get_mut(&mut trace.current) {
                let points = std::mem::take(&mut series.points);
                *series = self.build_series(metric, window, points);
            } else {
                trace.current = Arc::new(self.build_series(metric, window, Vec::new()));
            }
            trace.fresh = true;
        }
        trace.current.clone()
    }

    fn build_series(
        &self,
        metric: Metric,
        window: u64,
        mut points: Vec<(f32, Option<f32>)>,
    ) -> Series {
        let Some(end) = self.records.back().map(|r| r.at) else {
            return Series {
                seconds: 5.0,
                previous_seconds: 5.0,
                ..Default::default()
            };
        };
        // At one hour f32 rounds an observation just outside the window
        // onto the boundary. Keep exact timestamps until drawing the trace.
        let age = |r: &Record| end.duration_since(r.at);
        let window = Duration::from_secs(window);
        let start = self.records.partition_point(|r| age(r) > window);
        let draw_start = self.draw_start(end, window);
        let selected = self.selected_source(metric, start);
        let reading = |r: &Record| r.value(metric).filter(|_| r.source(metric) == selected);
        let leading_step = draw_start
            .checked_sub(1)
            .map(|i| self.records[i].at)
            .or(self.before_first)
            .map(|at| self.records[draw_start].at.duration_since(at))
            .filter(|&dt| dt <= MAX_GAP)
            .map(|dt| dt.as_secs_f32())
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
        // just the oldest surviving sample can briefly shrink a full plot.
        let span = self
            .before_first
            .map_or_else(|| age(first), |at| end.duration_since(at));
        let step = self.records.iter().rev().nth(1).map_or(Duration::ZERO, age);
        let visible =
            |duration: Duration| duration.clamp(Duration::from_secs(5), window).as_secs_f32();
        points.clear();
        let needed = self.records.len() - draw_start;
        if points.capacity() < needed {
            points.reserve_exact(needed.next_power_of_two().min(MAX_RECORDS));
        }
        let mut result = Series {
            seconds: visible(span),
            previous_seconds: visible(span.saturating_sub(step)),
            leading_step,
            points,
            ..Default::default()
        };
        for record in self.records.range(draw_start..start) {
            // Rounding must not make an off-screen guard a hover target.
            let guard = age(record).as_secs_f32().max(result.seconds.next_up());
            result.points.push((guard, reading(record)));
        }
        // Deltas describe the interval ending at a sample. Weight by elapsed
        // time (clipped to the visible range), excluding gaps such as sleep.
        let mut previous = start.checked_sub(1).map(|i| self.records[i].at);
        for record in self.records.range(start..) {
            let seconds = age(record);
            let value = reading(record);
            let weight = previous
                .map(|at| record.at.duration_since(at))
                .filter(|&dt| dt <= MAX_GAP)
                .map_or(0.0, |dt| dt.min(window - seconds).as_secs_f64());
            previous = Some(record.at);
            if let Some(v) = value {
                result.stats.add(v, weight);
            }
            result.points.push((seconds.as_secs_f32(), value));
        }
        if let Some((index, quiet, interval)) = result.excursion(metric) {
            let row = &self.records[draw_start + index];
            let other = match metric {
                Metric::Cpu => Metric::Memory,
                Metric::Gpu(_) => Metric::Cpu,
                Metric::Download => Metric::Upload,
                Metric::Upload => Metric::Download,
                Metric::Read => Metric::Write,
                Metric::Write => Metric::Read,
                _ => unreachable!(),
            };
            result.spike = Some(Spike {
                at: row.at,
                index,
                quiet,
                interval,
                metric,
                value: result.stats.max,
                concurrent: row.value(other).map(|v| (other, v)),
            });
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::gpu::GpuAdapter;

    #[test]
    fn half_second_history_covers_both_long_windows_and_every_metric() {
        let mut s = Sample::default();
        s.host.cpu_valid = true;
        s.host.memory.used = 10;
        s.host.memory.total = 40;
        s.host.memory.commit_used = 12;
        s.host.memory.commit_limit = 24;
        s.host.network.valid = true;
        s.host.network.down_bps = 100;
        s.host.network.up_bps = 200;
        s.host.disk.valid = true;
        s.host.disk.read_bps = 300;
        s.host.disk.write_bps = 400;
        s.power.temp_source = Some("Die");
        s.power.cpu_temp_c = Some(62.);
        s.power.total_source = Some("PSU input");
        s.gpu.adapters = vec![
            GpuAdapter {
                luid: 7,
                dedicated: true,
                usage_pct: Some(80.),
                vram_used: Some(3),
                vram_total: 4,
                ..Default::default()
            },
            GpuAdapter {
                luid: 7,
                physical_index: 1,
                usage_pct: Some(15.),
                vram_used: Some(1),
                vram_total: 8,
                ..Default::default()
            },
        ];
        let start = Instant::now();
        let mut batch = History::default();
        for n in 0..=7204 {
            s.host.cpu_pct = match n {
                0..=3 => 99., // Outside the hour, including the clip guard.
                4..=3604 => 10.,
                _ => 30.,
            };
            s.power.total_watts = (n % 4 == 0).then_some(110.);
            s.power.cpu_watts = (n % 4 != 3).then_some(75.);
            let board = s.gpu.adapters.iter_mut().find(|a| a.dedicated).unwrap();
            board.power_w = (n % 4 != 2).then_some(30.);
            s.gpu.adapters.swap(0, 1);
            batch.push(start + Duration::from_millis(n * 500), &s);
        }
        let mut history = History::default();
        history.push(start, &Sample::default());
        history.append(batch);
        assert_eq!(history.elapsed_seconds(), 3600);
        assert!(history.records.len() <= MAX_RECORDS);
        for window in [1800, 3600] {
            let n = window as usize * 2;
            let cpu = history.series(Metric::Cpu, window);
            assert_eq!(cpu.stats.avg, if window == 1800 { 30. } else { 20. });
            assert_eq!((cpu.stats.min, cpu.stats.max), (10., 30.));
            assert_eq!(cpu.points.len(), n + 2);
            assert_eq!(cpu.points[0].0, window as f32 + 0.5);
            assert_eq!(cpu.leading_step, 0.5);
            assert_eq!(cpu.previous_seconds, window as f32);
            assert_eq!(cpu.seconds, window as f32);
            for (metric, avg) in [
                (Metric::CpuTemp, 62.),
                (Metric::Memory, 25.),
                (Metric::Commit, 50.),
                (Metric::Gpu((7, 0)), 80.),
                (Metric::Gpu((7, 1)), 15.),
                (Metric::Vram((7, 0)), 75.),
                (Metric::Vram((7, 1)), 12.5),
                (Metric::Download, 100.),
                (Metric::Upload, 200.),
                (Metric::Read, 300.),
                (Metric::Write, 400.),
            ] {
                let stats = history.series(metric, window).stats;
                assert_eq!(
                    (stats.avg, stats.count, stats.weight),
                    (avg, n + 1, window as f64),
                    "{metric:?}"
                );
            }
            for (metric, watts, count) in [
                (Metric::Power(Rail::System), 110., n / 4 + 1),
                (Metric::Power(Rail::Components), 105., n / 4),
                (Metric::Power(Rail::Package), 75., n / 4),
                (Metric::Power(Rail::Graphics), 30., n / 4),
                (Metric::CpuPower, 75., 3 * n / 4 + 1),
                (Metric::GpuPower, 30., 3 * n / 4 + 1),
                (Metric::Power(Rail::Unavailable), 0., 0),
                (Metric::Gpu((8, 0)), 0., 0),
            ] {
                let stats = history.series(metric, window).stats;
                assert_eq!((stats.avg, stats.count), (watts, count), "{metric:?}");
            }
        }
        assert!(Arc::ptr_eq(
            &history.series(Metric::Cpu, u64::MAX),
            &history.series(Metric::Cpu, MAX_SECONDS)
        ));
    }

    #[test]
    fn jitter_at_the_cutoff_does_not_count_the_guard_or_average_across_sleep() {
        let t = Instant::now();
        for window in [1800, 3600] {
            let end = t + Duration::from_secs(window) + Duration::from_micros(20);
            let mut history = History::default();
            let mut s = Sample::default();
            for (at, value) in [
                (t, Some(999.)),
                (t + Duration::from_millis(500), Some(10.)),
                (end - Duration::from_secs(3), Some(15.)),
                (end - Duration::from_secs(2), None),
                (end, Some(30.)),
            ] {
                s.power.cpu_watts = value;
                history.push(at, &s);
            }
            let series = history.series(Metric::CpuPower, window);
            assert_eq!((series.stats.count, series.stats.max), (3, 30.));
            assert_eq!(series.points[0].1, Some(999.));
            assert!(series.points[0].0 > series.seconds);
            assert_eq!(series.points[3].1, None);
            assert!((series.stats.weight - 2.49998).abs() < 1e-9);
            assert!((series.stats.avg - 26.000128).abs() < 0.00001);
        }
    }

    #[test]
    fn full_hour_reuses_buffers_while_the_renderer_holds_its_last_snapshot() {
        let t = Instant::now();
        let at = |n: u64| t + Duration::from_millis(n * 500);
        let mut s = Sample::default();
        s.host.cpu_valid = true;
        let mut h = History::default();
        for n in 0..=7202 {
            h.push(at(n), &s);
        }
        let capacity = h.records.capacity();
        let mut batch = History::default();
        for n in 7203..=10802 {
            batch.push(at(n), &s);
        }
        h.append(batch);
        assert_eq!(h.records.capacity(), capacity);
        let first = h.series(Metric::Cpu, MAX_SECONDS);
        assert_eq!(first.stats.weight, 3600.);
        let buffer = first.points.as_ptr();
        s.host.cpu_pct = 50.;
        h.push(at(10803), &s);
        let second = h.series(Metric::Cpu, MAX_SECONDS);
        drop(first);
        for n in 10804..=10805 {
            s.host.cpu_pct = 75.;
            h.push(at(n), &s);
            let current = h.series(Metric::Cpu, MAX_SECONDS);
            if n == 10804 {
                assert_eq!(buffer, current.points.as_ptr());
            }
            assert_eq!(current.points.last(), Some(&(0., Some(75.))));
            assert_eq!(second.points.last(), Some(&(0., Some(50.))));
        }
    }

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
        history.push(t + Duration::from_secs(MAX_SECONDS + 100), &data);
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
        for offset in (0..=MAX_SECONDS + 10).step_by(5).chain([MAX_SECONDS + 11]) {
            let mut incoming = History::default();
            incoming.push(t + Duration::from_secs(offset), &sample);
            h.append(incoming);
        }
        let s = h.series(Metric::Cpu, MAX_SECONDS);
        assert_eq!(h.elapsed_seconds(), MAX_SECONDS);
        assert_eq!(s.seconds, MAX_SECONDS as f32);
        assert_eq!(s.previous_seconds, MAX_SECONDS as f32);
        assert_eq!(s.leading_step, 5.0);
        assert_eq!(s.points[0].0, MAX_SECONDS as f32 + 1.);
        assert_eq!(s.points[1].0, MAX_SECONDS as f32 - 4.);
        assert_eq!(s.stats.count + 1, s.points.len());
        assert_eq!(s.stats.weight, MAX_SECONDS as f64);
        assert_eq!(
            s.points.iter().filter(|p| p.0 > MAX_SECONDS as f32).count(),
            1
        );
    }

    #[test]
    fn zero_capacity_is_not_a_zero_reading() {
        assert_eq!(percent(2, 0), None);
        assert_eq!(percent(6, 12), Some(50.0));
        assert_eq!(percent(120, 100), Some(100.0));
    }
}

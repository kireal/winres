//! Find one brief excursion above a quiet measured baseline. Runs once
//! when a trace changes. No sorting, heap allocation or per-frame scanning.
use super::{MAX_INTERVAL, Metric, Series};
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Spike {
    pub index: usize,
    pub at: Instant,
    pub metric: Metric,
    pub value: f32,
    pub quiet: f32,
    pub interval: f32,
    pub concurrent: Option<(Metric, f32)>,
}

impl Series {
    pub(super) fn excursion(&self, metric: Metric) -> Option<(usize, f32, f32)> {
        let floor = match metric {
            Metric::Cpu | Metric::Gpu(_) => 8.,
            Metric::Download | Metric::Upload => 8. * 1024.,
            Metric::Read | Metric::Write => 64. * 1024.,
            _ => return None,
        };
        let s = self.stats;
        let range = s.max - s.min;
        if s.count < 8 || range < floor || s.max - s.avg < floor * 0.7 {
            return None;
        }
        let cutoff = s.min + range * 0.28;
        let mut quiet = 0.;
        let mut sum = 0.;
        let mut measured = 0.;
        let mut peak = None;
        let mut streak = 0.;
        let mut width = 0.;
        let mut count = 0;
        for (i, pair) in self.points.windows(2).enumerate() {
            let [(before, _), (age, value)] = *pair else {
                unreachable!()
            };
            let dt = before - age;
            let span = before.min(self.seconds) - age;
            let Some(v) = value.filter(|_| span > 0. && dt <= MAX_INTERVAL) else {
                streak = 0.;
                continue;
            };
            measured += span;
            if v <= cutoff {
                quiet += span;
                sum += v * span;
                streak = 0.;
                count += 1;
            } else {
                streak += span;
                if peak.is_none() && v == s.max {
                    peak = Some((i + 1, dt));
                }
                width = f32::max(width, streak);
            }
        }
        let (index, interval) = peak?;
        if count < 6
            || quiet < 0.80 * measured
            || measured < self.seconds * 0.55
            || width > (interval * 2.).max((measured * 0.1).min(12.))
        {
            return None;
        }
        // An isolated reading beside missing data cannot establish a
        // burst. A new peak can be marked immediately as it arrives.
        let connected = |i: usize| {
            let (age, value) = self.points[i];
            value.is_some() && (age - self.points[index].0).abs() <= MAX_INTERVAL
        };
        if !connected(index - 1) || (index + 1 < self.points.len() && !connected(index + 1)) {
            return None;
        }
        let typical = sum / quiet;
        let prominent = match metric {
            Metric::Cpu | Metric::Gpu(_) => s.max >= typical * 1.5,
            _ => s.max >= typical * 4.,
        };
        (prominent && s.max - typical >= floor).then_some((index, typical, interval))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{history::History, telemetry::Sample};
    use std::time::Duration;

    fn plot(step: u64, value: impl Fn(usize) -> Option<f32>) -> History {
        let origin = Instant::now();
        let mut history = History::default();
        let mut data = Sample::default();
        for i in 0..=24 {
            let v = value(i);
            data.host.cpu_valid = v.is_some();
            data.host.cpu_pct = v.unwrap_or_default();
            data.host.network.valid = v.is_some();
            data.host.network.down_bps = (data.host.cpu_pct * 1_048_576.) as u64;
            data.host.memory.used = (data.host.cpu_pct * 100.) as u64;
            data.host.memory.total = 10000;
            history.push(origin + Duration::from_millis(i as u64 * step), &data);
        }
        history
    }

    #[test]
    fn quiet_weighted_baseline_and_exact_peak_at_each_period() {
        for step in [500, 1000, 2000, 5000] {
            let h = plot(step, |i| Some(if i == 16 { 80. } else { 4. }));
            for m in [Metric::Cpu, Metric::Download] {
                let line = h.series(m, 300);
                let spike = line.spike.unwrap();
                assert_eq!(spike.value, line.stats.max);
                assert_eq!(spike.quiet * 20., spike.value);
                assert_eq!(spike.interval, step as f32 / 1000.);
                assert_eq!(spike.index, 16);
                assert_eq!(spike.at, h.records[16].at);
            }
            assert!(h.series(Metric::Memory, 300).spike.is_none());
        }
    }
    #[test]
    fn skip_gaps_noise_offscreen_guards_and_sustained_activity() {
        for h in [
            plot(1000, |i| {
                if i == 9 {
                    None
                } else if i == 10 {
                    Some(95.)
                } else {
                    Some(0.)
                }
            }),
            plot(1000, |i| Some(if i % 2 == 0 { 30. } else { 90. })),
            plot(1000, |i| Some(if i > 13 { 90. } else { 0. })),
            plot(1000, |i| Some(if i == 7 { 6. } else { 1. })),
            plot(1000, |i| Some(if i < 4 { 65. } else { 40. })),
        ] {
            assert!(h.series(Metric::Cpu, 300).spike.is_none());
        }
        let h = plot(1000, |i| Some(if i == 10 { 99. } else { 0. }));
        assert!(h.series(Metric::Cpu, 12).spike.is_none());
        let h = plot(1000, |i| Some(if i == 24 { 99. } else { 0. }));
        assert_eq!(h.series(Metric::Cpu, 300).spike.unwrap().value, 99.);
    }
}

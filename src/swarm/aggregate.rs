//! Align asynchronously sampled hosts on the receiving PC's monotonic
//! timeline. Each rate represents the interval ending at its timestamp.
//! Only memory is a point-in-time gauge.
use super::{Reading, TopProcess, config::MAX_HOSTS};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const SLOTS: usize = MAX_HOSTS + 1;
// The live timeline still has one slot per saved host plus This PC.
// A reported fleet only needs the instantaneous, capacity-weighted sum.
pub(super) const MAX_SOURCES: usize = u32::BITS as usize;
const MAX_SPAN: Duration = Duration::from_millis(7500);

pub fn freshness(period: Duration) -> Duration {
    (period * 2 + Duration::from_millis(250))
        .clamp(Duration::from_millis(2250), Duration::from_secs(7))
}

#[derive(Default)]
pub struct Stream {
    // Enough bracketing samples even after switching from 5 s to 0.5 s.
    recent: VecDeque<(Instant, Reading)>,
    gap: bool,
}

impl Stream {
    pub fn clear(&mut self) {
        self.recent.clear();
        self.gap = false;
    }

    pub fn interrupt(&mut self) {
        self.gap = true;
    }

    pub fn push(&mut self, at: Instant, row: Reading) {
        if self.gap
            || self.recent.back().is_some_and(|(last, prior)| {
                at <= *last
                    || at.duration_since(*last) > MAX_SPAN
                    || prior.platform != row.platform
                    || prior.capacity != row.capacity
                    || prior
                        .memory
                        .zip(row.memory)
                        .is_some_and(|(a, b)| a[1] != b[1])
            })
        {
            self.clear();
        }
        if self.recent.len() >= 40 {
            self.recent.pop_front();
        }
        self.recent.push_back((at, row));
    }

    fn latest(&self, now: Instant, limit: Duration) -> Option<(Instant, Reading)> {
        self.recent
            .back()
            .copied()
            .filter(|(at, _)| now.saturating_duration_since(*at) < limit)
    }

    // Average interval rates by overlap. This conserves bytes and busy core
    // time when samples straddle two display intervals. Never extrapolate
    // through a missing counter, a clock jump or an unobserved interval.
    fn between(&self, start: Instant, end: Instant) -> Option<Reading> {
        let &(first, _) = self.recent.front()?;
        let &(last, mut data) = self.recent.back()?;
        if start >= end || first > start || last < end {
            return None;
        }
        let mut cpu = Some(0_f64);
        let mut disk = Some([0_f64; 2]);
        let mut network = Some([0_f64; 2]);
        let seconds = end.duration_since(start).as_secs_f64();
        for i in (1..self.recent.len()).rev() {
            let (b, right) = self.recent[i];
            if b <= start {
                break;
            }
            let (a, left) = self.recent[i - 1];
            if a >= end {
                continue;
            }
            let weight = b.min(end).duration_since(a.max(start)).as_secs_f64() / seconds;
            cpu = cpu
                .zip(right.cpu)
                .map(|(n, value)| n + f64::from(value) * weight);
            let accumulate = |sum: Option<[f64; 2]>, pair: Option<[u64; 2]>| {
                sum.zip(pair)
                    .map(|(s, v)| [s[0] + v[0] as f64 * weight, s[1] + v[1] as f64 * weight])
            };
            disk = accumulate(disk, right.disk);
            network = accumulate(network, right.network);
            if b >= end {
                data.memory = if b == end {
                    right.memory
                } else {
                    left.memory
                        .zip(right.memory)
                        .map(|([from, total], [to, _])| {
                            let t = end.duration_since(a).as_secs_f64()
                                / b.duration_since(a).as_secs_f64();
                            let used = from as f64 + (to as f64 - from as f64) * t;
                            [(used.round() as u64).min(total), total]
                        })
                };
            }
        }
        data.cpu = cpu.map(|v| v.clamp(0., 100.) as f32);
        data.disk = disk.map(|pair| pair.map(|v| v.round() as u64));
        data.network = network.map(|pair| pair.map(|v| v.round() as u64));
        Some(data)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Coverage {
    pub active: u32,
    pub cpu: u32,
    pub memory: u32,
    pub disk: u32,
    pub network: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Totals {
    pub reading: Reading,
    pub coverage: Coverage,
    pub capacities: [f32; MAX_SOURCES],
}

fn add(sum: &mut Option<[u64; 2]>, pair: Option<[u64; 2]>, mask: &mut u32, bit: u32) {
    if let Some(values) = pair {
        let total = sum.get_or_insert([0, 0]);
        for i in 0..2 {
            total[i] = total[i].saturating_add(values[i]);
        }
        *mask |= bit;
    }
}

impl Totals {
    pub(super) fn combine<const N: usize>(rows: &[Option<Reading>; N]) -> Self {
        const { assert!(N <= MAX_SOURCES) }
        let mut out = Self::default();
        let r = &mut out.reading;
        let coverage = &mut out.coverage;
        let (mut used, mut total) = (0_f64, 0_f64);
        for (i, &row) in rows.iter().enumerate() {
            let Some(d) = row else { continue };
            let bit = 1u32 << i;
            coverage.active |= bit;
            if let Some((load, cores)) = d.cpu.zip(d.capacity)
                && load.is_finite()
                && cores.is_finite()
                && cores > 0.
            {
                used += f64::from(load) * f64::from(cores);
                total += f64::from(cores);
                coverage.cpu |= bit;
                out.capacities[i] = cores;
            }
            add(&mut r.memory, d.memory, &mut coverage.memory, bit);
            add(&mut r.disk, d.disk, &mut coverage.disk, bit);
            add(&mut r.network, d.network, &mut coverage.network, bit);
        }
        if total > 0. {
            r.cpu = Some((used / total).clamp(0., 100.) as f32);
            r.capacity = Some(total as f32);
        }
        out
    }

    pub fn share(&self, host: usize, pct: f32) -> Option<f32> {
        let capacity = *self.capacities.get(host)?;
        let total = self.reading.capacity?;
        (capacity > 0.).then_some(pct * capacity / total)
    }
}

#[derive(Default)]
pub struct Timeline {
    at: Option<Instant>,
    consumed: [Option<Instant>; SLOTS],
    members: u32,
    issued: Option<Instant>,
    wait: Option<Duration>,
}

pub struct Frame {
    pub at: Instant,
    pub totals: Totals,
    pub discontinuous: bool,
}

impl Timeline {
    pub fn wait(&self) -> Option<Duration> {
        self.wait
    }
    // Normally release a single frame at the common sample boundary.
    // Don't let a missing response stall the entire Swarm. After a small
    // allowance for jitter, report just the hosts that cover the interval.
    pub fn advance(
        &mut self,
        streams: &[&Stream],
        now: Instant,
        period: Duration,
    ) -> Option<Frame> {
        self.wait = None;
        let mut stamps = [None; SLOTS];
        let mut rows = [None; SLOTS];
        let mut members = 0_u32;
        let mut advanced = 0_u32;
        for (i, s) in streams.iter().take(SLOTS).enumerate() {
            if let Some((at, row)) = s.latest(now, freshness(period)) {
                members |= 1 << i;
                if self.consumed[i].is_none_or(|last| at > last) {
                    advanced |= 1 << i;
                }
                stamps[i] = Some(at);
                rows[i] = Some(row);
            }
        }
        if self.members == members && advanced == 0 {
            return None;
        }
        let mut reset = self.at.is_none() || members != self.members;
        let mut cut = now;
        if !reset {
            let start = self.at?;
            let slack = (period / 3).clamp(Duration::from_millis(120), Duration::from_millis(500));
            let deadline = self.issued? + period + slack;
            let earliest = start + period / 2;
            let usable = stamps.iter().flatten().filter(|&&t| t >= earliest);
            if (advanced != members || stamps.iter().flatten().any(|&t| t < earliest))
                && now < deadline
            {
                self.wait = Some(deadline - now);
                return None;
            }
            cut = usable.copied().min()?;
            let mut aligned = [None; SLOTS];
            for (i, s) in streams.iter().take(SLOTS).enumerate() {
                if rows[i].is_some() {
                    aligned[i] = s.between(start, cut);
                }
            }
            // A reset in one counter stream cannot erase healthy samples
            // from the others. If no host spans the interval, re-prime.
            reset = aligned.iter().all(Option::is_none) || cut.duration_since(start) > MAX_SPAN;
            if !reset {
                rows = aligned;
            }
        }
        if reset {
            cut = now;
        }
        self.issued = Some(now);
        self.members = members;
        self.at = Some(cut);
        self.consumed = stamps;
        Some(Frame {
            at: cut,
            totals: Totals::combine(&rows),
            discontinuous: reset,
        })
    }
}

#[derive(Clone)]
pub struct Ranked {
    pub host: usize,
    pub process: TopProcess,
    pub share: f32,
}

pub fn rank(totals: &Totals, lists: &[&[TopProcess]], previous: &[Ranked]) -> Vec<Ranked> {
    let mut order = Vec::with_capacity(lists.len() * 5);
    for (host, tasks) in lists.iter().enumerate() {
        for task in tasks.iter().take(5) {
            let Some(share) = totals.share(host, task.cpu) else {
                continue;
            };
            let prior = previous
                .iter()
                .position(|r| {
                    r.host == host && r.process.pid == task.pid && r.process.name == task.name
                })
                .unwrap_or(usize::MAX);
            order.push((host, task, share, prior));
        }
    }
    // Keep incumbents in place for near ties, even if the values straddle
    // a rounding boundary. Each row takes the earliest prior rank within
    // a bounded margin of the strongest remaining candidate. Unlike a
    // pairwise fuzzy comparison this stays transitive. Display raw shares.
    for slot in 0..order.len().min(5) {
        let rest = &order[slot..];
        let highest = rest.iter().map(|e| e.2).fold(0.0_f32, f32::max);
        let margin = (highest * 0.04).clamp(0.075, 0.4);
        let pick = rest
            .iter()
            .enumerate()
            .filter(|(_, e)| e.2 >= highest - margin && (e.2 > 0. || highest == 0.))
            .min_by(|(_, a), (_, b)| {
                a.3.cmp(&b.3)
                    .then_with(|| b.2.total_cmp(&a.2))
                    .then_with(|| (a.0, a.1.pid).cmp(&(b.0, b.1.pid)))
            })
            .map_or(0, |(i, _)| i);
        order.swap(slot, slot + pick);
    }
    order
        .into_iter()
        .take(5)
        .map(|(host, process, share, _)| Ranked {
            host,
            process: process.clone(),
            share,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(t: Instant, ms: u64) -> Instant {
        t + Duration::from_millis(ms)
    }
    fn row(cpu: f32, capacity: f32, used: u64, read: u64) -> Reading {
        Reading {
            cpu: Some(cpu),
            capacity: Some(capacity),
            memory: Some([used, 1000]),
            disk: Some([read, 10]),
            network: Some([20, 25]),
            ..Reading::default()
        }
    }
    #[test]
    fn overlap_preserves_bytes_and_busy_time_interpolating_only_gauges() {
        let t = Instant::now();
        let mut s = Stream::default();
        s.push(t, row(95., 4., 100, 700));
        s.push(at(t, 1200), row(10., 4., 400, 200));
        s.push(at(t, 2000), row(90., 4., 800, 1000));
        let first = s.between(t, at(t, 1000)).unwrap();
        let next = s.between(at(t, 1000), at(t, 2000)).unwrap();
        assert_eq!(first.memory, Some([350, 1000]));
        assert_eq!(first.cpu, Some(10.));
        assert_eq!(next.cpu, Some(74.));
        assert_eq!(next.disk, Some([840, 10]));
        assert_eq!(first.disk.unwrap()[0] + next.disk.unwrap()[0], 1040);
        assert!(s.between(t, at(t, 2001)).is_none());
        let d = Reading {
            network: None,
            ..row(0., 4., 500, 0)
        };
        s.push(at(t, 3000), d);
        let mixed = s.between(at(t, 1100), at(t, 2600)).unwrap();
        assert!(mixed.network.is_none() && mixed.disk.is_some());
        assert_eq!(mixed.memory, Some([620, 1000]));
        s.interrupt();
        s.push(at(t, 4000), d);
        assert!(s.between(at(t, 3000), at(t, 4000)).is_none());
    }
    #[test]
    fn skewed_packets_yield_one_aligned_frame_and_no_stale_contribution() {
        let t = Instant::now();
        let mut a = Stream::default();
        let mut b = Stream::default();
        let mut time = Timeline::default();
        let period = Duration::from_secs(1);
        let ra = row(100., 2., 100, 400);
        let rb = Reading {
            network: None,
            ..row(0., 8., 700, 600)
        };
        a.push(t, ra);
        b.push(at(t, 100), rb);
        let first = time.advance(&[&a, &b], at(t, 110), period).unwrap();
        assert!(first.discontinuous);
        let r = first.totals.reading;
        assert_eq!(r.cpu, Some(20.));
        assert_eq!(r.capacity, Some(10.));
        assert_eq!(r.memory, Some([800, 2000]));
        assert_eq!(r.disk, Some([1000, 20]));
        assert_eq!(r.network, Some([20, 25]));
        assert_eq!(first.totals.coverage.network, 1);
        a.push(at(t, 1000), ra);
        assert!(time.advance(&[&a, &b], at(t, 1020), period).is_none());
        b.push(at(t, 1170), rb);
        let next = time.advance(&[&a, &b], at(t, 1180), period).unwrap();
        assert!(!next.discontinuous);
        assert_eq!(next.at, at(t, 1000));
        assert_eq!(next.totals.reading, r);
        assert!(time.advance(&[&a, &b], at(t, 1181), period).is_none());
        a.push(at(t, 2000), ra);
        a.push(at(t, 3000), ra);
        let lost = time.advance(&[&a, &b], at(t, 3440), period).unwrap();
        assert!(lost.discontinuous);
        assert_eq!(lost.totals.reading.cpu, Some(100.));
        assert_eq!(lost.totals.coverage.active, 1);
        b.push(at(t, 3650), rb);
        assert!(
            time.advance(&[&a, &b], at(t, 3651), period)
                .unwrap()
                .discontinuous
        );
        let empty = time.advance(&[&a, &b], at(t, 7000), period).unwrap();
        assert_eq!(empty.totals.coverage.active, 0);
        assert!(empty.totals.reading.cpu.is_none());
    }
    #[test]
    fn fractional_quotas_missing_metrics_and_ties_sort_by_swarm_capacity() {
        let mut rows = [None; SLOTS];
        rows[0] = Some(row(80., 0.5, 10, 0));
        rows[1] = Some(row(10., 4.5, 20, 0));
        rows[2] = Some(Reading {
            capacity: Some(10.),
            ..Reading::default()
        });
        let totals = Totals::combine(&rows);
        assert_eq!(totals.reading.cpu, Some(17.));
        assert_eq!(totals.coverage.cpu, 3);
        let t = |pid, cpu| TopProcess {
            pid,
            name: format!("p{pid}"),
            cpu,
            rss: 1024,
        };
        let left = [t(12, 45.)];
        let right = [t(21, 5.1)];
        let unknown = [t(5, 100.)];
        let ranked = rank(&totals, &[&left, &right, &unknown], &[]);
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].host, 1);
        let tied = [t(21, 5.)];
        let ordered = rank(&totals, &[&left, &tied], &ranked);
        assert_eq!(ordered[0].host, 1);
        assert_eq!(ordered[1].share, 4.5);
        let noise = [t(21, 4.85)];
        let close = rank(&totals, &[&left, &noise], &ordered);
        assert_eq!(close[0].host, 1);
        assert!(close[0].share < close[1].share);
        let changed = [t(21, 4.4)];
        assert_eq!(rank(&totals, &[&left, &changed], &close)[0].host, 0);
        let idle = [t(21, 0.)];
        assert_eq!(rank(&totals, &[&[t(12, 0.1)], &idle], &close)[0].host, 0);
        assert!(totals.share(SLOTS, 99.).is_none());
    }
    #[test]
    fn cadence_and_capacity_change_never_fill_a_missing_interval() {
        let t = Instant::now();
        let mut s = Stream::default();
        let mut time = Timeline::default();
        for ms in [0, 500, 1000, 6000, 6500, 7000, 7500] {
            s.push(at(t, ms), row(70., 4., 90, 5));
            let tick = Duration::from_millis(if ms == 6000 { 5000 } else { 500 });
            let frame = time.advance(&[&s], at(t, ms), tick).unwrap();
            assert_eq!(frame.discontinuous, ms == 0);
            assert_eq!(frame.totals.reading.cpu, Some(70.));
        }
        for (ms, cores) in [(8000, 2.), (19000, 2.)] {
            s.push(at(t, ms), row(30., cores, 70, 0));
            assert!(
                time.advance(&[&s], at(t, ms), Duration::from_millis(500))
                    .unwrap()
                    .discontinuous
            );
        }
    }
    #[test]
    fn slow_peer_has_bounded_wait_instead_of_stalling_local_frames() {
        let t = Instant::now();
        let mut a = Stream::default();
        let mut b = Stream::default();
        let mut time = Timeline::default();
        let period = Duration::from_millis(500);
        a.push(t, row(30., 10., 100, 123));
        b.push(t, row(70., 10., 100, 456));
        time.advance(&[&a, &b], t, period).unwrap();
        a.push(at(t, 500), row(25., 10., 100, 300));
        assert!(time.advance(&[&a, &b], at(t, 500), period).is_none());
        assert!(time.wait().unwrap() <= Duration::from_millis(200));
        let frame = time.advance(&[&a, &b], at(t, 700), period).unwrap();
        assert_eq!(frame.totals.reading.cpu, Some(25.));
        assert_eq!(frame.totals.coverage.active, 1);
        assert!(!frame.discontinuous);
        b.push(at(t, 810), row(40., 10., 100, 300));
        assert!(time.advance(&[&a, &b], at(t, 810), period).is_none());
        a.push(at(t, 1000), row(80., 10., 100, 300));
        let restored = time.advance(&[&a, &b], at(t, 1000), period).unwrap();
        assert!(!restored.discontinuous);
        assert_eq!(restored.totals.reading.cpu, Some(60.));
        assert_eq!(restored.totals.coverage.active, 3);
    }
}

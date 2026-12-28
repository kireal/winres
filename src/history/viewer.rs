//! Bounded, read-only chart data. One row per timestamp keeps gaps and
//! coincident traces aligned without building a new chart per browser.
use super::*;
use serde::Serialize;

// Milliseconds before the most recent sample, CPU and RAM %, read/write,
// receive/send bytes per second, local GPU %, CPU temperature and watts.
#[derive(Serialize)]
struct Point(
    u32,
    Option<f32>,
    Option<f32>,
    Option<u64>,
    Option<u64>,
    Option<u64>,
    Option<u64>,
    Option<f32>,
    Option<f32>,
    Option<f32>,
);
#[derive(Serialize, Default)]
pub(crate) struct Plot {
    stamp: u64,
    points: Vec<Point>,
    // Column, age in ms, quiet reading. Matches the native one-minute marker.
    bursts: Vec<(u8, u32, f32)>,
}
fn rounded(v: f32) -> f32 {
    (v * 10.).round() / 10.
}

impl History {
    pub(crate) fn viewer_plot(&self, gpu: Option<AdapterId>, now: Instant, wall: u64) -> Plot {
        let Some(end) = self.records.back().map(|r| r.at) else {
            return Plot::default();
        };
        let stamp = wall.saturating_sub(now.saturating_duration_since(end).as_millis() as u64);
        let start = self
            .records
            .partition_point(|p| end.duration_since(p.at) > Duration::from_secs(300))
            .max(self.records.len().saturating_sub(601));
        let temperature = self.selected_source(Metric::CpuTemp, start);
        let mut points = Vec::with_capacity(self.records.len() - start);
        for p in self.records.range(start..) {
            let value = |m| p.value(m).map(rounded);
            let bytes = |m| p.value(m).map(|a| a.round() as u64);
            points.push(Point(
                end.duration_since(p.at).as_millis() as u32,
                value(Metric::Cpu),
                value(Metric::Memory),
                bytes(Metric::Read),
                bytes(Metric::Write),
                bytes(Metric::Download),
                bytes(Metric::Upload),
                gpu.and_then(|id| value(Metric::Gpu(id))),
                value(Metric::CpuTemp).filter(|_| p.temp_source == temperature),
                value(Metric::CpuPower),
            ));
        }
        let mut bursts = Vec::new();
        let metrics = [
            (1, Metric::Cpu),
            (3, Metric::Read),
            (4, Metric::Write),
            (5, Metric::Download),
            (6, Metric::Upload),
        ];
        for (col, metric) in metrics
            .into_iter()
            .chain(gpu.map(|id| (7, Metric::Gpu(id))))
        {
            if let Some(peak) = self.series(metric, 60).spike {
                bursts.push((
                    col,
                    end.saturating_duration_since(peak.at).as_millis() as u32,
                    peak.quiet,
                ));
            }
        }
        Plot {
            stamp,
            points,
            bursts,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn web_temperature_tracks_the_same_source_as_the_native_chart_through_gaps() {
        let mut h = History::default();
        let start = Instant::now();
        let mut data = Sample::default();
        for (i, (source, temp)) in [
            (Some("SMC"), Some(53.)),
            (Some("HID"), Some(38.)),
            (None, None),
        ]
        .into_iter()
        .enumerate()
        {
            data.power.temp_source = source;
            data.power.cpu_temp_c = temp;
            h.push(start + Duration::from_secs(i as u64), &data);
        }
        let plot = h.viewer_plot(None, start + Duration::from_secs(2), 42_000);
        let values: Vec<_> = plot.points.iter().map(|p| p.8).collect();
        assert_eq!(values, vec![None, Some(38.), None]);
        let native = h.series(Metric::CpuTemp, 300);
        assert!(native.points.iter().map(|(_, v)| *v).eq(values));
    }

    #[test]
    fn compact_samples_preserve_missing_values_and_clip_older_points() {
        let mut h = History::default();
        let t = Instant::now();
        let mut sample = Sample::default();
        sample.host.cpu_pct = 32.5;
        sample.host.cpu_valid = true;
        for i in 0..=701 {
            sample.host.disk.valid = i == 700;
            h.push(t + Duration::from_millis(i * 500), &sample);
        }
        let plot = h.viewer_plot(None, t + Duration::from_secs(351), 1_000_000);
        assert_eq!(plot.stamp, 999_500);
        assert_eq!(plot.points.len(), 601);
        assert_eq!(plot.points[0].0, 300_000);
        assert_eq!(plot.points[599].3, Some(0));
        assert_eq!(plot.points[600].3, None);
        assert_eq!(plot.points[600].1, Some(32.5));
    }
}

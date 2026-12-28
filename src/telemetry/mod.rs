//! A host sampler coordinates separate owners for optional device handles.
//! The UI receives immutable samples, never waits for a device and cannot
//! create an unbounded queue when the window is obscured.
pub mod gpu;
pub mod host;
mod pdh;
mod probe;
use probe::Sampler;
pub mod power;

use std::{
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use crate::{history::History, insights::Journal, patterns};
use eframe::egui;
use gpu::{GpuAdapter, GpuSample};
use host::HostSample;
use power::PowerSample;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Hash)]
pub enum Rail {
    #[default]
    Unavailable,
    System,
    Components,
    Package,
    Graphics,
}

impl Rail {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Components => "CPU + GPU",
            Self::Package => "CPU only",
            Self::Graphics => "GPU only",
            Self::Unavailable => "No meter",
        }
    }
}

#[derive(Default, Debug, Clone)]
pub struct Sample {
    pub host: HostSample,
    pub gpu: GpuSample,
    pub power: PowerSample,
    pub collection_ms: f32,
}

impl Sample {
    /// Sum the available sensor on each discrete GPU only if all report.
    /// This can include ASIC or unspecified GPU power as well as full board
    /// power. Exclude APUs because package power may already include them.
    pub fn board_watts(&self) -> Option<f32> {
        let mut discrete = self.gpu.adapters.iter().filter(|a| a.dedicated).peekable();
        discrete.peek()?;
        discrete.map(|a| a.power_w).sum()
    }

    pub fn power_reading(&self) -> (Rail, Option<f32>) {
        let (kind, watts) = match (
            self.power.total_watts,
            self.power.cpu_watts,
            self.board_watts(),
        ) {
            (Some(w), _, _) => (Rail::System, w),
            (_, Some(c), Some(g)) => (Rail::Components, c + g),
            (_, Some(c), _) => (Rail::Package, c),
            (_, _, Some(g)) => (Rail::Graphics, g),
            _ => return (Rail::Unavailable, None),
        };
        (kind, Some(watts))
    }

    pub fn adapter(&self, id: Option<(u64, u32)>) -> Option<&GpuAdapter> {
        self.gpu
            .adapters
            .iter()
            .find(|a| Some((a.luid, a.physical_index)) == id)
            .or_else(|| self.gpu.adapters.first())
    }

    fn merge_sensors(&mut self) {
        if self.power.sharing == power::Sharing::Missing
            && self.host.processes.iter().any(|p| {
                p.name.eq_ignore_ascii_case("HWiNFO64.exe")
                    || p.name.eq_ignore_ascii_case("HWiNFO32.exe")
            })
        {
            self.power.sharing = power::Sharing::Running;
        }
        if self.power.sharing != power::Sharing::Connected {
            return;
        }
        let gpus = &mut self.gpu.adapters;
        for i in 0..gpus.len() {
            let name = &gpus[i].name;
            if gpus
                .iter()
                .filter(|a| a.name.eq_ignore_ascii_case(name))
                .count()
                != 1
            {
                continue;
            }
            if let Some(fallback) = self.power.gpu_fallback(name) {
                let adapter = &mut gpus[i];
                if adapter.dedicated
                    && adapter.power_w.is_none()
                    && let Some((watts, source)) = fallback.power
                {
                    adapter.power_w = Some(watts);
                    adapter.power_source = Some(source);
                }
                adapter.temp_c = adapter.temp_c.or(fallback.temp_c);
            }
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Schedule {
    pub paused: bool,
    pub millis: u64,
    pub gpu_sensors: bool,
}

pub struct Update {
    pub data: Sample,
    pub at: Instant,
    pub time: SystemTime,
    pub ready: bool,
}

#[derive(Default)]
pub struct Inbox {
    pub latest: Option<Update>,
    pub history: History,
    pub journal: Journal,
    pub swarm: std::collections::VecDeque<(Instant, Option<crate::swarm::Reading>)>,
    pub patterns: Option<patterns::Reports>,
    baseline: Option<Instant>,
}

impl Inbox {
    fn publish(&mut self, update: Update) {
        self.journal.push(update.at, &update.data, update.ready);
        // A small alignment buffer for Swarm. Never queue process tables.
        if self.swarm.len() >= 40 {
            self.swarm.pop_front();
        }
        self.swarm.push_back((
            update.at,
            update
                .ready
                .then(|| crate::swarm::Reading::from(&update.data.host)),
        ));
        if update.ready {
            if let Some(at) = self.baseline.take() {
                // Keep paused time out of rate weights. Publish both ends
                // together so the plot never advances to an empty right edge.
                self.history.push(at, &Sample::default());
            }
            self.history.push(update.at, &update.data);
        } else {
            self.baseline = Some(update.at);
        }
        self.latest = Some(update);
    }
}

pub struct Monitor {
    inbox: Arc<Mutex<Inbox>>,
    commands: Sender<Option<Schedule>>,
    finished: Receiver<()>,
    worker: Option<thread::JoinHandle<()>>,
}

fn next_sample(start: Instant, end: Instant, ready: bool, schedule: Schedule) -> Instant {
    let cadence = if ready { schedule.millis } else { 500 };
    (start + Duration::from_millis(cadence)).max(end + Duration::from_millis(250))
}

impl Monitor {
    #[cfg(test)]
    pub fn detached() -> Self {
        Self {
            inbox: Arc::new(Mutex::new(Inbox::default())),
            commands: mpsc::channel().0,
            finished: mpsc::channel().1,
            worker: None,
        }
    }

    pub fn start(
        ctx: egui::Context,
        schedule: Schedule,
        archive: crate::archive::Sink,
    ) -> std::io::Result<Self> {
        let inbox = Arc::new(Mutex::new(Inbox::default()));
        let (commands, rx) = mpsc::channel();
        let (done, finished) = mpsc::channel();
        let slot = inbox.clone();
        let worker = thread::Builder::new()
            .name("WinRes sensors".into())
            .spawn(move || {
                struct WakeOnDrop(egui::Context);
                impl Drop for WakeOnDrop {
                    fn drop(&mut self) {
                        self.0.request_repaint();
                    }
                }
                let _wake = WakeOnDrop(ctx.clone());
                Self::run(ctx, slot, rx, schedule, archive);
                let _ = done.send(());
            })?;
        Ok(Self {
            inbox,
            commands,
            finished,
            worker: Some(worker),
        })
    }

    fn run(
        ctx: egui::Context,
        inbox: Arc<Mutex<Inbox>>,
        rx: Receiver<Option<Schedule>>,
        mut schedule: Schedule,
        archive: crate::archive::Sink,
    ) {
        let mut recording = archive.local();
        let mut prior = Instant::now();
        let mut sampler = Sampler::new(schedule.gpu_sensors);
        let mut tracker = patterns::Tracker::default();
        let mut next_report = Instant::now();
        let mut primed = false;
        loop {
            let start = Instant::now();
            let mut ready = primed
                && start.saturating_duration_since(prior).as_secs_f32()
                    <= crate::history::MAX_INTERVAL;
            if !schedule.paused {
                let data = sampler.sample(schedule.gpu_sensors);
                prior = Instant::now();
                let interrupted = prior.saturating_duration_since(start).as_secs_f32()
                    > crate::history::MAX_INTERVAL;
                ready &= !interrupted;
                recording.local(&data.host, schedule.millis, ready);
                let update = Update {
                    data,
                    at: Instant::now(),
                    time: SystemTime::now(),
                    ready,
                };
                // Track every sample, including while the window is hidden.
                // Rank at a reading pace, outside the UI's critical section.
                tracker.push(update.at, &update.data, ready);
                let reports = (!ready || update.at >= next_report).then(|| {
                    next_report = update.at + Duration::from_secs(10);
                    patterns::WINDOWS.map(|seconds| tracker.report(seconds))
                });
                {
                    let mut inbox = inbox.lock().unwrap();
                    if reports.is_some() {
                        inbox.patterns = reports;
                    }
                    inbox.publish(update);
                }
                ctx.request_repaint();
                primed = !interrupted;
            }
            let end = Instant::now();
            loop {
                let next = if schedule.paused {
                    rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
                } else {
                    let deadline = next_sample(start, end, ready, schedule);
                    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                };
                let message = match next {
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                    Ok(m) => m,
                };
                let Some(new) = message else {
                    return;
                };
                let resume = schedule.paused && !new.paused;
                if new.paused && !schedule.paused {
                    recording.pause("paused");
                }
                schedule = new;
                // Re-prime all delta counters without publishing the paused
                // interval. Speed changes alone only recalculate the deadline.
                if resume {
                    primed = false;
                    break;
                }
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn send_test_sample(&self, update: Update) {
        self.inbox.lock().unwrap().publish(update);
    }
    pub fn take(&self) -> Inbox {
        // Only the most recent process table is needed. Preserve the complete
        // rolling chart window even when the UI hasn't painted for minutes.
        let mut inbox = self.inbox.lock().unwrap();
        let mut updates = std::mem::take(&mut *inbox);
        inbox.baseline = updates.baseline.take();
        updates
    }
    pub fn change(&self, schedule: Schedule) {
        let _ = self.commands.send(Some(schedule));
    }
    pub fn stopped(&self) -> bool {
        self.worker
            .as_ref()
            .is_none_or(thread::JoinHandle::is_finished)
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.commands.send(None);
        // Let drivers shut down on the owner thread. Never block the window
        // indefinitely on an unresponsive native provider at process exit.
        if self
            .finished
            .recv_timeout(Duration::from_millis(200))
            .is_ok()
            && let Some(worker) = self.worker.take()
        {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slower_collections_and_cadence_changes_cannot_create_micro_samples() {
        let t = Instant::now();
        let schedule = Schedule {
            paused: false,
            millis: 2000,
            gpu_sensors: true,
        };
        assert_eq!(
            next_sample(t, t, false, schedule),
            t + Duration::from_millis(500)
        );
        assert_eq!(
            next_sample(t, t, true, schedule),
            t + Duration::from_millis(2000)
        );
        let end = t + Duration::from_millis(2200);
        assert_eq!(
            next_sample(t, end, true, schedule),
            end + Duration::from_millis(250)
        );
    }

    #[test]
    fn inbox_preserves_history_but_only_keeps_the_latest_snapshot() {
        let mut inbox = Inbox::default();
        let t = Instant::now();
        for i in 0..10 {
            let mut data = Sample::default();
            data.host.cpu_pct = i as f32;
            data.host.cpu_valid = true;
            inbox.publish(Update {
                at: t + Duration::from_secs(i),
                data,
                time: SystemTime::now(),
                ready: true,
            });
        }
        assert_eq!(inbox.latest.unwrap().data.host.cpu_pct, 9.0);
        assert_eq!(
            inbox
                .history
                .series(crate::history::Metric::Cpu, 60)
                .stats
                .count,
            10
        );
    }

    #[test]
    fn resume_holds_the_last_graph_until_a_reading_and_excludes_paused_time() {
        let monitor = Monitor::detached();
        let mut history = History::default();
        let t = Instant::now();
        for (offset, ready, cpu) in [
            (0, false, 0.0),
            (1, true, 25.0),
            (6, false, 55.0),
            (7, true, 75.0),
        ] {
            let mut data = Sample::default();
            data.host.cpu_valid = true;
            data.host.cpu_pct = cpu;
            monitor.inbox.lock().unwrap().publish(Update {
                at: t + Duration::from_secs(offset),
                data,
                time: SystemTime::now(),
                ready,
            });
            history.append(monitor.take().history);
            if offset == 6 {
                let frozen = history.series(crate::history::Metric::Cpu, 60);
                assert_eq!(frozen.points.last(), Some(&(0., Some(25.))));
            }
        }
        let series = history.series(crate::history::Metric::Cpu, 60);
        assert_eq!(series.points[2].1, None);
        assert_eq!(series.stats.avg, 50.0);
    }

    #[test]
    fn subtotal_does_not_double_count_apus_or_override_a_real_meter() {
        let mut data = Sample::default();
        data.power.cpu_watts = Some(85.0);
        let gpu = |dedicated, power_w| GpuAdapter {
            dedicated,
            power_w,
            ..Default::default()
        };
        data.gpu.adapters = vec![gpu(false, Some(20.0)), gpu(true, Some(50.0))];
        assert_eq!(data.power_reading(), (Rail::Components, Some(135.0)));
        data.gpu.adapters.push(gpu(true, None));
        assert_eq!(data.power_reading(), (Rail::Package, Some(85.0)));
        data.power.total_watts = Some(221.0);
        assert_eq!(data.power_reading(), (Rail::System, Some(221.0)));
    }
}

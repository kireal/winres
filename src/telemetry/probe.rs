//! Optional drivers can stall during discovery, sampling or teardown. The
//! monitor thread always samples the host and gives all drivers one deadline.

use super::{
    Sample,
    gpu::{Coverage, GpuAdapter, GpuSample, GpuSampler, Source},
    host::HostSampler,
    power::{PowerSample, PowerSampler, wmi},
};
use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub(super) struct Sampler {
    host: HostSampler,
    gpu: Probe<(), GpuSample>,
    drivers: Option<Probe<Vec<Coverage>, Vec<GpuAdapter>>>,
    power: Probe<(), PowerSample>,
    wmi: Probe<(), wmi::Readings>,
    temperature_meter: MeterChoice,
    system_meter: MeterChoice,
    first: bool,
}

/// Accept the first source immediately. Require a second observation to
/// switch sources, for example from a die sensor to a firmware zone. A
/// missed reading always leaves a gap, never a replay of the last value.
#[derive(Default)]
struct MeterChoice {
    current: Option<&'static str>,
    candidate: Option<&'static str>,
}

impl MeterChoice {
    fn confirm(&mut self, source: &mut Option<&'static str>, value: &mut Option<f32>) {
        if source.is_none() || value.is_none() {
            self.candidate = None;
            return;
        }
        if self.current.is_none() || self.current == *source || self.candidate == *source {
            self.current = *source;
            self.candidate = None;
        } else {
            self.candidate = source.take();
            *value = None;
        }
    }
}

impl Sampler {
    pub(super) fn new(gpu_sensors: bool) -> Self {
        Self {
            host: HostSampler::new(),
            gpu: Probe::spawn(
                "WinRes GPU",
                || GpuSampler::new(Source::Counters),
                |gpu, ()| gpu.sample(&[]),
            ),
            drivers: gpu_sensors.then(Self::driver_probe),
            power: Probe::spawn("WinRes power", PowerSampler::new, |power, ()| {
                power.sample()
            }),
            wmi: Probe::spawn("WinRes WMI sensors", wmi::Sampler::new, |wmi, ()| {
                wmi.sample()
            }),
            temperature_meter: MeterChoice::default(),
            system_meter: MeterChoice::default(),
            first: true,
        }
    }

    fn driver_probe() -> Probe<Vec<Coverage>, Vec<GpuAdapter>> {
        Probe::spawn(
            "WinRes GPU sensors",
            || GpuSampler::new(Source::Drivers),
            |gpu, rows: Vec<Coverage>| gpu.sample(&rows).adapters,
        )
    }

    fn read_drivers(&mut self, enabled: bool, gpu: &mut GpuSample, deadline: Instant) {
        if self.drivers.as_ref().is_some_and(|p| {
            p.requests.is_none() && p.owner.as_ref().is_none_or(JoinHandle::is_finished)
        }) {
            self.drivers = None;
        }
        if !enabled {
            // Disconnect without joining a stalled teardown on the monitor.
            // A quick re-enable waits for the same owner to finish first.
            if let Some(p) = &mut self.drivers {
                p.requests.take();
            }
            return;
        }
        if gpu.adapters.is_empty() || Instant::now() >= deadline {
            return;
        }
        let driver = self.drivers.get_or_insert_with(Self::driver_probe);
        if driver.request(gpu.coverage(), deadline)
            && let Some(readings) = driver.receive(deadline)
        {
            gpu.merge_drivers(readings);
        }
    }

    pub(super) fn sample(&mut self, gpu_sensors: bool) -> Sample {
        let start = Instant::now();
        let deadline = start + Duration::from_millis(if self.first { 900 } else { 180 });
        self.first = false;
        self.gpu.request((), deadline);
        self.power.request((), deadline);
        self.wmi.request((), deadline);
        let host = self.host.sample();
        let mut gpu = self.gpu.receive(deadline).unwrap_or_default();
        self.read_drivers(gpu_sensors, &mut gpu, deadline);
        let mut sample = Sample {
            host,
            gpu,
            power: self.power.receive(deadline).unwrap_or_default(),
            collection_ms: 0.0,
        };
        if let Some(fallback) = self.wmi.receive(deadline) {
            sample.power.merge_wmi(fallback);
        }
        self.temperature_meter
            .confirm(&mut sample.power.temp_source, &mut sample.power.cpu_temp_c);
        self.system_meter.confirm(
            &mut sample.power.total_source,
            &mut sample.power.total_watts,
        );
        sample.merge_sensors();
        sample.collection_ms = start.elapsed().as_secs_f32() * 1000.0;
        sample
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        // Signal all owners before waiting for any to release its handles.
        self.gpu.requests.take();
        if let Some(p) = &mut self.drivers {
            p.requests.take();
        }
        self.power.requests.take();
        self.wmi.requests.take();
    }
}

enum State {
    Idle,
    Requested,
    TimedOut,
}

struct Probe<I, T> {
    requests: Option<SyncSender<(I, Instant)>>,
    replies: Receiver<Option<T>>,
    state: State,
    owner: Option<JoinHandle<()>>,
}

impl<I: Send + 'static, T: Send + 'static> Probe<I, T> {
    /// Only commands and snapshots cross threads. Native handles in S need
    /// not implement Send, including when the driver is first initialized.
    fn spawn<S>(
        name: &str,
        mut init: impl FnMut() -> S + Send + 'static,
        mut read: impl FnMut(&mut S, I) -> T + Send + 'static,
    ) -> Self {
        let (requests, commands) = mpsc::sync_channel(1);
        let (answers, replies) = mpsc::sync_channel(1);
        let owner = thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let mut source = None;
                while let Ok((input, deadline)) = commands.recv() {
                    // Initialize lazily. A slow startup must not cause another
                    // driver call after its deadline, e.g. while paused.
                    let mut output = None;
                    if Instant::now() < deadline {
                        let sensor = source.get_or_insert_with(&mut init);
                        if Instant::now() < deadline {
                            let value = read(sensor, input);
                            if Instant::now() <= deadline {
                                output = Some(value);
                            }
                        }
                    }
                    if answers.send(output).is_err() {
                        break;
                    }
                }
            })
            .ok();
        // A failed spawn drops the command receiver. Requests then fail
        // immediately without making the other sensors unavailable.
        Self {
            requests: Some(requests),
            replies,
            state: State::Idle,
            owner,
        }
    }

    fn request(&mut self, input: I, deadline: Instant) -> bool {
        // Never enqueue a second operation while the first is in flight.
        // A late reply only acknowledges that the owner can accept work again.
        if !matches!(self.state, State::Idle) && self.replies.try_recv().is_err() {
            return false;
        }
        let sent = self
            .requests
            .as_ref()
            .is_some_and(|tx| tx.try_send((input, deadline)).is_ok());
        self.state = if sent { State::Requested } else { State::Idle };
        sent
    }

    fn receive(&mut self, deadline: Instant) -> Option<T> {
        if !matches!(self.state, State::Requested) {
            return None;
        }
        self.state = State::TimedOut;
        // A ready reply is still usable if host or the other driver took the
        // entire budget. Each owner already checked the completion time.
        let value = self
            .replies
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()?;
        self.state = State::Idle;
        value
    }
}

impl<I, T> Drop for Probe<I, T> {
    fn drop(&mut self) {
        self.requests.take();
        // Don't join a stalled native call. Its owner will still destroy its
        // own sensor and exit on disconnect if the driver eventually returns.
        if matches!(self.state, State::Idle)
            && let Some(owner) = self.owner.take()
        {
            let _ = owner.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    const GUARD: Duration = Duration::from_secs(5);

    #[test]
    fn single_provider_miss_cannot_replace_the_active_meter() {
        let mut choice = MeterChoice::default();
        let mut read = |mut source: Option<&'static str>, mut value| {
            choice.confirm(&mut source, &mut value);
            (source, value)
        };
        assert_eq!(read(Some("die"), Some(52.)), (Some("die"), Some(52.)));
        assert_eq!(read(Some("zone"), Some(37.)), (None, None));
        assert_eq!(read(Some("die"), Some(54.)), (Some("die"), Some(54.)));
        assert_eq!(read(Some("zone"), Some(37.)), (None, None));
        assert_eq!(read(None, None), (None, None));
        assert_eq!(read(Some("zone"), Some(39.)), (None, None));
        assert_eq!(read(Some("zone"), Some(40.)), (Some("zone"), Some(40.)));
    }

    #[test]
    fn blocked_gpu_driver_does_not_replace_fresh_counter_data() {
        let mut sampler = Sampler::new(false);
        assert!(sampler.drivers.is_none());
        let (release, wait) = mpsc::channel();
        let (entered, started) = mpsc::channel();
        let mut driver = Probe::spawn(
            "slow GPU",
            || (),
            move |_, _: Vec<Coverage>| {
                entered.send(()).unwrap();
                wait.recv_timeout(GUARD).unwrap();
                vec![GpuAdapter {
                    power_w: Some(88.0),
                    ..Default::default()
                }]
            },
        );
        let until = Instant::now() + GUARD;
        assert!(driver.request(Vec::new(), until));
        started.recv_timeout(GUARD).unwrap();
        assert!(driver.receive(Instant::now()).is_none());
        sampler.drivers = Some(driver);
        let mut fresh = GpuSample::default();
        fresh.adapters.push(GpuAdapter {
            usage_pct: Some(21.0),
            ..Default::default()
        });
        fresh.processes.entry(42).or_default().usage_pct = Some(11.0);
        fresh.engines.insert(42, vec![((0, 0, 1), 11.0)]);
        sampler.read_drivers(true, &mut fresh, until);
        assert_eq!(fresh.adapters[0].usage_pct, Some(21.0));
        assert_eq!(fresh.processes[&42].usage_pct, Some(11.0));
        assert_eq!(fresh.engines[&42][0].1, 11.0);
        sampler.read_drivers(false, &mut fresh, until);
        release.send(()).unwrap();
        assert_eq!(fresh.adapters[0].power_w, None);
    }

    #[test]
    fn ready_reply_survives_another_provider_using_the_entire_budget() {
        let (tx, replies) = mpsc::sync_channel(1);
        tx.send(Some(42)).unwrap();
        let mut probe = Probe::<(), _> {
            requests: None,
            replies,
            owner: None,
            state: State::Requested,
        };
        assert_eq!(probe.receive(Instant::now()), Some(42));
        assert_eq!(probe.receive(Instant::now()), None);
    }

    #[test]
    fn blocked_provider_skips_ticks_then_discards_the_old_reply() {
        let (began, started) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let mut probe = Probe::spawn(
            "blocked",
            || Rc::new(()),
            move |_, tick| {
                began.send(tick).unwrap();
                if tick == 1 {
                    blocked.recv().unwrap();
                }
                tick
            },
        );
        let until = Instant::now() + GUARD;
        assert!(probe.request(1, until));
        assert_eq!(started.recv_timeout(GUARD).unwrap(), 1);
        // Simulate exhausting the shared budget while the driver is blocked.
        assert_eq!(probe.receive(Instant::now()), None);
        for tick in 2..5 {
            assert!(!probe.request(tick, until));
            assert_eq!(probe.receive(until), None);
        }
        release.send(()).unwrap();
        // Synchronize with the reply becoming available, not a guessed delay.
        while !probe.request(5, until) {
            assert!(Instant::now() < until, "worker did not recover");
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(probe.receive(until), Some(5));
        assert_eq!(started.recv_timeout(GUARD).unwrap(), 5);
    }

    #[test]
    fn expired_request_does_not_initialize_or_sample_a_driver() {
        let (called, events) = mpsc::channel();
        let mut probe = Probe::spawn(
            "expired",
            move || called.send(()).unwrap(),
            |_, input| input,
        );
        assert!(probe.request(1, Instant::now()));
        assert_eq!(probe.receive(Instant::now() + GUARD), None);
        assert!(events.try_recv().is_err());
        let until = Instant::now() + GUARD;
        assert!(probe.request(2, until));
        assert_eq!(probe.receive(until), Some(2));
        events.recv_timeout(GUARD).unwrap();
    }

    #[test]
    fn timed_out_driver_cleans_up_on_its_owner_after_disconnect() {
        let (entered, started) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let (done, finished) = mpsc::channel();
        struct Sensor(mpsc::Sender<thread::ThreadId>);
        impl Drop for Sensor {
            fn drop(&mut self) {
                let _ = self.0.send(thread::current().id());
            }
        }
        let mut probe = Probe::spawn(
            "owner",
            move || Sensor(done.clone()),
            move |_, ()| {
                entered.send(thread::current().id()).unwrap();
                blocked.recv_timeout(GUARD).unwrap();
            },
        );
        assert!(probe.request((), Instant::now() + GUARD));
        let owner = started.recv_timeout(GUARD).unwrap();
        assert_eq!(probe.receive(Instant::now()), None);
        drop(probe);
        release.send(()).unwrap();
        assert_eq!(finished.recv_timeout(GUARD).unwrap(), owner);
    }
}

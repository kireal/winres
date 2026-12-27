//! Windows GPU counters, joined by adapter LUID and physical index. PDH owns
//! the machine-wide and per-process totals. Driver APIs fill in board sensors
//! and, if available, provide a fallback when WDDM counters are unavailable.

mod counters;
mod devices;
mod vendor;

use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

/// Adapter LUID, physical index and engine ordinal.
pub type EngineId = (u64, u32, u32);
pub type EngineReadings = HashMap<u32, Vec<(EngineId, f32)>>;

#[derive(Clone, Debug, Default)]
pub struct GpuSample {
    /// Discrete adapters first, then largest dedicated memory pool.
    pub adapters: Vec<GpuAdapter>,
    /// Per-PID busiest engine and sum of memory allocations across adapters.
    pub processes: HashMap<u32, ProcessGpu>,
    /// Only positive observations are stored. Use ProcessGpu.usage_pct to
    /// distinguish a reported zero from a missing counter.
    pub engines: EngineReadings,
}

#[derive(Clone, Debug, Default)]
pub struct GpuAdapter {
    pub name: String,
    pub luid: u64,
    pub physical_index: u32,
    pub vendor_id: u32,
    pub dedicated: bool,
    pub usage_pct: Option<f32>,
    /// All sizes in bytes. On an integrated GPU dedicated memory can be zero.
    pub vram_used: Option<u64>,
    pub vram_total: u64,
    pub shared_used: Option<u64>,
    pub shared_total: u64,
    pub power_w: Option<f32>,
    pub power_source: Option<&'static str>,
    pub temp_c: Option<f32>,
    pub clock_mhz: Option<u32>,
    pub fan_pct: Option<u32>,
    pub processes: HashMap<u32, ProcessGpu>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessGpu {
    pub usage_pct: Option<f32>,
    /// Windows counts allocations shared between processes in each owner.
    pub vram_used: Option<u64>,
    pub shared_used: Option<u64>,
}

pub struct GpuSampler {
    factory: Option<IDXGIFactory1>,
    devices: Vec<devices::Device>,
    sensors: vendor::Sensors,
    counters: Option<counters::Counters>,
    dxgi_retry: Backoff,
    pdh_retry: Backoff,
    sensors_enabled: bool,
}

impl Default for GpuSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuSampler {
    /// Construct on the sampling thread. All native handles stay there.
    pub fn new() -> Self {
        Self::with_sensors(true)
    }

    pub fn with_sensors(enabled: bool) -> Self {
        let mut sampler = Self {
            factory: None,
            devices: Vec::new(),
            sensors: vendor::Sensors::default(),
            counters: None,
            dxgi_retry: Backoff::default(),
            pdh_retry: Backoff::default(),
            sensors_enabled: enabled,
        };
        sampler.connect(Instant::now());
        sampler
    }

    pub fn set_sensors_enabled(&mut self, enabled: bool) {
        if self.sensors_enabled != enabled {
            self.sensors_enabled = enabled;
            self.configure_sensors();
        }
    }

    fn configure_sensors(&mut self) {
        self.sensors = if self.sensors_enabled {
            vendor::Sensors::new(&mut self.devices)
        } else {
            vendor::Sensors::default()
        };
        self.devices
            .sort_by_key(|d| std::cmp::Reverse((d.info.dedicated, d.info.vram_total)));
    }

    fn connect(&mut self, now: Instant) {
        // Drop obsolete native handles before reconnecting after a driver reset.
        self.counters = None;
        self.sensors = vendor::Sensors::default();
        self.devices.clear();
        // SAFETY: The windows crate supplies the IID and owns the COM reference.
        self.factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok();
        if let Some(factory) = &self.factory {
            self.devices = devices::enumerate(factory);
        }
        if self.devices.is_empty() {
            self.dxgi_retry.fail(now);
            return;
        }
        self.dxgi_retry = Backoff::default();
        self.configure_sensors();
        self.pdh_retry = Backoff::default();
        self.connect_counters(now);
    }

    fn connect_counters(&mut self, now: Instant) {
        // Keep a working subset alive when a provider is missing. Replacing a
        // query unnecessarily would reset rate counters on every retry.
        if let Some(candidate) = counters::Counters::new()
            && self
                .counters
                .as_ref()
                .is_none_or(|old| candidate.coverage() > old.coverage())
        {
            self.counters = Some(candidate);
        }
        if self.counters.as_ref().is_none_or(|query| !query.complete()) {
            self.pdh_retry.fail(now);
        }
    }

    pub fn sample(&mut self) -> GpuSample {
        let now = Instant::now();
        // SAFETY: The factory is retained on the same thread. A display change
        // can invalidate device handles and change the LUIDs behind counters.
        let reconnect = self.devices.is_empty()
            || self
                .factory
                .as_ref()
                .is_some_and(|f| !unsafe { f.IsCurrent() }.as_bool());
        if reconnect && self.dxgi_retry.due(now) {
            self.connect(now);
        }
        if self.devices.is_empty() {
            return GpuSample::default();
        }
        if self.pdh_retry.due(now) && self.counters.as_ref().is_none_or(|query| !query.complete()) {
            self.connect_counters(now);
        }
        let mut sample = GpuSample {
            adapters: self.devices.iter().map(|d| d.info.clone()).collect(),
            ..Default::default()
        };
        if let Some(counters) = self.counters.as_mut() {
            if !counters.sample(&mut sample) {
                self.counters = None;
                self.pdh_retry.fail(now);
            } else if counters.complete() {
                self.pdh_retry = Backoff::default();
            }
        }
        for (device, gpu) in self.devices.iter().zip(&mut sample.adapters) {
            if self.sensors_enabled {
                self.sensors.sample(device, gpu);
                device.read_sensors(gpu);
            }
            for (&pid, process) in &gpu.processes {
                sample.processes.entry(pid).or_default().merge(process);
            }
        }
        sample
    }
}

#[derive(Default)]
struct Backoff {
    delay_secs: u64,
    next: Option<Instant>,
}

impl Backoff {
    fn due(&self, now: Instant) -> bool {
        self.next.is_none_or(|next| now >= next)
    }

    fn fail(&mut self, now: Instant) {
        self.delay_secs = (2 * self.delay_secs).clamp(1, 60);
        self.next = Some(now + Duration::from_secs(self.delay_secs));
    }
}

impl ProcessGpu {
    fn merge(&mut self, other: &Self) {
        if let Some(usage) = other.usage_pct {
            self.usage_pct = Some(self.usage_pct.unwrap_or_default().max(usage));
        }
        if let Some(bytes) = other.vram_used {
            self.vram_used = Some(self.vram_used.unwrap_or_default().saturating_add(bytes));
        }
        if let Some(bytes) = other.shared_used {
            self.shared_used = Some(self.shared_used.unwrap_or_default().saturating_add(bytes));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_retries_back_off_and_remain_bounded() {
        let mut retry = Backoff::default();
        let mut now = Instant::now();
        for seconds in [1, 2, 4, 8, 16, 32, 60, 60] {
            assert!(retry.due(now));
            retry.fail(now);
            now += Duration::from_secs(seconds);
            assert!(!retry.due(now - Duration::from_millis(1)));
            assert!(retry.due(now));
        }
    }

    #[test]
    fn merge_uses_busiest_engine_but_sums_distinct_allocations() {
        let mut process = ProcessGpu::default();
        process.merge(&ProcessGpu {
            usage_pct: Some(31.0),
            vram_used: Some(128),
            shared_used: None,
        });
        process.merge(&ProcessGpu {
            usage_pct: Some(16.0),
            vram_used: Some(64),
            shared_used: None,
        });
        assert_eq!(process.usage_pct, Some(31.0));
        assert_eq!(process.vram_used, Some(192));
        assert_eq!(process.shared_used, None);
    }
}

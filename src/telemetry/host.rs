//! Windows host counters. All sizes are bytes and all *_bps rates are bytes/s.
//! Create and use the sampler on the same background thread as its PDH query.

mod application;
mod capacity;
mod hardware;
mod network;
mod processes;

use windows_sys::Win32::System::{
    ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION},
    SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX},
};

#[derive(Debug, Clone, Default)]
pub struct HostSample {
    pub cpu_name: String,
    /// False until two complete processor snapshots bracket an interval.
    pub cpu_valid: bool,
    pub cpu_pct: f32,
    /// One entry per logical processor in processor group / CPU order.
    pub cores: Vec<f32>,
    pub physical_cores: u32,
    /// Estimated active frequency. Zero when performance data is unavailable.
    pub freq_mhz: u32,
    /// Estimated active clock per logical processor. An empty vector means
    /// the processor IDs could not be matched. A zero is an idle/missing row.
    pub core_clocks: Vec<u32>,
    pub uptime_secs: u64,
    pub memory: MemorySample,
    pub network: NetworkSample,
    pub disk: DiskSample,
    /// The process list has a complete interval for calculating rates.
    /// Names, PIDs, memory and thread counts are available even at baseline.
    pub processes_valid: bool,
    pub processes: Vec<ProcessSample>,
}

#[derive(Debug, Clone, Default)]
pub struct MemorySample {
    pub used: u64,
    pub total: u64,
    /// Windows system cache, including the standby list. Overlaps available RAM.
    pub cached: u64,
    pub commit_used: u64,
    pub commit_limit: u64,
}

#[derive(Debug, Clone, Default)]
pub struct NetworkSample {
    /// Both directions have valid deltas from all selected interfaces.
    pub valid: bool,
    pub down_bps: u64,
    pub up_bps: u64,
    pub received: u64,
    pub sent: u64,
    pub interfaces: Vec<InterfaceSample>,
}

#[derive(Debug, Clone, Default)]
pub struct InterfaceSample {
    pub name: String,
    pub description: String,
    /// This adapter has an uninterrupted pair of byte counter readings.
    pub valid: bool,
    pub down_bps: u64,
    pub up_bps: u64,
    pub received: u64,
    pub sent: u64,
}

#[derive(Debug, Clone, Default)]
pub struct DiskSample {
    /// Both rate counters are available. Capacity is independent of this flag.
    pub valid: bool,
    /// PhysicalDisk total or a complete logical-volume fallback.
    pub read_bps: u64,
    pub write_bps: u64,
    /// Capacity is the sum of fixed, drive-lettered volumes.
    pub total: u64,
    pub used: u64,
    pub drives: Vec<DriveSample>,
}

#[derive(Debug, Clone, Default)]
pub struct DriveSample {
    pub name: String,
    /// Valid read and write rates for this volume on this tick.
    pub valid: bool,
    pub read_bps: u64,
    pub write_bps: u64,
    pub total: u64,
    pub used: u64,
}

#[derive(Debug, Clone, Default)]
pub struct ProcessSample {
    pub pid: u32,
    pub parent_pid: u32,
    pub system_service: bool,
    /// Label for grouping. A PID and its original image name remain available.
    pub application: Option<std::sync::Arc<str>>,
    pub name: String,
    /// CPU and I/O deltas belong to the same process instance. New or
    /// recycled PIDs have instantaneous memory information but no rate yet.
    pub rates_valid: bool,
    /// Share of the whole machine, even with simultaneous multithreading.
    pub cpu_pct: f32,
    /// Resident working set, including shared pages.
    pub memory: u64,
    pub read_bps: u64,
    pub write_bps: u64,
    /// False when Windows only supplies general (file, device and other) I/O.
    pub disk_specific: bool,
    /// Combined Windows-attributed network traffic. Some belongs to System.
    pub network_bps: Option<u64>,
    pub threads: u32,
    /// Creation FILETIME in 100 ns units. Together with PID this identifies an
    /// instance, even when Windows recycles a process ID between samples.
    pub started: u64,
}

#[derive(Default)]
pub struct HostSampler {
    hardware: hardware::Hardware,
    network: network::Network,
    processes: processes::Processes,
}

impl HostSampler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sample(&mut self) -> HostSample {
        let mut host = HostSample {
            // SAFETY: GetTickCount64 takes no pointers or handles.
            uptime_secs: unsafe { GetTickCount64() } / 1_000,
            memory: memory(),
            ..HostSample::default()
        };
        self.hardware.sample_into(&mut host);
        host.network = self.network.sample();
        (host.processes, host.processes_valid) = self.processes.sample(host.cores.len());
        application::assign(&mut host.processes);
        host
    }
}

fn memory() -> MemorySample {
    let mut p = PERFORMANCE_INFORMATION::default();
    // SAFETY: p is a writable PERFORMANCE_INFORMATION of the supplied size.
    if unsafe { GetPerformanceInfo(&mut p, size_of_val(&p) as u32) } != 0 {
        let bytes = |pages: usize| (pages as u64).saturating_mul(p.PageSize as u64);
        return MemorySample {
            total: bytes(p.PhysicalTotal),
            used: bytes(p.PhysicalTotal.saturating_sub(p.PhysicalAvailable)),
            cached: bytes(p.SystemCache),
            commit_used: bytes(p.CommitTotal),
            commit_limit: bytes(p.CommitLimit),
        };
    }
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: m has the required length field and writable output fields.
    if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
        return MemorySample {
            total: m.ullTotalPhys,
            used: m.ullTotalPhys.saturating_sub(m.ullAvailPhys),
            commit_limit: m.ullTotalPageFile,
            commit_used: m.ullTotalPageFile.saturating_sub(m.ullAvailPageFile),
            ..Default::default()
        };
    }
    MemorySample::default()
}

fn wide_string(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

fn rate(current: u64, previous: u64, seconds: f64) -> u64 {
    if seconds > 0.0 {
        (current.saturating_sub(previous) as f64 / seconds).round() as u64
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_rates_handle_elapsed_time_and_resets() {
        assert_eq!(rate(120, 100, 0.25), 80);
        assert_eq!(rate(125, 100, 1.5), 17);
        assert_eq!(rate(50, 100, 2.0), 0);
        assert_eq!(rate(120, 100, 0.0), 0);
    }

    #[test]
    fn live_host_snapshot_includes_this_process() {
        let mut sampler = HostSampler::new();
        let first = sampler.sample();
        assert!(!first.cores.is_empty());
        assert!(!first.cpu_valid && !first.processes_valid);
        assert_eq!(first.freq_mhz, 0);
        assert!(!first.network.valid && !first.disk.valid);
        assert!(first.network.interfaces.iter().all(|n| !n.valid));
        assert!(first.disk.drives.iter().all(|d| !d.valid));
        assert!(first.memory.total > 0 && first.memory.used <= first.memory.total);
        let current = first
            .processes
            .iter()
            .find(|p| p.pid == std::process::id())
            .unwrap();
        assert!(current.started != 0 && !current.name.is_empty() && current.memory != 0);
        assert!(!current.rates_valid);
        std::thread::sleep(std::time::Duration::from_millis(500));
        let next = sampler.sample();
        assert!(next.cpu_valid && next.processes_valid);
        assert!(
            next.processes
                .iter()
                .any(|p| p.pid == std::process::id() && p.rates_valid)
        );
        assert!((0.0..=100.0).contains(&next.cpu_pct));
        assert!(next.cores.iter().all(|c| (0.0..=100.0).contains(c)));
        assert!(
            next.processes
                .iter()
                .all(|p| (0.0..=100.0).contains(&p.cpu_pct))
        );
    }
}

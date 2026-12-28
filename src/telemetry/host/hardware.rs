use super::super::pdh::{Counter, Query};
use super::{DiskSample, HostSample, capacity::Capacity, wide_string};
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use windows_sys::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessorPerformanceInformation,
};
use windows_sys::Win32::System::{
    Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW},
    SystemInformation::{GetLogicalProcessorInformationEx, RelationProcessorCore},
    Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetActiveProcessorGroupCount},
    WindowsProgramming::SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION as CpuTime,
};
use windows_sys::core::w;

pub(super) struct Hardware {
    name: String,
    physical: u32,
    nominal_mhz: u32,
    times: Vec<CpuTime>,
    previous: Vec<CpuTime>,
    capacity: Capacity,
    counters: Counters,
}

impl Default for Hardware {
    fn default() -> Self {
        // SAFETY: These are simple Win32 count queries with no output pointers.
        let logical = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1);
        let groups = unsafe { GetActiveProcessorGroupCount() };
        let (name, nominal_mhz) = cpu_info();
        Self {
            name,
            physical: physical_cores(),
            nominal_mhz,
            times: vec![CpuTime::default(); logical as usize],
            previous: Vec::new(),
            capacity: Capacity::new(),
            counters: Counters::new(groups > 1),
        }
    }
}

impl Hardware {
    pub(super) fn sample_into(&mut self, host: &mut HostSample) {
        host.cpu_name.clone_from(&self.name);
        host.physical_cores = self.physical;
        host.freq_mhz = 0;
        host.core_clocks.clear();
        // Rates are never written into the capacity cache.
        let now = Instant::now();
        host.disk.clone_from(self.capacity.sample(now));
        host.cores = vec![0.0; self.times.len()];
        host.cpu_valid = self.read_cpu(&mut host.cores);
        self.counters.update(host, self.nominal_mhz, now);
        if host.cpu_valid {
            host.cpu_pct = host.cores.iter().sum::<f32>() / host.cores.len() as f32;
        }
    }

    fn read_cpu(&mut self, cores: &mut [f32]) -> bool {
        let mut bytes = 0;
        let capacity = size_of_val(self.times.as_slice()) as u32;
        // SAFETY: times is an aligned array of Windows processor-time records.
        // The system writes at most capacity bytes. On systems which restrict
        // this API to the calling group we use PDH's multi-group view below.
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessorPerformanceInformation,
                self.times.as_mut_ptr().cast(),
                capacity,
                &mut bytes,
            )
        };
        if status < 0 || bytes != capacity {
            return false;
        }
        let mut valid = self.previous.len() == self.times.len();
        for ((out, now), old) in cores.iter_mut().zip(&self.times).zip(&self.previous) {
            if let Some(value) = utilization(now, old) {
                *out = value;
            } else {
                valid = false;
            }
        }
        self.previous.clone_from(&self.times);
        valid
    }
}

fn utilization(now: &CpuTime, old: &CpuTime) -> Option<f32> {
    // Windows' kernel time includes idle time. All three counters use 100 ns.
    let idle = now.IdleTime - old.IdleTime;
    let total = (now.KernelTime - old.KernelTime) + (now.UserTime - old.UserTime);
    (total > 0 && idle >= 0).then(|| 100.0 * (total - idle).max(0) as f32 / total as f32)
}

fn cpu_info() -> (String, u32) {
    let key = w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
    let mut name = [0u16; 256];
    let mut mhz = 0u32;
    // SAFETY: Both destinations have the indicated type and capacity. Registry
    // strings are bounded by our output array even if no NUL is present.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            null_mut(),
            name.as_mut_ptr().cast(),
            &mut (size_of_val(&name) as u32),
        );
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            w!("~MHz"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut mhz).cast(),
            &mut (size_of_val(&mhz) as u32),
        );
    }
    let name = wide_string(&name)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (
        if name.is_empty() {
            "CPU".to_owned()
        } else {
            name
        },
        mhz,
    )
}

fn physical_cores() -> u32 {
    // Query only RelationProcessorCore so each variable-length record is one
    // physical core, even with heterogeneous SMT widths or processor groups.
    let mut bytes = 0;
    // SAFETY: A null buffer asks for the byte count.
    unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, null_mut(), &mut bytes) };
    if bytes == 0 || bytes > 4 * 1024 * 1024 {
        return 0;
    }
    let mut storage = vec![0u64; (bytes as usize).div_ceil(8)];
    // SAFETY: u64 storage is aligned and large enough for the requested bytes.
    if unsafe {
        GetLogicalProcessorInformationEx(
            RelationProcessorCore,
            storage.as_mut_ptr().cast(),
            &mut bytes,
        )
    } == 0
    {
        return 0;
    }
    let mut remaining = bytes as usize;
    let mut count = 0;
    while remaining >= 8 {
        // SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX begins with two DWORDs,
        // Relationship and Size. A variable-length record can be shorter than
        // the full union in the SDK, so only read that fixed header.
        let offset = bytes as usize - remaining;
        // SAFETY: The loop ensures all 8 header bytes are in storage.
        let size = unsafe {
            storage
                .as_ptr()
                .cast::<u8>()
                .add(offset + 4)
                .cast::<u32>()
                .read_unaligned()
        } as usize;
        if size < 8 || size > remaining {
            return 0;
        }
        count += 1;
        remaining -= size;
    }
    count
}

const PATHS: [&str; 6] = [
    r"\PhysicalDisk(*)\Disk Read Bytes/sec",
    r"\PhysicalDisk(*)\Disk Write Bytes/sec",
    r"\LogicalDisk(*)\Disk Read Bytes/sec",
    r"\LogicalDisk(*)\Disk Write Bytes/sec",
    r"\Processor Information(*)\% Processor Performance",
    r"\Processor Information(*)\% Processor Time",
];

#[derive(Default)]
struct Retry {
    seconds: u64,
    next: Option<Instant>,
}

impl Retry {
    fn due(&self, now: Instant) -> bool {
        self.next.is_none_or(|next| now >= next)
    }

    fn fail(&mut self, now: Instant) {
        self.seconds = (self.seconds * 2).clamp(1, 60);
        self.next = Some(now + Duration::from_secs(self.seconds));
    }
}

fn register_missing<T>(slots: &mut [Option<T>], mut add: impl FnMut(&str) -> Option<T>) {
    for (slot, path) in slots.iter_mut().zip(PATHS) {
        if slot.is_none() {
            *slot = add(path);
        }
    }
}

struct Counters {
    query: Option<Query>,
    slots: [Option<Counter>; PATHS.len()],
    requested: usize,
    retry: Retry,
    primed: bool,
    // PDH returns lexicographic names and can omit invalid instances.
    clocks: Vec<((u32, u32), u32)>,
}

impl Counters {
    fn new(multiple_groups: bool) -> Self {
        let mut counters = Self {
            query: None,
            slots: [None; PATHS.len()],
            // Only machines with multiple processor groups need the last path.
            requested: PATHS.len() - usize::from(!multiple_groups),
            retry: Retry::default(),
            primed: false,
            clocks: Vec::new(),
        };
        // Discover providers before the first collection deadline starts.
        counters.connect(Instant::now());
        counters
    }

    fn connect(&mut self, now: Instant) {
        let wanted = &mut self.slots[..self.requested];
        if wanted.iter().all(Option::is_some) || !self.retry.due(now) {
            return;
        }
        if self.query.is_none() {
            self.query = Query::new();
        }
        if let Some(query) = &mut self.query {
            register_missing(wanted, |path| query.add(path));
        }
        if wanted.iter().any(Option::is_none) {
            self.retry.fail(now);
        }
    }

    fn update(&mut self, host: &mut HostSample, nominal_mhz: u32, now: Instant) {
        // Only use handles present before this tick. A newly attached rate
        // needs one baseline, while existing counters keep their intervals.
        let [read, write, volume_read, volume_write, performance, groups] = self.slots;
        self.connect(now);
        let Some(query) = &mut self.query else { return };
        if !query.collect() {
            // Keep a functioning query through a single transient failure.
            // Reopen if even the next baseline cannot be collected.
            if !self.primed {
                self.query = None;
                self.slots.fill(None);
                if self.retry.due(now) {
                    self.retry.fail(now);
                }
            }
            self.primed = false;
            return;
        }
        if self.slots[..self.requested].iter().all(Option::is_some) {
            self.retry = Retry::default();
        }
        if !std::mem::replace(&mut self.primed, true) {
            return;
        }
        let read = DiskRate::read(query, read, volume_read);
        let write = DiskRate::read(query, write, volume_write);
        apply_disk_rates(&mut host.disk, &read, &write);

        // Read the aggregate and the individual clocks in the same pass.
        // Windows reports active performance as a percentage of nominal.
        // Zero / absent readings are never substituted with a base clock.
        if let Some(counter) = performance
            && nominal_mhz != 0
        {
            self.clocks.clear();
            query.read(counter, |name, value| {
                let mhz = active_mhz(nominal_mhz, Some(value));
                if name.eq_ignore_ascii_case("_Total") {
                    host.freq_mhz = mhz;
                } else if let Some(id) = processor_id(name) {
                    self.clocks.push((id, mhz));
                }
            });
            assign_clocks(host, &mut self.clocks);
        }
        if let Some(counter) = groups {
            let mut cores = Vec::with_capacity(host.cores.len());
            query.read(counter, |name, value| {
                if let Some(id) = processor_id(name) {
                    cores.push((id, value.clamp(0.0, 100.0) as f32));
                }
            });
            if cores.len() == host.cores.len() {
                cores.sort_unstable_by_key(|c| c.0);
                for (out, (_, value)) in host.cores.iter_mut().zip(cores) {
                    *out = value;
                }
                host.cpu_valid = true;
            }
        }
    }
}

fn assign_clocks(host: &mut HostSample, rows: &mut [((u32, u32), u32)]) {
    host.core_clocks.clear();
    // Keep the same ordering as the load meters, including across groups.
    // Never shift a later clock onto an earlier CPU when a row is missing.
    if rows.len() != host.cores.len() {
        return;
    }
    rows.sort_unstable_by_key(|&(id, _)| id);
    if !rows.windows(2).any(|w| w[0].0 == w[1].0) {
        host.core_clocks.extend(rows.iter().map(|&(_, mhz)| mhz));
    }
}

fn active_mhz(nominal_mhz: u32, performance: Option<f64>) -> u32 {
    // The registry supplies only the reference clock. A sampled percentage
    // is required to estimate the active frequency, including boost.
    performance
        .filter(|p| *p > 0.0 && *p < 1_000.0)
        .map_or(0, |pct| {
            (f64::from(nominal_mhz) * pct / 100.0).round() as u32
        })
}

/// Physical and logical rates from one successful PDH collection, for a
/// single direction. An idle drive has Some(0), a missing instance has None.
#[derive(Default)]
struct DiskRate {
    physical: Option<u64>,
    covered: u32,
    logical: [Option<u64>; 26],
}

impl DiskRate {
    fn read(query: &mut Query, physical: Option<Counter>, logical: Option<Counter>) -> Self {
        let mut result = Self::default();
        if let Some(counter) = physical {
            query.read(counter, |name, value| {
                if value >= 0.0 {
                    result.add_disk(name, value.round() as u64);
                }
            });
        }
        if let Some(counter) = logical {
            query.read(counter, |name, value| {
                if let Some(index) = letter(name)
                    && value >= 0.0
                {
                    result.logical[index] = Some(value.round() as u64);
                }
            });
        }
        result
    }

    fn add_disk(&mut self, name: &str, value: u64) {
        if name.eq_ignore_ascii_case("_Total") {
            self.physical = Some(value);
        } else {
            // PhysicalDisk instances are named e.g. "0 C: E:" or "1 D:".
            for i in name.split_whitespace().filter_map(letter) {
                self.covered |= 1 << i;
            }
        }
    }

    fn complete(&self, required: u32) -> Option<u64> {
        // Some drivers give only disk numbers and no drive letters. There is
        // no evidence of a partial physical total on those systems.
        self.physical
            .filter(|_| self.covered == 0 || self.covered & required == required)
    }
}

fn letter(name: &str) -> Option<usize> {
    match name.as_bytes() {
        [c, b':'] if c.is_ascii_alphabetic() => Some((c.to_ascii_uppercase() - b'A') as usize),
        _ => None,
    }
}

fn apply_disk_rates(disk: &mut DiskSample, read: &DiskRate, write: &DiskRate) {
    let mut required = 0;
    let mut logical = (!disk.drives.is_empty()).then_some((0u64, 0u64));
    for drive in &mut disk.drives {
        let pair = letter(&drive.name).and_then(|index| {
            // The capacity cache may still list a detached drive, or a
            // virtual volume may not expose counters at all. Only require
            // letters that have evidence of a counter in this collection.
            let bit = 1 << index;
            if read.logical[index].is_some()
                || write.logical[index].is_some()
                || (read.covered | write.covered) & bit != 0
            {
                required |= bit;
            }
            read.logical[index].zip(write.logical[index])
        });
        drive.valid = pair.is_some();
        (drive.read_bps, drive.write_bps) = pair.unwrap_or_default();
        logical = logical
            .zip(pair)
            .map(|((r, w), (dr, dw))| (r.saturating_add(dr), w.saturating_add(dw)));
    }
    // Prefer measured device traffic. Logical rates can differ due to caching
    // and virtualization. Fall back to *all* fixed volumes only if the physical
    // total is missing or a named disk instance drops out of that set.
    let rates = read
        .complete(required)
        .zip(write.complete(required))
        .or(logical);
    disk.valid = rates.is_some();
    (disk.read_bps, disk.write_bps) = rates.unwrap_or_default();
}

fn processor_id(name: &str) -> Option<(u32, u32)> {
    let (group, cpu) = name.split_once(',')?;
    Some((group.parse().ok()?, cpu.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::super::DriveSample;
    use super::*;

    #[test]
    fn idle_counts_as_kernel_time_and_deltas_are_bounded() {
        let old = CpuTime::default();
        let now = CpuTime {
            KernelTime: 80,
            IdleTime: 60,
            UserTime: 20,
            ..old
        };
        assert_eq!(utilization(&now, &old), Some(40.0));
        assert_eq!(utilization(&now, &now), None);
        assert_eq!(utilization(&old, &now), None);
        let idle = CpuTime {
            KernelTime: 80,
            IdleTime: 80,
            ..old
        };
        assert_eq!(utilization(&idle, &old), Some(0.0));
    }

    #[test]
    fn processor_order_is_numeric_and_skips_totals() {
        assert_eq!(processor_id("_Total"), None);
        assert_eq!(processor_id("1,_Total"), None);
        assert!(processor_id("1,9") < processor_id("1,10"));
        assert_eq!(processor_id("1,0"), Some((1, 0)));
    }

    #[test]
    fn clock_needs_a_valid_measurement_and_a_reference() {
        for missing in [None, Some(0.0), Some(-1.0), Some(f64::NAN), Some(1_000.0)] {
            assert_eq!(active_mhz(3_000, missing), 0);
        }
        assert_eq!(active_mhz(0, Some(105.0)), 0);
        assert_eq!(active_mhz(3_000, Some(115.0)), 3_450);
        assert_eq!(active_mhz(3_000, Some(50.0)), 1_500);
    }

    #[test]
    fn clocks_match_numeric_processor_order_or_are_hidden() {
        let mut host = HostSample {
            cores: vec![0.; 4],
            ..Default::default()
        };
        let mut rows = [((0, 10), 3400), ((0, 2), 2500), ((1, 0), 4200), ((0, 1), 0)];
        assign_clocks(&mut host, &mut rows);
        assert_eq!(host.core_clocks, [0, 2500, 3400, 4200]);
        assign_clocks(&mut host, &mut rows[1..]);
        assert!(host.core_clocks.is_empty());
        rows[1] = rows[0];
        assign_clocks(&mut host, &mut rows);
        assert!(host.core_clocks.is_empty());
    }

    #[test]
    #[ignore = "reads the local processor performance counters"]
    fn live_processor_clocks() {
        let mut hardware = Hardware::default();
        let mut host = HostSample::default();
        hardware.sample_into(&mut host);
        assert_eq!(host.freq_mhz, 0);
        assert!(host.core_clocks.is_empty());
        std::thread::sleep(Duration::from_millis(1100));
        hardware.sample_into(&mut host);
        let populated = host.core_clocks.iter().filter(|&&v| v > 0).count();
        println!(
            "Active clocks {populated}/{} logical processors, aggregate {} MHz",
            host.cores.len(),
            host.freq_mhz
        );
        assert!(host.core_clocks.is_empty() || host.core_clocks.len() == host.cores.len());
        assert!(host.core_clocks.iter().all(|&mhz| mhz < 100_000));
    }

    #[test]
    fn pdh_retries_only_missing_counters_with_capped_backoff() {
        let mut now = Instant::now();
        let mut retry = Retry::default();
        for seconds in [1, 2, 4, 8, 16, 32, 60, 60] {
            assert!(retry.due(now));
            retry.fail(now);
            now += Duration::from_secs(seconds);
            assert!(!retry.due(now - Duration::from_millis(1)));
        }
        assert!(retry.due(now));

        let mut slots = [None; PATHS.len()];
        register_missing(&mut slots[..5], |p| (p != PATHS[1]).then_some(1));
        assert_eq!(slots, [Some(1), None, Some(1), Some(1), Some(1), None]);
        register_missing(&mut slots, |p| {
            assert!(p == PATHS[1] || p == PATHS[5]);
            Some(2)
        });
        assert_eq!(slots, [1, 2, 1, 1, 1, 2].map(Some));
        register_missing(&mut slots, |_| panic!("already registered"));
    }

    fn two_volumes() -> DiskSample {
        DiskSample {
            drives: ["C:", "D:"]
                .map(|s| DriveSample {
                    name: s.into(),
                    ..Default::default()
                })
                .to_vec(),
            ..Default::default()
        }
    }

    #[test]
    fn detached_or_counterless_volume_does_not_hide_physical_totals() {
        let mut disk = two_volumes();
        let mut read = DiskRate::default();
        let mut write = DiskRate::default();
        for (rate, physical) in [(&mut read, 40), (&mut write, 50)] {
            rate.logical[2] = Some(10);
            rate.logical[3] = Some(30);
            rate.add_disk("_Total", physical);
            rate.add_disk("0 C:", physical);
        }
        apply_disk_rates(&mut disk, &read, &write);
        assert!(disk.drives[1].valid);
        // D: vanishes from the current collection before capacity refresh.
        read.logical[3] = None;
        write.logical[3] = None;
        apply_disk_rates(&mut disk, &read, &write);
        assert!(disk.valid && disk.drives[0].valid && !disk.drives[1].valid);
        assert_eq!((disk.read_bps, disk.write_bps), (40, 50));
        assert_eq!((disk.drives[1].read_bps, disk.drives[1].write_bps), (0, 0));

        // One direction, even if idle, is evidence D: is present. Neither
        // the partial physical nor the partial logical total is sufficient.
        write.logical[3] = Some(0);
        apply_disk_rates(&mut disk, &read, &write);
        assert!(!disk.valid);
        read.logical[3] = Some(0);
        apply_disk_rates(&mut disk, &read, &write);
        assert!(disk.valid && disk.drives[1].valid);
        assert_eq!((disk.read_bps, disk.write_bps), (10, 10));
    }

    #[test]
    fn physical_totals_without_letters_work_while_capacity_is_pending() {
        let mut rate = DiskRate::default();
        rate.add_disk("0", 0);
        rate.add_disk("_Total", 0);
        for mut disk in [DiskSample::default(), two_volumes()] {
            apply_disk_rates(&mut disk, &rate, &rate);
            assert!(disk.valid && disk.drives.iter().all(|d| !d.valid));
            assert_eq!((disk.read_bps, disk.write_bps), (0, 0));
            apply_disk_rates(&mut disk, &rate, &DiskRate::default());
            assert!(!disk.valid);
        }
    }

    #[test]
    fn physical_disk_preferred_unless_instances_are_missing() {
        let mut disk = two_volumes();
        let mut rate = DiskRate::default();
        rate.logical[2] = Some(10);
        rate.logical[3] = Some(20);
        rate.add_disk("_Total", 9);
        rate.add_disk("0 C:", 9);
        apply_disk_rates(&mut disk, &rate, &rate);
        assert_eq!((disk.valid, disk.read_bps), (true, 30)); // missing D:
        rate.add_disk("1 d: E:", 0);
        apply_disk_rates(&mut disk, &rate, &rate);
        assert_eq!((disk.valid, disk.read_bps), (true, 9));
        rate.physical = Some(0);
        apply_disk_rates(&mut disk, &rate, &rate);
        assert_eq!((disk.valid, disk.read_bps), (true, 0));
        rate.logical[3] = None;
        rate.physical = None;
        apply_disk_rates(&mut disk, &rate, &rate);
        assert!(!disk.valid && disk.drives[0].valid && !disk.drives[1].valid);
    }
}

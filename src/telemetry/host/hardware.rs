use super::super::pdh::{Counter, Query};
use super::{DiskSample, DriveSample, HostSample, wide_string};
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use windows_sys::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessorPerformanceInformation,
};
use windows_sys::Win32::{
    Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives},
    System::{
        Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW},
        SystemInformation::{GetLogicalProcessorInformationEx, RelationProcessorCore},
        Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetActiveProcessorGroupCount},
        WindowsProgramming::{DRIVE_FIXED, SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION as CpuTime},
    },
};
use windows_sys::core::w;

pub(super) struct Hardware {
    name: String,
    physical: u32,
    nominal_mhz: u32,
    times: Vec<CpuTime>,
    previous: Vec<CpuTime>,
    capacity: Option<(Instant, DiskSample)>,
    counters: Option<Counters>,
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
            capacity: None,
            counters: Counters::new(groups > 1),
        }
    }
}

impl Hardware {
    pub(super) fn sample_into(&mut self, host: &mut HostSample) {
        host.cpu_name.clone_from(&self.name);
        host.physical_cores = self.physical;
        host.freq_mhz = self.nominal_mhz;
        // Capacity and volume discovery can wake sleeping drives. Only refresh
        // those every 30 seconds. PDH rates are read on every tick and never
        // written into this cache, so a failed read cannot reuse stale rates.
        let now = Instant::now();
        if self
            .capacity
            .as_ref()
            .is_some_and(|(at, _)| now.duration_since(*at) >= Duration::from_secs(30))
        {
            self.capacity = None;
        }
        let (_, capacity) = self.capacity.get_or_insert_with(|| (now, volumes()));
        host.disk.clone_from(capacity);
        host.cores = vec![0.0; self.times.len()];
        host.cpu_valid = self.read_cpu(&mut host.cores);
        if let Some(counters) = &mut self.counters {
            counters.update(host);
        }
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

fn volumes() -> DiskSample {
    let mut disk = DiskSample::default();
    // SAFETY: GetLogicalDrives returns a bit mask without any output pointers.
    let drives = unsafe { GetLogicalDrives() };
    for i in 0..26u8 {
        if drives & (1 << i) == 0 {
            continue;
        }
        let letter = b'A' + i;
        let path = [letter as u16, b':' as u16, b'\\' as u16, 0];
        let mut free = 0;
        let mut total = 0;
        // SAFETY: The root path is NUL-terminated and outputs are writable
        // u64s. Avoid probing disconnected network shares and optical drives.
        let accessible = unsafe {
            GetDriveTypeW(path.as_ptr()) == DRIVE_FIXED
                // Pair the caller-visible total with caller-visible free space
                // so NTFS quotas cannot drive the reported usage below zero.
                && GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut total, null_mut()) != 0
        };
        if accessible && total > 0 {
            let used = total.saturating_sub(free);
            disk.total = disk.total.saturating_add(total);
            disk.used = disk.used.saturating_add(used);
            disk.drives.push(DriveSample {
                name: format!("{}:", letter as char),
                total,
                used,
                ..Default::default()
            });
        }
    }
    disk
}

struct Counters {
    query: Query,
    primed: bool,
    read: Option<Counter>,
    write: Option<Counter>,
    volume_read: Option<Counter>,
    volume_write: Option<Counter>,
    performance: Option<Counter>,
    groups: Option<Counter>,
}

impl Counters {
    fn new(multiple_groups: bool) -> Option<Self> {
        let mut query = Query::new()?;
        Some(Self {
            primed: false,
            read: query.add(r"\PhysicalDisk(*)\Disk Read Bytes/sec"),
            write: query.add(r"\PhysicalDisk(*)\Disk Write Bytes/sec"),
            volume_read: query.add(r"\LogicalDisk(*)\Disk Read Bytes/sec"),
            volume_write: query.add(r"\LogicalDisk(*)\Disk Write Bytes/sec"),
            performance: query.add(r"\Processor Information(_Total)\% Processor Performance"),
            groups: if multiple_groups {
                query.add(r"\Processor Information(*)\% Processor Time")
            } else {
                None
            },
            query,
        })
    }

    fn update(&mut self, host: &mut HostSample) {
        if !self.query.collect() {
            self.primed = false;
            return;
        }
        if !std::mem::replace(&mut self.primed, true) {
            return;
        }
        let read = DiskRate::read(&mut self.query, self.read, self.volume_read);
        let write = DiskRate::read(&mut self.query, self.write, self.volume_write);
        apply_disk_rates(&mut host.disk, &read, &write);

        // Processor Performance is relative to nominal clock, not capped at
        // 100%. This yields the effective active frequency, including boost.
        if let Some(pct) = self
            .performance
            .and_then(|c| self.query.value(c))
            .filter(|p| *p > 0.0 && *p < 1_000.0)
        {
            host.freq_mhz = (f64::from(host.freq_mhz) * pct / 100.0).round() as u32;
        }
        if let Some(counter) = self.groups {
            let mut cores = Vec::with_capacity(host.cores.len());
            self.query.read(counter, |name, value| {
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
            required |= 1 << index;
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
    fn physical_disk_preferred_unless_instances_are_missing() {
        let mut disk = DiskSample {
            drives: ["C:", "D:"]
                .map(|s| DriveSample {
                    name: s.into(),
                    ..Default::default()
                })
                .to_vec(),
            ..Default::default()
        };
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

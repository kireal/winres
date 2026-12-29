//! One system snapshot instead of opening every process every refresh. This
//! also lets a normal user see working sets for protected/system processes.
//!
//! The fixed header is the SDK's SYSTEM_PROCESS_INFORMATION. Windows labels
//! some fields reserved. Names and ABI for those fields and the optional
//! extension follow System Informer's phnt/include/ntexapi.h. Unknown extension
//! sizes fall back to general I/O, with no value for process network traffic.

use super::{ProcessSample, rate};
use std::collections::HashMap;
use std::time::Instant;
use windows_sys::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessInformation,
};
use windows_sys::Win32::{
    Foundation::{STATUS_BUFFER_TOO_SMALL, STATUS_INFO_LENGTH_MISMATCH},
    System::WindowsProgramming::{SYSTEM_PROCESS_INFORMATION as Header, SYSTEM_THREAD_INFORMATION},
};

#[derive(Default)]
pub(super) struct Processes {
    storage: Vec<u64>,
    previous: HashMap<u32, Totals>,
    last: Option<Instant>,
}

#[derive(Default, Copy, Clone)]
struct Totals {
    started: u64,
    cpu: u64,
    read: u64,
    write: u64,
    network: Option<u64>,
}

impl Processes {
    pub(super) fn sample(&mut self, logical: usize) -> (Vec<ProcessSample>, bool) {
        let Some(mut data) = query(&mut self.storage) else {
            // Keep the previous baseline on a transient query failure.
            return (Vec::new(), false);
        };
        let now = Instant::now();
        let seconds = self.last.map_or(0.0, |t| (now - t).as_secs_f64());
        // A handful of new processes is common between polls. Leave space
        // for them so a single new PID doesn't double the whole row buffer.
        let mut rows = Vec::with_capacity(self.previous.len() + 16);
        let mut next = HashMap::with_capacity(self.previous.len());
        loop {
            let Some((header, row)) = record(data) else {
                // Never publish a truncated process list as a complete sample.
                return (Vec::new(), false);
            };
            let pid = header.UniqueProcessId.addr() as u32;
            if pid != 0 {
                // Skip PID 0 (System Idle Process): idle isn't CPU usage.
                let (name, extension) = strings_and_counters(&header, row);
                let current = Totals::from_header(&header, extension);
                let mut item = ProcessSample {
                    pid,
                    parent_pid: header.Reserved2.addr() as u32,
                    // The non-interactive Windows service session is already
                    // in this snapshot. No process handles or paths are needed.
                    system_service: header.SessionId == 0,
                    name: name.unwrap_or_else(|| format!("Process {pid}")),
                    started: current.started,
                    memory: header.WorkingSetSize as u64,
                    threads: header.NumberOfThreads,
                    disk_specific: extension.is_some(),
                    ..Default::default()
                };
                current.apply_deltas(self.previous.get(&pid), seconds, logical, &mut item);
                next.insert(pid, current);
                rows.push(item);
            }
            if header.NextEntryOffset == 0 {
                break;
            }
            data = &data[row.len()..];
        }
        self.last = Some(now);
        self.previous = next;
        let valid = rows.iter().any(|p| p.rates_valid);
        (rows, valid)
    }
}

/// The API can return a larger required length as processes or threads are
/// created. Keep a reusable, 8-byte-aligned buffer and leave growth headroom.
fn query(storage: &mut Vec<u64>) -> Option<&[u8]> {
    const LIMIT: usize = 256 * 1024 * 1024;
    if storage.is_empty() {
        storage.resize(128 * 1024, 0);
    }
    for _ in 0..5 {
        let capacity = size_of_val(storage.as_slice());
        let mut bytes = 0;
        // SAFETY: The initialized u64 storage is aligned for a Windows process
        // list and writable for capacity bytes, always under our 256 MiB limit.
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessInformation,
                storage.as_mut_ptr().cast(),
                capacity as u32,
                &mut bytes,
            )
        };
        let bytes = bytes as usize;
        if status >= 0 && bytes <= capacity {
            // SAFETY: All bytes are initialized. The slice borrows storage,
            // preventing a resize until all record/name reads are complete.
            return Some(unsafe { std::slice::from_raw_parts(storage.as_ptr().cast(), bytes) });
        }
        if !matches!(
            status,
            STATUS_INFO_LENGTH_MISMATCH | STATUS_BUFFER_TOO_SMALL
        ) || bytes > LIMIT
            || capacity == LIMIT
        {
            return None;
        }
        let next = (bytes.max(capacity) + capacity / 4).min(LIMIT);
        storage.resize(next.div_ceil(size_of::<u64>()), 0);
    }
    None
}

fn record(data: &[u8]) -> Option<(Header, &[u8])> {
    data.get(..size_of::<Header>())?;
    // SAFETY: Header contains only integers and raw pointers with no validity
    // restrictions. It fits in data. No pointer in the header is dereferenced.
    let header = unsafe { data.as_ptr().cast::<Header>().read_unaligned() };
    let len = match header.NextEntryOffset {
        0 => data.len(),
        n => n as usize,
    };
    (len >= size_of::<Header>() && len <= data.len()).then(|| (header, &data[..len]))
}

/// In the recognized 64-bit Windows layout, a 368-byte
/// SYSTEM_PROCESS_INFORMATION_EXTENSION follows the thread array immediately
/// before the UTF-16 image name. Detect the layout, not an OS version. A short
/// or missing extension must never be mistaken for thread or name data.
fn strings_and_counters(header: &Header, row: &[u8]) -> (Option<String>, Option<Extension>) {
    let Some(offset) = header
        .ImageName
        .Buffer
        .addr()
        .checked_sub(row.as_ptr().addr())
    else {
        return (None, None);
    };
    let bytes = header.ImageName.Length as usize;
    if offset < size_of::<Header>()
        || offset > row.len()
        || bytes == 0
        || bytes % 2 != 0
        || bytes > row.len() - offset
    {
        return (None, None);
    }
    let utf16 = row[offset..offset + bytes]
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes);
    // One UTF-8 byte per UTF-16 unit fits ASCII executable names exactly.
    // Extend as needed for Unicode instead of repeatedly growing every name.
    let mut name = String::with_capacity(bytes / 2);
    name.extend(char::decode_utf16(utf16).map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER)));
    let extension = Extension::decode(&row[..offset], header.NumberOfThreads);
    (Some(name), extension)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Extension {
    read: u64,
    write: u64,
    network: u64,
}

impl Extension {
    fn decode(header_and_threads: &[u8], threads: u32) -> Option<Self> {
        if size_of::<Header>() != 256 || size_of::<SYSTEM_THREAD_INFORMATION>() != 80 {
            return None;
        }
        let threads_len = (threads as usize).checked_mul(size_of::<SYSTEM_THREAD_INFORMATION>())?;
        let start = size_of::<Header>().checked_add(threads_len)?;
        let bytes = header_and_threads.get(start..)?;
        if bytes.len() != 368 {
            return None;
        }
        // PROCESS_DISK_COUNTERS.{BytesRead,BytesWritten} start at 0 and 8.
        // EnergyValues is at 64, with NetworkTxRxBytes at offset 88 within it.
        Some(Self {
            read: word(bytes, 0),
            write: word(bytes, 8),
            network: word(bytes, 64 + 88),
        })
    }
}

fn word(data: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(data[offset..offset + 8].try_into().unwrap())
}

impl Totals {
    fn from_header(header: &Header, extension: Option<Extension>) -> Self {
        // Reserved1 covers the process creation timestamp followed by user and
        // kernel time. Reserved7 is the six-field IO_COUNTERS structure.
        Self {
            started: word(&header.Reserved1, 24),
            cpu: word(&header.Reserved1, 32).saturating_add(word(&header.Reserved1, 40)),
            read: extension.map_or(header.Reserved7[3] as u64, |e| e.read),
            write: extension.map_or(header.Reserved7[4] as u64, |e| e.write),
            network: extension.map(|e| e.network),
        }
    }

    fn apply_deltas(
        &self,
        old: Option<&Self>,
        seconds: f64,
        logical: usize,
        item: &mut ProcessSample,
    ) {
        let Some(old) = old.filter(|p| p.started == self.started && seconds > 0.0) else {
            return;
        };
        // If the extension becomes available/unavailable, the I/O counters
        // change meaning. Never show that change of baseline as a huge spike.
        if self.network.is_some() != old.network.is_some()
            || self.cpu < old.cpu
            || self.read < old.read
            || self.write < old.write
        {
            return;
        }
        let cpu_time = (self.cpu - old.cpu) as f64;
        let available = seconds * 10_000_000.0 * logical.max(1) as f64;
        item.rates_valid = true;
        item.cpu_pct = (100.0 * cpu_time / available).min(100.0) as f32;
        item.read_bps = rate(self.read, old.read, seconds);
        item.write_bps = rate(self.write, old.write, seconds);
        item.network_bps = self
            .network
            .zip(old.network)
            .filter(|(n, p)| n >= p)
            .map(|(n, p)| rate(n, p, seconds));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_child_is_attached_to_its_windows_parent_and_creation_time() {
        use crate::{
            process::{
                self,
                tree::{Forest, Task},
            },
            telemetry::Sample,
        };
        use std::{
            os::windows::process::CommandExt,
            process::{Command, Stdio},
        };
        // An idle shell with AutoRun disabled. Closing its input exits it.
        let mut child = Command::new(crate::platform::system_dir().unwrap().join("cmd.exe"))
            .args(["/D", "/Q"])
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut sampler = Processes::default();
        let mut data = Sample::default();
        data.host.processes = sampler.sample(1).0;
        let pid = child.id();
        child.stdin.take();
        assert!(child.wait().unwrap().success());
        let rows = process::take_rows(&mut data);
        let tree = Forest::new(rows.iter().map(Task::from), false);
        let node = tree.nodes.iter().find(|n| n.task.pid == pid).unwrap();
        let parent = &tree.nodes[node.parent.unwrap()];
        assert!(node.task.start_ticks >= parent.task.start_ticks && parent.task.start_ticks > 0);
        assert_eq!(parent.task.pid, std::process::id());
        assert!(node.task.name.eq_ignore_ascii_case("cmd.exe"));
        if let Some(system) = rows.iter().find(|p| p.pid == 4) {
            assert!(system.system_service);
        }
    }

    #[test]
    #[ignore = "requires a Windows build exposing the known 64-bit process extension"]
    fn live_process_extension_reports_disk_and_network() {
        let mut processes = Processes::default();
        let mut current = || {
            processes
                .sample(1)
                .0
                .into_iter()
                .find(|row| row.pid == std::process::id())
                .unwrap()
        };
        assert!(current().disk_specific);
        let row = current();
        assert!(row.disk_specific && row.rates_valid && row.network_bps.is_some());
    }

    #[test]
    fn process_rates_normalize_to_host_and_ignore_recycled_pids() {
        let mut row = ProcessSample::default();
        let now = Totals {
            started: 1,
            cpu: 10_000_000,
            read: 40,
            write: 120,
            network: Some(250),
        };
        let mut old = Totals {
            started: 0,
            write: 20,
            network: Some(30),
            ..Default::default()
        };
        now.apply_deltas(Some(&old), 1.0, 4, &mut row);
        assert!(!row.rates_valid);
        assert_eq!((row.read_bps, row.cpu_pct, row.network_bps), (0, 0.0, None));
        old.started = 1;
        now.apply_deltas(Some(&old), 1.0, 4, &mut row);
        assert!(row.rates_valid);
        assert_eq!(
            (row.read_bps, row.write_bps, row.cpu_pct, row.network_bps),
            (40, 100, 25.0, Some(220))
        );
    }

    #[test]
    fn truncated_and_invalid_records_cannot_escape_the_snapshot() {
        let mut data = vec![0u8; size_of::<Header>()];
        assert!(record(&data[..data.len() - 1]).is_none());
        assert!(record(&data).is_some());
        for invalid in [1u32, u32::MAX] {
            data[..4].copy_from_slice(&invalid.to_le_bytes());
            assert!(record(&data).is_none());
        }
        let mut header = Header::default();
        header.ImageName.Buffer = data.as_mut_ptr().wrapping_add(data.len()).cast();
        header.ImageName.Length = 2;
        assert_eq!(strings_and_counters(&header, &data), (None, None));
        header.ImageName.Buffer = std::ptr::without_provenance_mut(usize::MAX);
        assert_eq!(strings_and_counters(&header, &data), (None, None));
    }

    #[test]
    fn process_name_reservation_preserves_multibyte_and_surrogate_pairs() {
        let mut data = vec![0u8; size_of::<Header>()];
        let text = "計測📈.exe";
        data.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        let mut header = Header::default();
        header.ImageName.Buffer = data.as_mut_ptr().wrapping_add(size_of::<Header>()).cast();
        header.ImageName.Length = (data.len() - size_of::<Header>()) as u16;
        assert_eq!(
            strings_and_counters(&header, &data),
            (Some(text.into()), None)
        );
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn only_a_complete_known_extension_supplies_disk_and_network() {
        let start = 256 + 3 * 80;
        let mut data = vec![0u8; start + 368];
        data[start..start + 8].copy_from_slice(&1u64.to_le_bytes());
        data[start + 8..start + 16].copy_from_slice(&2u64.to_le_bytes());
        data[start + 152..start + 160].copy_from_slice(&3u64.to_le_bytes());
        assert_eq!(
            Extension::decode(&data, 3),
            Some(Extension {
                read: 1,
                write: 2,
                network: 3
            })
        );
        assert_eq!(Extension::decode(&data, 2), None);
        assert_eq!(Extension::decode(&data, u32::MAX), None);
        assert_eq!(Extension::decode(&data[..data.len() - 1], 3), None);
        data.push(0);
        assert_eq!(Extension::decode(&data, 3), None);
    }
}

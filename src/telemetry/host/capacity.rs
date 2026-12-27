//! Fixed-volume discovery can wake a sleeping drive or stall on a failing
//! device. Keep a single scan in flight and never wait for it on the host
//! sampling thread, including during shutdown.
use super::{DiskSample, DriveSample};
use std::{
    ptr::null_mut,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives},
    System::WindowsProgramming::DRIVE_FIXED,
};

const REFRESH: Duration = Duration::from_secs(30);

pub(super) struct Capacity {
    snapshot: DiskSample,
    pending: Option<Receiver<DiskSample>>,
    next: Instant,
}

impl Capacity {
    pub(super) fn new() -> Self {
        Self {
            snapshot: DiskSample::default(),
            pending: scan(),
            next: Instant::now() + REFRESH,
        }
    }

    pub(super) fn sample(&mut self, now: Instant) -> &DiskSample {
        self.poll(now, scan);
        &self.snapshot
    }

    fn poll(&mut self, now: Instant, start: impl FnOnce() -> Option<Receiver<DiskSample>>) {
        if let Some(reply) = &self.pending {
            match reply.try_recv() {
                Ok(snapshot) => self.snapshot = snapshot,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {}
            }
            self.pending = None;
            self.next = now + REFRESH;
        } else if now >= self.next {
            self.pending = start();
            self.next = now + REFRESH;
        }
    }
}

fn scan() -> Option<Receiver<DiskSample>> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("WinRes capacity".into())
        .spawn(move || {
            let _ = tx.send(volumes());
        })
        .ok()?;
    Some(rx)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_pending_scan_keeps_previous_capacity_and_does_not_block_refresh() {
        let now = Instant::now();
        let (tx, rx) = mpsc::sync_channel(1);
        let mut capacity = Capacity {
            snapshot: DiskSample {
                total: 100,
                ..Default::default()
            },
            pending: None,
            next: now,
        };
        capacity.poll(now, || Some(rx));
        let later = now + REFRESH * 5;
        capacity.poll(later, || panic!("scan already pending"));
        assert_eq!(capacity.snapshot.total, 100);
        tx.send(DiskSample {
            total: 200,
            ..Default::default()
        })
        .unwrap();
        capacity.poll(later, || panic!("no catch-up scans"));
        assert_eq!(capacity.snapshot.total, 200);
        capacity.poll(later + REFRESH / 2, || panic!("refresh too early"));
        capacity.poll(later + REFRESH, || None);
        assert!(capacity.pending.is_none());
        assert_eq!(capacity.snapshot.total, 200);
        capacity.poll(later + REFRESH, || panic!("failed spawn needs backoff"));
    }
}

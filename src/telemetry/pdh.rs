//! A sampling-thread-only PDH query. Counters are indices into their owning
//! query so a stale token can never dereference a freed Windows handle.

use std::mem::{MaybeUninit, size_of};
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE,
    PDH_FMT_COUNTERVALUE_ITEM_W as Item, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhGetFormattedCounterValue, PdhOpenQueryW,
};

// pdh.h defines this modifier outside PDH_FMT. Preserve e.g. frequencies >100%.
const PDH_FMT_NOCAP100: u32 = 0x8000;
const FORMAT: u32 = PDH_FMT_DOUBLE | PDH_FMT_NOCAP100;

#[derive(Debug, Clone, Copy)]
pub struct Counter(usize);

pub struct Query {
    handle: PDH_HQUERY,
    counters: Vec<PDH_HCOUNTER>,
    // A single aligned allocation for the array of items and UTF-16 names.
    scratch: Vec<MaybeUninit<Item>>,
}

impl Query {
    pub fn new() -> Option<Self> {
        let mut handle = null_mut();
        // SAFETY: Null selects real-time data. Drop releases the returned query.
        if unsafe { PdhOpenQueryW(null(), 0, &mut handle) } != 0 {
            return None;
        }
        Some(Self {
            handle,
            counters: Vec::new(),
            scratch: Vec::new(),
        })
    }

    pub fn add(&mut self, english_path: &str) -> Option<Counter> {
        let path: Vec<_> = english_path.encode_utf16().chain([0]).collect();
        let mut handle = null_mut();
        // SAFETY: The wide path stays live for the call. The query owns its counters.
        if unsafe { PdhAddEnglishCounterW(self.handle, path.as_ptr(), 0, &mut handle) } != 0 {
            return None;
        }
        let index = self.counters.len();
        self.counters.push(handle);
        Some(Counter(index))
    }

    pub fn collect(&mut self) -> bool {
        // SAFETY: The query is owned and accessed only on this thread.
        unsafe { PdhCollectQueryData(self.handle) == 0 }
    }

    pub fn value(&self, counter: Counter) -> Option<f64> {
        let handle = *self.counters.get(counter.0)?;
        let mut data = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: The query keeps the counter live and data has the requested layout.
        let status = unsafe { PdhGetFormattedCounterValue(handle, FORMAT, null_mut(), &mut data) };
        if status == 0 { number(&data) } else { None }
    }

    /// Calls `visit` once per valid instance, returning whether any were read.
    /// A rate counter needs two collections before it can return a valid rate.
    pub fn read(&mut self, counter: Counter, mut visit: impl FnMut(&str, f64)) -> bool {
        let Some(&handle) = self.counters.get(counter.0) else {
            return false;
        };
        let mut bytes = 0;
        let mut count = 0;
        // SAFETY: Passing a null buffer and size zero requests its required size.
        let status = unsafe {
            PdhGetFormattedCounterArrayW(handle, FORMAT, &mut bytes, &mut count, null_mut())
        };
        if status != PDH_MORE_DATA || bytes == 0 || bytes > 64 * 1024 * 1024 {
            return false;
        }
        let allocated = bytes as usize;
        let capacity = allocated.div_ceil(size_of::<Item>());
        self.scratch.resize_with(capacity, MaybeUninit::uninit);
        let items = self.scratch.as_mut_ptr().cast::<Item>();
        // SAFETY: Scratch is aligned for Item and covers the requested byte count.
        let status =
            unsafe { PdhGetFormattedCounterArrayW(handle, FORMAT, &mut bytes, &mut count, items) };
        if status != 0 || count as usize > allocated / size_of::<Item>() {
            return false;
        }
        // SAFETY: On success PDH filled count Items and their NUL-terminated
        // names. Nothing touches scratch until the last callback has returned.
        let rows = unsafe { std::slice::from_raw_parts(items, count as usize) };
        let mut any = false;
        let mut name = String::new();
        for row in rows {
            let Some(value) = number(&row.FmtValue) else {
                continue;
            };
            let offset = row.szName.addr().wrapping_sub(items.addr());
            if offset >= allocated || !row.szName.is_aligned() {
                continue;
            }
            let limit = (allocated - offset) / size_of::<u16>();
            // SAFETY: PDH writes a NUL-terminated UTF-16 string inside scratch.
            // Bound the scan by the actual allocation, even for a bad provider.
            let units = unsafe {
                let mut len = 0;
                while len < limit && *row.szName.add(len) != 0 {
                    len += 1;
                }
                if len == limit {
                    continue;
                }
                std::slice::from_raw_parts(row.szName, len)
            };
            name.clear();
            name.extend(char::decode_utf16(units.iter().copied()).map(|c| c.unwrap_or('�')));
            visit(&name, value);
            any = true;
        }
        any
    }
}

fn number(data: &PDH_FMT_COUNTERVALUE) -> Option<f64> {
    if !matches!(data.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA) {
        return None;
    }
    // SAFETY: Both readers request PDH_FMT_DOUBLE and validated CStatus.
    let value = unsafe { data.Anonymous.doubleValue };
    value.is_finite().then_some(value)
}

impl Drop for Query {
    fn drop(&mut self) {
        // SAFETY: Successful PdhOpenQueryW, exclusively owned, closed once.
        unsafe { PdhCloseQuery(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_counters_are_not_idle_readings() {
        let mut value = PDH_FMT_COUNTERVALUE::default();
        value.Anonymous.doubleValue = 0.0;
        assert_eq!(number(&value), Some(0.0));
        value.Anonymous.doubleValue = 173.5;
        value.CStatus = PDH_CSTATUS_NEW_DATA;
        assert_eq!(number(&value), Some(173.5));
        value.CStatus = 0xc000_0bba;
        assert_eq!(number(&value), None);
        value.CStatus = PDH_CSTATUS_VALID_DATA;
        value.Anonymous.doubleValue = f64::NAN;
        assert_eq!(number(&value), None);
    }
}

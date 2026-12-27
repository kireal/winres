//! HWiNFO's optional, local Shared Memory Interface v2. The app never starts
//! HWiNFO, opens its driver, or changes settings. Each poll opens a fresh
//! mapping so the producer can stop, restart or resize between samples.
//! https://www.hwinfo.com/forum/threads/shared-memory-interface-v2.1032/

use super::plausible_temp;
use std::{
    borrow::Cow,
    collections::BTreeMap,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::{
    Win32::{
        Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0},
        System::{
            Memory::{FILE_MAP_READ, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile},
            Threading::{
                MUTEX_MODIFY_STATE, OpenMutexW, ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE,
                WaitForSingleObject,
            },
        },
    },
    core::w,
};

#[derive(Clone, Debug, Default)]
pub(crate) struct Gpu {
    pub model: String,
    // Keep the sensor's coverage attached to its value through selection.
    pub power: Option<(f32, &'static str)>,
    pub temp_c: Option<f32>,
}

#[derive(Default)]
pub(super) struct Readings {
    pub cpu_watts: Option<f32>,
    pub cpu_temp_c: Option<f32>,
    pub total: Option<(f32, &'static str)>,
    pub gpus: Vec<Gpu>,
}

pub(super) fn read() -> Option<Readings> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    // SAFETY: w! emits static, nul-terminated UTF-16 strings.
    let bytes = unsafe {
        snapshot(
            w!("Global\\HWiNFO_SM2_MUTEX"),
            w!("Global\\HWiNFO_SENS_SM2"),
            now,
        )
    }?;
    parse(&bytes, now)
}

/// # Safety
/// The two names must be valid nul-terminated UTF-16 strings for this call.
unsafe fn snapshot(mutex_name: *const u16, mapping_name: *const u16, now: u64) -> Option<Vec<u8>> {
    // SAFETY: Names are valid nul-terminated strings. Only valid handles
    // become OwnedHandles. No handles or mutex are retained after this call.
    let mutex = unsafe {
        let raw = OpenMutexW(
            SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE,
            0,
            mutex_name,
        );
        if raw.is_null() {
            return None;
        }
        OwnedHandle::from_raw_handle(raw)
    };
    // SAFETY: Let a short sensor publication finish. An abandoned mutex grants
    // ownership and must be released, but its data cannot be trusted.
    unsafe {
        match WaitForSingleObject(mutex.as_raw_handle(), 5) {
            WAIT_OBJECT_0 => {}
            WAIT_ABANDONED => {
                ReleaseMutex(mutex.as_raw_handle());
                return None;
            }
            _ => return None,
        }
    }
    let copied = (|| {
        // SAFETY: Only open an existing mapping and only request read access.
        let file = unsafe {
            let raw = OpenFileMappingW(FILE_MAP_READ, 0, mapping_name);
            if raw.is_null() {
                return None;
            }
            OwnedHandle::from_raw_handle(raw)
        };
        let mut header = [0; 48];
        copy_mapping(&file, &mut header)?;
        let layout = Layout::new(&header, now)?;
        let mut bytes = vec![0; layout.end()];
        copy_mapping(&file, &mut bytes)?;
        (bytes.get(..48)? == header).then_some(bytes)
    })();
    // SAFETY: Ownership was acquired above, including on every early return
    // from the closure. Parsing and string processing happen after unlocking.
    unsafe { ReleaseMutex(mutex.as_raw_handle()) };
    copied
}

fn copy_mapping(file: &OwnedHandle, target: &mut [u8]) -> Option<()> {
    // SAFETY: Map exactly the previously bounded size. Windows fails the call
    // if this would go past the section. Copy into private, disjoint storage
    // while holding the producer's mutex and immediately unmap the view.
    unsafe {
        let view = MapViewOfFile(file.as_raw_handle(), FILE_MAP_READ, 0, 0, target.len());
        if view.Value.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(view.Value.cast(), target.as_mut_ptr(), target.len());
        UnmapViewOfFile(view);
    }
    Some(())
}

fn u32_at(data: &[u8], pos: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(pos..pos + 4)?.try_into().ok()?))
}

#[derive(Clone, Copy)]
struct Section {
    offset: usize,
    stride: usize,
    end: usize,
}

impl Section {
    fn new(header: &[u8], pos: usize, minimum: usize) -> Option<Self> {
        let offset = u32_at(header, pos)? as usize;
        let stride = u32_at(header, pos + 4)? as usize;
        let count = u32_at(header, pos + 8)? as usize;
        let end = offset.checked_add(count.checked_mul(stride)?)?;
        (offset >= 44 && stride >= minimum && count > 0 && end <= 8 * 1024 * 1024).then_some(Self {
            offset,
            stride,
            end,
        })
    }

    fn entries(self, bytes: &[u8]) -> Option<std::slice::ChunksExact<'_, u8>> {
        Some(bytes.get(self.offset..self.end)?.chunks_exact(self.stride))
    }
}

struct Layout {
    sensors: Section,
    readings: Section,
}

impl Layout {
    fn new(header: &[u8], now: u64) -> Option<Self> {
        // The live signature is a literal ASCII string, unlike the binary
        // 'DEAD' marker. See the vendor clarification in HWiNFO thread 7618.
        if header.get(..4)? != b"HWiS" || !matches!(u32_at(header, 4)?, 1 | 2) {
            return None;
        }
        let revision = u32_at(header, 8)?;
        let time = u64::from_le_bytes(header.get(12..20)?.try_into().ok()?);
        let period_ms = if revision >= 1 {
            u32_at(header, 44)?
        } else {
            2000
        };
        let max_age = (u64::from(period_ms) * 4).div_ceil(1000).clamp(15, 300);
        if time > now.saturating_add(5) || now.saturating_sub(time) > max_age {
            return None;
        }
        // The first fields have been stable since SM2 version 1. Respect
        // offsets and strides, including the appended UTF-8 fields in v2.
        let sensors = Section::new(header, 20, 264)?;
        let readings = Section::new(header, 32, 316)?;
        let first = sensors.offset.min(readings.offset);
        if (revision >= 1 && first < 48)
            || (sensors.end > readings.offset && readings.end > sensors.offset)
        {
            return None;
        }
        Some(Self { sensors, readings })
    }

    fn end(&self) -> usize {
        self.sensors.end.max(self.readings.end)
    }
}

fn field(bytes: &[u8]) -> Cow<'_, str> {
    let bytes = bytes.split(|&b| b == 0).next().unwrap_or_default();
    // Legacy sensor names can include ANSI trademark symbols. Preserve the
    // ASCII device prefix, but never infer a model from a partial name.
    String::from_utf8_lossy(bytes)
}

fn device<'a>(name: &'a str, prefix: &str) -> Option<(u16, &'a str)> {
    let (number, model) = name.strip_prefix(prefix)?.split_once("]:")?;
    let model = model.split(':').next()?.trim();
    if model.is_empty() {
        return None;
    }
    Some((number.parse().ok()?, model))
}

fn parse(bytes: &[u8], now: u64) -> Option<Readings> {
    let layout = Layout::new(bytes, now)?;
    let mut gpus = BTreeMap::<u16, Gpu>::new();
    let mut names = Vec::new();
    for entry in layout.sensors.entries(bytes)? {
        // Original labels remain stable even if the user renamed a sensor.
        let name = field(&entry[8..136]);
        if let Some((index, model)) = device(&name, "GPU [#") {
            let gpu = gpus.entry(index).or_insert_with(|| Gpu {
                model: model.to_owned(),
                ..Default::default()
            });
            if !gpu.model.eq_ignore_ascii_case(model) {
                // Conflicting aliases must not hide valid CPU/PSU sensors.
                gpu.model.clear();
            }
        }
        names.push(name);
    }
    let mut packages = BTreeMap::new();
    let mut psus = BTreeMap::new();
    let mut result = Readings::default();
    for row in layout.readings.entries(bytes)? {
        let kind = u32_at(row, 0)?;
        if !matches!(kind, 1 | 5) {
            continue;
        }
        let id = u32_at(row, 4)? as usize;
        let name = names.get(id)?;
        let label = field(&row[12..140]);
        let label = label.trim();
        let unit = row[268..284].split(|&b| b == 0).next()?;
        let value = f64::from_le_bytes(row[284..292].try_into().ok()?) as f32;
        let cpu = device(name, "CPU [#").map(|(i, _)| i);
        let gpu = device(name, "GPU [#").and_then(|(i, _)| gpus.get_mut(&i));
        if kind == 1 {
            let temp = match unit.last() {
                Some(b'C') => value,
                Some(b'F') => (value - 32.0) / 1.8,
                _ => continue,
            };
            if !plausible_temp(temp) {
                continue;
            }
            if cpu.is_some()
                && matches!(
                    label,
                    "CPU Package" | "CPU (Tctl/Tdie)" | "CPU (Tdie)" | "CPU Die (average)"
                )
            {
                result.cpu_temp_c = Some(result.cpu_temp_c.map_or(temp, |old| old.max(temp)));
            } else if let Some(gpu) = gpu
                && label == "GPU Temperature"
            {
                gpu.temp_c = Some(temp);
            }
        } else if unit == b"W" && value > 0.0 && value < 100_000.0 {
            match label {
                "CPU Package Power" | "CPU Package Power (SMU)" => {
                    if let Some(cpu) = cpu {
                        packages.insert(cpu, value);
                    }
                }
                "Total System Power" | "Total System Power (PSys)" | "Platform Power" => {
                    result.total = Some((value, "HWiNFO system"));
                }
                // Only explicitly metered full-PSU values qualify. Do not use
                // estimated input, generic VRM "Power (Input)" or sum rails.
                "PSU Power In" | "PSU Input Power" => {
                    psus.insert(id, (value, "HWiNFO PSU input"));
                }
                "PSU Power Out" | "PSU Output Power" | "PSU Power" => {
                    psus.entry(id).or_insert((value, "HWiNFO PSU output"));
                }
                "GPU Total Board Power" | "Total Board Power" => {
                    if let Some(gpu) = gpu {
                        gpu.power = Some((value, "HWiNFO board"));
                    }
                }
                "GPU Power" | "GPU ASIC Power" => {
                    if let Some(gpu) = gpu {
                        // "GPU Power" does not specify which components are
                        // included. Neither fallback supersedes a board meter.
                        let source = if label == "GPU ASIC Power" {
                            "HWiNFO ASIC"
                        } else {
                            "HWiNFO GPU"
                        };
                        gpu.power.get_or_insert((value, source));
                    }
                }
                _ => {}
            }
        }
    }
    if !packages.is_empty() {
        result.cpu_watts = Some(packages.values().sum());
    }
    if psus.len() == 1 {
        result.total = psus.into_values().next();
    }
    result.gpus = gpus
        .into_values()
        .filter(|gpu| !gpu.model.is_empty())
        .collect();
    Some(result)
}

#[cfg(test)]
mod tests;

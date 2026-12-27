//! HWiNFO's optional, local Shared Memory Interface v2. The app never starts
//! HWiNFO, opens its driver, or changes settings. Each poll opens a fresh
//! mapping so the producer can stop, restart or resize between samples.
//! https://www.hwinfo.com/forum/threads/shared-memory-interface-v2.1032/

use super::{Sharing, plausible_temp};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::{
    Win32::{
        Foundation::{
            ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, GetLastError, WAIT_ABANDONED, WAIT_OBJECT_0,
        },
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
    pub temp_source: Option<&'static str>,
    pub total: Option<(f32, &'static str)>,
    pub direct_psu: bool,
    pub gpus: Vec<Gpu>,
}

fn open_error(code: u32) -> Sharing {
    match code {
        ERROR_FILE_NOT_FOUND => Sharing::Missing,
        ERROR_ACCESS_DENIED => Sharing::Denied,
        _ => Sharing::Waiting,
    }
}

pub(super) fn read() -> Result<Readings, Sharing> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Sharing::Waiting)?
        .as_secs();
    // SAFETY: w! emits static, nul-terminated UTF-16 strings.
    let bytes = unsafe {
        snapshot(
            w!("Global\\HWiNFO_SM2_MUTEX"),
            w!("Global\\HWiNFO_SENS_SM2"),
            now,
        )
    }?;
    parse(&bytes, now).ok_or(Sharing::Waiting)
}

/// # Safety
/// The two names must be valid nul-terminated UTF-16 strings for this call.
unsafe fn snapshot(
    mutex_name: *const u16,
    mapping_name: *const u16,
    now: u64,
) -> Result<Vec<u8>, Sharing> {
    // SAFETY: Names are valid nul-terminated strings. Only valid handles
    // become OwnedHandles. No handles or mutex are retained after this call.
    let mutex = unsafe {
        let raw = OpenMutexW(
            SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE,
            0,
            mutex_name,
        );
        if raw.is_null() {
            return Err(open_error(GetLastError()));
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
                return Err(Sharing::Waiting);
            }
            _ => return Err(Sharing::Waiting),
        }
    }
    let copied = (|| {
        // SAFETY: Only open an existing mapping and only request read access.
        let file = unsafe {
            let raw = OpenFileMappingW(FILE_MAP_READ, 0, mapping_name);
            if raw.is_null() {
                return Err(open_error(GetLastError()));
            }
            OwnedHandle::from_raw_handle(raw)
        };
        let mut header = [0; 48];
        copy_mapping(&file, &mut header).ok_or(Sharing::Waiting)?;
        let layout = Layout::new(&header, now).ok_or(Sharing::Waiting)?;
        let mut bytes = vec![0; layout.end()];
        copy_mapping(&file, &mut bytes).ok_or(Sharing::Waiting)?;
        (bytes.get(..48) == Some(&header[..]))
            .then_some(bytes)
            .ok_or(Sharing::Waiting)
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
    utf8: bool,
}

impl Layout {
    fn new(header: &[u8], now: u64) -> Option<Self> {
        // The live signature is a literal ASCII string, unlike the binary
        // 'DEAD' marker. See the vendor clarification in HWiNFO thread 7618.
        let version = u32_at(header, 4)?;
        if header.get(..4)? != b"HWiS" || !matches!(version, 1 | 2) {
            return None;
        }
        let revision = u32_at(header, 8)?;
        let time = u64::from_le_bytes(header.get(12..20)?.try_into().ok()?);
        // Polling period was added in 1.1 and is part of the 2.x header,
        // independent of the minor revision of that version.
        let has_period = version == 2 || revision >= 1;
        let period_ms = if has_period {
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
        let utf8 = version == 2;
        let sensors = Section::new(header, 20, if utf8 { 392 } else { 264 })?;
        let readings = Section::new(header, 32, if utf8 { 460 } else { 316 })?;
        let first = sensors.offset.min(readings.offset);
        if (has_period && first < 48)
            || (sensors.end > readings.offset && readings.end > sensors.offset)
        {
            return None;
        }
        Some(Self {
            sensors,
            readings,
            utf8,
        })
    }

    fn end(&self) -> usize {
        self.sensors.end.max(self.readings.end)
    }
}

fn unit(row: &[u8], utf8: bool) -> &[u8] {
    let cstr = |s: &[u8]| s.iter().position(|&b| b == 0).unwrap_or(s.len());
    // SM2 v2 appends utfLabelUser[128] and utfUnit[16] to the packed
    // 316-byte reading. Units are trustworthy here, user aliases are not.
    if utf8 {
        let bytes = &row[444..460];
        let n = cstr(bytes);
        if n > 0 {
            return bytes[..n].trim_ascii();
        }
    }
    let bytes = &row[268..284];
    bytes[..cstr(bytes)].trim_ascii()
}

fn temperature(value: f32, unit: &[u8]) -> Option<f32> {
    // Legacy ANSI degree sign, UTF-8 degree sign, or plain C/F.
    let degrees = unit
        .strip_prefix(b"\xb0")
        .or_else(|| unit.strip_prefix("°".as_bytes()))
        .unwrap_or(unit);
    let temp = match degrees {
        b"C" => value,
        b"F" => (value - 32.) / 1.8,
        _ => return None,
    };
    plausible_temp(temp).then_some(temp)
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

// Ryzen's instantaneous temperature and short-term die average are distinct
// signals. Never use Tctl alone (it may include an offset), CCD, SoC or VRM.
// https://www.hwinfo.com/forum/threads/cpu-temp-sensors-explanation.5597/
fn cpu_sensor(label: &str) -> Option<(u8, &'static str)> {
    if label.eq_ignore_ascii_case("CPU (Tctl/Tdie)") {
        Some((3, "HWiNFO Tctl/Tdie"))
    } else if label.eq_ignore_ascii_case("CPU (Tdie)") {
        Some((3, "HWiNFO Tdie"))
    } else if label.eq_ignore_ascii_case("CPU Package") {
        Some((2, "HWiNFO package"))
    } else if label.eq_ignore_ascii_case("CPU Die (average)") {
        Some((1, "HWiNFO die average"))
    } else {
        None
    }
}

// Only whole-PSU readings. HWiNFO's "(sum)" is the vendor's aggregate
// output across rails. It is never an input/wall reading. Estimated input
// and generic "Power (Input)" on component regulators do not qualify.
// https://www.hwinfo.com/forum/threads/corsair-hx1500i-not-detected.8359/
fn psu_sensor(label: &str) -> Option<(u8, &'static str)> {
    if label.eq_ignore_ascii_case("PSU Power In") || label.eq_ignore_ascii_case("PSU Input Power") {
        Some((4, "HWiNFO PSU input"))
    } else if label.eq_ignore_ascii_case("PSU Power Out")
        || label.eq_ignore_ascii_case("PSU Output Power")
    {
        Some((3, "HWiNFO PSU output"))
    } else if label.eq_ignore_ascii_case("PSU Power") {
        Some((2, "HWiNFO PSU output"))
    } else if label.eq_ignore_ascii_case("PSU Power (sum)") {
        Some((1, "HWiNFO PSU output sum"))
    } else {
        None
    }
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
    let mut temperatures = BTreeMap::<u16, (u8, f32, &'static str)>::new();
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
        let unit = unit(row, layout.utf8);
        let value = f64::from_le_bytes(row[284..292].try_into().ok()?) as f32;
        let cpu = device(name, "CPU [#").map(|(i, _)| i);
        let gpu = device(name, "GPU [#").and_then(|(i, _)| gpus.get_mut(&i));
        if kind == 1 {
            let Some(temp) = temperature(value, unit) else {
                continue;
            };
            if let Some(cpu) = cpu
                && let Some((priority, source)) = cpu_sensor(label)
            {
                let reading = (priority, temp, source);
                let current = temperatures.entry(cpu).or_insert(reading);
                if reading > *current {
                    *current = reading;
                }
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
                // HWiNFO 8.24 introduced the Psys spelling on recent APUs.
                _ if gpu.is_none()
                    && (label.eq_ignore_ascii_case("Total System Power")
                        || label.eq_ignore_ascii_case("Total System Power (Psys)")
                        || label.eq_ignore_ascii_case("Platform Power")) =>
                {
                    let source = if label.eq_ignore_ascii_case("Total System Power") {
                        "HWiNFO system"
                    } else if label.eq_ignore_ascii_case("Platform Power") {
                        "HWiNFO platform"
                    } else {
                        "HWiNFO Psys"
                    };
                    result.total = Some((value, source));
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
                _ if cpu.is_none() && gpu.is_none() => {
                    if let Some((priority, source)) = psu_sensor(label) {
                        let reading = (priority, value, source);
                        let current = psus.entry(id).or_insert(reading);
                        if priority > current.0 {
                            *current = reading;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    // Pick one sensor per physical CPU, then report the hottest socket.
    if let Some((_, temp, source)) = temperatures
        .into_values()
        .max_by(|a, b| a.1.total_cmp(&b.1))
    {
        result.cpu_temp_c = Some(temp);
        result.temp_source = Some(source);
    }
    if !packages.is_empty() {
        result.cpu_watts = Some(packages.values().sum());
    }
    if psus.len() == 1
        && let Some((priority, watts, source)) = psus.into_values().next()
        && (priority > 1 || result.total.is_none())
    {
        result.direct_psu = priority > 1;
        result.total = Some((watts, source));
    }
    result.gpus = gpus
        .into_values()
        .filter(|gpu| !gpu.model.is_empty())
        .collect();
    Some(result)
}

#[cfg(test)]
mod tests;

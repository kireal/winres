//! Optional driver APIs. Only system-directory DLLs are eligible. Function
//! pointers and device handles never outlive their originating library.

use super::{
    GpuAdapter,
    devices::{Device, Pci},
};
use std::ffi::{CString, c_char, c_void};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::{FARPROC, FreeLibrary, HMODULE},
    System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
};

const NVIDIA: u32 = 0x10de;
const AMD: u32 = 0x1002;

#[derive(Default)]
pub(super) struct Sensors {
    nvidia: Option<Nvml>,
    amd: Option<Adl>,
}

impl Sensors {
    pub(super) fn new(devices: &mut [Device]) -> Self {
        let nvidia = devices
            .iter()
            .any(|d| d.info.vendor_id == NVIDIA && (d.info.dedicated || d.unclassified));
        let amd = devices
            .iter()
            .any(|d| d.info.vendor_id == AMD && d.info.dedicated && d.pci.is_some());
        Self {
            nvidia: nvidia.then(|| Nvml::new(devices)).flatten(),
            amd: amd.then(Adl::new).flatten(),
        }
    }

    pub(super) fn sample(&self, device: &Device, gpu: &mut GpuAdapter) {
        // On AMD APUs the ASIC power sensor can report the *CPU package*.
        // The package meter already includes it. Never count that as GPU watts.
        if !gpu.dedicated {
            return;
        }
        match (gpu.vendor_id, &self.nvidia, &self.amd, device.pci) {
            (NVIDIA, Some(nvml), _, _) => nvml.sample(gpu),
            (AMD, _, Some(adl), Some(pci)) => adl.sample(pci, gpu),
            _ => {}
        }
    }
}

struct Library(HMODULE);

impl Library {
    fn load(name: &str) -> Option<Self> {
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        // SAFETY: Constant driver filename, terminated UTF-16, System32 only.
        let handle =
            unsafe { LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if handle.is_null() {
            None
        } else {
            Some(Self(handle))
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: Paired with one successful LoadLibraryExW.
        unsafe { FreeLibrary(self.0) };
    }
}

macro_rules! export {
    ($lib:ident, $name:literal, $signature:ty) => {{
        // SAFETY: Listed export names and signatures come from the respective
        // C headers. An absent export becomes None. The caller retains the DLL.
        unsafe {
            let ptr = GetProcAddress($lib.0, $name.as_ptr().cast());
            std::mem::transmute::<FARPROC, Option<$signature>>(ptr)
        }
    }};
}

// NVIDIA Management Library. The unversioned memory API takes nvmlMemory_t.
// https://docs.nvidia.com/deploy/nvml-api/latest/api/group__nvmlDeviceQueries.html
type Handle = *mut c_void;
type Lifecycle = unsafe extern "C" fn() -> i32;
type ByPci = unsafe extern "C" fn(*const c_char, *mut Handle) -> i32;
type DeviceCount = unsafe extern "C" fn(*mut u32) -> i32;
type ByIndex = unsafe extern "C" fn(u32, *mut Handle) -> i32;
type DeviceName = unsafe extern "C" fn(Handle, *mut c_char, u32) -> i32;
type Read<T> = unsafe extern "C" fn(Handle, *mut T) -> i32;
type ReadSensor = unsafe extern "C" fn(Handle, u32, *mut u32) -> i32;

#[derive(Default)]
#[repr(C)]
struct Memory {
    total: u64,
    free: u64,
    used: u64,
}

#[derive(Default)]
#[repr(C)]
struct Utilization {
    gpu: u32,
    memory: u32,
}

struct Nvml {
    library: Library,
    devices: Vec<((u64, u32), Handle)>,
    shutdown: Lifecycle,
    power: Option<Read<u32>>,
    temp: Option<ReadSensor>,
    clock: Option<ReadSensor>,
    fan: Option<Read<u32>>,
    memory: Option<Read<Memory>>,
    usage: Option<Read<Utilization>>,
}

impl Nvml {
    fn new(devices: &mut [Device]) -> Option<Self> {
        let lib = Library::load("nvml.dll")?;
        let init = export!(lib, c"nvmlInit_v2", Lifecycle)?;
        let shutdown = export!(lib, c"nvmlShutdown", Lifecycle)?;
        let by_pci = export!(lib, c"nvmlDeviceGetHandleByPciBusId_v2", ByPci);
        // SAFETY: This version of nvmlInit takes no parameters.
        if unsafe { init() } != 0 {
            return None;
        }
        let mut api = Self {
            devices: Vec::new(),
            shutdown,
            power: export!(lib, c"nvmlDeviceGetPowerUsage", Read<u32>),
            temp: export!(lib, c"nvmlDeviceGetTemperature", ReadSensor),
            clock: export!(lib, c"nvmlDeviceGetClockInfo", ReadSensor),
            fan: export!(lib, c"nvmlDeviceGetFanSpeed", Read<u32>),
            memory: export!(lib, c"nvmlDeviceGetMemoryInfo", Read<Memory>),
            usage: export!(lib, c"nvmlDeviceGetUtilizationRates", Read<Utilization>),
            library: lib,
        };
        let single = devices
            .iter()
            .filter(|d| d.info.vendor_id == NVIDIA)
            .count()
            == 1;
        for device in devices.iter_mut().filter(|d| d.info.vendor_id == NVIDIA) {
            let gpu = &mut device.info;
            if !gpu.dedicated && !device.unclassified {
                continue;
            }
            let by_address = device.pci.and_then(|pci| {
                let id = CString::new(format!(
                    "00000000:{:02x}:{:02x}.{:x}",
                    pci.bus, pci.device, pci.function
                ))
                .ok()?;
                let mut handle = null_mut();
                // SAFETY: id is a C string. NVML owns the returned device handle.
                (unsafe { by_pci?(id.as_ptr(), &mut handle) } == 0 && !handle.is_null())
                    .then_some(handle)
            });
            let Some(handle) =
                by_address.or_else(|| single.then(|| api.single_named_device(&gpu.name)).flatten())
            else {
                continue;
            };
            if device.unclassified {
                // A verified NVML frame buffer is only a fallback when neither
                // segment sizes nor Windows hybrid classification is available.
                let Some(memory) =
                    read(handle, api.memory).filter(|m| m.total > 0 && m.used <= m.total)
                else {
                    continue;
                };
                gpu.dedicated = true;
                if gpu.vram_total == 0 {
                    gpu.vram_total = memory.total;
                }
            }
            api.devices.push(((gpu.luid, gpu.physical_index), handle));
        }
        Some(api)
    }

    /// Without a PCI match we require both APIs to see exactly one NVIDIA
    /// device, with matching names. Never assume enumeration order agrees.
    fn single_named_device(&self, expected: &str) -> Option<Handle> {
        let lib = &self.library;
        let count = export!(lib, c"nvmlDeviceGetCount_v2", DeviceCount)?;
        let by_index = export!(lib, c"nvmlDeviceGetHandleByIndex_v2", ByIndex)?;
        let name = export!(lib, c"nvmlDeviceGetName", DeviceName)?;
        let mut n = 0;
        let mut handle = null_mut();
        let mut bytes = [0u8; 128];
        // SAFETY: The NVML session is active. Index zero is requested only if
        // the count is one. All output pointers and the name capacity are valid.
        let valid = unsafe {
            count(&mut n) == 0
                && n == 1
                && by_index(0, &mut handle) == 0
                && !handle.is_null()
                && name(handle, bytes.as_mut_ptr().cast(), bytes.len() as u32) == 0
        };
        let end = bytes.iter().position(|&b| b == 0)?;
        (valid && end > 0 && bytes[..end].eq_ignore_ascii_case(expected.as_bytes()))
            .then_some(handle)
    }

    fn sample(&self, gpu: &mut GpuAdapter) {
        let key = (gpu.luid, gpu.physical_index);
        let Some(&(_, handle)) = self.devices.iter().find(|(address, _)| *address == key) else {
            return;
        };
        if let Some(mw) = read(handle, self.power).filter(|mw| (1..10_000_000).contains(mw)) {
            gpu.power_w = Some(mw as f32 / 1_000.0);
            gpu.power_source = Some("NVIDIA NVML");
        }
        gpu.temp_c = sensor(handle, self.temp)
            .filter(|t| (1..=150).contains(t))
            .map(|t| t as f32);
        gpu.clock_mhz = sensor(handle, self.clock).filter(|mhz| (1..=20_000).contains(mhz));
        gpu.fan_pct = read(handle, self.fan).filter(|&speed| speed <= 200);
        if gpu.usage_pct.is_none()
            && let Some(util) = read(handle, self.usage)
        {
            gpu.usage_pct = (util.gpu <= 100).then_some(util.gpu as f32);
        }
        if gpu.vram_used.is_none()
            && let Some(mem) = read(handle, self.memory)
            && mem.total > 0
            && mem.used <= mem.total
        {
            gpu.vram_used = Some(mem.used);
            gpu.vram_total = mem.total;
        }
    }
}

fn read<T: Default>(device: Handle, function: Option<Read<T>>) -> Option<T> {
    let mut value = T::default();
    // SAFETY: The handle belongs to a live driver instance. The resolved
    // export's argument type determines the exact output storage.
    (unsafe { function?(device, &mut value) } == 0).then_some(value)
}

fn sensor(device: Handle, function: Option<ReadSensor>) -> Option<u32> {
    let mut value = 0;
    // SAFETY: 0 means NVML_TEMPERATURE_GPU or NVML_CLOCK_GRAPHICS.
    (unsafe { function?(device, 0, &mut value) } == 0).then_some(value)
}

impl Drop for Nvml {
    fn drop(&mut self) {
        // SAFETY: Release one successful init while the DLL is still loaded.
        unsafe { (self.shutdown)() };
    }
}

// AMD Display Library. PMLog is an optional compatibility export. Use
// PCI coordinates, as each physical adapter can have multiple ADL entries.
// https://github.com/GPUOpen-LibrariesAndSDKs/display-library/tree/master/include
type Allocate = unsafe extern "system" fn(i32) -> *mut c_void;
type Create = unsafe extern "C" fn(Allocate, i32, *mut Handle) -> i32;
type Destroy = unsafe extern "C" fn(Handle) -> i32;
type AdapterInfo = unsafe extern "C" fn(Handle, *mut AdlInfo, i32) -> i32;
type PmLog = unsafe extern "C" fn(Handle, i32, *mut AdlLog) -> i32;

#[repr(C)]
struct AdlInfo {
    size: i32,
    index: i32,
    udid: [u8; 256],
    bus: i32,
    device: i32,
    function: i32,
    vendor: i32,
    name: [u8; 256],
    display: [u8; 256],
    present: i32,
    exists: i32,
    driver_path: [u8; 256],
    driver_ext: [u8; 256],
    pnp: [u8; 256],
    display_index: i32,
}

#[repr(C)]
struct AdlLog {
    size: i32,
    sensors: [[i32; 2]; 256], // [supported, value]
}

unsafe extern "system" fn allocate(bytes: i32) -> *mut c_void {
    unsafe extern "C" {
        fn malloc(bytes: usize) -> *mut c_void;
    }
    if bytes <= 0 {
        return null_mut();
    }
    // SAFETY: ADL requires a C allocation callback, even for APIs that take
    // caller-owned output buffers and do not return allocated storage.
    unsafe { malloc(bytes as usize) }
}

struct Adl {
    _library: Library,
    context: Handle,
    destroy: Destroy,
    pm_log: PmLog,
    devices: Vec<(Pci, i32)>,
}

impl Adl {
    fn new() -> Option<Self> {
        let lib = Library::load("atiadlxx.dll")?;
        let create = export!(lib, c"ADL2_Main_Control_Create", Create)?;
        let destroy = export!(lib, c"ADL2_Main_Control_Destroy", Destroy)?;
        let count = export!(lib, c"ADL2_Adapter_NumberOfAdapters_Get", Read<i32>)?;
        let info = export!(lib, c"ADL2_Adapter_AdapterInfo_Get", AdapterInfo)?;
        let pm_log = export!(lib, c"ADL2_New_QueryPMLogData_Get", PmLog)?;
        let mut context = null_mut();
        // SAFETY: The static callback meets ADL's signature, and the writable
        // context pointer is owned by the resulting object.
        if unsafe { create(allocate, 0, &mut context) } != 0 || context.is_null() {
            return None;
        }
        let mut api = Self {
            _library: lib,
            context,
            destroy,
            pm_log,
            devices: Vec::new(),
        };
        let n = read(context, Some(count)).filter(|n| (1..=512).contains(n))?;
        let mut entries: Vec<AdlInfo> = (0..n)
            .map(|_| AdlInfo {
                size: size_of::<AdlInfo>() as i32,
                // SAFETY: The remaining fields are integer arrays or integers.
                ..unsafe { std::mem::zeroed() }
            })
            .collect();
        let bytes = size_of_val(entries.as_slice()) as i32;
        // SAFETY: ADL receives the allocated array and its exact byte count.
        if unsafe { info(context, entries.as_mut_ptr(), bytes) } != 0 {
            return None;
        }
        for entry in entries
            .iter()
            .filter(|e| e.present != 0 && e.exists != 0 && e.index >= 0)
        {
            let pci = Pci {
                bus: entry.bus as u32,
                device: entry.device as u32,
                function: entry.function as u32,
            };
            api.devices.push((pci, entry.index));
        }
        Some(api)
    }

    fn sample(&self, pci: Pci, gpu: &mut GpuAdapter) {
        let Some(&(_, id)) = self.devices.iter().find(|(address, _)| *address == pci) else {
            return;
        };
        let mut log = AdlLog {
            size: size_of::<AdlLog>() as i32,
            sensors: [[0; 2]; 256],
        };
        // SAFETY: id was enumerated in this live context. log is a correctly
        // sized ADLPMLogDataOutput structure with caller-owned storage.
        if unsafe { (self.pm_log)(self.context, id, &mut log) } == 0 {
            log.apply(gpu);
        }
    }
}

impl AdlLog {
    fn apply(&self, gpu: &mut GpuAdapter) {
        let sensor = |id: usize| {
            let [supported, value] = self.sensors[id];
            (supported != 0 && value >= 0).then_some(value as u32)
        };
        // adl_defines.h ADL_PMLOG_BOARD_POWER and ADL_PMLOG_ASIC_POWER.
        for (id, source) in [(73, "AMD ADL board"), (23, "AMD ADL ASIC")] {
            if let Some(watts) = sensor(id).filter(|w| (1..10_000).contains(w)) {
                gpu.power_w = Some(watts as f32);
                gpu.power_source = Some(source);
                break;
            }
        }
        gpu.clock_mhz = sensor(1).filter(|mhz| (1..=20_000).contains(mhz));
        gpu.temp_c = sensor(8)
            .filter(|t| (1..=150).contains(t))
            .map(|t| t as f32);
        gpu.fan_pct = sensor(15).filter(|&speed| speed <= 100);
        if gpu.usage_pct.is_none() {
            gpu.usage_pct = sensor(19)
                .filter(|&usage| usage <= 100)
                .map(|usage| usage as f32);
        }
    }
}

impl Drop for Adl {
    fn drop(&mut self) {
        // SAFETY: Release the live ADL context while the DLL is still loaded.
        unsafe { (self.destroy)(self.context) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adl_prefers_board_power_and_keeps_wddm_engine_utilization() {
        let mut log = AdlLog {
            size: size_of::<AdlLog>() as i32,
            sensors: [[0; 2]; 256],
        };
        let mut gpu = GpuAdapter {
            usage_pct: Some(22.2),
            ..Default::default()
        };
        log.sensors[23] = [1, 28];
        log.sensors[73] = [0, 548];
        log.sensors[19] = [1, 75];
        log.apply(&mut gpu);
        assert_eq!(gpu.usage_pct, Some(22.2));
        assert_eq!(gpu.power_w, Some(28.0));
        assert_eq!(gpu.power_source, Some("AMD ADL ASIC"));
        log.sensors[73] = [1, 34];
        log.apply(&mut gpu);
        assert_eq!(gpu.power_w, Some(34.0));
        assert_eq!(gpu.power_source, Some("AMD ADL board"));
    }
}

use super::GpuAdapter;
use std::rc::Rc;
use windows::Win32::Graphics::Dxgi::{
    DXGI_ADAPTER_FLAG_REMOTE, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
};
use windows_sys::{Wdk::Graphics::Direct3D::*, Win32::Foundation::LUID};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Pci {
    pub bus: u32,
    pub device: u32,
    pub function: u32,
}

pub(super) struct Device {
    pub info: GpuAdapter,
    pub pci: Option<Pci>,
    /// No segment or hybrid flags to classify this adapter. A dedicated
    /// framebuffer verified through NVML can still identify an NVIDIA board.
    pub unclassified: bool,
    kernel: Option<Rc<Adapter>>,
}

// d3dkmthk.h, D3DKMT_ADAPTERTYPE.
const HYBRID_DISCRETE: u32 = 1 << 4;
const HYBRID_INTEGRATED: u32 = 1 << 5;
const INDIRECT_DISPLAY: u32 = 1 << 6;

fn discrete(memory: Option<&D3DKMT_SEGMENTGROUPSIZEINFO>, flags: u32) -> Option<bool> {
    // A UMA GPU can reserve e.g. 2 GiB "dedicated" firmware memory. Even
    // then, it uses only the local segment group. Do not infer from size.
    match memory {
        Some(m) if m.NonLocalMemory > 0 => Some(true),
        Some(m) if m.LocalMemory > 0 => Some(false),
        _ if flags & HYBRID_INTEGRATED != 0 => Some(false),
        _ if flags & HYBRID_DISCRETE != 0 => Some(true),
        _ => None,
    }
}

pub(super) fn enumerate(factory: &IDXGIFactory1) -> Vec<Device> {
    let mut devices = Vec::new();
    for index in 0.. {
        // SAFETY: The factory owns a stable view of adapters until hotplug.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        // SAFETY: The adapter reference is live throughout this iteration.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 | DXGI_ADAPTER_FLAG_REMOTE.0) as u32 != 0 {
            continue;
        }
        let luid = LUID {
            HighPart: desc.AdapterLuid.HighPart,
            LowPart: desc.AdapterLuid.LowPart,
        };
        let kernel = Adapter::open(luid).map(Rc::new);
        let flags = kernel.as_ref().map_or(0, |k| k.flags());
        if flags & INDIRECT_DISPLAY != 0 {
            // Some virtual monitor drivers duplicate the primary GPU's name,
            // capacity and sensors despite not exposing any render engines.
            continue;
        }
        let name = String::from_utf16_lossy(&desc.Description)
            .trim_end_matches('\0')
            .trim()
            .to_owned();
        let count = kernel.as_ref().map_or(1, |k| k.physical_count());
        for physical_index in 0..count {
            let memory = kernel.as_ref().and_then(|k| k.memory(physical_index));
            let dedicated = discrete(memory.as_ref(), flags);
            let info = GpuAdapter {
                name: name.clone(),
                luid: ((luid.HighPart as u64) << 32) | u64::from(luid.LowPart),
                physical_index,
                vendor_id: desc.VendorId,
                dedicated: dedicated.unwrap_or(false),
                vram_total: memory
                    .map(|m| m.LegacyInfo.DedicatedVideoMemorySize)
                    .filter(|bytes| *bytes > 0)
                    .unwrap_or(desc.DedicatedVideoMemory as u64),
                shared_total: memory
                    .map(|m| m.LegacyInfo.SharedSystemMemorySize)
                    .filter(|bytes| *bytes > 0)
                    .unwrap_or(desc.SharedSystemMemory as u64),
                ..Default::default()
            };
            // AdapterAddress belongs to the first physical member of a link.
            // Never duplicate its readings on other members.
            let pci = kernel
                .as_ref()
                .filter(|_| physical_index == 0)
                .and_then(|k| k.pci());
            devices.push(Device {
                info,
                pci,
                unclassified: dedicated.is_none(),
                kernel: kernel.clone(),
            });
        }
    }
    devices
}

impl Device {
    pub(super) fn read_sensors(&self, gpu: &mut GpuAdapter) {
        let Some(k) = &self.kernel else { return };
        if gpu.temp_c.is_none() {
            let mut perf = D3DKMT_ADAPTER_PERFDATA {
                PhysicalAdapterIndex: gpu.physical_index,
                ..Default::default()
            };
            // SAFETY: KMTQAITYPE_ADAPTERPERFDATA writes D3DKMT_ADAPTER_PERFDATA.
            if unsafe { k.query(KMTQAITYPE_ADAPTERPERFDATA, &mut perf) }
                && (1..=1500).contains(&perf.Temperature)
            {
                gpu.temp_c = Some(perf.Temperature as f32 / 10.0);
            }
            // perf.Power is tenths of a *percentage*, never watts.
        }
        if gpu.clock_mhz.is_none() {
            let mut node = D3DKMT_NODE_PERFDATA {
                PhysicalAdapterIndex: gpu.physical_index,
                ..Default::default()
            };
            // SAFETY: KMTQAITYPE_NODEPERFDATA writes D3DKMT_NODE_PERFDATA.
            if unsafe { k.query(KMTQAITYPE_NODEPERFDATA, &mut node) }
                && (1_000_000..=20_000_000_000).contains(&node.Frequency)
            {
                gpu.clock_mhz = Some((node.Frequency / 1_000_000) as u32);
            }
        }
    }
}

struct Adapter(u32);

impl Adapter {
    fn open(luid: LUID) -> Option<Self> {
        let mut data = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: luid,
            hAdapter: 0,
        };
        // SAFETY: A DXGI-provided LUID and writable output handle.
        if unsafe { D3DKMTOpenAdapterFromLuid(&mut data) } < 0 {
            return None;
        }
        Some(Self(data.hAdapter))
    }

    fn flags(&self) -> u32 {
        let mut kind = D3DKMT_ADAPTERTYPE::default();
        // SAFETY: The requested type writes a union whose value is a u32.
        if unsafe { self.query(KMTQAITYPE_ADAPTERTYPE, &mut kind) } {
            unsafe { kind.Anonymous.Value }
        } else {
            0
        }
    }

    fn physical_count(&self) -> u32 {
        let mut count = D3DKMT_PHYSICAL_ADAPTER_COUNT::default();
        // SAFETY: Matching KMT query and data structure.
        if unsafe { self.query(KMTQAITYPE_PHYSICALADAPTERCOUNT, &mut count) } {
            count.Count.clamp(1, 32)
        } else {
            1
        }
    }

    fn memory(&self, index: u32) -> Option<D3DKMT_SEGMENTGROUPSIZEINFO> {
        let mut sizes = D3DKMT_SEGMENTGROUPSIZEINFO {
            PhysicalAdapterIndex: index,
            ..Default::default()
        };
        // SAFETY: Matching KMT query and data structure.
        unsafe { self.query(KMTQAITYPE_GETSEGMENTGROUPSIZE, &mut sizes) }.then_some(sizes)
    }

    fn pci(&self) -> Option<Pci> {
        let mut address = D3DKMT_ADAPTERADDRESS::default();
        // SAFETY: Matching KMT query and data structure.
        if unsafe { self.query(KMTQAITYPE_ADAPTERADDRESS, &mut address) }
            && address.BusNumber <= 255
            && address.DeviceNumber <= 31
            && address.FunctionNumber <= 7
        {
            Some(Pci {
                bus: address.BusNumber,
                device: address.DeviceNumber,
                function: address.FunctionNumber,
            })
        } else {
            None
        }
    }

    /// Caller must pair the query type with its corresponding WDK POD layout.
    unsafe fn query<T>(&self, kind: KMTQUERYADAPTERINFOTYPE, data: &mut T) -> bool {
        let mut query = D3DKMT_QUERYADAPTERINFO {
            hAdapter: self.0,
            Type: kind,
            pPrivateDriverData: std::ptr::from_mut(data).cast(),
            PrivateDriverDataSize: size_of::<T>() as u32,
        };
        // SAFETY: The adapter is live, with a matching buffer per caller.
        unsafe { D3DKMTQueryAdapterInfo(&mut query) >= 0 }
    }
}

impl Drop for Adapter {
    fn drop(&mut self) {
        // SAFETY: Release the single handle obtained by Adapter::open.
        unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: self.0 }) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_hybrid_flag_when_segment_sizes_are_unavailable() {
        let mut memory = D3DKMT_SEGMENTGROUPSIZEINFO::default();
        assert_eq!(discrete(None, 0), None);
        assert_eq!(discrete(None, HYBRID_DISCRETE), Some(true));
        assert_eq!(discrete(None, HYBRID_INTEGRATED), Some(false));
        assert_eq!(discrete(Some(&memory), HYBRID_DISCRETE), Some(true));
        memory.LocalMemory = 4 << 30;
        assert_eq!(discrete(Some(&memory), 0), Some(false));
        memory.NonLocalMemory = 8 << 30;
        assert_eq!(discrete(Some(&memory), 0), Some(true));
    }
}

//! Metered power only. A package meter includes its cores, and an integrated
//! GPU can share that package. Never add all the rails or use EMI's "_Total".
//!
//! https://learn.microsoft.com/windows-hardware/drivers/powermeter/energy-meter-interface
//! https://learn.microsoft.com/windows-hardware/drivers/powermeter/rail_naming

use super::pdh::{Counter, Query};
use windows_sys::Win32::System::Power::{
    CallNtPowerInformation, SYSTEM_BATTERY_STATE, SystemBatteryState,
};

mod hwinfo;

#[derive(Clone, Debug, Default)]
pub struct PowerSample {
    pub cpu_watts: Option<f32>,
    /// Only an actual system meter or a discharging battery can populate this.
    pub total_watts: Option<f32>,
    pub cpu_temp_c: Option<f32>,
    pub cpu_source: Option<&'static str>,
    pub total_source: Option<&'static str>,
    pub temp_source: Option<&'static str>,
    /// Physical core names from the meter, independent of logical CPU numbers.
    pub core_watts: Vec<(String, f32)>,
    pub hwinfo_connected: bool,
    pub(crate) hwinfo_gpus: Vec<hwinfo::Gpu>,
}

impl PowerSample {
    /// (watts, °C) for a uniquely matching HWiNFO adapter. Use only to fill
    /// missing readings on a uniquely named DXGI adapter. For an APU the GPU
    /// watts may duplicate package power, so only use watts on discrete GPUs.
    pub fn gpu_fallback(&self, adapter_name: &str) -> Option<(Option<f32>, Option<f32>)> {
        let mut matches = self
            .hwinfo_gpus
            .iter()
            .filter(|gpu| gpu.model.eq_ignore_ascii_case(adapter_name.trim()));
        let gpu = matches.next()?;
        (matches.next().is_none() && (gpu.watts.is_some() || gpu.temp_c.is_some()))
            .then_some((gpu.watts, gpu.temp_c))
    }
}

pub struct PowerSampler {
    meters: Option<Meters>,
}

impl PowerSampler {
    pub fn new() -> Self {
        Self {
            meters: Meters::new(),
        }
    }

    pub fn sample(&mut self) -> PowerSample {
        let mut sample = PowerSample::default();
        if let Some(meters) = self.meters.as_mut() {
            meters.read(&mut sample);
        }
        if let Some(extra) = hwinfo::read() {
            sample.hwinfo_connected = true;
            sample.hwinfo_gpus = extra.gpus;
            if sample.cpu_watts.is_none()
                && let Some(watts) = extra.cpu_watts
            {
                sample.cpu_watts = Some(watts);
                sample.cpu_source = Some("HWiNFO package");
            }
            if sample.total_watts.is_none()
                && let Some((watts, source)) = extra.total
            {
                sample.total_watts = Some(watts);
                sample.total_source = Some(source);
            }
            if let Some(temp) = extra.cpu_temp_c {
                sample.cpu_temp_c = Some(temp);
                sample.temp_source = Some("HWiNFO CPU");
            }
        }
        if sample.total_watts.is_none()
            && let Some(watts) = battery_watts()
        {
            sample.total_watts = Some(watts);
            sample.total_source = Some("Battery discharge");
        }
        sample
    }
}

struct Meters {
    query: Query,
    energy: Option<Counter>,
    power: Option<(Query, Counter)>,
    thermal: Option<Counter>,
}

impl Meters {
    fn new() -> Option<Self> {
        let mut query = Query::new()?;
        let energy = query.add(r"\Energy Meter(*)\Power");
        let thermal = query.add(r"\Thermal Zone Information(*)\High Precision Temperature");
        // Power is an average over the interval between two collections.
        query.collect();
        Some(Self {
            query,
            energy,
            power: Self::platform_meter(),
            thermal,
        })
    }

    fn platform_meter() -> Option<(Query, Counter)> {
        // "Power Meter" and "Energy Meter" share a costly provider on
        // Windows. Avoid polling it twice on PCs without an ACPI meter.
        let mut query = Query::new()?;
        let counter = query.add(r"\Power Meter(*)\Power")?;
        // Some counters only format successfully after a second collection.
        for _ in 0..2 {
            let mut found = false;
            query.collect();
            query.read(counter, |name, _| {
                found |= system_rail(&name.to_ascii_lowercase())
            });
            if found {
                return Some((query, counter));
            }
        }
        None
    }

    fn read(&mut self, sample: &mut PowerSample) {
        let ok = self.query.collect();
        if ok && let Some(counter) = self.energy {
            let mut rails = Rails::default();
            self.query.read(counter, |name, mw| rails.add(name, mw));
            rails.apply(sample);
        }
        if let Some((query, counter)) = &mut self.power
            && query.collect()
        {
            query.read(*counter, |name, mw| {
                // ACPI Power Meter can describe a subcomponent. Accept a
                // clearly identified system meter, never sum arbitrary devices.
                if system_rail(&name.to_ascii_lowercase())
                    && let Some(watts) = watts(mw)
                {
                    sample.total_watts = Some(watts);
                    sample.total_source = Some("Windows Power Meter");
                }
            });
        }
        if ok && let Some(counter) = self.thermal {
            self.query.read(counter, |name, kelvin_tenths| {
                // Generic TZ00 / THRM zones often measure motherboard or skin.
                let name = name.rsplit(['.', '\\']).next().unwrap_or_default();
                if matches!(
                    name.to_ascii_lowercase().as_str(),
                    "cpu" | "cpu0" | "cpuz" | "tzcp"
                ) {
                    let temp = (kelvin_tenths / 10.0 - 273.15) as f32;
                    if plausible_temp(temp) {
                        sample.cpu_temp_c = Some(temp);
                        sample.temp_source = Some("ACPI CPU zone");
                    }
                }
            });
        }
    }
}

fn plausible_temp(celsius: f32) -> bool {
    (-40.0..=150.0).contains(&celsius)
}

// Windows Performance Counter definitions specify milliwatts for both
// "Energy Meter\Power" and "Power Meter\Power". Ignore missing/invalid devices.
fn watts(mw: f64) -> Option<f32> {
    (mw.is_finite() && mw > 0.0 && mw < 100_000_000.0).then_some((mw / 1000.0) as f32)
}

fn system_rail(name: &str) -> bool {
    matches!(
        name,
        "system"
            | "system power"
            | "system_power"
            | "total system power"
            | "psys"
            | "rapl_psys"
            | "rapl_package0_psys"
            | "platform"
            | "platform power"
    )
}

/// RAPL devices can expose package, core and other overlapping meters.
/// ARM and other platforms may use the Windows EMI CPU/CPU_* rail convention.
#[derive(Default)]
struct Rails {
    package: f32,
    cpu: Option<f32>,
    cpu_parts: f32,
    system: Option<f32>,
    cores: Vec<(u32, u32, f32)>,
}

impl Rails {
    fn add(&mut self, name: &str, mw: f64) {
        let name = name.to_ascii_lowercase();
        if let Some((socket, rail)) = name
            .strip_prefix("rapl_package")
            .and_then(|s| s.split_once('_'))
            && let Ok(socket) = socket.parse::<u32>()
        {
            if rail == "pkg" {
                self.package += watts(mw).unwrap_or_default();
            } else if let Some(core) = rail
                .strip_prefix("core")
                .and_then(|s| s.strip_suffix("_core"))
                && let Ok(core) = core.parse::<u32>()
                && (0.0..10_000_000.0).contains(&mw)
            {
                self.cores.push((socket, core, (mw / 1000.0) as f32));
            }
        }
        if let Some(w) = watts(mw) {
            if name == "cpu" {
                self.cpu = Some(w);
            } else if name.starts_with("cpu_") {
                self.cpu_parts += w;
            } else if system_rail(&name) {
                self.system = Some(w);
            }
        }
    }

    fn apply(mut self, sample: &mut PowerSample) {
        if self.package > 0.0 {
            sample.cpu_watts = Some(self.package);
            sample.cpu_source = Some("Windows RAPL package");
        } else if let Some(w) = self
            .cpu
            .or((self.cpu_parts > 0.0).then_some(self.cpu_parts))
        {
            sample.cpu_watts = Some(w);
            sample.cpu_source = Some("Windows CPU rails");
        }
        if let Some(w) = self.system {
            sample.total_watts = Some(w);
            sample.total_source = Some("Windows system rail");
        }
        self.cores
            .sort_unstable_by_key(|&(socket, core, _)| (socket, core));
        let show_socket = self.cores.last().is_some_and(|&(socket, _, _)| socket != 0);
        sample.core_watts = self
            .cores
            .into_iter()
            .map(|(socket, core, w)| {
                let label = if show_socket {
                    format!("P{socket} Core {core}")
                } else {
                    format!("Core {core}")
                };
                (label, w)
            })
            .collect();
    }
}

fn battery_watts() -> Option<f32> {
    let mut state = SYSTEM_BATTERY_STATE::default();
    // SAFETY: SystemBatteryState takes no input. Output is a fully sized,
    // writable SYSTEM_BATTERY_STATE and the API does not retain the pointer.
    let status = unsafe {
        CallNtPowerInformation(
            SystemBatteryState,
            std::ptr::null(),
            0,
            (&raw mut state).cast(),
            size_of::<SYSTEM_BATTERY_STATE>() as u32,
        )
    };
    if status != 0 {
        return None;
    }
    discharge_watts(&state)
}

fn discharge_watts(state: &SYSTEM_BATTERY_STATE) -> Option<f32> {
    // Rate is an unsigned field containing a signed LONG. AC or hybrid
    // operation may charge and discharge simultaneously, so skip both.
    if state.BatteryPresent && !state.AcOnLine && !state.Charging && state.Discharging {
        let rate = state.Rate as i32;
        if rate < -1 && rate != i32::MIN {
            return watts(-f64::from(rate));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(rails: &[(&str, f64)]) -> PowerSample {
        let mut result = PowerSample::default();
        let mut meters = Rails::default();
        for &(name, value) in rails {
            meters.add(name, value);
        }
        meters.apply(&mut result);
        result
    }

    #[test]
    fn overlapping_counters_are_not_summed() {
        let sample = read(&[
            ("_Total", 999_000.0),
            ("RAPL_Package0_Core11_CORE", 2500.0),
            ("RAPL_Package0_Core2_CORE", 3000.0),
            ("RAPL_Package0_PKG", 68_000.0),
            ("RAPL_Package0_DRAM", 10_000.0),
            ("RAPL_Package0_PP0", 8000.0),
            ("CPU", 65_000.0),
            ("CPU_big", 10_000.0),
        ]);
        assert_eq!(sample.cpu_watts, Some(68.0));
        assert_eq!(sample.total_watts, None);
        assert_eq!(
            sample.core_watts,
            [("Core 2".into(), 3.0), ("Core 11".into(), 2.5)]
        );
    }

    #[test]
    fn cpu_package_power_is_distinct_from_platform_power() {
        let sample = read(&[
            ("RAPL_Package1_PKG", 100_500.0),
            ("RAPL_Package0_PKG", 50_000.0),
            ("RAPL_Package1_Core0_CORE", 0.0),
            ("RAPL_Package0_Core0_CORE", 2345.0),
            ("RAPL_Package0_PSYS", 274_500.0),
        ]);
        assert_eq!(sample.cpu_watts, Some(150.5));
        assert_eq!(sample.total_watts, Some(274.5));
        assert_eq!(sample.core_watts[0].0, "P0 Core 0");
        assert_eq!(sample.core_watts[1], ("P1 Core 0".into(), 0.0));
    }

    #[test]
    fn emi_preserves_whole_rail_precedence_and_unknowns() {
        let parts = [("cpu_big", 2000.0), ("CPU_little", 500.0)];
        assert_eq!(read(&parts).cpu_watts, Some(2.5));
        assert_eq!(
            read(&[parts[0], ("CPU", 3025.0), parts[1]]).cpu_watts,
            Some(3.025)
        );
        let bad = read(&[
            ("RAPL_Package0_PKG", f64::NAN),
            ("CPU", -5.0),
            ("PSYS", 0.0),
        ]);
        assert_eq!(bad.cpu_watts, None);
        assert_eq!(bad.total_watts, None);
    }

    #[test]
    fn counts_signed_discharge_only() {
        let mut state = SYSTEM_BATTERY_STATE {
            BatteryPresent: true,
            Discharging: true,
            Rate: (-20_500_i32) as u32,
            ..Default::default()
        };
        assert_eq!(discharge_watts(&state), Some(20.5));
        state.AcOnLine = true;
        assert_eq!(discharge_watts(&state), None);
        state.AcOnLine = false;
        for rate in [0, u32::MAX, i32::MIN as u32, 8000] {
            state.Rate = rate;
            assert_eq!(discharge_watts(&state), None);
        }
    }
}

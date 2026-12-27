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
pub(super) mod wmi;

/// Shared memory is optional. A running Sensors window alone does not
/// guarantee that a reader can open the mapping or that it is current.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Sharing {
    #[default]
    Missing,
    Running,
    Denied,
    Waiting,
    Connected,
}

impl Sharing {
    pub fn label(self) -> &'static str {
        match self {
            Self::Missing => "No shared data",
            Self::Running => "Running · no feed",
            Self::Denied => "Access denied",
            Self::Waiting => "Waiting for data",
            Self::Connected => "Connected",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Missing | Self::Running => {
                "Right-click the HWiNFO tray icon → Settings → Shared Memory Support."
            }
            Self::Denied => {
                "Windows blocked the sensor feed. Check that both apps use the same permissions."
            }
            Self::Waiting => {
                "Waiting for fresh readings. Check that HWiNFO Sensors is open and updating."
            }
            Self::Connected => {
                "Reading live sensors. Press 1 for CPU temperature or 4 for power sources."
            }
        }
    }
}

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
    pub sharing: Sharing,
    pub(crate) hwinfo_gpus: Vec<hwinfo::Gpu>,
}

impl PowerSample {
    pub(super) fn merge_wmi(&mut self, extra: wmi::Readings) {
        // Prefer a package or die sensor over a firmware thermal zone.
        // The HWiNFO reader already picked one package sensor per socket.
        if (self.cpu_temp_c.is_none() || self.temp_source == Some("ACPI CPU zone"))
            && let Some((temp, source)) = extra.cpu_temp_c
        {
            self.cpu_temp_c = Some(temp);
            self.temp_source = Some(source);
        }
        if self.cpu_watts.is_none()
            && let Some((watts, source)) = extra.cpu_watts
        {
            self.cpu_watts = Some(watts);
            self.cpu_source = Some(source);
        }
        if self.total_watts.is_none()
            && let Some((watts, source)) = extra.total_watts
        {
            self.total_watts = Some(watts);
            self.total_source = Some(source);
        }
    }

    fn merge_hwinfo(&mut self, extra: hwinfo::Readings) {
        self.sharing = Sharing::Connected;
        self.hwinfo_gpus = extra.gpus;
        if self.cpu_watts.is_none()
            && let Some(watts) = extra.cpu_watts
        {
            self.cpu_watts = Some(watts);
            self.cpu_source = Some("HWiNFO package");
        }
        // A whole-PSU meter is more specific than a platform rail. An
        // aggregate of DC output rails is used only without a direct meter.
        if (self.total_watts.is_none() || extra.direct_psu)
            && let Some((watts, source)) = extra.total
        {
            self.total_watts = Some(watts);
            self.total_source = Some(source);
        }
        if let Some(temp) = extra.cpu_temp_c {
            self.cpu_temp_c = Some(temp);
            self.temp_source = extra.temp_source;
        }
    }

    /// Only fill missing readings on a uniquely named DXGI adapter. For an
    /// APU the GPU watts may duplicate package power.
    pub(super) fn gpu_fallback(&self, adapter_name: &str) -> Option<&hwinfo::Gpu> {
        let mut matches = self
            .hwinfo_gpus
            .iter()
            .filter(|gpu| gpu.model.eq_ignore_ascii_case(adapter_name.trim()));
        let gpu = matches.next()?;
        (matches.next().is_none() && (gpu.power.is_some() || gpu.temp_c.is_some())).then_some(gpu)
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
        match hwinfo::read() {
            Ok(extra) => sample.merge_hwinfo(extra),
            Err(state) => sample.sharing = state,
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
    thermal_kelvin: Option<Counter>,
}

impl Meters {
    fn new() -> Option<Self> {
        let mut query = Query::new()?;
        let energy = query.add(r"\Energy Meter(*)\Power");
        let thermal = query.add(r"\Thermal Zone Information(*)\High Precision Temperature");
        let thermal_kelvin = query.add(r"\Thermal Zone Information(*)\Temperature");
        // Power is an average over the interval between two collections.
        query.collect();
        Some(Self {
            query,
            energy,
            power: Self::platform_meter(),
            thermal,
            thermal_kelvin,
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
        // Perflib reports tenths of kelvin for High Precision Temperature,
        // whole kelvin for Temperature. Only use the latter as a fallback.
        for (counter, divisor) in [(self.thermal, 10.), (self.thermal_kelvin, 1.)] {
            if !ok || sample.cpu_temp_c.is_some() {
                break;
            }
            let Some(counter) = counter else { continue };
            self.query.read(counter, |name, raw| {
                if let Some(temp) = cpu_zone(name, raw / divisor) {
                    sample.cpu_temp_c = Some(sample.cpu_temp_c.map_or(temp, |prev| prev.max(temp)));
                    sample.temp_source = Some("ACPI CPU zone");
                }
            });
        }
    }
}

fn cpu_zone(name: &str, kelvin: f64) -> Option<f32> {
    // Never infer die temperature from an unnamed, motherboard or SoC zone.
    // Explicit CPU zones remain labelled as zones, below package sensors.
    let zone = name.rsplit(['.', '\\']).next()?.trim().to_ascii_lowercase();
    let named = matches!(zone.as_str(), "cpu" | "cpu_" | "cpuz" | "tzcp")
        || matches!(zone.as_bytes(), [b'c', b'p', b'u', b'0'..=b'9']);
    let celsius = (kelvin - 273.15) as f32;
    (named && plausible_temp(celsius)).then_some(celsius)
}

fn plausible_temp(celsius: f32) -> bool {
    // Consumer firmware often uses zero to indicate an absent sensor.
    celsius > 0.0 && celsius <= 150.0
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

    #[test]
    fn package_and_psu_fallbacks_leave_native_power_and_direct_die_values_intact() {
        let mut data = PowerSample {
            cpu_temp_c: Some(51.),
            temp_source: Some("ACPI CPU zone"),
            cpu_watts: Some(71.),
            cpu_source: Some("Windows RAPL package"),
            ..Default::default()
        };
        let extra = wmi::Readings {
            cpu_temp_c: Some((65., "LHM CPU Tdie")),
            cpu_watts: Some((74., "LHM CPU package")),
            total_watts: Some((145., "LHM PSU output")),
        };
        data.merge_wmi(extra);
        assert_eq!(data.cpu_temp_c, Some(65.));
        assert_eq!(data.temp_source, Some("LHM CPU Tdie"));
        assert_eq!(data.cpu_watts, Some(71.));
        assert_eq!(data.cpu_source, Some("Windows RAPL package"));
        assert_eq!(data.total_watts, Some(145.));
        assert_eq!(data.total_source, Some("LHM PSU output"));
        data.merge_hwinfo(hwinfo::Readings {
            temp_source: Some("HWiNFO Tctl/Tdie"),
            cpu_temp_c: Some(63.),
            total: Some((162., "HWiNFO PSU input")),
            direct_psu: true,
            ..Default::default()
        });
        data.merge_wmi(extra);
        assert_eq!(data.cpu_temp_c, Some(63.));
        assert_eq!(data.temp_source, Some("HWiNFO Tctl/Tdie"));
        assert_eq!(data.total_watts, Some(162.));
        assert_eq!(data.total_source, Some("HWiNFO PSU input"));
    }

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
    fn cpu_thermal_zones_are_named_and_in_kelvin() {
        for label in [r"\_TZ.CPU0", r"\_SB.PCI0.CPU1", "cpuz", "TZCP", "CPU_"] {
            assert_eq!(cpu_zone(label, 333.15), Some(60.));
        }
        for label in [
            "TZ00",
            "THRM",
            "SoC",
            "PCH",
            "CPU VRM",
            "CPUS",
            r"\CPU0.TZ01",
            "_Total",
        ] {
            assert_eq!(cpu_zone(label, 333.15), None);
        }
        for invalid in [0., 60., 3300., f64::INFINITY, f64::NAN] {
            assert_eq!(cpu_zone("CPU", invalid), None);
        }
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

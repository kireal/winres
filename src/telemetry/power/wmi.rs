//! Optional, local Sensor instances published by already running copies of
//! LibreHardwareMonitor / OpenHardwareMonitor. Use on a dedicated probe thread:
//! connecting a namespace can take longer than a monitor tick.
use std::time::{Duration, Instant};
use windows::{
    Win32::System::{
        Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoSetProxyBlanket, CoUninitialize, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
        },
        Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
        Variant::{VARIANT, VT_BSTR, VT_R4, VT_R8},
        Wmi::{
            IWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_CONNECT_USE_MAX_WAIT,
            WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_S_FALSE, WBEM_S_NO_ERROR,
            WbemLocator,
        },
    },
    core::{BSTR, PCWSTR, w},
};

#[cfg(test)]
mod tests;

const ACTIVE: Duration = Duration::from_secs(2);
const DISCOVERY: Duration = Duration::from_secs(30);
type Reading = Option<(f32, &'static str)>;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Readings {
    pub cpu_temp_c: Reading,
    pub cpu_watts: Reading,
    /// Total DC output of a single supported PSU, never wall input.
    pub total_watts: Reading,
}

#[derive(Clone, Copy, PartialEq)]
enum Provider {
    Libre,
    Open,
}

pub(crate) struct Sampler {
    libre: Feed,
    open: Feed,
    // Drop all WMI proxies before uninitializing this thread's COM apartment.
    apartment: Option<Apartment>,
}

struct Apartment(std::marker::PhantomData<std::rc::Rc<()>>);

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: The guard is thread-bound, created on both S_OK and S_FALSE.
        unsafe { CoUninitialize() };
    }
}

impl Sampler {
    pub fn new() -> Self {
        // SAFETY: null reserved argument. No process-wide COM security changes.
        let apartment = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .is_ok()
            .then(|| Apartment(std::marker::PhantomData));
        Self {
            libre: Feed::default(),
            open: Feed::default(),
            apartment,
        }
    }

    pub fn sample(&mut self) -> Readings {
        if self.apartment.is_none() {
            return Readings::default();
        }
        let libre = self.libre.read(Provider::Libre);
        if libre.cpu_temp_c.is_some() && libre.cpu_watts.is_some() {
            return libre;
        }
        let open = self.open.read(Provider::Open);
        Readings {
            cpu_temp_c: libre.cpu_temp_c.or(open.cpu_temp_c),
            cpu_watts: libre.cpu_watts.or(open.cpu_watts),
            total_watts: libre.total_watts,
        }
    }
}

#[derive(Default)]
struct Feed {
    service: Option<IWbemServices>,
    next: Option<Instant>,
    latest: Readings,
}

impl Feed {
    fn read(&mut self, provider: Provider) -> Readings {
        let now = Instant::now();
        if self.next.is_none_or(|t| now >= t) {
            if self.service.is_none() {
                self.service = connect(provider);
            }
            let rows = self.service.as_ref().and_then(query);
            let value = rows.as_deref().map(|rows| select(provider, rows));
            self.update(now, value);
        }
        self.latest
    }

    fn update(&mut self, now: Instant, value: Option<Readings>) {
        // Never extend the life of the previous sample on failure or shutdown.
        let retry = value.is_none() && self.latest != Readings::default();
        self.latest = value.unwrap_or_default();
        let idle = self.latest == Readings::default();
        if idle {
            self.service = None;
        }
        // Retry a formerly active publisher once before returning to the
        // slower discovery schedule. An empty result is a clean disconnect.
        self.next = Some(now + if idle && !retry { DISCOVERY } else { ACTIVE });
    }
}

fn connect(provider: Provider) -> Option<IWbemServices> {
    let namespace = BSTR::from(match provider {
        Provider::Libre => r"ROOT\LibreHardwareMonitor",
        Provider::Open => r"ROOT\OpenHardwareMonitor",
    });
    let empty = BSTR::default();
    // SAFETY: COM was initialized by this probe thread. Use fixed local
    // namespaces, the current identity and only per-proxy impersonation.
    unsafe {
        let locator: IWbemLocator =
            CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
        let service = locator
            .ConnectServer(
                &namespace,
                &empty,
                &empty,
                &empty,
                WBEM_FLAG_CONNECT_USE_MAX_WAIT.0,
                &empty,
                None,
            )
            .ok()?;
        CoSetProxyBlanket(
            &service,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
        .ok()?;
        Some(service)
    }
}

struct Sensor {
    parent: String,
    kind: String,
    name: String,
    value: f32,
}

fn query(service: &IWbemServices) -> Option<Vec<Sensor>> {
    let wql = BSTR::from(
        "SELECT Parent, SensorType, Name, Value FROM Sensor \
        WHERE SensorType = 'Temperature' OR SensorType = 'Power'",
    );
    let deadline = Instant::now() + Duration::from_millis(120);
    // SAFETY: Fixed read-only WQL. The local COM proxy stays on its owner thread.
    let cursor = unsafe {
        service.ExecQuery(
            &BSTR::from("WQL"),
            &wql,
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )
    }
    .ok()?;
    let mut sensors = Vec::new();
    // Cap both work and blocking. A partial query cannot establish uniqueness.
    for _ in 0..64 {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        let mut batch = [const { None }; 16];
        let mut returned = 0;
        // SAFETY: Next derives the requested count from the writable slice.
        // The interface wrappers release every returned object on all paths.
        let status =
            unsafe { cursor.Next(remaining.as_millis() as i32, &mut batch, &mut returned) };
        if status.0 != WBEM_S_NO_ERROR.0 && status.0 != WBEM_S_FALSE.0 {
            return None;
        }
        for object in batch.get(..returned as usize)? {
            if let Some(sensor) = decode(object.as_ref()?) {
                sensors.push(sensor);
            }
        }
        // WBEM_S_FALSE can accompany a final, nonempty batch.
        if status.0 == WBEM_S_FALSE.0 {
            return Some(sensors);
        }
    }
    None
}

fn decode(object: &IWbemClassObject) -> Option<Sensor> {
    let get = |property: PCWSTR| {
        let mut v = VARIANT::default();
        // SAFETY: Callers use static, terminated property names. The owned
        // VARIANT holds the result and runs VariantClear when dropped.
        unsafe { object.Get(property, 0, &mut v, None, None) }.ok()?;
        Some(v)
    };
    let text = |property| {
        let v = get(property)?;
        if v.vt() != VT_BSTR {
            return None;
        }
        // SAFETY: The checked discriminant identifies an owned BSTR.
        let s = unsafe { &v.Anonymous.Anonymous.Anonymous.bstrVal };
        String::from_utf16(s).ok()
    };
    let v = get(w!("Value"))?;
    if !matches!(v.vt(), VT_R4 | VT_R8) {
        return None;
    }
    Some(Sensor {
        parent: text(w!("Parent"))?,
        kind: text(w!("SensorType"))?,
        name: text(w!("Name"))?,
        value: f64::try_from(&v).ok()? as f32,
    })
}

fn device(parent: &str) -> Option<&str> {
    let (model, index) = parent.rsplit_once('/')?;
    index.parse::<u32>().ok()?;
    Some(model)
}

/// Only accept actual package sensors from the CPU itself. A control-only
/// Tctl reading can include an offset. CCD, per-core, board and GPU sensors
/// cannot stand in for a die or package reading.
fn select(provider: Provider, sensors: &[Sensor]) -> Readings {
    let package = match provider {
        Provider::Libre => "LHM CPU package",
        Provider::Open => "OHM CPU package",
    };
    let mut out = Readings::default();
    let mut packages = 0;
    let mut supplies = 0;
    for s in sensors {
        let dev = device(&s.parent);
        let cpu = matches!(dev, Some("/intelcpu" | "/amdcpu"));
        if cpu && s.kind == "Temperature" && s.value > 0. && s.value <= 150. {
            let source = match (provider, dev, s.name.as_str()) {
                (_, _, "CPU Package") => package,
                (Provider::Libre, Some("/amdcpu"), "Core (Tdie)") => "LHM CPU Tdie",
                (Provider::Libre, Some("/amdcpu"), "Core (Tctl/Tdie)") => "LHM CPU Tctl/Tdie",
                _ => continue,
            };
            if out.cpu_temp_c.is_none_or(|(old, _)| old < s.value) {
                out.cpu_temp_c = Some((s.value, source));
            }
        }
        if s.kind != "Power" || !(s.value > 0. && s.value < 100_000.) {
            continue;
        }
        if cpu
            && (s.name == "CPU Package"
                || provider == Provider::Libre && dev == Some("/amdcpu") && s.name == "Package")
        {
            packages += 1;
            out.cpu_watts = Some((s.value, package));
        }
        // Corsair "Total watts" is the device's 0xEE output register.
        // LHM's distinct "Total Output" is calculated from individual rails.
        if provider == Provider::Libre
            && matches!(
                (dev, s.name.as_str()),
                (Some("/psu/corsair"), "Total watts") | (Some("/psu/msi"), "PSU Out")
            )
        {
            supplies += 1;
            out.total_watts = Some((s.value, "LHM PSU output"));
        }
    }
    if packages > 1 {
        out.cpu_watts = None;
    }
    if supplies > 1 {
        out.total_watts = None;
    }
    out
}

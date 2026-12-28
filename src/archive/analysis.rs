//! Read-only, on-demand analysis of complete UTC minutes from a single
//! archive snapshot. No sensor, process scan or persistent cache is needed.
use super::{MINUTE, location, store, utc};
use rusqlite::{Connection, Result as SqlResult};
use serde::Serialize;

mod apps;
mod usage;
pub(crate) use usage::fit_history;

pub const DEFAULT_NEED: [f64; 3] = [4., 8., 20.];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Profile {
    RustBuild,
    PythonHeavy,
    LocalLlm,
}

impl Profile {
    pub const ALL: [Self; 3] = [Self::RustBuild, Self::PythonHeavy, Self::LocalLlm];

    pub fn name(self) -> &'static str {
        match self {
            Self::RustBuild => "rust-build",
            Self::PythonHeavy => "python-heavy",
            Self::LocalLlm => "local-llm",
        }
    }

    /// Logical cores, available RAM in GiB and system-volume free space in GiB.
    pub fn need(self) -> [f64; 3] {
        match self {
            Self::RustBuild => DEFAULT_NEED,
            Self::PythonHeavy => [4., 16., 10.],
            Self::LocalLlm => [8., 32., 40.],
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub start_ms: i64,
    pub end_ms: i64,
    pub minutes: usize,
    pub step_minutes: usize,
    /// Logical cores, available RAM GiB and free system volume GiB.
    pub need: [f64; 3],
    pub hosts: Vec<Host>,
    pub swarm: Usage,
    pub apps: Vec<App>,
    pub events: Vec<Event>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Host {
    pub id: i64,
    pub name: String,
    pub platform: String,
    pub summary: Usage,
    /// Common bins start at Report::start_ms. Gaps have zero coverage.
    pub points: Vec<Usage>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Usage {
    /// Weighted by observed logical core time, including in Swarm totals.
    pub avg_cpu_pct: Option<f64>,
    pub peak_cpu_pct: Option<f64>,
    /// Per reporting machine, weighted by measured CPU time.
    pub avg_spare_cores: Option<f64>,
    pub min_available_ram_gib: Option<f64>,
    pub min_free_disk_gib: Option<f64>,
    /// Combined directions, per observed host-second.
    pub disk_bps: Option<f64>,
    pub network_bps: Option<f64>,
    /// Across hosts, the denominator is the interval times the number of
    /// machines with at least one observation in the selected window.
    pub coverage_pct: f64,
    pub cpu_coverage_pct: f64,
    pub ram_coverage_pct: f64,
    pub disk_coverage_pct: f64,
    pub space_coverage_pct: f64,
    pub network_coverage_pct: f64,
    pub observed_core_hours: f64,
    pub busy_core_hours: f64,
    pub spare_core_hours: f64,
    /// Fit is tested minute by minute, never against the coarser bin mean.
    pub fit_minutes: usize,
    // Presets share the same eligibility rule. Replay can switch profiles
    // without moving its cursor, reopening SQLite or changing the interval.
    #[serde(skip)]
    pub(crate) profile_fit: [usize; 3],
    pub eligible_minutes: usize,
    pub process_minutes: usize,
    /// Number of distinct minutes each Report::apps entry was retained.
    /// For the whole Swarm all minute counts represent host-minutes.
    pub app_minutes: Vec<usize>,
    /// Sampled CPU and memory stay local to a host. Never add host percentages.
    #[serde(skip)]
    pub(crate) app_samples: Vec<AppSamples>,
    /// Only populated per bin. Highest sampled CPU peak among saved names.
    pub leader: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct AppSamples {
    pub appearances: usize,
    pub sum_cpu_pct: f64,
    pub peak_memory_bytes: u64,
}

impl AppSamples {
    pub fn mean_cpu(&self) -> Option<f64> {
        if self.appearances == 0 {
            return None;
        }
        Some(self.sum_cpu_pct / self.appearances as f64)
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct App {
    pub name: String,
    pub appearances: usize,
    pub hosts: Vec<AppHost>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct AppHost {
    pub id: i64,
    pub appearances: usize,
    pub minutes: usize,
    pub mean_pct_when_seen: f64,
    pub peak_cpu_pct: f64,
    pub peak_memory_bytes: u64,
    pub memory_comparison: Option<MemoryComparison>,
}

/// Compare the average of distinct sampled minute peaks for a name on
/// one host. This cannot identify a particular PID or diagnose a leak.
#[derive(Clone, Debug, Serialize)]
pub struct MemoryComparison {
    pub first_minutes: usize,
    pub second_minutes: usize,
    pub first_mean_peak_bytes: u64,
    pub second_mean_peak_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    CpuJump,
    DiskPeak,
}

#[derive(Clone, Debug, Serialize)]
pub struct Event {
    pub host: i64,
    pub at_ms: i64,
    pub kind: Kind,
    /// Minute average host CPU % or disk read + write bytes per second.
    pub value: f64,
    pub baseline: Option<f64>,
    pub leaders: Vec<String>,
}

/// Capacity questions can skip ranking and scanning every sampled process.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    Load,
    WithApps,
}

pub const NO_HISTORY: &str =
    "No history saved yet. Choose Settings → History to start recording on this PC.";

/// Call on a worker thread. Drop all retained reports after clearing history.
pub fn read(
    minutes: usize,
    need: [f64; 3],
    detail: Detail,
    private: bool,
) -> Result<Report, &'static str> {
    let path = location().ok_or("WinRes history folder is unavailable.")?;
    if matches!(path.try_exists(), Ok(false)) {
        return Err(NO_HISTORY);
    }
    let db = store::reader(&path).map_err(|fault| match fault {
        store::Fault::Schema => "Unknown WinRes history format. Check the installed version.",
        _ => "Cannot read history. Check Settings → History and let WinRes record a minute.",
    })?;
    query(&db, utc(), minutes, need, None, detail, private)
        .map_err(|_| "Cannot read this interval. Try again.")
}

// Both tables are indexed by host and UTC bucket. The recorder may retain a
// baseline process observation even if the host has no elapsed measurements.
const HOSTS: &str = "
    SELECT id,name,platform FROM hosts h
    WHERE EXISTS (SELECT 1 FROM load l JOIN sessions s ON s.id=l.session
        WHERE l.host=h.id AND bucket_ms>=?1 AND bucket_ms<?2 AND NOT s.nested)
       OR EXISTS (SELECT 1 FROM processes p JOIN sessions s ON s.id=p.session
        WHERE p.host=h.id AND bucket_ms>=?1 AND bucket_ms<?2 AND NOT s.nested)
    ORDER BY id";

pub fn query(
    db: &Connection,
    now_ms: i64,
    minutes: usize,
    need: [f64; 3],
    host: Option<&str>,
    detail: Detail,
    private: bool,
) -> SqlResult<Report> {
    if now_ms < 0
        || !(1..=10_080).contains(&minutes)
        || need.iter().any(|n| !n.is_finite() || *n < 0.)
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let end_ms = now_ms.div_euclid(MINUTE) * MINUTE;
    let mut report = Report {
        start_ms: end_ms - minutes as i64 * MINUTE,
        end_ms,
        minutes,
        step_minutes: match minutes {
            1..=288 => 1,
            289..=1440 => 5,
            _ => 60,
        },
        need,
        ..Report::default()
    };
    let filter = host.map(str::to_lowercase);
    let mut hosts = db.prepare(HOSTS)?;
    let mut rows = hosts.query([report.start_ms, report.end_ms])?;
    let mut total = usage::Totals::default();
    while let Some(row) = rows.next()? {
        let id = row.get(0)?;
        let name: String = row.get(1)?;
        if let Some(f) = &filter
            && !super::matches_host(f, id, &name)
        {
            continue;
        }
        let mut h = Host {
            id,
            name,
            platform: row.get(2)?,
            ..Host::default()
        };
        usage::collect(db, &mut h, &mut report, &mut total)?;
        report.hosts.push(h);
    }
    if !report.hosts.is_empty() {
        report.swarm = total.usage(minutes * report.hosts.len());
        if detail == Detail::WithApps {
            apps::collect(db, &mut report)?;
        }
        if private {
            apps::mask(&mut report);
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests;

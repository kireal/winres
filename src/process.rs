pub(crate) mod activity;
pub(crate) mod tree;

use crate::telemetry::{
    Sample,
    gpu::{EngineId, EngineReadings},
};
use std::{cmp::Ordering, collections::HashMap};

#[derive(Eq, PartialEq, Debug, Clone, Copy, Hash)]
pub enum Column {
    Name,
    Pid,
    Cpu,
    Ram,
    Gpu,
    Vram,
    Power,
    CpuPower,
    GpuPower,
    Net,
    Read,
    Write,
    Threads,
}

impl Column {
    pub const ALL: [Self; 13] = [
        Self::Name,
        Self::Pid,
        Self::Cpu,
        Self::Ram,
        Self::Gpu,
        Self::Vram,
        Self::Power,
        Self::CpuPower,
        Self::GpuPower,
        Self::Net,
        Self::Read,
        Self::Write,
        Self::Threads,
    ];

    pub fn is_power(self) -> bool {
        matches!(self, Self::Power | Self::CpuPower | Self::GpuPower)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Process",
            Self::Pid => "PID",
            Self::Cpu => "CPU",
            Self::Ram => "Memory",
            Self::Gpu => "GPU",
            Self::Vram => "VRAM",
            Self::Power => "Power ~",
            Self::CpuPower => "CPU W ~",
            Self::GpuPower => "GPU W ~",
            Self::Net => "Network",
            Self::Read => "Read",
            Self::Write => "Write",
            Self::Threads => "Threads",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Name => "Executable name. Click a row for details.",
            Self::Pid => {
                "Windows process ID. Filters can match any member of an application group."
            }
            Self::Cpu => "Share of total CPU capacity, normalized across logical processors.",
            Self::Ram => {
                "Resident working set. Pages shared by processes may be counted more than once."
            }
            Self::Gpu => {
                "Busiest GPU engine across adapters. Groups combine activity per engine, then use the busiest one."
            }
            Self::Vram => {
                "Dedicated allocations across GPUs. Windows can charge shared allocations to multiple processes."
            }
            Self::Power | Self::CpuPower | Self::GpuPower => {
                "Estimates use each process’s share of CPU core or package watts and discrete GPU activity. Right-click the column or press W to choose combined, CPU or GPU power."
            }
            Self::Net => {
                "Windows-attributed send + receive per second. Kernel traffic can appear under System."
            }
            Self::Read => {
                "Disk bytes read per second. When disk counters are unavailable Windows reports general I/O."
            }
            Self::Write => {
                "Disk bytes written per second. When disk counters are unavailable Windows reports general I/O."
            }
            Self::Threads => "Number of threads in the process or group.",
        }
    }
    fn default_desc(self, grouped: bool) -> bool {
        match self {
            Self::Name => false,
            Self::Pid => grouped, // Count replaces PID in the grouped table.
            _ => true,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum Identity {
    Process(u32, u64),
    Group(String),
}

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub name: String,
    pub application: Option<std::sync::Arc<str>>,
    pub pid: u32,
    // Only groups have members. Indices point into the same snapshot's raw
    // table so helper names remain searchable without cloning every string.
    pub(crate) members: Vec<usize>,
    pub started: u64,
    pub parent_pid: u32,
    pub system_service: bool,
    pub count: u32,
    pub cpu: f32,
    pub rates_valid: bool,
    pub memory: u64,
    pub gpu: Option<f32>,
    pub vram: Option<u64>,
    pub gpu_shared: Option<u64>,
    pub cpu_watts: Option<f32>,
    pub gpu_watts: Option<f32>,
    pub network: Option<u64>,
    pub read: u64,
    pub write: u64,
    pub disk_specific: bool,
    pub threads: u32,
}

impl Row {
    pub fn app_name(&self) -> &str {
        self.application.as_deref().unwrap_or(&self.name)
    }

    pub fn key(&self, grouped: bool) -> Identity {
        if grouped {
            Identity::Group(self.name.to_lowercase())
        } else {
            Identity::Process(self.pid, self.started)
        }
    }

    pub fn matches(&self, key: &Identity) -> bool {
        match key {
            Identity::Process(pid, start) => self.pid == *pid && self.started == *start,
            Identity::Group(name) => self.name.to_lowercase() == *name,
        }
    }

    fn merge(&mut self, other: &Self) {
        fn add<T: std::ops::Add<Output = T>>(x: Option<T>, y: Option<T>) -> Option<T> {
            match (x, y) {
                (Some(a), Some(b)) => Some(a + b),
                (a, b) => a.or(b),
            }
        }
        self.count += other.count;
        self.cpu = (self.cpu + other.cpu).min(100.0);
        self.memory += other.memory;
        // A sampler may report a process peak without its engine breakdown.
        self.gpu = self.gpu.into_iter().chain(other.gpu).reduce(f32::max);
        self.rates_valid |= other.rates_valid;
        self.vram = add(self.vram, other.vram);
        self.gpu_shared = add(self.gpu_shared, other.gpu_shared);
        self.cpu_watts = add(self.cpu_watts, other.cpu_watts);
        self.gpu_watts = add(self.gpu_watts, other.gpu_watts);
        self.network = add(self.network, other.network);
        self.read += other.read;
        self.write += other.write;
        self.disk_specific &= other.disk_specific;
        self.threads += other.threads;
    }

    pub fn numeric(&self, col: Column) -> Option<f64> {
        match col {
            Column::Name => None,
            Column::Pid => Some(self.pid.into()),
            Column::Cpu => self.rates_valid.then_some(self.cpu.into()),
            Column::Ram => Some(self.memory as f64),
            Column::Gpu => self.gpu.map(f64::from),
            Column::Vram => self.vram.map(|v| v as f64),
            Column::Power => match (self.cpu_watts, self.gpu_watts) {
                (Some(cpu), Some(gpu)) => Some(f64::from(cpu + gpu)),
                (cpu, gpu) => cpu.or(gpu).map(f64::from),
            },
            Column::CpuPower => self.cpu_watts.map(f64::from),
            Column::GpuPower => self.gpu_watts.map(f64::from),
            Column::Net => self.network.map(|v| v as f64),
            Column::Read => self.rates_valid.then_some(self.read as f64),
            Column::Write => self.rates_valid.then_some(self.write as f64),
            Column::Threads => Some(self.threads.into()),
        }
    }
}

/// Allocate only the active fraction of measured package/board watts as a
/// comparative estimate. Process GPU engines may overlap, so normalize
/// oversubscription and leave idle activity unattributed. No TDP defaults.
/// The rolling journal has consumed the snapshot before the UI sees it.
/// Replace the raw process vector with table rows, reusing all owned names.
pub fn take_rows(data: &mut Sample) -> Vec<Row> {
    let processes = std::mem::take(&mut data.host.processes);
    let tracked_load = processes.iter().map(|p| p.cpu_pct).sum::<f32>();
    // Complete core meters let us exclude package overhead. Either way,
    // use total machine capacity, leaving idle power unassigned.
    let cpu_per_pct = data.power.cpu_watts.map(|package| {
        let watts = if data.host.physical_cores > 0
            && data.power.core_watts.len() == data.host.physical_cores as usize
        {
            data.power
                .core_watts
                .iter()
                .map(|(_, w)| *w)
                .sum::<f32>()
                .min(package)
        } else {
            package
        };
        watts / tracked_load.max(100.0)
    });
    let board_scales: Vec<_> = data
        .gpu
        .adapters
        .iter()
        .filter(|g| g.dedicated)
        .filter_map(|g| {
            let w = g.power_w?;
            let usage = g
                .processes
                .values()
                .filter_map(|p| p.usage_pct)
                .sum::<f32>();
            Some((g, w / usage.max(100.0)))
        })
        .collect();
    processes
        .into_iter()
        .map(|p| {
            let gpu = data.gpu.processes.get(&p.pid).copied().unwrap_or_default();
            let cpu_watts = cpu_per_pct.filter(|_| p.rates_valid).map(|w| w * p.cpu_pct);
            let mut gpu_watts = None;
            for (board, per_pct) in &board_scales {
                if let Some(load) = board.processes.get(&p.pid).and_then(|v| v.usage_pct) {
                    gpu_watts = Some(gpu_watts.unwrap_or_default() + load * per_pct);
                }
            }
            Row {
                name: p.name,
                application: p.application,
                pid: p.pid,
                members: Vec::new(),
                started: p.started,
                parent_pid: p.parent_pid,
                system_service: p.system_service,
                count: 1,
                cpu: p.cpu_pct,
                rates_valid: p.rates_valid,
                memory: p.memory,
                gpu: gpu.usage_pct,
                vram: gpu.vram_used,
                gpu_shared: gpu.shared_used,
                cpu_watts,
                gpu_watts,
                network: p.network_bps,
                read: p.read_bps,
                write: p.write_bps,
                disk_specific: p.disk_specific,
                threads: p.threads,
            }
        })
        .collect()
}

pub fn group(rows: &[Row], engines: &EngineReadings) -> Vec<Row> {
    let mut totals: HashMap<(usize, EngineId), f32> = HashMap::new();
    let mut grouped: Vec<Row> = Vec::new();
    let mut indices = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        let app = row.app_name();
        let index = *indices.entry(app.to_lowercase()).or_insert(grouped.len());
        if let Some(item) = grouped.get_mut(index) {
            item.merge(row);
            item.members.push(i);
        } else {
            let mut item = row.clone();
            item.name = app.to_owned();
            item.members.push(i);
            grouped.push(item);
        }
        if let Some(engines) = engines.get(&row.pid) {
            for &(engine, value) in engines {
                *totals.entry((index, engine)).or_default() += value;
            }
        }
    }
    // Prefer the main executable's icon over a helper's, even when the
    // helper has a lower PID. Keep every identity field from the same row.
    for item in &mut grouped {
        let best = item
            .members
            .iter()
            .map(|&i| &rows[i])
            .min_by_key(|row| {
                (
                    !row.name.eq_ignore_ascii_case(&item.name),
                    row.application.is_some() && row.name != item.name,
                    row.pid,
                )
            })
            .expect("every group has a member");
        item.pid = best.pid;
        item.started = best.started;
        item.parent_pid = best.parent_pid;
    }
    for ((index, _), usage) in totals {
        let group = &mut grouped[index];
        group.gpu = Some(group.gpu.unwrap_or(0.0).max(usage).min(100.0));
    }
    grouped
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sort {
    pub column: Column,
    pub desc: bool,
}
impl Default for Sort {
    fn default() -> Self {
        Self {
            column: Column::Cpu,
            desc: true,
        }
    }
}
impl Sort {
    pub fn toggle(&mut self, column: Column, grouped: bool) {
        self.desc = if self.column == column {
            !self.desc
        } else {
            column.default_desc(grouped)
        };
        self.column = column;
    }
    pub fn compare(&self, a: &Row, b: &Row) -> Ordering {
        let order = if self.column == Column::Name {
            // Most executable names are ASCII. Compare those without allocating
            // two temporary Strings on every step of the sort.
            if a.name.is_ascii() && b.name.is_ascii() {
                let fold = |c: u8| c.to_ascii_lowercase();
                a.name.bytes().map(fold).cmp(b.name.bytes().map(fold))
            } else {
                a.name.to_lowercase().cmp(&b.name.to_lowercase())
            }
        } else {
            match (a.numeric(self.column), b.numeric(self.column)) {
                (Some(x), Some(y)) => x.total_cmp(&y),
                (None, Some(_)) => return Ordering::Greater,
                (Some(_), None) => return Ordering::Less,
                (None, None) => Ordering::Equal,
            }
        };
        let order = if self.desc { order.reverse() } else { order };
        order.then(a.pid.cmp(&b.pid))
    }
}

#[derive(Clone, Copy)]
enum Operator {
    Less,
    LessEqual,
    Equal,
    GreaterEqual,
    Greater,
}

impl Operator {
    fn matches(self, col: Column, n: f64, target: f64) -> bool {
        if !n.is_finite() {
            return false;
        }
        match self {
            Self::Less => n < target,
            Self::LessEqual => n <= target,
            Self::GreaterEqual => n >= target,
            Self::Greater => n > target,
            Self::Equal => {
                // Match the table's fixed decimal formatting, including ties.
                let scale = match col {
                    Column::Cpu | Column::Gpu => 10.0,
                    Column::Power | Column::CpuPower | Column::GpuPower => 100.0,
                    _ => return n == target,
                };
                (n * scale).round_ties_even() == (target * scale).round_ties_even()
            }
        }
    }
}

enum Term {
    App(String),
    Text(String),
    Compare(Column, Operator, f64),
}

pub struct Query(Option<Vec<Term>>);

impl Query {
    pub fn new(text: &str) -> Self {
        Self(parse_terms(&text.to_lowercase()))
    }

    pub fn invalid(&self) -> bool {
        self.0.is_none()
    }

    pub fn for_app(name: &str) -> String {
        if name.contains(['"', '\\']) || name.contains(char::is_whitespace) {
            format!("app:{}", serde_json::to_string(name).unwrap())
        } else {
            format!("app:{name}")
        }
    }

    pub fn matches(&self, row: &Row) -> bool {
        self.matches_member(row, row)
    }

    pub fn matches_group(&self, group: &Row, rows: &[Row]) -> bool {
        // Names and PIDs must refer to the same member. Resource limits
        // apply to the displayed totals, even when searching by helper.
        group
            .members
            .iter()
            .any(|&i| self.matches_member(group, &rows[i]))
    }

    fn matches_member(&self, totals: &Row, member: &Row) -> bool {
        let Some(terms) = &self.0 else { return false };
        let (mut app, mut name, mut digits) = (None, None, None);
        terms.iter().all(|term| match term {
            Term::App(t) => app.get_or_insert_with(|| member.app_name().to_lowercase()) == t,
            Term::Text(t) => {
                name.get_or_insert_with(|| member.name.to_lowercase())
                    .contains(t)
                    || (!totals.members.is_empty()
                        && member.application.is_some()
                        && app
                            .get_or_insert_with(|| member.app_name().to_lowercase())
                            .contains(t))
                    || (t.bytes().all(|b| b.is_ascii_digit())
                        && digits
                            .get_or_insert_with(|| member.pid.to_string())
                            .contains(t))
            }
            Term::Compare(Column::Pid, op, value) => {
                op.matches(Column::Pid, f64::from(member.pid), *value)
            }
            Term::Compare(col, op, value) => totals
                .numeric(*col)
                .is_some_and(|v| op.matches(*col, v, *value)),
        })
    }
}

fn parse_terms(text: &str) -> Option<Vec<Term>> {
    let mut terms = Vec::new();
    let mut rest = text.trim_start();
    // "Show processes" puts the app first. Quoting preserves spaces, double
    // quotes, and operator characters in actual application names.
    if let Some(label) = rest.strip_prefix("app:").filter(|s| s.starts_with('"')) {
        let mut parser = serde_json::Deserializer::from_str(label).into_iter::<String>();
        let app = parser.next()?.ok()?;
        rest = &label[parser.byte_offset()..];
        if app.is_empty() || (!rest.is_empty() && !rest.starts_with(char::is_whitespace)) {
            return None;
        }
        terms.push(Term::App(app));
    }
    let mut words = rest.split_whitespace().peekable();
    while let Some(word) = words.next() {
        if let Some(app) = word.strip_prefix("app:") {
            if app.is_empty() || app.starts_with('"') {
                return None;
            }
            terms.push(Term::App(app.into()));
            continue;
        }
        let field = word.split(['<', '>', '=', '!', ':']).next()?;
        let Some(col) = filter_column(field) else {
            terms.push(Term::Text(word.to_owned()));
            continue;
        };
        // Only join pieces following a known field. A bare "cpu" or a name
        // containing punctuation remains a normal process-name search.
        let mut expr = word.to_owned();
        if word == field && words.next_if_eq(&":").is_some() {
            expr.push(':');
        }
        if expr == field || expr.ends_with(':') {
            if let Some(op) = words.next_if(|w| w.starts_with(['<', '>', '=', '!', ':'])) {
                expr.push_str(op);
            } else if expr == field {
                terms.push(Term::Text(expr));
                continue;
            }
        }
        if expr.ends_with(['<', '>', '=']) {
            expr.push_str(
                words.next_if(|w| w.starts_with(|c: char| c.is_ascii_digit() || c == '.'))?,
            );
        }
        if expr.ends_with(|c: char| c.is_ascii_digit())
            && let Some(unit) = words.next_if(|u| unit_factor(col, u).is_some())
        {
            expr.push_str(unit);
        }
        terms.push(parse_filter(&expr)?);
    }
    Some(terms)
}

fn filter_column(field: &str) -> Option<Column> {
    Some(match field {
        "pid" => Column::Pid,
        "cpu" => Column::Cpu,
        "mem" | "ram" | "memory" => Column::Ram,
        "gpu" => Column::Gpu,
        "vram" => Column::Vram,
        "power" | "w" => Column::Power,
        "cpuw" | "cpupower" => Column::CpuPower,
        "gpuw" | "gpupower" => Column::GpuPower,
        "net" | "network" => Column::Net,
        "read" => Column::Read,
        "write" => Column::Write,
        "threads" => Column::Threads,
        _ => return None,
    })
}

fn parse_filter(text: &str) -> Option<Term> {
    let at = text.find(['<', '>', '='])?;
    let field = &text[..at];
    let col = filter_column(field.strip_suffix(':').unwrap_or(field))?;
    let comparison = &text[at..];
    let (op, value) = [
        ("<=", Operator::LessEqual),
        (">=", Operator::GreaterEqual),
        ("==", Operator::Equal),
        ("=", Operator::Equal),
        ("<", Operator::Less),
        (">", Operator::Greater),
    ]
    .into_iter()
    .find_map(|(symbol, op)| comparison.strip_prefix(symbol).map(|v| (op, v)))?;
    let end = value
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(value.len());
    let number: f64 = value[..end].parse().ok()?;
    let mut target = number * unit_factor(col, &value[end..])?;
    // Sensor values are stored as f32. Convert thresholds to that precision
    // too so an exact 2.3% reading satisfies both <=2.3 and >=2.3.
    if matches!(col, Column::Cpu | Column::Gpu) || col.is_power() {
        target = f64::from(target as f32);
    }
    target.is_finite().then_some(Term::Compare(col, op, target))
}

fn unit_factor(col: Column, unit: &str) -> Option<f64> {
    let unit = if matches!(col, Column::Net | Column::Read | Column::Write) {
        unit.strip_suffix("/s").unwrap_or(unit)
    } else {
        unit
    };
    Some(match unit {
        "" => 1.0,
        "%" if matches!(col, Column::Cpu | Column::Gpu) => 1.0,
        "w" if col.is_power() => 1.0,
        _ if !matches!(
            col,
            Column::Ram | Column::Vram | Column::Net | Column::Read | Column::Write
        ) =>
        {
            return None;
        }
        "b" => 1.0,
        "k" | "kb" | "kib" => 1024.0,
        "m" | "mb" | "mib" => 1024.0 * 1024.0,
        "g" | "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
        "t" | "tb" | "tib" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::{
        gpu::{GpuAdapter, ProcessGpu},
        host::ProcessSample,
    };

    #[test]
    fn every_column_reverses_and_missing_values_are_last() {
        let a = Row {
            rates_valid: true,
            pid: 1,
            name: "A".into(),
            ..Default::default()
        };
        let b = Row {
            rates_valid: true,
            pid: 2,
            name: "B".into(),
            cpu: 2.0,
            memory: 2,
            gpu: Some(3.0),
            vram: Some(12),
            cpu_watts: Some(3.0),
            gpu_watts: Some(6.0),
            network: Some(32),
            read: 31,
            write: 42,
            threads: 11,
            ..Default::default()
        };
        for column in Column::ALL {
            let mut sort = Sort {
                column,
                desc: false,
            };
            let ord = sort.compare(&a, &b);
            if matches!(
                column,
                Column::Gpu
                    | Column::Vram
                    | Column::Power
                    | Column::CpuPower
                    | Column::GpuPower
                    | Column::Net
            ) {
                assert_eq!(ord, Ordering::Greater);
            } else {
                assert_eq!(ord, Ordering::Less);
            }
            sort.toggle(column, false);
            assert_eq!(sort.compare(&a, &b), Ordering::Greater, "{column:?}");
        }
    }

    #[test]
    fn identity_uses_creation_time_and_queries_use_binary_units() {
        let row = Row {
            rates_valid: true,
            pid: 351,
            started: 1,
            name: "Editor.EXE".into(),
            cpu: 2.5,
            memory: 2 << 30,
            ..Default::default()
        };
        assert!(!row.matches(&Identity::Process(351, 2)));
        assert!(Query::new("edit cpu>2% ram:>1g pid=351").matches(&row));
        assert!(!Query::new("gpu<1").matches(&row));
        assert!(!Query::new("mem>2048m").matches(&row));
    }

    #[test]
    fn filters_combine_spaced_comparisons_units_and_text() {
        let row = Row {
            name: "CPU Éditeur.exe".into(),
            pid: 12345,
            rates_valid: true,
            cpu: 2.3,
            memory: 1536 << 20,
            network: Some(1536),
            read: 1024,
            write: 2 << 20,
            ..Default::default()
        };
        for text in [
            "cpu>=2 cpu <= 2.3 cpu >2 cpu<3%",
            "cpu >= 2.3 cpu<=2.3 pid == 12345",
            "ram > 1g memory>=1.4g mem:<= 1.5 GiB",
            "net >= 1.4KiB/s network <= 1.5k/s",
            "read=1024/s write == 2 MiB/s",
            "cpu édite 234 ram:>1g",
            " ÉDIT\tCPU\t>=\t2 %  pid < 12346 ",
            "",
        ] {
            let q = Query::new(text);
            assert!(!q.invalid() && q.matches(&row), "{text:?}");
        }
        for text in [
            "cpu <= 2",
            "cpu>2.3",
            "read>1k/s",
            "write<2m/s",
            "gpu>=0",
            "missing",
        ] {
            let q = Query::new(text);
            assert!(!q.invalid() && !q.matches(&row), "{text:?}");
        }
    }

    #[test]
    fn equality_filters_match_visible_precision_and_reject_missing_data() {
        let row = Row {
            rates_valid: true,
            cpu: 2.349,
            gpu: Some(7.25),
            cpu_watts: Some(1.236),
            ..Default::default()
        };
        assert!(Query::new("cpu == 2.3% gpu=7.2 w=1.24W").matches(&row));
        assert!(Query::new("power == 1.24 W").matches(&row));
        assert!(!Query::new("cpu=2.4").matches(&row));
        assert!(!Query::new("power=1.23").matches(&row));
        assert!(!Query::new("cpu=0").matches(&Row::default()));
        let bad = Row {
            gpu: Some(f32::NAN),
            cpu_watts: Some(f32::INFINITY),
            ..Default::default()
        };
        assert!(!Query::new("gpu>0").matches(&bad));
        assert!(!Query::new("power>0").matches(&bad));
    }

    #[test]
    fn malformed_recognized_filters_are_distinct_from_text() {
        for text in [
            "cpu>=",
            "cpu <=",
            "gpu :>",
            "power =",
            "pid==",
            "ram:>",
            "net > bad",
            "read=>2",
            "gpu!=1",
            "gpu===1",
            "threads<NaN",
            "power=Inf",
            "cpu >= -1",
            "write>1.2.3m",
            "cpu>2g",
            "mem>2g/s",
            "net>1MB/second",
            "cpu=1.2%%",
        ] {
            let q = Query::new(text);
            assert!(q.invalid(), "{text:?}");
            assert!(!q.matches(&Row::default()));
        }
        assert!(Query::new(&format!("ram>{}g", "9".repeat(400))).invalid());
        assert!(!Query::new("cpu").invalid());
        assert!(!Query::new("cpu-z.exe").invalid());
        assert!(!Query::new("unknown>3").invalid());
    }

    #[test]
    fn grouped_gpu_uses_busiest_engine_instead_of_adding_different_engines() {
        let mut engines = EngineReadings::new();
        let p = |pid| Row {
            pid,
            name: "demo.exe".into(),
            gpu: Some(60.0),
            ..Default::default()
        };
        engines.insert(1, vec![((10, 0, 1), 60.0)]);
        engines.insert(2, vec![((10, 0, 2), 60.0), ((10, 0, 1), 10.0)]);
        assert_eq!(group(&[p(1), p(2)], &engines)[0].gpu, Some(70.0));
    }

    #[test]
    fn grouped_gpu_keeps_the_highest_peak_when_engine_data_is_missing() {
        let mut rows = [Some(12.0), None, Some(78.0)].map(|gpu| Row {
            name: "demo.exe".into(),
            gpu,
            ..Default::default()
        });
        let engines = EngineReadings::new();
        assert_eq!(group(&rows, &engines)[0].gpu, Some(78.0));
        rows.reverse();
        assert_eq!(group(&rows, &engines)[0].gpu, Some(78.0));
        assert_eq!(group(&rows[1..2], &engines)[0].gpu, None);
    }

    #[test]
    fn core_and_package_estimates_leave_idle_capacity_unassigned() {
        let mut s = Sample::default();
        s.host.physical_cores = 2;
        s.host.cpu_pct = 2.0;
        s.power.cpu_watts = Some(20.0);
        s.power.core_watts = vec![("Core 0".into(), 2.0), ("Core 1".into(), 3.0)];
        for pid in [100, 200] {
            s.host.processes.push(ProcessSample {
                pid,
                rates_valid: true,
                cpu_pct: 1.0,
                ..Default::default()
            });
        }
        let mut incomplete = s.clone();
        incomplete.power.core_watts.pop();
        assert_eq!(take_rows(&mut incomplete)[0].cpu_watts, Some(0.2));
        assert_eq!(take_rows(&mut s.clone())[0].cpu_watts, Some(0.05));

        // Sampling skew can put the sum over 100%. Never exceed the
        // measured core total, even when that sum exceeds the package.
        s.power.cpu_watts = Some(4.0);
        for p in &mut s.host.processes {
            p.cpu_pct = 80.0;
        }
        let rows = take_rows(&mut s);
        assert_eq!(rows[0].cpu_watts, Some(2.0));
        assert_eq!(rows[1].cpu_watts, Some(2.0));
    }

    #[test]
    fn estimates_never_exceed_the_measured_rails() {
        let mut s = Sample::default();
        let mut gpu = GpuAdapter {
            dedicated: true,
            power_w: Some(200.0),
            ..Default::default()
        };
        s.power.cpu_watts = Some(50.0);
        for pid in 1..=2 {
            s.host.processes.push(ProcessSample {
                rates_valid: true,
                pid,
                name: "App.exe".into(),
                cpu_pct: 25.0,
                ..Default::default()
            });
            gpu.processes.insert(
                pid,
                ProcessGpu {
                    usage_pct: Some(95.0),
                    ..Default::default()
                },
            );
        }
        s.gpu.adapters.push(gpu);
        let all = group(&take_rows(&mut s), &s.gpu.engines);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].count, 2);
        assert!((all[0].numeric(Column::Power).unwrap() - 225.0).abs() < 0.01);
        assert!(Query::new("cpuw=25w gpuw>199 power<226").matches(&all[0]));
        assert!(Query::new("cpupower = 25 w gpupower=200W").matches(&all[0]));
        let mut cpu_only = all[0].clone();
        cpu_only.gpu_watts = None;
        assert_eq!(cpu_only.numeric(Column::Power), Some(25.0));
        assert!(!Query::new("gpuw=0").matches(&cpu_only));
        assert!(!Query::new("gpuw<3").matches(&cpu_only));
        let mut gpu_only = all[0].clone();
        gpu_only.cpu_watts = None;
        assert_eq!(gpu_only.numeric(Column::Power), Some(200.0));
        assert!(!Query::new("cpuw<1").matches(&gpu_only));
    }
}

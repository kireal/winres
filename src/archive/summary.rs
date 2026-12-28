//! Combine measured quantities, never per-host percentages. A sleeping
//! laptop contributes capacity only while it had valid measurements.
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn round(v: f64) -> f64 {
    (v * 1_000_000.).round() / 1_000_000.
}
fn percent(n: f64, d: f64) -> Option<f64> {
    (d > 0.).then(|| round(100. * n / d))
}

#[derive(Default)]
struct Usage {
    hosts: usize,
    observed: f64,
    capacity: f64,
    busy: f64,
    ram: f64,
    available: f64,
    transfers: [Option<u64>; 4],
    disk_time: f64,
    network_time: f64,
}

fn accumulate(values: &mut [Option<u64>], source: &Value, keys: &[&str]) {
    for (dest, key) in values.iter_mut().zip(keys) {
        if let Some(value) = source[*key].as_u64() {
            *dest = Some(dest.unwrap_or_default().saturating_add(value));
        }
    }
}

impl Usage {
    fn add(&mut self, row: &Value) {
        let n = |key: &str| row[key].as_f64().unwrap_or_default();
        self.observed += n("observed_s");
        self.capacity += n("capacity_core_s");
        self.busy += n("busy_core_s");
        self.ram += n("total_ram_gib_s");
        self.available += n("available_ram_gib_s");
        self.disk_time += n("disk_observed_s");
        self.network_time += n("network_observed_s");
        accumulate(
            &mut self.transfers,
            row,
            &["read_bytes", "write_bytes", "down_bytes", "up_bytes"],
        );
    }
    fn value(&self) -> Value {
        json!({
            "hosts_contributing":self.hosts,
            "observed_host_hours":round(self.observed / 3600.),
            "observed_core_hours":round(self.capacity / 3600.),
            "busy_core_hours":round(self.busy / 3600.),
            "spare_core_hours":round((self.capacity-self.busy) / 3600.),
            "avg_cpu_pct":percent(self.busy,self.capacity),
            "observed_ram_gib_hours":round(self.ram / 3600.),
            "avg_ram_used_pct":percent(self.ram-self.available,self.ram),
            "disk_observed_host_hours":round(self.disk_time / 3600.),
            "network_observed_host_hours":round(self.network_time / 3600.),
            "read_bytes":self.transfers[0],"write_bytes":self.transfers[1],
            "down_bytes":self.transfers[2],"up_bytes":self.transfers[3],
        })
    }
}

#[derive(Default)]
pub(super) struct History {
    total: Usage,
    buckets: BTreeMap<i64, (i64, Usage)>,
}
impl History {
    pub fn add(&mut self, rows: &[Value], report: bool) {
        if rows.is_empty() {
            return;
        }
        for row in rows {
            if report {
                let start = row["start_ms"].as_i64().unwrap_or_default();
                let b = self.buckets.entry(start).or_default();
                b.0 = row["end_ms"].as_i64().unwrap_or_default();
                b.1.add(row);
                b.1.hosts += 1;
            }
            self.total.add(row);
        }
        self.total.hosts += 1;
    }
    pub fn finish(self, out: &mut Value, report: bool) {
        out["swarm"] = self.total.value();
        if report {
            out["swarm_buckets"] = Value::Array(
                self.buckets
                    .into_iter()
                    .map(|(start, (end, b))| {
                        let mut entry = b.value();
                        entry["start_ms"] = json!(start);
                        entry["end_ms"] = json!(end);
                        entry
                    })
                    .collect(),
            );
        }
    }
}

// Instantaneous estimates use the last fresh sample from each host.
// The dashboard uses an aligned time horizon for chart interpolation.
pub(super) fn now(hosts: &[Value]) -> Value {
    let mut totals = [None; 8];
    let (mut count, mut cpus, mut busy) = (0, 0., 0.);
    let mut coverage = [0_usize; 5];
    for h in hosts {
        let l = &h["latest"];
        if l["fresh"] != true || h["nested"] == true {
            continue;
        }
        count += 1;
        if let Some((load, cores)) = l["cpu_pct"].as_f64().zip(l["cpus"].as_f64()) {
            cpus += cores;
            busy += cores * load / 100.;
            coverage[0] += 1;
        }
        let keys = [
            "available_ram_bytes",
            "total_ram_bytes",
            "free_disk_bytes",
            "total_disk_bytes",
            "read_bps",
            "write_bps",
            "down_bps",
            "up_bps",
        ];
        for (i, pair) in keys.as_chunks::<2>().0.iter().enumerate() {
            if l[pair[0]].is_u64() && l[pair[1]].is_u64() {
                coverage[i + 1] += 1;
            }
        }
        accumulate(&mut totals, l, &keys);
    }
    json!({
        "fresh_hosts":count, "cpus":(cpus>0.).then(||round(cpus)),
        "cpu_pct":percent(busy,cpus),"spare_cores":(cpus>0.).then(||round(cpus-busy)),
        "available_ram_bytes":totals[0],"total_ram_bytes":totals[1],
        "free_disk_bytes":totals[2],"total_disk_bytes":totals[3],
        "read_bps":totals[4],"write_bps":totals[5],"down_bps":totals[6],"up_bps":totals[7],
        "contributors":{"cpu":coverage[0],"ram":coverage[1],"space":coverage[2],"disk":coverage[3],"network":coverage[4]}
    })
}

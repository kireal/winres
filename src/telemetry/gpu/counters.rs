use super::super::pdh::{Counter, Query};
use super::{EngineId, GpuAdapter, GpuSample};
use std::collections::HashMap;

pub(super) struct Counters {
    query: Query,
    engines: Option<Counter>,
    dedicated: Option<Counter>,
    shared: Option<Counter>,
    pid_dedicated: Option<Counter>,
    pid_shared: Option<Counter>,
    pid_committed: Option<Counter>,
}

impl Counters {
    pub(super) fn new() -> Option<Self> {
        let mut query = Query::new()?;
        let counters = Self {
            engines: query.add(r"\GPU Engine(*)\Utilization Percentage"),
            dedicated: query.add(r"\GPU Adapter Memory(*)\Dedicated Usage"),
            shared: query.add(r"\GPU Adapter Memory(*)\Shared Usage"),
            pid_dedicated: query.add(r"\GPU Process Memory(*)\Dedicated Usage"),
            pid_shared: query.add(r"\GPU Process Memory(*)\Shared Usage"),
            pid_committed: query.add(r"\GPU Process Memory(*)\Total Committed"),
            query,
        };
        (counters.coverage() != 0).then_some(counters)
    }

    pub(super) fn coverage(&self) -> usize {
        [
            self.engines,
            self.dedicated,
            self.shared,
            self.pid_dedicated,
            self.pid_shared,
            self.pid_committed,
        ]
        .into_iter()
        .flatten()
        .count()
    }

    pub(super) fn complete(&self) -> bool {
        self.coverage() == 6
    }

    pub(super) fn sample(&mut self, sample: &mut GpuSample) -> bool {
        if !self.query.collect() {
            return false;
        }
        let GpuSample {
            adapters, engines, ..
        } = sample;
        // Task Manager semantics: sum processes on the *same* engine, then
        // report the busiest engine. Parallel engines should never add to 150%.
        // https://devblogs.microsoft.com/directx/gpus-in-the-task-manager/
        let mut totals = HashMap::new();
        self.read(self.engines, adapters, |gpu, id, value| {
            if let (Some(pid), Some(engine)) = (id.pid, id.engine) {
                record_usage(gpu, &mut totals, engines, pid, engine, value as f32);
            }
        });
        self.read(self.dedicated, adapters, |gpu, _, bytes| {
            gpu.vram_used = Some(bytes as u64);
        });
        self.read(self.shared, adapters, |gpu, _, bytes| {
            gpu.shared_used = Some(bytes as u64);
        });
        self.read(self.pid_dedicated, adapters, |gpu, id, bytes| {
            if let Some(pid) = id.pid {
                let bytes = bytes as u64;
                if gpu.vram_used.is_none_or(|used| bytes <= used) {
                    gpu.processes.entry(pid).or_default().vram_used = Some(bytes);
                }
            }
        });
        self.read(self.pid_shared, adapters, |gpu, id, bytes| {
            if let Some(pid) = id.pid {
                gpu.processes.entry(pid).or_default().shared_used = Some(bytes as u64);
            }
        });
        // Windows KB4490156: individual dedicated memory counters can drift
        // above even total committed bytes. Do not present those as readings.
        self.read(self.pid_committed, adapters, |gpu, id, bytes| {
            if let Some(pid) = id.pid
                && let Some(process) = gpu.processes.get_mut(&pid)
            {
                process.vram_used = process.vram_used.filter(|&used| used <= bytes as u64);
            }
        });
        true
    }

    fn read(
        &mut self,
        counter: Option<Counter>,
        adapters: &mut [GpuAdapter],
        mut visit: impl FnMut(&mut GpuAdapter, Instance, f64),
    ) {
        if let Some(counter) = counter {
            self.query.read(counter, |name, value| {
                if value >= 0.0
                    && let Some(id) = instance(name)
                    && let Some(gpu) = adapters
                        .iter_mut()
                        .find(|gpu| gpu.luid == id.luid && gpu.physical_index == id.physical)
                {
                    visit(gpu, id, value);
                }
            });
        }
    }
}

type EngineTotals = HashMap<EngineId, f32>;

fn record_usage(
    gpu: &mut GpuAdapter,
    totals: &mut EngineTotals,
    engines: &mut HashMap<u32, Vec<(EngineId, f32)>>,
    pid: u32,
    engine: u32,
    usage: f32,
) {
    let usage = usage.clamp(0.0, 100.0);
    let process = gpu.processes.entry(pid).or_default();
    process.usage_pct = Some(process.usage_pct.unwrap_or_default().max(usage));
    let id = (gpu.luid, gpu.physical_index, engine);
    if usage > 0.0 {
        engines.entry(pid).or_default().push((id, usage));
    }
    let total = totals.entry(id).or_default();
    *total = (*total + usage).min(100.0);
    gpu.usage_pct = Some(gpu.usage_pct.unwrap_or_default().max(*total));
}

#[derive(Debug, PartialEq)]
struct Instance {
    pid: Option<u32>,
    luid: u64,
    physical: u32,
    engine: Option<u32>,
}

// Examples are "luid_0x00000000_0x0000A661_phys_0" and
// "pid_172_luid_0x00000000_0x0000A661_phys_0_eng_3_engtype_VideoDecode".
fn instance(name: &str) -> Option<Instance> {
    let mut tokens = name.split(['_', '#']);
    let pid = match tokens.next()? {
        "luid" => None,
        "pid" => {
            let pid = tokens.next()?.parse().ok()?;
            if tokens.next()? != "luid" {
                return None;
            }
            Some(pid)
        }
        _ => return None,
    };
    let hex = |s: &str| {
        u32::from_str_radix(s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?, 16).ok()
    };
    let luid = (u64::from(hex(tokens.next()?)?) << 32) | u64::from(hex(tokens.next()?)?);
    if tokens.next()? != "phys" {
        return None;
    }
    let physical = tokens.next()?.parse().ok()?;
    let engine = if tokens.next() == Some("eng") {
        Some(tokens.next()?.parse().ok()?)
    } else {
        None
    };
    Some(Instance {
        pid,
        luid,
        physical,
        engine,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_counter_names_without_merging_adapters() {
        let id =
            instance("pid_182_luid_0xFFFDAA98_0x000012AB_phys_2_eng_11_engtype_JPEG_Decode_2#1");
        assert_eq!(
            id,
            Some(Instance {
                pid: Some(182),
                luid: 0xfffdaa98_000012ab,
                physical: 2,
                engine: Some(11)
            })
        );
        let id = instance("luid_0x00000000_0x000000F1_phys_0");
        assert_eq!(
            id,
            Some(Instance {
                pid: None,
                luid: 241,
                physical: 0,
                engine: None
            })
        );
        assert!(instance("_Total").is_none());
        assert!(instance("pid_36_luid_0x0_0xgg_phys_0_eng_1").is_none());
        assert!(instance("pid_36_luid_0x0_0x1_phys_0_eng_").is_none());
    }

    #[test]
    fn engines_share_time_across_processes_but_not_across_adapters() {
        let mut totals = EngineTotals::default();
        let mut engines = HashMap::new();
        let mut a = GpuAdapter::default();
        let mut b = GpuAdapter {
            physical_index: 1,
            ..GpuAdapter::default()
        };
        record_usage(&mut a, &mut totals, &mut engines, 10, 0, 55.0);
        record_usage(&mut a, &mut totals, &mut engines, 20, 0, 21.0);
        record_usage(&mut a, &mut totals, &mut engines, 10, 1, 45.0);
        record_usage(&mut b, &mut totals, &mut engines, 10, 0, 3.0);
        record_usage(&mut b, &mut totals, &mut engines, 40, 0, 0.0);
        assert_eq!(
            engines[&10],
            [((0, 0, 0), 55.0), ((0, 0, 1), 45.0), ((0, 1, 0), 3.0)]
        );
        assert!(!engines.contains_key(&40));
        assert_eq!(b.processes[&40].usage_pct, Some(0.0));
        assert_eq!(a.processes[&10].usage_pct, Some(55.0));
        assert_eq!(a.usage_pct, Some(76.0));
        assert_eq!(b.usage_pct, Some(3.0));
        record_usage(&mut a, &mut totals, &mut engines, 30, 0, 27.0);
        assert_eq!(a.usage_pct, Some(100.0));
    }
}

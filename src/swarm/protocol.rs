//! Decode the aggregate and on-demand ranking and process tree. Local and remote
//! timestamps have different origins. Divide by the remote interval and
//! assess freshness on the receiving PC.
use super::{Platform, Reading, TopProcess};
use std::time::Duration;

pub(super) fn model(input: &str) -> Result<Option<std::sync::Arc<str>>, ()> {
    if input.len() > 96
        || !input
            .bytes()
            .all(|b| (32..=126).contains(&b) && b != b'|' && b != b'~')
    {
        return Err(());
    }
    let text = input.replace("(R)", "").replace("(TM)", "");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    Ok((!text.is_empty()).then(|| text.into()))
}

pub(super) fn split_frame(text: &str, detail: bool) -> Result<(&str, Vec<TopProcess>), ()> {
    let mut parts = text.split('|');
    let aggregate = parts.next().ok_or(())?;
    let mut tasks = Vec::<TopProcess>::new();
    for entry in parts {
        if !detail || tasks.len() >= 5 {
            return Err(());
        }
        let mut fields = entry.splitn(4, ',');
        let pid = fields.next().ok_or(())?.parse::<u32>().map_err(|_| ())?;
        let cpu = fields.next().ok_or(())?.parse::<f32>().map_err(|_| ())?;
        let rss = fields.next().ok_or(())?.parse::<u64>().map_err(|_| ())?;
        let name = fields.next().ok_or(())?;
        if tasks.iter().any(|t| t.pid == pid)
            || !(0.0..=100.0).contains(&cpu)
            || rss > (1_u64 << 55)
            || name.len() > 63
            || name.trim().is_empty()
            || !name
                .bytes()
                .all(|b| (32..=126).contains(&b) && !matches!(b, b'/' | b'\\'))
        {
            return Err(());
        }
        tasks.push(TopProcess {
            pid,
            name: name.trim().to_owned(),
            cpu,
            rss,
        });
    }
    Ok((aggregate, tasks))
}

// Only a requested process tree can extend the normal 1024-byte frame.
// A bad extension never invalidates the aggregate or the top-five ranking.
pub(super) const TREE_LIMIT: usize = 4096;

pub(super) fn tree(text: &str) -> Result<crate::process::tree::Forest, ()> {
    use crate::process::tree::{Forest, Task};
    let mut parts = text.split('|');
    let partial = match parts.next() {
        Some("") => false,
        Some("+") => true,
        _ => return Err(()),
    };
    let mut tasks = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in parts {
        if tasks.len() >= TREE_LIMIT {
            return Err(());
        }
        let mut f = entry.splitn(6, ',');
        let pid = f.next().ok_or(())?.parse().map_err(|_| ())?;
        let ppid = f.next().ok_or(())?.parse().map_err(|_| ())?;
        let start_ticks = f.next().ok_or(())?.parse().map_err(|_| ())?;
        let cpu_pct = match f.next().ok_or(())? {
            "-" => None,
            v => Some(v.parse().map_err(|_| ())?),
        };
        let memory_bytes = match f.next().ok_or(())? {
            "-" => None,
            v => Some(v.parse().map_err(|_| ())?),
        };
        let name = f.next().ok_or(())?;
        if !name.is_ascii() || !seen.insert(pid) {
            return Err(());
        }
        let task = Task {
            pid,
            ppid,
            start_ticks,
            name: name.to_owned(),
            launcher: None,
            task_label: None,
            command_hint: None,
            ssh_link: None,
            cpu_pct,
            memory_bytes,
            disk_bps: None,
            watts: None,
        };
        if !task.valid() {
            return Err(());
        }
        tasks.push(task);
    }
    Ok(Forest::new(tasks, partial))
}

#[derive(Default)]
pub(super) struct Decoder {
    last: Option<(Platform, u64, f64)>,
}

fn bytes(token: &str) -> Result<Option<u64>, ()> {
    if token == "-" {
        return Ok(None);
    }
    let (&unit, rest) = token.as_bytes().split_last().ok_or(())?;
    let power = b"BKMGTPE".iter().position(|c| *c == unit).ok_or(())?;
    let number = std::str::from_utf8(rest)
        .map_err(|_| ())?
        .parse::<f64>()
        .map_err(|_| ())?;
    let n = number * (1_u64 << (10 * power)) as f64;
    if !n.is_finite() || n < 0. || n >= u64::MAX as f64 {
        return Err(());
    }
    Ok(Some(n.round() as u64))
}

fn rates(a: &str, b: &str, dt: f64) -> Result<Option<[u64; 2]>, ()> {
    Ok(bytes(a)?
        .zip(bytes(b)?)
        .map(|(x, y)| [x, y].map(|n| (n as f64 / dt).round() as u64)))
}

impl Decoder {
    #[cfg(test)]
    pub fn parse(&mut self, line: &str) -> Result<Option<Reading>, ()> {
        self.parse_at(line, Duration::from_secs(2))
    }

    /// None is the first interval baseline or a sampling gap.
    pub fn parse_at(&mut self, line: &str, period: Duration) -> Result<Option<Reading>, ()> {
        let mut fields = line.split_ascii_whitespace();
        let [
            Some(kind),
            Some(seq),
            Some(stamp),
            Some(idle),
            Some(used),
            Some(total),
            Some(down),
            Some(up),
            Some(read),
            Some(write),
            capacity,
            space,
            None,
        ] = std::array::from_fn(|_| fields.next())
        else {
            return Err(());
        };
        let platform = match kind {
            "MR1" => Platform::Mac,
            "LR1" => Platform::Linux,
            "LC1" => Platform::LinuxGroup,
            "WR1" => Platform::Windows,
            _ => return Err(()),
        };
        let capacity = match capacity {
            None | Some("-") => None,
            Some(s) => {
                let value = s
                    .strip_prefix('C')
                    .ok_or(())?
                    .parse::<f32>()
                    .map_err(|_| ())?;
                if !(0.000001..=1_048_576.).contains(&value) {
                    return Err(());
                }
                Some(value)
            }
        };
        let system_space = match space {
            None | Some("-") => None,
            Some(value) => {
                let (available, total) = value
                    .strip_prefix('F')
                    .and_then(|s| s.split_once(','))
                    .ok_or(())?;
                let available = available.parse::<u64>().map_err(|_| ())?;
                let total = total.parse::<u64>().map_err(|_| ())?;
                if total == 0 || total > i64::MAX as u64 || available > total {
                    return Err(());
                }
                Some([available, total])
            }
        };
        let seq = seq.parse::<u64>().map_err(|_| ())?;
        let stamp = stamp.parse::<f64>().map_err(|_| ())?;
        if !stamp.is_finite() || stamp <= 0. {
            return Err(());
        }
        let cpu = if idle == "-" {
            None
        } else {
            let idle = idle.parse::<f32>().map_err(|_| ())?;
            if !(0.0..=100.0).contains(&idle) {
                return Err(());
            }
            Some(100. - idle)
        };
        let total = total.parse::<u64>().map_err(|_| ())?;
        if total == 0 || total > (1_u64 << 55) {
            return Err(());
        }
        let memory = if used == "-" {
            None
        } else {
            let n = used.parse::<u64>().map_err(|_| ())?;
            if n > total {
                return Err(());
            }
            Some([n, total])
        };
        let dt = match self.last {
            None if seq == 0 => 0.,
            Some((source, _, _)) if source != platform => return Err(()),
            Some((_, prev, t)) if prev.checked_add(1) == Some(seq) => stamp - t,
            // A counter delta covers only the preceding interval.
            Some((_, prev, _)) if seq > prev => 0.,
            _ => return Err(()),
        };
        let period = period.as_secs_f64();
        let valid = (0.2..=period + (period * 0.75).clamp(0.75, 2.)).contains(&dt);
        let seconds = if valid { dt } else { 1. };
        let network = rates(down, up, seconds)?;
        let disk = rates(read, write, seconds)?;
        let sample = Reading {
            platform,
            capacity,
            system_space,
            cpu,
            memory,
            disk,
            network,
        };
        // A Linux baseline may have no MemAvailable. Empty measurements
        // must never show as live.
        let empty = cpu.is_none() && memory.is_none() && network.is_none() && disk.is_none();
        if empty && seq == 0 && !matches!(platform, Platform::Linux | Platform::LinuxGroup) {
            return Err(());
        }
        self.last = Some((platform, seq, stamp));
        Ok((valid && !empty).then_some(sample))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remote_clock_offset_has_no_effect_and_zero_is_measured() {
        let mut decoder = Decoder::default();
        assert_eq!(
            decoder.parse("MR1 0 5000.75 5 256 1024 0B 0B 0B 0B"),
            Ok(None)
        );
        let row = decoder
            .parse("MR1 1 5003.25 73.5 768 1024 250B 10K 5M 0B")
            .unwrap()
            .unwrap();
        assert_eq!(row.cpu, Some(26.5));
        assert_eq!(row.memory, Some([768, 1024]));
        assert_eq!(row.disk, Some([2 << 20, 0]));
        assert_eq!(row.network, Some([100, 4096]));
    }

    #[test]
    fn linux_sources_share_mac_units_but_cannot_change_mid_session() {
        for (prefix, platform) in [("LR1", Platform::Linux), ("LC1", Platform::LinuxGroup)] {
            let mut d = Decoder::default();
            assert_eq!(d.parse(&format!("{prefix} 0 20 - 20 80 - - - -")), Ok(None));
            assert!(d.parse("MR1 1 22 25 30 80 20B 4B 120B 40B").is_err());
            let data = d
                .parse(&format!("{prefix} 1 22 25 30 80 20B 4B 120B 40B"))
                .unwrap()
                .unwrap();
            assert_eq!(data.platform, platform);
            assert_eq!(data.cpu, Some(75.0));
            assert_eq!(data.memory, Some([30, 80]));
            assert_eq!(data.network, Some([10, 2]));
            assert_eq!(data.disk, Some([60, 20]));
            assert_eq!(d.parse(&format!("{prefix} 2 24 - - 80 - - - -")), Ok(None));
            // An empty interval still advances the baseline for the next reading.
            let next = d.parse(&format!("{prefix} 3 26 40 - 80 - - - -")).unwrap();
            assert_eq!(next.unwrap().cpu, Some(60.));
        }
    }

    #[test]
    fn linux_can_start_without_memavailable_and_leave_optional_io_missing() {
        let mut d = Decoder::default();
        assert_eq!(d.parse("LR1 0 2000 - - 512 - - - -"), Ok(None));
        let r = d
            .parse("LR1 1 2002 82.0000 - 512 - - - -")
            .unwrap()
            .unwrap();
        assert_eq!(r.cpu, Some(18.));
        assert_eq!((r.memory, r.disk, r.network), (None, None, None));
    }

    #[test]
    fn skipped_frames_require_a_fresh_pair_even_when_the_clocks_jump() {
        let mut d = Decoder::default();
        let frame = |seq, ts| format!("MR1 {seq} {ts} 88 16 32 4K 8K 10K 2K");
        assert_eq!(d.parse(&frame(0, 50)), Ok(None));
        assert_eq!(d.parse(&frame(2, 53)), Ok(None));
        assert_eq!(d.parse(&frame(2, 55)), Err(()));
        assert_eq!(d.parse(&frame(1, 56)), Err(()));
        assert_eq!(
            d.parse(&frame(3, 55)).unwrap().unwrap().disk,
            Some([5120, 1024])
        );
        assert_eq!(d.parse(&frame(4, 59)), Ok(None));
    }

    #[test]
    fn backsteps_gaps_and_missing_counters_never_spike_or_look_idle() {
        let mut d = Decoder::default();
        for (seq, t) in [(0, 200), (1, 180), (2, 300)] {
            assert_eq!(
                d.parse(&format!("MR1 {seq} {t} 0 - 1024 10K 1B 12T 0B")),
                Ok(None)
            );
        }
        let row = d
            .parse("MR1 3 302 0 - 1024 - 1B 1.5G 50B")
            .unwrap()
            .unwrap();
        assert_eq!(row.memory, None);
        assert_eq!(row.network, None);
        assert_eq!(row.cpu, Some(100.));
        assert_eq!(row.disk, Some([768 << 20, 25]));
    }

    #[test]
    fn unrecognized_or_invalid_samples_do_not_advance_the_baseline() {
        let mut d = Decoder::default();
        for text in [
            "",
            "banner",
            "MR2 0 1 0 1 2 0B 0B 0B 0B",
            "MR1 1 1 0 1 2 0B 0B 0B 0B",
            "MR1 0 inf 80 1 2 0B 0B 0B 0B",
            "MR1 0 1 NaN 1 2 0B 0B 0B 0B",
            "MR1 0 1 101 1 2 0B 0B 0B 0B",
            "MR1 0 1 60 3 2 0B 0B 0B 0B",
            "MR1 0 1 60 1 2 0B 0B 0B NaNK",
            "MR1 0 1 60 1 2 0B -2K 0B 0B",
            "MR1 0 1 60 1 2 0B 0B 0B 0B extra",
            "MR1 0 1 - - 1 - - - -",
        ] {
            assert_eq!(d.parse(text), Err(()), "{text}");
        }
        assert!(d.last.is_none());
    }
}

#[cfg(test)]
mod extended {
    use super::*;
    #[test]
    fn model_normalization_capacity_and_volume_are_independent() {
        assert_eq!(
            model("Intel(R)  Core(TM) i9").unwrap().as_deref(),
            Some("Intel Core i9")
        );
        for bad in ["bad\nbrand", "bad|brand", "bad~brand", &"a".repeat(97)] {
            assert!(model(bad).is_err());
        }
        for (kind, platform) in [
            ("MR1", Platform::Mac),
            ("WR1", Platform::Windows),
            ("LR1", Platform::Linux),
            ("LC1", Platform::LinuxGroup),
        ] {
            let mut d = Decoder::default();
            d.parse(&format!("{kind} 0 5 - 100 120 - - - - C0.5 F0,4096"))
                .unwrap();
            let data = d
                .parse(&format!(
                    "{kind} 1 5.5 85 110 120 - - 1024B 512B C0.5 F0,4096"
                ))
                .unwrap()
                .unwrap();
            assert_eq!(data.platform, platform);
            assert_eq!(data.system_space, Some([0, 4096]));
            assert_eq!(data.capacity, Some(0.5));
            assert_eq!(data.disk, Some([2048, 1024]));
            assert!(data.network.is_none());
        }
        for suffix in [
            "C0",
            "C-1",
            "CNaN",
            "Cinf",
            "C2 F0,0",
            "C2 F200,199",
            "C2 F32",
            "C2 F1,3 extra",
        ] {
            assert!(
                Decoder::default()
                    .parse(&format!("LC1 0 5 - 10 30 - - - - {suffix}"))
                    .is_err()
            );
        }
    }
    #[test]
    fn bounded_optional_rankings_are_sanitized_and_cannot_change_the_host_frame() {
        let frame = "WR1 1 52 70 1000 2000 - - 0B 0B C8 -";
        let (core, tasks) =
            split_frame("row|1,25,4096,Worker 1|2,0.5,1234,Worker, two", true).unwrap();
        assert_eq!(core, "row");
        assert_eq!(tasks[1].name, "Worker, two");
        for suffix in [
            "|1,0,1,/foo",
            "|1,NaN,1,bar",
            "|1,-1,0,a",
            "|1,101,1,a",
            "|1,25,0,a|1,26,0,b",
            "|1,0,2,a\tb",
            "|1,1,0,  ",
            "|1,1,0,a|2,1,0,b|3,1,0,c|4,1,0,d|5,1,0,e|6,1,0,f",
        ] {
            assert!(split_frame(&format!("{frame}{suffix}"), true).is_err());
        }
        assert!(split_frame("row|3,9,42,Task", false).is_err());
    }
}

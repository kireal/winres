//! Describe measured behavior of individual processes in the current run.
//! The host journal still handles peaks, leaders, and machine-wide changes.
use super::voice::{Speech, amount, clean_name, elapsed};
use super::{ProcessKey, process_key};
use crate::patterns::{Finding, Kind, Report};
use Kind::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Query {
    Patterns,
    Growth,
    MemoryGrowth,
    CpuGrowth,
    Memory,
    Cpu,
    CpuActivity,
    MemoryActivity,
    Gpu,
    Bursts,
    Writes,
    Network,
}

pub(super) fn parse(input: &str) -> Option<Query> {
    let lower = input.to_lowercase();
    let words: Vec<_> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    let has = |terms: &str| terms.split_ascii_whitespace().any(|t| words.contains(&t));
    let phrase = |a, b| words.windows(2).any(|w| w == [a, b]);
    if has("help commands examples container containers docker containerd wsl wsl2")
        || has("power watts watt draw energy wh psu battery electricity")
        || has("temperature temperatures temp temps hot hotter hottest heat thermals")
        || has("vram system overall total")
    {
        return None;
    }
    let app = has(
        "app apps application applications process processes program programs exe pid who whose",
    );
    let cpu = has("cpu processor");
    let gpu = has("gpu graphics video");
    let ram = has("ram memory mem");
    if gpu && (ram || cpu) {
        return None;
    }
    let write = has("writes writing written write wrote writer writers");
    let disk = write || has("disk storage reads reading read io ssd");
    let network =
        has("network bandwidth traffic internet wifi net downloads uploads download upload");
    let patterns =
        has("pattern patterns trends trend behavior behaviour") || (app && phrase("over", "time"));
    let growing = has("growth growing grew grows grow grown rise rising increasing increased")
        || has("climbing climbed creeping ballooning")
        || (app && has("more"));
    let repeat = has("keeps keep repeated repeatedly recurring frequent frequently");
    let spikes = has("spiky spikes bursts spiking bursting");
    let high = has("sustained constant consistently constantly sustaining persistent heavy high")
        || has("hog hogs hogging hungry excessive eating eats large alot")
        || phrase("a", "lot")
        || phrase("too", "much")
        || phrase("stays", "busy");
    // A transfer burst belongs to the host journal. These process counters
    // only support a measured total of writes or of two-way traffic.
    if disk || network {
        if spikes || growing || !(high || patterns) {
            return None;
        }
        return match (write, network) {
            (true, false) => Some(Query::Writes),
            (false, true) => Some(Query::Network),
            _ => None,
        };
    }
    if has("leak leaks leaking leaky") && !cpu && !gpu {
        return Some(Query::MemoryGrowth);
    }
    if growing {
        return match (cpu, ram, gpu) {
            (true, false, _) => Some(Query::CpuGrowth),
            (false, true, _) if app || repeat || has("growth growing creeping") => {
                Some(Query::MemoryGrowth)
            }
            (false, false, false) if app || patterns || has("growth growing what") => {
                Some(Query::Growth)
            }
            _ => None,
        };
    }
    if spikes && !gpu && !ram && (cpu || repeat || app || patterns) {
        return Some(Query::Bursts);
    }
    if high || patterns {
        return match (cpu, gpu, ram) {
            (true, false, false) => Some(Query::Cpu),
            (false, true, false) => Some(Query::Gpu),
            (false, false, true) => Some(Query::Memory),
            (false, false, false) if patterns || app || has("what") => Some(Query::Patterns),
            _ => None,
        };
    }
    None
}

impl Query {
    fn matches(self, kind: Kind) -> bool {
        match self {
            Self::Patterns => true,
            Self::Growth => matches!(kind, MemoryGrowth { .. } | CpuGrowth { .. }),
            Self::MemoryGrowth => matches!(kind, MemoryGrowth { .. }),
            Self::CpuGrowth => matches!(kind, CpuGrowth { .. }),
            Self::Memory => matches!(kind, LargeMemory { .. }),
            Self::Cpu => matches!(kind, SustainedCpu { .. }),
            Self::CpuActivity => matches!(
                kind,
                SustainedCpu { .. } | CpuGrowth { .. } | CpuBursts { .. }
            ),
            Self::MemoryActivity => matches!(kind, LargeMemory { .. } | MemoryGrowth { .. }),
            Self::Gpu => matches!(kind, SustainedGpu { .. }),
            Self::Bursts => matches!(kind, CpuBursts { .. }),
            Self::Writes => matches!(kind, HeavyWrites { .. }),
            Self::Network => matches!(kind, HeavyNetwork { .. }),
        }
    }
    fn topic(self) -> &'static str {
        match self {
            Self::Patterns => "a process pattern",
            Self::Growth => "a rise in app CPU or RAM use",
            Self::MemoryGrowth => "a rise in app RAM use",
            Self::CpuGrowth => "a rise in app CPU use",
            Self::Memory => "heavy RAM use",
            Self::Cpu => "sustained CPU use",
            Self::CpuActivity => "CPU activity",
            Self::MemoryActivity => "RAM activity",
            Self::Gpu => "sustained GPU use",
            Self::Bursts => "repeated CPU bursts",
            Self::Writes => "heavy disk writes",
            Self::Network => "heavy network traffic",
        }
    }
}

pub(super) fn target_query(input: &str) -> Query {
    // Keep the resource in a short question such as "CPU for PID 220?".
    // Ignore the executable itself (e.g. "memory.exe").
    let lower = input.to_lowercase();
    for word in lower
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
    {
        match word {
            "cpu" | "processor" => return Query::CpuActivity,
            "ram" | "memory" => return Query::MemoryActivity,
            "gpu" | "graphics" => return Query::Gpu,
            "disk" | "writes" | "writing" => return Query::Writes,
            "network" | "bandwidth" => return Query::Network,
            _ => (),
        }
    }
    Query::Patterns
}

/// The compact overview favors variety. Keep the complete report for
/// questions and process details, including less prominent readings.
pub(super) fn overview(report: &Report, pinned: Option<ProcessKey>) -> Vec<usize> {
    let mut rows: Vec<usize> = Vec::with_capacity(12);
    let all = &report.findings;
    if let Some(id) = pinned
        && let Some(index) = all.iter().position(|f| process_key(f) == id)
    {
        rows.push(index);
    }
    for (i, f) in all.iter().enumerate() {
        if rows.len() >= 12 {
            break;
        }
        let mut same_name = 0;
        let mut same_kind = 0;
        let mut duplicate = false;
        for &j in &rows {
            let other = &all[j];
            same_name += usize::from(other.name.eq_ignore_ascii_case(&f.name));
            same_kind +=
                usize::from(std::mem::discriminant(&other.kind) == std::mem::discriminant(&f.kind));
            duplicate |= i == j
                || f.pid == other.pid
                    && matches!(
                        (f.kind, other.kind),
                        (MemoryGrowth { .. }, LargeMemory { .. })
                            | (LargeMemory { .. }, MemoryGrowth { .. })
                            | (CpuGrowth { .. }, SustainedCpu { .. })
                            | (SustainedCpu { .. }, CpuGrowth { .. })
                    );
        }
        if !duplicate && same_name < 2 && same_kind < 2 {
            rows.push(i);
        }
    }
    rows
}

#[derive(Debug)]
pub(super) enum Target {
    Pid(u32),
    Name(String),
}

impl Target {
    /// Remove the executable before parsing the resource and time window.
    /// Otherwise "CPU for GPU Worker.exe" can turn into a GPU question.
    /// Only infer a bare name from the observed report or explicit syntax.
    pub(super) fn extract(
        input: &str,
        reports: &crate::patterns::Reports,
    ) -> Option<(Self, String)> {
        let lower = input.trim().trim_end_matches(['?', '!']).to_lowercase();
        let named = |name: &str, rest: String| {
            let name = name.trim();
            let name = stem(name);
            (!name.is_empty()).then(|| (Self::Name(name.to_owned()), rest))
        };
        if let Some((before, rest)) = lower.split_once(['"', '“'])
            && let Some((name, after)) = rest.split_once(['"', '”'])
        {
            return named(name, format!("{before} app {after}"));
        }
        let mut words = lower
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty());
        if words.any(|w| w == "pid")
            && let Some(pid) = words.next().and_then(|s| s.parse().ok())
        {
            return Some((Self::Pid(pid), lower));
        }

        // Only strip an actual duration, leaving digits in app names intact.
        let mut subject = lower.as_str();
        if let Some((start, tail)) = lower.rsplit_once(' ') {
            let suffix = tail.trim_start_matches(|c: char| c.is_ascii_digit());
            if suffix.len() < tail.len()
                && matches!(
                    suffix,
                    "m" | "h" | "min" | "mins" | "hr" | "hrs" | "s" | "d"
                )
            {
                subject = start.trim_end();
            } else if matches!(
                tail,
                "minutes"
                    | "minute"
                    | "min"
                    | "mins"
                    | "hr"
                    | "hrs"
                    | "hour"
                    | "hours"
                    | "days"
                    | "day"
                    | "seconds"
                    | "second"
            ) && let Some((base, n)) = start.rsplit_once(' ')
                && n.parse::<u64>().is_ok()
            {
                subject = base.trim_end();
            }
        }
        let span = &lower[subject.len()..];
        if let Some((resource, name)) = subject.split_once(" for ")
            && !matches!(
                name,
                "last" | "the last" | "past" | "the past" | "an hour" | "the hour" | "all apps"
            )
            && !name.starts_with("the last ")
            && !name.starts_with("the past ")
            && !resource.is_empty()
        {
            return named(name, format!("{resource} app{span}"));
        }
        let known = || reports.iter().flat_map(|r| &r.findings);
        if known().any(|f| stem(&f.name.to_lowercase()) == stem(subject)) {
            return named(subject, format!("app{span}"));
        }
        // Preserve short questions such as "chrome.exe CPU 15m". Prefer
        // the longest observed name before falling back to a single token.
        if let Some(suffix) = subject.find(".exe") {
            let end = suffix + 4;
            let prefix = &subject[..end];
            let n = known()
                .map(|f| f.name.to_lowercase())
                .filter(|s| {
                    prefix.strip_suffix(s.as_str()).is_some_and(|before| {
                        before.is_empty() || before.ends_with(char::is_whitespace)
                    })
                })
                .map(|s| s.len())
                .max()
                .or_else(|| prefix.split_whitespace().next_back().map(str::len))?;
            let (before, name) = prefix.split_at(end - n);
            return named(name, format!("{before} app {}", &lower[end..]));
        }
        None
    }

    fn matches(&self, f: &Finding) -> bool {
        match self {
            Self::Pid(pid) => f.pid == *pid,
            Self::Name(name) => stem(&f.name.to_lowercase()) == name,
        }
    }
}

// Call only on normalized, lowercase executable names.
fn stem(name: &str) -> &str {
    name.strip_suffix(".exe").unwrap_or(name).trim_end()
}

pub(super) fn pick(
    report: &Report,
    query: Query,
    after: Option<ProcessKey>,
    target: Option<&Target>,
) -> Option<ProcessKey> {
    let mut matches = report
        .findings
        .iter()
        .filter(|f| query.matches(f.kind) && target.is_none_or(|t| t.matches(f)))
        .map(process_key);
    let first = matches.clone().next();
    if let Some(id) = after
        && matches.any(|other| other == id)
    {
        return matches.next().or(first);
    }
    first
}

pub(super) fn label(kind: Kind) -> (&'static str, String) {
    match kind {
        MemoryGrowth { from, to } => (
            "RAM growth",
            format!("+{}", amount(to.saturating_sub(from))),
        ),
        CpuGrowth { from, to } => ("CPU growth", format!("+{:.1} pts", to - from)),
        SustainedCpu { mean } => ("CPU load", format!("{mean:.1}% avg")),
        CpuBursts { count, .. } => ("CPU bursts", format!("{count} bursts")),
        LargeMemory { bytes, .. } => ("RAM use", amount(bytes)),
        SustainedGpu { mean } => ("GPU load", format!("{mean:.1}% avg")),
        HeavyWrites { bytes } => ("Disk writes", amount(bytes)),
        HeavyNetwork { bytes } => ("Network", amount(bytes)),
    }
}

fn say(pose: usize, text: String) -> Speech {
    Speech {
        text,
        pose,
        focus: None,
    }
}

pub(super) fn describe(f: &Finding) -> Speech {
    let name = clean_name(&f.name);
    let app = if name.is_empty() {
        format!("PID {}", f.pid)
    } else {
        format!("{name} ({})", f.pid)
    };
    let time = elapsed(f.observed);
    match f.kind {
        MemoryGrowth { from, to } => say(
            0,
            format!(
                "Average RAM use for {app} rose by {} to {} over {time}.",
                amount(to.saturating_sub(from)),
                amount(to)
            ),
        ),
        CpuGrowth { from, to } => say(
            0,
            format!("Average CPU use for {app} rose from {from:.1}% to {to:.1}% over {time}."),
        ),
        SustainedCpu { mean } => say(
            2,
            format!("{app} used {mean:.1}% of the PC’s CPU capacity on average over {time}."),
        ),
        CpuBursts { count, peak } => say(
            3,
            format!("I saw {count} CPU bursts from {app} in {time}. Its peak was {peak:.1}%."),
        ),
        LargeMemory { bytes, percent } => say(
            1,
            format!(
                "{app} averaged {} over {time}. That’s {percent:.1}% of physical RAM.",
                amount(bytes)
            ),
        ),
        SustainedGpu { mean } => say(
            2,
            format!("{app} averaged {mean:.1}% on its busiest GPU engine over {time}."),
        ),
        HeavyWrites { bytes } => say(
            1,
            format!(
                "I counted {} of disk writes by {app} over {time}.",
                amount(bytes)
            ),
        ),
        HeavyNetwork { bytes } => say(
            1,
            format!(
                "{app} sent and received {} combined over {time}.",
                amount(bytes)
            ),
        ),
    }
}

pub(super) fn answer(query: Query, report: &Report, variant: usize) -> Speech {
    let mut matches = report.findings.iter().filter(|f| query.matches(f.kind));
    let count = matches.clone().count();
    if count != 0
        && let Some(f) = matches.nth(variant % count)
    {
        return describe(f);
    }
    if report.covered <= 0. {
        return say(
            1,
            "I’m taking my first process readings. I need a little time to spot patterns.".into(),
        );
    }
    say(
        0,
        format!(
            "I’ve watched apps for {}. I don’t have enough evidence to flag {} yet.",
            elapsed(report.covered),
            query.topic()
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(name: &str, kind: Kind) -> Finding {
        Finding {
            name: name.into(),
            pid: 202,
            started: 1,
            observed: 125.,
            kind,
        }
    }

    #[test]
    fn process_questions_keep_the_requested_subject() {
        use Query::*;
        for (text, expected) in [
            ("which processes consume alot", Patterns),
            ("Which applications use a lot?", Patterns),
            ("patterns 1h", Patterns),
            ("who keeps spiking", Bursts),
            ("Repeated CPU bursts 30m", Bursts),
            ("what’s growing?", Growth),
            ("any processes growing in consumption?", Growth),
            ("which apps use more RAM?", MemoryGrowth),
            ("is any process leaking memory?", MemoryGrowth),
            ("which app's CPU is climbing?", CpuGrowth),
            ("Who’s hogging RAM?", Memory),
            ("consistently high cpu 15 min", Cpu),
            ("sustained GPU load", Gpu),
            ("heavy disk writes", Writes),
            ("bandwidth hogs", Network),
        ] {
            assert_eq!(parse(text), Some(expected), "{text}");
        }
    }

    #[test]
    fn preserve_host_answers_and_container_priority() {
        for q in [
            "is RAM rising?",
            "How much did RAM grow?",
            "What changed?",
            "CPU 15m",
            "Any transfer bursts?",
            "Which app wrote the most?",
            "Who was writing to disk?",
            "Who used the most CPU?",
            "GPU 3D usage",
            "Processes",
            "what was the busiest app?",
            "High CPU temperature",
            "GPU memory growth",
            "Which process has high power draw?",
            "Docker CPU spikes",
            "WSL app patterns",
            "Containers growing in memory",
            "overall RAM growth",
        ] {
            assert_eq!(parse(q), None, "{q}");
        }
    }

    #[test]
    fn byte_separates_spaced_names_from_metrics_and_duration() {
        let ctx = eframe::egui::Context::default();
        let mut byte = super::super::Byte::new(&ctx, true, 900);
        byte.set_patterns(crate::patterns::WINDOWS.map(|_| Report {
            findings: vec![
                finding("Other.exe", SustainedCpu { mean: 30. }),
                Finding {
                    pid: 303,
                    ..finding("GPU Worker 2.exe", SustainedCpu { mean: 22. })
                },
            ],
            ..Default::default()
        }));
        for question in [
            "CPU for GPU Worker 2 30m",
            "GPU Worker 2.exe CPU 30m",
            "CPU for “GPU Worker 2.exe” 30 minutes",
            "GPU Worker 2 30m",
            "CPU for GpU WoRker 2.exe 30m?",
        ] {
            byte.draft = question.into();
            byte.ask();
            assert_eq!(byte.window, 1800);
            assert!(
                byte.speech.text.contains("GPU Worker 2.exe"),
                "{question}: {}",
                byte.speech.text
            );
        }
        for question in [
            "CPU for the last 30 minutes",
            "network for 15m",
            "top apps",
            "growing memory",
        ] {
            assert!(
                Target::extract(question, &byte.processes).is_none(),
                "{question}"
            );
        }
    }

    #[test]
    fn a_targeted_answer_keeps_the_process_instance_when_ranks_change() {
        use super::super::Byte;
        let ctx = eframe::egui::Context::default();
        let mut byte = Byte::new(&ctx, true, 900);
        let mut report = Report::default();
        for pid in 1..=5 {
            let mut f = finding(&format!("Worker{pid}.exe"), SustainedCpu { mean: 9. });
            f.pid = pid;
            f.started = 100;
            report.findings.push(f);
        }
        let reports = |r: &Report| crate::patterns::WINDOWS.map(|_| r.clone());
        byte.set_patterns(reports(&report));
        assert_eq!(byte.pattern_rows, [0, 1]);
        byte.draft = "CPU for WORKER4.exe 30m".into();
        byte.ask();
        assert_eq!(byte.window, 1800);
        assert_eq!(byte.pattern_rows[0], 3);
        assert!(byte.speech.text.contains("Worker4.exe"));
        report.findings.reverse();
        report.findings[1].kind = SustainedCpu { mean: 11. };
        byte.set_patterns(reports(&report));
        assert_eq!(byte.pattern_rows[0], 1);
        assert!(byte.speech.text.contains("Worker4.exe") && byte.speech.text.contains("11.0%"));
        report.findings[1].started += 1;
        byte.set_patterns(reports(&report));
        assert!(!byte.speech.text.contains("Worker4.exe"));
        byte.draft = "CPU for PID 4".into();
        byte.ask();
        assert!(byte.speech.text.contains("Worker4.exe"));
        byte.draft = "missing.exe".into();
        byte.ask();
        assert!(byte.speech.text.contains("no matching pattern"));
        byte.draft = "Docker CPU".into();
        byte.ask();
        assert!(matches!(
            byte.talk,
            super::super::Conversation::Question(super::super::Ask::Containers(_))
        ));
    }

    #[test]
    fn a_warmup_query_finds_growth_and_cycles_only_within_that_topic() {
        use super::super::Byte;
        let ctx = eframe::egui::Context::default();
        let mut byte = Byte::new(&ctx, true, 900);
        byte.draft = "Which apps are growing?".into();
        byte.ask();
        assert!(byte.speech.text.contains("first process readings"));
        let mut first = finding("Render.exe", CpuGrowth { from: 2., to: 20. });
        first.pid = 18;
        let second = finding(
            "Canvas.exe",
            MemoryGrowth {
                from: 300 << 20,
                to: 500 << 20,
            },
        );
        let report = Report {
            covered: 300.,
            findings: vec![
                first,
                finding("Mail.exe", HeavyNetwork { bytes: 1 << 30 }),
                second,
            ],
            ..Default::default()
        };
        byte.set_patterns(crate::patterns::WINDOWS.map(|_| report.clone()));
        assert!(byte.speech.text.contains("Render.exe"));
        byte.draft = "Which apps are growing?".into();
        byte.ask();
        assert!(byte.speech.text.contains("Canvas.exe"));
        byte.draft = "App patterns 2 days".into();
        byte.ask();
        assert!(byte.speech.text.contains("15, 30 or 60 minutes"));
    }

    #[test]
    fn rotate_only_matches_and_keep_measured_time() {
        let report = Report {
            covered: 900.,
            findings: vec![
                finding("worker.exe", Kind::CpuGrowth { from: 2., to: 28. }),
                finding("other.exe", Kind::SustainedGpu { mean: 60. }),
                finding(
                    "helper.exe",
                    Kind::MemoryGrowth {
                        from: 256 << 20,
                        to: 470 << 20,
                    },
                ),
            ],
            ..Default::default()
        };
        let cpu = answer(Query::Growth, &report, 0);
        assert!(cpu.text.contains("worker.exe") && cpu.text.contains("28.0%"));
        let mem = answer(Query::Growth, &report, 1);
        assert!(mem.text.contains("helper.exe") && mem.text.contains("470 MiB"));
        assert!(mem.text.contains("2m 05s") && !mem.text.contains("leak"));
        assert_eq!(
            answer(Query::MemoryGrowth, &report, usize::MAX).text,
            mem.text
        );
        assert_eq!(answer(Query::Growth, &report, 2).text, cpu.text);
        assert_eq!(
            label(report.findings[2].kind),
            ("RAM growth", "+214 MiB".to_string())
        );
        assert_eq!(
            label(report.findings[0].kind),
            ("CPU growth", "+26.0 pts".to_string())
        );
        let none = answer(Query::Network, &report, 0);
        assert!(none.text.contains("network") && !none.text.contains("exe"));
        assert!(
            answer(Query::Patterns, &Report::default(), 0)
                .text
                .contains("first")
        );
    }

    #[test]
    fn short_replies_distinguish_averages_bursts_and_direction() {
        for (kind, needle) in [
            (Kind::SustainedCpu { mean: 17.5 }, "17.5%"),
            (
                Kind::LargeMemory {
                    bytes: 4 << 30,
                    percent: 25.,
                },
                "25.0%",
            ),
            (Kind::SustainedGpu { mean: 48.2 }, "GPU engine"),
            (
                Kind::CpuBursts {
                    count: 4,
                    peak: 58.,
                },
                "4 CPU bursts",
            ),
            (Kind::HeavyWrites { bytes: 1 << 30 }, "disk writes"),
            (Kind::HeavyNetwork { bytes: 2 << 30 }, "combined"),
        ] {
            let f = finding("very-long-application-name.exe\n", kind);
            let speech = describe(&f);
            assert!(
                speech.text.contains(needle) && speech.text.contains("202"),
                "{}",
                speech.text
            );
            assert!(speech.pose <= 3 && speech.focus.is_none());
            assert!(speech.text.chars().count() <= 115 && !speech.text.contains('\n'));
            assert!(!label(kind).1.is_empty());
        }
    }
}

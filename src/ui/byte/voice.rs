//! A deliberately small, local intent matcher. Only known resources and
//! intervals are recognized. No text leaves the app or becomes a command.
use super::*;
use crate::insights::Topic::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Ask {
    Containers(containers::Question),
    Recap,
    Load,
    Window,
    Spikes,
    Peaks,
    DiskLeader(Topic),
    Resource(Topic),
    Change,
    Energy,
    PowerDraw { average: bool },
    Network,
    Disk,
    Apps,
    Temperatures(Option<Topic>),
    Help,
    Earlier,
    Unrecognized,
}

/// A clock time or named part of the calendar, rather than an interval such
/// as 30m. Byte's journal and the archive answers cannot look one up.
pub(super) fn names_moment(input: &str) -> bool {
    let lower = input.to_lowercase();
    let digits = |s: &str| (1..=2).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    let clock = lower.split_whitespace().any(|w| {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric());
        w.split_once(':').is_some_and(|(hour, rest)| {
            let minute = rest.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            digits(hour) && minute.len() == 2 && digits(minute)
        })
    });
    let words: Vec<_> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    clock
        || words
            .windows(2)
            .any(|w| digits(w[0]) && matches!(w[1], "am" | "pm"))
        || words.iter().any(|w| {
            w.strip_suffix("am")
                .or_else(|| w.strip_suffix("pm"))
                .is_some_and(digits)
                || matches!(
                    *w,
                    "today"
                        | "tonight"
                        | "night"
                        | "morning"
                        | "noon"
                        | "afternoon"
                        | "evening"
                        | "midnight"
                        | "monday"
                        | "tuesday"
                        | "wednesday"
                        | "thursday"
                        | "friday"
                        | "saturday"
                        | "sunday"
                )
        })
        || matches!(words.as_slice(), [.., "at", hour] if digits(hour)
            && hour.parse().is_ok_and(|h: u8| h <= 24) && !lower.contains('%'))
}

pub(super) fn parse(input: &str) -> (Ask, Option<u64>) {
    let lower = input.to_lowercase();
    let words: Vec<_> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    let has = |options: &[&str]| words.iter().any(|w| options.contains(w));
    if has(&["help", "commands", "examples"]) || input.trim() == "?" {
        return (Ask::Help, None);
    }
    // A container has no host-journal interval. Even unsupported periods
    // must leave the host window and its process leaders out of the reply.
    if let Some(question) = containers::parse(&words) {
        return (Ask::Containers(question), None);
    }
    if names_moment(input) || has(&["yesterday", "week", "weeks", "month", "months"]) {
        return (Ask::Earlier, None);
    }
    let mut span = None;
    let gpu = has(&["gpu", "graphics", "video", "graphicscard"]);
    let cpu = has(&["cpu", "cores", "core", "processor", "threads"]);
    let actor = has(&[
        "who",
        "which",
        "app",
        "process",
        "program",
        "application",
        "writer",
        "reader",
    ]);
    for (i, word) in words.iter().enumerate() {
        let split = word
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(word.len());
        if split == 0 {
            if matches!(
                *word,
                "minutes"
                    | "minute"
                    | "mins"
                    | "min"
                    | "seconds"
                    | "second"
                    | "hours"
                    | "hour"
                    | "days"
                    | "day"
            ) {
                let before = i.checked_sub(1).and_then(|prev| words.get(prev)).copied();
                if before.is_some_and(|w| w.bytes().all(|b| b.is_ascii_digit())) {
                    continue;
                }
                let window = match (*word, before) {
                    ("minutes" | "mins" | "min", Some("fifteen")) => 900,
                    ("minutes" | "mins" | "min", Some("thirty")) => 1800,
                    ("minutes" | "mins" | "min", Some("sixty")) => 3600,
                    ("hour", _) if has(&["half"]) => 1800,
                    ("hour", _) if has(&["quarter"]) => 900,
                    ("hour", _) => 3600,
                    _ => return (Ask::Window, None),
                };
                span = Some(window);
            }
            continue;
        }
        if *word == "3d" && gpu {
            continue;
        }
        let suffix = if split == word.len() {
            words.get(i + 1).copied().unwrap_or("")
        } else {
            &word[split..]
        };
        let unit = match suffix {
            "min" | "m" | "mins" | "minute" | "minutes" => 60u64,
            "h" | "hr" | "hrs" | "hour" | "hours" => 3600,
            "s" | "sec" | "seconds" => 1,
            "day" | "days" | "d" => 86400,
            _ => continue,
        };
        let n = word[..split]
            .parse::<u64>()
            .unwrap_or(0)
            .saturating_mul(unit);
        if !WINDOWS.contains(&n) {
            return (Ask::Window, None);
        }
        span = Some(n);
    }
    if span.is_none() && has(&["hour", "hourly"]) {
        span = Some(if has(&["half"]) {
            1800
        } else if has(&["quarter"]) {
            900
        } else {
            3600
        });
    }
    let ask = if has(&[
        "temperatures",
        "temperature",
        "temp",
        "temps",
        "heat",
        "hot",
        "hotter",
        "hottest",
        "thermals",
    ]) {
        let cpu = has(&["cpu", "processor", "cores"]);
        let gpu = has(&["gpu", "graphics", "video"]);
        Ask::Temperatures(match (cpu, gpu) {
            (true, false) => Some(Cpu),
            (false, true) => Some(Gpu),
            _ => None,
        })
    } else if has(&["vram"]) || has(&["gpu", "graphics", "video"]) && has(&["memory", "ram"]) {
        Ask::Resource(Vram)
    } else if has(&["power", "watts", "watt", "draw", "psu"])
        && !has(&["energy", "wh", "hours", "hourly"])
        && !cpu
        && !gpu
    {
        if has(&["peak", "highest", "maximum", "max"]) {
            Ask::Resource(Power)
        } else {
            Ask::PowerDraw {
                average: span.is_some() || has(&["average", "avg", "mean"]),
            }
        }
    } else if has(&[
        "power",
        "electricity",
        "watts",
        "watt",
        "draw",
        "energy",
        "wh",
        "battery",
    ]) {
        Ask::Energy
    } else if has(&[
        "download",
        "downloads",
        "downloaded",
        "receive",
        "received",
        "rx",
    ]) {
        Ask::Resource(Download)
    } else if has(&["upload", "uploads", "uploaded", "send", "sent", "tx"]) {
        Ask::Resource(Upload)
    } else if has(&[
        "network",
        "traffic",
        "internet",
        "bandwidth",
        "net",
        "wifi",
        "ethernet",
    ]) {
        Ask::Network
    } else if has(&["writes", "wrote", "write", "writing", "written", "writer"]) {
        if actor {
            Ask::DiskLeader(Write)
        } else {
            Ask::Resource(Write)
        }
    } else if has(&["read", "reads", "reader"])
        || (has(&["reading"]) && !cpu && !gpu && !has(&["memory", "ram"]))
    {
        if actor {
            Ask::DiskLeader(Read)
        } else {
            Ask::Resource(Read)
        }
    } else if has(&["disk", "storage", "ssd", "hdd", "io", "drive"]) {
        Ask::Disk
    } else if has(&["gpu", "graphics", "video", "graphicscard"]) {
        Ask::Resource(Gpu)
    } else if has(&["cpu", "core", "cores", "threads", "processor"]) {
        Ask::Resource(Cpu)
    } else if has(&[
        "change", "changed", "grew", "grow", "grown", "leak", "growth", "rise", "rising", "climb",
        "climbed", "delta",
    ]) {
        Ask::Change
    } else if has(&["memory", "ram", "mem"]) {
        Ask::Resource(Memory)
    } else if has(&[
        "who",
        "process",
        "processes",
        "app",
        "apps",
        "program",
        "busiest",
    ]) {
        Ask::Apps
    } else if has(&["average", "averages", "load", "avg"]) {
        Ask::Load
    } else if has(&["peak", "peaks"]) {
        Ask::Peaks
    } else if has(&["burst", "spikes", "spike", "bursts"]) {
        Ask::Spikes
    } else if span.is_some()
        || has(&[
            "recap",
            "briefing",
            "replay",
            "what",
            "status",
            "report",
            "summary",
            "summarize",
            "happened",
            "slow",
            "busy",
            "high",
            "hello",
            "hi",
            "idle",
            "why",
            "recent",
            "peaks",
            "everything",
            "watch",
            "overview",
        ])
    {
        Ask::Recap
    } else {
        Ask::Unrecognized
    };
    (ask, span)
}

pub(super) fn clean_name(s: &str) -> String {
    let name = s
        .chars()
        .filter(|c| !c.is_control())
        .take(22)
        .collect::<String>();
    if s.chars().count() > 22 {
        format!("{name}…")
    } else {
        name
    }
}
pub(super) fn elapsed(sec: f64) -> String {
    let s = sec.floor() as u64;
    if s >= 3600 {
        format!("{}h {:02}m", s / 3600, s % 3600 / 60)
    } else if s >= 60 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else if s == 0 && sec > 0. {
        "<1s".into()
    } else {
        format!("{s}s")
    }
}
pub(super) fn amount(bytes: u64) -> String {
    let (text, unit) = fmt::rate_parts(bytes);
    format!("{} {}", text, unit.trim_end_matches("/s"))
}
pub(super) fn rate(bytes: f64) -> String {
    format!("{}/s", amount(bytes as u64))
}
pub(super) fn wh(value: f64) -> String {
    if value < 0.01 && value > 0.0 {
        format!("{:.1} mWh", value * 1000.)
    } else if value >= 1000. {
        format!("{:.2} kWh", value / 1000.)
    } else {
        format!("{value:.2} Wh")
    }
}
fn number(f: &Finding) -> String {
    if f.topic.transfer() {
        rate(f.value)
    } else if f.topic == Power {
        format!("{:.1} W", f.value)
    } else {
        format!("{:.1}%", f.value)
    }
}

/// The executable an event's own text names, if any.
pub(super) fn leader(f: &Finding) -> Option<&str> {
    match f.pattern {
        Pattern::Busy { .. } => f.busy_leader.as_ref().map(|l| &*l.name),
        Pattern::Burst { .. } | Pattern::Peak => f.actor.as_ref().map(|a| &*a.name),
        Pattern::MemoryChange { .. } => None,
    }
}

pub(super) fn event(f: &Finding) -> (String, String) {
    let subject = f.topic.title();
    let value = number(f);
    let actor = f.actor.as_ref().map(|a| clean_name(&a.name));
    let (title, detail) = match f.pattern {
        Pattern::Busy { seconds } => (
            format!("{subject} sustained"),
            format!(
                "{}%+ for {}",
                f.topic.threshold().unwrap_or(0.),
                elapsed(seconds as f64)
            ),
        ),
        Pattern::Burst { multiple } => (
            format!("{subject} burst"),
            format!("{} · {}", value, mult(multiple)),
        ),
        Pattern::MemoryChange { bytes } => (
            "RAM change".to_owned(),
            format!(
                "{}{}",
                if bytes > 0 { "+" } else { "−" },
                amount(bytes.unsigned_abs())
            ),
        ),
        Pattern::Peak => {
            let title = if f.topic == Power {
                format!("{} peak", f.rail.label())
            } else {
                format!("{subject} peak")
            };
            let detail = if let Some(name) = &actor {
                format!("{value} · {name}")
            } else {
                value
            };
            (title, detail)
        }
    };
    let lead = match f.pattern {
        Pattern::Busy { .. } => f.busy_leader.as_ref().map(|l| clean_name(&l.name)),
        Pattern::Burst { .. } => actor,
        _ => None,
    };
    (
        title,
        if let Some(name) = lead {
            format!("{detail} · {name}")
        } else {
            detail
        },
    )
}
fn mult(m: f32) -> String {
    if m > 999.0 {
        "over 999×".into()
    } else {
        format!("{m:.1}×")
    }
}

#[derive(Clone, Debug)]
pub(super) struct Speech {
    pub text: String,
    pub pose: usize,
    pub focus: Option<(Topic, bool)>,
}
fn say(pose: usize, text: impl Into<String>) -> Speech {
    Speech {
        pose,
        focus: None,
        text: text.into(),
    }
}

pub(super) fn highlight(guide: Persona, f: &Finding) -> Speech {
    let label = f.topic.title();
    let n = number(f);
    let who = f.actor.as_ref().map(|a| (clean_name(&a.name), a.value));
    let mut reply = match f.pattern {
        Pattern::Busy { seconds } => {
            let t = elapsed(seconds as f64);
            let limit = f.topic.threshold().unwrap_or_default();
            let detail = match &f.busy_leader {
                Some(lead) => format!(
                    "{} led for {} of it.",
                    clean_name(&lead.name),
                    elapsed(lead.seconds.min(seconds as f64))
                ),
                None => format!("The peak was {n}."),
            };
            let when = if f.age == 0.0 {
                "through my last check".to_owned()
            } else {
                format!("ended {}", when(f.age))
            };
            say(
                if f.age < 30. { 2 } else { 0 },
                match guide {
                    Persona::Byte => {
                        format!("{label} held at {limit:.0}%+ for {t} ({when}). {detail}")
                    }
                    Persona::Vega => format!(
                        "Sustained load on {label}. At least {limit:.0}% for {t} ({when}). {detail}"
                    ),
                    Persona::Riff => format!(
                        "{label} kept up a heavy beat at {limit:.0}%+ for {t} ({when}). {detail}"
                    ),
                    Persona::Skye => format!(
                        "I noticed a busy stretch. {label} stayed at {limit:.0}% or more for {t} ({when}). {detail}"
                    ),
                    Persona::Quill => format!(
                        "I marked {t} of {label} at {limit:.0}% or higher ({when}). {detail}"
                    ),
                },
            )
        }
        Pattern::Burst { multiple } => {
            let who = who.map_or(String::new(), |(name, v)| {
                format!(" {name} led at {}.", rate(v))
            });
            let time = when(f.age);
            let factor = mult(multiple);
            say(
                if f.age < 30. { 3 } else { 0 },
                match guide {
                    Persona::Byte => {
                        format!("{label} reached {n} {time}, {factor} the prior average.{who}")
                    }
                    Persona::Vega => format!(
                        "{label} burst detected {time}. Rate {n}, {factor} the prior average.{who}"
                    ),
                    Persona::Riff => format!(
                        "{label} hit {n} {time}! That’s {factor} the previous average.{who}"
                    ),
                    Persona::Skye => format!(
                        "I spotted a jump in {label} {time}. At {n}, it was {factor} the earlier average.{who}"
                    ),
                    Persona::Quill => format!(
                        "I found a {label} burst {time}. {n} was {factor} the prior average.{who}"
                    ),
                },
            )
        }
        Pattern::MemoryChange { bytes } => say(
            if bytes > 0 { 2 } else { 1 },
            format!(
                "RAM use {} by {} between my first and last readings.",
                if bytes > 0 { "grew" } else { "fell" },
                amount(bytes.unsigned_abs())
            ),
        ),
        Pattern::Peak => match (f.topic, who) {
            (Cpu | Gpu, Some((name, v))) => {
                say(if f.value > 85. && f.age < 30. { 2 } else { 0 }, {
                    let time = when(f.age);
                    match guide {
                        Persona::Byte => {
                            format!("I saw {label} hit {n} {time}. {name} led at {v:.1}%.")
                        }
                        Persona::Vega => format!(
                            "{label} peak logged {time} at {n}. Top process was {name} at {v:.1}%."
                        ),
                        Persona::Riff => {
                            format!("{label} hit {n} {time}. {name} topped the chart at {v:.1}%!")
                        }
                        Persona::Skye => format!(
                            "I noticed {label} reach {n} {time}. {name} used the most at {v:.1}%."
                        ),
                        Persona::Quill => {
                            format!("{label} reached {n} {time}. At {v:.1}%, {name} led the list.")
                        }
                    }
                })
            }
            (Memory | Vram, Some((name, v))) => say(
                0,
                format!(
                    "{label} peaked at {n}. The largest process then was {name} at {}.",
                    amount(v as u64)
                ),
            ),
            (Read | Write, Some((name, v))) => say(
                1,
                format!(
                    "{label} peaked at {n}. I saw {name} leading at {}.",
                    rate(v)
                ),
            ),
            (Download | Upload, _) => say(
                1,
                format!(
                    "My fastest {} reading was {n}. That was {}.",
                    label.to_ascii_lowercase(),
                    when(f.age)
                ),
            ),
            (Power, _) => say(
                0,
                format!(
                    "My highest {} reading was {n}.{}",
                    f.rail.label(),
                    if f.rail == crate::telemetry::Rail::Components {
                        " Other parts draw power too."
                    } else {
                        ""
                    }
                ),
            ),
            _ => say(
                0,
                format!("I recorded a {label} peak of {n} {}.", when(f.age)),
            ),
        },
    };
    reply.focus = Some(key(f));
    reply
}

pub(super) fn when(age: f32) -> String {
    if age < 2.0 {
        "just now".into()
    } else if age < 60.0 {
        format!("{}s ago", age as u64)
    } else {
        format!("{}m ago", age as u64 / 60)
    }
}

fn load(guide: Persona, r: &Report) -> Speech {
    match (r.cpu, r.gpu) {
        (Some(cpu), Some(gpu)) if !r.partial(Cpu) && !r.partial(Gpu) => say(0, {
            let span = elapsed(r.covered);
            match guide {
                Persona::Byte => format!(
                    "Over {span}, CPU averaged {cpu:.1}% and the main GPU averaged {gpu:.1}%."
                ),
                Persona::Vega => {
                    format!("Mean load over {span} · CPU {cpu:.1}% · main GPU {gpu:.1}%.")
                }
                Persona::Riff => format!(
                    "Here’s the mix over {span}. CPU averaged {cpu:.1}% and the main GPU {gpu:.1}%."
                ),
                Persona::Skye => format!(
                    "I watched for {span}. On average, CPU used {cpu:.1}% and the main GPU used {gpu:.1}%."
                ),
                Persona::Quill => format!(
                    "In the {span} overview, CPU averaged {cpu:.1}% and the main GPU averaged {gpu:.1}%."
                ),
            }
        }),
        (Some(cpu), Some(gpu)) => say(
            0,
            format!(
                "I saw averages of {cpu:.1}% CPU over {} and {gpu:.1}% GPU over {}.",
                elapsed(r.duration(Cpu)),
                elapsed(r.duration(Gpu))
            ),
        ),
        (Some(cpu), _) => say(
            0,
            format!(
                "Average CPU use was {cpu:.1}% over {} of readings.",
                elapsed(r.duration(Cpu))
            ),
        ),
        (_, Some(gpu)) => say(
            0,
            format!(
                "Average GPU use was {gpu:.1}% over {} of readings.",
                elapsed(r.duration(Gpu))
            ),
        ),
        _ => say(0, "I need CPU or GPU readings to compare their activity."),
    }
}
fn recap(identity: &Guide, r: &Report) -> Speech {
    let guide = identity.voice();
    // First describe the whole selected window. A brief shift in the
    // last minute should never displace a longer, more significant episode.
    if let Some(f) = r
        .findings
        .iter()
        .find(|f| !matches!(f.pattern, Pattern::Peak))
    {
        return highlight(guide, f);
    }
    for (label, trend) in [("CPU", r.cpu_trend), ("GPU", r.gpu_trend)] {
        if let Some((earlier, recent)) = trend
            && (recent - earlier).abs() >= 22.
        {
            let (pose, verb) = if recent > earlier {
                (2, "climbed")
            } else {
                (1, "eased")
            };
            return say(
                pose,
                format!(
                    "{label} averaged {:.0}% over {}. In the last two minutes it {verb} from {earlier:.0}% to {recent:.0}%.",
                    if label == "CPU" { r.cpu } else { r.gpu }.unwrap_or_default(),
                    elapsed(r.duration(if label == "CPU" { Cpu } else { Gpu }))
                ),
            );
        }
    }
    if let (Some(cpu), Some(gpu)) = (r.cpu, r.gpu)
        && !r.partial(Cpu)
        && !r.partial(Gpu)
        && r.covered >= 4.0
    {
        if cpu >= 85. && gpu < 30. {
            return say(
                2,
                format!(
                    "CPU was near full capacity at {cpu:.0}% on average. The main GPU had room to spare at {gpu:.0}%."
                ),
            );
        }
        if gpu >= 80. && cpu < 40. {
            return say(
                2,
                format!(
                    "A busy shift for graphics! The GPU averaged {gpu:.0}% while CPU use averaged {cpu:.0}%."
                ),
            );
        }
        if gpu >= 75. && cpu >= 75. {
            return say(
                3,
                format!(
                    "Both chips were busy. Over {}, CPU averaged {cpu:.0}% and GPU averaged {gpu:.0}%.",
                    elapsed(r.covered)
                ),
            );
        }
    }
    if let (Some(cpu), Some(gpu)) = (r.cpu, r.gpu)
        && !r.partial(Cpu)
        && !r.partial(Gpu)
        && cpu < 15.
        && gpu < 15.
    {
        return say(1, {
            let note = match guide {
                Persona::Byte => "Quiet shift for the processors.",
                Persona::Vega => "Low load confirmed.",
                Persona::Riff => "A mellow stretch!",
                Persona::Skye => "All quiet from my perch.",
                Persona::Quill => "A quiet stretch in the readings.",
            };
            format!(
                "{note} CPU and GPU both averaged below 15% over {}.",
                elapsed(r.covered)
            )
        });
    }
    if r.covered < 8.0 {
        return say(1, identity.hello());
    }
    if let Some(f) = r.findings.iter().find(|f| interesting(f, r)) {
        return highlight(guide, f);
    }
    load(guide, r)
}

pub(super) fn interesting(f: &Finding, r: &Report) -> bool {
    if !matches!(f.pattern, Pattern::Peak) {
        return true;
    }
    if r.covered < 8.0 {
        return false;
    }
    match f.topic {
        Cpu | Gpu => f.value >= 80.0,
        Memory | Vram => f.value >= 85.0,
        Read | Write => f.value >= 32.0 * 1_048_576.0,
        Download | Upload => f.value >= 2.0 * 1_048_576.0,
        Power => {
            r.duration(Power) >= 30.
                && r.energy
                    .is_some_and(|(_, wh)| f.value > wh * 3600. / r.duration(Power) * 1.4)
        }
    }
}

fn leaders(guide: Persona, r: &Report) -> Speech {
    let lead = |name: &str, seconds: f64, chip: &str| {
        let name = clean_name(name);
        let span = elapsed(seconds);
        match guide {
            Persona::Byte => format!("{name} led {chip} use for {span}."),
            Persona::Vega => format!("{chip} leader · {name} for {span}."),
            Persona::Riff => format!("{name} topped the {chip} chart for {span}."),
            Persona::Skye => format!("{name} spent {span} as the busiest app on {chip}."),
            Persona::Quill => format!("{name} led the {chip} list for {span}."),
        }
    };
    let cpu = r
        .cpu_leader
        .as_ref()
        .map(|a| lead(&a.name, a.seconds, "CPU"));
    let gpu = r
        .gpu_leader
        .as_ref()
        .map(|a| lead(&a.name, a.seconds, "GPU"));
    match (cpu, gpu) {
        (Some(c), Some(g)) => say(1, format!("{c} {g}")),
        (Some(s), None) | (None, Some(s)) => say(
            1,
            format!("{s} That’s time at the top of the process list."),
        ),
        _ => r.findings.iter().find(|f| f.actor.is_some()).map_or_else(
            || say(0, "I haven’t got a process to match to a peak yet."),
            |f| highlight(guide, f),
        ),
    }
}

fn temperatures(r: &Report, chip: Option<Topic>) -> Speech {
    if let Some((name, latest, peak)) = match chip {
        Some(Cpu) => Some(("CPU", r.cpu_latest_c, r.cpu_peak_c)),
        Some(Gpu) => Some(("Main GPU", r.gpu_latest_c, r.gpu_peak_c)),
        _ => None,
    } && let (Some(current), Some(high)) = (latest, peak)
    {
        return say(
            0,
            format!(
                "{name} temperature was {current:.0}°C at the latest reading and peaked at {high:.0}°C in this window."
            ),
        );
    }
    let cpu = r.cpu_peak_c.filter(|_| chip != Some(Gpu));
    let gpu = r.gpu_peak_c.filter(|_| chip != Some(Cpu));
    match (cpu, gpu) {
        (Some(c), Some(g)) => say(
            0,
            format!("My warmest readings were {c:.0}°C on the CPU and {g:.0}°C on the main GPU."),
        ),
        (Some(c), None) => say(
            0,
            format!("The CPU reached {c:.0}°C at its warmest in this window."),
        ),
        (None, Some(g)) => say(
            0,
            format!("My highest reading for the main GPU was {g:.0}°C."),
        ),
        _ if chip == Some(Gpu) => say(
            0,
            "I have no GPU temperature readings. Check GPU hardware sensors in Settings.",
        ),
        _ => say(
            0,
            "I have no matching temperature readings. HWiNFO sensor sharing can help on supported hardware.",
        ),
    }
}

fn power_draw(r: &Report, average: bool) -> Speech {
    use crate::telemetry::Rail;
    let seconds = r.duration(Power);
    let reading = if average {
        r.energy
            .filter(|_| seconds > 0.)
            .map(|(rail, wh)| (rail, wh * 3600. / seconds, r.energy_source))
    } else {
        r.latest_power
    };
    let Some((rail, watts, source)) = reading else {
        return say(
            0,
            "No matching power reading. Open Power to see which meters are available.",
        );
    };
    let label = if rail == Rail::System {
        source.unwrap_or("System")
    } else {
        rail.label()
    };
    let reading = if average {
        format!("{label} averaged {watts:.1} W over {}.", elapsed(seconds))
    } else {
        format!("Latest reading for {label} was {watts:.1} W.")
    };
    let note = if rail != Rail::System {
        " I have no whole-PC meter for that reading."
    } else if label.contains("PSU output") {
        " That’s DC output. Wall power includes PSU losses."
    } else if label.contains("Psys") || label.contains("platform") || label.contains("system rail")
    {
        " Platform power can differ from wall power."
    } else {
        ""
    };
    say(0, format!("{reading}{note}"))
}

fn disk_leader(r: &Report, topic: Topic) -> Speech {
    let (lead, verb) = if topic == Write {
        (&r.write_leader, "wrote")
    } else {
        (&r.read_leader, "read")
    };
    if let Some(leader) = lead {
        return say(
            1,
            format!(
                "{} {verb} about {} while it led the list. I only counted those intervals.",
                clean_name(&leader.name),
                amount(leader.bytes)
            ),
        );
    }
    if r.duration(topic) > 0. && r.peak(topic).is_none() {
        return say(0, "I saw no activity in that direction during this window.");
    }
    say(
        0,
        "I have no matching per-process disk readings. System totals alone can’t identify an app.",
    )
}

pub(super) fn answer(
    identity: &Guide,
    ask: Ask,
    r: &Report,
    snapshot: Option<&containers::Summary>,
) -> Speech {
    let guide = identity.voice();
    match ask {
        Ask::Containers(question) => return say(0, question.answer(snapshot)),
        Ask::Window => {
            return say(
                0,
                "I can check the last 15, 30 or 60 minutes. Pick one of those time windows below.",
            );
        }
        Ask::Earlier => {
            return say(
                0,
                "I can’t look up that time. I remember the last hour at most. Open Report (Ctrl+R) for older activity.",
            );
        }
        Ask::Help => {
            return say(1, guide.help());
        }
        Ask::Unrecognized => {
            return say(0, guide.unknown());
        }
        _ => (),
    }
    if r.covered == 0.0 {
        return say(1, identity.waiting.as_str());
    }
    match ask {
        Ask::Load => load(guide, r),
        Ask::Recap => recap(identity, r),
        Ask::PowerDraw { average } => power_draw(r, average),
        Ask::Resource(topic) => {
            if let Some(f) = r.peak(topic) {
                return highlight(guide, f);
            }
            if r.duration(topic) == 0.0 {
                say(0, format!("I don’t have {} readings in this window.", topic.title()))
            } else {
                say(0, format!("No {} activity in {} of readings.",
                    topic.title().to_lowercase(), elapsed(r.duration(topic))))
            }
        }
        Ask::Change => match r.memory_delta {
            Some(0) => say(0, "RAM use ended right where it started in the selected window."),
            Some(delta) => {
                let direction = if delta>0 { "higher" } else { "lower" };
                say(0,format!("RAM use finished {} {direction} than it started. That’s over {} of readings.",
                    amount(delta.unsigned_abs()),elapsed(r.duration(Memory))))
            }
            None => say(0, "I need continuous, comparable RAM readings to measure a change."),
        },
        Ask::Energy => {
            if let Some((rail, value)) = r.energy {
                let extra = if rail == crate::telemetry::Rail::Components {
                    " Other parts draw power too."
                } else { "" };
                say(0,format!("I measured about {} for {} over {}.{extra}",
                    wh(value), rail.label(), elapsed(r.duration(Power))))
            } else {
                say(0,"I don’t have a power meter for this window. Open Power to see the available sensors.")
            }
        }
        Ask::Network => r.network.map_or_else(
            || say(0, "I have no network totals for this window yet."),
            |(down, up)| say(1, format!(
                "In {}, about {} came in and {} went out across the monitored adapters.",
                elapsed(r.duration(Download)), amount(down), amount(up)))),
        Ask::Disk => r.disk.map_or_else(
            || say(0, "I have no disk totals for this window yet."),
            |(read, write)| say(1, format!("I counted roughly {} read and {} written in {}.",
                amount(read), amount(write), elapsed(r.duration(Read))))),
        Ask::Apps => leaders(guide, r),
        Ask::DiskLeader(topic) => disk_leader(r, topic),
        Ask::Peaks => r.findings.iter().find_map(|f| r.peak(f.topic))
            .map_or_else(|| say(1, "I haven’t recorded an active peak yet."), |f| highlight(guide, f)),
        Ask::Temperatures(chip) => temperatures(r, chip),
        Ask::Spikes => r.findings.iter().find(|f|matches!(f.pattern,Pattern::Burst{..}))
            .map_or_else(|| say(1, "No transfer bursts yet. I compare disk and network rates with up to a minute of earlier readings."), |f| highlight(guide, f)),
        Ask::Containers(_) | Ask::Earlier | Ask::Help | Ask::Unrecognized | Ask::Window => {
            unreachable!()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn answer(ask: Ask, report: &Report, containers: Option<&containers::Summary>) -> Speech {
        super::answer(&Guide::new(Skin::Night), ask, report, containers)
    }

    #[test]
    fn power_and_temperature_answers_distinguish_live_window_and_scope() {
        use crate::telemetry::Sample;
        let mut s = Sample::default();
        let mut journal = Journal::default();
        let start = Instant::now();
        for (i, temp, watts) in [(0, 47., 150.), (1, 69., 220.), (2, 55., 180.)] {
            s.power.cpu_temp_c = Some(temp);
            s.power.total_source = Some("LHM PSU output");
            s.power.total_watts = Some(watts);
            journal.push(start + Duration::from_secs(i), &s, i > 0);
        }
        let r = journal.report(900);
        let ask = |q| answer(parse(q).0, &r, None).text;
        let temperature = ask("CPU temperature");
        assert!(temperature.contains("55°C") && temperature.contains("69°C"));
        assert!(ask("total power").contains("180.0 W"));
        assert!(ask("average watts 15m").contains("200.0 W"));
        assert!(ask("PSU power").contains("DC output"));
        assert!(ask("energy 15m").contains("Wh"));
        s.power.total_watts = None;
        s.power.total_source = None;
        s.power.cpu_watts = Some(42.);
        journal.push(start + Duration::from_secs(3), &s, true);
        let r = journal.report(900);
        let latest = answer(parse("whole PC power").0, &r, None).text;
        assert!(latest.contains("CPU only") && latest.contains("no whole-PC meter"));
        assert!(
            answer(parse("power 15m").0, &r, None)
                .text
                .contains("200.0 W")
        );
    }

    #[test]
    fn recap_uses_a_sustained_run_and_separates_leaders_peaks_and_spikes() {
        use crate::telemetry::{Sample, host::ProcessSample};
        use std::time::{Duration, Instant};
        let mut s = Sample::default();
        s.host.cpu_valid = true;
        s.host.processes_valid = true;
        s.host.disk.valid = true;
        s.host.processes.push(ProcessSample {
            pid: 64,
            cpu_pct: 20.,
            name: "worker.exe".into(),
            disk_specific: true,
            rates_valid: true,
            write_bps: 1 << 20,
            ..Default::default()
        });
        let at = Instant::now();
        let mut journal = Journal::default();
        for i in 0..=1800 {
            s.host.cpu_pct = match i {
                300 => 98.,
                1..=600 => 90.,
                1741..=1800 => 51.,
                _ => 8.,
            };
            s.host.disk.write_bps = 1 << 20;
            s.host.processes[0].name = if i == 300 { "peak.exe" } else { "worker.exe" }.into();
            journal.push(at + Duration::from_secs(i), &s, i > 0);
        }
        let r = journal.report(1800);
        let recap = answer(Ask::Recap, &r, None);
        let mut voices = std::collections::HashSet::new();
        for guide in Skin::ALL.map(Guide::new) {
            let line = super::answer(&guide, Ask::Recap, &r, None);
            assert_eq!(line.focus, recap.focus);
            for snippet in ["80%", "10m 00s", "20m ago", "worker.exe"] {
                assert!(line.text.contains(snippet), "{}", line.text);
            }
            assert!(voices.insert(line.text));
            let peak = super::answer(&guide, Ask::Resource(Cpu), &r, None);
            assert!(peak.text.contains("peak.exe") && peak.text.contains("98"));
        }
        assert_eq!(recap.pose, 0);
        assert!(
            answer(Ask::Resource(Cpu), &r, None)
                .text
                .contains("peak.exe")
        );
        assert!(
            answer(Ask::Spikes, &r, None)
                .text
                .starts_with("No transfer bursts")
        );
        let disk = answer(Ask::DiskLeader(Write), &r, None).text;
        assert!(disk.contains("worker.exe") && disk.contains("only counted"));
    }

    #[test]
    fn a_time_byte_cannot_look_up_never_becomes_a_recap() {
        for question in [
            "what happened at 3pm",
            "what happened at 3 PM?",
            "cpu at 15:30",
            "why was it slow at 3:05pm",
            "what happened at 9",
            "what happened yesterday",
            "Which app used the most RAM this morning?",
            "recap last week",
            "gpu on Monday",
        ] {
            assert_eq!(parse(question), (Ask::Earlier, None), "{question}");
        }
        let reply = answer(Ask::Earlier, &Report::default(), None).text;
        assert!(reply.contains("last hour") && reply.contains("Report"));
        for question in [
            "what happened",
            "recap 30m",
            "cpu at 90%",
            "what happened in the last hour",
        ] {
            assert_ne!(parse(question).0, Ask::Earlier, "{question}");
        }
        assert!(!names_moment("fit 4 agents") && !names_moment("RAM ratio 16:9"));
    }

    #[test]
    fn times_require_a_unit_and_do_not_capture_percentages() {
        assert_eq!(parse("CPU at 60%"), (Ask::Resource(Cpu), None));
        assert_eq!(parse("recap for half an hour"), (Ask::Recap, Some(1800)));
        assert_eq!(parse("last quarter hour"), (Ask::Recap, Some(900)));
        assert_eq!(parse("CPU 5 minutes"), (Ask::Window, None));
        assert_eq!(parse("GPU 2h"), (Ask::Window, None));
        assert_eq!(parse("CPU reading"), (Ask::Resource(Cpu), None));
        assert_eq!(parse("GPU 3D usage"), (Ask::Resource(Gpu), None));
        assert_eq!(parse("any peak?"), (Ask::Peaks, None));
        assert_eq!(
            parse("GPU reading over the last thirty minutes"),
            (Ask::Resource(Gpu), Some(1800))
        );
        for text in [
            "last ten minutes",
            "last two hours",
            "what happened in the last minute?",
            "disk 3d",
        ] {
            assert_eq!(parse(text), (Ask::Window, None));
        }
    }
    #[test]
    fn questions_are_mapped_to_local_counters() {
        assert_eq!(
            parse("What happened in the last 30 minutes?"),
            (Ask::Recap, Some(1800))
        );
        assert_eq!(parse("GPU memory 1h"), (Ask::Resource(Vram), Some(3600)));
        assert_eq!(
            parse("Who was writing to disk?"),
            (Ask::DiskLeader(Write), None)
        );
        assert_eq!(parse("How much did RAM grow?"), (Ask::Change, None));
        assert_eq!(parse("Energy 15 min"), (Ask::Energy, Some(900)));
        assert_eq!(
            parse("How hot did the GPU get in the last hour?"),
            (Ask::Temperatures(Some(Gpu)), Some(3600))
        );
        assert_eq!(parse("cpu and gpu temps"), (Ask::Temperatures(None), None));
        assert_eq!(
            parse("peak CPU temperature"),
            (Ask::Temperatures(Some(Cpu)), None)
        );
        assert_eq!(parse("sing a song"), (Ask::Unrecognized, None));
    }
}

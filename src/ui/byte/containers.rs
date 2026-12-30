//! Current container answers are independent of the host activity journal.
//! Keep only short display strings for each engine, never IDs or images.
use super::{fmt, voice::clean_name};
use crate::containers::{Container, Engine};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Subject {
    Running,
    Cpu,
    Memory,
    Read,
    Write,
    Disk,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scope {
    All,
    Wsl,
    Windows,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Question {
    subject: Subject,
    scope: Scope,
    history: bool,
}

pub(super) fn parse(words: &[&str]) -> Option<Question> {
    let has = |terms: &[&str]| words.iter().any(|word| terms.contains(word));
    let wsl = has(&["wsl", "wsl2"]);
    if !wsl && !has(&["docker", "container", "containers", "containerd"]) {
        return None;
    }
    let scope = match (wsl, has(&["windows"])) {
        (true, false) => Scope::Wsl,
        (false, true) => Scope::Windows,
        _ => Scope::All,
    };
    let history = has(&[
        "last",
        "earlier",
        "past",
        "before",
        "since",
        "today",
        "yesterday",
        "ago",
        "history",
        "historical",
        "trend",
        "average",
        "avg",
        "peak",
        "peaks",
        "spikes",
        "was",
        "were",
        "wrote",
    ]) || words.iter().any(|word| {
        let suffix = word.trim_start_matches(|c: char| c.is_ascii_digit());
        matches!(
            suffix,
            "second"
                | "seconds"
                | "secs"
                | "min"
                | "mins"
                | "minute"
                | "minutes"
                | "hr"
                | "hrs"
                | "hour"
                | "hours"
                | "day"
                | "days"
        ) || (suffix.len() < word.len() && matches!(suffix, "s" | "m" | "h" | "d"))
    });
    let read = has(&["read", "reads", "reading", "reader"]);
    let write = has(&["write", "writes", "writing", "written", "wrote", "writer"]);
    let subject = if has(&[
        "gpu",
        "vram",
        "graphics",
        "network",
        "download",
        "upload",
        "traffic",
        "power",
        "energy",
        "watts",
        "temperature",
        "temperatures",
        "temp",
        "temps",
        "hot",
        "thermals",
    ]) {
        Subject::Unsupported
    } else if has(&["ram", "memory", "mem"]) {
        Subject::Memory
    } else if has(&["cpu", "processor", "core", "cores"]) {
        Subject::Cpu
    } else if read && write {
        Subject::Disk
    } else if write {
        Subject::Write
    } else if read {
        Subject::Read
    } else if has(&["disk", "io", "storage"]) || words.windows(2).any(|w| w == ["i", "o"]) {
        Subject::Disk
    } else if has(&["load", "busiest"]) {
        Subject::Cpu
    } else {
        Subject::Running
    };
    Some(Question {
        subject,
        scope,
        history,
    })
}

pub(super) struct Summary(Vec<Source>);

struct Source {
    label: String,
    scope: Scope,
    running: String,
    readings: Option<Readings>,
}

struct Readings {
    cpu: String,
    memory: String,
    read: String,
    write: String,
}

impl Summary {
    pub(super) fn new(engines: &[Engine]) -> Self {
        Self(engines.iter().map(Source::new).collect())
    }
}

impl Source {
    fn new(engine: &Engine) -> Self {
        let rows = &engine.rows;
        let scope = if engine.name.starts_with("WSL · ") || engine.name == "WSL" {
            Scope::Wsl
        } else if engine.name.starts_with("Windows · ") {
            Scope::Windows
        } else {
            // Docker Desktop can run either type. Anonymized environments
            // also have no OS label, so never infer a CPU scale for them.
            Scope::All
        };
        let label = clean_name(
            engine
                .name
                .strip_suffix(" · Docker")
                .unwrap_or(&engine.name),
        );
        let running = match rows.as_slice() {
            [] if engine.status.is_some() => "Engine unavailable.".to_owned(),
            [] => "No running containers.".to_owned(),
            [only] => format!("1 container running ({}).", clean_name(&only.name)),
            [first, second, ..] => {
                let others = if rows.len() > 2 {
                    format!(" and {} more", rows.len() - 2)
                } else {
                    String::new()
                };
                format!(
                    "{} containers running ({}, {}{others}).",
                    rows.len(),
                    clean_name(&first.name),
                    clean_name(&second.name)
                )
            }
        };
        let readings = (!rows.is_empty()).then(|| Readings {
            cpu: leader(
                rows,
                "CPU",
                |r| r.cpu_pct.filter(|p| p.is_finite() && *p >= 0.),
                |v| match scope {
                    Scope::Wsl => format!("{v:.1}% (100% = 1 vCPU)"),
                    Scope::Windows => format!("{v:.1}% of machine capacity"),
                    Scope::All => format!("{v:.1}% in Docker stats"),
                },
            ),
            memory: leader(rows, "RAM", |r| r.memory, fmt::sized),
            read: leader(rows, "disk reads", |r| r.read, fmt::rate),
            write: leader(rows, "disk writes", |r| r.write, fmt::rate),
        });
        Self {
            label,
            scope,
            running,
            readings,
        }
    }

    fn describe(&self, subject: Subject) -> String {
        let text = match (&self.readings, subject) {
            (Some(r), Subject::Cpu) => &r.cpu,
            (Some(r), Subject::Memory) => &r.memory,
            (Some(r), Subject::Read) => &r.read,
            (Some(r), Subject::Write) => &r.write,
            (Some(r), Subject::Disk) => return format!("{} · {} {}", self.label, r.read, r.write),
            _ => &self.running,
        };
        format!("{} · {text}", self.label)
    }
}

fn leader<T: Copy + Default + PartialOrd>(
    rows: &[Container],
    metric: &str,
    read: impl Fn(&Container) -> Option<T>,
    format: impl Fn(T) -> String,
) -> String {
    let mut measured = 0;
    let mut best = None;
    for row in rows {
        if let Some(value) = read(row) {
            measured += 1;
            if best.is_none_or(|(_, v)| value > v) {
                best = Some((&row.name, value));
            }
        }
    }
    let Some((name, value)) = best else {
        return format!("No reading for {metric} yet.");
    };
    let partial = if measured == rows.len() {
        String::new()
    } else {
        format!(" ({measured}/{} measured)", rows.len())
    };
    if value == T::default() {
        return format!("I measured {} for {metric}{partial}.", format(value));
    }
    format!(
        "{} leads {metric} at {}{partial}.",
        clean_name(name),
        format(value)
    )
}

impl Question {
    pub(super) fn answer(self, snapshot: Option<&Summary>) -> String {
        let history = if self.history {
            "I only keep the latest container snapshot. "
        } else {
            ""
        };
        let Some(snapshot) = snapshot else {
            return format!("{history}Open Containers with C to check Docker and WSL.");
        };
        if self.subject == Subject::Unsupported {
            return format!("{history}Container readings cover CPU, memory and disk rates.");
        }
        let lines: Vec<_> = snapshot
            .0
            .iter()
            .filter(|source| self.scope == Scope::All || self.scope == source.scope)
            .map(|source| source.describe(self.subject))
            .collect();
        if lines.is_empty() {
            let which = match self.scope {
                Scope::Wsl => "WSL",
                Scope::Windows => "Windows",
                Scope::All => "Docker",
            };
            return format!("{history}I have no {which} engine readings from the latest check.");
        }
        format!("{history}{}", lines.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Byte,
        voice::{self, Ask},
    };
    use super::*;
    use crate::insights::Report;
    use eframe::egui::Context;

    fn engines() -> [Engine; 2] {
        [
            Engine {
                name: "WSL · Sandbox · Docker".into(),
                rows: vec![
                    Container {
                        name: "renderer".into(),
                        id: "unused-id".into(),
                        image: "unused-image".into(),
                        cpu_pct: Some(146.5),
                        memory: Some(42 << 20),
                        read: Some(512),
                        write: Some(3 << 20),
                        ..Default::default()
                    },
                    Container {
                        name: "indexer".into(),
                        cpu_pct: Some(14.),
                        memory: Some(2 << 30),
                        read: Some(8 << 20),
                        write: Some(2048),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            Engine {
                name: "Windows · Docker".into(),
                rows: vec![Container {
                    name: "native".into(),
                    cpu_pct: Some(52.5),
                    read: Some(0),
                    ..Default::default()
                }],
                ..Default::default()
            },
        ]
    }

    fn answer(question: &str, summary: &Summary) -> String {
        let (ask, span) = voice::parse(question);
        assert_eq!(span, None);
        assert!(matches!(ask, Ask::Containers(_)));
        voice::answer(
            &super::super::Guide::new(crate::ui::Skin::Night),
            ask,
            &Report::default(),
            Some(summary),
        )
        .text
    }

    #[test]
    fn container_intent_precedes_windows_and_never_depends_on_host_coverage() {
        let snapshot = Summary::new(&engines());
        let list = answer("What containers are running?", &snapshot);
        assert!(list.contains("2 containers running") && list.contains("Sandbox"));
        assert!(list.contains("native") && !list.contains("unused-"));
        for (input, leader, measurement) in [
            (
                "Which container uses the most memory?",
                "indexer",
                "2.00 GiB",
            ),
            ("Which container writes the most?", "renderer", "3.0 MiB/s"),
            ("Docker disk reads", "indexer", "8.0 MiB/s"),
            ("WSL2 CPU", "renderer", "146.5%"),
        ] {
            let reply = answer(input, &snapshot);
            assert!(
                reply.contains(leader) && reply.contains(measurement),
                "{reply}"
            );
        }
        let both = answer("WSL container I/O", &snapshot);
        assert!(both.contains("disk reads") && both.contains("disk writes"));
        for input in [
            "Docker 30m",
            "containers last 10 minutes",
            "WSL CPU 2h",
            "Docker RAM yesterday",
        ] {
            assert!(answer(input, &snapshot).contains("latest container snapshot"));
        }
        for input in ["GPU in Docker", "WSL temperature", "container energy"] {
            assert!(answer(input, &snapshot).contains("Container readings cover"));
        }
        assert_eq!(voice::parse("Docker help"), (Ask::Help, None));
    }

    #[test]
    fn cpu_scope_is_per_engine_and_unknown_origins_keep_the_docker_scale() {
        let mut sources = engines();
        let summary = Summary::new(&sources);
        let all = answer("Which container leads CPU?", &summary);
        assert!(
            all.contains("146.5% (100% = 1 vCPU)") && all.contains("52.5% of machine capacity")
        );
        assert!(!answer("WSL CPU", &summary).contains("native"));
        assert!(!answer("Windows container CPU", &summary).contains("renderer"));
        sources[1].name = "Environment 01".into();
        sources[1].rows[0].name = "Container 01".into();
        let redacted = answer("Docker CPU", &Summary::new(&sources[1..]));
        assert!(redacted.contains("Container 01") && redacted.contains("Docker stats"));
        assert!(!redacted.contains("native") && !redacted.contains("vCPU"));
    }

    #[test]
    fn zero_partial_missing_and_failed_are_distinct() {
        let mut sources = engines();
        sources[0].rows[0].cpu_pct = Some(f32::NAN);
        let summary = Summary::new(&sources);
        let partial = answer("WSL CPU", &summary);
        assert!(partial.contains("indexer") && partial.contains("1/2 measured"));
        assert!(answer("Windows Docker reads", &summary).contains("0 B/s"));
        assert!(answer("Windows Docker writes", &summary).contains("No reading"));
        sources[1].rows.clear();
        sources[1].status = Some("Unavailable".into());
        let failed = answer("Windows containers", &Summary::new(&sources));
        assert!(failed.contains("Engine unavailable"));
        assert!(!failed.contains("No running"));
    }

    #[test]
    fn snapshot_answers_refresh_only_with_the_table_and_clear_on_close() {
        use crate::telemetry::{Sample, host::ProcessSample};
        use std::time::{Duration, Instant};
        let mut source = engines();
        let ctx = Context::default();
        let mut byte = Byte::new(&ctx, true, 900);
        let mut sample = Sample::default();
        sample.host.processes_valid = true;
        sample.host.disk.valid = true;
        sample.host.disk.write_bps = 1024;
        sample.host.processes.push(ProcessSample {
            name: "host-worker.exe".into(),
            pid: 1,
            disk_specific: true,
            rates_valid: true,
            write_bps: 1024,
            ..Default::default()
        });
        let now = Instant::now();
        for i in 0..=3 {
            byte.journal
                .push(now + Duration::from_secs(i), &sample, i > 0);
        }
        byte.refresh();
        byte.draft = "Who was writing?".into();
        byte.ask();
        assert!(byte.speech.text.contains("host-worker.exe"));
        byte.draft = "Which container writes the most in the last 30m?".into();
        byte.ask();
        assert_eq!(byte.window, 900);
        assert!(byte.speech.text.contains("Open Containers"));
        byte.set_containers(Some(&source));
        assert!(byte.speech.text.contains("renderer"));
        byte.journal
            .push(now + Duration::from_secs(4), &sample, true);
        byte.refresh();
        assert!(byte.speech.text.contains("renderer") && !byte.speech.text.contains("host-worker"));
        source[0].rows[0].write = Some(0);
        byte.set_containers(Some(&source));
        assert!(byte.speech.text.contains("indexer") && !byte.speech.text.contains("renderer"));
        byte.set_containers(None);
        assert!(
            byte.speech.text.contains("Open Containers") && !byte.speech.text.contains("indexer")
        );
    }

    #[test]
    fn paused_answers_fit_the_narrow_panel_and_use_the_held_snapshot() {
        use eframe::egui::{Pos2, RawInput, Rect, Shape, vec2};
        let ctx = Context::default();
        crate::ui::Skin::Night.install(&ctx);
        let mut byte = Byte::new(&ctx, true, 900);
        byte.set_containers(Some(&engines()));
        byte.draft = "Container CPU last 30m".into();
        byte.ask();
        let area = Rect::from_min_size(Pos2::ZERO, vec2(286., 560.));
        let mut output = ctx.run_ui(
            RawInput {
                screen_rect: Some(area),
                ..Default::default()
            },
            |ui| {
                byte.draw(ui, area, false, true);
            },
        );
        output.textures_delta.clear();
        let answer = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text().starts_with("At pause • ") => Some(text),
                _ => None,
            })
            .expect("the held snapshot should be marked as paused");
        assert!(answer.galley.size().y <= 58.);
        assert!(answer.galley.text().contains("renderer"));
        assert_eq!(byte.window, 900);
    }
}

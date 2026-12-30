//! Small local intent matcher. Only explicit requests start a read. At most
//! one read and one replacement request are kept while a user changes topic.
use super::{Byte, Conversation, Question};
use crate::archive::{
    analysis::{self, Detail, Kind, Report},
    cli::{
        Profile,
        findings::{self, Workload},
        jobs,
    },
};
use eframe::egui::Context;
use std::sync::mpsc;

#[derive(Debug, PartialEq, Eq)]
enum Topic {
    Recap,
    CpuJump,
    DiskPeak,
    Apps,
    App(String),
    Memory,
    Efficiency,
}

#[derive(Debug, PartialEq, Eq)]
enum Request {
    Saved(Topic, usize),
    LiveApp(String),
    Board(Option<String>),
    Place(Workload),
    Yesterday(String),
    Hint(&'static str),
}

pub(in crate::ui::byte) fn span(words: &[&str]) -> Result<Option<usize>, ()> {
    let mut minutes = None;
    for (i, word) in words.iter().enumerate() {
        let n = word.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 {
            continue;
        }
        let unit = if n == word.len() {
            words.get(i + 1).copied().unwrap_or_default()
        } else {
            &word[n..]
        };
        let factor = match unit {
            "m" | "min" | "mins" | "minute" | "minutes" => 1,
            "h" | "hr" | "hrs" | "hour" | "hours" => 60,
            "d" | "day" | "days" => 1440,
            "w" | "week" | "weeks" => 10080,
            "s" | "sec" | "seconds" => return Err(()),
            _ => continue,
        };
        let amount = word[..n]
            .parse::<usize>()
            .unwrap_or(0)
            .saturating_mul(factor);
        if !(1..=10080).contains(&amount) || minutes.is_some() {
            return Err(());
        }
        minutes = Some(amount);
    }
    Ok(minutes.or_else(|| {
        if words.contains(&"week") {
            Some(10080)
        } else if words.contains(&"day") {
            Some(1440)
        } else if words.contains(&"hour") {
            Some(60)
        } else {
            None
        }
    }))
}

fn parse(text: &str) -> Option<Request> {
    let lower = text.trim().to_lowercase();
    let normalized = lower.replace("i/o", "io");
    let words = normalized
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    let has = |choices: &[&str]| words.iter().any(|w| choices.contains(w));
    if has(&["help", "commands", "examples", "temperature", "gpu"]) {
        return None;
    }
    let question = lower.trim_end_matches('?').trim();
    if matches!(
        question,
        "agent board"
            | "board"
            | "agents"
            | "jobs"
            | "who started what"
            | "active jobs"
            | "agent jobs"
            | "who is running jobs"
    ) {
        return Some(Request::Board(None));
    }
    if let Some(process) = question
        .strip_prefix("who started ")
        .or_else(|| question.strip_prefix("who launched "))
    {
        return Some(Request::Board(Some(process.trim().to_owned())));
    }
    if has(&["yesterday"]) {
        return Some(Request::Yesterday(lower));
    }
    if super::super::voice::names_moment(text) {
        return Some(Request::Hint(
            "I can’t look up a clock time or day here. Try recap 6h, or open Report to pick a moment.",
        ));
    }
    if let Some(p) = Profile::ALL.into_iter().find(|p| lower.contains(p.name())) {
        return Some(Request::Place(Workload::Profile(p)));
    }
    if let Some(i) = words.iter().position(|w| matches!(*w, "agent" | "agents")) {
        let count = match i.checked_sub(1).and_then(|j| words.get(j)).copied() {
            Some("a" | "an" | "one" | "another") => Some(1),
            Some("two") => Some(2),
            Some("three") => Some(3),
            Some("four") => Some(4),
            Some(value) => value.parse::<u16>().ok().filter(|n| *n > 0),
            _ => None,
        };
        return Some(match count {
            Some(n) => Request::Place(Workload::Agents(n)),
            None => Request::Hint(
                "Ask where to run 4 agents. I assume one spare core and 2 GiB of RAM per agent.",
            ),
        });
    }
    let Ok(window) = span(&words) else {
        return Some(Request::Hint(
            "Choose one history interval between 1m and 7d. Try recap 30m or apps 1h.",
        ));
    };
    let jump = has(&[
        "anomalies",
        "anomaly",
        "jump",
        "jumps",
        "unexpected",
        "unexpectedly",
        "unusual",
        "unusually",
        "spike",
        "spikes",
    ]);
    let historical =
        window.is_some() || jump || has(&["peak", "peaks", "peaked", "burst", "bursts", "busiest"]);
    let topic = if has(&["network", "traffic", "upload", "download"]) {
        return historical.then_some(Request::Hint(
            "Open Report to inspect saved network traffic. Ask “network” here for live rates.",
        ));
    } else if has(&[
        "efficiency",
        "efficient",
        "efficiently",
        "utilization",
        "utilisation",
    ]) {
        Topic::Efficiency
    } else if has(&["disk", "io"]) && historical {
        Topic::DiskPeak
    } else if has(&["memory", "ram", "apps", "applications"])
        && has(&["growing", "grew", "growth", "leak", "leaks", "rising"])
    {
        Topic::Memory
    } else if has(&["memory", "ram"]) && historical {
        return Some(Request::Hint(
            "Open Report to inspect saved RAM availability. Ask “RAM” here for live readings.",
        ));
    } else if jump {
        Topic::CpuJump
    } else if let Some(app) = lower
        .strip_prefix("cpu for ")
        .or_else(|| lower.strip_prefix("app "))
    {
        Topic::App(app.trim().to_owned())
    } else if let Some((_, after)) = lower.split_once("cpu is ")
        && let Some((name, _)) = after
            .split_once(" consuming")
            .or_else(|| after.split_once(" using"))
    {
        Topic::App(name.trim().into())
    } else if let Some(name) = words
        .iter()
        .find(|w| matches!(**w, "python" | "codex" | "claude"))
    {
        Topic::App(name.to_string())
    } else if has(&["apps", "processes", "leaders", "applications"]) && window.is_some() {
        Topic::Apps
    } else if has(&["away", "happened", "history", "report"])
        || window.is_some()
            && (has(&[
                "recap", "briefing", "replay", "load", "cpu", "summary", "swarm", "status",
            ]) || lower == "last hour")
    {
        Topic::Recap
    } else {
        return None;
    };
    if let Topic::App(name) = &topic
        && window.is_none()
        && (has(&["now", "consuming", "using", "currently"])
            || question.ends_with(" at the moment"))
    {
        let name = name.trim_end_matches('?').trim();
        let current = [" right now", " now", " currently", " at the moment"]
            .into_iter()
            .find_map(|suffix| name.strip_suffix(suffix))
            .unwrap_or(name);
        return Some(Request::LiveApp(current.trim().into()));
    }
    let minutes = window.unwrap_or(if topic == Topic::Efficiency {
        10080
    } else {
        60
    });
    Some(Request::Saved(topic, minutes))
}

fn matches_app(name: &str, exact: impl Fn(&str) -> bool) -> bool {
    let name = name.to_lowercase();
    let stem = name.strip_suffix(".exe").unwrap_or(&name);
    exact(&name)
        || (stem != name && exact(stem))
        || (exact("python")
            && stem
                .strip_prefix("python")
                .is_some_and(|suffix| suffix.bytes().all(|c| c.is_ascii_digit() || c == b'.')))
}

fn app_answer(r: &Report, query: &str) -> String {
    // Percentages have different host denominators and different sampling
    // instants. Never add them as if they were a simultaneous Swarm share.
    let query = query.trim_end_matches('?');
    let matched = r.apps.iter().filter(|a| {
        matches_app(&a.name, |name| {
            query == name
                || query
                    .strip_prefix(name)
                    .and_then(|s| s.strip_prefix(' '))
                    .is_some_and(|period| {
                        let words = period
                            .strip_prefix("last ")
                            .unwrap_or(period)
                            .split_whitespace()
                            .collect::<Vec<_>>();
                        if words.len() > 2
                            || (words.len() == 2 && words[0].parse::<usize>().is_err())
                        {
                            return false;
                        }
                        matches!(span(&words), Ok(Some(_)))
                    })
        })
    });
    let mut hosts = std::collections::BTreeSet::new();
    let peak = matched
        .flat_map(|a| a.hosts.iter().map(move |h| (&a.name, h)))
        .inspect(|(_, h)| {
            hosts.insert(h.id);
        })
        .max_by(|a, b| a.1.mean_pct_when_seen.total_cmp(&b.1.mean_pct_when_seen));
    let Some((app, h)) = peak else {
        return "No match among the eight most frequent saved leaders. A quiet or brief job can be missed.".into();
    };
    let name = r
        .hosts
        .iter()
        .find(|host| host.id == h.id)
        .map_or("one host", |host| &host.name);
    format!(
        "{} · {} host{} matched. {app} averaged {:.1}% of {name} CPU when listed, the highest mean. Swarm total unknown.",
        findings::duration(r.minutes),
        hosts.len(),
        if hosts.len() == 1 { "" } else { "s" },
        h.mean_pct_when_seen
    )
}

fn answer(topic: &Topic, r: &Report) -> String {
    if r.hosts.is_empty() {
        return "No saved Swarm readings in that window. Check Settings → History or try a longer interval.".into();
    }
    match topic {
        Topic::Recap => findings::recap(r),
        Topic::Efficiency => findings::efficiency(r),
        Topic::CpuJump => findings::strongest(r, Kind::CpuJump, true),
        Topic::DiskPeak => findings::strongest(r, Kind::DiskPeak, true),
        Topic::Apps => findings::apps(r),
        Topic::App(name) => app_answer(r, name),
        Topic::Memory => {
            let biggest = r
                .apps
                .iter()
                .flat_map(|a| {
                    a.hosts.iter().filter_map(move |host| {
                        host.memory_comparison
                            .as_ref()
                            .map(|m| (&a.name, host.id, m))
                    })
                })
                .max_by_key(|(_, _, m)| {
                    m.second_mean_peak_bytes
                        .saturating_sub(m.first_mean_peak_bytes)
                });
            let Some((app, id, m)) = biggest else {
                return "I need a saved CPU leader with RAM readings in at least 3 minutes in each half of the window on the same host.".into();
            };
            if m.second_mean_peak_bytes <= m.first_mean_peak_bytes {
                return "No increase in average minute peaks among comparable sampled leaders. I can’t track individual PIDs here.".into();
            }
            let name = r
                .hosts
                .iter()
                .find(|h| h.id == id)
                .map_or("one host", |h| h.name.as_str());
            format!(
                "{} · {app} on {name}. Average sampled RAM peaks rose from {:.1} to {:.1} MiB across the two halves. A leak is unproven.",
                findings::duration(r.minutes),
                m.first_mean_peak_bytes as f64 / 1_048_576.,
                m.second_mean_peak_bytes as f64 / 1_048_576.
            )
        }
    }
}

fn board_answer(rows: &[serde_json::Value], process: Option<&str>) -> String {
    let Some(query) = process else {
        let count = |state: &str| rows.iter().filter(|r| r["state"] == state).count();
        if rows.is_empty() {
            return "No recent agent declarations. Jobs can run without checking in.".into();
        }
        return format!(
            "Agent board · {} started, {} reserved, {} unconfirmed, {} finished. Open Agents for tasks and sessions. Unconfirmed jobs may still be running.",
            count("started"),
            count("reserved"),
            count("unconfirmed"),
            count("finished")
        );
    };
    let mut matches = rows
        .iter()
        .filter(|r| {
            let Some(process) = r["process"].as_str() else {
                return false;
            };
            // Match the entire process first. A name may itself contain " on ".
            matches_app(process, |name| {
                query == name
                    || query
                        .strip_prefix(name)
                        .and_then(|tail| tail.strip_prefix(" on "))
                        .is_some_and(|host| {
                            r["host"].as_str().is_some_and(|h| h.to_lowercase() == host)
                        })
            })
        })
        .collect::<Vec<_>>();
    // Finished rows are useful when asking after the fact. Don't let an
    // earlier run obscure a current declaration or an unconfirmed process.
    if matches.iter().any(|r| r["state"] != "finished") {
        matches.retain(|r| r["state"] != "finished");
    }
    let Some(row) = matches.first() else {
        return "No matching process was declared on the agent board. I can’t infer who owns a sampled process.".into();
    };
    let count = matches.len();
    if count > 1 {
        return format!(
            "{count} matching declarations. Open Agents to compare host, session, task and PID. A process name alone can’t identify the job."
        );
    }
    let label = |v: &serde_json::Value| {
        let text = v.as_str().unwrap_or("unknown");
        if text.chars().count() > 22 {
            format!("{}…", text.chars().take(21).collect::<String>())
        } else {
            text.to_owned()
        }
    };
    format!(
        "{} reported {} on {} · {}. Session {}. Open Agents for the task and reason.",
        label(&row["job"]["agent"]),
        label(&row["process"]),
        label(&row["host"]),
        label(&row["state"]),
        label(&row["job"]["session"])
    )
}

fn read(request: Request) -> String {
    match request {
        Request::Saved(topic, minutes) => {
            let detail = match topic {
                Topic::Recap | Topic::Efficiency => Detail::Load,
                _ => Detail::WithApps,
            };
            match analysis::read(minutes, analysis::DEFAULT_NEED, detail, false) {
                Ok(r) => answer(&topic, &r),
                Err(e) => e.into(),
            }
        }
        Request::Place(target) => findings::place(target),
        Request::Board(process) => match jobs::read_board(false) {
            Ok(rows) => board_answer(&rows, process.as_deref()),
            Err(e) => e.into(),
        },
        Request::LiveApp(_) => "Live process questions need a current Swarm dashboard.".into(),
        Request::Yesterday(question) => findings::yesterday(&question),
        Request::Hint(text) => text.into(),
    }
}

#[derive(Default)]
pub(super) struct Lookup {
    pub(super) text: String,
    pub(super) shortcut: Option<&'static str>,
    queued: Option<Request>,
    running: Option<mpsc::Receiver<String>>,
}

impl Lookup {
    // Keep only the name of the active query. Read existing process samples
    // on the first frame after submission and on each new Swarm revision.
    pub(super) fn live(&self) -> bool {
        matches!(self.queued, Some(Request::LiveApp(_)))
    }

    pub(super) fn refresh_live(
        &mut self,
        view: &crate::ui::swarm::View,
        private: bool,
        expected: usize,
    ) {
        let Some(Request::LiveApp(name)) = &self.queued else {
            return;
        };
        let (share, hosts) = view.byte_app_share(private, |s| matches_app(s, |n| n == name));
        let summary = match share {
            Some(share) => format!(
                "{} · {share:.1}% of reporting Swarm CPU in the latest samples.",
                name.chars().take(32).collect::<String>()
            ),
            None if hosts > 0 => {
                "No current match among sampled CPU leaders. The app may still be running.".into()
            }
            None => {
                self.text = "No live leaders. Keep Swarm visible beside the guide in a wider window and resume sampling, or ask for saved samples with “CPU for Python 1h”.".into();
                return;
            }
        };
        self.text = format!(
            "{summary} Top five per host · {hosts}/{expected} hosts sampled. Other processes can be missed."
        );
    }

    fn poll(&mut self, ctx: &Context) {
        if self.live() {
            return;
        }
        if let Some(rx) = &self.running {
            let result = match rx.try_recv() {
                Ok(text) => text,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => "The history query stopped. Try again.".into(),
            };
            self.running = None;
            if self.queued.is_none() {
                self.text = result;
            }
        }
        let Some(request) = self.queued.take() else {
            return;
        };
        if let Request::Hint(hint) = request {
            self.text = hint.into();
            return;
        }
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        match std::thread::Builder::new()
            .name("Guide history".into())
            .spawn(move || {
                let _ = tx.send(read(request));
                wake.request_repaint();
            }) {
            Ok(_) => self.running = Some(rx),
            Err(_) => self.text = "Could not start the history reader.".into(),
        }
    }
}

impl Byte {
    pub(in crate::ui::byte) fn ask_swarm(&mut self) {
        let draft = std::mem::take(&mut self.draft);
        let question = if let Some(request) = parse(&draft)
            && let Some(state) = self.swarm.as_mut()
        {
            if self.archive_enabled {
                state.lookup.shortcut = super::SHORTCUTS.into_iter().find(|label| *label == draft);
                state.lookup.queued = Some(request);
                state.lookup.text = if state.lookup.live() {
                    String::new()
                } else {
                    "Checking saved Swarm activity…".into()
                };
            } else {
                state.lookup = Lookup::default();
                state.lookup.text =
                    "These questions are unavailable while capturing or clearing history.".into();
            }
            Question::History
        } else {
            Question::parse(&draft)
        };
        self.speak(Conversation::Swarm(question));
    }

    pub(in crate::ui::byte) fn poll_archive(&mut self, ctx: &Context) {
        if self.talk != Conversation::Swarm(Question::History) || !self.archive_enabled {
            return;
        }
        if let Some(state) = &mut self.swarm {
            let lookup = &mut state.lookup;
            if lookup.queued.is_some() || lookup.running.is_some() {
                lookup.poll(ctx);
                if self.speech.text != lookup.text {
                    self.speak(self.talk);
                }
            }
        }
    }

    pub(in crate::ui) fn archive_visible(&self) -> bool {
        self.swarm.is_some()
            && (!self.draft.is_empty() || self.talk == Conversation::Swarm(Question::History))
    }

    pub(in crate::ui) fn forget_archive(&mut self) {
        if let Some(state) = self.swarm.as_mut() {
            self.draft.clear();
            state.lookup = Lookup::default();
            if self.talk == Conversation::Swarm(Question::History) {
                self.speak(Conversation::Auto);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::analysis::{App, AppHost, Host};

    #[test]
    fn prompts_route_explicit_history_requests_without_stealing_live_questions() {
        for (prompt, topic, minutes) in [
            ("What happened while I was away?", Topic::Recap, 60),
            ("Last hour", Topic::Recap, 60),
            ("recap 30m", Topic::Recap, 30),
            ("briefing 15m", Topic::Recap, 15),
            ("replay 1h", Topic::Recap, 60),
            ("summary 30m", Topic::Recap, 30),
            ("status 15m", Topic::Recap, 15),
            ("Which machine is unexpectedly busy?", Topic::CpuJump, 60),
            ("CPU jumps", Topic::CpuJump, 60),
            ("CPU spikes", Topic::CpuJump, 60),
            ("disk spikes", Topic::DiskPeak, 60),
            ("I/O spike", Topic::DiskPeak, 60),
            ("Peak I/O 24h", Topic::DiskPeak, 1440),
            (
                "What was running when disk activity peaked?",
                Topic::DiskPeak,
                60,
            ),
            ("CPU for Python", Topic::App("python".into()), 60),
            (
                "How much CPU is Python using in the last 2h?",
                Topic::App("python".into()),
                120,
            ),
            (
                "Which applications have been growing in memory?",
                Topic::Memory,
                60,
            ),
            (
                "How efficiently did I use my Swarm this week?",
                Topic::Efficiency,
                10080,
            ),
            ("apps 2 hours", Topic::Apps, 120),
        ] {
            assert_eq!(
                parse(prompt),
                Some(Request::Saved(topic, minutes)),
                "{prompt}"
            );
        }
        for prompt in [
            "4 agents",
            "Fit 4 agents",
            "Where should I run another four agents?",
        ] {
            assert_eq!(parse(prompt), Some(Request::Place(Workload::Agents(4))));
        }
        for prompt in [
            "How much CPU is Python consuming across my entire Swarm?",
            "CPU for Python now?",
            "CPU for Python right now?",
            "CPU for Python currently",
            "CPU for Python at the moment?",
        ] {
            assert_eq!(parse(prompt), Some(Request::LiveApp("python".into())));
        }
        assert_eq!(parse("Agent board"), Some(Request::Board(None)));
        assert_eq!(
            parse("Who started python?"),
            Some(Request::Board(Some("python".into())))
        );
        assert!(matches!(
            parse("Was ComputePC faster or busier yesterday?"),
            Some(Request::Yesterday(_))
        ));
        assert_eq!(
            parse("Where to run rust-build?"),
            Some(Request::Place(Workload::Profile(Profile::RustBuild)))
        );
        for prompt in ["9d recap", "0m recap", "30s CPU", "apps 24h 2d", "0 agents"] {
            assert!(matches!(parse(prompt), Some(Request::Hint(_))), "{prompt}");
        }
        for prompt in ["RAM spike", "memory spikes 24h", "unexpected memory jump"] {
            assert!(
                matches!(parse(prompt), Some(Request::Hint(s)) if s.contains("RAM")),
                "{prompt}"
            );
        }
        for prompt in [
            "recap",
            "status",
            "headroom",
            "changes",
            "temperature 30m",
            "RAM pressure",
            "processes",
            "network",
        ] {
            assert_eq!(parse(prompt), None, "{prompt}");
        }
    }

    #[test]
    fn python_matches_retained_variants_and_never_adds_host_percentages() {
        let mut r = Report {
            minutes: 60,
            ..Report::default()
        };
        for (id, name, app, mean) in [(1, "Studio", "Python", 25.), (2, "PC", "python3.12", 55.)] {
            r.hosts.push(Host {
                id,
                name: name.into(),
                ..Host::default()
            });
            r.apps.push(App {
                name: app.into(),
                appearances: 2,
                hosts: vec![AppHost {
                    id,
                    mean_pct_when_seen: mean,
                    ..AppHost::default()
                }],
            });
        }
        let reply = app_answer(&r, "python");
        assert!(
            reply.contains("2 hosts") && reply.contains("55.0%") && reply.contains("PC"),
            "{reply}"
        );
        assert!(!reply.contains("80.0%"));
        assert!(app_answer(&r, "absent").contains("No match"));
    }

    #[test]
    fn newest_query_supersedes_a_slow_answer() {
        let ctx = Context::default();
        let (tx, rx) = mpsc::channel();
        let mut lookup = Lookup {
            text: "pending".into(),
            queued: Some(Request::Hint("second")),
            running: Some(rx),
            ..Lookup::default()
        };
        lookup.poll(&ctx);
        assert_eq!(lookup.text, "pending");
        tx.send("first".into()).unwrap();
        lookup.poll(&ctx);
        assert_eq!(lookup.text, "second");
        assert!(lookup.running.is_none() && lookup.queued.is_none());
    }

    #[test]
    fn only_declarations_can_answer_who_started_a_process() {
        use serde_json::json;
        let record = json!({"job":{"agent":"Ada","session":"build-47","task":"private task"},
            "process":"Python3.12.exe","host":"Build","state":"unconfirmed"});
        let rows = [record.clone()];
        assert!(board_answer(&[], None).contains("No recent"));
        assert!(board_answer(&rows, None).contains("1 unconfirmed"));
        assert!(board_answer(&rows, Some("cargo")).contains("No matching"));
        let answer = board_answer(&rows, Some("python"));
        assert!(
            answer.contains("Ada reported")
                && answer.contains("unconfirmed")
                && answer.contains("build-47")
        );
        assert!(!answer.contains("private task"));
        let old = json!({"job":{"agent":"Milo","session":"build-46"},
            "process":"python","host":"Build","state":"finished"});
        assert!(board_answer(std::slice::from_ref(&old), Some("python")).contains("Milo reported"));
        assert_eq!(board_answer(&[old, record.clone()], Some("python")), answer);
        let mut other = record.clone();
        other["host"] = json!("Design Studio");
        other["job"]["agent"] = json!("Kai");
        let two = [record, other];
        assert!(board_answer(&two, Some("python on design studio")).contains("Kai reported"));
        assert!(board_answer(&two, Some("python on missing")).contains("No matching"));
        let duplicate = board_answer(&two, Some("python"));
        assert!(duplicate.contains("2 matching declarations") && !duplicate.contains("Ada"));
    }
}

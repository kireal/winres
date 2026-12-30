//! Live answers come from the dashboard's aligned frame. Explicit history
//! questions run separately on a local reader, never on the sampling path.
mod history;
use super::*;
use crate::swarm::{Reading, aggregate::Totals};
pub(super) use history::span as history_span;

const SHORTCUTS: [&str; 3] = ["Last hour", "CPU jumps", "Fit 4 agents"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Question {
    Recap,
    Cpu,
    Memory,
    Io,
    Apps,
    Change,
    Coverage,
    Help,
    History,
}
impl Question {
    pub(super) fn parse(text: &str) -> Self {
        let words: Vec<_> = text
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect();
        let has = |items: &[&str]| words.iter().any(|w| items.contains(&w.as_str()));
        if has(&["change", "changed", "trend", "rising", "falling"]) {
            Self::Change
        } else if has(&["app", "apps", "process", "processes", "who"]) {
            Self::Apps
        } else if has(&["memory", "ram", "pressure"]) {
            Self::Memory
        } else if has(&["cpu", "core", "cores", "headroom", "load", "busy"]) {
            Self::Cpu
        } else if has(&["disk", "network", "traffic", "io", "burst", "bursts"]) {
            Self::Io
        } else if has(&["hosts", "contributors", "missing", "coverage", "connected"]) {
            Self::Coverage
        } else if has(&[
            "recap", "briefing", "replay", "summary", "swarm", "status", "overview",
        ]) {
            Self::Recap
        } else {
            Self::Help
        }
    }
}

pub(in crate::ui) struct Host {
    pub name: String,
    pub reading: Reading,
}
pub(in crate::ui) struct Snapshot {
    pub revision: (u64, bool, bool, u32),
    pub at: Option<Instant>,
    pub continuity: u64,
    pub totals: Totals,
    pub expected: usize,
    pub excluded: usize,
    pub contributors: String,
    pub hosts: Vec<Host>,
    pub process: Option<String>,
    pub process_hosts: u32,
}
pub(super) struct State {
    pub snapshot: Snapshot,
    pub scene: Report,
    baseline: Option<(Instant, Totals)>,
    change: String,
    lookup: history::Lookup,
    pub saved: (Conversation, usize, f64),
}
impl State {
    pub(super) fn new(snapshot: Snapshot, saved: (Conversation, usize, f64)) -> Self {
        let baseline = snapshot.at.map(|at| (at, snapshot.totals));
        let mut scene = Report::default();
        scene.cpu = snapshot.totals.reading.cpu.map(f64::from);
        Self {
            snapshot,
            scene,
            baseline,
            change: "I need more consecutive Swarm readings to compare changes.".into(),
            saved,
            lookup: history::Lookup::default(),
        }
    }
    pub(super) fn update(&mut self, snapshot: Snapshot) -> f64 {
        let sample_gap = snapshot
            .at
            .zip(self.snapshot.at)
            .map_or(0., |(at, before)| {
                at.saturating_duration_since(before).as_secs_f64()
            });
        let comparable = snapshot.continuity == self.snapshot.continuity
            && snapshot.totals.coverage == self.snapshot.totals.coverage
            && snapshot.totals.capacities == self.snapshot.totals.capacities
            && snapshot.totals.reading.memory.map(|v| v[1])
                == self.snapshot.totals.reading.memory.map(|v| v[1])
            && snapshot.expected == self.snapshot.expected
            && snapshot.excluded == self.snapshot.excluded
            && snapshot.contributors == self.snapshot.contributors
            && sample_gap <= 7.5
            && !snapshot.revision.1
            && !self.snapshot.revision.1;
        if !comparable {
            self.change = if snapshot.totals.coverage != self.snapshot.totals.coverage {
                format!(
                    "Swarm resource coverage changed: {} reporting hosts, CPU {}, RAM {}. I’m starting a fresh comparison.",
                    snapshot.totals.coverage.active.count_ones(),
                    snapshot.totals.coverage.cpu.count_ones(),
                    snapshot.totals.coverage.memory.count_ones()
                )
            } else {
                "Swarm sampling or capacity changed. I’m starting a fresh comparison.".into()
            };
            self.baseline = snapshot.at.map(|at| (at, snapshot.totals));
        } else if sample_gap > 0.
            && let Some(current) = snapshot.at
        {
            let (start, base) = self.baseline.get_or_insert((current, snapshot.totals));
            let seconds = current.saturating_duration_since(*start).as_secs_f64();
            if seconds >= 10. {
                self.change = match base.reading.cpu.zip(snapshot.totals.reading.cpu) {
                    Some((before, now)) if (now - before).abs() >= 5. => format!(
                        "Swarm CPU {} {:.0} points over {} with the same contributors.",
                        if now > before { "rose" } else { "fell" },
                        (now - before).abs(),
                        elapsed(seconds)
                    ),
                    Some(_) => format!(
                        "Swarm CPU is within 5 points of its reading {} earlier, with the same contributors.",
                        elapsed(seconds)
                    ),
                    None => "CPU comparisons need consecutive readings with known capacity.".into(),
                };
                if seconds >= 60. {
                    self.baseline = Some((current, snapshot.totals));
                }
            }
        }
        self.scene.cpu = snapshot.totals.reading.cpu.map(f64::from);
        self.snapshot = snapshot;
        if comparable { sample_gap } else { 0. }
    }
    fn coverage(&self) -> String {
        let s = &self.snapshot;
        let c = s.totals.coverage;
        let mut text = format!(
            "{}/{} hosts reporting. CPU {} · RAM {} · Disk {} · Network {}.",
            c.active.count_ones(),
            s.expected,
            c.cpu.count_ones(),
            c.memory.count_ones(),
            c.disk.count_ones(),
            c.network.count_ones()
        );
        if s.excluded > 0 {
            let unit = if s.excluded == 1 { "guest" } else { "guests" };
            text.push_str(&format!(" {} overlapping {unit} excluded.", s.excluded));
        }
        if c.active.count_ones() < s.expected as u32 {
            text.push_str(" Missing hosts are not idle.");
        }
        text
    }
    fn cpu(&self, guide: Persona) -> String {
        let s = &self.snapshot;
        let Some((cpu, capacity)) = s.totals.reading.cpu.zip(s.totals.reading.capacity) else {
            return "Swarm CPU needs fresh readings with known logical CPU capacity. Missing hosts are not idle.".into();
        };
        let free = capacity * (1. - cpu / 100.);
        let total = fmt::cores(capacity);
        let mut text = match guide {
            Persona::Byte => {
                format!("Swarm CPU is at {cpu:.1}% with {free:.1} of {total} logical CPUs free.")
            }
            Persona::Vega => format!(
                "Swarm CPU load {cpu:.1}%. Available capacity · {free:.1} of {total} logical CPUs."
            ),
            Persona::Riff => format!(
                "The Swarm CPU meter reads {cpu:.1}%. That leaves {free:.1} of {total} logical CPUs free."
            ),
            Persona::Skye => format!(
                "I see {free:.1} of {total} logical CPUs free across Swarm. CPU use is {cpu:.1}%."
            ),
            Persona::Quill => format!(
                "Across Swarm, CPU use is {cpu:.1}%. That leaves {free:.1} of {total} logical CPUs free."
            ),
        };
        let included = s.totals.coverage.cpu.count_ones();
        if included < s.expected as u32 {
            text.push_str(&format!(
                " CPU data covers {included}/{} hosts.",
                s.expected
            ));
        }
        if included > 1
            && let Some(host) = s
                .hosts
                .iter()
                .filter(|h| h.reading.cpu.is_some())
                .max_by(|a, b| a.reading.cpu.unwrap().total_cmp(&b.reading.cpu.unwrap()))
            && let Some(load) = host.reading.cpu
            && load >= 80.
        {
            text.push_str(&format!(" {} is busiest at {load:.1}%.", host.name));
        }
        text
    }
    fn memory(&self) -> String {
        let s = &self.snapshot;
        let Some([used, total]) = s.totals.reading.memory.filter(|v| v[1] > 0) else {
            return "I have no fresh Swarm RAM totals yet.".into();
        };
        let mut text = format!(
            "Swarm RAM usage is {} of {}. {} available.",
            ram(used),
            ram(total),
            ram(total.saturating_sub(used))
        );
        let included = s.totals.coverage.memory.count_ones();
        if included < s.expected as u32 {
            text.push_str(&format!(
                " RAM readings cover {included}/{} hosts.",
                s.expected
            ));
        }
        if let Some((host, pct)) = s
            .hosts
            .iter()
            .filter_map(|h| {
                h.reading
                    .memory
                    .filter(|v| v[1] > 0)
                    .map(|v| (h, v[0] as f64 / v[1] as f64 * 100.))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            && pct >= 85.
        {
            text.push_str(&format!(
                " {} has {pct:.0}% in use; occupancy alone does not measure memory pressure.",
                host.name
            ));
        }
        text
    }
    fn io(&self) -> String {
        let s = &self.snapshot;
        let rates = |pair: Option<[u64; 2]>, a: &str, b: &str| {
            pair.map_or_else(
                || "unavailable".into(),
                |v| format!("{a} {}, {b} {}", fmt::rate(v[0]), fmt::rate(v[1])),
            )
        };
        format!(
            "Disk ({}/{}): {}. Network ({}/{}): {}. Internal transfers count at each end.",
            s.totals.coverage.disk.count_ones(),
            s.expected,
            rates(s.totals.reading.disk, "read", "write"),
            s.totals.coverage.network.count_ones(),
            s.expected,
            rates(s.totals.reading.network, "down", "up")
        )
    }
    // Values fit one row. Longer descriptions stay in the bubble and hover.
    fn readings(&self, pal: &Palette) -> [(&'static str, Glyph, Color32, Question, String); 5] {
        let s = &self.snapshot;
        let r = s.totals.reading;
        let cpu = r.cpu.zip(r.capacity).map(|(used, total)| {
            format!(
                "{:.1} of {} free",
                total * (1. - used / 100.),
                fmt::cores(total)
            )
        });
        let memory = r
            .memory
            .filter(|v| v[1] > 0)
            .map(|[used, total]| format!("{} available", ram(total.saturating_sub(used))));
        let rates = |v: Option<[u64; 2]>, a: &str, b: &str| match v {
            Some([x, y]) => format!("{a} {} · {b} {}", fmt::rate(x), fmt::rate(y)),
            None => fmt::DASH.into(),
        };
        let process = match &s.process {
            Some(lead) => lead.clone(),
            None if s.revision.2 => "Hidden for privacy".into(),
            None if s.revision.1 => "Paused".into(),
            None => "No sample".into(),
        };
        [
            (
                "CPU",
                Glyph::Cpu,
                pal.accent,
                Question::Cpu,
                cpu.unwrap_or_else(|| fmt::DASH.into()),
            ),
            (
                "RAM",
                Glyph::Ram,
                pal.memory,
                Question::Memory,
                memory.unwrap_or_else(|| fmt::DASH.into()),
            ),
            (
                "Disk",
                Glyph::Drive,
                pal.danger,
                Question::Io,
                rates(r.disk, "R", "W"),
            ),
            (
                "Net",
                Glyph::Network,
                pal.network,
                Question::Io,
                rates(r.network, "↓", "↑"),
            ),
            ("Top", Glyph::Task, pal.secondary, Question::Apps, process),
        ]
    }
    pub(super) fn answer(&self, guide: Persona, q: Question) -> Speech {
        let s = &self.snapshot;
        let text = match q {
            Question::Recap if s.totals.coverage.active == 0 => "Waiting for fresh Swarm readings. Unmeasured, disconnected and delayed hosts are not idle.".into(),
            Question::Recap => {
                let mut recap = self.cpu(guide);
                if let Some([used, total]) = s.totals.reading.memory.filter(|v| v[1] > 0)
                    && s.totals.coverage.memory == s.totals.coverage.cpu
                {
                    recap.push_str(&format!(" {} of RAM is available.", ram(total.saturating_sub(used))));
                }
                recap
            },
            Question::Cpu => self.cpu(guide),
            Question::Memory => self.memory(),
            Question::Io => self.io(),
            Question::Apps => match &s.process {
                Some(lead) => format!("Top share of Swarm CPU · {lead}. Samples cover {}/{} Swarm hosts. A ranking alone cannot explain a spike.", s.process_hosts, s.expected),
                None if s.revision.2 => "Process names are hidden in this private capture.".into(),
                None if s.revision.1 => "Resume sampling for the top process.".into(),
                None => "Host load alone cannot identify an app. For live leaders, keep Swarm visible beside the guide in a wider window. For saved samples, try “apps 1h”.".into(),
            },
            Question::Change => self.change.clone(),
            Question::Coverage => self.coverage(),
            Question::History if self.lookup.text.is_empty() => "Checking the latest Swarm process samples…".into(),
            Question::History => self.lookup.text.clone(),
            Question::Help => "Try CPU for Python now, recap 30m, disk peak or efficiency 7d. Ask where to run 4 agents or who started Python.".into(),
        };
        Speech {
            text,
            focus: None,
            pose: usize::from(s.totals.reading.cpu.is_some_and(|v| v >= 80.)) * 2,
        }
    }
    pub(super) fn auto(&self, guide: Persona, next: usize) -> Speech {
        self.answer(
            guide,
            [
                Question::Recap,
                Question::Memory,
                Question::Coverage,
                Question::Io,
                Question::Change,
                Question::Apps,
            ][next % 6],
        )
    }
}

fn ram(bytes: u64) -> String {
    if bytes < (1 << 30) {
        fmt::sized(bytes)
    } else {
        fmt::gb(bytes)
    }
}

impl Byte {
    pub(in crate::ui) fn set_swarm(
        &mut self,
        view: Option<&super::super::swarm::View>,
        private: bool,
    ) {
        let Some(view) = view else {
            if let Some(state) = self.swarm.take() {
                self.tasks = Default::default();
                (self.talk, self.next, self.turn) = state.saved;
                self.draft.clear();
                self.rebuild();
                self.update_patterns();
                self.speak(self.talk);
            }
            return;
        };
        let revision = view.byte_revision(private);
        let live = self.talk == Conversation::Swarm(Question::History) && self.archive_enabled;
        if let Some(state) = &mut self.swarm {
            if state.snapshot.revision != revision {
                self.turn += state.update(view.byte_snapshot(private));
            } else if !live || !state.lookup.live() || !state.lookup.text.is_empty() {
                return;
            }
            if live && state.lookup.live() {
                state
                    .lookup
                    .refresh_live(view, private, state.snapshot.expected);
            }
        } else {
            self.clear_tasks();
            let snapshot = view.byte_snapshot(private);
            self.swarm = Some(State::new(snapshot, (self.talk, self.next, self.turn)));
            self.talk = Conversation::Auto;
            self.next = 0;
            self.turn = 0.;
            self.draft.clear();
        }
        if self.talk == Conversation::Auto && self.turn >= 18. {
            self.cycle();
        } else {
            self.speak(self.talk);
        }
    }

    pub(super) fn swarm_details(
        &mut self,
        ui: &mut Ui,
        p: &Painter,
        r: Rect,
        tight: bool,
        paused: bool,
    ) {
        let pal = palette(ui.ctx());
        let h = if tight { 24. } else { 30. };
        let width = (r.width() + 5.) / 3.;
        let cell = |i: usize, y| rect(r.left() + i as f32 * width, y, width - 5., h);
        let mut y = r.top();
        if self.archive_enabled {
            for (i, label) in SHORTCUTS.into_iter().enumerate() {
                let selected = self.talk == Conversation::Swarm(Question::History)
                    && self.swarm.as_ref().unwrap().lookup.shortcut == Some(label);
                if prompt(ui, p, cell(i, y), label, selected) {
                    self.draft = label.into();
                    self.ask_swarm();
                    ui.ctx().request_repaint();
                }
            }
            y += h + 5.;
        }
        let state = self.swarm.as_ref().unwrap();
        let s = &state.snapshot;
        let n = s.totals.coverage.active.count_ones();
        let partial = n < s.expected as u32;
        let header = rect(r.left(), y, r.width(), if tight { 31. } else { 44. });
        let title = if paused { "AT PAUSE" } else { "LIVE READINGS" };
        left(
            p,
            r.left(),
            header.center().y,
            title,
            pal.display(20.),
            pal.bright,
        );
        let unit = if s.expected == 1 { "host" } else { "hosts" };
        right(
            p,
            r.right(),
            header.center().y,
            format!("{n}/{} {unit}", s.expected),
            mono(12.),
            if partial { pal.warning } else { pal.muted },
        );
        let info = ui.interact(
            header,
            ui.scope_id().with("byte-swarm-contributors"),
            Sense::hover(),
        );
        if info.hovered() {
            info.on_hover_text(format!(
                "{}\n{}\nHeadroom is measured before reservations.",
                state.coverage(),
                s.contributors
            ));
        }

        let mut picked = None;
        let readings = state.readings(&pal);
        let row_h = ((r.bottom() - header.bottom()) / readings.len() as f32).min(56.);
        for (i, (label, icon, color, q, value)) in readings.into_iter().enumerate() {
            let row = rect(
                r.left(),
                header.bottom() + i as f32 * row_h,
                r.width(),
                row_h,
            );
            let response = click(ui, row, ("swarm-byte-resource", i));
            let hot = response.hovered() || response.has_focus();
            if hot {
                fill(p, row, pal.raised);
            }
            hline(p, row.left(), row.top(), row.width(), pal.line);
            let y = row.center().y;
            icon.paint(p, pos2(row.left() + 9., y), 16., color);
            left(p, row.left() + 23., y, label, sans(12.5), color);
            let value_rect = row
                .with_min_x(row.left() + 59.)
                .with_max_x(row.right() - 15.);
            fit(
                p,
                value_rect,
                &value,
                sans(12.),
                if hot { pal.bright } else { pal.text },
                true,
            );
            Glyph::ArrowRight.paint(
                p,
                pos2(row.right() - 5., y),
                10.,
                if hot { color } else { pal.dim },
            );
            if response.clicked() {
                picked = Some(q);
            }
            if response.hovered() {
                response.on_hover_text(state.answer(self.guide.voice(), q).text);
            }
        }
        if let Some(q) = picked {
            self.speak(Conversation::Swarm(q));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::swarm::aggregate::Coverage;

    fn snapshot(at: Instant, cpu: f32, revision: u64) -> Snapshot {
        let mut totals = Totals {
            reading: Reading {
                cpu: Some(cpu),
                capacity: Some(10.),
                memory: Some([4 << 30, 16 << 30]),
                ..Reading::default()
            },
            coverage: Coverage {
                active: 3,
                cpu: 3,
                memory: 1,
                ..Coverage::default()
            },
            ..Default::default()
        };
        totals.capacities[0] = 2.;
        totals.capacities[1] = 8.;
        Snapshot {
            revision: (revision, false, false, 3),
            at: Some(at),
            continuity: 0,
            totals,
            expected: 3,
            excluded: 1,
            contributors: "This PC · Build".into(),
            hosts: vec![Host {
                name: "Build".into(),
                reading: Reading {
                    cpu: Some(90.),
                    memory: Some([9, 10]),
                    ..Reading::default()
                },
            }],
            process: None,
            process_hosts: 0,
        }
    }
    fn state(at: Instant) -> State {
        State::new(snapshot(at, 20., 1), (Conversation::Auto, 0, 0.))
    }

    #[test]
    fn cpu_uses_capacity_totals_and_reports_missing_hosts_without_calling_them_idle() {
        let state = state(Instant::now());
        let cpu = state.answer(Persona::Byte, Question::Cpu).text;
        assert!(cpu.contains("20.0%") && cpu.contains("8.0 of 10 logical CPUs free"));
        assert!(cpu.contains("Build is busiest at 90.0%"));
        let coverage = state.answer(Persona::Byte, Question::Coverage).text;
        assert!(coverage.contains("2/3") && coverage.contains("CPU 2 · RAM 1"));
        assert!(
            coverage.contains("1 overlapping") && coverage.contains("Missing hosts are not idle")
        );
        let memory = state.answer(Persona::Byte, Question::Memory).text;
        assert!(memory.contains("occupancy alone does not measure memory pressure"));
        assert!(
            state
                .answer(Persona::Byte, Question::Apps)
                .text
                .contains("cannot identify an app")
        );
    }

    #[test]
    fn dock_keeps_rates_and_capacity_visible_and_retains_detail_in_answers() {
        let mut state = state(Instant::now());
        let values = state.readings(Skin::Night.palette()).map(|r| r.4);
        assert_eq!(values[0], "8.0 of 10 free");
        assert_eq!(values[1], "12.0 GiB available");
        assert_eq!(values[2], fmt::DASH);
        assert_eq!(values[3], fmt::DASH);
        state.snapshot.totals.reading.disk = Some([1 << 20, 3 << 20]);
        assert_eq!(
            state.readings(Skin::Night.palette())[2].4,
            "R 1.0 MiB/s · W 3.0 MiB/s"
        );
        assert!(
            state
                .answer(Persona::Byte, Question::Io)
                .text
                .contains("Internal transfers")
        );
        let lead = "9.1% · Compile on Build";
        state.snapshot.process = Some(lead.into());
        state.snapshot.process_hosts = 1;
        assert_eq!(state.readings(Skin::Night.palette())[4].4, lead);
        assert!(
            state
                .answer(Persona::Byte, Question::Apps)
                .text
                .contains("1/3 Swarm hosts")
        );
        state.snapshot.totals.reading = Reading::default();
        assert_eq!(state.readings(Skin::Night.palette())[0].4, fmt::DASH);
        assert_eq!(state.readings(Skin::Night.palette())[1].4, fmt::DASH);
        state.snapshot.process = None;
        state.snapshot.revision.2 = true;
        assert!(
            state.readings(Skin::Night.palette())[4]
                .4
                .contains("privacy")
        );
        state.snapshot.revision.2 = false;
        state.snapshot.revision.1 = true;
        assert_eq!(state.readings(Skin::Night.palette())[4].4, "Paused");
    }

    #[test]
    fn changes_require_contiguous_same_capacity_and_contributors() {
        let start = Instant::now();
        let mut state = state(start);
        assert_eq!(
            state.update(snapshot(start + Duration::from_secs(5), 30., 2)),
            5.
        );
        assert_eq!(
            state.update(snapshot(start + Duration::from_secs(10), 40., 3)),
            5.
        );
        assert!(
            state
                .answer(Persona::Byte, Question::Change)
                .text
                .contains("rose 20 points over 10s")
        );
        let mut next = snapshot(start + Duration::from_secs(15), 70., 4);
        next.totals.capacities[1] = 16.;
        state.update(next);
        assert!(
            state
                .answer(Persona::Byte, Question::Change)
                .text
                .contains("fresh comparison")
        );
        let mut next = snapshot(start + Duration::from_secs(20), 70., 5);
        next.totals.coverage.cpu = 1;
        state.update(next);
        assert!(
            state
                .answer(Persona::Byte, Question::Change)
                .text
                .contains("coverage changed")
        );
        state.update(snapshot(start + Duration::from_secs(40), 10., 6));
        assert!(
            !state
                .answer(Persona::Byte, Question::Change)
                .text
                .contains("fell")
        );
    }

    #[test]
    fn pauses_discontinuities_and_identity_changes_reset_comparisons() {
        let start = Instant::now();
        for kind in 0..3 {
            let mut state = state(start);
            let mut next = snapshot(start + Duration::from_secs(5), 80., 2);
            match kind {
                0 => next.revision.1 = true,
                1 => next.continuity += 1,
                _ => next.contributors = "This PC · Other".into(),
            }
            assert_eq!(state.update(next), 0.);
            assert!(
                state
                    .answer(Persona::Byte, Question::Change)
                    .text
                    .contains("fresh comparison")
            );
        }
    }

    #[test]
    fn a_minute_of_samples_starts_a_new_cpu_comparison() {
        let start = Instant::now();
        let mut state = state(start);
        for step in 1..=14 {
            let cpu = if step <= 12 { 40. } else { 30. };
            state.update(snapshot(
                start + Duration::from_secs(step * 5),
                cpu,
                step + 1,
            ));
        }
        assert!(state.change.contains("fell 10 points over 10s"));
    }

    #[test]
    fn quiet_endpoint_comparison_does_not_claim_no_intermediate_spike() {
        let start = Instant::now();
        let mut state = state(start);
        state.update(snapshot(start + Duration::from_secs(5), 99., 2));
        state.update(snapshot(start + Duration::from_secs(10), 22., 3));
        assert!(
            state
                .answer(Persona::Byte, Question::Change)
                .text
                .contains("is within 5 points")
        );
        assert!(
            !state
                .answer(Persona::Byte, Question::Change)
                .text
                .contains("stayed")
        );
    }

    #[test]
    fn history_choices_fit_compact_and_regular_swarm_panels() {
        let ctx = Context::default();
        crate::ui::Skin::Night.install(&ctx);
        let mut byte = Byte::new(&ctx, true, 900);
        byte.swarm = Some(state(Instant::now()));
        byte.archive_enabled = true;
        for size in [
            vec2(286., 527.),
            vec2(324., 527.),
            vec2(340., 588.),
            vec2(286., 690.),
            vec2(324., 810.),
        ] {
            let area = Rect::from_min_size(Pos2::ZERO, size);
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(area),
                    ..RawInput::default()
                },
                |ui| {
                    byte.draw(ui, area, false, false);
                },
            );
            output.textures_delta.clear();
            let bounds = |label: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        Shape::Text(text) if text.galley.text() == label => {
                            Some(Rect::from_min_size(text.pos, text.galley.size()))
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("Missing {label} at {size:?}"))
            };
            let buttons = SHORTCUTS.map(bounds);
            let inside = area.shrink(14.);
            assert!(buttons.iter().all(|r| inside.contains_rect(*r)));
            let button_width = (inside.width() - 10.) / 3.;
            assert!(
                buttons.iter().all(|r| r.width() <= button_width - 6.),
                "{buttons:?}"
            );
            assert!(
                buttons
                    .windows(2)
                    .all(|pair| pair[0].right() < pair[1].left())
            );
            let rows = [
                "Hosts",
                "Fit 4 agents",
                "LIVE READINGS",
                "CPU",
                "RAM",
                "Disk",
                "Net",
                "Top",
            ]
            .map(bounds);
            assert!(rows.iter().all(|r| area.contains_rect(*r)));
            assert!(rows.windows(2).all(|r| r[0].bottom() < r[1].top()));
        }
    }

    #[test]
    fn archive_replies_are_private_stable_and_removed_on_clear_or_mode_change() {
        let ctx = Context::default();
        let mut byte = Byte::new(&ctx, true, 900);
        byte.swarm = Some(state(Instant::now()));
        byte.draft = "CPU for Studio".into();
        assert!(byte.archive_visible());
        byte.ask();
        byte.poll_archive(&ctx);
        assert!(byte.speech.text.contains("unavailable while capturing"));
        assert!(byte.archive_visible());
        byte.archive_enabled = true;
        byte.ask_swarm();
        assert!(!byte.archive_visible());
        byte.draft = "0 agents".into();
        byte.ask();
        byte.poll_archive(&ctx);
        assert!(byte.speech.text.contains("2 GiB"));
        let answer = byte.speech.text.clone();
        byte.speak(byte.talk);
        assert_eq!(byte.speech.text, answer);
        byte.forget_archive();
        assert!(!byte.archive_visible());
        assert_ne!(byte.speech.text, answer);
        byte.draft = "Last hour".into();
        byte.ask();
        assert!(byte.archive_visible());
        assert_eq!(
            byte.swarm.as_ref().unwrap().lookup.shortcut,
            Some("Last hour")
        );
        byte.draft = "recap 3h".into();
        byte.ask();
        assert_eq!(byte.swarm.as_ref().unwrap().lookup.shortcut, None);
        byte.set_swarm(None, false);
        assert!(byte.swarm.is_none() && !byte.archive_visible());
    }

    #[test]
    fn questions_and_no_data_never_fall_back_to_local_journal() {
        let ctx = Context::default();
        let mut byte = Byte::new(&ctx, true, 900);
        let mut snapshot = snapshot(Instant::now(), 0., 1);
        snapshot.totals = Totals::default();
        byte.swarm = Some(State::new(
            snapshot,
            (Conversation::Question(Ask::Energy), 4, 7.),
        ));
        byte.draft = "RAM pressure".into();
        byte.ask();
        assert!(matches!(byte.talk, Conversation::Swarm(Question::Memory)));
        assert!(byte.speech.text.contains("no fresh Swarm RAM"));
        byte.draft = "temperature 30m".into();
        byte.ask();
        assert!(matches!(byte.talk, Conversation::Swarm(Question::Help)));
        assert_eq!(byte.window, 900);
        byte.set_swarm(None, false);
        assert!(byte.swarm.is_none());
        assert!(matches!(byte.talk, Conversation::Question(Ask::Energy)));
        assert_eq!((byte.next, byte.turn), (4, 7.));
        assert!(!byte.speech.text.contains("Swarm"));
    }
}

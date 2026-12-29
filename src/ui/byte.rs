//! Byte inspects the rolling host journal and, while the container view
//! is open, a summary of that view's most recent snapshot.
mod containers;
mod patterns;
mod scene;
mod spike;
pub(super) mod swarm;
mod tasks;
mod voice;
use super::{format as fmt, glyph::Glyph, style::*};
use crate::insights::{Finding, Journal, Pattern, Report, Topic};
use crate::patterns::{Finding as ProcessFinding, Kind, Report as ProcessReport, Reports};
use eframe::egui::*;
use patterns::Query;
use std::time::{Duration, Instant};
use voice::{Ask, Speech, amount, elapsed, wh};

pub use crate::patterns::WINDOWS;
const ANIMATION: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/byte.rgba"));

pub fn input_id() -> Id {
    Id::unique("byte-question")
}

fn prompt(ui: &Ui, p: &Painter, r: Rect, label: &str, active: bool) -> bool {
    let res = click(ui, r, ("byte-prompt", label));
    let hot = active || res.hovered() || res.has_focus();
    field(
        p,
        r,
        if hot { VIOLET } else { EDGE },
        if hot { rgb(0x292748) } else { RAISED },
    );
    center(
        p,
        r.center().x,
        r.center().y,
        label,
        sans(12.),
        if hot { BRIGHT } else { INK },
    );
    res.clicked()
}

/// A process Byte named. Host highlights know the executable but not the PID.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Lead {
    Process(u32, u64),
    Name(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Conversation {
    Auto,
    Selected(Topic, bool),
    Question(Ask),
    Patterns(Query, Option<ProcessKey>),
    NoProcessMatch,
    Swarm(swarm::Question),
    Tasks,
}

// A refreshed list can reorder or change values. Follow a reading by
// process instance and kind, never by row number or executable name.
type ProcessKey = (u32, u64, std::mem::Discriminant<Kind>);

fn process_key(f: &ProcessFinding) -> ProcessKey {
    (f.pid, f.started, std::mem::discriminant(&f.kind))
}

pub struct Byte {
    pub enabled: bool,
    pub(super) archive_enabled: bool,
    pub(super) input_changed: bool,
    pub(super) focus_question: bool,
    pub window: u64,
    pub journal: Journal,
    report: Report,
    processes: Reports,
    pattern_rows: Vec<usize>,
    show_patterns: bool,
    containers: Option<containers::Summary>,
    swarm: Option<swarm::State>,
    tasks: tasks::Tasks,
    scene: scene::Scene,
    draft: String,
    last: Option<Instant>,
    highlights: Vec<usize>,
    talk: Conversation,
    next: usize,
    turn: f64,
    speech: Speech,
    reset_scroll: bool,
    lead: Option<Lead>,
}

// Give a different process a turn every five observations. Skip these
// slots until the sampler has evidence of an interesting pattern.
const CHATTER: [Option<Ask>; 10] = [
    Some(Ask::Recap),
    None,
    Some(Ask::Apps),
    Some(Ask::Network),
    Some(Ask::Spikes),
    Some(Ask::Energy),
    None,
    Some(Ask::Change),
    Some(Ask::Disk),
    Some(Ask::Temperatures(None)),
];

impl Byte {
    pub fn new(ctx: &Context, enabled: bool, window: u64) -> Self {
        Self {
            enabled,
            archive_enabled: false,
            input_changed: false,
            focus_question: false,
            window,
            journal: Journal::default(),
            report: Report::default(),
            processes: Reports::default(),
            pattern_rows: Vec::new(),
            show_patterns: false,
            containers: None,
            swarm: None,
            tasks: tasks::Tasks::default(),
            scene: scene::Scene::new(ctx),
            draft: String::new(),
            last: None,
            highlights: Vec::new(),
            talk: Conversation::Auto,
            next: 0,
            turn: 0.,
            speech: voice::answer(Ask::Recap, &Report::default(), None),
            reset_scroll: true,
            lead: None,
        }
    }

    pub(super) fn private_input(&self) -> bool {
        self.input_changed || !self.draft.is_empty()
    }

    pub(super) fn take_lead(&mut self) -> Option<Lead> {
        self.lead.take()
    }

    pub(super) fn open_patterns(&mut self) {
        self.ask_patterns(Query::Patterns, None);
    }

    pub(super) fn set_patterns(&mut self, reports: Reports) {
        self.processes = reports;
        self.update_patterns();
    }

    fn update_patterns(&mut self) {
        let mut pinned = None;
        if self.swarm.is_none()
            && let Conversation::Patterns(query, id) = self.talk
        {
            // When a question has an answer, do not switch processes on a
            // refresh. A question asked during warm-up can still get one.
            pinned = id.or_else(|| patterns::pick(self.process_report(), query, None, None));
            self.speak(Conversation::Patterns(query, pinned));
        }
        self.pattern_rows = patterns::overview(self.process_report(), pinned);
    }

    fn process_report(&self) -> &ProcessReport {
        let index = WINDOWS.iter().position(|&w| w == self.window).unwrap_or(0);
        &self.processes[index]
    }

    pub(super) fn process_note(&self, pid: u32, started: u64) -> Option<String> {
        let f = self
            .process_report()
            .findings
            .iter()
            .find(|f| f.pid == pid && f.started == started)?;
        let (name, amount) = patterns::label(f.kind);
        Some(format!(
            "{name}   {amount}    ·    {} observed",
            elapsed(f.observed)
        ))
    }

    fn ask_patterns(&mut self, query: Query, target: Option<&patterns::Target>) {
        let previous = match self.talk {
            Conversation::Patterns(last, id) if last == query => id,
            _ => None,
        };
        let selected = patterns::pick(self.process_report(), query, previous, target);
        self.show_patterns = true;
        self.reset_scroll = true;
        self.pattern_rows = patterns::overview(self.process_report(), selected);
        if target.is_some() && selected.is_none() {
            self.speak(Conversation::NoProcessMatch);
        } else {
            self.speak(Conversation::Patterns(query, selected));
        }
    }

    /// Called after any capture redaction and before the table takes ownership.
    /// A closed view drops both its summary and any visible names immediately.
    pub(super) fn set_containers(&mut self, engines: Option<&[crate::containers::Engine]>) {
        if engines.is_none() && self.containers.is_none() {
            return;
        }
        self.containers = engines.map(containers::Summary::new);
        if matches!(self.talk, Conversation::Question(Ask::Containers(_))) {
            self.speak(self.talk);
        }
    }

    fn rebuild(&mut self) {
        self.report = self.journal.report(self.window);
        self.last = self.journal.latest();
        self.highlights.clear();
        self.highlights.extend(
            self.report
                .findings
                .iter()
                .enumerate()
                .filter(|(_, f)| voice::interesting(f, &self.report))
                .take(4)
                .map(|(i, _)| i),
        );
        self.highlights.sort_by(|a, b| {
            self.report.findings[*a]
                .age
                .total_cmp(&self.report.findings[*b].age)
        });
    }

    fn speak(&mut self, choice: Conversation) {
        self.talk = choice;
        if choice == Conversation::Tasks {
            self.speech = self.task_answer();
            return;
        }
        self.tasks.forget_readings();
        if let Some(state) = &self.swarm {
            self.speech = match choice {
                Conversation::Swarm(q) => state.answer(q),
                _ => state.auto(self.next),
            };
            return;
        }
        self.speech = match choice {
            Conversation::Tasks | Conversation::Swarm(_) => voice::answer(Ask::Recap, &self.report, None),
            Conversation::Auto => match CHATTER[self.next % CHATTER.len()] {
                Some(ask) => voice::answer(ask, &self.report, None),
                None => patterns::answer(Query::Patterns, self.process_report(), self.next / 5),
            },
            Conversation::NoProcessMatch => Speech {
                text: "I have no matching pattern for that app in this window. I only follow running processes.".into(),
                focus: None, pose: 0,
            },
            Conversation::Patterns(query, None) => patterns::answer(query, self.process_report(), 0),
            Conversation::Patterns(_, Some(id)) => self.process_report().findings.iter()
                .find(|f| process_key(f) == id)
                .map(patterns::describe)
                .unwrap_or_else(|| Speech {
                    text: "That pattern has cleared or the process has closed. Pick another reading below.".into(),
                    focus: None, pose: 0,
                }),
            Conversation::Question(ask) => {
                voice::answer(ask, &self.report, self.containers.as_ref())
            }
            Conversation::Selected(topic, change) => self
                .report
                .findings
                .iter()
                .find(|f| key(f) == (topic, change))
                .map(voice::highlight)
                .unwrap_or_else(|| {
                    voice::answer(
                        if change {
                            Ask::Change
                        } else {
                            Ask::Resource(topic)
                        },
                        &self.report,
                        None,
                    )
                }),
        };
    }

    fn cycle(&mut self) {
        self.turn = 0.;
        if self.swarm.is_some() {
            self.next = self.next.wrapping_add(1);
            self.speak(Conversation::Auto);
            return;
        }
        let previous = self.speech.text.clone();
        for _ in 0..CHATTER.len() {
            self.next = self.next.wrapping_add(1);
            let topic = CHATTER[self.next % CHATTER.len()];
            let skip = match topic {
                None => self.process_report().findings.is_empty(),
                Some(Ask::Temperatures(_)) => {
                    self.report.cpu_peak_c.is_none() && self.report.gpu_peak_c.is_none()
                }
                Some(Ask::Apps) => {
                    self.report.cpu_leader.is_none() && self.report.gpu_leader.is_none()
                }
                Some(Ask::Change) => self.report.memory_delta.is_none(),
                Some(Ask::Energy) => self.report.energy.is_none(),
                Some(Ask::Disk) => self.report.disk.is_none(),
                Some(Ask::Network) => self.report.network.is_none(),
                _ => false,
            };
            if skip {
                continue;
            }
            self.speak(Conversation::Auto);
            if self.speech.text != previous {
                break;
            }
        }
    }
    fn reset_window(&mut self, w: u64) {
        self.window = w;
        self.next = 0;
        self.reset_scroll = true;
        self.rebuild();
        self.turn = 0.;
        self.update_patterns();
        if !matches!(self.talk, Conversation::Patterns(..)) {
            self.speak(Conversation::Auto);
        }
    }

    fn refresh(&mut self) {
        let Some(latest) = self.journal.latest() else {
            return;
        };
        if self.last.is_some_and(|at| at >= latest) {
            return;
        }
        let previous = self.report.covered;
        let elapsed = self.last.map_or(0.0, |last| {
            latest.saturating_duration_since(last).as_secs_f64()
        });
        self.rebuild();
        // Select new chatter at a human reading pace. Questions and chosen
        // events stay on their own topic as fresh readings arrive.
        if elapsed <= 7.5 {
            self.turn += elapsed;
        }
        if self.talk == Conversation::Auto {
            if self.turn >= 18. {
                self.cycle();
            } else if let Some(id) = self.speech.focus
                && let Some(f) = self.report.findings.iter().find(|f| key(f) == id)
            {
                self.speech = voice::highlight(f);
            } else if previous < 8.0
                || elapsed > 7.5
                || !self.next.is_multiple_of(CHATTER.len())
                || self.speech.focus.is_some()
            {
                self.speak(self.talk);
            }
        } else if !matches!(
            self.talk,
            Conversation::Question(Ask::Containers(_))
                | Conversation::Patterns(..)
                | Conversation::NoProcessMatch
        ) {
            // Process findings and container snapshots have their own cadence.
            self.speak(self.talk);
        }
    }

    fn ask(&mut self) {
        if self.draft.trim().is_empty() {
            return;
        }
        if self.task_request() {
            let q = std::mem::take(&mut self.draft);
            self.ask_task(q);
            return;
        }
        if self.swarm.is_some() {
            self.ask_swarm();
            return;
        }
        let target = patterns::Target::extract(&self.draft, &self.processes);
        let subject = target
            .as_ref()
            .map_or(self.draft.as_str(), |(_, text)| text);
        let (ask, span) = voice::parse(subject);
        let (pattern, target) = match ask {
            Ask::Containers(_)
            | Ask::Window
            | Ask::Earlier
            | Ask::Help
            | Ask::Temperatures(_)
            | Ask::PowerDraw { .. }
            | Ask::Energy => (None, None),
            _ => {
                let query = patterns::parse(subject)
                    .or_else(|| target.as_ref().map(|_| patterns::target_query(subject)));
                let target = target.map(|(who, _)| who);
                (query, target)
            }
        };
        self.draft.clear();
        if let Some(w) = span {
            self.reset_window(w);
        }
        if let Some(query) = pattern {
            self.ask_patterns(query, target.as_ref());
        } else {
            self.speak(Conversation::Question(ask));
        }
    }

    pub fn draw(&mut self, ui: &mut Ui, r: Rect, reactions: bool, paused: bool) -> bool {
        self.poll_archive(ui.ctx());
        if self.swarm.is_none() && !ui.input(|i| i.pointer.primary_down()) {
            self.refresh();
        }
        let tight = r.height() < 690.0;
        let p = ui.painter().with_clip_rect(r.expand(2.0));
        panel(&p, r, blend(EDGE, VIOLET, 0.22), PANEL);
        let x = r.left() + 14.0;
        let right_edge = r.right() - 14.0;
        let w = right_edge - x;
        let head = if tight { 37.0 } else { 46.0 };
        let y = r.top() + head / 2.;
        Glyph::Talk.paint(&p, pos2(x + 10.0, y), 21.0, VIOLET);
        let title = left(&p, x + 29.0, y, "BYTE", pixel(25.), BRIGHT);
        let point = super::chart::marker::current(ui.ctx()).filter(|p| !p.foreground);
        let heading = point.map(|mark| spike::caption(mark, paused));
        left(
            &p,
            title.right() + 11.,
            y + 1.,
            heading.as_deref().unwrap_or(if self.wants_tasks() {
                if self.swarm.is_some() {
                    "Tasks · Swarm"
                } else {
                    "Tasks · This PC"
                }
            } else if self.archive_visible() {
                "Private · Swarm"
            } else if self.swarm.is_some() {
                "Swarm guide"
            } else {
                "Activity guide"
            }),
            sans(13.0),
            MUTED,
        );
        let close = rect(r.right() - 40., y - 15., 30., 30.);
        let response = click(ui, close, "hide-byte");
        if response.hovered() || response.has_focus() {
            field(&p, close, EDGE, RAISED);
        }
        Glyph::Close.paint(&p, close.center(), 11., MUTED);
        let hide = response.on_hover_text("Hide Byte  [B]").clicked();
        let scene_width = r.width() - 4.;
        let scene = rect(
            r.left() + 2.,
            r.top() + head,
            scene_width,
            (scene_width * 56. / 160.).round(),
        );
        if self.scene.show(
            ui,
            scene,
            if point.is_some() { 1 } else { self.speech.pose },
            self.swarm
                .as_ref()
                .map_or(&self.report, |state| &state.scene),
            reactions,
            paused,
        ) && self.talk == Conversation::Auto
        {
            self.cycle();
        }
        // Keep input, send and prompts fixed when an answer changes topic.
        // Keep at least one complete highlight below the summary in a
        // wide, short window, including a dock with the wider portrait.
        let short = r.height() < 555.;
        let bubble_h = if short {
            54.
        } else if tight {
            70.
        } else {
            (r.height() * 0.16).round().min(136.)
        };
        let bubble = rect(x, scene.bottom() + 10., w, bubble_h);
        let next = click(ui, bubble, "next-tip");
        let bg = rgb(0x212442);
        let line = if next.hovered() {
            VIOLET
        } else {
            rgb(0x554f80)
        };
        panel(&p, bubble, line, bg);
        for i in 0..4 {
            let i = i as f32;
            let x = bubble.center().x;
            fill(
                &p,
                rect(
                    x - 7. + i * 2.,
                    bubble.top() - 2. - i * 2.,
                    14. - i * 4.,
                    2.,
                ),
                line,
            );
            fill(
                &p,
                rect(
                    x - 5. + i * 2.,
                    bubble.top() - 1. - i * 2.,
                    10. - i * 4.,
                    3.,
                ),
                bg,
            );
        }
        let area = bubble
            .shrink2(vec2(11.0, 6.0))
            .with_max_x(bubble.right() - 22.);
        let mut size = if tight { 13. } else { 14. };
        let line = if let Some(mark) = point {
            self.describe(mark)
        } else if paused && !self.archive_visible() {
            format!(
                "At pause • {}",
                self.speech
                    .text
                    .replace("just now", "at the last check")
                    .replace(" ago", " earlier")
            )
        } else {
            self.speech.text.clone()
        };
        let mut galley = p.layout(line.clone(), sans(size), BRIGHT, area.width());
        while galley.size().y > area.height() && size > 11.5 {
            size -= 0.5;
            galley = p.layout(line.clone(), sans(size), BRIGHT, area.width());
        }
        let long_reply = galley.size().y > area.height();
        if long_reply {
            // Long app names and multiple engines can exceed a small bubble.
            // Keep the full explanation available on hover.
            let mut job =
                epaint::text::LayoutJob::simple(line.clone(), sans(size), BRIGHT, area.width());
            job.wrap.max_rows = galley
                .rows
                .iter()
                .take_while(|row| row.rect().bottom() <= area.height())
                .count()
                .max(1);
            galley = p.layout_job(job);
        }
        p.with_clip_rect(area).galley(
            pos2(area.left(), area.center().y - galley.size().y / 2.),
            galley,
            BRIGHT,
        );
        Glyph::ArrowRight.paint(
            &p,
            pos2(bubble.right() - 11., bubble.bottom() - 14.),
            11.,
            VIOLET,
        );
        let tip = if self.talk == Conversation::Auto {
            "Next observation"
        } else {
            "Return to automatic observations"
        };
        let next = if long_reply {
            next.on_hover_text(line)
        } else {
            next.on_hover_text(tip)
        };
        if next.clicked() {
            self.cycle();
        }
        let input = rect(
            x,
            bubble.bottom() + if tight { 6. } else { 9. },
            w,
            if tight { 29. } else { 33. },
        );
        self.question(ui, &p, input);

        let mut y = input.bottom() + if tight { 5. } else { 8. };
        let h = if tight { 23. } else { 27. };
        let cell = (w + 5.) / 3.;
        let prompts = if self.swarm.is_some() {
            use swarm::Question;
            [
                ("Recap", Conversation::Swarm(Question::Recap)),
                ("Changes", Conversation::Swarm(Question::Change)),
                ("Hosts", Conversation::Swarm(Question::Coverage)),
            ]
        } else {
            [
                ("Recap", Conversation::Question(Ask::Recap)),
                ("I/O bursts", Conversation::Question(Ask::Spikes)),
                ("Top apps", Conversation::Question(Ask::Apps)),
            ]
        };
        for (i, (label, topic)) in prompts.into_iter().enumerate() {
            let r = rect(x + i as f32 * cell, y, cell - 5., h);
            if prompt(ui, &p, r, label, self.talk == topic) {
                self.show_patterns = false;
                self.reset_scroll = true;
                self.speak(topic);
            }
        }
        y += h + 5.;
        self.task_prompts(ui, &p, rect(x, y, w, h));
        y += h + 5.;
        let details = Rect::from_min_max(pos2(x, y), pos2(right_edge, r.bottom() - 12.));
        if self.wants_tasks() {
            self.task_details(ui, &p, details, tight);
            return hide;
        }
        if self.swarm.is_some() {
            self.swarm_details(ui, &p, details, tight, paused);
            return hide;
        }
        let part = (w + 5.) / 3.;
        for (i, seconds) in WINDOWS.into_iter().enumerate() {
            let cell = rect(
                x + i as f32 * part,
                y,
                part - 5.,
                if tight { 24. } else { 28. },
            );
            if choice(
                ui,
                cell,
                "byte-window",
                ["15 min", "30 min", "1 hour"][i],
                seconds == self.window,
            ) {
                self.reset_window(seconds);
            }
        }
        let y = y + if tight { 39. } else { 47. };
        let time = if self.report.covered == 0. {
            "Starting".into()
        } else {
            format!(
                "{} of {} observed",
                elapsed(self.report.covered),
                if self.window == 3600 {
                    "1h".to_owned()
                } else {
                    fmt::span(self.window)
                }
            )
        };
        Glyph::Time.paint(&p, pos2(x + 7., y), 14., MUTED);
        left(&p, x + 20., y, time, sans(12.5), MUTED);
        let info = right(
            &p,
            right_edge,
            y,
            if paused { "At pause" } else { "In memory" },
            sans(12.5),
            MUTED,
        );
        ui.interact(info.expand(3.),ui.scope_id().with("about-byte"),Sense::hover())
            .on_hover_text("Byte analyzes up to an hour in memory, excluding pauses and gaps. Energy and traffic are estimates. You can manage optional recording and sharing in Settings.");
        hline(&p, x, y + 13., w, LINE);
        let y = y + 13.;
        let heading = if tight { 16. } else { 22. };
        let half = (w + 6.) / 2.;
        for (i, (label, count)) in [
            ("HIGHLIGHTS", self.highlights.len()),
            ("APP PATTERNS", self.pattern_rows.len()),
        ]
        .into_iter()
        .enumerate()
        {
            let tab = rect(x + i as f32 * half, y + heading - 13., half - 6., 26.);
            let response = click(ui, tab, ("findings", i));
            let active = self.show_patterns == (i == 1);
            let hot = response.hovered() || response.has_focus();
            if hot {
                fill(&p, tab, RAISED);
            }
            let ink = if active || hot { BRIGHT } else { MUTED };
            let text = left(&p, tab.left() + 3., tab.center().y, label, pixel(19.), ink);
            left(
                &p,
                text.right() + 8.,
                tab.center().y,
                count,
                mono(12.),
                if count == 0 {
                    DIM
                } else if i == 0 {
                    MINT
                } else {
                    VIOLET
                },
            );
            if active {
                hline(
                    &p,
                    tab.left(),
                    tab.bottom() - 1.,
                    tab.width(),
                    if i == 0 { MINT } else { VIOLET },
                );
            }
            let hint = if i == 1 {
                "Look for apps using more memory, sustained load or recurring CPU bursts. Click again for another finding."
            } else {
                "Show this PC’s recent highlights"
            };
            if response.on_hover_text(hint).clicked() {
                if i == 1 {
                    self.ask_patterns(Query::Patterns, None);
                } else {
                    self.show_patterns = false;
                    self.reset_scroll = true;
                    self.speak(Conversation::Question(Ask::Recap));
                }
            }
        }
        let top = y + heading * 2.;
        let separator = if self.show_patterns {
            let partial = self.process_report().partial;
            let message = if partial {
                "Partial list  ·  2,048 process limit"
            } else {
                "Running apps only  ·  Clears on exit"
            };
            left(
                &p,
                x + 3.,
                top + 12.,
                message,
                sans(12.),
                if partial { GOLD } else { MUTED },
            );
            top + 25.
        } else {
            let h = if short {
                76.
            } else if tight {
                84.
            } else {
                108.
            };
            let totals = rect(x, top, w, h);
            self.totals(ui, &p, totals);
            totals.bottom() + if tight { 3. } else { 7. }
        };
        hline(&p, x, separator, w, LINE);
        let list = Rect::from_min_max(
            pos2(r.left() + 3., separator + 3.),
            pos2(r.right() - 3., r.bottom() - 12.),
        );
        self.list(ui, list, tight, paused);
        hide
    }

    fn question(&mut self, ui: &mut Ui, p: &Painter, r: Rect) {
        let focus = ui.memory(|m| m.has_focus(input_id()));
        field(p, r, if focus { VIOLET } else { EDGE }, INSET);
        let submit = r.with_min_x(r.right() - 33.);
        let task_hint = self.tasks.context || self.wants_tasks();
        let input = TextEdit::singleline(&mut self.draft)
            .id(input_id())
            .char_limit(120)
            .hint_text(
                RichText::new(if task_hint {
                    "Ask about a task or host…"
                } else if self.swarm.is_some() {
                    "Ask Byte about Swarm…"
                } else {
                    "Ask Byte about this PC…"
                })
                .color(MUTED),
            )
            .desired_width(r.width() - 50.)
            .font(sans(13.5))
            .text_color(INK)
            .frame(Frame::NONE)
            .margin(0.);
        let response = ui.place(
            rect(r.left() + 10., r.center().y - 10., r.width() - 45., 20.),
            input,
        );
        // Floating panels have an invisible sizing pass. Focus the field
        // only once it can receive text, after the modal registers its layer.
        if self.focus_question && response.enabled() && ui.is_visible() {
            self.focus_question = false;
            response.request_focus();
        }
        // A paste and Enter can edit and clear a draft within one pass.
        self.input_changed |= response.changed();
        let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.draft.clear();
        }
        response.on_hover_text(if self.tasks.context || self.wants_tasks() {
            "Try “Which task uses the most RAM?”, “Where is Build running?” or “Task CPU on This PC”. Task answers use current readings only."
        } else if self.swarm.is_some() {
            "Live · Task CPU, task RAM, CPU for Python now, headroom, RAM. History · recap 30m, disk peak, efficiency 7d. Agents · who started Python, agent board, where to run 4 agents. Swarm questions and private answers pause viewer sharing."
        } else {
            "Try “task CPU”, “task RAM”, “which apps are growing?”, “CPU bursts”, “patterns 30m”, an app name or a PID. Typing pauses viewer sharing. Answers can appear in the viewer."
        });
        let send = click(ui, submit, "ask-byte");
        let color = if send.hovered() || !self.draft.is_empty() {
            MINT
        } else {
            MUTED
        };
        Glyph::Send.paint(p, submit.center(), 15., color);
        if send.on_hover_text("Ask Byte  [Enter]").clicked() || enter {
            if self.draft.trim().is_empty() {
                self.speak(if self.swarm.is_some() {
                    Conversation::Swarm(swarm::Question::Help)
                } else {
                    Conversation::Question(Ask::Help)
                });
            } else {
                self.ask();
                ui.ctx().request_repaint();
            }
            ui.memory_mut(|m| m.surrender_focus(input_id()));
        }
    }

    fn totals(&mut self, ui: &Ui, p: &Painter, r: Rect) {
        let row_h = r.height() / 4.;
        let t = &self.report;
        let pair = |values: Option<(u64, u64)>, first: &str, second: &str| {
            values.map_or_else(
                || (fmt::DASH.to_string(), fmt::DASH.to_string()),
                |(a, b)| {
                    (
                        format!("{first} {}", amount(a)),
                        format!("{second} {}", amount(b)),
                    )
                },
            )
        };
        let avg = |v: Option<f64>| fmt::percent(v.map(|n| n as f32));
        let rows = [
            (
                Glyph::Cpu,
                MINT,
                "Avg load",
                (format!("CPU {}", avg(t.cpu)), format!("GPU {}", avg(t.gpu))),
                Topic::Cpu,
                Ask::Load,
                "Time-weighted averages.",
            ),
            (
                Glyph::Network,
                CYAN,
                "Net total",
                pair(t.network, "↓", "↑"),
                Topic::Download,
                Ask::Network,
                "Estimated bytes downloaded and uploaded during observed intervals.",
            ),
            (
                Glyph::Drive,
                CORAL,
                "Disk total",
                pair(t.disk, "R", "W"),
                Topic::Read,
                Ask::Disk,
                "Estimated bytes read and written during observed intervals.",
            ),
            (
                Glyph::Bolt,
                GOLD,
                "Energy",
                t.energy.map_or_else(
                    || (String::new(), fmt::DASH.into()),
                    |(rail, v)| (rail.label().to_string(), wh(v)),
                ),
                Topic::Power,
                Ask::Energy,
                "Estimated watt-hours from the named meter. Gaps and pauses are excluded.",
            ),
        ];
        let mut picked = None;
        for (i, (glyph, c, label, (first, second), topic, ask, tip)) in rows.iter().enumerate() {
            let y = r.top() + (i as f32 + 0.5) * row_h;
            let cell = rect(r.left() - 4., y - row_h / 2., r.width() + 8., row_h);
            let response = click(ui, cell, ("byte-stat", i));
            if response.hovered() || response.has_focus() {
                fill(p, cell, RAISED);
            }
            glyph.paint(p, pos2(r.left() + 8., y), 16., *c);
            let partial = t.partial(*topic) || *topic == Topic::Cpu && t.partial(Topic::Gpu);
            let title = if partial {
                format!("{label}*")
            } else {
                label.to_string()
            };
            left(p, r.left() + 22., y, title, sans(12.5), MUTED);
            let space = (r.width() - 81.) / 2.;
            for (k, value) in [first, second].into_iter().enumerate() {
                let end = r.right() - (1 - k) as f32 * space;
                let size =
                    ((space - 4.) / (value.chars().count().max(1) as f32 * 0.61)).clamp(10.4, 12.0);
                right(p, end, y, value.as_str(), mono(size), INK);
            }
            let mut help = tip.to_string();
            if partial {
                if *topic == Topic::Cpu {
                    help.push_str(&format!(
                        " CPU data spans {}, GPU data spans {}.",
                        elapsed(t.duration(Topic::Cpu)),
                        elapsed(t.duration(Topic::Gpu))
                    ));
                } else {
                    help.push_str(&format!(
                        " Data spans {} of {} observed.",
                        elapsed(t.duration(*topic)),
                        elapsed(t.covered)
                    ));
                }
            }
            if response.on_hover_text(help).clicked() {
                picked = Some(*ask);
            }
        }
        if let Some(ask) = picked {
            self.speak(Conversation::Question(ask));
        }
    }

    fn list(&mut self, ui: &mut Ui, r: Rect, tight: bool, paused: bool) {
        if !r.is_positive() {
            return;
        }
        let count = if self.show_patterns {
            self.pattern_rows.len()
        } else {
            self.highlights.len()
        };
        if count == 0 {
            center(
                ui.painter(),
                r.center().x,
                r.center().y,
                if self.show_patterns {
                    if self.process_report().covered < 30. {
                        "Watching app activity…"
                    } else {
                        "No strong app patterns yet"
                    }
                } else if self.report.covered < 15.0 {
                    "Checking for spikes…"
                } else {
                    "No unusual activity detected"
                },
                sans(13.0),
                MUTED,
            );
            return;
        }
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt("byte-highlights")
                .max_rect(r)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(r);
        child.spacing_mut().item_spacing.y = 0.;
        let mut scroll = ScrollArea::vertical()
            .auto_shrink([false, false])
            .animated(false);
        if std::mem::take(&mut self.reset_scroll) {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let mut picked = None;
        let mut opened = None;
        let target = if tight { 45. } else { 54. };
        let rows = (r.height() / target)
            .round()
            .clamp(1., if self.show_patterns { 8. } else { 4. });
        let h = (r.height() / rows).clamp(39., 62.);
        scroll.show_rows(&mut child, h, count, |ui, range| {
            let p = ui.painter();
            let mut y = ui.cursor().min.y;
            for i in range {
                let item = rect(r.left() + 4., y, r.width() - 13., h);
                let (ask, res, c, title, detail, stamp, lead) = if self.show_patterns {
                    let f = &self.process_report().findings[self.pattern_rows[i]];
                    let id = process_key(f);
                    let (label, value) = patterns::label(f.kind);
                    let c = match f.kind {
                        Kind::MemoryGrowth { .. } | Kind::LargeMemory { .. } => BLUE,
                        Kind::SustainedGpu { .. } => VIOLET,
                        Kind::HeavyWrites { .. } => GOLD,
                        Kind::HeavyNetwork { .. } => CYAN,
                        Kind::CpuBursts { .. } => CORAL,
                        _ => MINT,
                    };
                    let res = click(ui, item, ("process-pattern", id)).on_hover_text(format!(
                        "{}  ·  PID {}\nAsk Byte about this pattern",
                        voice::clean_name(&f.name),
                        f.pid
                    ));
                    (
                        Conversation::Patterns(Query::Patterns, Some(id)),
                        res,
                        c,
                        voice::clean_name(&f.name),
                        format!("{label}  ·  {}", elapsed(f.observed)),
                        value,
                        Some(Lead::Process(f.pid, f.started)),
                    )
                } else {
                    let f = &self.report.findings[self.highlights[i]];
                    let (topic, change) = key(f);
                    let (title, detail) = voice::event(f);
                    let stamp = if change {
                        "window".into()
                    } else if paused {
                        if f.age < 2. {
                            "at pause".into()
                        } else {
                            format!("{} prior", elapsed(f.age as f64))
                        }
                    } else if matches!(f.pattern, Pattern::Busy { .. }) && f.age == 0. {
                        "ongoing".into()
                    } else {
                        voice::when(f.age)
                    };
                    let res = click(ui, item, ("event", topic, change))
                        .on_hover_text("Ask Byte about this reading");
                    (
                        Conversation::Selected(topic, change),
                        res,
                        color(topic),
                        title,
                        detail,
                        stamp,
                        voice::leader(f).map(|name| Lead::Name(name.to_owned())),
                    )
                };
                let selected = match (self.talk, ask) {
                    (Conversation::Patterns(_, Some(a)), Conversation::Patterns(_, Some(b))) => {
                        a == b
                    }
                    _ => self.talk == ask,
                };
                if selected {
                    field(p, item, blend(EDGE, c, 0.36), blend(PANEL, c, 0.09));
                } else if res.hovered() || res.has_focus() {
                    field(p, item, EDGE, RAISED);
                }
                let x = r.left() + 18.;
                let end = r.right() - 13.;
                let mid = y + h * 0.5;
                let offset = if tight { 9. } else { 10.5 };
                if i != 0 {
                    vline(p, x, y, h * 0.5 - 6., EDGE);
                }
                if i + 1 < count {
                    vline(p, x, mid + 6., h * 0.5 - 6., EDGE);
                }
                fill(p, rect(x - 3., mid - 3., 7., 7.), c);
                let time = right(p, end, mid - offset, stamp, mono(12.0), MUTED);
                fit(
                    p,
                    rect(x + 14., mid - offset - 10., time.left() - x - 18., 20.),
                    &title,
                    sans(13.5),
                    c,
                    false,
                );
                fit(
                    p,
                    rect(
                        x + 14.,
                        mid + offset - 10.,
                        end - x - 14. - if lead.is_some() { 20. } else { 0. },
                        20.,
                    ),
                    &detail,
                    mono(12.),
                    INK,
                    false,
                );
                if let Some(lead) = lead {
                    let button = rect(end - 17., mid + offset - 11., 25., 22.);
                    let open = click(ui, button, ("open-lead", i));
                    let hot = open.hovered() || open.has_focus();
                    if hot {
                        field(p, button, c, RAISED);
                    }
                    let ink = if hot { BRIGHT } else { MUTED };
                    Glyph::ArrowRight.paint(p, button.center(), 11., ink);
                    let hint = match &lead {
                        Lead::Process(..) => "Open process details".to_owned(),
                        Lead::Name(name) => {
                            format!("Find {} in Processes", voice::clean_name(name))
                        }
                    };
                    if open.on_hover_text(hint).clicked() {
                        opened = Some(lead);
                    }
                }
                if res.clicked() {
                    picked = Some(ask);
                }
                y += h;
            }
        });
        if opened.is_some() {
            self.lead = opened;
        } else if let Some(choice) = picked {
            self.speak(choice);
        }
    }
}

fn key(f: &Finding) -> (Topic, bool) {
    (f.topic, matches!(f.pattern, Pattern::MemoryChange { .. }))
}
fn color(t: Topic) -> Color32 {
    use Topic::*;
    match t {
        Cpu => MINT,
        Gpu | Vram => VIOLET,
        Memory => BLUE,
        Download => CYAN,
        Upload => PINK,
        Read => CORAL,
        Write | Power => GOLD,
    }
}

//! Byte inspects the rolling host journal and, while the container view
//! is open, a summary of that view's most recent snapshot.
mod containers;
mod voice;
use super::{format as fmt, glyph::Glyph, style::*};
use crate::insights::{Finding, Journal, Pattern, Report, Topic};
use eframe::egui::*;
use std::time::{Duration, Instant};
use voice::{Ask, Speech, amount, elapsed, wh};

pub const WINDOWS: [u64; 3] = [900, 1800, 3600];
const ANIMATION: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/byte.rgba"));

pub fn input_id() -> Id {
    Id::unique("byte-question")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Conversation {
    Auto,
    Selected(Topic, bool),
    Question(Ask),
}

pub struct Byte {
    pub enabled: bool,
    pub window: u64,
    pub journal: Journal,
    report: Report,
    containers: Option<containers::Summary>,
    texture: TextureHandle,
    draft: String,
    last: Option<Instant>,
    highlights: Vec<usize>,
    talk: Conversation,
    next: usize,
    turn: f64,
    next_blink: Instant,
    blinking: bool,
    speech: Speech,
    reset_scroll: bool,
}

const CHATTER: [Ask; 8] = [
    Ask::Recap,
    Ask::Apps,
    Ask::Network,
    Ask::Spikes,
    Ask::Energy,
    Ask::Change,
    Ask::Disk,
    Ask::Temperatures(None),
];

impl Byte {
    pub fn new(ctx: &Context, enabled: bool, window: u64) -> Self {
        let texture = ctx.load_texture(
            "Byte's desk",
            ColorImage::from_rgba_unmultiplied([160, 56 * 5], ANIMATION),
            TextureOptions::NEAREST,
        );
        Self {
            enabled,
            window,
            journal: Journal::default(),
            report: Report::default(),
            containers: None,
            texture,
            draft: String::new(),
            last: None,
            highlights: Vec::new(),
            talk: Conversation::Auto,
            next: 0,
            turn: 0.,
            next_blink: Instant::now() + Duration::from_secs(28),
            blinking: false,
            speech: voice::answer(Ask::Recap, &Report::default(), None),
            reset_scroll: true,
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
        self.speech = match choice {
            Conversation::Auto => {
                voice::answer(CHATTER[self.next % CHATTER.len()], &self.report, None)
            }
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
        let previous = self.speech.text.clone();
        for _ in 0..CHATTER.len() {
            self.next = self.next.wrapping_add(1);
            let topic = CHATTER[self.next % CHATTER.len()];
            let skip = match topic {
                Ask::Temperatures(_) => {
                    self.report.cpu_peak_c.is_none() && self.report.gpu_peak_c.is_none()
                }
                Ask::Apps => self.report.cpu_leader.is_none() && self.report.gpu_leader.is_none(),
                Ask::Change => self.report.memory_delta.is_none(),
                Ask::Energy => self.report.energy.is_none(),
                Ask::Disk => self.report.disk.is_none(),
                Ask::Network => self.report.network.is_none(),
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
        self.speak(Conversation::Auto);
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
        } else if !matches!(self.talk, Conversation::Question(Ask::Containers(_))) {
            // A host reading cannot refresh a container snapshot.
            self.speak(self.talk);
        }
    }

    fn ask(&mut self) {
        if self.draft.trim().is_empty() {
            return;
        }
        let (ask, span) = voice::parse(&self.draft);
        self.draft.clear();
        if let Some(w) = span {
            self.reset_window(w);
        }
        self.speak(Conversation::Question(ask));
    }

    /// Start blinks on an existing repaint. The only additional wakeup
    /// needed is for the end of the blink in a non-animating modal.
    fn blink(&mut self, ctx: &Context, now: Instant) -> bool {
        if now < self.next_blink {
            return self.blinking;
        }
        self.blinking = !self.blinking;
        let wait = if self.blinking {
            Duration::from_millis(115)
        } else {
            Duration::from_secs(31)
        };
        self.next_blink = now + wait;
        if self.blinking {
            ctx.request_repaint_after(wait);
        }
        self.blinking
    }
    pub fn draw(&mut self, ui: &mut Ui, r: Rect, motion: bool, paused: bool) -> bool {
        if !ui.input(|i| i.pointer.primary_down()) {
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
        left(
            &p,
            title.right() + 11.,
            y + 1.,
            "Activity guide",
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
        let picture = click(ui, scene, "cycle-byte");
        let pose = if paused {
            4
        } else if !motion {
            0
        } else if picture.hovered() {
            1
        } else if self.blink(ui.ctx(), Instant::now()) {
            4
        } else {
            self.speech.pose
        };
        let v = pose as f32 * 0.2;
        p.image(
            self.texture.id(),
            scene,
            Rect::from_min_max(pos2(0., v), pos2(1., v + 0.2)),
            Color32::WHITE,
        );
        hline(&p, scene.left(), scene.top(), scene.width(), EDGE);
        hline(&p, scene.left(), scene.bottom(), scene.width(), EDGE);
        if picture.on_hover_text("Next observation").clicked() {
            self.cycle();
        }
        let bubble = rect(x, scene.bottom() + 10., w, if tight { 70. } else { 85. });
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
        let line = if paused {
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
        let long_reply = matches!(self.talk, Conversation::Question(Ask::Containers(_)))
            && galley.size().y > area.height();
        if long_reply {
            // Multiple engines can exceed the narrowest speech bubble.
            // Keep the full per-engine breakdown available on hover.
            let mut job =
                epaint::text::LayoutJob::simple(line.clone(), sans(size), BRIGHT, area.width());
            job.wrap.max_rows = if tight { 3 } else { 4 };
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
        {
            let cell_width = (w + 5.) / 3.;
            for (i, (ask, label)) in [
                (Ask::Recap, "Recap"),
                (Ask::Spikes, "Spikes"),
                (Ask::Apps, "Top apps"),
            ]
            .into_iter()
            .enumerate()
            {
                let cell = rect(x + i as f32 * cell_width, y, cell_width - 5., 23.);
                let res = click(ui, cell, ("prompt", i));
                let hot =
                    res.hovered() || res.has_focus() || self.talk == Conversation::Question(ask);
                field(
                    &p,
                    cell,
                    if hot { VIOLET } else { EDGE },
                    if hot { rgb(0x292748) } else { RAISED },
                );
                center(
                    &p,
                    cell.center().x,
                    cell.center().y,
                    label,
                    sans(12.0),
                    if hot { BRIGHT } else { INK },
                );
                if res.clicked() {
                    self.speak(Conversation::Question(ask));
                }
            }
            y += 30.;
        }
        y += if tight { 2. } else { 4. };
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
            if paused { "At pause" } else { "Local only" },
            sans(12.5),
            MUTED,
        );
        ui.interact(info.expand(3.),ui.scope_id().with("about-byte"),Sense::hover())
            .on_hover_text("Byte uses local rules and records up to one hour in memory. Gaps and pauses are excluded. No data is sent or saved. Energy and traffic are integrated estimates.");
        hline(&p, x, y + 13., w, LINE);
        let row_h = if tight { 21. } else { 27. };
        let top = y + 17.;
        self.totals(ui, &p, rect(x, top, w, 4. * row_h));
        let y = top + 4. * row_h + if tight { 5. } else { 11. };
        hline(&p, x, y, w, LINE);
        let heading = if tight { 16. } else { 22. };
        left(&p, x, y + heading, "HIGHLIGHTS", pixel(20.), BRIGHT);
        let count = self.highlights.len();
        right(
            &p,
            right_edge,
            y + heading,
            if count == 0 {
                String::new()
            } else {
                count.to_string()
            },
            mono(12.0),
            MUTED,
        );
        let list = Rect::from_min_max(
            pos2(r.left() + 3., y + heading * 2.),
            pos2(r.right() - 3., r.bottom() - 12.),
        );
        self.list(ui, list, tight, paused);
        hide
    }

    fn question(&mut self, ui: &mut Ui, p: &Painter, r: Rect) {
        let focus = ui.memory(|m| m.has_focus(input_id()));
        field(p, r, if focus { VIOLET } else { EDGE }, INSET);
        let submit = r.with_min_x(r.right() - 33.);
        let input = TextEdit::singleline(&mut self.draft)
            .id(input_id())
            .char_limit(120)
            .hint_text(RichText::new("Ask Byte about this PC…").color(MUTED))
            .desired_width(r.width() - 50.)
            .font(sans(13.5))
            .text_color(INK)
            .frame(Frame::NONE)
            .margin(0.);
        let response = ui.place(
            rect(r.left() + 10., r.center().y - 10., r.width() - 45., 20.),
            input,
        );
        let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.draft.clear();
        }
        response.on_hover_text("Try “what happened?”, “CPU 30m”, “container CPU”, “writes” or “energy 1h”. Questions stay on this PC.");
        let send = click(ui, submit, "ask-byte");
        let color = if send.hovered() || !self.draft.is_empty() {
            MINT
        } else {
            MUTED
        };
        Glyph::Send.paint(p, submit.center(), 15., color);
        if send.on_hover_text("Ask Byte  [Enter]").clicked() || enter {
            if self.draft.trim().is_empty() {
                self.speak(Conversation::Question(Ask::Help));
            } else {
                self.ask();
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
                "Time-weighted averages. GPU refers to the primary adapter.",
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
        if self.highlights.is_empty() {
            center(
                ui.painter(),
                r.center().x,
                r.center().y,
                if self.report.covered < 15.0 {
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
        let target = if tight { 45. } else { 54. };
        let rows = (r.height() / target).round().clamp(1., 4.);
        let h = (r.height() / rows).clamp(39., 62.);
        scroll.show_rows(&mut child, h, self.highlights.len(), |ui, range| {
            let p = ui.painter();
            let mut y = ui.cursor().min.y;
            for i in range {
                let f = &self.report.findings[self.highlights[i]];
                let (topic, change) = key(f);
                let ask = Conversation::Selected(topic, change);
                let item = rect(r.left() + 4., y, r.width() - 13., h);
                let res = click(ui, item, ("event", topic, change));
                let c = color(topic);
                if self.talk == ask {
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
                if i + 1 < self.highlights.len() {
                    vline(p, x, mid + 6., h * 0.5 - 6., EDGE);
                }
                fill(p, rect(x - 3., mid - 3., 7., 7.), c);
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
                    rect(x + 14., mid + offset - 10., end - x - 14., 20.),
                    &detail,
                    mono(12.),
                    INK,
                    false,
                );
                if res.on_hover_text("Ask Byte about this reading").clicked() {
                    picked = Some(ask);
                }
                y += h;
            }
        });
        if let Some(choice) = picked {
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

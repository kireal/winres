//! One frozen report drives every track, event and guide readout. Navigation
//! never queries SQLite or reorders hosts. Only an explicit reload reads again.
use super::{byte::Byte, detail::action, format as fmt, glyph::Glyph, style::*};
use crate::archive::{
    analysis::{self, Event, Host, Kind, Report, Usage},
    cli::Profile,
    local_stamp as stamp,
};
use eframe::egui::*;
use std::{sync::mpsc, time::Duration};

mod tasks;
#[cfg(test)]
mod tests;
mod tracks;

type Answer = Result<Report, &'static str>;
pub(super) struct State {
    minutes: usize,
    profile: Profile,
    pending: Option<mpsc::Receiver<Answer>>,
    discard: bool,
    result: Option<Answer>,
    replay: Replay,
    tasks: Option<tasks::View>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            minutes: 60,
            profile: Profile::RustBuild,
            pending: None,
            discard: false,
            result: None,
            replay: Replay::default(),
            tasks: None,
        }
    }
}

impl State {
    fn invalidate(&mut self) {
        self.discard = self.pending.is_some();
        // Both lists can reorder between queries. Restore a selection by
        // identity after the new range loads.
        if let Some(Ok(data)) = self.result.take()
            && let Some(host) = data.hosts.get(self.replay.host)
        {
            let app = data.apps.get(self.replay.app).map(|a| a.name.clone());
            self.replay.restore = Some((host.id, app));
        }
        self.replay.next = None;
    }

    pub(super) fn is_tasks(&self) -> bool {
        self.tasks.is_some()
    }

    pub(super) fn tasks_live(&self) -> bool {
        self.tasks.as_ref().is_some_and(|v| v.frozen.is_none())
    }

    pub(super) fn tracked_task(&self) -> Option<Id> {
        self.tasks
            .as_ref()
            .filter(|v| v.frozen.is_none())
            .and_then(|v| v.open)
    }

    pub(super) fn open_tasks(&mut self) {
        self.tasks = Some(Default::default());
        self.replay.next = None;
    }

    pub(super) fn dismiss(&mut self) {
        self.tasks = None;
        if self.pending.is_some() || self.result.is_some() {
            self.invalidate();
            self.replay = Replay::default();
            self.poll();
        }
    }

    fn poll(&mut self) {
        let Some(rx) = self.pending.as_ref() else {
            return;
        };
        let answer = match rx.try_recv() {
            Ok(answer) => answer,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("Report interrupted. Try refreshing."),
        };
        self.pending = None;
        if !self.discard {
            if let Ok(data) = &answer {
                self.replay.select_latest(data);
            }
            self.result = Some(answer);
        }
    }

    fn load(&mut self, ctx: &Context, private: bool) {
        self.poll();
        if self.result.is_some() || self.pending.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (minutes, need) = (self.minutes, self.profile.need());
        let wake = ctx.clone();
        self.discard = false;
        match std::thread::Builder::new()
            .name("Swarm report".into())
            .spawn(move || {
                let _ = tx.send(analysis::read(
                    minutes,
                    need,
                    analysis::Detail::WithApps,
                    private,
                ));
                wake.request_repaint();
            }) {
            Ok(_) => self.pending = Some(rx),
            Err(_) => self.result = Some(Err("Could not start the history reader.")),
        }
    }

    pub(super) fn snapshot_ready(&mut self, ctx: &Context, private: bool) -> bool {
        self.load(ctx, private);
        self.result.is_some()
    }

    /// Return true only on an explicit request to open History settings.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        y: f32,
        guide: &Byte,
        private: bool,
        recording: crate::archive::Mode,
    ) -> bool {
        let pal = palette(ui.ctx());
        let x = area.right() - 307.;
        for (i, (label, minutes)) in [("1h", 60), ("24h", 1440), ("7d", 10080)]
            .into_iter()
            .enumerate()
        {
            if choice(
                ui,
                rect(x + i as f32 * 52., y - 14., 50., 28.),
                "report-range",
                label,
                self.minutes == minutes,
            ) && minutes != self.minutes
            {
                self.minutes = minutes;
                self.invalidate();
            }
        }
        if action(
            ui,
            rect(x + 166., y - 14., 100., 28.),
            "Refresh",
            Glyph::Time,
        ) {
            self.invalidate();
        }
        self.load(ui.ctx(), private);
        let msg = match self.result.as_ref() {
            None => "Reading saved activity…",
            Some(Err(analysis::NO_HISTORY)) => {
                let c = area.center();
                let p = ui.painter();
                let off = recording == crate::archive::Mode::Off;
                guide.avatar(p, Rect::from_center_size(c - vec2(0., 79.), vec2(64., 64.)));
                let (heading, subtitle) = if off {
                    (
                        "No history saved yet",
                        "Choose what to record on this PC. You can save load without process names.",
                    )
                } else {
                    (
                        "Waiting for the first reading",
                        "Leave WinRes running for a minute, then refresh this report.",
                    )
                };
                center(p, c.x, c.y - 16., heading, sans(19.), pal.bright);
                center(p, c.x, c.y + 13., subtitle, sans(14.), pal.text);
                center(
                    p,
                    c.x,
                    c.y + 37.,
                    "Compare CPU, RAM, disk and network activity across hosts for up to a week.",
                    sans(13.),
                    pal.muted,
                );
                return action(
                    ui,
                    rect(c.x - 84., c.y + 69., 168., 32.),
                    "History settings",
                    Glyph::Time,
                );
            }
            Some(Err(reason)) => reason,
            Some(Ok(data)) if data.hosts.is_empty() => {
                "No activity saved in this range. Try 7d or check Settings → History."
            }
            Some(Ok(data)) => {
                let dates = format!(
                    "{}  –  {}  local",
                    stamp(data.start_ms, true),
                    stamp(data.end_ms, true)
                );
                let width = x - area.left() - 410.;
                let dates = if width < 220. {
                    format!("To {}", stamp(data.end_ms, true))
                } else {
                    dates
                };
                fit(
                    ui.painter(),
                    rect(area.left() + 401., y - 11., width, 22.),
                    &dates,
                    mono(12.),
                    pal.muted,
                    false,
                );
                self.replay.draw(ui, area, guide, data, &mut self.profile);
                return false;
            }
        };
        let c = area.center();
        Glyph::Time.paint(ui.painter(), c - vec2(0., 32.), 32., pal.accent);
        center(ui.painter(), c.x, c.y + 12., msg, sans(15.), pal.text);
        if self.pending.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
        }
        false
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Metric {
    #[default]
    Cpu,
    Ram,
    Disk,
    Network,
    Fit(Profile),
    App,
    AppCpu,
    AppMemory,
}

#[derive(Default)]
struct Replay {
    metric: Metric,
    host: usize,
    bin: usize,
    app: usize,
    restore: Option<(i64, Option<String>)>,
    event: Option<usize>,
    next: Option<f64>,
    reveal: bool,
    offset: f32,
}

impl Replay {
    fn select_latest(&mut self, data: &Report) {
        let metric = self.metric;
        let restore = self.restore.take();
        *self = Self {
            metric,
            reveal: true,
            ..Default::default()
        };
        // A paused recorder can have a long empty tail. Keep the original
        // full time scale but start at the last observed bin.
        self.bin = data
            .hosts
            .iter()
            .filter_map(|h| h.points.iter().rposition(|p| p.coverage_pct > 0.))
            .max()
            .unwrap_or(0);
        self.host = data
            .hosts
            .iter()
            .position(|h| h.points.get(self.bin).is_some_and(|u| u.coverage_pct > 0.))
            .unwrap_or(0);
        if let Some((host, app)) = restore {
            if let Some(i) = data.hosts.iter().position(|h| h.id == host) {
                self.host = i;
            }
            if let Some(i) = data.apps.iter().position(|a| Some(&a.name) == app.as_ref()) {
                self.app = i;
            }
        }
    }

    fn seek(&mut self, bin: usize, host: usize) {
        self.next = None;
        self.event = None;
        self.bin = bin;
        self.host = host;
    }

    fn jump(&mut self, data: &Report, id: usize) {
        let e = &data.events[id];
        if let Some(host) = data.hosts.iter().position(|h| h.id == e.host) {
            let offset = (e.at_ms - data.start_ms) / 60_000;
            self.seek(offset as usize / data.step_minutes, host);
            self.metric = match e.kind {
                Kind::CpuJump => Metric::Cpu,
                Kind::DiskPeak => Metric::Disk,
            };
            self.event = Some(id);
            self.reveal = true;
        }
    }

    fn navigate(&mut self, ui: &Ui, bar: Rect, data: &Report) {
        let n = data.hosts[0].points.len();
        let now = ui.input(|i| i.time);
        let x = bar.right();
        let play = self.next.is_some();
        if action(
            ui,
            rect(x - 114., bar.top(), 114., bar.height()),
            if play { "Pause" } else { "Replay" },
            if play { Glyph::Pause } else { Glyph::Play },
        ) {
            self.next = if play {
                None
            } else {
                self.event = None;
                if self.bin + 1 == n {
                    self.bin = 0;
                }
                Some(now + 0.4)
            };
        }
        let arrow = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if choice(
            ui,
            rect(x - 204., bar.top(), 38., bar.height()),
            "prev-bin",
            "←",
            false,
        ) || arrow(Key::ArrowLeft)
        {
            self.seek(self.bin.saturating_sub(1), self.host);
        }
        if choice(
            ui,
            rect(x - 163., bar.top(), 38., bar.height()),
            "next-bin",
            "→",
            false,
        ) || arrow(Key::ArrowRight)
        {
            self.seek((self.bin + 1).min(n - 1), self.host);
        }
        for (key, d) in [(Key::ArrowUp, -1), (Key::ArrowDown, 1)] {
            if arrow(key) {
                self.seek(
                    self.bin,
                    self.host.saturating_add_signed(d).min(data.hosts.len() - 1),
                );
                self.reveal = true;
            }
        }
        if let Some(at) = self.next {
            if now >= at {
                self.bin = (self.bin + 1).min(n - 1);
                self.next = (self.bin + 1 < n).then_some(now + 0.4);
            }
            if let Some(at) = self.next {
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f64((at - now).max(0.)));
            }
        }
    }

    fn draw(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        guide: &Byte,
        data: &Report,
        profile: &mut Profile,
    ) {
        let x = area.left();
        let top = area.top();
        let wide = area.height() >= 560.;
        let summary_h = if wide { 80. } else { 66. };
        totals(ui, rect(x, top + 8., area.width(), summary_h), data);
        let bar = rect(x, top + summary_h + 18., area.width(), 30.);
        self.navigate(ui, bar, data);
        let mut next = x;
        let apps = if self.metric.is_app() {
            self.metric
        } else {
            Metric::AppCpu
        };
        for (m, label, width) in [
            (Metric::Cpu, "CPU", 66.),
            (Metric::Ram, "Free RAM", 98.),
            (Metric::Disk, "Disk I/O", 98.),
            (Metric::Network, "Network", 92.),
            (Metric::Fit(*profile), "Job fit", 92.),
            (apps, "Apps", 72.),
        ] {
            if choice(
                ui,
                rect(next, bar.top(), width, bar.height()),
                "tracks",
                label,
                self.metric == m,
            ) {
                self.metric = m;
                self.event = None;
            }
            next += width + 5.;
        }
        let line = rect(x, bar.bottom() + 3., area.width(), 32.);
        self.options(ui, line, data, profile);
        // Process clicks before drawing the tracks, so a jump and its evidence
        // always refer to the same instant, including in a paused window.
        self.highlights(ui, rect(x, area.bottom() - 32., area.width(), 32.), data);
        let note = rect(
            x,
            area.bottom() - (if wide { 125. } else { 112. }),
            area.width(),
            if wide { 83. } else { 70. },
        );
        self.tracks(
            ui,
            area.with_min_y(line.bottom() + 2.)
                .with_max_y(note.top() - 10.),
            data,
        );
        self.note(ui, note, data, guide);
    }

    fn options(&mut self, ui: &mut Ui, line: Rect, data: &Report, profile: &mut Profile) {
        let pal = palette(ui.ctx());
        let mut x = line.left();
        let y = line.center().y;
        let text = match self.metric {
            Metric::Fit(_) => {
                for option in Profile::ALL {
                    let width = option.name().len() as f32 * 8. + 18.;
                    if choice(
                        ui,
                        rect(x, y - 13., width, 26.),
                        "fit-profile",
                        option.name(),
                        *profile == option,
                    ) {
                        *profile = option;
                        self.metric = Metric::Fit(option);
                        ui.ctx().request_repaint();
                    }
                    x += width + 4.;
                }
                let [cpu, ram, disk] = profile.need();
                format!("Matching / covered min   ·   {cpu} CPUs   {ram} GiB RAM   {disk} GiB disk")
            }
            Metric::App | Metric::AppCpu | Metric::AppMemory if !data.apps.is_empty() => {
                let mut picker = ui.new_child(
                    UiBuilder::new()
                        .id_salt("select-app")
                        .max_rect(rect(x, y - 13., 224., 26.))
                        .layout(Layout::left_to_right(Align::Center)),
                );
                picker.spacing_mut().interact_size.y = 26.;
                // The native combo uses button colors, independently of the
                // popup's menu fill. Match the adjacent track controls.
                let visuals = picker.visuals_mut();
                let widgets = &mut visuals.widgets;
                for (state, fill, edge) in [
                    (&mut widgets.inactive, pal.raised, pal.edge),
                    (&mut widgets.hovered, pal.hover, pal.accent),
                    (&mut widgets.active, pal.active_bg, pal.active_edge),
                    (&mut widgets.open, pal.active_bg, pal.active_edge),
                ] {
                    state.weak_bg_fill = fill;
                    state.bg_stroke = Stroke::new(1., edge);
                    state.corner_radius = visuals.menu_corner_radius;
                }
                widgets.open.fg_stroke.color = pal.accent;
                ComboBox::from_id_salt("sampled-names")
                    .width(224.)
                    .truncate()
                    .selected_text(&data.apps[self.app].name)
                    .show_ui(&mut picker, |ui| {
                        for (i, a) in data.apps.iter().enumerate() {
                            ui.selectable_value(&mut self.app, i, &a.name);
                        }
                    });
                x += 232.;
                for (mode, label) in [
                    (Metric::AppCpu, "CPU %"),
                    (Metric::AppMemory, "RAM"),
                    (Metric::App, "Seen"),
                ] {
                    if choice(ui, rect(x, y - 13., 64., 26.), "app-metric", label, self.metric == mode) {
                        self.metric = mode;
                    }
                    x += 68.;
                }
                x += 6.;
                let a = &data.apps[self.app];
                let unit = match self.metric {
                    Metric::AppCpu => "Mean host CPU when listed",
                    Metric::AppMemory => "Peak RAM when listed",
                    _ => "Seen / sampled min",
                };
                let noun = if a.appearances == 1 { "appearance" } else { "appearances" };
                format!("{unit}  ·  {} {noun}", a.appearances)
            }
            Metric::App | Metric::AppCpu | Metric::AppMemory => {
                "No saved names here. Load + processes keeps sampled CPU leaders for seven days."
                    .into()
            }
            Metric::Cpu => "Move over a track or use the arrow keys. Dim bars are partial. Hatching marks gaps.".into(),
            Metric::Ram => format!("Minimum available RAM   ·   Shared scale  0–{:.1} GiB   ·   Hatching marks gaps",self.metric.scale(data, self.app)),
            Metric::Disk | Metric::Network => {
                let direction=if self.metric==Metric::Disk {"Reads + writes"} else {"Downloads + uploads"};
                format!("{direction}   ·   Shared scale  0–{}   ·   Hatching marks gaps",fmt::rate(self.metric.scale(data, self.app).round() as u64))
            },
        };
        let end = line.right();
        right(
            ui.painter(),
            end,
            y,
            format!("{} min / bar", data.step_minutes),
            mono(12.),
            pal.muted,
        );
        fit(
            ui.painter(),
            rect(x, y - 12., end - 115. - x, 24.),
            &text,
            sans(13.),
            pal.text,
            false,
        );
    }

    fn highlights(&mut self, ui: &Ui, r: Rect, data: &Report) {
        let pal = palette(ui.ctx());
        let w = (r.width() - 10.) / 2.;
        for (i, kind) in [Kind::CpuJump, Kind::DiskPeak].into_iter().enumerate() {
            let area = rect(r.left() + i as f32 * (w + 10.), r.top(), w, r.height());
            let size = |e: &Event| e.value - e.baseline.unwrap_or(0.);
            let best = data
                .events
                .iter()
                .enumerate()
                .filter(|(_, e)| e.kind == kind)
                .max_by(|(_, a), (_, b)| size(a).total_cmp(&size(b)));
            let Some((id, e)) = best else {
                let msg = if i == 0 {
                    "No qualifying CPU rise of 20+ points"
                } else {
                    "No disk peak with enough coverage"
                };
                center(
                    ui.painter(),
                    area.center().x,
                    area.center().y,
                    msg,
                    sans(13.),
                    pal.muted,
                );
                continue;
            };
            let name = data
                .hosts
                .iter()
                .find(|h| h.id == e.host)
                .map_or("", |h| h.name.as_str());
            let (label, color, hint) = match e.kind {
                Kind::CpuJump => (
                    format!("CPU jump  +{:.0} pts", size(e)),
                    pal.accent,
                    "Compare this minute with the preceding five minutes on this host.",
                ),
                Kind::DiskPeak => (
                    format!("Peak I/O  {}", fmt::rate(e.value as u64)),
                    pal.danger,
                    "Highest measured disk read + write rate over a well-covered minute.",
                ),
            };
            let when = stamp(e.at_ms, data.minutes > 1440);
            let response = click(ui, area, ("report-jump", i));
            let hot = response.hovered() || response.has_focus() || self.event == Some(id);
            let p = ui.painter();
            field(
                p,
                area,
                if hot { color } else { pal.edge },
                if hot {
                    blend(pal.raised, color, 0.08)
                } else {
                    pal.raised
                },
            );
            Glyph::ArrowRight.paint(p, pos2(area.left() + 18., area.center().y), 14., color);
            // A weekly timestamp also includes the date. Keep room for the
            // host suffix that distinguishes otherwise identical events.
            let sep = if w < 500. { " · " } else { "   ·   " };
            fit(
                p,
                area.with_min_x(area.left() + 34.)
                    .with_max_x(area.right() - 9.),
                &format!("{label}{sep}{when}{sep}{name}"),
                mono(12.5),
                if hot { pal.bright } else { pal.text },
                false,
            );
            if response
                .on_hover_text(format!("{name} · {when}\n{hint}"))
                .clicked()
            {
                self.jump(data, id);
                ui.ctx().request_repaint();
            }
        }
    }

    fn note(&self, ui: &Ui, area: Rect, data: &Report, guide: &Byte) {
        let pal = palette(ui.ctx());
        let h = &data.hosts[self.host];
        let u = &h.points[self.bin];
        let time = data.start_ms + (data.step_minutes * self.bin) as i64 * 60_000;
        let (when, headline, evidence) = if let Some(e) =
            self.event.and_then(|id| data.events.get(id))
        {
            let change = if let Some(base) = e.baseline {
                format!(
                    "CPU rose from {base:.1}% over the prior 5 min to {:.1}% in this minute.",
                    e.value
                )
            } else {
                format!(
                    "Disk read + write peaked at {} over this minute.",
                    fmt::rate(e.value as u64)
                )
            };
            let sample = if e.leaders.is_empty() {
                "No CPU leaders saved for this minute.".into()
            } else {
                format!("CPU leaders at that time only  ·  {}", e.leaders.join(", "))
            };
            (stamp(e.at_ms, true), change, sample)
        } else {
            let at = if data.step_minutes == 1 {
                stamp(time, true)
            } else {
                format!(
                    "{}–{}",
                    stamp(time, true),
                    stamp(time + data.step_minutes as i64 * 60_000, false)
                )
            };
            let description = self.describe(data, u);
            let evidence = match u.leader.as_deref() {
                Some(s) => format!("Sampled CPU leader  ·  {s}"),
                None if u.coverage_pct == 0. => "Missing time is excluded from utilization.".into(),
                None => "No CPU leaders saved for this interval.".into(),
            };
            (at, description, evidence)
        };
        let p = ui.painter();
        panel(p, area, pal.edge, pal.inset);
        let y = area.center().y;
        guide.avatar(p, rect(area.left() + 12., y - 24., 48., 48.));
        let x = area.left() + 74.;
        let name = left(p, x, y - 11., &when, mono(13.), pal.warning);
        let label = format!("{}   ·   {headline}", h.name);
        fit(
            p,
            rect(
                name.right() + 14.,
                y - 22.,
                area.right() - name.right() - 27.,
                22.,
            ),
            &label,
            sans(14.),
            pal.bright,
            false,
        );
        fit(
            p,
            rect(x, y, area.right() - x - 14., 24.),
            &evidence,
            sans(13.),
            pal.muted,
            false,
        );
        ui.interact(area, ui.scope_id().with("report-note"), Sense::hover())
            .on_hover_text(format!("{when} local · {label}\n{evidence}"));
    }

    fn describe(&self, data: &Report, u: &Usage) -> String {
        if self.metric.is_app()
            && let Some(a) = data.apps.get(self.app)
            && let Some(seen) = Metric::App.value(u, self.app)
        {
            if seen == 0. {
                return format!(
                    "{}  ·  Unlisted in {} sampled min",
                    a.name, u.process_minutes
                );
            }
            return format!(
                "{}  ·  {} sampled min  ·  {} host CPU when listed  ·  {} peak RAM",
                a.name,
                Metric::App.label(u, self.app),
                Metric::AppCpu.label(u, self.app),
                Metric::AppMemory.label(u, self.app)
            );
        }
        if u.coverage_pct == 0. {
            return "No readings for this interval.".into();
        }
        if self.metric.is_app() {
            return "No application samples for this interval.".into();
        }
        if matches!(self.metric, Metric::Fit(_)) && u.eligible_minutes == 0 {
            return "Too little coverage to check this profile. Each resource needs 80% of a minute.".into();
        }
        let spare = u
            .avg_spare_cores
            .map_or_else(|| fmt::DASH.into(), |v| format!("{v:.1}"));
        let memory = Metric::Ram.label(u, 0);
        let disk = u
            .min_free_disk_gib
            .map_or_else(|| fmt::DASH.into(), |v| format!("{v:.1} GiB"));
        format!("{spare} spare CPUs on average  ·  Min free   {memory} RAM   /   {disk} disk")
    }
}

fn totals(ui: &Ui, r: Rect, data: &Report) {
    let pal = palette(ui.ctx());
    let p = ui.painter();
    let s = &data.swarm;
    let hours = |v: f64| {
        if s.observed_core_hours > 0. {
            format!("{v:.1}")
        } else {
            fmt::DASH.into()
        }
    };
    field(p, r, pal.line, pal.inset);
    let pitch = r.width() / 4.;
    let y = r.center().y;
    for (i, (title, value, tint, tip)) in [
        (
            "SWARM CPU",
            Metric::Cpu.label(s, 0),
            pal.accent,
            "Busy logical core time as a share of observed capacity.",
        ),
        (
            "BUSY CORE-HOURS",
            hours(s.busy_core_hours),
            pal.memory,
            "Total busy logical CPU time measured across hosts.",
        ),
        (
            "SPARE CORE-HOURS",
            hours(s.spare_core_hours),
            pal.secondary,
            "Observed capacity minus busy time. Missing intervals contribute nothing.",
        ),
        (
            "CPU COVERAGE",
            format!("{:.1}%", s.cpu_coverage_pct),
            pal.warning,
            "Share of the selected period with CPU readings across hosts in this report.",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let x = r.left() + i as f32 * pitch;
        if i != 0 {
            vline(p, x, y - 19., 38., pal.edge);
        }
        left(p, x + 17., y - 13., title, mono(12.), pal.muted);
        let number = left(p, x + 16., y + 11., value, pal.display(30.), tint);
        if i == 0
            && let Some(cpu) = s.avg_cpu_pct
        {
            segmented(
                p,
                rect(
                    number.right() + 14.,
                    y + 6.,
                    x + pitch - number.right() - 32.,
                    12.,
                ),
                cpu as f32,
                pal.accent,
                6.,
            );
        }
        if i == 3 {
            right(
                p,
                r.right() - 16.,
                y + 11.,
                format!("{} {}", data.hosts.len(), fmt::hosts(data.hosts.len())),
                mono(12.),
                pal.text,
            );
        }
        ui.interact(
            rect(x, r.top(), pitch, r.height()),
            ui.scope_id().with(title),
            Sense::hover(),
        )
        .on_hover_text(tip);
    }
}

impl super::App {
    pub(super) fn show_report(&mut self, ui: &mut Ui, area: Rect, y: f32) {
        let x = area.left() + 201.;
        if choice(
            ui,
            rect(x, y - 14., 80., 28.),
            "report-view",
            "History",
            self.report.tasks.is_none(),
        ) {
            self.report.tasks = None;
        }
        if choice(
            ui,
            rect(x + 84., y - 14., 104., 28.),
            "report-view",
            "Tasks now",
            self.report.tasks.is_some(),
        ) && self.report.tasks.is_none()
        {
            self.report.open_tasks();
        }
        if let Some(mut tasks) = self.report.tasks.take() {
            let data = tasks.frozen.clone().unwrap_or_else(|| {
                self.task_snapshot(ui.ctx(), self.table.pane == super::Pane::Swarm)
            });
            tasks.show(ui, area, y, &self.byte, data);
            self.report.tasks = Some(tasks);
        } else if self
            .report
            .show(ui, area, y, &self.byte, self.private, self.recorder.mode)
        {
            self.open_history();
        }
    }
}

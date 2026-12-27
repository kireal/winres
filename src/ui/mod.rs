mod byte;
mod chart;
mod containers;
mod dashboard;
mod detail;
mod format;
mod glyph;
mod preferences;
use preferences::Preferences;
mod style;
mod table;
#[cfg(test)]
mod tests;

use crate::{
    Launch,
    history::{AdapterId, History},
    icons::IconCache,
    process::Identity,
    telemetry::{Monitor, Sample, Schedule},
};
use dashboard::{Dashboard, Instrument};
use eframe::egui::{self, *};
use glyph::Glyph;
use std::{
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};
use style::*;
use table::Table;

const LOGO: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mascot.rgba"));
const SKYLINE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/skyline.rgba"));
const CADENCES: [u64; 4] = [500, 1000, 2000, 5000];
const WINDOWS: [u64; 6] = [30, 60, 300, 900, 1800, crate::history::MAX_SECONDS];
const RANGE_WIDTH: f32 = WINDOWS.len() as f32 * 45.;

pub fn window_icon() -> IconData {
    IconData {
        rgba: LOGO.to_vec(),
        width: 96,
        height: 96,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Dialog {
    Instrument(Instrument),
    Process(Identity),
    Settings,
    Licenses,
    Guide,
}

pub struct App {
    monitor: Monitor,
    sample: Sample,
    last_read: Option<Instant>,
    waiting_since: Option<Instant>,
    preferences: Option<Preferences>,
    motion: bool,
    byte_reactions: bool,
    transition: f32,
    prior_cores: Vec<f32>,
    private: bool,
    sampled_at: SystemTime,
    history: History,
    window: u64,
    schedule: Schedule,
    topmost: bool,
    selected_adapter: Option<AdapterId>,
    icons: IconCache,
    table: Table,
    containers: containers::View,
    container_feed: crate::containers::Monitor,
    wsl_running: bool,
    byte: byte::Byte,
    dialog: Option<Dialog>,
    logo: TextureHandle,
    panorama: TextureHandle,
    capture: Option<(PathBuf, Instant)>,
}

impl App {
    pub fn new(ctx: &egui::Context, options: Launch) -> std::io::Result<Self> {
        Self::initialize(ctx, options, Monitor::start)
    }

    fn initialize(
        ctx: &egui::Context,
        options: Launch,
        start: impl FnOnce(egui::Context, Schedule) -> std::io::Result<Monitor>,
    ) -> std::io::Result<Self> {
        configure(ctx);
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let load = |id, dimensions, bytes| {
            ctx.load_texture(
                id,
                ColorImage::from_rgba_unmultiplied(dimensions, bytes),
                TextureOptions::NEAREST,
            )
        };
        let preferences = options.snapshot.is_none().then(Preferences::load);
        let prefs = preferences.unwrap_or_default();
        let schedule = Schedule {
            paused: false,
            millis: prefs.millis,
            gpu_sensors: prefs.sensors && !options.counters_only,
        };
        if prefs.topmost {
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
        }
        let mut table = Table::default();
        table.expanded = options.view == "processes";
        table.containers = options.view == "containers";
        table.sort = prefs.sort;
        table.grouped = prefs.grouped;
        let dialog = match options.view.as_str() {
            "settings" => Some(Dialog::Settings),
            "licenses" => Some(Dialog::Licenses),
            "byte" if options.size[0] < 1300.0 => Some(Dialog::Guide),
            name => Instrument::ALL
                .iter()
                .find(|i| {
                    i.style()
                        .0
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .eq_ignore_ascii_case(name)
                })
                .copied()
                .map(Dialog::Instrument),
        };
        Ok(Self {
            monitor: start(ctx.clone(), schedule)?,
            sample: Sample::default(),
            history: History::default(),
            last_read: None,
            waiting_since: Some(Instant::now()),
            preferences: preferences.filter(|_| {
                !options.counters_only
                    && !options.still
                    && !matches!(options.view.as_str(), "byte" | "dashboard")
            }),
            motion: prefs.motion && !options.still,
            byte_reactions: prefs.byte_reactions && !options.still,
            transition: 1.0,
            prior_cores: Vec::new(),
            private: options.private && options.snapshot.is_some(),
            sampled_at: SystemTime::now(),
            window: prefs.history,
            schedule,
            topmost: prefs.topmost,
            selected_adapter: None,
            icons: IconCache::new(ctx),
            table,
            containers: containers::View::default(),
            container_feed: crate::containers::Monitor::default(),
            wsl_running: false,
            byte: byte::Byte::new(
                ctx,
                options.view == "byte" || (options.view != "dashboard" && prefs.byte),
                prefs.lookback,
            ),
            dialog,
            logo: load("WinRes", [96, 96], LOGO),
            panorama: load("Night shift", [480, 40], SKYLINE),
            capture: options
                .snapshot
                .map(|path| (path, Instant::now() + options.after)),
        })
    }

    fn dashboard(&self) -> Dashboard<'_> {
        Dashboard {
            data: &self.sample,
            history: &self.history,
            seconds: self.window,
            selected: self.selected_adapter,
            tween: self.transition,
            previous_cores: &self.prior_cores,
        }
    }

    fn toggle_pause(&mut self) {
        self.schedule.paused = !self.schedule.paused;
        if !self.schedule.paused {
            self.waiting_since = Some(Instant::now());
        }
        self.monitor.change(self.schedule);
    }
    fn pin(&mut self, ctx: &egui::Context) {
        self.topmost = !self.topmost;
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if self.topmost {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        }));
    }
    fn byte_docked(&self, ctx: &egui::Context) -> bool {
        self.byte.enabled && ctx.content_rect().width() >= 1300.0 && !self.table.expanded
    }
    fn draw_byte(&mut self, ui: &mut Ui, area: Rect) -> bool {
        self.byte.draw(
            ui,
            area,
            self.byte_reactions && !self.private,
            self.schedule.paused,
        )
    }
    fn toggle_byte(&mut self, ctx: &egui::Context) {
        if ctx.content_rect().width() < 1300.0 || self.table.expanded {
            self.dialog = Some(Dialog::Guide);
        } else {
            self.byte.enabled = !self.byte.enabled;
        }
    }
    fn focus_filter(&mut self) {
        if self.table.containers {
            self.containers.focus();
        } else {
            self.table.focus();
        }
    }
    fn keyboard(&mut self, ctx: &egui::Context) {
        if ctx.memory(|m| {
            m.has_focus(table::search_id())
                || m.has_focus(containers::search_id())
                || m.had_focus_last_frame(containers::search_id())
                || m.has_focus(byte::input_id())
                || m.had_focus_last_frame(byte::input_id())
                || m.had_focus_last_frame(table::search_id())
        }) {
            return;
        }
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if self.dialog.is_some() {
            if self.dialog == Some(Dialog::Guide) && key(Key::B) {
                self.dialog = None;
            }
            return;
        }
        let focus_free = ctx.memory(|m| m.focused().is_none());
        if focus_free && key(Key::Space) {
            self.toggle_pause();
        }
        if key(Key::F) {
            self.table.expanded = !self.table.expanded;
        }
        if key(Key::B) {
            self.toggle_byte(ctx);
        }
        if key(Key::C) {
            self.table.containers = !self.table.containers;
        }
        if !self.table.containers && key(Key::G) {
            self.table.toggle_grouping();
        }
        if !self.table.containers && key(Key::W) {
            self.table.cycle_power();
        }
        for (k, reverse) in [(Key::S, false), (Key::R, true)] {
            if key(k) {
                if self.table.containers {
                    self.containers.cycle_sort(reverse);
                } else {
                    self.table.cycle_sort(reverse);
                }
            }
        }
        if key(Key::P) {
            self.pin(ctx);
        }
        if key(Key::F1) {
            self.dialog = Some(Dialog::Settings);
        }
        if key(Key::F11) {
            let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!full));
        }
        if key(Key::Slash) || ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::F)) {
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e,Event::Text(t) if t=="/")));
            self.focus_filter();
        }
        for (k, step) in [(Key::ArrowUp, -1), (Key::ArrowDown, 1)] {
            if focus_free && key(k) {
                if self.table.containers {
                    self.containers.navigate(step);
                } else {
                    self.table.navigate(step);
                }
            }
        }
        if focus_free && key(Key::Enter) {
            if self.table.containers {
                self.containers.toggle_details();
            } else if let Some(id) = self.table.selected() {
                self.dialog = Some(Dialog::Process(id));
            }
        }
        if key(Key::Escape) {
            if self.table.containers
                && (self.containers.dismiss_details() || self.containers.clear_filter())
            {
                return;
            }
            if !self.table.containers && !self.table.filter.is_empty() {
                self.table.search(String::new());
            } else if self.table.expanded {
                self.table.expanded = false;
            } else if self.table.containers {
                self.table.containers = false;
            } else if ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
            }
        }
        for (i, k) in [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
        ]
        .iter()
        .enumerate()
        {
            if key(*k) {
                self.dialog = Some(Dialog::Instrument(Instrument::ALL[i]));
            }
        }
    }

    fn status(&self, ctx: &egui::Context) -> (Color32, &'static str) {
        if self.monitor.stopped() {
            return (CORAL, "STOPPED");
        }
        if self.schedule.paused {
            return (GOLD, "PAUSED");
        }
        if let Some(last) = self.waiting_since.or(self.last_read) {
            let timeout = Duration::from_millis(self.schedule.millis * 3 + 1500);
            let remaining = timeout.saturating_sub(last.elapsed());
            if remaining.is_zero() {
                return (CORAL, "DELAYED");
            }
            // The watchdog fires even if a native driver hangs.
            ctx.request_repaint_after(remaining);
        }
        if self.waiting_since.is_some() {
            (
                MUTED,
                if self.last_read.is_some() {
                    "RESUMING"
                } else {
                    "STARTING"
                },
            )
        } else {
            (MINT, "LIVE")
        }
    }

    fn header(&mut self, ui: &Ui, r: Rect) {
        let p = ui.painter();
        let y = r.center().y;
        let ctx = ui.ctx();
        let big = r.height() >= 70.0;
        fill(p, r, SKY);
        let bg_width = (r.height() * 12.0).min(r.width() - 453.0);
        let sky = Rect::from_center_size(pos2(r.center().x - 76.0, y), vec2(bg_width, r.height()));
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        p.image(self.panorama.id(), sky, uv, Color32::WHITE);
        hline(p, r.left(), r.bottom() - 1.0, r.width(), EDGE);

        let maxed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let start = r.right() - if r.width() > 1130.0 { 466.0 } else { 437.0 };
        let drag = ui.interact(
            r.with_max_x(start - 3.0),
            ui.scope_id().with("title-bar"),
            Sense::click_and_drag(),
        );
        if drag.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maxed));
        } else if drag.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        let size = if big { 52.0 } else { 44.0 };
        p.image(
            self.logo.id(),
            rect(r.left() + 14.0, y - size / 2.0, size, size),
            uv,
            Color32::WHITE,
        );
        let name = left(
            p,
            r.left() + size + 21.0,
            y,
            "WIN",
            pixel(if big { 43.0 } else { 38.0 }),
            BRIGHT,
        );
        let name = left(
            p,
            name.right(),
            y,
            "RES",
            pixel(if big { 43.0 } else { 38.0 }),
            MINT,
        );
        let x = name.right() + 19.0;
        vline(p, x - 1.0, y - 10.0, 20.0, EDGE);
        let (light, state) = self.status(ctx);
        fill(p, rect(x + 15.0, y - 4.0, 8.0, 8.0), light);
        left(p, x + 31.0, y, state, pixel(21.0), light);

        let buttons = if r.width() > 1130.0 { 41.0 } else { 34.0 };
        let native_left = r.right() - buttons * 3.0 - 5.0;
        let max_icon = if maxed {
            Glyph::Restore
        } else {
            Glyph::Maximize
        };
        for (i, (icon, hint)) in [
            (Glyph::Minimize, "Minimize"),
            (max_icon, if maxed { "Restore" } else { "Maximize" }),
            (Glyph::Close, "Close"),
        ]
        .into_iter()
        .enumerate()
        {
            let cell = rect(native_left + i as f32 * buttons, y - 17.0, buttons, 34.0);
            let mut hit = cell;
            if maxed {
                hit.set_top(r.top());
                if i == 2 {
                    hit.set_right(r.right());
                }
            }
            let response = click(ui, hit, ("window", i));
            let hovered = response.hovered() || response.has_focus();
            if hovered {
                fill(p, cell, if i == 2 { rgb(0xad394e) } else { RAISED });
            }
            icon.paint(p, cell.center(), 12.0, if hovered { BRIGHT } else { MUTED });
            if response.on_hover_text(hint).clicked() {
                ctx.send_viewport_cmd(match i {
                    0 => ViewportCommand::Minimized(true),
                    1 => ViewportCommand::Maximized(!maxed),
                    _ => ViewportCommand::Close,
                });
            }
        }
        let x = native_left - 14.0;
        vline(p, x, y - 12.0, 24.0, EDGE);
        let origin = x - 14.0 - 34.0;
        if button(
            ui,
            rect(origin, y - 17.0, 34.0, 34.0),
            "settings",
            Glyph::Settings,
            false,
            "Settings and shortcuts  [F1]",
        ) {
            self.dialog = Some(Dialog::Settings);
        }
        if button(
            ui,
            rect(origin - 42.0, y - 17.0, 34.0, 34.0),
            "pin",
            Glyph::Pin,
            self.topmost,
            "Always on top  [P]",
        ) {
            self.pin(ctx);
        }
        let (action, hint) = if self.schedule.paused {
            (Glyph::Play, "Resume  [Space]")
        } else {
            (Glyph::Pause, "Pause  [Space]")
        };
        if button(
            ui,
            rect(origin - 84.0, y - 17.0, 34.0, 34.0),
            "pause",
            action,
            self.schedule.paused,
            hint,
        ) {
            self.toggle_pause();
        }
        let speed = rect(origin - 161.0, y - 17.0, 69.0, 34.0);
        let res = click(ui, speed, "speed");
        field(
            p,
            speed,
            if res.has_focus() {
                MINT
            } else if res.hovered() {
                DIM
            } else {
                EDGE
            },
            if res.hovered() { EDGE } else { RAISED },
        );
        center(
            p,
            speed.center().x - 7.0,
            y,
            format::refresh(self.schedule.millis),
            mono(13.0),
            INK,
        );
        Glyph::GearDown.paint(p, pos2(speed.right() - 13.0, y), 10.0, MUTED);
        let speed_button = res.on_hover_text("Choose sampling interval");
        Popup::menu(&speed_button).width(80.0).gap(5.0).show(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for ms in CADENCES {
                let (cell, _) = ui.allocate_exact_size(vec2(77., 28.), Sense::hover());
                if choice(
                    ui,
                    cell,
                    "cadence-menu",
                    &format::refresh(ms),
                    ms == self.schedule.millis,
                ) {
                    self.schedule.millis = ms;
                    self.monitor.change(self.schedule);
                    ui.close();
                }
            }
        });
        let guide = rect(speed.left() - 92., y - 17., 84., 34.);
        let talk = click(ui, guide, "toggle-byte");
        let active = self.byte_docked(ctx);
        let hot = talk.hovered() || talk.has_focus();
        let (fg, edge, bg) = if active {
            (
                VIOLET,
                if hot { VIOLET } else { rgb(0x63528e) },
                rgb(0x272342),
            )
        } else if hot {
            (BRIGHT, DIM, EDGE)
        } else {
            (INK, EDGE, RAISED)
        };
        field(p, guide, edge, bg);
        Glyph::Talk.paint(p, pos2(guide.left() + 19., y), 18., fg);
        left(p, guide.left() + 36., y, "Byte", sans(14.), fg);
        if talk
            .on_hover_text("Toggle Byte’s local activity guide  [B]")
            .clicked()
        {
            self.toggle_byte(ctx);
        }
        let gap = Rect::from_min_max(pos2(start, r.top()), pos2(guide.left() - 1.0, r.bottom()));
        if gap.is_positive()
            && ui
                .interact(gap, ui.scope_id().with("title-gap"), Sense::drag())
                .drag_started()
        {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
    }

    fn history_picker(&mut self, ui: &Ui, r: Rect, id: &str) {
        let pitch = r.width() / WINDOWS.len() as f32;
        for (i, seconds) in WINDOWS.into_iter().enumerate() {
            let cell = rect(r.left() + pitch * i as f32, r.top(), pitch - 3., r.height());
            if choice(ui, cell, id, &format::span(seconds), self.window == seconds) {
                self.window = seconds;
            }
        }
    }

    fn footer(&mut self, ui: &Ui, r: Rect) {
        let p = ui.painter();
        let y = r.center().y;
        let mut x = r.left() + 2.0;
        Glyph::Time.paint(p, pos2(x + 7.0, y), 14.0, MUTED);
        x = left(
            p,
            x + 22.0,
            y,
            format!("Up {}", format::duration(self.sample.host.uptime_secs)),
            mono(12.5),
            MUTED,
        )
        .right()
            + 20.0;
        if r.width() > 1060.0 {
            vline(p, x, y - 7.0, 14.0, EDGE);
            let sampling = rect(x + 9.0, y - 13.0, 185.0, 26.0);
            left(
                p,
                x + 17.0,
                y,
                format!("Sample {:.1} ms", self.sample.collection_ms),
                mono(12.0),
                DIM,
            );
            ui.interact(sampling, ui.scope_id().with("duration"), Sense::hover())
                .on_hover_text("Elapsed time to collect all counters, including driver calls.");
        }
        let mut labels_end = x;
        if r.width() > 980.0 {
            let mut x = r.center().x - 137.0;
            for (key, label) in [
                (
                    "Space",
                    if self.schedule.paused {
                        "Resume"
                    } else {
                        "Pause"
                    },
                ),
                ("/", "Filter"),
                ("F", "Full list"),
            ] {
                let keybox = rect(x, y - 10.0, if key.len() > 1 { 49.0 } else { 21.0 }, 20.0);
                field(p, keybox, EDGE, RAISED);
                center(p, keybox.center().x, y, key, mono(11.5), INK);
                let end = left(p, keybox.right() + 6.0, y, label, sans(12.5), MUTED).right();
                if click(ui, rect(x, y - 13.0, end - x, 26.0), ("shortcut", key)).clicked() {
                    match key {
                        "Space" => self.toggle_pause(),
                        "/" => self.focus_filter(),
                        _ => self.table.expanded = !self.table.expanded,
                    }
                }
                x = end + 17.0;
            }
            labels_end = x;
        }
        let x = r.right() - RANGE_WIDTH;
        let room = x - 10. - labels_end;
        let age = self.history.elapsed_seconds();
        let caption = if age > 0 && age < self.window && room > 114. {
            let description = if room > 205. { "Graph history   " } else { "" };
            format!(
                "{description}{} of {}",
                format::span(age),
                format::span(self.window)
            )
        } else if room >= 90.0 {
            String::from("Graph history")
        } else {
            String::from("History")
        };
        right(p, x - 10.0, y, caption, sans(13.0), MUTED);
        self.history_picker(ui, rect(x, y - 14., RANGE_WIDTH, 28.), "duration");
    }

    fn transition(&self, ctx: &egui::Context) -> f32 {
        if !self.motion
            || self.schedule.paused
            || self.waiting_since.is_some()
            || ctx.input(|i| i.viewport().visible() == Some(false))
            || self.capture.as_ref().is_some_and(|(_, deadline)| {
                deadline.saturating_duration_since(Instant::now()) <= Duration::from_millis(200)
            })
            || !matches!(self.dialog, Some(Dialog::Instrument(_)))
                && (self.table.expanded || self.dialog.is_some())
        {
            return 1.0;
        }
        let Some(last) = self.last_read else {
            return 1.0;
        };
        let t = (last.elapsed().as_secs_f32() / 0.215).clamp(0.0, 1.0);
        if t < 1.0 {
            // Bounded burst on new data only. No continuous animation loop.
            ctx.request_repaint_after(Duration::from_millis(29));
        }
        t * t * (3.0 - 2.0 * t)
    }

    fn screenshot(&mut self, ctx: &egui::Context) {
        let Some((_, deadline)) = self.capture.as_ref() else {
            return;
        };
        let delay = deadline.saturating_duration_since(Instant::now());
        if !delay.is_zero() {
            ctx.request_repaint_after(delay);
            return;
        }
        let Some((path, _)) = self.capture.take() else {
            return;
        };
        let close = ctx.clone();
        ctx.request_screenshot(move |image| {
            let save = || -> Result<(), Box<dyn std::error::Error>> {
                let file = std::io::BufWriter::new(std::fs::File::create(path)?);
                let mut encoder =
                    png::Encoder::new(file, image.width() as u32, image.height() as u32);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                let bytes: Vec<_> = image.pixels().iter().flat_map(|c| c.to_array()).collect();
                encoder.write_header()?.write_image_data(&bytes)?;
                Ok(())
            };
            if let Err(err) = save() {
                eprintln!("Could not save snapshot: {err}");
            }
            close.send_viewport_cmd(ViewportCommand::Close);
            close.request_repaint();
        });
        ctx.request_repaint();
    }
}

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let prefs = Preferences {
            millis: self.schedule.millis,
            history: self.window,
            sensors: self.schedule.gpu_sensors,
            motion: self.motion,
            byte_reactions: self.byte_reactions,
            byte: self.byte.enabled,
            lookback: self.byte.window,
            grouped: self.table.grouped,
            topmost: self.topmost,
            sort: self.table.sort,
        };
        if self.preferences.is_some_and(|old| old != prefs) {
            prefs.save();
        }
    }
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.capture.is_some() && ctx.input(|i| i.viewport().visible() == Some(false)) {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
        }
        let inbox = self.monitor.take();
        let active = self.table.containers
            && !self.schedule.paused
            && (self.capture.is_some() || ctx.input(|i| i.viewport().visible() != Some(false)));
        if !self.table.containers || (!active && !self.schedule.paused) {
            // A pause preserves only a snapshot of the open view. Never
            // present readings from an earlier visit as the current list.
            self.containers.clear_snapshot();
            self.byte.set_containers(None);
        }
        if let Some(engines) = self.container_feed.poll(
            ctx,
            active && self.last_read.is_some(),
            self.wsl_running,
            self.private,
        ) {
            self.byte.set_containers(Some(&engines));
            self.containers.set(engines);
        }
        if self.schedule.paused {
            return;
        }
        self.history.append(inbox.history);
        self.byte.journal.append(inbox.journal, self.private);
        // Private snapshots never receive process identities from the tracker.
        if !self.private
            && let Some(reports) = inbox.patterns
        {
            self.byte.set_patterns(reports);
        }
        if let Some(mut update) = inbox.latest
            && (update.ready || self.last_read.is_none())
        {
            // Reuse the normal process snapshot. Even wsl.exe --list is
            // unnecessary on a PC without an active WSL environment.
            if update.data.host.processes_valid {
                self.wsl_running = update.data.host.processes.iter().any(|p| {
                    ["vmmemwsl", "vmmemwsl.exe", "wslhost.exe", "wslhost"]
                        .iter()
                        .any(|name| p.name.eq_ignore_ascii_case(name))
                });
            }
            if self.private {
                anonymize(&mut update.data);
            }
            self.table
                .update(&mut update.data, ctx.input(|i| i.pointer.primary_down()));
            if update.ready {
                self.last_read = Some(update.at);
                self.waiting_since = None;
                self.prior_cores = std::mem::take(&mut self.sample.host.cores);
            }
            self.sampled_at = update.time;
            self.sample = update.data;
        }
    }
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let r = ui.max_rect();
        let zoom = ctx.zoom_factor();
        let target = display_scale(r.size() * zoom);
        if (zoom - target).abs() > 0.02 {
            ctx.set_zoom_factor(target);
            if r.width() < 922.0 || r.height() < 597.0 {
                return;
            }
        }
        self.keyboard(&ctx);
        self.transition = self.transition(&ctx);
        fill(ui.painter(), r, BASE);
        let compact = r.height() < 805.0;
        let header_h = if compact { 60.0 } else { 80.0 };
        let margin = if compact { 10.0 } else { 15.0 };
        let gap = if compact { 9.0 } else { 12.0 };
        let footer_h = if compact { 34.0 } else { 40.0 };
        self.header(ui, r.with_max_y(r.top() + header_h));
        let mut body = rect(
            r.left() + margin,
            r.top() + header_h + gap,
            r.width() - margin * 2.0,
            r.height() - header_h - footer_h - gap,
        );
        if self.byte_docked(&ctx) && self.dialog != Some(Dialog::Guide) {
            let width = if body.width() >= 1640. {
                324.
            } else if body.width() >= 1440. {
                308.
            } else {
                286.
            };
            let side = body.with_min_x(body.right() - width);
            body.set_right(side.left() - gap);
            if self.draw_byte(ui, side) {
                self.byte.enabled = false;
            }
        }
        if !self.table.expanded {
            let top_h = (r.height() * 0.268).clamp(190.0, 322.0).round();
            let bottom_h = (r.height() * 0.173).clamp(130.0, 224.0).round();
            let panels = body.with_max_y(body.top() + top_h + bottom_h + gap);
            if let Some(which) = self.dashboard().show(ui, panels, top_h, gap) {
                self.dialog = Some(Dialog::Instrument(which));
            }
            body.set_top(panels.bottom() + gap);
        }
        if self.table.containers {
            if self.containers.show(
                ui,
                body,
                &mut self.table.expanded,
                self.schedule.paused,
                self.container_feed.loading(),
            ) {
                self.table.containers = false;
            }
        } else if let Some(row) = self.table.show(ui, body, &mut self.icons) {
            self.dialog = Some(Dialog::Process(row));
        }
        self.footer(
            ui,
            rect(
                r.left() + margin,
                r.bottom() - footer_h,
                r.width() - 2.0 * margin,
                footer_h,
            ),
        );
        self.dialogs(&ctx);
        if self.dialog.is_none() {
            resize(ui, r);
        }
        self.screenshot(&ctx);
    }
    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        BASE.to_normalized_gamma_f32()
    }
}

/// Egui already incorporates the Windows per-monitor DPI. Adapt only the
/// remaining logical workspace, including small snap layouts and 4K screens.
fn display_scale(size: Vec2) -> f32 {
    let fit = (size.x / 960.0).min(size.y / 630.0);
    let large = (size.x / 1510.0).min(size.y / 930.0);
    let target = large.max(1.0).min(fit);
    ((target * 8.0 + 0.01).floor() / 8.0).clamp(0.625, 2.5)
}

/// Keep visual review exports free of local process and adapter identities.
/// These aliases affect only captures explicitly requested with --private.
fn anonymize(data: &mut Sample) {
    data.host.cpu_name = "Desktop processor".into();
    // Keep GPU and watts joined to the correct process after redaction.
    let aliases: std::collections::HashMap<_, _> = data
        .host
        .processes
        .iter()
        .enumerate()
        .map(|(i, p)| (p.pid, i as u32 + 100))
        .collect();
    fn rekey<T>(
        map: &mut std::collections::HashMap<u32, T>,
        aliases: &std::collections::HashMap<u32, u32>,
    ) {
        *map = map
            .drain()
            .filter_map(|(pid, v)| aliases.get(&pid).map(|&key| (key, v)))
            .collect();
    }
    for (i, card) in data.gpu.adapters.iter_mut().enumerate() {
        card.name = format!("Graphics adapter {}", i + 1);
        rekey(&mut card.processes, &aliases);
    }
    rekey(&mut data.gpu.processes, &aliases);
    rekey(&mut data.gpu.engines, &aliases);
    for (i, item) in data.host.processes.iter_mut().enumerate() {
        item.name = format!("Process {:03}", i + 1);
        item.pid = i as u32 + 100;
        item.parent_pid = 0;
        item.started = 0;
    }
    for (i, n) in data.host.network.interfaces.iter_mut().enumerate() {
        n.name = format!("Adapter {}", i + 1);
        n.description.clear();
    }
}

fn resize(ui: &Ui, r: Rect) {
    use ResizeDirection as D;
    let Some(pos) = ui.ctx().pointer_hover_pos() else {
        return;
    };
    if ui.input(|i| {
        i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)
    }) {
        return;
    }
    let w = 5.0;
    let side = |v: f32, a: f32, b: f32| {
        if v <= a + w {
            -1
        } else if v >= b - w {
            1
        } else {
            0
        }
    };
    let (direction, cursor) = match (
        side(pos.x, r.left(), r.right()),
        side(pos.y, r.top(), r.bottom()),
    ) {
        (-1, -1) => (D::NorthWest, CursorIcon::ResizeNwSe),
        (1, -1) => (D::NorthEast, CursorIcon::ResizeNeSw),
        (-1, 1) => (D::SouthWest, CursorIcon::ResizeNeSw),
        (1, 1) => (D::SouthEast, CursorIcon::ResizeNwSe),
        (-1, 0) => (D::West, CursorIcon::ResizeHorizontal),
        (1, 0) => (D::East, CursorIcon::ResizeHorizontal),
        (0, -1) => (D::North, CursorIcon::ResizeVertical),
        (0, 1) => (D::South, CursorIcon::ResizeVertical),
        _ => return,
    };
    ui.ctx().set_cursor_icon(cursor);
    if ui.input(|i| i.pointer.primary_pressed()) {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
}

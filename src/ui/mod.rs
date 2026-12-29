mod activity;
mod agents;
mod byte;
mod chart;
mod containers;
mod dashboard;
mod detail;
mod fleets;
mod format;
mod glyph;
mod preferences;
mod reader;
mod report;
use preferences::Preferences;
mod settings;
mod style;
mod swarm;
mod table;
mod tabs;
#[cfg(test)]
mod tests;
mod tray;
mod tree;
mod web;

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
pub(crate) const CADENCES: [u64; 4] = [500, 1000, 2000, 5000];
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
    Swarm,
    Report,
    Agents,
    Fleets,
    Tree,
    Recording,
    Viewer,
    Machine(usize),
    Instrument(Instrument),
    Process(Identity),
    Settings,
    Licenses,
    Guide,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum Pane {
    #[default]
    Processes,
    Containers,
    Swarm,
}

struct Capture {
    deadline: Instant,
    // The screenshot callback owns the destination once submitted. Keep
    // export mode active through its last frame to suppress desktop input.
    destination: Option<PathBuf>,
}

fn saves_view_preferences(view: &str) -> bool {
    !matches!(
        view,
        "byte" | "patterns" | "swarm-byte" | "dashboard" | "groups"
    )
}

pub struct App {
    monitor: Monitor,
    recorder: crate::archive::Recorder,
    viewer: web::Viewer,
    control: Option<crate::control::Control>,
    confirm_clear: bool,
    monitoring_save: preferences::MonitoringSave,
    sample: Sample,
    last_read: Option<Instant>,
    waiting_since: Option<Instant>,
    preferences: Option<Preferences>,
    motion_override: Option<bool>,
    motion: bool,
    reactions_override: Option<bool>,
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
    swarm: swarm::View,
    report: report::State,
    task_feed: Option<tree::Panel>,
    agents: Option<agents::Board>,
    fleets: Option<fleets::Panel>,
    tree: Option<tree::Panel>,
    local_tree: Option<tree::Panel>,
    card_tree: Option<tree::Panel>,
    containers: containers::View,
    container_feed: crate::containers::Monitor,
    wsl_running: bool,
    byte: byte::Byte,
    dialog: Option<Dialog>,
    logo: TextureHandle,
    panorama: TextureHandle,
    capture: Option<Capture>,
    hide_requested: bool,
}

impl App {
    pub fn new(ctx: &egui::Context, options: Launch) -> std::io::Result<Self> {
        Self::initialize(ctx, options, Monitor::start)
    }

    fn initialize(
        ctx: &egui::Context,
        options: Launch,
        start: impl FnOnce(egui::Context, Schedule, crate::archive::Sink) -> std::io::Result<Monitor>,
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
        let prefs = preferences.clone().unwrap_or_default();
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
        table.pane = match options.view.as_str() {
            "containers" => Pane::Containers,
            "swarm" | "swarm-settings" | "swarm-overview" | "swarm-tree" | "swarm-groups"
            | "swarm-tasks" | "swarm-usage" | "swarm-byte" => Pane::Swarm,
            _ => Pane::Processes,
        };
        table.sort = prefs.sort;
        table.grouped = options.view == "groups" || prefs.grouped;
        let dialog = match options.view.as_str() {
            "settings" => Some(Dialog::Settings),
            "swarm-settings" => Some(Dialog::Swarm),
            "licenses" => Some(Dialog::Licenses),
            "history" => Some(Dialog::Recording),
            "report" => Some(Dialog::Report),
            "agents" => Some(Dialog::Agents),
            "fleets" | "fleet-tree" | "fleet-launchers" | "fleet-tasks" => Some(Dialog::Fleets),
            "viewer" => Some(Dialog::Viewer),
            "byte" | "patterns" | "swarm-byte" if options.size[0] < 1300.0 => Some(Dialog::Guide),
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
        let mut byte = byte::Byte::new(
            ctx,
            matches!(options.view.as_str(), "byte" | "patterns" | "swarm-byte")
                || (!matches!(options.view.as_str(), "dashboard" | "groups") && prefs.byte),
            prefs.lookback,
        );
        if options.view == "patterns" {
            byte.open_patterns();
        }
        let recorder = crate::archive::Recorder::new(options.snapshot.is_none(), prefs.recording);
        let control = options
            .snapshot
            .is_none()
            .then(|| crate::control::Control::start(ctx).ok())
            .flatten();
        Ok(Self {
            monitor: start(ctx.clone(), schedule, recorder.sink.clone())?,
            viewer: web::Viewer::new(&prefs, control.is_some()),
            control,
            confirm_clear: false,
            monitoring_save: Default::default(),
            sample: Sample::default(),
            history: History::default(),
            last_read: None,
            waiting_since: Some(Instant::now()),
            preferences: preferences.filter(|_| {
                !options.counters_only && !options.still && saves_view_preferences(&options.view)
            }),
            motion_override: if options.still {
                Some(false)
            } else {
                prefs.motion
            },
            motion: !options.still && prefs.motion.unwrap_or_else(preferences::system_motion),
            reactions_override: if options.still {
                Some(false)
            } else {
                prefs.byte_reactions
            },
            byte_reactions: !options.still
                && prefs
                    .byte_reactions
                    .unwrap_or_else(preferences::system_motion),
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
            report: report::State::default(),
            task_feed: None,
            agents: None,
            fleets: match options.view.as_str() {
                "fleet-tasks" => Some(fleets::Panel::tasks()),
                "fleet-tree" | "fleet-launchers" => {
                    Some(fleets::Panel::with_trees(options.view == "fleet-launchers"))
                }
                _ => None,
            },
            tree: None,
            local_tree: match options.view.as_str() {
                "usage" => Some(tree::Panel::usage()),
                "tasks" => Some(tree::Panel::tasks()),
                "tree" => Some(tree::Panel::default()),
                _ => None,
            },
            card_tree: match options.view.as_str() {
                "swarm-tree" => Some(tree::Panel::top()),
                "swarm-groups" => Some(tree::Panel::launchers()),
                "swarm-usage" | "swarm-byte" => Some(tree::Panel::usage()),
                "swarm-tasks" => Some(tree::Panel::tasks()),
                _ => None,
            },
            swarm: {
                let mut view = swarm::View::new(options.snapshot.is_none());
                view.sink = recorder.sink.clone();
                view.background = prefs.background_swarm;
                view.local_containers = prefs.local_containers;
                if matches!(
                    options.view.as_str(),
                    "swarm-overview"
                        | "swarm-tree"
                        | "swarm-groups"
                        | "swarm-tasks"
                        | "swarm-usage"
                        | "swarm-byte"
                ) {
                    view.enter_combined(Pane::Processes);
                }
                view
            },
            containers: containers::View::default(),
            container_feed: crate::containers::Monitor::default(),
            wsl_running: false,
            recorder,
            byte,
            dialog,
            logo: load("WinRes", [96, 96], LOGO),
            panorama: load("Night shift", [480, 40], SKYLINE),
            hide_requested: false,
            capture: options.snapshot.map(|path| Capture {
                deadline: Instant::now() + options.after,
                destination: Some(path),
            }),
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

    fn save_display(&mut self) {
        let Some(old) = &self.preferences else {
            return;
        };
        let prefs = Preferences {
            millis: self.schedule.millis,
            history: self.window,
            sensors: self.schedule.gpu_sensors,
            motion: self.motion_override,
            byte_reactions: self.reactions_override,
            byte: self.byte.enabled,
            lookback: self.byte.window,
            grouped: self.table.grouped,
            topmost: self.topmost,
            sort: self.table.sort,
            ..old.clone()
        };
        // Compare the next save with what is on disk, not with the launch.
        if prefs.save_display(old) {
            self.preferences = Some(prefs);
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
        self.byte.archive_enabled = self.capture.is_none()
            && !matches!(
                self.recorder.clear_status(),
                Some(crate::archive::ClearStatus::Clearing)
            );
        self.byte.set_swarm(
            (self.table.pane == Pane::Swarm && self.swarm.combined()).then_some(&self.swarm),
            self.private,
        );
        let combined = self.table.pane == Pane::Swarm && self.swarm.combined();
        let context = if combined {
            self.card_tree.is_some()
        } else {
            self.local_tree.is_some()
        };
        let visible = self.dialog.is_none() || self.dialog == Some(Dialog::Guide);
        self.byte.task_context(context && visible);
        if self.byte.wants_tasks() {
            let data = self.task_snapshot(ui.ctx(), combined);
            self.byte.supply_tasks(data);
        }
        let hide = self.byte.draw(
            ui,
            area,
            self.byte_reactions && !self.private,
            self.schedule.paused,
        );
        if self.byte.open_report() {
            self.report.open_tasks();
            self.dialog = Some(Dialog::Report);
        }
        if let Some(lead) = self.byte.take_lead() {
            self.follow(lead);
        }
        hide
    }
    fn follow(&mut self, lead: byte::Lead) {
        let id = match &lead {
            byte::Lead::Process(pid, started) => Some(Identity::Process(*pid, *started)),
            byte::Lead::Name(name) => self.table.single(name),
        };
        if let Some(id) = id {
            self.dialog = Some(Dialog::Process(id));
        } else if let byte::Lead::Name(name) = lead {
            // Several instances share this name, or the last one has exited.
            self.show_processes();
            self.table.search(name);
        }
    }
    /// Bring the local process list into view from a sheet or another pane.
    fn show_processes(&mut self) {
        if self.swarm.combined() {
            self.set_dashboard(false);
        }
        self.table.pane = Pane::Processes;
        self.local_tree = None;
        self.dialog = None;
    }
    fn rank_processes(&mut self, kind: Instrument) {
        use crate::process::Column;
        let disk = &self.sample.host.disk;
        let column = match kind {
            Instrument::Cpu => Column::Cpu,
            Instrument::Gpu => Column::Gpu,
            Instrument::Memory => Column::Ram,
            Instrument::Power => Column::Power,
            Instrument::Network => Column::Net,
            Instrument::Disk if disk.write_bps > disk.read_bps => Column::Write,
            Instrument::Disk => Column::Read,
        };
        self.show_processes();
        self.table.rank(column);
    }
    fn toggle_byte(&mut self, ctx: &egui::Context) {
        if ctx.content_rect().width() < 1300.0 || self.table.expanded {
            self.dialog = Some(Dialog::Guide);
        } else {
            self.byte.enabled = !self.byte.enabled;
        }
    }
    fn focus_filter(&mut self) {
        match self.table.pane {
            Pane::Swarm => self.swarm.focus(),
            Pane::Containers => self.containers.focus(),
            Pane::Processes if self.local_tree.is_some() => {
                self.local_tree.as_mut().unwrap().focus_search()
            }
            Pane::Processes => self.table.focus(),
        }
    }
    fn modal_tree_mut(&mut self) -> Option<&mut tree::Panel> {
        match self.dialog {
            Some(Dialog::Tree) => self.tree.as_mut(),
            Some(Dialog::Fleets) => self.fleets.as_mut().and_then(|p| p.trees.as_mut()),
            _ => None,
        }
    }
    fn hide_window(&mut self, ctx: &egui::Context) {
        if self.capture.is_none() {
            self.hide_requested = true;
            ctx.request_repaint();
        }
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        if self.capture.is_none() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Q)) {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::W)) {
                self.hide_window(ctx);
                return;
            }
        }
        if ctx.memory(|m| {
            swarm::typing(m)
                || tree::typing(m)
                || m.has_focus(table::search_id())
                || m.has_focus(containers::search_id())
                || m.had_focus_last_frame(containers::search_id())
                || m.has_focus(byte::input_id())
                || m.had_focus_last_frame(byte::input_id())
                || m.had_focus_last_frame(table::search_id())
        }) {
            return;
        }
        if Popup::is_any_open(ctx) {
            return;
        }
        let shortcut = |key| ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, key));
        if self.dialog.is_none() {
            if shortcut(Key::K) {
                self.table.pane = Pane::Swarm;
                return;
            }
            if shortcut(Key::R) {
                self.dialog = Some(Dialog::Report);
                return;
            }
            if shortcut(Key::Num9) {
                self.set_dashboard(false);
                self.byte.set_swarm(None, self.private);
                self.byte.enabled = true;
                self.byte.open_patterns();
                if !self.byte_docked(ctx) {
                    self.dialog = Some(Dialog::Guide);
                }
                return;
            }
            if shortcut(Key::B) {
                self.byte.enabled = true;
                if !self.byte_docked(ctx) {
                    self.dialog = Some(Dialog::Guide);
                }
                self.byte.focus_question = true;
                return;
            }
        }
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        let search = || {
            let hit = key(Key::Slash)
                || ctx.input_mut(|i| {
                    i.consume_key(Modifiers::COMMAND, Key::F)
                        || i.consume_key(Modifiers::CTRL, Key::F)
                });
            if hit {
                ctx.input_mut(|i| i.events.retain(|e| !matches!(e,Event::Text(t) if t=="/")));
            }
            hit
        };
        if self.dialog.is_some() {
            let tree = self.modal_tree_mut();
            if let Some(tree) = tree {
                if key(Key::G) {
                    tree.toggle_grouping();
                } else if search() {
                    tree.focus_search();
                } else if ctx.input(|i| i.key_pressed(Key::Escape)) && tree.back() {
                    key(Key::Escape);
                }
            }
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
            self.table.pane = if self.table.pane == Pane::Containers {
                Pane::Processes
            } else {
                Pane::Containers
            };
        }
        if key(Key::M) {
            self.table.pane = if self.table.pane == Pane::Swarm {
                Pane::Processes
            } else {
                Pane::Swarm
            };
        }
        if key(Key::G) {
            if let Some(tree) = self.local_tree.as_mut().or(self.card_tree.as_mut()) {
                tree.toggle_grouping();
            } else if self.table.pane == Pane::Swarm
                && self.swarm.combined()
                && !self.table.expanded
            {
                self.card_tree = Some(tree::Panel::tasks());
            } else if self.table.pane == Pane::Processes {
                self.table.toggle_grouping();
            }
        }
        if self.table.pane != Pane::Containers && key(Key::T) {
            self.toggle_tree();
            return;
        }
        if self.table.pane == Pane::Processes && self.local_tree.is_none() && key(Key::W) {
            self.table.cycle_power();
        }
        for (k, reverse) in [(Key::S, false), (Key::R, true)] {
            if key(k) {
                match self.table.pane {
                    Pane::Containers => self.containers.cycle_sort(reverse),
                    Pane::Processes if self.local_tree.is_none() => self.table.cycle_sort(reverse),
                    Pane::Processes => (),
                    Pane::Swarm => self.swarm.cycle_sort(reverse),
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
        if search() {
            self.focus_filter();
        }
        for (k, step) in [(Key::ArrowUp, -1), (Key::ArrowDown, 1)] {
            if self.local_tree.is_none() && focus_free && key(k) {
                match self.table.pane {
                    Pane::Containers => self.containers.navigate(step),
                    Pane::Processes => self.table.navigate(step),
                    Pane::Swarm => self.swarm.navigate(step),
                }
            }
        }
        if self.local_tree.is_none() && focus_free && key(Key::Enter) {
            if self.table.pane == Pane::Swarm {
                if let Some(idx) = self.swarm.selection() {
                    self.dialog = Some(Dialog::Machine(idx));
                } else {
                    self.swarm.edit(None);
                    self.dialog = Some(Dialog::Swarm);
                }
            } else if self.table.pane == Pane::Containers {
                self.containers.toggle_details();
            } else if let Some(id) = self.table.selected() {
                self.dialog = Some(Dialog::Process(id));
            }
        }
        if key(Key::Escape) {
            let active = match self.table.pane {
                Pane::Swarm => self.card_tree.as_mut(),
                Pane::Processes => self.local_tree.as_mut(),
                _ => None,
            };
            if active.is_some_and(tree::Panel::back) {
                return;
            }
            if self.local_tree.take().is_some() || self.card_tree.take().is_some() {
                return;
            }
            if self.table.pane == Pane::Swarm && self.swarm.clear_filter() {
                return;
            }
            if self.table.pane == Pane::Containers
                && (self.containers.dismiss_details() || self.containers.clear_filter())
            {
                return;
            }
            if self.table.pane == Pane::Processes && !self.table.filter.is_empty() {
                self.table.search(String::new());
            } else if self.table.expanded {
                self.table.expanded = false;
            } else if self.table.pane != Pane::Processes {
                self.table.pane = Pane::Processes;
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

    fn sync_swarm(&mut self, ctx: &egui::Context) {
        self.swarm.sharing = self.viewer.enabled();
        self.swarm.mirrored = self.viewer.watching();
        // An authenticated dashboard can request rankings only on connections
        // the owner is already monitoring. It never adds an SSH destination.
        self.swarm.exploring =
            self.viewer.exploring() && (self.swarm.background || self.table.pane == Pane::Swarm);
        let visible = self.swarm.mirrored || ctx.input(|i| i.viewport().visible() != Some(false));
        let detail = match self.dialog {
            Some(Dialog::Machine(index)) if visible => index.checked_sub(1),
            _ => None,
        };
        let dashboard = self.table.pane == Pane::Swarm
            && !self.table.expanded
            && self.dialog.is_none()
            && visible;
        self.swarm
            .rankings((dashboard || self.swarm.exploring) && !self.schedule.paused);
        self.swarm.sync(
            ctx,
            self.table.pane == Pane::Swarm,
            self.schedule.paused,
            self.schedule.millis,
            detail,
        );
        let byte_open =
            self.byte_docked(ctx) && self.dialog.is_none() || self.dialog == Some(Dialog::Guide);
        if !byte_open {
            self.byte.clear_tasks();
        }
        let byte = byte_open && self.byte.wants_tasks() && self.swarm.combined();
        let reporting = self.dialog == Some(Dialog::Report) && self.report.tasks_live();
        if !reporting && !self.byte.wants_tasks() {
            self.task_feed = None;
        }
        let card = self.card_tree.is_some()
            && (dashboard || self.dialog == Some(Dialog::Guide))
            && self.swarm.combined()
            || byte
            || reporting;
        let reading_trees = (self.dialog == Some(Dialog::Tree) || card)
            && self.table.pane == Pane::Swarm
            && self.capture.is_none()
            && ctx.input(|i| i.viewport().visible() != Some(false));
        // An expanded aggregate excludes nested guests just like its card.
        let aggregate = card || self.tree.as_ref().is_some_and(tree::Panel::is_tasks);
        self.swarm
            .sync_trees(reading_trees, aggregate, self.tree.as_ref());
        let inspecting = match self.dialog {
            Some(Dialog::Machine(index)) if visible => Some(index),
            _ => None,
        };
        self.swarm
            .sync_container_detail(ctx, inspecting, self.private);
        if self.table.pane != Pane::Swarm || !self.swarm.combined() {
            self.byte.set_swarm(None, self.private);
        } else if !self.byte_docked(ctx) && self.dialog != Some(Dialog::Guide) {
            self.byte.forget_archive();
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
        let start = r.right() - if r.width() > 1130. { 466. } else { 437. };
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
        let combined = self.table.pane == Pane::Swarm && self.swarm.combined();
        let (mut light, mut state) = self.status(ctx);
        if combined && !self.schedule.paused && !matches!(state, "DELAYED" | "STOPPED") {
            let (live, total) = self.swarm.coverage();
            (light, state) = if live == 0 {
                (MUTED, "WAITING")
            } else if live < total {
                (GOLD, "PARTIAL")
            } else {
                (MINT, "LIVE")
            };
        }
        fill(p, rect(x + 15.0, y - 4.0, 8.0, 8.0), light);
        left(p, x + 31.0, y, state, pixel(21.0), light);

        let width = if big { 212. } else { 190. };
        let toggle = rect((x + 124.).min(start - width - 10.), y - 18., width, 36.);
        for (i, area) in [
            r.with_max_x(toggle.left() - 3.),
            r.with_min_x(toggle.right() + 3.).with_max_x(start - 3.),
        ]
        .into_iter()
        .enumerate()
        {
            if !area.is_positive() {
                continue;
            }
            let drag = ui.interact(
                area,
                ui.scope_id().with(("title-bar", i)),
                Sense::click_and_drag(),
            );
            if drag.double_clicked() {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!maxed));
            } else if drag.drag_started() {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
        }
        field(p, toggle, EDGE, INSET);
        for (i, (label, glyph, color, hint)) in [
            ("This PC", Glyph::Computer, MINT, "Show this PC’s dashboard"),
            (
                "Swarm",
                Glyph::Swarm,
                VIOLET,
                "Combine live hosts and rank their busiest processes over SSH",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let selected = combined == (i == 1);
            let half = toggle.width() / 2.;
            let area = rect(toggle.left() + i as f32 * half, y - 18., half, 36.).shrink(3.);
            let background = i == 1 && self.swarm.monitoring_in_background();
            let hint = if background {
                "Saved hosts are monitored in all views. Change this in Settings → History."
            } else {
                hint
            };
            let response = click(ui, area, ("scope", i));
            let hot = response.hovered() || response.has_focus();
            let tint = if selected {
                color
            } else if hot {
                BRIGHT
            } else {
                MUTED
            };
            if selected {
                field(p, area, blend(EDGE, color, 0.4), blend(PANEL, color, 0.14));
            } else if hot {
                fill(p, area, RAISED);
            }
            let l = area.center().x - if i == 0 { 37. } else { 32. };
            glyph.paint(p, pos2(l + 8., y), 16., tint);
            if background {
                fill(p, rect(area.right() - 9., area.top() + 4., 5., 5.), VIOLET);
            }
            left(p, l + 22., y, label, sans(13.), tint);
            if response.on_hover_text(hint).clicked() && (!selected || self.table.expanded) {
                ui.ctx().memory_mut(|m| {
                    swarm::surrender(m);
                    tree::surrender(m);
                });
                self.set_dashboard(i == 1);
            }
        }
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
            (
                Glyph::Close,
                "Hide in notification area  [Ctrl+W]  ·  Quit  [Ctrl+Q]",
            ),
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
                match i {
                    0 => ctx.send_viewport_cmd(ViewportCommand::Minimized(true)),
                    1 => ctx.send_viewport_cmd(ViewportCommand::Maximized(!maxed)),
                    _ => self.hide_window(ctx),
                }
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
            self.recorder.problem().unwrap_or(if self.viewer.enabled() {
                "Settings • Viewer enabled  [F1]"
            } else {
                "Settings and shortcuts  [F1]"
            }),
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
        let speed_button =
            res.on_hover_text("Set the sampling interval for this PC and all Swarm hosts");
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
        if self.viewer.enabled() {
            let color = if self.viewer.watching() { MINT } else { CYAN };
            fill(p, rect(origin + 2., y + 12., 30., 3.), color);
        }
        if self.recorder.problem().is_some() {
            fill(p, rect(origin + 28., y - 16., 6., 6.), GOLD);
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
            if self.swarm.combined() {
                let (live, total) = self.swarm.coverage();
                format!("{live} of {total} hosts")
            } else {
                format!("Up {}", format::duration(self.sample.host.uptime_secs))
            },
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
                if self.swarm.combined() {
                    format!("Interval {}", format::refresh(self.schedule.millis))
                } else {
                    format!("Sample {:.1} ms", self.sample.collection_ms)
                },
                mono(12.0),
                DIM,
            );
            ui.interact(sampling, ui.scope_id().with("duration"), Sense::hover())
                .on_hover_text(if self.swarm.combined() {
                    "Sampling interval for this PC and every connected host."
                } else {
                    "Elapsed time to collect all counters, including driver calls."
                });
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
                left(p, keybox.right() + 6., y, label, sans(12.5), MUTED);
                let end = keybox.right()
                    + match key {
                        "Space" => 57.,
                        "/" => 39.,
                        _ => 51.,
                    };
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
        let age = if self.swarm.combined() {
            self.swarm.combined_age()
        } else {
            self.history.elapsed_seconds()
        };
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
            || self.capture.is_some()
            || !matches!(self.dialog, Some(Dialog::Instrument(_)))
                && (self.table.expanded || self.dialog.is_some())
        {
            return 1.0;
        }
        let stamp = if self.swarm.combined() && self.dialog.is_none() {
            self.swarm.transition_at()
        } else {
            self.last_read
        };
        let Some(last) = stamp else {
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
        let Some(capture) = self.capture.as_mut() else {
            return;
        };
        if capture.destination.is_none() {
            return;
        }
        let delay = capture.deadline.saturating_duration_since(Instant::now());
        if !delay.is_zero() {
            ctx.request_repaint_after(delay);
            return;
        }
        // A covered window may not have painted even once. Start or poll
        // the initial read here so the PNG never contains a loading screen.
        let ready = match self.dialog {
            Some(Dialog::Report) => self.report.snapshot_ready(ctx, self.private),
            _ if self.local_tree.is_some() || self.card_tree.is_some() => {
                !self.table.stale && self.table.revision > 0
            }
            Some(Dialog::Fleets) => self
                .fleets
                .get_or_insert_default()
                .snapshot_ready(ctx, self.private),
            Some(Dialog::Agents) => self
                .agents
                .get_or_insert_default()
                .snapshot_ready(ctx, self.private),
            _ => true,
        };
        if !ready && capture.deadline.elapsed() < Duration::from_secs(10) {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        let Some(path) = capture.destination.take() else {
            return;
        };
        if !ready {
            eprintln!("Could not save snapshot: timed out reading the selected view.");
            ctx.send_viewport_cmd(ViewportCommand::Close);
            ctx.request_repaint();
            return;
        }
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
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        // Keep desktop pointer motion and keyboard input out of snapshot exports.
        if self.capture.is_some() {
            raw.events.retain(|e| matches!(e, Event::WindowFocused(_)));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.viewer.stop();
        self.control = None;
        self.swarm.stop();
        self.recorder.stop();
        self.save_display();
    }
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // The title bar and Ctrl+W hide the monitor. Leave WM_CLOSE alone
        // so Alt+F4, taskbar Quit and shutdown can always end the session.
        if std::mem::take(&mut self.hide_requested) && self.capture.is_none() {
            self.save_display();
            if !tray::hide(frame) {
                ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
            }
        }
        // Logic runs even when covered. A pending egui screenshot requests
        // its own paint, so submit it once the requested view is ready.
        self.screenshot(ctx);
        if let Some(pending) = self
            .control
            .as_ref()
            .and_then(crate::control::Control::take)
        {
            pending.handle(|request| self.handle_command(ctx, frame, request));
        }
        if self.swarm.reload_if_changed(ctx)
            && matches!(self.dialog, Some(Dialog::Machine(i)) if i > 0)
        {
            // Remote detail dialogs are indexed by their saved slot.
            self.dialog = None;
        }
        let inbox = self.monitor.take();
        let active = self.table.pane == Pane::Containers
            && !self.schedule.paused
            && (self.capture.is_some()
                || self.viewer.watching()
                || ctx.input(|i| i.viewport().visible() != Some(false)));
        if self.table.pane != Pane::Containers || (!active && !self.schedule.paused) {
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
            self.sync_swarm(ctx);
            self.mirror(ctx, true);
            return;
        }
        self.swarm.record_intervals(inbox.swarm);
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
            if self.motion_override.is_none() || self.reactions_override.is_none() {
                let system = preferences::system_motion();
                self.motion = self.motion_override.unwrap_or(system);
                self.byte_reactions = self.reactions_override.unwrap_or(system);
            }
            // Reuse the normal process snapshot. Even wsl.exe --list is
            // unnecessary on a PC without an active WSL environment.
            if update.data.host.processes_valid {
                self.wsl_running = update.data.host.processes.iter().any(|p| {
                    ["vmmemwsl", "vmmemwsl.exe", "wslhost.exe", "wslhost"]
                        .iter()
                        .any(|name| p.name.eq_ignore_ascii_case(name))
                });
            }
            self.swarm.wsl_running = self.wsl_running;
            if self.private {
                anonymize(&mut update.data);
            }
            // The table takes ownership of the process vector. Let Swarm
            // inspect the same redacted observation before it is moved.
            self.swarm.record_local(&update.data.host, update.ready);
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
        self.sync_swarm(ctx);
        // Service a pending viewer after draining the sampler. Covered
        // windows may have no paint pass before the next sampling tick.
        self.mirror(ctx, true);
    }
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.byte.input_changed = false;
        let shareable = self.can_mirror();
        chart::marker::reset(&ctx);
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
        // Export only the requested sheet. Keep the live process table out of the PNG.
        if self.capture.is_some()
            && matches!(
                self.dialog,
                Some(Dialog::Report | Dialog::Agents | Dialog::Fleets | Dialog::Tree)
            )
        {
            self.dialogs(&ctx);
            return;
        }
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
        let dock = if self.byte_docked(&ctx) && self.dialog != Some(Dialog::Guide) {
            let width = if body.width() >= 1640. {
                324.
            } else if body.width() >= 1440. {
                308.
            } else {
                286.
            };
            let side = body.with_min_x(body.right() - width);
            body.set_right(side.left() - gap);
            Some(side)
        } else {
            None
        };
        if !self.table.expanded {
            let top_h = (r.height() * 0.268).clamp(190.0, 322.0).round();
            let bottom_h = (r.height() * 0.173).clamp(130.0, 224.0).round();
            let panels = body.with_max_y(body.top() + top_h + bottom_h + gap);
            if self.table.pane == Pane::Swarm && self.swarm.combined() {
                let area =
                    self.swarm
                        .overview_graphs(ui, panels, gap, self.window, self.transition);
                self.swarm_processes(ui, area);
            } else if let Some(which) = self.dashboard().show(ui, panels, top_h, gap) {
                self.dialog = Some(Dialog::Instrument(which));
            }
            body.set_top(panels.bottom() + gap);
        }
        match self.table.pane {
            Pane::Containers => {
                self.table.pane = self.containers.show(
                    ui,
                    body,
                    &mut self.table.expanded,
                    self.schedule.paused,
                    self.container_feed.loading(),
                )
            }
            Pane::Processes => self.processes(ui, body),
            Pane::Swarm => {
                let (color, status) = self.status(&ctx);
                let local = (status, color);
                match self
                    .swarm
                    .show(ui, body, &mut self.table.expanded, local, &self.history)
                {
                    swarm::Action::Pane(pane) => {
                        if pane == Pane::Processes {
                            self.local_tree =
                                self.card_tree.as_ref().map(|panel| panel.for_scope(false));
                        }
                        self.table.pane = pane;
                    }
                    swarm::Action::Manage => self.dialog = Some(Dialog::Swarm),
                    swarm::Action::Report => self.dialog = Some(Dialog::Report),
                    swarm::Action::Agents => self.dialog = Some(Dialog::Agents),
                    swarm::Action::Fleets => self.dialog = Some(Dialog::Fleets),
                    swarm::Action::Trees => self.dialog = Some(Dialog::Tree),
                    swarm::Action::Inspect(idx) => self.dialog = Some(Dialog::Machine(idx)),
                    swarm::Action::None => (),
                }
            }
        }
        if let Some(side) = dock
            && self.draw_byte(ui, side)
        {
            self.byte.enabled = false;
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
        if self.dialog.is_none() {
            resize(ui, r);
        }
        let shareable = shareable && self.can_mirror();
        self.dialogs(&ctx);
        if self.dialog != Some(Dialog::Report) {
            self.report.dismiss();
        }
        self.track_report_task(self.report.tracked_task());
        if self.dialog != Some(Dialog::Fleets) {
            self.fleets = None;
        }
        if self.table.pane != Pane::Processes {
            self.local_tree = None;
        }
        if self.table.pane != Pane::Swarm || !self.swarm.combined() || self.table.expanded {
            self.card_tree = None;
        }
        if self.dialog != Some(Dialog::Tree) {
            self.close_tree();
        }
        if self.dialog != Some(Dialog::Agents) {
            self.agents = None;
        }
        if let Some(mark) = chart::marker::current(&ctx)
            && (mark.foreground || (dock.is_none() && self.dialog.is_none()))
        {
            self.byte.spike_card(&ctx, mark, self.schedule.paused);
        }
        // Act on a pause, a host edit or a tab switch in the same frame,
        // including the final visible frame before the app is covered.
        self.sync_swarm(&ctx);
        self.mirror(&ctx, shareable);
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

/// Keep visual review exports free of local process and device identities.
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
    // Use one anonymous label per group so a private grouped capture
    // preserves the member counts and sums of the original snapshot.
    let mut applications = std::collections::HashMap::new();
    let parents = tree::masked_parents(
        data.host
            .processes
            .iter()
            .map(|p| (p.pid, p.parent_pid, p.started)),
    );
    for (i, item) in data.host.processes.iter_mut().enumerate() {
        let label = item
            .application
            .as_deref()
            .unwrap_or(&item.name)
            .to_lowercase();
        let next = applications.len() + 1;
        item.application = Some(
            applications
                .entry(label)
                .or_insert_with(|| std::sync::Arc::<str>::from(format!("App {next:03}")))
                .clone(),
        );
        item.name = format!("Process {:03}", i + 1);
        item.pid = i as u32 + 100;
        item.parent_pid = parents[i];
        item.started = 1;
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

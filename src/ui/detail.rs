use super::chart::draw_graph;
use super::dashboard::core_grid;
use super::format as fmt;
use super::table::{cell_text, column_color};
use super::*;
use crate::{
    history::{Metric, percent},
    process::Column,
    telemetry::{Rail, power::Sharing},
};

const NOTICES: &str = concat!(
    include_str!("../../LICENSE"),
    "\n",
    include_str!("../../THIRD-PARTY.txt")
);

fn licenses(ui: &mut Ui, r: Rect) {
    let pal = palette(ui.ctx());
    // Thousands of lines, so lay out only the subset that is on screen.
    static LINES: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    let lines = LINES.get_or_init(|| NOTICES.lines().collect());
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt("license-text")
            .max_rect(r)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(r);
    child.spacing_mut().item_spacing.y = 0.;
    let font = mono(12.5);
    let height = child.fonts_mut(|fonts| fonts.row_height(&font));
    ScrollArea::both().auto_shrink([false, false]).show_rows(
        &mut child,
        height,
        lines.len(),
        |ui, range| {
            for &line in &lines[range] {
                ui.add(
                    Label::new(
                        RichText::new(if line.is_empty() { " " } else { line })
                            .font(font.clone())
                            .color(pal.text),
                    )
                    .extend()
                    .selectable(true),
                );
            }
        },
    );
}

impl App {
    pub(super) fn open_history(&mut self) {
        self.confirm_clear = false;
        self.recorder.dismiss_clear_status();
        // Remember the route on the sheet itself. A theme change while the
        // sheet is open can add or remove the sidebar underneath it.
        self.dialog = Some(Dialog::Recording {
            from_settings: self.dialog == Some(Dialog::Settings),
        });
    }

    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let pal = palette(ctx);
        let Some(dialog) = self.dialog.clone() else {
            return;
        };
        let dims = ctx.content_rect().size() - vec2(42.0, 42.0);
        if dialog == Dialog::Guide {
            let modal = Modal::new(Id::unique("byte-popup"))
                .frame(Frame::NONE)
                .backdrop_color(pal.backdrop(180))
                .show(ctx, |ui| {
                    let (r, _) =
                        ui.allocate_exact_size(vec2(340.0, dims.y.min(835.)), Sense::hover());
                    if self.draw_byte(ui, r) {
                        ui.close();
                    }
                });
            if modal.should_close() {
                self.dialog = None;
            }
            return;
        }
        let (size, name, icon, color) = match &dialog {
            Dialog::Guide => unreachable!(),
            Dialog::Instrument(kind) => {
                let (name, g, c) = kind.style(&pal);
                (vec2(876.0, 646.0).min(dims), name, g, c)
            }
            Dialog::Settings => (
                vec2(742.0, 629. + appearance::PICKER_HEIGHT).min(dims),
                if pal.id.light() {
                    "Settings"
                } else {
                    "SETTINGS"
                },
                Glyph::Settings,
                pal.accent,
            ),
            Dialog::Machine(idx) => (
                vec2(900., if *idx == 0 { 645. } else { 765. }).min(dims),
                "MACHINE",
                Glyph::Computer,
                pal.secondary,
            ),
            Dialog::Swarm => (
                vec2(700., 530.).min(dims),
                "SWARM",
                Glyph::Swarm,
                pal.secondary,
            ),
            Dialog::Tree => (
                vec2(1220., 748.).min(dims),
                if self.tree.as_ref().is_some_and(|t| t.is_usage()) {
                    "USAGE"
                } else if self.tree.as_ref().is_some_and(|t| t.is_tasks()) {
                    "TASKS"
                } else {
                    "PROCESS TREES"
                },
                if self.tree.as_ref().is_some_and(|t| t.is_tasks()) {
                    Glyph::Group
                } else {
                    Glyph::Tree
                },
                pal.accent,
            ),
            Dialog::Fleets => (
                vec2(1220., 748.).min(dims),
                "FLEETS",
                Glyph::Swarm,
                pal.secondary,
            ),
            Dialog::Agents => (
                vec2(1040., 636.).min(dims),
                "AGENT BOARD",
                Glyph::Group,
                pal.network,
            ),
            Dialog::Report => (
                vec2(1136., 724.).min(dims),
                if self.report.is_tasks() && self.table.pane != super::Pane::Swarm {
                    "TASK REPORT"
                } else {
                    "SWARM REPORT"
                },
                Glyph::Time,
                pal.accent,
            ),
            Dialog::Recording { .. } => (
                vec2(688., 538.).min(dims),
                "HISTORY",
                Glyph::Time,
                pal.accent,
            ),
            Dialog::Viewer => (
                vec2(676., 478.).min(dims),
                "WEB VIEWER",
                Glyph::Network,
                pal.network,
            ),
            Dialog::Licenses => (
                vec2(830., 620.).min(dims),
                "LICENSES",
                Glyph::List,
                pal.accent,
            ),
            Dialog::Process(id) => (
                if matches!(id, Identity::Group(_)) {
                    vec2(900., 650.)
                } else {
                    vec2(710., 478.)
                }
                .min(dims),
                if matches!(id, Identity::Group(_)) {
                    "GROUP DETAILS"
                } else {
                    "PROCESS DETAILS"
                },
                Glyph::Task,
                pal.accent,
            ),
        };
        let modal = Modal::new(Id::unique(("detail", &dialog)))
            .frame(Frame::NONE)
            .backdrop_color(pal.backdrop(198))
            .show(ctx, |ui| {
                let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                let p = ui.painter().clone();
                panel(&p, r, blend(pal.edge, color, 0.43), pal.panel);
                let inner = r.shrink(22.0);
                let y = r.top() + 32.0;
                icon.paint(&p, pos2(inner.left() + 12.0, y), 24.0, color);
                let title = left(
                    &p,
                    inner.left() + 35.0,
                    y,
                    name,
                    pal.display(28.0),
                    pal.bright,
                );
                if button(
                    ui,
                    rect(inner.right() - 29.0, y - 14.0, 29.0, 29.0),
                    "back",
                    Glyph::Close,
                    false,
                    "Close  [Esc]",
                ) {
                    ui.close();
                }
                let mut content = inner.with_min_y(r.top() + 61.0);
                hline(&p, inner.left(), r.top() + 56.0, inner.width(), pal.edge);
                match &dialog {
                    Dialog::Guide => unreachable!(),
                    Dialog::Licenses => {
                        if action(
                            ui,
                            rect(inner.right() - 207., y - 14., 158., 29.),
                            "Copy notices",
                            Glyph::Check,
                        ) {
                            ctx.copy_text(NOTICES.to_owned());
                        }
                        licenses(ui, content.with_min_y(content.top() + 5.));
                    }
                    Dialog::Machine(idx) => {
                        if let Some(source) = self.swarm.tree_id(*idx)
                            && action(
                                ui,
                                rect(inner.right() - RANGE_WIDTH - 201., y - 14., 140., 28.),
                                "Process tree",
                                Glyph::Tree,
                            )
                        {
                            self.tree = Some(tree::Panel::focused(source, None));
                            self.dialog = Some(Dialog::Tree);
                        }
                        self.history_picker(
                            ui,
                            rect(inner.right() - RANGE_WIDTH - 50., y - 14., RANGE_WIDTH, 28.),
                            "swarm-history",
                        );
                        let local = self.status(ctx);
                        if matches!(
                            self.swarm.details(
                                ui,
                                content,
                                *idx,
                                &self.history,
                                self.window,
                                local
                            ),
                            swarm::Action::Manage
                        ) {
                            self.dialog = Some(Dialog::Swarm);
                        }
                    }
                    Dialog::Swarm => {
                        if self.swarm.editor(ui, content, self.schedule.paused) {
                            self.table.pane = Pane::Swarm;
                            ui.close();
                        }
                    }
                    Dialog::Tree => self.show_tree(ui, content, title.right(), y),
                    Dialog::Fleets => {
                        if self
                            .fleets
                            .get_or_insert_default()
                            .show(ui, content, y, self.private)
                        {
                            self.set_dashboard(true);
                            ui.close();
                        }
                    }
                    Dialog::Agents => {
                        self.agents.get_or_insert_with(Default::default).show(
                            ui,
                            content,
                            y,
                            self.private,
                            &self.byte,
                        );
                    }
                    Dialog::Report => {
                        if matches!(
                            self.recorder.clear_status(),
                            Some(crate::archive::ClearStatus::Clearing)
                        ) {
                            center(
                                &p,
                                content.center().x,
                                content.center().y,
                                "Clearing saved history…",
                                sans(15.),
                                pal.accent,
                            );
                            ctx.request_repaint_after(Duration::from_millis(150));
                        } else {
                            self.show_report(ui, content, y);
                        }
                    }
                    Dialog::Recording { .. } => self.recording(ui, content),
                    Dialog::Viewer => self.viewer.settings(ui, content),
                    Dialog::Settings => {
                        if action(
                            ui,
                            rect(title.right() + 18., y - 14., 104., 29.),
                            "Swarm",
                            Glyph::Swarm,
                        ) {
                            self.swarm.edit(None);
                            self.dialog = Some(Dialog::Swarm);
                        }
                        if action(
                            ui,
                            rect(title.right() + 130., y - 14., 106., 29.),
                            "History",
                            Glyph::Time,
                        ) {
                            self.open_history();
                        }
                        if action(
                            ui,
                            rect(title.right() + 244., y - 14., 105., 29.),
                            "Viewer",
                            Glyph::Network,
                        ) {
                            self.dialog = Some(Dialog::Viewer);
                        }
                        if action(
                            ui,
                            rect(title.right() + 357., y - 14., 112., 29.),
                            "Licenses",
                            Glyph::List,
                        ) {
                            self.dialog = Some(Dialog::Licenses);
                        }
                        let height = 543. + appearance::PICKER_HEIGHT;
                        if content.height() < height {
                            scroll(ui, content, height, |ui, r| self.settings(ui, r));
                        } else {
                            self.settings(ui, content);
                        }
                    }
                    Dialog::Process(key) => {
                        if let Identity::Process(pid, start) = key
                            && action(
                                ui,
                                rect(inner.right() - 181., y - 14., 135., 29.),
                                "Show tree",
                                Glyph::Tree,
                            )
                        {
                            self.tree = Some(tree::Panel::focused(
                                tree::Source::Local,
                                Some((*pid, *start)),
                            ));
                            self.dialog = Some(Dialog::Tree);
                        }
                        self.process_detail(ui, content, key)
                    }
                    Dialog::Instrument(kind) => {
                        let kind = *kind;
                        let mut x = inner.right() - RANGE_WIDTH - 50.0;
                        self.history_picker(
                            ui,
                            rect(x, y - 13., RANGE_WIDTH, 26.),
                            "detail-window",
                        );
                        x -= 153.;
                        if action(
                            ui,
                            rect(x, y - 14., 144., 28.),
                            "Top processes",
                            Glyph::List,
                        ) {
                            self.rank_processes(kind);
                        }
                        let h = &self.sample.host;
                        let n = self.sample.gpu.adapters.len();
                        let subtitle = match kind {
                            Instrument::Cpu => h.cpu_name.clone(),
                            Instrument::Gpu => self
                                .sample
                                .adapter(self.selected_adapter)
                                .map_or_else(|| "No GPU detected".into(), |g| g.name.clone()),
                            Instrument::Memory => format!("{} physical", fmt::gb(h.memory.total)),
                            Instrument::Power => {
                                if self.sample.power.total_watts.is_none() {
                                    "System meter unavailable".into()
                                } else {
                                    self.dashboard().subtitle(kind)
                                }
                            }
                            Instrument::Network => format!(
                                "↓ {}    ↑ {}",
                                fmt::sized(h.network.received),
                                fmt::sized(h.network.sent)
                            ),
                            Instrument::Disk if h.disk.total == 0 => "Capacity unavailable".into(),
                            Instrument::Disk => format!(
                                "{} free of {}",
                                fmt::sized(h.disk.total.saturating_sub(h.disk.used)),
                                fmt::sized(h.disk.total)
                            ),
                        };
                        let switch = kind == Instrument::Gpu && n > 1;
                        let end = if switch { x - 92.0 } else { x - 14.0 };
                        fit(
                            &p,
                            rect(
                                title.right() + 16.0,
                                y - 13.0,
                                end - title.right() - 16.0,
                                26.0,
                            ),
                            &subtitle,
                            sans(14.0),
                            pal.text,
                            false,
                        );
                        if switch {
                            let current = self
                                .sample
                                .gpu
                                .adapters
                                .iter()
                                .position(|g| {
                                    Some((g.luid, g.physical_index)) == self.selected_adapter
                                })
                                .unwrap_or(0);
                            right(
                                &p,
                                x - 45.0,
                                y,
                                format!("{}/{n}", current + 1),
                                mono(12.5),
                                pal.secondary,
                            );
                            if button(
                                ui,
                                rect(x - 38.0, y - 13.0, 27.0, 27.0),
                                "adapter",
                                Glyph::ArrowRight,
                                false,
                                "Select next GPU",
                            ) {
                                let next = &self.sample.gpu.adapters[(current + 1) % n];
                                self.selected_adapter = Some((next.luid, next.physical_index));
                            }
                        }
                        content.set_top(content.top() + 11.0);
                        self.dashboard().detail(ui, content, kind);
                    }
                }
            });
        if modal.should_close() {
            self.dialog = matches!(
                dialog,
                Dialog::Licenses
                    | Dialog::Recording {
                        from_settings: true
                    }
                    | Dialog::Viewer
            )
            .then_some(Dialog::Settings);
        }
    }

    fn recording(&mut self, ui: &Ui, r: Rect) {
        let pal = palette(ui.ctx());
        use crate::archive::Mode;
        let p = ui.painter();
        let x = r.left();
        let y = r.top() + 22.;
        let previous = (self.recorder.mode, self.swarm.background);
        let mut picked = false;
        left(p, x, y, "Record on this PC", sans(16.), pal.bright);
        for (start, width, label, mode) in [
            (245., 63., "Off", Mode::Off),
            (315., 113., "Load only", Mode::Load),
            (435., 185., "Load + processes", Mode::Processes),
        ] {
            if choice(
                ui,
                rect(x + start, y - 15., width, 30.),
                "recording-mode",
                label,
                self.recorder.mode == mode,
            ) {
                picked = true;
                self.recorder.set(mode);
                self.confirm_clear = false;
            }
        }
        let detail = match self.recorder.mode {
            Mode::Off => {
                "Recording is off. Saved sessions remain available until you clear history."
            }
            Mode::Load => "Keep resource measurements without adding process names to history.",
            Mode::Processes => {
                "Sample the five busiest processes per host about every five seconds."
            }
        };
        left(p, x, y + 38., detail, sans(14.), pal.text);
        left(p, x, y + 73., "Monitor saved hosts", sans(15.), pal.bright);
        for (start, width, label, always) in [
            (245., 166., "Only in Swarm", false),
            (418., 202., "While WinRes is open", true),
        ] {
            if choice(
                ui,
                rect(x + start, y + 58., width, 30.),
                "monitor-hosts",
                label,
                self.swarm.background == always,
            ) {
                picked = true;
                self.swarm.background = always;
            }
        }
        if picked {
            let mode = self.recorder.mode;
            self.monitoring_save
                .apply(previous, (mode, self.swarm.background), |baseline| {
                    self.swarm.save_monitoring(baseline, mode)
                });
        }
        left(
            p,
            x,
            y + 105.,
            if self.swarm.background {
                "SSH starts when WinRes opens and stays active in all views. Pause stops all sampling."
            } else {
                "SSH starts in Swarm and stops when you leave. Pause stops all sampling."
            },
            sans(12.5),
            pal.muted,
        );
        hline(p, x, y + 125., r.width(), pal.line);
        let y = y + 39.;
        left(
            p,
            x,
            y + 115.,
            "LOCAL SQLITE HISTORY",
            pal.display(21.),
            pal.bright,
        );
        for (i, (name, value)) in [
            (
                "CPU, RAM, disk and network",
                "Minute totals for 30 days, then hourly",
            ),
            ("Busiest processes", "Top five names per minute for 7 days"),
            ("Storage", r"%LOCALAPPDATA%\WinRes\History"),
        ]
        .into_iter()
        .enumerate()
        {
            let y = y + 146. + i as f32 * 27.;
            left(p, x, y, name, sans(13.5), pal.muted);
            right(
                p,
                r.right(),
                y,
                value,
                if i == 2 { mono(12.) } else { sans(13.5) },
                pal.text,
            );
        }
        left(
            p,
            x,
            y + 228.,
            "Apps running as your user can read the database. Command lines and SSH keys are excluded.",
            sans(12.5),
            pal.muted,
        );
        hline(p, x, y + 251., r.width(), pal.line);
        left(p, x, y + 278., "AGENT CLI", pal.display(21.), pal.bright);
        let cmd = r".\WinRes.exe swarm load --since 15m --json";
        let bar = rect(x, y + 300., r.width() - 118., 34.);
        field(p, bar, pal.edge, pal.inset);
        left(p, x + 10., bar.center().y, cmd, mono(13.), pal.accent);
        if action(
            ui,
            rect(r.right() - 108., y + 300., 108., 34.),
            "Copy",
            Glyph::Check,
        ) {
            ui.ctx().copy_text(cmd.into());
        }
        if let Some(message) = self.monitoring_save.error() {
            left(p, x, y + 356., message, sans(13.), pal.danger);
        } else if let Some(status) = self.recorder.clear_status() {
            use crate::archive::ClearStatus;
            let (message, color) = match status {
                ClearStatus::Clearing => {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(150));
                    ("Clearing saved history…", pal.accent)
                }
                ClearStatus::Cleared => ("Saved history cleared.", pal.accent),
                ClearStatus::Failed => (
                    "Could not confirm deletion. Check the history folder or other open windows.",
                    pal.danger,
                ),
            };
            left(p, x, y + 356., message, sans(13.), color);
        } else if let Some(problem) = self.recorder.problem() {
            left(p, x, y + 356., problem, sans(13.), pal.danger);
        } else {
            left(
                p,
                x,
                y + 356.,
                "Reads saved measurements without opening SSH connections.",
                sans(13.),
                pal.muted,
            );
        }
        let bottom = r.bottom() - 19.;
        if self.confirm_clear {
            left(
                p,
                x,
                bottom,
                "Delete all saved sessions for every host?",
                sans(13.5),
                pal.danger,
            );
            if action(
                ui,
                rect(r.right() - 161., bottom - 15., 161., 30.),
                "Cancel",
                Glyph::Close,
            ) {
                self.confirm_clear = false;
            }
            if action(
                ui,
                rect(r.right() - 305., bottom - 15., 134., 30.),
                "Delete all",
                Glyph::Check,
            ) {
                self.report.dismiss();
                self.byte.forget_archive();
                self.recorder.clear();
                self.confirm_clear = false;
            }
        } else if action(
            ui,
            rect(r.right() - 161., bottom - 15., 161., 30.),
            "Clear history",
            Glyph::Close,
        ) {
            self.confirm_clear = true;
        }
    }

    fn settings(&mut self, ui: &Ui, r: Rect) {
        let top = r.top() + appearance::PICKER_HEIGHT;
        let picker = self
            .theme_picker
            .get_or_insert_with(|| appearance::Picker::new(&self.theme, self.capture.is_none()));
        if let Some(choice) = picker.show(
            ui,
            r.with_max_y(top),
            &self.theme,
            &self.byte,
            self.theme_error,
        ) {
            self.theme_error = choice
                .and_then(|design| {
                    if let Some(initial) = &mut self.preferences {
                        design.key.save()?;
                        initial.theme = design.key;
                    }
                    self.theme = design;
                    Ok(())
                })
                .err();
        }
        let r = r.with_min_y(top);
        let pal = palette(ui.ctx());
        let x = r.left();
        let painter = ui.painter().clone();
        let p = &painter;
        let y = r.top() + 70.0;
        let row = |name: &str, line: f32| {
            left(p, x, line, name, sans(15.0), pal.text);
        };
        row("This PC dashboard", y - 42.);
        right(
            p,
            r.right() - 156.,
            y - 42.,
            "Ctrl+L",
            mono(12.5),
            pal.muted,
        );
        if action(
            ui,
            rect(r.right() - 143., y - 57., 143., 30.),
            "Edit Layout",
            Glyph::Edit,
        ) {
            self.edit_layout();
            self.dialog = None;
        }
        row("Refresh all hosts", y);
        row("History window", y + 45.0);
        for (i, ms) in CADENCES.into_iter().enumerate() {
            let item = rect(r.right() - 288.0 + i as f32 * 73.0, y - 15.0, 68.0, 30.0);
            if choice(
                ui,
                item,
                "interval",
                &fmt::refresh(ms),
                self.schedule.millis == ms,
            ) {
                self.schedule.millis = ms;
                self.monitor.change(self.schedule);
            }
        }
        self.history_picker(ui, rect(r.right() - 288., y + 30., 291., 30.), "view-span");
        hline(p, x, y + 71.0, r.width(), pal.line);
        if toggle(
            ui,
            r,
            y + 99.0,
            "Always on top",
            "Keep the monitor above other windows.",
            self.topmost,
        ) {
            self.pin(ui.ctx());
        }
        if toggle(
            ui,
            r,
            y + 158.0,
            "GPU hardware sensors",
            "Read driver power, clocks, fan and temperature. May wake a laptop GPU.",
            self.schedule.gpu_sensors,
        ) {
            self.schedule.gpu_sensors = !self.schedule.gpu_sensors;
            self.monitor.change(self.schedule);
        }
        let guide = pal.guide.name();
        let reactions = if pal.reactive_guide() {
            format!("{guide} reactions")
        } else {
            format!("{guide} portrait")
        };
        for (line, name, setting, enabled, available) in [
            (
                y + 207.,
                "Smooth updates",
                &mut self.motion_override,
                &mut self.motion,
                true,
            ),
            (
                y + 247.,
                reactions.as_str(),
                &mut self.reactions_override,
                &mut self.byte_reactions,
                pal.reactive_guide(),
            ),
        ] {
            row(name, line);
            if !available {
                right(p, r.right(), line, "Static image", sans(13.), pal.muted);
                continue;
            }
            for (i, (label, value)) in [("System", None), ("On", Some(true)), ("Off", Some(false))]
                .into_iter()
                .enumerate()
            {
                let item = rect(r.right() - 215. + i as f32 * 73., line - 15., 68., 30.);
                if choice(ui, item, name, label, *setting == value) {
                    *setting = value;
                    *enabled = value.unwrap_or_else(super::preferences::system_motion);
                }
            }
        }
        left(
            p,
            x,
            y + 275.,
            "System follows Windows animation settings.",
            sans(12.7),
            pal.muted,
        );
        hline(p, x, y + 292., r.width(), pal.line);
        let y = y + 94.;
        let sharing = self.sample.power.sharing;
        let status = sharing.label();
        left(p, x, y + 216.0, "HWiNFO", sans(15.), pal.bright);
        right(
            p,
            r.right(),
            y + 216.,
            status,
            mono(13.),
            match sharing {
                Sharing::Connected => pal.accent,
                Sharing::Denied | Sharing::Running => pal.warning,
                _ => pal.muted,
            },
        );
        left(p, x, y + 237., sharing.hint(), sans(12.7), pal.muted);
        let y = y + 14.;
        hline(p, x, y + 240., r.width(), pal.line);
        left(p, x, y + 262., "SHORTCUTS", pal.display(21.), pal.bright);
        right(
            p,
            r.right(),
            y + 262.,
            format!("WinRes   v{}", env!("CARGO_PKG_VERSION")),
            mono(12.5),
            pal.muted,
        );
        let shortcut = format!("Show or hide {guide}");
        for (i, (key, action)) in [
            ("Space", "Pause or resume"),
            ("1–6", "Open a panel"),
            ("B", shortcut.as_str()),
            ("Ctrl+F", "Filter list"),
            ("G", "Group by app"),
            ("F", "Full list"),
            ("S / R", "Sort / reverse"),
            ("C / M", "Containers / Swarm"),
            ("Enter", "Details"),
            ("P", "Always on top"),
            ("F11", "Full screen"),
            ("W", "Power column"),
        ]
        .into_iter()
        .enumerate()
        {
            let x = x + (i % 3) as f32 * (r.width() / 3.0);
            let y = y + 286.0 + (i / 3) as f32 * 24.0;
            left(p, x, y, key, mono(12.0), pal.accent);
            left(p, x + 57.0, y, action, sans(12.8), pal.text);
        }
    }

    fn process_detail(&mut self, ui: &Ui, r: Rect, key: &Identity) {
        let pal = palette(ui.ctx());
        let painter = ui.painter().clone();
        let p = &painter;
        let grouped = matches!(key, Identity::Group(_));
        let Some(row) = self.table.find(key) else {
            center(
                p,
                r.center().x,
                r.center().y,
                if grouped {
                    "No processes remain in this group."
                } else {
                    "This process has ended."
                },
                sans(16.0),
                pal.muted,
            );
            return;
        };
        let x = r.left();
        let y = r.top() + 27.0;
        let id = if row.count > 1 {
            format!("{} processes", row.count)
        } else {
            format!("PID {}", row.pid)
        };
        let id_rect = right(p, r.right(), y, id, mono(14.0), pal.muted);
        if let Some(texture) = self.icons.get(row.pid, row.started, &row.name) {
            p.image(
                texture,
                rect(x, y - 14.0, 28.0, 28.0),
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            Glyph::App.paint(p, pos2(x + 14.0, y), 24.0, pal.memory);
        }
        fit(
            p,
            rect(x + 39.0, y - 17.0, id_rect.left() - x - 50.0, 34.0),
            &row.name,
            sans(20.0),
            pal.bright,
            false,
        );
        let summary = if grouped {
            let mut names: Vec<_> = row
                .members
                .iter()
                .map(|&i| self.table.rows[i].name.as_str())
                .collect();
            names.sort_unstable();
            names.dedup();
            let more = names.len().saturating_sub(4);
            names.truncate(4);
            let suffix = if more == 0 {
                String::new()
            } else {
                format!(" +{more} more")
            };
            format!(
                "{} threads     •     {}{suffix}",
                cell_text(row, Column::Threads),
                names.join(", ")
            )
        } else {
            let created = std::time::UNIX_EPOCH.checked_add(Duration::from_nanos(
                row.started
                    .saturating_sub(116_444_736_000_000_000)
                    .saturating_mul(100),
            ));
            let age = created
                .and_then(|when| self.sampled_at.duration_since(when).ok())
                .map(|age| fmt::duration(age.as_secs()))
                .unwrap_or_else(|| fmt::DASH.into());
            let parent = self
                .table
                .rows
                .iter()
                .find(|other| other.pid == row.parent_pid && other.started <= row.started)
                .map(|other| format!("{} ({})", other.name, other.pid))
                .unwrap_or_else(|| row.parent_pid.to_string());
            format!(
                "{} threads     •     Running {}     •     Parent  {parent}",
                row.threads, age
            )
        };
        fit(
            p,
            rect(x, y + 20.0, r.width(), 23.0),
            &summary,
            sans(13.5),
            pal.muted,
            false,
        );
        let y = if grouped {
            let detail = self
                .table
                .group_charts(ui, r.with_min_y(r.top() + 73.), key, row);
            detail.top() - 57.
        } else {
            y
        };
        for (i, col) in [
            Column::Cpu,
            Column::Ram,
            Column::Gpu,
            Column::Vram,
            Column::Power,
            Column::Net,
            Column::Read,
            Column::Write,
        ]
        .into_iter()
        .enumerate()
        {
            let cell = rect(
                x + (i % 4) as f32 * ((r.width() + 8.0) / 4.0),
                y + 57.0 + (i / 4) as f32 * 78.0,
                (r.width() + 8.0) / 4.0 - 8.0,
                70.0,
            );
            field(p, cell, pal.line, pal.inset);
            let label = match col {
                Column::Net => "Network I/O",
                Column::Read if !row.disk_specific => "I/O read",
                Column::Write if !row.disk_specific => "I/O write",
                Column::Read => "Disk read",
                Column::Write => "Disk write",
                Column::Power => "Est. power",
                _ => col.label(),
            };
            left(
                p,
                cell.left() + 11.0,
                cell.top() + 18.0,
                label,
                sans(13.0),
                pal.muted,
            );
            left(
                p,
                cell.left() + 11.0,
                cell.top() + 45.0,
                cell_text(row, col),
                mono(16.0),
                column_color(&pal, col),
            );
            ui.interact(cell, ui.scope_id().with(("info", col)), Sense::hover())
                .on_hover_text(col.hint());
        }
        let extras = if let Some(bytes) = row.gpu_shared {
            format!("Shared GPU memory    {}", fmt::sized(bytes))
        } else {
            "No shared GPU memory counter for this process.".to_owned()
        };
        let rails = format!(
            "CPU ~ {}    GPU ~ {}",
            cell_text(row, Column::CpuPower),
            cell_text(row, Column::GpuPower)
        );
        let rail_rect = right(p, r.right(), y + 230.0, rails, mono(12.5), pal.warning);
        fit(
            p,
            rect(x, y + 218.0, rail_rect.left() - x - 12., 24.),
            &extras,
            sans(13.5),
            pal.text,
            false,
        );
        left(
            p,
            x,
            y + 255.0,
            if grouped {
                "CPU shows the share of this PC. The graph shows the equivalent number of cores."
            } else {
                "Power estimates use CPU and GPU activity. The process has no individual wattmeter."
            },
            sans(13.0),
            pal.muted,
        );
        let network = if row.network.is_none() {
            "Windows has no network byte counter for this sample."
        } else {
            "Network combines send and receive. Windows may charge kernel traffic to System."
        };
        if y + 287. < r.bottom() - 50. {
            left(p, x, y + 277.0, network, sans(13.0), pal.muted);
        }
        if y + 314. < r.bottom() - 50.
            && row.count == 1
            && let Some(note) = self.byte.process_note(row.pid, row.started)
        {
            Glyph::Talk.paint(p, pos2(x + 8., y + 303.), 16., pal.secondary);
            let name = left(
                p,
                x + 23.,
                y + 303.,
                pal.guide.name(),
                sans(13.),
                pal.secondary,
            );
            let start = name.right() + 9.;
            fit(
                p,
                rect(start, y + 293., r.right() - start, 20.),
                &note,
                mono(12.5),
                pal.text,
                false,
            );
        }
        hline(p, x, r.bottom() - 50.0, r.width(), pal.line);
        let b = rect(r.right() - 154.0, r.bottom() - 35.0, 154.0, 34.0);
        let search = if grouped {
            action(ui, b, "Show processes", Glyph::List)
        } else {
            action(ui, b, "Filter by name", Glyph::Search)
        };
        if row.count == 1
            && action(
                ui,
                b.translate(vec2(-141.0, 0.0)).with_max_x(b.left() - 9.0),
                "Copy PID",
                Glyph::Check,
            )
        {
            ui.ctx().copy_text(row.pid.to_string());
        }
        if search {
            let name = if grouped {
                crate::process::Query::for_app(&row.name)
            } else {
                row.name.clone()
            };
            self.table.grouped = false;
            self.table.search(name);
            ui.close();
        }
    }
}

pub(super) fn action(ui: &Ui, r: Rect, name: &str, glyph: Glyph) -> bool {
    let pal = palette(ui.ctx());
    let response = click(ui, r, name);
    let hot = response.hovered() || response.has_focus();
    let painter = ui.painter().clone();
    let p = &painter;
    field(
        p,
        r,
        if hot { pal.accent } else { pal.edge },
        if hot { pal.active_bg } else { pal.raised },
    );
    glyph.paint(p, pos2(r.left() + 20.0, r.center().y), 15.0, pal.accent);
    left(
        p,
        r.left() + 37.0,
        r.center().y,
        name,
        sans(14.0),
        pal.bright,
    );
    response.clicked()
}

fn toggle(ui: &Ui, r: Rect, y: f32, name: &str, hint: &str, on: bool) -> bool {
    let pal = palette(ui.ctx());
    let response = click(ui, rect(r.left(), y - 23.0, r.width(), 51.0), name);
    let hot = response.hovered() || response.has_focus();
    let painter = ui.painter().clone();
    let p = &painter;
    left(
        p,
        r.left(),
        y - 7.0,
        name,
        sans(15.0),
        if hot { pal.bright } else { pal.text },
    );
    left(p, r.left(), y + 13.0, hint, sans(12.7), pal.muted);
    switch(p, r.right(), y, on);
    response.clicked()
}

pub(super) fn switch(p: &Painter, edge: f32, y: f32, on: bool) {
    let pal = palette(p.ctx());
    let field_r = rect(edge - 48.0, y - 10.0, 48.0, 23.0);
    if pal.id.light() {
        let track = field_r.with_min_x(edge - 40.);
        let knob = pos2(
            if on { edge - 11.5 } else { track.left() + 11.5 },
            track.center().y,
        );
        p.rect_filled(track, 12., if on { pal.accent } else { pal.readout_edge });
        p.circle_filled(knob + vec2(0., 0.7), 10., Color32::from_black_alpha(28));
        p.circle_filled(knob, 9.5, Color32::WHITE);
        return;
    }
    field(
        p,
        field_r,
        if on { pal.accent } else { pal.dim },
        if on { pal.active_bg } else { pal.inset },
    );
    let knob = rect(
        if on {
            field_r.right() - 20.0
        } else {
            field_r.left() + 4.0
        },
        field_r.top() + 4.0,
        16.0,
        15.0,
    );
    fill(p, knob, if on { pal.accent } else { pal.muted });
    if on {
        Glyph::Check.paint(p, knob.center(), 11.0, pal.inset);
    }
}

impl Dashboard<'_> {
    fn detail(&self, ui: &mut Ui, r: Rect, kind: Instrument) {
        let pal = palette(ui.ctx());
        let selected = self
            .data
            .adapter(self.selected)
            .map(|g| (g.luid, g.physical_index))
            .unwrap_or_default();
        let rail = self.data.power_reading().0;
        let mut temperature_source = None;
        let lines = match kind {
            Instrument::Cpu => {
                let mut lines = vec![self.trace("CPU load", Metric::Cpu, pal.accent)];
                temperature_source = self.history.recent_temperature_source();
                if temperature_source.is_some() {
                    lines.push(self.trace("CPU temperature", Metric::CpuTemp, pal.warning));
                }
                lines
            }
            Instrument::Gpu => vec![
                self.trace("GPU load", Metric::Gpu(selected), pal.secondary),
                self.trace("VRAM", Metric::Vram(selected), pal.memory),
            ],
            Instrument::Memory => vec![
                self.trace("Physical", Metric::Memory, pal.memory),
                self.trace("Commit", Metric::Commit, pal.secondary),
            ],
            Instrument::Power => {
                let mut traces = Vec::new();
                if matches!(rail, Rail::Components | Rail::System) {
                    traces.push(self.trace(rail.label(), Metric::Power(rail), pal.warning));
                }
                traces.extend([
                    self.trace("CPU", Metric::CpuPower, pal.accent),
                    self.trace("GPU", Metric::GpuPower, pal.secondary),
                ]);
                traces
            }
            Instrument::Network => vec![
                self.trace("Download", Metric::Download, pal.network),
                self.trace("Upload", Metric::Upload, pal.upload),
            ],
            Instrument::Disk => vec![
                self.trace("Read", Metric::Read, pal.danger),
                self.trace("Write", Metric::Write, pal.warning),
            ],
        };
        let mirrored = matches!(kind, Instrument::Network | Instrument::Disk);
        let plot_h = (r.height()
            * if kind == Instrument::Power {
                0.32
            } else {
                0.392
            })
        .round();
        let plot = r.with_max_y(r.top() + plot_h);
        let selected = if temperature_source.is_some() {
            // Percent and degrees have independent scales.
            let split = plot.center().x.round();
            let load = draw_graph(ui, plot.with_max_x(split - 6.), &lines[..1], false, true);
            let temp = draw_graph(ui, plot.with_min_x(split + 6.), &lines[1..], false, true);
            load.map(|v| v.with_sibling(&lines[0], &lines[1]))
                .or_else(|| temp.map(|v| v.with_sibling(&lines[1], &lines[0])))
        } else {
            draw_graph(ui, plot, &lines, mirrored, true)
        };
        let mut y = r.top() + plot_h + 22.0;
        let painter = ui.painter().clone();
        let p = &painter;
        let x = r.left();
        // Reserve the same space with and without a selection. The cursor
        // readings sit next to Current so neither the plot nor controls move.
        let pitch = r.width() * 0.157;
        let col = |i: usize| r.right() - 10.0 - (3 - i) as f32 * pitch;
        let hover_x = col(0) - pitch;
        let header_y = y;
        left(p, x, y, "Sensor", sans(13.0), pal.muted);
        for (i, name) in ["Current", "Minimum", "Average", "Peak"]
            .into_iter()
            .enumerate()
        {
            right(p, col(i), y, name, sans(13.0), pal.muted);
        }
        y += 15.0;
        for (i, t) in lines.iter().enumerate() {
            if i % 2 == 0 {
                fill(p, rect(x, y, r.width(), 32.0), pal.raised);
            }
            fill(p, rect(x + 8.0, y + 12.0, 7.0, 7.0), t.color);
            left(p, x + 24.0, y + 16.0, t.name, sans(14.0), pal.bright);
            let s = t.stats();
            let last = t.data.points.last().and_then(|v| v.1);
            for (j, v) in [last, Some(s.min), Some(s.avg), Some(s.max)]
                .into_iter()
                .enumerate()
            {
                right(
                    p,
                    col(j),
                    y + 16.0,
                    fmt::metric(t.metric, v.filter(|_| s.count > 0)),
                    mono(13.5),
                    if j == 0 { t.color } else { pal.text },
                );
            }
            y += 32.0;
        }
        if let Some(sample) = selected {
            let slot = rect(
                hover_x - pitch + 5.,
                header_y - 13.,
                pitch + 3.,
                y - header_y + 14.,
            );
            field(p, slot, pal.readout_edge, pal.readout);
            Glyph::Time.paint(p, pos2(slot.left() + 14., header_y), 13., pal.muted);
            right(p, hover_x, header_y, sample.label(), mono(12.), pal.bright);
            for (i, t) in lines.iter().enumerate() {
                let value = sample.value(t);
                let line_y = header_y + 31. + i as f32 * 32.;
                fit(
                    p,
                    rect(slot.left() + 6., line_y - 11., pitch - 11., 22.),
                    &fmt::metric(t.metric, value),
                    mono(13.5),
                    if value.is_some() { t.color } else { pal.muted },
                    true,
                );
            }
        }
        y += 11.0;
        hline(p, x, y, r.width(), pal.edge);
        let lower = r.with_min_y(y + 9.0);
        match kind {
            Instrument::Cpu => self.processor_info(ui, lower, temperature_source),
            Instrument::Power => self.power_info(ui, lower),
            Instrument::Gpu => self.gpu_info(ui, lower),
            Instrument::Memory => self.memory_info(ui, lower),
            Instrument::Network | Instrument::Disk => self.io_info(ui, lower, kind),
        }
    }

    fn processor_info(&self, ui: &mut Ui, r: Rect, temperature_source: Option<&str>) {
        let pal = palette(ui.ctx());
        let painter = ui.painter().clone();
        let p = &painter;
        let h = &self.data.host;
        let y = r.top() + 14.0;
        let clock = right(p, r.right(), y, fmt::clock(h.freq_mhz), mono(13.), pal.text);
        // Reserve a fixed slot between the identity and the aggregate clock.
        // Hovering a logical CPU never moves or covers either label.
        let slot = rect(r.center().x - 84., y - 12., 264., 24.);
        let label = rect(r.left(), y - 11., slot.left() - r.left() - 8., 22.);
        let subtitle = if label.width() >= 300. {
            format!(
                "{} physical cores    /    {} logical processors",
                h.physical_cores,
                h.cores.len()
            )
        } else {
            format!(
                "{} cores    /    {} threads",
                h.physical_cores,
                h.cores.len()
            )
        };
        fit(p, label, &subtitle, sans(14.), pal.bright, false);
        let mut hovered = None;
        let core_r = if let Some(source) = temperature_source {
            fit(
                p,
                rect(r.left(), y + 9., r.width(), 22.),
                &format!("Temperature sensor   ·   {source}"),
                sans(13.),
                pal.warning,
                false,
            );
            r.with_min_y(y + 45.)
        } else {
            r.with_min_y(y + 20.)
        };
        if h.cpu_valid {
            let cols = if h.cores.len() > 8 { 4 } else { 2 };
            let count = h.cores.len().div_ceil(cols).max(1);
            let height = (count as f32 * 20.0)
                .max(core_r.height())
                .min(count as f32 * 45.0);
            scroll(ui, core_r, height, |ui, inner| {
                hovered = core_grid(ui, inner, h, cols, self.previous_cores, self.tween);
            });
        } else {
            center(
                p,
                core_r.center().x,
                core_r.center().y,
                "Waiting for CPU counters",
                sans(14.0),
                pal.muted,
            );
        }
        if let Some(i) = hovered {
            field(p, slot, pal.readout_edge, pal.readout);
            left(
                p,
                slot.left() + 9.,
                y,
                format!("Logical CPU {i}"),
                sans(13.),
                pal.bright,
            );
            right(
                p,
                slot.left() + 169.,
                y,
                fmt::percent(Some(h.cores[i])),
                mono(13.),
                pal.accent,
            );
            right(
                p,
                slot.right() - 9.,
                y,
                fmt::clock(h.core_clocks.get(i).copied().unwrap_or_default()),
                mono(12.),
                pal.text,
            );
        }
        if r.width() >= 744. && h.freq_mhz > 0 {
            right(
                p,
                clock.left() - 10.,
                y,
                "Est. active clock",
                sans(12.),
                pal.muted,
            );
        }
    }

    fn power_info(&self, ui: &mut Ui, r: Rect) {
        let pal = palette(ui.ctx());
        let painter = ui.painter().clone();
        let p = &painter;
        let x = r.left();
        let power = &self.data.power;
        let split = x + 333.0;
        let board = self
            .data
            .gpu
            .adapters
            .iter()
            .filter(|g| g.dedicated)
            .filter_map(|g| g.power_source)
            .collect::<Vec<_>>()
            .join(", ");
        let system = power.total_source.unwrap_or("Unavailable");
        let cpu = power.cpu_source.unwrap_or("Unavailable");
        let hwinfo = power.sharing.label();
        let names = [
            ("System", system),
            ("CPU", cpu),
            (
                "GPU",
                if board.is_empty() {
                    "Unavailable"
                } else {
                    &board
                },
            ),
            ("HWiNFO", hwinfo),
        ];
        let end = r.bottom() - 46.0;
        let step = ((end - r.top()) / 4.0).min(34.0);
        for (i, (label, value)) in names.into_iter().enumerate() {
            let y = r.top() + step * (i as f32 + 0.5);
            left(p, x, y, label, sans(13.5), pal.muted);
            fit(
                p,
                rect(x + 79.0, y - 11.0, split - x - 97.0, 23.0),
                value,
                sans(13.5),
                pal.text,
                true,
            );
        }
        vline(p, split, r.top() + 3.0, end - r.top(), pal.line);
        let cells = rect(
            split + 16.0,
            r.top(),
            r.right() - split - 16.0,
            end - r.top(),
        );
        if power.core_watts.is_empty() {
            center(
                p,
                cells.center().x,
                cells.center().y,
                "No individual core power meters",
                sans(13.5),
                pal.muted,
            );
        } else {
            let n = power.core_watts.len();
            let cols = if n > 12 && !power.core_watts[0].0.starts_with('P') {
                4
            } else {
                3
            };
            let rows = n.div_ceil(cols);
            scroll(
                ui,
                cells,
                (rows as f32 * 23.0)
                    .max(cells.height())
                    .min(rows as f32 * 36.0),
                |ui, area| {
                    let painter = ui.painter().clone();
                    let p = &painter;
                    let pitch = area.width() / cols as f32;
                    let height = area.height() / rows as f32;
                    for (i, (name, value)) in power.core_watts.iter().enumerate() {
                        let x = area.left() + pitch * (i / rows) as f32;
                        let y = area.top() + height * ((i % rows) as f32 + 0.5);
                        left(p, x, y, name, sans(12.5), pal.muted);
                        right(
                            p,
                            x + pitch - 12.0,
                            y,
                            fmt::watts(Some(*value)),
                            mono(12.0),
                            pal.accent,
                        );
                    }
                },
            );
        }
        hline(p, x, r.bottom() - 39.0, r.width(), pal.line);
        let note = match self.data.power_reading().0 {
            Rail::Components => {
                "CPU + GPU excludes other components. A system meter or a supported PSU sensor is needed for total power."
            }
            Rail::System => match power.total_source {
                Some("HWiNFO PSU input") => {
                    "PSU input includes conversion losses. CPU and GPU readings are already part of this total."
                }
                Some("HWiNFO PSU output" | "HWiNFO PSU output sum" | "LHM PSU output") => {
                    "PSU output covers DC power delivered to the PC. Wall power also includes conversion losses."
                }
                Some("Windows system rail" | "HWiNFO platform" | "HWiNFO Psys") => {
                    "The platform meter covers the components reported by firmware. Wall power can differ."
                }
                Some("Battery discharge") => {
                    "Battery discharge measures the power the battery supplies while the PC is unplugged."
                }
                _ => {
                    "System power comes from the listed meter. CPU and GPU readings are shown separately."
                }
            },
            _ => {
                "Only available meters are shown. HWiNFO can share additional readings from supported hardware."
            }
        };
        fit(
            p,
            rect(x, r.bottom() - 29., r.width(), 24.),
            note,
            sans(13.0),
            pal.muted,
            false,
        );
    }
    fn gpu_info(&self, ui: &Ui, r: Rect) {
        let Some(g) = self.data.adapter(self.selected) else {
            return;
        };
        let shared = g
            .shared_used
            .map_or_else(|| fmt::DASH.into(), |v| fmt::pair(v, g.shared_total));
        let memory = g
            .vram_used
            .map_or_else(|| fmt::DASH.into(), |v| fmt::pair(v, g.vram_total));
        let clock = g.clock_mhz.map_or_else(|| fmt::DASH.into(), fmt::clock);
        let fan = g
            .fan_pct
            .map_or_else(|| fmt::DASH.into(), |f| format!("{f}%"));
        let source = g.power_source.unwrap_or("No sensor");
        let fields = [
            ("Dedicated", memory),
            ("Shared", shared),
            ("Clock", clock),
            ("Fan", fan),
            ("Temperature", fmt::temp(g.temp_c)),
            ("Power", fmt::watts(g.power_w)),
            (
                "Adapter",
                if g.dedicated {
                    "Discrete".into()
                } else {
                    "Integrated".into()
                },
            ),
            ("Power source", source.into()),
        ];
        pairs(ui, r, &fields);
    }
    fn memory_info(&self, ui: &Ui, r: Rect) {
        let pal = palette(ui.ctx());
        let m = &self.data.host.memory;
        let fields = [
            ("Physical memory", fmt::gb(m.total)),
            ("In use", fmt::gb(m.used)),
            ("Available", fmt::gb(m.total.saturating_sub(m.used))),
            ("Cached", fmt::gb(m.cached)),
            ("Committed", fmt::gb(m.commit_used)),
            ("Commit limit", fmt::gb(m.commit_limit)),
        ];
        pairs(ui, r.with_max_y(r.bottom() - 40.0), &fields);
        left(
            ui.painter(),
            r.left(),
            r.bottom() - 15.0,
            "Cached memory can also be available. Commit measures virtual memory backed by RAM or a page file.",
            sans(13.0),
            pal.muted,
        );
    }
    fn io_info(&self, ui: &mut Ui, r: Rect, kind: Instrument) {
        let pal = palette(ui.ctx());
        let h = &self.data.host;
        let disk = kind == Instrument::Disk;
        let headers = if disk {
            ["Volume", "Used", "Free", "Read", "Write"]
        } else {
            ["Interface", "Received", "Sent", "Down", "Up"]
        };
        let count = if disk {
            h.disk.drives.len()
        } else {
            h.network.interfaces.len()
        };
        let x = r.left();
        let right_col = |i: usize| r.right() - 17.0 - (4 - i) as f32 * 134.0;
        let y = r.top() + 14.0;
        left(ui.painter(), x, y, headers[0], sans(13.5), pal.muted);
        for (i, name) in headers.into_iter().enumerate().skip(1) {
            right(ui.painter(), right_col(i), y, name, sans(13.5), pal.muted);
        }
        let area = r.with_min_y(r.top() + 31.0);
        if count == 0 {
            center(
                ui.painter(),
                area.center().x,
                area.center().y,
                "No active devices",
                sans(14.0),
                pal.muted,
            );
            return;
        }
        scroll(ui, area, count as f32 * 58.0, |ui, body| {
            let painter = ui.painter().clone();
            let p = &painter;
            let device_width = right_col(1) - x - 137.0;
            for i in 0..count {
                let y = body.top() + 58.0 * i as f32;
                hline(p, x, y, body.width(), pal.line);
                let rate = |v, valid: bool| {
                    if valid {
                        fmt::rate(v)
                    } else {
                        fmt::DASH.into()
                    }
                };
                let (values, colors) = if disk {
                    let d = &h.disk.drives[i];
                    left(
                        p,
                        x,
                        y + 19.0,
                        format!("{}     {}", d.name, fmt::sized(d.total)),
                        mono(13.0),
                        pal.bright,
                    );
                    segmented(
                        p,
                        rect(x, y + 34.0, device_width, 9.0),
                        percent(d.used, d.total).unwrap_or_default(),
                        pal.danger,
                        7.0,
                    );
                    (
                        [
                            fmt::sized(d.used),
                            fmt::sized(d.total.saturating_sub(d.used)),
                            rate(d.read_bps, d.valid),
                            rate(d.write_bps, d.valid),
                        ],
                        [pal.text, pal.text, pal.danger, pal.warning],
                    )
                } else {
                    let n = &h.network.interfaces[i];
                    fit(
                        p,
                        rect(x, y + 7.0, device_width, 22.0),
                        &n.name,
                        sans(14.0),
                        pal.bright,
                        false,
                    );
                    fit(
                        p,
                        rect(x, y + 27.0, device_width, 21.0),
                        &n.description,
                        sans(12.5),
                        pal.muted,
                        false,
                    );
                    (
                        [
                            fmt::sized(n.received),
                            fmt::sized(n.sent),
                            rate(n.down_bps, n.valid),
                            rate(n.up_bps, n.valid),
                        ],
                        [pal.text, pal.text, pal.network, pal.upload],
                    )
                };
                for (j, text) in values.iter().enumerate() {
                    right(p, right_col(j + 1), y + 28.0, text, mono(13.0), colors[j]);
                }
            }
        });
    }
}

fn pairs(ui: &Ui, r: Rect, fields: &[(&str, String)]) {
    let pal = palette(ui.ctx());
    let painter = ui.painter().clone();
    let p = &painter;
    let rows = fields.len().div_ceil(2);
    let h = (r.height() / rows as f32).min(53.0);
    let pitch = (r.width() + 36.0) / 2.0;
    for (i, (name, text)) in fields.iter().enumerate() {
        let x = r.left() + (i % 2) as f32 * pitch;
        let y = r.top() + h * (i / 2) as f32;
        left(p, x, y + h / 2.0, name, sans(14.0), pal.muted);
        fit(
            p,
            rect(x + 110.0, y, pitch - 146.0, h),
            text,
            mono(14.0),
            pal.text,
            true,
        );
        if i / 2 + 1 < rows {
            hline(p, x, y + h, pitch - 36.0, pal.line);
        }
    }
}

fn scroll(ui: &mut Ui, r: Rect, h: f32, render: impl FnOnce(&Ui, Rect)) {
    let mut scroll_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("sensor-scroll")
            .max_rect(r)
            .layout(Layout::top_down(Align::Min)),
    );
    scroll_ui.set_clip_rect(r);
    // A partially visible setting should still look scrollable while idle.
    scroll_ui.style_mut().spacing.scroll.dormant_handle_opacity = 0.58;
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(&mut scroll_ui, |ui| {
            let (_, inner) = ui.allocate_space(vec2((r.width() - 8.0).max(1.0), h));
            render(ui, inner);
        });
}

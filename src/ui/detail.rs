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
                            .color(INK),
                    )
                    .extend()
                    .selectable(true),
                );
            }
        },
    );
}

impl App {
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.clone() else {
            return;
        };
        let dims = ctx.content_rect().size() - vec2(42.0, 42.0);
        if dialog == Dialog::Guide {
            let modal = Modal::new(Id::unique("byte-popup"))
                .frame(Frame::NONE)
                .backdrop_color(Color32::from_rgba_unmultiplied(3, 7, 15, 180))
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
                let (name, g, c) = kind.style();
                (vec2(876.0, 646.0).min(dims), name, g, c)
            }
            Dialog::Settings => (
                vec2(650.0, 583.0).min(dims),
                "SETTINGS",
                Glyph::Settings,
                MINT,
            ),
            Dialog::Licenses => (vec2(830., 620.).min(dims), "LICENSES", Glyph::List, MINT),
            Dialog::Process(_) => (
                vec2(710.0, 478.0).min(dims),
                "PROCESS DETAILS",
                Glyph::Task,
                MINT,
            ),
        };
        let modal = Modal::new(Id::unique(("detail", &dialog)))
            .frame(Frame::NONE)
            .backdrop_color(Color32::from_rgba_unmultiplied(3, 7, 15, 198))
            .show(ctx, |ui| {
                let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                let p = ui.painter().clone();
                panel(&p, r, blend(EDGE, color, 0.43), PANEL);
                let inner = r.shrink(22.0);
                let y = r.top() + 32.0;
                icon.paint(&p, pos2(inner.left() + 12.0, y), 24.0, color);
                let title = left(&p, inner.left() + 35.0, y, name, pixel(28.0), BRIGHT);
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
                hline(&p, inner.left(), r.top() + 56.0, inner.width(), EDGE);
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
                    Dialog::Settings => {
                        if action(
                            ui,
                            rect(title.right() + 18., y - 14., 112., 29.),
                            "Licenses",
                            Glyph::List,
                        ) {
                            self.dialog = Some(Dialog::Licenses);
                        }
                        right(
                            &p,
                            inner.right() - 46.0,
                            y,
                            format!("WinRes   v{}", env!("CARGO_PKG_VERSION")),
                            mono(12.5),
                            MUTED,
                        );
                        self.settings(ui, content);
                    }
                    Dialog::Process(key) => self.process_detail(ui, content, key),
                    Dialog::Instrument(kind) => {
                        let kind = *kind;
                        let x = inner.right() - RANGE_WIDTH - 50.0;
                        self.history_picker(
                            ui,
                            rect(x, y - 13., RANGE_WIDTH, 26.),
                            "detail-window",
                        );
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
                                "{} received   /   {} sent",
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
                            INK,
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
                                VIOLET,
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
            self.dialog = (dialog == Dialog::Licenses).then_some(Dialog::Settings);
        }
    }

    fn settings(&mut self, ui: &Ui, r: Rect) {
        let x = r.left();
        let painter = ui.painter().clone();
        let p = &painter;
        let y = r.top() + 28.0;
        let row = |name: &str, line: f32| {
            left(p, x, line, name, sans(15.0), INK);
        };
        row("Refresh interval", y);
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
        hline(p, x, y + 71.0, r.width(), LINE);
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
        let mid = r.center().x;
        vline(p, mid, y + 196., 42., LINE);
        if toggle(
            ui,
            r.with_max_x(mid - 18.),
            y + 217.0,
            "Smooth updates",
            "Animate charts and meters.",
            self.motion,
        ) {
            self.motion = !self.motion;
        }
        if toggle(
            ui,
            r.with_min_x(mid + 18.),
            y + 217.0,
            "Byte reactions",
            "Follow the pointer and wave on click.",
            self.byte_reactions,
        ) {
            self.byte_reactions = !self.byte_reactions;
        }
        let y = y + 54.0;
        hline(p, x, y + 193.0, r.width(), LINE);
        let sharing = self.sample.power.sharing;
        let status = sharing.label();
        left(p, x, y + 218.0, "HWiNFO", sans(15.0), BRIGHT);
        right(
            p,
            r.right(),
            y + 218.0,
            status,
            mono(13.0),
            match sharing {
                Sharing::Connected => MINT,
                Sharing::Denied | Sharing::Running => GOLD,
                _ => MUTED,
            },
        );
        left(p, x, y + 242.0, sharing.hint(), sans(13.0), MUTED);
        hline(p, x, y + 266.0, r.width(), LINE);
        left(p, x, y + 293.0, "SHORTCUTS", pixel(21.0), BRIGHT);
        for (i, (key, action)) in [
            ("Space", "Pause or resume"),
            ("1–6", "Open a panel"),
            ("B", "Show or hide Byte"),
            ("Ctrl F", "Filter list"),
            ("G", "Group by name"),
            ("F", "Full list"),
            ("S / R", "Sort / reverse"),
            ("C", "Containers"),
            ("Enter", "Details"),
            ("P", "Always on top"),
            ("F11", "Full screen"),
            ("W", "Power column"),
        ]
        .into_iter()
        .enumerate()
        {
            let x = x + (i % 3) as f32 * (r.width() / 3.0);
            let y = y + 323.0 + (i / 3) as f32 * 28.0;
            left(p, x, y, key, mono(12.0), MINT);
            left(p, x + 57.0, y, action, sans(12.8), INK);
        }
    }

    fn process_detail(&mut self, ui: &Ui, r: Rect, key: &Identity) {
        let painter = ui.painter().clone();
        let p = &painter;
        let Some(row) = self.table.find(key) else {
            center(
                p,
                r.center().x,
                r.center().y,
                "This process has ended.",
                sans(16.0),
                MUTED,
            );
            return;
        };
        let x = r.left();
        let y = r.top() + 27.0;
        let id = if row.count > 1 {
            format!("{} instances", row.count)
        } else {
            format!("PID {}", row.pid)
        };
        let id_rect = right(p, r.right(), y, id, mono(14.0), MUTED);
        if let Some(texture) = self.icons.get(row.pid, row.started, &row.name) {
            p.image(
                texture,
                rect(x, y - 14.0, 28.0, 28.0),
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            Glyph::App.paint(p, pos2(x + 14.0, y), 24.0, BLUE);
        }
        fit(
            p,
            rect(x + 39.0, y - 17.0, id_rect.left() - x - 50.0, 34.0),
            &row.name,
            sans(20.0),
            BRIGHT,
            false,
        );
        let summary = if row.count > 1 {
            format!("{} threads across all matching executables", row.threads)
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
            MUTED,
            false,
        );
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
            field(p, cell, LINE, INSET);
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
                MUTED,
            );
            left(
                p,
                cell.left() + 11.0,
                cell.top() + 45.0,
                cell_text(row, col),
                mono(16.0),
                column_color(col),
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
        let rail_rect = right(p, r.right(), y + 230.0, rails, mono(12.5), GOLD);
        fit(
            p,
            rect(x, y + 218.0, rail_rect.left() - x - 12., 24.),
            &extras,
            sans(13.5),
            INK,
            false,
        );
        left(
            p,
            x,
            y + 255.0,
            "Power estimates use CPU and GPU activity. The process has no individual wattmeter.",
            sans(13.0),
            MUTED,
        );
        let network = if row.network.is_none() {
            "Windows has no network byte counter for this sample."
        } else {
            "Network combines send and receive. Windows may charge kernel traffic to System."
        };
        left(p, x, y + 277.0, network, sans(13.0), MUTED);
        if row.count == 1
            && let Some(note) = self.byte.process_note(row.pid, row.started)
        {
            Glyph::Talk.paint(p, pos2(x + 8., y + 303.), 16., VIOLET);
            left(p, x + 23., y + 303., "Byte", sans(13.), VIOLET);
            left(p, x + 62., y + 303., note, mono(12.5), INK);
        }
        hline(p, x, r.bottom() - 50.0, r.width(), LINE);
        let b = rect(r.right() - 154.0, r.bottom() - 35.0, 154.0, 34.0);
        let search = action(ui, b, "Filter by name", Glyph::Search);
        let name = row.name.clone();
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
            self.table.grouped = false;
            self.table.search(name);
            ui.close();
        }
    }
}

fn action(ui: &Ui, r: Rect, name: &str, glyph: Glyph) -> bool {
    let response = click(ui, r, name);
    let hot = response.hovered() || response.has_focus();
    let painter = ui.painter().clone();
    let p = &painter;
    field(
        p,
        r,
        if hot { MINT } else { EDGE },
        if hot { rgb(0x173539) } else { RAISED },
    );
    glyph.paint(p, pos2(r.left() + 20.0, r.center().y), 15.0, MINT);
    left(p, r.left() + 37.0, r.center().y, name, sans(14.0), BRIGHT);
    response.clicked()
}

fn toggle(ui: &Ui, r: Rect, y: f32, name: &str, hint: &str, on: bool) -> bool {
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
        if hot { BRIGHT } else { INK },
    );
    left(p, r.left(), y + 13.0, hint, sans(12.7), MUTED);
    let field_r = rect(r.right() - 48.0, y - 10.0, 48.0, 23.0);
    field(
        p,
        field_r,
        if on { MINT } else { DIM },
        if on { rgb(0x153735) } else { INSET },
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
    fill(p, knob, if on { MINT } else { MUTED });
    if on {
        Glyph::Check.paint(p, knob.center(), 11.0, INSET);
    }
    response.clicked()
}

impl Dashboard<'_> {
    fn detail(&self, ui: &mut Ui, r: Rect, kind: Instrument) {
        let selected = self
            .data
            .adapter(self.selected)
            .map(|g| (g.luid, g.physical_index))
            .unwrap_or_default();
        let rail = self.data.power_reading().0;
        let mut temperature_source = None;
        let lines = match kind {
            Instrument::Cpu => {
                let mut lines = vec![self.trace("CPU load", Metric::Cpu, MINT)];
                temperature_source = self.history.recent_temperature_source();
                if temperature_source.is_some() {
                    lines.push(self.trace("CPU temperature", Metric::CpuTemp, GOLD));
                }
                lines
            }
            Instrument::Gpu => vec![
                self.trace("GPU load", Metric::Gpu(selected), VIOLET),
                self.trace("VRAM", Metric::Vram(selected), BLUE),
            ],
            Instrument::Memory => vec![
                self.trace("Physical", Metric::Memory, BLUE),
                self.trace("Commit", Metric::Commit, VIOLET),
            ],
            Instrument::Power => {
                let mut traces = Vec::new();
                if matches!(rail, Rail::Components | Rail::System) {
                    traces.push(self.trace(rail.label(), Metric::Power(rail), GOLD));
                }
                traces.extend([
                    self.trace("CPU", Metric::CpuPower, MINT),
                    self.trace("GPU", Metric::GpuPower, VIOLET),
                ]);
                traces
            }
            Instrument::Network => vec![
                self.trace("Download", Metric::Download, CYAN),
                self.trace("Upload", Metric::Upload, PINK),
            ],
            Instrument::Disk => vec![
                self.trace("Read", Metric::Read, CORAL),
                self.trace("Write", Metric::Write, GOLD),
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
        left(p, x, y, "Sensor", sans(13.0), MUTED);
        for (i, name) in ["Current", "Minimum", "Average", "Peak"]
            .into_iter()
            .enumerate()
        {
            right(p, col(i), y, name, sans(13.0), MUTED);
        }
        y += 15.0;
        for (i, t) in lines.iter().enumerate() {
            if i % 2 == 0 {
                fill(p, rect(x, y, r.width(), 32.0), RAISED);
            }
            fill(p, rect(x + 8.0, y + 12.0, 7.0, 7.0), t.color);
            left(p, x + 24.0, y + 16.0, t.name, sans(14.0), BRIGHT);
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
                    if j == 0 { t.color } else { INK },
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
            field(p, slot, READOUT_EDGE, rgb(0x17283e));
            Glyph::Time.paint(p, pos2(slot.left() + 14., header_y), 13., MUTED);
            right(p, hover_x, header_y, sample.label(), mono(12.), BRIGHT);
            for (i, t) in lines.iter().enumerate() {
                let value = sample.value(t);
                let line_y = header_y + 31. + i as f32 * 32.;
                fit(
                    p,
                    rect(slot.left() + 6., line_y - 11., pitch - 11., 22.),
                    &fmt::metric(t.metric, value),
                    mono(13.5),
                    if value.is_some() { t.color } else { MUTED },
                    true,
                );
            }
        }
        y += 11.0;
        hline(p, x, y, r.width(), EDGE);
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
        let painter = ui.painter().clone();
        let p = &painter;
        let h = &self.data.host;
        let y = r.top() + 14.0;
        let subtitle = format!(
            "{} physical cores    /    {} logical processors",
            h.physical_cores,
            h.cores.len()
        );
        let clock = right(p, r.right(), y, fmt::clock(h.freq_mhz), mono(13.), INK);
        fit(
            p,
            rect(r.left(), y - 11., clock.left() - r.left() - 8., 22.),
            &subtitle,
            sans(14.),
            BRIGHT,
            false,
        );
        let core_r = if let Some(source) = temperature_source {
            fit(
                p,
                rect(r.left(), y + 9., r.width(), 22.),
                &format!("Temperature sensor   ·   {source}"),
                sans(13.),
                GOLD,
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
            let mut hovered = None;
            scroll(ui, core_r, height, |ui, inner| {
                hovered = core_grid(ui, inner, &h.cores, cols, self.previous_cores, self.tween);
            });
            if let Some(i) = hovered {
                let slot = rect(r.center().x - 91., y - 12., 182., 24.);
                field(p, slot, READOUT_EDGE, rgb(0x17283e));
                left(
                    p,
                    slot.left() + 9.,
                    y,
                    format!("Logical CPU {i}"),
                    sans(13.),
                    BRIGHT,
                );
                right(
                    p,
                    slot.right() - 9.,
                    y,
                    fmt::percent(Some(h.cores[i])),
                    mono(13.),
                    MINT,
                );
            }
        } else {
            center(
                p,
                core_r.center().x,
                core_r.center().y,
                "Waiting for CPU counters",
                sans(14.0),
                MUTED,
            );
        }
    }

    fn power_info(&self, ui: &mut Ui, r: Rect) {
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
            left(p, x, y, label, sans(13.5), MUTED);
            fit(
                p,
                rect(x + 79.0, y - 11.0, split - x - 97.0, 23.0),
                value,
                sans(13.5),
                INK,
                true,
            );
        }
        vline(p, split, r.top() + 3.0, end - r.top(), LINE);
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
                MUTED,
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
                        left(p, x, y, name, sans(12.5), MUTED);
                        right(
                            p,
                            x + pitch - 12.0,
                            y,
                            fmt::watts(Some(*value)),
                            mono(12.0),
                            MINT,
                        );
                    }
                },
            );
        }
        hline(p, x, r.bottom() - 39.0, r.width(), LINE);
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
            MUTED,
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
            MUTED,
        );
    }
    fn io_info(&self, ui: &mut Ui, r: Rect, kind: Instrument) {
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
        left(ui.painter(), x, y, headers[0], sans(13.5), MUTED);
        for (i, name) in headers.into_iter().enumerate().skip(1) {
            right(ui.painter(), right_col(i), y, name, sans(13.5), MUTED);
        }
        let area = r.with_min_y(r.top() + 31.0);
        if count == 0 {
            center(
                ui.painter(),
                area.center().x,
                area.center().y,
                "No active devices",
                sans(14.0),
                MUTED,
            );
            return;
        }
        scroll(ui, area, count as f32 * 58.0, |ui, body| {
            let painter = ui.painter().clone();
            let p = &painter;
            let device_width = right_col(1) - x - 137.0;
            for i in 0..count {
                let y = body.top() + 58.0 * i as f32;
                hline(p, x, y, body.width(), LINE);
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
                        BRIGHT,
                    );
                    segmented(
                        p,
                        rect(x, y + 34.0, device_width, 9.0),
                        percent(d.used, d.total).unwrap_or_default(),
                        CORAL,
                        7.0,
                    );
                    (
                        [
                            fmt::sized(d.used),
                            fmt::sized(d.total.saturating_sub(d.used)),
                            rate(d.read_bps, d.valid),
                            rate(d.write_bps, d.valid),
                        ],
                        [INK, INK, CORAL, GOLD],
                    )
                } else {
                    let n = &h.network.interfaces[i];
                    fit(
                        p,
                        rect(x, y + 7.0, device_width, 22.0),
                        &n.name,
                        sans(14.0),
                        BRIGHT,
                        false,
                    );
                    fit(
                        p,
                        rect(x, y + 27.0, device_width, 21.0),
                        &n.description,
                        sans(12.5),
                        MUTED,
                        false,
                    );
                    (
                        [
                            fmt::sized(n.received),
                            fmt::sized(n.sent),
                            rate(n.down_bps, n.valid),
                            rate(n.up_bps, n.valid),
                        ],
                        [INK, INK, CYAN, PINK],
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
    let painter = ui.painter().clone();
    let p = &painter;
    let rows = fields.len().div_ceil(2);
    let h = (r.height() / rows as f32).min(53.0);
    let pitch = (r.width() + 36.0) / 2.0;
    for (i, (name, text)) in fields.iter().enumerate() {
        let x = r.left() + (i % 2) as f32 * pitch;
        let y = r.top() + h * (i / 2) as f32;
        left(p, x, y + h / 2.0, name, sans(14.0), MUTED);
        fit(
            p,
            rect(x + 110.0, y, pitch - 146.0, h),
            text,
            mono(14.0),
            INK,
            true,
        );
        if i / 2 + 1 < rows {
            hline(p, x, y + h, pitch - 36.0, LINE);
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
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(&mut scroll_ui, |ui| {
            let (_, inner) = ui.allocate_space(vec2((r.width() - 8.0).max(1.0), h));
            render(ui, inner);
        });
}

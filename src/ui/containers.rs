//! A read-only table of Windows and WSL engines. Rebuild the grouped index on a new
//! snapshot, filter or sort change. Only visible rows are laid out and drawn.
use super::{format as fmt, glyph::Glyph, style::*};
use crate::containers::{Container, Engine};
use eframe::egui::*;
use std::cmp::Ordering;

pub(super) fn search_id() -> Id {
    Id::unique("winres-container-search")
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
enum Column {
    Name,
    ImageName,
    ShortId,
    Status,
    #[default]
    Cpu,
    Memory,
    Read,
    Write,
    Pids,
}
use Column::*;

impl Column {
    const ALL: [Self; 9] = [
        Name, ImageName, ShortId, Status, Cpu, Memory, Read, Write, Pids,
    ];

    fn text(self) -> bool {
        matches!(self, Name | ImageName | ShortId | Status)
    }

    fn label(self) -> &'static str {
        match self {
            Name => "Name",
            ImageName => "Image",
            ShortId => "Short ID",
            Status => "Status",
            Cpu => "CPU",
            Memory => "Memory",
            Read => "Disk read",
            Write => "Disk write",
            Pids => "PIDs",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Name => "Container name. Sorts within each engine.",
            ImageName => "Image reported by the container engine",
            ShortId => "First 12 characters of the container ID",
            Status => "Sort Docker status text alphabetically, including uptime and health.",
            Cpu => {
                "Linux uses 100% per virtual CPU. Native Windows containers report a share of machine capacity."
            }
            Memory => {
                "WSL excludes inactive file cache. Windows Docker stats are approximate. Hover a row for its memory limit."
            }
            Read => "Block device reads per second",
            Write => "Block device writes per second",
            Pids => "Tasks in this container's cgroup, including threads",
        }
    }

    fn compare(self, a: &Container, b: &Container, ascending: bool) -> Ordering {
        let order = match self {
            Name => text_order(&a.name, &b.name, ascending),
            ImageName => text_order(&a.image, &b.image, ascending),
            ShortId => text_order(&a.id, &b.id, ascending),
            Status => text_order(&a.status, &b.status, ascending),
            Cpu => compare(cpu(a), cpu(b), ascending, |a, b| a.total_cmp(&b)),
            Memory => numeric(a.memory, b.memory, ascending),
            Read => numeric(a.read, b.read, ascending),
            Write => numeric(a.write, b.write, ascending),
            Pids => numeric(a.pids, b.pids, ascending),
        };
        order
            .then_with(|| text_order(&a.name, &b.name, true))
            .then_with(|| a.id.cmp(&b.id))
    }
}

fn compare<T>(
    a: Option<T>,
    b: Option<T>,
    ascending: bool,
    cmp: impl FnOnce(T, T) -> Ordering,
) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => {
            if ascending {
                cmp(a, b)
            } else {
                cmp(b, a)
            }
        }
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (None, None) => Ordering::Equal,
    }
}

fn numeric(a: Option<u64>, b: Option<u64>, ascending: bool) -> Ordering {
    compare(a, b, ascending, |a, b| a.cmp(&b))
}

fn text_order(a: &str, b: &str, ascending: bool) -> Ordering {
    compare(
        (!a.is_empty()).then_some(a),
        (!b.is_empty()).then_some(b),
        ascending,
        |a, b| {
            a.bytes()
                .map(|c| c.to_ascii_lowercase())
                .cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
        },
    )
}

fn cpu(row: &Container) -> Option<f32> {
    row.cpu_pct.filter(|v| v.is_finite() && *v >= 0.)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    Heading {
        engine: usize,
        count: usize,
        metadata_only: bool,
    },
    Row {
        engine: usize,
        row: usize,
    },
}

#[derive(Default)]
pub(super) struct View {
    engines: Vec<Engine>,
    lines: Vec<Line>,
    total: usize,
    matching: usize,
    column: Column,
    ascending: bool,
    filter: String,
    focus: bool,
    reset_scroll: bool,
    selected: Option<usize>,
    scroll_to: bool,
    offset: f32,
    short_id_visible: bool,
    details_open: bool,
}

impl View {
    #[cfg(test)]
    pub(super) fn snapshot_counts(&self) -> (usize, usize) {
        (
            self.total,
            self.engines
                .iter()
                .flat_map(|e| &e.rows)
                .filter(|row| row.cpu_pct.is_some() && row.read.is_some() && row.write.is_some())
                .count(),
        )
    }

    pub(super) fn set(&mut self, engines: Vec<Engine>) {
        self.total = engines.iter().map(|e| e.rows.len()).sum();
        let old = std::mem::replace(&mut self.engines, engines);
        let previous = self.selected.and_then(|i| self.lines.get(i)).copied();
        self.rebuild();
        // Row and engine indices can both change when a distribution exits.
        if let Some(Line::Row { engine, row }) = previous {
            let source = &old[engine];
            self.selected = self.lines.iter().position(|line| match *line {
                Line::Row { engine: e, row: i } => {
                    self.engines[e].name == source.name
                        && self.engines[e].rows[i].id == source.rows[row].id
                }
                _ => false,
            });
        }
        if self.selected.is_none() {
            self.dismiss_details();
        } else if self.details_open {
            self.scroll_to = true;
        }
    }

    pub(super) fn clear_snapshot(&mut self) {
        if !self.engines.is_empty() {
            self.set(Vec::new());
            self.reset_scroll = true;
        }
    }

    pub(super) fn focus(&mut self) {
        self.dismiss_details();
        self.focus = true;
    }

    pub(super) fn toggle_details(&mut self) {
        if self.selected.is_some() {
            self.details_open = !self.details_open;
            self.scroll_to = self.details_open;
        }
    }

    pub(super) fn dismiss_details(&mut self) -> bool {
        std::mem::take(&mut self.details_open)
    }

    pub(super) fn clear_filter(&mut self) -> bool {
        if self.filter.is_empty() {
            return false;
        }
        self.filter.clear();
        self.changed();
        true
    }

    pub(super) fn cycle_sort(&mut self, reverse: bool) {
        let column = if reverse {
            self.column
        } else {
            let all = Column::ALL;
            let i = (self.column as usize + 1) % all.len();
            if all[i] == ShortId && !self.short_id_visible {
                Status
            } else {
                all[i]
            }
        };
        self.sort_by(column);
    }

    pub(super) fn navigate(&mut self, step: isize) {
        let row = |&i: &usize| matches!(self.lines[i], Line::Row { .. });
        let next = match self.selected {
            Some(i) if step < 0 => (0..i).rev().filter(row).take(step.unsigned_abs()).last(),
            Some(i) => (i + 1..self.lines.len())
                .filter(row)
                .take(step as usize)
                .last(),
            None => (0..self.lines.len()).find(row),
        };
        if let Some(i) = next {
            self.selected = Some(i);
            self.scroll_to = true;
        }
    }

    fn sort_by(&mut self, column: Column) {
        // Sorting changes only our index. Preserve the selected record by
        // its immutable source and row within this snapshot.
        let previous = self.selected.map(|i| self.lines[i]);
        self.ascending = if self.column == column {
            !self.ascending
        } else {
            column.text()
        };
        self.column = column;
        self.rebuild();
        self.selected = previous.and_then(|line| self.lines.iter().position(|item| *item == line));
        self.reset_scroll = self.selected.is_none();
        self.scroll_to = self.selected.is_some();
    }

    fn changed(&mut self) {
        self.reset_scroll = true;
        self.selected = None;
        self.dismiss_details();
        self.scroll_to = false;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        self.lines.clear();
        self.matching = 0;
        let query = self.filter.trim().to_lowercase();
        let mut matches = Vec::new();
        for (engine, source) in self.engines.iter().enumerate() {
            matches.clear();
            // Filter the distro itself without matching every WSL engine
            // just because the user typed a letter in "WSL" or "Docker".
            let distro_matches = !query.is_empty()
                && source
                    .name
                    .strip_prefix("WSL · ")
                    .and_then(|s| s.split(" · ").next())
                    .is_some_and(|name| name.to_lowercase().contains(&query));
            for (i, row) in source.rows.iter().enumerate() {
                if query.is_empty()
                    || distro_matches
                    || row
                        .id
                        .get(..query.len())
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&query))
                    || row.name.to_lowercase().contains(&query)
                    || row.image.to_lowercase().contains(&query)
                {
                    matches.push(i);
                }
            }
            if self.total > 0
                && !query.is_empty()
                && matches.is_empty()
                && source.status.as_deref().is_none_or(str::is_empty)
            {
                continue;
            }
            matches.sort_unstable_by(|&a, &b| {
                self.column
                    .compare(&source.rows[a], &source.rows[b], self.ascending)
            });
            self.matching += matches.len();
            self.lines.push(Line::Heading {
                engine,
                count: matches.len(),
                metadata_only: !matches.is_empty()
                    && matches.iter().all(|&i| {
                        let row = &source.rows[i];
                        row.cpu_usec.is_none()
                            && cpu(row).is_none()
                            && row.memory.is_none()
                            && row.read.is_none()
                            && row.write.is_none()
                            && row.pids.is_none()
                    }),
            });
            self.lines
                .extend(matches.iter().map(|&row| Line::Row { engine, row }));
        }
    }

    fn toolbar(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        expanded: &mut bool,
        paused: bool,
        loading: bool,
    ) -> bool {
        let p = ui.painter().clone();
        let y = r.center().y;
        let x = r.left() + 16.;
        Glyph::Container.paint(&p, pos2(x + 11., y), 24., CYAN);
        let title = left(&p, x + 32., y, "CONTAINERS", pixel(25.), BRIGHT);
        let count = if self.filter.trim().is_empty() {
            self.total.to_string()
        } else {
            format!("{} / {}", self.matching, self.total)
        };
        let badge = rect(
            title.right() + 10.,
            y - 11.,
            count.len() as f32 * 8. + 16.,
            22.,
        );
        field(&p, badge, EDGE, RAISED);
        center(&p, badge.center().x, y, count, mono(12.5), INK);
        let back = rect(badge.right() + 12., y - 15., 112., 30.);
        let response = click(ui, back, "containers-processes");
        let hot = response.hovered() || response.has_focus();
        field(
            &p,
            back,
            if hot { MINT } else { EDGE },
            if hot { rgb(0x163a3a) } else { RAISED },
        );
        Glyph::Task.paint(&p, pos2(back.left() + 18., y), 16., MINT);
        left(
            &p,
            back.left() + 34.,
            y,
            "Processes",
            sans(13.),
            if hot { BRIGHT } else { INK },
        );
        let switch = response.on_hover_text("Show processes  [C]").clicked();

        let toggle = rect(r.right() - 47., y - 15., 32., 30.);
        let icon = if *expanded {
            Glyph::Shrink
        } else {
            Glyph::Expand
        };
        if button(
            ui,
            toggle,
            "expand-containers",
            icon,
            *expanded,
            "Toggle full container list  [F]",
        ) {
            *expanded = !*expanded;
        }
        let w = (r.width() * 0.27).clamp(264., 380.);
        let search = rect(toggle.left() - 8. - w, y - 15., w, 30.);
        if (paused || loading) && search.left() - back.right() > 110. {
            let (icon, title, color) = if paused {
                (Glyph::Pause, "Paused", GOLD)
            } else {
                (Glyph::Time, "Checking…", MUTED)
            };
            icon.paint(&p, pos2(back.right() + 22., y), 14., color);
            left(&p, back.right() + 34., y, title, sans(12.5), color);
        }
        let focused = self.focus || ui.memory(|m| m.has_focus(search_id()));
        field(&p, search, if focused { MINT } else { EDGE }, INSET);
        Glyph::Search.paint(
            &p,
            pos2(search.left() + 16., y),
            14.,
            if focused { MINT } else { MUTED },
        );
        let text = search.shrink2(vec2(29., 4.));
        let input = TextEdit::singleline(&mut self.filter)
            .id(search_id())
            .hint_text(RichText::new("Name, image, distro or ID").color(MUTED))
            .desired_width(text.width())
            .font(sans(13.5))
            .text_color(BRIGHT)
            .frame(Frame::NONE)
            .margin(0.);
        let response = ui.place(text, input);
        if std::mem::take(&mut self.focus) {
            response.request_focus();
        }
        if response.changed() {
            self.changed();
        }
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.clear_filter();
        }
        response
            .on_hover_text("Search by name, image, WSL distribution or ID prefix  [/]  [Ctrl+F]");
        let clear = rect(search.right() - 27., y - 12., 24., 24.);
        let focus_area = if self.filter.is_empty() {
            if !focused {
                center(&p, clear.center().x, y, "/", mono(14.), DIM);
            }
            search.with_min_x(text.right())
        } else {
            let clear_button = click(ui, clear, "clear-container-filter");
            Glyph::Close.paint(
                &p,
                clear.center(),
                10.,
                if clear_button.hovered() {
                    BRIGHT
                } else {
                    MUTED
                },
            );
            if clear_button.on_hover_text("Clear filter  [Esc]").clicked() {
                self.clear_filter();
            }
            search.with_min_x(clear.right())
        };
        for (i, area) in [search.with_max_x(text.left()), focus_area]
            .into_iter()
            .enumerate()
        {
            if click(ui, area, ("focus-container-search", i)).clicked() {
                ui.memory_mut(|m| m.request_focus(search_id()));
            }
        }
        switch
    }

    fn headers(&mut self, ui: &Ui, header: Rect, columns: &[(Column, Rect); 9]) {
        let p = ui.painter();
        fill(p, header, RAISED);
        hline(p, header.left(), header.bottom(), header.width(), EDGE);
        let font = sans(if header.width() < 1150. { 12. } else { 13. });
        for &(col, cell) in columns {
            if cell.width() <= 0. {
                continue;
            }
            let response = click(ui, cell, ("container-sort", col));
            let current = col == self.column;
            let hot = response.hovered() || response.has_focus();
            if hot {
                fill(p, cell, EDGE);
            }
            let color = if current {
                MINT
            } else if hot {
                BRIGHT
            } else {
                MUTED
            };
            let y = cell.center().y;
            let x = if col.text() {
                left(p, cell.left() + 7., y, col.label(), font.clone(), color).right() + 11.
            } else {
                right(p, cell.right() - 7., y, col.label(), font.clone(), color).left() - 10.
            };
            if current {
                let icon = if self.ascending {
                    Glyph::Up
                } else {
                    Glyph::Down
                };
                icon.paint(p, pos2(x, y), 11., MINT);
                hline(
                    p,
                    cell.left() + 3.,
                    cell.bottom() - 1.,
                    cell.width() - 6.,
                    MINT,
                );
            }
            if response.on_hover_text(col.hint()).clicked() {
                self.sort_by(col);
            }
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        expanded: &mut bool,
        paused: bool,
        loading: bool,
    ) -> bool {
        if self.details_open
            && ui.input(|i| i.pointer.any_pressed() || i.smooth_scroll_delta.y != 0.)
        {
            self.dismiss_details();
        }
        panel(ui.painter(), r, EDGE, PANEL);
        let inside = r.shrink(2.);
        let bar = inside.with_max_y(inside.top() + if inside.height() < 245. { 42. } else { 52. });
        let switch = self.toolbar(ui, bar, expanded, paused, loading);
        let mut body = inside.with_min_y(bar.bottom());
        let header = body.with_max_y(body.top() + 30.);
        let columns = columns(header.shrink2(vec2(10., 0.)), self.column);
        self.short_id_visible = columns[ShortId as usize].1.width() > 0.;
        if self.matching == 0 {
            let diagnostics = !self.lines.is_empty();
            let empty_h = if diagnostics {
                (body.height() * 0.54).clamp(54., 122.)
            } else {
                body.height()
            };
            let (title, detail) = if paused && self.engines.is_empty() {
                (
                    "Monitoring paused",
                    "Resume monitoring to check for running containers.",
                )
            } else if loading && self.engines.is_empty() {
                (
                    "Checking engines…",
                    "Looking for local Docker engines on Windows and in running WSL distributions.",
                )
            } else if self.total > 0 {
                (
                    "No matching containers",
                    "Try a name, image, distribution or ID prefix, or clear the filter with Esc.",
                )
            } else if self.engines.is_empty() {
                (
                    "No Docker engines detected",
                    "Start Docker on Windows or in a WSL distribution to see its containers here.",
                )
            } else if self.engines.iter().all(|e| e.status.is_some()) {
                (
                    "No engines available",
                    "Check the engine status below for details.",
                )
            } else if self.engines.iter().any(|e| e.status.is_some()) {
                (
                    "No containers found on available engines",
                    "Some engines could not be checked. See their status below.",
                )
            } else {
                (
                    "No running containers",
                    "Start a container on a connected engine to see its activity here.",
                )
            };
            empty(
                ui.painter(),
                body.with_max_y(body.top() + empty_h),
                title,
                detail,
            );
            if !diagnostics {
                return switch;
            }
            body.set_top(body.top() + empty_h);
        } else {
            self.headers(ui, header, &columns);
            body.set_top(header.bottom() + 1.);
        }
        if !body.is_positive() {
            return switch;
        }
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt("container-scroll")
                .max_rect(body)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(body);
        child.spacing_mut().item_spacing.y = 0.;
        let target = if body.height() < 205. { 26. } else { 31. };
        let height = body.height() / (body.height() / target).round().max(1.);
        let mut scroll = ScrollArea::vertical()
            .auto_shrink([false, false])
            .animated(false);
        if std::mem::take(&mut self.reset_scroll) {
            self.offset = 0.;
            scroll = scroll.vertical_scroll_offset(0.);
        }
        if std::mem::take(&mut self.scroll_to)
            && let Some(i) = self.selected
        {
            let top = i as f32 * height;
            let with_heading = i > 0
                && matches!(self.lines[i - 1], Line::Heading { .. })
                && height * 2. <= body.height();
            let first = if with_heading { top - height } else { top };
            scroll = scroll
                .vertical_scroll_offset(self.offset.max(top + height - body.height()).min(first));
        }
        let output = scroll.show_rows(&mut child, height, self.lines.len(), |ui, range| {
            let mut y = ui.cursor().min.y;
            for i in range {
                let r = rect(body.left(), y, body.width() - 7., height);
                match self.lines[i] {
                    Line::Heading {
                        engine,
                        count,
                        metadata_only,
                    } => heading(ui, r, &self.engines[engine], count, metadata_only),
                    Line::Row { engine, row } => {
                        let source = &self.engines[engine];
                        let item = &source.rows[row];
                        let res = click(ui, r, ("container", &source.name, &item.id));
                        if res.clicked() {
                            self.selected = Some(i);
                            res.surrender_focus();
                        }
                        if self.selected == Some(i) {
                            fill(ui.painter(), r, rgb(0x1a3541));
                            fill(ui.painter(), r.with_max_x(r.left() + 3.), MINT);
                        } else if res.hovered() || res.has_focus() {
                            fill(ui.painter(), r, rgb(0x1b2b42));
                        } else if i % 2 == 1 {
                            fill(ui.painter(), r, rgb(0x0e1728));
                        }
                        cells(ui.painter(), r, item, &columns, self.column);
                        if self.details_open {
                            if self.selected == Some(i) {
                                Tooltip::for_widget(&res)
                                    .width(400.)
                                    .show(|ui| details(ui, source, item));
                            }
                        } else {
                            res.on_hover_ui(|ui| details(ui, source, item));
                        }
                    }
                }
                y += height;
            }
        });
        self.offset = output.state.clamped_offset().y;
        switch
    }
}

fn columns(r: Rect, sorted: Column) -> [(Column, Rect); 9] {
    // The ID is optional at snap widths. Keep it visible if the user has
    // sorted by it before narrowing the window.
    let w = r.width();
    let id = if w >= 1100. || sorted == ShortId {
        (w * 0.10).clamp(110., 170.)
    } else {
        0.
    };
    let status = (w * 0.145).max(118.);
    let cpu = (w * 0.08).max(80.);
    let memory = (w * 0.10).max(97.);
    let disk = (w * 0.10).max(105.);
    let pids = (w * 0.055).max(61.);
    let names = w - id - status - cpu - memory - disk * 2. - pids;
    let widths = [
        names * 0.49,
        names * 0.51,
        id,
        status,
        cpu,
        memory,
        disk,
        disk,
        pids,
    ];
    let mut x = r.left();
    std::array::from_fn(|i| {
        let start = x.round();
        x += widths[i];
        (
            Column::ALL[i],
            rect(start, r.top(), x.round() - start, r.height()),
        )
    })
}

fn empty(p: &Painter, r: Rect, title: &str, detail: &str) {
    let y = r.center().y;
    let sub = p.layout_no_wrap(detail.to_owned(), sans(13.5), MUTED);
    let x = r.center().x - (sub.size().x + 70.) / 2.;
    let icon = rect(x, y - 23., 46., 46.);
    field(p, icon, blend(EDGE, CYAN, 0.32), rgb(0x122e3d));
    Glyph::Container.paint(p, icon.center(), 30., CYAN);
    left(p, x + 62., y - 10., title, pixel(24.), BRIGHT);
    p.galley(pos2(x + 62., y + 10. - sub.size().y / 2.), sub, MUTED);
}

fn heading(ui: &Ui, r: Rect, source: &Engine, count: usize, metadata_only: bool) {
    let p = ui.painter();
    let issue = source.status.as_deref().filter(|s| !s.is_empty());
    let accent = if issue.is_some() { GOLD } else { CYAN };
    fill(p, r, rgb(0x142638));
    fill(p, r.with_max_x(r.left() + 3.), accent);
    hline(p, r.left() + 3., r.bottom() - 1., r.width() - 3., LINE);
    Glyph::Container.paint(p, pos2(r.left() + 25., r.center().y), 16., accent);
    let title = r
        .with_min_x(r.left() + 43.)
        .with_max_x(r.left() + r.width() * 0.50);
    fit(p, title, &source.name, mono(13.), BRIGHT, false);
    let status = r
        .with_min_x(title.right() + 12.)
        .with_max_x(r.right() - 12.);
    let mut count_text;
    let label = if let Some(issue) = issue {
        issue
    } else if count == 0 {
        "No running containers"
    } else {
        count_text = if count == source.rows.len() {
            format!("{count} running")
        } else {
            format!("{count} of {} running", source.rows.len())
        };
        if metadata_only {
            count_text.push_str("   ·   Resource counters unavailable");
        } else if source.name.starts_with("WSL · ") {
            count_text.push_str("   ·   100% = 1 vCPU");
        }
        &count_text
    };
    fit(p, status, label, sans(12.5), accent, true);
    ui.interact(
        r,
        ui.scope_id().with(("engine", &source.name)),
        Sense::hover(),
    )
    .on_hover_ui(|ui| {
        ui.label(&source.name);
        ui.label(label);
    });
}

fn status_color(status: &str) -> Color32 {
    if status.contains("unhealthy") || status.starts_with("Restarting") {
        CORAL
    } else if status.contains("Paused") || status.contains("starting") {
        GOLD
    } else if status.is_empty() {
        DIM
    } else {
        MINT
    }
}

fn shown(s: &str) -> &str {
    if s.is_empty() { fmt::DASH } else { s }
}

fn bytes(v: Option<u64>) -> String {
    v.map_or_else(|| fmt::DASH.to_owned(), fmt::sized)
}

fn rate(v: Option<u64>) -> String {
    v.map_or_else(|| fmt::DASH.to_owned(), fmt::rate)
}

fn pids(row: &Container) -> String {
    row.pids
        .map_or_else(|| fmt::DASH.to_owned(), |v| v.to_string())
}

fn cells(p: &Painter, r: Rect, row: &Container, columns: &[(Column, Rect); 9], sorted: Column) {
    let small = r.width() < 1150.;
    let size: f32 = if small { 11.5 } else { 13. };
    let y = r.center().y;
    for &(col, header) in columns {
        if header.width() <= 0. {
            continue;
        }
        let cell = rect(header.left(), r.top(), header.width(), r.height()).shrink2(vec2(7., 0.));
        if col.text() {
            let (text, font, ink) = match col {
                Name => (row.name.as_str(), sans(size + 1.5), INK),
                ImageName => (row.image.as_str(), mono(size - 0.5), MUTED),
                ShortId => (row.id.get(..12).unwrap_or(&row.id), mono(size - 0.5), DIM),
                _ => (row.status.as_str(), sans(size), status_color(&row.status)),
            };
            fit(p, cell, shown(text), font, ink, false);
            continue;
        }
        let (text, active, accent) = match col {
            Cpu => (
                fmt::percent(cpu(row)),
                cpu(row).unwrap_or_default() > 0.,
                MINT,
            ),
            Memory => (bytes(row.memory), row.memory.unwrap_or_default() > 0, BLUE),
            Read => (rate(row.read), row.read.unwrap_or_default() > 0, CORAL),
            Write => (rate(row.write), row.write.unwrap_or_default() > 0, PINK),
            Pids => (pids(row), row.pids.unwrap_or_default() > 0, MUTED),
            _ => unreachable!(),
        };
        if col == Memory
            && let (Some(used), Some(limit)) = (row.memory, row.limit)
            && limit > 0
            && used > 0
        {
            let w = (cell.width() * used.min(limit) as f32 / limit as f32).max(1.);
            fill(
                p,
                rect(cell.left(), r.bottom() - 4., w, 2.),
                blend(PANEL, BLUE, 0.65),
            );
        }
        let color = if !active {
            DIM
        } else if col == sorted || matches!(col, Cpu | Pids) {
            accent
        } else {
            blend(INK, accent, 0.36)
        };
        let font = mono(size.min(cell.width() / (text.len() as f32 * 0.61)));
        right(p, cell.right(), y, text, font, color);
    }
}

fn details(ui: &mut Ui, engine: &Engine, row: &Container) {
    ui.set_max_width(430.);
    ui.label(RichText::new(shown(&row.name)).color(BRIGHT).strong());
    ui.label(RichText::new(&engine.name).color(CYAN));
    ui.label(shown(&row.status));
    ui.label(RichText::new(shown(&row.image)).monospace());
    ui.label(RichText::new(shown(&row.id)).monospace().color(MUTED));
    ui.separator();
    ui.label(format!(
        "CPU  {}    ·    {}",
        fmt::percent(cpu(row)),
        if engine.name.starts_with("WSL · ") {
            "100% per virtual CPU"
        } else {
            "Reported by Docker"
        }
    ));
    if let Some(us) = row.cpu_usec {
        ui.label(format!("CPU time  {:.2} s", us as f64 / 1_000_000.));
    }
    ui.label(format!("Memory  {}", bytes(row.memory)));
    if let Some(limit) = row.limit {
        ui.label(format!("Memory limit  {}", fmt::sized(limit)));
    }
    ui.label(format!(
        "Disk read  {}    ·    Disk write  {}",
        rate(row.read),
        rate(row.write)
    ));
    ui.label(format!("PIDs  {}", pids(row)));
    if engine.name.starts_with("WSL · ") {
        ui.label(RichText::new("WSL memory excludes inactive file cache.").color(MUTED));
    } else if row.memory.is_some()
        || cpu(row).is_some()
        || row.read.is_some()
        || row.write.is_some()
    {
        ui.label(RichText::new("Windows Docker stats are approximate.").color(MUTED));
    }
    if cpu(row).is_none()
        || row.memory.is_none()
        || row.read.is_none()
        || row.write.is_none()
        || row.pids.is_none()
    {
        ui.label(
            RichText::new("A dash means a reading is unavailable or still warming up.")
                .color(MUTED),
        );
    }
}

#[cfg(test)]
mod tests;

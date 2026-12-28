use super::{format as fmt, glyph::Glyph, style::*};
use crate::{
    icons::IconCache,
    process::{self, Column, Identity, Query, Row, Sort},
    telemetry::{Sample, gpu::EngineReadings},
};
use eframe::egui::*;

pub fn search_id() -> Id {
    Id::unique("winres-search")
}

#[derive(Default)]
pub struct Table {
    pub sort: Sort,
    power_view: Option<Column>,
    pub grouped: bool,
    pub expanded: bool,
    pub pane: super::Pane,
    pub filter: String,
    pub rows: Vec<Row>,
    groups: Vec<Row>,
    engines: EngineReadings,
    pub stale: bool,
    invalid: bool,
    order: Vec<usize>,
    selected: Option<Identity>,
    reset_scroll: bool,
    scroll_to: bool,
    focus: bool,
}

impl Table {
    pub fn update(&mut self, sample: &mut Sample, pressed: bool) {
        // Do not change the click target between pointer down and release.
        if pressed && !self.rows.is_empty() {
            return;
        }
        self.stale = !sample.host.processes_valid;
        if self.stale && !self.rows.is_empty() {
            return;
        }
        self.rows = process::take_rows(sample);
        // Keep engine data from the same snapshot as the rows. A click or
        // paused sample may outlive a newer reading on the dashboard.
        self.engines = std::mem::take(&mut sample.gpu.engines);
        self.groups.clear();
        self.refresh();
    }
    pub fn focus(&mut self) {
        self.focus = true;
    }
    pub fn toggle_grouping(&mut self) {
        self.grouped = !self.grouped;
        self.selected = None;
        self.reset_scroll = true;
        self.refresh();
    }
    pub fn search(&mut self, value: String) {
        self.filter = value;
        self.reset_scroll = true;
        self.selected = None;
        self.refresh();
    }
    pub fn active(&self) -> &[Row] {
        if self.grouped {
            &self.groups
        } else {
            &self.rows
        }
    }
    pub fn find(&self, id: &Identity) -> Option<&Row> {
        let rows = match id {
            Identity::Process(..) => &self.rows,
            Identity::Group(_) => &self.groups,
        };
        rows.iter().find(|row| row.matches(id))
    }

    fn refresh(&mut self) {
        if self.grouped && self.groups.is_empty() && !self.rows.is_empty() {
            self.groups = process::group(&self.rows, &self.engines);
        }
        let query = Query::new(&self.filter);
        self.invalid = query.invalid();
        let rows = if self.grouped {
            &self.groups
        } else {
            &self.rows
        };
        self.order.clear();
        self.order.extend((0..rows.len()).filter(|&i| {
            if self.grouped {
                query.matches_group(&rows[i], &self.rows)
            } else {
                query.matches(&rows[i])
            }
        }));
        self.order.sort_unstable_by(|i, j| {
            let (a, b) = (&rows[*i], &rows[*j]);
            if self.grouped && self.sort.column == Column::Pid {
                let order = a.count.cmp(&b.count);
                (if self.sort.desc {
                    order.reverse()
                } else {
                    order
                })
                .then(a.pid.cmp(&b.pid))
            } else {
                self.sort.compare(a, b)
            }
        });
        if let Some(key) = &self.selected
            && !self.order.iter().any(|i| rows[*i].matches(key))
        {
            self.selected = None;
        }
    }

    fn power_column(&self) -> Column {
        if self.sort.column.is_power() {
            self.sort.column
        } else {
            self.power_view.unwrap_or(Column::Power)
        }
    }
    fn set_power_sort(&mut self, column: Column) {
        debug_assert!(column.is_power());
        self.power_view = Some(column);
        self.sort = Sort { column, desc: true };
        self.reset_scroll = true;
        self.refresh();
    }
    pub fn cycle_power(&mut self) {
        let next = match self.power_column() {
            Column::Power => Column::CpuPower,
            Column::CpuPower => Column::GpuPower,
            _ => Column::Power,
        };
        self.set_power_sort(next);
    }

    pub fn cycle_sort(&mut self, reverse: bool) {
        let column = if reverse {
            self.sort.column
        } else {
            let i = Column::ALL
                .iter()
                .position(|c| *c == self.sort.column)
                .unwrap_or(0);
            Column::ALL[(i + 1) % Column::ALL.len()]
        };
        self.sort_by(column);
    }

    fn sort_by(&mut self, column: Column) {
        self.power_view = Some(self.power_column());
        self.sort.toggle(column, self.grouped);
        self.reset_scroll = true;
        self.refresh();
    }

    pub fn navigate(&mut self, step: isize) {
        let rows = self.active();
        let current = self
            .selected
            .as_ref()
            .and_then(|id| self.order.iter().position(|i| rows[*i].matches(id)));
        let next = current
            .map_or(0, |index| index.saturating_add_signed(step))
            .min(self.order.len().saturating_sub(1));
        if let Some(i) = self.order.get(next) {
            self.selected = Some(rows[*i].key(self.grouped));
            self.scroll_to = true;
        }
    }
    pub fn selected(&self) -> Option<Identity> {
        self.selected.clone()
    }

    fn toolbar(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter().clone();
        let y = r.center().y;
        let count = if self.filter.is_empty() {
            format!("{}", self.active().len())
        } else {
            format!("{} / {}", self.order.len(), self.active().len())
        };
        let unit = if self.grouped { "groups" } else { "processes" };
        let (pane, tabs_end) = super::tabs::show(ui, r, super::Pane::Processes, &count, unit);
        self.pane = pane;
        if self.stale && !self.rows.is_empty() && r.width() > 1140. {
            left(&p, tabs_end + 10.0, y, "Last reading", sans(12.5), GOLD);
        }

        let end = r.right() - 15.0;
        let toggle = rect(end - 32.0, y - 15.0, 32.0, 30.0);
        let icon = if self.expanded {
            Glyph::Shrink
        } else {
            Glyph::Expand
        };
        if button(
            ui,
            toggle,
            "expand-processes",
            icon,
            self.expanded,
            "Toggle full process view  [F]",
        ) {
            self.expanded = !self.expanded;
        }
        let group = rect(toggle.left() - 106.0, y - 15.0, 98.0, 30.0);
        let res = click(ui, group, "group");
        let hot = res.hovered() || res.has_focus();
        let (edge, bg, fg) = if self.grouped {
            (rgb(0x317869), rgb(0x163a3a), MINT)
        } else if hot {
            (DIM, EDGE, BRIGHT)
        } else {
            (EDGE, RAISED, INK)
        };
        field(&p, group, edge, bg);
        let (glyph, label) = if self.grouped {
            (Glyph::List, "Ungroup")
        } else {
            (Glyph::Group, "Group")
        };
        glyph.paint(&p, pos2(group.left() + 18.0, y), 15.0, fg);
        left(&p, group.left() + 34.0, y, label, sans(13.0), fg);
        if res
            .on_hover_text(if self.grouped {
                "Show individual processes  [G]"
            } else {
                "Group applications with their helpers and Codex commands  [G]"
            })
            .clicked()
        {
            self.toggle_grouping();
        }

        let w = (r.width() * 0.24)
            .clamp(220.0, 355.0)
            .min(group.left() - tabs_end - 20.);
        let search = rect(group.left() - w - 9.0, y - 15.0, w, 30.0);
        let focused = ui.memory(|m| m.has_focus(search_id()));
        field(
            &p,
            search,
            if focused || self.focus { MINT } else { EDGE },
            INSET,
        );
        Glyph::Search.paint(
            &p,
            pos2(search.left() + 16.0, y),
            14.0,
            if focused { MINT } else { MUTED },
        );
        let text_r = search.shrink2(vec2(29.0, 4.0));
        let input = TextEdit::singleline(&mut self.filter)
            .id(search_id())
            .hint_text(RichText::new("Filter name or PID").color(MUTED))
            .desired_width(text_r.width())
            .font(sans(13.5))
            .text_color(BRIGHT)
            .frame(Frame::NONE)
            .margin(0.0);
        let response = ui.place(text_r, input);
        if std::mem::take(&mut self.focus) {
            response.request_focus();
        }
        if response.changed() {
            self.reset_scroll = true;
            self.selected = None;
            self.refresh();
        }
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.search(String::new());
        }
        response.on_hover_text("Search by app, executable or PID. Try app:Codex or cpu>2 ram>1g.");
        let clear = rect(search.right() - 27.0, y - 12.0, 24.0, 24.0);
        if self.filter.is_empty() {
            if !focused {
                center(&p, clear.center().x, y, "/", mono(14.0), DIM);
            }
        } else {
            let res = click(ui, clear, "clear-filter");
            Glyph::Close.paint(
                &p,
                clear.center(),
                10.0,
                if res.hovered() { BRIGHT } else { MUTED },
            );
            if res.clicked() {
                self.search(String::new());
            }
        }
        for (i, area) in [
            search.with_max_x(text_r.left()),
            search.with_min_x(clear.right()),
        ]
        .iter()
        .enumerate()
        {
            if click(ui, *area, ("focus", i)).clicked() {
                ui.memory_mut(|m| m.request_focus(search_id()));
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, r: Rect, icons: &mut IconCache) -> Option<Identity> {
        let p = ui.painter().clone();
        panel(&p, r, EDGE, PANEL);
        let inside = r.shrink(2.0);
        let bar_h = if inside.height() < 245.0 { 42.0 } else { 52.0 };
        self.toolbar(ui, inside.with_max_y(inside.top() + bar_h));
        let header = rect(inside.left(), inside.top() + bar_h, inside.width(), 30.0);
        fill(&p, header, RAISED);
        hline(&p, header.left(), header.bottom(), header.width(), EDGE);
        let columns = columns(header.shrink2(vec2(10.0, 0.0)), self.power_column());
        let small = inside.width() < 1150.0;
        let size = if small { 12.0 } else { 13.0 };
        let io_only = self.rows.iter().any(|row| !row.disk_specific);
        for &(col, cell) in &columns {
            let response = click(ui, cell, ("sort", col));
            let current = self.sort.column == col;
            let hot = response.hovered() || response.has_focus();
            let color = if current {
                MINT
            } else if hot {
                BRIGHT
            } else {
                MUTED
            };
            if hot {
                fill(&p, cell, EDGE);
            }
            let label = match col {
                Column::Read if io_only => "I/O read",
                Column::Write if io_only => "I/O write",
                Column::Threads if small => "Thr",
                Column::Ram if small => "RAM",
                Column::Net if small => "Net",
                Column::Name if self.grouped => "Application",
                Column::Pid if self.grouped => "Count",
                _ => col.label(),
            };
            let y = cell.center().y;
            let text = if col == Column::Name {
                left(&p, cell.left() + 7.0, y, label, sans(size), color)
            } else {
                right(&p, cell.right() - 7.0, y, label, sans(size), color)
            };
            if current {
                let arrow = if self.sort.desc {
                    Glyph::Down
                } else {
                    Glyph::Up
                };
                let x = if col == Column::Name {
                    text.right() + 11.0
                } else {
                    text.left() - 10.0
                };
                arrow.paint(&p, pos2(x, y), 11.0, MINT);
                hline(
                    &p,
                    cell.left() + 3.0,
                    cell.bottom() - 1.0,
                    cell.width() - 6.0,
                    MINT,
                );
            }
            let hint = match (self.grouped, col) {
                (true, Column::Pid) => "Processes per application",
                (true, Column::Name) => {
                    "Application or executable. Open a group to see its processes."
                }
                _ => col.hint(),
            };
            if col.is_power() {
                response.context_menu(|ui| {
                    ui.label("Sort by estimated watts");
                    for (choice, name) in [
                        (Column::Power, "Combined"),
                        (Column::CpuPower, "CPU only"),
                        (Column::GpuPower, "GPU only"),
                    ] {
                        if ui.selectable_label(col == choice, name).clicked() {
                            self.set_power_sort(choice);
                            ui.close();
                        }
                    }
                });
            }
            if response.on_hover_text(hint).clicked() {
                self.sort_by(col);
            }
        }

        let body = inside.with_min_y(header.bottom() + 1.0);
        if self.order.is_empty() {
            let text = if self.invalid {
                "Incomplete filter. Try cpu >= 2 or ram > 1g"
            } else if !self.filter.is_empty() {
                "No matching processes"
            } else if self.stale {
                "Process counters unavailable"
            } else {
                "Reading processes…"
            };
            center(
                &p,
                body.center().x,
                body.center().y,
                text,
                sans(14.0),
                MUTED,
            );
            return None;
        }

        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt("process-scroll")
                .max_rect(body)
                .layout(Layout::top_down(Align::Min)),
        );
        child.set_clip_rect(body);
        child.spacing_mut().item_spacing.y = 0.0;
        let row_target = if body.height() < 205.0 { 26.0 } else { 31.0 };
        let row_h = body.height() / (body.height() / row_target).round().max(1.);
        let mut scroll = ScrollArea::vertical()
            .auto_shrink([false, false])
            .animated(false);
        if std::mem::take(&mut self.reset_scroll) {
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        if std::mem::take(&mut self.scroll_to)
            && let Some(selected) = &self.selected
            && let Some(idx) = self
                .order
                .iter()
                .position(|i| self.active()[*i].matches(selected))
        {
            let current = scroll_offset(&child);
            let top = idx as f32 * row_h;
            let target = current.max(top + row_h - body.height()).min(top);
            scroll = scroll.vertical_scroll_offset(target);
        }
        let mut open = None;
        let output = scroll.show_rows(&mut child, row_h, self.order.len(), |ui, range| {
            let p = ui.painter().clone();
            let mut y = ui.cursor().min.y;
            for i in range {
                let row = &self.active()[self.order[i]];
                let r = rect(body.left(), y, body.width() - 7.0, row_h);
                let selected = self.selected.as_ref().is_some_and(|id| row.matches(id));
                let res = click(ui, r, (row.pid, row.started, self.grouped));
                if selected || res.hovered() || res.has_focus() {
                    fill(
                        &p,
                        r,
                        if selected {
                            rgb(0x1a3541)
                        } else {
                            rgb(0x1b2b42)
                        },
                    );
                    if selected {
                        fill(&p, r.with_max_x(r.left() + 3.0), MINT);
                    }
                } else if i % 2 == 1 {
                    fill(&p, r, rgb(0x0e1728));
                }
                for &(col, header) in &columns {
                    let cell = rect(header.left(), y, header.width(), row_h);
                    if col == Column::Name {
                        name_cell(&p, cell, row, icons);
                    } else if self.grouped && col == Column::Pid {
                        right(
                            &p,
                            cell.right() - 7.0,
                            cell.center().y,
                            row.count,
                            mono(if small { 11.5 } else { 13.0 }),
                            if row.count > 1 { MINT } else { MUTED },
                        );
                    } else {
                        value_cell(&p, cell, row, col, small, col == self.sort.column);
                    }
                }
                if res.clicked() {
                    open = Some(row.key(self.grouped));
                }
                y += row_h;
            }
        });
        child.data_mut(|d| {
            d.insert_temp(
                child.scope_id().with("last-offset"),
                output.state.clamped_offset().y,
            )
        });
        if let Some(id) = &open {
            self.selected = Some(id.clone());
        }
        open
    }
}

fn scroll_offset(ui: &Ui) -> f32 {
    ui.data(|d| {
        d.get_temp(ui.scope_id().with("last-offset"))
            .unwrap_or_default()
    })
}

fn columns(r: Rect, power: Column) -> Vec<(Column, Rect)> {
    // All resource columns remain visible even when the name must truncate.
    let mut columns = Vec::with_capacity(11);
    let widths = [
        0.0, 0.059, 0.076, 0.090, 0.071, 0.083, 0.078, 0.096, 0.096, 0.096, 0.061,
    ];
    let span = r.width();
    let name_width = r.width() - span * widths.iter().sum::<f32>();
    let mut x = r.left();
    for (i, col) in Column::ALL
        .iter()
        .filter(|&&c| !c.is_power() || c == power)
        .enumerate()
    {
        let w = if i == 0 { name_width } else { span * widths[i] };
        columns.push((
            *col,
            rect(x, r.top(), (x + w).round() - x.round(), r.height()),
        ));
        x += w;
    }
    columns
}
fn name_cell(p: &Painter, cell: Rect, row: &Row, icons: &mut IconCache) {
    let y = cell.center().y;
    let c = pos2(cell.left() + 16.0, y);
    if let Some(id) = icons.get(row.pid, row.started, &row.name) {
        p.image(
            id,
            Rect::from_center_size(c, vec2(18.0, 18.0)),
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        Glyph::App.paint(p, c, 17.0, if row.pid <= 4 { BLUE } else { DIM });
    }
    let area = cell
        .with_min_x(cell.left() + 33.0)
        .with_max_x(cell.right() - 6.0);
    fit(p, area, &row.name, sans(14.0), INK, false);
}
pub fn column_color(col: Column) -> Color32 {
    match col {
        Column::Cpu => MINT,
        Column::Ram => BLUE,
        Column::Gpu | Column::Vram => VIOLET,
        Column::Power | Column::CpuPower | Column::GpuPower => GOLD,
        Column::Net => CYAN,
        Column::Read => CORAL,
        Column::Write => PINK,
        _ => INK,
    }
}
pub fn cell_text(row: &Row, col: Column) -> String {
    match col {
        Column::Name => row.name.clone(),
        Column::Pid => {
            if row.count > 1 {
                fmt::DASH.into()
            } else {
                row.pid.to_string()
            }
        }
        Column::Cpu => fmt::percent(row.rates_valid.then_some(row.cpu)),
        Column::Ram => fmt::sized(row.memory),
        Column::Gpu => fmt::percent(row.gpu),
        Column::Vram => row.vram.map_or_else(|| fmt::DASH.into(), fmt::sized),
        Column::Power | Column::CpuPower | Column::GpuPower => row
            .numeric(col)
            .map_or_else(|| fmt::DASH.into(), |v| format!("{v:.2} W")),
        Column::Net => row.network.map_or_else(|| fmt::DASH.into(), fmt::rate),
        Column::Read if row.rates_valid => fmt::rate(row.read),
        Column::Write if row.rates_valid => fmt::rate(row.write),
        Column::Read | Column::Write => fmt::DASH.into(),
        Column::Threads => row.threads.to_string(),
    }
}
fn value_cell(p: &Painter, r: Rect, row: &Row, col: Column, small: bool, sorted: bool) {
    let numeric = row.numeric(col);
    let value = numeric.unwrap_or(0.0);
    let accent = column_color(col);
    let color = if value == 0.0 {
        DIM
    } else if matches!(col, Column::Pid | Column::Threads) {
        MUTED
    } else if sorted || col.is_power() || matches!(col, Column::Cpu | Column::Gpu) {
        accent
    } else {
        blend(INK, accent, 0.30)
    };
    if sorted && matches!(col, Column::Cpu | Column::Gpu) && value > 0.0 {
        let area = r.shrink2(vec2(3.0, 4.0));
        let fill_width = (area.width() * value as f32 / 100.0).max(1.0);
        fill(
            p,
            area.with_max_x(area.left() + fill_width),
            blend(PANEL, accent, 0.27),
        );
    }
    let text = cell_text(row, col);
    let size: f32 = if small { 11.5 } else { 13.0 };
    let text_len = text.chars().count().max(1) as f32;
    let font = mono(size.min((r.width() - 10.0) / (text_len * 0.61)));
    right(p, r.right() - 7.0, r.center().y, text, font, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_table() -> Table {
        let mut table = Table::default();
        for (pid, name) in [
            (1234, "single.exe"),
            (8796, "Editor64.exe"),
            (1111, "editor64.exe"),
            (5123, "Editor64.EXE"),
        ] {
            table.rows.push(Row {
                pid,
                started: u64::from(pid),
                name: name.into(),
                count: 1,
                memory: 1024,
                ..Default::default()
            });
        }
        table
    }

    #[test]
    fn grouped_queries_match_one_member_and_the_displayed_group_totals() {
        let mut table = sample_table();
        table.toggle_grouping();
        for text in [
            "8796",
            "pid=1111",
            "edit pid=5123",
            "796 pid>=8000 ram=3k",
            "64 pid>5000 pid<5200",
        ] {
            table.search(text.into());
            assert_eq!(table.order, [1], "{text}");
            let group = &table.active()[1];
            assert_eq!((group.pid, group.started, group.count), (1111, 1111, 3));
        }
        for text in [
            "pid=1111 pid=8796",
            "pid>5200 pid<8000",
            "8796 pid=5123",
            "8796 1111",
            "pid=5123 ram<2k",
        ] {
            table.search(text.into());
            assert!(table.order.is_empty(), "{text}");
        }
        table.toggle_grouping();
        assert_eq!(table.order, [3]);
    }

    #[test]
    fn app_groups_total_every_member_and_preserve_helper_name_and_pid_filters() {
        let mut table = Table::default();
        for (pid, name, app) in [
            (30, "zsh", Some("Codex")),
            (40, "Codex (Aperitif Renderer)", Some("Codex")),
            (50, "codex", Some("Codex")),
            (60, "zsh", None),
            (70, "Codex Notes", None),
        ] {
            table.rows.push(Row {
                pid,
                started: pid.into(),
                name: name.into(),
                application: app.map(Into::into),
                cpu: 2.0,
                rates_valid: true,
                memory: 1024,
                count: 1,
                threads: 3,
                read: 42,
                write: 1024,
                network: Some(200),
                disk_specific: true,
                ..Default::default()
            });
            table.engines.insert(pid, vec![((1, 0, 0), 10.)]);
        }
        table.toggle_grouping();
        assert_eq!(table.active().len(), 3);
        let group = &table.active()[0];
        assert_eq!(group.name, "Codex");
        assert_eq!((group.pid, group.started, group.count), (50, 50, 3));
        assert_eq!(
            (group.cpu, group.memory, group.gpu, group.threads),
            (6., 3072, Some(30.), 9)
        );
        assert_eq!(
            (group.read, group.write, group.network),
            (126, 3072, Some(600))
        );
        let exact = Query::for_app(&group.name);
        for text in [
            "app:Codex",
            "renderer pid=40 ram=3k",
            "zsh pid=30",
            "codex zsh cpu=6",
        ] {
            table.search(text.into());
            assert_eq!(table.order, [0], "{text}");
        }
        for text in [
            "renderer pid=30",
            "zsh pid=40",
            "app:Codex pid=60",
            "zsh renderer",
        ] {
            table.search(text.into());
            assert!(table.order.is_empty(), "{text}");
        }
        table.toggle_grouping();
        table.search(exact);
        assert_eq!(table.order.len(), 3);
        assert!(table.order.iter().all(|&i| table.active()[i].pid <= 50));
        table.search("app:Codex zsh".into());
        assert_eq!(table.order, [0]);
        assert_eq!(table.active()[0].name, "zsh");
        table.search("codex".into());
        assert!(!table.order.contains(&0));
        assert!(table.order.contains(&1) && table.order.contains(&2));
    }

    #[test]
    fn prefer_the_desktop_app_for_the_group_icon() {
        let rows = [(20, "codex"), (45, "Codex"), (19, "zsh")].map(|(pid, name)| Row {
            pid,
            started: pid.into(),
            name: name.into(),
            application: Some("Codex".into()),
            count: 1,
            ..Default::default()
        });
        let groups = process::group(&rows, &EngineReadings::default());
        assert_eq!((groups[0].pid, groups[0].started), (45, 45));
    }

    #[test]
    fn group_drill_down_is_exact_for_multiword_and_operator_names() {
        for name in [
            "Photo Editor",
            "Pro  Editor",
            "Écran",
            "Tools \"A\"",
            "w>2",
            "a\\b",
        ] {
            let mut table = Table::default();
            for app in [name.to_owned(), format!("{name} Plus")] {
                table.rows.push(Row {
                    application: Some(app.into()),
                    name: "worker".into(),
                    memory: 1024,
                    count: 1,
                    ..Default::default()
                });
            }
            let filter = format!("{} ram=1k", Query::for_app(name));
            table.search(filter);
            assert_eq!(table.order, [0], "{name}");
            table.toggle_grouping();
            assert_eq!(table.order, [0], "{name}");
        }
    }

    #[test]
    fn keyboard_and_header_share_count_and_pid_sort_defaults() {
        let mut table = sample_table();
        table.toggle_grouping();
        table.sort_by(Column::Name);
        table.cycle_sort(false);
        assert_eq!(table.sort.column, Column::Pid);
        assert_eq!(table.order, [1, 0]);
        table.cycle_sort(true);
        assert_eq!(table.order, [0, 1]);
        table.sort_by(Column::Name);
        table.sort_by(Column::Pid);
        assert_eq!(table.order, [1, 0]);
        table.sort_by(Column::Pid);
        assert_eq!(table.order, [0, 1]);

        table.toggle_grouping();
        table.sort_by(Column::Name);
        table.cycle_sort(false);
        assert_eq!(table.order, [2, 0, 3, 1]);
    }

    #[test]
    fn grouping_is_lazy_and_keeps_the_engines_from_the_displayed_sample() {
        use crate::telemetry::host::ProcessSample;
        let mut sample = Sample::default();
        sample.host.processes_valid = true;
        for pid in [100, 200] {
            sample.host.processes.push(ProcessSample {
                pid,
                name: "group.exe".into(),
                ..Default::default()
            });
            sample.gpu.engines.insert(pid, vec![((1, 0, 0), 12.)]);
        }
        let mut table = Table::default();
        let original = sample.host.processes[0].name.as_ptr();
        let mut next = sample.clone();
        next.gpu.engines.clear();
        table.update(&mut sample, false);
        assert_eq!(table.rows[0].name.as_ptr(), original);
        assert!(table.groups.is_empty());
        table.update(&mut next, true);
        table.toggle_grouping();
        assert_eq!(table.active()[0].gpu, Some(24.));
        assert_eq!(table.active()[0].count, 2);
        table.update(&mut next, false);
        assert_eq!(table.active()[0].gpu, None);
    }
    #[test]
    fn individual_power_views_sort_and_remain_visible() {
        let mut table = Table::default();
        table.rows.push(Row {
            cpu_watts: Some(10.),
            gpu_watts: Some(1.),
            ..Default::default()
        });
        table.rows.push(Row {
            cpu_watts: Some(2.),
            gpu_watts: Some(15.),
            ..Default::default()
        });
        for (power, top) in [
            (Column::CpuPower, 0),
            (Column::GpuPower, 1),
            (Column::Power, 1),
        ] {
            table.cycle_power();
            assert_eq!(table.order[0], top);
            let cells = columns(rect(0., 0., 900., 30.), table.power_column());
            assert_eq!(cells[6].0, power);
            assert_eq!(cells.len(), 11);
            table.cycle_sort(true);
            assert_ne!(table.order[0], top);
        }
        table.search("cpuw>5 gpuw<3".into());
        assert_eq!(table.order, [0]);
    }

    #[test]
    fn table_always_includes_all_sort_targets() {
        for width in [900.0, 1160.0, 1440.0, 2560.0] {
            let columns = columns(rect(0.0, 0.0, width, 30.0), Column::Power);
            assert_eq!(columns.len(), 11);
            assert!(columns[0].1.width() > 150.0);
            assert!((columns.last().unwrap().1.right() - width).abs() <= 1.0);
        }
    }
}

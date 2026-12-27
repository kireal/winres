use super::{
    chart::{Trace, graph},
    format as fmt,
    glyph::Glyph,
    style::*,
};
use crate::{
    history::{AdapterId, History, Metric, percent},
    telemetry::{Rail, Sample},
};
use eframe::egui::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Instrument {
    Cpu,
    Gpu,
    Memory,
    Power,
    Network,
    Disk,
}

impl Instrument {
    pub const ALL: [Self; 6] = [
        Self::Cpu,
        Self::Gpu,
        Self::Memory,
        Self::Power,
        Self::Network,
        Self::Disk,
    ];
    pub fn style(self) -> (&'static str, Glyph, Color32) {
        match self {
            Self::Cpu => ("CPU", Glyph::Cpu, MINT),
            Self::Gpu => ("GPU", Glyph::Gpu, VIOLET),
            Self::Memory => ("MEMORY", Glyph::Ram, BLUE),
            Self::Power => ("POWER", Glyph::Bolt, GOLD),
            Self::Network => ("NETWORK", Glyph::Network, CYAN),
            Self::Disk => ("DISK I/O", Glyph::Drive, CORAL),
        }
    }
}

pub struct Dashboard<'a> {
    pub data: &'a Sample,
    pub history: &'a History,
    pub seconds: u64,
    pub selected: Option<AdapterId>,
    pub tween: f32,
    pub previous_cores: &'a [f32],
}

impl Dashboard<'_> {
    pub fn trace(&self, name: &'static str, metric: Metric, color: Color32) -> Trace {
        Trace::new(self.history, self.seconds, name, metric, color, self.tween)
    }

    fn meter(&self, metric: Metric, value: Option<f32>) -> f32 {
        let Some(end) = value else { return 0.0 };
        if self.tween >= 1.0 {
            return end;
        }
        let trace = self.history.series(metric, self.seconds);
        let previous = trace
            .points
            .iter()
            .rev()
            .nth(1)
            .filter(|p| p.0 <= 7.5)
            .and_then(|p| p.1)
            .unwrap_or(end);
        lerp(previous..=end, self.tween)
    }

    pub fn subtitle(&self, kind: Instrument) -> String {
        let h = &self.data.host;
        match kind {
            Instrument::Cpu => compact_cpu(&h.cpu_name),
            Instrument::Gpu => self
                .data
                .adapter(self.selected)
                .map_or_else(|| "No adapter".into(), |g| compact_gpu(&g.name)),
            Instrument::Memory => {
                if h.memory.total > 0 {
                    format!("{} usable", fmt::gb(h.memory.total))
                } else {
                    String::new()
                }
            }
            Instrument::Power => match self.data.power_reading().0 {
                Rail::System => self
                    .data
                    .power
                    .total_source
                    .unwrap_or("System meter")
                    .into(),
                scope => scope.label().into(),
            },
            Instrument::Network => match h.network.interfaces.as_slice() {
                [] => "No active link".into(),
                [one] => one.name.clone(),
                many => format!("{} interfaces", many.len()),
            },
            Instrument::Disk => h
                .disk
                .drives
                .iter()
                .map(|d| d.name.as_str())
                .collect::<Vec<_>>()
                .join("  ·  "),
        }
    }

    /// The first row reserves extra width for btop-style logical CPU meters.
    pub fn show(&self, ui: &Ui, r: Rect, top_height: f32, gap: f32) -> Option<Instrument> {
        let width = r.width() - 2.0 * gap;
        let cpu = (width * 0.4375).round();
        let gpu = ((width - cpu) * 0.50).round();
        let top = r.top();
        let mid = top + top_height + gap;
        let mut open = None;
        for (row, widths) in [[cpu, gpu, width - cpu - gpu], [cpu, gpu, width - cpu - gpu]]
            .iter()
            .enumerate()
        {
            let mut x = r.left();
            for (col, w) in widths.iter().enumerate() {
                let panel_r = if row == 0 {
                    rect(x, top, *w, top_height)
                } else {
                    rect(x, mid, *w, r.bottom() - mid)
                };
                let kind = Instrument::ALL[row * 3 + col];
                if self.instrument(ui, panel_r, kind) {
                    open = Some(kind);
                }
                x += w + gap;
            }
        }
        open
    }

    fn instrument(&self, ui: &Ui, r: Rect, kind: Instrument) -> bool {
        let (title, glyph, accent) = kind.style();
        let response = click(ui, r, ("panel", kind));
        let p = ui.painter().with_clip_rect(r.expand(2.0));
        let hovered = response.hovered() || response.has_focus();
        panel(
            &p,
            r,
            if hovered {
                blend(EDGE, accent, 0.72)
            } else {
                EDGE
            },
            PANEL,
        );
        let margin = if r.width() < 320.0 { 12.0 } else { 16.0 };
        let inner = r.shrink(margin);
        let top = r.top() + if r.height() < 145.0 { 20.0 } else { 25.0 };
        let x = inner.left();
        glyph.paint(&p, pos2(x + 11.0, top), 24.0, accent);
        let header = left(&p, x + 32.0, top, title, pixel(25.0), BRIGHT);
        let name = self.subtitle(kind);
        let end = inner.right() - if hovered { 20.0 } else { 0.0 };
        fit(
            &p,
            rect(
                header.right() + 9.0,
                top - 13.0,
                end - header.right() - 9.0,
                26.0,
            ),
            &name,
            sans(if r.width() < 330.0 { 12.0 } else { 13.5 }),
            MUTED,
            true,
        );
        if hovered {
            Glyph::Expand.paint(&p, pos2(inner.right() - 6.0, top), 11.0, accent);
        }
        let body = Rect::from_min_max(
            pos2(inner.left(), top + 18.0),
            pos2(inner.right(), r.bottom() - 13.0),
        );
        match kind {
            Instrument::Cpu => self.cpu(ui, body),
            Instrument::Gpu => self.gpu(ui, body),
            Instrument::Memory => self.memory(ui, body),
            Instrument::Power => self.power(ui, body),
            Instrument::Disk | Instrument::Network => self.transfer(ui, body, kind),
        }
        response.clicked()
    }

    fn cpu(&self, ui: &Ui, r: Rect) {
        let data = &self.data.host;
        let p = ui.painter();
        let compact = r.width() < 530.0;
        let split = (r.width() * if compact { 0.42 } else { 0.415 }).round() + r.left();
        let x = r.left();
        let usage = data.cpu_valid.then_some(data.cpu_pct);
        let h = r.height();
        let mid = r.top() + if h < 160.0 { 17.0 } else { 23.0 };
        let num = reading(
            p,
            x,
            mid,
            usage,
            "%",
            MINT,
            if h < 160.0 { 36.0 } else { 46.0 },
        );
        if split - num > 66.0 {
            right(
                p,
                split - 10.0,
                mid + 2.0,
                fmt::clock(data.freq_mhz),
                mono(if compact { 12.0 } else { 13.5 }),
                INK,
            );
        }
        let trace = self.trace("CPU", Metric::Cpu, MINT);
        let stats = trace.stats();
        let summary = h >= 160.0;
        let graph_top = mid + if h < 160.0 { 20.0 } else { 26.0 };
        let bottom = r.bottom() - if summary { 48.0 } else { 39.0 };
        graph(
            ui,
            rect(x, graph_top, split - 10.0 - x, bottom - graph_top),
            &[trace],
            false,
            summary,
        );
        if stats.count > 0 {
            let y = r.bottom() - if summary { 32.0 } else { 23.0 };
            let font = mono(if compact { 11.0 } else { 12.5 });
            left(p, x, y, format!("Avg {:.1}%", stats.avg), font.clone(), INK);
            right(
                p,
                split - 10.0,
                y,
                format!("Peak {:.1}%", stats.max),
                font,
                INK,
            );
        }
        let height = if summary { 13.0 } else { 8.0 };
        segmented(
            p,
            rect(x, r.bottom() - height, split - x - 10.0, height),
            self.meter(Metric::Cpu, usage),
            MINT,
            8.0,
        );
        vline(p, split + 5.0, r.top() + 5.0, r.height() - 7.0, LINE);
        let meters = r.with_min_x(split + if compact { 14.0 } else { 21.0 });
        let count = data.cores.len();
        let row_y = mid + 1.0;
        // Reserve the temperature slot even before a provider is available.
        // A narrower CPU panel can abbreviate the core count instead.
        let temperature = self.data.power.cpu_temp_c;
        let value = right(
            p,
            meters.right(),
            row_y,
            temperature.map_or_else(|| "—°C".into(), |v| fmt::temp(Some(v))),
            mono(13.0),
            if temperature.is_some() { GOLD } else { MUTED },
        );
        let room = value.left() - meters.left() - 8.;
        let label = if room > 173.0 {
            format!("{} cores  /  {} threads", data.physical_cores, count)
        } else {
            format!("{}C / {}T", data.physical_cores, count)
        };
        fit(
            p,
            rect(meters.left(), row_y - 10., room, 20.),
            &label,
            sans(13.5),
            INK,
            false,
        );
        let area = meters.with_min_y(graph_top - 4.0);
        if !data.cpu_valid {
            center(
                p,
                area.center().x,
                area.center().y,
                "Reading CPU counters",
                sans(13.0),
                MUTED,
            );
            return;
        }
        let rows = (area.height() / 13.0).floor().max(1.0) as usize;
        let limit = (area.width() / 40.0).floor().max(1.0) as usize;
        let cols = if count == 32 && limit >= 4 && area.height() >= 88.0 {
            4
        } else {
            count.div_ceil(rows).clamp(1, limit)
        };
        let rows = count.div_ceil(cols).max(1);
        if (area.height() / rows as f32) < 11.0 {
            core_heatmap(ui, area, &data.cores);
        } else {
            core_grid(ui, area, &data.cores, cols, self.previous_cores, self.tween);
        }
    }

    fn gpu(&self, ui: &Ui, r: Rect) {
        let p = ui.painter();
        let Some(g) = self.data.adapter(self.selected) else {
            center(
                p,
                r.center().x,
                r.center().y,
                "No hardware GPU detected",
                sans(13.0),
                MUTED,
            );
            return;
        };
        let compact = r.height() < 160.0;
        let x = r.left();
        let y = r.top() + if compact { 17.0 } else { 23.0 };
        let end = reading(
            p,
            x,
            y,
            g.usage_pct,
            "%",
            VIOLET,
            if compact { 36.0 } else { 46.0 },
        );
        let mut extra = Vec::new();
        if let Some(t) = g.temp_c {
            extra.push(fmt::temp(Some(t)));
        }
        if let Some(m) = g.clock_mhz {
            extra.push(fmt::clock(m));
        }
        if r.right() - end < 130.0 {
            extra.truncate(1);
        }
        fit(
            p,
            rect(end + 4.0, y - 10.0, r.right() - end - 4.0, 24.0),
            &extra.join("  ·  "),
            mono(13.0),
            INK,
            true,
        );
        let start = y + if compact { 20.0 } else { 26.0 };
        let y_mem = r.bottom() - if compact { 23.0 } else { 32.0 };
        let metric = Metric::Gpu((g.luid, g.physical_index));
        graph(
            ui,
            rect(x, start, r.width(), y_mem - start - 16.0),
            &[self.trace("GPU", metric, VIOLET)],
            false,
            !compact,
        );
        let (label, used, total) = if g.vram_total > 0 {
            ("VRAM", g.vram_used, g.vram_total)
        } else {
            ("Shared", g.shared_used, g.shared_total)
        };
        left(p, x, y_mem, label, sans(13.5), INK);
        let desc = used.map_or_else(|| fmt::DASH.into(), |v| fmt::pair(v, total));
        right(
            p,
            r.right(),
            y_mem,
            desc,
            mono(if r.width() < 245.0 { 11.5 } else { 13.5 }),
            BRIGHT,
        );
        let height = if compact { 8.0 } else { 13.0 };
        segmented(
            p,
            rect(x, r.bottom() - height, r.width(), height),
            self.meter(
                Metric::Vram((g.luid, g.physical_index)),
                used.and_then(|v| percent(v, total)),
            ),
            VIOLET,
            8.0,
        );
    }

    fn memory(&self, ui: &Ui, r: Rect) {
        let m = &self.data.host.memory;
        let p = ui.painter();
        let x = r.left();
        let compact = r.height() < 160.0;
        let y = r.top() + if compact { 17.0 } else { 23.0 };
        let pct = percent(m.used, m.total);
        let end = reading(p, x, y, pct, "%", BLUE, if compact { 36.0 } else { 46.0 });
        let t = if m.total == 0 {
            fmt::DASH.into()
        } else if r.right() - end > 112.0 {
            format!("{} used", fmt::gb(m.used))
        } else {
            fmt::gb(m.used)
        };
        fit(
            p,
            rect(end + 2.0, y - 9.0, r.right() - end - 2.0, 22.0),
            &t,
            mono(13.0),
            INK,
            true,
        );
        let start = y + if compact { 20.0 } else { 26.0 };
        let gauge_h = if compact { 8.0 } else { 13.0 };
        let line_y = r.bottom() - if compact { 23.0 } else { 32.0 };
        let graph_end = line_y - 16.0;
        graph(
            ui,
            rect(x, start, r.width(), graph_end - start),
            &[self.trace("Memory", Metric::Memory, BLUE)],
            false,
            !compact,
        );
        if m.total > 0 {
            let small = r.width() < 283.0;
            let label = sans(if small { 12.0 } else { 13.0 });
            let font = mono(if small { 11.5 } else { 13.0 });
            let free = fmt::gb(m.total.saturating_sub(m.used));
            if !compact && r.width() > 260.0 {
                let y = line_y;
                let cache = fmt::gb(m.cached);
                let name = if small { "Avail" } else { "Available" };
                let left_part = left(p, x, y, name, label.clone(), MUTED);
                left(p, left_part.right() + 5.0, y, free, font.clone(), INK);
                let num = right(p, r.right(), y, cache, font.clone(), INK);
                right(
                    p,
                    num.left() - 5.0,
                    y,
                    if small { "Cache" } else { "Cached" },
                    label.clone(),
                    MUTED,
                );
            } else {
                left(p, x, line_y, "Available", label, INK);
                right(p, r.right(), line_y, free, font, BRIGHT);
            }
        }
        segmented(
            p,
            rect(x, r.bottom() - gauge_h, r.width(), gauge_h),
            self.meter(Metric::Memory, pct),
            BLUE,
            8.0,
        );
    }

    fn power(&self, ui: &Ui, r: Rect) {
        let p = ui.painter();
        let (scope, watts) = self.data.power_reading();
        let x = r.left();
        let y = r.top() + r.height() * 0.22;
        let compact = r.width() < 345.0 || r.height() < 92.0;
        let width = (r.width() * 0.35).clamp(128.0, 215.0).round();
        reading(p, x, y, watts, "W", GOLD, if compact { 32.0 } else { 39.0 });
        for (i, (name, w, color)) in [
            ("CPU", self.data.power.cpu_watts, MINT),
            ("GPU", self.data.board_watts(), VIOLET),
        ]
        .into_iter()
        .enumerate()
        {
            let y = r.top() + r.height() * (0.59 + i as f32 * 0.27);
            fill(p, rect(x, y - 3.0, 6.0, 6.0), color);
            left(
                p,
                x + 12.0,
                y,
                name,
                sans(if compact { 12.0 } else { 13.5 }),
                MUTED,
            );
            right(
                p,
                x + width - 15.0,
                y,
                fmt::watts(w),
                mono(if compact { 12.0 } else { 13.5 }),
                INK,
            );
        }
        let plot = r.with_min_x(x + width).shrink2(vec2(0.0, 4.0));
        graph(
            ui,
            plot,
            &[self.trace(scope.label(), Metric::Power(scope), GOLD)],
            false,
            !compact,
        );
    }

    fn transfer(&self, ui: &Ui, r: Rect, kind: Instrument) {
        let p = ui.painter();
        let h = &self.data.host;
        let values = if kind == Instrument::Network {
            [
                ("Down", Metric::Download, h.network.down_bps, CYAN),
                ("Up", Metric::Upload, h.network.up_bps, PINK),
            ]
        } else {
            [
                ("Read", Metric::Read, h.disk.read_bps, CORAL),
                ("Write", Metric::Write, h.disk.write_bps, GOLD),
            ]
        };
        let width = (r.width() * 0.365).clamp(110.0, 178.0).round();
        let compact = r.height() < 92.0;
        let plots = values.map(|(name, id, _, c)| self.trace(name, id, c));
        for (i, (label, _, bytes, color)) in values.into_iter().enumerate() {
            let y = r.top() + r.height() * (0.25 + 0.5 * i as f32);
            let x = r.left();
            let arrow = if i == 0 { Glyph::Down } else { Glyph::Up };
            arrow.paint(
                p,
                pos2(x + 6.0, y - if compact { 8.0 } else { 11.0 }),
                12.0,
                color,
            );
            left(
                p,
                x + 17.0,
                y - if compact { 8.0 } else { 11.0 },
                label,
                sans(12.5),
                MUTED,
            );
            let valid = if kind == Instrument::Network {
                h.network.valid
            } else {
                h.disk.valid
            };
            let (value, units) = if valid {
                fmt::rate_parts(bytes)
            } else {
                (fmt::DASH.into(), "")
            };
            let y = y + if compact { 8.0 } else { 10.0 };
            let number = left(
                p,
                x,
                y,
                value,
                pixel(if compact { 24.0 } else { 30.0 }),
                color,
            );
            let unit_x = number.right() + 6.0;
            left(p, unit_x, y + 2.0, units, mono(12.0), INK);
        }
        graph(
            ui,
            r.with_min_x(r.left() + width).shrink2(vec2(0.0, 4.0)),
            &plots,
            true,
            !compact,
        );
    }
}

pub fn reading(
    p: &Painter,
    x: f32,
    y: f32,
    value: Option<f32>,
    suffix: &str,
    accent: Color32,
    size: f32,
) -> f32 {
    let Some(n) = value else {
        return left(p, x, y, fmt::DASH, sans(size * 0.65), MUTED).right();
    };
    let value = if n > 999.95 {
        format!("{n:.0}")
    } else {
        format!("{n:.1}")
    };
    let a = left(p, x, y, value, pixel(size), accent);
    left(
        p,
        a.right() + 3.0,
        y + size * 0.095,
        suffix,
        pixel(size * 0.65),
        accent,
    )
    .right()
}

pub fn core_grid(ui: &Ui, area: Rect, cores: &[f32], cols: usize, previous: &[f32], tween: f32) {
    let p = ui.painter().with_clip_rect(area);
    let rows = cores.len().div_ceil(cols).max(1);
    let row_h = area.height() / rows as f32;
    let spacing = if area.width() / cols as f32 > 71.0 {
        12.0
    } else {
        7.0
    };
    let pitch = (area.width() + spacing) / cols as f32;
    for (i, &pct) in cores.iter().enumerate() {
        let x = area.left() + pitch * (i / rows) as f32;
        let y = area.top() + row_h * ((i % rows) as f32 + 0.5);
        let w = pitch - spacing;
        let size = if pitch > 94.0 && row_h > 18.0 {
            12.5
        } else if pitch > 68. && row_h >= 16. {
            11.5
        } else {
            10.5
        };
        let level = previous.get(i).map_or(pct, |&v| lerp(v..=pct, tween));
        let color = core_color(level);
        let number = left(&p, x, y, format!("{i:02}"), mono(size), MUTED);
        let end = x + w;
        let start = number.right() + 4.0;
        let tail = if w >= 60.0 {
            if size > 12. {
                35.0
            } else if size > 11. {
                31.0
            } else {
                28.0
            }
        } else {
            0.0
        };
        if tail > 0.0 {
            right(
                &p,
                end,
                y,
                format!("{pct:.0}%"),
                mono(size),
                if pct > 0.1 { INK } else { DIM },
            );
        }
        let h = (row_h * 0.48).clamp(5.0, 12.0);
        let range = end - tail - start;
        if range >= 14.0 {
            segmented(
                &p,
                rect(start, y - h / 2.0, range, h),
                level,
                color,
                if range > 64.0 { 5.0 } else { 3.0 },
            );
        } else {
            fill(
                &p,
                rect(start, y - h / 2.0, range, h),
                blend(LINE, color, (level / 100.0).sqrt()),
            );
        }
        let cell = rect(x, y - row_h / 2.0, w, row_h);
        core_tip(ui, cell, i, pct);
    }
}
fn core_color(load: f32) -> Color32 {
    if load >= 90.0 {
        CORAL
    } else if load >= 75.0 {
        GOLD
    } else {
        MINT
    }
}
fn core_heatmap(ui: &Ui, area: Rect, cores: &[f32]) {
    let cols = ((area.width() / area.height() * cores.len() as f32)
        .sqrt()
        .ceil() as usize)
        .max(1);
    let rows = cores.len().div_ceil(cols).max(1);
    let w = area.width() / cols as f32;
    let h = area.height() / rows as f32;
    for (i, &value) in cores.iter().enumerate() {
        let r = rect(
            area.left() + w * (i % cols) as f32,
            area.top() + h * (i / cols) as f32,
            w - 2.0,
            h - 2.0,
        );
        fill(
            ui.painter(),
            r,
            blend(LINE, core_color(value), (value / 100.0).sqrt()),
        );
        core_tip(ui, r, i, value);
    }
}
fn core_tip(ui: &Ui, r: Rect, i: usize, value: f32) {
    if ui.rect_contains_pointer(r) {
        Tooltip::always_open(
            ui.ctx().clone(),
            ui.layer_id(),
            ui.scope_id().with(("logical", i)),
            r,
        )
        .at_pointer()
        .show(|ui| {
            ui.label(format!("Logical CPU {i}    {value:.1}%"));
        });
    }
}

fn compact_cpu(name: &str) -> String {
    let s = name
        .replace("(TM)", "")
        .replace("(R)", "")
        .replace("Processor", "")
        .replace(" CPU", "")
        .trim()
        .to_owned();
    if let Some((model, n)) = s.rsplit_once(' ')
        && n.ends_with("-Core")
    {
        return model.into();
    }
    s
}
fn compact_gpu(name: &str) -> String {
    name.replace("NVIDIA GeForce", "GeForce")
        .replace("(TM)", "")
        .replace("(R)", "")
}

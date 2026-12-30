//! All rows share the same scale, time boundaries, cursor and column widths.
use super::*;

impl Metric {
    pub(super) fn is_app(self) -> bool {
        matches!(self, Self::App | Self::AppCpu | Self::AppMemory)
    }

    fn color(self, pal: &Palette) -> Color32 {
        match self {
            Self::Cpu => pal.accent,
            Self::Ram => pal.memory,
            Self::Disk => pal.danger,
            Self::Network => pal.network,
            Self::Fit(_) => pal.warning,
            Self::App | Self::AppCpu | Self::AppMemory => pal.secondary,
        }
    }

    pub(super) fn value(self, u: &Usage, app: usize) -> Option<f64> {
        let fraction = |a: usize, b: usize| {
            if b == 0 {
                None
            } else {
                Some(a as f64 / b as f64)
            }
        };
        match self {
            Self::Cpu => u.avg_cpu_pct,
            Self::Ram => u.min_available_ram_gib,
            Self::Disk => u.disk_bps,
            Self::Network => u.network_bps,
            Self::Fit(profile) => fraction(u.profile_fit[profile as usize], u.eligible_minutes),
            Self::App => fraction(*u.app_minutes.get(app)?, u.process_minutes),
            Self::AppCpu => u.app_samples.get(app)?.mean_cpu(),
            Self::AppMemory => {
                let peak = u.app_samples.get(app)?.peak_memory_bytes;
                (peak > 0).then_some(peak as f64)
            }
        }
    }

    fn coverage(self, u: &Usage, minutes: usize, app: usize) -> f64 {
        match self {
            Self::Cpu => u.cpu_coverage_pct,
            Self::Ram => u.ram_coverage_pct,
            Self::Disk => u.disk_coverage_pct,
            Self::Network => u.network_coverage_pct,
            Self::Fit(_) => 100. * u.eligible_minutes as f64 / minutes as f64,
            Self::App => 100. * u.process_minutes as f64 / minutes as f64,
            Self::AppCpu | Self::AppMemory => {
                100. * u.app_minutes.get(app).copied().unwrap_or(0) as f64 / minutes as f64
            }
        }
    }

    pub(super) fn label(self, u: &Usage, app: usize) -> String {
        let Some(value) = self.value(u, app) else {
            return fmt::DASH.into();
        };
        match self {
            Self::Cpu | Self::AppCpu => format!("{value:.1}%"),
            Self::AppMemory => fmt::sized(value as u64),
            Self::Ram => format!("{value:.1} GiB"),
            Self::Disk | Self::Network => fmt::rate(value.round() as u64),
            Self::Fit(profile) => {
                format!("{}/{}", u.profile_fit[profile as usize], u.eligible_minutes)
            }
            Self::App => format!("{}/{}", u.app_minutes[app], u.process_minutes),
        }
    }

    pub(super) fn scale(self, data: &Report, app: usize) -> f64 {
        match self {
            Self::Cpu | Self::AppCpu => 100.,
            Self::Fit(_) | Self::App => 1.,
            _ => data
                .hosts
                .iter()
                .flat_map(|h| &h.points)
                .filter_map(|u| self.value(u, app))
                .fold(0.01, f64::max),
        }
    }

    fn period_label(self) -> &'static str {
        match self {
            Self::Fit(_) | Self::App => "All minutes",
            Self::AppCpu => "Avg if listed",
            Self::AppMemory => "Period peak",
            Self::Ram => "Period min",
            _ => "Period avg",
        }
    }
}

fn bin_at(track: Rect, x: f32, count: usize) -> usize {
    ((remap_clamp(x, track.x_range(), 0.0..=count as f32)) as usize).min(count - 1)
}

impl Replay {
    pub(super) fn tracks(&mut self, ui: &mut Ui, area: Rect, data: &Report) {
        let pal = palette(ui.ctx());
        let hosts = &data.hosts;
        let n = hosts[0].points.len();
        let right_edge = area.right() - 16.;
        let plot = area
            .with_min_x(area.left() + area.width() * 0.203)
            .with_max_x(right_edge - 237.);
        let y = area.top() + 13.;
        let p = ui.painter();
        let shade = self.metric.color(&pal);
        fill(p, area.with_max_y(y + 13.), pal.raised);
        let header = match self.metric {
            Metric::AppCpu | Metric::AppMemory => "Host / listed",
            _ => "Host / coverage",
        };
        left(p, area.left() + 12., y, header, sans(12.5), pal.text);
        for (f, align) in [
            (0., Align2::LEFT_CENTER),
            (0.5, Align2::CENTER_CENTER),
            (1., Align2::RIGHT_CENTER),
        ] {
            let at = data.start_ms + ((data.end_ms - data.start_ms) as f64 * f) as i64;
            p.text(
                pos2(plot.left() + plot.width() * f as f32, y),
                align,
                stamp(at, data.minutes > 1440),
                mono(12.),
                pal.muted,
            );
        }
        right(
            p,
            right_edge - 119.,
            y,
            "At cursor",
            sans(12.5),
            pal.warning,
        );
        right(
            p,
            right_edge,
            y,
            self.metric.period_label(),
            sans(12.5),
            pal.text,
        );

        let body = area.with_min_y(y + 14.);
        let height = (body.height() / hosts.len() as f32).clamp(42., 76.).floor();
        let ceiling = self.metric.scale(data, self.app);
        let mut list = ui.new_child(
            UiBuilder::new()
                .id_salt("report-grid")
                .max_rect(body)
                .layout(Layout::top_down(Align::Min)),
        );
        list.set_clip_rect(body);
        list.spacing_mut().item_spacing.y = 0.;
        let mut scroll = ScrollArea::vertical()
            .auto_shrink([false, false])
            .animated(false);
        if std::mem::take(&mut self.reveal) {
            let top = self.host as f32 * height;
            let now = self.offset;
            scroll = scroll.vertical_scroll_offset(now.max(top + height - body.height()).min(top));
        }

        let output = scroll.show_rows(&mut list, height, hosts.len(), |ui, range| {
            let origin = ui.cursor().min.y;
            let grid = rect(
                body.left(),
                origin,
                body.width() - 8.,
                height * range.len() as f32,
            );
            let hit = ui.interact(grid, ui.scope_id().with("tracks"), Sense::click_and_drag());
            // The first pointer event after entering a window has no previous
            // position, so its delta is zero even though the cursor moved.
            let moved = hit.hovered()
                && ui.input(|i| {
                    i.events
                        .iter()
                        .any(|e| matches!(e, eframe::egui::Event::PointerMoved(_)))
                });
            if let Some(pos) = hit.interact_pointer_pos().or_else(|| hit.hover_pos())
                && (hit.dragged() || hit.clicked() || (moved && plot.x_range().contains(pos.x)))
                && !range.is_empty()
            {
                let index =
                    range.start + (((pos.y - origin) / height) as usize).min(range.len() - 1);
                let bin = if hit.dragged() || plot.x_range().contains(pos.x) {
                    bin_at(plot, pos.x, n)
                } else {
                    self.bin
                };
                self.seek(bin, index);
            }
            hit.on_hover_cursor(CursorIcon::Crosshair);
            let p = ui.painter();
            for (row, i) in range.enumerate() {
                let host = &hosts[i];
                let track = rect(
                    plot.left(),
                    origin + row as f32 * height + 7.,
                    plot.width(),
                    height - 14.,
                );
                let y = track.center().y;
                let x = body.left();
                if self.host == i {
                    fill(
                        p,
                        rect(x, y - height * 0.5, body.width() - 7., height),
                        blend(pal.panel, shade, 0.063),
                    );
                    fill(p, rect(x, y - height * 0.5 + 2., 3., height - 4.), shade);
                }
                let edge = track.left();
                Glyph::Computer.paint(
                    p,
                    pos2(x + 21., y),
                    19.,
                    if i == self.host { shade } else { pal.muted },
                );
                let label = rect(x + 39., y - 19., edge - x - 46., 20.);
                fit(p, label, &host.name, sans(14.), pal.bright, false);
                let coverage = self.metric.coverage(&host.summary, data.minutes, self.app);
                let info = format!("#{}  ·  {:.0}%", host.id, coverage);
                fit(
                    p,
                    label.translate(vec2(0., 18.)),
                    &info,
                    mono(11.5),
                    if coverage < 80. {
                        pal.warning
                    } else {
                        pal.muted
                    },
                    false,
                );
                let now = &host.points[self.bin];
                for (end, usage, ink) in [
                    (right_edge - 119., now, shade),
                    (right_edge, &host.summary, pal.text),
                ] {
                    fit(
                        p,
                        rect(end - 111., y - 13., 111., 26.),
                        &self.metric.label(usage, self.app),
                        mono(13.),
                        ink,
                        true,
                    );
                }
                hline(p, x, y + height * 0.5 - 1., body.width() - 8., pal.line);
                self.bars(p, track, host, ceiling, data.step_minutes);
                let cursor = track.left() + (self.bin as f32 + 0.5) * track.width() / n as f32;
                vline(p, cursor, y - height / 2., height, pal.warning);
                if i == self.host {
                    fill(p, rect(cursor - 3., track.top() - 4., 7., 4.), pal.warning);
                }
            }
        });
        self.offset = output.state.clamped_offset().y;
    }

    fn bars(&self, p: &Painter, track: Rect, h: &Host, max: f64, minutes: usize) {
        let pal = palette(p.ctx());
        let count = h.points.len();
        let pitch = track.width() / count as f32;
        let gap = if pitch >= 3. { 1. } else { 0. };
        let color = self.metric.color(&pal);
        let mut mesh = Mesh::default();
        let edge = |i: usize| (track.left() + i as f32 * pitch).round();
        fill(p, track, pal.inset);
        hline(p, track.left(), track.center().y, track.width(), pal.line);
        for (i, u) in h.points.iter().enumerate() {
            let x = edge(i);
            let width = edge(i + 1) - x - gap;
            if width <= 0. {
                continue;
            }
            if let Some(value) = self.metric.value(u, self.app) {
                let height = (track.height() * (value / max) as f32)
                    .round()
                    .clamp(2., track.height());
                let tint = if self.metric.coverage(u, minutes, self.app) < 99. {
                    blend(pal.panel, color, 0.46)
                } else {
                    color
                };
                let bar = rect(x, track.bottom() - height, width, height);
                mesh.add_colored_rect(bar, blend(pal.panel, tint, 0.72));
                mesh.add_colored_rect(bar.with_max_y(bar.top() + 2.), tint);
            } else {
                // A repeating hatch makes missing minutes distinct from a
                // measured zero, even when neighboring columns are one pixel.
                let mut dx = 0.;
                while dx < width {
                    let top = track.center().y + ((x + dx) % 8. - 4.);
                    mesh.add_colored_rect(rect(x + dx, top, 1., 5.), pal.edge);
                    dx += 1.;
                }
            }
        }
        p.add(mesh);
    }
}

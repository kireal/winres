//! Navigation for Studio. It uses the same views, data and controls as the
//! other skins. On a narrow window the icons stay, then the compact toolbar
//! takes over so the table always keeps its usable width.
use super::*;

const RAIL: f32 = 54.;

fn sidebar_width(width: f32, gutter: f32, guide: bool) -> f32 {
    let room = width - gutter - 906. - if guide { 286. } else { 0. };
    if room >= 126. {
        room.min(194.)
    } else if room >= RAIL {
        RAIL
    } else {
        0.
    }
}

pub(super) fn mark(p: &Painter, area: Rect, pal: &theme::Design) {
    if let Some(art) = &pal.mark {
        p.image(art.texture(p.ctx()), area, art.uv(1., 0), Color32::WHITE);
        return;
    }
    let mid = area.center();
    let scale = area.width() / 36.;
    p.rect_filled(area, 10. * scale, pal.accent);
    for (i, h) in [8., 15., 23., 11., 17.].into_iter().enumerate() {
        let at = mid + vec2((i as f32 - 2.) * 5. * scale, 0.);
        p.rect_filled(
            Rect::from_center_size(at, vec2(2.8, h) * scale),
            2.,
            Color32::WHITE,
        );
    }
}

struct Sidebar<'a> {
    ui: &'a Ui,
    pal: &'a Palette,
    area: Rect,
    y: f32,
    compact: bool,
}

impl Sidebar<'_> {
    fn divider(&mut self) {
        self.y += if self.compact { 6. } else { 11. };
        hline(
            self.ui.painter(),
            self.area.left() + 5.,
            self.y,
            self.area.width() - 10.,
            self.pal.edge,
        );
        self.y += if self.compact { 6. } else { 11. };
    }

    fn link(
        &mut self,
        label: &str,
        glyph: Glyph,
        number: Option<usize>,
        active: bool,
        hint: &str,
    ) -> bool {
        let r = rect(
            self.area.left(),
            self.y,
            self.area.width(),
            if self.compact { 31. } else { 36. },
        );
        self.y = r.bottom() + if self.compact { 3. } else { 5. };
        let p = self.ui.painter();
        let resp = click(self.ui, r, ("studio-link", glyph));
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, active, label));
        let hot = resp.hovered() || resp.has_focus();
        let color = if active {
            self.pal.accent
        } else if hot {
            self.pal.bright
        } else {
            self.pal.text
        };
        if active || hot {
            p.rect_filled(
                r,
                9.,
                if active {
                    blend(self.pal.header, self.pal.accent, 0.12)
                } else {
                    self.pal.panel
                },
            );
        }
        let mid = r.center();
        let wide = r.width() > 80.;
        glyph.paint(
            p,
            pos2(if wide { r.left() + 18. } else { mid.x }, mid.y),
            17.,
            color,
        );
        if wide {
            left(p, r.left() + 34., mid.y, label, sans(14.), color);
            if let Some(key) = number
                && r.width() >= 136.
            {
                right(p, r.right() - 11., mid.y, key, sans(12.), self.pal.dim);
            }
        }
        resp.on_hover_text(hint).clicked()
    }
}

impl App {
    pub(super) fn studio_sidebar(&mut self, ui: &Ui, area: Rect, margin: f32, gap: f32) -> Rect {
        let pal = palette(ui.ctx());
        let show_guide = self.byte_docked(ui.ctx()) && self.dialog != Some(Dialog::Guide);
        let gutter = 2. * margin + if show_guide { gap } else { 0. };
        let width = sidebar_width(area.width(), gutter, show_guide);
        if width == 0. {
            return area;
        }
        let r = area.with_max_x(area.left() + width);
        let rail = width == RAIL;
        let p = ui.painter();
        fill(p, r, pal.header);
        vline(p, r.right() - 1., r.top(), r.height(), pal.edge);
        let compact = area.height() < 730.;
        let mid = r.top() + if compact { 53. } else { 61. };
        let x = r.left() + if rail { width / 2. } else { 29. };
        mark(
            p,
            Rect::from_center_size(
                pos2(x, mid),
                Vec2::splat(if width < 150. { 30. } else { 36. }),
            ),
            &pal,
        );
        if !rail {
            left(p, x + 23., mid - 8., "WinRes", sans(17.5), pal.bright);
            left(p, x + 23., mid + 10., "This PC", sans(12.), pal.muted);
        }
        let combined = self.table.pane == Pane::Swarm && self.swarm.combined();
        let mut bar = Sidebar {
            ui,
            pal: &pal,
            area: r.shrink2(vec2(if rail { 7. } else { 10. }, 0.)),
            y: mid + if compact { 29. } else { 40. },
            compact,
        };
        super::title_drag(ui, r.with_max_y(bar.y), 2);
        if bar.link(
            "Overview",
            Glyph::Computer,
            None,
            !combined,
            "Show this PC’s dashboard",
        ) && (combined || self.table.expanded)
        {
            self.set_dashboard(false);
        }
        let hint = if self.swarm.monitoring_in_background() {
            "Swarm · Saved hosts are monitored in all views."
        } else {
            "Swarm · Combine hosts over SSH"
        };
        if bar.link("Swarm", Glyph::Swarm, None, combined, hint)
            && (!combined || self.table.expanded)
        {
            self.set_dashboard(true);
        }
        bar.divider();
        if !rail {
            left(
                p,
                bar.area.left() + 9.,
                bar.y + 10.,
                "Instruments",
                sans(12.),
                pal.dim,
            );
            bar.y += 25.;
        }
        for (i, kind) in Instrument::ALL.into_iter().enumerate() {
            let (name, glyph, _) = kind.style(&pal);
            if bar.link(
                name,
                glyph,
                Some(i + 1),
                self.dialog == Some(Dialog::Instrument(kind)),
                &format!("This PC · {name}  [{}]", i + 1),
            ) {
                self.dialog = Some(Dialog::Instrument(kind));
            }
        }
        bar.divider();
        if bar.link(
            "Report",
            Glyph::List,
            None,
            self.dialog == Some(Dialog::Report),
            "Open the usage report",
        ) {
            self.dialog = Some(Dialog::Report);
        }
        if bar.link(
            "History",
            Glyph::Time,
            None,
            matches!(self.dialog, Some(Dialog::Recording { .. })),
            "History and monitoring settings",
        ) {
            self.open_history();
        }
        if bar.link(
            "Settings",
            Glyph::Settings,
            None,
            self.dialog == Some(Dialog::Settings),
            self.settings_hint(),
        ) {
            self.dialog = Some(Dialog::Settings);
        }
        if self.viewer.enabled() || self.recorder.problem().is_some() {
            let ink = if self.recorder.problem().is_some() {
                pal.warning
            } else {
                pal.network
            };
            p.circle_filled(pos2(bar.area.right() - 7., bar.y - 31.), 3.2, ink);
        }
        if !rail && bar.y < r.bottom() - 80. {
            let (tone, state) = self.dashboard_status(ui.ctx());
            let status = bar
                .area
                .with_min_y(r.bottom() - 76.)
                .with_max_y(r.bottom() - 16.);
            p.rect_filled(status, 11., blend(pal.header, pal.text, 0.048));
            let y = status.top() + 20.;
            p.circle_filled(pos2(status.left() + 14., y), 3.5, tone.color(&pal));
            let state = format!("{}{}", &state[..1], state[1..].to_ascii_lowercase());
            left(p, status.left() + 24., y, state, sans(13.), pal.bright);
            left(
                p,
                status.left() + 11.,
                y + 21.,
                format!("Every {}", format::refresh(self.schedule.millis)),
                sans(12.),
                pal.muted,
            );
        }
        area.with_min_x(r.right())
    }

    pub(super) fn studio_title(&self, ui: &Ui, r: Rect, margin: f32) {
        let pal = palette(ui.ctx());
        let p = ui.painter();
        let combined = self.table.pane == Pane::Swarm && self.swarm.combined();
        let name = if combined {
            "Swarm"
        } else if self.table.expanded {
            match self.table.pane {
                Pane::Processes => "Processes",
                Pane::Containers => "Containers",
                Pane::Swarm => "Hosts",
            }
        } else {
            "Overview"
        };
        let x = r.left() + margin;
        let y = r.center().y + 3.;
        let title = left(
            p,
            x,
            y - 8.,
            name,
            sans(if r.height() < 70. { 23. } else { 28. }),
            pal.bright,
        );
        let desc = if combined {
            let (live, total) = self.swarm.coverage();
            format!("{live} of {total} {} reporting", format::hosts(total))
        } else {
            format!("This PC  ·  {} history", format::span(self.window))
        };
        let desc = left(p, x, y + 17., desc, sans(12.5), pal.muted);
        let end = if r.left() <= RAIL {
            let (tone, state) = self.dashboard_status(ui.ctx());
            p.circle_filled(pos2(title.right() + 21., y - 7.), 3.5, tone.color(&pal));
            left(
                p,
                title.right() + 30.,
                y - 7.,
                state,
                sans(12.),
                tone.color(&pal),
            )
            .right()
        } else {
            title.right()
        };
        let draggable = r.with_max_x(r.right() - 425.);
        let opening = draggable.with_min_x(end.max(desc.right()));
        self.artwork.header(p, r, opening, &pal);
        super::title_drag(ui, draggable, 0);
    }
}

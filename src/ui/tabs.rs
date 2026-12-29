//! One fixed hit target per pane. Counts, filters and grouping never move a tab.
use super::{Pane, glyph::Glyph, style::*};
use eframe::egui::*;

pub(super) fn show(ui: &Ui, bar: Rect, active: Pane, count: &str, unit: &str) -> (Pane, f32) {
    let mut selected = active;
    let mut x = bar.left() + 13.;
    let y = bar.center().y;
    let p = ui.painter();
    let mut accent = MINT;
    let tabs = [
        (
            Pane::Processes,
            120.,
            "Processes",
            Glyph::Task,
            MINT,
            "Processes on this PC",
        ),
        (
            Pane::Containers,
            124.,
            "Containers",
            Glyph::Container,
            CYAN,
            "Local Docker containers  [C]",
        ),
        (
            Pane::Swarm,
            100.,
            "Swarm",
            Glyph::Swarm,
            VIOLET,
            "This PC and saved hosts  [M or Ctrl+K]",
        ),
    ];
    for (pane, width, label, glyph, color, hint) in tabs {
        let area = rect(x, y - 16., width, 32.);
        let res = click(ui, area, ("list-pane", pane));
        let hot = res.hovered() || res.has_focus();
        let (edge, bg, fg) = if pane == active {
            accent = color;
            (blend(EDGE, color, 0.65), blend(PANEL, color, 0.14), color)
        } else if hot {
            (blend(EDGE, color, 0.45), RAISED, BRIGHT)
        } else {
            (EDGE, INSET, INK)
        };
        field(p, area, edge, bg);
        glyph.paint(
            p,
            pos2(x + 18., y),
            17.,
            if pane == active || hot { color } else { MUTED },
        );
        left(p, x + 34., y, label, sans(13.5), fg);
        if pane == active {
            fill(p, rect(x + 3., area.bottom() - 2., width - 6., 2.), color);
        }
        if res.on_hover_text(hint).clicked() {
            selected = pane;
        }
        x = area.right() + 6.;
    }
    let narrow = active == Pane::Swarm && bar.width() < 1000.;
    x += if narrow { 2. } else { 8. };
    // Let the window width decide how much metadata fits. A counter gaining
    // a digit or a filter changing the numerator must never move the input.
    let compact = bar.width() < 1100.;
    let width = match active {
        Pane::Swarm if narrow => 18.,
        Pane::Swarm if bar.width() < 1150. => 32.,
        Pane::Swarm => 84.,
        _ if compact => 43.,
        _ => 141.,
    };
    let slot = rect(x, y - 13., width, 26.);
    let value = if compact {
        count
            .split_once(" / ")
            .map_or(count, |(matched, _)| matched)
    } else {
        count
    };
    let end = left(p, x, y, value, mono(12.5), accent).right();
    if slot.right() - end >= unit.len() as f32 * 7. + 5. {
        left(p, end + 5., y, unit, sans(12.5), MUTED);
    }
    ui.interact(slot, ui.scope_id().with("pane-count"), Sense::hover())
        .on_hover_ui(|ui| {
            ui.label(format!("{count} {unit}"));
        });
    (selected, slot.right())
}

pub(super) fn expand(ui: &Ui, bar: Rect, expanded: &mut bool) -> Rect {
    let r = rect(bar.right() - 47., bar.center().y - 15., 32., 30.);
    let icon = if *expanded {
        Glyph::Shrink
    } else {
        Glyph::Expand
    };
    if button(
        ui,
        r,
        "expand-table",
        icon,
        *expanded,
        "Toggle full view  [F]",
    ) {
        *expanded = !*expanded;
    }
    r
}

pub(super) struct Search<'a> {
    pub id: Id,
    pub hint: &'a str,
    pub limit: usize,
    pub preset: bool,
}

impl Search<'_> {
    pub fn show(&self, ui: &mut Ui, r: Rect, query: &mut String, focus: &mut bool) -> Response {
        let id = self.id;
        let p = ui.painter().clone();
        let active = *focus || ui.memory(|m| m.has_focus(id));
        let y = r.center().y;
        field(&p, r, if active { MINT } else { EDGE }, INSET);
        let mut text = r.shrink2(vec2(29., 4.));
        if r.width() < 116. {
            text.set_left(r.left() + 9.);
        } else {
            Glyph::Search.paint(
                &p,
                pos2(r.left() + 16., y),
                14.,
                if active { MINT } else { MUTED },
            );
        }
        let hint = if text.width() < self.hint.len() as f32 * 6.6 && !self.preset {
            "Filter"
        } else {
            self.hint
        };
        let mut response = ui.place(
            text,
            TextEdit::singleline(query)
                .id(id)
                .hint_text(RichText::new(hint).color(MUTED))
                .font(sans(13.5))
                .text_color(BRIGHT)
                .frame(Frame::NONE)
                .desired_width(text.width())
                .margin(0.)
                .char_limit(self.limit),
        );
        if std::mem::take(focus) {
            response.request_focus();
        }
        // Escape belongs to the edit before the surrounding sheet.
        let mut clear =
            response.lost_focus() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let end = rect(r.right() - 27., y - 12., 24., 24.);
        let right = if query.is_empty() && !self.preset {
            if !active {
                center(&p, end.center().x, y, "/", mono(14.), DIM);
            }
            text.right()
        } else {
            let res = click(ui, end, (id, "clear"));
            Glyph::Close.paint(
                &p,
                end.center(),
                10.,
                if res.hovered() { BRIGHT } else { MUTED },
            );
            clear |= res.on_hover_text("Clear filter  [Esc]").clicked();
            end.right()
        };
        if clear {
            query.clear();
            response.mark_changed();
        }
        for (i, area) in [r.with_max_x(text.left()), r.with_min_x(right)]
            .into_iter()
            .enumerate()
        {
            if click(ui, area, (id, "focus", i)).clicked() {
                response.request_focus();
            }
        }
        response
    }
}

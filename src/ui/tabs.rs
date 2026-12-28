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
    x += 8.;
    let n = left(p, x, y, count, mono(12.5), accent);
    let end = if n.right() + 85. < bar.right() - 340. {
        left(p, n.right() + 5., y, unit, sans(12.5), MUTED).right()
    } else {
        n.right()
    };
    (selected, end)
}

use super::{editor::Draft, *};
use crate::ui::detail::action;

impl Editor {
    pub(super) fn toolbar(&mut self, ui: &Ui, r: Rect) -> Option<Finish> {
        let pal = palette(ui.ctx());
        let p = ui.painter();
        let y = r.top() + 17.;
        let title = left(
            p,
            r.left() + 2.,
            y,
            "Edit Layout",
            pal.display(23.),
            pal.bright,
        );
        let presets = rect(title.right() + 16., y - 15., 108., 30.);
        let button = control(ui, presets, "Presets", true, false);
        Glyph::GearDown.paint(p, pos2(presets.right() - 16., y), 10., pal.muted);
        Popup::menu(&button)
            .width(292.)
            .gap(5.)
            .show(|ui| self.presets(ui));

        let cancel = rect(r.right() - 168., y - 15., 78., 30.);
        let done = rect(r.right() - 82., y - 15., 82., 30.);
        let undo = rect(cancel.left() - 148., y - 15., 62., 30.);
        let redo = undo.translate(vec2(67., 0.));
        let help = rect(
            presets.right() + 16.,
            y - 14.,
            undo.left() - presets.right() - 28.,
            28.,
        );
        let tip = if self.draft.layout.0.iter().all(|tile| !tile.visible) {
            "Choose tiles below or start from a preset."
        } else if help.width() > 430. {
            "Drag a tile to move it or drag its handle to resize."
        } else {
            "Drag a tile to move it. Drag its edge to resize."
        };
        fit(p, help, tip, sans(13.), pal.muted, false);
        ui.interact(help, ui.scope_id().with("tile-keys"), Sense::hover()).on_hover_text(
            "Left / Right   Select a tile\nShift + Left / Right   Move\n+ / −   Resize\nDelete   Hide\nA   Focus Add back\nTab   Next control"
        );
        if control(ui, undo, "Undo", !self.past.is_empty(), false)
            .on_hover_text("Undo   Ctrl+Z")
            .clicked()
        {
            self.history(false);
        }
        if control(ui, redo, "Redo", !self.future.is_empty(), false)
            .on_hover_text("Redo   Ctrl+Y or Ctrl+Shift+Z")
            .clicked()
        {
            self.history(true);
        }
        vline(p, cancel.left() - 10., y - 9., 18., pal.edge);
        if control(ui, cancel, "Cancel", true, false)
            .on_hover_text("Discard layout changes   Esc")
            .clicked()
        {
            return Some(Finish::Cancel);
        }
        if control(ui, done, "Done", true, true)
            .on_hover_text("Apply this layout   Ctrl+Enter")
            .clicked()
        {
            return Some(Finish::Done);
        }
        None
    }

    pub(super) fn restore_bar(&mut self, ui: &Ui, r: Rect) {
        let p = ui.painter();
        let pal = palette(ui.ctx());
        let y = r.center().y;
        let mut x = left(p, r.left() + 2., y, "Add back", sans(13.), pal.text).right() + 12.;
        let mut next = self.draft;
        for (i, tile) in next
            .layout
            .0
            .iter_mut()
            .enumerate()
            .filter(|(_, t)| !t.visible)
        {
            let name = tile.kind.style(&pal).0;
            if std::mem::take(&mut self.focus_add) {
                ui.memory_mut(|m| m.request_focus(ui.scope_id().with(name)));
            }
            let w = p.layout_no_wrap(name.into(), sans(14.), pal.text).size().x + 49.;
            if action(ui, rect(x, y - 14., w, 28.), name, Glyph::Plus) {
                tile.visible = true;
                next.selected = i;
            }
            x += w + 7.;
        }
        self.change(next);
    }

    fn presets(&mut self, ui: &mut Ui) {
        use Instrument::*;
        let pal = palette(ui.ctx());
        for (name, kinds) in [
            ("Reset", Instrument::ALL.as_slice()),
            ("Essentials", &[Cpu, Memory, Network][..]),
            ("Compute", &[Cpu, Gpu, Memory, Power]),
            ("Transfers", &[Network, Disk]),
            ("Processes only", &[]),
        ] {
            let mut preset = if kinds.is_empty() {
                self.layout()
            } else {
                Tiles::default()
            };
            for tile in &mut preset.0 {
                tile.visible = kinds.contains(&tile.kind);
            }
            let (area, res) = ui.allocate_exact_size(vec2(292., 46.), Sense::click());
            let p = ui.painter();
            if res.hovered() || res.has_focus() {
                field(p, area, pal.active_edge, pal.active_bg);
            }
            let x = area.left() + 9.;
            let y = area.center().y;
            // Draw the actual row proportions, scaled down from a normal window.
            let chart = rect(0., 0., 1200., if kinds.len() > 3 { 356. } else { 190. });
            for (kind, cell) in preset.panels(chart, 190., 28.) {
                fill(
                    p,
                    rect(
                        x + cell.left() * 0.06,
                        y - 13. + cell.top() * 0.06,
                        cell.width() * 0.06,
                        cell.height() * 0.06,
                    ),
                    kind.style(&pal).2,
                );
            }
            for n in 0..if kinds.len() > 3 { 1 } else { 3 } {
                hline(p, x, y + 11. - n as f32 * 4., 72., pal.muted);
            }
            left(p, x + 86., y - 8., name, sans(14.), pal.bright);
            let desc = match kinds.len() {
                6 => "Original six tiles".to_owned(),
                0 => "Hide all tiles".to_owned(),
                _ => kinds
                    .iter()
                    .map(|k| k.style(&pal).0)
                    .collect::<Vec<_>>()
                    .join(" · "),
            };
            fit(
                p,
                rect(x + 86., y, 190., 20.),
                &desc,
                sans(11.),
                pal.muted,
                false,
            );
            if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.change(Draft::new(preset));
                ui.close();
            }
        }
    }
}

fn control(ui: &Ui, r: Rect, name: &str, enabled: bool, primary: bool) -> Response {
    let pal = palette(ui.ctx());
    let res = if enabled {
        click(ui, r, ("tile-action", name))
    } else {
        ui.interact(r, ui.scope_id().with(("tile-action", name)), Sense::hover())
    };
    let hot = enabled && (res.hovered() || res.has_focus());
    let (edge, bg, ink) = if primary {
        (
            pal.accent,
            if hot { pal.bright } else { pal.accent },
            pal.base,
        )
    } else if hot {
        (pal.active_edge, pal.active_bg, pal.accent)
    } else if enabled {
        (pal.edge, pal.raised, pal.text)
    } else {
        (pal.line, pal.inset, pal.dim)
    };
    field(ui.painter(), r, edge, bg);
    let offset = if name == "Presets" { 8. } else { 0. };
    center(
        ui.painter(),
        r.center().x - offset,
        r.center().y,
        name,
        sans(13.5),
        ink,
    );
    res
}

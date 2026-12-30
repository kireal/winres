//! The theme switcher reuses each guide’s real portrait and palette.
use super::{
    glyph::Glyph,
    style::*,
    theme::{Design, Key, pack},
};
use eframe::egui::*;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Artwork {
    marks: [std::cell::OnceCell<TextureHandle>; Skin::ALL.len()],
    skies: [std::cell::OnceCell<TextureHandle>; Skin::ALL.len()],
}

// The app icon and taskbar identity are constant. The title in the app is
// drawn with the same materials as the instruments below it.
impl Artwork {
    pub(super) fn brand(
        &self,
        p: &Painter,
        r: Rect,
        guides: &super::byte::Byte,
        pal: &Design,
    ) -> Rect {
        let big = r.height() > 44.;
        let x = r.right() + 7.;
        let y = r.center().y;
        let mark = r.shrink(4.);
        let at = |x: f32, y: f32| mark.min + vec2(x, y) * mark.size();
        if let Some(art) = &pal.mark {
            p.image(art.texture(p.ctx()), mark, art.uv(1., 0), Color32::WHITE);
        } else if pal.id == Skin::Night && (pal.portrait.is_some() || pal.guide.skin != Skin::Night)
        {
            guides.avatar(p, mark);
        } else {
            match pal.id {
                Skin::Night | Skin::Cascade => {
                    let id = pal.id;
                    let image = self.marks[id as usize].get_or_init(|| {
                        let sampling = if id == Skin::Night {
                            TextureOptions::NEAREST
                        } else {
                            TextureOptions::LINEAR
                        };
                        pack::preset(id)
                            .design
                            .mark
                            .as_ref()
                            .expect("preset mark")
                            .upload(p.ctx(), id.name(), sampling)
                    });
                    p.image(
                        image.id(),
                        if id == Skin::Night { r } else { mark },
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        Color32::WHITE,
                    );
                }
                Skin::Expanse => {
                    // A flight path crossing the orbit twice.
                    p.circle_stroke(
                        mark.center(),
                        mark.width() * 0.39,
                        Stroke::new(1.6, pal.accent),
                    );
                    p.line_segment(
                        [at(0.06, 0.78), at(0.94, 0.22)],
                        Stroke::new(1.6, pal.accent),
                    );
                    p.circle_filled(at(0.17, 0.71), 4.2, pal.header);
                    p.circle_filled(at(0.17, 0.71), 2.6, pal.secondary);
                    p.add(Shape::convex_polygon(
                        vec![at(0.40, 0.40), at(0.81, 0.30), at(0.56, 0.66)],
                        pal.bright,
                        Stroke::NONE,
                    ));
                }
                Skin::Studio => {
                    super::studio::mark(p, mark, pal);
                }
                Skin::Winamp => {
                    field(p, mark, pal.readout_edge, pal.inset);
                    hline(p, mark.left() + 3., y, mark.width() - 6., pal.line);
                    let line = [
                        (0.12, 0.58),
                        (0.29, 0.58),
                        (0.40, 0.29),
                        (0.54, 0.78),
                        (0.66, 0.45),
                        (0.73, 0.58),
                        (0.88, 0.58),
                    ];
                    p.add(Shape::line(
                        line.map(|(x, y)| at(x, y)).to_vec(),
                        Stroke::new(2.5, pal.warning),
                    ));
                }
            }
        }
        if pal.id.light() {
            return left(
                p,
                x,
                y,
                "WinRes",
                sans(if big { 26. } else { 23. }),
                pal.bright,
            );
        }
        let font = pal.display(if big { 43. } else { 38. });
        let first = left(p, x, y, "WIN", font.clone(), pal.bright);
        left(p, first.right(), y, "RES", font, pal.accent)
    }

    pub fn header(&self, p: &Painter, r: Rect, opening: Rect, theme: &Design) {
        if let Some(art) = &theme.banner {
            // Keep the image out of controls, even at compact widths.
            let margin = (opening.width() * 0.12).clamp(3., 14.);
            let strip = opening.shrink2(vec2(margin, 1.));
            if strip.width() >= 16. {
                fade(
                    p,
                    art.texture(p.ctx()),
                    strip,
                    art.uv(strip.aspect_ratio(), 0),
                    (strip.width() * 0.14).min(68.),
                );
            }
            return;
        }
        let skin = theme.id;
        if matches!(skin, Skin::Winamp | Skin::Studio) {
            return;
        }
        let image = self.skies[skin as usize].get_or_init(|| {
            let sampling = if skin == Skin::Night {
                TextureOptions::NEAREST
            } else {
                TextureOptions::LINEAR
            };
            pack::preset(skin)
                .design
                .banner
                .as_ref()
                .expect("preset header")
                .upload(p.ctx(), skin.name(), sampling)
        });
        if skin == Skin::Night {
            let width = (r.height() * 12.).min(r.width() - 635.);
            let sky = Rect::from_center_size(r.center() - vec2(10., 0.), vec2(width, r.height()));
            p.image(
                image.id(),
                sky,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
            return;
        }

        // Frame the subject between the scope switch and the guide. Crop
        // the edges on narrow windows rather than squeezing the whole scene.
        let gap = opening.width().max(0.);
        let width = if skin == Skin::Cascade {
            r.height() * 12.
        } else {
            (r.height() * 12.).min((gap * 3.65).max(380.))
        };
        // The lake is bright, so fade it out before the title-bar buttons.
        // Space is dark enough to extend a little behind the controls.
        let bleed = if skin == Skin::Cascade { 24. } else { 190. };
        let visible = (gap + bleed).min(width);
        let origin = opening.center().x - 0.5 * visible;
        let span = visible / width;
        let shift = if skin == Skin::Expanse {
            (0.14 * (1. - span)).min(0.055)
        } else {
            0.
        };
        let uv = Rect::from_center_size(pos2(0.5 + shift, 0.5), vec2(span, 1.));
        fade(
            p,
            image.id(),
            rect(origin, r.top(), visible, r.height()),
            uv,
            80.,
        );
    }
}

fn fade(p: &Painter, texture: TextureId, area: Rect, uv: Rect, feather: f32) {
    let mut mesh = Mesh::with_texture(texture);
    let width = area.width();
    let feather = feather.min(width * 0.28);
    for (x, alpha) in [(0., 0), (feather, 255), (width - feather, 255), (width, 0)] {
        let u = uv.left() + (x / width) * uv.width();
        for (y, v) in [(area.top(), uv.top()), (area.bottom(), uv.bottom())] {
            mesh.vertices.push(epaint::Vertex {
                pos: pos2(area.left() + x, y),
                uv: pos2(u, v),
                color: Color32::from_white_alpha(alpha),
            });
        }
    }
    for i in [0, 2, 4] {
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 2, i + 1, i + 3);
    }
    p.add(mesh);
}

pub(super) const PICKER_HEIGHT: f32 = 148.;

// Keep the five originals in their familiar positions. Limit memory and
// texture uploads to one visible page of local designs, even for large libraries.
pub(super) struct Picker {
    local: Vec<Key>,
    page: usize,
    cards: Vec<(Key, Result<Arc<Design>, String>)>,
    error: Option<&'static str>,
}

impl Picker {
    const COUNT: usize = Skin::ALL.len();

    pub fn new(current: &Design, discover: bool) -> Self {
        let mut error = None;
        let local = if discover {
            pack::installed().unwrap_or_else(|_| {
                error = Some("Cannot read the Themes folder.");
                vec![]
            })
        } else if matches!(current.key, Key::Local(_)) {
            vec![current.key]
        } else {
            vec![]
        };
        let page = local
            .iter()
            .position(|&key| key == current.key)
            .map_or(0, |index| 1 + index / Self::COUNT);
        let mut picker = Self {
            local,
            page,
            cards: vec![],
            error,
        };
        picker.open(page);
        picker
    }

    fn open(&mut self, page: usize) {
        self.page = page;
        self.cards.clear();
        if page == 0 {
            self.cards
                .extend(Skin::ALL.map(|s| (s.into(), Ok(s.design()))));
        } else {
            self.cards.extend(
                self.local
                    .iter()
                    .skip((page - 1) * Self::COUNT)
                    .take(Self::COUNT)
                    .map(|&key| (key, key.load())),
            );
        }
    }

    pub fn show(
        &mut self,
        ui: &Ui,
        r: Rect,
        current: &Arc<Design>,
        guides: &super::byte::Byte,
        error: Option<&str>,
    ) -> Option<Result<Arc<Design>, &'static str>> {
        let pal = current;
        let p = ui.painter();
        let y = r.top() + 16.;
        left(p, r.left(), y, "Theme", sans(15.), pal.bright);
        let mut x = r.left() + 65.;
        let pages = self.local.len().div_ceil(Self::COUNT);
        if pages != 0 {
            let mut option = |id, label: &str, width, selected| {
                let at = rect(x, y - 12., width, 24.);
                x += width + 4.;
                if id == "theme-page" {
                    center(p, at.center().x, y, label, mono(12.), pal.muted);
                    false
                } else {
                    choice(ui, at, id, label, selected)
                }
            };
            if option("preset-themes", "Built-in", 78., self.page == 0) {
                self.open(0);
            }
            if option(
                "local-themes",
                &format!("Local ({})", self.local.len()),
                96.,
                self.page > 0,
            ) {
                self.open(1);
            }
            if self.page > 0 && pages > 1 {
                if option("previous-themes", "←", 28., false) {
                    self.open(if self.page == 1 { pages } else { self.page - 1 });
                }
                option(
                    "theme-page",
                    &format!("{}/{}", self.page, pages),
                    50.,
                    false,
                );
                if option("next-themes", "→", 28., false) {
                    self.open(1 + self.page % pages);
                }
            }
        }
        let guide = &current.guide;
        let hint = format!("{}  ·  {}", guide.name(), guide.role());
        let error = error.or(self.error);
        fit(
            p,
            rect(x, y - 10., r.right() - x, 20.),
            error.unwrap_or(&hint),
            sans(12.5),
            if error.is_some() {
                pal.warning
            } else {
                pal.muted
            },
            true,
        );
        let gap = 8.;
        let columns = self.cards.len().max(3);
        let pitch = (r.width() + gap) / columns as f32;
        if self.cards.len() < columns {
            let start = r.left() + self.cards.len() as f32 * pitch + 8.;
            for (line, text) in [
                "Local themes",
                "Select a theme again",
                "to reload saved edits.",
            ]
            .iter()
            .enumerate()
            {
                fit(
                    p,
                    rect(
                        start,
                        r.top() + 49. + line as f32 * 23.,
                        r.right() - start,
                        20.,
                    ),
                    text,
                    sans(if line == 0 { 14. } else { 12.5 }),
                    if line == 0 { pal.bright } else { pal.muted },
                    false,
                );
            }
        }
        let mut next = None;
        for (i, (key, entry)) in self.cards.iter_mut().enumerate() {
            let tile = rect(
                r.left() + i as f32 * pitch,
                r.top() + 32.,
                pitch - gap,
                105.,
            );
            let res = click(ui, tile, ("theme", *key));
            if res.clicked() {
                // A local file can change between preview and selection. Reload
                // just this card, including retries after an invalid edit.
                if matches!(*key, Key::Local(_)) {
                    *entry = key.load().map(|design| {
                        if current.same(&design) {
                            current.clone()
                        } else {
                            design
                        }
                    });
                }
                next = Some(
                    entry
                        .as_ref()
                        .cloned()
                        .map_err(|_| "Check the theme file and click again."),
                );
            }
            let id = match &*entry {
                Ok(design) => design,
                Err(reason) => {
                    field(p, tile, pal.edge, pal.inset);
                    let x = tile.left() + 8.;
                    fit(
                        p,
                        rect(x, tile.center().y - 21., tile.width() - 16., 20.),
                        key.key(),
                        sans(13.),
                        pal.text,
                        false,
                    );
                    left(
                        p,
                        x,
                        tile.center().y + 11.,
                        "Unavailable",
                        sans(12.),
                        pal.warning,
                    );
                    res.widget_info(|| {
                        WidgetInfo::labeled(Role::Button, true, format!("Retry {}", key.key()))
                    });
                    res.on_hover_text(format!("{reason}\nClick to retry."));
                    continue;
                }
            };
            let selected = *key == current.key;
            let guide = &id.guide;
            res.widget_info(|| {
                WidgetInfo::selected(
                    Role::RadioButton,
                    true,
                    selected,
                    format!("{} with {}", id.name, guide.name()),
                )
            });
            let hot = res.has_focus() || res.hovered();
            let border = if selected {
                pal.accent
            } else if hot {
                pal.muted
            } else {
                pal.edge
            };
            let bg = if selected {
                pal.active_bg
            } else if hot {
                pal.raised
            } else {
                pal.inset
            };
            p.rect(
                tile,
                6.,
                bg,
                Stroke::new(if selected { 2. } else { 1. }, border),
                StrokeKind::Inside,
            );
            let preview = tile.shrink(4.).with_max_y(tile.bottom() - 46.);
            guides.preview(p, preview, id);
            let y = tile.bottom() - 33.;
            let fg = if selected { pal.accent } else { pal.bright };
            let name = rect(
                tile.left() + 8.,
                y - 9.,
                tile.width() - if selected { 32. } else { 16. },
                18.,
            );
            let font = sans(13.5);
            let width = p.layout_no_wrap(id.name.clone(), font.clone(), fg).size().x;
            let scale = (name.width() / width).min(1.);
            fit(
                p,
                name,
                &id.name,
                sans((font.size * scale).max(11.)),
                fg,
                false,
            );
            if selected {
                let check = pos2(tile.right() - 16., y);
                p.circle_filled(check, 7.5, fg);
                Glyph::Check.paint(p, check, 10., pal.panel);
            }
            fit(
                p,
                rect(tile.left() + 8., y + 9., tile.width() - 62., 18.),
                guide.name(),
                sans(12.),
                pal.muted,
                false,
            );
            let swatch = id;
            for (j, c) in [swatch.panel, swatch.accent, swatch.secondary, swatch.memory]
                .into_iter()
                .enumerate()
            {
                let at = pos2(tile.right() - 47. + j as f32 * 11., y + 18.);
                p.circle(at, 4., c, Stroke::new(0.6, pal.edge));
            }
            res.on_hover_text(format!("{} · {}\n{}", id.name, key.key(), guide.hello()));
        }
        hline(p, r.left(), r.bottom(), r.width(), pal.line);
        next
    }
}

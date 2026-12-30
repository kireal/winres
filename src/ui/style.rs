use super::glyph::Glyph;
use eframe::egui::{self, *};

pub(super) use super::theme::{Palette, Skin, Tone, palette};

pub const fn rgb(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}
pub fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

fn pixel_family() -> FontFamily {
    FontFamily::Name("Jersey".into())
}
impl Palette {
    pub fn backdrop(&self, opacity: u8) -> Color32 {
        let opacity = if self.id.light() {
            opacity / 2
        } else {
            opacity
        };
        Color32::from_rgba_unmultiplied(3, 7, 15, opacity)
    }

    // Keep the advance widths close to the original Jersey display face.
    // Layout reserves fixed cells even when a meter reaches three digits.
    pub fn display(&self, size: f32) -> FontId {
        match self.id {
            Skin::Night => FontId::new(size, pixel_family()),
            Skin::Expanse => mono((size * 0.60).max(11.)),
            Skin::Winamp => mono((size * 0.61).max(11.)),
            Skin::Cascade | Skin::Studio => sans((size * 0.68).max(12.)),
        }
    }
}
pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}
pub fn sans(size: f32) -> FontId {
    FontId::proportional(size)
}

pub(super) fn install_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::default();
    for (name, family, bytes) in [
        (
            "Geist",
            FontFamily::Proportional,
            include_bytes!("../../assets/fonts/Geist-Medium.ttf").as_slice(),
        ),
        (
            "JetBrains",
            FontFamily::Monospace,
            include_bytes!("../../assets/fonts/JetBrainsMono-Medium.ttf").as_slice(),
        ),
        (
            "Jersey",
            pixel_family(),
            include_bytes!("../../assets/fonts/Jersey10-Regular.ttf").as_slice(),
        ),
    ] {
        defs.font_data
            .insert(name.into(), FontData::from_static(bytes).into());
        defs.families
            .entry(family)
            .or_default()
            .insert(0, name.into());
    }
    defs.families
        .get_mut(&pixel_family())
        .unwrap()
        .push("Geist".into());
    ctx.set_fonts(defs);
}

pub(super) fn apply_visuals(ctx: &egui::Context, pal: &Palette) {
    let mut visuals = if pal.id.light() {
        ctx.set_theme(Theme::Light);
        Visuals::light()
    } else {
        ctx.set_theme(Theme::Dark);
        Visuals::dark()
    };
    let radius = match pal.id {
        Skin::Night => 3,
        Skin::Cascade | Skin::Studio => 10,
        Skin::Expanse | Skin::Winamp => 1,
    };
    visuals.window_fill = pal.raised;
    visuals.panel_fill = pal.base;
    visuals.faint_bg_color = pal.line;
    visuals.extreme_bg_color = pal.inset;
    visuals.window_stroke = Stroke::new(1.0, pal.edge);
    visuals.window_corner_radius = CornerRadius::same(radius);
    visuals.menu_corner_radius = CornerRadius::same(radius);
    visuals.override_text_color = Some(pal.text);
    visuals.weak_text_color = Some(pal.dim);
    visuals.selection.bg_fill = pal.selection;
    visuals.selection.stroke = Stroke::new(1.5, pal.accent);
    visuals.hyperlink_color = pal.accent;
    visuals.warn_fg_color = pal.warning;
    visuals.error_fg_color = pal.danger;
    visuals.widgets.noninteractive.fg_stroke.color = pal.muted;
    visuals.widgets.inactive.fg_stroke.color = pal.text;
    visuals.widgets.hovered.fg_stroke.color = pal.bright;
    visuals.widgets.active.fg_stroke.color = pal.accent;
    ctx.set_visuals(visuals);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.scroll.bar_width = 6.0;
        s.spacing.scroll.floating = true;
        s.text_styles.insert(TextStyle::Body, sans(14.0));
        s.text_styles.insert(TextStyle::Monospace, mono(13.0));
        s.animation_time = 0.08;
        s.interaction.tooltip_delay = 0.4;
    });
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(
        pos2(x.round(), y.round()),
        vec2(w.round().max(0.0), h.round().max(0.0)),
    )
}
pub fn fill(p: &Painter, r: Rect, c: Color32) {
    if r.is_positive() {
        p.rect_filled(r, 0, c);
    }
}
pub fn hline(p: &Painter, x: f32, y: f32, w: f32, c: Color32) {
    fill(p, rect(x, y, w, 1.0), c);
}
pub fn vline(p: &Painter, x: f32, y: f32, h: f32, c: Color32) {
    fill(p, rect(x, y, 1.0, h), c);
}
fn step_fill(p: &Painter, r: Rect, n: f32, c: Color32) {
    fill(
        p,
        rect(r.left() + n, r.top(), r.width() - n * 2.0, r.height()),
        c,
    );
    fill(
        p,
        rect(r.left(), r.top() + n, r.width(), r.height() - n * 2.0),
        c,
    );
    if n >= 4.0 {
        fill(p, r.shrink(n / 2.0), c);
    }
}

// The original stepped edges are device aligned even at fractional scales.
fn night_panel(p: &Painter, r: Rect, border: Color32, bg: Color32) {
    step_fill(p, r.translate(vec2(0.0, 2.0)), 4.0, rgb(0x050a12));
    step_fill(p, r, 4.0, border);
    step_fill(p, r.shrink(1.0), 4.0, bg);
    hline(
        p,
        r.left() + 5.0,
        r.top() + 1.0,
        r.width() - 10.0,
        blend(bg, border, 0.23),
    );
}
// Vertical four-vertex gradients keep metallic trim independent of resolution.
pub(super) fn gradient(p: &Painter, r: Rect, top: Color32, bottom: Color32) {
    if !r.is_positive() {
        return;
    }
    let mut mesh = Mesh::default();
    mesh.colored_vertex(r.left_top(), top);
    mesh.colored_vertex(r.right_top(), top);
    mesh.colored_vertex(r.left_bottom(), bottom);
    mesh.colored_vertex(r.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(2, 1, 3);
    p.add(mesh);
}

fn bevel(p: &Painter, r: Rect, edge: Color32, bg: Color32, recessed: bool) {
    let shine = blend(edge, Color32::WHITE, 0.40);
    let shade = blend(bg, Color32::BLACK, 0.64);
    let (hi, lo) = if recessed {
        (shade, edge)
    } else {
        (shine, shade)
    };
    fill(p, r, lo);
    fill(p, Rect::from_min_max(r.min, r.max - vec2(1., 1.)), hi);
    if recessed {
        fill(p, r.shrink(1.), bg);
    } else {
        gradient(
            p,
            r.shrink(1.),
            blend(bg, shine, 0.19),
            blend(bg, shade, 0.11),
        );
    }
}

fn chassis_points(r: Rect, cut: f32) -> Vec<Pos2> {
    vec![
        r.left_top() + vec2(cut, 0.),
        r.right_top(),
        r.right_bottom() - vec2(0., cut),
        r.right_bottom() - vec2(cut, 0.),
        r.left_bottom(),
        r.left_top() + vec2(0., cut),
    ]
}

fn chassis(p: &Painter, r: Rect, border: Color32, bg: Color32) {
    let cut = 7.0_f32.min(r.height() * 0.25).min(r.width() * 0.25);
    p.add(Shape::convex_polygon(
        chassis_points(r, cut),
        bg,
        Stroke::new(1., border),
    ));
    if r.width() > 150. && r.height() > 100. {
        let tick = blend(border, rgb(0x82d4f0), 0.50);
        hline(p, r.left() + cut, r.top(), 19., tick);
        hline(p, r.right() - cut - 19., r.bottom() - 1., 19., tick);
    }
}

fn panel_radius(skin: Skin) -> f32 {
    match skin {
        Skin::Studio => 14.,
        Skin::Cascade => 12.,
        Skin::Night => 4.,
        Skin::Winamp | Skin::Expanse => 0.,
    }
}

pub(super) fn panel_focus(p: &Painter, r: Rect, stroke: Stroke) {
    let skin = palette(p.ctx()).id;
    if skin == Skin::Expanse {
        p.add(Shape::closed_line(
            chassis_points(r.shrink(1.5), 6.),
            stroke,
        ));
    } else {
        p.rect_stroke(
            r.shrink(1.),
            (panel_radius(skin) - 1.).max(0.),
            stroke,
            StrokeKind::Inside,
        );
    }
}

pub fn panel(p: &Painter, r: Rect, border: Color32, bg: Color32) {
    if !r.is_positive() {
        return;
    }
    let pal = palette(p.ctx());
    match pal.id {
        Skin::Night => night_panel(p, r, border, bg),
        Skin::Expanse => chassis(p, r, border, bg),
        Skin::Winamp => {
            fill(p, r, rgb(0x090910));
            bevel(p, r.shrink(1.), border, bg, false);
            fill(p, r.shrink(3.), bg);
            if r.height() > 100. {
                // Ridged title band, with room below for real panel labels.
                let stripe = r.shrink(5.).with_max_y(r.top() + 8.);
                gradient(p, stripe, rgb(0xa59b81), rgb(0x5f594e));
                hline(
                    p,
                    stripe.left(),
                    stripe.center().y,
                    stripe.width(),
                    rgb(0x292939),
                );
            }
        }
        Skin::Cascade | Skin::Studio => {
            let radius = panel_radius(pal.id);
            if pal.id == Skin::Cascade {
                p.rect_filled(
                    r.translate(vec2(0., 1.5)),
                    radius,
                    Color32::from_black_alpha(10),
                );
            }
            p.rect(r, radius, bg, Stroke::new(1., border), StrokeKind::Inside);
        }
    }
}

pub fn field(p: &Painter, r: Rect, border: Color32, bg: Color32) {
    if !r.is_positive() {
        return;
    }
    let pal = palette(p.ctx());
    match pal.id {
        Skin::Night => {
            step_fill(p, r, 2.0, border);
            step_fill(p, r.shrink(1.0), 2.0, bg);
        }
        Skin::Expanse => {
            p.rect(r, 0., bg, Stroke::new(1., border), StrokeKind::Inside);
        }
        Skin::Winamp => {
            let recessed = bg == pal.inset || bg == pal.active_bg || bg == pal.alt_bg;
            bevel(p, r, border, bg, recessed);
        }
        Skin::Cascade | Skin::Studio => {
            p.rect(r, 7., bg, Stroke::new(1., border), StrokeKind::Inside);
        }
    }
}
pub fn left(p: &Painter, x: f32, y: f32, t: impl ToString, f: FontId, c: Color32) -> Rect {
    p.text(pos2(x, y), Align2::LEFT_CENTER, t, f, c)
}
pub fn right(p: &Painter, x: f32, y: f32, t: impl ToString, f: FontId, c: Color32) -> Rect {
    p.text(pos2(x, y), Align2::RIGHT_CENTER, t, f, c)
}
pub fn center(p: &Painter, x: f32, y: f32, t: impl ToString, f: FontId, c: Color32) -> Rect {
    p.text(pos2(x, y), Align2::CENTER_CENTER, t, f, c)
}

pub fn fit(p: &Painter, r: Rect, text: &str, f: FontId, c: Color32, align_right: bool) {
    if r.width() < 5.0 {
        return;
    }
    let mut job = epaint::text::LayoutJob::simple_singleline(text.to_owned(), f, c);
    job.wrap.max_width = r.width();
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = p.layout_job(job);
    let x = if align_right {
        r.right() - galley.size().x
    } else {
        r.left()
    };
    let pos = pos2(x, r.center().y - galley.size().y * 0.5);
    // Reuse the surrounding scissor and batch when the text already fits.
    if galley.elided || galley.size().x > r.width() || galley.size().y > r.height() {
        p.with_clip_rect(r).galley(pos, galley, c);
    } else {
        p.galley(pos, galley, c);
    }
}

pub fn click(ui: &Ui, r: Rect, id: impl std::hash::Hash + std::fmt::Debug) -> Response {
    let response = ui
        .interact(r, ui.scope_id().with(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    if response.has_focus() {
        let pal = palette(ui.ctx());
        ui.painter().rect_stroke(
            r.expand(1.0),
            2.0,
            Stroke::new(1.5, pal.accent),
            StrokeKind::Outside,
        );
    }
    response
}

pub fn button(ui: &Ui, r: Rect, id: &str, icon: Glyph, active: bool, hint: &str) -> bool {
    let pal = palette(ui.ctx());
    let response = click(ui, r, id);
    let hovered = response.hovered() || response.has_focus();
    let fg = if pal.id == Skin::Winamp && !active {
        // The raised steel face and its ink belong together. A custom
        // inset can be as light as the steel, or even the exact same color.
        let steel = if hovered {
            rgb(0xdadfed)
        } else {
            rgb(0xb5b8c9)
        };
        bevel(ui.painter(), r, rgb(0xdfe3ee), steel, false);
        rgb(0x080b10)
    } else {
        let (fg, bg, edge) = if active {
            (pal.accent, pal.active_bg, pal.active_edge)
        } else if hovered {
            (pal.bright, pal.edge, pal.readout_edge)
        } else {
            (pal.text, pal.raised, pal.edge)
        };
        field(ui.painter(), r, edge, bg);
        fg
    };
    icon.paint(ui.painter(), r.center(), 16.0, fg);
    response.on_hover_text(hint).clicked()
}

pub fn choice(ui: &Ui, r: Rect, id: &str, text: &str, selected: bool) -> bool {
    let pal = palette(ui.ctx());
    let response = click(ui, r, (id, text));
    let hot = response.hovered() || response.has_focus();
    let p = ui.painter();
    if selected {
        field(p, r, pal.active_edge, pal.active_bg);
    } else if hot {
        field(p, r, pal.edge, pal.raised);
    }
    center(
        p,
        r.center().x,
        r.center().y,
        text,
        mono(13.0),
        if selected {
            pal.accent
        } else if hot {
            pal.bright
        } else {
            pal.muted
        },
    );
    response.clicked()
}

pub fn segmented(p: &Painter, r: Rect, pct: f32, c: Color32, pitch: f32) {
    let pal = palette(p.ctx());
    if pal.id.light() {
        let radius = r.height() * 0.5;
        p.rect_filled(r, radius, pal.line);
        let width = r.width() * pct.clamp(0., 100.) * 0.01;
        if width > 0. {
            p.rect_filled(r.with_max_x(r.left() + width), radius, c);
        }
        return;
    }
    let n = (r.width() / pitch).round().max(1.0) as usize;
    let end = pct.clamp(0.0, 100.0) * 0.01 * n as f32;
    let mut mesh = Mesh::default();
    mesh.reserve_vertices(n * 8);
    mesh.reserve_triangles(n * 4);
    let shade = blend(pal.panel, c, 0.67);
    let ppp = p.pixels_per_point();
    let snap = |v: f32| (v * ppp).round() / ppp;
    for i in 0..n {
        let x = |j: usize| (r.left() + r.width() * j as f32 / n as f32).round();
        let gap = if pitch >= 7.0 { 2.0 } else { 1.0 };
        let bar = rect(x(i), r.top(), x(i + 1) - x(i) - gap, r.height());
        let fraction = (end - i as f32).clamp(0.0, 1.0);
        let bar = Rect::from_min_max(
            pos2(snap(bar.left()), snap(bar.top())),
            pos2(snap(bar.right()), snap(bar.bottom())),
        );
        if !bar.is_positive() {
            continue;
        }
        let lit = blend(shade, c, i as f32 / n as f32);
        mesh.add_colored_rect(bar, blend(pal.line, lit, fraction));
        if r.height() >= 8.0 && fraction > 0.0 {
            let edge = bar.with_max_y(snap(bar.top() + 1.));
            mesh.add_colored_rect(
                edge,
                blend(pal.line, blend(lit, pal.bright, 0.42), fraction),
            );
        }
    }
    p.add(mesh);
}

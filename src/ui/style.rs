use super::glyph::Glyph;
use eframe::egui::{self, *};

pub const BASE: Color32 = rgb(0x090e1a);
pub const SKY: Color32 = rgb(0x0c1221);
pub const PANEL: Color32 = rgb(0x111a2c);
pub const RAISED: Color32 = rgb(0x19253b);
pub const INSET: Color32 = rgb(0x0c1424);
pub const EDGE: Color32 = rgb(0x2c405b);
pub const READOUT_EDGE: Color32 = rgb(0x415875);
pub const LINE: Color32 = rgb(0x213049);
pub const BRIGHT: Color32 = rgb(0xeff6ff);
pub const INK: Color32 = rgb(0xd5e1f2);
pub const MUTED: Color32 = rgb(0x97aac4);
pub const DIM: Color32 = rgb(0x778ca9);
pub const MINT: Color32 = rgb(0x59efb4);
pub const VIOLET: Color32 = rgb(0xba98ff);
pub const BLUE: Color32 = rgb(0x6aaaff);
pub const GOLD: Color32 = rgb(0xffca66);
pub const CYAN: Color32 = rgb(0x50e1ee);
pub const CORAL: Color32 = rgb(0xff8e74);
pub const PINK: Color32 = rgb(0xf48aba);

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
pub fn pixel(size: f32) -> FontId {
    FontId::new(size, pixel_family())
}
pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}
pub fn sans(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn configure(ctx: &egui::Context) {
    // The chart labels, palette and pixel art all assume dark surfaces.
    // Choose the theme before customizing it, including on light desktops.
    ctx.set_theme(Theme::Dark);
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
    let mut visuals = Visuals::dark();
    visuals.window_fill = RAISED;
    visuals.panel_fill = BASE;
    visuals.faint_bg_color = LINE;
    visuals.extreme_bg_color = INSET;
    visuals.window_stroke = Stroke::new(1.0, EDGE);
    visuals.window_corner_radius = CornerRadius::same(3);
    visuals.menu_corner_radius = CornerRadius::same(3);
    visuals.override_text_color = Some(INK);
    visuals.weak_text_color = Some(DIM);
    visuals.selection.bg_fill = rgb(0x234f63);
    visuals.selection.stroke = Stroke::new(1.5, MINT);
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

// A one-pixel stepped bevel keeps panel edges crisp at fractional DPI scales.
pub fn panel(p: &Painter, r: Rect, border: Color32, bg: Color32) {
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
pub fn field(p: &Painter, r: Rect, border: Color32, bg: Color32) {
    step_fill(p, r, 2.0, border);
    step_fill(p, r.shrink(1.0), 2.0, bg);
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
        ui.painter().rect_stroke(
            r.expand(1.0),
            2.0,
            Stroke::new(1.5, MINT),
            StrokeKind::Outside,
        );
    }
    response
}

pub fn button(ui: &Ui, r: Rect, id: &str, icon: Glyph, active: bool, hint: &str) -> bool {
    let response = click(ui, r, id);
    let hovered = response.hovered() || response.has_focus();
    let (fg, bg, edge) = if active {
        (MINT, rgb(0x153438), rgb(0x317063))
    } else if hovered {
        (BRIGHT, EDGE, rgb(0x48637e))
    } else {
        (INK, RAISED, EDGE)
    };
    field(ui.painter(), r, edge, bg);
    icon.paint(ui.painter(), r.center(), 16.0, fg);
    response.on_hover_text(hint).clicked()
}

pub fn choice(ui: &Ui, r: Rect, id: &str, text: &str, selected: bool) -> bool {
    let response = click(ui, r, (id, text));
    let hot = response.hovered() || response.has_focus();
    let p = ui.painter();
    if selected {
        field(p, r, rgb(0x317869), rgb(0x163a3a));
    } else if hot {
        field(p, r, EDGE, RAISED);
    }
    center(
        p,
        r.center().x,
        r.center().y,
        text,
        mono(13.0),
        if selected {
            MINT
        } else if hot {
            BRIGHT
        } else {
            MUTED
        },
    );
    response.clicked()
}

pub fn segmented(p: &Painter, r: Rect, pct: f32, c: Color32, pitch: f32) {
    let n = (r.width() / pitch).round().max(1.0) as usize;
    let end = pct.clamp(0.0, 100.0) * 0.01 * n as f32;
    let mut mesh = Mesh::default();
    mesh.reserve_vertices(n * 8);
    mesh.reserve_triangles(n * 4);
    let shade = blend(PANEL, c, 0.67);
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
        mesh.add_colored_rect(bar, blend(LINE, lit, fraction));
        if r.height() >= 8.0 && fraction > 0.0 {
            let edge = bar.with_max_y(snap(bar.top() + 1.));
            mesh.add_colored_rect(edge, blend(LINE, blend(lit, BRIGHT, 0.42), fraction));
        }
    }
    p.add(mesh);
}

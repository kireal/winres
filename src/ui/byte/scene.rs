//! All guides share the original 160 × 56 desk coordinates.
use super::{Duration, Persona, Report, Skin, click, hline, palette, rgb};
use crate::ui::theme::{Design, pack::preset};
use eframe::egui::*;

const CREAM: u32 = 0xfff0ba;
const GOLD: u32 = 0xffdc7f;
const PINK: u32 = 0xff859b;
const MINT: u32 = 0x71ffda;
const ICE: u32 = 0xd1deff;

pub(super) struct Scene {
    portraits: [std::cell::OnceCell<TextureHandle>; Skin::ALL.len()],
    next_blink: f64,
    blinking: bool,
    entered: Option<f64>,
    heart: Option<f64>,
}

// Center the face without squeezing the 160 × 56 scene into a square.
// All insets share the guide's first frame and lazy texture cache.
fn portrait_uv(r: Rect) -> Rect {
    let width = (r.aspect_ratio() * 56. / 160.).min(1.);
    Rect::from_center_size(pos2(0.5, 0.1), vec2(width, 0.2))
}

impl super::Byte {
    pub(in crate::ui) fn preview(&self, p: &Painter, r: Rect, theme: &Design) {
        let (texture, uv) = self.scene.portrait(p.ctx(), theme, r);
        p.image(texture, r, uv, Color32::WHITE);
    }

    pub(in crate::ui) fn avatar(&self, p: &Painter, r: Rect) {
        let theme = palette(p.ctx());
        let (texture, uv) = self.scene.portrait(p.ctx(), &theme, r);
        let radius = if theme.id.light() { 9. } else { 2. };
        p.add(epaint::RectShape::filled(r, radius, Color32::WHITE).with_texture(texture, uv));
    }
}

impl Scene {
    pub(super) fn new(ctx: &Context) -> Self {
        Self {
            portraits: Default::default(),
            next_blink: ctx.input(|i| i.time) + 28.,
            blinking: false,
            entered: None,
            heart: None,
        }
    }

    fn texture(&self, ctx: &Context, skin: Skin) -> TextureId {
        self.portraits[skin as usize]
            .get_or_init(|| {
                let sampling = if matches!(skin, Skin::Night | Skin::Winamp) {
                    TextureOptions::NEAREST
                } else {
                    TextureOptions::LINEAR
                };
                preset(skin)
                    .design
                    .portrait
                    .as_ref()
                    .expect("preset portrait")
                    .upload(ctx, skin.guide().name(), sampling)
            })
            .id()
    }

    fn portrait(&self, ctx: &Context, theme: &Design, r: Rect) -> (TextureId, Rect) {
        if let Some(art) = &theme.portrait {
            return (art.texture(ctx), art.uv(r.aspect_ratio(), 0));
        }
        (self.texture(ctx, theme.guide.skin), portrait_uv(r))
    }

    fn paint(&self, p: &Painter, r: Rect, skin: Skin, pose: usize) {
        let v = pose as f32 * 0.2;
        let uv = Rect::from_min_max(pos2(0., v), pos2(1., v + 0.2));
        p.image(self.texture(p.ctx(), skin), r, uv, Color32::WHITE);
    }

    // Start blinks on an existing frame, even at a five-second sample interval.
    fn blink(&mut self, ctx: &Context, now: f64) -> bool {
        if now >= self.next_blink {
            self.blinking = !self.blinking;
            self.next_blink = now + if self.blinking { 0.115 } else { 31.0 };
        }
        if self.blinking {
            ctx.request_repaint_after(Duration::from_secs_f64(self.next_blink - now));
        }
        self.blinking
    }

    pub(super) fn show(
        &mut self,
        ui: &Ui,
        r: Rect,
        pose: usize,
        report: &Report,
        motion: bool,
        paused: bool,
    ) -> bool {
        let picture = click(ui, r, "cycle-byte");
        let pal = palette(ui.ctx());
        picture.widget_info(|| {
            WidgetInfo::labeled(Role::Button, true, format!("Greet {}", pal.guide.name()))
        });
        if !ui.is_visible() {
            return picture.clicked();
        }
        let p = ui.painter();
        let (now, pointer) = ui.input(|i| (i.time, i.pointer.hover_pos()));
        let active = motion && !paused && pal.reactive_guide();
        let pointer = pointer.filter(|pos| {
            active
                && ui.ctx().content_rect().contains(*pos)
                && ui.ctx().layer_id_at(*pos) == Some(ui.layer_id())
        });
        let local = pointer.map(|pt| (pt - r.min) / r.size() * vec2(160., 56.));
        let hover = local.filter(|_| picture.hovered());
        if hover.is_some() {
            self.entered.get_or_insert(now);
        } else {
            self.entered = None;
        }
        if !active {
            self.heart = None;
            self.next_blink = now + 28.;
            self.blinking = false;
        } else if picture.clicked() {
            self.heart = Some(now);
        }
        self.heart = self.heart.filter(|&t| now - t < 0.84);
        let heart = self.heart.map(|t| now - t);
        let comet = self.entered.map(|t| now - t).filter(|&t| t < 0.60);
        let pose = if paused {
            4
        } else if !active {
            0
        } else if heart.is_some()
            || hover.is_some_and(|pt| (48.0..117.).contains(&pt.x) && pt.y < 44.)
        {
            1
        } else if self.blink(ui.ctx(), now) {
            4
        } else {
            pose
        };
        let skin = pal.guide.skin;
        if let Some(art) = &pal.portrait {
            p.image(
                art.texture(p.ctx()),
                r,
                art.uv(r.aspect_ratio(), pose),
                Color32::WHITE,
            );
        } else {
            self.paint(p, r, skin, pose);
        }
        if active && pal.portrait.is_none() {
            let mut art = Pixels::new(r);
            let tick = (now * 2.6) as i32;
            if skin == Skin::Night {
                art.desk(report, tick, hover);
                if let (Some(cursor), Some(local)) = (pointer, local) {
                    art.look(pose, local);
                    let screen = ui.ctx().content_rect();
                    art.ship((cursor - screen.min) / screen.size());
                }
                if let Some(t) = comet {
                    let x = 143 - (t * 28.) as i32;
                    let y = 3 + (t * 13.) as i32;
                    art.bar(x + 5, y - 2, 3, 1, 0xa686df);
                    art.bar(x + 2, y - 1, 4, 1, 0xffa9b3);
                    art.spark(x, y, GOLD);
                }
                if let Some(t) = heart {
                    // Curve around the crescent moon and Byte's right ear.
                    let x = 114 - (t * 9.).round() as i32;
                    let y = 18 - (t * 14.) as i32;
                    art.heart(x, y);
                    art.spark(122, y + 4, MINT);
                    art.spark(x - 5, y - 5, GOLD);
                }
            } else {
                art.reactions(skin.voice(), tick, hover, heart);
            }
            if (skin == Skin::Night && comet.is_some()) || heart.is_some() {
                ui.ctx().request_repaint_after(Duration::from_millis(65));
            }
            p.with_clip_rect(r).add(art.mesh);
        }
        let edge = pal.edge;
        hline(p, r.left(), r.top(), r.width(), edge);
        hline(p, r.left(), r.bottom(), r.width(), edge);
        picture.clicked()
    }
}

// One untextured mesh per portrait. Nearest-neighbour sprite edges and
// overlay texel boundaries coincide, including at fractional display scales.
struct Pixels {
    mesh: Mesh,
    origin: Pos2,
    scale: Vec2,
}

impl Pixels {
    fn new(r: Rect) -> Self {
        let mut mesh = Mesh::default();
        mesh.reserve_vertices(160);
        mesh.reserve_triangles(80);
        Self {
            mesh,
            origin: r.min,
            scale: r.size() / vec2(160., 56.),
        }
    }

    fn bar(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let at = |x: i32, y: i32| self.origin + self.scale * vec2(x as f32, y as f32);
        self.mesh
            .add_colored_rect(Rect::from_min_max(at(x, y), at(x + w, y + h)), rgb(color));
    }

    fn dot(&mut self, x: i32, y: i32, color: u32) {
        self.bar(x, y, 1, 1, color);
    }

    // Only use existing sampling frames for idle motion. The brief greeting
    // is the only part of these scenes that needs extra repaints.
    fn reactions(&mut self, guide: Persona, tick: i32, hover: Option<Vec2>, heart: Option<f64>) {
        let turn = tick as f32 * 0.64;
        let (x, y, dx) = match guide {
            Persona::Vega => {
                // The blip on the port orbital plot tracks the pointer.
                let angle = hover.map_or(turn, |pt| (pt.y - 36.).atan2(pt.x - 22.));
                let x = 22 + (10. * angle.cos()) as i32;
                let y = 36 + (4.5 * angle.sin()) as i32;
                self.bar(x - 1, y - 1, 2, 2, 0xf1ffff);
                if tick.rem_euclid(3) == 0 {
                    self.spark(62, 4, 0xffac62);
                }
                if hover.is_some() {
                    self.spark(30, 9, ICE);
                    self.spark(135, 20, 0x62e7ff);
                }
                (45, 13, 9)
            }
            Persona::Riff => {
                // Reflected light sweeps the two grooves in opposite directions.
                for (x, d) in [(32, -1), (128, 1)] {
                    self.bar(
                        x + d * (11. * turn.cos()) as i32,
                        45 + (3. * turn.sin()) as i32,
                        2,
                        1,
                        ICE,
                    );
                }
                if let Some(pt) = hover {
                    let x = 33 + (pt.x / 24.) as i32;
                    self.bar(x, 9, 3, 2, GOLD);
                    self.bar(x + 2, 4, 1, 6, GOLD);
                    self.bar(x + 3, 5, 2, 1, GOLD);
                    self.spark(29, 6, MINT);
                }
                (122, 11, 3)
            }
            Persona::Skye => {
                // Sunlight catches the lake. A monarch follows the cursor
                // on the same side of the perch, clear of Skye's face.
                let phase = tick.rem_euclid(17);
                self.bar(35 + phase, 38, 3, 1, 0xd0fbff);
                self.bar(136 - phase, 43, 4, 1, 0xf3ffff);
                if tick.rem_euclid(3) == 0 {
                    self.spark(123 + phase, 36, 0xfff2b0);
                }
                if let Some(pt) = hover {
                    let x = if pt.x < 80. {
                        9. + pt.x * 0.54
                    } else {
                        105. + (pt.x - 80.) * 0.55
                    };
                    let x = x.round() as i32;
                    let y = (7. + pt.y * 0.56 + turn.sin() * 2.).round() as i32;
                    let w = 2 + tick.rem_euclid(2);
                    for dir in [-1, 1] {
                        let side = if dir < 0 { x - w } else { x + 1 };
                        self.bar(side, y - 2, w, 3, 0xfa7929);
                        self.dot(x + w * dir, y - 2, 0x273445);
                        self.dot(x + dir, y + 1, 0xffbc43);
                    }
                    self.bar(x, y - 1, 1, 3, 0x273445);
                }
                (109, 14, 5)
            }
            Persona::Quill => {
                // Glint on the brass lamp and a moving tab in the notebook.
                let n = hover.map_or(0, |pt| ((pt.x / 160.) * 10.) as i32);
                self.bar(87 + n, 49, 2, 4, 0x5a60df);
                if tick.rem_euclid(5) == 0 {
                    self.spark(124, 16, 0xfff4b0);
                }
                if hover.is_some() {
                    self.spark(98, 9, 0xffec91);
                    self.spark(57, 20, 0xffffff);
                }
                (49, 10, 7)
            }
            Persona::Byte => return,
        };
        if let Some(t) = heart {
            let t = t as f32 / 0.84;
            let x = x - (t * dx as f32).round() as i32;
            let y = y - (t * (y - 5) as f32).round() as i32;
            self.heart(x, y);
            self.spark(x - 7, y + 1, CREAM);
        }
    }

    fn spark(&mut self, x: i32, y: i32, color: u32) {
        self.bar(x - 1, y, 3, 1, color);
        self.bar(x, y - 2, 1, 5, color);
        self.dot(x, y, 0xffffff);
    }

    fn heart(&mut self, x: i32, y: i32) {
        for dx in [-3, 1] {
            self.bar(x + dx, y - 3, 3, 1, PINK);
        }
        for (dy, radius) in [4, 4, 4, 3, 2, 1, 0].into_iter().enumerate() {
            self.bar(
                x - radius,
                y + dy as i32 - 2,
                2 * radius + 1,
                1,
                if dy > 3 { 0xd45169 } else { PINK },
            );
        }
        self.bar(x - 3, y - 2, 2, 1, CREAM);
        self.dot(x - 3, y - 1, CREAM);
    }

    fn pixel(pose: usize, x: i32, y: i32) -> u32 {
        let i = (pose * 160 * 56 + (y * 160 + x) as usize) * 4;
        let pixels = preset(Skin::Night)
            .design
            .portrait
            .as_ref()
            .expect("Byte portrait")
            .pixels();
        u32::from_be_bytes([0, pixels[i], pixels[i + 1], pixels[i + 2]])
    }

    /// Slide only the lit glass pixels on each scanline. The eyes, including
    /// glints and shadows, come straight from the original pose in lookout.rs.
    fn look(&mut self, pose: usize, cursor: Vec2) {
        let (cx, base, rows) = match pose {
            0 => (80, 10, 10..18),
            1 => (81, 9, 10..15),
            2 => (78, 12, 11..18),
            3 => (80, 8, 8..18),
            _ => return,
        };
        let dx = ((cursor.x - 80.) / 33.).round().clamp(-3., 3.) as i32;
        let dy = -i32::from(cursor.y < 30.) - i32::from(cursor.y < 12. && pose != 3);
        if dx == 0 && dy == 0 {
            return;
        }
        self.mesh.reserve_vertices(320);
        self.mesh.reserve_triangles(160);
        for y in rows {
            let y = base + y;
            let glass = Self::pixel(pose, cx, y);
            self.bar(cx - 14, y, 28, 1, glass);
            // Shift upwards or horizontally only, so later rows cannot
            // erase an earlier one and the cheeks remain in front.
            let mut x = cx - 14;
            while x < cx + 14 {
                let color = Self::pixel(pose, x, y);
                let start = x;
                x += 1;
                while x < cx + 14 && Self::pixel(pose, x, y) == color {
                    x += 1;
                }
                if color != glass {
                    self.bar(start + dx, y + dy, x - start, 1, color);
                }
            }
        }
    }

    // A tiny visitor follows the pointer across the window skyline.
    fn ship(&mut self, pointer: Vec2) {
        let x = 16 + (pointer.x * 26.).round() as i32;
        let y = 4 + (pointer.y * 4.).round() as i32;
        self.bar(x - 2, y - 2, 5, 2, 0x4b83cc);
        self.bar(x - 1, y - 3, 3, 2, MINT);
        self.dot(x - 1, y - 2, 0xffffff);
        self.bar(x - 4, y, 9, 1, ICE);
        self.bar(x - 5, y + 1, 11, 1, 0x807fe5);
        self.bar(x - 3, y + 2, 7, 1, 0x33275a);
        for i in [-3, 0, 3] {
            self.dot(x + i, y + 1, GOLD);
        }
        self.bar(x - 1, y + 3, 3, 1, PINK);
    }

    fn desk(&mut self, report: &Report, tick: i32, hover: Option<Vec2>) {
        // The two console LEDs respond to the selected window's mean load.
        for (x, load, light) in [(38, report.cpu, MINT), (143, report.gpu, PINK)] {
            let c = match load {
                None => 0x6574af,
                Some(v) if v >= 85. => 0xff6159,
                Some(v) if v >= 55. => GOLD,
                Some(_) => light,
            };
            self.bar(x - 1, 36, 2, 1, c);
        }
        // Twinkle on existing app repaints only.
        for (i, (x, y)) in [(13, 6), (98, 6), (133, 3), (61, 2)]
            .into_iter()
            .enumerate()
        {
            if (tick + i as i32 * 4).rem_euclid(17) < 2 {
                self.spark(x, y, 0xa7acf9);
            }
        }
        // Restore the monitor's original scanlines behind the steam.
        for y in 32..36 {
            self.bar(138, y, 6, 1, Self::pixel(0, 137, y));
        }
        for (i, x) in [139, 142].into_iter().enumerate() {
            for y in 0..4 {
                let k = (tick + y + i as i32 * 2).rem_euclid(6) as usize;
                self.dot(
                    x + [0, 1, 1, 0, -1, -1][k],
                    35 - y,
                    if k == 3 { ICE } else { 0x808ac5 },
                );
            }
        }
        let Some(cursor) = hover else { return };
        let (x, y) = (cursor.x as i32, cursor.y as i32);
        match (x, y) {
            (0..=21, 25..) => {
                for (x, y, petals) in [(11, 26, PINK), (18, 28, CREAM)] {
                    self.bar(x - 1, y - 2, 3, 5, petals);
                    self.bar(x - 2, y - 1, 5, 3, petals);
                    self.dot(x, y, 0xff925f);
                }
                self.spark(5, 22, GOLD);
            }
            (130.., 32..) => {
                self.heart(140, 26);
                self.spark(132, 29, CREAM);
            }
            (22..=45, 43..) => {
                let key = ((x - 27) / 4).clamp(0, 3);
                self.bar(28 + 4 * key, 45, 3, 2, CREAM);
                self.spark(29 + 4 * key, 41, GOLD);
            }
            (46..=129, 44..) => {
                let key = ((x - 50) / 4).clamp(5, 9);
                for (i, color) in [PINK, MINT, GOLD].into_iter().enumerate() {
                    self.bar(50 + key * 4 + i as i32, 49 - 2 * i as i32, 3, 1, color);
                }
                self.bar(68, 52, 22, 1, MINT);
            }
            (10..=44, 17..=39) | (117..=150, 17..=39) => {
                let col = (x - if x < 45 { 16 } else { 121 }).clamp(0, 23);
                self.bar(16 + col, 22, 1, if col > 3 { 11 } else { 6 }, CREAM);
                self.bar(121 + col, 22, 1, 11, ICE);
                self.bar(28 + (col / 6) * 4, 45, 3, 2, CREAM);
            }
            (48..=116, 8..) => {
                self.spark(112, 21, GOLD);
                self.spark(118, 15, MINT);
            }
            _ => self.spark(x.clamp(2, 157), y.clamp(3, 50), CREAM),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eyes_and_desk_effects_stay_inside_the_portrait() {
        let r = Rect::from_min_size(pos2(79.5, 4.), vec2(282., 99.));
        for point in [
            vec2(10., 35.),
            vec2(29., 46.),
            vec2(80., 25.),
            vec2(88., 48.),
            vec2(141., 42.),
            vec2(124., 27.),
            vec2(0., 0.),
            vec2(160., 56.),
        ] {
            for pose in 0..5 {
                let mut pixel = Pixels::new(r);
                pixel.desk(&Report::default(), 5, Some(point));
                pixel.ship(point / vec2(160., 56.));
                pixel.look(pose, point);
                assert!(pixel.mesh.is_valid());
                assert!(pixel.mesh.vertices.iter().all(|v| r.contains(v.pos)));
            }
        }
    }

    #[test]
    fn picture_keeps_its_click_and_reactions_settle() {
        for skin in Skin::ALL {
            check_scene(skin);
        }
    }

    fn check_scene(skin: Skin) {
        let ctx = Context::default();
        skin.install(&ctx);
        let mut scene = Scene::new(&ctx);
        let picture = Rect::from_min_size(pos2(180., 30.), vec2(320., 112.));
        let at = picture.center();
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let mut draw = |time, events, motion, paused| {
            let mut clicked = false;
            let raw = RawInput {
                time: Some(time),
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600., 230.))),
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                clicked |= scene.show(ui, picture, 2, &Report::default(), motion, paused);
            });
            output.textures_delta.clear();
            let mut pose = None;
            let mut pixels = 0;
            for s in &output.shapes {
                if let Shape::Mesh(mesh) = &s.shape {
                    if mesh.texture_id == scene.texture(&ctx, skin) {
                        pose = Some((mesh.vertices[0].uv.y * 5.).round() as usize);
                    } else if s.clip_rect == picture {
                        pixels += mesh.vertices.len();
                    }
                }
            }
            (pose.unwrap(), pixels, clicked, scene.heart.is_some())
        };
        let idle = draw(0., vec![], true, false);
        let enter = draw(0.1, vec![Event::PointerMoved(at)], true, false);
        assert_eq!(enter.0, 1);
        assert!(enter.1 > idle.1);
        draw(0.2, vec![button(true)], true, false);
        let click = draw(0.3, vec![button(false)], true, false);
        assert!(click.2 && click.3 && click.1 > enter.1);
        let settled = draw(2.4, vec![Event::PointerGone], true, false);
        assert_eq!(settled.0, idle.0);
        assert!(!settled.3 && settled.1 < enter.1);
        assert_eq!(
            draw(2.5, vec![Event::PointerMoved(at)], false, false),
            (0, 0, false, false)
        );
        assert_eq!(draw(2.6, vec![], true, true), (4, 0, false, false));
    }
}

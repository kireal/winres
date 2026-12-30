//! Original Cascade pixel art. Generate the three PNGs as an offline step.
//! cargo run --locked --example paint_cascade -- path/to/empty-folder
use std::{
    env,
    fs::{self, File},
    path::Path,
};
type Point = (i32, i32);
struct Canvas {
    width: i32,
    height: i32,
    pixels: Vec<u32>,
}
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let c = |shift: u32| {
        (((a >> shift) & 255) as f32 * (1. - t) + ((b >> shift) & 255) as f32 * t).round() as u32
    };
    c(16) << 16 | c(8) << 8 | c(0)
}
struct Dice(u32);
impl Dice {
    fn n(&mut self, n: i32) -> i32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        ((self.0 >> 8) % (n as u32)) as i32
    }
}
impl Canvas {
    fn new(w: i32, h: i32) -> Self {
        Self {
            width: w,
            height: h,
            pixels: vec![0; (w * h) as usize],
        }
    }
    fn dot(&mut self, x: i32, y: i32, c: u32) {
        if x >= 0 && x < self.width && y >= 0 && y < self.height {
            self.pixels[(y * self.width + x) as usize] = c
        }
    }
    fn bar(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        for row in y.max(0)..(y + h).min(self.height) {
            for i in x.max(0)..(x + w).min(self.width) {
                self.dot(i, row, c)
            }
        }
    }
    fn line(&mut self, (x, y): Point, (a, b): Point, c: u32) {
        let n = (a - x).abs().max((b - y).abs()).max(1);
        for i in 0..=n {
            self.dot(
                x + ((a - x) as f32 * i as f32 / n as f32).round() as i32,
                y + ((b - y) as f32 * i as f32 / n as f32).round() as i32,
                c,
            );
        }
    }
    fn oval(&mut self, x: i32, y: i32, rx: i32, ry: i32, c: u32) {
        for j in -ry..=ry {
            let dx =
                ((rx as f32 + 0.34) * (1. - (j as f32 / (ry as f32 + 0.4)).powi(2)).sqrt()) as i32;
            self.bar(x - dx, y + j, 2 * dx + 1, 1, c)
        }
    }
    fn poly(&mut self, points: &[Point], c: u32) {
        let (mut lo, mut hi) = (self.height, 0);
        for &(_, y) in points {
            lo = lo.min(y);
            hi = hi.max(y)
        }
        for y in lo..=hi {
            let mut xs = vec![];
            for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
                if (a.1 > y) != (b.1 > y) {
                    xs.push(
                        a.0 + ((b.0 - a.0) as f32 * (y - a.1) as f32 / (b.1 - a.1) as f32).round()
                            as i32,
                    );
                }
            }
            xs.sort_unstable();
            for p in xs.as_chunks::<2>().0 {
                self.bar(p[0], y, p[1] - p[0] + 1, 1, c);
            }
        }
    }
    fn save(&self, path: &Path, scale: i32) {
        let mut bytes = Vec::with_capacity((self.width * self.height * scale * scale * 4) as usize);
        for row in self.pixels.chunks_exact(self.width as usize) {
            for _ in 0..scale {
                for &p in row {
                    for _ in 0..scale {
                        bytes.extend_from_slice(&[
                            (p >> 16) as u8,
                            (p >> 8) as u8,
                            p as u8,
                            if p == 0 { 0 } else { 255 },
                        ]);
                    }
                }
            }
        }
        let mut file = png::Encoder::new(
            File::create_new(path).unwrap(),
            (self.width * scale) as u32,
            (self.height * scale) as u32,
        );
        file.set_color(png::ColorType::Rgba);
        file.set_depth(png::BitDepth::Eight);
        file.write_header()
            .unwrap()
            .write_image_data(&bytes)
            .unwrap();
    }
    fn pine(&mut self, x: i32, bottom: i32, h: i32, dark: u32, light: u32, d: &mut Dice) {
        let top = bottom - h;
        self.bar(x, top, 1, h + 1, dark);
        for j in 1..h * 9 / 10 {
            let w = (j * 2 / 9 + 1) * (6 + (j % (h / 7 + 2)) * 6 / (h / 7 + 2)) / 10;
            let l = w + d.n(2);
            let r = w + d.n(2);
            self.bar(x - l, top + j, l + r + 1, 1, dark);
            if d.n(3) > 0 {
                self.bar(x - l, top + j, (l * 3 / 4).max(1), 1, light);
            }
        }
    }
    fn peak(&mut self, x: i32, base: i32, h: i32, sun_left: bool) {
        let mut d = Dice(31);
        let transform = |p: &[(i32, i32)]| {
            p.iter()
                .map(|&(u, v)| {
                    (
                        x + u * h * (if sun_left { 1 } else { -1 }) / 36,
                        base + (v - 36) * h / 36,
                    )
                })
                .collect::<Vec<_>>()
        };
        let mut facet = |p: &[Point], c| self.poly(&transform(p), c);
        facet(
            &[
                (-93, 37),
                (-64, 29),
                (-54, 24),
                (-49, 25),
                (-38, 20),
                (-32, 18),
                (-26, 17),
                (-23, 13),
                (-17, 11),
                (-9, 3),
                (-6, 4),
                (-2, 0),
                (5, 1),
                (12, 8),
                (17, 8),
                (22, 14),
                (32, 18),
                (42, 20),
                (53, 28),
                (71, 31),
                (76, 34),
                (91, 37),
            ],
            0x5989be,
        );
        facet(
            &[
                (-86, 36),
                (-63, 29),
                (-54, 24),
                (-48, 27),
                (-22, 16),
                (-12, 14),
                (-37, 29),
                (-24, 28),
                (-9, 22),
                (-12, 32),
                (1, 36),
            ],
            0xb2dceb,
        );
        facet(
            &[
                (-26, 36),
                (-13, 23),
                (-9, 23),
                (2, 8),
                (0, 17),
                (8, 12),
                (1, 29),
                (19, 20),
                (4, 36),
            ],
            0x82bbdd,
        );
        facet(
            &[
                (-44, 24),
                (-30, 18),
                (-26, 17),
                (-23, 13),
                (-17, 11),
                (-9, 3),
                (-6, 4),
                (-2, 0),
                (5, 1),
                (10, 7),
                (17, 8),
                (22, 14),
                (32, 18),
                (42, 20),
                (49, 25),
                (28, 19),
                (30, 22),
                (17, 17),
                (17, 20),
                (8, 14),
                (5, 16),
                (5, 10),
                (-6, 16),
                (-13, 15),
                (-16, 21),
                (-24, 19),
            ],
            0xd4eaff,
        );
        facet(
            &[
                (-40, 23),
                (-27, 17),
                (-17, 11),
                (-9, 3),
                (-6, 4),
                (-2, 0),
                (5, 1),
                (1, 5),
                (3, 7),
                (-4, 8),
                (-7, 12),
                (-3, 11),
                (-13, 19),
                (-12, 15),
                (-23, 20),
                (-18, 15),
            ],
            0xfff9e8,
        );
        facet(&[(-34, 25), (-14, 13), (-21, 19), (-19, 20)], 0xfffcf3);
        facet(
            &[(3, 4), (11, 8), (8, 9), (20, 18), (11, 14), (11, 16)],
            0x8ebae4,
        );
        facet(&[(8, 12), (15, 16), (11, 15), (17, 22)], 0x426ea3);
        facet(
            &[(20, 20), (46, 26), (31, 26), (42, 30), (18, 25), (24, 24)],
            0x96c9eb,
        );
        facet(&[(-25, 26), (-9, 18), (-16, 23), (-12, 23)], 0xe2f8ff);
        facet(&[(-9, 25), (0, 14), (-2, 22)], 0xf7fdff);
        facet(
            &[
                (-66, 36),
                (-36, 30),
                (-31, 34),
                (-7, 29),
                (8, 31),
                (18, 29),
                (46, 31),
                (64, 37),
            ],
            0x71a8d0,
        );
        for _ in 0..25 {
            let j = d.n(12) + h * 5 / 9;
            self.bar(x + d.n(h * 2) - h, base - h + j, 1 + d.n(4), 1, 0xceeafa)
        }
    }

    fn lake(&mut self, header: bool) {
        let mut d = Dice(6941);
        let w = self.width;
        let h = self.height;
        let horizon = if header { 42 } else { 50 };
        let peak = if header { w / 2 - 10 } else { 70 };
        let sun = if header { peak + 73 } else { 179 };
        // Bands of reflected light, high cirrus and a sunlit bank of cloud.
        for y in 0..=horizon {
            for x in 0..w {
                let t = (y / 2 * 2) as f32 / horizon as f32;
                let sky = mix(0x55acfa, 0xe7faff, (t * 1.42).min(1.));
                let u = (1. - ((x - sun) as f32 / 100.).abs()).max(0.);
                self.dot(x, y, mix(sky, 0xffe39a, u * u * (0.24 + 0.7 * t)));
            }
        }
        for z in [
            (21, 0xffedc5),
            (16, 0xffeaad),
            (12, 0xfff6bd),
            (9, 0xfffdef),
        ] {
            let (r, c) = z;
            if r < 16 {
                self.oval(sun, 23, r, r, c)
            } else {
                for y in -r..=r {
                    for x in -r..=r {
                        if x * x + y * y <= r * r {
                            let ix = ((y + 23) * w + x + sun) as usize;
                            self.pixels[ix] = mix(self.pixels[ix], c, 0.23);
                        }
                    }
                }
            }
        }
        for _ in 0..w / 14 {
            let x = d.n(w);
            let y = d.n(19) + 6;
            self.bar(x, y, 3 + d.n(14), 1, 0xdff6ff);
        }
        for _ in 0..w / 37 {
            let x = d.n(w);
            let y = 10 + d.n(19);
            if (x - peak).abs() < 36 || (x - sun).abs() < 18 {
                continue;
            }
            for (u, r) in [(-12, 5), (-8, 8), (0, 11), (9, 7), (15, 5)] {
                self.oval(
                    x + u,
                    y,
                    r,
                    r / 3 + d.n(4),
                    if x < sun { 0xfffaf0 } else { 0xfff4df },
                );
            }
            self.bar(x - 23, y - 1, 44, 3, 0xfffdf2);
            self.bar(x - 19, y + 2, 39, 2, 0xffe5c1);
            self.bar(x - 26, y + 4, 50, 1, 0xfdf6eb);
        }
        for offset in (-1..w / 71 + 2).rev() {
            let x = offset * 71 + d.n(20);
            self.peak(x, horizon + 2, 17 + d.n(9), x > sun)
        }
        self.peak(peak, horizon, if header { 37 } else { 38 }, false);
        // Ridgelines fading into the glacial valley.
        for (k, (shadow, sunlit)) in [
            (0x477cb2, 0x7fb8d1),
            (0x246a92, 0x51a7b9),
            (0x165278, 0x297c91),
        ]
        .into_iter()
        .enumerate()
        {
            for x in 0..w {
                let a = x as f32;
                let z = k as f32;
                let valley = (1. - ((x - peak) as f32 / 106.).abs()).max(0.);
                let ridge = ((a * 0.063 + z * 1.9).sin() * 3.9
                    + (a * 0.17 + z).sin() * 1.6
                    + (a * 0.027 + z * 0.2).cos() * 4.
                    + (a * 0.6).sin()
                    + d.n(4) as f32
                    + 14.
                    - z * 4.)
                    * (1. - valley * 0.67);
                let y = horizon - ridge as i32;
                self.bar(x, y, 1, horizon - y, shadow);
                if d.n(4) > 0 {
                    self.bar(x, y, 1, 1 + d.n(3), sunlit);
                }
                if k == 2 && d.n(4) == 0 {
                    let high = d.n(4) + 2;
                    self.pine(x, y + 2, high, shadow, sunlit, &mut d);
                }
            }
        }
        for y in horizon..h {
            let depth = y - horizon;
            let t = depth as f32 / (h - horizon) as f32;
            let water = mix(0x87e1ee, 0x167dbd, t);
            for x in 0..w {
                let offset = ((horizon - 1 - depth / 2) * w + x + d.n(3).min(w - x - 1)) as usize;
                let c = mix(
                    water,
                    self.pixels[offset],
                    if d.n(4) == 0 { 0.32 } else { 0.18 },
                );
                self.dot(x, y, c)
            }
            for _ in 0..(w / 18) {
                let x = d.n(w);
                let color = if d.n(4) == 0 {
                    0xf5ffff
                } else if d.n(2) == 0 {
                    0x62c9e2
                } else {
                    0x409fcd
                };
                self.bar(x, y, 1 + d.n(10), 1, color);
            }
            let x = sun + d.n(8 + depth) - 4 - depth / 2;
            self.bar(
                x - 2,
                y,
                4 + d.n(10),
                1,
                if d.n(2) == 0 { 0xffeca5 } else { 0xfffeeb },
            );
        }
        // Low islands break the reflection on each shore.
        for j in -1..(w / 190 + 1) {
            let a = peak + j * 190 - 98;
            let r = 41 + d.n(34);
            let y = horizon + 6 + d.n(6);
            for i in -r..r {
                let f = 1. - (i as f32 / r as f32).abs();
                let high = (f * 5.) as i32;
                self.bar(a + i, y - high, 1, high + 1, 0x15566a);
                self.bar(a + i, y - high, 1, 1, 0x48a590);
                if d.n(4) == 0 {
                    let sz = (f * (7 + d.n(17)) as f32) as i32;
                    self.pine(a + i, y - high + 2, sz, 0x155b71, 0x259581, &mut d)
                }
            }
            self.bar(a - r, y + 1, r * 2, 1, 0x95e1d7)
        }
        // A pair of sails and a short wake.
        let sx = if header { peak + 43 } else { 36 };
        let sy = horizon + 9;
        self.poly(&[(sx, sy - 9), (sx - 5, sy - 1), (sx, sy - 1)], 0xfffdeb);
        self.poly(
            &[(sx + 1, sy - 6), (sx + 1, sy - 1), (sx + 4, sy - 1)],
            0xff9140,
        );
        self.bar(sx - 5, sy, 10, 1, 0x163d6f);
        self.bar(sx - 9, sy + 1, 11, 1, 0xfffbef);
        if header {
            for (anchor, high) in [(30, 44), (152, 37), (563, 42), (685, 51)] {
                for i in 0..76 {
                    let x = anchor + i - 38;
                    let r = 1. - (i - 38i32).abs() as f32 / 39.;
                    let z = 2 + (r * (d.n(high) as f32)) as i32;
                    if i % 3 == 0 {
                        self.pine(x, h + 2, z, 0x12496a, 0x147873, &mut d);
                    }
                }
            }
        } else {
            for x in [0, 6, 12, 21, 32, 210, 216, 226, 237, 244] {
                let z = (x - 120i32).abs() - 71 + d.n(14);
                self.pine(x, 77, z, 0x103f63, 0x186e76, &mut d);
            }
        }
        for (x, y) in [(peak + 38, 8), (peak + 44, 11), (peak + 33, 12)] {
            self.bar(x - 2, y, 2, 1, 0x32547b);
            self.bar(x + 1, y, 2, 1, 0x32547b);
            self.dot(x, y + 1, 0x32547b)
        }
    }

    fn skye(&mut self, pose: i32) {
        self.lake(false);
        let mut d = Dice(453);
        // A cedar rail and a meadow on either side of the lookout.
        for x in 0..240 {
            let w = (x - 120i32).abs();
            if w > 44 {
                self.bar(x, 81 - (w - 44) / 5 - d.n(5), 1, 28, 0x387e58);
            }
        }
        self.bar(0, 71, 240, 13, 0x935033);
        self.bar(0, 71, 240, 7, 0xe79655);
        self.bar(0, 71, 240, 2, 0xffdd90);
        self.bar(0, 78, 240, 1, 0xb66440);
        for _ in 0..65 {
            let y = 74 + d.n(10);
            let x = d.n(240);
            self.bar(
                x,
                y,
                2 + d.n(20),
                1,
                if y < 78 { 0xfeb96e } else { 0x7f412d },
            )
        }
        self.oval(121, 74, 37, 2, 0xae6341);
        self.oval(144, 75, 29, 1, 0xc97648);
        for side in [-1, 1] {
            for _ in 0..67 {
                let x = 120 + (61 + d.n(62)) * side;
                let y = 81 - (x - 120).abs() / 8 - d.n(10) + d.n(14);
                let green = [0x286542, 0x3e933e, 0x84b945, 0x227454, 0x68af4e][d.n(5) as usize];
                self.bar(x, y, 1, 86 - y, 0x285736);
                self.oval(x, y, 3, 2, green);
                self.bar(x - 1, y - 2, 2, 1, 0xa9d961)
            }
            for (a, y) in [
                (67, 75),
                (75, 67),
                (87, 62),
                (99, 69),
                (114, 54),
                (105, 77),
                (80, 80),
            ] {
                let x = 120 + side * a;
                let y = y + d.n(6);
                self.bar(x, y, 1, 80 - y, 0x367e46);
                let color = match d.n(3) {
                    0 => 0xfffce9,
                    1 => 0xffac5c,
                    _ => 0xff7294,
                };
                for (u, v) in [(0, -2), (-2, -1), (2, -1), (-1, 1), (1, 1)] {
                    self.oval(x + u, y + v, 1, 1, color)
                }
                self.oval(x, y, 1, 1, 0xffcc38);
            }
        }
        let navy = 0x112c58;
        let blue = 0x206dc8;
        let deep = 0x154184;
        let sea = 0x5bc4ff;
        let ice = 0xe7f7ff;
        let white = 0xfffef4;
        let happy = pose == 1;
        let busy = pose == 2;
        let alarm = pose == 3;
        let asleep = pose == 4;
        let drop = if asleep {
            4
        } else if happy || alarm {
            -2
        } else {
            0
        };
        let x = if busy { 118 } else { 120 };
        let y = 32 + drop;
        // Long blue-black tail, tipped in ice blue.
        self.poly(
            &[
                (127, 54),
                (144, 53),
                (166, 62),
                (173, 70),
                (152, 71),
                (130, 67),
            ],
            navy,
        );
        self.poly(
            &[(132, 54), (142, 55), (166, 63), (170, 68), (148, 67)],
            blue,
        );
        self.poly(&[(158, 61), (166, 63), (170, 68), (165, 68)], ice);
        self.line((151, 60), (155, 67), deep);
        self.line((154, 60), (158, 67), deep);
        self.oval(120, 52, 24, 21, navy);
        self.oval(120, 53, 22, 18, blue);
        self.oval(119, 54, 18, 16, 0x96cce0);
        self.oval(118, 54, 16, 15, ice);
        self.oval(117, 56, 13, 11, white);
        for sign in [-1, 1] {
            let a = 120 + sign * 10;
            self.oval(a, 71, 6, 3, navy);
            self.oval(a, 71, 5, 2, 0xe48023);
            for i in [-3, 0, 3] {
                self.oval(a + i, 70, 1, 1, 0xffce49);
            }
        }
        // Outstretched wing on a greeting, both wings on a busy alert.
        for side in [-1, 1] {
            let raised = alarm || (happy && side == 1);
            let u = if raised { 37 } else { 21 };
            let v = if raised { 30 } else { 51 };
            let tx = |a, b| (120 + side * a, b);
            let wing = |pts: &[Point]| pts.iter().map(|&(a, b)| tx(a, b)).collect::<Vec<_>>();
            if raised {
                self.poly(
                    &wing(&[
                        (16, 45),
                        (31, 37),
                        (u, v - 7),
                        (42, 20),
                        (45, 23),
                        (43, 36),
                        (40, 44),
                        (25, 55),
                        (18, 58),
                    ]),
                    navy,
                );
                self.poly(
                    &wing(&[
                        (18, 47),
                        (33, 38),
                        (u, v - 5),
                        (42, 22),
                        (43, 26),
                        (41, 35),
                        (37, 43),
                        (24, 53),
                        (18, 55),
                    ]),
                    blue,
                );
                self.poly(
                    &wing(&[(27, 43), (34, 38), (38, 26), (41, 23), (41, 31), (35, 39)]),
                    sea,
                );
                self.line(tx(30, 44), tx(41, 37), ice);
                self.line(tx(32, 45), tx(41, 39), ice);
            } else {
                self.oval(120 + side * u, v, 8, 13, navy);
                self.oval(120 + side * u, v, 6, 11, blue);
                self.oval(120 + side * u, 47, 6, 8, 0x359bf0);
                self.line(tx(16, 51), tx(26, 48), ice);
                self.line(tx(16, 52), tx(26, 49), ice);
                self.line(tx(17, 56), tx(26, 53), navy);
                self.line(tx(18, 59), tx(25, 56), ice);
            }
        }
        // Coral neckerchief with a brass trail pin.
        self.oval(119, 48, 21, 8, navy);
        self.oval(119, 48, 20, 6, 0xce3642);
        self.bar(104, 50, 27, 3, 0xff7152);
        self.poly(
            &[(129, 51), (144, 48), (147, 60), (137, 58), (132, 65)],
            navy,
        );
        self.poly(
            &[(132, 52), (143, 50), (145, 58), (137, 56), (133, 62)],
            0xff6640,
        );
        self.oval(135, 52, 5, 5, navy);
        self.oval(135, 52, 4, 4, 0xe88120);
        self.oval(134, 51, 3, 3, 0xffce3a);
        self.bar(133, 49, 2, 2, white);
        // Jay crest and round cheeks. Slight pose offsets give a breathing bounce.
        self.oval(x, y, 27, 20, navy);
        self.oval(x, y, 25, 18, blue);
        self.oval(x - 3, y - 2, 22, 16, 0x359bf0);
        self.oval(x - 5, y - 3, 18, 14, sea);
        let crest = |pts: &[Point]| pts.iter().map(|&(a, b)| (x + a, y + b)).collect::<Vec<_>>();
        self.poly(
            &crest(&[
                (-15, -12),
                (-3, -24),
                (12, -29),
                (8, -23),
                (21, -25),
                (13, -17),
                (20, -16),
                (12, -12),
            ]),
            navy,
        );
        self.poly(
            &crest(&[
                (-15, -9),
                (-3, -22),
                (8, -26),
                (3, -20),
                (16, -23),
                (9, -15),
                (16, -14),
                (12, -9),
            ]),
            0x359bf0,
        );
        self.poly(
            &crest(&[
                (-13, -10),
                (-3, -21),
                (5, -24),
                (-3, -17),
                (4, -19),
                (-6, -10),
            ]),
            sea,
        );
        self.line((x - 11, y - 14), (x - 6, y - 18), ice);
        self.oval(x, y + 4, 22, 13, 0xb8deeb);
        self.oval(x, y + 4, 21, 12, white);
        self.oval(x, y + 8, 14, 9, white);
        for side in [-1, 1] {
            let a = x + 11 * side;
            self.oval(a, y, 11, 10, ice);
            self.oval(a, y + 1, 10, 9, white);
            self.oval(x + 17 * side, y + 7, 3, 1, 0xff9781);
            if happy || asleep {
                for i in -4i32..=4 {
                    let b = y + if happy {
                        -1 + i.abs() * 3 / 4
                    } else {
                        4 - i.abs() / 2
                    };
                    self.bar(a + i, b, 1, 3, navy);
                }
            } else {
                let h = if alarm { 7 } else { 6 };
                self.oval(a, y + 1, 5, h, navy);
                self.oval(a, y + 1, 4, h - 1, 0x102245);
                self.oval(a, y + 4, 3, 1, 0x2171ae);
                self.oval(a - 2, y - 2, 2, 2, 0xffffff);
                self.bar(a + 2, y + 2, 2, 2, 0xb8ecff);
                if busy {
                    for i in -6..=6 {
                        self.bar(a + i, y - 8 - side * i / 3, 1, 3, deep);
                    }
                }
            }
        }
        let gap = if happy || alarm { 4 } else { 0 };
        self.poly(
            &crest(&[
                (-6, 5),
                (-2, 2),
                (2, 2),
                (6, 5),
                (1, 10 + gap),
                (-1, 10 + gap),
            ]),
            navy,
        );
        self.poly(&crest(&[(-4, 5), (0, 3), (4, 5), (0, 9 + gap)]), 0xf39216);
        self.bar(x - 2, y + 4, 5, 2, 0xffcf43);
        if gap > 0 {
            self.oval(x, y + 8, 2, 2, 0xc34433);
            self.bar(x - 1, y + 9, 3, 1, 0xff9792)
        }
        if alarm {
            self.bar(159, 8, 4, 8, 0xde4c34);
            self.bar(159, 18, 4, 3, 0xde4c34);
        }
        if busy {
            self.oval(97, 14, 3, 4, 0xffa528);
            self.oval(96, 13, 2, 3, 0xffe781);
        }
    }
}

fn main() {
    let arg = env::args_os()
        .nth(1)
        .expect("Choose an empty output folder");
    let dest = Path::new(&arg);
    fs::create_dir_all(dest).unwrap();
    let mut sky = Canvas::new(720, 60);
    sky.lake(true);
    sky.save(&dest.join("summit.png"), 2);
    let mut sheet = Canvas::new(240, 84 * 5);
    for pose in 0..5 {
        let mut scene = Canvas::new(240, 84);
        scene.skye(pose as i32);
        let k = scene.pixels.len();
        sheet.pixels[pose * k..(pose + 1) * k].copy_from_slice(&scene.pixels);
    }
    sheet.save(&dest.join("skye.png"), 2);
    let mut mark = Canvas::new(48, 48);
    for y in 0..48i32 {
        for x in 0..48i32 {
            if (x - x.clamp(11, 36)).pow(2) + (y - y.clamp(11, 36)).pow(2) < 130 {
                mark.dot(
                    x,
                    y,
                    mix(0x17aeed, 0x1049a9, (y as f32 + x as f32 * 0.3) / 62.),
                )
            }
        }
    }
    mark.oval(13, 14, 5, 5, 0xffe788);
    mark.poly(&[(4, 36), (23, 9), (31, 23), (35, 18), (44, 36)], 0xf9ffff);
    mark.poly(
        &[
            (11, 32),
            (19, 23),
            (22, 25),
            (26, 22),
            (31, 30),
            (36, 26),
            (41, 34),
            (21, 34),
        ],
        0x6fdce3,
    );
    mark.poly(&[(8, 36), (23, 29), (31, 34), (42, 31), (43, 36)], 0x2588d8);
    mark.save(&dest.join("mark.png"), 2);
}

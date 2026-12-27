//! Original pixel-art panorama. Rasterized once at build time, with no runtime
//! noise generation, shaders, or continuous animation loop.
const W: i32 = 480;
const H: i32 = 40;
pub const BACKGROUND: u32 = 0x0c1221;

fn rgb(c: u32) -> [u8; 3] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t.clamp(0.0, 1.0)).round() as u8;
    let [r, g, b1] = rgb(a);
    let [x, y, z] = rgb(b);
    u32::from_be_bytes([0, f(r, x), f(g, y), f(b1, z)])
}

struct Canvas {
    pixels: Vec<u32>,
    seed: u32,
}

impl Canvas {
    fn random(&mut self, n: i32) -> i32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed % n as u32) as i32
    }
    fn dot(&mut self, x: i32, y: i32, color: u32) {
        if (0..W).contains(&x) && (0..H).contains(&y) {
            self.pixels[(y * W + x) as usize] = color;
        }
    }
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        for a in x..x + w {
            for b in y..y + h {
                self.dot(a, b, color);
            }
        }
    }
    fn sky(&mut self) {
        let palette = [
            0x10182f, 0x171e3c, 0x292752, 0x42336c, 0x694273, 0xa5557d, 0xf18784, 0xffcb87,
        ];
        for y in 0..H {
            let from = (y / 5).min(6) as usize;
            let c = mix(palette[from], palette[from + 1], (y % 5) as f32 / 5.0);
            for x in 0..W {
                let dist = (x - 254).abs() as f32;
                let strength = 1.0 - (dist / 222.0).powf(0.8);
                let glow = mix(
                    c,
                    0xf67792,
                    (1.0 - (((x - 254) * (x - 254) + (y - 21) * (y - 21)) as f32).sqrt() / 47.0)
                        .max(0.0)
                        * 0.68,
                );
                self.dot(x, y, mix(0x151f43, glow, strength));
            }
        }
        for _ in 0..126 {
            let x = self.random(W);
            let y = self.random(25);
            let c = [0xe5ecff, 0xa9b8fa, 0x656799, 0x746fab, 0x636a92][self.random(5) as usize];
            self.dot(x, y, c);
        }
        for (x, y) in [(57, 10), (166, 7), (226, 12), (321, 5), (389, 15)] {
            self.rect(x - 1, y, 3, 1, 0xa3b5e9);
            self.rect(x, y - 1, 1, 3, 0xa3b5e9);
            self.dot(x, y, 0xfffbee);
        }
        // A short meteor tail.
        for i in 0..13 {
            self.dot(
                196 + i,
                10 - i / 2,
                mix(0xffebde, 0x222142, i as f32 / 13.0),
            );
        }
        for y in 0..H {
            for x in 239..270 {
                let d = (x - 254) * (x - 254) + (y - 21) * (y - 21);
                if d <= 137 && ![23, 27, 30].contains(&y) {
                    let c = if y < 17 {
                        0xffe5a8
                    } else if y < 20 {
                        0xffda92
                    } else if y < 24 {
                        0xffbf7d
                    } else if y < 27 {
                        0xff9c79
                    } else {
                        0xff787e
                    };
                    self.dot(x, y, c);
                }
            }
        }
        // Flat-bottomed banks of cloud at different depths.
        for (x, y, w, c) in [
            (101, 19, 31, 0x373365),
            (156, 14, 21, 0x523e71),
            (199, 21, 29, 0x8b4f82),
            (218, 18, 14, 0xad5e89),
            (271, 16, 28, 0xa55880),
            (288, 13, 21, 0x795083),
            (316, 21, 44, 0x624277),
            (354, 10, 24, 0x37305e),
            (231, 25, 20, 0xd87485),
            (262, 24, 21, 0xe57983),
        ] {
            self.rect(x, y, w, 1, c);
            self.rect(x + w / 4, y - 1, w / 2, 1, c);
            self.rect(x + w / 3, y - 2, w / 4, 1, c);
            self.rect(x - 5, y + 1, w / 3, 1, c);
        }
    }

    fn mountains(&mut self) {
        let points = [
            (0, 15),
            (94, 27),
            (116, 17),
            (129, 22),
            (139, 19),
            (176, 29),
            (189, 23),
            (205, 28),
            (224, 21),
            (232, 26),
            (239, 24),
            (255, 32),
            (278, 23),
            (285, 26),
            (306, 18),
            (314, 23),
            (327, 17),
            (361, 27),
            (395, 13),
            (416, 23),
            (448, 15),
            (480, 24),
        ];
        for edge in points.windows(2) {
            let [(a, b), (c, d)] = [edge[0], edge[1]];
            for x in a..c {
                let y = b + (x - a) * (d - b) / (c - a) + self.random(2);
                let proximity = (1.0 - (x - 254).abs() as f32 / 100.0).max(0.0);
                let sunward = (d > b) == (x < 254);
                let col = mix(
                    if sunward { 0x443770 } else { 0x2a2956 },
                    0x99517a,
                    proximity,
                );
                self.rect(x, y, 1, H - y, col);
                if sunward && self.random(3) > 0 {
                    self.dot(x, y, mix(col, 0xfa9694, 0.28));
                }
            }
        }
    }

    fn city(&mut self) {
        for depth in 0..3 {
            let mut x = 45;
            while x < W - 45 {
                let w = 2 + self.random(5) + depth * 2;
                let valley = ((x - 254).abs() / 3).min(12);
                let h = (6 + self.random(8 + valley) - depth * 3).clamp(2, 6 + valley + depth);
                let y = H - h;
                let (front, side, lights) = [
                    (0x352e61, 0x563968, [0xb65f95, 0x8583c0, 0x78579a]),
                    (0x1b2248, 0x362f62, [0xec888f, 0x5a75bc, 0x635391]),
                    (0x0b1229, 0x171d3f, [0x82e0c9, 0xf99f85, 0x525991]),
                ][depth as usize];
                self.rect(x, y, w, h, front);
                let lit = if x < 254 { x + w - 2 } else { x };
                self.rect(lit, y, 2, h, side);
                if self.random(4) == 0 {
                    self.rect(x + 1, y - 2, w / 2, 2, side);
                }
                for cy in (y + 2..H).step_by(2) {
                    for cx in (x + 1..x + w - 1).step_by(3) {
                        if self.random(4) == 0 {
                            let color = lights[self.random(3) as usize];
                            self.rect(cx, cy, 1 + depth / 2, 1, color);
                        }
                    }
                }
                x += w + self.random(3);
            }
        }
        for (x, y, w) in [
            (119, 15, 9),
            (142, 8, 11),
            (157, 19, 8),
            (177, 15, 10),
            (200, 19, 6),
            (296, 18, 9),
            (310, 12, 8),
            (340, 7, 12),
            (358, 16, 7),
            (374, 19, 12),
        ] {
            self.rect(x, y, w, 38 - y, 0x10182f);
            let edge = if x < 254 { x + w - 2 } else { x };
            self.rect(edge, y, 2, 38 - y, 0x343363);
            self.rect(x + 2, y - 2, w - 4, 2, 0x10182f);
            self.rect(x + w / 2, y - 6, 1, 5, 0x15182f);
            self.dot(x + w / 2, y - 6, 0xff7a85);
            for cy in (y + 2..37).step_by(3) {
                let color = if self.random(3) == 0 {
                    0xee8e9a
                } else {
                    0x54569b
                };
                let length = if self.random(2) == 0 { w - 3 } else { 2 };
                self.rect(x + 1, cy, length, 1, color);
            }
        }
        // Dark foreground and rooftops.
        for x in 0..W {
            let h = self.random(3) + 1;
            self.rect(x, H - h, 1, h, 0x0a1024);
        }
    }
}

pub fn render() -> Vec<u8> {
    let mut canvas = Canvas {
        pixels: vec![0; (W * H) as usize],
        seed: 2412,
    };
    canvas.sky();
    canvas.mountains();
    canvas.city();
    let mut bytes = Vec::with_capacity((W * H * 4) as usize);
    for (i, c) in canvas.pixels.iter().copied().enumerate() {
        let x = i as i32 % W;
        let t = (x.min(W - 1 - x) as f32 / 108.0).clamp(0.0, 1.0);
        let [r, g, b] = rgb(mix(BACKGROUND, c, t * t * (3.0 - 2.0 * t)));
        bytes.extend([r, g, b, 255]);
    }
    bytes
}

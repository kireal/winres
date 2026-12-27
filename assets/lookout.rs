//! Five original, hand-pixelled operator portraits. Rasterized once by build.rs.
const W: i32 = 160;
const H: i32 = 56;
const INK: u32 = 0x090d26;
const NAVY: u32 = 0x1d2346;
const SLATE: u32 = 0x3b4372;
const SHADOW: u32 = 0x6574af;
const CASE: u32 = 0xa8b9e5;
const LIGHT: u32 = 0xd1deff;
const WHITE: u32 = 0xf2faff;
const MINT: u32 = 0x71ffda;
const TEAL: u32 = 0x30ceba;
const PEACH: u32 = 0xff859b;
const GOLD: u32 = 0xffdc7f;

struct Canvas(Vec<u8>);

impl Canvas {
    fn dot(&mut self, x: i32, y: i32, c: u32) {
        if (0..W).contains(&x) && (0..H).contains(&y) {
            let index = ((y * W + x) * 4) as usize;
            self.0[index..index + 4].copy_from_slice(&((c << 8) | 255).to_be_bytes());
        }
    }
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        self.panel(x, y, w, h, 0, c);
    }
    // Bevel corners in whole pixel steps.
    fn panel(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: u32) {
        for j in 0..h {
            let inset = (r - j.min(h - 1 - j)).max(0);
            for i in inset..w - inset {
                self.dot(x + i, y + j, c);
            }
        }
    }
    fn sprite(&mut self, x: i32, y: i32, rows: &[&str], flip: bool) {
        for (j, row) in rows.iter().enumerate() {
            for (i, p) in row.bytes().enumerate() {
                let c = match p {
                    b'.' => continue,
                    b'#' => INK,
                    b'S' => SLATE,
                    b'V' => SHADOW,
                    b'B' => CASE,
                    b'L' => LIGHT,
                    b'W' => WHITE,
                    b'T' => TEAL,
                    b'M' => MINT,
                    b'P' => PEACH,
                    b'Y' => GOLD,
                    b'A' => 0xff925f,
                    b'R' => 0xd45169,
                    b'D' => 0x823762,
                    b'g' => 0x19576b,
                    b'G' => 0x269c83,
                    b'l' => 0x68e6ac,
                    b'F' => 0xfff0ba,
                    _ => unreachable!(),
                };
                let dx = if flip { row.len() - i - 1 } else { i };
                self.dot(x + dx as i32, y + j as i32, c);
            }
        }
    }
    fn window(&mut self) {
        let sky = [
            0x151d3f, 0x27265a, 0x403172, 0x64418d, 0x905392, 0xb9628a, 0xe67b86, 0xf9a083,
            0xf9a083,
        ];
        for y in 0u32..32 {
            let i = (y / 4) as usize;
            let a: u32 = sky[i];
            let b: u32 = sky[i + 1];
            let channel =
                |s| (((a >> s) & 255u32) * (4 - y % 4) + ((b >> s) & 255u32) * (y % 4)) / 4u32;
            self.rect(
                0,
                y as i32,
                W,
                1,
                channel(16) << 16 | channel(8) << 8 | channel(0),
            );
        }

        for (x, y, w) in [
            (13, 13, 16),
            (30, 15, 14),
            (51, 8, 13),
            (96, 14, 18),
            (123, 13, 16),
            (151, 9, 12),
        ] {
            self.rect(x, y, w, 1, 0x824d92);
            self.rect(x + w / 3, y - 1, w / 3, 1, 0x704988);
            self.rect(x - 3, y + 1, w / 2, 1, 0xa35a93);
        }
        for (x, y) in [
            (2, 11),
            (13, 6),
            (21, 4),
            (25, 8),
            (34, 2),
            (44, 9),
            (53, 5),
            (61, 2),
            (69, 6),
            (75, 2),
            (94, 3),
            (98, 6),
            (111, 2),
            (124, 8),
            (133, 3),
            (151, 5),
            (155, 2),
        ] {
            self.dot(x, y, 0xa9b4ec);
        }
        for (x, y) in [(30, 6), (49, 10), (106, 6), (131, 10), (153, 11)] {
            self.rect(x - 1, y, 3, 1, 0x837ccc);
            self.rect(x, y - 1, 1, 3, 0x837ccc);
            self.dot(x, y, 0xfef4d8);
        }
        self.sprite(
            114,
            3,
            &[
                "..FFF...", ".FF.....", "FF......", "FY......", "YY.....F", "YYY..FFF", ".YYYYFF.",
                "..YYY...",
            ],
            false,
        );

        // Distant rooftops, then silhouettes with isolated apartments lit.
        for (x, y, w) in [
            (0, 15, 7),
            (8, 21, 6),
            (17, 12, 5),
            (24, 17, 6),
            (31, 15, 9),
            (42, 20, 4),
            (50, 16, 12),
            (98, 12, 13),
            (113, 17, 7),
            (123, 15, 10),
            (136, 17, 10),
            (151, 15, 5),
            (156, 12, 4),
        ] {
            self.rect(x, y, w, 32 - y, 0x533c77);
            self.rect(x + 1, y - 1, w / 2, 1, 0x533c77);
            self.rect(x + w - 1, y, 1, 32 - y, 0x764780);
            for j in (y + 2..32).step_by(3) {
                self.rect(x + 1, j, 2, 1, 0xa86a9c);
            }
        }
        for (x, y, w) in [
            (0, 19, 8),
            (9, 16, 8),
            (22, 20, 6),
            (32, 21, 10),
            (39, 14, 7),
            (48, 23, 5),
            (100, 18, 7),
            (108, 23, 6),
            (115, 19, 7),
            (128, 17, 8),
            (140, 13, 7),
            (150, 20, 10),
        ] {
            self.rect(x, y, w, 32 - y, 0x1c2250);
            self.rect(x + w - 2, y, 2, 32 - y, 0x35306a);
            self.rect(x + 1, y - 1, w - 4, 1, 0x242354);
            if y <= 16 {
                self.rect(x + 2, y - 4, 1, 3, 0x222455);
                self.dot(x + 2, y - 4, 0xff7194);
            }
            for j in (y + 2..32).step_by(3) {
                let c = [0xd885a9, 0x494684, 0x7771c0, 0x474584, 0x8f74b2][((x + j) % 5) as usize];
                self.rect(x + 1, j, if j % 2 == 0 { w - 3 } else { 2 }, 1, c);
            }
        }
        // Midnight-blue steel rails and the warm light catching their edges.
        self.rect(0, 32, W, 7, INK);
        self.rect(0, 32, W, 1, 0x493d72);
        self.rect(0, 34, W, 2, NAVY);
        for x in [6, 151] {
            self.rect(x, 0, 4, 33, INK);
            self.rect(x + 1, 0, 2, 32, NAVY);
            self.rect(x + 3, 0, 1, 31, 0x47396f);
        }
    }

    fn monitor(&mut self, x: i32, y: i32, bars: bool) {
        self.rect(x + 12, y + 18, 8, 5, INK);
        self.rect(x + 13, y + 18, 4, 4, SLATE);
        self.panel(x + 7, y + 21, 18, 3, 1, INK);
        self.rect(x + 9, y + 21, 14, 1, SLATE);
        self.panel(x, y, 32, 20, 2, INK);
        self.panel(x + 1, y + 1, 30, 18, 1, SLATE);
        self.panel(x + 1, y + 2, 29, 17, 1, NAVY);
        self.rect(x + 3, y + 1, 19, 1, 0x7279aa);
        self.panel(x + 2, y + 2, 28, 15, 1, INK);
        let (base, grid) = if bars {
            (0x201d44, 0x33275a)
        } else {
            (0x102947, 0x193f57)
        };
        self.panel(x + 3, y + 3, 26, 13, 1, base);
        for j in [6, 10, 14] {
            self.rect(x + 4, y + j, 24, 1, grid);
        }
        for i in (7..28).step_by(5) {
            self.rect(x + i, y + 4, 1, 11, grid);
        }
        if bars {
            for (i, h) in [4, 7, 5, 9, 6, 3].into_iter().enumerate() {
                let k = x + 5 + 4 * i as i32;
                let (lo, hi) = [
                    (0x8752db, 0xd1aafa),
                    (0x4e7bd9, 0x80d4ff),
                    (0x26a3af, 0x73f3df),
                ][i / 2];
                self.rect(k, y + 14 - h, 3, h, lo);
                self.rect(k, y + 14 - h, 3, 1, hi);
            }
        } else {
            let mut prev: i32 = 10;
            for (i, v) in [
                10, 10, 10, 10, 9, 9, 9, 11, 11, 9, 7, 5, 8, 11, 13, 10, 9, 8, 9, 10, 10, 10, 10,
                10,
            ]
            .into_iter()
            .enumerate()
            {
                let k = x + 4 + i as i32;
                self.rect(k, y + v, 1, 15 - v, 0x175164);
                self.rect(k, y + prev.min(v), 1, (prev - v).abs() + 1, 0x52e6ca);
                prev = v;
            }
        }
        self.rect(x + 4, y + 18, 5, 1, SLATE);
        self.dot(x + 26, y + 18, if bars { PEACH } else { MINT });
    }

    fn workstation(&mut self) {
        self.rect(0, 38, W, 18, 0x262644);
        self.rect(0, 38, W, 1, 0x63517e);
        self.rect(0, 39, W, 1, 0x413963);
        self.rect(0, 51, W, 1, 0x4d426e);
        self.rect(0, 52, W, 4, INK);
        self.rect(0, 53, W, 2, NAVY);
        for (x, y, w, c) in [
            (0, 42, 45, 0x343665),
            (11, 44, 21, 0x315170),
            (26, 45, 21, 0x303961),
            (121, 42, 39, 0x403261),
            (137, 43, 23, 0x3c3264),
            (117, 46, 25, 0x40305a),
            (0, 49, 9, SLATE),
            (142, 50, 18, SLATE),
        ] {
            self.rect(x, y, w, 1, c);
        }
        self.monitor(12, 18, false);
        self.monitor(117, 18, true);

        self.panel(1, 46, 23, 3, 1, INK);
        self.sprite(
            1,
            27,
            &[
                "..........##.......",
                ".........#ll#....##",
                ".....##.#lGG#..##G#",
                "....#ll##lGg#.#llG#",
                "....#GlG#Ggg##lGGg#",
                ".###.#GlGggg#GGgg#.",
                "#lll###GGggg#gg##..",
                "#GGllGG#gGg#g##....",
                ".#ggGGg#ggg##.####.",
                "..##gggg#g###Glll#.",
                "....###gg#gGllGG#..",
                ".......#g#gggg##...",
                "....###########....",
                "...#FAAAAAAAARR#...",
                "...#RRRRRRRRRDD#...",
                "....#DDDDDDDDD#....",
                "....#AAPARRRRD#....",
                "....#AAYARRRRD#....",
                "....#AAARRRRDD#....",
                ".....#RRRRRDD#.....",
                "......#######......",
            ],
            false,
        );
        // Small bank of chunky toggle keys.
        self.panel(25, 45, 20, 5, 1, INK);
        self.rect(26, 46, 18, 2, SLATE);
        for (x, c) in [(28, TEAL), (32, 0x807fe5), (36, PEACH), (40, GOLD)] {
            self.rect(x, 45, 3, 2, c);
            self.rect(x, 47, 3, 1, NAVY);
        }
        self.panel(131, 47, 22, 3, 1, INK);
        self.sprite(
            134,
            32,
            &[
                ".....V...........",
                "....V...B........",
                "....B..V.........",
                ".....V..V........",
                ".................",
                ".###########.....",
                "#FYYYYYYYYYA#....",
                "#ADDDDDDDDDR####.",
                "#FYAAAAAAAARAYYA#",
                "#YAAFFAFFAAR###A#",
                "#YAAFFFFFFAR#.#A#",
                "#AAAAFFFFAAR##AR#",
                "#AAAAAFFAARRRRR#.",
                "#AAAAAAAARRD###..",
                ".#RRRRRRRRD#.....",
                "..#########......",
            ],
            false,
        );
        // Recessed keyboard with a wide spacebar.
        self.panel(47, 45, 66, 10, 3, INK);
        self.panel(48, 45, 64, 8, 2, SHADOW);
        self.panel(49, 45, 62, 7, 1, SLATE);
        for j in 0..3 {
            for i in 0..14 {
                let x = 52 + i * 4 - j;
                let y = 45 + j * 2;
                self.rect(x, y, 3, 1, if i == 0 { PEACH } else { CASE });
            }
        }
        self.rect(68, 49, 22, 1, LIGHT);
        self.rect(49, 52, 61, 1, 0x7686be);
    }
    fn face(&mut self, x: i32, y: i32, pose: usize) {
        // Dark CRT glass with a turquoise rim and reflected window light.
        self.panel(x - 22, y + 4, 44, 24, 3, INK);
        self.panel(x - 21, y + 5, 42, 22, 3, 0x24516a);
        self.panel(x - 20, y + 6, 40, 20, 2, 0x10213c);
        self.panel(x - 18, y + 7, 36, 18, 2, 0x102943);
        for j in [9, 13, 17, 21] {
            self.rect(x - 18, y + j, 36, 1, 0x132e49);
        }
        self.rect(x - 16, y + 6, 7, 1, 0x38909c);
        self.rect(x - 18, y + 7, 2, 1, 0x32708d);
        self.dot(x - 19, y + 8, 0x32708d);
        self.rect(x + 14, y + 25, 3, 1, 0x38909c);
        for side in [-1, 1] {
            let cx = x + 9 * side;
            match pose {
                1 => self.sprite(
                    cx - 4,
                    y + 10,
                    &["...MM...", "..MMMM..", ".MM..MM.", "MM....MM", "TT....TT"],
                    false,
                ),
                2 => self.sprite(
                    cx - 5,
                    y + 11,
                    &[
                        "MM......", "MMMMM...", "..MMMMMM", "..WMMMTT", "..MMMT..", "..MMMT..",
                        "...TT...",
                    ],
                    side > 0,
                ),
                3 => self.sprite(
                    cx - 4,
                    y + 8,
                    &[
                        "..MMM..", ".WWMMM.", "MWMMMMT", "MMMMMMT", "MMMMMMT", "MMMMMMT",
                        "MMMMMMT", "MMMMMMT", ".MMMMT.", "..TTT..",
                    ],
                    false,
                ),
                4 => self.sprite(cx - 4, y + 14, &["MM....MM", ".MMMMMM.", "..TTTT.."], false),
                _ => self.sprite(
                    cx - 3,
                    y + 10,
                    &[
                        ".MMMM.", "MWWMMT", "MWMMMT", "MMMMMT", "MMMMMT", "MMMMMT", "TMMMMT",
                        ".TTTT.",
                    ],
                    false,
                ),
            }
            let cheek = x + side * 13 - 3;
            self.panel(cheek, y + 18, 6, 3, 1, 0x82456d);
            self.rect(cheek + 1, y + 18, 4, 2, PEACH);
            self.dot(cheek + 1, y + 18, 0xffc2b7);
        }
        match pose {
            1 => self.sprite(
                x - 5,
                y + 17,
                &[
                    "MMMMMMMMMM",
                    "T########T",
                    ".T##PP##T.",
                    ".TPPPPPPT.",
                    "..TAAAAT..",
                    "...TTTT...",
                ],
                false,
            ),
            2 => self.sprite(x - 5, y + 20, &["..MMMMM.", "..TTTPPM", ".....RR."], false),
            3 => self.sprite(
                x - 3,
                y + 18,
                &[".MMMM.", "MM##MM", "M####M", "M####M", "TM##MT", ".TTTT."],
                false,
            ),
            _ => self.sprite(
                x - 5,
                y + 18,
                &["MM......MM", "TMM....MMT", ".TMMMMMMT.", "...TTTT..."],
                false,
            ),
        }
    }

    fn operator(&mut self, pose: usize) {
        let (x, y) = match pose {
            1 => (81, 9),
            2 => (78, 12),
            3 => (80, 8),
            _ => (80, 10),
        };
        // Jacket, brass neck joint and cable arms tucked behind the bezel.
        self.panel(60, 33, 40, 13, 4, INK);
        self.panel(62, 34, 36, 11, 4, SHADOW);
        self.rect(69, 35, 22, 10, SLATE);
        self.rect(74, 36, 12, 9, INK);
        self.rect(76, 36, 8, 8, 0xf88358);
        self.rect(76, 43, 6, 1, GOLD);
        for sign in [-1, 1] {
            let ear = x + sign * 26 - 4;
            self.panel(ear, y + 9, 8, 16, 2, INK);
            self.panel(ear + 1, y + 10, 6, 13, 2, SLATE);
            self.panel(ear + 2, y + 10, 4, 11, 1, SHADOW);
            self.rect(ear + 2, y + 13, 4, 5, SLATE);
            self.rect(ear + 3 + sign * 2, y + 14, 2, 3, 0xff925f);
        }
        // Segmented chrome antenna with a soft amber cap.
        for i in 0..6 {
            self.rect(x - i + 5, y - 6 + i, 5, 3, INK);
            self.rect(x - i + 6, y - 6 + i, 2, 2, CASE);
        }
        self.sprite(
            x + 4,
            y - 8,
            &[
                "..###..", ".#FYY#.", "#FWYYA#", "#FYYAA#", "#YAARR#", ".#ARR#.", "..###..",
            ],
            false,
        );
        self.panel(x - 4, y - 1, 10, 3, 1, INK);
        self.rect(x - 2, y - 1, 6, 1, SLATE);
        // Thick ceramic shell, white key light above, blue-violet shadow below.
        self.panel(x - 26, y, 52, 34, 4, INK);
        self.panel(x - 25, y + 1, 50, 32, 4, SHADOW);
        self.panel(x - 25, y + 1, 49, 30, 3, CASE);
        self.panel(x - 25, y + 1, 48, 28, 3, LIGHT);
        self.panel(x - 23, y + 3, 46, 26, 3, CASE);
        self.rect(x - 21, y + 1, 39, 1, WHITE);
        self.rect(x - 23, y + 2, 3, 1, WHITE);
        self.rect(x - 24, y + 3, 2, 2, WHITE);
        self.rect(x - 25, y + 5, 1, 15, WHITE);
        self.rect(x + 24, y + 9, 1, 16, 0x858ad0);
        self.rect(x - 22, y + 31, 44, 1, 0x7e8fc9);
        self.rect(x - 19, y + 29, 12, 1, LIGHT);
        for i in 0..4 {
            self.rect(x - 19 + 3 * i, y + 30, 2, 2, SLATE);
        }
        self.rect(x + 10, y + 30, 9, 2, SLATE);
        self.rect(x + 11, y + 30, 3, 1, 0xff895a);
        self.rect(x + 15, y + 30, 3, 1, GOLD);
        self.face(x, y, pose);
        if pose == 3 {
            self.sprite(
                48,
                3,
                &["YY.....Y", ".YY...YY", "..Y...Y.", "........", "YYY....."],
                false,
            );
        }

        // The mitten thumbs face the operator. Both hands lift on an alert.
        for right in [false, true] {
            let raised = pose == 3 || (pose == 1 && right);
            if raised {
                let hand = if right { x + 23 } else { x - 37 };
                let top = if pose == 1 { 25 } else { 29 };
                let arm = if right { x + 18 } else { x - 34 };
                if pose == 1 {
                    self.sprite(
                        arm,
                        36,
                        &[
                            "..........#####.",
                            ".........#VVBVV#",
                            "........#VSSSSS#",
                            ".......#VSSVVS#.",
                            "..#####VSVVSSS#.",
                            ".#VVSBVSSSSSS#..",
                            "#VVSBSVSVSSS#...",
                            "#SSSSSSSSS##....",
                            ".#########......",
                        ],
                        !right,
                    );
                } else {
                    self.sprite(
                        arm,
                        39,
                        &[
                            ".........######.",
                            "....#####VVBVV#.",
                            ".###BVVSBVSSSS#.",
                            "#VVBVVSBVSVVS#..",
                            "#SSSSSSSSSSS#...",
                            ".###########....",
                        ],
                        !right,
                    );
                }
                self.sprite(
                    hand,
                    top,
                    &[
                        "......##......",
                        "...###WW###...",
                        "..#WW#WW#WW#..",
                        "..#WW#WW#WW#..",
                        "..#WWLWWLWW###",
                        "..#WWLWWLWW#W#",
                        ".##WWWWWWWWWL#",
                        "#WW#WWWWWWWWL#",
                        "#WWWLWWWWWWWL#",
                        ".#WWWWWWWWWLB#",
                        "..#LWWWWWWLB#.",
                        "...#BLLLLLB#..",
                        "....#BBBBB#...",
                        "....#######...",
                    ],
                    !right,
                );
            } else {
                let hand = if right { x + 12 } else { x - 26 };
                let top = if pose == 2 && !right { 38 } else { 40 };
                self.sprite(
                    hand,
                    top,
                    &[
                        ".....######...",
                        "...##WWWWWW#..",
                        "..#WWWWWWWWW#.",
                        ".#WWWWWWWWWW#.",
                        "#WWWLWWWWWWWL#",
                        "#WW#WWLWWLWWL#",
                        "#WL#WW#WW#WWB#",
                        ".##LWL#WL#WL#.",
                        "...#BB#BB#BB#.",
                        "....########..",
                    ],
                    !right,
                );
            }
        }
    }
}

/// Calm, cheerful, focused, surprised, and blinking, in that order.
pub fn render(pose: usize) -> Vec<u8> {
    let mut c = Canvas(vec![0; (W * H * 4) as usize]);
    c.window();
    c.workstation();
    c.operator(pose);
    c.0
}

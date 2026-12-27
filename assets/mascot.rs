//! WinRes's 24 × 24 CRT mascot, shared by the window and executable icons.
const SPRITE: [&str; 24] = [
    "..............BB........",
    ".............BYYB.......",
    ".............BYOB.......",
    "............BSBB........",
    "...........BSB..........",
    "...BBBBBBBBBBBBBBBBBB...",
    "..BWWWWWWWWWWWWWWWWWLB..",
    ".BWAALLLLLLLLLLLLLLLLSB.",
    ".BWABBBBBBBBBBBBBBBBLSB.",
    ".BWBDDDDDDDDDDDDDDDDBSB.",
    ".BWBDDKKKKKKKKKKKKKDBSB.",
    ".BWBDKKMTTKKKKMTTKKDBSB.",
    ".BWBDKKTMMKKKKTMMKKDBSB.",
    ".BWBDKKTMMKKKKTMMKKDBSB.",
    ".BWBDKPPKKMKKMKKPPKDBSB.",
    ".BWBDKKKKKKMMKKKKKKDBSB.",
    ".BLBDDDDDDDDDDDDDDDDBSB.",
    ".BLABBBBBBBBBBBBBBBBLVB.",
    ".BLLLLLLLLLLLLLLLLLLLVB.",
    "..BSVVVVVSSSSSSSOOYYVB..",
    "...BSSSSSSSSSSSSSSSSB...",
    "....BBVVVBBBBBBVVVBB....",
    "......BBB......BBB......",
    "........................",
];

pub fn logo(size: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let at = |v| ((2 * v + 1) * 24u32 / (size * 2)) as usize;
            let c: u32 = match SPRITE[at(y)].as_bytes()[at(x)] {
                b'B' => 0x070c21ff,
                b'K' => 0x10213cff,
                b'D' => 0x1a3954ff,
                b'S' => 0x747fbaff,
                b'V' => 0x485880ff,
                b'L' => 0xa8b9e5ff,
                b'A' => 0xd1deffff,
                b'W' => 0xf2faffff,
                b'T' => 0x30cebaff,
                b'M' => 0x71ffdaff,
                b'P' => 0xff859bff,
                b'O' => 0xff8259ff,
                b'Y' => 0xffdc7fff,
                b'.' => 0,
                _ => unreachable!(),
            };
            pixels.extend(c.to_be_bytes());
        }
    }
    pixels
}

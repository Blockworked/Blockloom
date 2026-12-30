//! Small nearest-filtered sprites, generated once when opening the match.
use super::*;
use bevy::image::ImageSampler;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

fn pixels(width: usize, height: usize, sample: impl Fn(usize, usize) -> u32) -> Image {
    let mut data = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let rgb = sample(x, y);
            let [_, r, g, b] = rgb.to_be_bytes();
            data.extend([r, g, b, if rgb == 0 { 0 } else { 255 }]);
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: width as u32,
            height: height as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        default(),
    );
    image.sampler = ImageSampler::nearest();
    image
}

pub(super) fn board(arena: &Arena) -> Image {
    let rows = &arena.rows;
    pixels(rows[0].len() * 24, rows.len() * 24, |x, y| {
        let (col, row) = (x / 24, y / 24);
        let (u, v) = (x % 24, y % 24);
        let tile = rows[row].as_bytes()[col];
        let variant = (col * 7 + row * 11 + col * row) % 5;
        if tile == b'#' {
            // Chamfered stone with a short, darker face towards the player.
            let edge = u.min(23 - u);
            return match (edge, v) {
                (0, _) | (_, 23) => 0x161d2c,
                (1, 0 | 22) => 0x222d40,
                (_, 20..) => 0x34435f,
                (_, 19) | (1, 2..=18) => 0x425371,
                (_, 0..=1) => 0x8293ae,
                (3..=7, 4) | (3..=4, 5) if variant == 0 => 0x71829e,
                (2..=4, 16) if variant == 2 => 0x465a79,
                _ => [0x566888, 0x596c8c, 0x526485, 0x526688, 0x596989][variant],
            };
        }
        if matches!(tile, b'=' | b'~') {
            let end = (u < 2 && (col == 0 || rows[row].as_bytes()[col - 1] != tile))
                || (u > 21 && rows[row].as_bytes().get(col + 1) != Some(&tile));
            match v {
                7..=16 if end => return 0xbda9fe,
                8 | 15 => return 0x9277ce,
                9..=14 if u % 6 == 1 => return 0x675495,
                6..=17 => return 0x392e56,
                _ => (),
            }
        }
        let shadow = row > 0 && rows[row - 1].as_bytes()[col] == b'#';
        match (u, v) {
            (_, 0..=2) if shadow => 0x171f32,
            (0, _) | (_, 0) => 0x20293c,
            (2, 2) => 0x43506a,
            _ if (col + row).is_multiple_of(2) => 0x2b3650,
            _ => 0x28324a,
        }
    })
}

fn glyph(rows: &[&str], palette: &[u32]) -> Image {
    pixels(rows[0].len(), rows.len(), |x, y| {
        match rows[y].as_bytes()[x] {
            b'.' => 0,
            i => palette[(i - b'0') as usize],
        }
    })
}

pub(super) fn runner(seat: usize) -> Image {
    let (ears, colours) = if seat == 0 {
        (
            [
                "...000....000.....",
                "...0310...0310....",
                "...0320...0320....",
                "...03200000320....",
            ],
            [0x0d1731, 0x1c78c5, 0x37beff, 0x9aeaff, 0xffffff],
        )
    } else {
        (
            [
                "..00..........00..",
                "..0300......0030..",
                "..03220000002230..",
                "..03222233222230..",
            ],
            [0x301936, 0xc64956, 0xff765f, 0xffb898, 0xffffff],
        )
    };
    glyph(
        &[
            ears[0],
            ears[1],
            ears[2],
            ears[3],
            "..03333333333320..",
            ".0322222222222220.",
            ".0322000000000220.",
            ".0320004000040020.",
            ".0320004000040020.",
            ".0120004000040020.",
            "..01200000000020..",
            ".000122222222100..",
            "03220113333310220.",
            "01200222333220110.",
            ".00.012222221000..",
            "....0011111100....",
            "...012100..01210..",
            "...00000...00000..",
        ],
        &colours,
    )
}

pub(super) fn star() -> Image {
    glyph(
        &[
            "........0........",
            ".......030.......",
            ".......030.......",
            "......03220......",
            "......03220......",
            "00000033222000000",
            "03333333222222220",
            ".032223322222210.",
            "..0322222222210..",
            "...03222222210...",
            "....032222210....",
            "...03222222210...",
            "...03222112210...",
            "...03211001110...",
            "..031100..00110..",
            "..0100......010..",
            "..00.........00..",
        ],
        &[0x6b351e, 0xe88821, 0xffc939, 0xfff7aa],
    )
}

pub(super) fn gate() -> Image {
    pixels(24, 24, |x, y| {
        let x = 2 * x as i32 - 23;
        let y = 2 * y as i32 - 23;
        let arc = x.signum() != y.signum();
        match x * x + y * y {
            0..=100 => 0x171432,
            101..=170 if arc => 0xb292ff,
            101..=230 => 0x643bb3,
            231..=340 => 0x211846,
            341..=440 if !arc => 0xf5eaff,
            341..=485 => 0xb59aff,
            486..=555 => 0x57329f,
            _ => 0,
        }
    })
}

pub(super) fn pointer() -> Image {
    glyph(
        &[
            "000000000",
            "011111110",
            ".0111110.",
            "..01110..",
            "...010...",
            "....0....",
        ],
        &[0x121c30, 0xffffff],
    )
}

pub(super) fn pad(pressed: bool) -> Image {
    pixels(24, 24, |x, y| {
        let (u, v) = (x.min(23 - x), y.min(23 - y));
        match u.min(v) {
            _ if u + v < 3 => 0,
            0..=1 if pressed => 0xe2ffdd,
            0..=1 => 0x143836,
            2..=3 => 0x76f1a2,
            4 if pressed => 0x248660,
            4 => 0xb0ffd3,
            _ if u >= 10 || v >= 10 => 0xe2ffdd,
            _ => 0x179969,
        }
    })
}

pub(super) fn barrier(open: bool) -> Image {
    pixels(24, 24, |x, y| {
        let v = y.min(23 - y);
        match v {
            0 | 3 => 0x1a1927,
            1..=2 if open => 0x76f1a2,
            1..=2 => 0xf4b147,
            _ if open => 0,
            _ if x.is_multiple_of(8) => 0x914727,
            _ if x % 8 > 5 => 0x171929,
            _ if (x + y) % 12 < 6 => 0xffae4c,
            _ => 0x462d35,
        }
    })
}

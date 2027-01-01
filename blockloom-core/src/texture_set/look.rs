//! Reading a map's pixels, and what they say of it. Values are the file's
//! own, 0 to 1, with no gamma taken off: whether they are a color or data is
//! for whoever uses them to know.

use super::{Channel, Green};
use image::{ColorType, DynamicImage, ImageDecoder, ImageReader};
use serde::{Deserialize, Serialize};
use std::io::Cursor;
use std::sync::Arc;

/// The biggest side that is read.
pub const LARGEST: u32 = 16384;
/// The most memory one picture may take while it is read.
const MEMORY: u64 = 3 << 30;

enum Pixels {
    Eight(Vec<u8>),
    Sixteen(Vec<u16>),
    Float(Vec<f32>),
}

/// A decoded picture with one to four channels. A copy shares its pixels.
#[derive(Clone)]
pub struct Picture {
    pub size: [u32; 2],
    /// As the file has them: 1 gray, 2 gray and alpha, 3 or 4.
    pub channels: usize,
    pixels: Arc<Pixels>,
    /// A color profile other than sRGB, which is not applied.
    pub profile: bool,
}

/// What a file is, for the extensions that are known and not read.
fn unread(name: &str) -> Option<&'static str> {
    let ext = name.rsplit('.').next().unwrap_or_default().to_lowercase();
    match ext.as_str() {
        "tif" | "tiff" => Some("TIFF pictures aren't read"),
        "psd" | "psb" => Some("Photoshop documents aren't read"),
        "sbsar" | "sbs" => Some("Substance materials aren't read"),
        "ktx2" | "basis" | "dds" => Some("GPU textures aren't read"),
        "svg" => Some("Vector pictures aren't read"),
        "blend" | "mtlx" | "usd" | "usda" | "usdc" | "tres" | "mat" => {
            Some("Another program's material isn't read, only its pictures are")
        }
        _ => None,
    }
}

/// The extensions of pictures a set is made from.
pub fn readable(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or_default().to_lowercase();
    [
        "png", "jpg", "jpeg", "tga", "bmp", "webp", "exr", "hdr", "gif",
    ]
    .contains(&ext.as_str())
}

/// Files that could have been meant as a map, readable or not.
pub fn mapish(name: &str) -> bool {
    readable(name) || unread(name).is_some()
}

/// Whether an embedded profile says it is sRGB.
fn srgb(profile: &[u8]) -> bool {
    let plain: Vec<u8> = profile.iter().copied().filter(|b| *b != 0).collect();
    plain.windows(4).any(|w| w.eq_ignore_ascii_case(b"sRGB"))
}

impl Picture {
    pub fn read(name: &str, bytes: &[u8]) -> Result<Self, String> {
        let name = super::file_name(name);
        if let Some(why) = unread(name) {
            return Err(format!("{name}: {why}. Save it as PNG, JPEG or EXR"));
        }
        if bytes.is_empty() {
            return Err(format!("{name} is empty"));
        }
        let bad = |e: image::ImageError| format!("{name} can't be read as a picture: {e}");
        let mut reader = ImageReader::new(Cursor::new(bytes));
        // The bytes say what it is. TGA has no mark of its own.
        reader = reader
            .with_guessed_format()
            .map_err(|e| format!("{name}: {e}"))?;
        if reader.format().is_none() {
            let ext = name.rsplit('.').next().unwrap_or_default();
            let format = image::ImageFormat::from_extension(ext)
                .ok_or_else(|| format!("{name} isn't a picture that can be read"))?;
            reader.set_format(format);
        }
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(LARGEST);
        limits.max_image_height = Some(LARGEST);
        limits.max_alloc = Some(MEMORY);
        reader.limits(limits);
        let mut decoder = reader.into_decoder().map_err(bad)?;
        let profile = decoder.icc_profile().ok().flatten();
        let gray = matches!(
            decoder.color_type(),
            ColorType::L8 | ColorType::L16 | ColorType::La8 | ColorType::La16
        );
        let image = DynamicImage::from_decoder(decoder).map_err(bad)?;
        let size = [image.width(), image.height()];
        if size.contains(&0) {
            return Err(format!("{name} has no pixels"));
        }
        let (channels, pixels) = match image {
            DynamicImage::ImageLuma8(i) => (1, Pixels::Eight(i.into_raw())),
            DynamicImage::ImageLumaA8(i) => (2, Pixels::Eight(i.into_raw())),
            DynamicImage::ImageRgb8(i) => (3, Pixels::Eight(i.into_raw())),
            DynamicImage::ImageRgba8(i) => (4, Pixels::Eight(i.into_raw())),
            DynamicImage::ImageLuma16(i) => (1, Pixels::Sixteen(i.into_raw())),
            DynamicImage::ImageLumaA16(i) => (2, Pixels::Sixteen(i.into_raw())),
            DynamicImage::ImageRgb16(i) => (3, Pixels::Sixteen(i.into_raw())),
            DynamicImage::ImageRgba16(i) => (4, Pixels::Sixteen(i.into_raw())),
            DynamicImage::ImageRgb32F(i) => (3, Pixels::Float(i.into_raw())),
            other => (4, Pixels::Float(other.to_rgba32f().into_raw())),
        };
        Ok(Self {
            size,
            channels,
            pixels: Arc::new(pixels),
            profile: !gray && profile.is_some_and(|p| !srgb(&p)),
        })
    }

    /// A picture out of 8-bit RGB, for what was made here.
    pub fn of_rgb(size: [u32; 2], rgb: Vec<u8>) -> Self {
        Self {
            size,
            channels: 3,
            pixels: Arc::new(Pixels::Eight(rgb)),
            profile: false,
        }
    }

    pub fn bits(&self) -> u8 {
        match *self.pixels {
            Pixels::Eight(_) => 8,
            Pixels::Sixteen(_) => 16,
            Pixels::Float(_) => 32,
        }
    }

    /// Whether its numbers are light itself rather than sRGB steps.
    pub fn linear(&self) -> bool {
        matches!(*self.pixels, Pixels::Float(_))
    }

    fn raw(&self, at: usize) -> f32 {
        match &*self.pixels {
            Pixels::Eight(p) => f32::from(p[at]) / 255.0,
            Pixels::Sixteen(p) => f32::from(p[at]) / 65535.0,
            Pixels::Float(p) => match p[at].is_finite() {
                true => p[at],
                false => 0.0,
            },
        }
    }

    /// One pixel as RGBA. Gray goes in all three, and alpha is one where the
    /// file has none.
    pub fn at(&self, x: u32, y: u32) -> [f32; 4] {
        let n = (y as usize * self.size[0] as usize + x as usize) * self.channels;
        match self.channels {
            1 => {
                let v = self.raw(n);
                [v, v, v, 1.0]
            }
            2 => {
                let v = self.raw(n);
                [v, v, v, self.raw(n + 1)]
            }
            3 => [self.raw(n), self.raw(n + 1), self.raw(n + 2), 1.0],
            _ => [0, 1, 2, 3].map(|c| self.raw(n + c)),
        }
    }

    pub fn has(&self, channel: Channel) -> bool {
        channel != Channel::A || self.channels == 2 || self.channels == 4
    }

    /// A small stand-in to look at a set by, the mean of what each of its
    /// pixels covers. Nothing is ever made from one.
    pub fn reduced(&self, cap: u32) -> Self {
        let size = super::make::fitted(self.size, cap);
        if size == self.size {
            return self.clone();
        }
        let (c, [w, h]) = (self.channels, self.size);
        let from =
            |n: u32, new: u32, old: u32| (u64::from(n) * u64::from(old) / u64::from(new)) as u32;
        let mut out = Vec::with_capacity((size[0] * size[1]) as usize * c);
        for y in 0..size[1] {
            let rows = from(y, size[1], h)..from(y + 1, size[1], h).max(from(y, size[1], h) + 1);
            for x in 0..size[0] {
                let left = from(x, size[0], w);
                let cols = left..from(x + 1, size[0], w).max(left + 1);
                let mut sum = [0.0f32; 4];
                for sy in rows.clone() {
                    for sx in cols.clone() {
                        let n = (sy as usize * w as usize + sx as usize) * c;
                        for (k, sum) in sum.iter_mut().take(c).enumerate() {
                            *sum += self.raw(n + k);
                        }
                    }
                }
                let count = (rows.len() * cols.len()) as f32;
                out.extend(sum.iter().take(c).map(|v| v / count));
            }
        }
        let pixels = match self.linear() {
            true => Pixels::Float(out),
            false => Pixels::Eight(out.iter().map(|v| (v * 255.0).round() as u8).collect()),
        };
        Self {
            size,
            channels: c,
            pixels: Arc::new(pixels),
            profile: self.profile,
        }
    }
}

/// What a map's pixels come to. Small enough to keep with the import.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Facts {
    pub size: [u32; 2],
    pub bits: u8,
    pub channels: u8,
    /// Red, green and blue are the same everywhere.
    pub gray: bool,
    /// Alpha is something other than solid.
    pub alpha: bool,
    pub low: [f32; 4],
    pub high: [f32; 4],
    pub mean: [f32; 4],
    /// How much of it could be normals, 0 to 1.
    pub normals: f32,
    /// Blue is left out of a normal map, as in two-channel ones.
    pub flat_blue: bool,
    /// Above 0 green points up the image, below 0 down it. How near to 1 is
    /// how well the slopes bear it out. `None` where they can't say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green_up: Option<f32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub profile: bool,
}

/// From here on slopes are taken as saying which way green points.
pub const TELLING: f32 = 0.25;

impl Facts {
    /// Which way green points, going by the slopes.
    pub fn green(&self) -> Option<Green> {
        let up = self.green_up?;
        match up {
            v if v >= TELLING => Some(Green::OpenGl),
            v if v <= -TELLING => Some(Green::DirectX),
            _ => None,
        }
    }

    pub fn constant(&self, channel: Channel) -> Option<f32> {
        let n = channel.index();
        (self.high[n] - self.low[n] < 1.5 / 255.0).then_some(self.mean[n])
    }
}

/// How many spots a side are looked at.
const SPOTS: u32 = 512;

pub fn facts(picture: &Picture) -> Facts {
    let [w, h] = picture.size;
    let step = (w.max(h) / SPOTS).max(1) as usize;
    let (mut low, mut high) = ([f32::INFINITY; 4], [f32::NEG_INFINITY; 4]);
    let (mut sum, mut count) = ([0f64; 4], 0f64);
    let (mut gray, mut like, mut blue) = (true, 0f64, 0f64);
    let same = 1.5 / 255.0;
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let p = picture.at(x, y);
            for c in 0..4 {
                low[c] = low[c].min(p[c]);
                high[c] = high[c].max(p[c]);
                sum[c] += f64::from(p[c]);
            }
            gray &= (p[0] - p[1]).abs() < same && (p[1] - p[2]).abs() < same;
            let n = [0, 1].map(|c| p[c] * 2.0 - 1.0);
            let flat = n[0] * n[0] + n[1] * n[1];
            // A unit vector that leans out of the surface.
            let z = p[2] * 2.0 - 1.0;
            like += f64::from(u8::from(
                z > 0.05 && ((flat + z * z).sqrt() - 1.0).abs() < 0.12,
            ));
            blue += f64::from(u8::from(flat < 1.02));
            count += 1.0;
        }
    }
    let mean = sum.map(|s| (s / count) as f32);
    let bare = (high[2] - low[2] < same) && (low[2] < 0.05 || low[2] > 0.95);
    // Two channels about the middle, and nothing in the third.
    let flat_blue = bare
        && !gray
        && blue / count > 0.99
        && (mean[0] - 0.5).abs() < 0.1
        && (mean[1] - 0.5).abs() < 0.1;
    let normals = match (gray, flat_blue) {
        (true, _) => 0.0,
        (_, true) => 0.9,
        _ => (like / count) as f32,
    };
    Facts {
        size: picture.size,
        bits: picture.bits(),
        channels: picture.channels as u8,
        gray,
        alpha: picture.has(Channel::A) && low[3] < 1.0 - same,
        low,
        high,
        mean,
        normals,
        flat_blue,
        green_up: (normals > 0.5).then(|| green_up(picture)).flatten(),
        profile: picture.profile,
    }
}

/// Slopes of one surface have to agree: how its tilt to the right changes
/// down the image is how its tilt down the image changes to the right. Read
/// with green the wrong way up, they disagree everywhere.
fn green_up(picture: &Picture) -> Option<f32> {
    let [w, h] = picture.size;
    if w < 4 || h < 4 {
        return None;
    }
    // Slope to the right, and along green, at a pixel.
    let slope = |x: u32, y: u32| {
        let p = picture.at(x, y);
        let (nx, ny) = (f64::from(p[0]) * 2.0 - 1.0, f64::from(p[1]) * 2.0 - 1.0);
        let nz = (1.0 - nx * nx - ny * ny).max(0.01).sqrt();
        [nx / nz, ny / nz]
    };
    let step = (w.max(h) / SPOTS).max(1) as usize;
    let (mut both, mut down, mut right) = (0f64, 0f64, 0f64);
    for y in (1..h - 1).step_by(step) {
        for x in (1..w - 1).step_by(step) {
            let a = slope(x, y + 1)[0] - slope(x, y - 1)[0];
            let b = slope(x + 1, y)[1] - slope(x - 1, y)[1];
            both += a * b;
            down += a * a;
            right += b * b;
        }
    }
    // Ridges that all run one way leave nothing to compare.
    let count = f64::from(w / step as u32) * f64::from(h / step as u32);
    let least = count * 1e-5;
    if down < least || right < least {
        return None;
    }
    Some((-both / (down * right).sqrt()) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bumps(size: u32, green: Green) -> Picture {
        let high = |x: f32, y: f32| {
            (x * 0.21).sin() * (y * 0.13).cos() * 3.0 + ((x * 0.05 + y * 0.11).sin()) * 4.0
        };
        let mut rgb = Vec::new();
        for y in 0..size {
            for x in 0..size {
                let (x, y) = (x as f32, y as f32);
                let sx = (high(x + 1.0, y) - high(x - 1.0, y)) / 2.0;
                let down = (high(x, y + 1.0) - high(x, y - 1.0)) / 2.0;
                // Up the image is the other way from down it.
                let g = match green {
                    Green::OpenGl => down,
                    Green::DirectX => -down,
                };
                let n = glam::Vec3::new(-sx, g, 1.0).normalize();
                rgb.extend(
                    n.to_array()
                        .map(|v| ((v * 0.5 + 0.5) * 255.0).round() as u8),
                );
            }
        }
        Picture::of_rgb([size, size], rgb)
    }

    #[test]
    fn slopes_say_which_way_green_points() {
        for green in [Green::OpenGl, Green::DirectX] {
            let facts = facts(&bumps(128, green));
            assert!(facts.normals > 0.99, "{facts:?}");
            assert_eq!(facts.green(), Some(green));
            assert!(facts.green_up.unwrap().abs() > 0.9, "{facts:?}");
        }
    }

    #[test]
    fn ridges_that_run_one_way_say_nothing_of_green() {
        let mut rgb = Vec::new();
        for _ in 0..64 {
            for x in 0..64u32 {
                let lean = if x % 16 < 12 { 0.3f32 } else { -0.7 };
                let n = [lean, 0.0, (1.0 - lean * lean).sqrt()];
                rgb.extend(n.map(|v| ((v * 0.5 + 0.5) * 255.0).round() as u8));
            }
        }
        let facts = facts(&Picture::of_rgb([64, 64], rgb));
        assert!(facts.normals > 0.99);
        assert_eq!(facts.green_up, None);
    }

    #[test]
    fn colors_and_grays_are_no_normals() {
        let gray = Picture::of_rgb([8, 8], (0..64u8).flat_map(|v| [v * 3; 3]).collect());
        let facts = facts(&gray);
        assert!(facts.gray && facts.normals == 0.0);
        assert_eq!(facts.constant(Channel::R), None);
        let brick = super::facts(&Picture::of_rgb([8, 8], [150, 70, 50].repeat(64)));
        assert!(brick.normals < 0.1 && !brick.gray, "{brick:?}");
        assert!(brick.constant(Channel::R).is_some());
    }

    #[test]
    fn what_cannot_be_read_says_why() {
        for (name, bytes, word) in [
            ("a.tif", &b"II*\0"[..], "TIFF"),
            ("a.png", &b""[..], "empty"),
            ("a.png", &b"\x89PNG\r\n\x1a\n broken"[..], "can't be read"),
            ("a.jpg", &b"not a picture at all"[..], "can't be read"),
            ("a.sbsar", &b"7z"[..], "Substance"),
        ] {
            let why = Picture::read(name, bytes).err().unwrap();
            assert!(why.contains(word) && why.contains(name), "{why}");
        }
    }
}

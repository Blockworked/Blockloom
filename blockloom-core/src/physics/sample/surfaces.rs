//! Small pictures for walls, drawn here so that samples carry no files of
//! someone else's. They are pale, and take their color from what wears them.

use crate::material::{SurfaceMaterial, TextureSampler};
use image::{GrayImage, ImageFormat, Luma};
use std::io::Cursor;

const WIDE: u32 = 256;

pub(super) const TILES: &str = "assets/textures/worn-tiles.png";
pub(super) const PLATES: &str = "assets/textures/riveted-plates.png";

/// A number from 0 to 1 for a spot, always the same one.
fn grain(x: u32, y: u32, seed: u32) -> f32 {
    let mut h = x
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(y.wrapping_mul(0x85EB_CA77))
        .wrapping_add(seed.wrapping_mul(0xC2B2_AE3D));
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    ((h ^ (h >> 15)) & 0xFFFF) as f32 / 65535.0
}

/// Soft patches that meet at the picture's edges.
fn patches(x: u32, y: u32, size: u32, seed: u32) -> f32 {
    let n = WIDE / size;
    let (cx, cy) = (x / size, y / size);
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let fx = ease((x % size) as f32 / size as f32);
    let fy = ease((y % size) as f32 / size as f32);
    let at = |dx, dy| grain((cx + dx) % n, (cy + dy) % n, seed);
    let top = at(0, 0) * (1.0 - fx) + at(1, 0) * fx;
    let low = at(0, 1) * (1.0 - fx) + at(1, 1) * fx;
    top * (1.0 - fy) + low * fy
}

fn picture(shade: impl Fn(u32, u32) -> f32) -> Vec<u8> {
    let made = GrayImage::from_fn(WIDE, WIDE, |x, y| {
        Luma([(shade(x, y).clamp(0.0, 1.0) * 255.0) as u8])
    });
    let mut out = Cursor::new(Vec::new());
    // Writing into memory can't fail.
    let _ = made.write_to(&mut out, ImageFormat::Png);
    out.into_inner()
}

/// Two by two tiles with joints between them.
fn tiles() -> Vec<u8> {
    picture(|x, y| {
        let size = WIDE / 4;
        let (tx, ty) = (x % size, y % size);
        let rim = tx.min(size - 1 - tx).min(ty).min(size - 1 - ty);
        let worn = 0.18 * patches(x, y, 32, 3) + 0.06 * grain(x, y, 5);
        match rim {
            0 | 1 => 0.34 + worn * 0.5,
            2 | 3 => 0.95 - worn * 0.5,
            _ => 0.72 + 0.16 * grain(x / size, y / size, 9) - worn,
        }
    })
}

/// One plate with a seam round it and rivets along the seam.
fn plates() -> Vec<u8> {
    picture(|x, y| {
        let size = WIDE / 2;
        let (tx, ty) = (x % size, y % size);
        let rim = tx.min(size - 1 - tx).min(ty).min(size - 1 - ty);
        let brushed = 0.1 * grain(0, y, 11) + 0.12 * patches(x, y, 64, 13);
        let near = |v: u32| (v % 32) as f32 - 16.0;
        let along = if tx.min(size - 1 - tx) < ty.min(size - 1 - ty) {
            near(ty)
        } else {
            near(tx)
        };
        let rivet = (along.powi(2) + (rim as f32 - 9.0).powi(2)).sqrt();
        if rim < 2 {
            0.3
        } else if rivet < 3.2 {
            1.0 - rivet * 0.06
        } else if rivet < 4.6 {
            0.5
        } else {
            0.84 - brushed
        }
    })
}

pub(super) fn files() -> Vec<(String, Vec<u8>)> {
    vec![(TILES.into(), tiles()), (PLATES.into(), plates())]
}

/// A surface with one of the pictures on it, as big as it is in the world
/// whatever it is on.
pub(super) fn dressed(picture: &str, roughness: f32, metallic: f32) -> SurfaceMaterial {
    SurfaceMaterial {
        albedo_texture: picture.to_string(),
        sampler: TextureSampler::Repeat,
        box_projection: true,
        texel_density: 0.5,
        anisotropy: 8,
        roughness,
        metallic,
        ..SurfaceMaterial::default()
    }
}

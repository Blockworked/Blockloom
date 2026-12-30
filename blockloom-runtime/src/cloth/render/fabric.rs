//! A woven tint, alternating checks and a stitched hem in the sheet's rest UVs.
use super::*;
use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use blockloom_core::physics::cloth::DeformableSurface;

#[derive(Default)]
pub(super) struct Patterns {
    dyes: [Option<AssetId<Image>>; 2],
    threads: Option<AssetId<Image>>,
}

// Cache IDs only. The last material to go releases the immutable pattern.
fn texture(
    images: &mut Assets<Image>,
    slot: &mut Option<AssetId<Image>>,
    checker: Option<bool>,
) -> Handle<Image> {
    slot.and_then(|id| images.get_strong_handle(id))
        .unwrap_or_else(|| {
            let texture = images.add(pattern(checker));
            *slot = Some(texture.id());
            texture
        })
}

pub(super) fn material(
    spec: &DeformableSurface,
    images: &mut Assets<Image>,
    patterns: &mut Patterns,
) -> StandardMaterial {
    StandardMaterial {
        base_color: crate::world::parse_color(&spec.color),
        base_color_texture: Some(texture(
            images,
            &mut patterns.dyes[spec.checker as usize],
            Some(spec.checker),
        )),
        // With tangents, Bevy reverses the back-face normal in its normal map path.
        normal_map_texture: Some(texture(images, &mut patterns.threads, None)),
        double_sided: true,
        cull_mode: None,
        perceptual_roughness: 0.92,
        reflectance: 0.32,
        ..default()
    }
}

fn pattern(checker: Option<bool>) -> Image {
    const N: usize = 128;
    let mut data = Vec::with_capacity(N * N * 4);
    for y in 0..N {
        for x in 0..N {
            let warp = (x / 2 + y / 2) % 2 == 0;
            let thread = if warp { x } else { y };
            let Some(checker) = checker else {
                let slope = if thread % 2 == 0 { 121 } else { 134 };
                let (u, v) = if warp { (slope, 128) } else { (128, slope) };
                data.extend_from_slice(&[u, v, 255, 255]);
                continue;
            };
            let (u, v) = (x.min(N - 1 - x), y.min(N - 1 - y));
            let edge = u.min(v);
            let dye = if edge == 2 && (if u < v { y } else { x }) % 6 < 4 {
                254
            } else if edge < 4 {
                117
            } else if checker && (x / 16 + y / 16) % 2 == 1 {
                149
            } else {
                247
            };
            let shade = dye - (thread % 2) as u8 * 13;
            data.extend_from_slice(&[shade, shade, shade, 255]);
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: N as u32,
            height: N as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    );
    // Average in linear light so distant threads don't shimmer.
    let pixels = image.data.as_mut().unwrap();
    let mut start = 0;
    let mut width = N;
    while width > 1 {
        for y in (0..width).step_by(2) {
            for x in (0..width).step_by(2) {
                let i = start + 4 * (y * width + x);
                let j = i + 4 * width;
                let pixel = [0, 1, 2, 3].map(|channel| {
                    let sum: u16 = [i, i + 4, j, j + 4]
                        .map(|k| u16::from(pixels[k + channel]))
                        .into_iter()
                        .sum();
                    ((sum + 2) / 4) as u8
                });
                pixels.extend_from_slice(&pixel);
            }
        }
        start += width * width * 4;
        width /= 2;
    }
    image.texture_descriptor.mip_level_count = N.ilog2() + 1;
    image
        .texture_descriptor
        .usage
        .remove(TextureUsages::COPY_DST);
    image.sampler = ImageSampler::linear();
    image
}

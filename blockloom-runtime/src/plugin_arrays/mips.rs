//! Minification for repeating albedo. Each array layer has its own pyramid.
use super::{Image, TextureDimension, TextureFormat};
use bevy::render::render_resource::{TextureDataOrder, TextureUsages};

pub(super) const BYTE_LIMIT: usize = 256 * 1024 * 1024;

/// Keep authored mip chains and formats that cannot be averaged as RGBA.
pub(super) fn generate(image: &mut Image) {
    let desc = &mut image.texture_descriptor;
    // A mutable GPU image refreshes only level zero. Recreate the full chain
    // on reload instead. wgpu adds COPY_DST for the initial upload.
    if desc.mip_level_count > 1 {
        desc.usage.remove(TextureUsages::COPY_DST);
        return;
    }
    if desc.dimension != TextureDimension::D2
        || desc.mip_level_count != 1
        || !matches!(
            desc.format,
            TextureFormat::Rgba8UnormSrgb | TextureFormat::Rgba8Unorm
        )
    {
        return;
    }
    let (w, h, count) = (
        desc.size.width as usize,
        desc.size.height as usize,
        desc.size.depth_or_array_layers as usize,
    );
    let Some((levels, stride)) = layout(w, h, count) else {
        return;
    };
    let Some(data) = image.data.as_mut() else {
        return;
    };
    let base = w * h * 4;
    let bytes = stride * count;
    if data.len() != base * count || data.try_reserve_exact(bytes - data.len()).is_err() {
        return;
    }
    data.resize(bytes, 0);
    let srgb = desc.format == TextureFormat::Rgba8UnormSrgb;
    static SRGB: std::sync::LazyLock<[f32; 256]> =
        std::sync::LazyLock::new(|| std::array::from_fn(|i| linear(i as f32 / 255.)));
    static UNORM: std::sync::LazyLock<[f32; 256]> =
        std::sync::LazyLock::new(|| std::array::from_fn(|i| i as f32 / 255.));
    let colors = if srgb { &*SRGB } else { &*UNORM };
    // Work backwards so the expanded layer never overwrites unread base pixels.
    for layer in (0..count).rev() {
        let start = layer * stride;
        data.copy_within(layer * base..(layer + 1) * base, start);
        let mut chain = &mut data[start..start + stride];
        let (mut width, mut height) = (w, h);
        for _ in 1..levels {
            let (previous, rest) = chain.split_at_mut(width * height * 4);
            let (nw, nh) = ((width / 2).max(1), (height / 2).max(1));
            reduce(
                previous,
                &mut rest[..nw * nh * 4],
                [width, height],
                [nw, nh],
                srgb,
                colors,
            );
            chain = rest;
            (width, height) = (nw, nh);
        }
    }
    image.data_order = TextureDataOrder::LayerMajor;
    desc.mip_level_count = levels;
    desc.usage.remove(TextureUsages::COPY_DST);
}

fn layout(w: usize, h: usize, count: usize) -> Option<(u32, usize)> {
    if w == 0 || h == 0 || count == 0 || w.max(h) == 1 {
        return None;
    }
    let levels = w.max(h).ilog2() + 1;
    let mut bytes = 0;
    for level in 0..levels {
        let pixels = (w >> level).max(1).checked_mul((h >> level).max(1))?;
        if pixels > (BYTE_LIMIT / count - bytes) / 4 {
            return None;
        }
        bytes += pixels * 4;
    }
    Some((levels, bytes))
}

fn linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn encode(c: f32, srgb: bool) -> u8 {
    let value = if !srgb {
        c
    } else if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1. / 2.4) - 0.055
    };
    (value * 255.).round() as u8
}

// Odd extents share the boundary texel in proportion to its overlap.
fn footprint(i: usize, old: usize, new: usize) -> impl Iterator<Item = (usize, f32)> {
    let lo = (i as u64) * old as u64;
    let hi = lo + old as u64;
    let step = new as u64;
    (lo / step..hi.div_ceil(step)).map(move |j| {
        let overlap = hi.min((j + 1) * step) - lo.max(j * step);
        (j as usize, overlap as f32)
    })
}

fn reduce(
    src: &[u8],
    dst: &mut [u8],
    [w, h]: [usize; 2],
    [nw, nh]: [usize; 2],
    srgb: bool,
    colors: &[f32; 256],
) {
    for y in 0..nh {
        for x in 0..nw {
            let mut rgb = [0.; 3];
            let mut alpha = 0.;
            for (sy, wy) in footprint(y, h, nh) {
                for (sx, wx) in footprint(x, w, nw) {
                    let i = (sy * w + sx) * 4;
                    let a = src[i + 3] as f32 * wx * wy;
                    alpha += a;
                    for c in 0..3 {
                        rgb[c] += colors[src[i + c] as usize] * a;
                    }
                }
            }
            let out = &mut dst[(y * nw + x) * 4..][..4];
            if alpha > 0. {
                for c in 0..3 {
                    out[c] = encode(rgb[c] / alpha, srgb);
                }
            } else {
                out[..3].fill(0);
            }
            out[3] = (alpha / (w * h) as f32).round() as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::from_bytes;
    use super::*;

    #[test]
    fn independent_layers_filter_in_linear_light_and_keep_the_original_texels() {
        let a = [255, 0, 0, 255];
        let b = [0, 0, 255, 255];
        let c = [255, 0, 255, 0];
        let d = [0, 255, 0, 255];
        let base = [a, b, b, a, c, d, d, c].concat();
        let image = from_bytes(2, 2, 2, base.clone());
        assert_eq!(image.texture_descriptor.mip_level_count, 2);
        assert_eq!(image.data_order, TextureDataOrder::LayerMajor);
        assert!(
            !image
                .texture_descriptor
                .usage
                .contains(TextureUsages::COPY_DST)
        );
        let bytes = image.data.unwrap();
        assert_eq!(&bytes[..16], &base[..16]);
        assert_eq!(&bytes[16..20], &[188, 0, 188, 255]);
        assert_eq!(&bytes[20..36], &base[16..]);
        assert_eq!(&bytes[36..], &[0, 255, 0, 128]);
    }

    #[test]
    fn both_odd_edges_reach_the_last_level_even_on_a_thin_strip() {
        for (w, h) in [(5, 1), (1, 5), (5, 3), (3, 5)] {
            let mut pixels = vec![];
            for y in 0..h {
                for x in 0..w {
                    let j = if w == 5 { x } else { y };
                    pixels.extend_from_slice(&[
                        u8::from(j == 0) * 255,
                        u8::from(j == 2) * 255,
                        u8::from(j == 4) * 255,
                        255,
                    ]);
                }
            }
            let mut image = from_bytes(w, h, 1, pixels.clone());
            assert_eq!(image.texture_descriptor.mip_level_count, 3);
            let data = image.data.as_ref().unwrap();
            assert_eq!(&data[..pixels.len()], &pixels);
            assert_eq!(
                &data[pixels.len()..],
                &[170, 124, 0, 255, 0, 124, 170, 255, 124, 124, 124, 255]
            );
            let authored = data.clone();
            generate(&mut image);
            assert_eq!(image.data.unwrap(), authored);
        }
    }

    #[test]
    fn skips_bad_data_and_respects_the_whole_stack_byte_limit() {
        assert_eq!(layout(1, 1, 1), None);
        assert_eq!(layout(usize::MAX, usize::MAX, 2), None);
        assert_eq!(layout(512, 512, 256), None);
        assert_eq!(layout(512, 512, 192), Some((10, 1_398_100)));
        let mut image = Image::default();
        image.texture_descriptor.size.width = 2;
        image.texture_descriptor.format = TextureFormat::Rgba8Unorm;
        image.data = Some(vec![0; 4]);
        generate(&mut image);
        assert_eq!(image.texture_descriptor.mip_level_count, 1);
        image.data = Some(vec![0, 100, 255, 255, 255, 100, 0, 255]);
        generate(&mut image);
        assert_eq!(image.texture_descriptor.mip_level_count, 2);
        assert_eq!(&image.data.unwrap()[8..], &[128, 100, 128, 255]);
    }
}

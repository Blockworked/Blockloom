//! How far two sets of pictures of the same track are apart.

use image::{GrayImage, Luma, Rgb, RgbImage};
use serde::Serialize;
use std::path::Path;

/// A difference in any channel over this can be seen side by side.
const SEEN: u8 = 24;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Apart {
    pub name: String,
    /// Root mean square over all channels, out of 255, and the same in dB.
    pub rms: f64,
    pub psnr: f64,
    /// Share of pixels that differ by more than can be overlooked.
    pub over: f64,
    /// Share of pixels where one picture shows a surface and the other the
    /// sky behind it, by a margin of more than one pixel.
    pub holes: f64,
    pub worst: u8,
}

/// Compares two pictures, and paints where they differ.
pub fn pictures(name: &str, a: &RgbImage, b: &RgbImage) -> Result<(Apart, GrayImage), String> {
    if a.dimensions() != b.dimensions() {
        return Err(format!("{name} isn't the same size twice"));
    }
    let (width, height) = a.dimensions();
    let mut map = GrayImage::new(width, height);
    let (mut square, mut over, mut holes, mut worst) = (0.0f64, 0usize, 0usize, 0u8);
    // What `p` looks like somewhere within a pixel of (x, y).
    let near = |image: &RgbImage, x: u32, y: u32, p: &Rgb<u8>| {
        (y.saturating_sub(1)..(y + 2).min(height)).any(|v| {
            (x.saturating_sub(1)..(x + 2).min(width)).any(|u| gap(image.get_pixel(u, v), p) <= SEEN)
        })
    };
    for (x, y, p) in a.enumerate_pixels() {
        let q = b.get_pixel(x, y);
        let most = gap(p, q);
        square += (0..3)
            .map(|i| (f64::from(p[i]) - f64::from(q[i])).powi(2))
            .sum::<f64>();
        worst = worst.max(most);
        map.put_pixel(x, y, Luma([most.saturating_mul(4)]));
        if most > SEEN {
            over += 1;
            // An edge that moved by less than a pixel is in the other picture
            // right beside this one. A hole isn't.
            if !near(b, x, y, p) && !near(a, x, y, q) {
                holes += 1;
            }
        }
    }
    let count = f64::from(width) * f64::from(height);
    let rms = (square / (count * 3.0)).sqrt();
    Ok((
        Apart {
            name: name.to_string(),
            rms,
            psnr: 20.0 * (255.0 / rms.max(1e-3)).log10(),
            over: over as f64 / count,
            holes: holes as f64 / count,
            worst,
        },
        map,
    ))
}

fn gap(p: &Rgb<u8>, q: &Rgb<u8>) -> u8 {
    (0..3).map(|i| p[i].abs_diff(q[i])).max().unwrap_or(0)
}

/// Every picture both folders have.
pub fn folders(a: &Path, b: &Path, out: &Path) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut names: Vec<String> = std::fs::read_dir(a)
        .map_err(|e| format!("{}: {e}", a.display()))?
        .flatten()
        .map(|file| file.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".png") && b.join(name).is_file())
        .collect();
    names.sort();
    if names.is_empty() {
        return Err("The folders have no pictures in common: play the same track in both".into());
    }
    let read = |path: &Path| {
        (image::open(path).map(|image| image.into_rgb8()))
            .map_err(|e| format!("{}: {e}", path.display()))
    };
    let mut all = Vec::new();
    for name in &names {
        let (apart, map) = pictures(name, &read(&a.join(name))?, &read(&b.join(name))?)?;
        println!(
            "{name}: {:.2} rms, {:.1} dB, {:.3}% seen, {:.4}% holes",
            apart.rms,
            apart.psnr,
            apart.over * 100.0,
            apart.holes * 100.0
        );
        map.save(out.join(format!("apart-{name}")))
            .map_err(|e| e.to_string())?;
        all.push(apart);
    }
    let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
    std::fs::write(out.join("apart.json"), text).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slab(shift: u32) -> RgbImage {
        RgbImage::from_fn(64, 64, |x, _| match x < 32 + shift {
            true => Rgb([120, 90, 60]),
            false => Rgb([150, 190, 240]),
        })
    }

    #[test]
    fn an_edge_half_a_pixel_off_is_no_hole_and_a_hole_is() {
        let (apart, _) = pictures("edge", &slab(0), &slab(1)).unwrap();
        assert!(apart.over > 0.0 && apart.holes == 0.0, "{apart:?}");
        let mut holed = slab(0);
        for y in 20..25 {
            for x in 10..15 {
                holed.put_pixel(x, y, Rgb([150, 190, 240]));
            }
        }
        let (apart, _) = pictures("hole", &slab(0), &holed).unwrap();
        assert!(apart.holes > 0.0, "{apart:?}");
    }
}

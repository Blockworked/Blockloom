//! One project image supplies the launcher, adaptive foreground and themed mask.
use image::{Rgba, RgbaImage};
use std::{fs, path::Path};

fn intensity(p: &Rgba<u8>) -> u32 {
    (u32::from(p[0]) * 54 + u32::from(p[1]) * 183 + u32::from(p[2]) * 19) / 256
}

// Use a contrasting backing for transparent art. Opaque art gets a tonal mask.
fn layers(source: &RgbaImage, side: u32) -> (RgbaImage, RgbaImage, bool) {
    let logo = image::imageops::resize(
        source,
        side / 2,
        side / 2,
        image::imageops::FilterType::Lanczos3,
    );
    let mut foreground = RgbaImage::new(side, side);
    let inset = i64::from((side - logo.width()) / 2);
    image::imageops::overlay(&mut foreground, &logo, inset, inset);
    let mut weight = 0_u64;
    let mut light = 0_u64;
    for p in logo.pixels() {
        weight += u64::from(p[3]);
        light += u64::from(p[3]) * u64::from(intensity(p));
    }
    let bright = light > weight * 150;
    let opaque = weight > u64::from(logo.width()) * u64::from(logo.height()) * 244;
    let mut themed = foreground.clone();
    for p in themed.pixels_mut() {
        let mut alpha = u32::from(p[3]);
        if opaque {
            let luma = intensity(p);
            let contrast = if bright { 255 - luma } else { luma };
            alpha = alpha * (50 + contrast * 205 / 255) / 255;
        }
        *p = Rgba([255, 255, 255, alpha as u8]);
    }
    (foreground, themed, bright)
}

pub(super) fn write(res: &Path, icons: &[(String, Vec<u8>)]) -> Result<(), String> {
    let mut bright = false;
    for (folder, png) in icons {
        let dir = res.join(folder);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        fs::write(dir.join("ic_launcher.png"), png).map_err(|e| e.to_string())?;
        let source = image::load_from_memory(png)
            .map_err(|e| format!("Invalid launcher icon ({e}): select a new game icon"))?
            .to_rgba8();
        // The legacy icon is 48 dp. Adaptive layers span 108 dp.
        let (foreground, themed, light) = layers(&source, source.width() * 108 / 48);
        bright = light;
        foreground
            .save(dir.join("game_foreground.png"))
            .map_err(|e| e.to_string())?;
        themed
            .save(dir.join("game_monochrome.png"))
            .map_err(|e| e.to_string())?;
    }

    let background = if bright { "#24262B" } else { "#FFFFFF" };
    let values = res.join("values");
    fs::create_dir_all(&values).map_err(|e| e.to_string())?;
    fs::write(
        values.join("colors.xml"),
        format!(r#"<resources><color name="game_background">{background}</color></resources>"#),
    )
    .map_err(|e| e.to_string())?;
    let dir = res.join("mipmap-anydpi-v26");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    fs::write(
        dir.join("ic_launcher.xml"),
        r#"<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@color/game_background"/>
    <foreground android:drawable="@mipmap/game_foreground"/>
    <monochrome android:drawable="@mipmap/game_monochrome"/>
</adaptive-icon>"#,
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparent_art_keeps_the_same_silhouette_on_themed_launchers() {
        let mut icon = RgbaImage::new(48, 48);
        for x in 10..38 {
            for y in 10..38 {
                icon.put_pixel(x, y, Rgba([224, 241, 251, 255]));
            }
        }
        let (art, mask, bright) = layers(&icon, 108);
        assert!(bright);
        assert_eq!(art.dimensions(), (108, 108));
        assert!(art.pixels().zip(mask.pixels()).all(|(a, m)| a[3] == m[3]));
        assert_eq!(mask.get_pixel(0, 0)[3], 0);
        assert_eq!(mask.get_pixel(54, 54)[3], 255);
    }

    #[test]
    fn opaque_art_keeps_detail_in_the_monochrome_layer() {
        let mut icon = RgbaImage::from_pixel(48, 48, Rgba([255, 255, 255, 255]));
        for x in 18..30 {
            for y in 18..30 {
                icon.put_pixel(x, y, Rgba([8, 8, 8, 255]));
            }
        }
        let (art, mask, _) = layers(&icon, 108);
        assert_eq!(art.get_pixel(26, 54)[3], 0);
        assert!(mask.get_pixel(54, 54)[3] > mask.get_pixel(35, 35)[3]);
    }
}

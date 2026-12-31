//! Orthographic proof for the inspector and layered ink for native planar sprites.
use super::{loft::Form, paint::bytes, *};
use image::{ImageEncoder, RgbaImage, codecs::png::PngEncoder};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Proof {
    Paint,
    Silhouette,
    Marking,
}

pub struct Drawing {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub size: [f32; 2],
    pub hull: Vec<[f32; 2]>,
}
pub(super) fn png(image: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    PngEncoder::new(&mut data)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| e.to_string())?;
    Ok(data)
}

fn hull(mut points: Vec<Vec2>) -> Vec<[f32; 2]> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let chain = |flip: bool| {
        let mut line: Vec<Vec2> = vec![];
        for i in 0..points.len() {
            let p = points[if flip { points.len() - 1 - i } else { i }];
            while line.len() >= 2 {
                let n = line.len();
                let a = line[n - 2];
                let b = line[n - 1];
                if (b - a).perp_dot(p - a) > 0.0001 {
                    break;
                }
                line.pop();
            }
            line.push(p);
        }
        line.pop();
        line
    };
    chain(false)
        .into_iter()
        .chain(chain(true))
        .map(|p| p.to_array())
        .collect()
}

impl Surface {
    /// A preview in the socket's XY plane. Use Play to judge lighting and motion.
    pub fn drawing(&self, proof: Proof, limit: u32) -> Result<Drawing, String> {
        let form = Form::new(self, false)?;
        form.draw(proof, limit, false)
    }
}

impl Form<'_> {
    pub(super) fn draw(&self, proof: Proof, limit: u32, sprite: bool) -> Result<Drawing, String> {
        let mut outline = vec![];
        for l in &self.strips {
            for r in &l.knots {
                for sign in [-1., 1.] {
                    outline.push(Vec2::new(r[0], r[1] + sign * r[3]));
                }
            }
        }
        let lo = self.min.truncate();
        let hi = self.max.truncate();
        let mut size = if sprite {
            lo.abs().max(hi.abs()) * 2.
        } else {
            hi - lo
        };
        let centre = if sprite { Vec2::ZERO } else { (lo + hi) * 0.5 };
        let density =
            (limit.clamp(32, 1024) as f32 / size.max_element()).min(if sprite { 3.2 } else { 18. });
        size += Vec2::splat(3. / density);
        let [width, height] = (size * density).ceil().as_uvec2().to_array();
        let mut img = RgbaImage::new(width, height);
        let samples = if sprite { 3 } else { 1 };
        let scale = size / Vec2::new(width as f32, height as f32);
        for (x, y, pixel) in img.enumerate_pixels_mut() {
            let mut sum = Vec3::ZERO;
            let mut count = 0;
            for yy in 0..samples {
                for xx in 0..samples {
                    let d = Vec2::new(
                        (xx as f32 + 0.5) / samples as f32,
                        (yy as f32 + 0.5) / samples as f32,
                    );
                    let p = centre
                        + ((Vec2::new(x as f32, y as f32) + d) * scale - size * 0.5)
                            * Vec2::new(1., -1.);
                    let mut top = None;
                    let mut depth = f32::NEG_INFINITY;
                    for l in &self.strips {
                        if let Some((_, z)) = l.cap(p)
                            && z >= depth
                        {
                            depth = z;
                            top = Some(l);
                        }
                    }
                    if let Some(layer) = top {
                        let ink = match proof {
                            Proof::Silhouette => Vec3::ZERO,
                            Proof::Marking => {
                                if self
                                    .surface
                                    .stencil
                                    .as_ref()
                                    .is_some_and(|s| paint::inside(&s.points, p))
                                {
                                    Vec3::splat(255.)
                                } else {
                                    Vec3::splat(45.)
                                }
                            }
                            Proof::Paint => self.sample(layer, p, true),
                        };
                        sum += ink;
                        count += 1;
                    }
                }
            }
            if count > 0 {
                let [r, g, b] = bytes(sum / count as f32);
                *pixel = image::Rgba([r, g, b, (count * 255 / (samples * samples)) as u8]);
            }
        }
        // Extend RGB into the transparent gutter for bilinear samples.
        let original = img.clone();
        for (x, y, pixel) in img.enumerate_pixels_mut() {
            if pixel[3] == 0 {
                for (i, j) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    if let Some(c) = original
                        .get_pixel_checked(x.wrapping_add_signed(i), y.wrapping_add_signed(j))
                        && c[3] > 0
                    {
                        *pixel = image::Rgba([c[0], c[1], c[2], 0]);
                        break;
                    }
                }
            }
        }
        Ok(Drawing {
            data: png(&img)?,
            width,
            height,
            size: size.to_array(),
            hull: hull(outline),
        })
    }
}

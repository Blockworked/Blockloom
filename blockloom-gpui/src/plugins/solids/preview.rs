//! Orthographic previews from the actual exposed polygons and convex pick planes.

use super::super::{
    solid_format::{Facing, SolidSpec},
    solid_geometry::{Geometry, compile_solid},
};
use gpui::RenderImage;
use std::sync::Arc;

const W: usize = 256;
const H: usize = 200;
const SCALE: f32 = 110.;
type V = [f32; 3];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Layer {
    Surface,
    Collision,
    Pick,
}

pub(super) struct Preview {
    pub image: Arc<RenderImage>,
    pub info: String,
}

struct Camera {
    eye: V,
    right: V,
    up: V,
}

fn dot(v: V, u: V) -> f32 {
    v[0] * u[0] + v[1] * u[1] + v[2] * u[2]
}

impl Camera {
    fn new(turn: usize) -> Self {
        let rotate = |mut p: V| {
            for _ in 0..turn % 4 {
                p = [-p[2], p[1], p[0]];
            }
            p
        };
        let (s, c) = (-0.60f32).sin_cos();
        let (h, b) = 0.49f32.sin_cos();
        Self {
            eye: rotate([b * s, h, b * c]),
            right: rotate([c, 0., -s]),
            up: rotate([-s * h, b, -c * h]),
        }
    }
    fn screen(&self, p: V) -> V {
        let p = p.map(|v| v - 0.5);
        [
            W as f32 * 0.5 + SCALE * dot(p, self.right),
            H as f32 * 0.5 - SCALE * dot(p, self.up),
            dot(p, self.eye),
        ]
    }
    fn origin(&self, x: f32, y: f32) -> V {
        let u = (x - W as f32 * 0.5) / SCALE;
        let v = (H as f32 * 0.5 - y) / SCALE;
        [0, 1, 2].map(|a| 0.5 + 2. * self.eye[a] + u * self.right[a] + v * self.up[a])
    }
}

fn tint(color: [u8; 3], normal: V) -> [u8; 3] {
    let shade = 0.77 + 0.23 * dot(normal, [-0.42, 0.86, 0.285]);
    color.map(|c| (shade * c as f32).round().clamp(0., 255.) as u8)
}

fn paint(buf: &mut [u8], idx: usize, [r, g, b]: [u8; 3]) {
    buf[idx * 4..][..4].copy_from_slice(&[b, g, r, 255]);
}

fn raster(model: &Geometry, camera: &Camera, layer: Layer, base: [u8; 3]) -> Vec<u8> {
    let mut buf = vec![0; W * H * 4];
    if layer == Layer::Pick {
        let dir = camera.eye.map(|d| -d);
        for y in 0..H {
            for x in 0..W {
                let start = camera.origin(x as f32 + 0.5, y as f32 + 0.5);
                if let Some((_, Some(face))) = model.cast(start, dir, 0., 4., 4.) {
                    let color = if face.edge.is_some() {
                        [55, 143, 189]
                    } else {
                        [223, 157, 67]
                    };
                    paint(&mut buf, y * W + x, tint(color, face.normal));
                }
            }
        }
        return buf;
    }
    let mut z = vec![f32::NEG_INFINITY; W * H];
    let edge = |a: V, b: V, p: V| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let wire = layer == Layer::Collision;
    for face in &model.faces {
        if dot(face.normal, camera.eye) <= 0.0 {
            continue;
        }
        let color = tint(if wire { [75, 161, 189] } else { base }, face.normal);
        let a = camera.screen(face.points[0]);
        for pair in face.points[1..].windows(2) {
            let b = camera.screen(pair[0]);
            let c = camera.screen(pair[1]);
            let area = edge(a, b, c);
            if area.abs() < 1e-4 {
                continue;
            }
            let span = |i: usize, n: usize| {
                a[i].min(b[i]).min(c[i]).floor() as usize
                    ..(a[i].max(b[i]).max(c[i]).ceil() as usize).min(n)
            };
            let length = |a: V, b: V| (a[0] - b[0]).hypot(a[1] - b[1]);
            let widths = [length(b, c), length(c, a), length(a, b)].map(|l| l / area.abs());
            for y in span(1, H) {
                for x in span(0, W) {
                    let p = [x as f32 + 0.5, y as f32 + 0.5, 0.];
                    let weights = [edge(b, c, p), edge(c, a, p), edge(a, b, p)].map(|v| v / area);
                    if weights.iter().any(|v| *v < -0.00001) {
                        continue;
                    }
                    let i = y * W + x;
                    let depth = dot(weights, [a[2], b[2], c[2]]);
                    if depth < z[i] {
                        continue;
                    }
                    z[i] = depth;
                    let line = wire && (0..3).any(|k| weights[k] < widths[k]);
                    paint(&mut buf, i, if line { [21, 58, 78] } else { color });
                }
            }
        }
    }
    if wire {
        ring(&mut buf, camera.screen(model.center));
    }
    buf
}

fn ring(buf: &mut [u8], [cx, cy, _]: V) {
    for dy in -5..=5i32 {
        for dx in -5..=5i32 {
            let (x, y) = ((cx as i32 + dx) as usize, (cy as i32 + dy) as usize);
            let d = dx * dx + dy * dy;
            if x < W && y < H && (8..=25).contains(&d) {
                paint(
                    buf,
                    y * W + x,
                    if (12..=19).contains(&d) {
                        [255, 242, 161]
                    } else {
                        [21, 58, 78]
                    },
                );
            }
        }
    }
}

pub(super) fn render(
    spec: &SolidSpec,
    facing: Facing,
    angle: usize,
    layer: Layer,
    color: &str,
    selected: usize,
) -> Result<Preview, String> {
    let model = &compile_solid(&spec.recipe()?.primitive)?[facing.turns()];
    let color = color
        .strip_prefix('#')
        .filter(|c| c.len() == 6)
        .and_then(|c| u32::from_str_radix(c, 16).ok())
        .unwrap_or(0xa1a6aa);
    let [_, r, g, b] = color.to_be_bytes();
    let camera = Camera::new(angle);
    let mut buf = raster(model, &camera, layer, [r, g, b]);
    if layer == Layer::Surface
        && let Some(extrusion) = &spec.extrusion
        && let Some(&[mut x, mut z]) = extrusion.polygon.get(selected)
    {
        // The compiler canonicalizes winding. The editor selects in source order.
        for _ in 0..facing.turns() {
            (x, z) = (1. - z, x);
        }
        ring(
            &mut buf,
            camera.screen([x, extrusion.y[1], z].map(|v| v as f32)),
        );
    }
    let frame = image::RgbaImage::from_raw(W as u32, H as u32, buf).unwrap();
    let image = Arc::new(RenderImage::new(vec![image::Frame::new(frame)]));
    let info = match layer {
        Layer::Surface => format!(
            "{}, {} faces, {:.1}% filled",
            match model.boxes.len() {
                0 if spec.extrusion.is_some() => format!("{}-sided prism", model.faces.len() - 2),
                0 => "Wedge".into(),
                1 => "1 box".into(),
                n => format!("{n} boxes"),
            },
            model.faces.len(),
            model.volume * 100.
        ),
        Layer::Collision => format!(
            "{} terrain triangles. Ring marks center of mass.",
            model
                .faces
                .iter()
                .map(|f| f.points.len() - 2)
                .sum::<usize>()
        ),
        Layer::Pick => "Blue gives a placement face. Gold hits only the surface.".into(),
    };
    Ok(Preview { image, info })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn previews_show_the_same_occupied_pixels_from_all_sides() {
        for path in [
            include_str!(
                "../../../../plugins/voxel/samples/signed-dock/assets/blocks/corner.blockdef"
            ),
            include_str!(
                "../../../../plugins/voxel/samples/signed-dock/assets/blocks/wedge.blockdef"
            ),
            include_str!("../../../../plugins/voxel/samples/signed-dock/basalt.blockdef"),
        ] {
            let entry: serde_json::Value = serde_json::from_str(path).unwrap();
            let spec: SolidSpec = serde_json::from_value(entry["model"].clone()).unwrap();
            for (turn, geometry) in compile_solid(&spec.recipe().unwrap().primitive)
                .unwrap()
                .iter()
                .enumerate()
            {
                let camera = Camera::new((turn + 1) * 2);
                let mask = |layer| {
                    raster(geometry, &camera, layer, [255, 0, 0])
                        .chunks_exact(4)
                        .map(|px| px[3] != 0)
                        .collect::<Vec<_>>()
                };
                let surface = mask(Layer::Surface);
                assert!(surface.iter().filter(|&&b| b).count() > 3000);
                assert_eq!(surface, mask(Layer::Collision));
                let mismatch = mask(Layer::Pick)
                    .into_iter()
                    .zip(&surface)
                    .filter(|(x, y)| x != *y)
                    .count();
                assert!(mismatch <= 4, "{turn} {mismatch}");
            }
        }
    }
}

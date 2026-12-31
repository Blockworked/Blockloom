//! One mesh per moving slot. The renderer and collider read the same GLB.
mod cells;
mod glb;
use super::{
    loft::{Form, Strip},
    paint::bytes,
    raster::png,
    *,
};
use image::{Rgba, RgbaImage};
use std::f32::consts::TAU;

#[derive(Clone, Copy)]
struct Vertex {
    position: Vec3,
    normal: Vec3,
    uv: Vec2,
    ink: Color,
}

#[derive(Default)]
pub(super) struct Mesh {
    vertices: Vec<Vertex>,
    triangles: BTreeMap<usize, Vec<u32>>,
    pub atlas: Option<RgbaImage>,
    pub cells: Vec<[i16; 3]>,
}
impl Mesh {
    #[cfg(test)]
    pub(super) fn outward(&self) -> bool {
        self.triangles
            .values()
            .flat_map(|t| t.chunks_exact(3))
            .all(|t| {
                let v = |i: usize| self.vertices[t[i] as usize];
                let n = (v(1).position - v(0).position).cross(v(2).position - v(0).position);
                n.dot(v(0).normal + v(1).normal + v(2).normal) > 0.
            })
    }
    pub fn regions(&self) -> usize {
        self.triangles.len()
    }
    pub fn counts(&self) -> (usize, usize) {
        (
            self.vertices.len(),
            self.triangles.values().map(|v| v.len() / 3).sum(),
        )
    }
    pub fn points(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.vertices.iter().map(|p| p.position)
    }
    fn vertex(&mut self, p: Vec3, n: Vec3, uv: Vec2, ink: Color) -> u32 {
        let i = self.vertices.len() as u32;
        self.vertices.push(Vertex {
            position: p,
            normal: n,
            uv,
            ink,
        });
        i
    }
    fn face(&mut self, r: usize, t: [u32; 3]) {
        self.triangles.entry(r).or_default().extend(t);
    }
}
const GUTTER: u32 = 4;
struct Chart {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}
impl Chart {
    fn uv(&self, l: &Strip, p: Vec3, size: Vec2) -> Vec2 {
        let unit = (p - l.min).truncate() / (l.max - l.min).truncate();
        (Vec2::new(self.x as f32, self.y as f32) + unit * Vec2::new(self.w as f32, self.h as f32))
            / size
    }
}

fn charts(form: &Form<'_>) -> Result<(Vec<Chart>, RgbaImage), String> {
    let mut rows = vec![];
    let mut w = 0;
    let mut h = 0;
    // Group strips into rows with independent gutters. Pitch never depends on UV stretch.
    let area: f32 = form
        .strips
        .iter()
        .map(|l| {
            let d = (l.max - l.min).truncate();
            (d.x * 3. + 10.) * (d.y * 3. + 10.)
        })
        .sum();
    if area > 1_800_000. {
        return Err("Atlas is too large: reduce span or layers".into());
    }
    let limit = ((area.sqrt() as u32).next_power_of_two()).clamp(128, 2048);
    let mut x = 0;
    let mut y = 0;
    for l in &form.strips {
        let d = (l.max - l.min).truncate() * 3.;
        let cw = (d.x.ceil() as u32).max(4);
        let ch = (d.y.ceil() as u32).max(4);
        if x + cw + 2 * GUTTER > limit {
            x = 0;
            y = h;
        }
        rows.push(Chart {
            x: x + GUTTER,
            y: y + GUTTER,
            w: cw,
            h: ch,
        });
        x += cw + 2 * GUTTER;
        w = w.max(x);
        h = h.max(y + ch + 2 * GUTTER);
    }
    if w > 2048 || h > 2048 {
        return Err("Overfull atlas: split the part into fewer or smaller layers".into());
    }
    let mut img = RgbaImage::new(w, h);
    for (l, chart) in form.strips.iter().zip(&rows) {
        let span = (l.max - l.min).truncate() / Vec2::new(chart.w as f32, chart.h as f32);
        for i in chart.x - GUTTER..chart.x + chart.w + GUTTER {
            for j in chart.y - GUTTER..chart.y + chart.h + GUTTER {
                let unit = Vec2::new(
                    i as f32 - chart.x as f32 + 0.5,
                    j as f32 - chart.y as f32 + 0.5,
                );
                let p = unit * span + l.min.truncate();
                let [r, g, b] = bytes(form.sample(l, p, false));
                img.put_pixel(i, j, Rgba([r, g, b, 255]));
            }
        }
    }
    Ok((rows, img))
}

impl Form<'_> {
    pub fn sculpt(&self) -> Result<Mesh, String> {
        let (charts, img) = charts(self)?;
        let size = Vec2::new(img.width() as f32, img.height() as f32);
        let mut mesh = Mesh {
            atlas: Some(img),
            ..Mesh::default()
        };
        for (l, chart) in self.strips.iter().zip(charts) {
            let steps = if (l.max - l.min).max_element() >= 36. {
                20
            } else {
                14
            };
            let first = mesh.vertices.len() as u32;
            for (i, &r) in l.knots.iter().enumerate() {
                let a = l.knots[i.saturating_sub(1)];
                let b = l.knots[(i + 1).min(l.knots.len() - 1)];
                for j in 0..steps {
                    // Sample each angle just once for both sides of the centre plane.
                    let (sin, cos) = (TAU * j.min(steps - j) as f32 / steps as f32).sin_cos();
                    let sin = if j == steps / 2 {
                        0.
                    } else if j > steps / 2 {
                        -sin
                    } else {
                        sin
                    };
                    let point = |s: Ring| centre(s) + Vec3::new(0., s[3] * cos, s[4] * sin);
                    let ds = point(b) - point(a);
                    let dt = Vec3::new(0., -r[3] * sin, r[4] * cos);
                    let normal = dt.cross(ds).normalize();
                    let p = point(r);
                    mesh.vertex(p, normal, chart.uv(l, p, size), [255; 3]);
                    if i + 1 < l.knots.len() {
                        let start = first + i as u32 * steps;
                        let x = start + j;
                        let y = start + (j + 1) % steps;
                        mesh.face(l.region, [x, y, x + steps]);
                        mesh.face(l.region, [x + steps, y, y + steps]);
                    }
                }
            }
            // Give cut ends their own normals so the side lighting stays continuous.
            for i in [0, l.knots.len() - 1] {
                let p = centre(l.knots[i]);
                let n = if i == 0 { -Vec3::X } else { Vec3::X };
                let c = mesh.vertex(p, n, chart.uv(l, p, size), [255; 3]);
                for j in 0..steps {
                    let v = mesh.vertices[(first + i as u32 * steps + j) as usize];
                    mesh.vertex(v.position, n, v.uv, v.ink);
                    let (a, b) = (c + 1 + j, c + 1 + (j + 1) % steps);
                    mesh.face(l.region, if i == 0 { [c, b, a] } else { [c, a, b] });
                }
            }
        }
        Ok(mesh)
    }
}

//! One mesh per moving slot. The renderer and collider read the same GLB.
mod cells;
mod filter;
mod glb;
use super::{
    loft::{Form, Strip},
    paint::bytes,
    raster::png,
    *,
};
use image::{Rgba, RgbaImage};
use std::f32::consts::{PI, TAU};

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
            .flat_map(|t| t.as_chunks::<3>().0)
            .all(|t| {
                let v = |i: usize| self.vertices[t[i] as usize];
                let n = (v(1).position - v(0).position).cross(v(2).position - v(0).position);
                n.dot(v(0).normal + v(1).normal + v(2).normal) > 0.
            })
    }
    #[cfg(test)]
    pub(super) fn facets(&self, mirror: f32) -> Vec<[[i32; 5]; 3]> {
        let mut facets: Vec<_> = self
            .triangles
            .values()
            .flat_map(|t| t.as_chunks::<3>().0)
            .map(|t| {
                let mut f: [_; 3] = std::array::from_fn(|i| {
                    let v = self.vertices[t[i] as usize];
                    [
                        v.position.x,
                        v.position.y,
                        v.position.z * mirror,
                        v.uv.x,
                        v.uv.y,
                    ]
                    .map(|n| (n * 10000.).round() as i32)
                });
                f.sort();
                f
            })
            .collect();
        facets.sort();
        facets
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
    /// The other side of a body. Paint stays on the same skin, so nothing is drawn twice.
    pub fn mirrored(&self) -> Self {
        let flip = Vec3::new(-1., 1., 1.);
        Self {
            vertices: (self.vertices.iter())
                .map(|v| Vertex {
                    position: v.position * flip,
                    normal: v.normal * flip,
                    ..*v
                })
                .collect(),
            triangles: (self.triangles.iter())
                .map(|(r, t)| {
                    let turned = t.as_chunks().0.iter().flat_map(|&[a, b, c]| [a, c, b]);
                    (*r, turned.collect())
                })
                .collect(),
            atlas: self.atlas.clone(),
            cells: vec![],
        }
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
const GUTTER: u32 = 6;
const DENSITY: f32 = 2.5;

// The two visible halves share one chart, from the lower to the upper ridge.
fn chart_size(l: &Strip) -> Vec2 {
    let arc = l
        .knots
        .iter()
        .map(|r| PI * ((r[3] * r[3] + r[4] * r[4]) * 0.5).sqrt())
        .fold(0_f32, f32::max);
    Vec2::new(l.max.x - l.min.x, arc) * DENSITY
}
fn chart_unit(l: &Strip, p: Vec3) -> Vec2 {
    let r = l.ring(p.x);
    let h = ((p.y - r[1]) / r[3]).clamp(-1., 1.);
    Vec2::new((p.x - l.min.x) / (l.max.x - l.min.x), 0.5 + h.asin() / PI)
}
fn chart_point(l: &Strip, unit: Vec2) -> Vec2 {
    let x = l.min.x + (l.max.x - l.min.x) * unit.x.clamp(0., 1.);
    let r = l.ring(x);
    Vec2::new(x, r[1] + r[3] * (PI * (unit.y.clamp(0., 1.) - 0.5)).sin())
}

struct Chart {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}
impl Chart {
    fn uv(&self, l: &Strip, p: Vec3, size: Vec2) -> Vec2 {
        let unit = chart_unit(l, p);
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
            let d = chart_size(l) + Vec2::splat(2. * GUTTER as f32);
            d.x * d.y
        })
        .sum();
    if area > 1_800_000. {
        return Err("Atlas is too large: reduce span or layers".into());
    }
    let limit = ((area.sqrt() as u32).next_power_of_two()).clamp(128, 2048);
    let mut x = 0;
    let mut y = 0;
    for l in &form.strips {
        let d = chart_size(l);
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
        let span = Vec2::new(chart.w as f32, chart.h as f32).recip();
        for i in chart.x - GUTTER..chart.x + chart.w + GUTTER {
            for j in chart.y - GUTTER..chart.y + chart.h + GUTTER {
                let unit = Vec2::new(
                    i as f32 - chart.x as f32 + 0.5,
                    j as f32 - chart.y as f32 + 0.5,
                );
                let p = chart_point(l, unit * span);
                let [r, g, b] =
                    bytes(form.sample_with(l, p, false, |q| filter::coverage(q, p, l, unit, span)));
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
            // Include all four axis extrema so small parts keep their full dimensions.
            let steps = if (l.max - l.min).max_element() >= 36. {
                20
            } else {
                16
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
                        // Reflect the diagonal too. UV interpolation must land on the same mark.
                        if j < steps / 2 {
                            mesh.face(l.region, [x, y, x + steps]);
                            mesh.face(l.region, [x + steps, y, y + steps]);
                        } else {
                            mesh.face(l.region, [y, y + steps, x]);
                            mesh.face(l.region, [y + steps, x + steps, x]);
                        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_maps_both_sides_without_collapse_and_with_constant_horizontal_density() {
        let mut s = Surface::plain([60., 24., 18.], [136, 42, 36]);
        for span in [77, 100, 121] {
            s.span = span;
            let form = Form::new(&s, false).unwrap();
            let l = &form.strips[0];
            let x = l.max.x * 0.3;
            let r = l.ring(x);
            let d = chart_size(l);
            assert!((d.x / (l.max.x - l.min.x) - DENSITY).abs() < 0.001);
            let mut last = 0.;
            for step in 0..=16 {
                let t = PI * step as f32 / 16.;
                let p = Vec3::new(x, r[1] - r[3] * t.cos(), r[2] + r[4] * t.sin());
                let uv = chart_unit(l, p);
                assert!((chart_point(l, uv) - p.truncate()).length() < 0.0001);
                assert_eq!(uv, chart_unit(l, Vec3::new(x, p.y, 2. * r[2] - p.z)));
                if step > 0 {
                    assert!((uv.y - last - 1. / 16.).abs() < 0.001)
                }
                last = uv.y;
            }
            let (tiles, img) = charts(&form).unwrap();
            let top = &tiles[0];
            for j in top.y..top.y + top.h {
                assert_eq!(img.get_pixel(0, j), img.get_pixel(1, j));
                assert_eq!(
                    img.get_pixel(img.width() - 2, j),
                    img.get_pixel(img.width() - 1, j)
                );
            }
        }
    }
}

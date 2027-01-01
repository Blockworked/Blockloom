//! Made-up models with something to get wrong: seams, holes, thin walls.
#![allow(dead_code)]

use blockloom_geometry::bake::{self, Baked, Before, Fresh, Progress, Settings};
use blockloom_geometry::cut::{Cut, Graph};
use blockloom_geometry::edit::Stroke;
use blockloom_geometry::gltf::{Material, Part, Source};
use blockloom_geometry::mesh::{Cluster, Has};
use blockloom_geometry::pack::{self, Head};
use glam::DVec3;
use std::collections::HashMap;

pub struct Dice(pub u64);

impl Dice {
    pub fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 20) as f64 / (1u64 << 44) as f64
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() * n as f64) as usize
    }
}

fn bumps(p: DVec3) -> f64 {
    let wave = |f: f64, a: f64| {
        a * ((p.x * f).sin() * (p.y * f * 1.3).cos()
            + (p.z * f * 0.8).sin() * (p.x * f * 0.6).cos())
    };
    wave(3.0, 0.08) + wave(11.0, 0.02) + wave(37.0, 0.006)
}

/// A closed bumpy ball, `side * side * 2` triangles, with a texture seam down
/// one side and two materials that meet across the middle.
pub fn boulder(side: usize) -> Source {
    use std::f64::consts::{PI, TAU};
    let has = Has {
        tangent: true,
        uv: true,
        ..Has::default()
    };
    let material = |name: &str| Material {
        name: name.into(),
        has,
        double_sided: false,
        index: 0,
    };
    let place = |i: usize, j: usize| {
        let (u, v) = (
            (i % side) as f64 / side as f64 * TAU,
            j as f64 / side as f64 * PI,
        );
        let way = match j {
            0 => DVec3::Y,
            j if j == side => DVec3::NEG_Y,
            _ => DVec3::new(v.sin() * u.cos(), v.cos(), v.sin() * u.sin()),
        };
        way * (1.0 + bumps(way))
    };
    let mut parts = Vec::new();
    for (half, name) in ["moss", "stone"].iter().enumerate() {
        let (from, to) = if half == 0 {
            (0, side / 2)
        } else {
            (side / 2, side)
        };
        let mut part = Part {
            name: (*name).into(),
            material: half as u16,
            ..Part::default()
        };
        for j in from..=to {
            for i in 0..=side {
                let p = place(i, j);
                part.positions.push(p);
                let near = |di: usize, dj: isize| {
                    place(
                        i + side + di - 1,
                        (j as isize + dj).clamp(0, side as isize) as usize,
                    )
                };
                let along = near(2, 0) - near(0, 0);
                let down = near(1, 1) - near(1, -1);
                let way = along.cross(down).normalize_or(p.normalize());
                part.normals.push(if way.dot(p) < 0.0 { -way } else { way });
                let t = along.normalize_or(DVec3::X).as_vec3();
                part.tangents.push([t.x, t.y, t.z, 1.0]);
                part.uvs
                    .push([i as f32 / side as f32 * 4.0, j as f32 / side as f32 * 2.0]);
            }
        }
        let row = side as u32 + 1;
        for j in 0..(to - from) as u32 {
            for i in 0..side as u32 {
                let a = j * row + i;
                part.triangles.push([a, a + 1, a + row]);
                part.triangles.push([a + 1, a + row + 1, a + row]);
            }
        }
        parts.push(part);
    }
    Source {
        parts,
        materials: vec![material("moss"), material("stone")],
        ..Source::default()
    }
}

/// Two thin sheets close together, rippled the same way: a wall a simplifier
/// likes to push through itself.
pub fn thin_wall(side: usize, thick: f64) -> Source {
    let mut part = Part {
        name: "wall".into(),
        ..Part::default()
    };
    let row = side as u32 + 1;
    for (sheet, off) in [0.0, thick].into_iter().enumerate() {
        let first = part.positions.len() as u32;
        for j in 0..=side {
            for i in 0..=side {
                let (x, y) = (i as f64 / side as f64, j as f64 / side as f64);
                let z = 0.03 * (x * 25.0).sin() * (y * 19.0).cos() + off;
                part.positions.push(DVec3::new(x, y, z));
                part.normals
                    .push(if sheet == 0 { DVec3::NEG_Z } else { DVec3::Z });
            }
        }
        for j in 0..side as u32 {
            for i in 0..side as u32 {
                let a = first + j * row + i;
                let faces = [[a, a + 1, a + row], [a + 1, a + row + 1, a + row]];
                part.triangles
                    .extend(faces.map(|t| if sheet == 0 { [t[0], t[2], t[1]] } else { t }));
            }
        }
    }
    Source {
        parts: vec![part],
        materials: vec![Material {
            name: "plain".into(),
            has: Has::default(),
            double_sided: false,
            index: 0,
        }],
        ..Source::default()
    }
}

pub fn baked(
    source: &Source,
    strokes: &[Stroke],
    settings: &Settings,
    before: &dyn Before,
) -> Baked {
    bake::bake(source, strokes, settings, before, &Progress::default()).expect("bakes")
}

pub fn packed(
    source: &Source,
    strokes: &[Stroke],
    settings: &Settings,
    before: &dyn Before,
) -> Vec<u8> {
    bake::pack(
        source,
        strokes,
        settings,
        &baked(source, strokes, settings, before),
    )
    .bytes()
}

pub fn fresh(source: &Source, settings: &Settings) -> Vec<u8> {
    packed(source, &[], settings, &Fresh)
}

pub struct Opened {
    pub head: Head,
    pub clusters: Vec<Cluster>,
}

pub fn open(file: &[u8]) -> Opened {
    let end = pack::read_start(file).unwrap() as usize;
    let head = pack::read_head(&file[..end], file.len() as u64).unwrap();
    let mut clusters = Vec::new();
    for (n, row) in head.pages.iter().enumerate() {
        let bytes = &file[row.at as usize..][..row.stored as usize];
        clusters.extend(pack::read_page(&head, n as u32, bytes).unwrap());
    }
    Opened { head, clusters }
}

/// A random cut that keeps the rule.
pub fn any_cut(graph: &Graph, dice: &mut Dice) -> Cut {
    let mut cut = Cut::coarsest(graph);
    let share = 1.0 - dice.next().powi(2) * 0.6;
    for g in (0..graph.groups.len() as u32).rev() {
        if dice.next() < share {
            cut.open(graph, g);
        }
    }
    cut
}

pub type Edges = HashMap<([i32; 3], [i32; 3]), i32>;

/// Directed edges left over when every face's edges are laid against its
/// neighbours'. Empty for a closed surface covered once.
pub fn loose_edges<'a>(clusters: impl Iterator<Item = &'a Cluster>) -> Edges {
    let mut edges = Edges::new();
    for cluster in clusters {
        for t in cluster.triangles() {
            for k in 0..3 {
                let (a, b) = (t[k].at, t[(k + 1) % 3].at);
                *edges.entry((a, b)).or_default() += 1;
                *edges.entry((b, a)).or_default() -= 1;
            }
        }
    }
    edges.retain(|_, n| *n != 0);
    edges
}

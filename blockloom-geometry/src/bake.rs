//! From a model's triangles to groups of clusters at every level of detail.
//!
//! The model is first split into sections on a fixed grid, and each section
//! is worked down by itself with its outer places held. What is left of the
//! sections is then worked down together, where the lines between them come
//! free. A section whose triangles didn't change comes out of the last pack
//! as it was, which is what makes changing one corner of a big model quick.

use crate::cluster::{self, Member};
use crate::edit::Stroke;
use crate::gltf::{Refusal, Source};
use crate::lattice::{Lattice, pack_way, two_to};
use crate::measure::{self, Near};
use crate::mesh::{Cluster, Corner};
use crate::pack;
use crate::simplify::{self, Ask, Soup};
pub use crate::spec::Settings;
use glam::DVec3;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Clusters in a group.
const GROUP: usize = 8;
/// Faces a section holds before it is split.
const SECTION: usize = 32_768;
/// A group that keeps more than this share didn't get simpler.
const WORTH: f64 = 0.8;

/// How coarse the coarsest level may get. Without one a wall of stones ends
/// up with some of them gone, which no memory is saved by.
#[derive(Clone, Copy)]
struct Floor {
    /// On the grid. It only changes when the model's size halves or doubles,
    /// so that an edit leaves the rest of the model's sections alone.
    error: f64,
    /// Faces that are few enough to stop at.
    faces: usize,
}

/// The coarsest level is off by a fiftieth of the model's size at most, when
/// that takes no more faces than this in all.
const SIZE: f64 = 0.02;
const FLOOR: usize = 12288;
const SECTION_FLOOR: usize = 512;

/// A ball.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ball {
    pub centre: DVec3,
    pub radius: f64,
}

impl Ball {
    fn of_cluster(cluster: &Cluster) -> Self {
        let (low, high) = cluster.bounds();
        let (low, high) = (
            DVec3::from(low.map(|v| v as f64)),
            DVec3::from(high.map(|v| v as f64)),
        );
        let centre = (low + high) * 0.5;
        let radius = cluster
            .corners
            .iter()
            .map(|c| (c.place() - centre).length())
            .fold(0.0, f64::max);
        Self { centre, radius }
    }

    /// A ball around all of `balls`.
    fn around(balls: &[Ball]) -> Self {
        let mut low = DVec3::INFINITY;
        let mut high = DVec3::NEG_INFINITY;
        for ball in balls {
            low = low.min(ball.centre - ball.radius);
            high = high.max(ball.centre + ball.radius);
        }
        let centre = (low + high) * 0.5;
        let radius = balls
            .iter()
            .map(|b| (b.centre - centre).length() + b.radius)
            .fold(0.0, f64::max);
        Self { centre, radius }
    }
}

/// One step between levels of detail: `fine` clusters or `coarse` ones, never
/// some of both.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub fine: Vec<u32>,
    pub coarse: Vec<u32>,
    /// No point of the coarse side is further than this from the model as it
    /// was brought in, in steps of the grid, and the other way round.
    pub error: f64,
    /// How far textures slid, in steps.
    pub slide: f64,
    /// How far normals turned, as a chord.
    pub turn: f64,
    /// Around everything under it, all the way down.
    pub ball: Ball,
}

/// A part of the model that was worked down by itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    /// Hash of what went in.
    pub key: [u8; 16],
    pub name: String,
    pub clusters: std::ops::Range<u32>,
    pub groups: std::ops::Range<u32>,
    pub low: [i32; 3],
    pub high: [i32; 3],
    pub turned_down: [u32; 2],
}

/// A model with all its levels.
#[derive(Clone, Debug)]
pub struct Baked {
    pub lattice: Lattice,
    pub clusters: Vec<Cluster>,
    /// Finer groups come first.
    pub groups: Vec<Group>,
    pub sections: Vec<Section>,
    pub report: Report,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// Triangles brought in.
    pub triangles: usize,
    /// Triangles with no area on the grid, left out.
    pub flat: usize,
    /// Those of them that nothing left stands for, and how far from it they
    /// were at most, in the model's units.
    pub lost: usize,
    pub lost_error: f64,
    /// Triangles at the finest and the coarsest.
    pub finest: usize,
    pub coarsest: usize,
    /// How far the coarsest is from the model, in the model's units.
    pub coarsest_error: f64,
    /// Sections taken from the last bake, and all of them.
    pub reused: usize,
    pub sections: usize,
    /// Groups where a simpler version was turned down because faces passed
    /// through each other.
    pub crossed: usize,
    /// Groups that could not be simplified.
    pub stuck: usize,
}

/// Sections of an older bake, by key.
pub trait Before: Sync {
    fn section(&self, key: &[u8; 16]) -> Option<Worked>;
}

/// Nothing to go by.
pub struct Fresh;

impl Before for Fresh {
    fn section(&self, _: &[u8; 16]) -> Option<Worked> {
        None
    }
}

/// How far along a bake is, and a way to stop it.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub all: AtomicUsize,
    pub stop: AtomicBool,
}

impl Progress {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// Clusters and groups made so far, with ids from nought.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Worked {
    pub clusters: Vec<Cluster>,
    pub groups: Vec<Group>,
    /// Clusters nothing coarser stands for yet.
    pub left: Vec<u32>,
    pub crossed: usize,
    pub stuck: usize,
}

/// Bakes `source` after `strokes` have been made on it.
pub fn bake(
    source: &Source,
    strokes: &[Stroke],
    settings: &Settings,
    before: &dyn Before,
    progress: &Progress,
) -> Result<Baked, Refusal> {
    let refuse = |why: &str, fix: &str| Refusal {
        why: why.into(),
        fix: fix.into(),
    };
    settings
        .check()
        .map_err(|why| refuse(&why, "change the setting"))?;
    let stopped = || refuse("The bake was stopped", "start it again");

    let mut reach = 0.0f64;
    let mut uv_reach = 0.0f64;
    for part in &source.parts {
        let far = |p: &DVec3| {
            let moved = crate::edit::apply(strokes, *p, DVec3::Y).0;
            moved.abs().max_element()
        };
        reach = reach.max(part.positions.par_iter().map(far).reduce(|| 0.0, f64::max));
        for uv in part.uvs.iter().chain(&part.uvs1) {
            uv_reach = uv_reach.max(uv[0].abs().max(uv[1].abs()) as f64);
        }
    }
    if !(reach.is_finite() && reach < 1e15 && uv_reach < 1e9) {
        return Err(refuse(
            "Its size isn't a number that can be used",
            "check the model's scale and export it again",
        ));
    }
    let lattice = Lattice::fitting(reach.max(1e-9), uv_reach.max(1e-9));
    let (faces, flat): (Vec<Face>, Vec<Face>) =
        (faces(source, strokes, &lattice).into_par_iter()).partition(Face::solid);
    let mut report = Report {
        triangles: source.parts.iter().map(|p| p.triangles.len()).sum(),
        finest: faces.len(),
        ..Report::default()
    };
    report.flat = flat.len();
    if faces.is_empty() {
        return Err(refuse(
            "Every triangle is too small to have an area",
            "check the model's scale and export it again",
        ));
    }

    (report.lost, report.lost_error) = lost(&faces, &flat);
    report.lost_error *= lattice.size();
    drop(flat);
    let (mut low, mut high) = (DVec3::MAX, DVec3::MIN);
    for corner in faces.iter().flat_map(|face| &face.corners) {
        (low, high) = (low.min(corner.place()), high.max(corner.place()));
    }
    let error = power_under(((high - low).length() * SIZE).max(1.0));
    let split = sections(&faces);
    report.sections = split.len();
    progress.all.store(split.len() + 1, Ordering::Relaxed);
    let shared = shared_places(&faces, &split);
    let worked: Vec<(Section, Worked, bool)> = split
        .par_iter()
        .map(|list| {
            if progress.stopped() {
                return Err(stopped());
            }
            let out = section(source, &faces, list, &shared, settings, error, before);
            progress.done.fetch_add(1, Ordering::Relaxed);
            Ok(out)
        })
        .collect::<Result<_, _>>()?;
    drop(faces);

    let mut all = Worked::default();
    let mut rows = Vec::with_capacity(worked.len());
    for (mut row, mut work, reused) in worked {
        // What is above a section can't depend on whether it was baked now or
        // came from an older pack, where its clusters are in another order.
        work.left.sort_by_cached_key(|&id| {
            let cluster = &work.clusters[id as usize];
            let (low, high) = cluster.bounds();
            let digest: [u8; 32] = {
                let mut hash = Sha256::new();
                for corner in &cluster.corners {
                    corner.at.iter().for_each(|v| hash.update(v.to_le_bytes()));
                }
                hash.finalize().into()
            };
            (cluster.material, low, high, digest)
        });
        let (c, g) = (all.clusters.len() as u32, all.groups.len() as u32);
        row.clusters = c..c + work.clusters.len() as u32;
        row.groups = g..g + work.groups.len() as u32;
        row.turned_down = [work.crossed as u32, work.stuck as u32];
        rows.push(row);
        report.reused += reused as usize;
        report.crossed += work.crossed;
        report.stuck += work.stuck;
        all.left.extend(work.left.iter().map(|id| id + c));
        all.clusters.extend(work.clusters);
        all.groups.extend(work.groups.into_iter().map(|mut group| {
            for id in group.fine.iter_mut().chain(&mut group.coarse) {
                *id += c;
            }
            group
        }));
    }
    let floor = Floor {
        error,
        faces: FLOOR,
    };
    reduce(&mut all, &HashSet::new(), settings, floor, true, progress);
    if progress.stopped() {
        return Err(stopped());
    }
    progress.done.fetch_add(1, Ordering::Relaxed);
    report.crossed += all.crossed;
    report.stuck += all.stuck;
    report.coarsest = all
        .left
        .iter()
        .map(|&id| all.clusters[id as usize].triangle_count())
        .sum();
    report.coarsest_error = (lattice.rounding())
        + (all.groups.iter().map(|g| g.error).fold(0.0, f64::max) * lattice.size())
            .max(report.lost_error);
    let page: usize = (all.left.iter())
        .map(|&id| &all.clusters[id as usize])
        .map(|c| c.corners.len() * 40 + c.indices.len() * 2)
        .sum();
    if page > pack::MOST_PAGE as usize {
        return Err(refuse(
            "It can't be made simple enough to start with",
            "split it into several models, or join its loose triangles",
        ));
    }
    Ok(Baked {
        lattice,
        clusters: all.clusters,
        groups: all.groups,
        sections: rows,
        report,
    })
}

/// Flat faces whose long side no other face has, and how far off they were.
fn lost(faces: &[Face], flat: &[Face]) -> (usize, f64) {
    const POINTS: i32 = 16;
    let mut sides: HashMap<([i32; 3], [i32; 3]), bool> = HashMap::new();
    let long = |face: &Face| {
        let at = face.corners.map(|c| c.at);
        let size = |(a, b): ([i32; 3], [i32; 3])| -> i64 {
            (0..3).map(|i| (a[i] as i64 - b[i] as i64).pow(2)).sum()
        };
        let sides = [(at[0], at[1]), (at[1], at[2]), (at[2], at[0])];
        let (a, b) = sides.into_iter().max_by_key(|s| size(*s)).expect("three");
        (a.min(b), a.max(b))
    };
    for face in flat {
        sides.insert(long(face), false);
    }
    if sides.is_empty() {
        return (0, 0.0);
    }
    for face in faces {
        for k in 0..3 {
            let (a, b) = (face.corners[k].at, face.corners[(k + 1) % 3].at);
            if let Some(known) = sides.get_mut(&(a.min(b), a.max(b))) {
                *known = true;
            }
        }
    }
    sides.retain(|_, known| !*known);
    if sides.is_empty() || faces.is_empty() {
        return (0, 0.0);
    }
    let soup = Soup::of(faces.iter().map(|f| (f.material, f.corners)));
    let near = Near::new(&soup);
    let worst = (sides.par_iter())
        .map(|((a, b), _)| {
            let (a, b) = (a.map(|v| v as f64).into(), b.map(|v| v as f64).into());
            let gap = DVec3::distance(a, b) / POINTS as f64;
            // Between two of these points it can't be further by more than
            // half the gap.
            (0..=POINTS)
                .map(|i| {
                    near.nearest(a.lerp(b, i as f64 / POINTS as f64), 0)
                        .1
                        .sqrt()
                })
                .fold(0.0, f64::max)
                + gap * 0.5
        })
        .reduce(|| 0.0, f64::max);
    (sides.len(), worst)
}

/// The power of two at or under `value`, read off its bits: a logarithm may
/// round another way on another machine.
fn power_under(value: f64) -> f64 {
    two_to((value.to_bits() >> 52 & 0x7ff) as i32 - 1023)
}

struct Face {
    material: u16,
    part: u32,
    corners: [Corner; 3],
}

impl Face {
    /// Whether it has an area on the grid.
    fn solid(&self) -> bool {
        let [a, b, c] = self.corners.map(|c| c.place());
        (b - a).cross(c - a) != DVec3::ZERO
    }
}

/// The model on the grid.
fn faces(source: &Source, strokes: &[Stroke], lattice: &Lattice) -> Vec<Face> {
    source
        .parts
        .par_iter()
        .enumerate()
        .flat_map_iter(|(n, part)| {
            let has = source.materials[part.material as usize].has;
            let corners: Vec<Corner> = (0..part.positions.len())
                .map(|i| {
                    let (at, normal) =
                        crate::edit::apply(strokes, part.positions[i], part.normals[i]);
                    let tangent = part
                        .tangents
                        .get(i)
                        .copied()
                        .unwrap_or([1.0, 0.0, 0.0, 1.0]);
                    let way = pack_way(DVec3::new(
                        tangent[0] as f64,
                        tangent[1] as f64,
                        tangent[2] as f64,
                    ));
                    let uv = |rows: &[[f32; 2]], yes: bool| {
                        let row = rows.get(i).filter(|_| yes);
                        row.map_or([0, 0], |uv| lattice.uv_code(*uv))
                    };
                    let color = part.colors.get(i).copied().unwrap_or([1.0; 4]);
                    Corner {
                        at: lattice.code(at),
                        normal: pack_way(normal),
                        tangent: if has.tangent {
                            [way[0], way[1], if tangent[3] < 0.0 { -1 } else { 1 }]
                        } else {
                            [0; 3]
                        },
                        uv: uv(&part.uvs, has.uv),
                        uv1: uv(&part.uvs1, has.uv1),
                        color: if has.color {
                            color.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
                        } else {
                            [255; 4]
                        },
                    }
                })
                .collect();
            part.triangles.iter().map(move |t| Face {
                material: part.material,
                part: n as u32,
                corners: t.map(|i| corners[i as usize]),
            })
        })
        .collect()
}

/// Splits the faces by where they are, on a grid that doesn't depend on the
/// model: changing one place leaves the split elsewhere as it was.
fn sections(faces: &[Face]) -> Vec<Vec<u32>> {
    let middle = |f: u32, axis: usize| {
        let c = &faces[f as usize].corners;
        let sum = c[0].at[axis] as i64 + c[1].at[axis] as i64 + c[2].at[axis] as i64;
        // The last code there is has one bit more than the splits below read.
        sum.div_euclid(3).min((1 << 22) - 1) as i32
    };
    let mut out = Vec::new();
    let mut stack = vec![((0..faces.len() as u32).collect::<Vec<u32>>(), 22u32)];
    while let Some((list, bit)) = stack.pop() {
        if list.len() <= SECTION || bit == 0 {
            if !list.is_empty() {
                out.push(list);
            }
            continue;
        }
        let mut cells: [Vec<u32>; 8] = Default::default();
        for f in list {
            let cell = (0..3).fold(0, |cell, axis| {
                // The first split is at nought, the rest by halves.
                let v = middle(f, axis);
                let high = if bit == 22 { v >= 0 } else { v >> bit & 1 == 1 };
                cell | (high as usize) << axis
            });
            cells[cell].push(f);
        }
        stack.extend(cells.into_iter().rev().map(|cell| (cell, bit - 1)));
    }
    out
}

/// Places more than one section uses.
fn shared_places(faces: &[Face], sections: &[Vec<u32>]) -> HashSet<[i32; 3]> {
    if sections.len() < 2 {
        return HashSet::new();
    }
    let mut owner: HashMap<[i32; 3], u32> = HashMap::new();
    let mut shared = HashSet::new();
    for (s, list) in sections.iter().enumerate() {
        for &f in list {
            for corner in &faces[f as usize].corners {
                if *owner.entry(corner.at).or_insert(s as u32) != s as u32 {
                    shared.insert(corner.at);
                }
            }
        }
    }
    shared
}

fn section(
    source: &Source,
    faces: &[Face],
    list: &[u32],
    shared: &HashSet<[i32; 3]>,
    settings: &Settings,
    error: f64,
    before: &dyn Before,
) -> (Section, Worked, bool) {
    let mut hash = Sha256::new();
    hash.update(crate::BAKER_VERSION.to_le_bytes());
    hash.update(settings.cluster.to_le_bytes());
    hash.update(settings.normals.to_le_bytes());
    hash.update(settings.textures.to_le_bytes());
    hash.update([settings.thin as u8]);
    hash.update(error.to_le_bytes());
    let mut parts: HashMap<u32, usize> = HashMap::new();
    let (mut low, mut high) = ([i32::MAX; 3], [i32::MIN; 3]);
    let mut bytes = Vec::with_capacity(list.len() * 120);
    for &f in list {
        let face = &faces[f as usize];
        *parts.entry(face.part).or_default() += 1;
        bytes.extend(face.material.to_le_bytes());
        for corner in &face.corners {
            for axis in 0..3 {
                low[axis] = low[axis].min(corner.at[axis]);
                high[axis] = high[axis].max(corner.at[axis]);
                bytes.extend(corner.at[axis].to_le_bytes());
                bytes.extend(corner.tangent[axis].to_le_bytes());
            }
            for k in 0..2 {
                bytes.extend(corner.normal[k].to_le_bytes());
                bytes.extend(corner.uv[k].to_le_bytes());
                bytes.extend(corner.uv1[k].to_le_bytes());
            }
            bytes.extend(corner.color);
            bytes.push(shared.contains(&corner.at) as u8);
        }
    }
    hash.update(&bytes);
    let digest = hash.finalize();
    let most = parts
        .into_iter()
        .max_by_key(|&(part, n)| (n, std::cmp::Reverse(part)));
    let row = Section {
        key: std::array::from_fn(|i| digest[i]),
        name: most.map_or(String::new(), |(part, _)| {
            source.parts[part as usize].name.clone()
        }),
        low,
        high,
        ..Section::default()
    };
    if let Some(worked) = before.section(&row.key) {
        return (row, worked, true);
    }
    let soup = Soup::of(list.iter().map(|&f| {
        let face = &faces[f as usize];
        (face.material, face.corners)
    }));
    let mut work = Worked {
        clusters: clusters_of(&soup, settings.cluster as usize),
        ..Worked::default()
    };
    work.left = (0..work.clusters.len() as u32).collect();
    let outer: HashSet<[i32; 3]> = soup
        .places
        .iter()
        .filter(|p| shared.contains(*p))
        .copied()
        .collect();
    let floor = Floor {
        error,
        faces: SECTION_FLOOR,
    };
    reduce(
        &mut work,
        &outer,
        settings,
        floor,
        false,
        &Progress::default(),
    );
    (row, work, false)
}

fn clusters_of(soup: &Soup, most: usize) -> Vec<Cluster> {
    cluster::cut(soup, most)
        .into_iter()
        .map(|faces| {
            let mut ids: HashMap<u32, u16> = HashMap::new();
            let mut out = Cluster {
                material: soup.materials[faces[0] as usize],
                ..Cluster::default()
            };
            for f in faces {
                for c in soup.triangles[f as usize] {
                    let id = *ids.entry(c).or_insert_with(|| {
                        out.corners.push(soup.corners[c as usize]);
                        out.corners.len() as u16 - 1
                    });
                    out.indices.push(id);
                }
            }
            out
        })
        .collect()
}

/// Works the clusters that are left down, level by level, for as long as it
/// gets anywhere. Places in `outer` stay. `last` may let loose pieces go.
fn reduce(
    work: &mut Worked,
    outer: &HashSet<[i32; 3]>,
    settings: &Settings,
    floor: Floor,
    last: bool,
    progress: &Progress,
) {
    // Who made each cluster, for errors that only grow on the way up.
    let mut maker: HashMap<u32, u32> = HashMap::new();
    for (g, group) in work.groups.iter().enumerate() {
        for &id in &group.coarse {
            maker.insert(id, g as u32);
        }
    }
    let most = GROUP * settings.cluster as usize;
    let mut loose = false;
    loop {
        let faces = |work: &Worked| -> usize {
            work.left
                .iter()
                .map(|&id| work.clusters[id as usize].triangle_count())
                .sum()
        };
        let start = faces(work);
        // One cluster's worth is as coarse as it is worth going.
        if work.left.len() < 2 || start <= settings.cluster as usize / 2 || progress.stopped() {
            break;
        }
        let groups = grouped(work, &maker, most);
        let held = held_places(work, &groups, outer);
        let made: Vec<Option<Simpler>> = groups
            .par_iter()
            .map(|list| simpler(work, list, &held, settings, loose))
            .collect();
        let (mut left, mut crossed, mut stuck) = (Vec::new(), 0, 0);
        for (list, made) in groups.into_iter().zip(made) {
            let Some(made) = made else {
                stuck += 1;
                left.extend(list);
                continue;
            };
            crossed += made.crossed as usize;
            let from = |id: &u32| maker.get(id).map(|&g| &work.groups[g as usize]);
            let worst =
                |of: fn(&Group) -> f64| list.iter().filter_map(from).map(of).fold(0.0, f64::max);
            let error = worst(|g| g.error) + made.apart.at_most;
            if made.clusters.is_empty() || (start <= floor.faces && error > floor.error) {
                stuck += 1;
                left.extend(list);
                continue;
            }
            let id = work.groups.len() as u32;
            let balls: Vec<Ball> = list
                .iter()
                .map(|id| {
                    from(id).map_or_else(
                        || Ball::of_cluster(&work.clusters[*id as usize]),
                        |g| g.ball,
                    )
                })
                .collect();
            let first = work.clusters.len() as u32;
            let coarse: Vec<u32> = (first..first + made.clusters.len() as u32).collect();
            let group = Group {
                error,
                slide: worst(|g| g.slide) + made.apart.slide,
                turn: worst(|g| g.turn) + made.apart.turn,
                ball: Ball::around(&balls),
                coarse: coarse.clone(),
                fine: list,
            };
            work.clusters.extend(made.clusters);
            for &c in &coarse {
                maker.insert(c, id);
            }
            left.extend(coarse);
            work.groups.push(group);
        }
        work.left = left;
        let end = faces(work);
        work.crossed += crossed;
        if end as f64 > start as f64 * 0.95 {
            if last && !loose {
                loose = true;
                continue;
            }
            work.stuck += stuck;
            break;
        }
    }
}

/// Puts the clusters that are left in groups of neighbours.
fn grouped(work: &Worked, maker: &HashMap<u32, u32>, most: usize) -> Vec<Vec<u32>> {
    let mut edges: Vec<([i32; 3], [i32; 3], u32)> = Vec::new();
    let mut members = Vec::with_capacity(work.left.len());
    for (n, &id) in work.left.iter().enumerate() {
        let cluster = &work.clusters[id as usize];
        let (low, high) = cluster.bounds();
        members.push(Member {
            centre: std::array::from_fn(|i| low[i] + (high[i] - low[i]) / 2),
            faces: cluster.triangle_count(),
            from: maker.get(&id).copied().unwrap_or(u32::MAX),
        });
        let mut own: HashMap<([i32; 3], [i32; 3]), u32> = HashMap::new();
        for t in cluster.triangles() {
            for k in 0..3 {
                let (a, b) = (t[k].at, t[(k + 1) % 3].at);
                *own.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        edges.extend(
            own.into_iter()
                .filter(|(_, count)| *count == 1)
                .map(|((a, b), _)| (a, b, n as u32)),
        );
    }
    edges.par_sort_unstable();
    let mut joins: HashMap<(u32, u32), u32> = HashMap::new();
    for run in edges.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        for (i, a) in run.iter().enumerate() {
            for b in &run[i + 1..] {
                *joins.entry((a.2, b.2)).or_default() += 1;
            }
        }
    }
    cluster::group(&members, &joins, most)
        .into_iter()
        .map(|list| list.into_iter().map(|n| work.left[n as usize]).collect())
        .collect()
}

/// Places used by more than one group, or from outside.
fn held_places(work: &Worked, groups: &[Vec<u32>], outer: &HashSet<[i32; 3]>) -> HashSet<[i32; 3]> {
    let mut uses: Vec<([i32; 3], u32)> = groups
        .par_iter()
        .enumerate()
        .flat_map_iter(|(g, list)| {
            let mut places: Vec<[i32; 3]> = list
                .iter()
                .flat_map(|&id| work.clusters[id as usize].corners.iter().map(|c| c.at))
                .collect();
            places.sort_unstable();
            places.dedup();
            places.into_iter().map(move |p| (p, g as u32))
        })
        .collect();
    uses.par_sort_unstable();
    let mut held = outer.clone();
    for run in uses.chunk_by(|a, b| a.0 == b.0) {
        if run.len() > 1 {
            held.insert(run[0].0);
        }
    }
    held
}

pub(crate) struct Simpler {
    pub clusters: Vec<Cluster>,
    pub apart: measure::Apart,
    pub crossed: bool,
}

/// One group made simpler, or nothing when it won't go.
pub(crate) fn simpler(
    work: &Worked,
    list: &[u32],
    held: &HashSet<[i32; 3]>,
    settings: &Settings,
    loose: bool,
) -> Option<Simpler> {
    let clusters: Vec<&Cluster> = list.iter().map(|&id| &work.clusters[id as usize]).collect();
    simpler_clusters(&clusters, held, settings, loose)
}

pub(crate) fn simpler_clusters(
    clusters: &[&Cluster],
    held: &HashSet<[i32; 3]>,
    settings: &Settings,
    loose: bool,
) -> Option<Simpler> {
    let fine = Soup::of(
        clusters
            .iter()
            .flat_map(|cluster| cluster.triangles().map(|t| (cluster.material, t))),
    );
    let holds: Vec<bool> = fine.places.iter().map(|p| held.contains(p)).collect();
    let all = fine.triangles.len();
    let passes = |soup: &Soup, enough: usize| Near::new(soup).crossings(enough);
    let mut allowed = None;
    let mut crossed = false;
    // Half first, then less of a change if that makes faces cross. Seams are
    // crossed only when the group won't get simpler along them.
    let ways = [false, true].map(|cross| [0.5, 0.625, 0.75].map(|share| (cross, share)));
    let mut stuck = false;
    for (cross, share) in ways.into_iter().flatten() {
        if cross != stuck {
            continue;
        }
        let left = simplify::simplify(
            &fine,
            &holds,
            Ask {
                target: (all as f64 * share) as usize,
                normals: settings.normals as f64,
                textures: settings.textures as f64,
                loose,
                cross,
            },
        );
        if left.len() as f64 > all as f64 * WORTH {
            if cross {
                break;
            }
            stuck = true;
            continue;
        }
        let coarse = Soup::of(
            left.into_iter()
                .map(|(m, t)| (m, t.map(|c| fine.corners[c as usize]))),
        );
        if settings.thin && !loose {
            let allowed = *allowed.get_or_insert_with(|| passes(&fine, usize::MAX));
            if passes(&coarse, allowed + 1) > allowed {
                crossed = true;
                continue;
            }
        }
        if !holds_still(&rim(&fine, &holds), &rim_in(&coarse, &fine, &holds)) {
            debug_assert!(cross, "a held edge moved");
            continue;
        }
        return Some(Simpler {
            apart: apart(&fine, &coarse),
            clusters: clusters_of(&coarse, settings.cluster as usize),
            crossed,
        });
    }
    crossed.then(|| Simpler {
        clusters: Vec::new(),
        apart: measure::Apart::default(),
        crossed,
    })
}

type Rim = Vec<([i32; 3], [i32; 3])>;

/// The directed edges between held places that have no face on the other side.
fn rim(soup: &Soup, held: &[bool]) -> Rim {
    let mut edges: HashMap<([i32; 3], [i32; 3]), i32> = HashMap::new();
    for t in &soup.triangles {
        let p = soup.places_of(*t);
        for k in 0..3 {
            let (a, b) = (p[k], p[(k + 1) % 3]);
            if held[a as usize] && held[b as usize] {
                let (a, b) = (soup.places[a as usize], soup.places[b as usize]);
                *edges.entry((a, b)).or_default() += 1;
                *edges.entry((b, a)).or_default() -= 1;
            }
        }
    }
    let mut out: Rim = edges
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .flat_map(|(edge, n)| std::iter::repeat_n(edge, n as usize))
        .collect();
    out.sort_unstable();
    out
}

/// Whether every edge of `before` is still there. An open rim may have got
/// shorter ways between held places, which nothing else borders on.
fn holds_still(before: &Rim, after: &Rim) -> bool {
    let mut left = after.iter();
    before.iter().all(|edge| left.any(|other| other == edge))
}

/// The same for a simpler soup, whose places are numbered differently.
fn rim_in(soup: &Soup, before: &Soup, held: &[bool]) -> Rim {
    let fixed: HashSet<[i32; 3]> = before
        .places
        .iter()
        .zip(held)
        .filter(|(_, held)| **held)
        .map(|(p, _)| *p)
        .collect();
    let held: Vec<bool> = soup.places.iter().map(|p| fixed.contains(p)).collect();
    rim(soup, &held)
}

/// Each material against itself, so that one can't creep over another.
fn apart(fine: &Soup, coarse: &Soup) -> measure::Apart {
    let mut kinds = fine.materials.clone();
    kinds.sort_unstable();
    kinds.dedup();
    if kinds.len() == 1 {
        return measure::apart(fine, coarse);
    }
    let only = |soup: &Soup, kind: u16| {
        Soup::of(
            soup.triangles
                .iter()
                .zip(&soup.materials)
                .filter(|(_, m)| **m == kind)
                .map(|(t, m)| (*m, t.map(|c| soup.corners[c as usize]))),
        )
    };
    let mut worst = measure::Apart::default();
    for kind in kinds {
        let (a, b) = (only(fine, kind), only(coarse, kind));
        let one = if b.triangles.is_empty() {
            // It went altogether: count all of it, and how far off the rest is.
            let rest = measure::apart(fine, coarse);
            let (mut low, mut high) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
            for p in &a.places {
                let p = DVec3::from(p.map(|v| v as f64));
                low = low.min(p);
                high = high.max(p);
            }
            measure::Apart {
                at_most: rest.at_most + (high - low).length(),
                ..rest
            }
        } else {
            measure::apart(&a, &b)
        };
        worst.at_most = worst.at_most.max(one.at_most);
        worst.at_least = worst.at_least.max(one.at_least);
        worst.slide = worst.slide.max(one.slide);
        worst.turn = worst.turn.max(one.turn);
    }
    worst
}

// --- To a pack and back -------------------------------------------------------

/// What a bake says about itself in its pack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notes {
    pub settings: Settings,
    pub receipts: Vec<crate::gltf::Receipt>,
    pub strokes: Vec<Stroke>,
    pub report: Report,
    /// Parts that stay ordinary, and why.
    pub kept: Vec<Refusal>,
    pub notes: Vec<String>,
}

/// What its author should know about a bake.
fn said(report: &Report, lattice: &Lattice) -> Vec<String> {
    let mut out = Vec::new();
    if lattice.uv_step > -8 {
        out.push(
            "Some of its texture coordinates are so far from nought that textures sit roughly \
             everywhere: bring every one near the texture"
                .into(),
        );
    }
    if report.lost > 0 {
        out.push(format!(
            "{} faces are thinner than the grid and were left out, up to {:.3} from the rest: \
             stand the model nearer to its own origin",
            report.lost, report.lost_error
        ));
    }
    if report.coarsest > 20_000 && report.coarsest * 4 > report.finest {
        out.push(format!(
            "Its coarsest level still has {} of its {} triangles, which always stay loaded: \
             join its loose triangles and export it with smooth normals",
            report.coarsest, report.finest
        ));
    }
    out
}

/// Lays a bake out as a pack.
pub fn pack(
    source: &Source,
    strokes: &[Stroke],
    settings: &Settings,
    baked: &Baked,
) -> pack::Written {
    use crate::cut::{ClusterRow, Graph, GroupRow, NONE};
    let looks: Vec<pack::Look> = source
        .materials
        .iter()
        .map(|m| pack::Look {
            name: m.name.clone(),
            has: m.has,
            double_sided: m.double_sided,
            index: m.index,
        })
        .collect();
    let mut maker = vec![NONE; baked.clusters.len()];
    let mut used = vec![false; baked.clusters.len()];
    let mut home = vec![NONE; baked.clusters.len()];
    for (g, group) in baked.groups.iter().enumerate() {
        for &c in &group.coarse {
            maker[c as usize] = g as u32;
        }
        for &c in &group.fine {
            used[c as usize] = true;
        }
    }
    for (s, section) in baked.sections.iter().enumerate() {
        home[section.clusters.start as usize..section.clusters.end as usize].fill(s as u32);
    }
    // Clusters in the order of their pages.
    let coarsest: Vec<u32> = (0..baked.clusters.len() as u32)
        .filter(|&c| !used[c as usize])
        .collect();
    let lists: Vec<&[u32]> = std::iter::once(&coarsest[..])
        .chain(baked.groups.iter().map(|g| &g.fine[..]))
        .collect();
    let mut graph = Graph {
        coarsest: coarsest.len() as u32,
        ..Graph::default()
    };
    for (page, list) in lists.iter().enumerate() {
        let first = graph.clusters.len() as u32;
        for &c in *list {
            let cluster = &baked.clusters[c as usize];
            let (low, high) = cluster.bounds();
            graph.clusters.push(ClusterRow {
                maker: maker[c as usize],
                user: if page == 0 { NONE } else { page as u32 - 1 },
                section: home[c as usize],
                material: cluster.material,
                corners: cluster.corners.len() as u16,
                indices: cluster.indices.len() as u32,
                low: baked.lattice.point(low).into(),
                high: baked.lattice.point(high).into(),
            });
        }
        if page > 0 {
            let group = &baked.groups[page - 1];
            graph.groups.push(GroupRow {
                fine: (first, graph.clusters.len() as u32),
                error: group.error,
                slide: group.slide,
                turn: group.turn,
                centre: group.ball.centre.into(),
                radius: group.ball.radius,
                ..GroupRow::default()
            });
        }
    }
    let pages: Vec<(Vec<u8>, u32)> = lists
        .par_iter()
        .map(|list| {
            let clusters: Vec<&Cluster> =
                list.iter().map(|&c| &baked.clusters[c as usize]).collect();
            pack::write_page(&clusters, &looks)
        })
        .collect();
    let sections: Vec<pack::SectionRow> = baked
        .sections
        .iter()
        .map(|s| pack::SectionRow {
            key: s.key,
            name: s.name.clone(),
            groups: (s.groups.start, s.groups.end),
            low: baked.lattice.point(s.low).into(),
            high: baked.lattice.point(s.high).into(),
            turned_down: s.turned_down,
        })
        .collect();
    let about = pack::About {
        baker: crate::BAKER_VERSION,
        lattice: baked.lattice,
        materials: looks,
        notes: serde_json::to_value(Notes {
            settings: *settings,
            receipts: source.receipts.clone(),
            strokes: strokes.to_vec(),
            // Which sections were quick to make says nothing about the pack.
            report: Report {
                reused: 0,
                ..baked.report.clone()
            },
            kept: source.kept.clone(),
            notes: (source.notes.iter().cloned())
                .chain(said(&baked.report, &baked.lattice))
                .collect(),
        })
        .expect("plain data"),
    };
    pack::write_head(&about, &graph, &sections, pages)
}

/// An older pack, for its sections that are still the same.
pub struct Old<'a> {
    head: pack::Head,
    file: &'a [u8],
    by_key: HashMap<[u8; 16], u32>,
    clusters: Vec<Vec<u32>>,
}

impl<'a> Old<'a> {
    pub fn open(file: &'a [u8]) -> Result<Self, String> {
        let end = pack::read_start(file)? as usize;
        let head = pack::read_head(file.get(..end).ok_or("it is cut short")?, file.len() as u64)?;
        if head.about.baker != crate::BAKER_VERSION {
            return Err("it was made by another version".into());
        }
        let mut clusters = vec![Vec::new(); head.sections.len()];
        for (c, row) in head.graph.clusters.iter().enumerate() {
            if let Some(list) = clusters.get_mut(row.section as usize) {
                list.push(c as u32);
            }
        }
        Ok(Self {
            by_key: (head.sections.iter().enumerate())
                .map(|(s, row)| (row.key, s as u32))
                .collect(),
            head,
            file,
            clusters,
        })
    }

    pub fn head(&self) -> &pack::Head {
        &self.head
    }

    pub fn page(&self, page: u32) -> Result<Vec<Cluster>, String> {
        let row = &self.head.pages[page as usize];
        let bytes = &self.file[row.at as usize..][..row.stored as usize];
        pack::read_page(&self.head, page, bytes)
    }
}

impl Before for Old<'_> {
    fn section(&self, key: &[u8; 16]) -> Option<Worked> {
        use crate::cut::NONE;
        let s = *self.by_key.get(key)?;
        let graph = &self.head.graph;
        let list = &self.clusters[s as usize];
        let mut pages: HashMap<u32, Vec<Cluster>> = HashMap::new();
        let [crossed, stuck] = self.head.sections[s as usize]
            .turned_down
            .map(|n| n as usize);
        let mut out = Worked {
            crossed,
            stuck,
            ..Worked::default()
        };
        let mut ids: HashMap<u32, u32> = HashMap::new();
        for &c in list {
            let row = &graph.clusters[c as usize];
            let page = if row.user == NONE { 0 } else { row.user + 1 };
            let clusters = match pages.entry(page) {
                std::collections::hash_map::Entry::Occupied(known) => known.into_mut(),
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(self.page(page).ok()?)
                }
            };
            let first = self.head.clusters_of(page).start as u32;
            ids.insert(c, out.clusters.len() as u32);
            out.clusters.push(clusters[(c - first) as usize].clone());
        }
        let (from, to) = self.head.sections[s as usize].groups;
        let inside = |c: &u32| {
            let user = graph.clusters[*c as usize].user;
            user != NONE && (from..to).contains(&user)
        };
        for g in from..to {
            let row = &graph.groups[g as usize];
            let name = |c: u32| ids.get(&c).copied();
            out.groups.push(Group {
                fine: graph.fine_of(g).map(name).collect::<Option<_>>()?,
                coarse: graph
                    .coarse_of(g)
                    .iter()
                    .map(|&c| name(c))
                    .collect::<Option<_>>()?,
                error: row.error,
                slide: row.slide,
                turn: row.turn,
                ball: Ball {
                    centre: DVec3::from(row.centre),
                    radius: row.radius,
                },
            });
        }
        out.left = list.iter().filter(|c| !inside(c)).map(|c| ids[c]).collect();
        Some(out)
    }
}

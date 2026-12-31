//! Holds what stops a body against what the shots saw, one apart from the
//! other: nothing solid where they looked through, nothing seen that a body
//! would fall through, and openings a body gets through all the way.

use crate::calibrate::Standing;
use crate::show::solid;
use crate::surface::distance;
use crate::view::View;
use crate::work::{Names, Piece, Proxy, Worked};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A body that has to fit, standing up.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Body {
    pub radius: f32,
    pub height: f32,
    /// How high a step it gets up.
    pub step: f32,
}

impl Default for Body {
    fn default() -> Self {
        Self {
            radius: 0.3,
            height: 1.8,
            step: 0.3,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Solidity {
    pub id: String,
    /// Share of the space it stops a body in that shots looked through.
    pub air: f32,
    /// Share of what was seen of it that nothing stops a body at.
    pub bare: f32,
}

/// What a body meets in an opening.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Way {
    /// Clear all the way, this far along the opening from its middle.
    Clear { aside: f32 },
    /// Too narrow or too low by itself.
    Tight,
    /// This is in the way.
    Blocked { by: String },
    /// Nothing to stand on, this far in.
    NoFloor { at: f32 },
    /// Nobody saw whether it goes on.
    Unseen,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Passage {
    pub piece: String,
    pub opening: usize,
    pub middle: Vec3,
    /// The floor right in it, or its lower rim where there is none.
    pub foot: Vec3,
    pub clear: [f32; 2],
    pub authored: bool,
    pub way: Way,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Checked {
    pub pieces: Vec<Solidity>,
    pub passages: Vec<Passage>,
}

/// Everything solid, cut up so that only what is near is looked at.
pub struct Solids {
    cell: f32,
    pub triangles: Vec<([Vec3; 3], u32)>,
    grid: HashMap<[i32; 3], Vec<u32>>,
}

impl Solids {
    pub fn new(pieces: &[Piece]) -> Self {
        let mut out = Self {
            cell: 0.5,
            triangles: Vec::new(),
            grid: HashMap::new(),
        };
        for (n, piece) in pieces.iter().enumerate().filter(|(_, p)| !p.skip) {
            for t in solid(piece) {
                let id = out.triangles.len() as u32;
                let lo = t[0].min(t[1]).min(t[2]);
                let hi = t[0].max(t[1]).max(t[2]);
                for key in out.keys(lo, hi) {
                    out.grid.entry(key).or_default().push(id);
                }
                out.triangles.push((t, n as u32));
            }
        }
        out
    }

    fn keys(&self, lo: Vec3, hi: Vec3) -> impl Iterator<Item = [i32; 3]> + use<> {
        let (lo, hi) = (
            (lo / self.cell).floor().as_ivec3(),
            (hi / self.cell).floor().as_ivec3(),
        );
        (lo.x..=hi.x).flat_map(move |x| {
            (lo.y..=hi.y).flat_map(move |y| (lo.z..=hi.z).map(move |z| [x, y, z]))
        })
    }

    /// The nearest solid to a spot within `reach`: how far, and whose.
    pub fn near(&self, p: Vec3, reach: f32) -> Option<(f32, u32)> {
        let mut best: Option<(f32, u32)> = None;
        for key in self.keys(p - reach, p + reach) {
            for id in self.grid.get(&key).into_iter().flatten() {
                let (t, own) = &self.triangles[*id as usize];
                let far = distance(p, *t);
                if far <= reach && best.is_none_or(|b| far < b.0) {
                    best = Some((far, *own));
                }
            }
        }
        best
    }

    /// How far below a spot something is.
    pub fn below(&self, p: Vec3, reach: f32) -> Option<f32> {
        let mut best = None::<f32>;
        for key in self.keys(p - Vec3::Y * reach, p) {
            for id in self.grid.get(&key).into_iter().flatten() {
                let ([a, b, c], _) = self.triangles[*id as usize];
                let n = (b - a).cross(c - a);
                if n.y.abs() < 1e-9 {
                    continue;
                }
                let far = n.dot(p - a) / n.y;
                let q = p - Vec3::Y * far;
                let inside = [(a, b), (b, c), (c, a)]
                    .iter()
                    .all(|(s, e)| (*e - *s).cross(q - *s).dot(n) >= -1e-7);
                if far >= 0.0 && far <= reach && inside && best.is_none_or(|b| far < b) {
                    best = Some(far);
                }
            }
        }
        best
    }
}

/// Whether a shot looked right through a spot.
fn through(views: &[&View], p: Vec3, cell: f32) -> bool {
    views.iter().any(|view| {
        let Some(depth) = &view.depth else {
            return false;
        };
        let local = view.pose.within(p.as_dvec3());
        let Some(px) = view.deep.see(local) else {
            return false;
        };
        let Some((seen, _)) = depth.around(px) else {
            return false;
        };
        let deep = view.deep.deep(local);
        f64::from(seen) > deep + 3.0 * view.doubt(deep) + 2.0 * f64::from(cell) && depth.steady(px)
    })
}

/// `views` may be the ones kept out as well: they saw what was empty too.
pub fn check(
    worked: &Worked,
    names: &Names,
    pieces: &[Piece],
    views: &[&View],
    body: &Body,
) -> Checked {
    let solids = Solids::new(pieces);
    let mut out = Checked::default();
    for piece in pieces.iter().filter(|p| !p.skip) {
        let spots = inside(piece);
        let air = spots
            .iter()
            .filter(|p| through(views, **p, worked.cell))
            .count();
        let own = names.ids.iter().position(|id| *id == piece.id);
        let mut bare = (0, 0);
        if let Some(own) = own {
            let slack = worked.cell * 1.5 + piece.spread;
            for t in worked.segments[own].triangles.iter().step_by(3) {
                if worked.support[*t as usize].standing() == Standing::Seen {
                    let near = solids.near(worked.mesh.middle(*t as usize), slack.max(0.05));
                    bare.1 += 1;
                    bare.0 += usize::from(near.is_none());
                }
            }
        }
        out.pieces.push(Solidity {
            id: piece.id.clone(),
            air: air as f32 / spots.len().max(1) as f32,
            bare: bare.0 as f32 / bare.1.max(1) as f32,
        });
        if let Some(slab) = &piece.slab
            && slab.face.way().y.abs() < 0.5
        {
            for (k, opening) in piece.openings.iter().enumerate() {
                if !opening.to_floor {
                    continue;
                }
                let middle = (opening.shape.lo + opening.shape.hi) / 2.0;
                let foot = slab.face.put(glam::Vec2::new(middle.x, opening.shape.lo.y));
                out.passages.push(Passage {
                    piece: piece.id.clone(),
                    opening: k,
                    middle: slab.face.put(middle),
                    clear: opening.clear.to_array(),
                    foot: {
                        let from = foot + Vec3::Y * body.step;
                        let down = solids.below(from, body.step * 2.0 + 0.05);
                        down.map_or(foot, |down| from - Vec3::Y * down)
                    },
                    authored: opening.authored,
                    way: pass(
                        &solids,
                        pieces,
                        foot,
                        slab.face.way(),
                        slab.face.u,
                        opening.clear.to_array(),
                        body,
                    ),
                });
            }
        }
    }
    out
}

/// Spots all through what stops a body, a little inside its skin.
fn inside(piece: &Piece) -> Vec<Vec3> {
    let mut out = Vec::new();
    for proxy in &piece.solids {
        match proxy {
            Proxy::Box { at, turn, size } => {
                let count = (*size / 0.08).ceil().clamp(Vec3::ONE, Vec3::splat(40.0));
                for i in 0..count.x as usize {
                    for j in 0..count.y as usize {
                        for k in 0..count.z as usize {
                            let s = (Vec3::new(i as f32, j as f32, k as f32) + 0.5) / count - 0.5;
                            out.push(*at + *turn * (s * *size));
                        }
                    }
                }
            }
            Proxy::Hull | Proxy::Surface => {
                // Only where it goes: a surface has no inside.
                let skins = if matches!(proxy, Proxy::Hull) {
                    crate::show::hull(&piece.model.positions)
                } else {
                    (0..piece.model.triangles.len())
                        .map(|t| piece.model.corners(t))
                        .collect()
                };
                for [a, b, c] in skins {
                    let way = (b - a).cross(c - a).normalize_or_zero();
                    out.push((a + b + c) / 3.0 - way * 0.02);
                }
            }
        }
    }
    out
}

/// Takes a body through an opening, from one side of the wall to the other,
/// and tries how far to the side it has to keep.
fn pass(
    solids: &Solids,
    pieces: &[Piece],
    foot: Vec3,
    way: Vec3,
    along: Vec3,
    clear: [f32; 2],
    body: &Body,
) -> Way {
    if clear[0] < body.radius * 2.0 || clear[1] < body.height {
        return Way::Tight;
    }
    let room = (clear[0] / 2.0 - body.radius).max(0.0);
    let mut why = None;
    for n in 0..9 {
        // The middle first, then to either side of it.
        let aside = room * [0.0, 0.25, -0.25, 0.5, -0.5, 0.75, -0.75, 1.0, -1.0][n];
        match lane(solids, pieces, foot + along * aside, way, body) {
            Ok(()) => return Way::Clear { aside },
            Err(said) => {
                why.get_or_insert(said);
            }
        }
    }
    why.unwrap_or(Way::Unseen)
}

fn lane(solids: &Solids, pieces: &[Piece], foot: Vec3, way: Vec3, body: &Body) -> Result<(), Way> {
    let reach = body.radius + 0.55;
    let steps = 24;
    let mut ground = foot.y;
    for n in 0..=steps {
        let far = reach - 2.0 * reach * n as f32 / steps as f32;
        let p = foot + way * far;
        let from = Vec3::new(p.x, ground + body.step, p.z);
        let Some(down) = solids.below(from, body.step * 2.0 + 0.05) else {
            return Err(Way::NoFloor { at: far });
        };
        ground = from.y - down;
        // Spheres up the body, a hair off the ground and off what it brushes.
        let slim = body.radius * 0.96;
        let mut up = body.radius + body.step * 0.35;
        loop {
            let at = Vec3::new(p.x, ground + up, p.z);
            if let Some((_, by)) = solids.near(at, slim) {
                return Err(Way::Blocked {
                    by: pieces[by as usize].name.clone(),
                });
            }
            if up >= body.height - body.radius {
                break;
            }
            up = (up + body.radius).min(body.height - body.radius);
        }
    }
    Ok(())
}

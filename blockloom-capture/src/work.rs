//! From shots to pieces, step by step: what was seen, what things that is,
//! and each thing as its author wants it. The slow half is done once for a
//! capture. The other half is done again whenever its author decides
//! something.

use crate::bake::{Sight, Texture, bake};
use crate::calibrate::{Calibration, Standing};
use crate::land::{self, Land};
use crate::model::{self, Model};
use crate::pieces::{Fit, Kind, Match, Segment, recognise, segments};
use crate::simplify::simplify;
use crate::slab::{self, Oblong, Opening, Slab};
use crate::spec::{AddedShape, Capture, Decision, Form, Region, Role, Solid};
use crate::surface::{Mesh, Support, extract, kept, support};
use crate::view::{Loose, View, each};
use crate::volume::{Volume, bounds};
use glam::{DVec3, Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Everything a capture saw, read from its files and placed in the world.
pub struct Ready {
    pub calibration: Calibration,
    pub views: Vec<View>,
    /// Points of scans that know which way they face, and how far off they
    /// may be.
    pub loose: Vec<Loose>,
    pub off: f64,
}

impl Ready {
    /// The shots that may be used. The rest are to check with.
    pub fn used(&self) -> Vec<&View> {
        self.views.iter().filter(|v| !v.held).collect()
    }
}

/// What the shots come to, before anybody decided anything.
pub struct Worked {
    pub cell: f32,
    pub region: Region,
    /// All that stands in the way of a look, borne out or not.
    pub solid: Vec<[Vec3; 3]>,
    pub mesh: Mesh,
    pub support: Vec<Support>,
    pub segments: Vec<Segment>,
    /// By the segment they are of.
    pub slabs: BTreeMap<usize, Slab>,
    pub land: Option<Land>,
    /// How much was too small to be a thing, in square metres.
    pub crumbs: f32,
    /// How many triangles stand on what: unseen, conflicted, thin and seen.
    pub counts: [usize; 4],
}

/// What each segment is called, so that it is the same thing from one time to
/// the next.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Names {
    pub ids: Vec<String>,
    /// Segments that could be more than one piece of before.
    pub unsure: BTreeMap<String, Vec<String>>,
    /// Pieces of before that weren't seen this time.
    pub missing: Vec<String>,
}

/// How far a wall goes back when nobody saw its other side.
const THICK: f32 = 0.12;

pub fn work(
    capture: &Capture,
    ready: &Ready,
    tell: &(dyn Fn(&str, f32) + Sync),
) -> Result<Worked, String> {
    capture.allowed()?;
    let used = ready.used();
    if !used.iter().any(|v| v.depth.is_some()) && ready.loose.is_empty() {
        return Err(
            "Nothing here says how far away anything is: add depth maps or a scan, or work depth out from the photos"
                .into(),
        );
    }
    let region = match capture.region {
        Some(region) => region,
        None => {
            let (lo, hi) = bounds(&used, &ready.loose).ok_or("The shots saw next to nothing")?;
            Region {
                lo: lo.to_array(),
                hi: hi.to_array(),
            }
        }
    };
    let cell = capture.cell;
    tell("Putting depth together", 0.1);
    let mut volume = Volume::new(DVec3::from(region.lo), DVec3::from(region.hi), cell)?;
    volume.see(&used);
    volume.touch(&ready.loose, ready.off);
    tell("Finding surfaces", 0.4);
    let mesh = extract(&volume);
    drop(volume);
    if mesh.triangles.is_empty() {
        return Err("No surface came out: check the poses and the size of the depth maps".into());
    }
    let mut said = support(&mesh, &used, cell);
    if !ready.loose.is_empty() {
        // Points that know their side bear a surface out by themselves.
        vouch(&mesh, &mut said, &ready.loose, cell as f32);
    }
    let mut counts = [0; 4];
    for s in &said {
        counts[match s.standing() {
            Standing::Conflicted => 1,
            Standing::Thin => 2,
            Standing::Seen => 3,
            _ => 0,
        }] += 1;
    }
    let solid = (0..mesh.triangles.len())
        .filter(|t| said[*t].hits > 0)
        .map(|t| mesh.corners(t))
        .collect();
    let small = (cell * cell) as f32 * 12.0;
    let (mesh, support) = kept(&mesh, &said, small);
    tell("Telling things apart", 0.6);
    let cell = cell as f32;
    let (mut found, crumbs, ground) = if capture.land {
        let (land, rocks, crumbs) = land::split(&mesh, &used, cell)?;
        (rocks, crumbs, Some(land))
    } else {
        let (found, crumbs) = segments(&mesh, cell, small * 2.5);
        (found, crumbs, None)
    };
    stand(&mut found, ground.as_ref(), cell);
    tell("Looking through doorways", 0.8);
    let slabs = slabs(&mesh, &found, &used, cell);
    Ok(Worked {
        cell,
        region,
        solid,
        mesh,
        support,
        segments: found,
        slabs,
        land: ground,
        crumbs,
        counts,
    })
}

fn vouch(mesh: &Mesh, said: &mut [Support], loose: &[Loose], cell: f32) {
    let key = |p: Vec3| (p / (cell * 1.5)).floor().as_ivec3();
    let mut grid: std::collections::HashMap<glam::IVec3, (u32, Vec3)> = Default::default();
    for (p, n) in loose {
        let spot = grid.entry(key(Vec3::from(*p))).or_default();
        spot.0 += 1;
        spot.1 += Vec3::from(*n);
    }
    for (t, s) in said.iter_mut().enumerate() {
        if let Some((count, way)) = grid.get(&key(mesh.middle(t)))
            && way.normalize_or_zero().dot(mesh.way(t).normalize_or_zero()) > 0.4
        {
            s.hits = s.hits.saturating_add((*count).min(2) as u8);
            s.passes |= 1 << 31;
        }
    }
}

/// Things that nearly reach the ground stand on it.
fn stand(found: &mut [Segment], land: Option<&Land>, cell: f32) {
    let floor = found.iter().find_map(|s| match s.kind {
        Kind::Slab(flat) if flat.way.y > 0.97 => Some(flat.at),
        _ => None,
    });
    for segment in found {
        let Some(fit) = &mut segment.fit else {
            continue;
        };
        let ground = land.and_then(|l| l.at(fit.at.x, fit.at.z)).or(floor);
        let low = fit.at.y - fit.size.y / 2.0;
        if let Some(ground) = ground
            && !fit.sides[2]
            && low > ground - cell
            && low < ground + cell * 4.0
        {
            fit.size.y += low - ground;
            fit.at.y -= (low - ground) / 2.0;
        }
    }
}

fn slabs(mesh: &Mesh, found: &[Segment], views: &[&View], cell: f32) -> BTreeMap<usize, Slab> {
    let faces: Vec<(usize, crate::pieces::Flat)> = found
        .iter()
        .enumerate()
        .filter_map(|(n, s)| match s.kind {
            Kind::Slab(flat) => Some((n, flat)),
            Kind::Thing => None,
        })
        .collect();
    // Level ones line up with the longest wall.
    let wall = faces.iter().find(|(_, f)| f.way.y.abs() < 0.5);
    let along = wall.map_or(Vec3::Z, |(_, f)| f.way);
    let mut out: BTreeMap<usize, Slab> = faces
        .iter()
        .filter_map(|(n, flat)| {
            let others: Vec<_> = faces
                .iter()
                .filter(|(o, _)| o != n)
                .map(|(_, f)| *f)
                .collect();
            let points = found[*n]
                .triangles
                .iter()
                .flat_map(|t| mesh.corners(*t as usize));
            Some((*n, slab::look(flat, along, points, &others, views, cell)?))
        })
        .collect();
    // Both sides of a wall have the same hole in it. Whoever saw more of it
    // speaks for both.
    let was = out.clone();
    for (n, flat) in &faces {
        let Some(back) = behind(&faces, flat).and_then(|o| was.get(&o)) else {
            continue;
        };
        let Some(own) = out.get_mut(n) else { continue };
        for theirs in &back.openings {
            let ends = [theirs.shape.lo, theirs.shape.hi].map(|m| own.face.take(back.face.put(m)));
            let shape = Oblong {
                lo: ends[0].min(ends[1]).max(own.reach.lo),
                hi: ends[0].max(ends[1]).min(own.reach.hi),
            };
            let over = |o: &Opening| {
                (o.shape.hi.min(shape.hi) - o.shape.lo.max(shape.lo))
                    .cmpgt(Vec2::ZERO)
                    .all()
            };
            if let Some(hole) = own.openings.iter_mut().find(|o| over(o)) {
                hole.shape.lo = hole.shape.lo.min(shape.lo);
                hole.shape.hi = hole.shape.hi.max(shape.hi);
                if theirs.clear.element_product() > hole.clear.element_product() {
                    hole.clear = theirs.clear;
                }
                hole.to_floor |= theirs.to_floor;
            }
        }
    }
    out
}

/// The other side of the same wall.
fn behind(faces: &[(usize, crate::pieces::Flat)], own: &crate::pieces::Flat) -> Option<usize> {
    faces
        .iter()
        .filter(|(_, f)| f.way.dot(own.way) < -0.98)
        // Both sides face away from each other.
        .filter(|(_, f)| (0.03..0.7).contains(&(own.at + f.at)))
        .min_by(|(_, a), (_, b)| a.at.total_cmp(&b.at))
        .map(|(n, _)| *n)
}

/// Names what was found by what the capture knew before.
pub fn names(capture: &Capture, found: &[Segment]) -> Names {
    let now: Vec<_> = found.iter().map(Segment::known).collect();
    let said = recognise(&now, &capture.known);
    let mut taken: std::collections::BTreeSet<String> = capture.known.keys().cloned().collect();
    taken.insert(LAND.into());
    let mut ids = Vec::new();
    let mut unsure = BTreeMap::new();
    for (segment, said) in found.iter().zip(said) {
        if let Match::Same(id) = said {
            ids.push(id);
            continue;
        }
        let word: String = segment
            .name
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let fresh = std::iter::once(word.clone())
            .chain((2..).map(|n| format!("{word}-n{n}")))
            .find(|id| !taken.contains(id))
            .unwrap_or(word);
        taken.insert(fresh.clone());
        if let Match::Unsure(like) = said {
            unsure.insert(fresh.clone(), like);
        }
        ids.push(fresh);
    }
    let missing = capture
        .known
        .keys()
        .filter(|id| !ids.contains(id))
        .cloned()
        .collect();
    Names {
        ids,
        unsure,
        missing,
    }
}

/// What the open land of a capture is called.
pub const LAND: &str = "land";

/// What stops a body, in the world.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Proxy {
    Box {
        at: Vec3,
        turn: Quat,
        size: Vec3,
    },
    /// The hull of the piece's own mesh.
    Hull,
    /// The piece's own mesh.
    Surface,
}

/// One thing, as its author wants it.
#[derive(Debug, Clone)]
pub struct Piece {
    pub id: String,
    pub name: String,
    pub role: Role,
    pub form: Form,
    pub skip: bool,
    /// Where it stands and how it is turned: what its own space starts from.
    pub at: Vec3,
    pub turn: Quat,
    /// In the world.
    pub model: Model,
    pub texture: Texture,
    pub paint: String,
    pub solids: Vec<Proxy>,
    pub openings: Vec<Opening>,
    pub slab: Option<Slab>,
    pub fit: Option<Fit>,
    /// Square metres that were seen, and that are its author's word.
    pub seen: f32,
    pub word: f32,
    /// How far shots are from each other about it, at worst.
    pub spread: f32,
    pub standing: Standing,
    pub rough: f32,
    pub metal: f32,
    /// What its author should know.
    pub notes: Vec<String>,
}

/// Pixels of texture a metre gets.
pub fn density(capture: &Capture) -> f32 {
    // No finer than the photos are where most of it was seen from.
    let sharp = capture
        .shots
        .iter()
        .filter(|s| s.photo.is_some())
        .filter_map(|s| capture.lens(&s.lens))
        .map(|l| l.focal[0] as f32)
        .fold(0.0, f32::max);
    let from = if capture.land { 6.0 } else { 2.5 };
    (sharp / from).clamp(16.0, 512.0)
}

/// Turns what was found into pieces, by what its author decided.
pub fn finish(capture: &Capture, ready: &Ready, worked: &Worked, names: &Names) -> Vec<Piece> {
    let sight = Sight::new(&ready.used(), &worked.solid, worked.cell);
    let dense = density(capture);
    let mut jobs: Vec<Vec<usize>> = Vec::new();
    // Joined ones are worked on with the one they went into.
    let into = |n: usize| {
        let mut id = names.ids[n].clone();
        for _ in 0..8 {
            match capture.decisions.get(&id).and_then(|d| d.into.clone()) {
                Some(next) if names.ids.contains(&next) => id = next,
                _ => break,
            }
        }
        names.ids.iter().position(|o| *o == id).unwrap_or(n)
    };
    for n in 0..worked.segments.len() {
        if into(n) == n {
            let mut own = vec![n];
            own.extend((0..worked.segments.len()).filter(|o| *o != n && into(*o) == n));
            jobs.push(own);
        }
    }
    let mut out: Vec<Piece> = each(jobs, |own| {
        piece(capture, worked, names, &sight, dense, &own)
    });
    if let Some(land) = &worked.land {
        out.insert(0, ground(capture, land, &sight, dense));
    }
    for added in &capture.added {
        if let AddedShape::Box { at, size, turn } = &added.shape {
            let fit = Fit {
                form: Form::Box,
                at: DVec3::from(*at).as_vec3(),
                size: DVec3::from(*size).as_vec3().max(Vec3::splat(0.005)),
                turn: *turn as f32,
                off: 0.0,
                sides: [false; 6],
            };
            let model = model::simple(&fit, 4.0);
            let mut piece = blank(&added.id, &added.name, "Added");
            piece.role = added.role;
            piece.form = Form::Box;
            piece.word = model.area();
            piece.model = model;
            piece.paint = if added.color.is_empty() {
                "#9A958C".into()
            } else {
                added.color.clone()
            };
            piece.standing = Standing::Authored;
            (piece.at, piece.turn) = (fit.at, Quat::from_rotation_y(fit.turn.to_radians()));
            piece.solids = proxies(added.solid, &piece, Some(&fit));
            piece.fit = Some(fit);
            out.push(piece);
        }
    }
    out
}

fn blank(id: &str, name: &str, or: &str) -> Piece {
    Piece {
        id: id.into(),
        name: if name.trim().is_empty() {
            or.into()
        } else {
            name.trim().into()
        },
        role: Role::Unsaid,
        form: Form::AsSeen,
        skip: false,
        at: Vec3::ZERO,
        turn: Quat::IDENTITY,
        model: Model::default(),
        texture: Texture::default(),
        paint: String::new(),
        solids: vec![],
        openings: vec![],
        slab: None,
        fit: None,
        seen: 0.0,
        word: 0.0,
        spread: 0.0,
        standing: Standing::Unseen,
        rough: 0.85,
        metal: 0.0,
        notes: vec![],
    }
}

/// How far behind this slab its other side is, if it was seen.
fn other_side(worked: &Worked, n: usize) -> Option<f32> {
    let Kind::Slab(own) = worked.segments[n].kind else {
        return None;
    };
    worked
        .segments
        .iter()
        .filter_map(|s| match s.kind {
            Kind::Slab(flat) if flat.way.dot(own.way) < -0.98 => {
                // Both sides face away from each other.
                let apart = own.at + flat.at;
                (apart > 0.03 && apart < 0.7).then_some(apart)
            }
            _ => None,
        })
        .min_by(f32::total_cmp)
}

fn piece(
    capture: &Capture,
    worked: &Worked,
    names: &Names,
    sight: &Sight,
    dense: f32,
    own: &[usize],
) -> Piece {
    let n = own[0];
    let segment = &worked.segments[n];
    let id = &names.ids[n];
    let none = Decision::default();
    let said = capture.decisions.get(id);
    let decided = said.unwrap_or(&none);
    let mut out = blank(id, &decided.name, &segment.name);
    out.role = match decided.role {
        Role::Unsaid => segment.role,
        role => role,
    };
    out.skip = decided.skip;
    (out.rough, out.metal) = (
        decided.rough.unwrap_or(0.85).clamp(0.0, 1.0) as f32,
        decided.metal.unwrap_or(0.0).clamp(0.0, 1.0) as f32,
    );
    out.paint.clone_from(&decided.paint);
    let triangles: Vec<u32> = own
        .iter()
        .flat_map(|n| worked.segments[*n].triangles.iter().copied())
        .collect();
    let mut spreads: Vec<f32> = triangles
        .iter()
        .map(|t| worked.support[*t as usize].spread)
        .collect();
    spreads.sort_by(f32::total_cmp);
    out.spread = spreads.get(spreads.len() * 9 / 10).copied().unwrap_or(0.0);
    let thin = triangles
        .iter()
        .filter(|t| worked.support[**t as usize].standing() == Standing::Thin)
        .count();
    out.standing = if thin * 2 > triangles.len() {
        Standing::Thin
    } else {
        Standing::Seen
    };
    let shift = DVec3::from(decided.shift).as_vec3();
    let grow = DVec3::from(decided.grow).as_vec3();

    // A side of a doorway is part of the wall it is cut in.
    if let Some(wall) = reveal(worked, segment)
        && said.is_none()
    {
        out.skip = true;
        out.notes.push(format!(
            "The side of an opening in {wall}, which has its own"
        ));
    }
    if let Some(like) = names.unsure.get(id) {
        let like = like.join(", ");
        out.notes.push(format!(
            "It could be {like} of before: say which, or that it is new"
        ));
    }

    let good = segment.fit.filter(|f| {
        f.off < worked.cell * 0.9 && f.sides.iter().filter(|s| **s).count() >= 3 && own.len() == 1
    });
    let form = decided.form.unwrap_or(match (&segment.kind, good) {
        (Kind::Slab(_), _) => Form::Slab,
        // Rock is never quite a box.
        (Kind::Thing, Some(fit)) if !capture.land => fit.form,
        _ => Form::AsSeen,
    });
    let slab = worked.slabs.get(&n).filter(|_| form == Form::Slab);
    let mut fit = None;
    if let Some(slab) = slab {
        let mut slab = slab.clone();
        slab.face.origin += shift;
        slab.reach.lo -= Vec2::new(grow.x, grow.y) / 2.0;
        slab.reach.hi += Vec2::new(grow.x, grow.y) / 2.0;
        for added in &capture.added {
            if let AddedShape::Opening { piece, at, size } = &added.shape
                && piece == id
            {
                let lo = glam::DVec2::from(*at).as_vec2() + slab.reach.lo;
                let shape = Oblong {
                    lo,
                    hi: lo + glam::DVec2::from(*size).as_vec2(),
                };
                // One said over one that was found takes its place.
                slab.openings.retain(|o| {
                    let (a, b) = (o.shape.lo.max(shape.lo), o.shape.hi.min(shape.hi));
                    (b - a).cmple(Vec2::ZERO).any()
                });
                slab.openings.push(Opening {
                    shape,
                    clear: shape.size(),
                    to_floor: slab.face.way().y.abs() < 0.5 && at[1] < 0.02,
                    authored: true,
                });
            }
        }
        let thick = other_side(worked, n).map_or(THICK, |apart| apart / 2.0) + grow.z.max(0.0);
        out.model = model::slab(
            &slab,
            decided.fill,
            if slab.face.way().y.abs() < 0.5 {
                thick
            } else {
                0.0
            },
            dense,
        );
        let [_, _, unknown] = slab.shares();
        if !decided.fill && unknown > 0.02 {
            out.notes.push(format!(
                "{:.0} percent of it wasn't seen and is open: tick Close what nobody saw, or leave it",
                unknown * 100.0
            ));
        }
        let face = slab.face;
        let turn = Quat::from_mat3(&glam::Mat3::from_cols(face.u, face.v, face.way())).normalize();
        out.at = face.put((slab.reach.lo + slab.reach.hi) / 2.0);
        out.turn = upright(face.way());
        if decided.solid != Solid::None {
            let boxes = slab::solids(&slab, decided.fill);
            out.solids = match decided.solid {
                Solid::Shape if boxes.len() > BOXES => vec![Proxy::Surface],
                Solid::Surface => vec![Proxy::Surface],
                _ => boxes
                    .into_iter()
                    .map(|o| {
                        let size = o.size();
                        Proxy::Box {
                            at: face.put((o.lo + o.hi) / 2.0) - face.way() * (thick / 2.0),
                            turn,
                            size: Vec3::new(size.x, size.y, thick),
                        }
                    })
                    .collect(),
            };
        }
        out.openings.clone_from(&slab.openings);
        out.slab = Some(slab);
    } else if let (Form::Box | Form::Post, Some(mut own)) = (form, segment.fit) {
        if own.form != form {
            // The other of the two, over the same space.
            own.form = form;
            if form == Form::Post {
                own.size.x = own.size.x.max(own.size.z);
            }
        }
        own.at += shift;
        own.size = (own.size + grow).max(Vec3::splat(0.005));
        out.model = model::simple(&own, dense);
        (out.at, out.turn) = (own.at, Quat::from_rotation_y(own.turn.to_radians()));
        let names = ["left", "right", "underside", "top", "back", "front"];
        let unseen: Vec<&str> = (0..6)
            .filter(|n| !own.sides[*n])
            .map(|n| names[n])
            .collect();
        if !unseen.is_empty() {
            out.notes.push(format!(
                "Nobody saw its {}: they are where the rest of it says",
                unseen.join(", ")
            ));
        }
        if own.off > worked.cell {
            out.notes.push(format!(
                "It isn't quite that shape: up to {:.0} mm off",
                own.off * 1000.0
            ));
        }
        fit = Some(own);
    } else {
        let mut part = worked.mesh.part(triangles.iter().map(|t| *t as usize));
        for p in &mut part.positions {
            *p += shift;
        }
        let mut part = simplify(&part, worked.cell * 0.22, 12);
        let mut seen = part.triangles.len();
        if decided.fill {
            seen = model::close(&mut part);
        }
        let [lo, hi] = part.bounds();
        out.at = Vec3::new((lo.x + hi.x) / 2.0, lo.y, (lo.z + hi.z) / 2.0);
        out.model = model::as_seen(&part, seen, dense);
        if !decided.fill {
            out.notes.push("Open where nobody looked".into());
        }
    }
    out.form = if out.slab.is_some() {
        Form::Slab
    } else {
        fit.map_or(Form::AsSeen, |f| f.form)
    };
    for t in 0..out.model.triangles.len() {
        let [a, b, c] = out.model.corners(t);
        let area = (b - a).cross(c - a).length() / 2.0;
        if out.model.authored[t] {
            out.word += area
        } else {
            out.seen += area
        }
    }
    if out.slab.is_none() {
        out.solids = proxies(decided.solid, &out, fit.as_ref());
    }
    out.fit = fit;
    out.texture = bake(&out.model, sight);
    if out.texture.share < 0.98 && !out.texture.rgb.is_empty() {
        let share = (1.0 - out.texture.share) * 100.0;
        out.notes.push(format!(
            "No photo shows {share:.0} percent of its colors: they are filled in from beside"
        ));
    }
    out
}

/// The turn of something upright that faces `way`.
fn upright(way: Vec3) -> Quat {
    if way.y.abs() > 0.5 {
        return Quat::IDENTITY;
    }
    // An actor looks along its own -Z.
    Quat::from_rotation_y((-way.x).atan2(-way.z))
}

/// More boxes than this and a wall's own surface serves better.
const BOXES: usize = 24;

fn proxies(solid: Solid, piece: &Piece, fit: Option<&Fit>) -> Vec<Proxy> {
    match (solid, piece.form, fit) {
        (Solid::None, ..) => vec![],
        (Solid::Surface, ..) => vec![Proxy::Surface],
        (Solid::Hull, ..) => vec![Proxy::Hull],
        (Solid::Shape, Form::Box, Some(fit)) => vec![Proxy::Box {
            at: fit.at,
            turn: Quat::from_rotation_y(fit.turn.to_radians()),
            size: fit.size,
        }],
        (Solid::Shape, Form::Post, _) => vec![Proxy::Hull],
        // Something that moves needs a shape without a hollow.
        (Solid::Shape, ..) if piece.role == Role::Loose => vec![Proxy::Hull],
        (Solid::Shape, ..) => vec![Proxy::Surface],
    }
}

/// The wall whose opening a thing is only the side of.
fn reveal(worked: &Worked, segment: &Segment) -> Option<String> {
    if !matches!(segment.kind, Kind::Thing) {
        return None;
    }
    let margin = worked.cell * 3.0;
    for (n, slab) in &worked.slabs {
        let deep = other_side(worked, *n).unwrap_or(0.4) + margin;
        for opening in &slab.openings {
            let inside = segment.triangles.iter().all(|t| {
                let p = worked.mesh.middle(*t as usize);
                let (m, back) = (slab.face.take(p), slab.face.way().dot(slab.face.origin - p));
                let hole = Oblong {
                    lo: opening.shape.lo - margin,
                    hi: opening.shape.hi + margin,
                };
                hole.holds(m) && back > -margin && back < deep
            });
            if inside {
                return Some(worked.segments[*n].name.clone());
            }
        }
    }
    None
}

fn ground(capture: &Capture, land: &Land, sight: &Sight, dense: f32) -> Piece {
    let decided = capture.decisions.get(LAND).cloned().unwrap_or_default();
    let mut out = blank(LAND, &decided.name, "Land");
    out.role = Role::Land;
    out.form = Form::Land;
    out.skip = decided.skip;
    out.model = land.model(dense);
    out.texture = bake(&out.model, sight);
    let known = land.share();
    let area = out.model.area();
    (out.seen, out.word) = (area * known, area * (1.0 - known));
    out.standing = Standing::Seen;
    out.solids = vec![Proxy::Surface];
    if known < 0.995 {
        let share = (1.0 - known) * 100.0;
        out.notes.push(if decided.fill {
            format!("{share:.0} percent of the ground is your word: nobody saw it")
        } else {
            format!("Nobody saw {share:.0} percent of the ground: tick Close what nobody saw, or it has holes there")
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Lens;
    use crate::check::{Way, check};
    use crate::fixture;
    use crate::score::score;
    use glam::Vec3Swizzles;

    fn quiet(_: &str, _: f32) {}

    fn seen(pieces: &[Piece], at: [f32; 3]) -> &Piece {
        let at = Vec3::from(at);
        let far = |p: &&Piece| p.fit.map_or(9.0, |f| f.at.distance(at));
        pieces
            .iter()
            .min_by(|a, b| far(a).total_cmp(&far(b)))
            .unwrap()
    }

    #[test]
    fn a_workshop_comes_out_as_things_that_hold_up_from_where_nobody_stood() {
        let place = fixture::workshop();
        let lens = Lens::flat("l", [300, 225], 206.0);
        let (mut capture, ready) =
            fixture::ready(&place, fixture::workshop_poses(28), &lens, 5.0, 6);
        capture.leave.basis = crate::spec::Basis::Unsaid;
        assert!(
            work(&capture, &ready, &quiet)
                .err()
                .unwrap()
                .contains("whose capture")
        );
        capture.leave.basis = crate::spec::Basis::Synthetic;
        let worked = work(&capture, &ready, &quiet).unwrap();
        let names = names(&capture, &worked.segments);
        let pieces = finish(&capture, &ready, &worked, &names);
        for p in &pieces {
            println!(
                "{:10} {:?} {} {:.2} {:.2} {:?}",
                p.id, p.form, p.skip, p.seen, p.word, p.notes
            );
        }
        let views: Vec<&View> = ready.views.iter().collect();
        for view in views.iter().filter(|v| v.held) {
            let said = score(view, &pieces, worked.cell, &worked.region);
            println!("{said:?}");
            assert!(
                said.there > 0.88 && said.half < 0.045 && said.false_solid < 0.04,
                "{said:?}"
            );
            assert!(said.color > said.blank + 6.0, "{said:?}");
        }
        // A crate and a drum are what they are, where they are.
        let crated = seen(&pieces, [1.35, 0.25, -0.9]);
        let fit = crated.fit.unwrap();
        assert_eq!(crated.form, Form::Box);
        assert!((fit.size - 0.5).abs().max_element() < 0.04, "{fit:?}");
        assert!(matches!(crated.solids[..], [Proxy::Box { .. }]));
        let drum = seen(&pieces, [-0.5, 0.44, 1.45]);
        assert_eq!(drum.form, Form::Post);
        assert!(
            (drum.fit.unwrap().size - Vec3::new(0.58, 0.88, 0.58))
                .abs()
                .max_element()
                < 0.05
        );

        // What stops a body is held against what was seen, by itself.
        let body = Default::default();
        let said = check(&worked, &names, &pieces, &views, &body);
        println!("{:?}", said.passages);
        assert!(
            said.pieces.iter().all(|p| p.air < 0.2 && p.bare < 0.03),
            "{said:?}"
        );
        assert!(!said.passages.is_empty());
        assert!(
            said.passages
                .iter()
                .all(|p| matches!(p.way, Way::Clear { .. }))
        );

        let wall = said.passages[0].piece.clone();
        let mut own = capture.clone();
        // Bricked up, the shots that looked through it say so.
        let [mx, _, mz] = said.passages[0].middle.to_array().map(f64::from);
        own.added.push(crate::spec::Added {
            id: "bricks".into(),
            name: "Bricks".into(),
            shape: AddedShape::Box {
                at: [mx, 1.0, mz],
                size: [0.3, 2.0, 1.4],
                turn: 0.0,
            },
            color: String::new(),
            role: Role::Building,
            solid: Solid::Shape,
        });
        let again = finish(&own, &ready, &worked, &names);
        assert_eq!(again.last().unwrap().standing, Standing::Authored);
        let blocked = check(&worked, &names, &again, &views, &body);
        assert_eq!(
            blocked.passages[0].way,
            Way::Blocked {
                by: "Bricks".into()
            }
        );
        assert!(blocked.pieces.last().unwrap().air > 0.5);

        // Decisions change a piece and nothing else, and what is closed by
        // its author says so.
        let (id, mut own) = (crated.id.clone(), capture.clone());
        own.decisions.insert(
            id.clone(),
            Decision {
                name: "Oak crate".into(),
                role: Role::Loose,
                shift: [0.0, 0.0, 0.25],
                grow: [0.1, 0.0, 0.0],
                paint: "#804020".into(),
                ..Decision::default()
            },
        );
        own.decisions.insert(
            wall.clone(),
            Decision {
                fill: true,
                ..Decision::default()
            },
        );
        let other = names
            .ids
            .iter()
            .find(|i| i.starts_with("thing"))
            .unwrap()
            .clone();
        own.decisions.insert(
            other.clone(),
            Decision {
                fill: true,
                ..Decision::default()
            },
        );
        let changed = finish(&own, &ready, &worked, &names);
        for (was, now) in pieces.iter().zip(&changed) {
            assert_eq!(was.id, now.id);
            if now.id == id {
                assert_eq!(now.name, "Oak crate");
                let (a, b) = (was.fit.unwrap(), now.fit.unwrap());
                assert!((b.at - a.at - Vec3::Z * 0.25).length() < 1e-5);
                assert!((b.size.x - a.size.x - 0.1).abs() < 1e-5);
            } else if now.id == other {
                assert!(now.word > 0.0 && was.word == 0.0);
            } else if now.id != wall {
                assert_eq!(was.model, now.model);
                assert_eq!(was.texture, now.texture);
            }
        }

        // Other shots of the same place: the same things keep their names.
        let mut later = capture.clone();
        later.known = names
            .ids
            .iter()
            .cloned()
            .zip(worked.segments.iter().map(Segment::known))
            .collect();
        let mut less = ready.views.clone();
        less.retain(|v| v.id != "s3" && v.id != "s8" && v.id != "s14");
        let less = Ready {
            views: less,
            calibration: ready.calibration.clone(),
            loose: vec![],
            off: 0.0,
        };
        let second = work(&later, &less, &quiet).unwrap();
        let then = super::names(&later, &second.segments);
        let big = |w: &Worked, names: &Names| -> std::collections::BTreeSet<String> {
            let all = names.ids.iter().zip(&w.segments);
            all.filter(|(_, s)| s.area > 0.4)
                .map(|(id, _)| id.clone())
                .collect()
        };
        let (a, b) = (big(&worked, &names), big(&second, &then));
        assert!(b.iter().all(|id| names.ids.contains(id)), "{b:?}");
        assert!(
            a.iter().filter(|id| then.ids.contains(id)).count() + 1 >= a.len(),
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn an_outcrop_comes_out_as_land_and_rocks() {
        let place = fixture::outcrop();
        let lens = Lens::flat("l", [180, 135], 124.0);
        let (mut capture, ready) =
            fixture::ready(&place, fixture::outcrop_poses(28), &lens, 16.0, 6);
        capture.land = true;
        capture.cell = 0.1;
        capture.region = Some(Region {
            lo: [-7.5, -3.0, -7.5],
            hi: [7.5, 6.0, 7.5],
        });
        capture.decisions.insert(
            "rock".into(),
            Decision {
                fill: true,
                ..Decision::default()
            },
        );
        let worked = work(&capture, &ready, &quiet).unwrap();
        let names = names(&capture, &worked.segments);
        let land = worked.land.as_ref().unwrap();
        let mut offs: Vec<f32> = Vec::new();
        for n in 0..land.heights.len() {
            let p = land.spot(n % land.size[0], n / land.size[0]);
            if land.known[n] {
                offs.push((p.y - fixture::meadow(p.x.into(), p.z.into()) as f32).abs());
            } else if p.xz().length() < 1.0 {
                // Under the ledge nobody saw it, and it doesn't say so.
                assert!(land.at(p.x, p.z).is_some());
            }
        }
        offs.sort_by(f32::total_cmp);
        let at = |q: f32| offs[(offs.len() as f32 * q) as usize];
        println!(
            "known {:.2} off {:?}",
            land.share(),
            [0.5, 0.9, 0.99].map(at)
        );
        assert!(at(0.5) < 0.03 && at(0.95) < 0.12);
        assert!(
            land.share() < 0.9,
            "the middle of the ledge hides the ground"
        );
        let pieces = finish(&capture, &ready, &worked, &names);
        for p in &pieces {
            println!(
                "{:10} {:?} seen {:.2} word {:.2} at {:?} {:?}",
                p.id, p.form, p.seen, p.word, p.at, p.notes
            );
        }
        let rocks: Vec<&Piece> = pieces
            .iter()
            .filter(|p| p.form == Form::AsSeen && !p.skip)
            .collect();
        assert_eq!(rocks.len(), 3);
        assert!(rocks[0].word > 0.0 && rocks[1].word == 0.0);
        for view in ready.views.iter().filter(|v| v.held) {
            let said = score(view, &pieces, worked.cell, &worked.region);
            println!("{said:?}");
            assert!(
                said.there > 0.8 && said.half < 0.1 && said.false_solid < 0.01,
                "{said:?}"
            );
            assert!(said.color > said.blank + 6.0, "{said:?}");
        }
    }
}

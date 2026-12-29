//! Turns a [`Source`] into a [`Bake`], or says why it can't be.

use crate::attach::{self, Attachment, Placed};
use crate::check;
use crate::curve::Cubic;
use crate::frame::{self, Frame};
use crate::path::{Path, Upright, vec};
use crate::profile::{Line, Profile};
use crate::sweep::{self, Page, Solid};
use crate::track::Track;
use blockloom_schema_derive::Schema;
use glam::DVec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Most rings one corridor bakes to.
pub const MAX_RINGS: usize = 65_536;
/// Most triangles drawn or collided with.
pub const MAX_TRIANGLES: usize = 2_000_000;
/// Halvings of one piece before it counts as impossible.
const MAX_DEPTH: u32 = 22;
/// The slowest a path may move, as a share of the piece it is on. Slower than
/// this it has no direction worth the name.
const LEAST_SPEED: f64 = 1e-4;
/// Two pieces meeting at more than this many degrees make a corner.
const CORNER: f64 = 1.0;

/// How closely the rings follow the path.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Quality {
    /// How far the flat pieces may be from the true curve, at the path and at
    /// the edges of the profile.
    #[schema(label = "Off by at most", unit = "m", min = 0.0005, max = 1)]
    pub deviation: f32,
    /// How far one ring may be turned from the last.
    #[schema(label = "Turn per ring", unit = "°", min = 0.5, max = 45)]
    pub turn: f32,
    /// The longest a flat piece may be.
    #[schema(label = "Longest piece", unit = "m", min = 0.05, max = 1000)]
    pub step: f32,
}

impl Default for Quality {
    fn default() -> Self {
        Self {
            deviation: 0.01,
            turn: 6.0,
            step: 8.0,
        }
    }
}

impl Quality {
    pub fn normalize(&mut self) {
        let usual = Self::default();
        let sane = |v: f32, lo: f32, hi: f32, usual: f32| {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                usual
            }
        };
        self.deviation = sane(self.deviation, 0.0005, 1.0, usual.deviation);
        self.turn = sane(self.turn, 0.5, 45.0, usual.turn);
        self.step = sane(self.step, 0.05, 1000.0, usual.step);
    }
}

/// Everything a corridor is made from. Plain data: no rings, no meshes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Source {
    pub path: Path,
    pub profile: Profile,
    /// Things set along it at even steps or at one place.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    #[schema(advanced)]
    pub quality: Quality,
}

impl Source {
    pub fn normalize(&mut self) {
        self.path.normalize();
        self.profile.normalize();
        self.quality.normalize();
        for attachment in &mut self.attachments {
            attachment.normalize();
        }
    }

    /// The files a bake reads: textures, then models.
    pub fn files(&self) -> (Vec<&str>, Vec<&str>) {
        let mut textures: Vec<&str> = self
            .profile
            .surfaces
            .iter()
            .map(|s| s.texture.as_str())
            .filter(|t| !t.is_empty())
            .collect();
        textures.sort_unstable();
        textures.dedup();
        let mut models: Vec<&str> = self
            .attachments
            .iter()
            .filter_map(Attachment::model)
            .collect();
        models.sort_unstable();
        models.dedup();
        (textures, models)
    }
}

/// The files a [`Source`] names, read by whoever has a folder.
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    /// Image files by path, as they are.
    pub images: BTreeMap<String, Vec<u8>>,
    /// `.glb` files by path, with the triangles they collide as.
    pub models: BTreeMap<String, Model>,
}

#[derive(Debug, Clone, Default)]
pub struct Model {
    pub glb: Vec<u8>,
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TroubleKind {
    /// Knots that make no path.
    Path,
    /// A corner where the way through has to be smooth.
    Corner,
    /// The path stops or turns back on itself.
    Stops,
    /// Straight up, where the corridor has to stay level.
    Steep,
    /// A bend tighter than the profile is wide.
    Tight,
    /// It runs into itself.
    Crosses,
    Profile,
    Attachment,
    /// More rings or triangles than a corridor may have.
    Budget,
}

/// Why a source can't be baked, where, and what to do about it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trouble {
    pub kind: TroubleKind,
    pub message: String,
    /// The knot to look at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub knot: Option<u32>,
    /// The place to look at, from the corridor's actor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<[f32; 3]>,
}

impl Trouble {
    pub fn new(kind: TroubleKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            knot: None,
            place: None,
        }
    }

    pub(crate) fn knot(mut self, id: u32) -> Self {
        self.knot = Some(id);
        self
    }

    pub(crate) fn place(self, ring: &Ring) -> Self {
        self.at(ring.place)
    }

    fn at(mut self, place: DVec3) -> Self {
        self.place = Some(crate::path::arr(place));
        self
    }
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Trouble {}

/// One cross-section of the finished corridor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ring {
    pub place: DVec3,
    /// Metres from the start.
    pub along: f64,
    pub frame: Frame,
    pub width: f64,
    /// Which piece of the path it is on, and how far through.
    pub segment: usize,
    pub t: f64,
}

impl Ring {
    pub(crate) fn on(&self, [x, y]: [f64; 2]) -> DVec3 {
        self.place + self.frame.right * x + self.frame.up * y
    }

    pub(crate) fn point(&self, line: &Line, i: usize) -> DVec3 {
        self.on(line.point(i, self.width))
    }
}

/// What a bake came to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Stats {
    /// Metres along the corridor.
    pub length: f64,
    /// The true curve is longer than that by no more than this.
    pub short_by: f64,
    pub rings: usize,
    pub triangles: usize,
    pub solid_triangles: usize,
    /// Things set along it.
    pub placed: usize,
}

/// One accepted revision of a corridor: what is drawn, what is solid and what
/// is measured, all from the same rings.
#[derive(Debug, Clone)]
pub struct Bake {
    pub track: Track,
    pub rings: Vec<Ring>,
    /// What is drawn, in stretches that can be culled one by one.
    pub pages: Vec<Page>,
    pub solid: Solid,
    pub placed: Vec<Placed>,
    pub stats: Stats,
}

struct Cutter<'a> {
    path: &'a Path,
    quality: Quality,
    /// How far the profile reaches at its own width.
    radius: f64,
    out: Vec<(usize, f64)>,
    short_by: f64,
}

/// Why a stretch still can't stand as one flat piece.
#[derive(Clone, Copy)]
enum Unfit {
    Stops,
    Coarse,
}

impl Cutter<'_> {
    fn fits(&self, cubic: &Cubic, segment: usize, a: f64, b: f64, speed: f64) -> Result<(), Unfit> {
        let chord = cubic.chord();
        let long = chord.length();
        if long < 1e-9 {
            return Err(Unfit::Stops);
        }
        let along = chord / long;
        // The derivative stays inside its control points, so if all three go
        // forwards the whole stretch does.
        let mut cone = 1.0f64;
        for d in cubic.hodograph() {
            let forward = d.dot(along);
            if forward.is_nan() || forward / (b - a) < speed {
                return Err(Unfit::Stops);
            }
            cone = cone.min(forward / d.length());
        }
        let mut turn = 2.0 * libm::acos(cone.clamp(-1.0, 1.0));
        if self.path.upright == Upright::Level {
            // Level frames swing round faster the steeper the way.
            turn /= libm::hypot(along.x, along.z).max(0.05);
        }
        let ((wa, ba), (wb, bb)) = (self.path.between(segment, a), self.path.between(segment, b));
        let roll = (bb - ba).to_radians().abs();
        let turn = turn + roll;
        let radius = self.radius * wa.max(wb);
        let surface = cubic.sag()
            + radius * turn * turn / 8.0
            + cubic.skew() * (self.radius * (wb - wa).abs() + radius * roll);
        let (lo, hi) = cubic.length_bounds();
        let deviation = self.quality.deviation as f64;
        let fine = surface <= deviation
            && hi - lo <= deviation * (b - a)
            && turn <= (self.quality.turn as f64).to_radians()
            && long <= self.quality.step as f64;
        if fine { Ok(()) } else { Err(Unfit::Coarse) }
    }

    fn cut(
        &mut self,
        cubic: Cubic,
        segment: usize,
        a: f64,
        b: f64,
        speed: f64,
        depth: u32,
    ) -> Result<(), Trouble> {
        let unfit = match self.fits(&cubic, segment, a, b, speed) {
            Ok(()) => {
                if self.out.len() >= MAX_RINGS {
                    return Err(Trouble::new(
                        TroubleKind::Budget,
                        format!(
                            "The corridor needs more than {MAX_RINGS} rings: split it into shorter corridors, or let Quality be coarser"
                        ),
                    ));
                }
                let (lo, hi) = cubic.length_bounds();
                self.short_by += hi - lo;
                self.out.push((segment, a));
                return Ok(());
            }
            Err(unfit) => unfit,
        };
        if depth == MAX_DEPTH {
            let knots = &self.path.knots;
            let near = if a + b < 1.0 { segment } else { segment + 1 } % knots.len();
            let id = knots[near].id;
            let trouble = match unfit {
                Unfit::Stops => Trouble::new(
                    TroubleKind::Stops,
                    format!(
                        "The path stops or doubles back near knot {id}: move its handles apart, or move the knot"
                    ),
                ),
                Unfit::Coarse => Trouble::new(
                    TroubleKind::Budget,
                    format!(
                        "The path bends too sharply near knot {id} to follow: ease the bend, or let Quality be coarser"
                    ),
                ),
            };
            return Err(trouble.knot(id).at(cubic.0[0]));
        }
        let (near, far) = cubic.split(0.5);
        let middle = (a + b) * 0.5;
        self.cut(near, segment, a, middle, speed, depth + 1)?;
        self.cut(far, segment, middle, b, speed, depth + 1)
    }
}

/// The rings of a source, checked, without any mesh. Quick enough to draw
/// while a knot is dragged.
pub fn rings(source: &Source) -> Result<Vec<Ring>, Trouble> {
    let lines = source.profile.lines()?;
    lay(source, &lines).map(|(rings, _)| rings)
}

fn lay(source: &Source, lines: &[Line]) -> Result<(Vec<Ring>, f64), Trouble> {
    let path = &source.path;
    let cubics = path.cubics()?;
    let n = path.knots.len();
    let mut quality = source.quality;
    quality.normalize();
    let mut cutter = Cutter {
        path,
        quality,
        radius: check::radius(lines, 1.0),
        out: Vec::new(),
        short_by: 0.0,
    };
    for i in 0..cubics.len() {
        let (a, b) = (&path.knots[i], &path.knots[(i + 1) % n]);
        if (vec(a.at) - vec(b.at)).length() < 1e-3 {
            return Err(Trouble::new(
                TroubleKind::Path,
                format!(
                    "Knots {} and {} are in the same place: move or remove one",
                    a.id, b.id
                ),
            )
            .knot(b.id)
            .at(vec(b.at)));
        }
    }
    for (i, cubic) in cubics.iter().enumerate() {
        let long = cubic.length_bounds().1;
        cutter.cut(*cubic, i, 0.0, 1.0, long * LEAST_SPEED, 0)?;
    }
    // Pieces have to run on into each other.
    let joins = if path.closed {
        cubics.len()
    } else {
        cubics.len() - 1
    };
    for i in 0..joins {
        let j = (i + 1) % cubics.len();
        let (a, b) = (cubics[i].hodograph()[2], cubics[j].hodograph()[0]);
        let angle = libm::atan2(a.cross(b).length(), a.dot(b)).to_degrees();
        if angle > CORNER {
            let id = path.knots[(i + 1) % n].id;
            return Err(Trouble::new(
                TroubleKind::Corner,
                format!("Knot {id} makes a corner of {angle:.0} degrees: line its two handles up, or end the corridor there and start another"),
            )
            .knot(id)
            .at(cubics[j].0[0]));
        }
    }
    let mut stops = cutter.out;
    stops.push((cubics.len() - 1, 1.0));
    let places: Vec<DVec3> = stops.iter().map(|&(i, t)| cubics[i].at(t)).collect();
    let forwards: Vec<DVec3> = stops
        .iter()
        .map(|&(i, t)| {
            let d = cubics[i].derivative(t);
            d / d.length()
        })
        .collect();
    let mut along = Vec::with_capacity(places.len());
    let mut total = 0.0;
    for (i, place) in places.iter().enumerate() {
        if i > 0 {
            total += (*place - places[i - 1]).length();
        }
        along.push(total);
    }
    let frames = frame::frames(
        &places,
        &forwards,
        path.upright,
        vec(path.up),
        path.closed,
        &along,
    )
    .map_err(|i| {
        let id = path.knots[(stops[i].0 + usize::from(stops[i].1 > 0.5)) % n].id;
        Trouble::new(
            TroubleKind::Steep,
            format!("The corridor goes straight up near knot {id}, where it can't stay level: make it less steep, or set Upright to Carried"),
        )
        .knot(id)
        .at(places[i])
    })?;
    let rings: Vec<Ring> = stops
        .iter()
        .enumerate()
        .map(|(i, &(segment, t))| {
            let (width, bank) = path.between(segment, t);
            Ring {
                place: places[i],
                along: along[i],
                frame: frames[i].banked(bank),
                width,
                segment,
                t,
            }
        })
        .collect();
    let mut rings = rings;
    if path.closed {
        // The last ring is the first one again, to the bit.
        let last = rings.len() - 1;
        rings[last].frame = rings[0].frame;
        rings[last].width = rings[0].width;
    }
    check::rings(&rings, lines)?;
    check::crossings(&rings, lines, path.closed)?;
    Ok((rings, cutter.short_by))
}

/// Bakes a source. The same source and inputs give the same bake everywhere.
pub fn compile(source: &Source, inputs: &Inputs) -> Result<Bake, Trouble> {
    let lines = source.profile.lines()?;
    let (rings, short_by) = lay(source, &lines)?;
    let triangles = |drawn: bool| -> usize {
        lines
            .iter()
            .filter(|l| if drawn { l.drawn } else { l.solid })
            .map(|l| l.edges() * 2 * (rings.len() - 1))
            .sum()
    };
    if triangles(true).max(triangles(false)) > MAX_TRIANGLES {
        return Err(Trouble::new(
            TroubleKind::Budget,
            format!(
                "The corridor comes to more than {MAX_TRIANGLES} triangles: split it into shorter corridors, or use a simpler profile"
            ),
        ));
    }
    let track = Track::new(
        &rings,
        source.path.closed,
        source.profile.lanes.clone(),
        check::reach(&lines, 1.0),
    );
    let placed = attach::place(&source.attachments, &track, &source.profile, inputs)?;
    let mut pages = sweep::pages(&rings, &lines, &source.profile, source.path.closed)?;
    let mut solid = sweep::solid(&rings, &lines, source.path.closed)?;
    attach::build(&placed, &source.profile, inputs, &mut pages, &mut solid);
    let stats = Stats {
        length: track.length(),
        short_by,
        rings: rings.len(),
        triangles: pages.iter().map(Page::triangles).sum::<usize>()
            + placed.iter().map(|p| p.drawn(inputs)).sum::<usize>(),
        solid_triangles: solid.indices.len() / 3,
        placed: placed.len(),
    };
    if stats.triangles.max(stats.solid_triangles) > MAX_TRIANGLES {
        return Err(Trouble::new(
            TroubleKind::Budget,
            format!(
                "The corridor and what is set along it come to more than {MAX_TRIANGLES} triangles: space things out, or use simpler ones"
            ),
        ));
    }
    Ok(Bake {
        track,
        rings,
        pages,
        solid,
        placed,
        stats,
    })
}

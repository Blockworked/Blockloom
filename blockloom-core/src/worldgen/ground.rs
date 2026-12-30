//! A graph's highest ground with everything it asks for laid out on it, and
//! that as a Terrain: its layers, its plants and its actors.
//!
//! The order is the order land is made in. The graph gives the shape, wear
//! softens it, buildings, rivers and ways level what they stand on, and only
//! then is anything of yours laid back over it.

use super::actors::{self, Maker, Standing};
use super::keep::{self, Before};
use super::{Form, Growth, Names, Place, Report, WATER, WayReport, Worldgen, names};
use crate::components::ActorComponent;
use crate::corridor::kernel::{Ends, FootprintRule, Inputs, Path, Source, Track, compile};
use crate::corridor::{Preset, ground as bedding, kernel::Footprint};
use crate::project::Actor;
use crate::scene::Placement;
use crate::terrain::sculpt::Erosion;
use crate::terrain::store::{self, Grid};
use crate::terrain::{Heightfield, MAX_LAYERS, Shape, TerrainSpec, pack_weights};
use blockloom_worldgen::graph::field::{Frame, Reading};
use blockloom_worldgen::graph::routes::{Footing, Route};
use blockloom_worldgen::graph::{self, Graph, Site};
use blockloom_worldgen::seed32;
use std::collections::BTreeMap;

/// How far over and under its floor a graph's ground is looked for, in its
/// own steps.
const TALL: i32 = 2048;
const DEEP: i32 = 512;
/// A lake covers at least this many samples at one height.
const LAKE: usize = 48;
const MAX_LAKES: usize = 6;
const MAX_RIVERS: usize = 24;
/// Metres a way's shoulder keeps from a building, and its middle from the edge
/// of the land.
const APART: f64 = 4.0;
const EDGE: f64 = 6.0;
/// Metres past its own width that a line's hold is asked about.
const BESIDE: f64 = 8.0;

/// One building where the graph stands it.
pub(super) struct Building {
    key: String,
    site: Site,
    /// The graph's cell its pieces are counted from, one over its floor.
    anchor: [i64; 3],
    /// Metres from the actor.
    at: [f64; 2],
    /// Metres over the actor, unless it stands on the ground.
    fixed: Option<f64>,
    /// Its footprint, lowest corner first.
    lo: [f64; 2],
    hi: [f64; 2],
    /// Metres over the actor the ground was levelled to, where it was.
    levelled: Option<f64>,
    /// It stands on ground of its own, under the highest there.
    pub under: bool,
}

impl Building {
    /// Finds the ground it stands on where that isn't the highest: a cave's
    /// floor or a ledge, which keep their shape around it.
    fn settle(&mut self, graph: &Graph, spec: &Worldgen, land: &Land) {
        let up = spec.metres_up(graph.rest(self.anchor.map(|v| v as i32)));
        let top = land.at(self.at[0], self.at[1]);
        if self.site.grounded && up < top - 2.0 * f64::from(spec.metres) {
            (self.fixed, self.under) = (Some(up), true);
        }
    }

    /// How far a spot is outside its footprint.
    fn off(&self, x: f64, z: f64) -> f64 {
        let past = |v: f64, a: usize| (self.lo[a] - v).max(v - self.hi[a]).max(0.0);
        past(x, 0).hypot(past(z, 1))
    }

    /// Whether a line runs through it, or right by it.
    fn crossed(&self, line: &Line) -> bool {
        let steps = |a: usize| ((self.hi[a] - self.lo[a]) / 2.0).ceil().max(1.0);
        let [w, d] = [steps(0), steps(1)];
        (0..=w as usize).any(|i| {
            (0..=d as usize).any(|j| {
                let x = self.lo[0] + (self.hi[0] - self.lo[0]) * i as f64 / w;
                let z = self.lo[1] + (self.hi[1] - self.lo[1]) * j as f64 / d;
                line.holds(x, z, 2.0)
            })
        })
    }
}

/// A corridor's line over the land, in metres from the actor.
pub(super) struct Line {
    pub key: String,
    pub name: String,
    pub source: Source,
    /// What it asks of the ground, in the order it is asked.
    beds: Vec<bedding::Laid>,
    print: Footprint,
    track: Track,
    at: Placement,
}

impl Line {
    pub fn new(
        (key, name): (String, String),
        source: Source,
        at: Placement,
        beds: &[bedding::Bed],
    ) -> Result<Self, String> {
        let track = compile(&source, &Inputs::default())
            .map(|bake| bake.track)
            .map_err(|t| t.message)?;
        let on = crate::corridor::measure::stood(&track, &at);
        let beside = FootprintRule {
            half: None,
            fade: BESIDE,
            height: 0.0,
        };
        let print = Footprint::new(&track, beside, |p| on.out(p.into()).to_array());
        let beds = beds
            .iter()
            .map(|bed| bedding::Laid::new(&track, &at, std::slice::from_ref(bed)))
            .collect();
        Ok(Self {
            key,
            name,
            source,
            beds,
            print,
            track,
            at,
        })
    }

    /// Whether it takes a spot or anything within `r` of it.
    fn holds(&self, x: f64, z: f64, r: f64) -> bool {
        let t = (r / BESIDE).clamp(0.0, 0.999);
        let least = 1.0 - t * t * (3.0 - 2.0 * t);
        self.print.at(x, z).iter().any(|i| i.weight >= least)
    }

    /// Its own height over a spot under it.
    fn over(&self, x: f64, z: f64) -> Option<f64> {
        let found = self.print.at(x, z);
        found.iter().find(|i| i.weight >= 1.0).map(|i| i.height)
    }

    /// How steep it gets, and how long it is.
    fn measure(&self) -> (f64, f64) {
        let on = crate::corridor::measure::stood(&self.track, &self.at);
        let length = self.track.length();
        let mut steepest: f64 = 0.0;
        let mut last: Option<glam::DVec3> = None;
        for k in 0..=(length / 2.0) as usize {
            let Some(pose) = self.track.at(k as f64 * 2.0, Ends::Clamp) else {
                continue;
            };
            let here = on.out(pose.place);
            if let Some(was) = last {
                let flat = (here.x - was.x).hypot(here.z - was.z);
                steepest = steepest.max((here.y - was.y).abs() / flat.max(1e-3));
            }
            last = Some(here);
        }
        (steepest, length)
    }
}

/// Ground in metres over the actor, one height a sample.
pub(super) struct Land {
    pub metres: Vec<f64>,
    pub shape: Shape,
}

impl Land {
    /// A place's sample, with how far it is past it.
    fn sample(&self, x: f64, z: f64) -> [(usize, f64); 2] {
        let last = f64::from(self.shape.side - 1);
        [0, 1].map(|a| {
            let size = f64::from(self.shape.size[a]);
            let v = (([x, z][a] + size / 2.0) / size * last).clamp(0.0, last);
            let whole = v.floor().min(last - 1.0);
            (whole as usize, v - whole)
        })
    }

    pub fn at(&self, x: f64, z: f64) -> f64 {
        self.read(&self.metres, x, z)
    }

    /// Any heights sampled as this land is, between their samples.
    pub fn read(&self, m: &[f64], x: f64, z: f64) -> f64 {
        let [(i, u), (j, v)] = self.sample(x, z);
        let side = self.shape.side as usize;
        let k = j * side + i;
        (m[k] * (1.0 - u) + m[k + 1] * u) * (1.0 - v)
            + (m[k + side] * (1.0 - u) + m[k + side + 1] * u) * v
    }

    pub fn nearest(&self, x: f64, z: f64) -> usize {
        let [i, j] = self.sample(x, z).map(|(k, f)| k + usize::from(f >= 0.5));
        j * self.shape.side as usize + i
    }

    /// Where sample `k` lies.
    pub fn spot(&self, k: usize) -> [f64; 2] {
        let side = self.shape.side as usize;
        let at = self.shape.local((k % side) as f32, (k / side) as f32);
        at.map(f64::from)
    }

    /// Runs `f` over every sample in a box with its place.
    fn within(&mut self, (lo, hi): ([f64; 2], [f64; 2]), mut f: impl FnMut(f64, f64, f64) -> f64) {
        let side = self.shape.side as usize;
        let [i0, j0] = self.sample(lo[0], lo[1]).map(|(k, _)| k);
        let [i1, j1] = self.sample(hi[0], hi[1]).map(|(k, _)| k + 1);
        for j in j0..=j1 {
            for i in i0..=i1 {
                let k = j * side + i;
                let [x, z] = self.spot(k);
                self.metres[k] = f(x, z, self.metres[k]);
            }
        }
    }

    /// Runs `f` over every sample with its place.
    fn each(&mut self, mut f: impl FnMut(f64, f64, f64) -> f64) {
        for k in 0..self.metres.len() {
            let [x, z] = self.spot(k);
            self.metres[k] = f(x, z, self.metres[k]);
        }
    }

    /// Metres between samples, the wider way.
    fn step(&self) -> f64 {
        let [x, z] = self.shape.spacing().map(f64::from);
        x.max(z)
    }

    pub fn top(&self) -> f64 {
        self.metres.iter().copied().fold(0.0, f64::max)
    }

    /// As samples whose fullest stands at `tall`.
    fn field(metres: &[f64], side: u32, tall: f32) -> Heightfield {
        let tall = f64::from(tall).max(1e-3);
        let samples = metres.iter().map(|m| (m / tall).clamp(0.0, 1.0) as f32);
        Heightfield {
            side,
            samples: samples.collect(),
        }
    }
}

/// Standing water at one height.
pub(super) struct Lake {
    level: f64,
    lo: [f64; 2],
    hi: [f64; 2],
    /// How much of the land's border it reaches.
    border: f64,
}

/// The land as the graph alone has it.
struct First {
    land: Land,
    /// Each sample's layers, before the terrain's own rules.
    covers: Vec<[f32; MAX_LAYERS]>,
    lakes: Vec<Lake>,
    /// Which lake a sample lies in.
    wet: Vec<Option<u8>>,
    /// Where there is no ground at all.
    void: Vec<bool>,
}

/// A floor with a roof over it, levelled for the building on it.
pub(super) struct Ledge {
    /// The land's samples it takes, by its first and how many a side.
    from: [usize; 2],
    size: [usize; 2],
    /// Metres over the actor each was at, and how far up it goes.
    moved: Vec<(f64, f64)>,
}

/// Metres a levelled ledge runs out over: rock is close on every side.
const LEDGE: f64 = 2.0;

impl Ledge {
    fn new(b: &Building, graph: &Graph, spec: &Worldgen, land: &Land) -> Option<Self> {
        let (up, fade) = (b.fixed?, b.site.bed?.min(LEDGE));
        let apron = land.step();
        let reach = apron + fade;
        let from = land
            .sample(b.lo[0] - reach, b.lo[1] - reach)
            .map(|(k, _)| k);
        let to = land
            .sample(b.hi[0] + reach, b.hi[1] + reach)
            .map(|(k, _)| k + 1);
        let size = [0, 1].map(|a| to[a] - from[a] + 1);
        let side = land.shape.side as usize;
        let within = (4.0 / spec.metres).ceil() as i32;
        let moved = (0..size[0] * size[1]).map(|n| {
            let (i, j) = (from[0] + n % size[0], from[1] + n / size[0]);
            let [x, z] = land.spot(j * side + i);
            let level = spec.steps_up(up);
            let Some(was) = graph.floor_near(spec.graph_at(x, z), level, within) else {
                return (up, 0.0);
            };
            let was = spec.metres_up(was);
            let off = (b.off(x, z) - apron).max(0.0);
            let t = (1.0 - off / fade.max(1e-6)).clamp(0.0, 1.0);
            (was, (up - was) * t * t * (3.0 - 2.0 * t))
        });
        Some(Self {
            from,
            size,
            moved: moved.collect(),
        })
    }

    /// Where its floor was at a spot and how far up it went.
    pub fn at(&self, land: &Land, x: f64, z: f64) -> Option<(f64, f64)> {
        let [(i, u), (j, v)] = land.sample(x, z);
        let there = |k: usize, a: usize| k >= self.from[a] && k + 1 < self.from[a] + self.size[a];
        if !there(i, 0) || !there(j, 1) {
            return None;
        }
        let k = (j - self.from[1]) * self.size[0] + i - self.from[0];
        let read = |of: fn(&(f64, f64)) -> f64| {
            let m = |k: usize| of(&self.moved[k]);
            (m(k) * (1.0 - u) + m(k + 1) * u) * (1.0 - v)
                + (m(k + self.size[0]) * (1.0 - u) + m(k + self.size[0] + 1) * u) * v
        };
        Some((read(|m| m.0), read(|m| m.1)))
    }
}

/// The highest ground with everything the graph asks for laid out on it.
pub(super) struct Layout {
    pub land: Land,
    /// How high each sample stood before wear and before anything was built.
    pub before: Vec<f64>,
    pub void: Vec<bool>,
    covers: Vec<[f32; MAX_LAYERS]>,
    lakes: Vec<Lake>,
    wet: Vec<Option<u8>>,
    pub buildings: Vec<Building>,
    rivers: Vec<Line>,
    ways: Vec<Line>,
    /// Corridors of yours over it.
    own: Vec<Line>,
}

impl Layout {
    pub fn new(
        place: &Place,
        owner: &Actor,
        spec: &Worldgen,
        (graph, seed): (&Graph, i64),
        shape: Shape,
        report: &mut Report,
    ) -> Result<Self, String> {
        let First {
            mut land,
            covers,
            lakes,
            wet,
            void,
        } = first(graph, spec, shape, report)?;
        let before = land.metres.clone();
        wear(&mut land, spec, seed);

        let half = shape.size.map(|v| f64::from(v) / 2.0);
        let own = actors::authored(place, owner)?;
        let rivers = rivers(graph, spec, (half, land.step()), &lakes, report);
        let mut buildings = buildings(graph, spec, half, report);
        if spec.form == Form::Solid {
            for b in &mut buildings {
                b.settle(graph, spec, &land);
            }
            buildings.retain(|b| b.fixed.is_some() || !void[land.nearest(b.at[0], b.at[1])]);
        }
        buildings.retain(|b| !own.iter().chain(&rivers).any(|line| b.crossed(line)));
        level(&mut land, &mut buildings, &[]);
        lay(&mut land, &rivers, 0);
        let ground = |x: f64, z: f64, shoulder: f64| {
            let edge = (0..2).any(|a| [x, z][a].abs() > half[a] - EDGE);
            let k = land.nearest(x, z);
            let lake = wet[k].map(|k| lakes[usize::from(k)].level);
            let height = land.at(x, z);
            let river = rivers.iter().filter_map(|r| r.over(x, z)).reduce(f64::max);
            (!void[k]).then(|| Footing {
                height,
                water: river.or(lake.filter(|level| *level > height + 0.02)),
                taken: edge
                    || buildings
                        .iter()
                        .any(|b| !b.under && b.off(x, z) < APART + shoulder)
                    || own.iter().any(|w| w.holds(x, z, 0.0)),
            })
        };
        let ways = ways(graph, spec, half, &ground, report);
        lay(&mut land, &ways, 0);
        lay(&mut land, &own, 0);
        // A way's bank ends at a building's apron, and a river keeps its
        // trench under both.
        level(&mut land, &mut buildings, &[&ways, &own]);
        lay(&mut land, &rivers, 1);
        report.buildings = buildings.len();
        Ok(Self {
            land,
            before,
            void,
            covers,
            lakes,
            wet,
            buildings,
            rivers,
            ways,
            own,
        })
    }

    /// Whether something this wide can stand on the ground at a spot.
    pub fn clear(&self, x: f64, z: f64, r: f64) -> bool {
        !self
            .buildings
            .iter()
            .any(|b| !b.under && b.off(x, z) < r + 0.5)
            && ![&self.ways, &self.rivers, &self.own]
                .iter()
                .any(|lines| lines.iter().any(|l| l.holds(x, z, r + 0.5)))
    }

    /// The floors under the highest ground that buildings are levelled on.
    pub fn ledges(&self, graph: &Graph, spec: &Worldgen) -> Vec<Ledge> {
        let under = self.buildings.iter().filter(|b| b.under);
        let made = under.filter_map(|b| Ledge::new(b, graph, spec, &self.land));
        made.collect()
    }

    /// Whether a building under the highest ground stands where something
    /// this wide would.
    pub fn built_under(&self, x: f64, z: f64, up: f64, r: f64) -> bool {
        self.buildings.iter().any(|b| {
            let near = b.fixed.is_some_and(|at| (at - up).abs() < 4.0);
            b.under && near && b.off(x, z) < r + 0.5
        })
    }

    /// The actors of everything on it.
    pub fn make(self, maker: &mut Maker) -> Result<(), String> {
        for b in &self.buildings {
            let ground = || self.land.at(b.at[0], b.at[1]);
            let up = b.fixed.or(b.levelled).unwrap_or_else(ground);
            maker.building(&b.key, &b.site, b.anchor[1], up)?;
        }
        for lake in &self.lakes {
            maker.lake(lake.level, lake.lo, lake.hi, lake.border > 0.2);
        }
        for line in self.rivers.into_iter().chain(self.ways) {
            maker.corridor(line)?;
        }
        Ok(())
    }

    /// How much of it lies under water, and how low and high it goes.
    pub fn measure(&self, report: &mut Report) {
        let there = || {
            let all = self.land.metres.iter().zip(&self.wet).zip(&self.void);
            all.filter(|(_, void)| !**void).map(|(spot, _)| spot)
        };
        let heights = there().map(|(m, _)| *m);
        let (lo, hi) = heights.fold((f64::MAX, f64::MIN), |(lo, hi), m| (lo.min(m), hi.max(m)));
        report.ground = [lo as f32, hi as f32];
        let under =
            there().filter(|(m, wet)| wet.is_some_and(|k| self.lakes[usize::from(k)].level > **m));
        report.water = under.count() as f32 / there().count().max(1) as f32;
    }
}

/// What a full sample has to stand at for ground this high.
fn tall_enough(top: f64, now: f32) -> f32 {
    let need = (top * 1.04 + 1.0) as f32;
    if need <= now {
        now
    } else {
        (need / 8.0).ceil() * 8.0
    }
}

pub(super) fn terrain(owner: &Actor) -> Result<&TerrainSpec, String> {
    owner
        .components
        .terrain()
        .ok_or_else(|| "A World generator grows on a Terrain: add one to its actor".to_string())
}

pub(super) fn grow(
    place: &Place,
    owner: &Actor,
    spec: &Worldgen,
    text: &str,
    seed: i64,
) -> Result<Growth, String> {
    // As it reads back once saved, or the ground would be made for another.
    let before = &{
        let mut now = terrain(owner)?.clone();
        now.normalize();
        now
    };
    let mut terrain = before.clone();
    let mut report = Report {
        seed,
        ..Report::default()
    };
    let added = names::adopt(&mut terrain, text);
    if !added.is_empty() {
        let added = added.join(", ");
        report
            .notes
            .push(format!("Added to the Terrain with a first look: {added}."));
    }
    let names = Names::of(&terrain);
    let prefabs = actors::prefabs(place.dir, text, spec.metres)?;
    let graph = graph::parse_with(text, seed, &|name| names.resolve(name), &prefabs)?;
    let shape = terrain.shape();
    let half = shape.size.map(|v| f64::from(v) / 2.0);
    let mut layout = Layout::new(place, owner, spec, (&graph, seed), shape, &mut report)?;
    let land = std::mem::replace(
        &mut layout.land,
        Land {
            metres: Vec::new(),
            shape,
        },
    );
    let weights = weigh(&land, &terrain, &layout.covers);
    let was = Before::read(place.dir, spec, before);
    let kept = keep::lay_back(land, weights, spec, &was);
    report.strokes = kept.strokes;
    if was.resized() {
        report.notes.push(
            "The Terrain changed size since it last grew, so brush strokes couldn't be laid back."
                .into(),
        );
    }
    layout.land = kept.land;
    let top = kept.grown.iter().copied().fold(layout.land.top(), f64::max);
    terrain.height = tall_enough(top, before.height);

    let side = terrain.resolution;
    let mut files = Vec::new();
    let mut put = |grid: &Grid| -> Result<String, String> {
        files.extend(store::files(grid)?);
        Ok(store::name_of(grid))
    };
    let heights = |metres: &[f64]| Grid::from_heights(&Land::field(metres, side, terrain.height));
    let mut grown = super::Grown {
        seed,
        graph: format!("{:016x}", graph.generator_id()),
        heights: put(&heights(&kept.grown))?,
        splat: put(&Grid::from_weights(side, &kept.grown_weights))?,
        height: terrain.height,
        size: terrain.size,
        ..super::Grown::default()
    };
    terrain.heights = put(&heights(&layout.land.metres))?;
    terrain.splat = put(&Grid::from_weights(side, &kept.weights))?;

    let mut standing = plants(&graph, spec, half, seed, &layout);
    // A layer the graph no longer names gives up what it was given.
    for layer in &mut terrain.scatter {
        let mine = standing
            .iter()
            .position(|(name, _)| names::same(name, &layer.name));
        if mine.is_none() && layer.placed.is_empty() {
            continue;
        }
        let new = mine.map_or_else(Vec::new, |n| standing.swap_remove(n).1);
        let spots = keep::spots(place.dir, spec, &layer.placed, new);
        report.things.push((layer.name.clone(), spots.len()));
        let bytes = store::spots_bytes(&spots);
        layer.placed = store::hash_name(&bytes);
        files.push((store::spots_path(&layer.placed), bytes));
    }

    let mut maker = Maker::new(place, owner, spec);
    for (name, spots) in standing {
        let count = maker.things(
            &name,
            spots.iter().map(|spot| Standing {
                key: spot.at.map(f64::from).to_vec(),
                at: [
                    f64::from(spot.at[0]),
                    layout.land.at(spot.at[0].into(), spot.at[1].into()),
                    f64::from(spot.at[1]),
                ],
                turn: spot.turn,
                scale: spot.scale,
            }),
            &mut report,
        )?;
        report.things.extend(count.map(|count| (name, count)));
    }
    survey(&kept.weights, &terrain, &mut report);
    layout.measure(&mut report);
    layout.make(&mut maker)?;
    let mut growth = maker.finish(&mut grown.made);
    report.yours = grown.made.iter().filter(|m| m.yours).count();
    growth.files.extend(files);
    let mut me = owner.clone();
    me.components.insert(ActorComponent::Terrain { terrain });
    me.components.insert(ActorComponent::Worldgen {
        worldgen: Box::new(Worldgen {
            seed,
            grown: Some(Box::new(grown)),
            ..spec.clone()
        }),
    });
    growth.actors.insert(0, me);
    growth.report = report;
    Ok(growth)
}

/// The graph's own ground, covers and standing water.
fn first(
    graph: &Graph,
    spec: &Worldgen,
    shape: Shape,
    report: &mut Report,
) -> Result<First, String> {
    let solid = spec.form == Form::Solid;
    let side = shape.side as usize;
    let metres = f64::from(spec.metres);
    let [x, z] = shape.local(0.0, 0.0).map(f64::from);
    let floor = spec.floor.floor() as i32;
    let frame = Frame {
        origin: spec.graph_at(x, z),
        step: shape.spacing().map(|s| f64::from(s) / metres),
        size: [side; 2],
    };
    let spots = graph.field(
        &frame,
        &Reading {
            within: match solid {
                true => [floor, spec.steps_up(shape.height.into()).ceil() as i32],
                false => [floor - DEEP, floor + TALL],
            },
            caves: solid,
            hollows: !solid,
        },
    );
    if spots.iter().all(Option::is_none) {
        return Err(
            "The graph has no ground here: check its heights against the generator's Floor".into(),
        );
    }
    let mut land = Land {
        metres: Vec::with_capacity(side * side),
        shape,
    };
    let mut covers = Vec::with_capacity(side * side);
    let mut levels: BTreeMap<i64, usize> = BTreeMap::new();
    let (mut hollow, mut low, mut bare) = (0, 0, 0);
    let round = |level: f64| (spec.metres_up(level) * 20.0).round() as i64;
    for spot in &spots {
        let mut cover = [0.0; MAX_LAYERS];
        let up = match spot {
            Some(s) => {
                for (matter, share) in s.cover {
                    if (1..=MAX_LAYERS as u16).contains(&matter) {
                        cover[usize::from(matter) - 1] += share;
                    }
                }
                hollow += usize::from(s.hollow);
                if s.over == WATER {
                    *levels.entry(round(s.level)).or_default() += 1;
                }
                spec.metres_up(s.height)
            }
            None => {
                bare += 1;
                0.0
            }
        };
        if cover.iter().sum::<f32>() < 1e-3 {
            cover[0] = 1.0;
        }
        low += usize::from(up < -0.01);
        land.metres.push(up.max(0.0));
        covers.push(cover);
    }
    let all = spots.len() as f64;
    let mut say = |count: usize, what: &str| {
        let share = count as f64 / all * 100.0;
        if share >= 0.05 {
            report.notes.push(format!("{share:.1}% of the land {what}"));
        }
    };
    say(
        hollow,
        "has more ground under open space, which one height a spot can't hold: only the highest is kept.",
    );
    say(
        low,
        "lies under the generator's Floor and is flat there: lower the Floor to keep its shape.",
    );
    // A solid has its holes and its caves as they are.
    if !solid {
        say(bare, "has no ground in the graph and is flat.");
    }
    if !solid && graph.has_caves() {
        report
            .notes
            .push("Its caves are left out: a Terrain is one height a spot.".into());
    }

    // The biggest first; the river's own water is a level or two of each.
    let mut found: Vec<(i64, usize)> = levels.into_iter().filter(|(_, n)| *n >= LAKE).collect();
    found.sort_by_key(|(level, n)| (std::cmp::Reverse(*n), *level));
    found.truncate(MAX_LAKES);
    let mut lakes: Vec<Lake> = found
        .iter()
        .map(|(level, _)| Lake {
            level: *level as f64 / 20.0,
            lo: [f64::INFINITY; 2],
            hi: [f64::NEG_INFINITY; 2],
            border: 0.0,
        })
        .collect();
    let mut wet = vec![None; spots.len()];
    for (k, spot) in spots.iter().enumerate() {
        let Some(s) = spot.as_ref().filter(|s| s.over == WATER) else {
            continue;
        };
        let level = round(s.level);
        let Some(n) = found.iter().position(|(l, _)| (l - level).abs() <= 1) else {
            continue;
        };
        wet[k] = Some(n as u8);
        let at = land.spot(k);
        let lake = &mut lakes[n];
        for a in 0..2 {
            lake.lo[a] = lake.lo[a].min(at[a]);
            lake.hi[a] = lake.hi[a].max(at[a]);
        }
        let (i, j) = (k % side, k / side);
        if i == 0 || j == 0 || i + 1 == side || j + 1 == side {
            lake.border += 1.0 / (4 * side) as f64;
        }
    }
    Ok(First {
        land,
        covers,
        lakes,
        wet,
        void: spots.iter().map(Option::is_none).collect(),
    })
}

fn wear(land: &mut Land, spec: &Worldgen, seed: i64) {
    if spec.wear.is_empty() {
        return;
    }
    let tall = tall_enough(land.top(), 1.0);
    let shape = Shape {
        height: tall,
        ..land.shape
    };
    let mut field = Land::field(&land.metres, shape.side, tall);
    for wear in &spec.wear {
        let mut wear = *wear;
        // Rain falls elsewhere on another seed's land.
        if let Erosion::Hydraulic(rain) = &mut wear {
            rain.seed ^= seed32(seed);
        }
        wear.apply(&mut field, &shape);
    }
    for (m, s) in land.metres.iter_mut().zip(&field.samples) {
        *m = f64::from(*s) * f64::from(tall);
    }
}

fn buildings(graph: &Graph, spec: &Worldgen, half: [f64; 2], report: &mut Report) -> Vec<Building> {
    let lo = spec.graph_at(-half[0], -half[1]).map(|v| v.floor() as i64);
    let hi = spec.graph_at(half[0], half[1]).map(|v| v.ceil() as i64);
    let floor = spec.floor.floor() as i64;
    let mut cells = 0;
    let mut out: Vec<Building> = Vec::new();
    for plan in graph.plans_in(
        [lo[0], floor - i64::from(DEEP), lo[1]],
        [hi[0], floor + i64::from(TALL), hi[1]],
    ) {
        let site = graph.site(&plan);
        cells += site.cells;
        let metres = f64::from(spec.metres);
        // A cell's middle is its anchor, so the box is half a cell wider.
        let corner = |c: [i64; 3], off: f64| spec.spot_of([c[0] as f64 + off, c[2] as f64 + off]);
        let (a, b) = (corner(site.lo, -0.5), corner(site.hi, 0.5));
        let inside = (0..2).all(|k| a[k] >= -half[k] && b[k] <= half[k]);
        let met = out
            .iter()
            .any(|o| (0..2).all(|k| a[k] < o.hi[k] && o.lo[k] < b[k]));
        if site.built.is_empty() || !inside || met {
            continue;
        }
        let at = spec.spot_of([plan.anchor[0] as f64, plan.anchor[2] as f64]);
        out.push(Building {
            key: format!("{:016x}", plan.id),
            anchor: plan.anchor,
            at,
            fixed: (!site.grounded)
                .then(|| (plan.anchor[1] as f64 - f64::from(spec.floor)) * metres),
            lo: a,
            hi: b,
            levelled: None,
            under: false,
            site,
        });
    }
    if cells > 0 {
        report.notes.push(
            "Boxes and chests in its structures are left out: only prefab pieces are built here."
                .into(),
        );
    }
    out
}

/// Levels the ground each building stands on, running out around it. The
/// second time, once ways are laid, it gives way to them and runs out short.
fn level(land: &mut Land, buildings: &mut [Building], ways: &[&[Line]]) {
    for b in buildings
        .iter_mut()
        .filter(|b| !b.under && b.site.bed.is_some())
    {
        let ground = || land.at(b.at[0], b.at[1]);
        b.levelled = Some(b.levelled.or(b.fixed).unwrap_or_else(ground));
    }
    let level: Vec<(f64, f64, &Building)> = buildings
        .iter()
        .filter_map(|b| {
            let fade = b.site.bed.filter(|_| !b.under)?;
            let short = if ways.is_empty() { fade } else { fade.min(2.0) };
            Some((b.levelled?, short, b))
        })
        .collect();
    if level.is_empty() {
        return;
    }
    // An apron as wide as a sample, so the ground is level right to its edge.
    let apron = land.step().max(1.0);
    for (up, fade, b) in &level {
        let reach = apron + fade;
        let box_ = (b.lo.map(|v| v - reach), b.hi.map(|v| v + reach));
        land.within(box_, |x, z, m| {
            let off = (b.off(x, z) - apron).max(0.0);
            if off >= fade.max(1e-6)
                || ways
                    .iter()
                    .any(|w| w.iter().any(|l| l.over(x, z).is_some()))
            {
                return m;
            }
            let t = 1.0 - off / fade.max(1e-6);
            m + (up - m) * t * t * (3.0 - 2.0 * t)
        });
    }
}

/// Brings the ground to what lines ask, every shelf before any trench, so
/// one line's bank never fills the bed of another. `from` skips the first
/// asks of each.
fn lay(land: &mut Land, lines: &[Line], from: usize) {
    let most = lines.iter().map(|l| l.beds.len()).max().unwrap_or(0);
    if from >= most {
        return;
    }
    land.each(|x, z, mut m| {
        for step in from..most {
            for bed in lines.iter().filter_map(|l| l.beds.get(step)) {
                m = bed.shape(x, z, m);
            }
        }
        m
    });
}

/// Every river as the strip of water it is, with the bed and banks it needs.
/// A stream thinner than the ground's samples is as wide as they can show.
fn rivers(
    graph: &Graph,
    spec: &Worldgen,
    (half, step): ([f64; 2], f64),
    lakes: &[Lake],
    report: &mut Report,
) -> Vec<Line> {
    let metres = f64::from(spec.metres);
    let mut streams = graph.streams(
        spec.graph_at(-half[0], -half[1]),
        spec.graph_at(half[0], half[1]),
    );
    streams.retain(|s| s.water.is_some_and(|(_, m)| m == WATER));
    let long = |s: &graph::Stream| -> f64 {
        s.bed
            .windows(2)
            .map(|w| (w[1][0] - w[0][0]).hypot(w[1][2] - w[0][2]))
            .sum()
    };
    streams.sort_by(|a, b| long(b).total_cmp(&long(a)));
    if streams.len() > MAX_RIVERS {
        report.notes.push(format!(
            "Only the {MAX_RIVERS} longest of {} rivers are made.",
            streams.len()
        ));
        streams.truncate(MAX_RIVERS);
    }
    // The strip a stock river's water is, without the bed: the ground is it.
    let stock = Preset::River.profile();
    let mut profile = stock.clone();
    profile.strips.retain(|s| !s.solid);
    let stock_half = profile
        .strips
        .iter()
        .flat_map(|s| &s.points)
        .map(|p| f64::from(p[0].abs()))
        .fold(0.1, f64::max);
    let sea = lakes.iter().map(|l| l.level).collect::<Vec<_>>();
    let mut out: Vec<Line> = Vec::new();
    for s in &streams {
        let (deep, _) = s.water.expect("kept for its water");
        let points: Vec<([f64; 3], f64)> = s
            .bed
            .iter()
            .zip(&s.half)
            .map(|(p, half)| {
                let [x, z] = spec.spot_of([p[0], p[2]]);
                let mut up = spec.metres_up(p[1] + deep);
                // It runs out into standing water at that water's height.
                if let Some(level) = sea.iter().find(|l| up < **l && **l - up < 8.0) {
                    up = *level;
                }
                (
                    [x, up, z],
                    ((half + s.bank * deep) * metres).max(step * 1.8),
                )
            })
            .collect();
        for run in clip(&points, half) {
            let knots = run.iter().map(|(p, _)| p.map(|v| v as f32));
            let mut path = Path::through(knots);
            for (knot, (_, half)) in path.knots.iter_mut().zip(&run) {
                knot.width = (half / stock_half) as f32;
            }
            let source = Source {
                path,
                profile: profile.clone(),
                ..Source::default()
            };
            let bed = |half: f64, fade: f64, height: f64, fill: f64| bedding::Bed {
                rule: FootprintRule {
                    half: Some(half),
                    fade,
                    height,
                },
                fill,
            };
            let deep = deep * metres;
            // Banks a little over the water, then the trench it lies in.
            let beds = [
                bed(stock_half + 1.2, 7.0, 0.25, 60.0),
                bed(stock_half * 0.55, stock_half * 0.5, -deep, 0.0),
            ];
            let n = out.len() + 1;
            // Named for where it runs out, so a tributary added upstream
            // doesn't rename it.
            let end = run[run.len() - 1].0;
            let key = format!("river/{:.0}/{:.0}", end[0], end[2]);
            match Line::new(
                (key, format!("River {n}")),
                source,
                Placement::default(),
                &beds,
            ) {
                Ok(line) => out.push(line),
                Err(why) => report.notes.push(format!("River {n} is left out: {why}")),
            }
        }
    }
    report.rivers = out.len();
    out
}

type Bend = ([f64; 3], f64);

/// The parts of a line inside the land, cut at its edges.
fn clip(points: &[Bend], half: [f64; 2]) -> Vec<Vec<Bend>> {
    let inside = |p: &Bend| (0..2).all(|a| p.0[a * 2].abs() <= half[a]);
    let cut = |a: &Bend, b: &Bend| -> Bend {
        // Halving finds where it leaves from `a`, inside, to `b`.
        let (mut near, mut far) = (0.0, 1.0);
        let at = |t: f64| -> Bend {
            (
                [0, 1, 2].map(|k| a.0[k] + (b.0[k] - a.0[k]) * t),
                a.1 + (b.1 - a.1) * t,
            )
        };
        for _ in 0..24 {
            let mid = (near + far) / 2.0;
            if inside(&at(mid)) {
                near = mid;
            } else {
                far = mid;
            }
        }
        at(near)
    };
    let mut out: Vec<Vec<Bend>> = Vec::new();
    let mut run: Vec<Bend> = Vec::new();
    for (k, p) in points.iter().enumerate() {
        match (inside(p), run.is_empty()) {
            (true, empty) => {
                if empty && k > 0 {
                    run.push(cut(p, &points[k - 1]));
                }
                run.push(*p);
            }
            (false, false) => {
                run.push(cut(&run[run.len() - 1], p));
                out.push(std::mem::take(&mut run));
            }
            (false, true) => {}
        }
    }
    out.push(run);
    // Knots closer than this can't be swept.
    for run in &mut out {
        run.dedup_by(|b, a| (b.0[0] - a.0[0]).hypot(b.0[2] - a.0[2]) < 1.0);
    }
    out.retain(|run| run.len() > 1);
    out
}

/// Every route the graph asks for, found over the finished ground.
fn ways(
    graph: &Graph,
    spec: &Worldgen,
    half: [f64; 2],
    ground: &dyn Fn(f64, f64, f64) -> Option<Footing>,
    report: &mut Report,
) -> Vec<Line> {
    let mut out = Vec::new();
    for route in graph.routes() {
        let preset = Preset::ALL
            .into_iter()
            .find(|p| p.name().eq_ignore_ascii_case(&route.kind));
        let made = preset
            .filter(|p| *p != Preset::River)
            .ok_or_else(|| {
                format!(
                    "route {}: there is no way called {}: use Road, Path, Rails or Pipe",
                    route.id, route.kind
                )
            })
            .and_then(|preset| {
                let beds = bedding::beds(preset);
                let shoulder = beds.iter().filter_map(|b| b.rule.half).fold(0.0, f64::max);
                let mut here = Route {
                    through: route.through.iter().map(|p| spec.spot_of(*p)).collect(),
                    ..route.clone()
                };
                let mut lay = |steep: f64| {
                    here.steep = steep;
                    let way =
                        here.solve([half.map(|v| -v), half], &|x, z| ground(x, z, shoulder))?;
                    let knots = way.points.iter().map(|p| p.map(|v| v as f32));
                    let source = Source {
                        path: Path::through(knots),
                        profile: preset.profile(),
                        attachments: preset.attachments(),
                        ..Source::default()
                    };
                    let named = (
                        format!("way/{}", route.id),
                        format!("{} {}", preset.name(), route.id),
                    );
                    let line = Line::new(named, source, Placement::default(), &beds)?;
                    let steepest = line.measure().0;
                    Ok::<_, String>((line, way, steepest))
                };
                // The curve through its points can be a little steeper than
                // they are, so it is found again that much gentler.
                let (mut line, mut way, steepest) = lay(route.steep)?;
                if steepest > route.steep * 1.02
                    && let Ok(better) = lay(route.steep * route.steep / steepest * 0.97)
                    && better.2 < steepest
                {
                    (line, way) = (better.0, better.1);
                }
                Ok((line, way))
            });
        match made {
            Ok((line, way)) => {
                let (steepest, length) = line.measure();
                report.ways.push(WayReport {
                    name: line.name.clone(),
                    metres: length as f32,
                    steepest: steepest as f32,
                    // Never a minus zero.
                    bridged: way.over_water as f32 + 0.0,
                });
                if way.moved > 6.0 {
                    report.notes.push(format!(
                        "{} starts, turns or ends {:.0} metres from where the graph says, on the nearest dry ground.",
                        line.name, way.moved
                    ));
                }
                out.push(line);
            }
            Err(why) => report.notes.push(format!("A way is left out. {why}.")),
        }
    }
    out
}

/// Every object the graph stands on its ground, by name.
fn plants(
    graph: &Graph,
    spec: &Worldgen,
    half: [f64; 2],
    seed: i64,
    layout: &Layout,
) -> Vec<(String, Vec<store::Spot>)> {
    let mut out: BTreeMap<String, Vec<store::Spot>> = graph
        .objects()
        .into_iter()
        .map(|name| (name.to_string(), Vec::new()))
        .collect();
    if out.is_empty() {
        return Vec::new();
    }
    let lo = spec.graph_at(-half[0], -half[1]).map(|v| v.ceil() as i32);
    let hi = spec.graph_at(half[0], half[1]).map(|v| v.floor() as i32);
    let floor = spec.floor.floor() as i32;
    for stand in graph.stands(seed32(seed), lo, hi, [floor - DEEP, floor + TALL]) {
        let Some(thing) = stand.thing else { continue };
        let [x, z] = spec.spot_of([stand.at[0], stand.at[2]].map(f64::from));
        let metres = f64::from(spec.metres);
        if !layout.clear(x, z, thing.radius * metres) {
            continue;
        }
        out.entry(thing.name).or_default().push(store::Spot {
            at: [x as f32, z as f32],
            scale: thing.scale as f32,
            turn: thing.turn as f32,
        });
    }
    out.into_iter().collect()
}

/// The layers of finished ground: the graph's covers, with the terrain's own
/// slope and height rules over them.
fn weigh(land: &Land, terrain: &TerrainSpec, covers: &[[f32; MAX_LAYERS]]) -> Vec<[u8; 4]> {
    let count = terrain.layers.len().min(MAX_LAYERS);
    let ruled = terrain.layers.iter().take(count).skip(1);
    if !ruled.clone().any(|l| l.rules.enabled) {
        return covers.iter().map(|w| pack_weights(*w)).collect();
    }
    let shape = Shape {
        height: tall_enough(land.top(), 1.0),
        ..land.shape
    };
    let field = Land::field(&land.metres, shape.side, shape.height);
    covers
        .iter()
        .enumerate()
        .map(|(n, cover)| {
            let (i, j) = (n as u32 % shape.side, n as u32 / shape.side);
            let mut w = *cover;
            let slope = field.slope(&shape, i, j);
            let curve = field.curvature(&shape, i, j);
            for (k, layer) in terrain.layers.iter().enumerate().take(count).skip(1) {
                let hold = layer.rules.weight(slope, land.metres[n] as f32, curve);
                if hold > 0.0 {
                    w.iter_mut().for_each(|v| *v *= 1.0 - hold);
                    w[k] += hold;
                }
            }
            pack_weights(w)
        })
        .collect()
}

/// How much of the land each layer covers.
fn survey(weights: &[[u8; 4]], terrain: &TerrainSpec, report: &mut Report) {
    let all = weights.len().max(1) as f32;
    for (k, layer) in terrain.layers.iter().enumerate().take(MAX_LAYERS) {
        let sum: f32 = weights.iter().map(|w| f32::from(w[k]) / 255.0).sum();
        report.covers.push((layer.name.clone(), sum / all));
    }
}

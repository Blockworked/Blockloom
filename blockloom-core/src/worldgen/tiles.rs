//! A graph as the tiles of a map: from the side, where a tile is a cell of
//! one plane of the land, and from above, where it is the ground's cover.
//! Either way one step of the graph is one tile.
//!
//! A material is the map's tile set of that name, or a tile by its number,
//! so whatever a map gives its tiles (what is solid, what is animated, what
//! is a ladder) holds for grown ones too.

use super::actors::{self, Maker, Standing};
use super::{Form, Grown, Growth, Names, Place, Report, WayReport, Worldgen};
use crate::components::ActorComponent;
use crate::material::Tilemap;
use crate::project::Actor;
use crate::scene::Visual;
use blockloom_worldgen::graph::field::{Frame, Reading, Spot};
use blockloom_worldgen::graph::routes::Footing;
use blockloom_worldgen::graph::{self, Graph};
use blockloom_worldgen::{Matter, seed32};
use std::collections::BTreeMap;

/// How far over and under its Floor the ground is looked for from above.
const TALL: i32 = 1024;
const DEEP: i32 = 256;
/// Half of how wide a way is, in tiles.
const HALF: f64 = 0.8;
/// Tiles a way's middle keeps from a building: as many as it goes in one
/// stride, so none cuts a corner off it.
const APART: f64 = 4.0;
/// What a tile's number is moved by, past any set.
const NUMBERED: Matter = 0x4000;

/// The most tile sets a map's names reach.
pub(super) const MAX_SETS: usize = NUMBERED as usize - 1;

/// A tile written as its number on the sheet.
pub(super) fn numbered(name: &str) -> Option<Matter> {
    let tile: Matter = name.trim().parse().ok()?;
    (tile < NUMBERED).then_some(tile + NUMBERED)
}

pub(super) fn map(owner: &Actor) -> Result<&Tilemap, String> {
    match owner.visual() {
        Some(Visual::Tilemap { tilemap }) => Ok(tilemap),
        _ => Err("A World generator grows tiles on a Tilemap: give its actor one".into()),
    }
}

/// Which cell of the graph each tile shows.
struct Sheet<'a> {
    spec: &'a Worldgen,
    map: &'a Tilemap,
    /// The graph's X, and its height or Z, at the first column and row.
    first: [i32; 2],
}

impl<'a> Sheet<'a> {
    fn new(spec: &'a Worldgen, map: &'a Tilemap) -> Self {
        let half = [map.width, map.height].map(|v| (v / 2) as i32);
        let left = spec.centre[0].round() as i32 - half[0];
        let top = match spec.form {
            // Rows go down, heights go up.
            Form::Side => spec.floor.round() as i32 - half[1] + map.height as i32 - 1,
            _ => spec.centre[1].round() as i32 - half[1],
        };
        Self {
            spec,
            map,
            first: [left, top],
        }
    }

    fn side(&self) -> bool {
        self.spec.form == Form::Side
    }

    /// The graph's X and its height or Z of a tile.
    fn cell(&self, column: usize, row: usize) -> [i32; 2] {
        let down = if self.side() { -1 } else { 1 };
        [
            self.first[0] + column as i32,
            self.first[1] + row as i32 * down,
        ]
    }

    /// The tile that shows a cell, if the map does.
    fn index(&self, [x, along]: [i32; 2]) -> Option<usize> {
        let down = if self.side() { -1 } else { 1 };
        let (column, row) = (x - self.first[0], (along - self.first[1]) * down);
        let [w, h] = [self.map.width, self.map.height].map(|v| v as i32);
        let there = (0..w).contains(&column) && (0..h).contains(&row);
        there.then(|| (row * w + column) as usize)
    }

    /// The middle of a cell in the actor's own space.
    fn spot(&self, [x, along]: [f64; 2]) -> [f64; 2] {
        let down = if self.side() { -1.0 } else { 1.0 };
        let [tw, th] = self.map.tile_size.map(f64::from);
        let [w, h] = self.map.size().map(f64::from);
        let (column, row) = (
            x - f64::from(self.first[0]),
            (along - f64::from(self.first[1])) * down,
        );
        [(column + 0.5) * tw - w / 2.0, h / 2.0 - (row + 0.5) * th]
    }

    /// The box of cells it shows, both ends in.
    fn bounds(&self) -> ([i32; 2], [i32; 2]) {
        let a = self.cell(0, 0);
        let b = self.cell(self.map.width as usize - 1, self.map.height as usize - 1);
        (
            [a[0].min(b[0]), a[1].min(b[1])],
            [a[0].max(b[0]), a[1].max(b[1])],
        )
    }
}

/// One building, as the cells it takes on the map.
struct Room {
    lo: [i64; 2],
    hi: [i64; 2],
}

impl Room {
    fn off(&self, x: f64, along: f64) -> f64 {
        let past = |v: f64, a: usize| (self.lo[a] as f64 - v).max(v - self.hi[a] as f64).max(0.0);
        past(x, 0).hypot(past(along, 1))
    }
}

pub(super) fn grow(
    place: &Place,
    owner: &Actor,
    spec: &Worldgen,
    text: &str,
    seed: i64,
) -> Result<Growth, String> {
    let before = map(owner)?;
    let mut report = Report {
        seed,
        tiles: true,
        ..Report::default()
    };
    let names = Names::of_tiles(before, spec.form);
    let prefabs = actors::prefabs_on(place.dir, text, spec, before)?;
    let graph = graph::parse_with(text, seed, &|name| names.resolve(name), &prefabs)?;
    let sheet = Sheet::new(spec, before);

    let (mut cells, land) = match spec.form {
        Form::Side => (across(&graph, &sheet, seed)?, Vec::new()),
        _ => above(&graph, &sheet)?,
    };
    if cells.iter().all(|m| *m == 0) {
        return Err(
            "The graph has nothing here: check its heights against the generator's Floor".into(),
        );
    }

    let mut maker = Maker::new(place, owner, spec);
    let rooms = buildings(&graph, &sheet, &mut maker, &mut report)?;
    if sheet.side() {
        if !graph.routes().is_empty() {
            report
                .notes
                .push("Its ways are left out: a map from the side has no room for them.".into());
        }
    } else {
        ways(
            &graph,
            &sheet,
            &names,
            (&land, &rooms),
            &mut cells,
            &mut report,
        );
    }
    things(
        &graph,
        &sheet,
        &names,
        (&rooms, seed),
        &mut cells,
        &mut maker,
        &mut report,
    )?;

    let mut tilemap = before.clone();
    tilemap.tiles = cells.iter().map(|m| tile_of(before, *m)).collect();
    let was = spec.grown.as_deref();
    let kept = keep(spec, &sheet, was, &mut tilemap.tiles);
    let all: Vec<(i32, i32)> = (0..tilemap.height as i32)
        .flat_map(|y| (0..tilemap.width as i32).map(move |x| (x, y)))
        .collect();
    tilemap.retile(&all);
    report.strokes = kept.strokes as f32 / cells.len() as f32;
    if kept.resized {
        report.notes.push(
            "The map changed size since it last grew, so tiles painted by hand couldn't be kept."
                .into(),
        );
    }
    survey(&sheet, &names, &cells, &land, &mut report);

    let mut grown = Grown {
        seed,
        graph: format!("{:016x}", graph.generator_id()),
        size: [tilemap.width, tilemap.height].map(|v| v as f32),
        tiles: pack(&kept.grown),
        ..Grown::default()
    };
    let mut growth = maker.finish(&mut grown.made);
    report.yours = grown.made.iter().filter(|m| m.yours).count();
    let mut me = owner.clone();
    me.components.set_visual(Visual::Tilemap { tilemap });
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

/// The land cut along the plane the generator stands in.
fn across(graph: &Graph, sheet: &Sheet, seed: i64) -> Result<Vec<Matter>, String> {
    let (lo, hi) = sheet.bounds();
    let z = sheet.spec.centre[1].round() as i32;
    let slice = graph.slice(seed32(seed), z, lo, hi)?;
    // The map's first row is the highest.
    let rows = slice.chunks_exact(sheet.map.width as usize).rev();
    Ok(rows.flatten().copied().collect())
}

/// What covers the ground from above, and the ground itself.
fn above(graph: &Graph, sheet: &Sheet) -> Result<(Vec<Matter>, Vec<Option<Spot>>), String> {
    let floor = sheet.spec.floor.floor() as i32;
    let frame = Frame {
        origin: sheet.cell(0, 0).map(f64::from),
        step: [1.0; 2],
        size: [sheet.map.width, sheet.map.height].map(|v| v as usize),
    };
    let land = graph.field(
        &frame,
        &Reading {
            within: [floor - DEEP, floor + TALL],
            caves: false,
            hollows: false,
        },
    );
    let cover = |spot: &Option<Spot>| match spot {
        Some(s) if s.over != 0 => s.over,
        Some(s) => s.cover[0].0,
        None => 0,
    };
    Ok((land.iter().map(cover).collect(), land))
}

fn buildings(
    graph: &Graph,
    sheet: &Sheet,
    maker: &mut Maker,
    report: &mut Report,
) -> Result<Vec<Room>, String> {
    let (lo, hi) = sheet.bounds();
    let (lo, hi) = (lo.map(i64::from), hi.map(i64::from));
    let side = sheet.side();
    let z = sheet.spec.centre[1].round() as i64;
    let floor = sheet.spec.floor.floor() as i64;
    let area = match side {
        true => ([lo[0], lo[1], z], [hi[0], hi[1], z]),
        false => (
            [lo[0], floor - i64::from(DEEP), lo[1]],
            [hi[0], floor + i64::from(TALL), hi[1]],
        ),
    };
    let along = |p: [i64; 3]| if side { p[1] } else { p[2] };
    let mut out: Vec<Room> = Vec::new();
    let mut cells = 0;
    for plan in graph.plans_in(area.0, area.1) {
        let site = graph.site(&plan);
        if !side {
            cells += site.cells;
        }
        let room = Room {
            lo: [site.lo[0], along(site.lo)],
            hi: [site.hi[0], along(site.hi)],
        };
        let inside = (0..2).all(|a| room.lo[a] >= lo[a] && room.hi[a] <= hi[a]);
        let met = out
            .iter()
            .any(|o| (0..2).all(|a| room.lo[a] <= o.hi[a] && o.lo[a] <= room.hi[a]));
        let in_plane = !side || (site.lo[2]..=site.hi[2]).contains(&z);
        if site.built.is_empty() || !inside || met || !in_plane {
            continue;
        }
        let key = format!("{:016x}", plan.id);
        for (n, piece) in site.built.iter().enumerate() {
            let [x, up] = sheet.spot([piece.at[0] as f64, along(piece.at) as f64]);
            // From the side it stands on the bottom of its cell, and can't
            // be turned away.
            let (up, turns) = match side {
                true => (up - f64::from(sheet.map.tile_size[1]) / 2.0, 0),
                false => (up, piece.turns),
            };
            let key = match n {
                0 => format!("building/{key}"),
                n => format!("building/{key}/{n}"),
            };
            maker.flat(&piece.file, key, [x, up], turns)?;
        }
        out.push(room);
    }
    if cells > 0 {
        report.notes.push(
            "Boxes and chests in its structures are left out from above: only prefab pieces are built."
                .into(),
        );
    }
    report.buildings = out.len();
    Ok(out)
}

/// Paints every route the graph asks for, round water and buildings.
fn ways(
    graph: &Graph,
    sheet: &Sheet,
    names: &Names,
    (land, rooms): (&[Option<Spot>], &[Room]),
    cells: &mut [Matter],
    report: &mut Report,
) {
    let (lo, hi) = sheet.bounds();
    let area = [lo, hi].map(|p| p.map(f64::from));
    let ground = |x: f64, z: f64| {
        let k = sheet.index([x, z].map(|v| v.round() as i32))?;
        let spot = land[k].as_ref()?;
        Some(Footing {
            height: spot.height,
            water: (spot.over != 0).then_some(spot.level),
            taken: rooms.iter().any(|r| r.off(x, z) < APART),
        })
    };
    for route in graph.routes() {
        let made = names
            .resolve(&route.kind)
            .and_then(|tile| Ok((tile, route.solve(area, &ground)?)));
        let (tile, way) = match made {
            Ok(made) => made,
            Err(why) => {
                report.notes.push(format!("A way is left out. {why}."));
                continue;
            }
        };
        let mut steepest = 0.0f64;
        for pair in way.points.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            let long = (b[0] - a[0]).hypot(b[2] - a[2]);
            steepest = steepest.max((b[1] - a[1]).abs() / long.max(1e-3));
        }
        for pair in way.line.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            let long = (b[0] - a[0]).hypot(b[1] - a[1]);
            let steps = (long * 4.0).ceil().max(1.0) as usize;
            for k in 0..=steps {
                let t = k as f64 / steps as f64;
                let p = [0, 1].map(|n| a[n] + (b[n] - a[n]) * t);
                for off in [[-HALF, -HALF], [HALF, -HALF], [-HALF, HALF], [HALF, HALF]] {
                    let at = [0, 1].map(|n| (p[n] + off[n]).round() as i32);
                    if let Some(k) = sheet.index(at) {
                        cells[k] = tile;
                    }
                }
            }
        }
        report.ways.push(WayReport {
            name: format!("{} {}", route.kind, route.id),
            metres: way.length as f32,
            steepest: steepest as f32,
            bridged: way.over_water as f32 + 0.0,
        });
    }
}

/// Objects: a tile where the map has one by that name, or else a prefab.
fn things(
    graph: &Graph,
    sheet: &Sheet,
    names: &Names,
    (rooms, seed): (&[Room], i64),
    cells: &mut [Matter],
    maker: &mut Maker,
    report: &mut Report,
) -> Result<(), String> {
    let (lo, hi) = sheet.bounds();
    let side = sheet.side();
    let floor = sheet.spec.floor.floor() as i32;
    let z = sheet.spec.centre[1].round() as i32;
    let stood: Vec<([i32; 2], graph::survey::Thing)> = match side {
        true => graph
            .stood(seed32(seed), [lo[0], lo[1], z], [hi[0], hi[1], z])?
            .into_iter()
            .map(|(at, thing)| ([at[0], at[1]], thing))
            .collect(),
        false => graph
            .stands(seed32(seed), lo, hi, [floor - DEEP, floor + TALL])
            .into_iter()
            .filter_map(|s| Some(([s.at[0], s.at[2]], s.thing?)))
            .collect(),
    };
    let way: Vec<Matter> = graph
        .routes()
        .iter()
        .filter_map(|r| names.resolve(&r.kind).ok())
        .collect();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut standing: BTreeMap<String, Vec<Standing>> = BTreeMap::new();
    for (at, thing) in stood {
        let Some(k) = sheet.index(at) else { continue };
        let [x, along] = at.map(f64::from);
        let blocked = rooms.iter().any(|r| r.off(x, along) <= thing.radius);
        // A side view's spot is open already; from above it is on a way.
        if blocked || (!side && way.contains(&cells[k])) || (side && cells[k] != 0) {
            continue;
        }
        if let Ok(tile) = names.resolve(&thing.name) {
            cells[k] = tile;
            *counts.entry(thing.name).or_default() += 1;
            continue;
        }
        let [x, up] = sheet.spot([x, along]);
        let half = f64::from(sheet.map.tile_size[1]) / 2.0;
        standing.entry(thing.name).or_default().push(Standing {
            key: at.map(f64::from).to_vec(),
            at: [x, if side { up - half } else { up }, 0.0],
            // A picture keeps its own way up.
            turn: 0.0,
            scale: thing.scale as f32,
        });
    }
    for (name, all) in standing {
        let count = maker.things(&name, all.into_iter(), report)?;
        counts.extend(count.map(|count| (name, count)));
    }
    report.things = counts.into_iter().collect();
    Ok(())
}

/// The tile a material is painted as, before its neighbours have a say.
fn tile_of(map: &Tilemap, m: Matter) -> i32 {
    match m {
        0 => -1,
        m if m >= NUMBERED => i32::from(m - NUMBERED),
        m => map.autotiles[usize::from(m) - 1].fill_tile().unwrap_or(-1),
    }
}

struct Kept {
    /// The tiles that would be there with nothing painted by hand.
    grown: Vec<i32>,
    strokes: usize,
    resized: bool,
}

/// Lays kept areas and tiles painted by hand back over new ones.
fn keep(spec: &Worldgen, sheet: &Sheet, was: Option<&Grown>, tiles: &mut [i32]) -> Kept {
    let map = sheet.map;
    let now = &map.tiles;
    let there = now.len() == tiles.len();
    let last = was.map(|g| unpack(&g.tiles));
    let resized = last.as_ref().is_some_and(|l| l.len() != tiles.len()) || !there;
    // Two tiles of one set are the same ground: which one shows is up to
    // the tiles around it.
    let kind = |tile: i32| {
        let tile = map.animation_base(tile);
        let set = map.autotiles.iter().position(|set| set.contains(tile));
        set.map_or((tile, 0), |set| (-2, set))
    };
    let mut held = vec![false; tiles.len()];
    if there {
        for (k, held) in held.iter_mut().enumerate() {
            let at = sheet.cell(k % map.width as usize, k / map.width as usize);
            let [x, y] = sheet.spot(at.map(f64::from)).map(|v| v as f32);
            *held = spec.kept.iter().any(|kept| kept.hold(x, -y) >= 1.0);
            if *held {
                tiles[k] = now[k];
            }
        }
    }
    let grown = tiles.to_vec();
    let mut strokes = 0;
    if let Some(last) = last.filter(|_| spec.strokes && !resized) {
        for k in (0..tiles.len()).filter(|k| !held[*k]) {
            if kind(now[k]) != kind(last[k]) {
                tiles[k] = now[k];
                strokes += 1;
            }
        }
    }
    Kept {
        grown,
        strokes,
        resized,
    }
}

/// Tiles as runs of one, since most of a map is.
fn pack(tiles: &[i32]) -> Vec<(i32, u32)> {
    let mut out: Vec<(i32, u32)> = Vec::new();
    for tile in tiles {
        match out.last_mut() {
            Some((last, n)) if last == tile => *n += 1,
            _ => out.push((*tile, 1)),
        }
    }
    out
}

fn unpack(runs: &[(i32, u32)]) -> Vec<i32> {
    let all = runs.iter();
    all.flat_map(|(tile, n)| std::iter::repeat_n(*tile, *n as usize))
        .collect()
}

fn survey(
    sheet: &Sheet,
    names: &Names,
    cells: &[Matter],
    land: &[Option<Spot>],
    report: &mut Report,
) {
    let mut sums: BTreeMap<Matter, usize> = BTreeMap::new();
    for m in cells {
        *sums.entry(*m).or_default() += 1;
    }
    let all = cells.len().max(1) as f32;
    for (m, n) in &sums {
        if *m != 0 {
            let share = *n as f32 / all;
            let name = names.name(*m);
            if super::names::same(name, "water") {
                report.water = share;
            }
            report.covers.push((name.to_string(), share));
        }
    }
    report.covers.sort_by(|a, b| b.1.total_cmp(&a.1));
    let floor = f64::from(sheet.spec.floor);
    let heights: Vec<f64> = match sheet.side() {
        // The highest tile of each column.
        true => (0..sheet.map.width as usize)
            .filter_map(|i| {
                let rows = 0..sheet.map.height as usize;
                let mut open = rows.filter(|j| cells[j * sheet.map.width as usize + i] != 0);
                open.next().map(|j| f64::from(sheet.cell(i, j)[1]))
            })
            .collect(),
        false => land.iter().flatten().map(|s| s.height).collect(),
    };
    let (lo, hi) = heights
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), h| (lo.min(*h), hi.max(*h)));
    report.ground = [lo - floor, hi - floor].map(|v| v as f32);
}

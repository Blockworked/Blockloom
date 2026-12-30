//! A graph as real 3D ground: the surface of its land in a box, cut into
//! meshes that are drawn and stood on, with caves and overhangs as they are.
//!
//! The highest ground is laid out the way a Terrain's is, so buildings, roads
//! and rivers sit in it alike. How far that moved each spot is then given to
//! the whole land under it, which follows less and less with depth.

use super::actors::{self, Maker, Standing};
use super::ground::Layout;
use super::names;
use super::{Grown, Growth, Names, Place, Report, WATER, Worldgen};
use crate::components::ActorComponent;
use crate::corridor::kernel::glb::{Sheet, linear};
use crate::project::Actor;
use crate::terrain::Shape;
use crate::terrain::store;
use blockloom_worldgen::graph::{
    self, volume,
    volume::{Shell, Shift},
};
use blockloom_worldgen::{Matter, seed32};
use std::collections::BTreeMap;

/// Graph steps along a side of one mesh.
const CHUNK: f32 = 32.0;
const ROUGH: f32 = 0.92;

/// The box a solid fills, in whole graph steps.
pub(super) struct Room {
    lo: [i32; 3],
    steps: [i32; 3],
}

impl Room {
    pub fn of(spec: &Worldgen) -> Self {
        // Even, so the actor stands in the middle of whole steps.
        let half = |metres: f32| (metres / spec.metres / 2.0).round().max(1.0) as i32;
        let steps = [
            half(spec.size[0]) * 2,
            (spec.size[1] / spec.metres).round().max(1.0) as i32,
            half(spec.size[2]) * 2,
        ];
        let corner = |a: usize, k: usize| spec.centre[a].round() as i32 - steps[k] / 2;
        Self {
            lo: [corner(0, 0), spec.floor.ceil() as i32, corner(1, 2)],
            steps,
        }
    }

    fn hi(&self) -> [i32; 3] {
        [0, 1, 2].map(|a| self.lo[a] + self.steps[a])
    }

    /// The ground plan of it, a sample a step the longer way.
    pub fn shape(&self, spec: &Worldgen) -> Shape {
        let metres = |steps: i32| steps as f32 * spec.metres;
        Shape {
            size: [metres(self.steps[0]), metres(self.steps[2])],
            height: metres(self.steps[1]),
            side: self.steps[0].max(self.steps[2]) as u32 + 1,
        }
    }
}

pub(super) fn grow(
    place: &Place,
    owner: &Actor,
    spec: &Worldgen,
    text: &str,
    seed: i64,
) -> Result<Growth, String> {
    let mut spec = spec.clone();
    let mut report = Report {
        seed,
        ..Report::default()
    };
    let added = names::adopt_surfaces(&mut spec.surfaces, text);
    if !added.is_empty() {
        report.notes.push(format!(
            "Added to its surfaces with a first look: {}.",
            added.join(", ")
        ));
    }
    let names = Names::of_surfaces(&spec.surfaces);
    let prefabs = actors::prefabs(place.dir, text, spec.metres)?;
    let graph = graph::parse_with(text, seed, &|name| names.resolve(name), &prefabs)?;

    let room = Room::of(&spec);
    volume::fits(room.steps.map(|n| i64::from(n) + 1))?;
    let shape = room.shape(&spec);
    let layout = Layout::new(place, owner, &spec, (&graph, seed), shape, &mut report)?;
    let ledges = layout.ledges(&graph, &spec);
    let lift = |x: f64, z: f64| {
        let [x, z] = spec.spot_of([x, z]);
        let shift = |(was, by): (f64, f64), top: bool| {
            let by = by / f64::from(spec.metres);
            let at = spec.steps_up(was);
            (by.abs() > 1e-3).then_some(Shift { at, by, top })
        };
        let highest = || {
            let was = layout.land.read(&layout.before, x, z);
            shift((was, layout.land.at(x, z) - was), true)
        };
        let void = layout.void[layout.land.nearest(x, z)];
        let ledge = ledges.iter().find_map(|l| l.at(&layout.land, x, z));
        [
            if void { None } else { highest() },
            ledge.and_then(|moved| shift(moved, false)),
        ]
    };
    let flows = |m: Matter| m == WATER;
    let shell = graph.shell(room.lo, room.hi(), &flows, Some(&lift))?;
    if shell.triangles.is_empty() {
        return Err(
            "The graph has no ground in this box: check its heights against the Floor and Size"
                .into(),
        );
    }
    if shell.flooded > 0 {
        report
            .notes
            .push("Water under a roof, as in a flooded cave, is left out.".into());
    }
    report.covers = covers(&shell, &names, &spec);

    let mut maker = Maker::new(place, owner, &spec);
    for (at, sheet) in chunks(&shell, &spec, &names, room.lo) {
        let bytes = sheet.write("Blockloom worldgen");
        let file = (store::mesh_path(&store::hash_name(&bytes)), bytes);
        let [i, j, k] = at;
        let corner = [0, 1, 2].map(|a| f64::from(room.lo[a]) + f64::from(at[a]) * f64::from(CHUNK));
        let [x, z] = spec.spot_of([corner[0], corner[2]]);
        let at = [x, spec.metres_up(corner[1]), z];
        maker.ground(format!("ground/{i}/{j}/{k}"), &sheet.name, file, at);
    }

    let mut standing: BTreeMap<String, Vec<Standing>> = BTreeMap::new();
    for (cell, thing) in graph.stood(
        seed32(seed),
        room.lo.map(|v| v + 1),
        room.hi().map(|v| v - 1),
    )? {
        let [x, z] = spec.spot_of([cell[0].into(), cell[2].into()]);
        let own = spec.metres_up(graph.rest(cell));
        let was = layout.land.read(&layout.before, x, z);
        // On the highest ground it goes where that went.
        let on_top = own > was - 1.5 * f64::from(spec.metres);
        let r = thing.radius * f64::from(spec.metres);
        if on_top && !layout.clear(x, z, r) || !on_top && layout.built_under(x, z, own, r) {
            continue;
        }
        standing.entry(thing.name).or_default().push(Standing {
            key: cell.map(f64::from).to_vec(),
            at: [x, if on_top { layout.land.at(x, z) } else { own }, z],
            turn: thing.turn as f32,
            scale: thing.scale as f32,
        });
    }
    for (name, all) in standing {
        let count = maker.things(&name, all.into_iter(), &mut report)?;
        report.things.extend(count.map(|count| (name, count)));
    }
    layout.measure(&mut report);
    layout.make(&mut maker)?;

    let mut grown = Grown {
        seed,
        graph: format!("{:016x}", graph.generator_id()),
        height: shape.height,
        size: shape.size,
        ..Grown::default()
    };
    let mut growth = maker.finish(&mut grown.made);
    report.yours = grown.made.iter().filter(|m| m.yours).count();
    let mut me = owner.clone();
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

/// How much of the surface each of its looks covers, by the points in it.
fn covers(shell: &Shell, names: &Names, spec: &Worldgen) -> Vec<(String, f32)> {
    let mut sums: BTreeMap<Matter, f32> = BTreeMap::new();
    for (matter, share) in shell.covers.iter().flatten() {
        *sums.entry(*matter).or_default() += share;
    }
    let all = shell.covers.len().max(1) as f32;
    let share = |name: &str| {
        let id = names.resolve(name).unwrap_or(0);
        sums.get(&id).copied().unwrap_or(0.0) / all
    };
    let of = spec
        .surfaces
        .iter()
        .map(|s| (s.name.clone(), share(&s.name)));
    of.collect()
}

/// Half a turn about up. A model is saved facing the other way from how an
/// actor that looks like it does.
pub(super) fn about([x, y, z]: [f32; 3]) -> [f32; 3] {
    [-x, y, -z]
}

/// The surface cut into meshes, each in metres from its own corner.
fn chunks(
    shell: &Shell,
    spec: &Worldgen,
    names: &Names,
    lo: [i32; 3],
) -> BTreeMap<[i32; 3], Sheet> {
    let looks: BTreeMap<Matter, [f32; 3]> = spec
        .surfaces
        .iter()
        .filter_map(|s| {
            let rgb = crate::corridor::kernel::profile::color(&s.color).unwrap_or([0.5; 3]);
            Some((names.resolve(&s.name).ok()?, rgb.map(|v| linear(v) as f32)))
        })
        .collect();
    let colour = |v: usize| {
        let mut out = [0.0f32; 3];
        for (matter, share) in shell.covers[v] {
            let look = looks.get(&matter).copied().unwrap_or([0.2; 3]);
            for (o, c) in out.iter_mut().zip(look) {
                *o += c * share;
            }
        }
        out
    };
    let lo = lo.map(|v| v as f32);
    let mut out: BTreeMap<[i32; 3], (Sheet, BTreeMap<u32, u32>)> = BTreeMap::new();
    for triangle in &shell.triangles {
        let corners = triangle.map(|v| shell.positions[v as usize]);
        let at = [0, 1, 2].map(|a| {
            let middle = corners.iter().map(|p| p[a]).sum::<f32>() / 3.0;
            ((middle - lo[a]) / CHUNK).floor().max(0.0) as i32
        });
        let (sheet, numbers) = out.entry(at).or_default();
        let part = triangle.map(|v| {
            *numbers.entry(v).or_insert_with(|| {
                let p = shell.positions[v as usize];
                let from = [0, 1, 2].map(|a| lo[a] + at[a] as f32 * CHUNK);
                let p = [0, 1, 2].map(|a| (p[a] - from[a]) * spec.metres);
                sheet.positions.push(about(p));
                sheet.normals.push(about(shell.normals[v as usize]));
                sheet.colors.push(colour(v as usize));
                sheet.positions.len() as u32 - 1
            })
        });
        sheet.triangles.push(part);
    }
    out.into_iter()
        .map(|(at, (mut sheet, _))| {
            sheet.name = format!("Ground {} {} {}", at[0] + 1, at[1] + 1, at[2] + 1);
            sheet.roughness = ROUGH;
            (at, sheet)
        })
        .collect()
}

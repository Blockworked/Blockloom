//! What a creator insists on: a share of sand, water near spawn, a way to
//! walk from one place to another, a hand-built hut left standing on its
//! own ground. Each is looked for in the land a graph really makes, on
//! named seeds, and answers one of three things: it held on every seed
//! looked at, here is a seed and a place where it failed, or it could not
//! be told. Not telling is never a pass.
//!
//! Holding on nine seeds is not holding on all of them, and no answer here
//! says so.

use super::search::{Place, UNSEEN, each};
use crate::graphgen::Graph;
use crate::graphgen::corridor::Print;
use crate::grid::{Block, Grid, SECTION};
use crate::walk::Profile;
use crate::worldgen::seed32;
use std::sync::Arc;

/// Columns a box may hold and still be read one by one.
const EXACT: i64 = 256 * 256;
/// The farthest apart a route's ends may lie.
const MAX_ROUTE: i32 = 192;
/// How far around a route's straight line a way is looked for.
const DETOUR: i32 = 48;
const ROUTE_BUDGET: usize = 300_000;

/// A box of columns, first and last.
pub type Area = [[i32; 2]; 2];

#[derive(Clone, Debug, PartialEq)]
pub enum Rule {
    /// The share of the area whose ground is `block`, in percent.
    Cover {
        block: String,
        area: Area,
        share: [f64; 2],
    },
    /// The share of the area under water, in percent.
    Water { area: Area, share: [f64; 2] },
    /// Every column's ground lies between these heights.
    Height { area: Area, between: [f64; 2] },
    /// How many of a prop, by the block at its foot, stand in the area.
    Count {
        what: String,
        area: Area,
        many: [f64; 2],
    },
    /// Somewhere within `near` blocks of `at` lies a dry square of `side`
    /// blocks no two of which differ by more than `uneven`.
    Flat {
        at: [i32; 2],
        near: i32,
        side: i32,
        uneven: i32,
    },
    /// Somebody on foot gets from one place to the other.
    Route {
        from: [i32; 2],
        to: [i32; 2],
        profile: Profile,
    },
    /// Nothing at all is generated in this box of cells.
    Clear { from: [i32; 3], to: [i32; 3] },
    /// The ground meets the underside of this box and nothing is generated
    /// inside it.
    Seat { from: [i32; 3], to: [i32; 3] },
    /// The ground follows a way through these points, dry and with nothing
    /// in it that somebody on foot would meet.
    Way { points: Vec<[i32; 3]>, width: i32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Only the seed the project plays.
    World,
    /// The project's seed and eight more.
    Every,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub rule: Rule,
    /// Nothing is written while a must doesn't hold.
    pub must: bool,
    pub scope: Scope,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// On this many seeds, all that were looked at.
    Held(usize),
    /// A seed it fails on, and what was found there.
    Failed {
        seed: i64,
        why: String,
    },
    Untold(String),
}

fn many(range: [f64; 2], unit: &str) -> String {
    match range {
        [lo, hi] if lo <= 0.0 && hi.is_finite() => format!("at most {hi}{unit}"),
        [lo, hi] if !hi.is_finite() => format!("at least {lo}{unit}"),
        [lo, hi] => format!("{lo} to {hi}{unit}"),
    }
}

fn place(at: [i32; 2]) -> String {
    format!("X {}, Z {}", at[0], at[1])
}

fn around([lo, hi]: Area) -> String {
    format!("X {} to {}, Z {} to {}", lo[0], hi[0], lo[1], hi[1])
}

impl Rule {
    /// The rule as a creator would say it.
    pub fn say(&self) -> String {
        match self {
            Rule::Cover { block, area, share } => {
                format!("{} of {} is {block}", many(*share, "%"), around(*area))
            }
            Rule::Water { area, share } => {
                format!("{} of {} is under water", many(*share, "%"), around(*area))
            }
            Rule::Height { area, between } => format!(
                "the ground of {} lies between {} and {}",
                around(*area),
                between[0],
                between[1]
            ),
            Rule::Count {
                what,
                area,
                many: n,
            } => {
                format!("{} {what} in {}", many(*n, ""), around(*area))
            }
            Rule::Flat {
                at,
                near,
                side,
                uneven,
            } => format!(
                "a dry spot of {side} by {side} blocks, uneven by {uneven} at most, within {near} blocks of {}",
                place(*at)
            ),
            Rule::Route { from, to, .. } => {
                format!("a way on foot from {} to {}", place(*from), place(*to))
            }
            Rule::Clear { from, to } => format!(
                "nothing generated in {}, Y {} to {}",
                around([[from[0], from[2]], [to[0], to[2]]]),
                from[1],
                to[1]
            ),
            Rule::Seat { from, to } => format!(
                "the ground meets what is built at {} from Y {} up",
                around([[from[0], from[2]], [to[0], to[2]]]),
                from[1]
            ),
            Rule::Way { points, width } => {
                let ends = [points.first(), points.last()]
                    .map(|p| p.map_or(String::new(), |p| place([p[0], p[2]])));
                format!(
                    "a way {width} blocks wide from {} to {}, clear and dry",
                    ends[0], ends[1]
                )
            }
        }
    }

    /// Whether the rule makes sense in this world at all.
    pub fn check(&self, place: &Place) -> Result<(), String> {
        let area = |a: &Area| {
            if (0..2).any(|n| a[0][n] > a[1][n]) {
                Err(format!(
                    "{}: the first corner comes before the last",
                    around(*a)
                ))
            } else {
                Ok(())
            }
        };
        let range = |r: &[f64; 2], what: &str| {
            if r[0] > r[1] {
                Err(format!(
                    "{what} asks for at least {} and at most {}",
                    r[0], r[1]
                ))
            } else {
                Ok(())
            }
        };
        let known = |name: &str| match place.kinds.of.iter().any(|k| k.0 == name) {
            true => Ok(()),
            false => Err(format!("this world has no block called {name}")),
        };
        match self {
            Rule::Cover {
                block,
                area: a,
                share,
            } => {
                known(block)?;
                range(share, block)?;
                area(a)
            }
            Rule::Water { area: a, share } => {
                range(share, "water")?;
                area(a)
            }
            Rule::Height { area: a, between } => {
                range(between, "height")?;
                area(a)
            }
            Rule::Count {
                what,
                area: a,
                many,
            } => {
                known(what)?;
                range(many, what)?;
                area(a)
            }
            Rule::Flat { near, side, .. } => {
                if !(1..=64).contains(side) || !(0..=512).contains(near) {
                    return Err("a flat spot is 1 to 64 blocks wide, within 512 blocks".into());
                }
                Ok(())
            }
            Rule::Route { from, to, .. } => {
                if (0..2).any(|n| (from[n] - to[n]).abs() > MAX_ROUTE) {
                    return Err(format!("a route's ends lie within {MAX_ROUTE} blocks"));
                }
                Ok(())
            }
            Rule::Way { points, width } => {
                let print = print(points, *width)?;
                if print.steep > 1.0 {
                    return Err(format!(
                        "{} climbs {:.1} blocks over one: set its points farther apart or closer in height",
                        self.say(),
                        print.steep
                    ));
                }
                let low = f64::from(place.within[0]) + 1.0;
                if print.heights.0 < low || print.heights.1 > f64::from(place.within[1]) - 4.0 {
                    return Err(format!("{} leaves this world's heights", self.say()));
                }
                Ok(())
            }
            Rule::Clear { from, to } | Rule::Seat { from, to } => {
                area(&[[from[0], from[2]], [to[0], to[2]]])?;
                let cells: i64 = (0..3)
                    .map(|n| i64::from(to[n]) - i64::from(from[n]) + 1)
                    .product();
                if from[1] > to[1] || cells > 1 << 20 {
                    return Err(
                        "a kept box holds at most a million cells, lowest corner first".into(),
                    );
                }
                Ok(())
            }
        }
    }

    /// A number that is inside `range` when the rule holds, read at a few
    /// hundred columns: enough to steer a search, never to pass a rule.
    pub fn gauge(&self, graph: &Graph, seed: i64, place: &Place) -> Option<f64> {
        let grid = |a: &Area| -> Vec<[i32; 2]> {
            let step = [0, 1].map(|n| ((a[1][n] - a[0][n]) / 20).max(1));
            (a[0][1]..=a[1][1])
                .step_by(step[1] as usize)
                .flat_map(|z| {
                    (a[0][0]..=a[1][0])
                        .step_by(step[0] as usize)
                        .map(move |x| [x, z])
                })
                .collect()
        };
        let share = |a: &Area, hit: &dyn Fn(&crate::graphgen::survey::Ground) -> bool| {
            let at = grid(a);
            let n = at
                .iter()
                .filter_map(|[x, z]| graph.ground(*x, *z, place.within))
                .filter(|g| hit(g))
                .count();
            100.0 * n as f64 / at.len() as f64
        };
        match self {
            Rule::Cover {
                block,
                area,
                share: s,
                ..
            } => {
                let got = share(area, &|g| {
                    dry(g, place) && place.kinds.name(g.block) == block
                });
                Some(over(got, *s) / 10.0)
            }
            Rule::Water { area, share: s } => {
                let got = share(area, &|g| !dry(g, place));
                Some(over(got, *s) / 10.0)
            }
            Rule::Height { area, between } => {
                let far = grid(area)
                    .iter()
                    .filter_map(|[x, z]| graph.ground(*x, *z, place.within))
                    .map(|g| over(f64::from(g.top), *between).abs())
                    .fold(0.0, f64::max);
                Some(far / 3.0)
            }
            Rule::Count { what, area, many } => {
                let n = graph
                    .stands(seed32(seed), area[0], area[1], place.within)
                    .iter()
                    .filter(|s| s.dry && place.kinds.name(s.foot) == what)
                    .count() as f64;
                Some(over(n, *many) / (many[0].max(4.0) * 0.25))
            }
            _ => None,
        }
    }
}

fn print(points: &[[i32; 3]], width: i32) -> Result<Print, String> {
    let points: Vec<[f64; 3]> = points.iter().map(|p| p.map(f64::from)).collect();
    Print::new(&points, f64::from(width), 0.0)
}

/// How far `v` lies outside `range`.
fn over(v: f64, [lo, hi]: [f64; 2]) -> f64 {
    if v < lo {
        v - lo
    } else if v > hi {
        v - hi
    } else {
        0.0
    }
}

fn dry(g: &crate::graphgen::survey::Ground, place: &Place) -> bool {
    g.deep == 0 || !place.kinds.flows(g.over)
}

/// A world with this project's blocks and nothing in it.
pub type Blank<'a> = dyn Fn() -> Result<Grid, String> + Sync + 'a;

type Found = Result<(), Miss>;

enum Miss {
    Failed(String),
    Untold(String),
}

fn failed<T>(why: String) -> Result<T, Miss> {
    Err(Miss::Failed(why))
}

/// Whether `want` holds for the graph `make` gives for each seed.
pub fn judge(
    want: &Want,
    seed: i64,
    make: &(dyn Fn(i64) -> Result<Graph, String> + Sync),
    blank: &Blank,
    place: &Place,
) -> Verdict {
    if let Err(why) = want.rule.check(place) {
        return Verdict::Untold(why);
    }
    let mut seeds = vec![seed];
    if want.scope == Scope::Every {
        seeds.extend(UNSEEN);
    }
    let found = each(seeds.len(), |n| -> Found {
        let graph = make(seeds[n]).map_err(Miss::Untold)?;
        look(&want.rule, graph, seeds[n], blank, place)
    });
    // One place it fails outweighs any doubt elsewhere.
    let mut doubt = None;
    for (seed, found) in seeds.iter().zip(found) {
        match found {
            Ok(()) => {}
            Err(Miss::Failed(why)) => return Verdict::Failed { seed: *seed, why },
            Err(Miss::Untold(why)) => doubt = doubt.or(Some(format!("on seed {seed}, {why}"))),
        }
    }
    match doubt {
        Some(why) => Verdict::Untold(why),
        None => Verdict::Held(seeds.len()),
    }
}

/// A share of an area, exact when it is small enough to read whole.
fn share_of(
    graph: &Graph,
    area: &Area,
    [lo, hi]: [f64; 2],
    place: &Place,
    hit: &dyn Fn(&crate::graphgen::survey::Ground) -> bool,
) -> Found {
    let size = [0, 1].map(|n| i64::from(area[1][n]) - i64::from(area[0][n]) + 1);
    let whole = size[0] * size[1] <= EXACT;
    let step = if whole {
        1
    } else {
        ((size[0] * size[1]) as f64 / EXACT as f64).sqrt().ceil() as usize
    };
    let (mut n, mut hits) = (0u64, 0u64);
    for z in (area[0][1]..=area[1][1]).step_by(step) {
        for x in (area[0][0]..=area[1][0]).step_by(step) {
            n += 1;
            hits += u64::from(graph.ground(x, z, place.within).is_some_and(|g| hit(&g)));
        }
    }
    let got = 100.0 * hits as f64 / n as f64;
    // Neighbouring columns are alike, so a sample tells about as much as
    // one a quarter its size.
    let doubt = if whole {
        0.0
    } else {
        3.0 * 100.0 * (0.25 / (n as f64 / 16.0)).sqrt()
    };
    if got < lo - doubt || got > hi + doubt {
        return failed(format!("it is {got:.1}%"));
    }
    if got < lo + doubt && lo > 0.0 && doubt > 0.0 || got > hi - doubt && hi < 100.0 && doubt > 0.0
    {
        return Err(Miss::Untold(format!(
            "about {got:.1}% was found, too near the limit to tell from a sample"
        )));
    }
    Ok(())
}

fn look(rule: &Rule, graph: Graph, seed: i64, blank: &Blank, at: &Place) -> Found {
    let ground = |x: i32, z: i32| graph.ground(x, z, at.within);
    match rule {
        Rule::Cover { block, area, share } => share_of(&graph, area, *share, at, &|g| {
            dry(g, at) && at.kinds.name(g.block) == block
        }),
        Rule::Water { area, share } => share_of(&graph, area, *share, at, &|g| !dry(g, at)),
        Rule::Height { area, between } => {
            let size = [0, 1].map(|n| i64::from(area[1][n]) - i64::from(area[0][n]) + 1);
            let step = ((size[0] * size[1]) as f64 / EXACT as f64)
                .sqrt()
                .ceil()
                .max(1.0) as usize;
            for z in (area[0][1]..=area[1][1]).step_by(step) {
                for x in (area[0][0]..=area[1][0]).step_by(step) {
                    let top = ground(x, z).map_or(f64::from(at.within[0]), |g| f64::from(g.top));
                    if over(top, *between) != 0.0 {
                        return failed(format!("the ground at {} lies at {top}", place([x, z])));
                    }
                }
            }
            if step > 1 {
                return Err(Miss::Untold(format!(
                    "only one column in {} was read: ask about an area of {EXACT} columns or fewer",
                    step * step
                )));
            }
            Ok(())
        }
        Rule::Count { what, area, many } => {
            let n = graph
                .stands(seed32(seed), area[0], area[1], at.within)
                .iter()
                .filter(|s| s.dry && at.kinds.name(s.foot) == what)
                .count();
            if over(n as f64, *many) != 0.0 {
                return failed(format!("there are {n}"));
            }
            Ok(())
        }
        Rule::Flat {
            at: mid,
            near,
            side,
            uneven,
        } => flat(&graph, *mid, [*near, *side, *uneven], at),
        Rule::Route { from, to, profile } => {
            let tops = [from, to].map(|p| ground(p[0], p[1]));
            route(graph, seed, [*from, *to], tops, profile, blank, at)
        }
        Rule::Clear { from, to } => clear(&graph, seed, *from, *to, at),
        Rule::Way { points, width } => way(&graph, seed, points, *width, at),
        Rule::Seat { from, to } => {
            for z in from[2]..=to[2] {
                for x in from[0]..=to[0] {
                    match ground(x, z) {
                        Some(g) if g.top == from[1] - 1 => {}
                        Some(g) => {
                            return failed(format!(
                                "the ground at {} tops out at Y {}, not {}",
                                place([x, z]),
                                g.top,
                                from[1] - 1
                            ));
                        }
                        None => return failed(format!("there is no ground at {}", place([x, z]))),
                    }
                }
            }
            clear(&graph, seed, *from, *to, at)
        }
    }
}

/// Every column a way holds fully, with everything generated on it.
fn way(graph: &Graph, seed: i64, points: &[[i32; 3]], width: i32, at: &Place) -> Found {
    const TILE: i32 = 32;
    let print = print(points, width).map_err(Miss::Untold)?;
    let (lo, hi) = print.bounds();
    let ends = |v: f64, by: f64| (v + by).floor() as i32;
    let (x0, z0, x1, z1) = (
        ends(lo[0], 0.0),
        ends(lo[1], 0.0),
        ends(hi[0], 1.0),
        ends(hi[1], 1.0),
    );
    let floor = print.heights.0.floor() as i32 - 3;
    let tall = print.heights.1.ceil() as i32 + 4 - floor;
    for z in (z0..=z1).step_by(TILE as usize) {
        for x in (x0..=x1).step_by(TILE as usize) {
            let on: Vec<(i32, i32, f64)> = (0..TILE * TILE)
                .filter_map(|n| {
                    let (dx, dz) = (n % TILE, n / TILE);
                    let (hold, height) = print.at(f64::from(x + dx), f64::from(z + dz))?;
                    (hold >= 1.0).then_some((dx, dz, height))
                })
                .collect();
            if on.is_empty() {
                continue;
            }
            let cells = graph
                .sample_box(
                    seed32(seed),
                    [x, floor, z],
                    [x + TILE, floor + tall, z + TILE],
                )
                .map_err(Miss::Untold)?;
            for (dx, dz, height) in on {
                let cell = |y: i32| cells[(dx + TILE * (dz + TILE * (y - floor))) as usize];
                let top = (floor..=height.ceil() as i32 + 3)
                    .rev()
                    .find(|y| cell(*y) != 0);
                let here = place([x + dx, z + dz]);
                match top {
                    Some(y) if at.kinds.flows(cell(y)) => {
                        return failed(format!("{here} is under {}", at.kinds.name(cell(y))));
                    }
                    Some(y) if (f64::from(y) - (height - 1.0)).abs() <= 1.0 => {}
                    Some(y) => {
                        return failed(format!(
                            "{} stands at {here}, Y {y}, where the way lies at {height:.0}",
                            at.kinds.name(cell(y))
                        ));
                    }
                    None => return failed(format!("there is no ground at {here}")),
                }
            }
        }
    }
    Ok(())
}

fn clear(graph: &Graph, seed: i64, from: [i32; 3], to: [i32; 3], at: &Place) -> Found {
    let cells = graph
        .sample_box(seed32(seed), from, to.map(|c| c + 1))
        .map_err(Miss::Untold)?;
    let size = [0, 1, 2].map(|n| (to[n] - from[n] + 1) as usize);
    match cells.iter().position(|b| *b != 0) {
        None => Ok(()),
        Some(i) => {
            let block: Block = cells[i];
            let (x, z, y) = (i % size[0], i / size[0] % size[2], i / (size[0] * size[2]));
            failed(format!(
                "there is {} at X {}, Y {}, Z {}",
                at.kinds.name(block),
                from[0] + x as i32,
                from[1] + y as i32,
                from[2] + z as i32
            ))
        }
    }
}

fn flat(graph: &Graph, mid: [i32; 2], [near, side, uneven]: [i32; 3], at: &Place) -> Found {
    let lo = mid.map(|m| m - near - side / 2);
    let n = (near * 2 + side) as usize;
    let mut tops = Vec::with_capacity(n * n);
    for z in 0..n as i32 {
        for x in 0..n as i32 {
            let g = graph.ground(lo[0] + x, lo[1] + z, at.within);
            tops.push(g.filter(|g| dry(g, at)).map(|g| g.top));
        }
    }
    let side = side as usize;
    // Lowest and highest of each run along x, then of those along z, by a
    // window that only ever moves on.
    let slide = |v: &[Option<i32>]| -> Vec<Option<(i32, i32)>> {
        v.windows(side)
            .map(|w| {
                w.iter().try_fold((i32::MAX, i32::MIN), |(lo, hi), t| {
                    t.map(|t| (lo.min(t), hi.max(t)))
                })
            })
            .collect()
    };
    let rows: Vec<Vec<Option<(i32, i32)>>> = tops.chunks(n).map(slide).collect();
    let mut best = i32::MAX;
    for x in 0..=n - side {
        for square in rows.windows(side) {
            let all = square
                .iter()
                .try_fold((i32::MAX, i32::MIN), |(lo, hi), row| {
                    row[x].map(|(a, b)| (lo.min(a), hi.max(b)))
                });
            if let Some((lo, hi)) = all {
                best = best.min(hi - lo);
                if best <= uneven {
                    return Ok(());
                }
            }
        }
    }
    failed(match best {
        i32::MAX => "every spot that size has water on it".into(),
        b => format!("the flattest dry spot that size is uneven by {b}"),
    })
}

fn route(
    graph: Graph,
    seed: i64,
    ends: [[i32; 2]; 2],
    tops: [Option<crate::graphgen::survey::Ground>; 2],
    profile: &Profile,
    blank: &Blank,
    at: &Place,
) -> Found {
    let lo = [0, 1].map(|n| ends[0][n].min(ends[1][n]) - DETOUR);
    let hi = [0, 1].map(|n| ends[0][n].max(ends[1][n]) + DETOUR);
    // The heights a walk between them could need.
    let mut span = (i32::MAX, i32::MIN);
    for z in (lo[1]..=hi[1]).step_by(4) {
        for x in (lo[0]..=hi[0]).step_by(4) {
            if let Some(g) = graph.ground(x, z, at.within) {
                span = (span.0.min(g.top), span.1.max(g.top));
            }
        }
    }
    for (p, top) in ends.iter().zip(&tops) {
        match top {
            None => return failed(format!("there is no ground at {}", place(*p))),
            Some(g) if !dry(g, at) => return failed(format!("{} is under water", place(*p))),
            Some(_) => {}
        }
    }
    let mut grid = blank().map_err(Miss::Untold)?;
    grid.stream("graph", seed);
    grid.set_graph(Arc::new(graph));
    let page = |c: i32| c.div_euclid(SECTION);
    let (bottom, top) = grid.play_bounds();
    let y = [
        (span.0 - 8).clamp(bottom[1], top[1] - 1),
        (span.1 + 24).clamp(bottom[1], top[1] - 1),
    ];
    for px in page(lo[0].max(bottom[0]))..=page(hi[0].min(top[0] - 1)) {
        for pz in page(lo[1].max(bottom[2]))..=page(hi[1].min(top[2] - 1)) {
            for py in page(y[0])..=page(y[1]) {
                grid.load_page([px, py, pz]);
            }
        }
    }
    // Where somebody put down there would stand: on top of whatever prop
    // or structure took the spot.
    let feet = |p: [i32; 2]| {
        (y[0]..=y[1])
            .rev()
            .map(|y| [p[0], y, p[1]])
            .find(|c| profile.stands(&grid, *c))
    };
    let (Some(a), Some(b)) = (feet(ends[0]), feet(ends[1])) else {
        return failed("nobody could stand at one of its ends".into());
    };
    let way = crate::route::cells(&grid, profile, a, b, ROUTE_BUDGET);
    if way.reached {
        return Ok(());
    }
    if way.expanded >= ROUTE_BUDGET {
        return Err(Miss::Untold("the way was too long to search".into()));
    }
    let end = way.path.last().copied().unwrap_or(a);
    // A longer way round may leave the area looked at, so a dead end here
    // is a miss for this rule's own area and says so.
    failed(format!(
        "no way was found within {DETOUR} blocks of the straight line; it ends at X {}, Y {}, Z {}",
        end[0], end[1], end[2]
    ))
}

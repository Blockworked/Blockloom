//! Turning a recipe's numbers until its land measures like the examples.
//!
//! Every try is scored on several seeds at once, none of them an example's
//! own, so what is matched is the kind of land and not one lucky map. The
//! search is a wide screen over every recipe's whole range, then steps that
//! solve for where all the misses shrink together, from the best few starts.
//! It runs to a set amount of work, never to a clock, and adds up its
//! threads' answers in order: the same ask gives the same numbers on any
//! machine.

use super::land::{Land, Mark, Spot, WATER};
use super::measure::{Measure, Part, Probe, Reading, Sheet};
use super::recipe::{Names, Recipe};
use super::view::Watch;
use super::want::{Rule, Want};
use crate::Matter;
use crate::graph::Graph;
use crate::graph::field;
use crate::graph::prefab::Prefabs;
use crate::graph::survey::Stand;
use crate::seed32;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// Seeds a fit is scored on while it runs.
const FIT: [i64; 3] = [911_382_323, -7_452_109_133, 35_184_372_099];
/// Seeds that pick between finished fits.
const PICK: [i64; 4] = [-1_300_051, 62_710_561_301, 4_294_967_311, -918_273_645_013];
/// Seeds nothing was fitted or picked on, for the last word.
pub const UNSEEN: [i64; 8] = [
    20_269_207,
    -5_000_011,
    8_589_934_609,
    771_441_131,
    -98_123_456_789,
    1_099_511_627_791,
    13,
    -2_147_483_659,
];

/// How a kind of world shows its ground, and the words a creator uses there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ground {
    /// Whether a height may lie between whole steps and one cover runs into
    /// the next.
    pub smooth: bool,
    /// One step along the ground.
    pub unit: &'static str,
    /// What covers it.
    pub cover: &'static str,
}

impl Ground {
    pub const CUBES: Ground = Ground {
        smooth: false,
        unit: "block",
        cover: "block",
    };

    /// A height as somebody would say it.
    pub fn up(&self, y: impl std::fmt::Display) -> String {
        match self.smooth {
            false => format!("Y {y}"),
            true => format!("{y} {}s up", self.unit),
        }
    }
}

/// What a world is made of to somebody looking at its land.
pub struct Kinds {
    /// By material id: the name a cover or mark goes by, and whether it flows.
    pub of: Vec<(String, bool)>,
    /// What stands on it as a model of its own, by name.
    pub things: Vec<String>,
    pub ground: Ground,
}

/// Whether two names are one to a person: `oak_leaves` and "Oak leaves".
pub fn alike(a: &str, b: &str) -> bool {
    let plain = |s: &str| -> String {
        let spaced = s.trim().chars().map(|c| match c {
            '_' | '-' => ' ',
            c => c,
        });
        spaced.flat_map(char::to_lowercase).collect()
    };
    plain(a) == plain(b)
}

impl Kinds {
    /// The blocks of a cube world.
    pub fn cubes(of: Vec<(String, bool)>) -> Kinds {
        Kinds {
            of,
            things: Vec::new(),
            ground: Ground::CUBES,
        }
    }

    /// What this world calls a material or a thing of this name.
    pub fn called(&self, name: &str) -> Option<&str> {
        let names = || self.of.iter().map(|k| &k.0).chain(&self.things);
        names()
            .find(|k| *k == name)
            .or_else(|| names().find(|k| !k.is_empty() && alike(k, name)))
            .map(String::as_str)
    }

    /// The name a mark goes by.
    fn mark<'a>(&'a self, s: &'a Stand) -> &'a str {
        match &s.thing {
            Some(t) => self.called(&t.name).unwrap_or(&t.name),
            None => self.name(s.foot),
        }
    }

    pub fn name(&self, block: Matter) -> &str {
        self.of.get(block as usize).map_or("", |b| &b.0)
    }

    pub fn flows(&self, block: Matter) -> bool {
        self.of.get(block as usize).is_some_and(|b| b.1)
    }
}

/// The world every try is made in.
pub struct Place<'a> {
    pub block: &'a Names<'a>,
    pub prefabs: &'a Prefabs,
    pub kinds: &'a Kinds,
    /// The heights the world spans.
    pub within: [i32; 2],
}

/// One column as somebody looking down at it sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    pub height: f64,
    pub cover: Matter,
    /// How high the water over it stands.
    pub water: Option<f64>,
}

impl Place<'_> {
    /// What `graph` shows at one column.
    pub fn column(&self, graph: &Graph, x: i32, z: i32) -> Option<Column> {
        if self.kinds.ground.smooth {
            let reading = field::Reading {
                within: self.within,
                caves: false,
                hollows: false,
            };
            let s = graph.land_at(f64::from(x), f64::from(z), &reading)?;
            return Some(Column {
                height: s.height,
                cover: s.cover[0].0,
                water: self.kinds.flows(s.over).then_some(s.level),
            });
        }
        let g = graph.ground(x, z, self.within)?;
        Some(Column {
            height: f64::from(g.top),
            cover: g.block,
            water: (g.deep > 0 && self.kinds.flows(g.over)).then(|| f64::from(g.top + g.deep)),
        })
    }

    /// How many of a thing the rules stand on dry ground in an area.
    pub fn count(&self, graph: &Graph, seed: i64, what: &str, area: &[[i32; 2]; 2]) -> usize {
        let name = self.kinds.called(what).unwrap_or(what);
        graph
            .stands(seed32(seed), area[0], area[1], self.within)
            .iter()
            .filter(|s| s.dry && self.kinds.mark(s) == name)
            .count()
    }

    /// What a column's cover goes by, water before anything under it.
    pub fn covered(&self, c: &Column) -> &str {
        match c.water {
            Some(_) => WATER,
            None => self.kinds.name(c.cover),
        }
    }
}

/// How much was done, counted so two searches can be held to the same.
#[derive(Debug, Default)]
pub struct Ledger {
    /// Columns read from candidate graphs.
    pub columns: AtomicU64,
    /// Sets of numbers tried.
    pub tried: AtomicUsize,
    /// Sets no graph could be made from.
    pub refused: AtomicUsize,
}

/// One set of numbers for one recipe.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    pub recipe: usize,
    /// How far through its range each number stands.
    pub at: Vec<f64>,
    /// The mean square miss, in seed-to-seed spreads.
    pub miss: f64,
    /// Each number's likely span in its range, as far as the examples tell.
    pub span: Vec<[f64; 2]>,
}

/// What `graph` shows at `probe`'s columns.
pub fn look(graph: &Graph, seed: i64, probe: &Probe, place: &Place) -> Reading {
    let mut covers: Vec<Option<u16>> = vec![None; place.kinds.of.len()];
    let water = probe.cover(WATER);
    let mut spots = Vec::with_capacity(probe.len());
    for [x, z] in probe.columns() {
        let Some(g) = place.column(graph, x, z) else {
            spots.push(Spot {
                height: Some(f64::from(place.within[0])),
                cover: Some(probe.cover("")),
                water: None,
            });
            continue;
        };
        let cover = if g.water.is_some() {
            water
        } else {
            match covers.get_mut(g.cover as usize) {
                Some(slot) => *slot.get_or_insert_with(|| probe.cover(place.kinds.name(g.cover))),
                None => probe.cover(""),
            }
        };
        spots.push(Spot {
            height: Some(g.height),
            cover: Some(cover),
            water: g.water,
        });
    }
    let mut marks = vec![Vec::new(); probe.marks().len()];
    if !marks.is_empty() && graph.has_props() {
        let (lo, hi) = probe.bounds();
        for s in graph.stands(seed32(seed), lo, hi, place.within) {
            let name = place.kinds.mark(&s);
            if s.dry
                && let Some(n) = probe.marks().iter().position(|m| m == name)
            {
                marks[n].push([s.at[0], s.at[2]]);
            }
        }
    }
    Reading { spots, marks }
}

/// An example set up to hold candidates against.
#[derive(Clone, Debug)]
pub enum Sight {
    Land(Box<Probe>),
    View(Box<Watch>),
    /// A creator's rule, felt as a pull while a search runs. Whether it
    /// holds is judged later, on the land itself.
    Wish(Box<Want>, Sheet),
}

impl Sight {
    /// `want` as something to search by, or `None` when only the finished
    /// land can tell.
    pub fn wish(want: &Want, ground: Ground) -> Option<Sight> {
        let steers = matches!(
            want.rule,
            Rule::Cover { .. } | Rule::Water { .. } | Rule::Height { .. } | Rule::Count { .. }
        );
        // Zero is how far outside its range the rule may be.
        let measure = Measure::new(&want.rule.say(ground), Part::Cover, 1.0);
        steers.then(|| {
            Sight::Wish(
                Box::new(want.clone()),
                Sheet::new(vec![measure], vec![Some(0.0)]),
            )
        })
    }

    pub fn is_example(&self) -> bool {
        !matches!(self, Sight::Wish(..))
    }

    pub fn sheet(&self) -> &Sheet {
        match self {
            Sight::Land(p) => &p.sheet,
            Sight::View(w) => &w.sheet,
            Sight::Wish(_, s) => s,
        }
    }

    /// Columns one look at one seed reads.
    fn cost(&self) -> u64 {
        match self {
            Sight::Land(p) => p.len() as u64,
            Sight::View(w) => w.cost() as u64,
            Sight::Wish(..) => 441,
        }
    }

    /// What `graph` measures: once for land, once for each place a view is
    /// taken from.
    fn read(&self, graph: &Graph, seed: i64, place: &Place) -> Vec<Vec<Option<f64>>> {
        match self {
            Sight::Land(p) => vec![p.read(&look(graph, seed, p, place))],
            Sight::View(w) => w.look(graph, seed, place),
            Sight::Wish(want, _) => vec![vec![want.rule.gauge(graph, seed, place)]],
        }
    }
}

/// The land `graph` makes in `size` samples from `origin`, `scale` cells
/// apart, seen the way every try is.
pub fn land_of(
    graph: &Graph,
    seed: i64,
    origin: [i32; 2],
    size: [usize; 2],
    scale: i32,
    place: &Place,
) -> Land {
    let mut names: Vec<String> = Vec::new();
    let mut index = |name: &str| -> u16 {
        let n = names.iter().position(|n| n == name).unwrap_or_else(|| {
            names.push(name.to_string());
            names.len() - 1
        });
        n as u16
    };
    let mut spots = Vec::with_capacity(size[0] * size[1]);
    let row = |z: usize| -> Vec<Option<Column>> {
        (0..size[0])
            .map(|x| {
                let at = [x, z].map(|v| v as i32 * scale);
                place.column(graph, origin[0] + at[0], origin[1] + at[1])
            })
            .collect()
    };
    for g in each(size[1], row).into_iter().flatten() {
        spots.push(match g {
            None => Spot::default(),
            Some(g) => Spot {
                height: Some(g.height),
                cover: Some(index(place.covered(&g))),
                water: g.water,
            },
        });
    }
    let mut land = Land {
        origin,
        size,
        scale,
        level: true,
        names,
        spots,
        marks: None,
    };
    let hi = land.end().map(|e| e - 1);
    let mut marks: BTreeMap<String, Mark> = BTreeMap::new();
    for s in graph.stands(seed32(seed), origin, hi, place.within) {
        if s.dry {
            let name = place.kinds.mark(&s).to_string();
            let tall = s.tall.max(1);
            let mark = marks.entry(name).or_insert_with(|| Mark {
                tall: (tall, tall),
                ..Mark::default()
            });
            mark.at.push(s.at);
            if let Some(t) = &s.thing {
                mark.sized(t.scale, t.radius);
            }
            mark.tall = (mark.tall.0.min(tall), mark.tall.1.max(tall));
            if let Some((leaves, far)) = s.crown {
                mark.crown = Some((place.kinds.name(leaves).to_string(), far));
            }
        }
    }
    land.marks = Some(marks);
    land
}

/// Runs `job` for every `0..n` over the machine's cores, answers in order.
pub fn each<T: Send>(n: usize, job: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let cores = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .clamp(1, 8)
        .min(n.max(1));
    if cores == 1 {
        return (0..n).map(job).collect();
    }
    let next = AtomicUsize::new(0);
    let mut out: Vec<(usize, T)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..cores)
            .map(|_| {
                s.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let k = next.fetch_add(1, Ordering::Relaxed);
                        if k >= n {
                            return mine;
                        }
                        mine.push((k, job(k)));
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    out.sort_by_key(|(k, _)| *k);
    out.into_iter().map(|(_, v)| v).collect()
}

/// How wide the range given for a number is. It held eight true numbers in
/// ten in the benchmark, on draws it was not set on too.
const SURE: f64 = 1.45;

/// A tie between numbers the examples say nothing about goes to where the
/// recipe already had them.
const HOME: f64 = 0.02;
/// Screened sets of numbers a recipe gets, besides its own.
const SCREEN: usize = 28;
/// Starts carried on from the screen.
const STARTS: usize = 4;

/// Point `n` of an even scatter over the unit cube.
fn scatter(n: usize, dims: usize) -> Vec<f64> {
    const PRIMES: [usize; 16] = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53];
    (0..dims)
        .map(|d| {
            let base = PRIMES[d % PRIMES.len()];
            // Past the first steps, where high bases still march together.
            let (mut n, mut f, mut v) = (n + 20, 1.0, 0.0);
            while n > 0 {
                f /= base as f64;
                v += f * (n % base) as f64;
                n /= base;
            }
            v
        })
        .collect()
}

/// Solves `m x = b` for a small positive matrix, or `None` when it can't.
fn solve(mut m: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for i in 0..n {
        let p = (i..n).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs()))?;
        if m[p][i].abs() < 1e-12 {
            return None;
        }
        m.swap(i, p);
        b.swap(i, p);
        for r in i + 1..n {
            let by = m[r][i] / m[i][i];
            if by == 0.0 {
                continue;
            }
            let (above, below) = m.split_at_mut(r);
            for (to, from) in below[0][i..].iter_mut().zip(&above[i][i..]) {
                *to -= by * from;
            }
            b[r] -= by * b[i];
        }
    }
    for i in (0..n).rev() {
        let sum: f64 = (i + 1..n).map(|k| m[i][k] * b[k]).sum();
        b[i] = (b[i] - sum) / m[i][i];
    }
    Some(b)
}

pub struct Search<'a> {
    pub place: &'a Place<'a>,
    pub recipes: &'a [Recipe],
    pub probes: &'a [Sight],
    pub ledger: Ledger,
    /// The most columns candidates may be read at, all together.
    pub budget: u64,
    /// Set from outside to give up early.
    pub stop: Option<&'a std::sync::atomic::AtomicBool>,
    /// Seed-to-seed spread of each probe's measures.
    spread: Vec<Vec<f64>>,
}

type Reads = Vec<Vec<Vec<Option<f64>>>>;

impl<'a> Search<'a> {
    pub fn new(
        place: &'a Place<'a>,
        recipes: &'a [Recipe],
        probes: &'a [Sight],
        budget: u64,
    ) -> Search<'a> {
        Search {
            place,
            recipes,
            probes,
            ledger: Ledger::default(),
            budget,
            stop: None,
            spread: probes
                .iter()
                .map(|p| vec![0.0; p.sheet().measures.len()])
                .collect(),
        }
    }

    fn spent(&self) -> bool {
        self.ledger.columns.load(Ordering::Relaxed) >= self.budget
            || self.stop.is_some_and(|s| s.load(Ordering::Relaxed))
    }

    /// Every probe's measures on every seed, probe by probe, for each asked
    /// set of numbers.
    fn reads(&self, asks: &[(usize, Vec<f64>)], seeds: &[i64]) -> Vec<Option<Reads>> {
        self.reads_of(asks, seeds, self.probes)
    }

    fn reads_of(
        &self,
        asks: &[(usize, Vec<f64>)],
        seeds: &[i64],
        probes: &[Sight],
    ) -> Vec<Option<Reads>> {
        self.ledger.tried.fetch_add(asks.len(), Ordering::Relaxed);
        let jobs = asks.len() * seeds.len();
        let done = each(jobs, |job| {
            let (recipe, at) = &asks[job / seeds.len()];
            let seed = seeds[job % seeds.len()];
            let recipe = &self.recipes[*recipe];
            let graph = recipe
                .draft(at, seed, self.place.block, self.place.prefabs)
                .ok()?;
            Some(
                probes
                    .iter()
                    .map(|p| {
                        self.ledger.columns.fetch_add(p.cost(), Ordering::Relaxed);
                        p.read(&graph, seed, self.place)
                    })
                    .collect::<Vec<_>>(),
            )
        });
        done.chunks(seeds.len())
            .map(|by_seed| {
                let whole: Option<Vec<_>> = by_seed.iter().cloned().collect();
                if whole.is_none() {
                    self.ledger.refused.fetch_add(1, Ordering::Relaxed);
                }
                let whole = whole?;
                Some(
                    (0..probes.len())
                        .map(|p| whole.iter().flat_map(|s| s[p].iter().cloned()).collect())
                        .collect(),
                )
            })
            .collect()
    }

    /// Weighed misses against every example, one long list.
    fn misses(&self, reads: &Reads) -> Vec<f64> {
        let examples = self.probes.iter().filter(|p| p.is_example()).count();
        let share = (1.0 / examples.max(1) as f64).sqrt();
        let mut out = Vec::new();
        for ((p, r), s) in self.probes.iter().zip(reads).zip(&self.spread) {
            match p {
                // Every seed must obey, so the seeds don't average out.
                Sight::Wish(want, _) => {
                    let pull = if want.must { 1.5 } else { 0.5 };
                    let far = r.iter().map(|m| m[0].unwrap_or(4.0).clamp(-6.0, 6.0));
                    out.extend(far.map(|f| f * pull));
                }
                _ => out.extend(p.sheet().misses(r, s).into_iter().map(|m| m * share)),
            }
        }
        out
    }

    fn score(&self, asks: &[(usize, Vec<f64>)]) -> Vec<Option<Vec<f64>>> {
        self.reads(asks, &FIT)
            .iter()
            .map(|r| r.as_ref().map(|r| self.misses(r)))
            .collect()
    }

    /// What a set of numbers scores, leaning home by a hair.
    fn cost(&self, misses: &[f64], at: &[f64], home: &[f64]) -> f64 {
        let miss: f64 = misses.iter().map(|m| m * m).sum();
        let away: f64 = at.iter().zip(home).map(|(a, h)| (a - h).powi(2)).sum();
        miss + HOME * away / at.len().max(1) as f64
    }

    /// The best fits, best first, at most one for each start.
    pub fn run(&mut self) -> Vec<Fit> {
        let mut asks: Vec<(usize, Vec<f64>)> = Vec::new();
        for (n, r) in self.recipes.iter().enumerate() {
            asks.push((n, r.start()));
        }
        // Take turns, so a spent budget has seen something of each recipe.
        // The first ring stays near the start: it was read off the example
        // or tuned by hand, and both beat chance.
        for k in 0..SCREEN {
            for (n, r) in self.recipes.iter().enumerate() {
                let far = if k % 2 == 0 { 0.35 } else { 1.0 };
                let home = r.start();
                let at = scatter(k, r.knobs.len())
                    .iter()
                    .zip(&home)
                    .map(|(u, h)| (h * (1.0 - far) + u * far).clamp(0.0, 1.0))
                    .collect();
                asks.push((n, at));
            }
        }
        let mut seen = Vec::new();
        for some in asks.chunks(16) {
            if self.spent() {
                break;
            }
            let reads = self.reads(some, &FIT);
            seen.extend(some.iter().cloned().zip(reads));
        }
        let rank = |s: &Search| {
            let mut ranked: Vec<(f64, usize)> = seen
                .iter()
                .enumerate()
                .filter_map(|(n, ((recipe, at), reads))| {
                    let home = s.recipes[*recipe].start();
                    Some((s.cost(&s.misses(reads.as_ref()?), at, &home), n))
                })
                .collect();
            ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            ranked
        };
        // How much a measure swings from seed to seed for land like this
        // decides how much a miss in it counts.
        let ranked = rank(self);
        let Some((_, first)) = ranked.first() else {
            return Vec::new();
        };
        self.learn_spread(&seen[*first].0.clone());
        let ranked = rank(self);
        let mut starts: Vec<(usize, Vec<f64>)> = Vec::new();
        for (_, n) in &ranked {
            let (recipe, at) = &seen[*n].0;
            // Two starts a recipe at most, and not on top of each other.
            let same = starts.iter().filter(|(r, _)| r == recipe).count();
            let close = starts
                .iter()
                .any(|(r, b)| r == recipe && at.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.15));
            if same < 2 && !close {
                starts.push((*recipe, at.clone()));
            }
            if starts.len() == STARTS {
                break;
            }
        }
        let each = starts.len().max(1) as u64;
        let begun = self.ledger.columns.load(Ordering::Relaxed);
        let left = self.budget.saturating_sub(begun);
        let mut fits: Vec<Fit> = starts
            .into_iter()
            .enumerate()
            .map(|(n, (recipe, at))| {
                let until = begun + left * (n as u64 + 1) / each;
                self.refine(recipe, at, until)
            })
            .collect();
        fits.sort_by(|a, b| a.miss.total_cmp(&b.miss).then(a.recipe.cmp(&b.recipe)));
        fits
    }

    fn learn_spread(&mut self, ask: &(usize, Vec<f64>)) {
        let seeds: Vec<i64> = FIT.iter().chain(&PICK).copied().collect();
        if let Some(Some(reads)) = self.reads(std::slice::from_ref(ask), &seeds).pop() {
            self.spread = self
                .probes
                .iter()
                .zip(&reads)
                .map(|(p, r)| p.sheet().spread(r))
                .collect();
        }
    }

    /// Steps from `at` to where the misses are least, reading no further
    /// than `until` columns.
    fn refine(&self, recipe: usize, at: Vec<f64>, until: u64) -> Fit {
        let r = &self.recipes[recipe];
        let home = r.start();
        let knobs = r.knobs.len();
        let done = || self.spent() || self.ledger.columns.load(Ordering::Relaxed) >= until;
        let ask = |at: &[f64]| (recipe, at.to_vec());
        let mut at = at;
        let mut span = vec![[0.0, 1.0]; knobs];
        let Some(Some(mut misses)) = self.score(&[ask(&at)]).pop() else {
            return Fit {
                recipe,
                at,
                miss: f64::INFINITY,
                span,
            };
        };
        let mut cost = self.cost(&misses, &at, &home);
        let mut reach = 0.12f64;
        let mut damp = 0.05f64;
        while !done() && reach > 0.012 && knobs > 0 {
            // One step each way in every number, far enough for a whole
            // one to change.
            let step: Vec<f64> = r
                .knobs
                .iter()
                .map(|k| match k.whole {
                    true => reach.max(1.01 / (k.hi - k.lo).max(1.0)),
                    false => reach,
                })
                .collect();
            let sides: Vec<Vec<f64>> = (0..knobs * 2)
                .map(|n| {
                    let mut to = at.clone();
                    let by = if n % 2 == 0 {
                        -step[n / 2]
                    } else {
                        step[n / 2]
                    };
                    to[n / 2] = (to[n / 2] + by).clamp(0.0, 1.0);
                    to
                })
                .collect();
            let asks: Vec<_> = sides.iter().map(|s| ask(s)).collect();
            let got = self.score(&asks);
            let slope: Vec<Vec<f64>> = (0..knobs)
                .map(|k| {
                    let (a, b) = (&got[k * 2], &got[k * 2 + 1]);
                    let (x, y) = (sides[k * 2][k], sides[k * 2 + 1][k]);
                    match (a, b) {
                        (Some(a), Some(b)) if y > x => {
                            a.iter().zip(b).map(|(a, b)| (b - a) / (y - x)).collect()
                        }
                        _ => vec![0.0; misses.len()],
                    }
                })
                .collect();
            let pull = HOME / knobs as f64;
            let normal = |damp: f64| -> Vec<Vec<f64>> {
                (0..knobs)
                    .map(|i| {
                        (0..knobs)
                            .map(|j| {
                                let sum: f64 =
                                    slope[i].iter().zip(&slope[j]).map(|(a, b)| a * b).sum();
                                if i == j {
                                    sum * (1.0 + damp) + pull + damp * 0.05
                                } else {
                                    sum
                                }
                            })
                            .collect()
                    })
                    .collect()
            };
            let back: Vec<f64> = (0..knobs)
                .map(|i| {
                    let sum: f64 = slope[i].iter().zip(&misses).map(|(a, m)| a * m).sum();
                    -(sum + pull * (at[i] - home[i]))
                })
                .collect();
            let mut tries: Vec<Vec<f64>> = [damp * 0.1, damp, damp * 10.0, damp * 100.0]
                .into_iter()
                .filter_map(|d| solve(normal(d), back.clone()))
                .map(|by| {
                    let most = by.iter().fold(0.0f64, |m, b| m.max(b.abs()));
                    let cut = (reach * 4.0 / most.max(1e-9)).min(1.0);
                    at.iter()
                        .zip(&by)
                        .map(|(a, b)| (a + b * cut).clamp(0.0, 1.0))
                        .collect()
                })
                .collect();
            tries.dedup();
            let asks: Vec<_> = tries.iter().map(|t| ask(t)).collect();
            let landed = self.score(&asks);
            let best = sides
                .iter()
                .chain(&tries)
                .zip(got.iter().chain(&landed))
                .enumerate()
                .filter_map(|(n, (to, m))| {
                    let m = m.as_ref()?;
                    Some((self.cost(m, to, &home), n, to, m))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            // How well the examples pin each number down where it stands.
            if let Some(sure) = invert(normal(0.0)) {
                for k in 0..knobs {
                    // Measures lean on each other and one stretch of land is
                    // one roll of the dice, so this is wider than a sum of
                    // squares alone would have it.
                    let by = SURE * sure[k][k].max(0.0).sqrt() * cost.sqrt().max(1.0);
                    span[k] = [(at[k] - by).max(0.0), (at[k] + by).min(1.0)];
                }
            }
            match best {
                Some((c, n, to, m)) if c < cost * 0.999 => {
                    let gain = (cost - c) / cost;
                    if n >= sides.len() {
                        damp = (damp * [0.1, 1.0, 10.0, 100.0][n - sides.len()]).clamp(1e-3, 10.0);
                    }
                    for k in 0..knobs {
                        let by = to[k] - at[k];
                        span[k] = span[k].map(|s| (s + by).clamp(0.0, 1.0));
                    }
                    at = to.clone();
                    misses = m.clone();
                    cost = c;
                    if gain < 0.04 {
                        reach *= 0.5;
                    }
                }
                _ => reach *= 0.5,
            }
        }
        let mut miss: f64 = misses.iter().map(|m| m * m).sum();
        // What the examples can't tell stays the way it was set.
        let mut loose: Vec<usize> = (0..knobs)
            .filter(|k| unsettled(span[*k]) && at[*k] != home[*k])
            .collect();
        loose.sort_by(|a, b| (span[*b][1] - span[*b][0]).total_cmp(&(span[*a][1] - span[*a][0])));
        for k in loose {
            let mut to = at.clone();
            to[k] = home[k];
            if let Some(Some(m)) = self.score(&[ask(&to)]).pop() {
                let m: f64 = m.iter().map(|m| m * m).sum();
                if m <= miss * 1.02 + 0.02 {
                    (at, miss) = (to, m);
                }
            }
        }
        Fit {
            recipe,
            miss,
            at,
            span,
        }
    }

    /// Puts finished fits in order on seeds the fitting never saw. Where a
    /// recipe stood before runs too, so a fit that only suited its own
    /// seeds doesn't replace it.
    pub fn pick(&self, fits: &mut Vec<Fit>) {
        for (n, recipe) in self.recipes.iter().enumerate() {
            let Some(fit) = fits.iter().find(|f| f.recipe == n) else {
                continue;
            };
            let at = recipe.start();
            let span = fit.span.iter().zip(&at);
            fits.push(Fit {
                recipe: n,
                miss: f64::INFINITY,
                span: span.map(|(s, a)| [s[0].min(*a), s[1].max(*a)]).collect(),
                at,
            });
        }
        let asks: Vec<_> = fits.iter().map(|f| (f.recipe, f.at.clone())).collect();
        for (fit, reads) in fits.iter_mut().zip(self.reads(&asks, &PICK)) {
            fit.miss = reads.map_or(f64::INFINITY, |r| {
                self.misses(&r).iter().map(|m| m * m).sum()
            });
        }
        fits.retain(|f| f.miss.is_finite());
        fits.sort_by(|a, b| a.miss.total_cmp(&b.miss).then(a.recipe.cmp(&b.recipe)));
    }

    /// The root mean square miss of one set of numbers against `probes` on
    /// `seeds`, and each part's, in seed-to-seed spreads: about 1 is as
    /// close as another seed of the same land would come.
    pub fn check(
        &self,
        fit: (usize, &[f64]),
        probes: &[Sight],
        seeds: &[i64],
    ) -> Option<(f64, Vec<(Part, f64)>)> {
        let ask = (fit.0, fit.1.to_vec());
        let reads = self
            .reads_of(std::slice::from_ref(&ask), seeds, probes)
            .pop()??;
        let (mut whole, mut parts) = (0.0, BTreeMap::new());
        for (p, r) in probes.iter().zip(&reads) {
            let sheet = p.sheet();
            let misses = sheet.misses(r, &sheet.spread(r));
            whole += misses.iter().map(|m| m * m).sum::<f64>() / probes.len() as f64;
            for (part, miss) in sheet.parts(&misses) {
                parts.entry(part).or_insert_with(Vec::new).push(miss * miss);
            }
        }
        let parts = parts
            .into_iter()
            .map(|(p, m)| (p, (m.iter().sum::<f64>() / m.len() as f64).sqrt()))
            .collect();
        Some((whole.sqrt(), parts))
    }

    /// Plain chance at the same cost: the best of evenly scattered numbers.
    #[cfg(test)]
    pub fn chance(&mut self) -> Option<Fit> {
        let first = (0, self.recipes.first()?.start());
        self.learn_spread(&first);
        let mut best: Option<Fit> = None;
        let mut k = 0;
        while !self.spent() {
            let asks: Vec<(usize, Vec<f64>)> = (0..16)
                .map(|n| {
                    let recipe = (k + n) % self.recipes.len();
                    let dims = self.recipes[recipe].knobs.len();
                    (recipe, scatter((k + n) / self.recipes.len(), dims))
                })
                .collect();
            k += 16;
            for ((recipe, at), misses) in asks.iter().zip(self.score(&asks)) {
                let Some(misses) = misses else { continue };
                let miss = misses.iter().map(|m| m * m).sum();
                if best.as_ref().is_none_or(|b| miss < b.miss) {
                    best = Some(Fit {
                        recipe: *recipe,
                        at: at.clone(),
                        miss,
                        span: Vec::new(),
                    });
                }
            }
        }
        best
    }
}

/// Whether the examples leave most of a number's range open.
pub fn unsettled(span: [f64; 2]) -> bool {
    span[1] - span[0] > 0.6
}

fn invert(m: Vec<Vec<f64>>) -> Option<Vec<Vec<f64>>> {
    let n = m.len();
    (0..n)
        .map(|k| {
            let mut unit = vec![0.0; n];
            unit[k] = 1.0;
            solve(m.clone(), unit)
        })
        .collect()
}

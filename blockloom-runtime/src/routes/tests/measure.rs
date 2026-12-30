//! How long routes take, over a town of real colliders. Ignored, since it is
//! only worth reading from an optimised build:
//! `cargo test --locked -p blockloom-runtime --lib --config 'profile.dev.opt-level=3' measure -- --ignored --nocapture`

use super::*;

const SIDE: i32 = 20;
const BLOCK: f32 = 10.0;

/// Something that repeats from run to run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }
    /// A place in some street.
    fn street(&mut self) -> [f32; 3] {
        let half = SIDE as f32 * BLOCK * 0.5;
        let along = self.roll((SIDE as u64) * BLOCK as u64) as f32 - half;
        let street = (self.roll(SIDE as u64 - 1) as f32 + 1.0) * BLOCK - half;
        if self.roll(2) == 0 {
            [along, 0.0, street]
        } else {
            [street, 0.0, along]
        }
    }
}

/// A town of square houses, `walkers` in its streets and `extra` boxes in a
/// yard nobody goes to.
fn town(walkers: usize, extra: usize, dice: &mut Dice) -> App {
    let half = SIDE as f32 * BLOCK * 0.5;
    let mut actors = vec![solid("floor", [-half, -1.0, -half], [half, 0.0, half])];
    for x in 0..SIDE {
        for z in 0..SIDE {
            let at = [x, z].map(|v| (v as f32 + 0.5) * BLOCK - half);
            actors.push(solid(
                &format!("house{x}_{z}"),
                [at[0] - 3.4, 0.0, at[1] - 3.4],
                [at[0] + 3.4, 5.0, at[1] + 3.4],
            ));
        }
    }
    for i in 0..extra {
        let at = [half + 20.0 + (i % 100) as f32 * 2.0, (i / 100) as f32 * 2.0];
        actors.push(solid(
            &format!("box{i}"),
            [at[0], 0.0, at[1]],
            [at[0] + 1.0, 1.0, at[1] + 1.0],
        ));
    }
    for i in 0..walkers {
        actors.push(finder(
            &format!("w{i}"),
            dice.street(),
            PathfinderSpec::default(),
        ));
    }
    world(actors)
}

fn percent(all: &mut [u64], at: f64) -> u64 {
    all.sort_unstable();
    let last = all.len().saturating_sub(1);
    all.get((last as f64 * at) as usize).copied().unwrap_or(0)
}

/// What the first three of each four take apiece to come to the fourth, as
/// fits all of them best.
fn fit(ticks: &[[f64; 4]]) -> [f64; 3] {
    let mut m = [[0.0; 4]; 3];
    for tick in ticks {
        for i in 0..3 {
            for j in 0..4 {
                m[i][j] += tick[i] * tick[j];
            }
        }
    }
    for i in 0..3 {
        for j in 0..3 {
            if i != j && m[i][i] != 0.0 {
                let by = m[j][i] / m[i][i];
                for k in 0..4 {
                    m[j][k] -= by * m[i][k];
                }
            }
        }
    }
    [0, 1, 2].map(|i| m[i][3] / m[i][i])
}

struct Case {
    name: &'static str,
    walkers: usize,
    extra: usize,
    shared: bool,
    /// Walls moved a tick, and how many ticks between.
    edits: (usize, usize),
}

#[test]
#[ignore = "a measurement"]
fn measure_a_town() {
    let case = |name, walkers, extra, shared, edits| Case {
        name,
        walkers,
        extra,
        shared,
        edits,
    };
    for case in [
        case("32 apart", 32, 0, false, (0, 1)),
        case("128 apart", 128, 0, false, (0, 1)),
        case("128 to one place", 128, 0, true, (0, 1)),
        case("32, a wall moved each half second", 32, 0, false, (1, 30)),
        case("32, a wall moved each tick", 32, 0, false, (1, 1)),
        case("32, twenty walls moved each tick", 32, 0, false, (20, 1)),
        case("32 and 5000 more boxes", 32, 5000, false, (0, 1)),
    ] {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
        let mut app = town(case.walkers, case.extra, &mut dice);
        for _ in 0..5 {
            app.update();
        }
        let one = dice.street();
        let ids: Vec<String> = (0..case.walkers).map(|i| format!("w{i}")).collect();
        let mut asked: BTreeMap<String, usize> = BTreeMap::new();
        let (mut whole, mut search, mut follow, mut waits) = (vec![], vec![], vec![], vec![]);
        let mut fits = Vec::new();
        for tick in 0..600usize {
            for id in &ids {
                let new = tick == 0
                    || !case.shared && state(id) == Progress::Arrived
                    || !case.shared && dice.roll(600) == 0;
                if new {
                    let to = if case.shared { one } else { dice.street() };
                    send(&mut app, id, [to[0], 0.5, to[2]]);
                    asked.insert(id.clone(), tick);
                }
            }
            if case.edits.0 > 0 && tick % case.edits.1 == 0 {
                for _ in 0..case.edits.0 {
                    let house = [dice.roll(SIDE as u64), dice.roll(SIDE as u64)];
                    let id = format!("house{}_{}", house[0], house[1]);
                    let mut to = at(&app, &id);
                    to.y = if to.y > 10.0 { 2.5 } else { 40.0 };
                    put(&mut app, &id, to.to_array());
                }
            }
            app.update();
            let work = app.world().resource::<Journeys>().work;
            whole.push(work.whole);
            search.push(work.micros);
            follow.push(work.followed);
            fits.push([work.tiles, work.places as u64, 1, work.micros].map(|v| v as f64));
            asked.retain(|id, since| {
                let planning = state(id) == Progress::Planning;
                if !planning {
                    waits.push((tick - *since) as u64);
                }
                planning
            });
        }
        println!("us beside a tile, a place, a tick: {:.2?}", fit(&fits));
        let journeys = app.world().resource::<Journeys>();
        let bytes: usize = journeys.floors.iter().map(|f| f.ground.bytes()).sum();
        println!(
            "{}: a tick {} / {} / {} us (p50 / p95 / p99), searching {} / {} / {}, colliders {} / {}, first answer after {} / {} ticks (p50 / p95), {} still planning, ground {:.1} MiB in {} tiles",
            case.name,
            percent(&mut whole, 0.5),
            percent(&mut whole, 0.95),
            percent(&mut whole, 0.99),
            percent(&mut search, 0.5),
            percent(&mut search, 0.95),
            percent(&mut search, 0.99),
            percent(&mut follow, 0.5),
            percent(&mut follow, 0.95),
            percent(&mut waits, 0.5),
            percent(&mut waits, 0.95),
            asked.len(),
            bytes as f64 / 1048576.0,
            journeys
                .floors
                .iter()
                .map(|f| f.ground.tiles())
                .sum::<usize>(),
        );
    }
}

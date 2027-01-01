//! How long a step takes among many solids, and how far long journeys drift:
//! `cargo run --release -p blockloom-curved --example numbers`.

use blockloom_curved::volume::{Body, Other, Pose, Shape, V3, Volume, World, about};
use std::time::Instant;

struct Dice(u64);

impl Dice {
    fn within(&mut self, lo: f64, hi: f64) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        lo + (hi - lo) * ((self.0 >> 11) as f64 / (1u64 << 53) as f64)
    }

    fn way(&mut self) -> V3 {
        loop {
            let v = [0; 3].map(|_| self.within(-1.0, 1.0));
            let n = v.iter().map(|c| c * c).sum::<f64>().sqrt();
            if (0.1..1.0).contains(&n) {
                return v.map(|c| c / n);
            }
        }
    }
}

const MIDDLE: [f64; 4] = [0.0, 0.0, 0.0, 1.0];

/// A swimmer 70 cm wide at 9 m/s, 60 steps a second, turning about a clutter
/// that is as thick as an observatory's.
fn steps(name: &str, space: Volume, count: usize) {
    let mut dice = Dice(11);
    let mut world = World::new(space);
    for _ in 0..count {
        let far = 18.0 * dice.within(0.0, 1.0).cbrt();
        let at = space.go(dice.way().map(|v| v * far));
        let turn = about(dice.way(), dice.within(0.0, 3.0));
        let half = [0; 3].map(|_| dice.within(0.1, 0.6));
        let pose = space.times(&at, &Pose::turned(turn));
        world.others.push(Other::still(Shape::block(half), pose));
    }
    let body = Body {
        shape: Shape::ball(0.35),
        clear: 0.01,
    };
    let (mut at, mut way) = (Pose::MIDDLE, dice.way());
    let (mut worst, mut all) = (0.0f64, 0.0);
    let steps = 2400;
    for i in 0..steps {
        if i % 40 == 0 {
            way = dice.way();
        }
        if space.distance(at.at(), MIDDLE) > 17.0 {
            way = space.way(&at, MIDDLE).along.map(|v| v / 17.0);
        }
        let began = Instant::now();
        at = world
            .go(&body, &at, way.map(|v| v * 9.0 / 60.0), &|_| false)
            .pose;
        let took = began.elapsed().as_secs_f64() * 1e3;
        worst = worst.max(took);
        all += took;
    }
    let mean = all / f64::from(steps);
    println!("{name}, {count} solids: {mean:.3} ms a step, {worst:.3} ms at worst");
}

fn journeys(name: &str, space: Volume) {
    let mut dice = Dice(3);
    let (mut at, mut worst) = (Pose::MIDDLE, 0.0f64);
    for _ in 0..216_000 {
        let out = space.distance(at.at(), MIDDLE);
        let way = if out > 20.0 {
            space.way(&at, MIDDLE).along.map(|v| v / out)
        } else {
            dice.way()
        };
        at = space.tidy(&space.travel(&at, way.map(|v| v * 0.15)));
        worst = worst.max(space.drift(&at));
    }
    println!("{name}: an hour of steps drifts {worst:.1e} off the space");
    let whole = space.travel(&Pose::MIDDLE, [12.0, 16.0, 0.0]);
    let pieces = (0..20_000).fold(Pose::MIDDLE, |at, _| {
        space.tidy(&space.travel(&at, [12.0 / 20_000.0, 16.0 / 20_000.0, 0.0]))
    });
    let apart = space.distance(whole.at(), pieces.at());
    println!("{name}: 20 m in 20000 steps ends {apart:.1e} m from the same in one");
}

fn main() {
    for (name, space) in [
        ("flat", Volume::flat()),
        ("spherical, 12 m", Volume::sphere(12.0)),
        ("hyperbolic, 12 m", Volume::hyperbolic(12.0)),
    ] {
        for count in [100, 300, 1000, 3000] {
            steps(name, space, count);
        }
        journeys(name, space);
    }
}

//! Replays the third-person sample's walk through today's foot IK, a
//! phase-gated follower and support-local locks, on the bundled human's
//! own foot curves. Same ticks and ground for each, so the comparison shows
//! whether timing, foot placement or the body is behind a slide.
//! `cargo test -p blockloom-core --test foot_plant_replay -- --nocapture`
//! prints the table.

use blockloom_core::animation::{AnimationSpec, LOCOMOTION};
use blockloom_core::foot_plant::{
    ClipTrace, FootInput, FootPlanter, GroundHit, PlantMode, PlantSettings, Release, StanceBand,
    Support, find_stance, stance_direction, stance_speed, trace_bone,
};
use blockloom_core::human;
use glam::{Affine3A, Quat, Vec3};

const DT: f32 = 1.0 / 60.0;
const TICKS: usize = 600;
const FOOT_HEIGHT: f32 = 0.05;
const STEP: f32 = 0.15;
/// The default motor's walk and sprint speeds, acceleration and braking.
const WALK: f32 = 5.0;
const SPRINT: f32 = 8.0;
const ACCEL: f32 = 50.0;
const BRAKE: f32 = 60.0;
const JUMP_SPEED: f32 = 4.85;
const GRAVITY: f32 = 9.81;
const TURN: f32 = 720.0;

struct Clip {
    name: String,
    duration: f32,
    feet: [ClipTrace; 2],
    bands: [StanceBand; 2],
    /// Body speed at which this clip's planted foot keeps up, at 1x.
    speed: f32,
}

struct Rig {
    clips: Vec<Clip>,
    /// Model-space direction the body walks.
    forward: Vec3,
    /// Height of the model origin above the ground with an ankle planted.
    stand: f32,
}

fn rig() -> &'static Rig {
    static RIG: std::sync::OnceLock<Rig> = std::sync::OnceLock::new();
    RIG.get_or_init(|| {
        let clips: Vec<Clip> = ["Idle", "Walk", "Run"]
            .iter()
            .map(|&name| {
                let feet = human::FEET.map(|bone| trace_bone(human::GLB, name, bone, 240).unwrap());
                let bands = [0, 1].map(|i| find_stance(&feet[i], Vec3::Y, 0.035).unwrap());
                let speed = (stance_speed(&feet[0], bands[0], Vec3::Y)
                    + stance_speed(&feet[1], bands[1], Vec3::Y))
                    / 2.0;
                Clip {
                    name: name.to_string(),
                    duration: feet[0].duration,
                    feet,
                    bands,
                    speed,
                }
            })
            .collect();
        let walk = &clips[1];
        let forward = -stance_direction(&walk.feet[0], walk.bands[0], Vec3::Y);
        let low = walk.feet[0]
            .samples
            .iter()
            .map(|p| p.y)
            .fold(f32::INFINITY, f32::min);
        Rig {
            forward,
            stand: FOOT_HEIGHT - low,
            clips,
        }
    })
}

fn locomotion(cadence: Cadence) -> AnimationSpec {
    let mut spec = AnimationSpec::default();
    spec.add_model_clips(&human::clips());
    spec.add_locomotion(WALK, SPRINT);
    if cadence == Cadence::Matched {
        spec.measure_strides(human::GLB, &human::FEET).unwrap();
    }
    spec
}

fn space(spec: &AnimationSpec) -> &blockloom_core::animation::BlendSpace {
    spec.find_state(LOCOMOTION)
        .and_then(|s| s.blend.as_ref())
        .unwrap()
}

/// Each clip's blend weight at `speed`, the way the sample's state reads it.
fn weights(spec: &AnimationSpec, speed: f32) -> Vec<(usize, f32)> {
    let space = spec
        .find_state(LOCOMOTION)
        .and_then(|s| s.blend.as_ref())
        .unwrap();
    space
        .weights(speed, 0.0)
        .into_iter()
        .map(|(i, w)| {
            let clip = &space.points[i].clip;
            (rig().clips.iter().position(|c| &c.name == clip).unwrap(), w)
        })
        .collect()
}

/// How the clips advance.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Cadence {
    /// Today: Idle shares the cycle and playback stays at 1x.
    Today,
    /// The sample's measured strides: steps keep pace with the ground and
    /// Idle runs on its own clock, as the runtime plays them.
    Matched,
}

#[derive(Clone, Copy)]
struct Lift {
    /// Rest bounds on x and z, and the deck's height.
    min: [f32; 2],
    max: [f32; 2],
    top: f32,
    velocity: Vec3,
}

#[derive(Clone, Copy, Default)]
struct Ground {
    /// The floor is `STEP` higher from this z on.
    step_at: Option<f32>,
    lift: Option<Lift>,
}

impl Ground {
    fn lift_offset(&self, tick: usize) -> Vec3 {
        self.lift
            .map_or(Vec3::ZERO, |l| l.velocity * (tick as f32 * DT))
    }

    fn support(&self, id: u64, tick: usize) -> Option<Affine3A> {
        match id {
            0 => Some(Affine3A::IDENTITY),
            1 => Some(Affine3A::from_translation(self.lift_offset(tick))),
            _ => None,
        }
    }

    /// The ground's height and support under `p`.
    fn under(&self, p: Vec3, tick: usize) -> (f32, Support) {
        if let Some(lift) = self.lift {
            let o = self.lift_offset(tick);
            let (x, z) = (p.x - o.x, p.z - o.z);
            if x >= lift.min[0] && x <= lift.max[0] && z >= lift.min[1] && z <= lift.max[1] {
                let support = Support {
                    id: 1,
                    transform: Affine3A::from_translation(o),
                };
                return (lift.top + o.y, support);
            }
        }
        let floor = match self.step_at {
            Some(at) if p.z >= at => STEP,
            _ => 0.0,
        };
        (floor, Support::WORLD)
    }

    /// A ray down from above the ankle, as `ik3d` casts it.
    fn ray(&self, ankle: Vec3, reach: f32, tick: usize) -> Option<GroundHit> {
        let (height, support) = self.under(ankle, tick);
        (height <= ankle.y + reach && height >= ankle.y - reach - FOOT_HEIGHT).then(|| GroundHit {
            point: Vec3::new(ankle.x, height, ankle.z),
            normal: Vec3::Y,
            support,
        })
    }
}

struct Scenario {
    name: &'static str,
    cadence: Cadence,
    ground: Ground,
    start: Vec3,
    /// Wanted speed along +z (negative walks back) and whether to jump.
    drive: fn(usize) -> (f32, bool),
}

#[derive(Debug, Default, Clone, PartialEq)]
struct Stats {
    stance_ticks: usize,
    reachable: usize,
    held: usize,
    drifts: Vec<f32>,
    /// How far the target sits from the animated ankle: what the leg absorbs.
    stretch: Vec<f32>,
    segments: usize,
    missed: usize,
    flight_holds: usize,
    swing_pulls: usize,
    reach_releases: usize,
    render_frames: usize,
}

impl Stats {
    fn p95(&self) -> f32 {
        p95(&self.drifts)
    }

    fn stretch(&self) -> f32 {
        p95(&self.stretch)
    }

    fn mean(&self) -> f32 {
        self.drifts.iter().sum::<f32>() / self.drifts.len().max(1) as f32
    }

    fn held_share(&self) -> f32 {
        self.held as f32 / self.reachable.max(1) as f32
    }
}

fn p95(values: &[f32]) -> f32 {
    let mut d = values.to_vec();
    if d.is_empty() {
        return 0.0;
    }
    d.sort_by(f32::total_cmp);
    d[((d.len() as f32 * 0.95) as usize).min(d.len() - 1)]
}

const HELD: f32 = 0.02;

fn replay(scenario: &Scenario, mode: PlantMode, render_hz: f32) -> Stats {
    let rig = rig();
    let spec = locomotion(scenario.cadence);
    let space = space(&spec);
    let mut clock = 0.0f32;
    let settings = PlantSettings {
        mode,
        foot_height: FOOT_HEIGHT,
        ..Default::default()
    };
    let reach = 0.4;
    let ground = scenario.ground;
    let mut planter = FootPlanter::new(2);
    let mut stats = Stats::default();
    let mut body = scenario.start;
    let mut speed = 0.0f32;
    // Yaw from +z, turning toward the way the body moves.
    let mut yaw = 0.0f32;
    let mut plants: [Option<(u64, Vec3)>; 2] = [None, None];
    let (mut grounded, mut rise) = (true, 0.0f32);
    let mut phase = 0.0f32;
    // Per foot: the stance segment's support, entry point and its ticks.
    let mut segment: [Option<(u64, Vec3, usize, usize)>; 2] = [None, None];
    let mut last_support = ground.under(body, 0).1;
    let mut render_clock = 0.0f32;
    let mut previous: Option<[Vec3; 2]> = None;
    for tick in 0..TICKS {
        let (wanted, jump) = (scenario.drive)(tick);

        // The body: accelerate, ride the support a tick late, snap or fall.
        let rate = if wanted.abs() > speed.abs() || wanted.signum() != speed.signum() {
            ACCEL
        } else {
            BRAKE
        };
        speed += (wanted - speed).clamp(-rate * DT, rate * DT);
        if speed.abs() > 0.05 {
            let want = if speed > 0.0 { 0.0 } else { 180.0f32 };
            let max = TURN * DT;
            yaw += (want - yaw).clamp(-max, max);
        }
        let (_, support_now) = ground.under(body, tick);
        if grounded && last_support.id == support_now.id && support_now.id != 0 && tick >= 2 {
            // One tick late, as kinematic carry reads last step's delta.
            let before = ground.support(support_now.id, tick - 2).unwrap();
            let after = ground.support(support_now.id, tick - 1).unwrap();
            body += Vec3::from(after.translation - before.translation);
        }
        last_support = support_now;
        body.z += speed * DT;
        if grounded && jump {
            grounded = false;
            rise = JUMP_SPEED;
        }
        let floor = ground.under(body, tick).0 + rig.stand;
        if grounded {
            body.y = floor;
        } else {
            rise -= GRAVITY * DT;
            body.y += rise * DT;
            if body.y <= floor && rise < 0.0 {
                body.y = floor;
                grounded = true;
                phase = 0.0;
            }
        }

        // The animation: blend weights and one shared phase; under matched
        // cadence Idle reads its own clock instead.
        let blend = weights(&spec, speed.abs());
        let own = |i: usize| scenario.cadence == Cadence::Matched && rig.clips[i].name == "Idle";
        let cycle = match scenario.cadence {
            Cadence::Today => blend.iter().map(|&(i, w)| rig.clips[i].duration * w).sum(),
            Cadence::Matched => {
                let mixed = space.weights(speed.abs(), 0.0);
                space.cycle(&mixed, speed.abs(), |name| {
                    rig.clips
                        .iter()
                        .find(|c| c.name == name)
                        .map_or(0.0, |c| c.duration)
                })
            }
        };
        if grounded && cycle > 1e-4 {
            phase = (phase + DT / cycle).rem_euclid(1.0);
        }
        clock += DT;
        let sync = (scenario.cadence == Cadence::Matched)
            .then(|| space.sync(&space.weights(speed.abs(), 0.0)))
            .flatten();
        let at = |i: usize| {
            if own(i) {
                (clock / rig.clips[i].duration).rem_euclid(1.0)
            } else {
                sync.as_ref()
                    .and_then(|sync| sync.local(&rig.clips[i].name, phase))
                    .map_or(phase, |local| local.rem_euclid(1.0))
            }
        };
        let turn =
            Quat::from_rotation_y(yaw.to_radians()) * Quat::from_rotation_arc(rig.forward, Vec3::Z);
        let inputs: Vec<FootInput> = (0..2)
            .map(|f| {
                let local: Vec3 = blend
                    .iter()
                    .map(|&(i, w)| rig.clips[i].feet[f].at(at(i)) * w)
                    .sum();
                // Stepping clips decide stance; Idle alone stands.
                let stepping: f32 = blend.iter().filter(|&&(i, _)| !own(i)).map(|b| b.1).sum();
                let vote: f32 = blend
                    .iter()
                    .filter(|&&(i, _)| stepping <= 1e-4 || !own(i))
                    .filter(|&&(i, _)| rig.clips[i].bands[f].contains(at(i)))
                    .map(|b| b.1)
                    .sum::<f32>()
                    / if stepping > 1e-4 { stepping } else { 1.0 };
                let animated = body + turn * local;
                FootInput {
                    animated,
                    in_stance: vote >= 0.5 && grounded,
                    ground: ground.ray(animated, reach, tick),
                }
            })
            .collect();
        let supports = |id: u64| ground.support(id, tick);
        let out = planter.tick(&settings, DT, body, Vec3::Y, grounded, &inputs, &supports);

        // Render frames only read the last two ticks.
        if let Some(prev) = previous {
            render_clock += DT;
            while render_clock >= 1.0 / render_hz {
                render_clock -= 1.0 / render_hz;
                let alpha = 1.0 - render_clock * render_hz;
                let _drawn = [
                    prev[0].lerp(out[0].target, alpha),
                    prev[1].lerp(out[1].target, alpha),
                ];
                stats.render_frames += 1;
            }
        }
        previous = Some([out[0].target, out[1].target]);

        for f in 0..2 {
            let input = &inputs[f];
            if !grounded && out[f].planted {
                stats.flight_holds += 1;
            }
            if grounded && !input.in_stance && out[f].target.distance(input.animated) > 0.01 {
                stats.swing_pulls += 1;
            }
            let hit = input.ground.filter(|_| input.in_stance);
            let same = |seg: &Option<(u64, Vec3, usize, usize)>| matches!((seg, hit), (Some(s), Some(h)) if s.0 == h.support.id);
            // A fresh plant after a slip is a new step.
            let plant = planter.plant(f);
            let replanted = plant.is_some() && plant != plants[f];
            plants[f] = plant;
            if replanted || !same(&segment[f]) {
                if let Some((_, _, ticks, held)) = segment[f].take()
                    && ticks >= 6
                {
                    stats.segments += 1;
                    if (held as f32) < ticks as f32 * 0.5 {
                        stats.missed += 1;
                    }
                }
                if let Some(h) = hit {
                    let local = h
                        .support
                        .transform
                        .inverse()
                        .transform_point3(out[f].target);
                    segment[f] = Some((h.support.id, local, 0, 0));
                }
            }
            if let Some((id, entry, ticks, held)) = segment[f].as_mut() {
                let frame = ground.support(*id, tick).unwrap();
                let drift = frame
                    .inverse()
                    .transform_point3(out[f].target)
                    .distance(*entry);
                let reachable =
                    frame.transform_point3(*entry).distance(input.animated) <= settings.max_slip;
                stats.stance_ticks += 1;
                stats.drifts.push(drift);
                stats.stretch.push(out[f].target.distance(input.animated));
                *ticks += 1;
                if reachable {
                    stats.reachable += 1;
                    if drift <= HELD {
                        stats.held += 1;
                        *held += 1;
                    }
                }
            }
        }
        stats.reach_releases += planter
            .take_releases()
            .iter()
            .filter(|r| r.1 == Release::Reach)
            .count();
    }
    stats
}

fn walk_at(speed: f32) -> fn(usize) -> (f32, bool) {
    match speed {
        s if s == WALK => |_| (WALK, false),
        _ => |_| (2.5, false),
    }
}

fn scenarios() -> Vec<Scenario> {
    let lift = |velocity: Vec3| Ground {
        step_at: None,
        lift: Some(Lift {
            min: [-1.5, -1.5],
            max: [1.5, 1.5],
            top: 0.0,
            velocity,
        }),
    };
    vec![
        Scenario {
            name: "flat walk 5 m/s, today",
            cadence: Cadence::Today,
            ground: Ground::default(),
            start: Vec3::ZERO,
            drive: walk_at(WALK),
        },
        Scenario {
            name: "slow walk 2.5 m/s, today",
            cadence: Cadence::Today,
            ground: Ground::default(),
            start: Vec3::ZERO,
            drive: walk_at(2.5),
        },
        Scenario {
            name: "slow walk 2.5 m/s, matched",
            cadence: Cadence::Matched,
            ground: Ground::default(),
            start: Vec3::ZERO,
            drive: walk_at(2.5),
        },
        Scenario {
            name: "walk and run mixed 3.5, matched",
            cadence: Cadence::Matched,
            ground: Ground::default(),
            start: Vec3::ZERO,
            drive: |_| (3.5, false),
        },
        Scenario {
            name: "sprint 8 m/s, matched",
            cadence: Cadence::Matched,
            ground: Ground::default(),
            start: Vec3::ZERO,
            drive: |_| (SPRINT, false),
        },
        Scenario {
            name: "15 cm step, matched",
            cadence: Cadence::Matched,
            ground: Ground {
                step_at: Some(4.0),
                lift: None,
            },
            start: Vec3::ZERO,
            drive: walk_at(2.5),
        },
        Scenario {
            name: "stop and reverse, matched",
            cadence: Cadence::Matched,
            ground: Ground::default(),
            start: Vec3::ZERO,
            drive: |t| match t {
                0..200 => (2.5, false),
                200..350 => (0.0, false),
                _ => (-2.5, false),
            },
        },
        Scenario {
            name: "standing on a rising lift",
            cadence: Cadence::Matched,
            ground: lift(Vec3::new(0.0, 1.0, 0.0)),
            start: Vec3::ZERO,
            drive: |_| (0.0, false),
        },
        Scenario {
            name: "standing on a sliding lift",
            cadence: Cadence::Matched,
            ground: lift(Vec3::new(1.5, 0.0, 0.0)),
            start: Vec3::ZERO,
            drive: |_| (0.0, false),
        },
        Scenario {
            name: "jump and land, matched",
            cadence: Cadence::Matched,
            ground: Ground::default(),
            start: Vec3::ZERO,
            drive: |t| (2.5, t == 200),
        },
    ]
}

const MODES: [PlantMode; 3] = [PlantMode::Follow, PlantMode::PhaseGated, PlantMode::Locked];

#[test]
fn the_human_clips_plant_each_foot_for_part_of_the_cycle() {
    let rig = rig();
    // Run has a flight phase, so each foot is down for less of it.
    for (clip, range) in rig.clips[1..].iter().zip([0.3..0.6, 0.12..0.45]) {
        for band in clip.bands {
            assert!(
                range.contains(&band.length()),
                "{} stance {band:?}",
                clip.name
            );
        }
    }
    assert_eq!(
        rig.clips[0].bands[0],
        StanceBand::ALWAYS,
        "Idle stands on both feet"
    );
    // The clip's planted foot keeps up with about 1.7 m/s of travel, a
    // third of the default 5 m/s walk: most of the slide is cadence.
    let walk = rig.clips[1].speed;
    let run = rig.clips[2].speed;
    println!("stance speed: Walk {walk:.2} m/s, Run {run:.2} m/s");
    assert!((1.5..2.0).contains(&walk), "walk {walk}");
    assert!(walk < WALK * 0.5);
    assert!((4.5..7.0).contains(&run), "run {run}");
}

#[test]
fn idle_stretches_the_step_cycle_at_half_walk_speed() {
    let spec = locomotion(Cadence::Today);
    let w = weights(&spec, WALK / 2.0);
    let cycle: f32 = w.iter().map(|&(i, w)| rig().clips[i].duration * w).sum();
    // 50% of a 10 s Idle and 50% of a 1 s Walk.
    assert!((cycle - 5.5).abs() < 0.05, "cycle {cycle}");
}

#[test]
fn replaying_the_sample_compares_today_with_gated_and_locked_feet() {
    let mut failures = Vec::new();
    let mut table = String::from(
        "\nscenario                        mode        held  p95 cm  mean cm  stretch  missed  swing  flight  slips\n",
    );
    for scenario in scenarios() {
        let runs: Vec<Stats> = MODES.iter().map(|&m| replay(&scenario, m, 60.0)).collect();
        for (mode, s) in MODES.iter().zip(&runs) {
            table += &format!(
                "{:<31} {:<10} {:>4.0}%  {:>6.1}  {:>7.1}  {:>7.1}  {:>3}/{:<3} {:>5}  {:>6}  {:>5}\n",
                scenario.name,
                format!("{mode:?}"),
                s.held_share() * 100.0,
                s.p95() * 100.0,
                s.mean() * 100.0,
                s.stretch() * 100.0,
                s.missed,
                s.segments,
                s.swing_pulls,
                s.flight_holds,
                s.reach_releases,
            );
        }
        let [follow, gated, locked] = [&runs[0], &runs[1], &runs[2]];
        let mut check = |ok: bool, what: String| {
            if !ok {
                failures.push(format!("{}: {what}", scenario.name));
            }
        };
        // Never hold a foot in the air; gating only eases out of a plant.
        check(
            locked.flight_holds == 0,
            format!("{} flight holds", locked.flight_holds),
        );
        check(
            gated.swing_pulls * 2 <= follow.swing_pulls.max(1),
            format!(
                "gated pulls {} of {}",
                gated.swing_pulls, follow.swing_pulls
            ),
        );
        if scenario.cadence == Cadence::Matched {
            check(
                locked.held_share() >= 0.95,
                format!("held {}", locked.held_share()),
            );
            check(locked.p95() < 0.02, format!("p95 {}", locked.p95()));
            check(
                locked.stretch() < 0.1,
                format!("stretch {}", locked.stretch()),
            );
            if follow.p95() >= 0.02 {
                check(
                    locked.mean() <= follow.mean() * 0.5,
                    format!("mean {} against {}", locked.mean(), follow.mean()),
                );
            }
        }
    }
    println!("{table}");
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn render_rate_never_changes_the_contact_state() {
    for scenario in scenarios() {
        let runs: Vec<Stats> = [30.0, 60.0, 120.0]
            .iter()
            .map(|&hz| replay(&scenario, PlantMode::Locked, hz))
            .collect();
        let strip = |s: &Stats| Stats {
            render_frames: 0,
            ..s.clone()
        };
        assert_eq!(strip(&runs[0]), strip(&runs[1]), "{}", scenario.name);
        assert_eq!(strip(&runs[1]), strip(&runs[2]), "{}", scenario.name);
        assert!(runs[2].render_frames > runs[0].render_frames * 3);
    }
}

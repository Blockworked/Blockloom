//! Scenes that fill curved space, moved about in the way a player does it:
//! by what is steered each step, never by putting anything anywhere.

use super::check::scene_problems;
use super::free::{Footing, MoverSpec, PropSpec};
use super::kernel::volume::{Pose, V3, Volume, about, angle, chain};
use super::motion::{Saved, Steer};
use super::space::SpaceWorld;
use super::{Curve, Fills, Geometry};
use crate::components::ActorComponent;
use crate::physics::query::{QueryFilter, QueryRequest, QueryService, QueryShape};
use crate::physics::spec::ColliderSpec;
use crate::physics::{PhysicsPlan, PhysicsSettings};
use crate::project::{Actor, Project};
use crate::scene::{Mode, Visual};
use std::collections::BTreeMap;
use std::f64::consts::PI;

const BENT: [Curve; 2] = [Curve::Spherical, Curve::Hyperbolic];

fn geometry(curve: Curve) -> Geometry {
    Geometry {
        curve,
        fills: Fills::Space,
        radius: 12.0,
        edge: 36.0,
        ..Geometry::default()
    }
}

fn actor(name: &str, visual: Visual, at: [f32; 3]) -> Actor {
    let mut actor = Actor::new(name, visual);
    actor.id = name.to_lowercase();
    actor.components.placement_mut().position = at;
    actor
}

fn block(name: &str, size: [f32; 3], at: [f32; 3]) -> Actor {
    let color = "#808080".to_string();
    let mut actor = actor(name, Visual::Cuboid { color, size }, at);
    actor.components.insert(ActorComponent::Collider {
        collider: ColliderSpec::from_look(),
    });
    actor
}

fn me(at: [f32; 3], spec: MoverSpec) -> Actor {
    let mut actor = Actor::new(
        "Me",
        Visual::Sphere {
            color: "#4C97FF".into(),
            radius: spec.radius,
        },
    );
    actor.id = "me".into();
    actor.components.placement_mut().position = at;
    actor
        .components
        .insert(ActorComponent::SpaceMover { mover: spec });
    actor
}

fn prop(name: &str, size: [f32; 3], at: [f32; 3], spec: PropSpec) -> Actor {
    let mut actor = block(name, size, at);
    actor
        .components
        .insert(ActorComponent::SpaceProp { prop: spec });
    actor
}

fn world(geometry: Geometry, actors: Vec<Actor>) -> SpaceWorld {
    let settings = PhysicsSettings::default();
    let plan = PhysicsPlan::build(&actors, Mode::ThreeD, &settings);
    SpaceWorld::new(&geometry, &actors, &plan, &settings.layers)
}

/// Keeps one straight way at full speed in its own directions, for as long as
/// it takes, then comes to rest.
struct Pilot {
    world: SpaceWorld,
}

impl Pilot {
    fn step(&mut self, steer: Steer) {
        self.world.begin();
        self.world.glide();
        let all = BTreeMap::from([("me".to_string(), steer)]);
        self.world.step(&all);
    }

    fn pose(&self) -> Pose {
        self.world.movers()["me"].pose
    }

    fn speed(&self) -> f64 {
        let v = self.world.movers()["me"].velocity;
        (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
    }

    /// Goes `far` metres one way and stops.
    fn leg(&mut self, way: V3, far: f64) {
        let from = self.world.movers()["me"].gone;
        // What it still rolls once nothing is asked.
        let keep = (-f64::from(self.world.movers()["me"].spec.grip) / 60.0).exp();
        let roll = keep / (1.0 - keep) / 60.0;
        for _ in 0..4000 {
            let left = far - (self.world.movers()["me"].gone - from) - self.speed() * roll;
            if left < 1e-5 {
                break;
            }
            let hard = (left * 1.5).clamp(1e-4, 1.0);
            let wish = way.map(|v| v * hard);
            self.step(Steer {
                wish,
                ..Steer::default()
            });
        }
        self.rest();
    }

    fn rest(&mut self) {
        for _ in 0..600 {
            if self.speed() < 1e-7 {
                return;
            }
            self.step(Steer::default());
        }
        panic!("it never stopped: {}", self.speed());
    }

    /// Straight back to a place, steering by where that is.
    fn home(&mut self, to: &Pose) {
        for _ in 0..8 {
            let way = self.world.space().way(&self.pose(), to.at());
            if way.distance < 1e-4 {
                return;
            }
            let ahead = way.along.map(|v| v / way.distance);
            self.leg(ahead, way.distance);
        }
    }

    fn look(&mut self, right: f64, up: f64, roll: f64) {
        for _ in 0..30 {
            self.step(Steer {
                look: [right / 30.0, up / 30.0],
                roll,
                ..Steer::default()
            });
        }
    }
}

fn unit(v: V3) -> V3 {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|c| c / n)
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// How long the third side of a triangle is, by the law of cosines alone.
fn third(k: f64, radius: f64, a: f64, b: f64, between: f64) -> f64 {
    let (a, b) = (a / radius, b / radius);
    radius
        * if k < 0.0 {
            (a.cosh() * b.cosh() - a.sinh() * b.sinh() * between.cos()).acosh()
        } else if k > 0.0 {
            (a.cos() * b.cos() + a.sin() * b.sin() * between.cos()).acos()
        } else {
            (a * a + b * b - 2.0 * a * b * between.cos()).sqrt()
        }
}

/// The turn a triangle of these sides makes, from its sides alone
/// (L'Huilier's formula and the hyperbolic one like it).
fn turn_round(k: f64, radius: f64, sides: [f64; 3]) -> f64 {
    let [a, b, c] = sides.map(|s| s / radius);
    let s = (a + b + c) / 2.0;
    let t = |x: f64| {
        if k < 0.0 {
            (x / 2.0).tanh()
        } else {
            (x / 2.0).tan()
        }
    };
    if k == 0.0 {
        return 0.0;
    }
    4.0 * (t(s) * t(s - a) * t(s - b) * t(s - c))
        .max(0.0)
        .sqrt()
        .atan()
        * k
}

/// Planes to go round in: the three flat ones, a tilted one and odd ones.
fn planes() -> Vec<(V3, V3)> {
    vec![
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        (unit([1.0, 1.0, 0.3]), unit([-1.0, 1.0, 0.0])),
        (unit([0.2, -0.7, 1.0]), unit([1.0, 0.2, -0.06])),
    ]
}

#[test]
fn flying_round_a_triangle_in_any_plane_turns_what_is_carried_as_its_sides_say() {
    for curve in [Curve::Flat, Curve::Spherical, Curve::Hyperbolic] {
        let k = geometry(curve).volume().sign();
        for (u, v) in planes() {
            let v = {
                // Square to u.
                let d = u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
                unit([v[0] - u[0] * d, v[1] - u[1] * d, v[2] - u[2] * d])
            };
            let mut fly = Pilot {
                world: world(
                    geometry(curve),
                    vec![
                        me([0.5, -0.4, 1.0], MoverSpec::default()),
                        prop(
                            "Needle",
                            [0.1, 0.1, 0.6],
                            [0.5, -0.4, -0.6],
                            PropSpec::default(),
                        ),
                    ],
                ),
            };
            assert_eq!(fly.world.grab("me").unwrap().as_deref(), Some("needle"));
            fly.step(Steer::default());
            let start = fly.pose();
            let needle = *fly.world.pose("needle").unwrap();
            fly.leg(u, 7.0);
            let one = fly.pose();
            fly.leg(v, 6.0);
            let two = fly.pose();
            fly.home(&start);
            let end = fly.pose();
            let space = *fly.world.space();
            assert!(space.distance(start.at(), end.at()) < 1e-3);
            let a = space.distance(start.at(), one.at());
            let b = space.distance(one.at(), two.at());
            // It turned a right angle at the second corner.
            let c = third(k, 12.0, a, b, PI / 2.0);
            assert!(
                (space.distance(two.at(), start.at()) - c).abs() < 1e-3,
                "{curve:?}"
            );
            let expected = turn_round(k, 12.0, [a, b, c]);
            let turn = space.turn_between(&start, &end).unwrap();
            assert!(
                (angle(turn) - expected.abs()).abs() < 2e-4,
                "{curve:?} {u:?}: {} for {expected}",
                angle(turn)
            );
            if k != 0.0 {
                // About the plane's own normal, the other way in the other space.
                let n = cross(u, v);
                let s = (turn[0] * n[0] + turn[1] * n[1] + turn[2] * n[2]).signum();
                assert_eq!(s, k, "{curve:?} {u:?}");
                let along = (turn[0] * n[0] + turn[1] * n[1] + turn[2] * n[2]).abs();
                assert!((along - (angle(turn) / 2.0).sin()).abs() < 1e-4);
            }
            // What is carried turned with it, and nothing else turned it.
            let now = *fly.world.pose("needle").unwrap();
            let held = space.turn_between(&needle, &now).unwrap();
            let wanted = space.times(&space.times(&end, &space.back(&start)), &needle);
            let apart = space.turn_between(&wanted, &now).unwrap();
            assert!(angle(apart) < 1e-4, "{}", angle(apart));
            if k != 0.0 {
                assert!(angle(held) > 0.1);
            }
        }
    }
}

#[test]
fn two_loops_in_other_orders_leave_the_instrument_otherwise() {
    for curve in BENT {
        let fly = |first: bool| {
            let mut fly = Pilot {
                world: world(
                    geometry(curve),
                    vec![
                        me([0.0; 3], MoverSpec::default()),
                        prop(
                            "Needle",
                            [0.1, 0.1, 0.6],
                            [0.0, 0.0, -1.6],
                            PropSpec::default(),
                        ),
                    ],
                ),
            };
            fly.world.grab("me").unwrap();
            fly.step(Steer::default());
            let start = fly.pose();
            let flat = [([1.0, 0.0, 0.0], 11.0), ([0.0, 0.0, 1.0], 11.0)];
            let tall = [([1.0, 0.0, 0.0], 11.0), ([0.0, 1.0, 0.0], 11.0)];
            for (turn, legs) in [(first, flat), (!first, tall)] {
                let _ = turn;
                let legs = if first {
                    legs
                } else if legs == flat {
                    tall
                } else {
                    flat
                };
                for (way, far) in legs {
                    fly.leg(way, far);
                }
                fly.home(&start);
            }
            (
                fly.world.space().turn_between(&start, &fly.pose()).unwrap(),
                fly.pose(),
            )
        };
        let ((ab, _), (ba, _)) = (fly(true), fly(false));
        let apart = angle(chain([-ab[0], -ab[1], -ab[2], ab[3]], ba));
        // Each loop turns by its own amount t about its own plane; two such
        // turns about square axes differ by sin(x / 2) = 2 sin^2(t / 2) cos.. in
        // whichever order, worked out from unit quaternions alone.
        let k = geometry(curve).volume().sign();
        let c = third(k, 12.0, 11.0, 11.0, PI / 2.0);
        let t = turn_round(k, 12.0, [11.0, 11.0, c]);
        let (s, w) = ((t / 2.0).sin(), (t / 2.0).cos());
        // flat loop turns about -y by t, tall one about z.
        let (p, q) = ([0.0, -s, 0.0, w], [0.0, 0.0, s, w]);
        let (one, two) = (chain(p, q), chain(q, p));
        let wanted = angle(chain([-one[0], -one[1], -one[2], one[3]], two));
        assert!(
            (apart - wanted).abs() < 1e-3,
            "{curve:?}: {apart} for {wanted}"
        );
        assert!(
            apart.to_degrees() > 5.0,
            "{curve:?}: {}",
            apart.to_degrees()
        );
    }
}

#[test]
fn looking_about_never_turns_what_is_held_steady() {
    for curve in BENT {
        let mut fly = Pilot {
            world: world(
                geometry(curve),
                vec![
                    me([2.0, 3.0, 1.0], MoverSpec::default()),
                    prop(
                        "Needle",
                        [0.1, 0.1, 0.6],
                        [2.0, 3.0, -0.6],
                        PropSpec::default(),
                    ),
                ],
            ),
        };
        fly.world.grab("me").unwrap();
        fly.step(Steer::default());
        let was = *fly.world.pose("needle").unwrap();
        fly.look(1.1, 0.6, 0.4);
        fly.look(-2.9, 0.3, -1.0);
        // Look back to where it was held, by its own numbers.
        for _ in 0..400 {
            let way = fly.world.space().way(&fly.pose(), was.at()).along;
            let [x, y, z] = unit(way);
            fly.step(Steer {
                look: [x * 0.2, y * 0.2 + if z > 0.9 { 0.1 } else { 0.0 }],
                ..Steer::default()
            });
        }
        let space = *fly.world.space();
        let now = *fly.world.pose("needle").unwrap();
        assert!(space.distance(was.at(), now.at()) < 1e-3);
        let turned = angle(space.turn_between(&was, &now).unwrap());
        assert!(turned < 1e-3, "{curve:?}: {turned}");
    }
}

#[test]
fn nothing_is_flown_through_however_fast() {
    for curve in [Curve::Flat, Curve::Spherical, Curve::Hyperbolic] {
        for way in [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, -1.0],
            unit([1.0, 1.0, 1.0]),
        ] {
            // A box of six thin walls round the start.
            let mut all = vec![me(
                [0.0; 3],
                MoverSpec {
                    speed: 200.0,
                    sprint: 200.0,
                    grip: 60.0,
                    ..MoverSpec::default()
                },
            )];
            for (i, size) in [[0.05, 9.0, 9.0], [9.0, 0.05, 9.0], [9.0, 9.0, 0.05]]
                .into_iter()
                .enumerate()
            {
                for side in [-3.0, 3.0] {
                    let mut at = [0.0; 3];
                    at[i] = side;
                    all.push(block(&format!("Wall {i}{side}"), size, at));
                }
            }
            let mut fly = Pilot {
                world: world(geometry(curve), all),
            };
            for _ in 0..120 {
                fly.step(Steer {
                    wish: way,
                    ..Steer::default()
                });
                // On the near side of every wall, by its size.
                let space = fly.world.space();
                for i in 0..3 {
                    for side in [-3.0, 3.0] {
                        let wall = fly.world.pose(&format!("wall {i}{side}")).unwrap();
                        let local = space.back(wall).of(fly.pose().at());
                        let over = -local[i] * 12.0 * f64::signum(side);
                        assert!(over > 0.355, "{curve:?} {way:?}: {over}");
                    }
                }
            }
            // And it came right up to them.
            let out = fly.world.space().log(fly.pose().at()).along;
            let most = out.iter().fold(0.0f64, |a, v| a.max(v.abs()));
            assert!(most > 2.4, "{out:?}");
        }
    }
}

#[test]
fn a_gap_lets_through_what_fits_and_stops_what_does_not() {
    for curve in [Curve::Flat, Curve::Spherical, Curve::Hyperbolic] {
        let space = geometry(curve).volume();
        // Two slabs 0.8 m apart at their nearest, ahead and high up.
        let through = |radius: f32| {
            let up = 5.0;
            let half = 2.0;
            let all = vec![me(
                [0.0, up, 3.0],
                MoverSpec {
                    radius,
                    height: radius * 2.0,
                    ..MoverSpec::default()
                },
            )];
            let mut world = world(geometry(curve), all);
            // Both stand where the mover sees them level with itself.
            let eye = world.movers()["me"].pose;
            let mut more = Vec::new();
            for side in [-1.0, 1.0] {
                let at = space.travel(
                    &space.travel(&eye, [0.0, 0.0, -3.0]),
                    [side * (0.4 + 0.25), 0.0, 0.0],
                );
                more.push(at);
            }
            let mut actors = vec![me(
                [0.0, up, 3.0],
                MoverSpec {
                    radius,
                    height: radius * 2.0,
                    ..MoverSpec::default()
                },
            )];
            for (i, at) in more.iter().enumerate() {
                let mut wall = block(&format!("Slab{i}"), [0.5, half * 2.0, 0.5], [0.0; 3]);
                let like = wall.placement();
                *wall.components.placement_mut() = super::space::place_for(&space, at, &like);
                actors.push(wall);
            }
            world = self::world(geometry(curve), actors);
            let mut fly = Pilot { world };
            let start = fly.pose();
            for _ in 0..300 {
                fly.step(Steer {
                    wish: [0.0, 0.0, -1.0],
                    ..Steer::default()
                });
            }
            space.distance(start.at(), fly.pose().at())
        };
        assert!(through(0.38) > 6.0, "{curve:?}: {}", through(0.38));
        let stopped = through(0.45);
        assert!(stopped < 3.0, "{curve:?}: {stopped}");
    }
}

#[test]
fn a_wall_coming_at_someone_takes_them_along() {
    for curve in BENT {
        let mut fly = Pilot {
            world: world(
                geometry(curve),
                vec![
                    me([0.0; 3], MoverSpec::default()),
                    block("Ram", [0.5, 4.0, 4.0], [-4.0, 0.0, 0.0]),
                ],
            ),
        };
        let space = *fly.world.space();
        let from = *fly.world.pose("ram").unwrap();
        fly.world
            .send("ram", space.travel(&from, [7.0, 0.0, 0.0]), 1.0)
            .unwrap();
        for _ in 0..90 {
            fly.step(Steer::default());
        }
        let ram = *fly.world.pose("ram").unwrap();
        let way = space.way(&ram, fly.pose().at());
        assert!((space.distance(from.at(), ram.at()) - 7.0).abs() < 1e-6);
        assert!(way.along[0] > 0.25 + 0.34, "{curve:?}: {:?}", way.along);
        // It leaves at the ram's pace and the drag soon takes that.
        assert!(way.along[0] < 2.5, "{curve:?}: {:?}", way.along);
    }
}

#[test]
fn a_lift_takes_whoever_stands_on_it_any_way_it_goes() {
    for curve in [Curve::Flat, Curve::Spherical, Curve::Hyperbolic] {
        let deck = block("lift", [2.4, 0.2, 2.4], [0.0, 0.1, 0.0]);
        let who = me([0.4, 1.06, -0.3], MoverSpec::walker());
        let mut on = walk(world(geometry(curve), vec![deck, who]), 10, [0.0; 3]);
        let space = *on.world.space();
        let stood = |w: &SpaceWorld| {
            space
                .way(w.pose("lift").unwrap(), w.pose("me").unwrap().at())
                .along
        };
        let at = stood(&on.world);
        let start = *on.world.pose("lift").unwrap();
        for leg in [[3.0, 2.0, 0.0], [0.0, -1.5, -4.0], [-2.0, 0.0, 3.0]] {
            let to = space.travel(on.world.pose("lift").unwrap(), leg);
            on.world.send("lift", to, 2.0).unwrap();
            for _ in 0..125 {
                on.step(Steer::default());
                assert!(on.world.movers()["me"].grounded, "{curve:?} {leg:?}");
            }
            let now = stood(&on.world);
            let off = (0..3).map(|i| (now[i] - at[i]).abs()).fold(0.0, f64::max);
            // The deck tips against up as it goes round, and one slides on it
            // a little to stay upright.
            assert!(off < 0.1, "{curve:?} {leg:?}: {at:?} became {now:?}");
        }
        assert!(space.distance(start.at(), on.world.pose("lift").unwrap().at()) > 1.0);
        // It is carried, not walking.
        assert!(
            on.world.movers()["me"]
                .velocity
                .iter()
                .all(|v| v.abs() < 0.05)
        );
    }
}

#[test]
fn floating_things_are_pushed_bounce_and_hit_each_other() {
    for curve in [Curve::Flat, Curve::Spherical, Curve::Hyperbolic] {
        let still = PropSpec {
            drag: 0.0,
            spin_drag: 0.0,
            friction: 0.0,
            bounce: 1.0,
            ..PropSpec::default()
        };
        let mut a = prop("A", [0.6; 3], [-3.0, 2.0, 0.0], still);
        let mut b = prop("B", [0.6; 3], [0.0, 2.0, 0.0], still);
        for actor in [&mut a, &mut b] {
            actor.components.insert(ActorComponent::Look {
                visual: Visual::Sphere {
                    color: "#ffffff".into(),
                    radius: 0.3,
                },
            });
        }
        let mut fly = Pilot {
            world: world(
                geometry(curve),
                vec![me([0.0, -9.0, 0.0], MoverSpec::default()), a, b],
            ),
        };
        let space = *fly.world.space();
        let way = space.way(
            fly.world.pose("a").unwrap(),
            fly.world.pose("b").unwrap().at(),
        );
        let go = way.along.map(|v| v / way.distance * 5.0);
        fly.world.set_velocity("a", go);
        for _ in 0..60 {
            fly.step(Steer::default());
        }
        let speed = |id: &str| {
            let v = fly.world.props()[id].velocity;
            (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
        };
        // Equal balls that meet head on change places.
        assert!(speed("a") < 0.05, "{curve:?}: {}", speed("a"));
        assert!((speed("b") - 5.0).abs() < 0.05, "{curve:?}: {}", speed("b"));
    }
}

#[test]
fn what_is_carried_stops_at_walls_and_slips_when_left_behind() {
    for curve in BENT {
        let mut fly = Pilot {
            world: world(
                geometry(curve),
                vec![
                    me([0.0; 3], MoverSpec::default()),
                    prop("Crate", [0.8; 3], [0.0, 0.0, -1.6], PropSpec::default()),
                    block("Wall", [6.0, 6.0, 0.4], [0.0, 0.0, -4.0]),
                    // Wide enough for the mover alone, behind it.
                    block("Left", [4.0, 6.0, 0.3], [-2.5, 0.0, 2.5]),
                    block("Right", [4.0, 6.0, 0.3], [2.5, 0.0, 2.5]),
                ],
            ),
        };
        fly.world.grab("me").unwrap();
        for _ in 0..200 {
            fly.step(Steer {
                wish: [0.0, 0.0, -1.0],
                ..Steer::default()
            });
            let space = fly.world.space();
            let back = space.back(fly.world.pose("wall").unwrap());
            let at = space
                .log(back.of(fly.world.pose("crate").unwrap().at()))
                .along;
            assert!(at[2] > 0.2 + 0.38, "{curve:?}: {at:?}");
        }
        // Out backwards through a slot the crate is too wide to leave by with
        // its carrier in front of it: it trails, and then it is lost.
        assert!(fly.world.movers()["me"].holding.is_some());
        for _ in 0..40 {
            fly.look(PI / 40.0, 0.0, 0.0);
        }
        assert!(
            fly.world.movers()["me"].holding.is_some(),
            "turning round with it is no reason to lose it"
        );
    }
}

fn walk(world: SpaceWorld, steps: usize, wish: V3) -> Pilot {
    let mut on = Pilot { world };
    for _ in 0..40 {
        on.step(Steer::default());
    }
    for _ in 0..steps {
        on.step(Steer {
            wish,
            ..Steer::default()
        });
    }
    on
}

#[test]
fn walkers_land_walk_climb_steps_and_stop_at_ledges_too_high() {
    for curve in [Curve::Flat, Curve::Spherical, Curve::Hyperbolic] {
        let scene = |high: f32| {
            vec![
                me([0.0, 1.5, 0.0], MoverSpec::walker()),
                block("Floor", [10.0, 0.4, 10.0], [0.0, -0.2, 0.0]),
                block("Step", [3.0, high * 2.0, 2.0], [0.0, 0.0, -3.0]),
            ]
        };
        let on = walk(world(geometry(curve), scene(0.25)), 55, [0.0, 0.0, -1.0]);
        let space = *on.world.space();
        let me = &on.world.movers()["me"];
        assert!(me.grounded, "{curve:?}");
        assert!(
            (space.height(me.pose.at()) - (0.25 + 0.85)).abs() < 0.06,
            "{curve:?}: {}",
            space.height(me.pose.at())
        );
        let at = space.log(me.pose.at()).along;
        assert!(at[2] < -2.3, "{curve:?}: {at:?}");
        let on = walk(world(geometry(curve), scene(0.6)), 90, [0.0, 0.0, -1.0]);
        let at = space.log(on.pose().at()).along;
        assert!(
            at[2] > -1.9 && (at[1] - 0.85).abs() < 0.08,
            "{curve:?}: {at:?}"
        );
        // Jumping gets it up there.
        let mut on = on;
        for i in 0..60 {
            on.step(Steer {
                wish: [0.0, 0.0, -1.0],
                jump: i == 0,
                ..Steer::default()
            });
        }
        let at = space.log(on.pose().at()).along;
        assert!(at[2] < -2.2 && at[1] > 1.3, "{curve:?}: {at:?}");
    }
}

#[test]
fn a_ceiling_stops_a_jump_and_a_low_one_stops_a_walk() {
    for curve in BENT {
        let scene = |under: f32| {
            vec![
                me([0.0, 0.9, 0.0], MoverSpec::walker()),
                block("Floor", [12.0, 0.4, 12.0], [0.0, -0.2, 0.0]),
                block("Roof", [4.0, 0.4, 3.0], [0.0, under + 0.2, -3.0]),
            ]
        };
        let on = walk(world(geometry(curve), scene(2.1)), 50, [0.0, 0.0, -1.0]);
        let space = *on.world.space();
        let mut on = on;
        let mut top = 0.0f64;
        for i in 0..40 {
            on.step(Steer {
                jump: i == 0,
                ..Steer::default()
            });
            top = top.max(space.height(on.pose().at()));
        }
        assert!(top > 1.05 && top < 1.3, "{curve:?}: {top}");
        let on = walk(world(geometry(curve), scene(1.5)), 90, [0.0, 0.0, -1.0]);
        let at = space.log(on.pose().at()).along;
        assert!(at[2] > -1.3, "{curve:?}: {at:?}");
    }
}

#[test]
fn boots_that_hold_walk_right_round_a_block() {
    for curve in BENT {
        let boots = MoverSpec {
            footing: Footing::Surface,
            slope: 60.0,
            step: 0.5,
            speed: 3.0,
            ..MoverSpec::walker()
        };
        // A long ramp that turns over: each slab leans 30 degrees further.
        let mut all = vec![me([0.0, 1.2, 0.0], boots)];
        let space = geometry(curve).volume();
        let mut at = space.go([0.0, 0.0, 0.0]);
        for i in 0..9 {
            let mut slab = block(&format!("Slab{i}"), [4.0, 0.3, 2.4], [0.0; 3]);
            let like = slab.placement();
            *slab.components.placement_mut() = super::space::place_for(&space, &at, &like);
            all.push(slab);
            at = space.travel(&at, [0.0, 0.0, -1.1]);
            at = space.times(
                &at,
                &Pose::turned(about([1.0, 0.0, 0.0], 30f64.to_radians())),
            );
            at = space.travel(&at, [0.0, 0.0, -1.1]);
        }
        let mut on = walk(world(geometry(curve), all), 0, [0.0; 3]);
        let mut lean = 1.0f64;
        for _ in 0..360 {
            on.step(Steer {
                wish: [0.0, 0.0, -1.0],
                ..Steer::default()
            });
            let me = &on.world.movers()["me"];
            lean = lean.min(space.up(&me.pose).unwrap()[1]);
        }
        // Inside of a loop: it went up, over and was on its head.
        assert!(lean < -0.5, "{curve:?}: still upright {lean}");
    }
}

#[test]
fn what_the_eye_meets_is_what_a_hand_would() {
    // Sight, sweeps and overlaps of the same scene agree, whichever way.
    for curve in BENT {
        let mut all = Vec::new();
        for i in 0..70 {
            let f = i as f32;
            let at = [
                (f * 1.7).sin() * 7.0,
                (f * 2.3).cos() * 7.0,
                (f * 0.9).sin() * 7.0,
            ];
            let mut b = block(&format!("B{i}"), [0.5 + (f % 3.0) * 0.6, 1.2, 0.8], at);
            b.components.placement_mut().rotation = [f * 31.0, f * 17.0, f * 47.0];
            all.push(b);
        }
        let world = world(geometry(curve), all);
        let filter = QueryFilter::default();
        let mut met = 0;
        for i in 0..200 {
            let f = i as f32 * 0.731;
            let from = [f.sin() * 3.0, (f * 1.3).cos() * 3.0, (f * 0.7).sin() * 3.0];
            let to = [
                (f * 3.1).sin() * 12.0,
                (f * 2.1).cos() * 12.0,
                (f * 1.9).sin() * 12.0,
            ];
            let all = false;
            let ray = world.run(&QueryRequest::Ray { from, to, all }, &filter, 1);
            let ball = |radius: f32| {
                let shape = QueryShape::Ball { radius };
                world.run(&QueryRequest::Cast { shape, from, to }, &filter, 1)
            };
            let Some(hit) = ray.hits.first().filter(|_| {
                let shape = QueryShape::Ball { radius: 0.01 };
                world
                    .run(&QueryRequest::Overlap { shape, at: from }, &filter, 1)
                    .hits
                    .is_empty()
            }) else {
                continue;
            };
            met += 1;
            let thin = ball(0.001);
            let thin = thin.hits.first().expect("what is seen is there");
            assert!(
                (thin.distance - hit.distance).abs() < 0.05,
                "{curve:?}: {} {}",
                thin.distance,
                hit.distance
            );
            let thick = ball(0.2);
            assert!(thick.hits.first().unwrap().distance <= hit.distance + 1e-3);
            // The point named is on the very solid named.
            let near = world.run(
                &QueryRequest::Closest {
                    point: hit.point,
                    max_distance: 0.1,
                },
                &filter,
                1,
            );
            assert!(near.hits[0].distance < 0.02, "{}", near.hits[0].distance);
        }
        assert!(met > 30, "{met}");
    }
}

#[test]
fn a_save_goes_on_exactly_and_a_broken_one_is_turned_down_whole() {
    for curve in BENT {
        let scene = || {
            vec![
                me([1.0, 2.0, 3.0], MoverSpec::default()),
                prop(
                    "Needle",
                    [0.1, 0.1, 0.6],
                    [1.0, 2.0, 1.4],
                    PropSpec::default(),
                ),
                prop("Crate", [0.5; 3], [4.0, 2.0, 1.4], PropSpec::default()),
                block("Lift", [1.0; 3], [-4.0, 0.0, 0.0]),
            ]
        };
        let mut fly = Pilot {
            world: world(geometry(curve), scene()),
        };
        fly.world.grab("me").unwrap();
        fly.world.set_velocity("crate", [1.0, 0.5, 0.0]);
        fly.world.set_spin("crate", [0.0, 2.0, 1.0]);
        let to = fly
            .world
            .space()
            .travel(fly.world.pose("lift").unwrap(), [0.0, 5.0, 0.0]);
        fly.world.send("lift", to, 3.0).unwrap();
        let go = Steer {
            wish: [1.0, 0.4, -0.3],
            look: [0.01, 0.02],
            ..Steer::default()
        };
        for _ in 0..70 {
            fly.step(go);
        }
        let text = serde_json::to_string(&fly.world.save()).unwrap();
        let saved: Saved = serde_json::from_str(&text).unwrap();
        let mut again = Pilot {
            world: world(geometry(curve), scene()),
        };
        again.world.load(&saved).unwrap();
        assert_eq!(
            again.world.movers()["me"].holding,
            fly.world.movers()["me"].holding
        );
        for _ in 0..100 {
            fly.step(go);
            again.step(go);
        }
        let space = *fly.world.space();
        for id in ["me", "needle", "crate", "lift"] {
            let (a, b) = (fly.world.pose(id).unwrap(), again.world.pose(id).unwrap());
            assert!(space.distance(a.at(), b.at()) < 1e-6, "{curve:?} {id}");
            assert!(
                angle(space.turn_between(a, b).unwrap()) < 1e-6,
                "{curve:?} {id}"
            );
        }
        // Nothing of a save that can't be true is used.
        let before = again.world.save();
        let mut bad = saved.clone();
        bad.geometry.radius = 13.0;
        assert!(again.world.load(&bad).is_err());
        let mut bad = saved.clone();
        bad.movers.get_mut("me").unwrap().pose.0[0][1] += 0.01;
        assert!(again.world.load(&bad).is_err());
        let mut bad = saved.clone();
        bad.props.get_mut("crate").unwrap().velocity[1] = f64::INFINITY;
        assert!(again.world.load(&bad).is_err());
        assert_eq!(again.world.save(), before);
    }
}

#[test]
fn the_edge_holds_all_round() {
    for curve in BENT {
        let mut small = geometry(curve);
        small.edge = 6.0;
        let mut fly = Pilot {
            world: world(
                small,
                vec![me(
                    [0.0; 3],
                    MoverSpec {
                        speed: 60.0,
                        ..MoverSpec::default()
                    },
                )],
            ),
        };
        for way in [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], unit([-1.0, -1.0, 1.0])] {
            for _ in 0..120 {
                fly.step(Steer {
                    wish: way,
                    ..Steer::default()
                });
                let out = fly.world.space().log(fly.pose().at()).distance;
                assert!(out <= 6.0 + 1e-6, "{out}");
            }
        }
    }
}

#[test]
fn whoever_makes_one_is_told_what_cannot_be() {
    let mut project = Project::starter("Space", Mode::ThreeD);
    project.scenes[0].world.mode = Mode::ThreeD;
    let scene = &mut project.scenes[0];
    scene.world.geometry = geometry(Curve::Hyperbolic);
    scene.actors = vec![
        me([0.0, 1.0, 0.0], MoverSpec::default()),
        prop(
            "Needle",
            [0.1, 0.1, 0.6],
            [0.0, 1.0, -1.6],
            PropSpec::default(),
        ),
        block("Wall", [3.0, 3.0, 0.3], [0.0, 0.0, -6.0]),
    ];
    let said = |project: &Project| {
        scene_problems(project, &project.scenes[0])
            .into_iter()
            .filter(|p| !p.warning)
            .map(|p| p.message)
            .collect::<Vec<_>>()
    };
    assert_eq!(said(&project), Vec::<String>::new());
    let mut odd = project.clone();
    odd.scenes[0].world.geometry.radius = 4.0;
    assert!(
        said(&odd)[0].contains("set Edge to 28.0"),
        "{:?}",
        said(&odd)
    );
    let mut odd = project.clone();
    odd.scenes[0].actors[2] = block("Wall", [40.0, 40.0, 0.3], [0.0, 0.0, -6.0]);
    assert!(
        said(&odd).iter().any(|m| m.contains("make it smaller")),
        "{:?}",
        said(&odd)
    );
    let mut odd = project.clone();
    odd.scenes[0].actors[2]
        .components
        .insert(ActorComponent::Water {
            water: Default::default(),
        });
    assert!(
        said(&odd)[0].contains("flat space only"),
        "{:?}",
        said(&odd)
    );
    let mut odd = project.clone();
    odd.scenes[0].world.geometry.fills = Fills::Ground;
    assert!(
        said(&odd).iter().any(|m| m.contains("SpaceMover")),
        "{:?}",
        said(&odd)
    );
    odd.scenes[0].world.geometry.curve = Curve::Off;
    assert!(
        said(&odd).iter().any(|m| m.contains("SpaceMover")),
        "{:?}",
        said(&odd)
    );
}

#[test]
fn flat_space_is_flat() {
    let _ = Volume::flat();
    let mut fly = Pilot {
        world: world(
            geometry(Curve::Flat),
            vec![me([1.0, 2.0, 3.0], MoverSpec::default())],
        ),
    };
    let start = fly.pose();
    for way in [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, -1.0, 0.0],
    ] {
        fly.leg(way, 5.0);
    }
    let space = *fly.world.space();
    assert!(space.distance(start.at(), fly.pose().at()) < 1e-3);
    assert!(angle(space.turn_between(&start, &fly.pose()).unwrap()) < 1e-9);
}

#[test]
fn what_is_looked_at_is_picked_up_before_what_is_nearer() {
    let held = PropSpec {
        reach: 3.0,
        ..PropSpec::default()
    };
    for curve in [Curve::Flat, Curve::Spherical, Curve::Hyperbolic] {
        let grabs = |spots: [[f32; 3]; 2]| {
            let mut fly = world(
                geometry(curve),
                vec![
                    me([0.0; 3], MoverSpec::default()),
                    prop("Near", [0.4; 3], spots[0], held.clone()),
                    prop("Far", [0.4; 3], spots[1], held.clone()),
                ],
            );
            fly.grab("me").unwrap()
        };
        let beside = [0.7, 0.0, -0.7];
        assert_eq!(grabs([beside, [0.0, 0.0, -2.4]]).as_deref(), Some("far"));
        // Near enough to straight ahead will do where nothing is right there.
        assert_eq!(grabs([beside, [0.0, 2.0, -1.0]]).as_deref(), Some("near"));
        // Nobody picks up what is behind them.
        assert_eq!(grabs([[0.0, 0.0, 1.0], [0.9, 0.0, 0.9]]), None);
    }
}

/// A knock uses flat equations about the spot where two things touch. What
/// that loses is measured against what any space keeps: the push along and
/// about each of its six motions, all things together. They meet head on: a
/// glancing one also slides on for the rest of its step before the knock
/// counts, which costs a hundredth in flat space too.
#[test]
fn a_knock_loses_little_and_by_the_square_of_size_over_radius() {
    let total = |w: &SpaceWorld| -> [f64; 6] {
        let space = *w.space();
        let tiny = 1e-6;
        std::array::from_fn(|n| {
            let mut axis = [0.0; 3];
            axis[n % 3] = 1.0;
            let whole = if n < 3 {
                space.go(axis.map(|v| v * tiny))
            } else {
                Pose::turned(about(axis, tiny))
            };
            (w.props().iter())
                .map(|(id, p)| {
                    let heft = 1.0 / w.weight(id).loose;
                    let mass = f64::from(p.spec.mass);
                    let goes = space.times(&space.back(&p.pose), &space.times(&whole, &p.pose));
                    let along = space.log(goes.at()).along;
                    let turn = goes.turn();
                    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
                    let spun = [turn[0], turn[1], turn[2]].map(|v| 2.0 * v);
                    (mass * dot(p.velocity, along) + heft * dot(p.spin, spun)) / tiny
                })
                .sum()
        })
    };
    let lost = |curve: Curve, radius: f32| {
        let loose = PropSpec {
            drag: 0.0,
            spin_drag: 0.0,
            friction: 0.5,
            bounce: 0.8,
            ..PropSpec::default()
        };
        let mut a = prop("A", [1.0; 3], [-1.5, 0.0, 0.0], loose.clone());
        let mut b = prop("B", [1.0; 3], [0.5, 0.0, 0.0], loose);
        for actor in [&mut a, &mut b] {
            actor.components.insert(ActorComponent::Look {
                visual: Visual::Sphere {
                    color: "#ffffff".into(),
                    radius: 0.3,
                },
            });
        }
        let bent = Geometry {
            radius,
            ..geometry(curve)
        };
        let mut fly = Pilot {
            world: world(bent, vec![me([0.0, -6.0, 0.0], MoverSpec::default()), a, b]),
        };
        fly.world.set_velocity("a", [4.0, 0.0, 0.0]);
        fly.world.set_spin("b", [0.0, 3.0, 1.0]);
        let before = total(&fly.world);
        for _ in 0..60 {
            fly.step(Steer::default());
        }
        let gone = fly.world.props()["b"].velocity;
        assert!(
            gone.iter().map(|v| v * v).sum::<f64>() > 1.0,
            "they met: {gone:?}"
        );
        let after = total(&fly.world);
        let size = |v: [f64; 6]| v.iter().map(|v| v * v).sum::<f64>().sqrt();
        size(std::array::from_fn(|n| after[n] - before[n])) / size(before)
    };
    assert!(lost(Curve::Flat, 8.0) < 1e-5, "{}", lost(Curve::Flat, 8.0));
    for curve in BENT {
        let at = [32.0, 16.0, 8.0, 4.0, 2.0].map(|r| lost(curve, r));
        println!("{curve:?}: lost in a knock at 32, 16, 8, 4, 2 m: {at:?}");
        assert!(at[2] < 2e-3, "{curve:?}: {at:?}");
        // Half the radius, no more than four times the loss or so.
        assert!(at[0] < at[2] / 8.0, "{curve:?}: {at:?}");
        // By two metres, where a prop is a seventh of the radius, it shows.
        assert!(at[4] < 0.05, "{curve:?}: {at:?}");
    }
}

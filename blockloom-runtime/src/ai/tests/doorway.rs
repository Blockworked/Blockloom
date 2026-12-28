//! Crowds at a single-file doorway: a 12 by 12 metre room (at 100 pixels a
//! metre) halved by a wall with one 1.30 opening, and round characters 0.90
//! across with somewhere to be on the other side.

use super::world::*;
use super::*;
use blockloom_core::ai::approach::Arrival;
use blockloom_core::ai::passage::PassageSpec;
use blockloom_core::components::ActorComponent;
use blockloom_core::physics::controller::CharacterControllerSpec;
use blockloom_core::physics::motor::{CharacterMotorSpec, MotorOwner};
use blockloom_core::project::Actor;
use blockloom_core::scene::BodyKind;
use blockloom_core::value::Value;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// A CharacterController with a CharacterMotor.
    Motor,
    /// A dynamic body.
    Dynamic,
}

fn npc(name: &str, at: [f32; 2], pad: &str, kind: Kind) -> Actor {
    let mut actor = dot(name, at);
    actor
        .components
        .set_visual(blockloom_core::scene::Visual::Circle {
            color: "#FFFFFF".into(),
            radius: 45.0,
        });
    let mut actor = match kind {
        Kind::Dynamic => {
            let mut actor = body(actor, BodyKind::Dynamic);
            let mut physics = actor.physics();
            physics.lock_rotation = true;
            actor.components.set_physics(physics);
            actor
        }
        Kind::Motor => {
            let mut controller = CharacterControllerSpec::for_mode(Mode::TwoD);
            controller.radius = 45.0;
            controller.height = 90.0;
            controller.step_offset = 0.0;
            controller.skin_width = 1.0;
            controller.min_move_distance = 0.0;
            controller.center = [0.0; 3];
            let mut motor = CharacterMotorSpec::for_mode(Mode::TwoD);
            motor.owner = MotorOwner::Script;
            motor.top_down = true;
            motor.walk_speed = 300.0;
            motor.sprint_speed = 300.0;
            motor.crouch_speed = 300.0;
            motor.crouch_height = 0.0;
            let actor = with(actor, ActorComponent::CharacterController { controller });
            with(actor, ActorComponent::CharacterMotor { motor })
        }
    };
    actor = brain(
        actor,
        BrainSpec {
            separation: 100.0,
            tree: BehaviorNode::Idle,
            ..Default::default()
        },
    );
    runs(
        actor,
        vec![verb(
            "approach",
            vec![
                Value::text(pad),
                Value::number(300.0),
                Value::number(15.0),
                Value::number(60.0),
            ],
        )],
    )
}

/// From here to there, on foot.
type Walk = ([f32; 2], [f32; 2]);

const UP: Walk = ([0.0, -300.0], [0.0, 300.0]);
const DOWN: Walk = ([0.0, 300.0], [0.0, -300.0]);

struct Room {
    app: App,
    done: Vec<Option<usize>>,
    tick: usize,
}

impl Room {
    fn new(walks: &[Walk], kind: Kind, gate: bool) -> Self {
        let mut actors = vec![
            wall("West", [-332.5, 0.0], [535.0, 30.0]),
            wall("East", [332.5, 0.0], [535.0, 30.0]),
        ];
        for (i, (from, to)) in walks.iter().enumerate() {
            actors.push(dot(&format!("Pad{i}"), *to));
            actors.push(npc(&format!("Npc{i}"), *from, &format!("Pad{i}"), kind));
        }
        if gate {
            let passage = PassageSpec {
                across: 130.0,
                through: 400.0,
            };
            actors.push(with(
                dot("Door", [0.0, 0.0]),
                ActorComponent::Passage { passage },
            ));
        }
        Self {
            app: play_in(Mode::TwoD, actors, [1200.0, 1200.0], 45.0),
            done: vec![None; walks.len()],
            tick: 0,
        }
    }

    /// Runs up to `ticks` more, stopping once everyone is there.
    fn run(&mut self, ticks: usize) -> &mut Self {
        for _ in 0..ticks {
            if self.done.iter().all(Option::is_some) {
                break;
            }
            self.app.update();
            self.tick += 1;
            sense::read(|s| {
                for (i, done) in self.done.iter_mut().enumerate() {
                    let walk = s.npcs.approaches.get(&format!("npc{i}"));
                    if done.is_none() && walk.is_some_and(|w| w.state == Arrival::Arrived) {
                        *done = Some(self.tick);
                    }
                }
            });
        }
        self
    }

    fn arrived(&self) -> usize {
        self.done.iter().flatten().count()
    }
}

#[test]
fn everyone_fits_through_alone() {
    // Without this, a jam would only mean the opening is too small.
    for kind in [Kind::Motor, Kind::Dynamic] {
        for walk in [UP, DOWN, ([180.0, -300.0], [180.0, 450.0])] {
            assert_eq!(Room::new(&[walk], kind, false).run(300).arrived(), 1);
        }
    }
}

#[test]
fn without_a_passage_they_wedge_for_good() {
    let queue: Vec<Walk> = (0..4)
        .map(|i| {
            let x = (i as f32 - 1.5) * 120.0;
            ([x, -300.0], [x, 450.0])
        })
        .collect();
    for kind in [Kind::Motor, Kind::Dynamic] {
        for walks in [&[UP, DOWN][..], &queue] {
            assert_eq!(Room::new(walks, kind, false).run(900).arrived(), 0);
        }
    }
}

#[test]
fn a_passage_gets_twenty_crowds_of_eight_through() {
    let mut slowest = 0;
    for case in 0..20 {
        // Five offsets, mirrored, and with the ids the other way round.
        let offset = (case / 4) as f32 * 14.0;
        let mirror = if case % 2 == 0 { 1.0 } else { -1.0 };
        let mut walks: Vec<Walk> = (0..8)
            .map(|i| {
                let side = if i % 2 == 0 { -1.0 } else { 1.0 };
                let x = ((i / 2) as f32 - 1.5) * 130.0 + offset;
                let late = (i / 2) as f32 * offset;
                (
                    [x * mirror, side * (330.0 + late)],
                    [x * mirror, -side * 500.0],
                )
            })
            .collect();
        if case % 4 >= 2 {
            walks.reverse();
        }
        let kind = if case % 3 == 0 {
            Kind::Dynamic
        } else {
            Kind::Motor
        };
        // Ten times what the walk takes alone, for the last of the eight.
        let mut room = Room::new(&walks, kind, true);
        room.run(1700);
        assert_eq!(room.arrived(), 8, "case {case}, {kind:?}: {:?}", room.done);
        slowest = slowest.max(room.tick);
    }
    println!("slowest {slowest}");
}

#[test]
fn a_turn_lost_mid_doorway_goes_to_the_next() {
    let mut room = Room::new(&[UP, DOWN], Kind::Motor, true);
    // Nearest and first by id: the one below is on its way in.
    room.run(40);
    let gone = entity(&room.app, "npc0");
    room.app.world_mut().despawn(gone);
    room.app
        .world_mut()
        .non_send_mut::<Engine>()
        .entities
        .remove("npc0");
    room.run(300);
    assert!(room.done[0].is_none() && room.done[1].is_some());
}

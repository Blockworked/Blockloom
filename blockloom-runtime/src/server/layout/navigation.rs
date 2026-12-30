//! Drive a normal Navigate block around the corner in a disposable scene.

use super::*;
use blockloom_core::blocks::{Instruction, InstructionKind as K, Strand};
use blockloom_core::components::ActorComponent;
use blockloom_core::value::Value;

fn add_walker(game: &mut layout::Candidate, start: Vec2, goal: Vec2) -> String {
    let controller = game
        .project
        .actor(&game.record.ids["player"])
        .unwrap()
        .components
        .character_controller()
        .unwrap()
        .clone();
    let mut walker = Actor::new(
        "Walker",
        Visual::Circle {
            color: "#83A4DE".into(),
            radius: controller.radius,
        },
    );
    walker.components.placement_mut().position = start.extend(5.).to_array();
    walker
        .components
        .insert(ActorComponent::CharacterController { controller });
    let walk = Instruction::new(K::NavigateTo {
        x: Value::number(goal.x.into()),
        y: Value::number(goal.y.into()),
        z: Value::number(5.),
        speed: Value::number(180.),
    });
    walker.graph.push_strand(Strand::with_instructions(
        24,
        24,
        vec![
            Instruction::new(K::WhenStarted),
            Instruction::new(K::Wait {
                duration: Value::number(0.5),
            }),
            Instruction::new(K::Forever {
                body: vec![walk].into(),
            }),
        ],
    ));
    game.project.add_actor(walker)
}

#[test]
fn controller_follows_a_mesh_around_the_corner_in_both_directions() {
    for (start, goal) in [(WEST, NORTH), (NORTH, WEST)] {
        let mut game = garden();
        let id = add_walker(&mut game, start, goal);
        let mut play = Replay::start(&game.project, &game.record, None);
        // Keep the player out of the intersection.
        play.press("d", 16);
        let mut at = start;
        let mut detours = 0;
        let mut seams = Vec::new();
        for _ in 0..300 {
            let nav = play.server.app.world().resource::<crate::world::NavMesh>();
            let mesh = nav.mesh.as_ref().expect("missing live mesh");
            let from = at.to_array();
            let to = goal.to_array();
            let route = nav::find_route(mesh, from, to, &nav.settings, 1)
                .unwrap_or_else(|| panic!("straight fallback at {at:?} toward {goal:?}"));
            let (step, linked) = nav::next_route_step(&route, from, 3., &nav.settings, 1);
            assert!(!linked);
            play.step(ClientInput::default());
            let world = play.server.app.world();
            let entity = play.engine().entities[&id];
            let next = world
                .get::<PhysicsPose>(entity)
                .unwrap()
                .0
                .translation
                .truncate();
            if next == at && play.tick < 35 {
                continue;
            }
            let observation =
                controller::last_move(&id).expect("walker did not use the controller");
            assert!(
                !observation.overflow && observation.error.is_none(),
                "{observation:?}"
            );
            let requested = at + Vec3::from_array(observation.requested).truncate();
            assert!(
                requested.distance(step.into()) < 0.01,
                "off route at {at:?}: {requested:?} vs {step:?}"
            );
            assert!(
                at.distance(next) < 3.01 && next.distance(requested) < 0.1,
                "obstructed at {at:?}: {observation:?}"
            );
            if next.distance(nav::next_step(&[to], from, 3.).into()) > 0.5 {
                detours += 1;
            }
            if (at.x < -160.) != (next.x < -160.) {
                assert!(next.y.abs() < 40.);
                seams.push(WEST);
            }
            if (at.y < 160.) != (next.y < 160.) {
                assert!(next.x.abs() < 40.);
                seams.push(NORTH);
            }
            at = next;
            if at.distance(goal) < 1. {
                break;
            }
        }
        assert!(at.distance(goal) < 1., "stopped at {at:?}");
        assert_eq!(seams, [start, goal]);
        assert!(detours > 30, "direct movement did not need the route");
        assert_eq!((play.flowers, play.finished), (0., 0.));
        eprintln!(
            "walker {start:?} to {goal:?} via {seams:?}: {detours} non-direct moves in {} ticks",
            play.tick
        );
    }
}

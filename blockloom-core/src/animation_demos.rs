//! Scenes that put the animated human through set moves, to judge by eye how
//! the animation looks: walking at each pace, climbing stairs and a block.
//! Each is the third-person sample with its boulder taken out, blocks
//! steering the player on the fixed tick and a camera tracking it from the
//! side, so a run plays the same every time and can be recorded frame by
//! frame.

use crate::blocks::{Instruction, InstructionKind as K, Strand};
use crate::components::{ActorComponent, CameraView};
use crate::physics::motor::{MotorAction, MotorOwner, MoveSpace};
use crate::physics::spec::ColliderSpec;
use crate::project::{Actor, Project};
use crate::scene::{Mode, Visual};
use crate::value::Value;

/// A demo: its scene and how long it takes to play through.
pub struct Demo {
    pub name: &'static str,
    pub project: Project,
    pub seconds: f32,
}

/// One move of the script: an action with its direction along +x, then a
/// wait.
#[derive(Clone, Copy)]
enum Move {
    /// Steer along x at this fraction of walking speed.
    Go(f32),
    Sprint(bool),
    Jump,
    Wait(f32),
}

/// Every demo, in the order to watch them.
pub fn all() -> Result<Vec<Demo>, String> {
    Ok(vec![walk()?, stairs()?, block()?])
}

/// The files each demo's project folder needs.
pub fn files() -> Vec<(&'static str, Vec<u8>)> {
    crate::physics::sample::files("third-person")
}

/// Standing, then a slow walk, a full walk, a sprint, a stop, and back the
/// other way.
fn walk() -> Result<Demo, String> {
    use Move::*;
    let script = [
        Wait(1.0),
        Go(0.35),
        Wait(3.0),
        Go(1.0),
        Wait(2.5),
        Sprint(true),
        Wait(2.0),
        Sprint(false),
        Go(0.0),
        Wait(1.5),
        Go(-0.5),
        Wait(2.5),
        Go(0.0),
        Wait(1.5),
    ];
    Ok(Demo {
        name: "walk",
        project: stage("Walk demo", &script, &[])?,
        seconds: length(&script),
    })
}

/// Up three 0.2 m steps, across a landing and down the far side.
fn stairs() -> Result<Demo, String> {
    use Move::*;
    let mut blocks = Vec::new();
    // Steps 0.6 m deep, rising toward a 2.4 m landing at 0.6 m.
    for (i, top) in [0.2, 0.4, 0.6].into_iter().enumerate() {
        blocks.push(([3.0 + 0.6 * i as f32, top], 0.6));
    }
    blocks.push(([4.8, 0.6], 2.4));
    for (i, top) in [0.6, 0.4, 0.2].into_iter().enumerate() {
        blocks.push(([7.2 + 0.6 * i as f32, top], 0.6));
    }
    let script = [Wait(1.0), Go(0.4), Wait(6.5), Go(0.0), Wait(1.5)];
    Ok(Demo {
        name: "stairs",
        project: stage("Stairs demo", &script, &blocks)?,
        seconds: length(&script),
    })
}

/// Walks up to a one metre block, jumps onto it, crosses it and drops off.
fn block() -> Result<Demo, String> {
    use Move::*;
    let script = [
        Wait(1.0),
        Go(0.4),
        Wait(1.2),
        Jump,
        Wait(2.5),
        Go(0.0),
        Wait(1.5),
    ];
    Ok(Demo {
        name: "block",
        project: stage("Block demo", &script, &[([3.0, 1.0], 2.0)])?,
        seconds: length(&script),
    })
}

fn length(script: &[Move]) -> f32 {
    script
        .iter()
        .map(|m| match m {
            Move::Wait(seconds) => *seconds,
            _ => 0.0,
        })
        .sum()
}

/// The third-person sample with no boulder, `script` steering the player
/// and each block `([start x, height], depth along x)` standing on the
/// ground across its path.
fn stage(name: &str, script: &[Move], blocks: &[([f32; 2], f32)]) -> Result<Project, String> {
    let mut project = crate::physics::sample::build("third-person", name, Mode::ThreeD)?;
    // A camera to the side, a little above, tracking the player.
    project.world.camera.position = [0.0, 0.35, 3.6];
    project.world.camera.look_at = [0.0, 0.0, 0.0];
    let mut library = project.physics.materials.clone();
    let boulder = project
        .actors
        .iter()
        .find(|a| a.name == "Boulder")
        .map(|a| a.id.clone());
    project.actors.retain(|a| Some(&a.id) != boulder.as_ref());
    // Heights count from the ground's top face, half the plane's thickness
    // above zero.
    let floor = crate::physics::migrate::LEGACY_PLANE_THICKNESS / 2.0;
    // Stripes a metre apart, drawn only, so a sliding foot shows against
    // the ground.
    for i in -8..24 {
        let mut stripe = Actor::new(
            format!("Stripe {i}"),
            Visual::Cuboid {
                color: "#344050".into(),
                size: [0.5, 0.004, 6.0],
            },
        );
        stripe.components.placement_mut().position = [i as f32 + 0.25, floor + 0.002, 0.0];
        project.add_actor(stripe);
    }
    for (i, ([x, top], depth)) in blocks.iter().enumerate() {
        let mut step = Actor::new(
            format!("Step {}", i + 1),
            Visual::Cuboid {
                color: "#9AA5B1".into(),
                size: [*depth, *top, 3.0],
            },
        );
        step.components.placement_mut().position = [x + depth / 2.0, floor + top / 2.0, 0.0];
        let id = project.add_actor(step);
        project.add_collider(&id, ColliderSpec::from_look(), &library)?;
    }
    let player = project
        .actors
        .iter_mut()
        .find(|a| a.name == "Player")
        .ok_or("the sample lost its player")?;
    player.components.placement_mut().position = [0.0, 1.0, 0.0];
    let mut motor = player
        .components
        .character_motor()
        .cloned()
        .ok_or("the sample's player has no motor")?;
    motor.owner = MotorOwner::Script;
    motor.space = MoveSpace::World;
    player
        .components
        .insert(ActorComponent::CharacterMotor { motor });
    if let Some(mut camera) = player.components.camera().cloned() {
        camera.view = CameraView::Follow;
        player.components.insert(ActorComponent::Camera { camera });
    }
    // Only the footstep counter stays; the boulder's strands go with it.
    player.graph.strands.retain(|strand| {
        matches!(
            strand.instructions.first().map(|i| &i.kind),
            Some(K::WhenAnimationMarker { .. })
        )
    });
    let act = |action: MotorAction, x: f32| K::MotorAct {
        action,
        x: Value::number(x as f64),
        y: Value::number(0.0),
        z: Value::number(0.0),
    };
    let mut steps = vec![K::WhenStarted];
    for m in script {
        steps.push(match *m {
            Move::Go(x) => act(MotorAction::Intent, x),
            Move::Sprint(true) => act(MotorAction::SprintOn, 0.0),
            Move::Sprint(false) => act(MotorAction::SprintOff, 0.0),
            Move::Jump => act(MotorAction::Jump, 0.0),
            Move::Wait(seconds) => K::Wait {
                duration: Value::number(seconds as f64),
            },
        });
    }
    player.graph.strands.push(Strand::with_instructions(
        320,
        0,
        steps.into_iter().map(Instruction::new).collect(),
    ));
    project.physics.materials = std::mem::take(&mut library);
    Ok(project)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_demo_builds_a_valid_scripted_scene() {
        for demo in all().unwrap() {
            assert!(demo.seconds > 5.0, "{}", demo.name);
            assert!(
                !demo.project.actors.iter().any(|a| a.name == "Boulder"),
                "{}",
                demo.name
            );
            let player = demo
                .project
                .actors
                .iter()
                .find(|a| a.name == "Player")
                .unwrap();
            let motor = player.components.character_motor().unwrap();
            assert_eq!(motor.owner, MotorOwner::Script, "{}", demo.name);
            assert_eq!(player.graph.strands.len(), 2, "{}", demo.name);
        }
    }
}

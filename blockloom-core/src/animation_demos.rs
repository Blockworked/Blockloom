//! Scenes that put an animated figure through set moves, to judge foot
//! planting by eye: walking at each pace with each foot's stance band lit,
//! climbing stairs and a block, riding a turntable, and the same walk on the
//! blocky figure as a second rig. Each is the third-person sample with its
//! boulder taken out, blocks steering the player on the fixed tick and a
//! camera tracking it, so a run plays the same every time and can be
//! recorded frame by frame.

use crate::animation::{AnimationSpec, FrameMarker, LOCOMOTION, ModelIk};
use crate::blocks::{Body, Instruction, InstructionKind as K, Strand};
use crate::components::{ActorComponent, CameraView};
use crate::physics::motor::{MotorAction, MotorOwner, MoveSpace};
use crate::physics::spec::{BodyType, ColliderSpec, RigidbodySpec};
use crate::project::{Actor, Project};
use crate::scene::{Axis, Mode, Visual};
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

/// Where the figure demo keeps its model.
pub const FIGURE: &str = "assets/models/figure.glb";
/// The turntable's half width, in metres, and how far it turns each tick.
pub const TURNTABLE_HALF: f32 = 2.5;
pub const TURNTABLE_DEGREES_PER_TICK: f32 = 0.25;
/// The colors a stance lamp shows with its foot down and lifted.
const LAMPS: [(&str, &str, &str); 2] = [
    ("left", "#F2A93B", "#3B3326"),
    ("right", "#4EA8DE", "#24313B"),
];

/// Every demo, in the order to watch them.
pub fn all() -> Result<Vec<Demo>, String> {
    Ok(vec![walk()?, stairs()?, block()?, turntable()?, figure()?])
}

/// The files each demo's project folder needs.
pub fn files() -> Vec<(&'static str, Vec<u8>)> {
    let mut files = crate::physics::sample::files("third-person");
    files.push((FIGURE, crate::figure::glb()));
    files
}

/// Standing, a slow walk, a full walk, a sprint, a stop and back the other
/// way.
const WALK: [Move; 14] = [
    Move::Wait(1.0),
    Move::Go(0.35),
    Move::Wait(3.0),
    Move::Go(1.0),
    Move::Wait(2.5),
    Move::Sprint(true),
    Move::Wait(2.0),
    Move::Sprint(false),
    Move::Go(0.0),
    Move::Wait(1.5),
    Move::Go(-0.5),
    Move::Wait(2.5),
    Move::Go(0.0),
    Move::Wait(1.5),
];

/// The walk, with a lamp over the head for each foot that lights while the
/// clip has that foot down.
fn walk() -> Result<Demo, String> {
    let mut project = stage("Walk demo", &WALK, &[])?;
    show_stance(&mut project)?;
    Ok(Demo {
        name: "walk",
        project,
        seconds: length(&WALK),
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

/// Stands on a turning platform for 5 s, then walks across it and off.
/// Stripes on its top show a sliding foot. It starts on the platform,
/// since the turning corners would shove a figure walking up.
fn turntable() -> Result<Demo, String> {
    use Move::*;
    let script = [Wait(6.0), Go(0.4), Wait(3.5), Go(0.0), Wait(1.5)];
    let mut project = stage("Turntable demo", &script, &[])?;
    let floor = crate::physics::migrate::LEGACY_PLANE_THICKNESS / 2.0;
    let mut library = project.physics.materials.clone();
    let mut table = Actor::new(
        "Turntable",
        Visual::Cuboid {
            color: "#9AA5B1".into(),
            size: [TURNTABLE_HALF * 2.0, 0.2, TURNTABLE_HALF * 2.0],
        },
    );
    table.components.placement_mut().position = [0.0, floor + 0.1, 0.0];
    table.graph.strands = vec![std::sync::Arc::new(Strand::with_instructions(
        0,
        0,
        [
            K::WhenStarted,
            K::Wait {
                duration: Value::number(1.0),
            },
            K::Forever {
                body: [Instruction::new(K::Turn {
                    axis: Axis::Y,
                    degrees: Value::number(TURNTABLE_DEGREES_PER_TICK as f64),
                })]
                .into_iter()
                .collect::<Body>(),
            },
        ]
        .into_iter()
        .map(Instruction::new)
        .collect::<Body>(),
    ))];
    let table = project.add_actor(table);
    project.set_rigidbody(
        &table,
        RigidbodySpec {
            body_type: BodyType::Kinematic,
            ..RigidbodySpec::default()
        },
        &library,
    )?;
    project.add_collider(&table, ColliderSpec::from_look(), &library)?;
    // Stripes riding on its top, half a metre apart.
    for i in 0..5 {
        let mut stripe = Actor::new(
            format!("Table stripe {}", i + 1),
            Visual::Cuboid {
                color: "#344050".into(),
                size: [0.25, 0.004, TURNTABLE_HALF * 2.0 - 0.2],
            },
        );
        stripe.components.set_parent(&table);
        stripe
            .components
            .set_parent_offset(Some([i as f32 - 2.0, 0.102, 0.0]));
        project.add_actor(stripe);
    }
    // At the platform's centre.
    let player = player_mut(&mut project)?;
    player.components.placement_mut().position = [0.0, 1.3, 0.0];
    project.physics.materials = std::mem::take(&mut library);
    show_stance(&mut project)?;
    Ok(Demo {
        name: "turntable",
        project,
        seconds: length(&script),
    })
}

/// The walk on the generated blocky figure: other bone names, proportions
/// and clip lengths on the same planter.
fn figure() -> Result<Demo, String> {
    let mut project = stage("Figure demo", &WALK, &[])?;
    let player = player_mut(&mut project)?;
    let Some(Visual::Model { scale, .. }) = player.components.visual().cloned() else {
        return Err("the sample's player has no model".into());
    };
    player.components.set_visual(Visual::Model {
        path: FIGURE.to_string(),
        tint: "#FFFFFF".to_string(),
        scale,
        animation: String::new(),
    });
    let motor = player
        .components
        .character_motor()
        .cloned()
        .ok_or("the sample's player has no motor")?;
    let human = player
        .components
        .animation()
        .ok_or("the sample's player has no animator")?;
    let animation = for_figure(human, &motor, scale[1])?;
    player
        .components
        .insert(ActorComponent::Animation { animation });
    show_stance(&mut project)?;
    Ok(Demo {
        name: "figure",
        project,
        seconds: length(&WALK),
    })
}

/// The human's animator remade for the figure: its clips, measured strides
/// and bone names, with the same IK settings, ragdoll and layers.
fn for_figure(
    human: &AnimationSpec,
    motor: &crate::physics::motor::CharacterMotorSpec,
    size: f32,
) -> Result<AnimationSpec, String> {
    use crate::figure;
    let glb = figure::glb();
    let length = u32::from_le_bytes(glb[12..16].try_into().map_err(|_| "a short glb")?) as usize;
    let json: serde_json::Value = serde_json::from_slice(&glb[20..20 + length])
        .map_err(|e| format!("the figure's glTF JSON won't read: {e}"))?;
    let mut spec = AnimationSpec::default();
    spec.add_model_clips(&crate::pipeline::model_clips(&json));
    spec.add_locomotion(motor.walk_speed, motor.sprint_speed);
    spec.measure_strides(&glb, &figure::FEET)?;
    let names = |bones: &[&str]| bones.iter().map(|b| b.to_string()).collect::<Vec<_>>();
    spec.ik = human.ik.clone().map(|ik| ModelIk {
        feet: names(&figure::FEET),
        hips: figure::HIPS.to_string(),
        head: figure::HEAD.to_string(),
        foot_height: 0.05 * size,
        ..ik
    });
    spec.ragdoll = human.ragdoll.clone().map(|mut ragdoll| {
        ragdoll.bones = names(&figure::RAGDOLL);
        ragdoll
    });
    spec.layers = human
        .layers
        .iter()
        .cloned()
        .map(|mut layer| {
            layer.bones = names(&figure::UPPER_BODY);
            layer
        })
        .collect();
    spec.normalize();
    Ok(spec)
}

/// Marks where each foot plants and lifts on every stepping clip, from the
/// stance bands the blend syncs on, and hangs a lamp per foot over the
/// player's head that lights between the two.
fn show_stance(project: &mut Project) -> Result<(), String> {
    let player = player_mut(project)?;
    let id = player.id.clone();
    let mut animation = player
        .components
        .animation()
        .cloned()
        .ok_or("the sample's player has no animator")?;
    let bands: Vec<(String, Vec<[f32; 2]>)> = animation
        .find_state(LOCOMOTION)
        .and_then(|state| state.blend.as_ref())
        .map(|space| {
            space
                .points
                .iter()
                .filter(|p| !p.contacts.is_empty())
                .map(|p| (p.clip.clone(), p.contacts.clone()))
                .collect()
        })
        .unwrap_or_default();
    if bands.is_empty() {
        return Err("the player's clips have no stance bands: measure strides first".into());
    }
    for (clip, contacts) in &bands {
        let Some(clip) = animation
            .clips
            .iter_mut()
            .find(|c| c.name.eq_ignore_ascii_case(clip))
        else {
            continue;
        };
        let steps = (clip.seconds * clip.fps.max(0.1)).ceil().max(1.0) as usize;
        let frame = |at: f32| ((at.rem_euclid(1.0) * steps as f32).round() as usize) % steps;
        for ((foot, _, _), [down, up]) in LAMPS.iter().zip(contacts) {
            for (at, edge) in [(down, "down"), (up, "up")] {
                clip.markers.push(FrameMarker {
                    frame: frame(*at),
                    name: format!("{foot} {edge}"),
                });
            }
        }
    }
    player
        .components
        .insert(ActorComponent::Animation { animation });
    let mut relays = Vec::new();
    for (foot, _, _) in LAMPS {
        for edge in ["down", "up"] {
            let name = format!("{foot} {edge}");
            relays.push(vec![
                K::WhenAnimationMarker {
                    marker: name.clone(),
                },
                K::Broadcast { name },
            ]);
        }
    }
    for (i, kinds) in relays.into_iter().enumerate() {
        player.graph.push_strand(Strand::with_instructions(
            640 + 320 * (i as i32 % 2),
            200 * (i as i32 / 2),
            kinds.into_iter().map(Instruction::new).collect::<Body>(),
        ));
    }
    for (side, (foot, lit, dim)) in [1.0f32, -1.0].into_iter().zip(LAMPS) {
        let mut lamp = Actor::new(
            format!("{} foot lamp", capital(foot)),
            Visual::Cuboid {
                color: dim.into(),
                size: [0.12; 3],
            },
        );
        lamp.components.set_parent(&id);
        lamp.components
            .set_parent_offset(Some([0.12 * side, 1.2, 0.0]));
        let when = |edge: &str, color: &str| {
            Strand::with_instructions(
                0,
                if edge == "down" { 0 } else { 200 },
                [
                    K::WhenMessage {
                        name: format!("{foot} {edge}"),
                    },
                    K::SetColor {
                        color: Value::text(color),
                    },
                ]
                .into_iter()
                .map(Instruction::new)
                .collect::<Body>(),
            )
        };
        lamp.graph.push_strand(when("down", lit));
        lamp.graph.push_strand(when("up", dim));
        project.add_actor(lamp);
    }
    Ok(())
}

fn capital(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn player_mut(project: &mut Project) -> Result<&mut Actor, String> {
    project
        .actors
        .iter_mut()
        .find(|a| a.name == "Player")
        .ok_or_else(|| "the sample lost its player".to_string())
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
    let player = player_mut(&mut project)?;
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
    player
        .graph
        .strands
        .push(std::sync::Arc::new(Strand::with_instructions(
            320,
            0,
            steps.into_iter().map(Instruction::new).collect::<Body>(),
        )));
    project.physics.materials = std::mem::take(&mut library);
    Ok(project)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(demo: &Demo) -> &Actor {
        demo.project
            .actors
            .iter()
            .find(|a| a.name == "Player")
            .unwrap()
    }

    #[test]
    fn each_demo_builds_a_valid_scripted_scene() {
        for demo in all().unwrap() {
            assert!(demo.seconds > 5.0, "{}", demo.name);
            assert!(
                !demo.project.actors.iter().any(|a| a.name == "Boulder"),
                "{}",
                demo.name
            );
            let motor = player(&demo).components.character_motor().unwrap();
            assert_eq!(motor.owner, MotorOwner::Script, "{}", demo.name);
        }
    }

    #[test]
    fn stance_lamps_follow_marks_at_each_footfall() {
        for demo in all().unwrap() {
            let lamps = demo
                .project
                .actors
                .iter()
                .filter(|a| a.name.ends_with("foot lamp"))
                .count();
            if !["walk", "turntable", "figure"].contains(&demo.name) {
                assert_eq!(lamps, 0, "{}", demo.name);
                continue;
            }
            assert_eq!(lamps, 2, "{}", demo.name);
            let animation = player(&demo).components.animation().unwrap();
            for clip in ["Walk", "Run"] {
                let clip = animation.clips.iter().find(|c| c.name == clip).unwrap();
                let names: Vec<&str> = clip.markers.iter().map(|m| m.name.as_str()).collect();
                for mark in ["left down", "left up", "right down", "right up"] {
                    assert!(
                        names.contains(&mark),
                        "{} {}: {names:?}",
                        demo.name,
                        clip.name
                    );
                }
                // The two feet plant half a cycle apart.
                let at =
                    |name: &str| clip.markers.iter().find(|m| m.name == name).unwrap().frame as i64;
                let steps = (clip.seconds * clip.fps).ceil() as i64;
                let apart = (at("left down") - at("right down")).rem_euclid(steps);
                assert!(
                    (apart - steps / 2).abs() <= steps / 6,
                    "{} {}: {apart} of {steps}",
                    demo.name,
                    clip.name
                );
            }
        }
    }

    #[test]
    fn the_figure_demo_runs_on_the_figure_rig() {
        let demo = figure().unwrap();
        let actor = player(&demo);
        assert!(matches!(
            actor.components.visual(),
            Some(Visual::Model { path, .. }) if path == FIGURE
        ));
        let animation = actor.components.animation().unwrap();
        let ik = animation.ik.as_ref().unwrap();
        assert_eq!(ik.feet, crate::figure::FEET);
        assert_eq!(ik.plant, crate::foot_plant::PlantMode::Locked);
        assert!(files().iter().any(|(path, _)| *path == FIGURE));
    }
}

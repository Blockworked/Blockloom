//! The motion yard: a ball that should bounce and a sign that should swing,
//! both still set up dully, with examples of how each should move. The
//! examples are made up (`res/samples/motion-yard/make.py`), and what they
//! were made with is said there and nowhere in the project.

use super::super::joints::{ConstraintKind, ConstraintSpec, Motor, MotorMode};
use super::super::material::CombineMode;
use super::super::presets::PlayerPreset;
use super::super::spec::{ColliderSpec, MassSource, RigidbodySpec};
use crate::blocks::{Instruction, InstructionKind as K, Strand};
use crate::project::{Actor, Project, Scene};
use crate::scene::{Mode, Visual};
use crate::value::Value;
use std::sync::Arc;

/// The ids the examples name, the same in every project made from it.
const SCENE: &str = "motion-yard";
const BALL: &str = "motion-yard-ball";
const SIGN: &str = "motion-yard-sign";

macro_rules! files {
    ($($to:literal),* $(,)?) => {
        [$((
            concat!("references/motions/", $to),
            include_bytes!(concat!("../../../../res/samples/motion-yard/", $to)).as_slice(),
        )),*]
    };
}

pub(super) fn files() -> Vec<(String, Vec<u8>)> {
    files![
        "ball-bounce/ball-bounce.blockmotion",
        "ball-bounce/drop-2m.blocktrack",
        "ball-bounce/drop-1m.blocktrack",
        "ball-bounce/drop-3m.blocktrack",
        "sign-swing/sign-swing.blockmotion",
        "sign-swing/from-25.blocktrack",
        "sign-swing/with-weight.blocktrack",
        "sign-swing/from-40.blocktrack",
        "sign-without-a-weight/sign-without-a-weight.blockmotion",
        "sign-without-a-weight/from-25.blocktrack",
        "sign-without-a-weight/from-40.blocktrack",
    ]
    .map(|(to, bytes)| (to.to_string(), bytes.to_vec()))
    .into()
}

fn slab(color: &str, size: [f32; 3]) -> Visual {
    Visual::Cuboid {
        color: color.into(),
        size,
    }
}

fn add(scene: &mut Scene, name: &str, look: Visual, at: [f32; 3]) -> String {
    let mut actor = Actor::new(name, look);
    actor.components.remove("Body");
    actor.components.placement_mut().position = at;
    scene.add_actor(actor)
}

fn strand(kinds: Vec<K>) -> Arc<Strand> {
    let all: Vec<_> = kinds.into_iter().map(Instruction::new).collect();
    Arc::new(Strand::with_instructions(0, 0, all))
}

pub(super) fn build(name: &str, mode: Mode) -> Result<Project, String> {
    let mut project = Project::starter(name, mode);
    let mut library = project.physics.materials.clone();
    let (scene, settings) = project.active_scene_and_settings();
    scene.migrate_physics(&mut library);
    let player = scene.actors.iter().find(|a| a.name == "Player");
    let player = player.map(|a| a.id.clone());
    let player = player.ok_or("the starter project lost its player")?;
    scene.apply_player_preset(
        &mut settings.input,
        &player,
        PlayerPreset::ThirdPerson3d,
        true,
        &library,
    )?;
    let key = || K::WhenKeyPressed { key: "r".into() };
    let number = Value::number;

    let look = Visual::Sphere {
        color: "#E4572E".into(),
        radius: 0.25,
    };
    let ball = add(scene, "Ball", look, [-2.0, 2.25, -3.0]);
    scene.set_rigidbody(&ball, RigidbodySpec::default(), &library)?;
    let mut round = ColliderSpec::from_look();
    round.material_overrides.bounciness = Some(0.3);
    // The floor doesn't bounce, and by itself it would halve this.
    round.material_overrides.bounce_combine = Some(CombineMode::Maximum);
    scene.add_collider(&ball, round, &library)?;

    let sign = add(
        scene,
        "Sign",
        slab("#C58B4B", [1.4, 0.7, 0.08]),
        [2.0, 2.0, -3.0],
    );
    let body = RigidbodySpec {
        mass: MassSource::Explicit { mass: 1.0 },
        ..RigidbodySpec::default()
    };
    scene.set_rigidbody(&sign, body, &library)?;
    scene.add_collider(&sign, ColliderSpec::from_look(), &library)?;
    let mut hinge = ConstraintSpec::of(ConstraintKind::Hinge, mode);
    hinge.name = "hinge".into();
    hinge.anchor = [0.0, 0.45, 0.0];
    (hinge.axis, hinge.connected_axis) = ([1.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    hinge.motor = Motor {
        mode: MotorMode::Position,
        stiffness: 1.0,
        damping: 2.0,
        ..Motor::default()
    };
    scene.add_constraint(&sign, hinge, &library)?;

    // What it hangs from. It hinges on the world, so this is only to look at
    // and to bump into.
    for (name, size, at) in [
        ("Beam", [2.2, 0.14, 0.14], [2.0, 2.62, -3.0]),
        ("Left post", [0.14, 2.6, 0.14], [0.95, 1.3, -3.0]),
        ("Right post", [0.14, 2.6, 0.14], [3.05, 1.3, -3.0]),
    ] {
        let post = add(scene, name, slab("#6D6875", size), at);
        scene.add_collider(&post, ColliderSpec::from_look(), &library)?;
    }

    // R drops the ball again and gives the sign a push.
    let again = vec![
        key(),
        K::GoTo {
            x: number(-2.0),
            y: number(2.25),
            z: number(-3.0),
        },
        K::SetVelocity {
            x: number(0.0),
            y: number(0.0),
            z: number(0.0),
        },
    ];
    let push = vec![
        key(),
        K::SetVelocity {
            x: number(0.0),
            y: number(0.0),
            z: number(1.5),
        },
    ];
    for (id, kinds, fixed) in [(&ball, again, BALL), (&sign, push, SIGN)] {
        let actor = scene.actor_mut(id).ok_or("a prop went missing")?;
        actor.graph.strands = vec![strand(kinds)];
        actor.id = fixed.into();
    }
    scene.id = SCENE.into();
    (project.active_scene, project.default_scene) = (SCENE.into(), SCENE.into());
    project.physics.materials = library;
    project.physics.stamp();
    Ok(project)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_examples_are_of_its_props() {
        let project = build("Yard", Mode::ThreeD).unwrap();
        let all = files();
        let docs: Vec<_> = all
            .iter()
            .filter(|(path, _)| path.ends_with(crate::motions::EXTENSION))
            .collect();
        assert_eq!(docs.len(), 3);
        for (path, bytes) in docs {
            let doc: serde_json::Value = serde_json::from_slice(bytes).unwrap();
            let word = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
            let scene = project.scene(&word(&doc["prop"]["scene"])).expect(path);
            let actor = word(&doc["prop"]["actor"]);
            assert!(scene.actors.iter().any(|a| a.id == actor), "{path}");
            for trial in doc["trials"].as_array().unwrap() {
                let folder = path.rsplit_once('/').unwrap().0;
                let file = format!("{folder}/{}", word(&trial["track"]["file"]));
                assert!(all.iter().any(|(to, _)| *to == file), "{file}");
            }
            // What they were made with isn't given away.
            let text = String::from_utf8_lossy(bytes);
            assert!(!text.contains("truth"), "{path}");
        }
    }
}

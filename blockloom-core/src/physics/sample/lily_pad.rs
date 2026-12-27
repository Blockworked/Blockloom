//! A drawing and a model you can take apart in the editors.
use crate::blocks::{Instruction, InstructionKind as K, Strand};
use crate::project::{Actor, Project};
use crate::scene::{Mode, Visual};
use crate::value::Value;

const FROG: &str = "assets/Frog.png";
const ROCKET: &str = "assets/Rocket.glb";

pub const FILES: [(&str, &[u8]); 2] = [
    (
        FROG,
        include_bytes!("../../../../res/samples/lily-pad-launch/Frog.png"),
    ),
    (
        ROCKET,
        include_bytes!("../../../../res/samples/lily-pad-launch/Rocket.glb"),
    ),
];

fn controls(actor: &mut Actor, message: &str, key: &str, other: &str) {
    let switch = || K::SwitchScene {
        scene: Value::text(other),
        transition: Value::text("Cut"),
    };
    for (y, event, action) in [
        (
            12,
            K::WhenSceneStarts,
            K::Say {
                text: Value::text(message),
            },
        ),
        (154, K::WhenKeyPressed { key: key.into() }, switch()),
        (296, K::WhenClicked, switch()),
    ] {
        let stack = Strand::with_instructions(
            14,
            y,
            vec![Instruction::new(event), Instruction::new(action)],
        );
        actor.graph.strands.push(stack.into());
    }
}

pub fn build(name: &str, mode: Mode) -> Result<Project, String> {
    let mut project = Project::starter(name, Mode::TwoD);
    let pond = project.active_scene.clone();
    project.rename_scene(&pond, "Pond")?;
    project.world.background = "#173441".into();
    let mut frog = Actor::new(
        "Frog",
        Visual::Image {
            path: FROG.into(),
            size: [60., 60.],
        },
    );
    frog.components.placement_mut().position[1] = 40.;
    frog.components.placement_mut().scale = 5.;
    controls(&mut frog, "Space to launch!", "space", "Launch");
    let mut water = Actor::new(
        "Water",
        Visual::Rect {
            color: "#2D656C".into(),
            size: [760., 152.],
        },
    );
    water.components.placement_mut().position = [0., -137., -1.];
    project.actors = vec![frog, water];

    let launch = project.add_scene("Launch", Some(Mode::ThreeD));
    let mut rocket = Actor::new(
        "Rocket",
        Visual::Model {
            path: ROCKET.into(),
            tint: "#FFFFFF".into(),
            scale: [1.; 3],
            animation: String::new(),
        },
    );
    let pose = rocket.components.placement_mut();
    pose.position[1] = 2.25;
    pose.rotation[1] = 202.;
    pose.scale = 1.5;
    controls(&mut rocket, "R to return!", "r", "Pond");
    let ground = Actor::new(
        "Ground",
        Visual::Plane {
            color: "#3E4A5B".into(),
            size: [20., 20.],
        },
    );
    project.actors = vec![rocket, ground];
    let start = if mode.is_3d() { launch } else { pond };
    project.set_default_scene(&start)?;
    project.set_active_scene(&start)?;
    Ok(project)
}

#[test]
fn both_starting_points_have_click_and_key_controls_and_local_files() {
    let files = super::files("lily-pad-launch");
    for mode in [Mode::TwoD, Mode::ThreeD] {
        let project = build("Launch test", mode).unwrap();
        assert_eq!(project.default_scene, project.active_scene);
        assert_eq!(project.world.mode, mode);
        assert_eq!(project.scenes.len(), 2);
        for scene in &project.scenes {
            let actor = &scene.actors[0];
            let Some(Visual::Image { path, .. } | Visual::Model { path, .. }) = actor.visual()
            else {
                panic!("missing art");
            };
            assert!(
                files
                    .iter()
                    .any(|(name, data)| name == path && !data.is_empty())
            );
            let mut events = actor.graph.strands.iter().map(|s| &s.instructions[0].kind);
            assert!(matches!(events.next(), Some(K::WhenSceneStarts)));
            assert!(matches!(events.next(), Some(K::WhenKeyPressed { .. })));
            assert!(matches!(events.next(), Some(K::WhenClicked)));
        }
    }
}

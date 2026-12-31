//! Build as a temporary example in study 515. Its built-in mending rule owns regrowth.
use blockloom_core::{
    blocks::{Instruction, InstructionKind as K, Strand},
    components::{ActorComponent, CameraAttach, CameraView},
    creature::{
        kits::{Kit, Stuff},
        settle::settle,
    },
    pack::GamePack,
    physics::{ColliderShape, ColliderSpec},
    project::{self, Actor, Project},
    scene::{Mode, Visual},
    value::Value,
};
use std::{env, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    blockloom_core::init();
    let mut args = env::args_os().skip(1);
    let source = PathBuf::from(
        args.next()
            .ok_or("Missing source: supply the accepted folder")?,
    );
    let out = PathBuf::from(
        args.next()
            .ok_or("Missing output: supply a new directory")?,
    );
    let rig: serde_json::Value = serde_json::from_slice(&fs::read(source.join("rig.json"))?)?;
    let [(_, support)] = rig["roles"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, v)| v["function"] == "Support")
        .collect::<Vec<_>>()[..]
    else {
        return Err("Ambiguous foot: select a single Support template".into());
    };
    let mut sole = project::read_project_dir(&source)?
        .actor(support["actor"].as_str().unwrap())
        .unwrap()
        .clone();
    sole.components.remove("Collider");
    sole.components.set_visible(false);
    let Some(Visual::Model { path, .. }) = sole.visual() else {
        panic!()
    };
    fs::create_dir(&out)?;
    fs::create_dir_all(out.join("assets/creatures"))?;
    fs::copy(source.join(path), out.join(path))?;

    let mut project = Project::starter("Mossback", Mode::ThreeD);
    project.physics.stamp();
    let life = &mut project.living;
    life.clock.tick_millis = 250;
    life.clock.seed = 5;
    settle(life, Kit::Crawler, "Mossback", &Stuff::default(), None)?;
    life.regions[0].spread = 0.;
    life.rules
        .retain(|r| matches!(r.id.as_str(), "mossback_mend" | "rot"));
    assert_eq!(life.rules.len(), 2);
    let f = &mut life.creatures.as_mut().unwrap().families[0];
    f.starts[0].count = 1;
    f.starts[0].grown = 99;
    f.starts[0].varied = false;
    f.recipe.mind.moods.clear();
    f.recipe
        .parts
        .iter_mut()
        .find(|p| p.id == "foot")
        .unwrap()
        .look = sole.id.clone();

    let size = [24., 1., 24.];
    let mut floor = Actor::new(
        "Ground",
        Visual::Cuboid {
            color: "#57464b".into(),
            size,
        },
    );
    floor.components.placement_mut().position = [0., -0.5, 0.];
    floor.components.insert(ActorComponent::Collider {
        collider: ColliderSpec::new(ColliderShape::Box { size }),
    });

    let mut camera = Actor::blank("Player", Mode::ThreeD);
    camera.components.remove("Look");
    camera.components.placement_mut().position = [0., 0.32, 0.];
    camera.components.placement_mut().rotation[1] = args
        .next()
        .map_or(67., |v| v.to_str().unwrap().parse().unwrap());
    camera.components.insert(ActorComponent::Camera {
        camera: CameraAttach {
            view: CameraView::ThirdPerson,
            distance: args
                .next()
                .map_or(1.95, |v| v.to_str().unwrap().parse().unwrap()),
            pitch: 9.,
            offset: [0.; 3],
            fov: 39.,
        },
    });
    camera.graph.push_strand(Strand::with_instructions(
        0,
        0,
        vec![
            Instruction::new(K::WhenKeyPressed { key: "e".into() }),
            Instruction::new(K::Verb {
                verb: "living_hurt".into(),
                args: vec![
                    Value::text("mossback_1"),
                    Value::text("leg.0l"),
                    Value::number(99.),
                ],
            }),
        ],
    ));
    project.actors = vec![camera, floor, sole];
    project.world.background = "#223449".into();
    project.world.lighting.illuminance = 4800.;
    project.world.lighting.ambient_brightness = 530.;
    project.world.post.exposure_ev = 9.3;
    GamePack::new(project).write(&out.join("game.pack"))?;
    Ok(())
}

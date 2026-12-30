//! World generators in a running game: a new world every run is grown the
//! same by a client and its server, stands on real ground, and is gone when
//! the run stops.

use super::*;
use crate::engine::PhysicsPose;
use blockloom_core::components::ActorComponent;
use blockloom_core::corridor::kernel::Ends;
use blockloom_core::corridor::{measure, shelf};
use blockloom_core::physics::motor;
use blockloom_core::project::Project;
use blockloom_core::terrain::{TerrainSpec, store};
use blockloom_core::value::Evaluated;
use blockloom_core::vfs;
use blockloom_core::worldgen::Worldgen;
use std::path::{Path, PathBuf};

const LAND: &str = r#"{"version": 2, "climate": {"temperature": 0, "moisture": 0},
  "biomes": [{"name": "green",
    "terrain": {"type": "sum", "inputs": [14,
      {"type": "multiply", "inputs": [{"type": "noise2d", "scale": 60, "octaves": 3, "seed": "h"}, 14]},
      {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
    "materials": {"type": "solidity", "solid": "grass", "empty": "air"},
    "props": [{"id": "pines", "positions": {"type": "triangular", "spacing": 8, "jitter": 0.7, "seed": "p"}, "on": ["grass"], "chance": 0.7,
      "prop": {"type": "object", "name": "Pine", "radius": 1}}]}],
  "routes": [{"id": "road", "kind": "Road", "through": [[-40, -30], [35, 40]], "steep": 0.2}]}"#;

fn project(name: &str) -> (PathBuf, Project) {
    let dir = std::env::temp_dir().join(format!("blockloom-grow-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets/land.blockgen"), LAND).unwrap();
    let mut project =
        blockloom_core::physics::sample::build("first-person", "Land", Mode::ThreeD).unwrap();
    project.actors.retain(|a| a.name == "Player");
    project.actors[0].id = "Player".into();
    project.actors[0].graph = Default::default();
    let mut land = Actor::blank("Land", Mode::ThreeD);
    land.id = "land".into();
    land.components.remove("Look");
    let mut terrain = TerrainSpec {
        size: [120.0; 2],
        resolution: 129,
        ..TerrainSpec::default()
    };
    terrain.normalize();
    land.components.insert(ActorComponent::Terrain { terrain });
    land.components.insert(ActorComponent::Worldgen {
        worldgen: Box::new(Worldgen {
            graph: "assets/land.blockgen".into(),
            each_run: true,
            seed_from: "world".into(),
            ..Worldgen::default()
        }),
    });
    project.add_actor(land);
    project.globals.push(blockloom_core::blocks::VariableDef {
        name: "world".into(),
        value: Evaluated::Number(0.0),
    });
    (dir, project)
}

fn engine(dir: &Path, project: &Project) -> Engine {
    blockloom_core::value::register_blockloom_operators();
    let (_sender, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, Mode::ThreeD);
    engine.vm.load(project);
    engine.project = project.clone();
    engine.project_dir = Some(dir.to_path_buf());
    engine
}

fn grown(engine: &Engine) -> &blockloom_core::worldgen::Grown {
    let land = engine.project.actor("land").unwrap();
    let worldgen = land.components.worldgen().unwrap();
    worldgen.grown.as_deref().expect("it grew")
}

#[test]
fn a_run_gets_a_world_of_its_own_and_gives_it_back() {
    let (dir, project) = project("own");
    let mut client = engine(&dir, &project);
    crate::worldgen::begin(&mut client);
    let seed = grown(&client).seed;
    assert_ne!(seed, 0);
    assert!(client.project.actors.iter().any(|a| a.name == "Road road"));
    assert!(!dir.join("terrain").exists(), "nothing goes to disk");
    // Blocks can say which world it is.
    client.vm.load(&client.project.clone());
    crate::worldgen::tell_seeds(&client);
    assert_eq!(
        client.variables.read("", "world"),
        Evaluated::Number(seed as f64)
    );

    // Its server is told the seed and has the very same world.
    let mut server = engine(&dir, &project);
    server.world_seeds = client.world_seeds.clone();
    crate::worldgen::begin(&mut server);
    assert_eq!(server.project, client.project);

    // A number kept in the variable is the world a player goes back to.
    let mut later = engine(&dir, &project);
    later
        .variables
        .write("", "world", Evaluated::Number(seed as f64));
    crate::worldgen::begin(&mut later);
    assert_eq!(later.project, client.project);

    crate::worldgen::restore(&mut client);
    assert_eq!(client.project, project);
    let mut next = engine(&dir, &project);
    crate::worldgen::begin(&mut next);
    assert_ne!(grown(&next).seed, seed, "another run, another world");
    // Only the world being played is held.
    let heights = grown(&next).heights.clone();
    assert!(store::load(&dir, &heights).is_ok());
    vfs::release(&dir, |_| false);

    // Everybody in a multiplayer game stands on the saved land.
    let mut shared = project.clone();
    shared.multiplayer.enabled = true;
    let mut host = engine(&dir, &shared);
    crate::worldgen::begin(&mut host);
    assert_eq!(host.project, shared);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn the_new_land_is_solid_and_its_road_is_walked_from_end_to_end() {
    let (dir, mut project) = project("walk");
    for seed in [3, 4] {
        for actor in project.actors.iter_mut().filter(|a| a.id == "Player") {
            actor.components.placement_mut().position = [0.0, 60.0, 0.0];
        }
        let mut engine = engine(&dir, &project);
        engine.world_seeds = [("land".to_string(), seed)].into();
        crate::worldgen::begin(&mut engine);
        let road = engine
            .project
            .actors
            .iter()
            .find(|a| a.name == "Road road")
            .unwrap()
            .clone();
        let corridor = road.components.corridor().unwrap();
        let track = shelf::track(&dir, corridor, shelf::From::Shipped).unwrap();
        let on = measure::stood(&track, &road.placement());
        let place = |along: f64| {
            let pose = track.at(along, Ends::Clamp).unwrap();
            Vec3::from(on.out(pose.place).as_vec3().to_array())
        };
        let start = place(1.0) + Vec3::Y * 1.3;
        let player = engine.project.actor_mut("Player").unwrap();
        player.components.placement_mut().position = start.to_array();
        let land = engine.project.actor("land").unwrap().clone();
        let terrain = land.components.terrain().unwrap().clone();
        let field = store::heights_for(Some(&dir), &terrain);

        let mut app = headless(engine, Mode::ThreeD, true);
        // The terrain's own solid is built off to the side.
        for _ in 0..4 {
            app.update();
        }
        let at = |app: &App| {
            let entity = app.world().non_send::<Engine>().entities["Player"];
            app.world()
                .get::<PhysicsPose>(entity)
                .unwrap()
                .0
                .translation
        };
        let mut along = 1.0;
        let end = track.length() - 1.5;
        let mut ticks = 0;
        while along < end {
            ticks += 1;
            assert!(ticks < 6000, "seed {seed}: stuck {along} m along");
            let here = at(&app);
            while along < end && (place(along) - here).with_y(0.0).length() < 1.5 {
                along += 0.5;
            }
            let mut way = place(along) - here;
            way.y = 0.0;
            assert!(motor::walk(
                "Player",
                (way.normalize_or_zero() * 4.0).to_array()
            ));
            app.update();
            // Never through the road or the ground.
            let up = field
                .height_at(&terrain.shape(), here.x, here.z)
                .unwrap_or(0.0);
            assert!(
                here.y > up + 0.4,
                "seed {seed}: sank at {here}, ground {up}"
            );
        }
        vfs::release(&dir, |_| false);
    }
    std::fs::remove_dir_all(dir).ok();
}

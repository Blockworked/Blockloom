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
use blockloom_core::scene::Visual;
use blockloom_core::terrain::{ScatterLayer, TerrainSpec, store};
use blockloom_core::value::Evaluated;
use blockloom_core::vfs;
use blockloom_core::worldgen::skin::Skin;
use blockloom_core::worldgen::{Form, Worldgen};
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

/// A way that grew, as spots half a metre apart from its start to its end.
fn spots(dir: &Path, engine: &Engine, name: &str) -> Vec<Vec3> {
    let mut actors = engine.project.actors.iter();
    let road = actors.find(|a| a.name == name).expect("the way grew");
    let corridor = road.components.corridor().unwrap();
    let track = shelf::track(dir, corridor, shelf::From::Shipped).unwrap();
    let on = measure::stood(&track, &road.placement());
    let place = |along: f64| {
        let pose = track.at(along, Ends::Clamp).unwrap();
        Vec3::from(on.out(pose.place).as_vec3().to_array())
    };
    let last = (track.length() * 2.0) as usize;
    (0..=last).map(|n| place(n as f64 / 2.0)).collect()
}

fn feet(app: &App, player: &str) -> Vec3 {
    let entity = app.world().non_send::<Engine>().entities[player];
    let pose = app.world().get::<PhysicsPose>(entity).unwrap();
    pose.0.translation
}

/// Walks the player from spot to spot, and never through the ground.
fn follow(app: &mut App, player: &str, spots: &[Vec3], ground: impl Fn(Vec3) -> f32) {
    let mut next = 0;
    let mut ticks = 0;
    while next < spots.len() {
        ticks += 1;
        let here = feet(app, player);
        assert!(
            ticks < 9000,
            "stuck at {here} on the way to {}",
            spots[next]
        );
        while next < spots.len() && (spots[next] - here).with_y(0.0).length() < 1.5 {
            next += 1;
        }
        let Some(spot) = spots.get(next) else { break };
        let way = (*spot - here).with_y(0.0).normalize_or_zero() * 4.0;
        assert!(motor::walk(player, way.to_array()));
        app.update();
        let up = ground(here);
        assert!(here.y > up + 0.4, "sank at {here}, ground {up}");
    }
}

#[test]
fn a_world_nobody_looks_at_has_the_same_ground_and_trunks() {
    use crate::terrain::{Geometry, Nearby, TerrainCollider, paint};
    use bevy_rapier3d::prelude as rp;
    let (dir, mut project) = project("unseen");
    let tree = ScatterLayer {
        spacing: 9.0,
        collide: true,
        ..ScatterLayer::default()
    };
    let bush = ScatterLayer {
        collide: false,
        ..tree.clone()
    };
    let land = project.actor_mut("land").unwrap();
    land.components.remove("Worldgen");
    let Some(ActorComponent::Terrain { terrain }) = land.components.get_mut("Terrain") else {
        unreachable!()
    };
    terrain.scatter = vec![tree, bush];
    let terrain = terrain.clone();
    let geometry = std::sync::Arc::new(Geometry::build(Some(&dir), &terrain));
    let drawn = paint(Some(&dir), &terrain, geometry, Nearby::Actors(Vec::new())).scatter;
    assert!(drawn[0].len() > 50, "{}", drawn[0].len());

    let mut app = headless(engine(&dir, &project), Mode::ThreeD, true);
    let solids = |app: &mut App| {
        app.update();
        app.update();
        let world = app.world_mut();
        let grounds = world.query::<&TerrainCollider>().iter(world).count();
        let root = world.non_send::<Engine>().entities["land"];
        let mut all = world.query::<(&ChildOf, &rp::Collider)>();
        let hung = all.iter(world).filter(|(of, _)| of.parent() == root);
        (grounds, hung.count())
    };
    assert_eq!(solids(&mut app), (1, 1 + drawn[0].len()));

    // The land changes under a run, and then stops being solid at all.
    let change = |app: &mut App, to: &dyn Fn(&mut TerrainSpec)| {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        let land = engine.project.actor_mut("land").unwrap();
        let Some(ActorComponent::Terrain { terrain }) = land.components.get_mut("Terrain") else {
            unreachable!()
        };
        to(terrain);
    };
    change(&mut app, &|t| t.scatter.clear());
    assert_eq!(solids(&mut app), (1, 1));
    change(&mut app, &|t| t.collision = false);
    assert_eq!(solids(&mut app), (0, 0));
    std::fs::remove_dir_all(dir).ok();
}

/// A server and a built game have to agree with the editor on every trunk, so
/// all three grow rules from the same saved document.
#[test]
fn rules_grow_the_same_trunks_in_a_game_nobody_looks_at_and_in_a_pack() {
    use bevy_rapier3d::prelude as rp;
    use blockloom_core::pack::GamePack;
    use blockloom_core::terrain::ecology::stands::Land;
    use blockloom_core::terrain::ecology::{Around, EcologyRule, RulePreset, Stands};
    let (dir, mut project) = project("rules");
    let rocks = ScatterLayer {
        name: "Rocks".into(),
        spacing: 11.0,
        collide: true,
        seed: 5,
        ..ScatterLayer::default()
    };
    let trees = ScatterLayer {
        name: "Trees".into(),
        spacing: 4.0,
        seed: 6,
        rules: vec![EcologyRule::preset(RulePreset::Shelter, "Rocks")],
        ..rocks.clone()
    };
    let land = project.actor_mut("land").unwrap();
    land.components.remove("Worldgen");
    let Some(ActorComponent::Terrain { terrain }) = land.components.get_mut("Terrain") else {
        unreachable!()
    };
    terrain.scatter = vec![rocks, trees];
    let spec = terrain.clone();
    let around = Around::of(&project.actors, "land", Some(&dir));
    let stands = Stands::grow(&Land::load(Some(&dir), &spec, around).site(), None);
    let full = |layer: usize| {
        stands.scatter[layer]
            .iter()
            .filter(|p| !p.instances.is_empty())
    };
    let patches = full(0).count() + full(1).count();
    assert!(full(1).count() > 3, "{}", full(1).count());

    let count = |project: &Project| {
        let mut app = headless(engine(&dir, project), Mode::ThreeD, true);
        app.update();
        app.update();
        let world = app.world_mut();
        let root = world.non_send::<Engine>().entities["land"];
        let mut all = world.query::<(&ChildOf, &rp::Collider)>();
        let hung = all.iter(world).filter(|(of, _)| of.parent() == root);
        // A compound's shapes: one for every trunk of its patch.
        hung.filter_map(|(_, solid)| Some(solid.as_compound()?.shapes().count()))
            .fold((0, 0), |(bodies, trunks), n| (bodies + 1, trunks + n))
    };
    let trunks = stands.instances(0).count() + stands.instances(1).count();
    assert_eq!(count(&project), (patches, trunks));

    let pack = serde_json::to_string(&GamePack::new(project.clone())).unwrap();
    let pack: GamePack = serde_json::from_str(&pack).unwrap();
    assert_eq!(count(&pack.project), (patches, trunks));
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
        let road = spots(&dir, &engine, "Road road");
        let player = engine.project.actor_mut("Player").unwrap();
        player.components.placement_mut().position = (road[2] + Vec3::Y * 1.3).to_array();
        let land = engine.project.actor("land").unwrap().clone();
        let terrain = land.components.terrain().unwrap().clone();
        let field = store::heights_for(Some(&dir), &terrain);

        let mut app = headless(engine, Mode::ThreeD, true);
        app.update();
        follow(&mut app, "Player", &road[2..road.len() - 3], |p| {
            let up = field.height_at(&terrain.shape(), p.x, p.z);
            up.unwrap_or(0.0)
        });
        vfs::release(&dir, |_| false);
    }
    std::fs::remove_dir_all(dir).ok();
}

/// The sample as it is played: from the first cottages along the road and in
/// at the inn's door, in the valley saved with it and in two new ones.
#[test]
fn the_sketched_valley_is_walked_to_its_inn_whatever_the_seed() {
    use blockloom_core::physics::sample;
    let dir = std::env::temp_dir().join(format!("blockloom-sketched-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, bytes) in sample::files("sketched-valley") {
        let file = dir.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }
    let project = sample::build("sketched-valley", "Valley", Mode::ThreeD).unwrap();
    let id = |name: &str| {
        let mut actors = project.actors.iter();
        actors.find(|a| a.name == name).unwrap().id.clone()
    };
    let (player, valley) = (id("Player"), id("Valley"));
    for seed in [7, 2, 48_213] {
        let mut engine = engine(&dir, &project);
        engine.world_seeds = [(valley.clone(), seed)].into();
        crate::worldgen::begin(&mut engine);
        let mut way = spots(&dir, &engine, "Road road");
        let inn = engine.project.actors.iter().find(|a| a.name == "Inn");
        let inn = Vec3::from(inn.unwrap().placement().position);
        // To the door in its south side, and in.
        way.extend([Vec3::Z * 7.0, Vec3::Z * 4.5, Vec3::Z * 1.5].map(|v| inn + v));
        let land = engine.project.actor(&valley).unwrap().clone();
        let terrain = land.components.terrain().unwrap().clone();
        let field = store::heights_for(Some(&dir), &terrain);
        let base = land.placement().position[1];

        let mut app = headless(engine, Mode::ThreeD, true);
        app.update();
        for _ in 0..90 {
            app.update();
        }
        let start = feet(&app, &player);
        let stands = |p: Vec3| {
            let up = field.height_at(&terrain.shape(), p.x, p.z);
            up.unwrap_or(-100.0) + base
        };
        assert!(
            start.y - stands(start) < 1.6,
            "seed {seed}: landed at {start}"
        );
        follow(&mut app, &player, &way, stands);
        let here = feet(&app, &player);
        assert!(
            (here - inn).with_y(0.0).length() < 3.2 && here.y > inn.y + 0.8,
            "seed {seed}: at {here}, the inn at {inn}"
        );
        let far = ["metres", player.as_str(), "Inn"].map(|a| Evaluated::Text(a.into()));
        let far = blockloom_core::verbs::read("corridor_route", &far).unwrap();
        assert!(far.as_number().unwrap() < 9.0, "seed {seed}: {far:?}");
        vfs::release(&dir, |_| false);
    }
    std::fs::remove_dir_all(dir).ok();
}

/// A hill with a tunnel right through it that goes up and down.
const TUNNEL: &str = r#"{"version": 2, "climate": {"temperature": 0, "moisture": 0},
  "caves": [{"points": [[-60, 11, 6], [-20, 9, 6], [20, 13, 6], [60, 10, 6]], "radius": 4, "wander": 0}],
  "biomes": [{"name": "hill", "materials": {"type": "solidity", "solid": "rock"},
    "terrain": {"type": "sum", "inputs": [26,
      {"type": "multiply", "inputs": [{"type": "noise2d", "scale": 40, "octaves": 2, "seed": "h"}, 6]},
      {"type": "multiply", "inputs": [{"type": "y"}, -1]}]}}]}"#;

fn other(project: &mut Project, dir: &Path, graph: &str, form: Form) {
    std::fs::write(dir.join("assets/land.blockgen"), graph).unwrap();
    let land = project.actor_mut("land").unwrap();
    land.components.remove("Terrain");
    let mut spec = land.components.worldgen().unwrap().clone();
    (spec.form, spec.size) = (form, [96.0, 40.0, 64.0]);
    land.components.insert(ActorComponent::Worldgen {
        worldgen: Box::new(spec),
    });
}

#[test]
fn a_tunnel_of_a_new_solid_world_is_walked_under_its_hill() {
    let (dir, mut project) = project("tunnel");
    other(&mut project, &dir, TUNNEL, Form::Solid);
    let mut engine = engine(&dir, &project);
    engine.world_seeds = [("land".to_string(), 12)].into();
    crate::worldgen::begin(&mut engine);
    assert!(engine.project.actors.len() > 6);
    let me = engine.project.actor("land").unwrap();
    let skin = Skin::read(&[&dir], &engine.project.actors, me).unwrap();
    // The tunnel's floor and its roof: the ground under the hill's two.
    let between = |x: f32| {
        let over = skin.over(x + 0.013, 6.017);
        assert_eq!(over.len(), 4, "a tunnel under a hill at {x}: {over:?}");
        [over[1].height, over[2].height]
    };
    let player = engine.project.actor_mut("Player").unwrap();
    player.components.placement_mut().position = [-44.0, between(-44.0)[0] + 1.3, 6.0];
    let mut app = headless(engine, Mode::ThreeD, true);
    for n in 0..4 {
        app.update();
        let e = app.world().non_send::<Engine>().entities["Player"];
        println!(
            "AT {n} {:?}",
            app.world().get::<PhysicsPose>(e).map(|p| p.0.translation)
        );
    }
    let at = |app: &App| {
        let entity = app.world().non_send::<Engine>().entities["Player"];
        let pose = app.world().get::<PhysicsPose>(entity).unwrap();
        pose.0.translation
    };
    let mut ticks = 0;
    loop {
        let here = at(&app);
        if here.x > 44.0 {
            break;
        }
        // On its floor all along: never through that, never out on the hill.
        let [floor, roof] = between(here.x);
        assert!(
            here.y > floor + 0.4 && here.y < roof,
            "out of the tunnel at {here}, floor {floor}, roof {roof}"
        );
        ticks += 1;
        assert!(ticks < 3000, "stuck at {here}");
        let way = Vec3::new(4.0, 0.0, 6.0 - here.z);
        assert!(motor::walk("Player", (way.normalize() * 4.0).to_array()));
        app.update();
    }
    vfs::release(&dir, |_| false);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn balls_come_to_rest_on_the_tiles_a_run_grew() {
    let (dir, _) = project("tiles");
    // The hill's top is near the middle of the map, the tunnel far under it.
    let graph = TUNNEL.replace("26", "30");
    let mut project = Project::starter("Level", Mode::TwoD);
    project.actors.clear();
    let mut land = Actor::blank("Land", Mode::TwoD);
    land.id = "land".into();
    let mut map: blockloom_core::material::Tilemap = serde_json::from_str(
        r#"{"tile_size": [16, 16], "solid": true, "autotiles": [
            {"name": "Rock", "rules": [{"mask": 85, "tile": 3}]}]}"#,
    )
    .unwrap();
    map.resize(64, 64);
    land.components.set_visual(Visual::Tilemap { tilemap: map });
    land.components.insert(ActorComponent::Body {
        physics: blockloom_core::scene::Physics {
            body: blockloom_core::scene::BodyKind::Static,
            ..Default::default()
        },
    });
    land.components.insert(ActorComponent::Worldgen {
        worldgen: Box::new(Worldgen {
            graph: "assets/land.blockgen".into(),
            each_run: true,
            floor: 20.0,
            ..Worldgen::default()
        }),
    });
    project.add_actor(land);
    other(&mut project, &dir, &graph, Form::Side);
    let across = [-300.0f32, -40.0, 210.0];
    for (n, x) in across.iter().enumerate() {
        let mut ball = Actor::new(
            "Ball",
            Visual::Circle {
                color: "#FFFFFF".into(),
                radius: 6.0,
            },
        );
        ball.id = format!("ball{n}");
        ball.components.placement_mut().position = [*x, 500.0, 0.0];
        ball.components.insert(ActorComponent::Body {
            physics: blockloom_core::scene::Physics {
                body: blockloom_core::scene::BodyKind::Dynamic,
                lock_rotation: true,
                ..Default::default()
            },
        });
        project.add_actor(ball);
    }
    let mut engine = engine(&dir, &project);
    engine.world_seeds = [("land".to_string(), 12)].into();
    crate::worldgen::begin(&mut engine);
    let Some(Visual::Tilemap { tilemap }) = engine.project.actor("land").unwrap().visual() else {
        panic!("the map is gone")
    };
    let map = tilemap.clone();
    let count = |t: i32| map.tiles.iter().filter(|v| **v == t).count();
    assert!(
        count(3) > 900 && count(-1) > 900,
        "{} {}",
        count(3),
        count(-1)
    );
    let mut app = headless(engine, Mode::TwoD, true);
    for _ in 0..400 {
        app.update();
    }
    for (n, x) in across.iter().enumerate() {
        let entity = app.world().non_send::<Engine>().entities[&format!("ball{n}")];
        let at = app.world().get::<Transform>(entity).unwrap().translation;
        let column = map.cell_at_local([*x, 0.0]).unwrap().0;
        let top = (0..map.height).find(|j| map.tile_at(column, *j) == Some(3));
        let edge = map.cell_center_local(column, top.unwrap())[1] + 8.0;
        assert!(
            (at.x - x).abs() < 24.0 && at.y > edge - 40.0 && at.y < edge + 40.0,
            "ball {n} at {at}, ground {edge}"
        );
    }
    std::fs::remove_dir_all(dir).ok();
}

use super::*;
use crate::components::ActorComponent;
use crate::corridor::{Corridor, Preset, measure};
use crate::prefab;
use crate::scene::{Mode, Visual};
use crate::terrain::store;
use crate::terrain::{ScatterLayer, TerrainSpec};
use std::collections::{BTreeMap, BTreeSet};

/// Hills over a sea, pines on the grass, huts on level ground and a road
/// across.
const LAND: &str = r#"{"version": 2, "transition": 10,
  "climate": {"temperature": {"type": "noise2d", "scale": 90, "seed": "t"}, "moisture": 0},
  "exports": {"hills": {"type": "sum", "inputs": [14,
    {"type": "multiply", "inputs": [{"type": "noise2d", "scale": 60, "octaves": 3, "seed": "h"}, 16]}]}},
  "biomes": [
    {"name": "green", "temperature": [-1, 0.1],
     "terrain": {"type": "sum", "inputs": [{"type": "import", "name": "hills"}, {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
     "materials": {"type": "solidity", "solid": "grass", "empty": {"type": "horizontal", "top": 8, "material": "water"}},
     "props": [{"id": "pines", "positions": {"type": "triangular", "spacing": 7, "jitter": 0.7, "seed": "p"}, "on": ["grass"], "chance": 0.7,
        "prop": {"type": "object", "name": "Pine", "scale": [0.8, 1.4], "radius": 1}}]},
    {"name": "bare", "temperature": [0.1, 1],
     "terrain": {"type": "sum", "inputs": [{"type": "import", "name": "hills"}, 2, {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
     "materials": {"type": "solidity", "solid": "sand", "empty": {"type": "horizontal", "top": 8, "material": "water"}}}],
  "structures": [{"name": "huts", "spacing": 64, "seed": "huts", "floor": [9, 60], "rotate": true, "bed": 5,
     "pieces": [{"type": "prefab", "file": "assets/Hut.blockprefab"}]}],
  "routes": [{"id": "road", "kind": "Road", "through": [[-80, -60], [70, 80]], "steep": 0.2}]}"#;

mod solid;
mod tiles;

struct Folder(std::path::PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn cuboid(name: &str, size: [f32; 3], at: [f32; 3]) -> Actor {
    let mut actor = Actor::new(
        name,
        Visual::Cuboid {
            color: "#A07040".into(),
            size,
        },
    );
    actor.components.placement_mut().position = at;
    actor
}

fn project(graph: &str) -> (Folder, Vec<Actor>) {
    let dir = std::env::temp_dir().join(format!("blockloom-grow-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets/land.blockgen"), graph).unwrap();
    // A hut off its own origin, with a chimney hung off it.
    let hut = cuboid("Hut", [6.0, 4.0, 4.0], [0.0, 2.0, 0.0]);
    let mut roof = cuboid("Roof", [7.0, 1.0, 5.0], [0.0, 4.5, 0.0]);
    roof.components.set_parent(&hut.id);
    prefab::write_members(&dir, "assets/Hut.blockprefab", &hut, &[roof]).unwrap();
    let mut land = Actor::blank("Land", Mode::ThreeD);
    land.id = "land".into();
    land.components.remove("Look");
    land.components.insert(ActorComponent::Terrain {
        terrain: TerrainSpec {
            size: [200.0; 2],
            resolution: 129,
            ..TerrainSpec::default()
        },
    });
    land.components.insert(ActorComponent::Worldgen {
        worldgen: Box::new(Worldgen {
            graph: "assets/land.blockgen".into(),
            seed: 5,
            ..Worldgen::default()
        }),
    });
    (Folder(dir), vec![land])
}

fn run(dir: &Folder, actors: &mut Vec<Actor>, seed: Option<i64>) -> Report {
    let place = Place {
        dir: Some(&dir.0),
        actors,
    };
    let growth = grow(place, "land", seed).unwrap();
    store::put(&dir.0, &growth.files).unwrap();
    growth.apply(actors);
    growth.report
}

fn terrain(actors: &[Actor]) -> &TerrainSpec {
    actors[0].components.terrain().unwrap()
}

fn ground(dir: &Folder, actors: &[Actor], x: f32, z: f32) -> f32 {
    let spec = terrain(actors);
    let field = store::heights_for(Some(&dir.0), spec);
    field.height_at(&spec.shape(), x, z).unwrap()
}

fn roots(actors: &[Actor]) -> Vec<&Actor> {
    let hut = |a: &&Actor| a.name == "Hut";
    actors.iter().filter(hut).collect()
}

fn text(actors: &[Actor]) -> String {
    serde_json::to_string(actors).unwrap()
}

#[test]
fn a_graph_becomes_land_with_everything_on_it() {
    let (dir, mut actors) = project(LAND);
    let report = run(&dir, &mut actors, None);
    let spec = terrain(&actors);
    let layers: Vec<&str> = spec.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(
        layers.iter().copied().collect::<BTreeSet<_>>(),
        ["Grass", "Sand"].into()
    );
    assert!(
        report.covers.iter().all(|(_, share)| *share > 0.05),
        "{report:?}"
    );
    assert!(
        report.ground[1] < spec.height && report.ground[1] > 18.0,
        "{report:?}"
    );
    assert!(report.water > 0.005, "{report:?}");

    // Pines on dry grass, as many as the report says, off the road and huts.
    let pines = store::load_spots(&dir.0, &spec.scatter[0].placed).unwrap();
    assert_eq!(report.things, [("Pine".to_string(), pines.len())]);
    assert!(pines.len() > 100, "{}", pines.len());
    let huts = roots(&actors);
    assert!(
        huts.len() >= 3 && huts.len() == report.buildings,
        "{report:?}"
    );
    for hut in &huts {
        let at = hut.placement().position;
        let up = ground(&dir, &actors, at[0], at[2]);
        assert!(
            (at[1] - up).abs() < 0.1,
            "a hut stands on its ground: {at:?} {up}"
        );
        // Its corners are level with it.
        let turn = glam::Quat::from_rotation_y(hut.placement().rotation[1].to_radians());
        for corner in [(-3.0, -2.0), (3.0, 2.0), (-3.0, 2.0), (3.0, -2.0)] {
            let off = turn * glam::vec3(corner.0, 0.0, corner.1);
            let (dx, dz) = (off.x, off.z);
            let corner = ground(&dir, &actors, at[0] + dx, at[2] + dz);
            assert!((corner - up).abs() < 0.1, "{corner} {up}");
        }
        assert!(
            pines
                .iter()
                .all(|p| (p.at[0] - at[0]).hypot(p.at[1] - at[2]) > 2.0)
        );
        assert_eq!(hut.parent(), Some("land"));
        let link = prefab::link(hut).unwrap();
        assert_eq!(link.source.path, "assets/Hut.blockprefab");
    }
    // Read back as an example, each is one hut and not one for every part.
    let seen = super::seen::Seen::read(&[&dir.0], &actors, "land").unwrap();
    assert_eq!(seen.built.len(), huts.len());
    // Each roof came along, over its own hut.
    let roofs: Vec<&Actor> = actors.iter().filter(|a| a.name == "Roof").collect();
    assert_eq!(roofs.len(), huts.len());
    for roof in roofs {
        let hut = actors
            .iter()
            .find(|a| Some(a.id.as_str()) == roof.parent())
            .unwrap();
        let [a, b] = [hut, roof].map(|a| a.placement().position);
        assert!((b[1] - a[1] - 2.5).abs() < 1e-3 && (b[0] - a[0]).hypot(b[2] - a[2]) < 1e-3);
    }

    // The sea lies at the graph's height.
    let sea = actors
        .iter()
        .find(|a| a.components.water().is_some())
        .unwrap();
    assert!((sea.placement().position[1] - 8.0).abs() < 0.06);

    // A road from end to end, baked, no steeper than asked and on the ground.
    assert_eq!(report.ways.len(), 1, "{report:?}");
    let way = &report.ways[0];
    assert!(way.metres > 190.0 && way.steepest < 0.21, "{way:?}");
    let road = actors.iter().find(|a| a.name == "Road road").unwrap();
    let corridor = road.components.corridor().unwrap();
    assert!(!corridor.is_draft());
    for [x, y, z] in along(&dir, corridor, &road.placement(), 5) {
        let up = ground(&dir, &actors, x, z);
        assert!(up <= y + 0.12, "ground over the road at {x}, {z}: {up} {y}");
    }
}

#[test]
fn a_seed_grows_one_world_and_another_seed_another() {
    let (dir, actors) = project(LAND);
    let mut grown = BTreeMap::new();
    for seed in [5, 6, 5] {
        let mut mine = actors.clone();
        run(&dir, &mut mine, Some(seed));
        let text = text(&mine);
        if let Some(before) = grown.insert(seed, text.clone()) {
            assert!(before == text, "seed {seed} grew twice the same");
        }
    }
    assert_ne!(grown[&5], grown[&6]);
    // Going there and back leaves nothing behind.
    let mut mine = actors.clone();
    run(&dir, &mut mine, Some(5));
    run(&dir, &mut mine, Some(6));
    run(&dir, &mut mine, Some(5));
    let order = |text: &str| -> BTreeSet<String> {
        let list: Vec<serde_json::Value> = serde_json::from_str(text).unwrap();
        list.iter().map(|a| a.to_string()).collect()
    };
    assert_eq!(order(&text(&mine)), order(&grown[&5]));
    // The document can be saved and read without looking changed.
    let mut read: Vec<Actor> = serde_json::from_str(&text(&mine)).unwrap();
    let report = run(&dir, &mut read, Some(5));
    assert_eq!(report.yours, 0);
    assert_eq!(order(&text(&read)), order(&grown[&5]));
}

#[test]
fn what_you_changed_stays_yours() {
    let (dir, mut actors) = project(LAND);
    run(&dir, &mut actors, None);
    let ids: Vec<String> = roots(&actors).iter().map(|a| a.id.clone()).collect();
    // One hut moved, one repainted, one deleted with its roof.
    let find = |actors: &mut Vec<Actor>, id: &str| actors.iter().position(|a| a.id == id).unwrap();
    let k = find(&mut actors, &ids[0]);
    actors[k].components.placement_mut().position[0] += 3.0;
    let moved = actors[k].placement();
    actors.retain(|a| a.id != ids[1] && a.parent() != Some(ids[1].as_str()));
    // And a tower built by hand on the same land.
    let mut tower = cuboid("Tower", [3.0, 20.0, 3.0], [40.0, 20.0, 40.0]);
    tower.components.set_parent("land");
    actors.push(tower);

    let report = run(&dir, &mut actors, None);
    assert_eq!(report.yours, 2);
    let there = actors.iter().find(|a| a.id == ids[0]).unwrap();
    assert_eq!(there.placement(), moved);
    assert!(
        !actors.iter().any(|a| a.id == ids[1]),
        "a deleted hut stays gone"
    );
    assert!(actors.iter().any(|a| a.name == "Tower"));
    // Another seed's huts come and go around them.
    run(&dir, &mut actors, Some(9));
    assert!(actors.iter().any(|a| a.id == ids[0]));
    assert!(
        !actors.iter().any(|a| a.id == ids[2]),
        "another seed's hut makes way"
    );
    run(&dir, &mut actors, Some(5));
    assert!(actors.iter().any(|a| a.id == ids[2]));
    assert!(!actors.iter().any(|a| a.id == ids[1]));
    assert_eq!(actors.iter().filter(|a| a.id == ids[0]).count(), 1);
}

#[test]
fn brush_strokes_and_kept_land_survive_growing_again() {
    use crate::terrain::sculpt::{Brush, BrushOp, BrushTarget, Editable, Stroke, set_target};
    let (dir, mut actors) = project(LAND);
    run(&dir, &mut actors, None);
    let stroke = |actors: &mut Vec<Actor>, x: f32, z: f32| {
        let Some(ActorComponent::Terrain { terrain }) = actors[0].components.get_mut("Terrain")
        else {
            unreachable!()
        };
        let mut grids = Editable::load(Some(&dir.0), terrain);
        let stroke = Stroke {
            brush: Brush {
                op: BrushOp::Raise,
                radius: 9.0,
                strength: 1.0,
                ..Brush::default()
            },
            stamps: vec![[x, z]; 40],
        };
        grids.apply(&terrain.shape(), &stroke).unwrap();
        let name = store::save(&dir.0, &grids.grid(BrushTarget::Heights).unwrap()).unwrap();
        set_target(terrain, BrushTarget::Heights, name);
    };
    let (x, z) = (-20.0, 40.0);
    let bare = ground(&dir, &actors, x, z);
    stroke(&mut actors, x, z);
    let raised = ground(&dir, &actors, x, z) - bare;
    assert!(raised > 1.0, "{raised}");

    let report = run(&dir, &mut actors, None);
    assert!(report.strokes > 0.0);
    assert!((ground(&dir, &actors, x, z) - bare - raised).abs() < 0.02);
    // Twice over it is still one stroke, and it rides another seed's ground.
    run(&dir, &mut actors, None);
    assert!((ground(&dir, &actors, x, z) - bare - raised).abs() < 0.02);
    let mut plain = project(LAND).1;
    run(&dir, &mut plain, Some(8));
    run(&dir, &mut actors, Some(8));
    let ride = ground(&dir, &actors, x, z) - ground(&dir, &plain, x, z);
    assert!((ride - raised).abs() < 0.05, "{ride} {raised}");
    let far = ground(&dir, &actors, 60.0, -60.0) - ground(&dir, &plain, 60.0, -60.0);
    assert!(far.abs() < 0.01, "{far}");

    // A kept area keeps its land exactly and lets the rest change.
    let held = ground(&dir, &actors, x, z);
    let old = ground(&dir, &actors, 60.0, -60.0);
    let Some(ActorComponent::Worldgen { worldgen }) = actors[0].components.get_mut("Worldgen")
    else {
        unreachable!()
    };
    worldgen.kept.push(Kept {
        at: [x, z],
        size: [30.0; 2],
        ..Kept::default()
    });
    let before: Vec<store::Spot> = {
        let spots = store::load_spots(&dir.0, &terrain(&actors).scatter[0].placed).unwrap();
        spots
            .into_iter()
            .filter(|s| (s.at[0] - x).abs() < 15.0 && (s.at[1] - z).abs() < 15.0)
            .collect()
    };
    run(&dir, &mut actors, Some(21));
    assert!((ground(&dir, &actors, x, z) - held).abs() < 0.01);
    assert!((ground(&dir, &actors, 60.0, -60.0) - old).abs() > 0.05);
    let after = store::load_spots(&dir.0, &terrain(&actors).scatter[0].placed).unwrap();
    assert!(
        before.iter().all(|s| after.contains(s)),
        "its trees stay too"
    );
    run(&dir, &mut actors, Some(22));
    assert!((ground(&dir, &actors, x, z) - held).abs() < 0.02);
}

#[test]
fn a_road_drawn_by_hand_shapes_whatever_grows_under_it() {
    let (dir, mut actors) = project(LAND);
    let mut corridor = Corridor::starter(Preset::Path);
    corridor.source.path =
        crate::corridor::Path::through([[-40.0, 9.0, 0.0], [0.0, 10.0, 10.0], [40.0, 9.0, 0.0]]);
    corridor.settle(&dir.0, crate::corridor::Look::Source);
    let mut walk = Actor::blank("Walk", Mode::ThreeD);
    walk.components.remove("Look");
    walk.components.insert(ActorComponent::Corridor {
        corridor: Box::new(corridor.clone()),
    });
    walk.components.set_parent("land");
    let id = walk.id.clone();
    actors.push(walk);
    let (_plain, bare) = project(LAND);
    let mut cut = 0.0f32;
    for seed in [1, 2, 3] {
        run(&dir, &mut actors, Some(seed));
        let mut without = bare.clone();
        run(&dir, &mut without, Some(seed));
        for [x, y, z] in along(&dir, &corridor, &Default::default(), 3) {
            let up = ground(&dir, &actors, x, z);
            assert!(up < y + 0.1, "seed {seed} at {x}: {up} over {y}");
            cut = cut.max(ground(&dir, &without, x, z) - up);
        }
        let mine = actors.iter().find(|a| a.id == id).unwrap();
        assert_eq!(mine.components.corridor(), Some(&corridor));
    }
    assert!(cut > 2.0, "it cut through hills: {cut}");
}

/// Places along a corridor, every `step` metres.
fn along(
    dir: &Folder,
    corridor: &Corridor,
    at: &crate::scene::Placement,
    step: usize,
) -> Vec<[f32; 3]> {
    use crate::corridor::{kernel::Ends, shelf};
    let track = shelf::track(&dir.0, corridor, shelf::From::Shipped).unwrap();
    let on = measure::stood(&track, at);
    (0..track.length() as usize)
        .step_by(step)
        .map(|metres| {
            let pose = track.at(metres as f64, Ends::Clamp).unwrap();
            on.out(pose.place).as_vec3().to_array()
        })
        .collect()
}

/// Land falling to a sea with rivers cut into it.
const RIVERS: &str = r#"{"version": 2, "transition": 0, "climate": {"temperature": 0, "moisture": 0},
  "exports": {"land": {"type": "sum", "inputs": [16, {"type": "multiply", "inputs": [{"type": "x"}, 0.1]},
     {"type": "multiply", "inputs": [{"type": "noise2d", "scale": 70, "seed": "h"}, 5]}]}},
  "biomes": [{"name": "l", "terrain": {"type": "sum", "inputs": [{"type": "import", "name": "land"}, {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
     "materials": {"type": "solidity", "solid": "grass", "empty": {"type": "horizontal", "top": 8, "material": "water"}}}],
  "rivers": [{"height": {"type": "import", "name": "land"}, "sea": 7, "spacing": 48, "width": [2, 6], "depth": 3, "water": {"depth": 2}, "bed": "mud"}],
  "caves": [{"points": [[0, 4, 0], [20, 4, 20]], "radius": 2}]}"#;

#[test]
fn rivers_lie_in_their_beds_and_run_down_to_the_sea() {
    let (dir, mut actors) = project(RIVERS);
    let report = run(&dir, &mut actors, None);
    assert!(report.rivers >= 2, "{report:?}");
    assert!(
        report.notes.iter().any(|n| n.contains("caves")),
        "{report:?}"
    );
    let (mut wet, mut total) = (0, 0.0);
    for actor in actors.iter().filter(|a| a.name.starts_with("River")) {
        let corridor = actor.components.corridor().unwrap();
        assert!(
            actor.components.get("Collider").is_none(),
            "water isn't solid"
        );
        let mut last = f32::MAX;
        for [x, y, z] in along(&dir, corridor, &actor.placement(), 3) {
            assert!(y <= last + 0.35, "it runs down: {y} after {last}");
            last = y;
            let deep = y - ground(&dir, &actors, x, z);
            assert!(deep > 0.0, "it lies in its bed: {deep} at {x}, {z}");
            total += deep;
            wet += 1;
        }
    }
    assert!(total / wet as f32 > 0.7, "{}", total / wet as f32);
    assert!(wet > 20, "{wet}");
}

#[test]
fn a_graph_it_cannot_grow_says_why() {
    let bad = |graph: &str, part: &str| {
        let (dir, actors) = project(graph);
        let place = Place {
            dir: Some(&dir.0),
            actors: &actors,
        };
        let why = grow(place, "land", None).unwrap_err();
        assert!(why.contains(part), "{why}");
    };
    bad(
        &LAND.replace("Hut.blockprefab", "Hut.blockworld"),
        "made of cubes",
    );
    bad(
        &LAND.replace("Hut.blockprefab", "Gone.blockprefab"),
        "Gone.blockprefab",
    );
    bad(
        &LAND.replace("\"version\": 2", "\"version\": 9"),
        "newer version",
    );
    let four = r#"{"version": 2, "climate": {"temperature": 0, "moisture": 0}, "biomes": [{"name": "a", "terrain": 1,
        "materials": {"type": "queue", "queue": ["a", "b", "c", "d", "e"]}}]}"#;
    bad(four, "no layer called e");
    // Ways and things that don't fit are left out and said so.
    let (dir, mut actors) = project(&LAND.replace("\"Road\"", "\"Tram\""));
    let report = run(&dir, &mut actors, None);
    assert!(report.ways.is_empty() && report.notes.iter().any(|n| n.contains("Tram")));
}

#[test]
fn your_own_layers_and_scatter_are_matched_by_name() {
    let (dir, mut actors) = project(LAND);
    let Some(ActorComponent::Terrain { terrain }) = actors[0].components.get_mut("Terrain") else {
        unreachable!()
    };
    terrain.layers[0].name = "SAND".into();
    terrain.layers.push(crate::terrain::TerrainLayer {
        name: "Rock".into(),
        rules: crate::terrain::LayerRules {
            enabled: true,
            slope: [24.0, 90.0],
            ..Default::default()
        },
        ..Default::default()
    });
    terrain.scatter.push(ScatterLayer {
        name: "Boulders".into(),
        ..ScatterLayer::default()
    });
    let own = terrain.scatter[0].clone();
    let report = run(&dir, &mut actors, None);
    let spec = super::tests::terrain(&actors);
    let layers: Vec<&str> = spec.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(layers, ["SAND", "Rock", "Grass"]);
    assert_eq!(
        spec.scatter[0], own,
        "a layer the graph never names is left alone"
    );
    // The slope rule works on ground the graph covered.
    let rock = report.covers.iter().find(|c| c.0 == "Rock").unwrap().1;
    assert!(rock > 0.01 && rock < 0.6, "{report:?}");
}

#[test]
fn growing_holds_everything_a_player_needs_without_a_disk() {
    let (dir, actors) = project(LAND);
    let place = Place {
        dir: Some(&dir.0),
        actors: &actors,
    };
    let growth = grow(place, "land", Some(77)).unwrap();
    crate::vfs::hold(&dir.0, growth.files.iter().cloned());
    let mut grown = actors.clone();
    growth.apply(&mut grown);
    assert!(!dir.0.join("terrain").exists(), "nothing was written");
    let spec = terrain(&grown);
    let field = store::heights_for(Some(&dir.0), spec);
    assert!(field.range().1 > 0.2);
    assert!(
        !store::load_spots(&dir.0, &spec.scatter[0].placed)
            .unwrap()
            .is_empty()
    );
    let road = grown.iter().find(|a| a.name == "Road road").unwrap();
    let corridor = road.components.corridor().unwrap();
    crate::corridor::shelf::solid(&dir.0, corridor, crate::corridor::shelf::From::Shipped).unwrap();
    crate::vfs::release(&dir.0, |_| false);
    assert!(store::load_spots(&dir.0, &spec.scatter[0].placed).is_err());
}

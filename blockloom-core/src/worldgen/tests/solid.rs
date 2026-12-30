//! A graph as 3D ground: what one height a spot could never hold.

use super::super::skin::Skin;
use super::*;
use crate::physics::cook::{FolderCollision, MeshKind, Source, lookup::CollisionLookup};
use crate::physics::spec::ColliderShape;

/// Hills with a tunnel through them, a floating slab, lamps on every floor,
/// huts and a road.
const CRAG: &str = r#"{"version": 2,
  "climate": {"temperature": 0, "moisture": 0},
  "exports": {"up": {"type": "multiply", "inputs": [{"type": "y"}, -1]}},
  "caves": [{"points": [[-60, 9, 4], [0, 8, 0], [60, 9, -4]], "radius": 5}],
  "biomes": [{"name": "crag",
     "terrain": {"type": "max", "inputs": [
        {"type": "sum", "inputs": [20, {"type": "import", "name": "up"},
          {"type": "multiply", "inputs": [{"type": "noise2d", "scale": 50, "octaves": 2, "seed": "h"}, 7]}]},
        {"type": "min", "inputs": [
          {"type": "sum", "inputs": [{"type": "y"}, -34]},
          {"type": "sum", "inputs": [40.5, {"type": "import", "name": "up"}]},
          {"type": "sum", "inputs": [14, {"type": "multiply", "inputs": [-1, {"type": "positions_cell",
            "positions": {"type": "list", "points": [[24, 0, 24]]}, "max_distance": 60, "default": 60, "flat": true}]}]}]}]},
     "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
        {"type": "depth", "layers": [{"thickness": 2, "material": "moss"}]}, "rock"]}},
     "props": [{"id": "lamps", "positions": {"type": "grid", "spacing": 6, "jitter": 0.8, "seed": "l"}, "chance": 0.5,
        "prop": {"type": "object", "name": "assets/Hut.blockprefab", "scale": [0.05, 0.1], "radius": 0.4}}]}],
  "structures": [{"name": "huts", "spacing": 48, "seed": "huts", "floor": [12, 30], "rotate": true, "bed": 4,
     "pieces": [{"type": "prefab", "file": "assets/Hut.blockprefab"}]}],
  "routes": [{"id": "pass", "kind": "Road", "through": [[-50, -40], [50, -30]], "steep": 0.3}]}"#;

fn crag() -> (Folder, Vec<Actor>) {
    let (dir, mut actors) = project(CRAG);
    actors[0].components.remove("Terrain");
    set(&mut actors, |spec| {
        spec.form = Form::Solid;
        spec.size = [128.0, 48.0, 128.0];
    });
    (dir, actors)
}

fn set(actors: &mut [Actor], change: impl FnOnce(&mut Worldgen)) {
    let component = actors[0].components.get_mut("Worldgen");
    let Some(ActorComponent::Worldgen { worldgen }) = component else {
        unreachable!()
    };
    change(worldgen);
}

/// The ground as it is drawn, which has to be what it collides as.
fn skin(dir: &Folder, actors: &[Actor]) -> Skin {
    let lookup = FolderCollision::new(&dir.0, Source::Cook);
    let mut chunks = 0;
    for actor in actors.iter().filter(|a| a.name.starts_with("Ground ")) {
        let Some(Visual::Model { path, .. }) = actor.visual() else {
            panic!("{} isn't drawn", actor.name)
        };
        let collider = actor.components.colliders().next().unwrap();
        assert_eq!(collider.rotation, [0.0, 180.0, 0.0], "as a model is turned");
        let Some(ColliderShape::TriangleMesh { mesh }) = collider.shape() else {
            panic!("{} has nothing to stand on", actor.name)
        };
        assert_eq!(mesh, path);
        let cooked = lookup.cooked(mesh, MeshKind::Triangles, &Default::default());
        assert!(cooked.unwrap().stats().triangles > 0);
        chunks += 1;
    }
    assert!(chunks > 8, "{chunks}");
    Skin::read(&[&dir.0], actors, &actors[0]).unwrap()
}

fn heights(skin: &Skin, x: f32, z: f32) -> Vec<f32> {
    let over = skin.over(x, z);
    // Into the ground and out of it by turns.
    assert!(
        over.iter().enumerate().all(|(n, c)| c.out == (n % 2 == 1)),
        "{x} {z} {over:?}"
    );
    over.iter().map(|c| c.height).collect()
}

#[test]
fn a_graph_becomes_solid_ground_with_caves_and_islands() {
    let (dir, mut actors) = crag();
    let report = run(&dir, &mut actors, None);
    let all = skin(&dir, &actors);
    // Closed: whoever goes into it comes out again.
    for k in 0..14_400 {
        let (x, z) = ((k % 120 - 60) as f32 + 0.013, (k / 120 - 60) as f32 + 0.017);
        assert_eq!(heights(&all, x, z).len() % 2, 0, "a hole at {x} {z}");
    }
    // Under the island: floor, tunnel, hill, island.
    let over = heights(&all, 24.3, 24.2);
    assert_eq!(over.len() % 2, 0, "{over:?}");
    let [bottom, top] = [over[over.len() - 2], over[over.len() - 1]];
    assert!(
        (bottom - 34.0).abs() < 0.1 && (top - 40.5).abs() < 0.1,
        "{over:?}"
    );
    let through = heights(&all, 1.3, 0.2);
    assert_eq!(through.len(), 4, "a tunnel under a hill: {through:?}");
    assert!(
        (through[1] - 3.0).abs() < 0.3 && (through[2] - 13.0).abs() < 0.3,
        "{through:?}"
    );

    // Lamps stand on hills, in the tunnel and on the island.
    let lamps: Vec<_> = actors
        .iter()
        .filter(|a| {
            a.name.starts_with("Hut") && a.placement().scale < 0.5 && prefab::link(a).is_some()
        })
        .map(|a| a.placement().position)
        .collect();
    assert_eq!(
        report.things,
        [("assets/Hut.blockprefab".to_string(), lamps.len())]
    );
    let (mut deep, mut high) = (0, 0);
    for [x, y, z] in &lamps {
        // The prefab's own middle stands over its foot.
        let near = heights(&all, x + 0.013, z + 0.017)
            .into_iter()
            .map(|h| (h - y).abs())
            .fold(f32::MAX, f32::min);
        assert!(
            near < 0.6,
            "{near} at {x} {y} {z}: {:?}",
            heights(&all, x + 0.013, z + 0.017)
        );
        deep += usize::from(*y < 6.0);
        high += usize::from(*y > 33.0);
    }
    assert!(
        deep > 3 && high > 5,
        "{deep} deep, {high} high of {}",
        lamps.len()
    );

    // Huts on level ground, and a road on ground that comes up to it.
    assert!(report.buildings > 1, "{report:?}");
    let huts = actors.iter().filter(|a| {
        a.name.starts_with("Hut") && a.placement().scale > 0.5 && prefab::link(a).is_some()
    });
    for hut in huts {
        let [x, y, z] = hut.placement().position;
        for (dx, dz) in [
            (1.613, 1.317),
            (-1.613, 1.317),
            (1.613, -1.317),
            (-1.613, -1.317),
        ] {
            let near = heights(&all, x + dx, z + dz)
                .into_iter()
                .map(|h| (h - y).abs())
                .fold(f32::MAX, f32::min);
            assert!(
                near < 0.25,
                "{near} under a corner at {x} {y} {z}: {:?}",
                heights(&all, x + dx, z + dz)
            );
        }
    }
    assert_eq!(report.ways.len(), 1, "{:?}", report.notes);
    let road = actors
        .iter()
        .find(|a| a.components.corridor().is_some())
        .unwrap();
    let track = crate::corridor::kernel::compile(
        &road.components.corridor().unwrap().source,
        &Default::default(),
    )
    .unwrap()
    .track;
    let at = glam::Vec3::from(road.placement().position);
    let mut worst = 0.0f32;
    for step in 2..(track.length() / 2.0) as usize - 2 {
        let p = track
            .at(step as f64 * 2.0, crate::corridor::kernel::Ends::Clamp)
            .unwrap()
            .place;
        let p = at + p.as_vec3();
        let top = heights(&all, p.x, p.z)
            .into_iter()
            .filter(|h| *h < p.y + 3.0)
            .fold(f32::MIN, f32::max);
        // The ground lies just under the road: never through it, never far.
        assert!(top < p.y + 0.02, "{top} over the road at {p}");
        worst = worst.max(p.y - top);
    }
    assert!(worst < 0.7, "{worst}");
}

#[test]
fn a_solid_repeats_itself_and_leaves_yours_alone() {
    let (dir, mut actors) = crag();
    let first = run(&dir, &mut actors, None);
    let before = text(&actors);
    let again = run(&dir, &mut actors, None);
    assert_eq!(text(&actors), before);
    assert_eq!(first.covers, again.covers);
    let share =
        |report: &Report, name: &str| report.covers.iter().find(|(n, _)| n == name).unwrap().1;
    assert!(
        share(&first, "Moss") > 0.4 && share(&first, "Rock") > 0.1,
        "{first:?}"
    );

    // A hut moved by hand stays there through another seed; the ground, all
    // of it, is the new one's.
    let hut = actors
        .iter_mut()
        .find(|a| {
            a.name.starts_with("Hut") && a.placement().scale > 0.5 && prefab::link(a).is_some()
        })
        .unwrap();
    hut.components.placement_mut().position[1] += 3.0;
    let (id, at) = (hut.id.clone(), hut.placement());
    let files = |actors: &[Actor]| -> BTreeSet<String> {
        let models = actors.iter().filter_map(|a| match a.visual() {
            Some(Visual::Model { path, .. }) => Some(path.clone()),
            _ => None,
        });
        models.collect()
    };
    let was = files(&actors);
    let other = run(&dir, &mut actors, Some(77));
    assert_eq!(other.yours, 1);
    assert_eq!(actors.iter().find(|a| a.id == id).unwrap().placement(), at);
    // Only the island, which no seed changes, is the same mesh.
    let now = files(&actors);
    let gone = was.difference(&now).count();
    assert!(gone > 12 && was.len() - gone < 5, "{gone} of {}", was.len());

    // The store keeps the meshes a project stands on, and lets others go.
    let mut project = crate::project::Project::starter("Crag", Mode::ThreeD);
    project.actors = actors.clone();
    let keep = store::kept_names(&project);
    assert_eq!(store::prune(&dir.0, &keep).unwrap(), gone);
    assert!(files(&actors).iter().all(|f| dir.0.join(f).is_file()));
}

#[test]
fn a_solid_says_what_it_cannot_be() {
    let (_dir, mut actors) = crag();
    let mut attempt = |change: &dyn Fn(&mut Worldgen)| {
        let was = actors.clone();
        set(&mut actors, change);
        let place = Place {
            dir: Some(&_dir.0),
            actors: &actors,
        };
        let out = grow(place, "land", None).map(|g| g.report);
        actors = was;
        out
    };
    let huge = attempt(&|s| s.size = [2000.0, 500.0, 2000.0]).unwrap_err();
    assert!(huge.contains("too big"), "{huge}");
    let high = attempt(&|s| s.floor = 400.0).unwrap_err();
    assert!(high.contains("no ground here"), "{high}");
    // A longer step covers more land with as many cells.
    let wide = attempt(&|s| (s.metres, s.size) = (2.0, [256.0, 96.0, 256.0])).unwrap();
    assert!(wide.ground[1] > 60.0, "{wide:?}");
}

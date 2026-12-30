//! A graph as tiles, cut through from the side and seen from above.

use super::*;
use crate::material::{TileAnimation, Tilemap};
use crate::tilemap::{AutotileMode, AutotileRule, AutotileSet};

fn set(name: &str, tiles: &[(u8, i32)]) -> AutotileSet {
    let rules = tiles.iter().map(|(mask, tile)| AutotileRule {
        mask: *mask,
        tile: *tile,
    });
    AutotileSet {
        name: name.into(),
        mode: AutotileMode::Edge,
        rules: rules.collect(),
    }
}

/// Grass has a tile of its own under open air, and water moves.
fn map() -> Tilemap {
    let mut map = Tilemap {
        tile_size: [16.0, 16.0],
        solid: true,
        passable: vec![20, 21, 30],
        sheet_columns: 10,
        sheet_rows: 10,
        autotiles: vec![
            set("Grass", &[(1 | 4 | 16 | 64, 1), (4 | 16 | 64, 2)]),
            set("Stone", &[(1 | 4 | 16 | 64, 5)]),
            set("Water", &[(1 | 4 | 16 | 64, 20)]),
            set("Path", &[(1 | 4 | 16 | 64, 30)]),
            set("Bush", &[(1 | 4 | 16 | 64, 40)]),
        ],
        animations: vec![TileAnimation {
            tile: 20,
            frames: vec![20, 21],
            fps: 4.0,
        }],
        ..blank()
    };
    map.resize(160, 80);
    map
}

fn blank() -> Tilemap {
    serde_json::from_str("{}").unwrap()
}

/// Hills with a tunnel, a pond, bushes and huts, for a plane or from above.
const PATCH: &str = r#"{"version": 2,
  "climate": {"temperature": 0, "moisture": 0},
  "caves": [{"points": [[-90, -14, 0], [0, -16, 0], [90, -14, 0]], "radius": 4}],
  "biomes": [{"name": "patch",
     "terrain": {"type": "sum", "inputs": [
        {"type": "multiply", "inputs": [{"type": "noise2d", "scale": 40, "octaves": 2, "seed": "h"}, 14]},
        {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
     "materials": {"type": "solidity", "solid": {"type": "queue", "queue": [
        {"type": "depth", "layers": [{"thickness": 2, "material": "grass"}]}, "stone"]},
        "empty": {"type": "horizontal", "top": -5, "material": "water"}},
     "props": [
       {"id": "bushes", "positions": {"type": "PLACES", "spacing": 5, "jitter": 0.9, "seed": "b"}, "on": ["grass"], "chance": 0.8,
        "prop": {"type": "object", "name": "Bush", "radius": 0.5}},
       {"id": "lamps", "positions": {"type": "PLACES", "spacing": 9, "jitter": 0.9, "seed": "l"}, "chance": 1,
        "prop": {"type": "object", "name": "assets/Lamp.blockprefab"}}]}],
  "structures": [{"name": "huts", "positions": {"type": "PLACES", "spacing": 40, "jitter": 0.5, "seed": "huts"}, "floor": [-4, 30],
     "pieces": [{"type": "prefab", "file": "assets/Shed.blockprefab"}]}],
  "routes": [{"id": "lane", "kind": "Path", "through": [[-70, -30], [70, 30]], "steep": 0.6}]}"#;

fn flat(name: &str, size: [f32; 2], up: f32) -> Actor {
    let mut actor = Actor::new(
        name,
        Visual::Rect {
            color: "#A07040".into(),
            size,
        },
    );
    actor.components.placement_mut().position = [0.0, up, 0.0];
    actor
}

fn world(form: Form) -> (Folder, Vec<Actor>) {
    let places = if form == Form::Side { "row" } else { "grid" };
    let mut graph = PATCH.replace("PLACES", places);
    if form == Form::Side {
        // Low enough to leave the tunnel dry.
        graph = graph.replace("\"top\": -5", "\"top\": -30");
    }
    let (dir, mut actors) = project(&graph);
    // Pictures that stand on their feet: 48 wide and 32 high, and a lamp.
    let mut wall = flat(
        "Wall",
        [48.0, 32.0],
        if form == Form::Side { 16.0 } else { 0.0 },
    );
    let mut foot = Actor::blank("Shed", Mode::TwoD);
    foot.components.remove("Look");
    wall.components.set_parent(&foot.id);
    prefab::write_members(&dir.0, "assets/Shed.blockprefab", &foot, &[wall]).unwrap();
    let lamp = flat("Lamp", [8.0, 8.0], 0.0);
    prefab::write_members(&dir.0, "assets/Lamp.blockprefab", &lamp, &[]).unwrap();
    let land = &mut actors[0];
    land.components.remove("Terrain");
    land.components
        .set_visual(Visual::Tilemap { tilemap: map() });
    let mut spec = land.components.worldgen().unwrap().clone();
    spec.form = form;
    land.components.insert(ActorComponent::Worldgen {
        worldgen: Box::new(spec),
    });
    (dir, actors)
}

fn tiles(actors: &[Actor]) -> &Tilemap {
    let Some(Visual::Tilemap { tilemap }) = actors[0].visual() else {
        panic!("no map")
    };
    tilemap
}

fn paint(actors: &mut [Actor], at: [u32; 2], tile: i32) {
    let Some(Visual::Tilemap { tilemap }) = actors[0].visual() else {
        panic!("no map")
    };
    let mut tilemap = tilemap.clone();
    tilemap.set_tile(at[0], at[1], tile);
    actors[0].components.set_visual(Visual::Tilemap { tilemap });
}

fn named<'a>(actors: &'a [Actor], name: &str) -> Vec<&'a Actor> {
    let is = |a: &&Actor| a.name.starts_with(name) && prefab::link(a).is_some();
    actors.iter().filter(is).collect()
}

/// The tile under a spot of the map's own space.
fn at(map: &Tilemap, x: f32, y: f32) -> i32 {
    let (i, j) = map.cell_at_local([x, y]).unwrap();
    map.tile_at(i, j).unwrap()
}

#[test]
fn a_side_view_cuts_through_hills_caves_and_ponds() {
    let (dir, mut actors) = world(Form::Side);
    let report = run(&dir, &mut actors, None);
    let map = tiles(&actors);
    let filled = |i: u32, j: u32| map.tile_at(i, j).unwrap() >= 0;
    let mut hollow = 0;
    for i in 0..map.width {
        let top = (0..map.height).find(|j| filled(i, *j)).unwrap();
        let tile = map.tile_at(i, top).unwrap();
        // Grass at the top shows its own edge, unless a bush or water does.
        assert!([2, 40, 20].contains(&tile), "{tile} at {i} {top}");
        // The tunnel is open under it, with ground over and below.
        let roof = (top..map.height).find(|j| map.tile_at(i, *j) == Some(5));
        let roof = roof.unwrap_or(top);
        hollow += usize::from((roof..map.height).any(|j| !filled(i, j)));
        assert!(filled(i, map.height - 1));
    }
    // But where a valley cuts into it.
    assert!(hollow > 110, "{hollow}");
    let share = |name: &str| {
        report
            .covers
            .iter()
            .find(|(n, _)| n == name)
            .map_or(0.0, |c| c.1)
    };
    assert!(share("Grass") > 0.02 && share("Stone") > 0.2, "{report:?}");
    assert!(report.tiles && report.notes.iter().any(|n| n.contains("ways are left out")));

    // Bushes became tiles, lamps stand in the cave as prefabs, sheds on land.
    let bushes = map.tiles.iter().filter(|t| **t == 40).count();
    let lamps = named(&actors, "Lamp");
    let sheds = named(&actors, "Shed");
    assert_eq!(
        report.things,
        [
            ("Bush".to_string(), bushes),
            ("assets/Lamp.blockprefab".to_string(), lamps.len())
        ]
    );
    assert!(
        bushes > 8 && lamps.len() > 8 && sheds.len() == report.buildings && sheds.len() > 1,
        "{report:?}"
    );
    let mut deep = 0;
    for lamp in &lamps {
        let [x, y, z] = lamp.placement().position;
        assert!(
            at(map, x, y + 1.0) < 0 && at(map, x, y - 1.0) >= 0,
            "{x} {y}"
        );
        deep += usize::from((1..20).any(|k| at(map, x, y + 1.0 + k as f32 * 16.0) >= 0));
        assert_eq!(z, 1.0, "drawn over the tiles");
    }
    assert!(deep > 5 && deep < lamps.len(), "{deep} in the tunnel");
    for shed in &sheds {
        let [x, y, _] = shed.placement().position;
        assert!(
            at(map, x, y - 1.0) >= 0 && ![40, 20].contains(&at(map, x, y + 1.0)),
            "{x} {y}"
        );
    }
}

#[test]
fn a_view_from_above_shows_covers_and_paths_round_water() {
    let (dir, mut actors) = world(Form::Above);
    let report = run(&dir, &mut actors, None);
    let map = tiles(&actors);
    assert!(map.tiles.iter().all(|t| *t >= 0));
    assert!(report.water > 0.03 && report.water < 0.5, "{report:?}");
    let sheds = named(&actors, "Shed");
    assert!(
        sheds.len() > 2 && sheds.len() == report.buildings,
        "{report:?}"
    );
    assert_eq!(report.ways.len(), 1, "{:?}", report.notes);

    // The path runs from one end to the other without a gap, off every shed.
    let half = [map.width as i32 / 2, map.height as i32 / 2];
    let is_path =
        |[i, j]: [i32; 2]| i >= 0 && j >= 0 && map.tile_at(i as u32, j as u32) == Some(30);
    let near = |[x, z]: [i32; 2]| {
        let all = (0..map.height as i32).flat_map(|j| (0..map.width as i32).map(move |i| [i, j]));
        let to = [x + half[0], z + half[1]];
        let far = |c: &[i32; 2]| (c[0] - to[0]).pow(2) + (c[1] - to[1]).pow(2);
        all.filter(|c| is_path(*c)).min_by_key(far).unwrap()
    };
    let (from, to) = (near([-70, -30]), near([70, 30]));
    let mut seen = BTreeSet::from([from]);
    let mut open = vec![from];
    while let Some([i, j]) = open.pop() {
        for next in [[i + 1, j], [i - 1, j], [i, j + 1], [i, j - 1]] {
            if is_path(next) && seen.insert(next) {
                open.push(next);
            }
        }
    }
    assert!(seen.contains(&to), "the path stops short");
    let wet = report.ways[0].bridged;
    assert!(wet < 12.0, "{wet} tiles over water");
    for shed in &sheds {
        let [x, y, _] = shed.placement().position;
        for (dx, dy) in [
            (0.0, 0.0),
            (20.0, 12.0),
            (-20.0, 12.0),
            (20.0, -12.0),
            (-20.0, -12.0),
        ] {
            assert_ne!(at(map, x + dx, y + dy), 30, "a path through a shed");
        }
    }
}

#[test]
fn a_map_repeats_itself_and_keeps_what_was_painted() {
    for form in [Form::Side, Form::Above] {
        let (dir, mut actors) = world(form);
        run(&dir, &mut actors, None);
        let once = text(&actors);
        assert_eq!(run(&dir, &mut actors, None).strokes, 0.0);
        assert_eq!(text(&actors), once);

        // A sign painted in the sky or on the ground, and a hole dug.
        paint(&mut actors, [80, 3], 77);
        paint(&mut actors, [40, 78], -1);
        let report = run(&dir, &mut actors, Some(9));
        assert!(
            (report.strokes * 12800.0 - 2.0).abs() < 0.01,
            "{}",
            report.strokes
        );
        let map = tiles(&actors);
        assert_eq!(
            (map.tile_at(80, 3), map.tile_at(40, 78)),
            (Some(77), Some(-1))
        );
        let moved = |a: &[Actor], b: &[Actor]| {
            let (a, b) = (tiles(a), tiles(b));
            a.tiles.iter().zip(&b.tiles).filter(|(a, b)| a != b).count()
        };
        let first: Vec<Actor> = serde_json::from_str(&once).unwrap();
        assert!(
            moved(&first, &actors) > 300,
            "another seed is another world"
        );

        // An area kept whole, and the first seed's world back around it.
        let mut spec = actors[0].components.worldgen().unwrap().clone();
        spec.kept = vec![Kept {
            name: "Camp".into(),
            at: [320.0, 0.0],
            size: [160.0, 320.0],
            fade: 0.0,
        }];
        actors[0].components.insert(ActorComponent::Worldgen {
            worldgen: Box::new(spec),
        });
        let camp = |actors: &[Actor]| -> Vec<Option<i32>> {
            let map = tiles(actors);
            let cells = (30..50).flat_map(|j| (96..104).map(move |i| (i, j)));
            cells.map(|(i, j)| map.tile_at(i, j)).collect()
        };
        let before = camp(&actors);
        run(&dir, &mut actors, Some(5));
        assert_eq!(camp(&actors), before);
        assert_eq!(tiles(&actors).tile_at(80, 3), Some(77));
    }
}

#[test]
fn a_map_says_which_names_it_lacks() {
    let (dir, mut actors) = world(Form::Above);
    let draft = |actors: &[Actor], from: &str, to: &str| {
        let text = std::fs::read_to_string(dir.0.join("assets/land.blockgen")).unwrap();
        let place = Place {
            dir: Some(&dir.0),
            actors,
        };
        grow_from(place, "land", None, Some(&text.replace(from, to))).map(|g| g.report)
    };
    let lava = draft(&actors, "\"stone\"]}", "\"lava\"]}").unwrap_err();
    assert!(
        lava.contains("no tile set called lava") && lava.contains("Bush"),
        "{lava}"
    );
    // A plain number is that tile of the sheet.
    let numbered = draft(&actors, "\"material\": \"grass\"", "\"material\": \"57\"").unwrap();
    assert!(
        numbered
            .covers
            .iter()
            .any(|(n, share)| n == "tile" && *share > 0.2),
        "{numbered:?}"
    );
    actors[0].components.remove("Look");
    let bare = draft(&actors, "", "").unwrap_err();
    assert!(bare.contains("give its actor one"), "{bare}");
}

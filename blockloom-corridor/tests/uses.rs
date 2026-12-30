//! What others read off a corridor: the ground under it, the things set
//! along it, the ways between corridors, and the file it is drawn from.

use blockloom_corridor::network::{Leg, Line};
use blockloom_corridor::*;
use std::collections::{BTreeMap, BTreeSet};

fn along(places: &[[f32; 3]], preset: Preset) -> Source {
    Source {
        path: Path::through(places.iter().copied()),
        profile: preset.profile(),
        ..Source::default()
    }
}

fn bake(source: &Source) -> Bake {
    compile(source, &Inputs::default()).unwrap_or_else(|t| panic!("{t}"))
}

const HILL: [[f32; 3]; 5] = [
    [0.0, 0.0, 0.0],
    [10.0, 3.0, -40.0],
    [-15.0, 8.0, -80.0],
    [20.0, 4.0, -130.0],
    [60.0, 2.0, -140.0],
];

fn print(source: &Source) -> Footprint {
    let rule = FootprintRule {
        half: None,
        fade: 5.0,
        height: -0.4,
    };
    Footprint::new(&bake(source).track, rule, |p| {
        [p[0] + 100.0, p[1], p[2] - 7.0]
    })
}

#[test]
fn the_ground_is_asked_to_meet_the_deck_and_let_go_beside_it() {
    let source = along(&HILL, Preset::Road);
    let bake = bake(&source);
    let print = print(&source);
    for i in 1..20 {
        let pose = bake
            .track
            .at(bake.stats.length * f64::from(i) / 20.0, Ends::Usual)
            .unwrap();
        for (right, weight) in [(0.0, 1.0), (3.0, 1.0), (-3.0, 1.0), (6.0, 0.5), (9.5, 0.0)] {
            let p = pose.beside(right, 0.0);
            let found = print.at(p.x + 100.0, p.z - 7.0);
            if weight == 0.0 {
                assert!(found.is_empty(), "{found:?}");
                continue;
            }
            let [found] = found[..] else {
                panic!("{found:?}")
            };
            assert!((found.right - right).abs() < 0.1, "{found:?} {right}");
            assert!((found.along - pose.along).abs() < 0.5);
            assert!((found.weight - weight).abs() < 0.1, "{found:?}");
            if weight == 1.0 {
                assert!((found.height - (p.y - 0.4)).abs() < 0.05);
            }
        }
    }
}

#[test]
fn a_world_made_in_squares_is_the_world_made_at_once() {
    let print = print(&along(&HILL, Preset::River));
    let size = 16.0;
    let tiles = print.tiles(size);
    let (lo, hi) = print.bounds();
    let mut held = 0;
    let mut z = lo[1] - 20.0;
    while z < hi[1] + 20.0 {
        let mut x = lo[0] - 20.0;
        while x < hi[0] + 20.0 {
            let tile = [(x / size).floor() as i32, (z / size).floor() as i32];
            let found = print.at(x, z);
            // A square that isn't listed has nothing in it.
            assert!(tiles.contains(&tile) || found.is_empty());
            held += found.len();
            x += 1.7;
        }
        z += 1.3;
    }
    assert!(held > 1000);
}

/// What the ground generator would write for one square.
fn made(print: &Footprint, tile: [i32; 2], size: f64) -> Vec<Vec<Influence>> {
    (0..64)
        .map(|i| {
            let at = |k: i32, j: i32| (f64::from(k) + (f64::from(j) + 0.5) / 8.0) * size;
            print.at(at(tile[0], i % 8), at(tile[1], i / 8))
        })
        .collect()
}

#[test]
fn an_edit_names_every_square_it_changes() {
    let size = 8.0;
    let before = along(&HILL, Preset::Road);
    let mut edits: Vec<Source> = Vec::new();
    for i in 0..5 {
        let mut moved = before.clone();
        moved.path.knots[i].at[0] += 9.0;
        edits.push(moved);
        // Only wider, or only narrower: the path stays where it was.
        for width in [1.8, 0.4] {
            let mut sized = before.clone();
            sized.path.knots[i].width = width;
            edits.push(sized);
        }
    }
    let was = print(&before);
    let (mut only_new, mut only_old) = (0, 0);
    for edit in &edits {
        let now = print(edit);
        let changed = Footprint::changed(Some(&was), Some(&now), size);
        let everywhere: BTreeSet<[i32; 2]> = (-10..30)
            .flat_map(|x| (-30..10).map(move |z| [x, z]))
            .collect();
        for tile in everywhere {
            if made(&was, tile, size) != made(&now, tile, size) {
                assert!(changed.contains(&tile), "{tile:?} changed unnamed");
                only_new += usize::from(!now.tiles(size).contains(&tile));
                only_old += usize::from(!was.tiles(size).contains(&tile));
            }
        }
    }
    // Looking only at where it is, or only at where it was, misses some.
    assert!(only_new > 0 && only_old > 0, "{only_new} {only_old}");
}

#[test]
fn things_go_where_their_distance_says() {
    let mut source = along(&[[0.0; 3], [0.0, 0.0, -50.0]], Preset::Rails);
    source.attachments = vec![
        Attachment {
            name: "Sleeper".into(),
            every: 0.6,
            offset: [0.0, -0.02],
            shape: AttachShape::Box {
                size: [2.4, 0.14, 0.25],
                surface: "Gravel".into(),
            },
            solid: true,
            ..Attachment::default()
        },
        Attachment {
            name: "Buffer".into(),
            start: 50.0,
            shape: AttachShape::Box {
                size: [2.0, 1.0, 0.4],
                surface: String::new(),
            },
            ..Attachment::default()
        },
        Attachment {
            name: "Post".into(),
            every: 10.0,
            fit: false,
            start: 5.0,
            stop: 2.0,
            offset: [2.5, 0.0],
            both_sides: true,
            ..Attachment::default()
        },
    ];
    let baked = bake(&source);
    let places = |i: usize| -> Vec<f64> {
        baked
            .placed
            .iter()
            .filter(|p| p.attachment == i)
            .map(|p| -p.place.z)
            .collect()
    };
    let sleepers = places(0);
    // 50 m at about 0.6 m comes to 83 gaps, stretched to end on the end.
    assert_eq!(sleepers.len(), 84);
    assert!((sleepers[83] - 50.0).abs() < 1e-9 && sleepers[0] == 0.0);
    assert!(
        sleepers
            .windows(2)
            .all(|w| (w[1] - w[0] - 50.0 / 83.0).abs() < 1e-6)
    );
    assert_eq!(places(1), [50.0]);
    assert_eq!(
        places(2),
        [5.0, 5.0, 15.0, 15.0, 25.0, 25.0, 35.0, 35.0, 45.0, 45.0]
    );
    assert!(
        baked
            .placed
            .iter()
            .filter(|p| p.attachment == 2)
            .all(|p| p.place.x.abs() == 2.5)
    );
    // Solid ones collide: twelve triangles each on top of the track's own.
    let mut bare = source.clone();
    bare.attachments.clear();
    let plain = bake(&bare);
    assert_eq!(
        baked.stats.solid_triangles,
        plain.stats.solid_triangles + 84 * 12
    );
    assert_eq!(
        baked.stats.triangles,
        plain.stats.triangles + (84 + 1 + 10) * 12
    );

    // Round a loop the last one doesn't land on the first.
    let ring: Vec<[f32; 3]> = (0..6)
        .map(|i| {
            let a = i as f32 / 6.0 * std::f32::consts::TAU;
            [a.cos() * 20.0, 0.0, a.sin() * 20.0]
        })
        .collect();
    let mut round = along(&ring, Preset::Rails);
    round.path.closed = true;
    round.attachments = vec![source.attachments[0].clone()];
    let round = bake(&round);
    let n = round.placed.len();
    let gap = round.placed[0].place.distance(round.placed[n - 1].place);
    assert!((gap - round.stats.length / n as f64).abs() < 0.01, "{gap}");
}

#[test]
fn one_that_stands_upright_does_on_a_banked_hill() {
    let mut source = along(&HILL, Preset::Road);
    for knot in &mut source.path.knots {
        knot.bank = 15.0;
    }
    let post = Attachment {
        every: 12.0,
        offset: [3.35, 0.12],
        both_sides: true,
        ..Attachment::default()
    };
    source.attachments = vec![
        post.clone(),
        Attachment {
            upright: true,
            ..post
        },
    ];
    let bake = bake(&source);
    for one in &bake.placed {
        let up = one.axes[1].y;
        assert_eq!(up > 0.999_999, one.attachment == 1, "{up}");
        assert!((one.axes[0].cross(one.axes[1]) - one.axes[2]).length() < 1e-9);
    }
}

/// A model of one triangle under a turned node, with a texture inside.
fn little_model() -> Vec<u8> {
    let floats: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0, 0.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let png = [0x89, b'P', b'N', b'G', 1, 2, 3, 4];
    let mut bin = floats;
    bin.extend(png);
    let doc = serde_json::json!({
        "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [1]}],
        "nodes": [{"mesh": 0, "translation": [0.0, 1.0, 0.0]}, {"children": [0], "name": "Lamp"}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "material": 0}]}],
        "materials": [{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}}],
        "textures": [{"source": 0}], "images": [{"bufferView": 1, "mimeType": "image/png"}],
        "accessors": [{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 2, 0]}],
        "bufferViews": [{"buffer": 0, "byteLength": 36}, {"buffer": 0, "byteOffset": 36, "byteLength": 8}],
        "buffers": [{"byteLength": bin.len()}],
    });
    let mut text = doc.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((28 + text.len() + bin.len()) as u32).to_le_bytes());
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(text);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(bin);
    out
}

#[test]
fn a_bake_is_one_file_with_everything_in_it() {
    let mut source = along(&HILL, Preset::Road);
    source.profile.surfaces[0].texture = "assets/road.png".into();
    source.attachments = vec![Attachment {
        name: "Lamp".into(),
        every: 20.0,
        offset: [3.35, 0.12],
        solid: true,
        shape: AttachShape::Model {
            path: "assets/lamp.glb".into(),
            scale: 2.0,
        },
        ..Attachment::default()
    }];
    let missing = compile(&source, &Inputs::default()).unwrap_err();
    assert_eq!(missing.kind, TroubleKind::Attachment);
    assert!(missing.message.contains("assets/lamp.glb"));

    let mut inputs = Inputs::default();
    inputs.models.insert(
        "assets/lamp.glb".into(),
        compile::Model {
            glb: little_model(),
            positions: vec![[0.0, 1.0, 0.0], [1.0, 1.0, 0.0], [0.0, 3.0, 0.0]],
            indices: vec![0, 1, 2],
        },
    );
    let bake = compile(&source, &inputs).unwrap();
    let write = |inputs: &Inputs| glb::write(&bake, &source.profile, inputs, "abc");
    assert!(
        write(&inputs)
            .unwrap_err()
            .message
            .contains("assets/road.png")
    );
    inputs
        .images
        .insert("assets/road.png".into(), b"GIF89a".to_vec());
    assert!(write(&inputs).unwrap_err().message.contains("PNG or JPEG"));
    let png = [0x89, b'P', b'N', b'G', 9, 9];
    inputs.images.insert("assets/road.png".into(), png.to_vec());
    let bytes = write(&inputs).unwrap();
    let (doc, bin) = glb::open(&bytes).unwrap();

    assert_eq!(doc["scenes"][0]["extras"]["corridor"], "abc");
    let list = |key: &str| doc[key].as_array().unwrap().clone();
    let count = bake.placed.len();
    assert_eq!(
        list("scenes")[0]["nodes"].as_array().unwrap().len(),
        bake.pages.len() + count
    );
    // Every index leads somewhere, and every view is inside the file.
    for view in list("bufferViews") {
        let at = view["byteOffset"].as_u64().unwrap_or(0) + view["byteLength"].as_u64().unwrap();
        assert!(at as usize <= bin.len());
    }
    for accessor in list("accessors") {
        assert!((accessor["bufferView"].as_u64().unwrap() as usize) < list("bufferViews").len());
    }
    let image = |i: usize| {
        let view = &list("bufferViews")[list("images")[i]["bufferView"].as_u64().unwrap() as usize];
        let at = view["byteOffset"].as_u64().unwrap() as usize;
        bin[at..at + view["byteLength"].as_u64().unwrap() as usize].to_vec()
    };
    assert_eq!(image(0), png);
    // The model keeps its own texture and is stored once however often it stands.
    assert_eq!(image(1), [0x89, b'P', b'N', b'G', 1, 2, 3, 4]);
    let lamp = &list("materials")[3]["pbrMetallicRoughness"]["baseColorTexture"]["index"];
    assert_eq!(
        list("textures")[lamp.as_u64().unwrap() as usize]["source"],
        1
    );
    assert_eq!(list("meshes").len(), bake.pages.len() + 1);
    // Drawn and solid lamps are the same triangles in the same place.
    let nodes = list("nodes");
    let first = &bake.placed[0];
    let matrix = nodes
        .iter()
        .find_map(|n| n["matrix"].as_array())
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect::<Vec<_>>();
    let tip = [0.0, 3.0, 0.0];
    let at: Vec<f64> = (0..3)
        .map(|r| (0..3).map(|c| matrix[c * 4 + r] * tip[c]).sum::<f64>() + matrix[12 + r])
        .collect();
    let solid = bake.solid.positions[bake.solid.positions.len() - count * 3 + 2];
    for i in 0..3 {
        assert!(
            (at[i] - f64::from(solid[i])).abs() < 1e-3,
            "{at:?} {solid:?}"
        );
    }
    assert!((at[1] - (first.place.y + 6.0)).abs() < 0.2);
}

fn town() -> Network {
    let line = |length: f64, joins: &[(JoinEnd, &str, f32)]| Line {
        length,
        closed: false,
        forward: true,
        backward: true,
        joins: joins
            .iter()
            .map(|(end, to, at)| Join {
                end: *end,
                to: (*to).into(),
                at: *at,
            })
            .collect(),
    };
    Network::new(BTreeMap::from([
        ("main".into(), line(100.0, &[])),
        ("side".into(), line(30.0, &[(JoinEnd::Start, "main", 40.0)])),
        (
            "lane".into(),
            line(
                20.0,
                &[(JoinEnd::Start, "side", 30.0), (JoinEnd::End, "main", 90.0)],
            ),
        ),
        // Passes over the main road and joins nothing.
        ("bridge".into(), line(60.0, &[])),
        (
            "lost".into(),
            line(5.0, &[(JoinEnd::Start, "nowhere", 0.0)]),
        ),
    ]))
}

fn leg(corridor: &str, from: f64, to: f64) -> Leg {
    Leg {
        corridor: corridor.into(),
        from,
        to,
        round: false,
    }
}

#[test]
fn ways_go_only_where_corridors_say_they_join() {
    let town = town();
    assert_eq!(
        town.route(("main", 10.0), ("main", 80.0)),
        Some(vec![leg("main", 10.0, 80.0)])
    );
    assert_eq!(
        town.route(("main", 10.0), ("side", 25.0)),
        Some(vec![leg("main", 10.0, 40.0), leg("side", 0.0, 25.0)])
    );
    // From the far end of the side road the lane is shorter.
    assert_eq!(
        town.route(("side", 28.0), ("main", 95.0)),
        Some(vec![
            leg("side", 28.0, 30.0),
            leg("lane", 0.0, 20.0),
            leg("main", 90.0, 95.0)
        ])
    );
    assert_eq!(town.route(("main", 0.0), ("bridge", 10.0)), None);
    assert_eq!(town.route(("lost", 0.0), ("main", 10.0)), None);
    assert_eq!(town.route(("main", 0.0), ("nobody", 10.0)), None);
    assert_eq!(town.route(("main", 5.0), ("main", 5.0)), Some(vec![]));
}

#[test]
fn a_one_way_ring_is_gone_round() {
    let ring = Line {
        length: 100.0,
        closed: true,
        forward: true,
        backward: false,
        joins: vec![],
    };
    let net = Network::new(BTreeMap::from([("ring".into(), ring)]));
    assert_eq!(
        net.route(("ring", 20.0), ("ring", 60.0)),
        Some(vec![leg("ring", 20.0, 60.0)])
    );
    assert_eq!(
        net.route(("ring", 60.0), ("ring", 20.0)),
        Some(vec![Leg {
            round: true,
            ..leg("ring", 60.0, 20.0)
        }])
    );
}

#[test]
fn a_laid_out_path_can_be_set_on_the_ground() {
    let mut path = Path::through([[0.0, 9.0, 0.0], [10.0, 9.0, -30.0], [500.0, 9.0, 0.0]]);
    path.drape(0.5, |x, z| (x < 100.0).then_some(x * 0.1 - z * 0.05));
    assert_eq!(
        path.knots.iter().map(|k| k.at[1]).collect::<Vec<_>>(),
        [0.5, 3.0, 9.0]
    );
    let mut back = path.clone();
    back.reverse();
    back.reverse();
    assert_eq!(back, path);
}

#[test]
fn a_corridor_stood_in_the_world_measures_in_the_worlds_metres() {
    use blockloom_corridor::{Along, Standing};
    use glam::{DQuat, DVec3};
    let source = Source {
        path: Path::through([[0.0; 3], [0.0, 0.0, -40.0]]),
        ..Default::default()
    };
    let bake = compile(&source, &Inputs::default()).unwrap();
    // Twice the size and turned to face east.
    let road = Standing {
        track: &bake.track,
        place: DVec3::new(100.0, 5.0, 0.0),
        turn: DQuat::from_rotation_y(-std::f64::consts::FRAC_PI_2),
        scale: 2.0,
    };
    let near = |a: DVec3, b: DVec3| assert!((a - b).length() < 1e-4, "{a} {b}");
    assert!((road.length() - 80.0).abs() < 1e-6);
    near(
        road.at(30.0, Ends::Usual).unwrap().place,
        DVec3::new(130.0, 5.0, 0.0),
    );
    let there = road.nearest(DVec3::new(130.0, 6.0, 3.0));
    assert!((there.along - 30.0).abs() < 1e-4 && (there.right - 3.0).abs() < 1e-4);
    assert!((there.above - 1.0).abs() < 1e-4);
    near(
        road.on(Along::Right(3.0), 30.0, 1.0).unwrap().place,
        DVec3::new(130.0, 6.0, 3.0),
    );
    // Each lane counts from where its traffic comes in, and faces its way.
    let right = road.on(Along::Lane("right"), 10.0, 0.0).unwrap();
    near(right.place, DVec3::new(110.0, 5.0, 3.2));
    near(right.forward, DVec3::X);
    let left = road.on(Along::Lane("Left"), 10.0, 0.0).unwrap();
    near(left.place, DVec3::new(170.0, 5.0, -3.2));
    near(left.forward, DVec3::NEG_X);
    assert!(road.on(Along::Lane("bus"), 0.0, 0.0).is_none());
    // Looking straight down on it, and past its edge.
    let (far, along) = road
        .hit(DVec3::new(120.0, 25.0, 1.0), DVec3::NEG_Y)
        .unwrap();
    assert!((far - 20.0).abs() < 0.6 && (along - 20.0).abs() < 1e-3);
    assert!(
        road.hit(DVec3::new(120.0, 25.0, 30.0), DVec3::NEG_Y)
            .is_none()
    );
    assert!(road.hit(DVec3::new(120.0, 25.0, 1.0), DVec3::Y).is_none());
}

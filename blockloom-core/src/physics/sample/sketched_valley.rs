//! A valley matched to two pictures: how high somebody's land lies, and what
//! covers it. `res/samples/sketched-valley` holds those, the graph they were
//! matched with and the graph that came out, which grows the ground, the
//! woods, the houses and the road here. Every run is a new valley with the
//! same road to find an inn by; the one saved in the scene is seed 7.
//! `make.py` beside them draws the pictures and matches the graph again.

use super::super::genres::{actor_at, body, cuboid, finish, global, num, op, start, strand, var};
use super::super::ids::ColliderId;
use super::super::presets::PlayerPreset;
use super::super::spec::ColliderSpec;
use crate::blocks::InstructionKind as K;
use crate::components::ActorComponent;
use crate::prefab;
use crate::project::{Actor, Project};
use crate::scene::{Mode, Placement};
use crate::sky::SkyKind;
use crate::terrain::{TerrainLayer, TerrainSpec, store};
use crate::ui::{UiAnchor, UiProp};
use crate::value::{Op, Value};
use crate::worldgen::{Growth, Place, Worldgen, grow};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

const GRAPH: &str = "assets/worlds/valley.blockgen";
const INN: &str = "assets/prefabs/Inn.blockprefab";
const COTTAGE: &str = "assets/prefabs/Cottage.blockprefab";
const SIZE: f32 = 320.0;
/// By the first cottages, facing the road.
const SPAWN: [f32; 2] = [-112.0, 87.0];

macro_rules! own {
    ($($to:literal => $from:literal),* $(,)?) => {
        [$(($to, include_bytes!(concat!("../../../../res/samples/sketched-valley/", $from)).as_slice())),*]
    };
}

/// Files that travel as they are. A built game leaves out what's under
/// `references`.
const FILES: [(&str, &[u8]); 6] = own! {
    "assets/worlds/valley.blockgen" => "valley.blockgen",
    "assets/worlds/country.blockgen" => "country.blockgen",
    "references/valley-heights.png" => "valley-heights.png",
    "references/valley-map.png" => "valley-map.png",
    "references/valley.blockref" => "valley.blockref",
    "references/valley.blockmatch" => "valley.blockmatch",
};

/// One part of a building: a box somewhere, turned about its length.
struct Part(&'static str, &'static str, [f32; 3], [f32; 3], f32);

const WALL: &str = "#D9CBB0";
const BEAM: &str = "#6B4A30";
const ROOF: &str = "#8A4B38";
const STONE: &str = "#8C8880";
const GLOW: &str = "#FFD98A";

/// A room to walk into, its door in the middle of the south side.
fn house(size: [f32; 3], sign: bool) -> Vec<Part> {
    let [w, h, d] = size;
    let (x, z, t) = (w / 2.0, d / 2.0, 0.25);
    let (door, tall) = (1.7, 2.6);
    let side = (w - door) / 2.0;
    let pitch = 34f32;
    let eave = 0.55;
    let slope = (z + eave) / pitch.to_radians().cos();
    let rise = (z + eave) / 2.0 * pitch.to_radians().tan();
    let mut parts = vec![
        Part(
            "Footing",
            STONE,
            [0.0, -0.9, 0.0],
            [w + 0.6, 1.7, d + 0.6],
            0.0,
        ),
        Part(
            "Floor",
            BEAM,
            [0.0, 0.05, 0.0],
            [w - 0.1, 0.3, d - 0.1],
            0.0,
        ),
        Part("North wall", WALL, [0.0, h / 2.0, -z], [w, h, t], 0.0),
        Part("West wall", WALL, [-x, h / 2.0, 0.0], [t, h, d], 0.0),
        Part("East wall", WALL, [x, h / 2.0, 0.0], [t, h, d], 0.0),
        Part(
            "South wall left",
            WALL,
            [-(door + side) / 2.0, h / 2.0, z],
            [side, h, t],
            0.0,
        ),
        Part(
            "South wall right",
            WALL,
            [(door + side) / 2.0, h / 2.0, z],
            [side, h, t],
            0.0,
        ),
        Part(
            "Lintel",
            BEAM,
            [0.0, (h + tall) / 2.0, z],
            [door, h - tall, t + 0.1],
            0.0,
        ),
        Part(
            "Roof north",
            ROOF,
            [0.0, h + rise - eave * 0.6, -(z + eave) / 2.0],
            [w + 1.1, 0.22, slope],
            -pitch,
        ),
        Part(
            "Roof south",
            ROOF,
            [0.0, h + rise - eave * 0.6, (z + eave) / 2.0],
            [w + 1.1, 0.22, slope],
            pitch,
        ),
        Part(
            "Chimney",
            STONE,
            [x * 0.55, h + rise, -z * 0.45],
            [0.8, rise * 2.0 + 1.4, 0.8],
            0.0,
        ),
        Part(
            "Window left",
            GLOW,
            [-(door + side) / 2.0, 1.75, z + 0.03],
            [1.0, 1.0, t + 0.04],
            0.0,
        ),
        Part(
            "Window right",
            GLOW,
            [(door + side) / 2.0, 1.75, z + 0.03],
            [1.0, 1.0, t + 0.04],
            0.0,
        ),
        Part(
            "Table",
            BEAM,
            [-x * 0.4, 0.6, -z * 0.35],
            [1.6, 0.8, 0.9],
            0.0,
        ),
    ];
    for (n, at) in [[-x, -z], [x, -z], [-x, z], [x, z]].iter().enumerate() {
        let name = ["Post NW", "Post NE", "Post SW", "Post SE"][n];
        parts.push(Part(
            name,
            BEAM,
            [at[0], h / 2.0, at[1]],
            [0.4, h, 0.4],
            0.0,
        ));
    }
    // The gables under the roof, in steps.
    for (n, up) in [0.0f32, 1.0, 2.0, 3.0].iter().enumerate() {
        let high = rise * 2.0 * 0.86 / 4.0;
        let deep = d * (1.0 - (up + 0.75) / 4.0);
        for (east, x) in [(false, -x), (true, x)] {
            let name = [
                ["Gable W1", "Gable W2", "Gable W3", "Gable W4"],
                ["Gable E1", "Gable E2", "Gable E3", "Gable E4"],
            ][usize::from(east)][n];
            parts.push(Part(
                name,
                WALL,
                [x, h + high * (up + 0.5), 0.0],
                [t, high, deep],
                0.0,
            ));
        }
    }
    if sign {
        parts.push(Part(
            "Sign arm",
            BEAM,
            [door, 3.3, z + 0.8],
            [0.12, 0.12, 1.6],
            0.0,
        ));
        parts.push(Part(
            "Sign",
            GLOW,
            [door, 2.75, z + 1.1],
            [0.1, 0.9, 0.9],
            0.0,
        ));
        parts.push(Part(
            "Bench",
            BEAM,
            [-x * 0.6, 0.45, z + 1.0],
            [2.2, 0.3, 0.6],
            0.0,
        ));
    }
    parts
}

/// The bytes of a prefab with a solid box for each part. Ids are its own
/// words, so they are the same bytes every time.
fn building(name: &str, parts: &[Part]) -> Result<Vec<u8>, String> {
    let id = |part: &str| format!("{name} {part}").to_lowercase().replace(' ', "-");
    let mut root = super::corridor_valley::bare(name);
    root.id = id("root");
    let parts: Vec<Actor> = parts
        .iter()
        .map(|Part(part, color, at, size, tilt)| {
            let mut actor = actor_at(part, cuboid(color, *size), *at);
            actor.id = id(part);
            actor.components.placement_mut().rotation = [*tilt, 0.0, 0.0];
            actor.components.set_parent(&root.id);
            let mut collider = ColliderSpec::from_look();
            collider.id = ColliderId(id(part));
            actor
                .components
                .insert(ActorComponent::Collider { collider });
            actor
        })
        .collect();
    prefab::encode_members(&root, &parts).map(String::into_bytes)
}

fn authored() -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out: Vec<(String, Vec<u8>)> = FILES
        .iter()
        .map(|(to, bytes)| (to.to_string(), bytes.to_vec()))
        .collect();
    out.push((INN.into(), building("Inn", &house([11.0, 4.0, 7.5], true))?));
    out.push((
        COTTAGE.into(),
        building("Cottage", &house([7.0, 2.9, 5.6], false))?,
    ));
    Ok(out)
}

/// The ground's actor before anything grows on it.
fn land() -> Actor {
    let mut land = super::corridor_valley::bare("Valley");
    land.id = "valley".into();
    let layer = |name: &str, color: &str, roughness| TerrainLayer {
        name: name.into(),
        color: color.into(),
        roughness,
        ..TerrainLayer::default()
    };
    land.components.insert(ActorComponent::Terrain {
        terrain: TerrainSpec {
            size: [SIZE; 2],
            height: 80.0,
            resolution: 321,
            layers: vec![
                layer("Grass", "#718F46", 0.95),
                layer("Moss", "#48622F", 0.95),
                layer("Sand", "#D2BC8A", 0.95),
                layer("Rock", "#7E7970", 0.9),
            ],
            ..TerrainSpec::default()
        },
    });
    land.components.insert(ActorComponent::Worldgen {
        worldgen: Box::new(Worldgen {
            graph: GRAPH.into(),
            seed: 7,
            each_run: true,
            seed_from: "valley".into(),
            ..Worldgen::default()
        }),
    });
    land
}

/// The land of seed 7 and everything on it, grown as the editor grows it, and
/// how high it lies where the player starts.
fn grown() -> Result<(Vec<Actor>, Growth, f32), String> {
    // Files are held by path, so everyone making it needs a path of their own.
    static MADE: AtomicU32 = AtomicU32::new(0);
    let made = MADE.fetch_add(1, Ordering::Relaxed);
    let dir = PathBuf::from(format!("/samples/sketched-valley/{made}"));
    crate::vfs::hold(&dir, authored()?);
    let mut land = vec![land()];
    let place = Place {
        dir: Some(&dir),
        actors: &land,
    };
    let growth = grow(place, "valley", None)?;
    growth.apply(&mut land);
    crate::vfs::hold(&dir, growth.files.iter().cloned());
    let spec = land[0]
        .components
        .terrain()
        .ok_or("the valley lost its ground")?;
    let [x, z] = SPAWN;
    let ground = store::heights_for(Some(&dir), spec).height_at(&spec.shape(), x, z);
    let up = land[0].components.placement().position[1];
    crate::vfs::release(&dir, |_| false);
    Ok((land, growth, ground.unwrap_or(0.0) + up))
}

pub(super) fn files() -> Vec<(String, Vec<u8>)> {
    let made = grown().map(|(_, growth, _)| growth.files);
    let mut out = authored().unwrap_or_default();
    out.extend(made.unwrap_or_default());
    out
}

pub(super) fn build(name: &str, mode: Mode) -> Result<Project, String> {
    if !mode.is_3d() {
        return Err("the sketched valley sample is 3D only".to_string());
    }
    let (land, _, ground) = grown()?;
    let (mut project, library, player) = start(name, mode, PlayerPreset::ThirdPerson3d, |scene| {
        scene.actors.retain(|a| a.name != "Ground");
    })?;
    // 0 draws a new valley for every run. Any other number is that valley.
    global(&mut project, "valley", 0.0);
    let scene = project.active_scene_mut();
    scene.world.background = "#BCD3E6".into();
    scene.world.sky.kind = SkyKind::Gradient;
    scene.world.fog.height.enabled = true;
    scene.world.fog.height.distance = 900.0;
    scene.world.lighting.light_direction = [70.0, 62.0, 48.0];
    for actor in land {
        scene.add_actor(actor);
    }

    let player = scene.actor_mut(&player).ok_or("the player went missing")?;
    // Another valley's green may lie a little higher.
    *player.components.placement_mut() = Placement {
        position: [SPAWN[0], ground + 3.0, SPAWN[1]],
        ..Placement::default()
    };
    let sign = "To the inn";
    let way = || super::corridor_valley::read("corridor_route", &["metres", "myself", "Inn"]);
    let say = |text: Value| K::SetUiProp {
        prop: UiProp::Text,
        element: Value::text(sign),
        value: text,
    };
    player.graph.push_strand(strand(
        640,
        vec![
            K::WhenStarted,
            K::ShowLabel {
                element: Value::text(sign),
                text: Value::text(""),
                anchor: UiAnchor::Top,
                x: num(0.0),
                y: num(20.0),
                width: num(440.0),
                height: num(44.0),
                parent: Value::text(""),
            },
            K::SetUiProp {
                prop: UiProp::Background,
                element: Value::text(sign),
                value: Value::text("#101725dc"),
            },
            K::Wait { duration: num(1.0) },
            K::While {
                condition: op(Op::Gt, vec![way(), num(9.0)]),
                body: body(vec![
                    say(op(
                        Op::Join,
                        vec![
                            op(Op::Round, vec![way()]),
                            op(
                                Op::Join,
                                vec![
                                    Value::text(" m by road to the inn of valley "),
                                    var("valley"),
                                ],
                            ),
                        ],
                    )),
                    K::Wait {
                        duration: num(0.25),
                    },
                ]),
            },
            say(Value::text(
                "You found the inn. Every game starts in a new valley.",
            )),
        ],
    ));
    Ok(finish(project, library))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ground, the houses and the road of a seed, and what it came to.
    fn valley(seed: i64) -> (Vec<Actor>, Growth) {
        let dir = PathBuf::from(format!("/samples/sketched-valley/seed{seed}"));
        crate::vfs::hold(&dir, authored().unwrap());
        let mut actors = vec![land()];
        let place = Place {
            dir: Some(&dir),
            actors: &actors,
        };
        let growth = grow(place, "valley", Some(seed)).unwrap();
        growth.apply(&mut actors);
        crate::vfs::hold(&dir, growth.files.iter().cloned());
        let spec = actors[0].components.terrain().unwrap();
        let field = store::heights_for(Some(&dir), spec);
        let base = actors[0].placement().position[1];
        crate::vfs::release(&dir, |_| false);
        for house in actors
            .iter()
            .filter(|a| ["Inn", "Cottage"].contains(&a.name.as_str()))
        {
            let at = house.placement();
            let [_, turn, _] = at.rotation.map(f32::to_radians);
            // Before the door, on the side it is turned to.
            let door = glam::Quat::from_rotation_y(turn) * glam::Vec3::new(0.0, 0.0, 5.0);
            let [x, y, z] = at.position;
            let ground = field
                .height_at(&spec.shape(), x + door.x, z + door.z)
                .unwrap()
                + base;
            println!("{seed} {} {:?} {}", house.name, at.position, ground - y);
        }
        (actors, growth)
    }

    #[test]
    fn every_seed_has_a_road_from_the_cottages_to_the_inn() {
        for seed in [7, 1, 2, 3, 48_213, -90, 1_000_000] {
            let (actors, growth) = valley(seed);
            let report = &growth.report;
            println!("{seed}: {report:?}");
            assert_eq!(report.ways.len(), 1, "seed {seed}: {report:?}");
            let road = &report.ways[0];
            assert!(
                road.steepest < 0.2 && road.metres > 240.0 && road.metres < 480.0,
                "seed {seed}: {road:?}"
            );
            let named = |name: &str| actors.iter().filter(|a| a.name == name).count();
            assert_eq!(named("Inn"), 1, "seed {seed}");
            assert!(named("Cottage") >= 4, "seed {seed}");
            let all: usize = report.things.iter().map(|(_, n)| n).sum();
            assert!(all > 500, "seed {seed}: {:?}", report.things);
        }
    }

    #[test]
    fn it_is_the_same_valley_whenever_it_is_made() {
        let once = build("Valley", Mode::ThreeD).unwrap();
        let again = build("Valley", Mode::ThreeD).unwrap();
        let grown = |p: &Project| {
            let mut all = p.actors.clone();
            all.retain(|a| !["Player", "Camera"].contains(&a.name.as_str()));
            serde_json::to_string(&all).unwrap()
        };
        assert_eq!(grown(&once), grown(&again));
        assert_eq!(files(), files());
    }
}

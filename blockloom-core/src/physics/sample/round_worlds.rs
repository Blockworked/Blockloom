//! Two planets and the sky between them. On Seabright a path goes from a
//! landing pad over a mountain coast to a lighthouse, and the view can be
//! pulled out until the whole planet is in the picture, with its moon beside
//! it. That moon is Ember, a second planet of the same project, and the
//! other scene stands on it. Both are only numbers in the Planets panel.

use super::super::genres::{actor_at, body, cuboid, finish, num, op, place, start, strand};
use super::super::presets::PlayerPreset;
use super::super::{Axis, ColliderShape, ColliderSpec, MaterialLibrary};
use super::living::{act, join, key, label, read, write};
use crate::blocks::{InstructionKind as K, Strand};
use crate::components::{ActorComponent, LightSpec};
use crate::planet::kernel::Ground;
use crate::planet::kernel::doc::*;
use crate::planet::kernel::motion::Motion;
use crate::planet::kernel::sphere::from_lat_lon;
use crate::planet::{PlanetSpec, Stands, actor_standing, on_ground};
use crate::project::{Actor, Project, Scene};
use crate::scene::{Mode, Visual};
use crate::ui::UiAnchor;
use crate::value::{Op, Value};
use std::sync::Arc;

/// Their body ids, which stay whatever they are called later.
pub const SEABRIGHT: &str = "body-seabright";
pub const EMBER: &str = "body-ember";
/// Where the scene stands on Seabright, degrees.
pub const LANDING: [f64; 2] = [31.0, 18.0];
pub const FOOTHOLD: [f64; 2] = [8.0, -40.0];

const FIR: &str = "assets/Fir.glb";
const LIGHTHOUSE: &str = "assets/Lighthouse.glb";
/// What the scene is furnished with, made by `make.py` beside them.
pub const FILES: [(&str, &[u8]); 2] = [
    (
        FIR,
        include_bytes!("../../../../res/samples/round-worlds/Fir.glb"),
    ),
    (
        LIGHTHOUSE,
        include_bytes!("../../../../res/samples/round-worlds/Lighthouse.glb"),
    ),
];
/// Metres north and east of the landing to the rock with the lighthouse.
const ROCK: [f64; 2] = [30.0, 318.0];

/// Degrees from a place for metres north and east of it.
fn near([lat, lon]: [f64; 2], radius: f64, north: f64, east: f64) -> [f64; 2] {
    let degree = radius.to_radians();
    [
        lat + north / degree,
        lon + east / (degree * lat.to_radians().cos()),
    ]
}

/// A temperate world with seas, and the coast somebody made on it by hand.
pub fn seabright() -> Planet {
    let radius = 2000.0;
    let at = |north, east| near(LANDING, radius, north, east);
    let feature = |id: u32, name: &str, kind, at, size, height| Feature {
        id: format!("f{id}"),
        name: name.into(),
        kind,
        at,
        size,
        height,
        ..Feature::default()
    };
    let mut planet = Planet {
        body: SEABRIGHT.into(),
        name: "Seabright".into(),
        radius,
        seed: 11,
        motion: Motion {
            day: 1200.0,
            lean: 14.0,
            start: 0.06,
            ..Motion::default()
        },
        features: vec![
            // The sea to the east, land to the west.
            feature(1, "Long Bay", Kind::Basin, at(-40.0, 430.0), 420.0, 46.0),
            feature(2, "Westland", Kind::Island, at(60.0, -260.0), 560.0, 34.0),
            feature(3, "High Tooth", Kind::Peak, at(330.0, -330.0), 420.0, 330.0),
            feature(4, "Low Tooth", Kind::Peak, at(-310.0, -250.0), 300.0, 170.0),
            Feature {
                turn: 62.0,
                long: 4.0,
                ..feature(5, "The Arm", Kind::Ridge, at(170.0, 190.0), 300.0, 52.0)
            },
            feature(
                6,
                "Lantern Rock",
                Kind::Stack,
                at(ROCK[0], ROCK[1]),
                46.0,
                52.0,
            ),
            feature(7, "Landing", Kind::Plain, at(0.0, 0.0), 54.0, 57.0),
        ],
        sites: vec![Site {
            id: "s8".into(),
            name: "Quarry".into(),
            at: at(-20.0, -95.0),
            cells: 40,
            down: 18.0,
            up: 18.0,
            digs: vec![Dig {
                id: 9,
                fill: false,
                from: [-14.0, 1.5, 0.0],
                to: [14.0, 1.5, 0.0],
                size: 5.5,
            }],
        }],
        made: 9,
        ..Planet::default()
    };
    planet.land.low = 0.58;
    // Only the High Tooth keeps its snow.
    planet.looks.snow_height = 285.0;
    if let Some(clouds) = &mut planet.clouds {
        clouds.cover = 0.34;
    }
    planet
}

/// Its moon: small, dry and cratered, with a breath of red air.
pub fn ember() -> Planet {
    let radius = 620.0;
    Planet {
        body: EMBER.into(),
        name: "Ember".into(),
        radius,
        seed: 4,
        land: Land {
            low: 0.4,
            continent_size: 700.0,
            continent_height: 26.0,
            basin_depth: 30.0,
            cliffs: 0.7,
            cliff_height: 14.0,
            mountains: 0.25,
            mountain_size: 260.0,
            mountain_height: 70.0,
            hill_size: 90.0,
            hill_height: 7.0,
            rough_size: 8.0,
            rough_height: 0.4,
            craters: 0.8,
            crater_size: 150.0,
            crater_depth: 22.0,
        },
        looks: Looks {
            shore: [0.34, 0.15, 0.075],
            low: [0.30, 0.115, 0.055],
            lush: [0.24, 0.10, 0.055],
            dry: [0.42, 0.20, 0.10],
            rock: [0.145, 0.072, 0.050],
            snow: [0.72, 0.62, 0.56],
            bed: [0.20, 0.085, 0.05],
            snow_height: 78.0,
            snow_latitude: 74.0,
            shore_height: 2.0,
        },
        sea: None,
        air: Some(Air {
            height: 190.0,
            thinning: 34.0,
            thickness: 0.10,
            color: [1.0, 0.50, 0.28],
            haze: 0.05,
            haze_thinning: 16.0,
            ..Air::default()
        }),
        clouds: None,
        gravity: Gravity {
            surface: 4.2,
            reach: 320.0,
            edge: 80.0,
            ..Gravity::default()
        },
        motion: Motion {
            around: SEABRIGHT.into(),
            year: 2400.0,
            distance: 11_000.0,
            along: 0.32,
            slant: 24.0,
            lean: 4.0,
            ..Motion::default()
        },
        features: vec![Feature {
            id: "f1".into(),
            name: "Foothold".into(),
            kind: Kind::Plain,
            at: FOOTHOLD,
            size: 46.0,
            height: 6.0,
            ..Feature::default()
        }],
        made: 1,
        ..Planet::default()
    }
}

fn model(path: &str, scale: [f32; 3]) -> Visual {
    Visual::Model {
        path: path.into(),
        tint: "#FFFFFF".into(),
        scale,
        animation: String::new(),
    }
}

fn color(hex: &str, radius: f32, height: f32) -> Visual {
    Visual::Capsule {
        color: hex.into(),
        radius,
        height,
    }
}

/// Puts something solid on the ground, `up` metres over it, `north` and
/// `east` of where the scene stands.
fn put(
    scene: &mut Scene,
    library: &MaterialLibrary,
    ground: &Ground,
    planet: &Actor,
    name: &str,
    visual: Visual,
    [north, east, up]: [f64; 3],
) -> Result<String, String> {
    let mut actor = actor_at(name, visual, [0.0; 3]);
    on_ground(&mut actor, planet, ground, [north, east, up]);
    place(scene, library, actor, None, false)
}

fn lamp(name: &str, hex: &str, lumens: f32, range: f32) -> Actor {
    let mut actor = actor_at(
        name,
        Visual::Sphere {
            color: hex.into(),
            radius: 0.9,
        },
        [0.0; 3],
    );
    actor.components.remove("Body");
    actor.components.insert(ActorComponent::Light {
        light: LightSpec {
            color: hex.into(),
            intensity: lumens,
            range,
            ..LightSpec::default()
        },
    });
    actor
}

/// The player's keys, and what the corner says.
fn controls(actor: &mut Actor, lines: &str, other: &str) {
    let eye = |part: &str, way: f64| {
        let ask = |name: &str| op(Op::from_name(name), vec![Value::text(part)]);
        op(
            Op::Add,
            vec![
                ask("CameraPosition"),
                op(Op::Mul, vec![ask("CameraDirection"), num(way)]),
            ],
        )
    };
    let at = |way: f64| ["X", "Y", "Z"].map(|part| eye(part, way));
    let dig = |what: &str| {
        let mut args = vec![Value::text(what), num(3.4)];
        args.extend(at(8.0));
        vec![act("planet_dig", args)]
    };
    let raise = |metres: f64| {
        let mut args = at(9.0).to_vec();
        args.extend([num(metres), num(7.0)]);
        vec![act("planet_raise", args)]
    };
    let view = |way: &str| vec![act("planet_view", vec![Value::text(way), num(14.0)])];
    let mut told = vec![K::WhenSceneStarts];
    told.extend(label("hint", UiAnchor::TopLeft, 16.0, 16.0, 420.0, 142.0));
    told.extend(label(
        "board",
        UiAnchor::TopRight,
        -16.0,
        16.0,
        260.0,
        112.0,
    ));
    told.push(write("hint", Value::text(lines)));
    let round = |verb: &str, args: &[&str]| {
        let tenth = op(Op::Mul, vec![read(verb, args), num(10.0)]);
        op(Op::Div, vec![op(Op::Round, vec![tenth]), num(10.0)])
    };
    told.push(K::Forever {
        body: body(vec![
            write(
                "board",
                join(vec![
                    Value::text("Latitude "),
                    round("planet_place", &["latitude", "myself"]),
                    Value::text("\nLongitude "),
                    round("planet_place", &["longitude", "myself"]),
                    Value::text("\nOver the ground "),
                    round("planet_height", &["myself"]),
                    Value::text(" m\nSun at "),
                    round("planet_sun", &["myself"]),
                    Value::text(" degrees"),
                ]),
            ),
            K::Wait { duration: num(0.1) },
        ]),
    });
    let strands: Vec<Strand> = vec![
        strand(0, told),
        key(720, "o", view("out to the whole planet")),
        key(1060, "b", view("back to the player")),
        key(1400, "g", dig("dig")),
        key(1740, "f", dig("fill")),
        key(2080, "r", raise(1.5)),
        key(2420, "l", raise(-1.5)),
        key(
            2760,
            "m",
            vec![K::SwitchScene {
                scene: Value::text(other),
                transition: Value::text("Fade"),
            }],
        ),
    ];
    actor.graph.strands = strands.into_iter().map(Arc::new).collect();
}

fn world(scene: &mut Scene, sun: f32) {
    scene.world.background = "#000000".into();
    scene.world.lighting.illuminance = sun;
}

fn sky_actor(planet: &Planet) -> Actor {
    let mut actor = crate::planet::actor_for(planet);
    actor.components.placement_mut().position = [0.0; 3];
    actor.components.insert(ActorComponent::Planet {
        planet: PlanetSpec {
            body: planet.body.clone(),
            stands: Stands::Sky,
            ..PlanetSpec::default()
        },
    });
    actor
}

fn coast(
    scene: &mut Scene,
    library: &MaterialLibrary,
    ground: &Ground,
    planet: &Actor,
) -> Result<(), String> {
    let mut put = |name: &str, visual, at| put(scene, library, ground, planet, name, visual, at);
    put(
        "Pad",
        cuboid("#C9CED6", [13.0, 0.5, 13.0]),
        [0.0, 0.0, 0.05],
    )?;
    for (k, [north, east]) in [[5.6, 5.6], [5.6, -5.6], [-5.6, 5.6], [-5.6, -5.6]]
        .into_iter()
        .enumerate()
    {
        let name = format!("Pad post {}", k + 1);
        put(
            &name,
            cuboid("#F2A541", [0.4, 1.6, 0.4]),
            [north, east, 0.8],
        )?;
    }
    put(
        "Hut",
        cuboid("#8A5A3C", [5.0, 3.0, 4.0]),
        [13.0, -12.0, 1.3],
    )?;
    put(
        "Hut roof",
        cuboid("#4A3429", [5.8, 0.4, 4.8]),
        [13.0, -12.0, 2.95],
    )?;
    // The lighthouse stands on a rock where the bay begins.
    let look = model(LIGHTHOUSE, [9.0, 20.0, 9.0]);
    put("Lighthouse", look, [ROCK[0], ROCK[1], 9.6])?;
    // Firs, thicker round the pad, and none on the rocks or the beach.
    for k in 0..70u32 {
        let turn = f64::from(k) * 2.399_963;
        let far = 24.0 + f64::from(k) * 2.3;
        let (north, east) = (far * turn.cos(), far * turn.sin() - 12.0);
        let tall = 5.5 + f64::from(k * 7 % 5) * 0.9;
        let level = |n, e| height(ground, LANDING, north + n, east + e);
        let spot = level(0.0, 0.0);
        let steep = (level(2.0, 0.0) - spot).hypot(level(0.0, 2.0) - spot) / 2.0;
        if !(6.0..110.0).contains(&spot) || steep > 0.55 {
            continue;
        }
        let mut fir = actor_at(
            &format!("Fir {}", k + 1),
            model(FIR, [3.4, tall as f32, 3.4]),
            [0.0; 3],
        );
        on_ground(&mut fir, planet, ground, [north, east, tall * 0.5 - 0.25]);
        let id = scene.add_actor(fir);
        // Only the trunk is in the way.
        let trunk = ColliderShape::Capsule {
            radius: 0.28,
            height: tall as f32,
            axis: Axis::Y,
        };
        scene.add_collider(&id, ColliderSpec::new(trunk), library)?;
    }
    Ok(())
}

/// Metres of ground over the radius, `north` and `east` of a place.
fn height(ground: &Ground, at: [f64; 2], north: f64, east: f64) -> f64 {
    ground.height(from_lat_lon(near(at, ground.radius(), north, east)))
}

pub(super) fn build(name: &str, mode: Mode) -> Result<Project, String> {
    if !mode.is_3d() {
        return Err("the round worlds template is 3D only".to_string());
    }
    let (sea, red) = (seabright(), ember());
    let grounds = [&sea, &red].map(|p| Ground::new(Arc::new(p.clone())));
    let (mut project, library, id) = start(name, mode, PlayerPreset::ThirdPerson3d, |scene| {
        scene.actors.retain(|a| a.name != "Ground");
        if let Some(at) = scene.actors.iter_mut().find(|a| a.name == "Player") {
            at.components.placement_mut().position = [0.0, 1.4, 3.0];
            at.components.set_visual(color("#F4A340", 0.35, 1.75));
        }
    })?;
    project.planets = vec![sea.clone(), red.clone()];
    let first = project.active_scene.clone();
    project.rename_scene(&first, "Seabright")?;
    let scene = project.active_scene_mut();
    world(scene, 21_000.0);
    if let Some(player) = scene.actor_mut(&id) {
        if let Some(ActorComponent::Camera { camera }) = player.components.get_mut("Camera") {
            (camera.distance, camera.pitch) = (7.0, 14.0);
        }
        controls(
            player,
            "Seabright\nFollow the coast to the lighthouse.\nO: out to the whole planet. B: back.\nG, F: dig and fill in the quarry, west.\nR, L: raise and lower the ground ahead.\nM: go to Ember.",
            "Ember",
        );
    }
    let mut ember_scene = scene.clone();
    let home = actor_standing(&sea, LANDING, &grounds[0]);
    coast(scene, &library, &grounds[0], &home)?;
    let mut light = lamp("Lighthouse lamp", "#FFE3A1", 900_000.0, 220.0);
    on_ground(&mut light, &home, &grounds[0], [ROCK[0], ROCK[1], 16.3]);
    scene.add_actor(light);
    scene.add_actor(home);
    scene.add_actor(sky_actor(&red));

    // The other scene stands on the moon, with the first planet in its sky.
    let fresh = Scene::new("Ember", mode);
    ember_scene.id = fresh.id;
    ember_scene.name = fresh.name;
    ember_scene.path = fresh.path;
    let scene = &mut ember_scene;
    world(scene, 21_000.0);
    for actor in &mut scene.actors {
        if actor.id == id {
            actor.id = uuid::Uuid::new_v4().to_string();
            controls(
                actor,
                "Ember, Seabright's moon\nIt pulls less than half as hard.\nO: out to the whole moon. B: back.\nR, L: raise and lower the ground ahead.\nM: go back to Seabright.",
                "Seabright",
            );
        }
    }
    let red_actor = actor_standing(&red, FOOTHOLD, &grounds[1]);
    for (name, visual, at) in [
        (
            "Ember pad",
            cuboid("#B8BCC4", [9.0, 0.5, 9.0]),
            [0.0, 0.0, 0.05],
        ),
        (
            "Beacon",
            cuboid("#E8C547", [0.6, 5.0, 0.6]),
            [5.0, 5.0, 2.4],
        ),
        (
            "Shelter",
            cuboid("#D7DAE0", [5.0, 2.6, 3.4]),
            [9.0, -7.0, 1.2],
        ),
    ] {
        put(scene, &library, &grounds[1], &red_actor, name, visual, at)?;
    }
    scene.add_actor(red_actor);
    scene.add_actor(sky_actor(&sea));
    project.scenes.push(ember_scene);
    Ok(finish(project, library))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scene_is_called_the_same_once_it_is_a_file() {
        let project = build("Round", Mode::ThreeD).unwrap();
        let names: Vec<_> = (project.scenes.iter())
            .map(|s| {
                (
                    s.name.as_str(),
                    crate::project::scene_name_for_path(&s.path),
                )
            })
            .collect();
        assert_eq!(names.len(), 2);
        for ((name, file), is) in names.iter().zip(["Seabright", "Ember"]) {
            assert_eq!((*name, file.as_str()), (is, is));
        }
    }

    #[test]
    fn both_worlds_hold_together() {
        let project = build("x", Mode::ThreeD).unwrap();
        assert_eq!(crate::planet::troubles(&project), [""; 0]);
        assert_eq!(project.scenes.len(), 2);
        for scene in &project.scenes {
            assert_eq!(crate::planet::in_scene(scene).count(), 2);
        }
        // The pad is level land over the water, the rock stands in the sea.
        let ground = Ground::new(Arc::new(seabright()));
        let height = |north, east| height(&ground, LANDING, north, east);
        let found = [[0.0, 0.0], ROCK, [-40.0, 420.0], [330.0, -330.0]]
            .map(|[north, east]| height(north, east));
        let [pad, rock, bay, tooth] = found;
        assert!((pad - 57.0).abs() < 0.5, "{found:?}");
        assert!((25.0..70.0).contains(&rock), "{found:?}");
        assert!(bay < -20.0, "{found:?}");
        assert!(tooth > 200.0, "{found:?}");
        // And there is a way down to the foot of the rock that can be walked.
        let way: [[f64; 2]; 10] = [
            [0.0, 0.0],
            [0.0, 35.0],
            [20.0, 65.0],
            [50.0, 95.0],
            [80.0, 125.0],
            [90.0, 155.0],
            [60.0, 185.0],
            [30.0, 210.0],
            [15.0, 225.0],
            [15.0, 250.0],
        ];
        for ends in way.windows(2) {
            let [a, b] = [ends[0], ends[1]];
            let long = (b[0] - a[0]).hypot(b[1] - a[1]);
            let steps = (long / 4.0).ceil();
            let at = |k: f64| {
                let share = k / steps;
                height(a[0] + (b[0] - a[0]) * share, a[1] + (b[1] - a[1]) * share)
            };
            for k in 0..steps as u32 {
                let rise = (at(f64::from(k) + 1.0) - at(f64::from(k))) / (long / steps);
                assert!(rise.abs() < 0.8, "{rise} from {a:?} to {b:?}");
            }
        }
    }
}

//! Materials made from texture sets, to look over one map at a time under a
//! low light and a fixed exposure. One scene has a worn brass fitting on old
//! boards. The other has panels, balls and a box, next to a cube that brought
//! the same maps inside its GLB. Every material here opens in the Texture sets
//! panel, where its maps can be swapped and made again.
//!
//! `texture_set::fixture` draws the brass, the boards, the plates, the
//! plaster, the ridges and the checker by numbers, so what a pixel should be
//! is known. The fabric is a CC0
//! texture set; `res/samples/material-inspection` says whose.

use super::super::genres::{actor_at, body, finish, global, num, op, start, strand, var};
use super::super::presets::PlayerPreset;
use super::living::{act, join, label, read, write};
use crate::blocks::{InstructionKind as K, VariableDef};
use crate::components::{ActorComponent, CameraAttach, CameraView, LightKind, LightSpec};
use crate::linked::AssetLink;
use crate::material::SurfaceMaterial;
use crate::material_asset;
use crate::project::{Actor, Project, Scene};
use crate::resources::ResourceRef;
use crate::scene::{Axis, Mode, Visual};
use crate::sky::SkyKind;
use crate::texture_set::{
    self as set, Mapping, Role, Set, Slot, find, fixture, look, make,
    record::{self, Output, Record, Source},
};
use crate::ui::{UiAnchor, UiProp};
use crate::value::{Evaluated, Op, Value};
use glam::{EulerRot, Quat, Vec3};
use std::collections::BTreeMap;
use std::sync::OnceLock;

const CUBE: &str = "assets/models/Plates cube.glb";
const WHITE: &str = "#FFFFFF";
/// Metres across the fitting's back plate.
const PLATE: f32 = 0.6;

/// The maps that can be left out: the key, the variable that says whether it
/// is drawn, and what it is called.
const MAPS: [(&str, &str, &str); 5] = [
    ("1", "color", "Color"),
    ("2", "relief", "Normal"),
    ("3", "roughness", "Roughness"),
    ("4", "metal", "Metal"),
    ("5", "occlusion", "Occlusion"),
];

/// Where the camera stands and what it looks at, with its key and name.
type View = (&'static str, &'static str, [f32; 3], [f32; 3]);

const FITTING: [View; 4] = [
    ("6", "Close", [0.42, 0.3, 1.3], [0.0, 0.0, 0.0]),
    ("7", "Groove", [0.05, 0.1, 0.62], [-0.12, 0.13, 0.0]),
    ("8", "Edge on wood", [-0.55, -0.22, 0.6], [-0.33, -0.1, 0.0]),
    ("9", "All", [0.6, 0.35, 2.3], [0.0, 0.0, 0.0]),
];

const MATERIALS: [View; 6] = [
    ("6", "All", [0.0, 2.1, 5.4], [0.0, 0.85, -1.0]),
    ("7", "Plates", [-2.7, 1.15, 0.9], [-3.0, 1.05, -2.0]),
    ("8", "Plaster", [-0.9, 1.15, 0.9], [-1.0, 1.05, -2.0]),
    ("9", "Fabric", [1.1, 1.15, 0.9], [1.0, 1.05, -2.0]),
    ("0", "Ridges", [2.9, 1.15, 0.9], [3.0, 1.05, -2.0]),
    ("g", "Box and GLB", [0.0, 1.5, 3.3], [0.0, 0.45, 0.9]),
];

/// One material and the files it came from.
struct Made {
    path: String,
    material: SurfaceMaterial,
    files: Vec<(String, Vec<u8>)>,
}

/// What the editor does with a folder of maps, without an editor.
fn made(
    name: &str,
    maps: Vec<(String, Vec<u8>)>,
    decide: impl FnOnce(&mut Set),
) -> Result<Made, String> {
    let slug = set::slug(name);
    let maps: Vec<(String, Vec<u8>)> = maps
        .into_iter()
        .map(|(file, bytes)| (format!("references/textures/{slug}/{file}"), bytes))
        .collect();
    let mut pictures = make::Pictures::new();
    for (path, bytes) in &maps {
        pictures.insert(path.clone(), look::Picture::read(path, bytes)?);
    }
    let facts: Vec<_> = pictures
        .iter()
        .map(|(path, p)| (path.clone(), Ok(look::facts(p))))
        .collect();
    let mut found = find::find(&facts);
    if found.len() != 1 {
        return Err(format!("{name} isn't one texture set"));
    }
    let mut own = found.remove(0).set;
    own.name = name.into();
    decide(&mut own);
    let roles = own.roles();
    let mut sources = vec![];
    for (path, bytes) in &maps {
        sources.push(Source {
            file: path.clone(),
            name: set::file_name(path).into(),
            role: roles.get(path).copied().unwrap_or(Role::Unknown),
            sha256: set::hash(bytes),
            size: pictures[path].size,
        });
    }
    let mut files = maps;
    let mut outputs = BTreeMap::new();
    for one in make::make(&own, &pictures, &make::steady)? {
        let file = format!("assets/materials/{name}/{slug}_{}.png", one.slot.suffix());
        let bytes = one.png()?;
        let output = Output {
            file: file.clone(),
            id: String::new(),
            sha256: set::hash(&bytes),
        };
        outputs.insert(one.slot, output);
        files.push((file, bytes));
    }
    let at = |slot: Slot| {
        outputs
            .get(&slot)
            .map(|o| o.file.clone())
            .unwrap_or_default()
    };
    let material = own.material(&SurfaceMaterial::default(), at);
    let record = Record {
        version: record::VERSION,
        set: own,
        sources,
        outputs: outputs.clone(),
        made: record::made(&material),
    };
    let path = format!("assets/materials/{name}.{}", material_asset::EXTENSION);
    files.push((
        path.clone(),
        material_asset::text(&material, Some(&record))?.into_bytes(),
    ));
    Ok(Made {
        path,
        material,
        files,
    })
}

/// Fixture maps under the names a library would give them.
fn named(word: &str, maps: fixture::Maps) -> Result<Vec<(String, Vec<u8>)>, String> {
    let gl = ["plaster", "old_boards"].contains(&word);
    let end = |role: Role| match role {
        Role::BaseColor => "basecolor",
        Role::Normal if gl => "normal_gl",
        Role::Normal => "normal_dx",
        Role::Roughness => "roughness",
        Role::Metallic => "metallic",
        Role::AmbientOcclusion => "ao",
        Role::Height => "height",
        _ => "",
    };
    maps.into_iter()
        .filter(|(role, _)| !end(*role).is_empty())
        .map(|(role, map)| Ok((format!("{word}_{}.png", end(role)), map.png()?)))
        .collect()
}

struct All {
    brass: Made,
    timber: Made,
    plates: Made,
    plaster: Made,
    fabric: Made,
    ridges: Made,
    checker: Made,
    cube: Vec<u8>,
}

macro_rules! fabric {
    ($($name:literal),* $(,)?) => {
        vec![$((
            $name.to_string(),
            include_bytes!(concat!("../../../../res/samples/material-inspection/", $name)).to_vec(),
        )),*]
    };
}

fn draw() -> Result<All, String> {
    let metre = |set: &mut Set| set.coverage = [1.0, 1.0];
    let gray = || fixture::Map::of([8, 8], |_, _| [186; 3]);
    let plates = made(
        "Plates",
        named("plates", fixture::plates(512, set::Green::DirectX))?,
        metre,
    )?;
    let made_of = |slot: &str| {
        let end = format!("_{slot}.png");
        let mut all = plates.files.iter();
        all.find(|(path, _)| path.starts_with("assets/") && path.ends_with(&end))
            .map(|(_, bytes)| bytes.as_slice())
    };
    let cube = fixture::cube(
        made_of("color").ok_or("no color")?,
        made_of("normal"),
        made_of("orm"),
    );
    let ridges = fixture::Maps::from([
        (Role::BaseColor, gray()),
        (Role::Normal, fixture::ridges(256, 4, set::Green::DirectX)),
    ]);
    let squares = fixture::Maps::from([(Role::BaseColor, fixture::checker(256, 4))]);
    Ok(All {
        // One picture is the whole back plate.
        brass: made(
            "Worn brass",
            named("worn_brass", fixture::brass(1024, set::Green::DirectX))?,
            |set| {
                set.coverage = [PLATE; 2];
            },
        )?,
        timber: made(
            "Old boards",
            named("old_boards", fixture::timber(1024, set::Green::OpenGl))?,
            metre,
        )?,
        plaster: made("Plaster", named("plaster", fixture::plaster(512))?, metre)?,
        fabric: made(
            "Fabric",
            fabric![
                "technicalFabricSmall_basecolor_256.png",
                "technicalFabricSmall_normal_256.png",
                "technicalFabricSmall_orm_256.png",
                "technicalFabricSmall_sheen_256.png",
            ],
            |set| {
                set.coverage = [0.2, 0.2];
                // glTF has green pointing up.
                if let Some(normal) = &mut set.normal {
                    normal.green = Some(set::Green::OpenGl);
                }
            },
        )?,
        ridges: made("Ridges", named("ridges", ridges)?, metre)?,
        // Squares of 25 cm that stay where they are in the world.
        checker: made("Checker", named("checker", squares)?, |set| {
            metre(set);
            set.mapping = Mapping::World;
        })?,
        plates,
        cube,
    })
}

fn all() -> Result<&'static All, String> {
    static ALL: OnceLock<Result<All, String>> = OnceLock::new();
    ALL.get_or_init(draw).as_ref().map_err(Clone::clone)
}

pub(super) fn files() -> Vec<(String, Vec<u8>)> {
    let Ok(all) = all() else { return vec![] };
    let mut out = vec![(CUBE.to_string(), all.cube.clone())];
    for one in [
        &all.brass,
        &all.timber,
        &all.plates,
        &all.plaster,
        &all.fabric,
        &all.ridges,
        &all.checker,
    ] {
        out.extend(one.files.iter().cloned());
    }
    let about = include_bytes!("../../../../res/samples/material-inspection/README.md");
    out.push((
        "references/textures/fabric/README.md".into(),
        about.to_vec(),
    ));
    out
}

/// Takes one of its maps away, or brings it back, when the board says so.
fn toggles(actor: &mut Actor, material: &SurfaceMaterial) {
    let set = |path: &str, value: Value| {
        let args = vec![
            Value::text(format!("Material.material.{path}")),
            Value::text("myself"),
            value,
        ];
        act("set_property", args)
    };
    // What it wears may have been made again or swapped since: the file is
    // read from it as it goes, and put back.
    let mut kept = vec![];
    let mut file = |path: &str, name: &str| {
        let file = format!("{name} file");
        kept.push(file.clone());
        let now = format!("Material.material.{path}");
        vec![K::IfElse {
            condition: op(Op::Eq, vec![var(name), num(1.0)]),
            then_body: body(vec![set(path, var(&file))]),
            else_body: body(vec![
                K::SetVariable {
                    name: file,
                    value: read("property", &[&now, "myself"]),
                },
                set(path, Value::text("")),
            ]),
        }]
    };
    let packed = !material.roughness_texture.is_empty();
    for (n, (_, name, _)) in MAPS.into_iter().enumerate() {
        let change = match name {
            "color" if !material.albedo_texture.is_empty() => file("albedo_texture", name),
            "relief" if !material.normal_texture.is_empty() => file("normal_texture", name),
            "roughness" if packed => vec![set("maps.roughness", var(name))],
            // The dial multiplies the map, so left at one without it, it
            // would make all of the surface metal.
            "metal" if packed => vec![set("maps.metallic", var(name)), set("metallic", var(name))],
            "occlusion" if packed => vec![set("maps.occlusion", var(name))],
            _ => continue,
        };
        let mut told = vec![K::WhenMessage { name: name.into() }];
        told.extend(change);
        actor.push_strand(strand(420 * n as i32, told));
    }
    for name in kept {
        actor.variables.push(VariableDef {
            name,
            value: Evaluated::Text(String::new()),
        });
    }
}

fn piece(scene: &mut Scene, name: &str, visual: Visual, at: [f32; 3], of: &Made) {
    let mut actor = actor_at(name, visual, at);
    actor.components.remove("Body");
    actor.components.insert(ActorComponent::Material {
        material: of.material.clone(),
        source: Some(AssetLink {
            source: ResourceRef {
                id: String::new(),
                path: of.path.clone(),
            },
            ..AssetLink::default()
        }),
    });
    toggles(&mut actor, &of.material);
    scene.add_actor(actor);
}

/// The yaw and pitch of somebody at `from` who looks at `to`.
fn facing(from: [f32; 3], to: [f32; 3]) -> [f32; 2] {
    let turn = Quat::look_at_rh(from.into(), to.into(), Vec3::Y).inverse();
    let (yaw, pitch, _) = turn.to_euler(EulerRot::YXZ);
    [pitch.to_degrees(), yaw.to_degrees()]
}

fn camera(views: &[View]) -> Actor {
    let (_, _, from, to) = views[0];
    let mut camera = Actor::blank("Camera", Mode::ThreeD);
    camera.components.remove("Look");
    let [pitch, yaw] = facing(from, to);
    let place = camera.components.placement_mut();
    (place.position, place.rotation) = (from, [pitch, yaw, 0.0]);
    camera.components.insert(ActorComponent::Camera {
        camera: CameraAttach {
            view: CameraView::FirstPerson,
            offset: [0.0; 3],
            pitch: 0.0,
            fov: 50.0,
            ..Default::default()
        },
    });
    for (n, (key, _, from, to)) in views.iter().copied().enumerate() {
        let [x, y, z] = from.map(|v| num(v.into()));
        let mut go = vec![K::WhenKeyPressed { key: key.into() }, K::GoTo { x, y, z }];
        let [pitch, yaw] = facing(from, to);
        for (axis, angle) in [(Axis::X, pitch), (Axis::Y, yaw), (Axis::Z, 0.0)] {
            go.push(K::SetRotation {
                axis,
                degrees: num(f64::from(angle)),
            });
        }
        camera.push_strand(strand(360 * n as i32, go));
    }
    camera
}

/// Says which maps are drawn, and hears the keys. M goes to `other`.
fn board(views: &[View], other: &str) -> Actor {
    let mut board = Actor::blank("Board", Mode::ThreeD);
    board.components.remove("Look");
    let state = || {
        let mut line = vec![];
        for (n, (key, name, word)) in MAPS.into_iter().enumerate() {
            let gap = if n == 0 { "" } else { "   " };
            line.push(Value::text(format!("{gap}{key} {word} [")));
            line.push(op(
                Op::LetterOf,
                vec![op(Op::Add, vec![var(name), num(1.0)]), Value::text("-x")],
            ));
            line.push(Value::text("]"));
        }
        write("maps", join(line))
    };
    let mut told = vec![K::WhenStarted];
    told.extend(label("maps", UiAnchor::Top, 0.0, 12.0, 760.0, 30.0));
    told.extend(label("keys", UiAnchor::Bottom, 0.0, -12.0, 760.0, 30.0));
    let views: Vec<String> = views
        .iter()
        .map(|v| format!("{} {}", v.0.to_uppercase(), v.1))
        .collect();
    told.push(write(
        "keys",
        Value::text(format!(
            "{}   L Light from in front   M {other}",
            views.join("   ")
        )),
    ));
    for name in ["maps", "keys"] {
        told.push(K::SetUiProp {
            prop: UiProp::TextSize,
            element: Value::text(name),
            value: num(14.0),
        });
    }
    // A scene opens with all of its maps drawn.
    for (_, name, _) in MAPS {
        told.push(K::SetVariable {
            name: name.into(),
            value: num(1.0),
        });
    }
    told.push(state());
    board.push_strand(strand(0, told));
    let go = K::SwitchScene {
        scene: Value::text(other),
        transition: Value::text("Cut"),
    };
    board.push_strand(strand(
        2400,
        vec![K::WhenKeyPressed { key: "m".into() }, go],
    ));
    for (n, (key, name, _)) in MAPS.into_iter().enumerate() {
        let flip = vec![
            K::WhenKeyPressed { key: key.into() },
            K::SetVariable {
                name: name.into(),
                value: op(Op::Sub, vec![num(1.0), var(name)]),
            },
            K::Broadcast { name: name.into() },
            state(),
        ];
        board.push_strand(strand(360 * (n as i32 + 1), flip));
    }
    board
}

/// A light that L turns on and off.
fn front(from: [f32; 3], to: [f32; 3], lumens: f64) -> Actor {
    let mut lamp = Actor::blank("Front light", Mode::ThreeD);
    lamp.components.remove("Look");
    let [pitch, yaw] = facing(from, to);
    let place = lamp.components.placement_mut();
    (place.position, place.rotation) = (from, [pitch, yaw, 0.0]);
    lamp.components.insert(ActorComponent::Light {
        light: LightSpec {
            kind: LightKind::Spot,
            intensity: 0.0,
            range: 20.0,
            inner_angle: 30.0,
            outer_angle: 50.0,
            ..LightSpec::default()
        },
    });
    let on = op(Op::Sub, vec![num(1.0), var("front light")]);
    lamp.push_strand(strand(
        0,
        vec![
            K::WhenKeyPressed { key: "l".into() },
            K::SetVariable {
                name: "front light".into(),
                value: on,
            },
            act(
                "set_property",
                vec![
                    Value::text("Light.intensity"),
                    Value::text("myself"),
                    op(Op::Mul, vec![var("front light"), num(lumens)]),
                ],
            ),
        ],
    ));
    lamp
}

/// A low sun, the same light from all round and an exposure that stays put.
fn lit(scene: &mut Scene, views: &[View], sun: [f32; 3]) {
    let world = &mut scene.world;
    (world.camera.position, world.camera.look_at) = (views[0].2, views[0].3);
    world.background = "#20242A".into();
    world.lighting.light_direction = sun;
    world.lighting.illuminance = 12_000.0;
    world.post.exposure_ev = 11.5;
    world.post.auto_exposure.enabled = false;
    world.post.bloom_enabled = false;
}

fn block(size: [f32; 3]) -> Visual {
    Visual::Cuboid {
        color: WHITE.into(),
        size,
    }
}

fn ball(radius: f32) -> Visual {
    Visual::Sphere {
        color: WHITE.into(),
        radius,
    }
}

/// The fitting: a back plate and a pull on two posts, on a piece of old wall.
fn fitting(scene: &mut Scene, all: &All) {
    scene.actors.clear();
    piece(
        scene,
        "Boards",
        block([2.0, 1.4, 0.08]),
        [0.0, 0.0, -0.04],
        &all.timber,
    );
    piece(
        scene,
        "Back plate",
        block([PLATE, PLATE, 0.03]),
        [0.0, 0.0, 0.015],
        &all.brass,
    );
    let bar = |height: f32| Visual::Capsule {
        color: WHITE.into(),
        radius: 0.022,
        height,
    };
    for (name, y) in [("Upper post", 0.1), ("Lower post", -0.1)] {
        piece(scene, name, ball(0.035), [0.0, y, 0.045], &all.brass);
    }
    piece(scene, "Pull", bar(0.3), [0.0, 0.0, 0.085], &all.brass);
    for actor in [
        front([0.5, 0.6, 2.2], [0.0; 3], 20_000.0),
        board(&FITTING, "Materials"),
        camera(&FITTING),
    ] {
        scene.add_actor(actor);
    }
    lit(scene, &FITTING, [-3.0, 1.9, 1.5]);
    // Brass shows what is around it, so there is something around it.
    let sky = &mut scene.world.sky;
    sky.kind = SkyKind::Gradient;
    (sky.lighting, sky.reflections) = (true, true);
}

fn materials(scene: &mut Scene, all: &All) {
    scene.actors.clear();
    for (n, (word, of)) in [
        ("Plates", &all.plates),
        ("Plaster", &all.plaster),
        ("Fabric", &all.fabric),
        ("Ridges", &all.ridges),
    ]
    .into_iter()
    .enumerate()
    {
        let x = n as f32 * 2.0 - 3.0;
        piece(
            scene,
            &format!("{word} panel"),
            block([1.9, 1.9, 0.1]),
            [x, 1.0, -2.0],
            of,
        );
        piece(
            scene,
            &format!("{word} ball"),
            ball(0.45),
            [x, 0.5, -0.7],
            of,
        );
    }
    piece(
        scene,
        "Plates box",
        block([1.0; 3]),
        [-0.8, 0.5, 0.9],
        &all.plates,
    );
    let cube = Visual::Model {
        path: CUBE.into(),
        tint: WHITE.into(),
        scale: [1.0; 3],
        animation: String::new(),
    };
    let mut cube = actor_at("Plates GLB, its own material", cube, [0.8, 0.5, 0.9]);
    cube.components.remove("Body");
    scene.add_actor(cube);
    let floor = Visual::Plane {
        color: WHITE.into(),
        size: [10.0, 8.0],
    };
    piece(
        scene,
        "Floor, squares of 25 cm",
        floor,
        [0.0; 3],
        &all.checker,
    );
    for actor in [
        front([0.0, 3.4, 5.6], [0.0, 0.6, -1.0], 250_000.0),
        board(&MATERIALS, "Fitting"),
        camera(&MATERIALS),
    ] {
        scene.add_actor(actor);
    }
    // Almost along the panels, so every dent shows.
    lit(scene, &MATERIALS, [-6.0, 2.6, 1.9]);
    // Enough from all round for occlusion to have something to dim.
    scene.world.lighting.ambient_brightness = 900.0;
}

pub(super) fn build(name: &str, mode: Mode) -> Result<Project, String> {
    if !mode.is_3d() {
        return Err("Material inspection is 3D only".into());
    }
    let all = all()?;
    let (mut project, library, _) = start(name, mode, PlayerPreset::FirstPerson3d, |_| {})?;
    for (_, name, _) in MAPS {
        global(&mut project, name, 1.0);
    }
    global(&mut project, "front light", 0.0);
    let first = project.active_scene.clone();
    project.rename_scene(&first, "Fitting")?;
    fitting(project.active_scene_mut(), all);
    project.add_scene("Materials", Some(mode));
    materials(project.active_scene_mut(), all);
    project.set_default_scene(&first)?;
    project.set_active_scene(&first)?;
    Ok(finish(project, library))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_material_is_a_set_that_can_be_made_again() {
        let project = build("Look", Mode::ThreeD).unwrap();
        let files: BTreeMap<String, Vec<u8>> = files().into_iter().collect();
        let mut seen = 0;
        for actor in project.scenes.iter().flat_map(|s| &s.actors) {
            let Some(ActorComponent::Material { material, source }) =
                actor.components.get("Material")
            else {
                continue;
            };
            seen += 1;
            for path in material.maps_named() {
                assert!(files.contains_key(path), "{}: {path}", actor.name);
            }
            let path = &source.as_ref().unwrap().source.path;
            let text = String::from_utf8(files[path].clone()).unwrap();
            let file: serde_json::Value = serde_json::from_str(&text).unwrap();
            let record: Record = serde_json::from_value(file["texture_set"].clone()).unwrap();
            for source in &record.sources {
                assert_eq!(set::hash(&files[&source.file]), source.sha256);
            }
            for output in record.outputs.values() {
                assert_eq!(set::hash(&files[&output.file]), output.sha256);
            }
        }
        assert_eq!(seen, 5 + 10);
        // The sheen isn't drawn, and isn't forgotten.
        let fabric = all().unwrap();
        let text = String::from_utf8(fabric.fabric.files.last().unwrap().1.clone()).unwrap();
        assert!(text.contains("technicalFabricSmall_sheen_256.png"));
    }
}

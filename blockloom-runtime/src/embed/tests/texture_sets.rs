//! What an imported texture set comes to on the screen, held to numbers. The
//! pictures are linear captures from before tone mapping, so a wrong channel,
//! gamma, size or green is off by more than any rounding.
//!
//! `BLOCKLOOM_TEST_DUMP=<folder>` keeps every picture as a PNG.

use super::*;
use blockloom_core::components::ActorComponent;
use blockloom_core::material::{MapReading, SurfaceMaterial};
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::Visual;
use blockloom_core::texture_set::make::{self, Pictures};
use blockloom_core::texture_set::{
    Channel, Green, Mapping, NormalPick, Pick, Role, Set, fixture, look,
};
use std::path::PathBuf;

const WIDE: u32 = 640;
const HIGH: u32 = 480;

/// One world that is shown one project after another.
struct Studio {
    to_world: std::sync::mpsc::Sender<EditorMessage>,
    reports: std::sync::mpsc::Receiver<RuntimeMessage>,
    exchange: Arc<FrameExchange>,
    world: Option<std::thread::JoinHandle<()>>,
    dir: PathBuf,
    shots: usize,
    last: Option<(u64, usize)>,
}

/// A picture in linear light.
struct Shot(image::Rgba32FImage);

impl Shot {
    /// The mean of a patch about a spot, both as parts of the whole.
    fn patch(&self, x: f32, y: f32, side: f32) -> Vec3 {
        let (w, h) = (self.0.width() as f32, self.0.height() as f32);
        let half = side * w / 2.0;
        let (x, y) = (x * w, y * h);
        let mut sum = Vec3::ZERO;
        let mut count = 0.0;
        for py in (y - half).max(0.0) as u32..((y + half).ceil() as u32).min(h as u32) {
            for px in (x - half).max(0.0) as u32..((x + half).ceil() as u32).min(w as u32) {
                let p = self.0.get_pixel(px, py).0;
                sum += Vec3::new(p[0], p[1], p[2]);
                count += 1.0;
            }
        }
        sum / count
    }

    fn middle(&self) -> Vec3 {
        self.patch(0.5, 0.5, 0.04)
    }

    /// How far two pictures are apart, as a part of how bright they are.
    fn apart(&self, other: &Self) -> f32 {
        let (mut off, mut all) = (0.0, 0.0);
        for (a, b) in self.0.pixels().zip(other.0.pixels()) {
            for c in 0..3 {
                off += (a.0[c] - b.0[c]).abs();
                all += (a.0[c] + b.0[c]) / 2.0;
            }
        }
        off / all
    }
}

fn near(a: Vec3, b: Vec3, part: f32, what: &str) {
    let off = (a - b).abs().max_element() / a.max(b).max_element().max(1e-6);
    assert!(
        off <= part,
        "{what}: {a} and {b} are {:.1} percent apart",
        off * 100.0
    );
}

impl Studio {
    fn open(name: &str) -> Self {
        blockloom_core::init();
        let dir =
            std::env::temp_dir().join(format!("blockloom-sets-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        let (to_world, incoming) = std::sync::mpsc::channel();
        let (outgoing, reports) = std::sync::mpsc::channel();
        let exchange = FrameExchange::new(|| {});
        exchange.resize(WIDE, HIGH, 1.0);
        let frames = exchange.clone();
        let world = std::thread::spawn(move || {
            run(Embedded {
                mode: Mode::ThreeD,
                incoming,
                outgoing,
                frames,
            });
        });
        to_world
            .send(EditorMessage::SceneView(game_camera()))
            .unwrap();
        Self {
            to_world,
            reports,
            exchange,
            world: Some(world),
            dir,
            shots: 0,
            last: None,
        }
    }

    /// One picture of the world as it is right now.
    fn capture(&mut self, name: &str) -> Shot {
        self.shots += 1;
        let path = self.dir.join(format!("shot-{}.exr", self.shots));
        self.to_world
            .send(EditorMessage::CaptureExr {
                path: path.to_string_lossy().into_owned(),
            })
            .unwrap();
        let started = std::time::Instant::now();
        loop {
            // Where there is a display ring, somebody has to take its frames.
            if let Some((generation, index)) = self.exchange.latest()
                && self.last != Some((generation, index))
            {
                self.last = Some((generation, index));
                self.exchange.hold(generation, index);
                self.exchange.presented();
            }
            if let Ok(shot) = image::open(&path) {
                std::fs::remove_file(&path).ok();
                return Shot(shot.into_rgba32f());
            }
            assert!(started.elapsed() < test_deadline(), "no picture of {name}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The project once all of it has come in: pictures until two that show
    /// something are the same.
    fn shoot(&mut self, name: &str, project: &Project) -> Shot {
        let first = self.shots == 0;
        self.to_world
            .send(EditorMessage::Load {
                project: Box::new(project.clone()),
                dir: Some(self.dir.to_string_lossy().into_owned()),
            })
            .unwrap();
        let least = if first { 8 } else { 4 };
        let mut shot = self.capture(name);
        for n in 1.. {
            let next = self.capture(name);
            let seen = next.0.pixels().any(|p| p.0[1] > 1e-4);
            let still = seen && next.apart(&shot) < 1e-5;
            shot = next;
            if still && n >= least {
                break;
            }
            assert!(n < 200, "{name} never stands still");
        }
        for report in self.reports.try_iter() {
            if let RuntimeMessage::Error { message, .. } | RuntimeMessage::Fatal { message, .. } =
                report
            {
                // A software GPU has no frames to share. It draws all the same.
                assert!(message.contains("share frames"), "{name}: {message}");
            }
        }
        if let Some(out) = std::env::var_os("BLOCKLOOM_TEST_DUMP") {
            let flat = image::RgbImage::from_fn(shot.0.width(), shot.0.height(), |x, y| {
                let p = shot.0.get_pixel(x, y).0;
                image::Rgb([0, 1, 2].map(|c| {
                    let v = p[c].clamp(0.0, 1.0);
                    let v = if v <= 0.003_130_8 {
                        v * 12.92
                    } else {
                        1.055 * v.powf(1.0 / 2.4) - 0.055
                    };
                    (v * 255.0).round() as u8
                }))
            });
            std::fs::create_dir_all(&out).unwrap();
            flat.save(PathBuf::from(out).join(format!("{name}.png")))
                .unwrap();
        }
        shot
    }

    /// Takes maps the whole way the editor does and answers the material.
    fn import(&self, name: &str, maps: &fixture::Maps, set: Set) -> SurfaceMaterial {
        let mut set = set;
        let pick = |role: Role, channel: Channel| {
            maps.contains_key(&role).then(|| Pick {
                source: format!("{role:?}"),
                channel,
                invert: false,
            })
        };
        // Out of one packed picture where there is one.
        let packed = maps.contains_key(&Role::Packed);
        let lane = |role: Role, channel: Channel| match packed {
            true => pick(Role::Packed, channel),
            false => pick(role, Channel::R),
        };
        set.occlusion = lane(Role::AmbientOcclusion, Channel::R);
        set.roughness = lane(Role::Roughness, Channel::G);
        set.metallic = lane(Role::Metallic, Channel::B);
        self.import_as(name, maps, set)
    }

    /// The same, with the set's channels as they stand.
    fn import_as(&self, name: &str, maps: &fixture::Maps, mut set: Set) -> SurfaceMaterial {
        set.base_color = Some(Pick {
            source: format!("{:?}", Role::BaseColor),
            channel: Channel::R,
            invert: false,
        });
        if set.normal.is_none() && maps.contains_key(&Role::Normal) {
            set.normal = Some(NormalPick {
                source: format!("{:?}", Role::Normal),
                green: Some(Green::OpenGl),
            });
        }
        let pictures: Pictures = maps
            .iter()
            .map(|(role, map)| {
                let png = map.png().unwrap();
                (
                    format!("{role:?}"),
                    look::Picture::read("map.png", &png).unwrap(),
                )
            })
            .collect();
        for made in make::make(&set, &pictures, &make::steady).unwrap() {
            let path = self
                .dir
                .join(format!("assets/{name}_{}.png", made.slot.suffix()));
            std::fs::write(path, made.png().unwrap()).unwrap();
        }
        set.material(&SurfaceMaterial::default(), |slot| {
            format!("assets/{name}_{}.png", slot.suffix())
        })
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        let _ = self.to_world.send(EditorMessage::Shutdown);
        if let Some(world) = self.world.take() {
            let _ = world.join();
        }
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

const WHITE: &str = "#FFFFFF";

fn cube(size: f32) -> Visual {
    Visual::Cuboid {
        color: WHITE.into(),
        size: [size; 3],
    }
}

/// A dark room with one thing in it, a sun from `sun` and a camera.
fn room(visual: Visual, material: SurfaceMaterial, sun: [f32; 3], eye: [f32; 3]) -> Project {
    let mut room = dark_room(false);
    room.actors.clear();
    room.world.camera.position = eye;
    room.world.camera.look_at = [0.0; 3];
    room.world.lighting.light_direction = sun;
    room.world.lighting.illuminance = 8_000.0;
    room.world.post.exposure_ev = 11.0;
    let mut thing = Actor::new("Thing", visual);
    thing.components.placement_mut().position = [0.0; 3];
    thing.components.insert(ActorComponent::Material {
        material,
        source: None,
    });
    room.actors.push(thing);
    room
}

fn mapped(mapping: Mapping, coverage: [f32; 2]) -> Set {
    Set {
        name: "Test".into(),
        mapping,
        coverage,
        ..Set::default()
    }
}

/// Color, roughness and metal come to what the same numbers on the dials
/// come to, whatever lays them on, and occlusion dims the sky and not the
/// sun.
#[test]
#[ignore = "needs a GPU"]
fn every_channel_draws_as_the_dial_it_stands_for() {
    let mut studio = Studio::open("dials");
    let mut maps = fixture::distinct(64);
    // In eight bits the flattest normal there is leans a fifth of a degree,
    // which a shiny surface shows. It is looked at by itself.
    let level = maps.remove(&Role::Normal).unwrap();
    let (sun, eye) = ([1.0, 1.4, 2.0], [0.3, 0.2, 2.2]);
    let dialed = |visual: fn(String) -> Visual, rough: u8, metal: u8| {
        let material = SurfaceMaterial {
            roughness: f32::from(rough) / 255.0,
            metallic: f32::from(metal) / 255.0,
            ..SurfaceMaterial::default()
        };
        room(visual(hex(fixture::COLOR)), material, sun, eye)
    };
    let boxed: fn(String) -> Visual = |color| Visual::Cuboid {
        color,
        size: [1.5; 3],
    };
    let ball: fn(String) -> Visual = |color| Visual::Sphere { color, radius: 0.9 };
    for (shape, visual) in [("box", boxed), ("ball", ball)] {
        let want = studio.shoot(
            &format!("dials-{shape}"),
            &dialed(visual, fixture::ROUGH, fixture::METAL),
        );
        // What a mixed up channel would look like, so agreeing says something.
        let mixed = studio.shoot(
            &format!("mixed-{shape}"),
            &dialed(visual, fixture::METAL, fixture::ROUGH),
        );
        assert!(want.apart(&mixed) > 0.05, "{}", want.apart(&mixed));
        for mapping in [Mapping::Object, Mapping::World, Mapping::Unwrapped] {
            let material = studio.import("distinct", &maps, mapped(mapping, [0.7, 0.7]));
            let name = format!("maps-{shape}-{mapping:?}");
            let got = studio.shoot(&name, &room(visual(WHITE.into()), material, sun, eye));
            let apart = got.apart(&want);
            assert!(apart < 0.005, "{name}: {:.2} percent apart", apart * 100.0);
        }
        let mut flat = maps.clone();
        flat.insert(Role::Normal, level.clone());
        let material = studio.import("level", &flat, mapped(Mapping::Object, [0.7, 0.7]));
        let name = format!("maps-{shape}-level-normal");
        let got = studio.shoot(&name, &room(visual(WHITE.into()), material, sun, eye));
        let apart = got.apart(&want);
        assert!(apart < 0.03, "{name}: {:.2} percent apart", apart * 100.0);
    }

    // Sky and ambient light alone: occlusion takes what it says off.
    let ambient = |material: SurfaceMaterial| {
        let mut room = room(cube(1.5), material, sun, eye);
        room.world.lighting.illuminance = 0.0;
        room.world.lighting.ambient_brightness = 4_000.0;
        room
    };
    let mut open = maps.clone();
    open.remove(&Role::Packed);
    let dim = studio.import("dim", &open, mapped(Mapping::Object, [1.0, 1.0]));
    open.remove(&Role::AmbientOcclusion);
    let bright = studio.import("bright", &open, mapped(Mapping::Object, [1.0, 1.0]));
    let bare = studio.shoot("occlusion-none", &ambient(bright)).middle();
    let occluded = studio.shoot("occlusion", &ambient(dim)).middle();
    let part = occluded / bare;
    let said = f32::from(fixture::OCCLUSION) / 255.0;
    near(
        part,
        Vec3::splat(said),
        0.03,
        "occlusion under ambient light",
    );
}

/// A gray surface that is no metal stays one, and a mask tells metal from
/// paint right where it says.
#[test]
#[ignore = "needs a GPU"]
fn a_dielectric_stays_gray_and_a_mask_cuts_metal_out() {
    let mut studio = Studio::open("mask");
    let (sun, eye) = ([0.4, 0.6, 2.0], [0.0, 0.0, 2.2]);
    let plaster = studio.import(
        "plaster",
        &fixture::plaster(256),
        mapped(Mapping::Object, [2.0, 2.0]),
    );
    assert_eq!(plaster.metallic, 0.0);
    let gray = studio
        .shoot("plaster", &room(cube(2.0), plaster, sun, eye))
        .patch(0.5, 0.5, 0.5);
    assert!(gray.min_element() > 0.0);
    near(
        gray,
        Vec3::splat(gray.element_sum() / 3.0),
        0.01,
        "gray stays gray",
    );

    // Metal on the left half, paint of the same color on the right.
    let half = |on: [u8; 3], off: [u8; 3]| {
        fixture::Map::of([256, 256], move |x, _| if x < 128 { on } else { off })
    };
    let maps = fixture::Maps::from([
        (Role::BaseColor, half([200, 150, 60], [200, 150, 60])),
        (Role::Roughness, half([128; 3], [128; 3])),
        (Role::Metallic, half([255; 3], [0; 3])),
    ]);
    let masked = studio.import("mask", &maps, mapped(Mapping::Object, [2.0, 2.0]));
    let shot = studio.shoot("metal-mask", &room(cube(2.0), masked, sun, eye));
    for (x, metallic) in [(0.25, 1.0), (0.75, 0.0)] {
        let material = SurfaceMaterial {
            metallic,
            roughness: 128.0 / 255.0,
            ..SurfaceMaterial::default()
        };
        let visual = Visual::Cuboid {
            color: hex([200, 150, 60]),
            size: [2.0; 3],
        };
        let want = studio.shoot(
            &format!("mask-dial-{metallic}"),
            &room(visual, material, sun, eye),
        );
        near(
            shot.patch(x, 0.5, 0.06),
            want.patch(x, 0.5, 0.06),
            0.01,
            "a side of the mask",
        );
    }
    let (metal, paint) = (shot.patch(0.25, 0.5, 0.06), shot.patch(0.75, 0.5, 0.06));
    assert!(
        (metal - paint).abs().max_element() > metal.max_element().max(paint.max_element()) * 0.3
    );
}

/// Relief faces the way it was painted: on every side of a box, on all three
/// ways of laying it on, turned and not, and from either kind of file.
#[test]
#[ignore = "needs a GPU"]
fn relief_faces_the_light_it_was_painted_for() {
    relief(&[Mapping::Object, Mapping::World]);
}

#[test]
#[ignore = "needs a GPU"]
fn relief_follows_a_surface_s_own_uvs() {
    relief(&[Mapping::Unwrapped]);
}

fn relief(mappings: &[Mapping]) {
    let projected = !mappings.contains(&Mapping::Unwrapped);
    let mut studio = Studio::open(if projected { "relief" } else { "relief-uvs" });
    let ridged = |green: Green| {
        fixture::Maps::from([
            (Role::BaseColor, fixture::Map::of([8, 8], |_, _| [190; 3])),
            (Role::Normal, fixture::ridges(256, 4, green)),
        ])
    };
    let set = |mapping: Mapping, green: Green| Set {
        normal: Some(NormalPick {
            source: format!("{:?}", Role::Normal),
            green: Some(green),
        }),
        ..mapped(mapping, [1.0, 1.0])
    };
    let gl = studio.import(
        "gl",
        &ridged(Green::OpenGl),
        set(Mapping::Object, Green::OpenGl),
    );
    let dx = studio.import(
        "dx",
        &ridged(Green::DirectX),
        set(Mapping::Object, Green::DirectX),
    );
    let bytes =
        |name: &str| std::fs::read(studio.dir.join(format!("assets/{name}_normal.png"))).unwrap();
    assert_eq!(
        bytes("gl"),
        bytes("dx"),
        "both kinds come to the same picture"
    );
    drop(dx);
    let ramp = fixture::Map::of([256, 256], |x, y| [x as u8, y as u8, 40]);
    std::fs::write(studio.dir.join("assets/ramp.png"), ramp.png().unwrap()).unwrap();
    std::fs::write(
        studio.dir.join("assets/cube.glb"),
        fixture::cube(&ramp.png().unwrap(), None, None),
    )
    .unwrap();
    // The same file taken at the wrong word is the wrong way up.
    let wrong = studio.import(
        "wrong",
        &ridged(Green::DirectX),
        set(Mapping::Object, Green::OpenGl),
    );
    // Seen from in front of each wall, and what is up there.
    let walls = [
        ("south", Vec3::Z, Vec3::Y),
        ("north", Vec3::NEG_Z, Vec3::Y),
        ("east", Vec3::X, Vec3::Y),
        ("west", Vec3::NEG_X, Vec3::Y),
        // On a floor the top of the picture is north.
        ("top", Vec3::Y, Vec3::NEG_Z),
    ];
    // How much of a wall is bright, going over the ridges the way they
    // climb. Their broad sides face up the picture.
    let broad = |shot: &Shot, across: bool| {
        let (w, h) = shot.0.dimensions();
        let side = h / 4;
        let line: Vec<f32> = (0..side * 2)
            .map(|n| match across {
                true => shot.0.get_pixel(w / 2 - side + n, h / 2).0[1],
                false => shot.0.get_pixel(w / 2, h / 2 - side + n).0[1],
            })
            .collect();
        let top = line.iter().copied().fold(0.0, f32::max);
        line.iter().filter(|v| **v > top * 0.6).count() as f32 / line.len() as f32
    };
    let mut shot = |name: String,
                    visual: &Visual,
                    material: &SurfaceMaterial,
                    face: Vec3,
                    sun: Vec3,
                    turn: [f32; 3]| {
        let mut eye = face * 2.1;
        // Straight down has no up of its own.
        eye.z += if face == Vec3::Y { 0.002 } else { 0.0 };
        let mut room = room(
            visual.clone(),
            material.clone(),
            sun.to_array(),
            eye.to_array(),
        );
        room.actors[0].components.placement_mut().rotation = turn;
        studio.shoot(&name, &room)
    };
    // Red grows to the right of this picture, and green down it.
    let ramp = |material: &SurfaceMaterial| SurfaceMaterial {
        albedo_texture: "assets/ramp.png".into(),
        normal_texture: String::new(),
        ..material.clone()
    };
    let box_of_ours = cube(1.5);
    let model = Visual::Model {
        path: "assets/cube.glb".into(),
        tint: WHITE.into(),
        scale: [1.5; 3],
        animation: String::new(),
    };
    for (mapping, visual, what) in [
        (Mapping::Object, &box_of_ours, "box"),
        (Mapping::World, &box_of_ours, "box"),
        // By its own UVs, whichever way round they run.
        (Mapping::Unwrapped, &box_of_ours, "box"),
        (Mapping::Unwrapped, &model, "model"),
    ] {
        if !mappings.contains(&mapping) {
            continue;
        }
        let material = SurfaceMaterial {
            box_projection: projected,
            maps: MapReading {
                object_space: mapping == Mapping::Object,
                upright: projected,
                ..gl.maps
            },
            ..gl.clone()
        };
        for (name, face, up) in walls {
            let name = format!("relief-{mapping:?}-{what}-{name}");
            let right = up.cross(face);
            let seen = shot(
                format!("{name}-ramp"),
                visual,
                &ramp(&material),
                face,
                face,
                [0.0; 3],
            );
            let green = |x: f32, y: f32| seen.patch(0.5 + x, 0.5 + y, 0.01).y;
            // Inside one tile, wherever the picture starts.
            let (along, down) = (
                green(0.07, 0.02) - green(0.02, 0.02),
                green(0.02, 0.09) - green(0.02, 0.02),
            );
            let across = along.abs() > down.abs();
            // Where the top of the picture is on this wall.
            let top = match across {
                true => -right * along.signum(),
                false => up * down.signum(),
            };
            if projected || what == "model" {
                // A GLB comes in facing the way a game's things do, half a
                // turn around from its file.
                let turned = what == "model" && face == Vec3::Y;
                assert_eq!(top, if turned { -up } else { up }, "{name} stands upright");
            }
            let low = |from: Vec3| (from + face * 0.45).normalize();
            let lit = broad(
                &shot(
                    format!("{name}-up"),
                    visual,
                    &material,
                    face,
                    low(top),
                    [0.0; 3],
                ),
                across,
            );
            let unlit = broad(
                &shot(
                    format!("{name}-down"),
                    visual,
                    &material,
                    face,
                    low(-top),
                    [0.0; 3],
                ),
                across,
            );
            assert!(
                lit > 0.6 && unlit < 0.4,
                "{name}: {lit:.2} bright lit from the top of the picture, {unlit:.2} from under it"
            );
        }
    }
    if !projected {
        return;
    }
    let low = (Vec3::Y + Vec3::Z * 0.45).normalize();
    let upside = broad(
        &shot(
            "relief-wrong".into(),
            &box_of_ours,
            &wrong,
            Vec3::Z,
            low,
            [0.0; 3],
        ),
        false,
    );
    assert!(
        upside < 0.4,
        "taken at the wrong word it shows: {upside:.2}"
    );

    // Half a turn puts the picture on its head with the object, and the
    // relief goes with it. On the world's own axes neither moves.
    let turned = broad(
        &shot(
            "relief-turned".into(),
            &box_of_ours,
            &gl,
            Vec3::Z,
            low,
            [0.0, 0.0, 180.0],
        ),
        false,
    );
    assert!(turned < 0.4, "{turned:.2}");
    let world = SurfaceMaterial {
        maps: MapReading {
            object_space: false,
            ..gl.maps
        },
        ..gl.clone()
    };
    let stays = broad(
        &shot(
            "relief-turned-world".into(),
            &box_of_ours,
            &world,
            Vec3::Z,
            low,
            [0.0, 0.0, 180.0],
        ),
        false,
    );
    assert!(stays > 0.6, "{stays:.2}");
    // A picture turned by the Rotation dial keeps its relief true: half a
    // turn of it is the same as half a turn of the object.
    let dial = SurfaceMaterial {
        rotation: 180.0,
        ..gl.clone()
    };
    let dialed = broad(
        &shot(
            "relief-dial".into(),
            &box_of_ours,
            &dial,
            Vec3::Z,
            low,
            [0.0; 3],
        ),
        false,
    );
    assert!((dialed - turned).abs() < 0.05, "{dialed:.2} {turned:.2}");
}

/// A metre of picture is a metre of wall, on any shape, at any scale of the
/// object, and it stands the right way up.
#[test]
#[ignore = "needs a GPU"]
fn a_metre_of_picture_is_a_metre_of_wall() {
    let mut studio = Studio::open("metres");
    // Squares of a quarter of the picture, the top left one red and the one
    // right of it green.
    let maps = fixture::Maps::from([(Role::BaseColor, fixture::checker(256, 4))]);
    let sun = [0.0, 0.0, 1.0];
    let eye = [0.0, 0.0, 4.0];
    let fov: f32 = 75.0;
    let count = |shot: &Shot| {
        // Changes of color along the middle of a row of squares.
        let (w, h) = shot.0.dimensions();
        let y = h / 2 + 4;
        let row: Vec<[f32; 4]> = (0..w).map(|x| shot.0.get_pixel(x, y).0).collect();
        let top = row
            .iter()
            .flat_map(|p| &p[..3])
            .copied()
            .fold(0.0, f32::max);
        let edges: Vec<u32> = (1..w)
            .filter(|x| {
                let (a, b) = (row[*x as usize - 1], row[*x as usize]);
                (0..3).any(|c| (a[c] - b[c]).abs() > 0.15 * top)
            })
            .collect();
        // The mean distance between edges, a soft one counted once.
        let mut solid: Vec<u32> = vec![];
        for e in edges {
            if solid.last().is_none_or(|l| e > l + 3) {
                solid.push(e);
            }
        }
        let inner = &solid[1..solid.len() - 1];
        (inner[inner.len() - 1] - inner[0]) as f32 / (inner.len() - 1) as f32
    };
    let plain = |size: [f32; 3]| Visual::Cuboid {
        color: WHITE.into(),
        size,
    };
    let mut widths = vec![];
    for (name, mapping, coverage, size, scale) in [
        ("one-metre", Mapping::Object, 1.0, 2.0, 1.0),
        ("two-metres", Mapping::Object, 2.0, 2.0, 1.0),
        ("grown", Mapping::Object, 1.0, 1.0, 2.0),
        ("world", Mapping::World, 1.0, 2.0, 1.0),
        ("uvs", Mapping::Unwrapped, 1.0, 2.0, 1.0),
    ] {
        let material = studio.import(name, &maps, mapped(mapping, [coverage, coverage]));
        let mut room = room(plain([size; 3]), material, sun, eye);
        room.actors[0].components.placement_mut().scale = scale;
        let shot = studio.shoot(&format!("metres-{name}"), &room);
        widths.push((name, count(&shot), shot));
    }
    // The front of the box is three metres off.
    let metre = HIGH as f32 / (2.0 * 3.0 * (fov.to_radians() / 2.0).tan());
    let quarter = metre / 4.0;
    for (name, wide, _) in &widths {
        let want = if *name == "two-metres" {
            quarter * 2.0
        } else {
            quarter
        };
        assert!(
            (wide - want).abs() / want < 0.03,
            "{name}: {wide} pixels, not {want}"
        );
    }
    // The picture's middle is the object's: its red corner is up and left.
    let shot = &widths[1].2;
    let at = |x: f32, y: f32| {
        // In metres from the middle of the wall, right and up.
        shot.patch(
            0.5 + x * metre / WIDE as f32,
            0.5 - y * metre / HIGH as f32,
            0.01,
        )
    };
    let (red, green) = (at(-0.75, 0.75), at(-0.25, 0.75));
    assert!(red.x > red.y * 2.0 && red.x > red.z * 2.0, "{red}");
    assert!(
        green.y > green.x * 2.0 && green.y > green.z * 1.5,
        "{green}"
    );
}

/// The same maps inside a GLB drawn by its own material and on a box of ours
/// come to the same picture, and the GLB can wear the material itself.
#[test]
#[ignore = "needs a GPU"]
fn a_box_and_a_glb_with_the_same_maps_look_the_same() {
    let mut studio = Studio::open("glb");
    let maps = fixture::plates(512, Green::OpenGl);
    let mut material = studio.import("plates", &maps, mapped(Mapping::Object, [1.0, 1.0]));
    // A GLB's pictures have no smaller copies here, so for this ours go
    // without as well.
    material.maps.mipmaps = false;
    material.anisotropy = 0;
    let read =
        |slot: &str| std::fs::read(studio.dir.join(format!("assets/plates_{slot}.png"))).unwrap();
    let glb = fixture::cube(&read("color"), Some(&read("normal")), Some(&read("orm")));
    std::fs::write(studio.dir.join("assets/cube.glb"), glb).unwrap();
    let model = Visual::Model {
        path: "assets/cube.glb".into(),
        tint: WHITE.into(),
        scale: [1.0; 3],
        animation: String::new(),
    };
    let (sun, eye) = ([1.6, 1.2, 1.4], [0.75, 0.6, 1.15]);
    let lit = |visual: Visual, material: Option<SurfaceMaterial>| {
        let mut room = room(visual, material.clone().unwrap_or_default(), sun, eye);
        room.world.lighting.ambient_brightness = 800.0;
        if material.is_none() {
            room.actors[0].components.remove("Material");
        }
        room
    };
    let own = studio.shoot("glb-own", &lit(model.clone(), None));
    let ours = studio.shoot("glb-box", &lit(cube(1.0), Some(material.clone())));
    let worn = studio.shoot("glb-worn", &lit(model.clone(), Some(material.clone())));
    let unwrapped = SurfaceMaterial {
        box_projection: false,
        maps: MapReading {
            object_space: false,
            upright: false,
            ..material.maps
        },
        ..material.clone()
    };
    let by_uv = studio.shoot("glb-by-uvs", &lit(model, Some(unwrapped)));
    for (name, shot) in [
        ("a box", &ours),
        ("worn", &worn),
        ("worn by its UVs", &by_uv),
    ] {
        let apart = own.apart(shot);
        assert!(apart < 0.03, "{name}: {:.2} percent apart", apart * 100.0);
    }
    // And it does say something: without the relief it is another picture.
    let flat = SurfaceMaterial {
        normal_texture: String::new(),
        ..material
    };
    let flat = studio.shoot("glb-no-relief", &lit(cube(1.0), Some(flat)));
    assert!(own.apart(&flat) > 0.04, "{}", own.apart(&flat));
}

/// The worn brass fitting on old boards from the material inspection sample,
/// with the camera, the lights and the exposure held still while one map at a
/// time goes away.
struct Fitting {
    studio: Studio,
    project: Project,
    /// Where brass is bare, where it is under its crust, and where wood is,
    /// pixel by pixel. Read off the maps themselves, drawn as plain color.
    bare: Vec<bool>,
    crust: Vec<bool>,
    wood: Vec<bool>,
    /// How open each pixel's occlusion map says it is.
    open: Vec<f32>,
}

fn each_material(project: &mut Project, change: impl Fn(&str, &mut SurfaceMaterial)) {
    for scene in &mut project.scenes {
        for actor in &mut scene.actors {
            let name = actor.name.clone();
            if let Some(ActorComponent::Material { material, .. }) =
                actor.components.get_mut("Material")
            {
                change(&name, material);
            }
        }
    }
}

/// Only what the sun lights.
fn in_sun(project: &Project) -> Project {
    let mut project = project.clone();
    let world = &mut project.active_scene_mut().world;
    world.lighting.ambient_brightness = 0.0;
    world.sky.kind = blockloom_core::sky::SkyKind::Flat;
    project
}

/// Only what comes from all round: flat ambient light, or the sky.
fn in_shade(project: &Project, sky: bool) -> Project {
    use blockloom_core::sky::SkyKind;
    let mut project = project.clone();
    let world = &mut project.active_scene_mut().world;
    world.lighting.illuminance = 0.0;
    world.lighting.ambient_brightness = if sky { 0.0 } else { 3_000.0 };
    world.sky.kind = if sky {
        SkyKind::Gradient
    } else {
        SkyKind::Flat
    };
    world.sky.background = false;
    project
}

impl Fitting {
    fn open(name: &str) -> Self {
        use blockloom_core::physics::sample;
        let mut studio = Studio::open(name);
        for (path, bytes) in sample::files("material-inspection") {
            let path = studio.dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        let mut project = sample::build("material-inspection", "Look", Mode::ThreeD).unwrap();
        let scene = project.active_scene_mut();
        scene.actors.retain(|a| a.components.material().is_some());
        scene.world.background = "#000000".into();
        scene.world.camera.position = [0.2, 0.14, 0.62];
        scene.world.camera.look_at = [0.02, 0.0, 0.0];
        // What the maps say, seen from there: white paper all over, lit from
        // all round, with a map for its color.
        let read = |slot: &'static str| {
            let mut paper = in_shade(&project, false);
            each_material(&mut paper, |_, m| {
                m.albedo_texture = m.albedo_texture.replace("_color.png", slot);
                (m.normal_texture, m.roughness_texture) = (String::new(), String::new());
                (m.roughness, m.metallic) = (1.0, 0.0);
            });
            paper
        };
        let orm = studio.shoot("fitting-read-orm", &read("_orm.png"));
        let mut blank = read("_color.png");
        each_material(&mut blank, |_, m| m.albedo_texture.clear());
        let blank = studio.shoot("fitting-read-white", &blank);
        // And what shines off black paper, which no map has a part in.
        let mut black = in_shade(&project, false);
        each_material(&mut black, |_, m| {
            (m.albedo_texture, m.normal_texture, m.roughness_texture) = Default::default();
            (m.roughness, m.metallic) = (1.0, 0.0);
        });
        let paint = |actor: &mut Actor| {
            let color = "#000000".into();
            actor
                .components
                .set_visual(match actor.visual().cloned().unwrap() {
                    Visual::Cuboid { size, .. } => Visual::Cuboid { color, size },
                    Visual::Sphere { radius, .. } => Visual::Sphere { color, radius },
                    Visual::Capsule { radius, height, .. } => Visual::Capsule {
                        color,
                        radius,
                        height,
                    },
                    other => other,
                });
        };
        // Which things are brass: first only the boards are black.
        let actors = &mut black.active_scene_mut().actors;
        actors
            .iter_mut()
            .filter(|a| a.name == "Boards")
            .for_each(paint);
        let brass = studio.shoot("fitting-read-brass", &black);
        black.active_scene_mut().actors.iter_mut().for_each(paint);
        let black = studio.shoot("fitting-read-black", &black);
        // The map's colors are read as sRGB here, so they are turned back.
        let said = |n: usize, c: usize| {
            let (x, y) = (n as u32 % WIDE, n as u32 / WIDE);
            let [map, white, none] = [&orm, &blank, &black].map(|shot| shot.0.get_pixel(x, y).0[c]);
            let v = ((map - none) / (white - none).max(1e-6)).max(0.0);
            if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            }
        };
        let all = (WIDE * HIGH) as usize;
        let lit = |shot: &Shot, n: usize| shot.0.get_pixel(n as u32 % WIDE, n as u32 / WIDE).0[1];
        let drawn: Vec<bool> = (0..all).map(|n| lit(&blank, n) > 1e-4).collect();
        let fitting: Vec<bool> = (0..all)
            .map(|n| lit(&brass, n) > lit(&blank, n) * 0.9 && drawn[n])
            .collect();
        let wood = (0..all)
            .map(|n| drawn[n] && lit(&brass, n) < lit(&blank, n) * 0.2)
            .collect();
        let fitted = Self {
            bare: (0..all).map(|n| fitting[n] && said(n, 2) > 0.95).collect(),
            crust: (0..all).map(|n| fitting[n] && said(n, 2) < 0.05).collect(),
            wood,
            open: (0..all).map(|n| said(n, 0)).collect(),
            studio,
            project,
        };
        for part in [&fitted.bare, &fitted.crust, &fitted.wood] {
            assert!(part.iter().filter(|p| **p).count() > 5_000);
        }
        fitted
    }
}

/// The mean over the pixels picked.
fn mean(shot: &Shot, pick: impl Fn(usize) -> bool) -> Vec3 {
    let all = shot.0.pixels().enumerate().filter(|(n, _)| pick(*n));
    let (sum, count) = all.fold((Vec3::ZERO, 0.0), |(sum, count), (_, p)| {
        (sum + Vec3::new(p.0[0], p.0[1], p.0[2]), count + 1.0)
    });
    assert!(count > 100.0, "only {count} pixels");
    sum / count
}

/// How far apart two pictures are over the pixels picked, as a part of how
/// bright they are, and by how much at the very worst pixel.
fn moved(a: &Shot, b: &Shot, pick: impl Fn(usize) -> bool) -> (f32, f32) {
    let (mut off, mut all, mut worst) = (0.0, 0.0, 0.0f32);
    for (n, (a, b)) in a.0.pixels().zip(b.0.pixels()).enumerate() {
        if !pick(n) {
            continue;
        }
        for c in 0..3 {
            let d = (a.0[c] - b.0[c]).abs();
            off += d;
            all += (a.0[c] + b.0[c]) / 2.0;
            worst = worst.max(d);
        }
    }
    (off / all, worst)
}

/// The brightest hundredth of the pixels picked: how bright, what color, and
/// how many pixels are at least half as bright as they are.
fn shine(shot: &Shot, pick: impl Fn(usize) -> bool) -> (f32, Vec3, usize) {
    let mut all: Vec<Vec3> = (shot.0.pixels().enumerate())
        .filter(|(n, _)| pick(*n))
        .map(|(_, p)| Vec3::new(p.0[0], p.0[1], p.0[2]))
        .collect();
    all.sort_by(|a, b| b.y.total_cmp(&a.y));
    let top = &all[..all.len() / 100];
    let color = top.iter().sum::<Vec3>() / top.len() as f32;
    let wide = all.iter().filter(|p| p.y > color.y / 2.0).count();
    (color.y, color / color.max_element(), wide)
}

/// One map at a time, and each of them changes what it should and nothing
/// else.
#[test]
#[ignore = "needs a GPU"]
fn a_worn_brass_fitting_answers_to_each_of_its_maps() {
    let mut f = Fitting::open("fitting");
    metal_shows_on_bare_brass_and_never_on_wood(&mut f);
    roughness_spreads_a_highlight_and_changes_no_metal(&mut f);
    packed_and_separate_maps_draw_the_same(&mut f);
    occlusion_dims_crevices_and_never_the_sun(&mut f);
}

/// Bare brass is metal, its crust and the boards aren't, and only the metal
/// map says so.
fn metal_shows_on_bare_brass_and_never_on_wood(f: &mut Fitting) {
    let sun = in_sun(&f.project);
    let mut without = sun.clone();
    each_material(&mut without, |_, m| m.maps.metallic = false);
    // Nothing reads the mask now, and the dial has nothing to multiply.
    each_material(&mut without, |_, m| m.metallic = 0.0);
    let on = f.studio.shoot("fitting-sun", &sun);
    let off = f.studio.shoot("fitting-sun-no-metal", &without);
    let (bare, _) = moved(&on, &off, |n| f.bare[n]);
    let (crust, _) = moved(&on, &off, |n| f.crust[n]);
    let (wood, worst) = moved(&on, &off, |n| f.wood[n]);
    println!("metal map: bare {bare:.3}, crust {crust:.4}, wood {wood:.6} (worst {worst:.6})");
    assert!(bare > 0.3, "bare brass barely changes: {bare}");
    assert!(crust < 0.05, "its crust isn't metal: {crust}");
    // A step of the half floats a capture is kept in, here and there.
    assert!(wood < 1e-5 && worst < 1e-3, "wood changed: {wood} {worst}");
    // A metal's highlight has the metal's color, and any other the light's.
    let (_, metal, _) = shine(&on, |n| f.bare[n]);
    let (_, paint, _) = shine(&off, |n| f.bare[n]);
    println!("highlight on bare brass: {metal} with the map, {paint} without");
    let (_, boards, _) = shine(&on, |n| f.wood[n]);
    println!("brightest wood: {boards}");
    assert!(metal.z < 0.45, "the highlight isn't brass: {metal}");
    // The light of the sun on top of the paint, which is that color too.
    assert!(paint.z > metal.z * 1.3, "{paint}");
    // And it gives no light back any other way: away from the highlight it
    // goes dark.
    let dark = |shot: &Shot| {
        let mut all: Vec<f32> = (shot.0.pixels().enumerate())
            .filter(|(n, _)| f.bare[*n])
            .map(|(_, p)| p.0[1])
            .collect();
        all.sort_by(f32::total_cmp);
        all[all.len() / 4]
    };
    println!(
        "darkest quarter of bare brass: {} with the map, {} without",
        dark(&on),
        dark(&off)
    );
    assert!(dark(&on) < dark(&off) * 0.6);
}

/// The roughness map draws a highlight together or out, and leaves what is
/// metal and what isn't alone.
fn roughness_spreads_a_highlight_and_changes_no_metal(f: &mut Fitting) {
    let sun = in_sun(&f.project);
    let mut without = sun.clone();
    each_material(&mut without, |_, m| m.maps.roughness = false);
    let on = f.studio.shoot("fitting-rough-on", &sun);
    let off = f.studio.shoot("fitting-rough-off", &without);
    let (bright, color, wide) = shine(&on, |n| f.bare[n]);
    let (dull, dull_color, dull_wide) = shine(&off, |n| f.bare[n]);
    println!(
        "with the map {bright} over {wide} pixels, {color}. Without {dull} over {dull_wide} pixels, {dull_color}"
    );
    assert!(bright > dull * 1.5, "{bright} {dull}");
    assert!(dull_wide > wide * 2, "{wide} {dull_wide}");
    // Still brass: the same color, and no white highlight of a dielectric.
    assert!(
        (color - dull_color).abs().max_element() < 0.12,
        "{color} {dull_color}"
    );
}

/// Occlusion takes light from all round out of a crevice, in wood and in
/// brass, under a flat light and under a sky. What the sun lights stays as it
/// was to the last bit, so neither its color nor direct light is touched.
fn occlusion_dims_crevices_and_never_the_sun(f: &mut Fitting) {
    let muted = |project: &Project| {
        let mut without = project.clone();
        each_material(&mut without, |_, m| m.maps.occlusion = false);
        without
    };
    let sun = in_sun(&f.project);
    let on = f.studio.shoot("fitting-sun-occlusion", &sun);
    let off = f.studio.shoot("fitting-sun-no-occlusion", &muted(&sun));
    let (far, worst) = moved(&on, &off, |_| true);
    println!("in the sun alone: {far:.7} apart, worst {worst:.7}");
    assert!(far < 1e-5 && worst < 1e-3, "{far} {worst}");
    let mut all = vec![];
    for sky in [false, true] {
        let shade = in_shade(&f.project, sky);
        let word = if sky { "sky" } else { "ambient" };
        let on = f.studio.shoot(&format!("fitting-{word}-occlusion"), &shade);
        let off = f
            .studio
            .shoot(&format!("fitting-{word}-no-occlusion"), &muted(&shade));
        for (what, part) in [
            ("wood", &f.wood),
            ("bare brass", &f.bare),
            ("crust", &f.crust),
        ] {
            let left = |low: f32, high: f32| {
                let pick = |n: usize| part[n] && (low..=high).contains(&f.open[n]);
                mean(&on, pick).y / mean(&off, pick).y
            };
            let (deep, open) = (left(0.0, 0.55), left(0.985, 1.1));
            println!("{word}, {what}: {deep:.3} left in crevices, {open:.3} in the open");
            all.push((word, what, deep, open));
        }
    }
    for (word, what, deep, open) in all {
        assert!(
            deep < 0.7,
            "{word}: crevices in {what} keep {deep} of their light"
        );
        assert!(open > 0.97, "{word}: {what} in the open lost light: {open}");
    }
}

/// The same brass out of one file for each map, out of a packed picture and
/// out of one packed in another order: to the last bit the same.
fn packed_and_separate_maps_draw_the_same(f: &mut Fitting) {
    let maps = fixture::brass(512, Green::OpenGl);
    let mut apart = maps.clone();
    apart.remove(&Role::Packed);
    let set = || mapped(Mapping::Object, [0.6, 0.6]);
    let separate = f.studio.import("separate", &apart, set());
    let packed = f.studio.import("packed", &maps, set());
    // Roughness, metal, occlusion, as another program orders them.
    let mut turned = maps.clone();
    let orm = &maps[&Role::Packed];
    let rma = fixture::Map {
        size: orm.size,
        rgb: orm
            .rgb
            .chunks_exact(3)
            .flat_map(|p| [p[1], p[2], p[0]])
            .collect(),
    };
    turned.insert(Role::Packed, rma);
    let pick = |channel: Channel| {
        Some(Pick {
            source: format!("{:?}", Role::Packed),
            channel,
            invert: false,
        })
    };
    let order = Set {
        roughness: pick(Channel::R),
        metallic: pick(Channel::G),
        occlusion: pick(Channel::B),
        ..set()
    };
    let other = f.studio.import_as("rma", &turned, order);
    let mut shots = vec![];
    for (name, material) in [("separate", separate), ("packed", packed), ("rma", other)] {
        let mut project = f.project.clone();
        each_material(&mut project, |actor, m| {
            if actor != "Boards" {
                *m = material.clone();
            }
        });
        shots.push((name, f.studio.shoot(&format!("fitting-{name}"), &project)));
    }
    for (name, shot) in &shots[1..] {
        let (far, worst) = moved(&shots[0].1, shot, |_| true);
        println!("{name}: {far:.7} apart from separate maps, worst {worst:.7}");
        assert!(far < 1e-5 && worst < 1e-3, "{name}: {far} {worst}");
    }
}

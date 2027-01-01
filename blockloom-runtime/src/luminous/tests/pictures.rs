//! What is drawn, read as light: linear frames before bloom and tone mapping,
//! at one fixed exposure, against sums over the cap that no shader has a part
//! in. They need a Vulkan device, and software one will do:
//!
//!     cargo test -p blockloom-runtime -- --ignored luminous::tests::pictures
//!
//! `GLOW_PICTURES` names a folder to keep the frames in.

use super::*;
use crate::embed::{Embedded, FrameExchange, run};
use blockloom_core::components::{CameraAttach, CameraView};
use blockloom_core::luminous::{Mark, Stroke};
use blockloom_core::material::SurfaceMaterial;
use blockloom_core::scene::TonemapName;
use blockloom_protocol::{EditorMessage, SceneView};
use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::time::Instant;

const EV: f32 = 4.0;
/// Study 554 lets a signal be this share of the one face on away from the sum.
const GATE: f64 = 0.005;
const WIDE: u32 = 960;
const HIGH: u32 = 540;
/// The camera looks this far up, the moon stands at `HEIGHT`.
const LOOK: f32 = 12.0;
const HEIGHT: f32 = 30.0;
const FAR: f32 = 900.0;
/// A point of the floor, in the middle of the lit place.
const SPOT: Vec3 = Vec3::new(1.0, -2.0, -8.0);
const ALBEDO: f32 = 0.5;
/// The plate with a lamp of its own, turned away from the moon.
const PLATE: Vec3 = Vec3::new(-3.0, -1.0, -8.0);

fn part(name: &str, look: Visual, at: Vec3) -> Actor {
    let mut actor = Actor::new(name, look);
    actor.components.placement_mut().position = at.to_array();
    let material = SurfaceMaterial {
        roughness: 1.0,
        ..SurfaceMaterial::default()
    };
    actor.components.insert(ActorComponent::Material {
        material,
        source: None,
    });
    actor
}

fn towards() -> Vec3 {
    let (sin, cos) = HEIGHT.to_radians().sin_cos();
    Vec3::new(0.0, sin, -cos)
}

/// A floor under a black sky with a moon `across` degrees wide, its scar
/// `degrees` past facing the camera.
fn plain(across: f32, degrees: f32, fov: f32, radiance: f32) -> Project {
    blockloom_core::init();
    let mut project = Project::starter("Plain", Mode::ThreeD);
    let world = &mut project.world;
    world.background = "#000000".into();
    world.lighting.illuminance = 0.0;
    world.lighting.ambient_brightness = 0.0;
    world.post.exposure_ev = EV;
    world.post.tonemapping = TonemapName::None;
    world.post.bloom_enabled = false;
    let grey = {
        let c = Color::from(LinearRgba::rgb(ALBEDO, ALBEDO, ALBEDO)).to_srgba();
        c.to_hex()
    };
    let scene = project.active_scene_mut();
    scene.actors.clear();
    let radius = FAR * (across / 2.0).to_radians().sin();
    let look = Visual::Sphere {
        color: "#FFFFFF".into(),
        radius,
    };
    let mut moon = part("Moon", look, SPOT + towards() * FAR);
    moon.components.placement_mut().rotation = [HEIGHT, 0.0, 0.0];
    let mut body = LuminousBody {
        period: 0.0,
        events: vec![GlowEvent {
            strokes: vec![Stroke {
                points: vec![[0.0, 180.0 + degrees]],
                width: 12.0,
                ..Stroke::default()
            }],
            nits: radiance,
            half_life: 0.0,
            mark: Mark {
                kind: MarkKind::None,
                ..Mark::default()
            },
            ..GlowEvent::default()
        }],
        ..LuminousBody::default()
    };
    body.normalize();
    moon.components.insert(ActorComponent::LuminousBody {
        body: Box::new(body),
    });
    scene.add_actor(moon);
    let slab = |size: [f32; 3]| Visual::Cuboid {
        color: grey.clone(),
        size,
    };
    scene.add_actor(part("Floor", slab([60.0, 1.0, 60.0]), SPOT - Vec3::Y * 0.5));
    scene.add_actor(part("Plate", slab([1.6, 1.6, 0.1]), PLATE));
    let mut lamp = part("Lamp", slab([0.02; 3]), PLATE + Vec3::new(0.0, 0.9, 1.0));
    lamp.components.insert(ActorComponent::Light {
        light: LightSpec {
            intensity: 150.0,
            range: 2.5,
            ..LightSpec::default()
        },
    });
    scene.add_actor(lamp);
    let mut place = part("Place", slab([0.1; 3]), SPOT);
    place.components.set_visible(false);
    place.components.insert(ActorComponent::GlowSite {
        site: GlowSite {
            radius: 20.0,
            shadows: true,
        },
    });
    scene.add_actor(place);
    let mut eye = part("Eye", slab([0.1; 3]), Vec3::ZERO);
    eye.components.set_visible(false);
    eye.components.insert(ActorComponent::Camera {
        camera: CameraAttach {
            view: CameraView::FirstPerson,
            offset: [0.0; 3],
            pitch: LOOK,
            fov,
            ..CameraAttach::default()
        },
    });
    scene.add_actor(eye);
    project
}

/// How a scene is looked at.
#[derive(Clone, Copy)]
pub(super) struct Eye {
    size: (u32, u32),
    /// Degrees up and down the picture, and the way it looks.
    fov: f32,
    yaw: f32,
    pitch: f32,
    ev: f32,
}

impl Eye {
    fn of(fov: f32) -> Self {
        Self {
            size: (WIDE, HIGH),
            fov,
            yaw: 0.0,
            pitch: LOOK,
            ev: EV,
        }
    }

    /// Radians a pixel spans in the middle of the picture.
    fn step(&self) -> f64 {
        2.0 * (f64::from(self.fov).to_radians() / 2.0).tan() / f64::from(self.size.1)
    }

    /// Sets a scene up to be seen so.
    fn set(&self, project: &mut Project) {
        project.world.post.exposure_ev = self.ev;
        let scene = project.active_scene_mut();
        let eye = (scene.actors.iter_mut()).find(|a| a.name == "Eye").unwrap();
        eye.components.placement_mut().rotation = [0.0, self.yaw, 0.0];
        if let Some(ActorComponent::Camera { camera }) = eye.components.get_mut("Camera") {
            (camera.pitch, camera.fov) = (self.pitch, self.fov);
        }
    }
}

pub(super) struct Shot {
    pixels: image::Rgba32FImage,
    eye: Eye,
}

impl Shot {
    fn nits(&self, x: u32, y: u32) -> f64 {
        let [r, g, b, _] = self.pixels.get_pixel(x, y).0;
        let exposed = 0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b);
        exposed * f64::from(self.eye.ev).exp2() * 1.2
    }

    /// Steradians of a pixel.
    fn solid(&self, x: u32, y: u32) -> f64 {
        let (wide, high) = self.eye.size;
        let step = self.eye.step();
        let u = (f64::from(x) + 0.5 - f64::from(wide) / 2.0) * step;
        let v = (f64::from(y) + 0.5 - f64::from(high) / 2.0) * step;
        step * step / (1.0 + u * u + v * v).powf(1.5)
    }

    /// Where a point of the world is drawn.
    fn pixel(&self, at: Vec3) -> Vec2 {
        let turned = Quat::from_rotation_y(self.eye.yaw.to_radians())
            * Quat::from_rotation_x(self.eye.pitch.to_radians());
        let to = turned.inverse() * at;
        let (wide, high) = self.eye.size;
        let step = self.eye.step() as f32;
        Vec2::new(
            to.x / -to.z / step + wide as f32 / 2.0,
            to.y / to.z / step + high as f32 / 2.0,
        )
    }

    /// The mean around a point, in nits.
    fn around(&self, at: Vec3, reach: u32) -> f64 {
        let middle = self.pixel(at).as_uvec2();
        let (mut sum, mut n) = (0.0, 0.0);
        for y in middle.y - reach..=middle.y + reach {
            for x in middle.x - reach..=middle.x + reach {
                sum += self.nits(x, y);
                n += 1.0;
            }
        }
        sum / n
    }

    /// Lux from everything over the horizon onto a plate that faces it.
    fn sky_lux(&self) -> f64 {
        let horizon = self.pixel(Vec3::new(0.0, 0.0, -100.0)).y as u32;
        let (wide, high) = self.eye.size;
        (0..horizon.min(high))
            .flat_map(|y| (0..wide).map(move |x| (x, y)))
            .map(|(x, y)| self.nits(x, y) * self.solid(x, y))
            .sum()
    }
}

/// Draws each project and hands back what reached the camera.
pub(super) fn shoot(name: &str, mut scenes: Vec<(String, Project, Eye)>) -> Vec<Shot> {
    let mut shots = Vec::new();
    // A world takes the size of picture that it starts with.
    while let Some(size) = scenes.first().map(|s| s.2.size) {
        let same = scenes.iter().take_while(|s| s.2.size == size).count();
        let rest = scenes.split_off(same);
        shots.extend(shoot_alike(name, std::mem::replace(&mut scenes, rest)));
    }
    shots
}

/// The same for pictures of one size, which share a world.
fn shoot_alike(name: &str, scenes: Vec<(String, Project, Eye)>) -> Vec<Shot> {
    let kept = std::env::var_os("GLOW_PICTURES").map(PathBuf::from);
    let dir = kept.clone().unwrap_or_else(|| {
        std::env::temp_dir().join(format!("blockloom-glow-{name}-{}", std::process::id()))
    });
    std::fs::create_dir_all(&dir).unwrap();
    let (to_world, incoming) = std::sync::mpsc::channel();
    let (outgoing, reports) = std::sync::mpsc::channel();
    let exchange = FrameExchange::new(|| {});
    let size = scenes[0].2.size;
    exchange.resize(size.0, size.1, 1.0);
    let frames = exchange.clone();
    let world = std::thread::spawn(move || {
        run(Embedded {
            mode: Mode::ThreeD,
            incoming,
            outgoing,
            frames,
        })
    });
    let view = SceneView {
        enabled: false,
        ..SceneView::default()
    };
    to_world.send(EditorMessage::SceneView(view)).unwrap();
    // A picture of its own each time, for no driver shares frames everywhere.
    let take = |path: &Path| {
        std::fs::remove_file(path).ok();
        let path_text = path.to_string_lossy().into_owned();
        let capture = EditorMessage::CaptureExr { path: path_text };
        to_world.send(capture).unwrap();
        let started = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(20));
            if let Ok(image) = image::open(path) {
                return image.into_rgba32f();
            }
            assert!(started.elapsed() < Duration::from_secs(120), "{path:?}");
        }
    };
    let mut shots = Vec::new();
    for (i, (what, mut project, eye)) in scenes.into_iter().enumerate() {
        eye.set(&mut project);
        let project = Box::new(project);
        let load = EditorMessage::Load { project, dir: None };
        to_world.send(load).unwrap();
        // Until two in a row are the same: shaders are made in the first ones.
        let path = dir.join(format!("{name}-{what}.exr"));
        let mut pixels = take(&path);
        let mut still = 0;
        for _ in 0..40 {
            let next = take(&path);
            still = if next == pixels { still + 1 } else { 0 };
            pixels = next;
            if still >= if i == 0 { 4 } else { 2 } {
                break;
            }
        }
        assert_eq!(pixels.dimensions(), eye.size);
        shots.push(Shot { pixels, eye });
    }
    to_world.send(EditorMessage::Shutdown).unwrap();
    drop(to_world);
    world.join().unwrap();
    let errors: Vec<_> = (reports.try_iter())
        .filter(|r| match r {
            // Software Vulkan can't, and the frames are read another way.
            RuntimeMessage::Error { message, .. } => !message.contains("share frames"),
            r => matches!(r, RuntimeMessage::Fatal { .. }),
        })
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    if kept.is_none() {
        std::fs::remove_dir_all(&dir).ok();
    }
    shots
}

/// Lux from a scar `degrees` past facing the lit spot, and which way from,
/// added up on a grid of this test's own.
fn reference(across: f32, degrees: f32, eye: Vec3) -> (f64, DVec3) {
    let radius = f64::from(FAR) * f64::from(across / 2.0).to_radians().sin();
    let center = (SPOT + towards() * FAR).as_dvec3();
    let tilt = bevy::math::DQuat::from_rotation_x(f64::from(HEIGHT).to_radians());
    let turn = bevy::math::DQuat::from_rotation_y(f64::from(degrees).to_radians());
    let (reach, n) = (12f64.to_radians(), 600);
    let mut sum = DVec3::ZERO;
    for i in 0..n {
        let a = (f64::from(i) + 0.5) / f64::from(n) * reach;
        for k in 0..n {
            let b = (f64::from(k) + 0.5) / f64::from(n) * 2.0 * PI;
            let local = DVec3::new(a.sin() * b.cos(), a.sin() * b.sin(), a.cos());
            let normal = tilt * (turn * local);
            let to = center + normal * radius - eye.as_dvec3();
            let shown = (-to.normalize()).dot(normal).max(0.0);
            let area =
                radius * radius * a.sin() * (reach / f64::from(n)) * (2.0 * PI / f64::from(n));
            sum += to.normalize() * shown * area / to.length_squared();
        }
    }
    (sum.length(), sum.normalize_or_zero())
}

/// A round of angles for one moon: the scar as drawn and the floor as lit.
fn round(name: &str, across: f32, fov: f32, angles: &[f32]) {
    const NITS: f32 = 30_000.0;
    let full = reference(across, 0.0, SPOT).0 * f64::from(NITS);
    // The stock sun from there, as strong as the scar is face on.
    let mut sun = plain(across, 0.0, fov, 0.0);
    sun.world.lighting.illuminance = full as f32;
    sun.world.lighting.light_direction = towards().to_array();
    sun.world.lighting.light_color = "#FFFFFF".into();
    let mut scenes = vec![
        (
            "off".to_string(),
            plain(across, 0.0, fov, 0.0),
            Eye::of(fov),
        ),
        ("sun".to_string(), sun, Eye::of(fov)),
    ];
    for angle in angles {
        let scene = plain(across, *angle, fov, NITS);
        scenes.push((format!("{angle}"), scene, Eye::of(fov)));
    }
    let shots = shoot(name, scenes);
    let [off, sun, lit @ ..] = &shots[..] else {
        unreachable!()
    };
    let full_drawn = reference(across, 0.0, Vec3::ZERO).0 * f64::from(NITS);
    let off_floor = off.around(SPOT, 3);
    let sun_floor = sun.around(SPOT, 3) - off_floor;
    let plate = PLATE + Vec3::new(0.0, 0.2, 0.05);
    let lamp = off.around(plate, 3);
    assert!(lamp > 0.5, "the lamp's plate is dark: {lamp}");
    let mut worst = (0.0f64, 0.0f64);
    println!("{name}: a moon {across} degrees across, {fov} degree lens, facing {full:.3} lux");
    println!("angle  drawn  want   floor  want   (shares of facing)   lamp nits");
    for (angle, shot) in angles.iter().zip(lit) {
        let (want, from) = reference(across, *angle, SPOT);
        let want = want * f64::from(NITS) / full;
        let drawn = (shot.sky_lux() - off.sky_lux()) / full_drawn;
        let want_drawn = reference(across, *angle, Vec3::ZERO).0 * f64::from(NITS) / full_drawn;
        // Against the same floor under the stock sun of that many lux.
        let slant = if from == DVec3::ZERO {
            1.0
        } else {
            from.y / f64::from(towards().y)
        };
        let floor = (shot.around(SPOT, 3) - off_floor) / sun_floor / slant;
        let still = shot.around(plate, 3);
        println!("{angle:5}  {drawn:.4} {want_drawn:.4} {floor:.4} {want:.4}   {still:.4}");
        worst.0 = worst.0.max((drawn - want_drawn).abs());
        worst.1 = worst.1.max((floor - want).abs());
        if want == 0.0 {
            assert!(
                drawn.abs() <= 0.001,
                "{angle}: drawn through the moon: {drawn}"
            );
            assert!(
                floor.abs() <= 0.001,
                "{angle}: lit through the moon: {floor}"
            );
        }
        assert!(
            (still - lamp).abs() <= lamp * 1e-3,
            "the lamp changed: {lamp} to {still}"
        );
    }
    println!("worst: drawn {:.4}, floor {:.4}", worst.0, worst.1);
    assert!(worst.0 <= GATE, "drawn is off by {}", worst.0);
    assert!(worst.1 <= GATE, "the floor is off by {}", worst.1);
}

/// A great companion, where the scar is many pixels.
#[test]
#[ignore = "needs a GPU"]
fn a_wide_moon_is_drawn_and_lights_as_the_cap_says() {
    let angles = [0.0, 45.0, 70.0, 84.0, 90.0, 96.0, 104.0, 180.0, 270.0];
    round("wide", 24.0, 70.0, &angles);
}

/// A moon like ours, where the scar is smaller than a pixel.
#[test]
#[ignore = "needs a GPU"]
fn a_small_moon_keeps_its_light_under_a_pixel() {
    round("small", 0.53, 70.0, &[0.0, 60.0, 90.0, 104.0]);
}

/// One look at a moon: what it is, and the eye.
struct Look {
    across: f32,
    angle: f32,
    eye: Eye,
}

/// Draws every look, prints what each got of the light it should have, and
/// answers with the worst miss as a share of facing: drawn, and on the floor.
/// The floor is held to the same floor under the stock sun of as many lux.
fn sweep(name: &str, looks: Vec<(String, Look)>) -> (f64, f64) {
    const NITS: f32 = 30_000.0;
    let mut scenes = Vec::new();
    for (what, look) in &looks {
        let scene = plain(look.across, look.angle, look.eye.fov, NITS);
        scenes.push((what.clone(), scene, look.eye));
        let full = reference(look.across, 0.0, SPOT).0 * f64::from(NITS);
        let mut sun = plain(look.across, 0.0, look.eye.fov, 0.0);
        sun.world.lighting.illuminance = full as f32;
        sun.world.lighting.light_direction = towards().to_array();
        sun.world.lighting.light_color = "#FFFFFF".into();
        scenes.push((format!("{what}-sun"), sun, look.eye));
    }
    let shots = shoot(name, scenes);
    let mut worst = (0.0f64, 0.0f64);
    println!("{name}: moon deg, px across, angle: drawn want, floor want (shares of facing)");
    for ((what, look), pair) in looks.iter().zip(shots.chunks(2)) {
        let (shot, sun) = (&pair[0], &pair[1]);
        let nits = f64::from(NITS);
        let full_drawn = reference(look.across, 0.0, Vec3::ZERO).0 * nits;
        let want_drawn = reference(look.across, look.angle, Vec3::ZERO).0 * nits / full_drawn;
        // The unlit moon is black under this sun too, for it stands behind.
        let drawn = shot.sky_lux() / full_drawn;
        let full = reference(look.across, 0.0, SPOT).0;
        let (want, from) = reference(look.across, look.angle, SPOT);
        let want = want / full;
        let slant = if want > 0.0 {
            from.y / f64::from(towards().y)
        } else {
            1.0
        };
        let floor = shot.around(SPOT, 2) / sun.around(SPOT, 2) / slant;
        let pixels = f64::from(look.across).to_radians() / look.eye.step();
        println!(
            "{what:>18} {:6.2} {pixels:7.1} {:5} {drawn:.5} {want_drawn:.5} {floor:.5} {want:.5}",
            look.across, look.angle
        );
        worst.0 = worst.0.max((drawn - want_drawn).abs());
        worst.1 = worst.1.max((floor - want).abs());
        if want == 0.0 {
            assert_eq!((drawn, floor), (0.0, 0.0), "{what} leaks");
        }
    }
    println!("{name} worst: drawn {:.5}, floor {:.5}", worst.0, worst.1);
    worst
}

/// From a third of a pixel to half the picture, face on and round the limb.
#[test]
#[ignore = "needs a GPU"]
fn any_size_of_moon_keeps_its_light() {
    let mut looks = Vec::new();
    for across in [0.1, 0.27, 0.53, 1.0, 2.0, 5.0, 12.0] {
        for angle in [0.0, 80.0, 90.0, 104.0] {
            let eye = Eye::of(70.0);
            looks.push((format!("{across}-{angle}"), Look { across, angle, eye }));
        }
    }
    let worst = sweep("size", looks);
    assert!(worst.0 <= GATE && worst.1 <= GATE, "{worst:?}");
}

/// The same moon in pictures of every size, and through a long lens.
#[test]
#[ignore = "needs a GPU"]
fn any_picture_size_keeps_the_light() {
    let mut looks = Vec::new();
    for (size, fov) in [
        ((320, 180), 70.0),
        ((640, 360), 70.0),
        ((1280, 720), 70.0),
        ((1920, 1080), 70.0),
        ((2560, 1440), 70.0),
        // The longest lens a game can have.
        ((960, 540), 30.0),
    ] {
        for angle in [0.0, 90.0] {
            let eye = Eye {
                size,
                pitch: if fov < 40.0 { HEIGHT - 2.0 } else { LOOK },
                ..Eye::of(fov)
            };
            let look = Look {
                across: 0.53,
                angle,
                eye,
            };
            looks.push((format!("{}p-{fov}-{angle}", size.1), look));
        }
    }
    // Through the long lens the floor is out of the picture.
    let long = looks.split_off(10);
    let worst = sweep("picture", looks);
    assert!(worst.0 <= GATE && worst.1 <= GATE, "{worst:?}");
    let drawn = drawn_only("lens", long);
    assert!(drawn.1 <= GATE, "{drawn:?}");
}

/// Each look's drawn light as a share of facing, and the worst miss.
fn drawn_only(name: &str, looks: Vec<(String, Look)>) -> (Vec<f64>, f64) {
    const NITS: f32 = 30_000.0;
    let scenes = (looks.iter())
        .map(|(what, look)| {
            let scene = plain(look.across, look.angle, look.eye.fov, NITS);
            (what.clone(), scene, look.eye)
        })
        .collect();
    let shots = shoot(name, scenes);
    let (mut all, mut worst) = (Vec::new(), 0.0f64);
    for ((what, look), shot) in looks.iter().zip(&shots) {
        let full = reference(look.across, 0.0, Vec3::ZERO).0 * f64::from(NITS);
        let want = reference(look.across, look.angle, Vec3::ZERO).0 * f64::from(NITS) / full;
        let drawn = shot.sky_lux() / full;
        println!("{name} {what:>18}: drawn {drawn:.5} want {want:.5}");
        worst = worst.max((drawn - want).abs());
        all.push(drawn);
    }
    (all, worst)
}

/// A camera that creeps over the moon by parts of a pixel, as a slow pan does.
#[test]
#[ignore = "needs a GPU"]
fn a_moving_camera_makes_it_neither_flicker_nor_crawl() {
    for (across, angle) in [(0.27, 0.0), (0.53, 0.0), (0.53, 90.0)] {
        let eye = Eye::of(70.0);
        let pixel = eye.step().to_degrees() as f32;
        let looks = (0..10)
            .map(|i| {
                // Not along the pixels, so both ways are tried.
                let (x, y) = (i as f32 * 0.31, i as f32 * 0.17);
                let eye = Eye {
                    yaw: x * pixel,
                    pitch: LOOK + y * pixel,
                    ..eye
                };
                (format!("{across}-{angle}-{i}"), Look { across, angle, eye })
            })
            .collect();
        let (all, worst) = drawn_only("crawl", looks);
        let (low, high) = (all.iter()).fold((f64::MAX, 0.0f64), |(l, h), v| (l.min(*v), h.max(*v)));
        println!(
            "{across} at {angle}: swings {:.5}, worst {worst:.5}",
            high - low
        );
        assert!(high - low <= 2.0 * GATE, "flickers by {}", high - low);
        assert!(worst <= GATE, "off by {worst}");
    }
}

/// Exposure and bloom are the camera's: the light in the world is the same.
#[test]
#[ignore = "needs a GPU"]
fn exposure_and_bloom_leave_the_light_alone() {
    const NITS: f32 = 30_000.0;
    const VIEWS: [(&str, f32, f32); 3] = [
        ("fixed", EV, 0.0),
        ("stock", 9.7, 0.0),
        ("bloom", 9.7, 0.15),
    ];
    let mut scenes = Vec::new();
    for (what, ev, bloom) in VIEWS {
        for (angle, nits) in [(0.0, NITS), (90.0, NITS), (0.0, 0.0)] {
            let mut scene = plain(5.0, angle, 70.0, nits);
            scene.world.post.bloom_enabled = bloom > 0.0;
            scene.world.post.bloom_intensity = bloom;
            let eye = Eye {
                ev,
                ..Eye::of(70.0)
            };
            scenes.push((format!("{what}-{angle}-{nits}"), scene, eye));
        }
    }
    let shots = shoot("exposure", scenes);
    // Less the same view without the glow: a backdrop is as bright as it is
    // painted whatever the exposure, which is no light.
    let of_glow = |view: usize, angle: usize| {
        let (on, off) = (&shots[view * 3 + angle], &shots[view * 3 + 2]);
        [
            on.around(SPOT, 3) - off.around(SPOT, 3),
            on.sky_lux() - off.sky_lux(),
        ]
    };
    for (view, (what, _, bloom)) in VIEWS.iter().enumerate().skip(1) {
        for angle in 0..2 {
            let ([floor, moon], [floor_fixed, moon_fixed]) =
                (of_glow(view, angle), of_glow(0, angle));
            println!(
                "{what} {angle}: floor {floor:.5} beside {floor_fixed:.5}, moon {moon:.5} beside {moon_fixed:.5}"
            );
            assert!((floor / floor_fixed - 1.0).abs() < 0.01);
            // Bloom is a halo in the picture, so only the ball is brighter in it.
            assert!(*bloom > 0.0 || (moon / moon_fixed - 1.0).abs() < 0.01);
        }
    }
}

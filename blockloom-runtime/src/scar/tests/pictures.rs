//! What is drawn, read as light: linear frames before bloom and tone mapping,
//! at one fixed exposure, against sums over the cap that no shader has a part
//! in. They need a Vulkan device, and software one will do:
//!
//!     cargo test -p blockloom-runtime -- --ignored scar::tests::pictures
//!
//! `SCAR_PICTURES` names a folder to keep the frames in.

use super::*;
use crate::embed::{Embedded, FrameExchange, run};
use blockloom_core::components::{CameraAttach, CameraView};
use blockloom_core::material::SurfaceMaterial;
use blockloom_core::scene::TonemapName;
use blockloom_protocol::{EditorMessage, SceneView};
use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::time::Instant;

const EV: f32 = 4.0;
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
    moon.components.insert(ActorComponent::ImpactScar {
        scar: ImpactScar {
            period: 0.0,
            phase: degrees.rem_euclid(360.0),
            longitude: 180.0,
            radiance,
            half_life: 0.0,
            relief: 0.0,
            ..ImpactScar::default()
        },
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
    place.components.insert(ActorComponent::ScarSite {
        site: ScarSite {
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

pub(super) struct Shot {
    pixels: image::Rgba32FImage,
    fov: f64,
}

impl Shot {
    fn nits(&self, x: u32, y: u32) -> f64 {
        let [r, g, b, _] = self.pixels.get_pixel(x, y).0;
        let exposed = 0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b);
        exposed * f64::from(EV).exp2() * 1.2
    }

    /// Steradians of a pixel.
    fn solid(&self, x: u32, y: u32) -> f64 {
        let step = 2.0 * (self.fov.to_radians() / 2.0).tan() / f64::from(HIGH);
        let u = (f64::from(x) + 0.5 - f64::from(WIDE) / 2.0) * step;
        let v = (f64::from(y) + 0.5 - f64::from(HIGH) / 2.0) * step;
        step * step / (1.0 + u * u + v * v).powf(1.5)
    }

    /// Where a point of the world is drawn.
    fn pixel(&self, at: Vec3) -> Vec2 {
        let to = Quat::from_rotation_x(-LOOK.to_radians()) * at;
        let step = 2.0 * (self.fov as f32).to_radians().mul_add(0.5, 0.0).tan() / HIGH as f32;
        Vec2::new(
            to.x / -to.z / step + WIDE as f32 / 2.0,
            to.y / to.z / step + HIGH as f32 / 2.0,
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
        (0..horizon.min(HIGH))
            .flat_map(|y| (0..WIDE).map(move |x| (x, y)))
            .map(|(x, y)| self.nits(x, y) * self.solid(x, y))
            .sum()
    }
}

/// Draws each project in one world, and hands back what reached the camera.
pub(super) fn shoot(name: &str, scenes: Vec<(String, Project, f64)>) -> Vec<Shot> {
    let kept = std::env::var_os("SCAR_PICTURES").map(PathBuf::from);
    let dir = kept.clone().unwrap_or_else(|| {
        std::env::temp_dir().join(format!("blockloom-scar-{name}-{}", std::process::id()))
    });
    std::fs::create_dir_all(&dir).unwrap();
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
    for (i, (what, project, fov)) in scenes.into_iter().enumerate() {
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
        assert_eq!(pixels.dimensions(), (WIDE, HIGH));
        shots.push(Shot { pixels, fov });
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
fn round(name: &str, across: f32, fov: f32, angles: &[f32], drawn_within: f64) {
    const NITS: f32 = 30_000.0;
    let full = reference(across, 0.0, SPOT).0 * f64::from(NITS);
    // The stock sun from there, as strong as the scar is face on.
    let mut sun = plain(across, 0.0, fov, 0.0);
    sun.world.lighting.illuminance = full as f32;
    sun.world.lighting.light_direction = towards().to_array();
    sun.world.lighting.light_color = "#FFFFFF".into();
    let mut scenes = vec![
        ("off".to_string(), plain(across, 0.0, fov, 0.0), fov.into()),
        ("sun".to_string(), sun, fov.into()),
    ];
    for angle in angles {
        let scene = plain(across, *angle, fov, NITS);
        scenes.push((format!("{angle}"), scene, fov.into()));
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
    assert!(worst.0 <= drawn_within, "drawn is off by {}", worst.0);
    assert!(worst.1 <= 0.005, "the floor is off by {}", worst.1);
}

/// A great companion, where the scar is many pixels.
#[test]
#[ignore = "needs a GPU"]
fn a_wide_moon_is_drawn_and_lights_as_the_cap_says() {
    let angles = [0.0, 45.0, 70.0, 84.0, 90.0, 96.0, 104.0, 180.0, 270.0];
    round("wide", 24.0, 70.0, &angles, 0.005);
}

/// A moon like ours, where the scar is smaller than a pixel.
#[test]
#[ignore = "needs a GPU"]
fn a_small_moon_keeps_its_light_under_a_pixel() {
    round("small", 0.53, 70.0, &[0.0, 60.0, 90.0, 104.0], 0.02);
}

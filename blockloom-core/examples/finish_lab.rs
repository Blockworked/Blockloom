//! Editable gallery. Run with a fresh destination, optionally followed by a player binary.
use blockloom_core::{
    animation::TweenEasing,
    blocks::{Instruction, InstructionKind as K, Strand},
    components::{ActorComponent as C, CameraAttach, CameraView, LightSpec},
    finish::Finish,
    material::SurfaceMaterial,
    pack::GamePack,
    project::{self, Actor, Project},
    scene::{Axis, Mode, Visual},
    value::Value,
};
use std::{path::PathBuf, process::Command};
fn n(x: f32) -> Value {
    Value::number(x.into())
}
fn key(k: &str) -> K {
    K::WhenKeyPressed { key: k.into() }
}
fn script(a: &mut Actor, steps: Vec<K>) {
    a.graph.push_strand(Strand::with_instructions(
        a.graph.strands.len() as i32 * 440,
        0,
        steps.into_iter().map(Instruction::new).collect::<Vec<_>>(),
    ));
}
fn looped(a: &mut Actor, steps: Vec<K>) {
    script(
        a,
        vec![
            K::WhenStarted,
            K::Forever {
                body: steps.into_iter().map(Instruction::new).collect(),
            },
        ],
    );
}
fn at(mut a: Actor, p: [f32; 3]) -> Actor {
    a.components.placement_mut().position = p;
    a
}
fn bare(name: &str, p: [f32; 3]) -> Actor {
    let mut a = Actor::blank(name, Mode::ThreeD);
    a.components.remove("Look");
    at(a, p)
}
fn block(name: &str, p: [f32; 3], size: [f32; 3], color: &str) -> Actor {
    at(
        Actor::new(
            name,
            Visual::Cuboid {
                size,
                color: color.into(),
            },
        ),
        p,
    )
}
fn glide([x, y, z]: [f32; 3]) -> K {
    K::Glide {
        x: n(x),
        y: n(y),
        z: n(z),
        seconds: n(3.),
        easing: TweenEasing::EaseInOut,
    }
}
fn gallery(mode: &str, pose: Option<usize>) -> Project {
    let mut project = Project::starter("Lustre", Mode::ThreeD);
    let s = project.active_scene_mut();
    s.actors.clear();
    s.world.background = "#141d2a".into();
    s.world.camera.position = [0., 1.1, 5.95];
    s.world.camera.look_at = [0., 1.1, 0.];
    s.world.lighting.light_direction = [-2.2, 3.1, 2.2];
    s.world.lighting.illuminance = 3850.;
    s.world.lighting.ambient_brightness = 390.;
    s.world.post.exposure_ev = 9.85;
    let phase = pose.unwrap_or(0) as f32 / 11.;
    let t = (phase * std::f32::consts::PI).cos();
    let mut eye = bare("Dolly", [-0.24 * t, 1.1, 5.95]);
    eye.components.insert(C::Camera {
        camera: CameraAttach {
            view: CameraView::FirstPerson,
            offset: [0.; 3],
            pitch: 0.,
            fov: 41.,
            ..Default::default()
        },
    });
    if pose.is_none() {
        looped(
            &mut eye,
            vec![glide([0.24, 1.1, 5.95]), glide([-0.24, 1.1, 5.95])],
        );
    }
    for (k, z) in [("1", 5.95), ("2", 2.8), ("3", 18.)] {
        script(
            &mut eye,
            vec![
                key(k),
                K::GoTo {
                    x: n(0.),
                    y: n(1.1),
                    z: n(z),
                },
            ],
        );
    }
    s.add_actor(eye);
    for (name, pos, color, power) in [
        ("Sweep", [2.75 * t, 1.6, 1.45], "#ffe9ca", 27500.),
        ("Rim", [1.3, 2.5, -0.6], "#9adfff", 17000.),
    ] {
        let mut lamp = bare(name, pos);
        lamp.components.insert(C::Light {
            light: LightSpec {
                color: color.into(),
                intensity: power,
                range: 6.,
                radius: 0.19,
                shadows: name == "Sweep",
                ..Default::default()
            },
        });
        if name == "Sweep" && pose.is_none() {
            looped(
                &mut lamp,
                vec![glide([-2.75, 1.6, 1.45]), glide([2.75, 1.6, 1.45])],
            );
        }
        s.add_actor(lamp);
    }
    s.add_actor(block(
        "Velvet",
        [0., -0.04, 0.],
        [22., 0.08, 20.],
        "#273346",
    ));
    s.add_actor(block("Backdrop", [0., 2., -1.3], [22., 9., 0.1], "#1b2839"));
    for x in [-1.8, 0., 1.8] {
        s.add_actor(block("Slate", [x, 0.11, 0.], [1.53, 0.22, 1.35], "#344459"));
        s.add_actor(block(
            "Inlay",
            [x, 0.18, 0.682],
            [1.37, 0.012, 0.012],
            "#c79761",
        ));
    }
    for x in [0., 1.17] {
        s.add_actor(block(
            "Pivot stem",
            [x, 0.66, -0.18],
            [0.073, 0.88, 0.08],
            "#ac7646",
        ));
        s.add_actor(block(
            "Pivot foot",
            [x, 0.263, -0.18],
            [0.33, 0.086, 0.38],
            "#202832",
        ));
        s.add_actor(block(
            "Pivot",
            [x, 1.1, -0.106],
            [0.105, 0.105, 0.17],
            "#d6a05a",
        ));
    }
    for i in -5..=5 {
        let a = (i as f32 * 9.).to_radians();
        let mut tick = block(
            "Scale",
            [-0.945 * a.sin(), 1.1 + 0.945 * a.cos(), 0.],
            [0.026, if i % 5 == 0 { 0.14 } else { 0.067 }, 0.04],
            "#fff8df",
        );
        tick.components.placement_mut().rotation[2] = a.to_degrees();
        s.add_actor(tick);
    }
    for (file, slot, x, grain, colors) in [
        (
            "flask",
            "Nacre",
            -1.8,
            0.08,
            ["#ffe4bb", "#59dbfc", "#ff63b0"],
        ),
        ("dial", "Brush", 0., 1., ["#ffcf88", "#8dd7ff", "#7967e4"]),
        (
            "wing",
            "Silk",
            1.17,
            0.58,
            ["#50ffc4", "#649cff", "#ea6ce5"],
        ),
    ] {
        let mut a = at(
            Actor::new(
                slot,
                Visual::Model {
                    path: format!("assets/{file}.glb"),
                    scale: [1.; 3],
                    tint: "#ffffff".into(),
                    animation: String::new(),
                },
            ),
            [x, if file == "flask" { 1. } else { 1.1 }, 0.],
        );
        if mode != "pbr" {
            let finish = Finish {
                slot: slot.into(),
                strength: if mode == "zero" { 0. } else { 0.95 },
                grain,
                lighting: if mode == "view" { 0. } else { 0.78 },
                midpoint: if file == "flask" { 0.085 } else { 0.22 },
                angle: if file == "wing" { 30. } else { 0. },
                low: colors[0].into(),
                middle: colors[1].into(),
                high: colors[2].into(),
            };
            a.components.insert(C::Material {
                material: SurfaceMaterial {
                    finishes: vec![finish],
                    ..Default::default()
                },
                source: None,
            });
        }
        if file == "dial" {
            for (k, d) in [("a", 45.), ("s", 0.), ("d", -45.)] {
                script(
                    &mut a,
                    vec![
                        key(k),
                        K::SetRotation {
                            axis: Axis::Z,
                            degrees: n(d),
                        },
                    ],
                );
            }
        }
        if file == "wing" {
            a.components.placement_mut().rotation[1] = 35. * t;
            if pose.is_none() {
                looped(
                    &mut a,
                    [-35., 35.]
                        .map(|d| K::TweenRotation {
                            axis: Axis::Y,
                            degrees: n(d),
                            seconds: n(3.),
                            easing: TweenEasing::EaseInOut,
                        })
                        .to_vec(),
                );
            }
        }
        s.add_actor(a);
    }
    project
}
fn main() -> Result<(), String> {
    blockloom_core::init();
    let out = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("Missing destination: specify an empty directory")?,
    );
    std::fs::create_dir(&out).map_err(|e| e.to_string())?;
    let project = gallery("lit", None);
    let dir = project::create_project(&project, &out)?;
    let assets = dir.join("assets");
    let status = Command::new("python3")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/finish_lab/forms.py"
        ))
        .arg(&assets)
        .status()
        .map_err(|e| e.to_string())?;
    assert!(status.success());
    for a in &project.active_scene().actors {
        if let Some(m) = a.components.material() {
            blockloom_core::material_asset::write(
                &dir,
                &format!("assets/{}.blockmaterial", a.name),
                m,
            )?;
        }
    }
    let cold = project::read_project_dir(&dir)?;
    for m in ["lit", "view", "pbr", "zero"] {
        GamePack::new(gallery(m, None)).write(&dir.join(format!("{m}.pack")))?;
        for i in 0..12 {
            GamePack::new(gallery(m, Some(i))).write(&dir.join(format!("{m}-{i}.pack")))?;
        }
    }
    println!("{}", dir.display());
    if let Some(player) = std::env::args_os().nth(2) {
        let built = blockloom_core::build::build(
            &cold,
            &dir,
            blockloom_core::build::host().unwrap(),
            &PathBuf::from(player),
            &out,
            Default::default(),
        )?;
        println!("{}", built.binary.display());
    }
    Ok(())
}

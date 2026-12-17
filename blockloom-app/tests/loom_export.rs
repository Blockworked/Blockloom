use blockloom_app::loom_export::web_copy;
use blockloom_core::{
    animation::{AnimationClip, AnimationSpec, SheetRange},
    blocks::{Instruction, InstructionKind, Strand},
    components::ActorComponent,
    project::Project,
    scene::{Mode, Visual},
    value::Value as Slot,
};
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn starter() -> Project {
    Project::starter("Drop", Mode::TwoD)
}

fn sprite(path: &str) -> Project {
    let mut p = starter();
    p.actors[0].components.set_visual(Visual::Image {
        path: path.into(),
        size: [60., 60.],
    });
    p
}

fn sheet(root: &Path) -> Project {
    let path = "assets/sheet.png";
    fs::create_dir_all(root.join("assets")).unwrap();
    image::RgbaImage::from_fn(256, 128, |x, y| image::Rgba([x as u8, y as u8, 255, 128]))
        .save(root.join(path))
        .unwrap();
    let mut p = sprite(path);
    let mut clip = AnimationClip::new("Run");
    clip.sheet = Some(SheetRange {
        image: path.into(),
        columns: 2,
        rows: 1,
        first: 0,
        count: 2,
    });
    p.actors[0].components.insert(ActorComponent::Animation {
        animation: AnimationSpec {
            clips: vec![clip],
            ..Default::default()
        },
    });
    p
}

#[test]
fn starter_preserves_all_fields() {
    let p = starter();
    let native: Value = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    assert_eq!(web_copy(&p, None).unwrap(), native);
}

#[test]
fn embeds_only_referenced_images_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let p = sheet(root);
    let before = serde_json::to_vec(&p).unwrap();
    let original = fs::read(root.join("assets/sheet.png")).unwrap();
    fs::write(root.join("assets/unused.png"), "unreadable").unwrap();
    let out = web_copy(&p, Some(root)).unwrap();
    assert_eq!(out, web_copy(&p, Some(root)).unwrap());
    assert_eq!(serde_json::to_vec(&p).unwrap(), before);
    assert_eq!(fs::read(root.join("assets/sheet.png")).unwrap(), original);
    assert!(!root.join("assets.index").exists());
    assert!(!out.to_string().contains("assets/sheet.png"));
    assert_eq!(out["actors"], out["scenes"][0]["actors"]);
    assert_eq!(
        out["plugin_resources"][0]["payload"]
            .as_object()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn refuses_unsupported_and_private_content() {
    let mut p = starter();
    p.name = "token=secret".into();
    assert!(web_copy(&p, None).unwrap_err().contains("game.name"));
    let mut p = starter();
    p.active_scene_mut().world.fixed_rate = 12.;
    assert!(web_copy(&p, None).unwrap_err().contains("fixed_rate"));
    let mut p = starter();
    p.actors[0].strands.push(Strand::with_instructions(
        0,
        0,
        vec![Instruction::new(InstructionKind::NavigateTo {
            x: Slot::number(1.),
            y: Slot::number(1.),
            z: Slot::number(1.),
            speed: Slot::number(1.),
        })],
    ));
    assert!(web_copy(&p, None).unwrap_err().contains("NavigateTo"));
}

#[test]
fn rejects_missing_hidden_or_escaped_assets() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("assets")).unwrap();
    for path in [
        "assets/missing.png",
        "assets/../secret.png",
        "/etc/a.png",
        "assets/.hidden/image.png",
        "scripts/a.png",
        "assets//a.png",
    ] {
        assert!(
            web_copy(&sprite(path), Some(root))
                .unwrap_err()
                .contains(path)
        );
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root, root.join("assets/link")).unwrap();
        assert!(
            web_copy(&sprite("assets/link/private.png"), Some(root))
                .unwrap_err()
                .contains("Unsafe")
        );
    }
}

// Requires the sibling website checkout and its generated Loom Wasm bundle.
#[test]
#[ignore = "run with --ignored after building Loom"]
fn loom_worker_and_preview() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new("node")
        .arg("tests/loom_export.mjs")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut playable = starter();
    playable.actors[0].strands.push(Strand::with_instructions(
        10,
        20,
        vec![
            Instruction::new(InstructionKind::WhenStarted),
            Instruction::new(InstructionKind::Say {
                text: Slot::text("Hello"),
            }),
        ],
    ));
    let wired = blockloom_core::wire::to_wire(&playable).unwrap();
    let snapshot: Project = blockloom_core::wire::from_wire(wired).unwrap();
    let sample =
        blockloom_core::physics::sample::build("third-person", "Runner", Mode::ThreeD).unwrap();
    fs::create_dir_all(dir.path().join("assets/models")).unwrap();
    fs::write(
        dir.path().join(blockloom_core::physics::sample::FIGURE),
        blockloom_core::human::GLB,
    )
    .unwrap();
    let cases = [
        custom_figure(dir.path()),
        custom_obj(dir.path()),
        web_copy(&sample, Some(dir.path())).unwrap(),
        web_copy(&Project::starter("3D", Mode::ThreeD), None).unwrap(),
        web_copy(&snapshot, None).unwrap(),
        web_copy(&starter(), None).unwrap(),
        web_copy(&lit(), None).unwrap(),
        web_copy(&lantern(), None).unwrap(),
        web_copy(&tuned(), None).unwrap(),
        web_copy(&looker(), None).unwrap(),
        web_copy(&brazier(), None).unwrap(),
        web_copy(&sheet(dir.path()), Some(dir.path())).unwrap(),
    ];
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(&cases).unwrap())
        .unwrap();
    assert!(child.wait().unwrap().success());
}

#[test]
fn image_limits_and_formats() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("assets")).unwrap();
    for ext in ["png", "jpg", "webp", "bmp"] {
        let path = format!("assets/picture.{ext}");
        image::RgbImage::new(8192, 1)
            .save(root.join(&path))
            .unwrap();
        let result = web_copy(&sprite(&path), Some(root));
        if ext == "bmp" {
            assert!(result.unwrap_err().contains("Unsupported image"));
        } else {
            result.unwrap();
        }
    }
    image::RgbImage::new(8193, 1)
        .save(root.join("assets/wide.png"))
        .unwrap();
    assert!(
        web_copy(&sprite("assets/wide.png"), Some(root))
            .unwrap_err()
            .contains("8192")
    );
}

#[test]
fn preview_stack_limit_is_per_scene() {
    let mut project = starter();
    for i in 0..256 {
        project.actors[i % 2]
            .strands
            .push(Strand::with_instructions(
                0,
                0,
                vec![Instruction::new(InstructionKind::WhenStarted)],
            ));
    }
    web_copy(&project, None).unwrap();
    project.actors[1].strands.push(Strand::with_instructions(
        0,
        0,
        vec![Instruction::new(InstructionKind::WhenStarted)],
    ));
    assert!(web_copy(&project, None).unwrap_err().contains("256"));
}

#[test]
fn third_person_exports_a_portable_copy_only() {
    use blockloom_core::physics::sample;
    let root = tempfile::tempdir().unwrap();
    let p = sample::build("third-person", "Runner", Mode::ThreeD).unwrap();
    let original = serde_json::to_vec(&p).unwrap();
    let file = root.path().join(sample::FIGURE);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"replacement").unwrap();
    assert!(web_copy(&p, Some(root.path())).unwrap_err().contains("GLB"));
    fs::write(&file, blockloom_core::human::GLB).unwrap();
    let export = web_copy(&p, Some(root.path())).unwrap();
    assert_eq!(export["world"]["mode"], "ThreeD");
    assert_eq!(export["plugin_resources"][0]["type_id"], "Meshes");
    assert_eq!(export["actors"], export["scenes"][0]["actors"]);
    assert_eq!(original, serde_json::to_vec(&p).unwrap());
    assert_eq!(fs::read(file).unwrap(), blockloom_core::human::GLB);
}

fn custom_figure(root: &Path) -> Value {
    use blockloom_core::{animation::RagdollSpec, figure, pipeline::ModelClip};
    let mut p =
        blockloom_core::physics::sample::build("third-person", "Custom", Mode::ThreeD).unwrap();
    let path = "assets/models/figure.glb";
    fs::write(root.join(path), figure::glb()).unwrap();
    let actor = &mut p.actors[0];
    actor.components.set_visual(Visual::Model {
        path: path.into(),
        tint: "#FFFFFF".into(),
        scale: [1.; 3],
        animation: String::new(),
    });
    let mut animation = AnimationSpec::default();
    animation.add_model_clips(
        &figure::clip_lengths()
            .into_iter()
            .map(|(name, seconds)| ModelClip {
                name: name.into(),
                seconds,
            })
            .collect::<Vec<_>>(),
    );
    animation.add_locomotion(5., 8.);
    animation.ragdoll = Some(RagdollSpec {
        bones: figure::RAGDOLL.map(String::from).to_vec(),
        radius: 0.08,
        mass: 65.,
        swing: 55.,
        get_up: 0.4,
    });
    animation.normalize();
    actor
        .components
        .insert(ActorComponent::Animation { animation });
    let copy = web_copy(&p, Some(root)).unwrap();
    assert!(!copy.to_string().contains(path));
    copy
}
fn custom_obj(root: &Path) -> Value {
    let mut p = Project::starter("Triangle", Mode::ThreeD);
    let path = "assets/models/triangle.obj";
    fs::write(
        root.join(path),
        "v 0 0 0 1 0 0\nv 1 0 0 0 1 0\nv 0 1 0 0 0 1\nf -3 -2 -1",
    )
    .unwrap();
    p.actors[0].components.set_visual(Visual::Model {
        path: path.into(),
        tint: "#FFFFFF".into(),
        scale: [1.; 3],
        animation: String::new(),
    });
    let copy = web_copy(&p, Some(root)).unwrap();
    fs::write(root.join(path), "v 0 0 0\nf 1 2 3").unwrap();
    assert!(web_copy(&p, Some(root)).is_err());
    copy
}
#[test]
fn embeds_custom_models() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("assets/models")).unwrap();
    custom_figure(dir.path());
    custom_obj(dir.path());
}

#[test]
fn keeps_web_world_settings() {
    use blockloom_core::sky::SkyKind;
    let mut p = Project::starter("Lit", Mode::ThreeD);
    let world = &mut p.active_scene_mut().world;
    world.camera.position = [3., 4., 5.];
    world.camera.zoom = 2.;
    world.lighting.illuminance = 32000.;
    world.lighting.light_color = "#FFCC88".into();
    world.sky.kind = SkyKind::Gradient;
    world.fog.height.enabled = true;
    world.fog.height.distance = 80.;
    world.post.bloom_enabled = true;
    world.post.exposure_ev = 1.5;
    world.wind.speed = 6.;
    let out = web_copy(&p, None).unwrap();
    let native: Value = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    assert_eq!(out["world"], native["scenes"][0]["world"]);
    assert_eq!(out["world"]["camera"]["zoom"], 2.0);
    assert_eq!(out["world"]["sky"]["kind"], "Gradient");
    assert_eq!(out["world"]["fog"]["height"]["enabled"], true);
}

#[test]
fn names_world_settings_loom_cannot_play() {
    use blockloom_core::sky::SkyKind;
    let mut p = Project::starter("Lit", Mode::ThreeD);
    let world = &mut p.active_scene_mut().world;
    world.lighting.shadows.distance = 40.;
    world.sky.kind = SkyKind::Physical;
    let error = web_copy(&p, None).unwrap_err();
    assert!(error.contains("sky.kind"), "{error}");
    let mut p = Project::starter("Lit", Mode::ThreeD);
    p.active_scene_mut().world.lighting.shadows.distance = 40.;
    let error = web_copy(&p, None).unwrap_err();
    assert!(error.contains("lighting.shadows.distance"), "{error}");
    let mut p = Project::starter("Lit", Mode::ThreeD);
    let camera = &mut p.active_scene_mut().world.camera;
    camera.look_at = camera.position;
    assert!(web_copy(&p, None).unwrap_err().contains("camera"));
    // 2D worlds still take only the background and gravity.
    let mut p = starter();
    p.active_scene_mut().world.wind.speed = 6.;
    assert!(web_copy(&p, None).unwrap_err().contains("wind.speed"));
}

fn lit() -> Project {
    use blockloom_core::components::{LightKind, LightSpec};
    use blockloom_core::material::{EffectMode, GraphEffect, SurfaceMaterial};
    let mut p = Project::starter("Lit", Mode::ThreeD);
    let world = &mut p.active_scene_mut().world;
    world.camera.position = [3., 4., 5.];
    world.lighting.illuminance = 32000.;
    world.sky.kind = blockloom_core::sky::SkyKind::Gradient;
    world.fog.height.enabled = true;
    world.post.bloom_enabled = true;
    world.wind.speed = 6.;
    let material = SurfaceMaterial {
        metallic: 0.4,
        emissive: "#FF8800".into(),
        emissive_energy: 3.,
        double_sided: true,
        shader: Some(GraphEffect {
            mode: EffectMode::Wave,
            speed: 2.,
            strength: 0.5,
            color: "#00FFAA".into(),
            source: String::new(),
        }),
        ..SurfaceMaterial::default()
    };
    let light = LightSpec {
        kind: LightKind::Spot,
        intensity: 1600.,
        shadows: true,
        ..LightSpec::default()
    };
    let parts = &mut p.actors[0].components;
    parts.insert(ActorComponent::Material {
        material,
        source: None,
    });
    parts.insert(ActorComponent::Light { light });
    p
}

#[test]
fn keeps_web_materials_and_lights() {
    let p = lit();
    let out = web_copy(&p, None).unwrap();
    let native: Value = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    let parts = &out["actors"][0]["components"];
    assert_eq!(parts, &native["scenes"][0]["actors"][0]["components"]);
    let kinds: Vec<_> = parts
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["component"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"Material") && kinds.contains(&"Light"));
}

#[test]
fn names_material_and_light_settings_loom_cannot_play() {
    use blockloom_core::components::LightKind;
    let refuse = |change: &dyn Fn(&mut ActorComponent), needle: &str| {
        let mut p = lit();
        for part in p.actors[0].components.iter_mut() {
            change(part);
        }
        let err = web_copy(&p, None).unwrap_err();
        assert!(err.contains(needle), "{needle}: {err}");
    };
    refuse(
        &|c| {
            if let ActorComponent::Light { light } = c {
                light.kind = LightKind::Rect;
            }
        },
        "light kind",
    );
    refuse(
        &|c| {
            if let ActorComponent::Light { light } = c {
                light.radius = 0.5;
            }
        },
        "light radius",
    );
    refuse(
        &|c| {
            if let ActorComponent::Material { material, .. } = c {
                material.tiling = [2., 2.];
            }
        },
        "material tiling",
    );
    refuse(
        &|c| {
            if let ActorComponent::Material { material, .. } = c {
                material.shader.as_mut().unwrap().source = "fx.wesl".into();
            }
        },
        "fx.wesl",
    );
    let mut crowded = lit();
    let first = crowded.actors[0].clone();
    crowded.actors.extend(std::iter::repeat_n(first, 8));
    assert!(web_copy(&crowded, None).unwrap_err().contains("8 lights"));
    let mut flat = starter();
    flat.actors[0].components.insert(ActorComponent::Light {
        light: Default::default(),
    });
    assert!(
        web_copy(&flat, None)
            .unwrap_err()
            .contains("unsupported components Light")
    );
}

fn lantern() -> Project {
    use blockloom_core::components::LightSpec;
    use blockloom_core::project::Actor;
    let mut p = Project::starter("Lantern", Mode::ThreeD);
    let player = p.actors[0].id.clone();
    let mut lamp = Actor::blank("Lantern", Mode::ThreeD);
    lamp.components.insert(ActorComponent::Light {
        light: LightSpec::default(),
    });
    lamp.components.insert(ActorComponent::Parent {
        parent: player,
        offset: Some([0., 1., 0.]),
    });
    p.actors.push(lamp);
    p
}

#[test]
fn keeps_parents_and_refuses_loops() {
    let p = lantern();
    let out = web_copy(&p, None).unwrap();
    let parent = out["actors"][2]["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["component"] == "Parent")
        .unwrap();
    assert_eq!(parent["parent"], p.actors[0].id.as_str());
    assert_eq!(parent["offset"], serde_json::json!([0.0, 1.0, 0.0]));

    let mut lost = lantern();
    lost.actors[2].components.set_parent("nobody");
    assert!(
        web_copy(&lost, None)
            .unwrap_err()
            .contains("Missing parent nobody")
    );
    let mut circle = lantern();
    let lamp = circle.actors[2].id.clone();
    circle.actors[0].components.set_parent(&lamp);
    assert!(web_copy(&circle, None).unwrap_err().contains("Parent loop"));
}

fn tuned() -> Project {
    use blockloom_core::input::{InputAction, InputBinding};
    use blockloom_core::physics::material::{MaterialBody, MaterialDef, PhysicsMaterial};
    let mut p = Project::starter("Tuned", Mode::ThreeD);
    p.settings.input.actions.push(InputAction::new(
        "Dash",
        vec![InputBinding::key("q"), InputBinding::key("shift")],
    ));
    p.settings.sound.music_volume = 0.4;
    p.physics.materials.materials.push(MaterialDef {
        id: "slick".into(),
        name: "Slick".into(),
        body: MaterialBody::Three {
            material: PhysicsMaterial {
                static_friction: 0.05,
                dynamic_friction: 0.02,
                ..PhysicsMaterial::default()
            },
        },
    });
    p.physics.layers.disabled_3d.push([1, 2]);
    let mut floor = blockloom_core::project::Actor::blank("Floor", Mode::ThreeD);
    let mut collider = blockloom_core::physics::ColliderSpec::from_look();
    collider.material =
        blockloom_core::physics::material::MaterialRef::Asset { id: "slick".into() };
    floor
        .components
        .insert(ActorComponent::Collider { collider });
    p.actors.push(floor);
    p
}

/// A first-person player whose camera turns the body and trails a little.
fn looker() -> Project {
    use blockloom_core::components::{CameraAttach, CameraView};
    use blockloom_core::player_camera::PlayerCameraSpec;
    let mut p = Project::starter("Looker", Mode::ThreeD);
    p.actors[0].name = "Looker".into();
    p.actors[0].components.insert(ActorComponent::Camera {
        camera: CameraAttach {
            view: CameraView::FirstPerson,
            ..CameraAttach::default()
        },
    });
    p.actors[0].components.insert(ActorComponent::PlayerCamera {
        player_camera: PlayerCameraSpec {
            turn_body: true,
            smoothing: 0.3,
            sensitivity: 0.2,
            ..PlayerCameraSpec::default()
        },
    });
    p
}

#[test]
fn keeps_custom_player_cameras() {
    let out = web_copy(&looker(), None).unwrap();
    let rig = out["actors"][0]["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["component"] == "PlayerCamera")
        .unwrap();
    assert_eq!(rig["player_camera"]["turn_body"], true);
    let mut tilted = looker();
    let mut no_camera = looker();
    for c in tilted.actors[0].components.0.iter_mut() {
        if let ActorComponent::PlayerCamera { player_camera } = c {
            player_camera.min_pitch = 60.;
            player_camera.max_pitch = 10.;
        }
    }
    no_camera.actors[0]
        .components
        .0
        .retain(|c| !matches!(c, ActorComponent::Camera { .. }));
    for p in [tilted, no_camera] {
        assert!(web_copy(&p, None).unwrap_err().contains("player camera"));
    }
}

/// A brazier that bursts on start and says so when its first spark is born.
fn brazier() -> Project {
    use blockloom_core::{
        material::ParticleSpec,
        vfx::{ParticleEvent, UpdateModule},
    };
    let mut p = Project::starter("Brazier", Mode::ThreeD);
    let mut fire = blockloom_core::project::Actor::blank("Brazier", Mode::ThreeD);
    fire.components.insert(ActorComponent::Emitter {
        emitter: ParticleSpec {
            rate: 0.,
            lifetime: 2.,
            speed: 1.,
            size_start: 0.3,
            size_end: 0.1,
            color_end: "#FF5A1F".into(),
            modules: vec![UpdateModule::Drag { amount: 0.5 }],
            ..ParticleSpec::default()
        },
    });
    fire.strands.push(Strand::with_instructions(
        10,
        20,
        vec![
            Instruction::new(InstructionKind::WhenStarted),
            Instruction::new(InstructionKind::BurstParticles {
                count: Slot::number(20.),
            }),
        ],
    ));
    fire.strands.push(Strand::with_instructions(
        10,
        200,
        vec![
            Instruction::new(InstructionKind::WhenParticles {
                event: ParticleEvent::Spawn,
            }),
            Instruction::new(InstructionKind::Say {
                text: Slot::text("lit"),
            }),
        ],
    ));
    p.actors.push(fire);
    p
}

#[test]
fn keeps_web_emitters() {
    use blockloom_core::{material::ParticleSpec, vfx::SpawnShape};
    let out = web_copy(&brazier(), None).unwrap();
    let emitter = out["actors"][2]["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["component"] == "Emitter")
        .unwrap();
    assert_eq!(emitter["emitter"]["color_end"], "#FF5A1F");
    let edit = |f: fn(&mut ParticleSpec)| {
        let mut p = brazier();
        for c in p.actors[2].components.0.iter_mut() {
            if let ActorComponent::Emitter { emitter } = c {
                f(emitter);
            }
        }
        web_copy(&p, None).unwrap_err()
    };
    assert!(edit(|e| e.ribbon.enabled = true).contains("ribbons"));
    assert!(edit(|e| e.shape = SpawnShape::MeshSurface).contains("mesh-surface"));
    assert!(edit(|e| e.render.flipbook.image = "spark.png".into()).contains("images"));
    assert!(edit(|e| e.render.lit = true).contains("lit"));
    assert!(edit(|e| e.lifetime = 0.).contains("Invalid emitter"));
    assert!(edit(|e| e.color_start = "red".into()).contains("Invalid emitter"));
    let mut flat = brazier();
    flat.world.mode = Mode::TwoD;
    assert!(web_copy(&flat, None).unwrap_err().contains("Emitter"));
    let mut costly = brazier();
    costly.world.vfx.budget = 0;
    assert!(
        web_copy(&costly, None)
            .unwrap_err()
            .contains("particle budget")
    );
}

#[test]
fn keeps_custom_input_sound_and_physics() {
    let mut p = tuned();
    p.settings.quality.resolution_scale = 0.5;
    let out = web_copy(&p, None).unwrap();
    let native: Value = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    assert_eq!(out["settings"]["input"], native["settings"]["input"]);
    assert_eq!(out["settings"]["sound"]["music_volume"], 0.4);
    assert_eq!(out["settings"]["quality"]["resolution_scale"], 1.0);
    assert_eq!(out["physics"], native["physics"]);
    let floor = out["actors"].as_array().unwrap().last().unwrap();
    let collider = floor["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["component"] == "Collider")
        .unwrap();
    assert_eq!(collider["collider"]["material"]["id"], "slick");
    // The starter keeps no library at all.
    assert!(
        web_copy(&Project::starter("Plain", Mode::ThreeD), None)
            .unwrap()
            .get("physics")
            .is_none()
    );
}

#[test]
fn names_settings_and_physics_loom_cannot_use() {
    use blockloom_core::input::{InputAction, InputBinding};
    let mut twice = tuned();
    twice
        .settings
        .input
        .actions
        .push(InputAction::new("dash", vec![InputBinding::key("e")]));
    assert!(web_copy(&twice, None).unwrap_err().contains("input action"));
    let mut odd = tuned();
    odd.settings
        .input
        .actions
        .push(InputAction::new("Odd", vec![InputBinding::key("unknown")]));
    assert!(web_copy(&odd, None).unwrap_err().contains("input action"));
    let mut loud = tuned();
    loud.settings.sound.master_volume = 3.;
    assert!(web_copy(&loud, None).unwrap_err().contains("sound"));
    let mut themed = tuned();
    themed.settings.style = "assets/ui/main.blockstyle".into();
    assert!(
        web_copy(&themed, None)
            .unwrap_err()
            .contains("settings.style")
    );
    let mut sticky = tuned();
    if let blockloom_core::physics::material::MaterialBody::Three { material } =
        &mut sticky.physics.materials.materials[0].body
    {
        material.bounciness = 4.;
    }
    assert!(
        web_copy(&sticky, None)
            .unwrap_err()
            .contains("physics material")
    );
    // A 2D material cannot cover a collider in a 3D world.
    let mut flat = tuned();
    flat.physics.materials.materials[0].body =
        blockloom_core::physics::material::MaterialBody::Two {
            material: Default::default(),
        };
    assert!(
        web_copy(&flat, None)
            .unwrap_err()
            .contains("Missing physics material")
    );
}

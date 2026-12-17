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

    let mut p = starter();
    p.systems = vec![blockloom_core::systems::GameSystem::new(
        "waves",
        "assets/scripts/systems/waves.rs",
    )];
    let refused = web_copy(&p, None).unwrap_err();
    assert!(refused.contains("Loom can't run"), "{refused}");
    p.systems[0].enabled = false;
    assert!(web_copy(&p, None).unwrap()["systems"].is_null());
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

#[test]
fn refuses_clipless_creature_motion_it_cannot_play() {
    use blockloom_core::physics::sample;
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join(sample::FIGURE);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, blockloom_core::human::GLB).unwrap();
    let with = |change: &dyn Fn(&mut blockloom_core::animation::ModelIk)| {
        let mut p = sample::build("third-person", "Runner", Mode::ThreeD).unwrap();
        let actor = p
            .actors
            .iter_mut()
            .find(|a| a.components.animation().is_some_and(|s| s.ik.is_some()))
            .unwrap();
        let mut spec = actor.components.animation().unwrap().clone();
        change(spec.ik.as_mut().unwrap());
        actor
            .components
            .insert(ActorComponent::Animation { animation: spec });
        web_copy(&p, Some(root.path()))
    };
    assert!(with(&|_| {}).is_ok());
    for change in [
        &(|ik: &mut blockloom_core::animation::ModelIk| ik.tail = vec!["Tail".into()])
            as &dyn Fn(&mut blockloom_core::animation::ModelIk),
        &|ik| ik.gait = Some(Default::default()),
        &|ik| ik.flight = Some(Default::default()),
        &|ik| ik.left_wing = vec!["Wing".into()],
        &|ik| ik.lean = 10.0,
    ] {
        assert!(with(change).unwrap_err().contains("no clip"));
    }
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

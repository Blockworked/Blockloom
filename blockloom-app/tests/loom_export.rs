use blockloom_app::loom_export::web_copy;
use blockloom_core::{
    animation::{AnimationClip, AnimationSpec, SheetRange},
    blocks::{Instruction, InstructionKind, Strand},
    components::ActorComponent,
    project::Project,
    quality::Setting,
    scene::{Mode, Visual},
    sound::SoundBus,
    value::{Op, Value as Slot},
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
fn touch_buttons_travel_with_their_pictures() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut p = sheet(root);
    p.settings.input.touch_controls = false;
    p.settings.input.actions[0].touch_image = "assets/sheet.png".into();
    p.settings.input.actions[0].touch_label = "Hop".into();
    let copy = web_copy(&p, Some(root)).unwrap();
    let input = &copy["settings"]["input"];
    assert_eq!(input["touch_controls"], false);
    assert_eq!(input["actions"][0]["touch_label"], "Hop");
    let id = input["actions"][0]["touch_image"].as_str().unwrap();
    assert!(library(&copy).contains_key(id), "{id}");
    p.settings.input.actions[0].touch_image = "assets/gone.png".into();
    let refused = web_copy(&p, Some(root)).unwrap_err();
    assert!(
        refused.contains("Missing image assets/gone.png"),
        "{refused}"
    );
}

fn library(copy: &Value) -> &serde_json::Map<String, Value> {
    let records = copy["plugin_resources"].as_array().unwrap();
    let library = records.iter().find(|r| r["type_id"] == "Library");
    library.unwrap()["payload"].as_object().unwrap()
}

#[test]
fn a_games_own_touch_controls_travel_with_their_pictures() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut p = sheet(root);
    fs::copy(
        root.join("assets/sheet.png"),
        root.join("assets/pressed.png"),
    )
    .unwrap();
    let nodes = serde_json::json!([
        {"name": "thumbs", "touch": {"touch_only": true},
         "children": [{"name": "pad", "touch": {"control": "Stick", "action": "Move"}}]},
        {"name": "hop", "touch": {"control": "Hold", "action": "Jump"},
         "widget": {"kind": "Image", "image": "assets/sheet.png"},
         "style": {"pressed": {"image": "assets/pressed.png"}}}
    ]);
    p.world.interface.nodes = serde_json::from_value(nodes).unwrap();
    let copy = web_copy(&p, Some(root)).unwrap();
    let kept = &copy["world"]["interface"]["nodes"];
    assert_eq!(kept[0]["touch"]["touch_only"], true);
    assert_eq!(kept[0]["children"][0]["touch"]["control"], "Stick");
    assert_eq!(kept[1]["touch"]["action"], "Jump");
    let shown = [
        &kept[1]["widget"]["image"],
        &kept[1]["style"]["pressed"]["image"],
    ];
    assert_ne!(shown[0], shown[1]);
    for id in shown {
        assert!(library(&copy).contains_key(id.as_str().unwrap()), "{id}");
    }
}

#[test]
fn a_packed_screens_pictures_travel_by_id() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut p = sheet(root);
    let screen = serde_json::json!({"nodes": [
        {"name": "logo", "widget": {"kind": "Image", "image": "assets/sheet.png"}}
    ]});
    fs::write(root.join("assets/hud.blockui"), screen.to_string()).unwrap();
    let layer = serde_json::json!([{"screen": "assets/hud.blockui"}]);
    p.settings.screens = serde_json::from_value(layer).unwrap();
    let copy = web_copy(&p, Some(root)).unwrap();
    let packed = library(&copy)
        .values()
        .find(|item| item["name"] == "hud.blockui")
        .unwrap();
    let hex: String = serde_json::from_value::<Vec<String>>(packed["data"].clone())
        .unwrap()
        .concat();
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    let screen: Value = serde_json::from_str(&String::from_utf8(bytes).unwrap()).unwrap();
    let id = screen["nodes"][0]["widget"]["image"].as_str().unwrap();
    assert!(library(&copy).contains_key(id), "{id}");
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
    p.active_scene_mut().world.fixed_rate = 300.;
    assert!(
        web_copy(&p, None)
            .unwrap_err()
            .contains("10 to 240 fixed steps")
    );
    let mut p = starter();
    p.active_scene_mut().world.fixed_rate = 30.;
    let out = web_copy(&p, None).unwrap();
    assert_eq!(out["world"]["fixed_rate"], 30.);
    let out = web_copy(&walker(), None).unwrap();
    assert_eq!(out["world"]["navigation"]["links"][0]["to"][1], 1.);
    let mut p = walker();
    p.active_scene_mut().world.navigation.links[0].cost = -1.;
    assert!(
        web_copy(&p, None)
            .unwrap_err()
            .contains("navigation areas and links")
    );
    let mut p = starter();
    let bubble = &mut p.active_scene_mut().world.speech_bubble;
    bubble.background = "#102030".into();
    bubble.font_size = 24.;
    bubble.offset = [10., -30.];
    let out = web_copy(&p, None).unwrap();
    assert_eq!(out["world"]["speech_bubble"]["background"], "#102030");
    assert_eq!(out["world"]["speech_bubble"]["offset"][1], -30.);
    p.active_scene_mut().world.speech_bubble.max_width = 10.;
    assert!(
        web_copy(&p, None)
            .unwrap_err()
            .contains("a width of 40 to 2000")
    );
    p.active_scene_mut().world.speech_bubble.max_width = 260.;
    p.active_scene_mut().world.speech_bubble.font_asset = Some("fonts/round.ttf".into());
    assert!(
        web_copy(&p, None)
            .unwrap_err()
            .contains("custom speech bubble font")
    );
    let mut p = starter();
    p.actors[0].push_strand(Strand::with_instructions(
        0,
        0,
        vec![Instruction::new(InstructionKind::CaptureProbes)],
    ));
    assert!(web_copy(&p, None).unwrap_err().contains("CaptureProbes"));
    // Smoke puffs draw in 2D only.
    let mut p = smoker();
    p.world.mode = Mode::ThreeD;
    assert!(
        web_copy(&p, None)
            .unwrap_err()
            .contains("smoke puffs in 2D")
    );
    // Lightning plays in 2D only, with the built-in thunder.
    let mut p = stormer();
    p.world.mode = Mode::ThreeD;
    assert!(web_copy(&p, None).unwrap_err().contains("lightning in 2D"));
    let mut p = stormer();
    p.world.lightning.thunder_sound = "sounds/boom.ogg".into();
    assert!(web_copy(&p, None).unwrap_err().contains("built-in thunder"));
    // Sprite effects and their dials are named; flips, order and Y-sort pass.
    let mut p = flipper();
    let Some(ActorComponent::Sprite { sprite }) = p.actors[0].components.get_mut("Sprite") else {
        unreachable!()
    };
    sprite.outline_width = 2.;
    sprite.glow = 1.;
    assert!(
        web_copy(&p, None)
            .unwrap_err()
            .contains("sprite's outline, glow")
    );
    let mut p = flipper();
    p.actors[0].strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![Instruction::new(InstructionKind::SetSpriteDial {
                dial: blockloom_core::blocks::SpriteDial::Palette,
                value: Slot::number(2.),
            })],
        )
        .into(),
    );
    assert!(
        web_copy(&p, None)
            .unwrap_err()
            .contains("Palette sprite dial")
    );

    let mut p = starter();
    p.systems = vec![blockloom_core::systems::GameSystem::new(
        "waves",
        "assets/scripts/systems/waves.rs",
    )];
    // Systems build from the project folder, like scripts.
    let refused = web_copy(&p, None).unwrap_err();
    assert!(
        refused.contains("Save the project before exporting its scripts"),
        "{refused}"
    );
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

// Requires the sibling website checkout and its generated Loom image codec.
#[test]
#[ignore = "run with --ignored after building Loom"]
fn loom_source_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new("node")
        .arg("tests/loom_export.mjs")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut playable = starter();
    playable.actors[0].push_strand(Strand::with_instructions(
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
        web_copy(&shaker(), None).unwrap(),
        web_copy(&stepper(), None).unwrap(),
        web_copy(&walker(), None).unwrap(),
        web_copy(&tweener(), None).unwrap(),
        web_copy(&weatherman(), None).unwrap(),
        web_copy(&prober(), None).unwrap(),
        web_copy(&clocker(), None).unwrap(),
        web_copy(&rebinder(), None).unwrap(),
        web_copy(&flipper(), None).unwrap(),
        web_copy(&layers(), None).unwrap(),
        web_copy(&trailer(), None).unwrap(),
        web_copy(&smoker(), None).unwrap(),
        web_copy(&stormer(), None).unwrap(),
        web_copy(&rainer(), None).unwrap(),
        web_copy(&brazier(), None).unwrap(),
        web_copy(&sheet(dir.path()), Some(dir.path())).unwrap(),
        web_copy(&room_chirper(dir.path()), Some(dir.path())).unwrap(),
        twin_pumps(dir.path()),
        web_copy(&saver(), None).unwrap(),
        web_copy(&gazer(), None).unwrap(),
        web_copy(&jumper(), None).unwrap(),
        web_copy(&runner(), None).unwrap(),
        web_copy(&digger(), None).unwrap(),
        web_copy(&cloner(), None).unwrap(),
        web_copy(&playground(Mode::ThreeD), None).unwrap(),
        web_copy(&playground(Mode::TwoD), None).unwrap(),
        web_copy(&cloudy(dir.path()), Some(dir.path())).unwrap(),
        web_copy(&follower(), None).unwrap(),
    ];
    let mut cases = cases.to_vec();
    if builds_web_scripts() {
        cases.push(web_copy(&scripter(dir.path()), Some(dir.path())).unwrap());
        cases.push(web_copy(&ruler(dir.path()), Some(dir.path())).unwrap());
    }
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
        project.actors[i % 2].push_strand(Strand::with_instructions(
            0,
            0,
            vec![Instruction::new(InstructionKind::WhenStarted)],
        ));
    }
    web_copy(&project, None).unwrap();
    project.actors[1].push_strand(Strand::with_instructions(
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
fn gait_sounds_need_the_full_player() {
    use blockloom_core::{animation::GaitSound, physics::sample};
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join(sample::FIGURE);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, blockloom_core::human::GLB).unwrap();
    let mut p = sample::build("third-person", "Runner", Mode::ThreeD).unwrap();
    let actor = p
        .actors
        .iter_mut()
        .find(|a| a.components.animation().is_some())
        .unwrap();
    let mut animation = actor.components.animation().unwrap().clone();
    let space = animation
        .states
        .iter_mut()
        .find_map(|s| s.blend.as_mut())
        .unwrap();
    space.gait_sounds.push(GaitSound {
        id: "left".into(),
        phase: 0.,
        sound: "assets/boot.wav".into(),
    });
    actor
        .components
        .insert(ActorComponent::Animation { animation });
    let error = web_copy(&p, Some(root.path())).unwrap_err();
    assert!(error.contains("stride-based footsteps"), "{error}");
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

/// A copy has no hands or eyes to move: it leaves their names out, and turns
/// a body part a ragdoll names into the model's own bone.
#[test]
fn a_copy_spells_out_body_parts_and_refuses_what_hands_do() {
    use blockloom_core::physics::sample;
    let root = tempfile::tempdir().unwrap();
    for (path, bytes) in sample::files("third-person") {
        fs::create_dir_all(root.path().join(&path).parent().unwrap()).unwrap();
        fs::write(root.path().join(path), bytes).unwrap();
    }
    let mut p = sample::build("third-person", "Runner", Mode::ThreeD).unwrap();
    let plain = web_copy(&p, Some(root.path())).unwrap();
    let player = p.actors.iter_mut().find(|a| a.name == "Player").unwrap();
    let mut animation = player.components.animation().cloned().unwrap();
    let ik = animation.ik.as_mut().unwrap();
    blockloom_core::skeleton::Skeleton::read(blockloom_core::human::GLB)
        .unwrap()
        .name_parts(ik);
    assert_eq!(ik.right_hand, "RightHand");
    let ragdoll = animation.ragdoll.as_mut().unwrap();
    let mut arms = 0;
    for bone in &mut ragdoll.bones {
        if let Some(side) = bone
            .strip_suffix("Arm")
            .filter(|side| !side.contains("Fore"))
        {
            *bone = format!("{} arm", side.to_lowercase());
            arms += 1;
        }
    }
    assert_eq!(arms, 2, "{:?}", ragdoll.bones);
    player
        .components
        .insert(ActorComponent::Animation { animation });
    assert_eq!(web_copy(&p, Some(root.path())).unwrap(), plain);
    let player = p.actors.iter_mut().find(|a| a.name == "Player").unwrap();
    let hold = InstructionKind::Verb {
        verb: "hold_onto".into(),
        args: vec![Slot::text("Boulder"), Slot::text("right hand")],
    };
    player.graph.push_strand(Strand::with_instructions(
        960,
        0,
        vec![
            Instruction::new(InstructionKind::WhenStarted),
            Instruction::new(hold),
        ],
    ));
    let refused = web_copy(&p, Some(root.path())).unwrap_err();
    assert!(refused.contains("hold_onto"), "{refused}");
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
/// Three triangles in one mesh: two with their own PNG base color, one untextured.
fn textured_glb() -> Vec<u8> {
    textured_glb_with(|_| {})
}
fn textured_glb_with(edit: impl FnOnce(&mut Value)) -> Vec<u8> {
    let png = |rgb: [u8; 3], size: u32| {
        let mut out = std::io::Cursor::new(vec![]);
        image::RgbaImage::from_pixel(size, size, image::Rgba([rgb[0], rgb[1], rgb[2], 255]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    };
    let mut bin = vec![];
    for k in 0..3 {
        for p in [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]] {
            for v in p {
                bin.extend((v + k as f32).to_le_bytes());
            }
        }
    }
    for _ in 0..3 {
        for uv in [[0f32, 0.], [2., 0.], [0., 2.]] {
            for v in uv {
                bin.extend(v.to_le_bytes());
            }
        }
    }
    let red = png([255, 0, 0], 64);
    let blue = png([0, 0, 255], 32);
    let red_at = bin.len();
    bin.extend(&red);
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let blue_at = bin.len();
    bin.extend(&blue);
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let position = |k: usize| {
        let k = k as f32;
        serde_json::json!({"bufferView":0,"byteOffset":(k as usize)*36,"componentType":5126,"count":3,"type":"VEC3","min":[k,k,k],"max":[k+1.,k+1.,k]})
    };
    let uv = |k: usize| serde_json::json!({"bufferView":1,"byteOffset":k*24,"componentType":5126,"count":3,"type":"VEC2"});
    let prim = |k: usize, material: usize| serde_json::json!({"attributes":{"POSITION":k,"TEXCOORD_0":3+k},"material":material});
    let doc = serde_json::json!({
        "asset":{"version":"2.0"},
        "scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
        "meshes":[{"primitives":[prim(0,0),prim(1,1),prim(2,2)]}],
        "materials":[
            {"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}},
            {"pbrMetallicRoughness":{"baseColorTexture":{"index":1}}},
            {"pbrMetallicRoughness":{}}
        ],
        "textures":[{"source":0},{"source":1}],
        "images":[{"bufferView":2,"mimeType":"image/png"},{"bufferView":3,"mimeType":"image/png"}],
        "accessors":[position(0),position(1),position(2),uv(0),uv(1),uv(2)],
        "bufferViews":[
            {"buffer":0,"byteOffset":0,"byteLength":108},
            {"buffer":0,"byteOffset":108,"byteLength":72},
            {"buffer":0,"byteOffset":red_at,"byteLength":red.len()},
            {"buffer":0,"byteOffset":blue_at,"byteLength":blue.len()}
        ],
        "buffers":[{"byteLength":bin.len()}]
    });
    let mut doc = doc;
    edit(&mut doc);
    let mut json = serde_json::to_vec(&doc).unwrap();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let mut glb = vec![];
    glb.extend(b"glTF");
    glb.extend(2u32.to_le_bytes());
    glb.extend(((12 + 8 + json.len() + 8 + bin.len()) as u32).to_le_bytes());
    glb.extend((json.len() as u32).to_le_bytes());
    glb.extend(b"JSON");
    glb.extend(json);
    glb.extend((bin.len() as u32).to_le_bytes());
    glb.extend(b"BIN\0");
    glb.extend(bin);
    glb
}

fn unhex(chunks: &Value) -> Vec<u8> {
    let text: String = chunks
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn keeps_several_model_textures_as_layers() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("assets/models")).unwrap();
    let path = "assets/models/fort.glb";
    fs::write(dir.path().join(path), textured_glb()).unwrap();
    let mut p = Project::starter("Fort", Mode::ThreeD);
    p.actors[0].components.set_visual(Visual::Model {
        path: path.into(),
        tint: "#FFFFFF".into(),
        scale: [1.; 3],
        animation: String::new(),
    });
    let out = web_copy(&p, Some(dir.path())).unwrap();
    let meshes = out["plugin_resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["type_id"] == "Meshes")
        .unwrap();
    let texture = &meshes["payload"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()["texture"];
    // The untextured part reads a white first layer; each part keeps its own texture.
    assert_eq!(unhex(&texture["layer"]), [1, 1, 1, 2, 2, 2, 0, 0, 0]);
    let (w, h) = (
        texture["width"].as_u64().unwrap(),
        texture["height"].as_u64().unwrap(),
    );
    assert_eq!((w, h), (64, 64));
    let pixels = unhex(&texture["pixels"]);
    let layer = (w * h * 4) as usize;
    assert_eq!(pixels.len(), 3 * layer);
    assert_eq!(pixels[..4], [255; 4]);
    assert_eq!(pixels[layer..layer + 4], [255, 0, 0, 255]);
    assert_eq!(pixels[2 * layer..2 * layer + 4], [0, 0, 255, 255]);
    // Tiling coordinates survive: 2.0 stays 2.0 (4094 in 1/2047 steps).
    let uv = unhex(&texture["uv"]);
    assert_eq!(i16::from_le_bytes([uv[4], uv[5]]), 4094);
}

fn export_model(path: &str, bytes: &[u8]) -> Result<Value, String> {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("assets/models")).unwrap();
    fs::write(dir.path().join(path), bytes).unwrap();
    let mut p = Project::starter("Model", Mode::ThreeD);
    p.actors[0].components.set_visual(Visual::Model {
        path: path.into(),
        tint: "#FFFFFF".into(),
        scale: [1.; 3],
        animation: String::new(),
    });
    web_copy(&p, Some(dir.path()))
}

#[test]
fn rejected_models_name_their_reason() {
    let glb = "assets/models/boss.glb";
    let error = |bytes: &[u8]| export_model(glb, bytes).unwrap_err();
    assert!(error(b"{\"asset\":{\"version\":\"2.0\"}}").contains("not a .gltf"));
    let draco = textured_glb_with(|doc| {
        doc["extensionsRequired"] = serde_json::json!(["KHR_draco_mesh_compression"]);
    });
    let message = error(&draco);
    assert!(
        message.contains("Model assets/models/boss.glb: "),
        "{message}"
    );
    assert!(message.contains("Draco"), "{message}");
    let quantized = textured_glb_with(|doc| {
        doc["extensionsRequired"] = serde_json::json!(["KHR_mesh_quantization"]);
    });
    assert!(error(&quantized).contains("quantization"));
    let mut obj = String::new();
    for i in 0..16001 {
        obj += &format!("v {i} 0 0\n");
    }
    obj += "f 1 2 3\n";
    let message = export_model("assets/models/boss.obj", obj.as_bytes()).unwrap_err();
    assert!(message.contains("16,001"), "{message}");
    let message = export_model("assets/models/boss.obj", b"v 0 0 0\nv 1 0 0\nf 1 2 x").unwrap_err();
    assert!(message.contains("line 3"), "{message}");
}

#[test]
fn spec_gloss_models_keep_their_diffuse_texture() {
    let glb = textured_glb_with(|doc| {
        doc["materials"][0] = serde_json::json!({"extensions":{"KHR_materials_pbrSpecularGlossiness":{"diffuseTexture":{"index":1},"glossinessFactor":0.25}}});
        doc["extensionsUsed"] = serde_json::json!(["KHR_materials_pbrSpecularGlossiness"]);
        doc["extensionsRequired"] = serde_json::json!(["KHR_materials_pbrSpecularGlossiness"]);
    });
    let out = export_model("assets/models/boss.glb", &glb).unwrap();
    let meshes = out["plugin_resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["type_id"] == "Meshes")
        .unwrap();
    let model = meshes["payload"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(
        unhex(&model["texture"]["layer"]),
        [1, 1, 1, 1, 1, 1, 0, 0, 0]
    );
    assert_eq!(model["texture"]["width"], 32);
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

/// The physics playground sample: rigidbodies, colliders, joints and
/// constraints. Its 2D follow camera stays desktop only for now.
fn playground(mode: Mode) -> Project {
    let mut p =
        blockloom_core::physics::sample::build("physics-playground", "Playground", mode).unwrap();
    if mode == Mode::TwoD {
        for actor in &mut p.actors {
            actor.components.remove("Camera");
            actor.components.remove("PlayerCamera");
        }
    }
    p
}

/// A 2D actor the camera follows, at x 900 with a 50 unit lift, in a view
/// 450 units tall that stays within 1000 of the origin.
fn follower() -> Project {
    let mut p = starter();
    let actor = &mut p.actors[0];
    actor.name = "Follower".into();
    actor.components.placement_mut().position[0] = 900.;
    actor.components.insert(ActorComponent::Camera {
        camera: blockloom_core::components::CameraAttach {
            offset: [0., 50., 0.],
            ..Default::default()
        },
    });
    let rules = &mut p.active_scene_mut().world.camera2d;
    rules.zoom_height = 450.;
    rules.bounds = Some(blockloom_core::camera2d::Bounds {
        min: [-1000., -1000.],
        max: [1000., 1000.],
    });
    p
}

#[test]
fn keeps_2d_camera_rules() {
    let p = follower();
    let doc = web_copy(&p, None).unwrap();
    let world = &doc["scenes"][0]["world"];
    assert_eq!(world["camera2d"]["zoom_height"], 450.);
    assert_eq!(world["camera2d"]["bounds"]["max"][0], 1000.);
    assert!(
        doc["scenes"][0]["actors"][0]["components"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["component"] == "Camera")
    );
    let mut turned = follower();
    turned.active_scene_mut().world.camera2d.rotation = 15.;
    let error = web_copy(&turned, None).unwrap_err();
    assert!(error.contains("rotation to 0"), "{error}");
}

/// A 2D camera actor whose start script zooms to 2 pixels a unit, shakes
/// the view and holds a quarter second of hitstop, then keeps saying the
/// camera zoom, whether it shakes, whether it is at its bounds and the timer.
fn shaker() -> Project {
    use blockloom_core::blocks::Look2dDial;
    let mut p = starter();
    let actor = &mut p.actors[0];
    actor.name = "Shaker".into();
    actor.components.insert(ActorComponent::Camera {
        camera: Default::default(),
    });
    let op = |name: &str| Slot::op(Op::from_name(name), vec![]);
    let join = |a: Slot, b: Slot| {
        Slot::op(
            Op::from_name("Join"),
            vec![a, Slot::op(Op::from_name("Join"), vec![Slot::text(" "), b])],
        )
    };
    let shown = join(
        join(
            join(op("CameraZoom"), op("IsScreenShaking")),
            op("CameraAtBounds"),
        ),
        op("Timer"),
    );
    let look = |dial, value: &str| {
        Instruction::new(InstructionKind::SetLook2d {
            dial,
            value: Slot::text(value),
        })
    };
    actor.strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                look(Look2dDial::Zoom, "2"),
                look(Look2dDial::Shake, "1"),
                look(Look2dDial::Hitstop, "0.25"),
                Instruction::new(InstructionKind::Forever {
                    body: vec![Instruction::new(InstructionKind::Say { text: shown })].into(),
                }),
            ],
        )
        .into(),
    );
    p
}

/// A top-down 2D floor with a wall between the walker and where it heads,
/// so only the navmesh's way round reaches it. Every solid is a trigger, so
/// physics never pushes the walker off its route.
fn walker() -> Project {
    use blockloom_core::scene::BodyKind;
    let mut p = starter();
    let mut floor = p.actors[1].clone();
    let solid = |a: &mut blockloom_core::project::Actor, at: [f32; 3], size: [f32; 2]| {
        a.components.placement_mut().position = at;
        let mut look = a.visual().cloned().unwrap();
        if let Visual::Rect { size: s, .. } = &mut look {
            *s = size;
        }
        a.components.set_visual(look);
        let mut body = a.physics();
        body.body = BodyKind::Static;
        body.trigger = true;
        a.components.set_physics(body);
    };
    solid(&mut floor, [0., 0., 0.], [1000., 1000.]);
    let mut wall = floor.clone();
    wall.id = "00000000000000000000000000000005".into();
    wall.name = "Wall".into();
    solid(&mut wall, [0., 0., 0.], [40., 400.]);
    p.actors[1] = floor;
    p.actors.push(wall);
    let walker = &mut p.actors[0];
    walker.name = "Walker".into();
    walker.components.placement_mut().position = [-300., 0., 0.];
    let mut body = walker.physics();
    body.body = BodyKind::Kinematic;
    walker.components.set_physics(body);
    walker.strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::Forever {
                    body: vec![Instruction::new(InstructionKind::NavigateTo {
                        x: Slot::number(300.),
                        y: Slot::number(0.),
                        z: Slot::number(0.),
                        speed: Slot::number(600.),
                    })]
                    .into(),
                }),
            ],
        )
        .into(),
    );
    p.active_scene_mut()
        .world
        .navigation
        .links
        .push(blockloom_core::nav::NavLink {
            from: [400., 400.],
            to: [410., 1.],
            bidirectional: false,
            cost: 1.,
            layers: 0,
        });
    p
}

/// An actor that doubles in size, turns a quarter and fades to black over
/// half a second, saying whether it is still tweening.
fn tweener() -> Project {
    use blockloom_core::{
        animation::TweenEasing,
        scene::{Axis, BodyKind},
    };
    let mut p = starter();
    let actor = &mut p.actors[0];
    actor.name = "Tweener".into();
    let mut body = actor.physics();
    body.body = BodyKind::Kinematic;
    actor.components.set_physics(body);
    // Each tween block waits for its tween, so each runs in its own strand.
    let started = |tween| {
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(tween),
            ],
        )
    };
    actor.strands.extend(
        [
            started(InstructionKind::TweenScale {
                factor: Slot::number(2.),
                seconds: Slot::number(0.5),
                easing: TweenEasing::Linear,
            }),
            started(InstructionKind::TweenRotation {
                axis: Axis::Z,
                degrees: Slot::number(90.),
                seconds: Slot::number(0.5),
                easing: TweenEasing::Linear,
            }),
            started(InstructionKind::TweenColor {
                color: Slot::text("#000000"),
                seconds: Slot::number(0.5),
                easing: TweenEasing::Linear,
            }),
            started(InstructionKind::Forever {
                body: vec![Instruction::new(InstructionKind::Say {
                    text: Slot::op(Op::from_name("IsTweening"), vec![]),
                })]
                .into(),
            }),
        ]
        .map(std::sync::Arc::new),
    );
    p
}

/// A 3D actor that brightens the camera, thickens the fog, raises the wind
/// and halves time, saying the timer; the h key holds the world still.
fn weatherman() -> Project {
    use blockloom_core::{components::LightSpec, project::Actor, wind::WindProperty};
    let mut p = Project::starter("Weather", Mode::ThreeD);
    let actor = &mut p.actors[0];
    actor.name = "Weatherman".into();
    actor.strands.extend(
        [
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenStarted),
                    Instruction::new(InstructionKind::SetExposure {
                        ev: Slot::number(3.),
                    }),
                    Instruction::new(InstructionKind::SetFogDensity {
                        density: Slot::number(0.05),
                    }),
                    Instruction::new(InstructionKind::SetWind {
                        property: WindProperty::Speed,
                        value: Slot::number(12.),
                    }),
                    Instruction::new(InstructionKind::SetTimeScale {
                        scale: Slot::number(0.5),
                    }),
                    Instruction::new(InstructionKind::Forever {
                        body: vec![Instruction::new(InstructionKind::Say {
                            text: Slot::op(Op::from_name("Timer"), vec![]),
                        })]
                        .into(),
                    }),
                ],
            ),
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenKeyPressed { key: "h".into() }),
                    Instruction::new(InstructionKind::Hitstop {
                        frames: Slot::number(30.),
                    }),
                ],
            ),
            // Bars come in, the screen washes white and the camera kicks.
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenStarted),
                    Instruction::new(InstructionKind::SetLetterbox {
                        on: Slot::number(1.),
                    }),
                    Instruction::new(InstructionKind::FadeScreen {
                        color: Slot::text("White"),
                    }),
                    Instruction::new(InstructionKind::CameraShake {
                        amount: Slot::number(1.),
                    }),
                ],
            ),
        ]
        .map(std::sync::Arc::new),
    );
    // A lamp that turns its shadows on and brightens.
    let mut lamp = Actor::blank("Lamp", Mode::ThreeD);
    lamp.components.insert(ActorComponent::Light {
        light: LightSpec::default(),
    });
    lamp.strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::SetLightShadows { enabled: true }),
                Instruction::new(InstructionKind::SetLightIntensity {
                    intensity: Slot::number(1234.),
                }),
            ],
        )
        .into(),
    );
    p.actors.push(lamp);
    p
}

/// A 2D actor that casts a ray at a wall to its right and reads the hit,
/// beside a box spun by a torque.
fn prober() -> Project {
    use blockloom_core::{
        physics::{
            ForceMode,
            query::{RayHits, TriggerPolicy},
        },
        scene::BodyKind,
    };
    let mut p = starter();
    let solid = |a: &mut blockloom_core::project::Actor,
                 id: &str,
                 name: &str,
                 at: [f32; 3],
                 size: [f32; 2],
                 kind: BodyKind| {
        a.id = id.into();
        a.name = name.into();
        a.strands.clear();
        a.components.placement_mut().position = at;
        let mut look = a.visual().cloned().unwrap();
        if let Visual::Rect { size: s, .. } = &mut look {
            *s = size;
        }
        a.components.set_visual(look);
        let mut body = a.physics();
        body.body = kind;
        a.components.set_physics(body);
    };
    let mut wall = p.actors[1].clone();
    solid(
        &mut wall,
        "00000000000000000000000000000006",
        "Wall",
        [300., 300., 0.],
        [40., 400.],
        BodyKind::Static,
    );
    let mut spinner = p.actors[1].clone();
    solid(
        &mut spinner,
        "00000000000000000000000000000007",
        "Spinner",
        [-300., 300., 0.],
        [40., 40.],
        BodyKind::Dynamic,
    );
    spinner.strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::AddTorque {
                    mode: ForceMode::VelocityChange,
                    x: Slot::number(0.),
                    y: Slot::number(0.),
                    z: Slot::number(3.),
                }),
            ],
        )
        .into(),
    );
    p.actors.extend([wall, spinner]);
    let prober = &mut p.actors[0];
    prober.name = "Prober".into();
    prober.components.placement_mut().position = [0., 300., 0.];
    let mut body = prober.physics();
    body.body = BodyKind::Kinematic;
    prober.components.set_physics(body);
    let op = |name: &str, args: Vec<Slot>| Slot::op(Op::from_name(name), args);
    let join = |parts: Vec<Slot>| {
        parts
            .into_iter()
            .reduce(|a, b| op("Join", vec![a, op("Join", vec![Slot::text(" "), b])]))
            .unwrap()
    };
    let segment = || [0., 300., 0., 600., 300., 0.].map(Slot::number).to_vec();
    prober.strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::Forever {
                    body: vec![
                        Instruction::new(InstructionKind::CastRay {
                            hits: RayHits::Nearest,
                            triggers: TriggerPolicy::UseGlobal,
                            from_x: Slot::number(0.),
                            from_y: Slot::number(300.),
                            from_z: Slot::number(0.),
                            to_x: Slot::number(600.),
                            to_y: Slot::number(300.),
                            to_z: Slot::number(0.),
                        }),
                        Instruction::new(InstructionKind::Say {
                            text: join(vec![
                                op("QueryText", vec![Slot::number(1.), Slot::text("actor")]),
                                op(
                                    "QueryNumber",
                                    vec![Slot::number(1.), Slot::text("distance")],
                                ),
                                op("RayHit", segment()),
                                op("RayDistance", segment()),
                                op(
                                    "AngularVelocity",
                                    vec![Slot::text("Spinner"), Slot::text("Z")],
                                ),
                            ]),
                        }),
                    ]
                    .into(),
                }),
            ],
        )
        .into(),
    );
    p
}

/// A 2D actor that sets the clock to 10 PM and clones itself, saying the
/// time, whether it is night, whether it is a clone, what it made, the
/// touch count and its parent.
fn clocker() -> Project {
    let mut p = starter();
    let actor = &mut p.actors[0];
    actor.name = "Clocker".into();
    let op = |name: &str, args: Vec<Slot>| Slot::op(Op::from_name(name), args);
    let join = |parts: Vec<Slot>| {
        parts
            .into_iter()
            .reduce(|a, b| op("Join", vec![a, op("Join", vec![Slot::text(" "), b])]))
            .unwrap()
    };
    actor.strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::SetTimeOfDay {
                    time: Slot::number(22.),
                }),
                Instruction::new(InstructionKind::CreateClone { of: String::new() }),
                Instruction::new(InstructionKind::Forever {
                    body: vec![Instruction::new(InstructionKind::Say {
                        text: join(vec![
                            op("TimeOfDay", vec![]),
                            op("IsNight", vec![]),
                            op("IsClone", vec![]),
                            op("NewActor", vec![]),
                            op("TouchCount", vec![]),
                            op("Join", vec![Slot::text("parent:"), op("MyParent", vec![])]),
                        ]),
                    })]
                    .into(),
                }),
            ],
        )
        .into(),
    );
    p
}

/// A world stepped 30 times a second whose actor counts its steps.
fn stepper() -> Project {
    let mut p = starter();
    p.active_scene_mut().world.fixed_rate = 30.;
    p.actors[0].name = "Stepper".into();
    p.actors[0].graph.create_variable("steps").unwrap();
    p.actors[0].strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::Forever {
                    body: vec![
                        Instruction::new(InstructionKind::ChangeVariable {
                            name: "steps".into(),
                            value: Slot::number(1.),
                        }),
                        Instruction::new(InstructionKind::Say {
                            text: Slot::Var {
                                name: "steps".into(),
                            },
                        }),
                    ]
                    .into(),
                }),
            ],
        )
        .into(),
    );
    p
}

#[test]
fn keeps_2d_camera_look_dials() {
    use blockloom_core::blocks::Look2dDial;
    web_copy(&shaker(), None).unwrap();
    for (dial, wanted) in [
        (Look2dDial::Rotation, "cannot turn the 2D view"),
        (Look2dDial::Pixelation, "Pixelation 2D look dial"),
        (Look2dDial::Flash, "Flash 2D look dial"),
    ] {
        let mut p = shaker();
        p.actors[0].strands.push(
            Strand::with_instructions(
                0,
                400,
                vec![
                    Instruction::new(InstructionKind::WhenStarted),
                    Instruction::new(InstructionKind::SetLook2d {
                        dial,
                        value: Slot::text("1"),
                    }),
                ],
            )
            .into(),
        );
        let error = web_copy(&p, None).unwrap_err();
        assert!(error.contains(wanted), "{error}");
    }
}

/// Authored cloud weather and two cloud layers, one painted from an image.
fn cloudy(root: &Path) -> Project {
    use blockloom_core::{cloud_layers::CloudLayer, clouds::CloudQuality};
    let path = "assets/clouds.png";
    fs::create_dir_all(root.join("assets")).unwrap();
    image::GrayImage::from_fn(64, 64, |x, y| image::Luma([((x ^ y) * 4) as u8]))
        .save(root.join(path))
        .unwrap();
    let mut p = Project::starter("Cloudy", Mode::ThreeD);
    p.actors[0].name = "Cloudy".into();
    let world = &mut p.active_scene_mut().world;
    world.clouds.enabled = true;
    world.clouds.coverage = 0.7;
    world.clouds.top = 5000.;
    world.clouds.quality = CloudQuality::Medium;
    world.cloud_layers = vec![
        CloudLayer {
            name: "Painted".into(),
            coverage_texture: path.into(),
            altitude: 2500.,
            ..CloudLayer::default()
        },
        CloudLayer {
            name: "Noise".into(),
            seed: 7,
            ..CloudLayer::default()
        },
    ];
    p
}

#[test]
fn keeps_cloud_weather_and_layers() {
    let dir = tempfile::tempdir().unwrap();
    let p = cloudy(dir.path());
    let out = web_copy(&p, Some(dir.path())).unwrap();
    let world = &out["world"];
    assert_eq!(world["clouds"]["enabled"], true);
    assert_eq!(world["clouds"]["quality"], "Medium");
    assert_eq!(world["clouds"]["top"], 5000.0);
    let layers = world["cloud_layers"].as_array().unwrap();
    assert_eq!(layers.len(), 2);
    let id = layers[0]["coverage_texture"].as_str().unwrap();
    assert!(id.starts_with("image-"), "{id}");
    assert!(out["plugin_resources"][0]["payload"][id]["pixels"].is_array());
    assert_eq!(layers[1]["coverage_texture"], "");
    assert!(!out.to_string().contains("assets/clouds.png"));

    // Custom noise volumes and a fifth layer are named.
    let mut volume = p.clone();
    volume.active_scene_mut().world.clouds.shape_volume = "assets/shape.vol".into();
    let error = web_copy(&volume, Some(dir.path())).unwrap_err();
    assert!(error.contains("clear clouds shape_volume"), "{error}");
    let mut many = p.clone();
    let layer = many.active_scene_mut().world.cloud_layers[1].clone();
    many.active_scene_mut().world.cloud_layers = vec![layer; 5];
    let error = web_copy(&many, Some(dir.path())).unwrap_err();
    assert!(error.contains("up to 4 cloud layers"), "{error}");
}

#[test]
fn drops_bodies_set_to_none() {
    let mut p = starter();
    let mut physics = p.actors[0].components.physics();
    physics.body = blockloom_core::scene::BodyKind::None;
    p.actors[0].components.set_physics(physics);
    let out = web_copy(&p, None).unwrap();
    let parts = out["actors"][0]["components"].as_array().unwrap();
    assert!(!parts.iter().any(|c| c["component"] == "Body"));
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
    world.post.grading.temperature = 0.3;
    world.post.grading.lift = [0.05, 0., -0.05];
    world.post.grading.gain = [1.2, 1., 1.];
    world.post.tone.toe = 0.4;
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
    let post = &out["world"]["post"];
    assert_eq!(post["grading"]["lift"][2], -0.05);
    assert_eq!(post["tone"]["toe"], 0.4);
    let mut grey = lit();
    grey.active_scene_mut().world.post.grading.gamma = [1., 1., 0.];
    let err = web_copy(&grey, None).unwrap_err();
    assert!(err.contains("post.grading.gamma.2"), "{err}");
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
    // The page holds the pointer for the look camera. P pauses; Escape, the
    // pause key, still runs while paused and resumes and frees the pointer.
    let locked = || Slot::op(Op::from_name("MouseLocked"), vec![]);
    let key = |key: &str, then: Vec<InstructionKind>| {
        let mut body = vec![Instruction::new(InstructionKind::WhenKeyPressed {
            key: key.into(),
        })];
        body.extend(then.into_iter().map(Instruction::new));
        Strand::with_instructions(0, 0, body)
    };
    p.actors[0].strands.extend(
        [
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenStarted),
                    Instruction::new(InstructionKind::Forever {
                        body: vec![Instruction::new(InstructionKind::Say { text: locked() })]
                            .into(),
                    }),
                ],
            ),
            key("p", vec![InstructionKind::PauseGame]),
            key(
                "escape",
                vec![
                    InstructionKind::ResumeGame,
                    InstructionKind::SetMouseLocked { locked: false },
                ],
            ),
        ]
        .map(std::sync::Arc::new),
    );
    p
}

/// A first-person look rig that says its mouse delta, right stick, gamepad
/// state and camera heading. Start narrows the lens and tilts the view up.
fn gazer() -> Project {
    use blockloom_core::components::{CameraAttach, CameraView};
    use blockloom_core::player_camera::PlayerCameraSpec;
    let mut p = Project::starter("Gazer", Mode::ThreeD);
    p.actors[0].name = "Gazer".into();
    p.actors[0].components.insert(ActorComponent::Camera {
        camera: CameraAttach {
            view: CameraView::FirstPerson,
            ..CameraAttach::default()
        },
    });
    p.actors[0].components.insert(ActorComponent::PlayerCamera {
        player_camera: PlayerCameraSpec {
            sensitivity: 0.2,
            ..PlayerCameraSpec::default()
        },
    });
    let op = |name: &str, args: Vec<Slot>| Slot::op(Op::from_name(name), args);
    let parts = [
        op("MouseDeltaX", vec![]),
        op("GamepadAxis", vec![Slot::text("rightstickx")]),
        op("GamepadButtonDown", vec![Slot::text("south")]),
        op("GamepadConnected", vec![]),
        op("CameraDirection", vec![Slot::text("x")]),
        op("CameraDirection", vec![Slot::text("y")]),
        op("CameraDirection", vec![Slot::text("z")]),
    ];
    let shown = parts
        .into_iter()
        .reduce(|a, b| op("Join", vec![a, op("Join", vec![Slot::text(" "), b])]))
        .unwrap();
    p.actors[0].strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::SetCameraFov {
                    fov: Slot::number(70.),
                }),
                Instruction::new(InstructionKind::SetCameraPitch {
                    degrees: Slot::number(10.),
                }),
                Instruction::new(InstructionKind::Forever {
                    body: vec![Instruction::new(InstructionKind::Say { text: shown })].into(),
                }),
            ],
        )
        .into(),
    );
    p
}

/// A Y-sorted sprite that flips, moves up three orders, pops and floats a
/// -5 when it starts.
fn flipper() -> Project {
    use blockloom_core::{blocks::SpriteDial, sprite2d::SpriteSpec};
    let mut p = starter();
    let actor = &mut p.actors[0];
    actor.name = "Flipper".into();
    actor.components.insert(ActorComponent::Sprite {
        sprite: SpriteSpec {
            y_sort: true,
            ..Default::default()
        },
    });
    actor.strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::SetSpriteDial {
                    dial: SpriteDial::FlipX,
                    value: Slot::number(1.),
                }),
                Instruction::new(InstructionKind::SetSpriteDial {
                    dial: SpriteDial::Order,
                    value: Slot::number(3.4),
                }),
                Instruction::new(InstructionKind::SetSpriteDial {
                    dial: SpriteDial::Pop,
                    value: Slot::number(0.3),
                }),
                Instruction::new(InstructionKind::SetSpriteDial {
                    dial: SpriteDial::FloatNumber,
                    value: Slot::number(-5.),
                }),
            ],
        )
        .into(),
    );
    p
}

/// A wrapped parallax layer that slows its own x scroll and names a layer
/// that isn't there.
fn layers() -> Project {
    use blockloom_core::tilemap::{ParallaxAxis, ParallaxSpec};
    let mut p = starter();
    let actor = &mut p.actors[0];
    actor.name = "Layers".into();
    actor.components.insert(ActorComponent::Parallax {
        parallax: ParallaxSpec {
            scroll: [0.5, 0.5],
            wrap: [true, false],
            dim: 0.5,
        },
    });
    actor.strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::SetParallax {
                    layer: Slot::text("myself"),
                    axis: ParallaxAxis::X,
                    value: Slot::number(0.25),
                }),
                Instruction::new(InstructionKind::SetParallax {
                    layer: Slot::text("Ghost"),
                    axis: ParallaxAxis::Both,
                    value: Slot::number(1.),
                }),
            ],
        )
        .into(),
    );
    p
}

/// A trailed actor that turns its trail off after half a second.
fn trailer() -> Project {
    use blockloom_core::material::TrailSpec;
    let mut p = starter();
    let actor = &mut p.actors[0];
    actor.name = "Trailer".into();
    actor.components.insert(ActorComponent::Trail {
        trail: TrailSpec {
            interval: 0.05,
            life: 0.4,
            color: "#FF8800".into(),
        },
    });
    actor.strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::Wait {
                    duration: Slot::number(0.5),
                }),
                Instruction::new(InstructionKind::SetTrailEnabled { enabled: false }),
            ],
        )
        .into(),
    );
    p
}

/// Puffs smoke two units across above (10, 20), then a puff with no
/// radius, which desktop drops.
fn smoker() -> Project {
    let mut p = starter();
    let actor = &mut p.actors[0];
    actor.name = "Smoker".into();
    let puff = |radius: f64| {
        Instruction::new(InstructionKind::PuffSmoke {
            x: Slot::number(10.),
            y: Slot::number(20.),
            z: Slot::number(0.),
            radius: Slot::number(radius),
            strength: Slot::number(1.),
        })
    };
    actor.strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                puff(2.),
                puff(0.),
            ],
        )
        .into(),
    );
    p
}

/// Strikes lightning far off to the right, then two seconds later sets the
/// storm going hard over a seeded region near the camera.
fn stormer() -> Project {
    let mut p = starter();
    p.world.lightning.seed = 7;
    p.world.lightning.region_min = [-400., 0., 0.];
    p.world.lightning.region_max = [400., 300., 0.];
    let actor = &mut p.actors[0];
    actor.name = "Stormer".into();
    actor.strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::StrikeLightning {
                    x: Slot::number(34300.),
                    y: Slot::number(0.),
                    z: Slot::number(0.),
                }),
                Instruction::new(InstructionKind::Wait {
                    duration: Slot::number(2.),
                }),
                Instruction::new(InstructionKind::SetLightningRate {
                    rate: Slot::number(600.),
                }),
            ],
        )
        .into(),
    );
    p
}

/// Blends to a storm, sets snow by block, then blends to an overcast sky
/// and on to a clear one, a second apart.
fn rainer() -> Project {
    use blockloom_core::director::PrecipitationKind;
    let mut p = starter();
    let actor = &mut p.actors[0];
    actor.name = "Rainer".into();
    let blend = |weather: &str| {
        Instruction::new(InstructionKind::BlendWeather {
            weather: Slot::text(weather),
            seconds: Slot::number(0.),
        })
    };
    let wait = || {
        Instruction::new(InstructionKind::Wait {
            duration: Slot::number(1.),
        })
    };
    actor.strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                blend("Storm"),
                Instruction::new(InstructionKind::SetPrecipitation {
                    property: PrecipitationKind::Snow,
                    value: Slot::number(0.5),
                }),
                wait(),
                blend("Overcast"),
                wait(),
                blend("Clear"),
            ],
        )
        .into(),
    );
    p
}

/// Moves Fire from F to G for the run and rumbles the gamepad, then says
/// whether Fire is held.
fn rebinder() -> Project {
    use blockloom_core::input::{InputAction, InputBinding};
    let mut p = starter();
    p.actors[0].name = "Rebinder".into();
    p.settings.input.actions = vec![InputAction::new("Fire", vec![InputBinding::key("f")])];
    p.actors[0].strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::ClearActionBindings {
                    action: Slot::text("Fire"),
                }),
                Instruction::new(InstructionKind::BindAction {
                    action: Slot::text("fire"),
                    binding: Slot::text("g"),
                }),
                Instruction::new(InstructionKind::RumbleGamepad {
                    strength: Slot::number(50.),
                    duration: Slot::number(2.),
                }),
                Instruction::new(InstructionKind::Forever {
                    body: vec![Instruction::new(InstructionKind::Say {
                        text: Slot::op(Op::from_name("ActionDown"), vec![Slot::text("Fire")]),
                    })]
                    .into(),
                }),
            ],
        )
        .into(),
    );
    p
}

/// Counts Jump presses (Space, the south button or a left click) and says
/// the count, whether Jump is held and how far the right trigger is pulled.
fn jumper() -> Project {
    use blockloom_core::input::{InputAction, InputBinding, MouseButton};
    let mut p = starter();
    p.actors[0].name = "Jumper".into();
    p.actors[0].graph.create_variable("jumps").unwrap();
    p.settings.input.actions = vec![
        InputAction::new(
            "Jump",
            vec![
                InputBinding::key("space"),
                InputBinding::GamepadButton {
                    button: "south".into(),
                },
                InputBinding::Mouse {
                    button: MouseButton::Left,
                },
            ],
        ),
        InputAction::new(
            "Throttle",
            vec![InputBinding::GamepadAxis {
                axis: "rightz".into(),
                direction: 0,
            }],
        ),
    ];
    let op = |name: &str, args: Vec<Slot>| Slot::op(Op::from_name(name), args);
    let space = |a: Slot, b: Slot| op("Join", vec![a, op("Join", vec![Slot::text(" "), b])]);
    let shown = space(
        Slot::Var {
            name: "jumps".into(),
        },
        space(
            op("ActionDown", vec![Slot::text("Jump")]),
            op("ActionValue", vec![Slot::text("Throttle")]),
        ),
    );
    p.actors[0].strands.extend(
        [
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenActionPressed {
                        action: "Jump".into(),
                    }),
                    Instruction::new(InstructionKind::ChangeVariable {
                        name: "jumps".into(),
                        value: Slot::number(1.),
                    }),
                ],
            ),
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenStarted),
                    Instruction::new(InstructionKind::Forever {
                        body: vec![Instruction::new(InstructionKind::Say { text: shown })].into(),
                    }),
                ],
            ),
        ]
        .map(std::sync::Arc::new),
    );
    p
}

/// The first-person sample without its pickups. The player says whether
/// its motor stands on the ground, its vertical speed, what a ball at the
/// near wall overlaps and what one high in the air overlaps. J jumps.
fn runner() -> Project {
    use blockloom_core::physics::{
        controller::ControllerProperty,
        motor::{MotorAction, MotorEvent, MotorProperty},
    };
    let mut p =
        blockloom_core::physics::sample::build("first-person", "Runner", Mode::ThreeD).unwrap();
    p.actors.retain(|a| !a.name.starts_with("Orb"));
    let player = p
        .actors
        .iter_mut()
        .find(|a| a.components.character_motor().is_some())
        .unwrap();
    player.name = "Runner".into();
    // A rig that only follows the stance, so the crouch reaches the eye.
    player.components.insert(ActorComponent::PlayerCamera {
        player_camera: blockloom_core::player_camera::PlayerCameraSpec {
            look: false,
            turn_body: false,
            collision: false,
            ..Default::default()
        },
    });
    player.graph.create_variable("hops").unwrap();
    let op = |name: &str, args: Vec<Slot>| Slot::op(Op::from_name(name), args);
    let space = |a: Slot, b: Slot| op("Join", vec![a, op("Join", vec![Slot::text("|"), b])]);
    let ball = |at: [f64; 3], radius: f64| {
        op(
            "CircleHit",
            at.into_iter().chain([radius]).map(Slot::number).collect(),
        )
    };
    let shown = space(
        op("MotorNumber", vec![Slot::text("grounded")]),
        space(
            op("MotorNumber", vec![Slot::text("vertical speed")]),
            space(
                ball([0., 1.5, 11.5], 1.),
                space(
                    ball([0., 50., 0.], 1.),
                    space(
                        Slot::Var {
                            name: "hops".into(),
                        },
                        space(
                            op("MotorNumber", vec![Slot::text("jumps left")]),
                            op(
                                "ControllerNumber",
                                vec![Slot::number(1.), Slot::text("grounded")],
                            ),
                        ),
                    ),
                ),
            ),
        ),
    );
    player.strands.extend(
        [
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenStarted),
                    Instruction::new(InstructionKind::SetMotor {
                        property: MotorProperty::MaxJumps,
                        value: Slot::number(3.),
                    }),
                    Instruction::new(InstructionKind::SetController {
                        property: ControllerProperty::StepOffset,
                        value: Slot::number(0.4),
                    }),
                    Instruction::new(InstructionKind::Forever {
                        body: vec![Instruction::new(InstructionKind::Say { text: shown })].into(),
                    }),
                ],
            ),
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenMotor {
                        event: MotorEvent::Jump,
                    }),
                    Instruction::new(InstructionKind::ChangeVariable {
                        name: "hops".into(),
                        value: Slot::number(1.),
                    }),
                ],
            ),
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenKeyPressed { key: "j".into() }),
                    Instruction::new(InstructionKind::MotorAct {
                        action: MotorAction::Jump,
                        x: Slot::number(0.),
                        y: Slot::number(0.),
                        z: Slot::number(0.),
                    }),
                ],
            ),
        ]
        .map(std::sync::Arc::new),
    );
    p
}

/// Stands on a flat voxel world with no other ground. Says the ground height
/// the plugin reports and whether it is grounded; K sets a stone cell.
fn digger() -> Project {
    use blockloom_plugin_api::record::PluginRecord;
    const VOXEL: &str = "com.blockworked.voxel";
    let mut p =
        blockloom_core::physics::sample::build("first-person", "Digger", Mode::ThreeD).unwrap();
    p.actors
        .retain(|a| a.components.character_motor().is_some());
    p.plugin_resources.push(PluginRecord::new(
        VOXEL,
        "world",
        1,
        serde_json::json!({"preset": "flat", "size": [32, 16, 32]}),
    ));
    let player = &mut p.actors[0];
    player.name = "Digger".into();
    player.components.placement_mut().position = [16., 8., 16.];
    player.components.insert(ActorComponent::Plugin {
        record: PluginRecord::new(VOXEL, "viewer", 1, serde_json::json!({})),
    });
    let op = |name: &str, args: Vec<Slot>| Slot::op(Op::from_name(name), args);
    let read = |block: &str, args: Vec<Slot>| {
        op(
            "PluginRead",
            [Slot::text(VOXEL), Slot::text(block)]
                .into_iter()
                .chain(args)
                .collect(),
        )
    };
    let shown = op(
        "Join",
        vec![
            read("ground_height", vec![Slot::number(16.), Slot::number(16.)]),
            op(
                "Join",
                vec![
                    Slot::text("|"),
                    op(
                        "Join",
                        vec![
                            read(
                                "voxel_at",
                                vec![Slot::number(3.), Slot::number(10.), Slot::number(3.)],
                            ),
                            op(
                                "Join",
                                vec![
                                    Slot::text("|"),
                                    op("MotorNumber", vec![Slot::text("grounded")]),
                                ],
                            ),
                        ],
                    ),
                ],
            ),
        ],
    );
    player.strands.extend(
        [
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenStarted),
                    Instruction::new(InstructionKind::Forever {
                        body: vec![Instruction::new(InstructionKind::Say { text: shown })].into(),
                    }),
                ],
            ),
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenKeyPressed { key: "k".into() }),
                    Instruction::new(InstructionKind::PluginBlock {
                        plugin: VOXEL.into(),
                        block: "set_voxel".into(),
                        args: vec![
                            Slot::number(3.),
                            Slot::number(10.),
                            Slot::number(3.),
                            Slot::text("stone"),
                        ],
                    }),
                ],
            ),
        ]
        .map(std::sync::Arc::new),
    );
    p
}

#[test]
fn keeps_the_voxel_plugin_and_names_others() {
    let copy = web_copy(&digger(), None).unwrap();
    let records = copy["plugin_resources"].as_array().unwrap();
    assert_eq!(records.last().unwrap()["type_id"], "world");

    let mut other = digger();
    other.plugin_resources[0].plugin = "com.example.weather".into();
    let error = web_copy(&other, None).unwrap_err();
    assert!(
        error.contains("Loom can't run the com.example.weather plugin"),
        "{error}"
    );

    let mut unknown = digger();
    std::sync::Arc::make_mut(&mut unknown.actors[0].strands[1]).instructions[1] =
        Instruction::new(InstructionKind::PluginBlock {
            plugin: "com.blockworked.voxel".into(),
            block: "dig_tunnel".into(),
            args: vec![],
        });
    let error = web_copy(&unknown, None).unwrap_err();
    assert!(error.contains("no dig_tunnel block"), "{error}");

    let mut gpu = digger();
    gpu.plugin_resources[0].payload["gpu_meshing"] = serde_json::json!(true);
    assert!(web_copy(&gpu, None).unwrap_err().contains("GPU meshing"));
}

#[test]
fn packs_the_files_a_voxel_world_reads() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("assets/blocks")).unwrap();
    fs::write(
        dir.path().join("assets/blocks/glass.blockdef"),
        r##"{"name":"glass","color":"#a0d0ff"}"##,
    )
    .unwrap();
    fs::write(
        dir.path().join("assets/blocks/set.blockset"),
        r#"{"blocks":["assets/blocks/glass.blockdef"]}"#,
    )
    .unwrap();
    let mut p = digger();
    p.plugin_resources[0].payload["block_set"] = serde_json::json!("assets/blocks/set.blockset");
    let copy = web_copy(&p, Some(dir.path())).unwrap();
    let records = copy["plugin_resources"].as_array().unwrap();
    let set = records.last().unwrap()["payload"]["block_set"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(set.starts_with("asset-") && set.len() == 38, "{set}");
    let library = &records[0]["payload"];
    let text = String::from_utf8(unhex(&library[&set]["data"])).unwrap();
    let listed: Value = serde_json::from_str(&text).unwrap();
    let def = listed["blocks"][0].as_str().unwrap();
    let def = def.strip_prefix("assets/").unwrap();
    assert_eq!(
        unhex(&library[def]["data"]),
        br##"{"name":"glass","color":"#a0d0ff"}"##
    );
    assert_eq!(library[def]["name"], "glass.blockdef");

    // Without the project folder the files can't be read.
    assert!(web_copy(&p, None).unwrap_err().contains("Save the project"));
}

/// Whether this machine can build scripts for the web, as Loom export needs.
fn builds_web_scripts() -> bool {
    use blockloom_core::script::{WEB_TARGET, target_installed, toolchain_version};
    toolchain_version().is_ok() && target_installed(WEB_TARGET).is_ok()
}

/// A script steps its actor along x every tick and answers the blocks'
/// "ping" broadcast with "pong", which a block then says.
fn scripter(root: &Path) -> Project {
    let path = "assets/scripts/bot.rs";
    fs::create_dir_all(root.join("assets/scripts")).unwrap();
    fs::write(
        root.join(path),
        r#"use blockloom::*;

fn tick(me: &Actor, _dt: f32) {
    me.change_position(Axis::X, 1.0);
}

fn event(me: &Actor, event: &Event) {
    if let Event::Message(message) = event
        && message == "ping"
    {
        me.broadcast("pong");
        me.create_clone("Ground");
        me.create_actor("Marker", 2.0, 0.0, 0.0);
    }
}

blockloom::export!(tick = tick, event = event);
"#,
    )
    .unwrap();
    let mut p = starter();
    let actor = &mut p.actors[0];
    actor.name = "Scripted".into();
    actor
        .components
        .insert(ActorComponent::Script { path: path.into() });
    actor.strands.extend(
        [
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenStarted),
                    Instruction::new(InstructionKind::Broadcast {
                        name: "ping".into(),
                    }),
                ],
            ),
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenMessage {
                        name: "pong".into(),
                    }),
                    Instruction::new(InstructionKind::Say {
                        text: Slot::text("pong"),
                    }),
                ],
            ),
        ]
        .map(std::sync::Arc::new),
    );
    p
}

#[test]
fn packs_each_script_as_its_web_build() {
    let dir = tempfile::tempdir().unwrap();
    let p = scripter(dir.path());
    // Without the project folder there is nothing to build from.
    assert!(
        web_copy(&p, None)
            .unwrap_err()
            .contains("Save the project before exporting its scripts")
    );
    if !builds_web_scripts() {
        return;
    }
    let copy = web_copy(&p, Some(dir.path())).unwrap();
    let script = copy["actors"][0]["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["component"] == "Script")
        .unwrap();
    let id = script["path"].as_str().unwrap();
    assert!(id.starts_with("asset-") && id.len() == 38, "{id}");
    let library = &copy["plugin_resources"][0]["payload"];
    assert_eq!(library[id]["name"], "bot.rs");
    assert!(unhex(&library[id]["data"]).starts_with(b"\0asm"));

    // A script that doesn't build names itself.
    fs::write(dir.path().join("assets/scripts/bot.rs"), "fn broken(").unwrap();
    let error = web_copy(&p, Some(dir.path())).unwrap_err();
    assert!(
        error.contains("Script assets/scripts/bot.rs didn't build for Loom"),
        "{error}"
    );
}

/// Two game systems. "rules" answers the blocks' "hello" broadcast with
/// "ready", which a block then says. "breaker" broadcasts "broken" and then
/// panics on "hello", so its broadcast must never reach the blocks. A third,
/// disabled, stays out of the export.
fn ruler(root: &Path) -> Project {
    fs::create_dir_all(root.join("assets/scripts/systems")).unwrap();
    let write = |name: &str, body: &str| {
        fs::write(
            root.join(format!("assets/scripts/systems/{name}.rs")),
            format!("use blockloom::*;\n\n{body}\n"),
        )
        .unwrap();
    };
    write(
        "rules",
        r#"fn event(game: &System, event: &Event) {
    if let Event::Message(message) = event
        && message == "hello"
    {
        game.broadcast("ready");
    }
}

blockloom::export_system!(event = event);"#,
    );
    write(
        "breaker",
        r#"fn event(game: &System, event: &Event) {
    if let Event::Message(message) = event
        && message == "hello"
    {
        game.broadcast("broken");
        panic!("on purpose");
    }
}

blockloom::export_system!(event = event);"#,
    );
    let mut p = starter();
    p.actors[0].name = "Ruled".into();
    let said = |heard: &str| {
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenMessage { name: heard.into() }),
                Instruction::new(InstructionKind::Say {
                    text: Slot::text(heard),
                }),
            ],
        )
    };
    p.actors[0].strands.extend(
        [
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenStarted),
                    Instruction::new(InstructionKind::Broadcast {
                        name: "hello".into(),
                    }),
                ],
            ),
            said("ready"),
            said("broken"),
        ]
        .map(std::sync::Arc::new),
    );
    let system = |id: &str| {
        blockloom_core::systems::GameSystem::new(id, format!("assets/scripts/systems/{id}.rs"))
    };
    let mut off = system("rules");
    off.id = "off".into();
    off.enabled = false;
    p.systems = vec![system("rules"), system("breaker"), off];
    p
}

#[test]
fn packs_enabled_systems_as_their_web_builds() {
    let dir = tempfile::tempdir().unwrap();
    let p = ruler(dir.path());
    if !builds_web_scripts() {
        return;
    }
    let copy = web_copy(&p, Some(dir.path())).unwrap();
    let systems = copy["systems"].as_array().unwrap();
    assert_eq!(systems.len(), 2, "the disabled system stays behind");
    assert_eq!(systems[0]["id"], "rules");
    let id = systems[0]["path"].as_str().unwrap();
    assert!(id.starts_with("asset-") && id.len() == 38, "{id}");
    let library = &copy["plugin_resources"][0]["payload"];
    assert_eq!(library[id]["name"], "rules.rs");
    assert!(unhex(&library[id]["data"]).starts_with(b"\0asm"));

    // A list the desktop would refuse is refused here too.
    let mut twice = p.clone();
    twice.systems[1].id = "rules".into();
    assert!(web_copy(&twice, Some(dir.path())).is_err());
    let mut many = p.clone();
    many.systems = (0..17)
        .map(|n| {
            let mut s = p.systems[0].clone();
            s.id = format!("rules{n}");
            s
        })
        .collect();
    let error = web_copy(&many, Some(dir.path())).unwrap_err();
    assert!(error.contains("Use up to 16 game systems"), "{error}");
}

/// Clones itself and makes a plain "Made" actor on start. The clone says
/// "clone", then deletes itself after a short wait.
fn cloner() -> Project {
    let mut p = starter();
    p.actors[0].name = "Cloner".into();
    p.actors[0].strands.extend(
        [
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenStarted),
                    Instruction::new(InstructionKind::CreateClone { of: String::new() }),
                    Instruction::new(InstructionKind::CreateActor {
                        name: Slot::text("Made"),
                        x: Slot::number(5.),
                        y: Slot::number(0.),
                        z: Slot::number(0.),
                    }),
                ],
            ),
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenCloned),
                    Instruction::new(InstructionKind::Say {
                        text: Slot::text("clone"),
                    }),
                    Instruction::new(InstructionKind::Wait {
                        duration: Slot::number(0.2),
                    }),
                    Instruction::new(InstructionKind::DeleteActor {
                        target: Slot::text(""),
                    }),
                ],
            ),
        ]
        .map(std::sync::Arc::new),
    );
    p
}

/// Keeps a volume setting. S saves 7 to the default slot, K saves 3 to
/// "Slot 2", D deletes that slot; the actor says slot, volume and slots.
fn saver() -> Project {
    let mut p = starter();
    p.actors[0].name = "Saver".into();
    p.actors[0].graph.create_variable("volume").unwrap();
    let op = |name: &str, args: Vec<Slot>| Slot::op(Op::from_name(name), args);
    let join = |a: Slot, b: Slot| op("Join", vec![a, b]);
    let colon = || Slot::text(":");
    let shown = join(
        op("SaveSlot", vec![]),
        join(
            colon(),
            join(
                Slot::Var {
                    name: "volume".into(),
                },
                join(colon(), op("SaveSlots", vec![])),
            ),
        ),
    );
    let key = |key: &str, then: Vec<InstructionKind>| {
        let mut body = vec![Instruction::new(InstructionKind::WhenKeyPressed {
            key: key.into(),
        })];
        body.extend(then.into_iter().map(Instruction::new));
        Strand::with_instructions(0, 0, body)
    };
    let keep = |value: f64| {
        [
            InstructionKind::SetVariable {
                name: "volume".into(),
                value: Slot::number(value),
            },
            InstructionKind::SaveVariable {
                name: "volume".into(),
            },
        ]
    };
    p.actors[0].strands.extend(
        [
            Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenStarted),
                    Instruction::new(InstructionKind::Forever {
                        body: vec![Instruction::new(InstructionKind::Say { text: shown })].into(),
                    }),
                ],
            ),
            key("s", keep(7.).into()),
            key(
                "k",
                [
                    vec![InstructionKind::SwitchSaveSlot {
                        slot: Slot::text("Slot 2"),
                    }],
                    keep(3.).into(),
                ]
                .concat(),
            ),
            key(
                "d",
                vec![InstructionKind::DeleteSaveSlot {
                    slot: Slot::text("Slot 2"),
                }],
            ),
        ]
        .map(std::sync::Arc::new),
    );
    p
}

/// A 16-bit PCM WAV of a 440 Hz tone.
fn wav(root: &Path, path: &str, rate: u32, channels: u16, seconds: f32) {
    let frames = (rate as f32 * seconds) as u32;
    let size = frames * u32::from(channels) * 2;
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + size).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(channels.to_le_bytes());
    bytes.extend(rate.to_le_bytes());
    bytes.extend((rate * u32::from(channels) * 2).to_le_bytes());
    bytes.extend((channels * 2).to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(size.to_le_bytes());
    for i in 0..frames {
        let v = ((i as f32 * 440. * std::f32::consts::TAU / rate as f32).sin() * 12000.) as i16;
        for _ in 0..channels {
            bytes.extend(v.to_le_bytes());
        }
    }
    fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
    fs::write(root.join(path), bytes).unwrap();
}

/// Plays a looping stereo tone on the effects bus at half volume, and
/// turns the render settings down.
fn chirper(root: &Path) -> Project {
    let path = "assets/sounds/chirp.wav";
    wav(root, path, 44_100, 2, 0.5);
    let mut p = starter();
    p.actors[0].name = "Chirper".into();
    p.actors[0].strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::PlaySound {
                    sound: Slot::text(path),
                    volume: Slot::number(100.),
                    pitch: Slot::number(1.),
                    loop_: true,
                    bus: SoundBus::Sfx,
                }),
                Instruction::new(InstructionKind::SetBusVolume {
                    bus: SoundBus::Sfx,
                    volume: Slot::number(50.),
                }),
                Instruction::new(InstructionKind::SetRenderSetting {
                    setting: Setting::Quality,
                    value: Slot::text("Low"),
                }),
                Instruction::new(InstructionKind::SetRenderSetting {
                    setting: Setting::ResolutionScale,
                    value: Slot::text("0.5"),
                }),
                Instruction::new(InstructionKind::SetShadowDistance {
                    distance: Slot::number(30.),
                }),
            ],
        )
        .into(),
    );
    p.actors[0].strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::Forever {
                    body: vec![Instruction::new(InstructionKind::Say {
                        text: Slot::op(Op::from_name("BusVolume"), vec![Slot::text("Sfx")]),
                    })]
                    .into(),
                }),
            ],
        )
        .into(),
    );
    p
}

/// Optionally keep both copies so the same project can be played through GPUI and Chromium.
fn twin_pumps(root: &Path) -> Value {
    use blockloom_core::project::{Actor, create_project};
    let mut p = Project::starter("Pumps", Mode::TwoD);
    p.actors.clear();
    p.world.soundscape.strict_emitters = true;
    for (name, x, color) in [("Pump A", -250., "#2266ac"), ("Pump B", 250., "#bf6405")] {
        let mut pump = Actor::new(
            name,
            Visual::Rect {
                size: [80., 80.],
                color: color.into(),
            },
        );
        pump.components.placement_mut().position = [x, 0., 0.];
        p.add_actor(pump);
    }
    let path = "assets/sounds/hum.wav";
    let start = |name: &str| InstructionKind::PlaySoundAt {
        sound: Slot::text(path),
        target: Slot::text(name),
        volume: Slot::number(80.),
        pitch: Slot::number(1.),
        loop_: true,
        bus: SoundBus::Sfx,
    };
    let wait = || InstructionKind::Wait {
        duration: Slot::number(1.2),
    };
    let blocks = [
        InstructionKind::WhenStarted,
        start("Pump A"),
        start("Pump B"),
        wait(),
        InstructionKind::RetuneEmitterSound {
            sound: Slot::text(path),
            target: Slot::text("Pump A"),
            volume: Slot::number(40.),
            pitch: Slot::number(2.),
        },
        wait(),
        InstructionKind::StopEmitterSound {
            sound: Slot::text(path),
            target: Slot::text("Pump A"),
        },
        wait(),
        InstructionKind::StopSound {
            sound: Slot::text(path),
        },
    ];
    p.actors[0].push_strand(Strand::with_instructions(
        0,
        0,
        blocks.into_iter().map(Instruction::new).collect::<Vec<_>>(),
    ));
    let out = std::env::var_os("LOOM_TEST_PUMPS").map(std::path::PathBuf::from);
    if let Some(dir) = &out {
        fs::create_dir(dir).unwrap();
    }
    let dir = create_project(&p, out.as_deref().unwrap_or(root)).unwrap();
    wav(&dir, path, 48_000, 1, 0.5);
    let web = web_copy(&p, Some(&dir)).unwrap();
    if let Some(out) = out {
        fs::write(out.join("pumps.json"), serde_json::to_vec(&web).unwrap()).unwrap();
    }
    web
}

fn room_chirper(root: &Path) -> Project {
    let mut p = chirper(root);
    p.world.soundscape.reverb_buses.clear();
    p.actors[0].push_strand(Strand::with_instructions(
        0,
        0,
        vec![
            Instruction::new(InstructionKind::WhenStarted),
            Instruction::new(InstructionKind::PlaySound {
                sound: Slot::text("assets/sounds/chirp.wav"),
                volume: Slot::number(100.),
                pitch: Slot::number(1.),
                loop_: true,
                bus: SoundBus::Music,
            }),
            Instruction::new(InstructionKind::Wait {
                duration: Slot::number(0.1),
            }),
            Instruction::new(InstructionKind::SetReverb {
                preset: "Cave".into(),
            }),
        ],
    ));
    p
}

#[test]
fn only_valid_parametric_reverb_travels_to_loom() {
    for mode in [Mode::TwoD, Mode::ThreeD] {
        let mut p = Project::starter("Concert", mode);
        p.world.soundscape.reverb = blockloom_core::soundscape::ReverbSpec::preset("Hall").unwrap();
        p.world.soundscape.reverb_buses = vec![SoundBus::Music];
        let out = web_copy(&p, None).unwrap();
        let scape = &out["world"]["soundscape"];
        assert_eq!(scape["reverb"]["mix"], 0.35);
        assert_eq!(scape["reverb_buses"][0], "Music");
        assert_eq!(*scape, out["scenes"][0]["world"]["soundscape"]);
        p.world.soundscape.reverb_impulse = "assets/sounds/church.wav".into();
        assert!(web_copy(&p, None).unwrap_err().contains("reverb_impulse"));
        p.world.soundscape.reverb_impulse.clear();
        p.world.soundscape.reverb_buses.push(SoundBus::Music);
        assert!(web_copy(&p, None).unwrap_err().contains("duplicate reverb"));
        p.world.soundscape.reverb_buses.pop();
        p.world.soundscape.reverb.size = 1.5;
        assert!(web_copy(&p, None).unwrap_err().contains("invalid room"));
    }
    let dir = tempfile::tempdir().unwrap();
    let mut p = room_chirper(dir.path());
    assert!(web_copy(&p, Some(dir.path())).is_ok());
    p.actors[0].push_strand(Strand::with_instructions(
        0,
        0,
        vec![
            Instruction::new(InstructionKind::WhenStarted),
            Instruction::new(InstructionKind::SetReverb {
                preset: "No such room".into(),
            }),
        ],
    ));
    assert!(
        web_copy(&p, Some(dir.path()))
            .unwrap_err()
            .contains("unknown reverb preset")
    );
}

#[test]
fn hearing_rules_travel_with_their_embedded_sound() {
    let dir = tempfile::tempdir().unwrap();
    let path = "assets/sounds/bell.wav";
    wav(dir.path(), path, 22_050, 1, 0.2);
    let mut p = Project::starter("Bell", Mode::ThreeD);
    p.actors[0].name = "Player".into();
    p.actors[0].strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::PlaySoundAt {
                    sound: Slot::text(path),
                    target: Slot::text(""),
                    volume: Slot::number(100.),
                    pitch: Slot::number(1.),
                    loop_: false,
                    bus: SoundBus::Sfx,
                }),
            ],
        )
        .into(),
    );
    let rule = blockloom_core::hearing::HearingCue {
        sound: path.into(),
        player: "Player".into(),
        caption: "Bell".into(),
        ..Default::default()
    };
    p.world.soundscape.hearing = vec![rule.clone()];
    let copy = |p: &Project| web_copy(p, Some(dir.path()));
    let out = copy(&p).unwrap();
    assert!(!out.to_string().contains(path));
    let rules = &out["world"]["soundscape"]["hearing"];
    assert_eq!(rules[0]["sound"], "bell");
    assert_eq!(rules[0]["caption"], "Bell");
    assert_eq!(out["scenes"][0]["world"]["soundscape"]["hearing"], *rules);
    p.world.soundscape.hearing[0].sound = "assets/effects/bell.ogg".into();
    assert!(copy(&p).unwrap_err().contains("Rename"));
    p.world.soundscape.hearing[0] = rule.clone();
    p.world.soundscape.hearing[0].caption = "../private".into();
    assert!(copy(&p).unwrap_err().contains("hearing text"));
    let mut flat = starter();
    flat.world.soundscape.hearing = vec![rule];
    assert!(copy(&flat).is_err());
}

#[test]
fn adaptive_scores_need_desktop_play() {
    let mut project = starter();
    project.world.soundscape.score = Some(Default::default());
    assert!(
        web_copy(&project, None)
            .unwrap_err()
            .contains("clear the score")
    );
    project.world.soundscape.score = None;
    project.actors[0].strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::SetScoreIntensity {
                    intensity: Slot::number(0.5),
                }),
            ],
        )
        .into(),
    );
    let error = web_copy(&project, None).unwrap_err();
    assert!(error.contains("SetScoreIntensity") && error.contains("remove this block"));
}

#[test]
fn exports_only_browser_supported_soundscape_options() {
    let mut project = Project::starter("Workshop", Mode::ThreeD);
    project.world.soundscape.strict_emitters = true;
    project.world.soundscape.occlusion.enabled = true;
    project.world.soundscape.occlusion.wall_gain = 0.25;
    let out = web_copy(&project, None).unwrap();
    let audio = &out["world"]["soundscape"];
    assert_eq!(audio["strict_emitters"], true);
    assert_eq!(audio["occlusion"]["enabled"], true);
    assert_eq!(audio["occlusion"]["wall_gain"], 0.25);
    assert_eq!(out["scenes"][0]["world"]["soundscape"], *audio);
    project.world.soundscape.occlusion.max_walls = 17;
    assert!(web_copy(&project, None).unwrap_err().contains("occlusion"));
    project.world.soundscape.occlusion.max_walls = 1;
    project.world.soundscape.finish_room_echo = true;
    assert!(web_copy(&project, None).is_err());

    let mut flat = starter();
    flat.world.soundscape.strict_emitters = true;
    assert_eq!(
        web_copy(&flat, None).unwrap()["world"]["soundscape"]["strict_emitters"],
        true
    );
    flat.world.soundscape.occlusion.enabled = true;
    assert!(web_copy(&flat, None).is_err());
}

#[test]
fn embeds_the_sounds_blocks_play() {
    let dir = tempfile::tempdir().unwrap();
    let out = web_copy(&chirper(dir.path()), Some(dir.path())).unwrap();
    let library = out["plugin_resources"][0]["payload"].as_object().unwrap();
    let (id, clip) = library
        .iter()
        .find(|(id, _)| id.starts_with("audio-"))
        .unwrap();
    assert_eq!(id.len(), "audio-".len() + 32);
    assert_eq!(clip["name"], "chirp");
    let play = &out["actors"][0]["strands"][0]["instructions"][1]["kind"];
    assert_eq!(play["sound"]["value"], "chirp");
    let chunks = clip["audio"].as_array().unwrap();
    let chars: usize = chunks.iter().map(|c| c.as_str().unwrap().len()).sum();
    // Half a second of mono at 22.05 kHz, two bytes a sample.
    assert_eq!(chars, 11_025 * 4);
    assert!(
        chunks[..chunks.len() - 1]
            .iter()
            .all(|c| c.as_str().unwrap().len() == 4096)
    );

    let long = chirper(dir.path());
    wav(dir.path(), "assets/sounds/chirp.wav", 8_000, 1, 11.);
    let error = web_copy(&long, Some(dir.path())).unwrap_err();
    assert!(
        error.contains("Chirper: Sound assets/sounds/chirp.wav: keep it within 10 seconds"),
        "{error}"
    );

    fs::write(dir.path().join("assets/sounds/chirp.wav"), b"not audio").unwrap();
    let error = web_copy(&long, Some(dir.path())).unwrap_err();
    assert!(error.contains("WAV, OGG Vorbis, FLAC or MP3"), "{error}");

    let mut picked = chirper(dir.path());
    if let InstructionKind::PlaySound { sound, .. } =
        &mut std::sync::Arc::make_mut(&mut picked.actors[0].strands[0]).instructions[1].kind
    {
        *sound = Slot::op(
            Op::from_name("Join"),
            vec![Slot::text("assets/"), Slot::text("a.wav")],
        );
    }
    let error = web_copy(&picked, Some(dir.path())).unwrap_err();
    assert!(error.contains("Type the sound's file"), "{error}");

    let mut twins = chirper(dir.path());
    twins.actors[1].strands.push(
        Strand::with_instructions(
            0,
            0,
            vec![Instruction::new(InstructionKind::StopSound {
                sound: Slot::text("assets/music/chirp.ogg"),
            })],
        )
        .into(),
    );
    let error = web_copy(&twins, Some(dir.path())).unwrap_err();
    assert!(
        error.contains("Rename assets/sounds/chirp.wav or assets/music/chirp.ogg"),
        "{error}"
    );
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
    fire.strands.push(
        Strand::with_instructions(
            10,
            20,
            vec![
                Instruction::new(InstructionKind::WhenStarted),
                Instruction::new(InstructionKind::BurstParticles {
                    count: Slot::number(20.),
                }),
            ],
        )
        .into(),
    );
    fire.strands.push(
        Strand::with_instructions(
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
        )
        .into(),
    );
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
    // A theme is a file, so it needs the project folder.
    assert!(
        web_copy(&themed, None)
            .unwrap_err()
            .contains("Save the project before exporting its screens")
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

#[test]
fn packs_the_screens_and_stylesheets_a_scene_draws() {
    use blockloom_core::ui_layers::{UiLayer, packed_id, write};
    use blockloom_core::ui_tree::{UiNode, UiScreen};
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("assets/ui")).unwrap();
    let mut sheet = blockloom_core::ui::UiStyleFile {
        version: 1,
        ..Default::default()
    };
    sheet.tokens.panel = Some("#112233".into());
    let style = serde_json::to_string(&sheet).unwrap();
    fs::write(dir.path().join("assets/ui/game.blockstyle"), &style).unwrap();
    let pause = UiScreen {
        nodes: vec![UiNode {
            name: "pause-panel".into(),
            ..UiNode::default()
        }],
        ..UiScreen::default()
    };
    write(dir.path(), "assets/ui/pause.blockui", &pause).unwrap();
    let mut p = starter();
    p.settings.style = "assets/ui/game.blockstyle".into();
    p.active_scene_mut().world.screens.push(UiLayer {
        open: false,
        ..UiLayer::new("assets/ui/pause.blockui")
    });
    let copy = web_copy(&p, Some(dir.path())).unwrap();
    // The game names its files without folders; blocks open a screen by
    // that name.
    assert_eq!(copy["world"]["screens"][0]["screen"], "pause.blockui");
    assert_eq!(copy["settings"]["style"], "game.blockstyle");
    let library = &copy["plugin_resources"][0]["payload"];
    let sheet = &library[packed_id("assets/ui/game.blockstyle")];
    assert_eq!(unhex(&sheet["data"]), style.as_bytes());
    let screen = &library[packed_id("assets/ui/pause.blockui")];
    assert_eq!(screen["name"], "pause.blockui");
    let text = String::from_utf8(unhex(&screen["data"])).unwrap();
    assert!(text.contains("pause-panel"));

    // A screen that is gone is named, as on desktop.
    let mut gone = p.clone();
    gone.active_scene_mut()
        .world
        .screens
        .push(UiLayer::new("assets/ui/missing.blockui"));
    let error = web_copy(&gone, Some(dir.path())).unwrap_err();
    assert!(error.contains("missing.blockui"), "{error}");

    // Two files with one name would be one file in the game.
    fs::create_dir_all(dir.path().join("assets/menus")).unwrap();
    write(dir.path(), "assets/menus/pause.blockui", &pause).unwrap();
    let mut twice = p.clone();
    twice
        .active_scene_mut()
        .world
        .screens
        .push(UiLayer::new("assets/menus/pause.blockui"));
    let error = web_copy(&twice, Some(dir.path())).unwrap_err();
    assert!(error.contains("share a file name"), "{error}");
}

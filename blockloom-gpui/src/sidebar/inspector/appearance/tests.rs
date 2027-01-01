use super::{Backend, Tab, Value, command, component, edit::patch, form, json, selected};
use blockloom_core::{
    animation::{AnimationClip, AnimationSpec, ClipFrame},
    scene::Visual,
    sprite2d::SpriteSpec,
};
use std::path::Path;

#[test]
fn checkpoint_scene_shape_inspector_matches_the_add_actor_menu() {
    let mut state = json!({
        "project":{"actors":[{"id":"light", "components":[]}]},
        "selected_actor":"light"
    });
    let ordinary_scope = selected(&state).unwrap().0;
    state["project"]["checkpoint"] = json!({"scenario":"Scene"});
    assert_ne!(ordinary_scope, selected(&state).unwrap().0);
    let mut worker = state.clone();
    worker["project"]["systems"] =
        json!({"scripts": [], "checkpoint": state["project"]["checkpoint"]});
    worker["project"]
        .as_object_mut()
        .unwrap()
        .remove("checkpoint");
    assert_eq!(selected(&state), selected(&worker));
    let choices = crate::sidebar::shapes(false, crate::sidebar::checkpoint_scene(&state));
    assert_eq!(choices, &[("Square", "Rect"), ("Ball", "Circle")]);
    let value = json!({"shape":"Rect","size":[20,30],"color":"#aabbcc"});
    let form = form::checkpoint_shape(&value);
    let options = |fields: &[Value]| {
        fields.iter().find(|f| f["name"] == "/shape").unwrap()["options"].clone()
    };
    assert_eq!(options(&form.fields), json!(["Rect", "Circle"]));
    assert_eq!(form.value["/color"], value["color"]);
    assert_eq!(form.value["/size/0"], 20);
    let ordinary = form::build(Tab::Look, &value, 0, false);
    assert_eq!(
        options(&ordinary.fields),
        json!(["Rect", "Circle", "Image", "Tilemap"])
    );
    state["running"] = json!(true);
    assert!(selected(&state).is_none());
}

#[test]
fn shapes_keep_tint_and_validate_project_paths() {
    let cube = json!({"shape":"Cuboid","color":"#13579B","size":[2,2,2]});
    for shape in [
        "Rect", "Circle", "Image", "Cuboid", "Sphere", "Capsule", "Plane", "Model", "Tilemap",
    ] {
        let value = patch("Look", &cube, "/shape", &json!(shape)).unwrap();
        let visual: Visual = serde_json::from_value(value.clone()).unwrap();
        if let Some(color) = visual.color() {
            assert_eq!(color, "#13579B");
        }
        let form = form::build(Tab::Look, &value, 0, visual.is_3d());
        assert_eq!(form.value["/shape"], shape);
        if shape == "Model" {
            assert!(patch("Look", &value, "/path", &json!("assets/actor.glb")).is_ok());
            assert!(patch("Look", &value, "/path", &json!("assets/actor.png")).is_err());
        }
        if shape == "Image" {
            for path in [
                "../secret.png",
                "/tmp/outside.png",
                "file:///x.png",
                "assets/file.rs",
            ] {
                assert!(patch("Look", &value, "/path", &json!(path)).is_err());
            }
            assert!(patch("Look", &value, "/path", &json!("assets/player 2.png")).is_ok());
        }
    }
    assert_eq!(
        patch("Look", &cube, "/color", &json!("abc")).unwrap()["color"],
        "#abc"
    );
    assert!(patch("Look", &cube, "/color", &json!("red")).is_err());
}

#[test]
fn sprite_switches_reveal_only_editable_rows_and_preserve_sibling_data() {
    let mut value = json!(SpriteSpec::default());
    for (key, next) in [
        ("/flip_x", json!(true)),
        ("/slice", json!(true)),
        ("/slice/border/3", json!(2)),
        ("/slice/sides", json!("Tile")),
        ("/stack", json!(true)),
        ("/stack/layers", json!(200)),
        ("/outline_width", json!(20)),
    ] {
        let visible = form::build(Tab::Sprite, &value, 0, false);
        assert!(visible.value.get(key).is_some(), "{key}");
        value = patch("Sprite", &value, key, &next).unwrap();
    }
    assert_eq!(value["flip_x"], true);
    assert_eq!(value["stack"]["layers"], 128);
    assert_eq!(value["outline_width"], 16.);
    assert_eq!(value["slice"]["border"], json!([8., 8., 8., 2.]));
    assert_eq!(value["slice"]["sides"], "Tile");
    let without = patch("Sprite", &value, "/slice", &json!(false)).unwrap();
    assert!(
        form::build(Tab::Sprite, &without, 0, false)
            .value
            .get("/slice/sides")
            .is_none()
    );
    assert_eq!(without["stack"], value["stack"]);
}

#[test]
fn clip_sheet_ranges_durations_and_markers_use_core_playback() {
    let mut spec = patch(
        "Animation",
        &json!(AnimationSpec::default()),
        "add_clip",
        &json!(0),
    )
    .unwrap();
    for (field, value) in [
        ("frames", json!("assets/a.png, assets/b.png")),
        ("sheet", json!("assets/sheet.png")),
        ("sheet/columns", json!(3)),
        ("sheet/rows", json!(2)),
        ("sheet/first", json!(4)),
        ("sheet/count", json!(10)),
        ("durations", json!("0.5,0.25")),
        ("markers", json!("0:start, 1:stop")),
    ] {
        let key = format!("/clips/0/{field}");
        assert!(
            form::build(Tab::Clips, &spec, 0, false)
                .value
                .get(&key)
                .is_some(),
            "{field}"
        );
        spec = patch("Animation", &spec, &key, &value).unwrap();
    }
    let clip =
        |spec: &Value| serde_json::from_value::<AnimationClip>(spec["clips"][0].clone()).unwrap();
    let c = clip(&spec);
    assert_eq!(c.frame_count(), 2);
    assert!(matches!(
        c.frame_at(0.6),
        Some(ClipFrame::Cell {
            index: 5,
            columns: 3,
            rows: 2,
            ..
        })
    ));
    assert_eq!(c.markers[1].name, "stop");
    assert!(patch("Animation", &spec, "/clips/0/markers", &json!("broken")).is_err());
    assert!(patch("Animation", &spec, "/clips/0/durations", &json!("0.1, NaN")).is_err());
    let files = patch("Animation", &spec, "/clips/0/sheet", &json!("")).unwrap();
    assert_eq!(
        clip(&files).frame_at(0.6),
        Some(ClipFrame::File("assets/b.png"))
    );
}

#[test]
fn rename_and_remove_keep_state_machine_edges_consistent() {
    let mut spec = json!({"clips":[{"name":"Run"},{"name":"Rest"}],"initial":"Entry",
        "states":[{"name":"Entry","clip":"Run","next":"Idle"},
        {"name":"Idle","clip":"Rest","blend":{"points":[{"clip":"Run"}]},
         "transitions":[{"to":"Entry","when":{"kind":"Ended"}}]}]});
    assert!(patch("Animation", &spec, "/clips/0/name", &json!("rest")).is_err());
    assert!(patch("Animation", &spec, "/states/0/name", &json!(" ")).is_err());
    spec = patch("Animation", &spec, "/clips/0/name", &json!("Walk")).unwrap();
    assert_eq!(spec["states"][0]["clip"], "Walk");
    assert_eq!(spec["states"][1]["blend"]["points"][0]["clip"], "Walk");
    spec = patch("Animation", &spec, "/states/0/name", &json!("Go")).unwrap();
    assert_eq!(spec["initial"], "Go");
    assert_eq!(spec["states"][1]["transitions"][0]["to"], "Go");
    spec = patch("Animation", &spec, "delete_clip", &json!(0)).unwrap();
    assert_eq!(spec["states"][1]["blend"]["points"], json!([]));
    spec = patch("Animation", &spec, "delete_state", &json!(0)).unwrap();
    assert_eq!(spec["initial"], "");
    assert_eq!(spec["states"][0]["transitions"], json!([]));
}

#[test]
fn queued_component_edits_use_current_project_history_and_reject_stale_scope() {
    const CHILD: &str = "BLOCKLOOM_APPEARANCE_TEST";
    let Some(root) = std::env::var_os(CHILD) else {
        let tmp = tempfile::tempdir().unwrap();
        assert!(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap()])
                .env(CHILD, tmp.path())
                .env("HOME", tmp.path())
                .env("BLOCKLOOM_DATA_DIR", tmp.path())
                .status()
                .unwrap()
                .success()
        );
        return;
    };
    let backend = Backend::start(blockloom_app::AppHandle::new(|_| {}));
    let run = |name: &str, args: Value| backend.dispatch(name, args).unwrap();
    run(
        "create_project",
        json!({"name":"Appearance","mode":"TwoD","location":Path::new(&root)}),
    );
    run("add_actor", json!({"name":"Hero","shape":"Circle"}));
    let state = || run("get_state", json!({}));
    let scope = selected(&state()).unwrap().0;
    let current = |name: &str| {
        component(selected(&state()).unwrap().1, name)
            .cloned()
            .unwrap_or_default()
    };
    let set = |name: &str, key: &str, value: Value| {
        let (cmd, args) = command(&scope, name, key, &value);
        crate::backend::dispatch(&backend, &mut None, cmd, args)
    };
    set("Look", "/shape", json!("Image")).unwrap();
    set("Look", "/path", json!("assets/hero.png")).unwrap();
    set("Look", "/size/0", json!(88)).unwrap();
    assert_eq!(current("Look")["path"], "assets/hero.png");
    assert_eq!(current("Look")["size"][0], 88.);
    set("Sprite", "add", Value::Null).unwrap();
    set("Sprite", "/flip_y", json!(true)).unwrap();
    set("Sprite", "/glow", json!(2)).unwrap();
    let sprite = current("Sprite");
    assert_eq!(sprite["flip_y"], true);
    assert_eq!(sprite["glow"], 2.);
    set("Animation", "add", Value::Null).unwrap();
    set("Animation", "add_clip", json!(0)).unwrap();
    let clip_only = current("Animation");
    set("Animation", "add_state", json!(0)).unwrap();
    let with_state = current("Animation");
    set("Animation", "/initial", json!("idle")).unwrap();
    let saved = current("Animation");
    assert_eq!(saved["states"][0]["clip"], "walk");
    assert_eq!(saved["initial"], "idle");
    run("undo", json!({}));
    assert_eq!(current("Animation"), with_state);
    run("undo", json!({}));
    assert_eq!(current("Animation"), clip_only);
    assert_eq!(clip_only["clips"][0]["name"], "walk");
    run("redo", json!({}));
    assert_eq!(current("Animation"), with_state);
    run("redo", json!({}));
    assert_eq!(current("Animation"), saved);
    run("add_actor", json!({"name":"Other","shape":"Circle"}));
    assert!(set("Look", "/shape", json!("Rect")).is_err());
    assert_eq!(current("Look")["shape"], "Circle");
    backend.shutdown();
}

#[test]
fn gait_steps_use_project_audio_and_remain_editable_after_reordering() {
    let project = blockloom_core::physics::sample::build(
        "third-person",
        "Runner",
        blockloom_core::scene::Mode::ThreeD,
    )
    .unwrap();
    let spec = project
        .actors
        .iter()
        .find_map(|a| a.components.animation())
        .unwrap();
    let mut source = json!(spec);
    let state = &source["states"][0];
    assert!(super::gait::can_add(state));
    assert!(!super::gait::can_add(&source["states"][1]));
    let add = |source: &Value, file: &str| patch("Animation", source, "gait/0/add", &json!(file));
    for bad in ["../bad.wav", "assets/picture.png", "/tmp/boot.wav", ""] {
        assert!(add(&source, bad).is_err());
    }
    let file = "assets/sounds/boot, 1.wav";
    source = add(&source, file).unwrap();
    source = add(&source, file).unwrap();
    let cues = &source["states"][0]["blend"]["gait_sounds"];
    assert_eq!(cues[0]["phase"], 0.);
    // The bundled walk and run put the second foot down at different phases.
    assert!((0.507..0.508).contains(&cues[1]["phase"].as_f64().unwrap()));
    assert_ne!(cues[0]["id"], cues[1]["id"]);
    let first = cues[0]["id"].as_str().unwrap().to_owned();
    let phase = format!("gait/0/phase/{first}");
    let sound = format!("gait/0/sound/{first}");
    let form = form::build(Tab::States, &source, 0, true);
    assert_eq!(form.value[&sound], file);
    assert_eq!(form.value[&phase], 0.);
    assert!(patch("Animation", &source, &phase, &json!(1.)).is_err());
    source = patch("Animation", &source, &phase, &json!(0.75)).unwrap();
    source = patch("Animation", &source, &sound, &json!("assets/right.ogg")).unwrap();
    let cues = &source["states"][0]["blend"]["gait_sounds"];
    assert_eq!(cues[1]["phase"], 0.75);
    assert_eq!(cues[1]["sound"], "assets/right.ogg");
    assert_eq!(cues[0]["sound"], file);
    source = patch("Animation", &source, &sound, &json!("")).unwrap();
    assert_eq!(
        source["states"][0]["blend"]["gait_sounds"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(patch("Animation", &source, &phase, &json!(0.)).is_err());
}

#[test]
fn gait_warns_only_about_a_marker_playing_the_same_step_file() {
    let mut state = json!({
        "selected_actor": "runner",
        "project": {"actors": [{"id":"runner","strands":[{"instructions":[
            {"type":"WhenAnimationMarker","marker":"step"},
            {"type":"If","body":[{"type":"PlaySoundAt","sound":{"kind":"Text","value":"assets/boot.wav"}}]}
        ]}]}]}
    });
    let spec = json!({
        "clips":[{"name":"walk","markers":[{"frame":4,"name":"step"}]}],
        "states":[{"name":"move","blend":{"points":[{"clip":"walk"}],"gait_sounds":[
            {"id":"left","phase":0,"sound":"assets/boot.wav"}
        ]}}]
    });
    assert_eq!(super::gait::overlaps(&state, &spec), [0]);
    for trigger in ["", "Step", "  STEP "] {
        state["project"]["actors"][0]["strands"][0]["instructions"][0]["marker"] = json!(trigger);
        assert_eq!(super::gait::overlaps(&state, &spec), [0]);
    }
    state["project"]["actors"][0]["strands"][0]["instructions"][0]["marker"] = json!("jump");
    assert!(super::gait::overlaps(&state, &spec).is_empty());
    let body = &mut state["project"]["actors"][0]["strands"][0]["instructions"];
    body[0]["marker"] = json!("step");
    body[1]["body"][0]["sound"]["value"] = json!("assets/clink.wav");
    assert!(super::gait::overlaps(&state, &spec).is_empty());
}

#[test]
fn body_parts_are_picked_from_the_models_bones() {
    use super::body;
    let folder = tempfile::tempdir().unwrap();
    let path = "assets/figure.glb";
    std::fs::create_dir_all(folder.path().join("assets")).unwrap();
    std::fs::write(folder.path().join(path), blockloom_core::figure::glb()).unwrap();
    let look = json!({"shape": "Model", "path": path});
    let mut bones = body::Bones::default();
    let model = bones.of(folder.path().to_str().unwrap(), &look).unwrap();
    let names: Vec<String> = model.bones.iter().map(|bone| bone.name.clone()).collect();
    assert!(bones.of("/nowhere", &look).is_none());

    let empty = json!(AnimationSpec::default());
    let set = |spec: &Value, field: &str, value: Value| {
        patch("Animation", spec, &format!("body/{field}"), &value).unwrap()
    };
    let form = form::body(&empty, &names);
    assert_eq!(form.value["body/left_hand"], "");
    assert_eq!(form.value["body/head_share"].as_f64().unwrap() as f32, 0.7);
    let mut spec = set(&empty, "left_hand", json!("HandL"));
    spec = set(&spec, "feet", json!("FootL, FootR"));
    spec = set(&spec, "eye_limit", json!(20));
    assert_eq!(spec["ik"]["left_hand"], "HandL");
    assert_eq!(spec["ik"]["feet"], json!(["FootL", "FootR"]));
    assert_eq!(body::problems(Some(&model), &spec), Vec::<String>::new());
    let shown = form::body(&spec, &names);
    assert_eq!(shown.value["body/feet"], "FootL, FootR");
    assert_eq!(shown.value["body/eye_limit"], 20.);
    // A bone the model lost says so, and is still there to change.
    let lost = set(&spec, "head", json!("Skull"));
    assert_eq!(body::problems(Some(&model), &lost).len(), 1);
    assert_eq!(form::body(&lost, &names).value["body/head"], "Skull");
    assert!(patch("Animation", &spec, "body/head_share", &json!(2)).is_err());
    assert!(patch("Animation", &spec, "body/knee", &json!("x")).is_err());
    // Everything cleared again is no body at all.
    let mut cleared = set(&spec, "left_hand", json!(""));
    cleared = set(&cleared, "feet", json!(""));
    cleared = set(&cleared, "eye_limit", json!(30));
    assert_eq!(cleared, empty);
}

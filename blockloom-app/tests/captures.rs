//! A capture end to end through the editor's own commands: brought in,
//! refused, given its size, worked out, checked, corrected, adopted, taken
//! again after somebody changed the scene, undone, saved and opened again.

use blockloom_app::{AppHandle, Backend};
use blockloom_capture::camera::{Lens, Pose};
use blockloom_capture::fixture;
use glam::DVec3;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

struct Editor {
    backend: Backend,
    home: PathBuf,
}

impl Editor {
    fn new() -> Self {
        let home = std::env::temp_dir().join(format!("blockloom-captures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        // SAFETY: this test binary runs one test, before any other thread.
        unsafe {
            std::env::set_var("BLOCKLOOM_DATA_DIR", &home);
        }
        let projects = home.join("projects");
        let backend = Backend::start(AppHandle::new(|_| {}));
        let editor = Self { backend, home };
        editor.run(
            "create_project",
            json!({"name": "Yard", "location": projects, "mode": "ThreeD"}),
        );
        editor
    }

    fn dir(&self) -> PathBuf {
        self.home.join("projects/Yard")
    }

    fn run(&self, command: &str, args: Value) -> Value {
        self.backend
            .dispatch(command, args.clone())
            .unwrap_or_else(|e| panic!("{command} {args}: {e}"))
    }

    fn refuse(&self, command: &str, args: Value) -> String {
        match self.backend.dispatch(command, args.clone()) {
            Err(why) => why,
            Ok(got) => panic!("{command} {args} went through: {got}"),
        }
    }

    fn actors(&self) -> Vec<Value> {
        let state = self.run("get_state", json!({}));
        state["project"]["actors"].as_array().unwrap().clone()
    }

    fn actor(&self, name: &str) -> Option<Value> {
        self.actors().into_iter().find(|a| a["name"] == name)
    }
}

fn part<'a>(actor: &'a Value, name: &str) -> &'a Value {
    let all = actor["components"].as_array().unwrap();
    all.iter()
        .find(|c| c["component"] == name)
        .unwrap_or(&Value::Null)
}

/// How much smaller than it is the tool that placed the photos thought the
/// place to be.
const SHRUNK: f64 = 0.37;

/// Photos, depth maps and a camera list, as another tool would leave them.
fn shoot(folder: &Path, poses: &[(usize, Pose)], lens: &Lens) -> Vec<PathBuf> {
    std::fs::create_dir_all(folder).unwrap();
    let place = fixture::workshop();
    let mut files = Vec::new();
    let mut frames = Vec::new();
    for (n, pose) in poses {
        let view = place.view(&format!("s{n}"), *pose, lens, 3, 5.0);
        let photo = view.photo.as_ref().unwrap();
        let raw: Vec<u8> = photo.rgb.iter().flatten().copied().collect();
        let file = folder.join(format!("shot{n:02}.png"));
        image::RgbImage::from_raw(photo.size[0], photo.size[1], raw)
            .unwrap()
            .save(&file)
            .unwrap();
        files.push(file);
        // In the lengths of the poses, a ten thousandth of one a step.
        let depth = view.depth.as_ref().unwrap();
        let steps = depth
            .metres
            .iter()
            .map(|m| (f64::from(*m) * SHRUNK * 1e4).round() as u16)
            .collect();
        let file = folder.join(format!("shot{n:02}-depth.png"));
        image::ImageBuffer::<image::Luma<u16>, Vec<u16>>::from_raw(
            depth.size[0],
            depth.size[1],
            steps,
        )
        .unwrap()
        .save(&file)
        .unwrap();
        files.push(file);
        // These lists look along -Z with Y up.
        let flip = glam::DMat3::from_diagonal(DVec3::new(1.0, -1.0, -1.0));
        let m = glam::DMat3::from_quat(pose.turn) * flip;
        let row = |k: usize| json!([m.x_axis[k], m.y_axis[k], m.z_axis[k], pose.at[k] * SHRUNK]);
        frames.push(json!({
            "file_path": format!("images/shot{n:02}.png"),
            "transform_matrix": [row(0), row(1), row(2), [0.0, 0.0, 0.0, 1.0]],
        }));
    }
    let list = json!({
        "w": lens.size[0], "h": lens.size[1],
        "fl_x": lens.focal[0], "fl_y": lens.focal[1],
        "cx": lens.centre[0], "cy": lens.centre[1],
        "frames": frames,
    });
    let file = folder.join("transforms.json");
    std::fs::write(&file, list.to_string()).unwrap();
    files.push(file);
    files
}

#[test]
fn a_captured_place_becomes_a_scene_and_stays_its_authors() {
    let editor = Editor::new();
    let lens = Lens::flat("l", [240, 180], 165.0);
    let poses: Vec<(usize, Pose)> = fixture::workshop_poses(28)
        .into_iter()
        .enumerate()
        .collect();
    let (later, first): (Vec<_>, Vec<_>) = poses
        .iter()
        .copied()
        .partition(|(n, _)| [2, 9, 16].contains(n));
    let raw = editor.home.join("camera");
    let files = shoot(&raw.join("first"), &first, &lens);

    let made = editor.run("create_capture", json!({"name": "Old Workshop"}));
    let path = made["capture"].as_str().unwrap().to_owned();
    assert_eq!(
        path,
        "references/captures/old-workshop/old-workshop.blockcapture"
    );
    let on = |command: &str, mut args: Value| {
        args["capture"] = path.clone().into();
        editor.run(command, args)
    };
    let not = |command: &str, mut args: Value| {
        args["capture"] = path.clone().into();
        editor.refuse(command, args)
    };

    // What can't be used is refused, and leaves nothing behind.
    let broken = raw.join("broken.png");
    std::fs::write(&broken, b"\x89PNG\r\n\x1a\nnot really").unwrap();
    assert!(
        not(
            "add_capture_files",
            json!({"files": [broken], "about": {"focal": 100}})
        )
        .contains("broken.png")
    );
    let grey = raw.join("flat-depth.png");
    image::GrayImage::new(8, 8).save(&grey).unwrap();
    assert!(
        not(
            "add_capture_files",
            json!({"files": [grey], "about": {"focal": 10}})
        )
        .contains("16-bit")
    );
    assert!(not("add_capture_files", json!({"files": [files[0]]})).contains("focal length"));
    assert!(not("add_capture_files", json!({"files": [raw.join("first")]})).contains("not a file"));
    assert!(not("work_out_capture", json!({})).contains("whose capture"));
    let folder = editor.dir().join("references/captures/old-workshop");
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);

    let told = on(
        "add_capture_files",
        json!({"files": files, "about": {"step": 1e-4, "off": 0.003 / SHRUNK}}),
    );
    println!("{told}");
    let read = on("read_capture", json!({}));
    assert_eq!(
        read["document"]["shots"].as_array().unwrap().len(),
        first.len()
    );
    assert_eq!(read["calibration"]["size"]["holds"], false);
    assert!(not("add_capture_files", json!({"files": [files[0]]})).contains("already here"));
    // A document can't be made to reach for another file.
    let mut shots = read["document"]["shots"].clone();
    shots[0]["photo"]["file"] = "../../../project.json".into();
    assert!(
        not("edit_capture", json!({"change": {"shots": shots}})).contains("isn't")
            || !folder.join("x").exists()
    );
    let mut shots = read["document"]["shots"].clone();
    shots[0]["photo"]["file"] = "photos/other.png".into();
    assert!(not("edit_capture", json!({"change": {"shots": shots}})).contains("wasn't brought in"));

    on(
        "edit_capture",
        json!({"change": {"leave": {"basis": "Synthetic", "note": "Drawn for a test", "share": true}, "cell": 0.04}}),
    );
    let why = not("work_out_capture", json!({}));
    assert!(why.contains("measure"), "{why}");

    // Marks at corners whose place is known, and lengths between them.
    let corners = [
        ("a", [-3.0, 0.0, 2.2]),
        ("b", [3.0, 0.0, 2.2]),
        ("c", [-3.0, 0.0, -2.2]),
        ("d", [-3.0, 2.7, -2.2]),
        ("e", [3.0, 0.0, 0.15]),
        ("f", [3.0, 2.1, 0.15]),
        ("g", [3.0, 2.1, 1.25]),
    ];
    let place = fixture::workshop();
    let mut marks = Vec::new();
    for (id, at) in corners {
        let at = DVec3::from(at);
        let mut seen = Vec::new();
        for (n, pose) in &first {
            let way = at - pose.at;
            let hidden = place
                .hit(pose.at, way.normalize(), 20.0)
                .is_some_and(|h| h.far < way.length() - 0.05);
            let px = lens.see(pose.within(at)).filter(|p| lens.holds(*p));
            if let Some(px) = px.filter(|_| !hidden) {
                seen.push(json!([format!("shot{n:02}"), [px.x.round(), px.y.round()]]));
            }
        }
        assert!(seen.len() >= 2, "{id} is seen {} times", seen.len());
        marks.push(json!({"id": id, "name": id, "seen": seen}));
    }
    let far = |a: usize, b: usize| DVec3::from(corners[a].1).distance(DVec3::from(corners[b].1));
    let ruler = |id: &str, a: usize, b: usize, check: bool| json!({"id": id, "from": corners[a].0, "to": corners[b].0, "metres": far(a, b), "check": check});
    on(
        "edit_capture",
        json!({"change": {
            "marks": marks,
            "rulers": [ruler("long", 0, 1, false), ruler("tall", 4, 5, false), ruler("door", 5, 6, true)],
            "level": {"from": "Marks", "marks": ["a", "b", "c", "e"]},
        }}),
    );
    let read = on("read_capture", json!({}));
    let size = &read["calibration"]["size"];
    for mark in read["calibration"]["marks"].as_array().unwrap() {
        println!("{mark}");
    }
    println!("{}", read["calibration"]["rulers"]);
    assert_eq!(size["holds"], true, "{size}");
    assert!((read["calibration"]["scale"].as_f64().unwrap() * SHRUNK - 1.0).abs() < 0.01);
    let holds: Vec<Value> = [5, 12, 20, 24]
        .iter()
        .map(|n| json!(format!("shot{n:02}")))
        .collect();
    let mut shots = read["document"]["shots"].clone();
    for shot in shots.as_array_mut().unwrap() {
        if holds.contains(&shot["id"]) {
            shot["held"] = true.into();
        }
    }
    on(
        "edit_capture",
        json!({"change": {"shots": shots}, "revision": read["revision"]}),
    );
    assert!(
        not(
            "edit_capture",
            json!({"change": {"cell": 0.05}, "revision": read["revision"]})
        )
        .contains("meanwhile")
    );

    let worked = on("work_out_capture", json!({}));
    let pieces = worked["pieces"].as_array().unwrap();
    for p in pieces {
        println!(
            "{} {} {} {} at {} {}",
            p["id"], p["form"], p["skip"], p["seen"], p["at"], p["notes"]
        );
    }
    let near = |at: [f64; 3]| {
        let far = |p: &Value| {
            let v = |k: usize| {
                (p["lo"][k].as_f64().unwrap() + p["hi"][k].as_f64().unwrap()) / 2.0 - at[k]
            };
            v(0).hypot(v(1)).hypot(v(2))
        };
        pieces
            .iter()
            .min_by(|a, b| far(a).total_cmp(&far(b)))
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (crated, drum, tin) = (
        near([1.35, 0.25, -0.9]),
        near([-0.5, 0.44, 1.45]),
        near([0.0, 1.0, -1.8]),
    );
    let checked = on("check_capture", json!({}));
    println!("{checked:#}");
    assert_eq!(checked["held"].as_array().unwrap().len(), holds.len());
    for held in checked["held"].as_array().unwrap() {
        assert!(held["right"].as_f64().unwrap() > 0.85, "{held}");
        assert!(
            held["color"].as_f64().unwrap() > held["blank"].as_f64().unwrap() + 5.0,
            "{held}"
        );
    }
    let clear = |c: &Value| {
        c["passages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["way"]["Clear"].is_object())
            .count()
    };
    assert!(clear(&checked) >= 1);
    let looked = on(
        "view_capture",
        json!({"look": {"mode": "look", "shot": "shot05", "size": [240, 180], "pick": [120.0, 90.0]}}),
    );
    assert!(looked["png"].as_str().unwrap().len() > 1000 && looked["pick"]["at"].is_array());

    // Its author names things, says what they are for and leaves one out.
    on(
        "edit_capture",
        json!({"change": {"decisions": {
            &crated: {"name": "Crate", "role": "Loose", "mass": 12.0, "grab": true},
            &drum: {"name": "Drum", "role": "Loose"},
            &tin: {"name": "Tin", "fill": true},
        }}}),
    );
    let stale = worked["revision"].clone();
    assert!(not("adopt_capture", json!({"revision": stale})).contains("meanwhile"));
    let now = on("read_capture", json!({}))["revision"].clone();
    let plan = on("adopt_capture", json!({"revision": now, "plan": true}));
    assert!(editor.actor("Crate").is_none());
    let before = editor.actors().len();
    let adopted = on("adopt_capture", json!({"revision": now}));
    assert_eq!(plan["counts"], adopted["counts"]);
    println!("{}", adopted["summary"]);
    let count = editor.actors().len();
    assert!(count > before + 8);
    let owner = adopted["actor"].as_str().unwrap().to_owned();
    let crate_actor = editor.actor("Crate").unwrap();
    assert_eq!(part(&crate_actor, "Parent")["parent"], owner);
    assert_eq!(
        part(&crate_actor, "Rigidbody")["rigidbody"]["mass"]["mass"],
        12.0
    );
    assert!(part(&crate_actor, "Grabbable").is_object());
    let texture = part(&crate_actor, "Material")["material"]["albedo_texture"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        texture.starts_with("assets/captured/old-workshop/")
            && editor.dir().join(&texture).is_file()
    );
    let model = part(&crate_actor, "Look")["visual"]["path"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(editor.dir().join(&model).is_file());
    assert!(
        editor
            .run("problems", json!({}))
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["source"] != "captures")
    );

    // Somebody works on the scene: moves the crate, paints on the drum's
    // texture and deletes the tin.
    let id = crate_actor["id"].clone();
    editor.run(
        "set_actor_placement",
        json!({"actorId": id, "placement": {"position": [0.5, 0.25, 0.2]}}),
    );
    let moved = part(&editor.actor("Crate").unwrap(), "Place").clone();
    let drum_actor = editor.actor("Drum").unwrap();
    let painted = part(&drum_actor, "Material")["material"]["albedo_texture"]
        .as_str()
        .unwrap()
        .to_owned();
    std::fs::write(editor.dir().join(&painted), b"painted by hand").unwrap();
    editor.run(
        "remove_actor",
        json!({"actorId": editor.actor("Tin").unwrap()["id"]}),
    );

    // More shots of the same place.
    let more = shoot(&raw.join("later"), &later, &lens);
    on(
        "add_capture_files",
        json!({"files": more, "about": {"step": 1e-4, "off": 0.003 / SHRUNK}}),
    );
    let again = on("work_out_capture", json!({}));
    let names: Vec<&Value> = again["pieces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| &p["name"])
        .collect();
    assert!(
        names.contains(&&json!("Crate")) && names.contains(&&json!("Drum")),
        "{names:?}"
    );
    let plan = on(
        "adopt_capture",
        json!({"revision": again["revision"], "plan": true}),
    );
    println!("{}", plan["summary"]);
    on("adopt_capture", json!({"revision": again["revision"]}));
    let plan = on(
        "adopt_capture",
        json!({"revision": again["revision"], "plan": true}),
    );
    assert_eq!(plan["changes"], false, "{plan:#}");
    assert!(editor.actor("Tin").is_none());
    let now = editor.actor("Crate").unwrap();
    assert_eq!(part(&now, "Place"), &moved);
    assert_eq!(now["id"], id);
    assert_eq!(
        std::fs::read(editor.dir().join(&painted)).unwrap(),
        b"painted by hand"
    );

    // One undo takes the whole of it back, and one redo brings it again.
    let after = editor.actors();
    editor.run("undo", json!({}));
    assert_ne!(editor.actors(), after);
    assert_eq!(part(&editor.actor("Crate").unwrap(), "Place"), &moved);
    editor.run("redo", json!({}));
    assert_eq!(editor.actors(), after);

    // Saved, closed and opened again, there is nothing new to adopt.
    editor.run("close_project", json!({}));
    editor.run("open_project", json!({"path": editor.dir()}));
    assert_eq!(editor.actors(), after);
    let plan = on(
        "adopt_capture",
        json!({"revision": again["revision"], "plan": true}),
    );
    assert_eq!(plan["changes"], false, "{plan:#}");

    // A raw file that isn't what it was is told apart.
    let photo = folder.join("photos/shot00.png");
    let own = std::fs::read(&photo).unwrap();
    std::fs::write(
        &photo,
        std::fs::read(folder.join("photos/shot01.png")).unwrap(),
    )
    .unwrap();
    on("edit_capture", json!({"change": {"cell": 0.041}}));
    assert!(not("work_out_capture", json!({})).contains("not the file that was brought in"));
    std::fs::write(&photo, own).unwrap();
    on("undo_capture", json!({}));
    assert_eq!(on("read_capture", json!({}))["document"]["cell"], 0.04);

    // The raw files go when their author says so. What was made stays.
    on("delete_capture", json!({}));
    assert!(!folder.exists());
    assert_eq!(editor.actors(), after);
    let _ = std::fs::remove_dir_all(&editor.home);
}

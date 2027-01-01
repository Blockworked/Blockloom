//! Texture sets end to end: a folder of maps becomes a material an actor
//! wears, comes back after a reopen without that folder, and is made again
//! around what its author changed. What goes wrong leaves nothing behind.

use blockloom_app::{AppHandle, Backend};
use blockloom_core::texture_set::look::Picture;
use blockloom_core::texture_set::{Green, Role, fixture};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

struct Desk {
    backend: Backend,
    /// The project's folder.
    dir: PathBuf,
    /// Somewhere else, where maps were downloaded to.
    maps: PathBuf,
}

fn desk(name: &str) -> Desk {
    static DATA: OnceLock<PathBuf> = OnceLock::new();
    let data = DATA.get_or_init(|| {
        let name = format!("blockloom-textures-{}", uuid::Uuid::new_v4().simple());
        let data = std::env::temp_dir().join(name);
        std::fs::create_dir_all(data.join("projects")).unwrap();
        unsafe {
            std::env::set_var("BLOCKLOOM_DATA_DIR", &data);
        }
        data
    });
    let backend = Backend::start(AppHandle::new(|_| {}));
    let maps = data.join(format!("downloads-{name}"));
    std::fs::create_dir_all(&maps).unwrap();
    let projects = data.join("projects");
    let desk = Desk {
        backend,
        dir: projects.join(name),
        maps,
    };
    desk.run(
        "create_project",
        json!({"name": name, "location": projects, "mode": "ThreeD"}),
    );
    desk
}

impl Desk {
    fn ask(&self, command: &str, args: Value) -> Result<Value, String> {
        self.backend.dispatch(command, args)
    }

    fn run(&self, command: &str, args: Value) -> Value {
        self.ask(command, args.clone())
            .unwrap_or_else(|e| panic!("{command} {args}: {e}"))
    }

    fn actor(&self, name: &str) -> String {
        let id = self.run("add_actor", json!({"shape": "Cuboid", "name": name}));
        id.as_str().unwrap().to_string()
    }

    fn component(&self, id: &str, kind: &str) -> Option<Value> {
        let state = self.run("get_state", json!({}));
        let actors = state["project"]["actors"].as_array().unwrap().clone();
        let actor = actors.into_iter().find(|a| a["id"] == id).unwrap();
        let all = actor["components"].as_array().unwrap().clone();
        all.into_iter().find(|c| c["component"] == kind)
    }

    fn material(&self, id: &str) -> Value {
        self.component(id, "Material").unwrap()["material"].clone()
    }

    fn lay(&self, files: &[(&str, Role)], maps: &fixture::Maps) {
        for (name, role) in files {
            std::fs::write(self.maps.join(name), maps[role].png().unwrap()).unwrap();
        }
    }

    /// The only set the downloads hold.
    fn found(&self) -> Value {
        let found = self.run("find_texture_sets", json!({"paths": [self.maps]}));
        assert_eq!(found["sets"].as_array().unwrap().len(), 1, "{found}");
        found["sets"][0].clone()
    }

    fn picture(&self, path: &str) -> Picture {
        Picture::read(path, &std::fs::read(self.dir.join(path)).unwrap()).unwrap()
    }

    /// Every file of the project but its caches, by what it holds.
    fn files(&self) -> BTreeMap<String, Vec<u8>> {
        fn walk(at: &Path, root: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for entry in std::fs::read_dir(at).unwrap().flatten() {
                let path = entry.path();
                let name = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                if name == ".blockloom" {
                    continue;
                }
                if path.is_dir() {
                    walk(&path, root, out);
                } else {
                    out.insert(name, std::fs::read(&path).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.dir, &self.dir, &mut out);
        out
    }

    fn index_id(&self, path: &str) -> String {
        let index = blockloom_core::resources::ResourceIndex::load(&self.dir);
        index
            .id_of(path)
            .unwrap_or_else(|| panic!("{path} has no id"))
            .to_string()
    }
}

const PLATES: [(&str, Role); 6] = [
    ("Plates_BaseColor.png", Role::BaseColor),
    ("Plates_NormalDX.png", Role::Normal),
    ("Plates_Roughness.png", Role::Roughness),
    ("Plates_Metallic.png", Role::Metallic),
    ("Plates_AmbientOcclusion.png", Role::AmbientOcclusion),
    ("Plates_Height.png", Role::Height),
];

#[test]
fn a_folder_of_maps_becomes_a_material_that_needs_the_folder_no_more() {
    let desk = desk("Create");
    let wall = desk.actor("Wall");
    let maps = fixture::plates(64, Green::DirectX);
    desk.lay(&PLATES, &maps);
    let before = desk.files();
    let found = desk.found();
    assert_eq!(found["ready"], true, "{}", found["issues"]);
    let mut set = found["set"].clone();
    assert_eq!(set["name"], "Plates");
    assert_eq!(set["normal"]["green"], "directx");
    assert_eq!(set["kept"][0]["role"], "height");
    set["coverage"] = json!([2.0, 2.0]);
    let drawn = desk.run("check_texture_set", json!({"set": set}))["drawn"].clone();
    let height = drawn
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["role"] == "height")
        .unwrap();
    assert_eq!(height["draws"], false);
    assert!(
        height["text"]
            .as_str()
            .unwrap()
            .contains("doesn't move the surface")
    );
    // Looking changes nothing.
    for look in [
        json!({"shape": "sphere"}),
        json!({"shape": "flat", "mute": ["normal"]}),
    ] {
        let seen = desk.run("view_texture_set", json!({"set": set, "look": look}));
        assert!(seen["png"].as_str().unwrap().len() > 1000);
    }
    assert_eq!(desk.files(), before);

    let made = desk.run(
        "create_texture_set",
        json!({"set": set, "actorId": wall, "white": true}),
    );
    let path = "assets/materials/Plates.blockmaterial";
    assert_eq!(made["material"], path);
    let material = desk.material(&wall);
    assert_eq!(
        material["albedo_texture"],
        "assets/materials/Plates/plates_color.png"
    );
    assert_eq!(material["tiling"], json!([0.5, 0.5]));
    assert_eq!(
        material["maps"],
        json!({"roughness": true, "metallic": true, "occlusion": true, "normal": "OpenGl",
               "upright": true, "object_space": true, "mipmaps": true})
    );
    assert_eq!(
        desk.component(&wall, "Look").unwrap()["visual"]["color"],
        "#FFFFFF"
    );
    // Pixel for pixel: color as it was, green turned once, each value in the
    // channel the player reads it from.
    let color = desk.picture("assets/materials/Plates/plates_color.png");
    let normal = desk.picture("assets/materials/Plates/plates_normal.png");
    let surface = desk.picture("assets/materials/Plates/plates_orm.png");
    let level = |v: f32| (v * 255.0).round() as i32;
    for (x, y) in [(3, 5), (20, 40), (63, 0), (31, 17)] {
        let n = (y * 64 + x) as usize * 3;
        let of = |role: Role, c: usize| i32::from(maps[&role].rgb[n + c]);
        for c in 0..3 {
            assert_eq!(level(color.at(x, y)[c]), of(Role::BaseColor, c));
        }
        let got = normal.at(x, y).map(level);
        assert_eq!(got[0], of(Role::Normal, 0));
        assert_eq!(got[1], 255 - of(Role::Normal, 1));
        assert_eq!(got[2], of(Role::Normal, 2));
        let got = surface.at(x, y).map(level);
        assert_eq!(got[0], of(Role::AmbientOcclusion, 0));
        assert_eq!(got[1], of(Role::Roughness, 0));
        assert_eq!(got[2], of(Role::Metallic, 0));
    }
    // Every original is kept as it came, and no file says where from.
    for (name, role) in PLATES {
        let kept = std::fs::read(desk.dir.join("references/textures/plates").join(name)).unwrap();
        assert_eq!(kept, maps[&role].png().unwrap());
        assert_eq!(std::fs::read(desk.maps.join(name)).unwrap(), kept);
    }
    let after = desk.files();
    let away = desk.maps.to_string_lossy().into_owned();
    for (name, bytes) in &after {
        let leak = bytes.windows(away.len()).any(|w| w == away.as_bytes());
        assert!(!leak, "{name} names a folder outside the project");
    }

    // One step back is as if it never was, and one forward has it all again.
    desk.run("undo", json!({}));
    let undone = desk.files();
    let names = |files: &BTreeMap<String, Vec<u8>>| files.keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(&undone), names(&before));
    assert!(
        desk.component(&wall, "Material")
            .is_none_or(|m| m["material"]["albedo_texture"] == "")
    );
    desk.run("redo", json!({}));
    assert_eq!(names(&desk.files()), names(&after));
    assert_eq!(desk.material(&wall), material);

    // The downloads go, the project opens again and still knows everything.
    std::fs::remove_dir_all(&desk.maps).unwrap();
    desk.run("save_project", json!({}));
    desk.run("close_project", json!({}));
    desk.run("open_project", json!({"path": desk.dir}));
    assert_eq!(desk.material(&wall), material);
    let read = desk.run("read_texture_set", json!({"path": path}));
    assert_eq!(read["users"], 1);
    for source in read["sources"].as_array().unwrap() {
        assert_eq!(source["standing"], "same");
        assert_eq!(source["originStanding"], "missing");
    }
    // Made again from its own copies, it comes to the same bytes.
    let again = desk.run("reimport_texture_set", json!({"path": path}));
    assert_eq!(again["changed"], json!([]), "{again}");
}

#[test]
fn made_again_it_keeps_its_name_its_followers_and_what_was_changed() {
    let desk = desk("Again");
    let (wall, door) = (desk.actor("Wall"), desk.actor("Door"));
    desk.lay(&PLATES, &fixture::plates(64, Green::DirectX));
    let set = desk.found()["set"].clone();
    let made = desk.run("create_texture_set", json!({"set": set, "actorId": wall}));
    let path = made["material"].as_str().unwrap().to_string();
    desk.run("assign_material", json!({"actorId": door, "path": path}));
    let put = |id: &str, at: &str, value: Value| {
        desk.run(
            "set_property",
            json!({"target": format!("actor:{id}/Material"), "path": format!("material.{at}"), "value": value}),
        );
    };
    // The author's own touch on the file, and one actor's on itself.
    put(&wall, "metallic", json!(0.5));
    put(&wall, "emissive_energy", json!(2.0));
    desk.run("apply_material", json!({"actorId": wall}));
    put(&door, "roughness", json!(0.25));
    let read = desk.run("read_texture_set", json!({"path": path}));
    assert_eq!(read["changed"], json!(["metallic"]));
    let ids = [path.as_str(), "assets/materials/Plates/plates_orm.png"].map(|p| desk.index_id(p));

    // The maps were painted over where they came from.
    let newer = fixture::distinct(64);
    desk.lay(&[("Plates_BaseColor.png", Role::BaseColor)], &newer);
    let read = desk.run("read_texture_set", json!({"path": path}));
    let source = read["sources"].as_array().unwrap().iter();
    let color = source.clone().find(|s| s["role"] == "base_color").unwrap();
    assert_eq!(
        (color["standing"].as_str(), color["originStanding"].as_str()),
        (Some("same"), Some("changed"))
    );
    let mut next = read["set"].clone();
    next["base_color"]["source"] = color["origin"].clone();
    next["coverage"] = json!([4.0, 4.0]);
    let done = desk.run("reimport_texture_set", json!({"path": path, "set": next}));
    assert_eq!(done["kept"], json!(["metallic"]), "{done}");
    assert_eq!(done["actors"], 2);
    for id in [&wall, &door] {
        let m = desk.material(id);
        assert_eq!(m["tiling"], json!([0.25, 0.25]));
        assert_eq!(
            (m["metallic"].as_f64(), m["emissive_energy"].as_f64()),
            (Some(0.5), Some(2.0))
        );
    }
    assert_eq!(desk.material(&door)["roughness"], 0.25, "the door's own");
    assert_eq!(desk.material(&wall)["roughness"], 1.0);
    let now = [path.as_str(), "assets/materials/Plates/plates_orm.png"].map(|p| desk.index_id(p));
    assert_eq!(now, ids, "the same files as far as anyone else can tell");
    let color = desk
        .picture("assets/materials/Plates/plates_color.png")
        .at(9, 9);
    assert_eq!((color[0] * 255.0).round() as u8, fixture::COLOR[0]);

    desk.run("undo", json!({}));
    let color = desk
        .picture("assets/materials/Plates/plates_color.png")
        .at(9, 9);
    assert_ne!((color[0] * 255.0).round() as u8, fixture::COLOR[0]);
    assert_eq!(desk.material(&wall)["tiling"], json!([1.0, 1.0]));
    desk.run("redo", json!({}));

    // A texture that moved is found where it is.
    desk.run(
        "create_asset_folder",
        json!({"parent": "assets", "name": "art"}),
    );
    desk.run(
        "move_asset",
        json!({"path": "assets/materials/Plates/plates_orm.png", "parent": "assets/art"}),
    );
    assert_eq!(
        desk.material(&wall)["roughness_texture"],
        "assets/art/plates_orm.png"
    );
    let read = desk.run("read_texture_set", json!({"path": path}));
    assert_eq!(read["changed"], json!(["metallic"]), "a move is no change");
    let mut next = read["set"].clone();
    next["roughness"]["invert"] = json!(true);
    let done = desk.run("reimport_texture_set", json!({"path": path, "set": next}));
    assert!(desk.dir.join("assets/art/plates_orm.png").is_file());
    assert!(
        !desk
            .dir
            .join("assets/materials/Plates/plates_orm.png")
            .exists()
    );
    assert_eq!(done["changed"].as_array().unwrap().len(), 2, "{done}");

    // One somebody painted on is asked about.
    let orm = desk.dir.join("assets/art/plates_orm.png");
    let own = fixture::distinct(64)[&Role::Packed].png().unwrap();
    std::fs::write(&orm, &own).unwrap();
    let before = desk.files();
    let why = desk
        .ask("reimport_texture_set", json!({"path": path}))
        .unwrap_err();
    assert!(why.contains("plates_orm.png changed since"), "{why}");
    assert_eq!(desk.files(), before);
    let kept = desk.run(
        "reimport_texture_set",
        json!({"path": path, "edited": "keep"}),
    );
    assert_eq!(kept["keptTextures"], json!(["assets/art/plates_orm.png"]));
    assert_eq!(std::fs::read(&orm).unwrap(), own);
    desk.run(
        "reimport_texture_set",
        json!({"path": path, "edited": "replace"}),
    );
    assert_ne!(std::fs::read(&orm).unwrap(), own);
    desk.run("undo", json!({}));
    assert_eq!(
        std::fs::read(&orm).unwrap(),
        own,
        "undo brings the painting back"
    );
}

#[test]
fn what_goes_wrong_leaves_the_project_as_it_was() {
    let desk = desk("Wrong");
    let wall = desk.actor("Wall");
    let maps = fixture::plates(64, Green::OpenGl);
    desk.lay(
        &[
            ("Plates_BaseColor.png", Role::BaseColor),
            ("Plates_Normal.png", Role::Normal),
            ("Plates_R.png", Role::Roughness),
        ],
        &maps,
    );
    desk.run("save_project", json!({}));
    let before = desk.files();
    let same = |what: &str| assert_eq!(desk.files(), before, "{what}");
    let found = desk.found();
    // A name that says too little is asked about, never guessed.
    assert_eq!(found["ready"], false);
    let set = found["set"].clone();
    let create = |set: &Value| desk.ask("create_texture_set", json!({"set": set, "actorId": wall}));
    let why = create(&set).unwrap_err();
    assert!(
        why.contains("fit OpenGL") && why.contains("confirm \"name:roughness:Plates_R.png\""),
        "{why}"
    );
    same("questions left open");
    let mut good = set.clone();
    good["normal"]["green"] = json!("opengl");
    good["confirmed"] = json!(["name:roughness:Plates_R.png"]);

    // A file that is no picture, and one that went.
    std::fs::write(
        desk.maps.join("Plates_Metallic.png"),
        b"\x89PNG\r\n\x1a\nnothing",
    )
    .unwrap();
    let mut bad = good.clone();
    bad["metallic"] = json!({"source": desk.maps.join("Plates_Metallic.png"), "channel": "r"});
    assert!(create(&bad).unwrap_err().contains("can't be read"));
    bad["metallic"]["source"] = json!(desk.maps.join("Gone.png"));
    assert!(create(&bad).unwrap_err().contains("isn't there any more"));
    same("files that can't be read");

    // A write that can't land: a file stands where a folder has to go.
    std::fs::create_dir_all(desk.dir.join("assets/materials")).unwrap();
    std::fs::write(desk.dir.join("assets/materials/Plates"), "in the way").unwrap();
    let blocked = desk.files();
    let why = create(&good).unwrap_err();
    assert!(why.contains("Nothing was changed"), "{why}");
    let after = desk.files();
    assert_eq!(
        after.keys().collect::<Vec<_>>(),
        blocked.keys().collect::<Vec<_>>()
    );
    assert!(desk.component(&wall, "Material").is_none());
    std::fs::remove_file(desk.dir.join("assets/materials/Plates")).unwrap();

    // Called off halfway.
    let big = fixture::plates(1024, Green::OpenGl);
    desk.lay(&[("Plates_BaseColor.png", Role::BaseColor)], &big);
    let stopped = std::thread::scope(|scope| {
        let work = scope.spawn(|| create(&good));
        while !work.is_finished() {
            desk.run("cancel_texture_set", json!({}));
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        work.join().unwrap()
    });
    assert_eq!(stopped.unwrap_err(), "Stopped. Nothing was changed.");
    assert!(!desk.dir.join("references").exists());
    assert!(desk.component(&wall, "Material").is_none());

    // And then it works.
    create(&good).unwrap();
    // A material whose own copies went says so and stays as it is.
    let path = "assets/materials/Plates.blockmaterial";
    std::fs::remove_dir_all(desk.dir.join("references/textures/plates")).unwrap();
    let held = desk.files();
    assert!(
        desk.ask("reimport_texture_set", json!({"path": path}))
            .is_err()
    );
    assert_eq!(desk.files(), held);
    let read = desk.run("read_texture_set", json!({"path": path}));
    assert_eq!(read["sources"][0]["standing"], "missing");
    assert_eq!(read["sources"][0]["originStanding"], "same");
}

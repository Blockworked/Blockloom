//! Read-only project compatibility fixtures.
//!
//! Opening never writes: a supported project opens, and an unsupported nested
//! scene record is refused with the scene file, the expected member and a
//! safe next action. Every fixture's bytes must stay identical on refusal.

use blockloom_core::project;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/compat")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(relative, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

#[test]
fn current_interface_project_opens_without_rewriting_files() {
    blockloom_core::init();
    let work = std::env::temp_dir().join(format!(
        "blockloom-compat-current-{}",
        uuid::Uuid::new_v4().simple()
    ));
    copy_dir(&fixtures().join("current-interface"), &work);
    let before = snapshot(&work);
    let opened = project::read_project_dir(&work).unwrap();
    assert_eq!(opened.name, "Compat");
    assert_eq!(opened.scenes.len(), 1);
    assert_eq!(snapshot(&work), before);
}

#[test]
fn unsupported_nested_interface_names_file_field_and_safe_action_without_rewriting() {
    blockloom_core::init();
    let work = std::env::temp_dir().join(format!(
        "blockloom-compat-unsupported-{}",
        uuid::Uuid::new_v4().simple()
    ));
    copy_dir(&fixtures().join("unsupported-interface-document"), &work);
    let before = snapshot(&work);
    let error = project::read_project_dir(&work).unwrap_err();
    assert!(
        error.contains("assets/scenes/Scene 1.blockscene"),
        "error must name the scene file: {error}"
    );
    assert!(
        error.contains("screen"),
        "error must name the expected member: {error}"
    );
    assert!(
        error.contains("not changed"),
        "error must say the file was left untouched and what to do: {error}"
    );
    assert_eq!(snapshot(&work), before);
}

fn folder(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "blockloom-compat-{name}-{}",
        uuid::Uuid::new_v4().simple()
    ))
}

fn star_system() -> project::Project {
    use blockloom_core::{physics::sample, scene::Mode};
    sample::build("star-system", "Star", Mode::ThreeD).unwrap()
}

fn document(work: &Path) -> (PathBuf, serde_json::Value) {
    let file = work.join("project.blockloom");
    let text = std::fs::read_to_string(&file).unwrap();
    (file, serde_json::from_str(&text).unwrap())
}

#[test]
fn a_star_system_comes_back_as_it_was_saved_and_leaves_nothing_when_it_goes() {
    blockloom_core::init();
    let work = folder("star");
    let mut made = star_system();
    project::save_project(&made, &work).unwrap();
    let opened = project::read_project_dir(&work).unwrap();
    assert_eq!(opened.celestial, made.celestial);
    assert_eq!(opened.planets, made.planets);
    // Where no older reader looks past it: an object it has no name for.
    let (_, saved) = document(&work);
    assert!(
        saved["systems"]["celestial"].is_object(),
        "{}",
        saved["systems"]
    );
    assert!(saved.get("celestial").is_none());

    // Off, it is kept whole, and a game built from it has nothing of it.
    made.celestial.as_mut().unwrap().on = false;
    project::save_project(&made, &work).unwrap();
    let opened = project::read_project_dir(&work).unwrap();
    assert_eq!(opened.celestial, made.celestial);
    let pack = blockloom_core::pack::GamePack::new(opened);
    assert_eq!(pack.pack, 14);
    assert_eq!(pack.project.celestial, None);

    // Out, the files are the ones of a project that never had one.
    made.celestial = None;
    let plain = folder("plain");
    project::save_project(&made, &work).unwrap();
    project::save_project(&made, &plain).unwrap();
    let (_, without) = document(&work);
    let (_, never) = document(&plain);
    assert_eq!(without["systems"], never["systems"]);
    assert_eq!(without["physics"], never["physics"]);
    assert!(
        !snapshot(&work)["project.blockloom"]
            .windows(9)
            .any(|w| w == b"celestial")
    );
}

#[test]
fn a_star_system_nobody_here_knows_is_refused_and_left_alone() {
    blockloom_core::init();
    type Break = (&'static str, fn(&mut serde_json::Value));
    let breaks: [Break; 4] = [
        ("format 9", |s| s["celestial"]["format"] = 9.into()),
        ("wobble", |s| {
            s["celestial"]["bodies"][0]["wobble"] = 1.into()
        }),
        ("null", |s| s["celestial"] = serde_json::Value::Null),
        ("checkpoint", |s| s["checkpoint"] = serde_json::json!({})),
    ];
    for (word, wrong) in breaks {
        let work = folder("odd-star");
        project::save_project(&star_system(), &work).unwrap();
        let (file, mut saved) = document(&work);
        wrong(&mut saved["systems"]);
        std::fs::write(&file, saved.to_string()).unwrap();
        let before = snapshot(&work);
        let why = project::read_project_dir(&work).unwrap_err();
        assert!(why.contains("project.blockloom"), "{word}: {why}");
        assert_eq!(snapshot(&work), before, "{word}");
    }
}

#[test]
fn a_game_says_with_its_number_that_bodies_move_themselves() {
    blockloom_core::init();
    let pack = blockloom_core::pack::GamePack::new(star_system());
    assert_eq!(pack.pack, 15);
    let text = serde_json::to_string(&pack).unwrap();
    let back = blockloom_core::pack::GamePack::from_json(&text, "game").unwrap();
    assert_eq!(back.project.celestial, pack.project.celestial);
    // One that lies about it either way is refused.
    for (number, strip) in [(14, false), (15, true)] {
        let mut odd: serde_json::Value = serde_json::from_str(&text).unwrap();
        odd["pack"] = number.into();
        if strip {
            odd["project"].as_object_mut().unwrap().remove("celestial");
            if let Some(s) = odd["project"]["systems"].as_object_mut() {
                s.remove("celestial");
            }
        }
        assert!(
            blockloom_core::pack::GamePack::from_json(&odd.to_string(), "game").is_err(),
            "{number}"
        );
    }
}

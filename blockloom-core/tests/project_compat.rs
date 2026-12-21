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

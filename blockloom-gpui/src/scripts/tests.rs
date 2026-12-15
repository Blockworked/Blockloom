use super::{
    dispatch,
    model::{Target, caret, editable, prefix},
};
use blockloom_app::{AppHandle, Backend};
use serde_json::{Value, json};

#[test]
fn positions_and_suggestions_count_utf16_editor_offsets() {
    let code = "let φ = '🌱';\nme.change_position";
    let start = "let φ = '🌱';\n".encode_utf16().count();
    assert_eq!(caret(code, 2, 1), start);
    assert_eq!(caret(code, 1, 11), "let φ = '🌱".encode_utf16().count());
    assert_eq!(caret(code, 1, 900), start - 1);
    assert_eq!(caret(code, 99, 7), code.encode_utf16().count());
    assert_eq!(prefix(code, start + 9), "change");
    assert_eq!(prefix("\n  symbols::actors::H", 99), "symbols::actors::H");
    assert_eq!(prefix("🌱", 1), "");
}

#[test]
fn large_scripts_go_to_the_external_editor() {
    assert!(editable(&blockloom_core::script::starter("Hero")).is_ok());
    assert!(editable(&"x".repeat(256 * 1024 + 1)).is_err());
    assert!(editable(&"foo\n".repeat(2501)).is_err());
}

#[test]
fn scripts_persist_and_reorder_without_overwriting_external_edits() {
    const CHILD: &str = "BLOCKLOOM_GPUI_SCRIPT_TEST";
    let Some(dir) = std::env::var_os(CHILD) else {
        let root = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, root.path())
            .env("HOME", root.path())
            .env("BLOCKLOOM_DATA_DIR", root.path())
            .status()
            .unwrap();
        assert!(status.success());
        assert!(root.path().join("Scripted/assets/scripts").is_dir());
        return;
    };
    let root = std::path::Path::new(&dir);
    let backend = Backend::start(AppHandle::new(|_| {}));
    backend
        .dispatch(
            "create_project",
            json!({"name":"Scripted","mode":"TwoD","location":root}),
        )
        .unwrap();
    backend
        .dispatch("add_actor", json!({"name":"Robot","shape":"Circle"}))
        .unwrap();
    let selected = || Target::selected(&backend.dispatch("get_state", json!({})).unwrap()).unwrap();
    let target = selected();
    let run = |name: &str, mut args: Value| {
        args["actorId"] = json!(target.id);
        args["_folder"] = json!(target.folder);
        dispatch(&backend, name, args)
    };
    let first = run("create_script", json!({})).unwrap();
    let second = run("add_script", json!({})).unwrap();
    assert_ne!(first, second);
    run("move_script", json!({"path":second,"index":0})).unwrap();
    assert_eq!(json!(selected().paths), json!([second, first]));
    let read = || run("read_script", json!({"path":first}));
    let initial = read().unwrap();
    assert!(initial.as_str().unwrap().contains("blockloom::export!"));
    let new_text = "// changed in GPUI\n";
    run(
        "write_script",
        json!({"path":first,"_expected":initial,"source":new_text}),
    )
    .unwrap();
    assert_eq!(read().unwrap(), new_text);
    assert!(dispatch(&backend,"write_script",json!({"_folder":"another","path":first,"actorId":target.id,"source":"bad","_expected":new_text})).is_err());
    let file = root.join("Scripted").join(first.as_str().unwrap());
    std::fs::write(&file, "// edited in IDE").unwrap();
    assert!(
        run(
            "write_script",
            json!({"path":first,"_expected":new_text,"source":"bad"})
        )
        .unwrap_err()
        .contains("changed on disk")
    );
    assert_eq!(read().unwrap(), "// edited in IDE");
    #[cfg(unix)]
    {
        let elsewhere = root.join("other.rs");
        std::fs::rename(&file, &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
        assert!(read().unwrap_err().contains("symbolic link"));
        std::fs::remove_file(&file).unwrap();
        std::fs::rename(&elsewhere, &file).unwrap();
    }
    run("remove_script", json!({"path":first})).unwrap();
    assert!(read().is_err());
    assert_eq!(std::fs::read_to_string(file).unwrap(), "// edited in IDE");
    assert_eq!(json!(selected().paths), json!([second]));
}

use super::{Appearance, Paths, android, crash};
use std::{env, process::Command};

#[test]
fn inherited_theme_tracks_the_os_and_overrides_stay_fixed() {
    for system in [false, true] {
        assert_eq!(Appearance::System.is_dark(system), system);
        assert!(Appearance::Dark.is_dark(system));
        assert!(!Appearance::Light.is_dark(system));
    }
}

#[test]
fn paths_preserve_license_choice_and_validate_directories() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().to_string_lossy().into_owned();
    let old = android::AppConfig {
        licenses_accepted: true,
        ..Default::default()
    };
    let paths = Paths([format!(" {dir}/new "), dir.clone()]);
    let updated = paths.resolve(old.clone()).unwrap();
    assert!(updated.licenses_accepted);
    assert_eq!(updated.ndk_path.as_deref(), Some(root.path()));
    assert_eq!(updated.sdk_path.unwrap(), root.path().join("new"));
    assert!(
        Paths([String::new(), format!("{dir}/absent")])
            .resolve(old.clone())
            .is_err()
    );
    let file = root.path().join("file");
    std::fs::write(&file, "").unwrap();
    assert!(
        Paths([file.display().to_string(), String::new()])
            .resolve(old.clone())
            .is_err()
    );
    assert_eq!(
        Paths([String::new(), String::new()])
            .resolve(old.clone())
            .unwrap(),
        old
    );
}

#[test]
fn preferences_survive_restart_and_discard_keeps_newer_reports() {
    const CHILD: &str = "BLOCKLOOM_PREFS_TEST";
    if env::var_os(CHILD).is_none() {
        let dir = tempfile::tempdir().unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "app_settings::tests::preferences_survive_restart_and_discard_keeps_newer_reports",
            ])
            .current_dir(dir.path())
            .env("BLOCKLOOM_DATA_DIR", dir.path())
            .env("HOME", dir.path())
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        assert!(dir.path().join("blockloom/editor-theme").exists());
        return;
    }
    assert_eq!(
        blockloom_core::project::data_dir(),
        env::current_dir().unwrap().join("blockloom")
    );
    assert_eq!(Appearance::load(), Appearance::System);
    for mode in [Appearance::Dark, Appearance::Light, Appearance::System] {
        mode.save().unwrap();
        assert_eq!(Appearance::load(), mode);
    }
    std::fs::write(Appearance::path(), "unknown").unwrap();
    assert_eq!(Appearance::load(), Appearance::System);
    assert!(!crash::settings().send);
    std::fs::create_dir_all(crash::dir()).unwrap();
    let older = crash::dir().join("old.json");
    let newer = crash::dir().join("new.json");
    std::fs::write(&older, "{}").unwrap();
    std::fs::write(&newer, "{}").unwrap();
    super::reports::process(
        super::reports::Choice::Discard,
        std::slice::from_ref(&older),
    )
    .unwrap();
    assert!(!older.exists() && newer.exists());
}

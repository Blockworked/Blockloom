use super::{
    ScoreCheck, Submission,
    draft::{Draft, Section, sync_room},
    model::pages,
};
use crate::backend::Command;
use blockloom_app::{AppHandle, Backend};
use blockloom_core::{
    project::Project,
    scene::Mode,
    soundscape::{REVERB_PRESETS, ReverbSpec, Soundscape},
};
use serde_json::{Value, json};
use std::path::Path;

impl Draft {
    // Run the worker inline for these tests, then repeat the live draft checks.
    fn commands(&mut self, project: &Value, folder: &Path) -> Result<Vec<Command>, String> {
        let checked = match self.prepare(project, folder, None)? {
            Submission::Ready(commands) => return Ok(commands),
            Submission::Check(score) => ScoreCheck::read(score, folder),
        };
        match self.prepare(project, folder, Some(&checked))? {
            Submission::Ready(commands) => Ok(commands),
            Submission::Check(_) => panic!("The score did not change during validation"),
        }
    }
}

fn write_stem(folder: &Path, path: &str, frames: u32) {
    // Mono PCM silence at 8 kHz. A four-beat bar at 120 BPM is 16,000 frames.
    let size = frames * 2;
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((size + 36).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data");
    bytes.extend(size.to_le_bytes());
    bytes.resize(bytes.len() + size as usize, 0);
    std::fs::write(folder.join(path), bytes).unwrap();
}

fn choose(draft: &mut Draft, section: Section) {
    draft.active = draft
        .groups
        .iter()
        .position(|g| g.section == section)
        .unwrap();
}

fn change(draft: &mut Draft, key: &str, value: &str) {
    let group = draft.group_mut();
    let row = &mut group.rows[group.selected];
    let i = row
        .fields
        .iter()
        .position(|f| f.key == key)
        .unwrap_or_else(|| panic!("Missing field {key}"));
    row.fields[i].draft = value.into();
    sync_room(&mut row.fields, i, |_, _| {});
}

fn add(draft: &mut Draft, section: Section, values: &[(&str, &str)]) {
    choose(draft, section);
    draft.group_mut().add();
    for &(key, value) in values {
        change(draft, key, value);
    }
}

#[test]
fn search_finds_the_correct_soundscape_section_and_drafts_start_clean() {
    let project = json!(Project::starter("Draft", Mode::ThreeD));
    let pages = pages(&project);
    let page = pages.iter().find(|p| p.group == "soundscape").unwrap();
    assert_eq!(pages.iter().filter(|p| p.title == "Soundscape").count(), 1);
    let mut draft = Draft::new(&project).unwrap();
    for (query, section) in [
        ("wall gain", Section::Playback),
        ("wet mix", Section::Room),
        ("cathedral", Section::Room),
        ("prefer audible weather", Section::Playback),
        ("weather", Section::Weather),
        ("score bpm", Section::Score),
        ("soundscape reverb", Section::Room),
        ("weather loops", Section::Weather),
        ("listener caption", Section::Hearing),
        ("show direction", Section::Hearing),
    ] {
        assert!(page.matches(query));
        draft.find(query);
        assert_eq!(draft.group().section, section);
    }
    assert!(draft.commands(&project, Path::new(".")).unwrap().is_empty());
    for section in [
        Section::Weather,
        Section::Hearing,
        Section::Ducking,
        Section::Score,
    ] {
        add(&mut draft, section, &[]);
        draft.group_mut().remove();
    }
    assert!(draft.commands(&project, Path::new(".")).unwrap().is_empty());
}

#[test]
fn room_presets_fill_editable_values_and_save_only_the_dials() {
    let mut project = json!(Project::starter("Draft", Mode::ThreeD));
    let mut draft = Draft::new(&project).unwrap();
    choose(&mut draft, Section::Room);
    change(&mut draft, "reverb_buses", "Music");
    for &name in REVERB_PRESETS {
        change(&mut draft, "room_preset", name);
        let cmds = draft.commands(&project, Path::new(".")).unwrap();
        let saved = &cmds[0].1["soundscape"];
        assert_eq!(saved["reverb"], json!(ReverbSpec::preset(name).unwrap()));
        assert_eq!(saved["reverb_buses"], json!(["Music"]));
        assert!(saved.get("room_preset").is_none());
    }
    change(&mut draft, "room_preset", "Hall");
    change(&mut draft, "reverb.decay", "");
    assert_eq!(draft.group().current().unwrap().get("room_preset"), "");
    assert!(draft.commands(&project, Path::new(".")).is_err());
    change(&mut draft, "reverb.decay", "2.20");
    assert_eq!(draft.group().current().unwrap().get("room_preset"), "Hall");
    change(&mut draft, "reverb.mix", "34.75");
    let cmds = draft.commands(&project, Path::new(".")).unwrap();
    project["world"]["soundscape"] = cmds[0].1["soundscape"].clone();
    let mut draft = Draft::new(&project).unwrap();
    choose(&mut draft, Section::Room);
    let row = draft.group().current().unwrap();
    assert_eq!(row.get("room_preset"), "");
    assert_eq!(row.get("reverb.mix"), "34.75");
    assert_eq!(row.get("reverb.decay"), "2.2");
    assert!(draft.commands(&project, Path::new(".")).unwrap().is_empty());
}

#[test]
fn hearing_checks_actor_dependencies_duplicates_and_scene_distance() {
    let dir = tempfile::tempdir().unwrap();
    let project = json!(Project::starter("Draft", Mode::ThreeD));
    std::fs::create_dir(dir.path().join("assets")).unwrap();
    std::fs::write(dir.path().join("assets/knock.wav"), []).unwrap();
    let mut draft = Draft::new(&project).unwrap();
    let invalid = |draft: &mut Draft| draft.commands(&project, dir.path()).unwrap_err();
    add(
        &mut draft,
        Section::Hearing,
        &[("sound", "assets/knock.wav"), ("caption", "Knock")],
    );
    assert!(invalid(&mut draft).contains("player"));
    change(&mut draft, "player", "Hero");
    change(&mut draft, "listeners", "Guard");
    assert!(invalid(&mut draft).contains("message"));
    change(&mut draft, "message", "Look");
    change(&mut draft, "radius", "46");
    choose(&mut draft, Section::Score);
    assert!(invalid(&mut draft).contains("radius"));
    assert_eq!(draft.group().section, Section::Hearing);
    change(&mut draft, "radius", "45");
    add(
        &mut draft,
        Section::Hearing,
        &[("sound", "assets/knock.wav")],
    );
    assert!(invalid(&mut draft).contains("one rule"));
    draft.group_mut().remove();
    assert_eq!(draft.commands(&project, dir.path()).unwrap().len(), 1);
}

#[test]
fn invalid_file_timing_and_range_select_the_offending_form() {
    let dir = tempfile::tempdir().unwrap();
    let project = json!(Project::starter("Draft", Mode::TwoD));
    let mut draft = Draft::new(&project).unwrap();
    change(&mut draft, "occlusion.max_walls", "17");
    assert!(draft.commands(&project, dir.path()).is_err());
    change(&mut draft, "occlusion.max_walls", "2");
    change(&mut draft, "occlusion.wall_gain", "-1");
    assert!(draft.commands(&project, dir.path()).is_err());
    change(&mut draft, "occlusion.wall_gain", "50");
    std::fs::create_dir(dir.path().join("assets")).unwrap();
    for file in ["assets/base.wav", "assets/layer.wav"] {
        write_stem(dir.path(), file, 16_000);
    }
    std::fs::write(dir.path().join("assets/layer.ogg"), []).unwrap();
    add(&mut draft, Section::Score, &[("base", "assets/base.wav")]);
    draft.group_mut().add();
    assert_eq!(draft.group().rows.len(), 1);
    for invalid in [
        "",
        "../assets/base.wav",
        "assets/missing.wav",
        "assets/layer.ogg",
    ] {
        change(&mut draft, "layer", invalid);
        assert!(draft.commands(&project, dir.path()).is_err());
    }
    change(&mut draft, "layer", "assets/layer.wav");
    change(&mut draft, "loop_start", "1");
    change(&mut draft, "loop_end", "1");
    choose(&mut draft, Section::Ducking);
    assert!(draft.commands(&project, dir.path()).is_err());
    assert_eq!(draft.group().section, Section::Score);
    change(&mut draft, "loop_end", "0");
    assert!(
        draft
            .commands(&project, dir.path())
            .unwrap_err()
            .contains("whole bars")
    );
    change(&mut draft, "loop_start", "0");
    change(&mut draft, "intensity", "101");
    assert!(draft.commands(&project, dir.path()).is_err());
    change(&mut draft, "intensity", "25");
    let cmd = draft.commands(&project, dir.path()).unwrap();
    assert_eq!(cmd.len(), 1);
    assert_eq!(cmd[0].1["soundscape"]["score"]["intensity"], 0.25);
    assert_eq!(cmd[0].1["soundscape"]["occlusion"]["wall_gain"], 0.5);
}

#[test]
fn score_apply_checks_both_stems_and_never_uses_an_old_result() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("assets")).unwrap();
    let mut project = json!(Project::starter("Draft", Mode::TwoD));
    let mut draft = Draft::new(&project).unwrap();
    write_stem(root, "assets/base.wav", 16_000);
    write_stem(root, "assets/layer.wav", 8_000);
    add(
        &mut draft,
        Section::Score,
        &[("base", "assets/base.wav"), ("layer", "assets/layer.wav")],
    );
    choose(&mut draft, Section::Playback);
    change(&mut draft, "strict_emitters", "true");
    assert!(
        draft
            .commands(&project, root)
            .unwrap_err()
            .contains("Mismatched")
    );
    assert_eq!(draft.group().section, Section::Score);
    std::fs::write(root.join("assets/layer.wav"), b"broken").unwrap();
    assert!(
        draft
            .commands(&project, root)
            .unwrap_err()
            .contains("Unreadable")
    );
    write_stem(root, "assets/layer.wav", 16_000);
    let Submission::Check(score) = draft.prepare(&project, root, None).unwrap() else {
        panic!("An added score needs a timing check");
    };
    let checked = ScoreCheck::read(score, root);
    assert!(checked.result.is_ok());
    change(&mut draft, "bpm", "100");
    assert!(matches!(
        draft.prepare(&project, root, Some(&checked)),
        Ok(Submission::Check(_))
    ));
    assert!(
        draft
            .commands(&project, root)
            .unwrap_err()
            .contains("whole bars")
    );
    change(&mut draft, "bpm", "120");
    let commands = draft.commands(&project, root).unwrap();
    assert_eq!(commands.len(), 1);
    let saved = &commands[0].1["soundscape"];
    assert_eq!(saved["strict_emitters"], true);
    project["world"]["soundscape"] = saved.clone();

    // Changing only a non-file field still checks for replaced assets.
    write_stem(root, "assets/layer.wav", 7_000);
    let mut draft = Draft::new(&project).unwrap();
    choose(&mut draft, Section::Score);
    change(&mut draft, "intensity", "50");
    assert!(
        draft
            .commands(&project, root)
            .unwrap_err()
            .contains("Mismatched")
    );
    change(&mut draft, "intensity", "0");
    std::fs::remove_file(root.join("assets/layer.wav")).unwrap();
    choose(&mut draft, Section::Playback);
    change(&mut draft, "strict_emitters", "false");
    let Submission::Ready(commands) = draft.prepare(&project, root, None).unwrap() else {
        panic!("Unchanged scores must not block other edits");
    };
    assert_eq!(commands[0].1["soundscape"]["score"], saved["score"]);
    choose(&mut draft, Section::Score);
    draft.group_mut().remove();
    assert!(draft.commands(&project, root).unwrap()[0].1["soundscape"]["score"].is_null());
}

#[test]
fn grouped_edits_leave_untouched_rows_alone_and_reject_stale_data() {
    let dir = tempfile::tempdir().unwrap();
    let mut project = json!(Project::starter("Draft", Mode::ThreeD));
    let existing = json!({"sound":"assets/missing.ogg","source":"Wind","bus":"Music","from":0.,"to":1.,"max_gain":0.875});
    project["world"]["soundscape"]["weather"] = json!([existing]);
    let mut draft = Draft::new(&project).unwrap();
    add(&mut draft, Section::Weather, &[("sound", "missing.wav")]);
    add(&mut draft, Section::Weather, &[]);
    assert!(draft.commands(&project, dir.path()).is_err());
    assert_eq!(draft.group().selected, 1);
    draft.group_mut().remove();
    std::fs::create_dir(dir.path().join("assets")).unwrap();
    std::fs::write(dir.path().join("assets/rain.ogg"), []).unwrap();
    change(&mut draft, "sound", "assets/rain.ogg");
    change(&mut draft, "max_gain", "75");
    add(
        &mut draft,
        Section::Ducking,
        &[
            ("trigger", "Sound"),
            ("sound", "assets/rain.ogg"),
            ("amount", "60"),
        ],
    );
    add(&mut draft, Section::Ducking, &[]);
    let cmd = draft.commands(&project, dir.path()).unwrap();
    let saved = &cmd[0].1["soundscape"];
    assert_eq!(saved["weather"][0], existing);
    assert_eq!(saved["weather"][1]["max_gain"], 0.75);
    assert_eq!(
        saved["ducking"][0]["trigger"],
        json!({"Sound":"assets/rain.ogg"})
    );
    assert_eq!(saved["ducking"][1]["trigger"], "Paused");
    project["world"]["soundscape"]["occlusion"]["enabled"] = json!(true);
    assert!(
        draft
            .commands(&project, dir.path())
            .unwrap_err()
            .contains("changed")
    );
}

#[test]
fn soundscape_new_audio_must_ship_but_existing_missing_references_stay_editable() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("assets/fx")).unwrap();
    const NESTED: &str = "assets/fx/chime.WAV";
    for path in ["root.wav", NESTED] {
        std::fs::write(root.join(path), []).unwrap();
    }
    let mut project = json!(Project::starter("Draft", Mode::TwoD));
    project["world"]["soundscape"]["weather"] = json!([{"sound":"assets/missing.ogg"}]);
    project["world"]["soundscape"]["ducking"] = json!([{"trigger":"Paused","target":"Music"}]);
    let mut draft = Draft::new(&project).unwrap();
    choose(&mut draft, Section::Weather);
    change(&mut draft, "max_gain", "25");
    let commands = draft.commands(&project, root).unwrap();
    let saved = &commands[0].1["soundscape"]["weather"][0];
    assert_eq!(saved["sound"], "assets/missing.ogg");
    assert_eq!(saved["max_gain"], 0.25);
    for (section, key) in [
        (Section::Weather, "sound"),
        (Section::Ducking, "sound"),
        (Section::Hearing, "sound"),
        (Section::Room, "reverb_impulse"),
    ] {
        choose(&mut draft, section);
        if section == Section::Ducking {
            change(&mut draft, "trigger", "Sound");
            assert!(draft.commands(&project, root).is_err());
        }
        if section == Section::Hearing {
            draft.group_mut().add();
        }
        change(&mut draft, key, "root.wav");
        let error = draft.commands(&project, root).unwrap_err();
        assert!(error.contains("assets/"), "{error}");
        change(&mut draft, key, NESTED);
        draft.commands(&project, root).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn soundscape_rechecks_a_selection_if_a_folder_becomes_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let project = json!(Project::starter("Draft", Mode::TwoD));
    let mut draft = Draft::new(&project).unwrap();
    std::fs::create_dir_all(root.join("assets/fx")).unwrap();
    std::fs::write(root.join("assets/fx/rain.wav"), []).unwrap();
    add(
        &mut draft,
        Section::Weather,
        &[("sound", "assets/fx/rain.wav")],
    );
    draft.commands(&project, root).unwrap();
    std::fs::rename(root.join("assets/fx"), root.join("outside")).unwrap();
    std::os::unix::fs::symlink(root.join("outside"), root.join("assets/fx")).unwrap();
    let error = draft.commands(&project, root).unwrap_err();
    assert!(error.contains("links"), "{error}");
}

#[test]
fn soundscape_apply_undo_redo_and_reopen_use_one_scene_edit() {
    const CHILD: &str = "BLOCKLOOM_SOUND_SETTINGS_TEST";
    let Some(dir) = std::env::var_os(CHILD) else {
        let dir = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap()])
            .env(CHILD, dir.path())
            .env("HOME", dir.path())
            .env("BLOCKLOOM_DATA_DIR", dir.path())
            .status()
            .unwrap();
        assert!(status.success());
        assert!(blockloom_core::project::is_project_dir(
            &dir.path().join("Acoustics")
        ));
        return;
    };
    let root = Path::new(&dir);
    let folder = root.join("Acoustics");
    let backend = Backend::start(AppHandle::new(|_| {}));
    let run = |cmd: &str, args: Value| {
        backend
            .dispatch(cmd, args)
            .unwrap_or_else(|e| panic!("{cmd}: {e}"))
    };
    run(
        "create_project",
        json!({"name":"Acoustics","mode":"TwoD","location":root}),
    );
    let current = || run("get_state", json!({}))["project"].take();
    let project = current();
    std::fs::write(folder.join("assets/bell.wav"), []).unwrap();
    write_stem(&folder, "assets/base.wav", 16_000);
    write_stem(&folder, "assets/layer.wav", 16_000);
    let mut draft = Draft::new(&project).unwrap();
    change(&mut draft, "strict_emitters", "true");
    change(&mut draft, "prioritize_audible_weather", "true");
    change(&mut draft, "occlusion.enabled", "true");
    choose(&mut draft, Section::Room);
    change(&mut draft, "reverb_buses", "Both");
    change(&mut draft, "reverb.mix", "50");
    change(&mut draft, "finish_room_echo", "true");
    choose(&mut draft, Section::Underwater);
    change(&mut draft, "buses", "Master");
    add(
        &mut draft,
        Section::Score,
        &[("base", "assets/base.wav"), ("layer", "assets/layer.wav")],
    );
    add(
        &mut draft,
        Section::Hearing,
        &[
            ("sound", "assets/bell.wav"),
            ("player", "Hero"),
            ("listeners", "North, South"),
            ("caption", "Bell"),
            ("message", "alarm"),
            ("directional", "true"),
        ],
    );
    let mut cmds = draft.commands(&project, &folder).unwrap();
    assert_eq!(cmds.len(), 1);
    let (name, args) = cmds.pop().unwrap();
    assert_eq!(name, "set_soundscape");
    run(name, args);
    let after = current()["world"]["soundscape"].take();
    let saved: Soundscape = serde_json::from_value(after.clone()).unwrap();
    assert!(saved.strict_emitters && saved.prioritize_audible_weather && saved.occlusion.enabled);
    assert!(saved.finish_room_echo);
    assert_eq!(saved.reverb.mix, 0.5);
    assert_eq!(after["reverb_buses"], json!(["Sfx", "Music"]));
    assert_eq!(after["underwater"]["buses"], json!(["Master"]));
    assert_eq!(after["score"]["layer"], "assets/layer.wav");
    assert_eq!(saved.hearing[0].listeners, ["North", "South"]);
    assert!(saved.hearing[0].directional);
    run("undo", json!({}));
    assert_eq!(
        current()["world"]["soundscape"],
        project["world"]["soundscape"]
    );
    run("redo", json!({}));
    run("close_project", json!({}));
    run("open_project", json!({"path":folder}));
    let reopened = current();
    assert_eq!(reopened["world"]["soundscape"], after);
    assert!(
        Draft::new(&reopened)
            .unwrap()
            .commands(&reopened, &folder)
            .unwrap()
            .is_empty()
    );
    backend.shutdown();
}

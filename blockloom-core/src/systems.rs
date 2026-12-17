//! Game systems: script entry files a project runs once per fixed tick with
//! no actor of their own, in Rust or any guest language a script can use. A wave director lives here rather than on a hidden
//! manager actor, so deleting or cloning actors never stops or doubles it.
//!
//! The list is project-wide and its order is the execution order. Each entry
//! picks the scenes it runs in (none named means every scene), and a scene
//! activation starts its systems fresh. Systems run in the script sandbox
//! only: Rust and C build to core wasm, the other languages to a component,
//! and none loads as a native library.

use crate::project::Project;
use crate::script::lang::Language;
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};

/// Where a system's script must live, like an actor's `Script` component.
pub const SCRIPTS_DIR: &str = "assets/scripts/";

/// What a system's calls are made in the name of. Never a UUID, so it can't
/// collide with an actor, and the host refuses anything that would treat it
/// as one.
pub const OWNER_PREFIX: &str = "system:";

/// One row of the project's Systems list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct GameSystem {
    /// Stable across renames and reorders: diagnostics and saves name it.
    pub id: String,
    /// Project-relative entry file under `assets/scripts/`, in any language a
    /// script can be written in (or a prebuilt `.wasm`).
    pub path: String,
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    /// Scene ids this system runs in. Empty means every scene.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenes: Vec<String>,
}

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

impl GameSystem {
    pub fn new(id: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            path: path.into(),
            enabled: true,
            scenes: Vec::new(),
        }
    }

    /// Whether this system runs while `scene` is active.
    pub fn runs_in(&self, scene: &str) -> bool {
        self.enabled && (self.scenes.is_empty() || self.scenes.iter().any(|s| s == scene))
    }

    /// The name its calls and diagnostics carry at runtime.
    pub fn owner(&self) -> String {
        owner_id(&self.id)
    }
}

/// The runtime owner name for system `id`.
pub fn owner_id(id: &str) -> String {
    format!("{OWNER_PREFIX}{id}")
}

/// Whether `actor` names a system rather than an actor.
pub fn is_owner(actor: &str) -> bool {
    actor.starts_with(OWNER_PREFIX)
}

/// The systems that run while `scene` is active, in execution order.
pub fn for_scene<'a>(project: &'a Project, scene: &'a str) -> impl Iterator<Item = &'a GameSystem> {
    project
        .systems
        .iter()
        .filter(move |system| system.runs_in(scene))
}

/// Every enabled system's entry file across all scenes, sorted and
/// deduplicated. Play and export both build from this, so a scene that isn't
/// active yet still has its systems built.
pub fn script_paths(project: &Project) -> Vec<&str> {
    let mut paths: Vec<&str> = project
        .systems
        .iter()
        .filter(|system| system.enabled)
        .map(|system| system.path.as_str())
        .collect();
    paths.sort_unstable();
    paths.dedup();
    paths
}

/// Checks the Systems list before Play or a build, answering every problem
/// with its fix.
pub fn validate(project: &Project) -> Result<(), Vec<String>> {
    let mut problems = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for (index, system) in project.systems.iter().enumerate() {
        let row = index + 1;
        let id = system.id.trim();
        if id.is_empty() {
            problems.push(format!(
                "System {row} has no id: give it a short unique name"
            ));
        } else if seen.contains(&id) {
            problems.push(format!(
                "Two systems are called \"{id}\": rename one of them"
            ));
        } else {
            seen.push(id);
        }
        let label = if id.is_empty() {
            format!("System {row}")
        } else {
            format!("System \"{id}\"")
        };
        let path = system.path.trim();
        if path.is_empty() {
            problems.push(format!(
                "{label} has no script: point it at an entry file in {SCRIPTS_DIR}"
            ));
        } else if !path.starts_with(SCRIPTS_DIR) || path.contains("..") {
            problems.push(format!(
                "{label} points at {path}, outside the project's scripts: move it into {SCRIPTS_DIR}"
            ));
        } else if crate::script::is_shared_path(path) {
            problems.push(format!(
                "{label} points at {path}, which is shared library code: point it at an entry file outside {}/",
                crate::script::SHARED_DIR
            ));
        } else if Language::of(path).is_none() {
            problems.push(format!(
                "{label} points at {path}, which isn't in a language Blockloom builds: use a {} or prebuilt .wasm entry file",
                extensions()
            ));
        }
        for scene in &system.scenes {
            if !project.scenes.iter().any(|s| &s.id == scene) {
                problems.push(format!(
                    "{label} names a scene that no longer exists: remove it from the system's scenes"
                ));
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// Refuses a build for a platform that can't run systems yet, rather than
/// shipping a game whose rules silently aren't there.
pub fn check_target(project: &Project, target_label: &str, supported: bool) -> Result<(), String> {
    if supported || !project.systems.iter().any(|system| system.enabled) {
        return Ok(());
    }
    Err(format!(
        "This project has game systems, which {target_label} can't run yet: build for desktop or the web, or turn the systems off"
    ))
}

/// Every extension a system's entry file can have, for messages.
fn extensions() -> String {
    Language::every()
        .iter()
        .map(|language| format!(".{}", language.extension()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Where new systems' files go.
pub const SYSTEMS_DIR: &str = "assets/scripts/systems";

/// An id the project doesn't use yet, from what the user typed.
pub fn unused_id(project: &Project, wanted: &str) -> String {
    let wanted = wanted.trim();
    let base = if wanted.is_empty() { "system" } else { wanted };
    let taken = |id: &str| project.systems.iter().any(|system| system.id.trim() == id);
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|id| !taken(id))
        .expect("an unused id always exists")
}

/// The file a new system with this id would get in `language`, numbered past
/// any file already there.
pub fn unused_path(project_dir: &std::path::Path, id: &str, language: Language) -> String {
    let extension = language.extension();
    let stem: String = id
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let stem = stem.trim_matches('_');
    let stem = if stem.is_empty() { "system" } else { stem };
    let free = |path: &String| !crate::script::source_path(project_dir, path).exists();
    let first = format!("{SYSTEMS_DIR}/{stem}.{extension}");
    if free(&first) {
        return first;
    }
    (2..)
        .map(|n| format!("{SYSTEMS_DIR}/{stem}_{n}.{extension}"))
        .find(free)
        .expect("an unused name always exists")
}

/// What a new Rust system file starts as. Other languages start from the
/// guest kit's `templates/system.<ext>` ([`crate::script::lang::system_starter`]).
pub fn starter(id: &str) -> String {
    let name: String = id.chars().filter(|c| !c.is_control()).collect();
    let started = format!("{name} started");
    format!(
        r#"// The {name} system. Real Rust, compiled when you press Play, and run once
// per fixed tick with no actor of its own, after every actor's scripts. Its
// place in the Systems list is the order it runs in.
//
// `System` reaches the whole game: variables, lists, other actors by name,
// broadcasts and scene switches. It has no "myself", so name what it acts on.
use blockloom::*;

fn start(game: &System) {{
    game.log({started:?});
}}

fn tick(game: &System, dt: f32) {{
    if game.every("beat", 10.0, dt) > 0 {{
        game.broadcast("beat");
    }}
}}

// Broadcasts and input from the tick before, once each, in the order they fired.
fn event(game: &System, event: &Event) {{
    if let Event::Message(message) = event {{
        if message == "game over" {{
            game.log("game over");
        }}
    }}
}}

blockloom::export_system!(start = start, tick = tick, event = event);
"#
    )
}

/// Writes a new system's file from its language's starter, unless one is
/// already there.
pub fn create_file(project_dir: &std::path::Path, relative: &str, id: &str) -> Result<(), String> {
    let language = Language::of(relative).filter(|language| !language.is_prebuilt());
    let Some(language) =
        language.filter(|_| relative.starts_with(SCRIPTS_DIR) && !relative.contains(".."))
    else {
        return Err(format!(
            "\"{relative}\" isn't a system path: a system is a {} file in {SCRIPTS_DIR}",
            extensions()
        ));
    };
    let path = crate::script::source_path(project_dir, relative);
    if path.exists() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let source = if language.is_rust() {
        starter(id)
    } else {
        crate::script::lang::system_starter(language, id)?
    };
    std::fs::write(&path, source).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Mode;

    fn project_with(systems: Vec<GameSystem>) -> Project {
        let mut project = Project::starter("Arena", Mode::TwoD);
        project.systems = systems;
        project
    }

    #[test]
    fn an_empty_list_is_valid_and_builds_nothing() {
        let project = project_with(Vec::new());
        assert!(validate(&project).is_ok());
        assert!(script_paths(&project).is_empty());
        assert!(check_target(&project, "Android", false).is_ok());
    }

    #[test]
    fn order_is_execution_order_and_scenes_filter() {
        let mut project = project_with(Vec::new());
        let scene = project.active_scene.clone();
        let mut elsewhere = GameSystem::new("boss", "assets/scripts/boss.rs");
        elsewhere.scenes = vec!["another".to_string()];
        let mut off = GameSystem::new("off", "assets/scripts/off.rs");
        off.enabled = false;
        project.systems = vec![
            GameSystem::new("waves", "assets/scripts/game.rs"),
            elsewhere,
            off,
            GameSystem::new("score", "assets/scripts/score.rs"),
        ];
        let ids: Vec<&str> = for_scene(&project, &scene).map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["waves", "score"]);
        // Export builds every enabled system, active scene or not.
        assert_eq!(
            script_paths(&project),
            [
                "assets/scripts/boss.rs",
                "assets/scripts/game.rs",
                "assets/scripts/score.rs"
            ]
        );
    }

    #[test]
    fn validation_names_each_fix() {
        let mut bad_scene = GameSystem::new("c", "assets/scripts/c.rs");
        bad_scene.scenes = vec!["gone".to_string()];
        let project = project_with(vec![
            GameSystem::new("a", "assets/scripts/a.rs"),
            GameSystem::new("a", "assets/scripts/b.rs"),
            GameSystem::new("", "assets/scripts/d.rs"),
            GameSystem::new("e", "../outside.rs"),
            GameSystem::new("f", "assets/scripts/f.cobol"),
            GameSystem::new("g", ""),
            bad_scene,
        ]);
        let problems = validate(&project).unwrap_err();
        assert_eq!(problems.len(), 6, "{problems:#?}");
        assert!(problems.iter().all(|p| p.contains(": ")), "{problems:#?}");
        assert!(problems[0].contains("Two systems are called \"a\""));
        assert!(problems.iter().any(|p| p.contains(".py")), "{problems:#?}");
    }

    #[test]
    fn a_system_can_be_in_any_script_language() {
        let project = project_with(vec![
            GameSystem::new("waves", "assets/scripts/waves.py"),
            GameSystem::new("score", "assets/scripts/score.go"),
            GameSystem::new("rules", "assets/scripts/rules.mjs"),
            GameSystem::new("built", "assets/scripts/built.wasm"),
        ]);
        assert!(validate(&project).is_ok());
    }

    #[test]
    fn owners_never_look_like_actors() {
        let system = GameSystem::new("waves", "assets/scripts/game.rs");
        assert_eq!(system.owner(), "system:waves");
        assert!(is_owner(&system.owner()));
        assert!(!is_owner(&uuid::Uuid::new_v4().simple().to_string()));
    }

    #[test]
    fn unsupported_targets_refuse_enabled_systems() {
        let project = project_with(vec![GameSystem::new("w", "assets/scripts/w.rs")]);
        let error = check_target(&project, "Android", false).unwrap_err();
        assert!(error.contains("Android can't run"), "{error}");
        assert!(check_target(&project, "Linux", true).is_ok());
    }

    #[test]
    fn defaults_stay_out_of_the_file() {
        let system = GameSystem::new("waves", "assets/scripts/game.rs");
        let text = serde_json::to_string(&system).unwrap();
        assert_eq!(text, r#"{"id":"waves","path":"assets/scripts/game.rs"}"#);
        let back: GameSystem = serde_json::from_str(&text).unwrap();
        assert_eq!(back, system);
    }

    #[test]
    fn a_new_system_gets_a_free_id_and_file() {
        let mut project = project_with(vec![GameSystem::new("waves", "assets/scripts/w.rs")]);
        assert_eq!(unused_id(&project, " waves "), "waves 2");
        assert_eq!(unused_id(&project, ""), "system");
        project
            .systems
            .push(GameSystem::new("waves 2", "assets/scripts/x.rs"));
        assert_eq!(unused_id(&project, "waves"), "waves 3");

        let dir = std::env::temp_dir().join(format!("blockloom-new-system-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = unused_path(&dir, "Wave Director!", Language::Rust);
        assert_eq!(first, "assets/scripts/systems/wave_director.rs");
        create_file(&dir, &first, "Wave Director!").unwrap();
        let written = std::fs::read_to_string(crate::script::source_path(&dir, &first)).unwrap();
        assert!(written.contains("export_system!"));
        assert!(written.contains("\"Wave Director! started\""));
        // An existing file is kept, and the next one is numbered.
        std::fs::write(crate::script::source_path(&dir, &first), "// mine").unwrap();
        create_file(&dir, &first, "other").unwrap();
        assert_eq!(
            std::fs::read_to_string(crate::script::source_path(&dir, &first)).unwrap(),
            "// mine"
        );
        assert_eq!(
            unused_path(&dir, "wave director", Language::Rust),
            "assets/scripts/systems/wave_director_2.rs"
        );
        assert!(create_file(&dir, "../escape.rs", "x").is_err());
        assert!(create_file(&dir, "assets/scripts/systems/built.wasm", "x").is_err());

        // A guest language starts from the kit's system template.
        let python = unused_path(&dir, "Score Keeper", Language::Python);
        assert_eq!(python, "assets/scripts/systems/score_keeper.py");
        create_file(&dir, &python, "Score \"Keeper\"").unwrap();
        let written = std::fs::read_to_string(crate::script::source_path(&dir, &python)).unwrap();
        assert!(written.contains("\"Score Keeper started\""), "{written}");
        assert!(!written.contains("SYSTEM_NAME"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_system_starter_compiles_against_the_prelude() {
        if crate::script::toolchain_version().is_err() {
            return;
        }
        let dir =
            std::env::temp_dir().join(format!("blockloom-system-build-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = unused_path(&dir, "waves", Language::Rust);
        create_file(&dir, &path, "waves \"quoted\"").unwrap();
        crate::script::compile_for(&dir, &path, None).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! What a built game carries: the document, packed beside the player binary.
//!
//! A Windows build is a folder like this; Linux adds launchers, while macOS
//! places the same `game/` under `Pond Game.app/Contents/Resources`:
//!
//! ```text
//! Pond Game/
//!   Pond Game.exe        the player - `blockloom-runtime`, renamed
//!   game/
//!     game.pack          this file: the whole document
//!     assets/...         the project's assets
//!     .blockloom/build/  native blocks and script libraries
//! ```
//!
//! The player finds `game/game.pack` next to its executable, or in the app's
//! Resources folder on macOS. `game/` is handed to the runtime as the project
//! folder, so assets and built libraries keep their project spelling.

use crate::project::Project;
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Bumped when the pack changes shape. A player refuses one it doesn't speak
/// rather than half-loading it.
pub const PACK_VERSION: u32 = 9;

/// The version a pack without plugins is written at, so players from before
/// plugins still run it. Only a pack that carries plugins is version 2.
const PACK_BASE: u32 = 1;

/// A pack that carries plugins and no game systems.
const PACK_PLUGINS: u32 = 2;

/// A pack whose project runs game systems, which older players would skip.
const PACK_SYSTEMS: u32 = 3;

/// A pack whose project opts into Workbench or Encounter Zones.
const PACK_WORKBENCH: u32 = 4;

/// A multiplayer game whose source identity survives different target ABIs.
const PACK_MULTIPLAYER: u32 = 5;

/// A pack with a living world, which older players would leave standing still.
const PACK_LIVING: u32 = 6;

/// The player compiles the embedded graph from its typed source.
const PACK_SIMULATION: u32 = 9;

/// The folder a build keeps everything but its binary in.
pub const GAME_DIR: &str = "game";

/// The pack itself, inside [`GAME_DIR`].
pub const PACK_FILE: &str = "game.pack";

/// One plugin a built game carries, recorded so a player can check it has
/// what the game was made with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Schema)]
pub struct PackedPlugin {
    pub id: String,
    pub version: String,
    /// The package's content hash, as the project's lock recorded it.
    pub hash: String,
    /// `declarative`, `portable` or `native`.
    pub tier: String,
    /// Where the plugin's files are, relative to the game folder.
    pub dir: String,
    /// The package paths copied there.
    pub files: Vec<String>,
}

/// The folder under `game/` that holds shipped plugins.
pub const PLUGINS_DIR: &str = "plugins";

/// A project, ready to run on its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct GamePack {
    /// [`PACK_VERSION`] at the time it was built.
    pub pack: u32,
    /// Which Blockloom built it, so a bug report can quote it.
    #[serde(default)]
    pub engine: String,
    pub project: Project,
    /// False when the target was built SDR-only: 8-bit frame, no HDR output.
    #[serde(default = "yes")]
    pub hdr: bool,
    /// The plugins the game ships with, by what the lock resolved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugins: Vec<PackedPlugin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multiplayer_content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub simulation_revision: Option<String>,
}

fn yes() -> bool {
    true
}

/// True if any scene in `project` carries an `EncounterZone` component.
pub fn project_has_encounter_zones(project: &Project) -> bool {
    project.scenes.iter().any(|scene| {
        scene
            .actors
            .iter()
            .any(|actor| actor.components.contains("EncounterZone"))
    })
}

/// Prepares a project for packaging. When `seal_workbench` is true (sealed
/// play-only export), Workbench settings are forced to `Off` so no creation
/// policy or authoring surface ships in the pack.
pub fn prepare_for_export(project: &Project, seal_workbench: bool) -> Project {
    let mut exported = project.clone();
    if seal_workbench {
        exported.workbench = crate::workbench::WorkbenchSettings::sealed();
    }
    exported
}

impl GamePack {
    pub fn new(project: Project) -> Self {
        let mut pack = PACK_BASE;
        if project.systems.iter().any(|s| s.enabled) {
            pack = pack.max(PACK_SYSTEMS);
        }
        if project.workbench.is_enabled() || project_has_encounter_zones(&project) {
            pack = pack.max(PACK_WORKBENCH);
        }
        let simulation_revision = project
            .simulation
            .as_ref()
            .and_then(|graph| graph.compile().ok())
            .map(|plan| plan.revision.clone());
        if project.simulation.is_some() {
            pack = pack.max(PACK_SIMULATION);
        }
        if project.living.enabled {
            pack = pack.max(PACK_LIVING);
        }
        Self {
            pack,
            engine: env!("CARGO_PKG_VERSION").to_string(),
            project,
            hdr: true,
            plugins: Vec::new(),
            multiplayer_content: None,
            simulation_revision,
        }
    }

    pub fn bind_multiplayer(&mut self, root: &Path) -> Result<(), String> {
        if self.project.multiplayer.enabled {
            crate::multiplayer::players::check_inputs(&self.project.settings.input)?;
            let digest = crate::multiplayer::source_digest(root)?;
            self.pack = self.pack.max(PACK_MULTIPLAYER);
            self.project.multiplayer.packed_content = Some(digest.clone());
            self.multiplayer_content = Some(digest);
        }
        Ok(())
    }

    /// True when this pack opts into the in-game Workbench surface. Players
    /// built without the `workbench` feature must refuse it explicitly.
    pub fn requires_workbench(&self) -> bool {
        self.project.workbench.is_enabled()
    }

    /// True when any scene carries an `EncounterZone` component.
    pub fn has_encounter_zones(&self) -> bool {
        project_has_encounter_zones(&self.project)
    }

    /// Records the plugins this game ships with. A pack that carries any is
    /// written at the newer version, so an older player refuses it rather
    /// than running a game whose plugins it knows nothing about.
    pub fn with_plugins(mut self, plugins: Vec<PackedPlugin>) -> Self {
        if !plugins.is_empty() {
            self.pack = self.pack.max(PACK_PLUGINS);
        }
        self.plugins = plugins;
        self
    }

    /// What the window is called.
    pub fn title(&self) -> &str {
        &self.project.name
    }

    /// The key a game's saved data belongs under. The project's id rather
    /// than its name, so renaming a build doesn't orphan somebody's progress.
    pub fn save_id(&self) -> &str {
        &self.project.id
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_json(&text, &path.display().to_string())
    }

    /// Parses a pack from JSON text. Checks the pack version before full
    /// deserialization so a newer pack reports its version mismatch cleanly.
    pub fn from_json(text: &str, origin: &str) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct PackHeader {
            pack: u32,
        }
        let header: PackHeader =
            serde_json::from_str(text).map_err(|e| format!("{origin}: {e}"))?;
        // Versions 7 and 8 require the continuous portal and cloth readers.
        if !matches!(header.pack, PACK_BASE..=PACK_LIVING | PACK_SIMULATION) {
            return Err(format!(
                "{origin} is a version {} game pack: use a player that supports it or rebuild the game",
                header.pack
            ));
        }
        let mut pack: GamePack =
            serde_json::from_str(text).map_err(|e| format!("{origin}: {e}"))?;
        pack.check_simulation()
            .map_err(|e| format!("{origin}: {e}"))?;
        // Later packs may be games for one player.
        if pack.pack == PACK_MULTIPLAYER
            || pack.pack > PACK_MULTIPLAYER
                && (pack.project.multiplayer.enabled || pack.multiplayer_content.is_some())
        {
            let Some(digest) = pack
                .multiplayer_content
                .as_ref()
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            else {
                return Err(format!(
                    "{origin} has no valid multiplayer content hash: rebuild the game"
                ));
            };
            pack.project.multiplayer.packed_content = Some(digest.clone());
        }
        pack.project.normalize();
        Ok(pack)
    }

    fn check_simulation(&self) -> Result<(), String> {
        let Some(graph) = &self.project.simulation else {
            if self.pack == PACK_SIMULATION || self.simulation_revision.is_some() {
                return Err("Missing simulation: rebuild the game".into());
            }
            return Ok(());
        };
        let plan = graph.compile()?;
        if self.pack < PACK_SIMULATION || self.simulation_revision.as_ref() != Some(&plan.revision)
        {
            return Err(
                "Simulation revision mismatch: rebuild the game and player together".into(),
            );
        }
        Ok(())
    }

    pub fn write(&self, path: &Path) -> Result<(), String> {
        self.check_simulation()?;
        let json = serde_json::to_string(self).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// The `game/` folder inside a build.
pub fn game_dir(build_dir: &Path) -> PathBuf {
    build_dir.join(GAME_DIR)
}

/// The pack inside a `game/` folder.
pub fn pack_path(game_dir: &Path) -> PathBuf {
    game_dir.join(PACK_FILE)
}

/// The pack this binary was shipped with, if it was shipped with one: the
/// question "am I a built game?" is this returning `Some`.
pub fn beside_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let parent = exe.parent()?;
    let direct = pack_path(&game_dir(parent));
    if direct.is_file() {
        return Some(direct);
    }
    let bundled = pack_path(&game_dir(&parent.parent()?.join("Resources")));
    bundled.is_file().then_some(bundled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Mode;

    #[test]
    fn a_pack_round_trips_through_a_file() {
        let dir = std::env::temp_dir().join(format!("blockloom-pack-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = pack_path(&dir);

        let pack = GamePack::new(Project::starter("Pond", Mode::TwoD));
        pack.write(&path).unwrap();
        let read = GamePack::read(&path).unwrap();

        assert_eq!(
            read.pack, PACK_BASE,
            "a pack without plugins stays readable by older players"
        );
        assert_eq!(read.title(), "Pond");
        assert_eq!(read.save_id(), pack.save_id());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pack_parses_from_json_text_without_touching_disk() {
        let pack = GamePack::new(Project::starter("Pond", Mode::TwoD));
        let text = serde_json::to_string(&pack).unwrap();

        let parsed = GamePack::from_json(&text, "inline").unwrap();
        assert_eq!(parsed.title(), "Pond");
        assert_eq!(parsed.save_id(), pack.save_id());

        let error = GamePack::from_json("not json", "inline").unwrap_err();
        assert!(error.contains("inline"), "{error}");
    }

    #[test]
    fn a_pack_from_another_version_is_refused_rather_than_half_read() {
        let dir = std::env::temp_dir().join(format!("blockloom-pack-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = pack_path(&dir);

        let mut pack = GamePack::new(Project::starter("Pond", Mode::TwoD));
        pack.pack = PACK_VERSION + 1;
        pack.write(&path).unwrap();

        let error = GamePack::read(&path).unwrap_err();
        assert!(error.contains("game pack"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pack_with_plugins_is_the_newer_version_and_keeps_them() {
        let plugin = PackedPlugin {
            id: "com.example.a".into(),
            version: "1.0.0".into(),
            hash: "0".repeat(64),
            tier: "declarative".into(),
            dir: "plugins/com.example.a".into(),
            files: vec!["schemas/main.json".into()],
        };
        let pack =
            GamePack::new(Project::starter("Pond", Mode::TwoD)).with_plugins(vec![plugin.clone()]);
        assert_eq!(pack.pack, PACK_PLUGINS);
        let text = serde_json::to_string(&pack).unwrap();
        let read = GamePack::from_json(&text, "inline").unwrap();
        assert_eq!(read.plugins, vec![plugin]);
        // No plugins: no field in the file, and the old version.
        let plain = GamePack::new(Project::starter("Pond", Mode::TwoD)).with_plugins(vec![]);
        assert_eq!(plain.pack, PACK_BASE);
        assert!(!serde_json::to_string(&plain).unwrap().contains("plugins"));
    }

    #[test]
    fn a_pack_with_game_systems_is_the_newest_version() {
        let mut project = Project::starter("Pond", Mode::TwoD);
        project.systems.push(crate::systems::GameSystem::new(
            "waves",
            "assets/scripts/waves.rs",
        ));
        let pack = GamePack::new(project.clone());
        assert_eq!(
            pack.pack, PACK_SYSTEMS,
            "an older player would skip the systems"
        );
        let text = serde_json::to_string(&pack).unwrap();
        let read = GamePack::from_json(&text, "inline").unwrap();
        assert_eq!(read.project.systems, project.systems);
        // Plugins don't lower it.
        let plugin = PackedPlugin {
            id: "com.example.a".into(),
            version: "1.0.0".into(),
            hash: "0".repeat(64),
            tier: "declarative".into(),
            dir: "plugins/com.example.a".into(),
            files: vec![],
        };
        assert_eq!(pack.with_plugins(vec![plugin]).pack, PACK_SYSTEMS);
        // A disabled system runs nowhere, so the pack stays readable by old players.
        project.systems[0].enabled = false;
        assert_eq!(GamePack::new(project).pack, PACK_BASE);
    }

    #[test]
    fn workbench_and_encounter_zones_gate_pack_v4_and_seal_cleanly() {
        let mut project = Project::starter("Yard", Mode::ThreeD);
        project.workbench.mode = crate::workbench::WorkbenchMode::FixedBrush;
        let pack = GamePack::new(project.clone());
        assert_eq!(pack.pack, PACK_WORKBENCH);
        assert!(pack.requires_workbench());

        // Sealed export forces Workbench off and returns to base pack version.
        let sealed = GamePack::new(prepare_for_export(&project, true));
        assert_eq!(sealed.pack, PACK_BASE);
        assert!(!sealed.requires_workbench());
        let json = serde_json::to_string(&sealed).unwrap();
        assert!(!json.contains("workbench"));

        // Future version with unknown fields still reports pack version error first.
        let future = r#"{"pack":99,"project":{"unknown_future_shape":true}}"#;
        let err = GamePack::from_json(future, "future.pack").unwrap_err();
        assert!(err.contains("version 99 game pack"), "{err}");
    }
}

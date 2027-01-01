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

use crate::physics::DocumentGuard;
use crate::physics::doorway3::Doorway3;
use crate::project::{Actor, Project, Scene};
use crate::scene::BodyKind;
use crate::tilemap::{RoomBounds, RoomFace, RoomSpec};
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Bumped when the pack changes shape. A player refuses one it doesn't speak
/// rather than half-loading it.
pub const PACK_VERSION: u32 = 15;
/// What Android and foreign desktop kits play. A build refuses a checkpoint
/// room for them before it looks at any kit.
pub(crate) const CROSS_PACK_VERSION: u32 = PACK_CELESTIAL;
const PACK_MATERIALS: u32 = 11;

/// A living world with creatures, alone or with anything above. An older
/// player would leave their bodies out.
const PACK_CREATURES: u32 = 13;

/// A game with a planet, alone or with anything above. An older player
/// would leave its people falling through nothing.
const PACK_PLANETS: u32 = 14;

/// A game whose planets move by their own gravity, alone or with anything
/// above. An older player would send them round as their authors wrote.
const PACK_CELESTIAL: u32 = 15;

/// An offline checkpoint room. A player without checkpoints would run it as an
/// ordinary game.
const PACK_CHECKPOINT: u32 = 12;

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

/// A native single-player game with an event-time doorway.
const PACK_CONTINUOUS_PORTALS: u32 = 7;

/// Native cloth, with or without a continuous portal in the same scene.
const PACK_CLOTH: u32 = 8;

/// The player compiles the embedded graph from its typed source.
const PACK_SIMULATION: u32 = 9;

/// A visual simulation in a game requiring the native physics readers.
const PACK_SIMULATION_PHYSICS: u32 = 10;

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

fn continuous_room(scene: &Scene) -> Option<(&Actor, &RoomSpec)> {
    scene.actors.iter().find_map(|actor| {
        let room = actor.components.room()?;
        room.doorway_3d.continuous.as_ref()?;
        Some((actor, room))
    })
}

pub fn has_continuous_portals(project: &Project) -> bool {
    project
        .scenes
        .iter()
        .any(|scene| continuous_room(scene).is_some())
}

/// These scenes depend on the native single-player fixed-step simulation.
pub fn has_native_physics(project: &Project) -> bool {
    DocumentGuard::project(project) != DocumentGuard::Ordinary
}

fn has_creatures(project: &Project) -> bool {
    project.living.enabled && project.living.creatures.is_some()
}

fn native_pack_version(project: &Project) -> Option<u32> {
    match DocumentGuard::project(project) {
        DocumentGuard::Ordinary | DocumentGuard::Materials | DocumentGuard::Planets => None,
        _ if project.simulation.is_some() => Some(PACK_SIMULATION_PHYSICS),
        DocumentGuard::ContinuousPortals => Some(PACK_CONTINUOUS_PORTALS),
        DocumentGuard::Cloth => Some(PACK_CLOTH),
    }
}

fn portal_room_bounds(scene: &Scene, actor: &Actor, room: &RoomSpec) -> Result<RoomBounds, String> {
    // The authored (source, destination) IDs identify the link even after reordering actors.
    if actor.id.is_empty()
        || actor.id.trim() != actor.id
        || scene.actors.iter().filter(|a| a.id == actor.id).count() != 1
    {
        return Err(format!(
            "{} has an invalid portal room ID: give each room a unique, nonempty actor ID",
            actor.name
        ));
    }
    let pose = actor.placement();
    let body = actor.physics();
    if actor.parent().is_some()
        || pose.scale != 1.
        || pose.stretch != [1.; 3]
        || !matches!(body.body, BodyKind::None | BodyKind::Static)
        || body.character_controller
        || actor.components.rigidbody().is_some()
        || actor.components.character_controller().is_some()
        || actor.components.character_motor().is_some()
    {
        return Err(format!(
            "{} cannot host a continuous portal: use a static room with no parent, controller or Rigidbody and set its scale and stretch to 1",
            actor.name
        ));
    }
    let bounds = room.bounds(pose.position, pose.scale3(), false);
    // RoomSpec::normalize must not resize either endpoint after admission.
    if room.size.iter().any(|&d| d < 1.)
        || room.depth < 0.01
        || !(0..3).all(|axis| {
            bounds.min[axis].is_finite()
                && bounds.max[axis].is_finite()
                && bounds.min[axis] < bounds.max[axis]
        })
    {
        return Err(format!(
            "{} has invalid portal room dimensions: use a finite position, width and height of at least 1 m, and depth of at least 0.01 m",
            actor.name
        ));
    }
    Ok(bounds)
}

// Legacy doors shrink and slide to fit the face. Continuous portals keep the authored gap.
fn fits_face(bounds: RoomBounds, face: RoomFace, size: [f32; 2], offset: [f32; 2]) -> bool {
    let axes = match face {
        RoomFace::Left | RoomFace::Right => [2, 1],
        RoomFace::Top | RoomFace::Bottom => [0, 2],
        RoomFace::Front | RoomFace::Back => [0, 1],
    };
    axes.into_iter().enumerate().all(|(i, axis)| {
        let half = (bounds.max[axis] - bounds.min[axis]) * 0.5;
        offset[i].abs() <= half - size[i] * 0.5
    })
}

fn validate_cloth_scene(scene: &Scene) -> Result<(), String> {
    if !(30.0..=120.0).contains(&scene.world.fixed_rate) {
        return Err(format!(
            "{} has an unsupported cloth timestep: set the fixed rate to 30 through 120 Hz",
            scene.name
        ));
    }
    for actor in &scene.actors {
        if let Some(surface) = actor.components.deformable_surface() {
            surface.validate_owner(actor, &scene.actors, scene.world.mode)?;
            surface
                .interval_limit(scene.world.fixed_rate.recip())
                .map_err(|message| format!("{}: {message}", actor.name))?;
        }
        if let Some(room) = actor.components.room()
            && room.doorway_3d.continuous.is_none()
            && !room.doorway_3d.to.trim().is_empty()
        {
            return Err(format!(
                "{} uses a legacy doorway with cloth: select a continuous portal or remove the doorway",
                scene.name
            ));
        }
    }
    Ok(())
}

/// Play and Build must agree on every scene, including scenes entered later.
pub fn validate_native_physics_target(
    project: &Project,
    native_desktop: bool,
) -> Result<(), String> {
    project.multiplayer.require_standard_player()?;
    crate::planet::validate(project)?;
    crate::celestial::validate(project)?;
    if project.checkpoint.is_some() {
        if !native_desktop || cfg!(any(target_arch = "wasm32", target_os = "android")) {
            return Err("Checkpoint rooms need the local offline player: choose this desktop and turn off VR".into());
        }
        crate::checkpoint_room::validate(project)?;
    }
    if project.living.enabled
        && let Some(spec) = &project.living.materials
    {
        if !native_desktop || has_native_physics(project) {
            return Err("Finite materials need ordinary desktop physics: choose a desktop target without VR, continuous portals or cloth".into());
        }
        spec.validate_project(project)?;
        spec.validate_clock(project, &project.living.clock)?;
        if let Some(problem) = crate::living::rules::check(&project.living)
            .into_iter()
            .find(|p| !p.warning)
        {
            return Err(problem.message);
        }
    }
    for scene in &project.scenes {
        let guard = DocumentGuard::actors(&scene.actors);
        let feature = match guard {
            DocumentGuard::Ordinary | DocumentGuard::Materials | DocumentGuard::Planets => continue,
            DocumentGuard::ContinuousPortals => "Continuous portals",
            DocumentGuard::Cloth => "Deformable surfaces",
        };
        if !native_desktop {
            return Err(format!(
                "{feature} need a desktop player: choose a desktop target and turn off VR"
            ));
        }
        if project.multiplayer.enabled {
            return Err(format!(
                "{feature} need single-player physics: turn off multiplayer in Project settings"
            ));
        }
        if guard == DocumentGuard::Cloth {
            validate_cloth_scene(scene)?;
        }
        let Some((source, room)) = continuous_room(scene) else {
            continue;
        };
        if !scene.world.mode.is_3d() {
            return Err(format!(
                "{} has a continuous portal in 2D: switch the scene to 3D or remove the portal",
                scene.name
            ));
        }
        let link = &room.doorway_3d;
        let Some((target, other)) = scene
            .actor(&link.to)
            .filter(|actor| !link.to.trim().is_empty() && actor.id != source.id)
            .and_then(|actor| actor.components.room().map(|room| (actor, room)))
        else {
            return Err(format!(
                "{} has no valid portal destination: choose a different room in {}",
                source.name, scene.name
            ));
        };
        let links = scene
            .actors
            .iter()
            .filter_map(|actor| actor.components.room())
            .filter(|room| {
                let link = &room.doorway_3d;
                link.continuous.is_some() || !link.to.trim().is_empty()
            });
        if links.count() != 1 {
            return Err(format!(
                "{} has multiple doorway links: keep just one two-way continuous portal",
                scene.name
            ));
        }
        let a = portal_room_bounds(scene, source, room)?;
        let b = portal_room_bounds(scene, target, other)?;
        if (0..3).all(|i| a.min[i] < b.max[i] && b.min[i] < a.max[i]) {
            return Err(format!(
                "{} and {} overlap: move the portal rooms apart",
                source.name, target.name
            ));
        }
        let motion = link.continuous.and_then(|spec| spec.motion);
        if let Some(motion) = motion {
            motion
                .validate()
                .map_err(|error| format!("{}: {error}", source.name))?;
        }
        let Some(door) = Doorway3::new(a, b, link) else {
            return Err(format!(
                "{} has an invalid continuous portal: use version 1, positive opening sizes and finite offsets and rotations",
                source.name
            ));
        };
        if !fits_face(a, link.face, link.size, link.offset)
            || !fits_face(b, link.to_face, link.size, link.to_offset)
        {
            return Err(format!(
                "{} has a portal outside its room face: reduce the size or offsets to fit both faces",
                source.name
            ));
        }
        if !door.openings_separate(motion) {
            return Err(format!(
                "{} has potentially intersecting openings: move the mouths apart or reduce their travel",
                source.name
            ));
        }
    }
    Ok(())
}

pub fn validate_native_physics(project: &Project) -> Result<(), String> {
    validate_native_physics_target(project, true)
}

pub use validate_native_physics as validate_continuous_portals;
pub use validate_native_physics_target as validate_continuous_portal_target;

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
    pub fn new(mut project: Project) -> Self {
        crate::captured::strip(&mut project);
        let mut pack = PACK_BASE;
        if let Some(spec) = project.checkpoint.as_mut() {
            pack = PACK_CHECKPOINT;
            if !spec.export_archive {
                spec.archive = false;
                spec.import = false;
            }
            if spec.scenario == crate::checkpoint_room::Scenario::Scene && !spec.import {
                crate::checkpoint_room::scene::conceal(&mut project);
            }
        }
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
            pack = pack.max(if project.living.materials.is_some() {
                PACK_MATERIALS
            } else {
                PACK_LIVING
            });
        }
        if let Some(required) = native_pack_version(&project) {
            pack = pack.max(required);
        }
        if has_creatures(&project) {
            pack = PACK_CREATURES;
        }
        if crate::planet::used(&project) {
            pack = PACK_PLANETS;
        }
        if crate::celestial::used(&project) {
            pack = PACK_CELESTIAL;
        } else {
            // One that is off is its author's own business.
            project.celestial = None;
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
            validate_native_physics(&self.project)?;
            crate::multiplayer::players::check_inputs(&self.project.settings.input)?;
            let digest = crate::multiplayer::source_digest(root)?;
            self.pack = self.pack.max(PACK_MULTIPLAYER);
            self.project.multiplayer.packed_content = Some(digest.clone());
            self.multiplayer_content = Some(digest);
        }
        Ok(())
    }

    fn check_physics_version(&self) -> Result<(), String> {
        self.project.multiplayer.require_standard_player()?;
        let creatures = has_creatures(&self.project);
        if creatures && self.project.checkpoint.is_some() {
            return Err("Checkpoint rooms cannot hold creatures: turn off one of them".into());
        }
        let celestial = crate::celestial::used(&self.project);
        if celestial != (self.pack == PACK_CELESTIAL) {
            return Err("The star system does not match this pack: rebuild the game".into());
        }
        crate::celestial::validate(&self.project)?;
        let planets = crate::planet::used(&self.project);
        if !celestial && planets != (self.pack == PACK_PLANETS) {
            return Err("Planets do not match this pack: rebuild the game".into());
        }
        crate::planet::validate(&self.project)?;
        let planets = planets || celestial;
        if !planets && creatures != (self.pack == PACK_CREATURES) {
            return Err("Creatures do not match this pack: rebuild the game".into());
        }
        if self.project.checkpoint.is_some() != (self.pack == PACK_CHECKPOINT) {
            return Err(
                "Checkpoint settings do not match the pack version: rebuild the game".into(),
            );
        }
        if let Some(spec) = &self.project.checkpoint {
            validate_native_physics(&self.project)?;
            if self.project.actors.is_empty() {
                return Err("Empty scene: add a square or ball and rebuild the game".into());
            }
            if spec.scenario == crate::checkpoint_room::Scenario::Scene && !spec.import {
                let mut guarded = self.project.clone();
                crate::checkpoint_room::scene::conceal(&mut guarded);
                if guarded != self.project {
                    return Err("Unprotected dialogue: rebuild the offline game".into());
                }
            }
            if !self.project.systems.is_empty()
                || !self.plugins.is_empty()
                || self.multiplayer_content.is_some()
                || self.simulation_revision.is_some()
                || (!spec.export_archive && (spec.archive || spec.import))
            {
                return Err(
                    "Unsupported checkpoint payload or permissions: rebuild the offline game"
                        .into(),
                );
            }
        }
        let materials = self.project.living.enabled && self.project.living.materials.is_some();
        // Either number says an older player can't play it, whatever else it holds.
        let newer = creatures || planets;
        if !newer && materials != (self.pack == PACK_MATERIALS) {
            return Err("Material settings do not match this pack: rebuild the game".into());
        }
        if materials {
            validate_native_physics(&self.project)?;
        }
        let required = native_pack_version(&self.project);
        let advertised = matches!(
            self.pack,
            PACK_CONTINUOUS_PORTALS | PACK_CLOTH | PACK_SIMULATION_PHYSICS
        )
        .then_some(self.pack);
        if !newer && required != advertised {
            return Err(
                "Native physics settings do not match the pack version: rebuild the game".into(),
            );
        }
        if required.is_some() {
            if self.multiplayer_content.is_some() {
                return Err(
                    "Native single-player physics cannot use multiplayer data: rebuild for one player".into(),
                );
            }
            validate_native_physics(&self.project)?;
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
        if !(PACK_BASE..=PACK_VERSION).contains(&header.pack) {
            return Err(format!(
                "{origin} is a version {} game pack: use a player that supports it or rebuild the game",
                header.pack
            ));
        }
        let mut pack: GamePack =
            serde_json::from_str(text).map_err(|e| format!("{origin}: {e}"))?;
        if pack.pack == PACK_CHECKPOINT {
            crate::project::check_room_json(text, &pack).map_err(|e| format!("{origin}: {e}"))?;
        }
        pack.check_physics_version()
            .map_err(|e| format!("{origin}: {e}"))?;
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
        if pack.pack == PACK_CHECKPOINT {
            pack.check_physics_version()
                .map_err(|e| format!("{origin}: {e}"))?;
        }
        Ok(pack)
    }

    fn check_simulation(&self) -> Result<(), String> {
        let Some(graph) = &self.project.simulation else {
            if matches!(self.pack, PACK_SIMULATION | PACK_SIMULATION_PHYSICS)
                || self.simulation_revision.is_some()
            {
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
        self.check_physics_version()?;
        self.check_simulation()?;
        let json = serde_json::to_string(self).map_err(|e| e.to_string())?;
        std::fs::write(path, json).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// A staged reader must recognize the actual room and the exact pack bytes.
pub fn checkpoint_receipt(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let pack = GamePack::from_json(&text, &path.display().to_string())?;
    if pack.pack != PACK_CHECKPOINT {
        return Err("Not a checkpoint game: choose a checkpoint pack".into());
    }
    Ok(format!(
        "checkpoint-v1 {:x}",
        Sha256::digest(text.as_bytes())
    ))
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
    use crate::components::ActorComponent;
    use crate::scene::Mode;
    use crate::tilemap::{ContinuousPortal, PortalMotion, RoomDoorway3};

    fn room_actor<'a>(project: &'a mut Project, named: &str) -> &'a mut Actor {
        project
            .active_scene_mut()
            .actors
            .iter_mut()
            .find(|actor| actor.name == named)
            .unwrap()
    }

    fn link<'a>(project: &'a mut Project, named: &str) -> &'a mut RoomDoorway3 {
        let actor = room_actor(project, named);
        let Some(ActorComponent::Room { room }) = actor.components.get_mut("Room") else {
            panic!("missing room {named}");
        };
        &mut room.doorway_3d
    }

    #[test]
    fn continuous_portals_require_an_exact_fit_on_each_face() {
        let mut project = portal_project();
        for (size, offset, to_offset) in [
            ([3.1, 1.], [0.; 2], [0.; 2]),
            ([1., 3.1], [0.; 2], [0.; 2]),
            ([1.5; 2], [-1.26, 0.], [0.; 2]),
            ([1.5; 2], [0.; 2], [0., 1.26]),
        ] {
            let portal = link(&mut project, "Hall");
            portal.size = size;
            portal.offset = offset;
            portal.to_offset = to_offset;
            assert!(
                validate_continuous_portals(&project)
                    .unwrap_err()
                    .contains("fit")
            );
        }
        let portal = link(&mut project, "Hall");
        portal.size = [3.; 2];
        portal.offset = [-0.5, 0.];
        portal.to_offset = [0., 0.5];
        validate_continuous_portals(&project).unwrap();
    }

    #[test]
    fn continuous_portals_require_two_stable_static_room_ids() {
        fn reject(p: &Project, named: &str, change: impl FnOnce(&mut Actor)) {
            let mut altered = p.clone();
            change(room_actor(&mut altered, named));
            assert!(validate_continuous_portals(&altered).is_err());
        }

        let mut project = portal_project();
        let source = room_actor(&mut project, "Hall").id.clone();
        let target = room_actor(&mut project, "Shaft").id.clone();
        project.active_scene_mut().actors.reverse();
        validate_continuous_portals(&project).unwrap();
        let (actor, room) = continuous_room(project.active_scene()).unwrap();
        assert_eq!((&actor.id, &room.doorway_3d.to), (&source, &target));

        for named in ["Hall", "Shaft"] {
            let mut duplicate = project.clone();
            let copy = room_actor(&mut duplicate, named).clone();
            duplicate.active_scene_mut().actors.push(copy);
            assert!(validate_continuous_portals(&duplicate).is_err());
            reject(&project, named, |a| a.id.clear());
            reject(&project, named, |a| {
                a.components.placement_mut().stretch[1] = -1.
            });
            reject(&project, named, |a| a.components.placement_mut().scale = 2.);
            let parent = if named == "Hall" { &target } else { &source };
            reject(&project, named, |a| a.components.set_parent(parent));
            reject(&project, named, |a| {
                a.components.insert(ActorComponent::Rigidbody {
                    rigidbody: Default::default(),
                });
            });
            for body in [BodyKind::Dynamic, BodyKind::Kinematic, BodyKind::Static] {
                let mut altered = project.clone();
                room_actor(&mut altered, named)
                    .components
                    .set_physics(crate::scene::Physics {
                        body,
                        ..Default::default()
                    });
                assert_eq!(
                    validate_continuous_portals(&altered).is_ok(),
                    body == BodyKind::Static
                );
            }
        }
    }

    #[test]
    fn continuous_portals_separate_interiors_and_finite_rotated_mouths() {
        let mut project = portal_project();
        let portal = link(&mut project, "Hall");
        portal.to_face = RoomFace::Left;
        portal.to_offset = [0.; 2];
        portal.offset = [0.; 2];
        portal.continuous = Some(ContinuousPortal::default());
        let move_shaft = |p: &mut Project, x| {
            room_actor(p, "Shaft").components.placement_mut().position[0] = x;
        };
        move_shaft(&mut project, 0.9);
        assert!(
            validate_continuous_portals(&project)
                .unwrap_err()
                .contains("overlap")
        );
        // The rooms touch. Coplanar openings are valid only when separated.
        move_shaft(&mut project, 1.);
        assert!(
            validate_continuous_portals(&project)
                .unwrap_err()
                .contains("openings")
        );
        link(&mut project, "Hall").to_offset[1] = 1.51;
        validate_continuous_portals(&project).unwrap();

        move_shaft(&mut project, 1.5);
        let portal = link(&mut project, "Hall");
        portal.to_offset = [0.; 2];
        portal.continuous.as_mut().unwrap().to_rotation[2] = 90.;
        assert!(
            validate_continuous_portals(&project)
                .unwrap_err()
                .contains("openings")
        );

        // Parallel tilted rectangles with overlapping world boxes still have a gap.
        let spec = link(&mut project, "Hall").continuous.as_mut().unwrap();
        spec.rotation[2] = 45.;
        spec.to_rotation[2] = 45.;
        validate_continuous_portals(&project).unwrap();
    }

    fn portal_project() -> Project {
        let mut project = crate::physics::sample::build("doorways", "Hall", Mode::ThreeD).unwrap();
        link(&mut project, "Hall").continuous = Some(ContinuousPortal {
            rotation: [7., -12., 61.],
            to_rotation: [-31., 14., 3.],
            ..Default::default()
        });
        project
    }

    #[test]
    fn portal_motion_checks_the_whole_path_including_between_the_turnarounds() {
        let mut project = portal_project();
        let portal = link(&mut project, "Hall");
        portal.to_face = RoomFace::Left;
        portal.offset = [0.; 2];
        portal.to_offset = [0.; 2];
        portal.continuous = Some(ContinuousPortal::default());
        let mut check = |velocity, to_velocity| {
            let spec = link(&mut project, "Hall").continuous.as_mut().unwrap();
            spec.motion = Some(PortalMotion {
                velocity,
                to_velocity,
                ..Default::default()
            });
            validate_continuous_portals(&project)
        };
        // The mouths sit 2 m apart at rest. One travels 3 m in each direction.
        let err = check([2., 0., 0.], [0.; 3]).unwrap_err();
        assert!(err.contains("intersecting openings"), "{err}");
        assert!(check([0.; 3], [2., 0., 0.]).is_err());
        check([2., 0., 0.], [2., 0., 0.]).unwrap();
        // Their X projections coincide only after their Y projections have separated.
        check([2., 3., 0.], [0.; 3]).unwrap();
    }

    #[test]
    fn portal_motion_checks_mid_swing_overlap_and_slender_clearances() {
        let mut project = portal_project();
        let portal = link(&mut project, "Hall");
        portal.to_face = RoomFace::Left;
        portal.offset = [0.; 2];
        portal.to_offset = [0.; 2];
        portal.continuous = Some(ContinuousPortal::default());
        let mut check = |gap: f32, motion| {
            room_actor(&mut project, "Shaft")
                .components
                .placement_mut()
                .position[0] = 1. + gap;
            link(&mut project, "Hall")
                .continuous
                .as_mut()
                .unwrap()
                .motion = Some(motion);
            validate_continuous_portals(&project)
        };
        // At rest and both turnarounds the planes are parallel. At 90 degrees
        // the source edge reaches 0.75 m towards the destination.
        let swing = PortalMotion {
            angular_velocity: [0., 0., 120.],
            ..Default::default()
        };
        for gap in [0.5, 0.75, 0.75005] {
            assert!(
                check(gap, swing)
                    .unwrap_err()
                    .contains("intersecting openings")
            );
        }
        check(0.752, swing).unwrap();
        check(
            0.752,
            PortalMotion {
                period: 120.,
                angular_velocity: [0., 0., 180.],
                ..Default::default()
            },
        )
        .unwrap();
        // Rotation around the face normals keeps even a narrow gap open.
        let spin = PortalMotion {
            period: 120.,
            angular_velocity: [180., 0., 0.],
            to_angular_velocity: [-180., 0., 0.],
            ..Default::default()
        };
        check(0.001, spin).unwrap();
    }

    #[test]
    fn portal_motion_preserves_static_documents_and_rejects_unsupported_rates() {
        let mut project = portal_project();
        let portal = link(&mut project, "Hall");
        let old = serde_json::to_value(&*portal).unwrap();
        assert!(old["continuous"].get("motion").is_none());
        assert_eq!(
            serde_json::from_value::<RoomDoorway3>(old).unwrap(),
            *portal
        );
        let motion: PortalMotion = serde_json::from_str(r#"{"velocity":[1,0,0]}"#).unwrap();
        assert_eq!(
            motion,
            PortalMotion {
                velocity: [1., 0., 0.],
                ..Default::default()
            }
        );
        portal.continuous.as_mut().unwrap().motion = Some(motion);
        let pack = GamePack::new(project.clone());
        let text = serde_json::to_string(&pack).unwrap();
        let mut read = GamePack::from_json(&text, "moving").unwrap();
        assert_eq!(
            link(&mut read.project, "Hall").continuous.unwrap().motion,
            Some(motion)
        );
        let spinning = PortalMotion {
            angular_velocity: [108., 144., 0.],
            to_angular_velocity: [0., 0., -180.],
            ..motion
        };
        link(&mut project, "Hall")
            .continuous
            .as_mut()
            .unwrap()
            .motion = Some(spinning);
        let pack = GamePack::new(project.clone());
        assert_eq!(pack.pack, PACK_CONTINUOUS_PORTALS);
        let json = serde_json::to_string(&pack).unwrap();
        let mut read = GamePack::from_json(&json, "spinning").unwrap();
        assert_eq!(
            link(&mut read.project, "Hall").continuous.unwrap().motion,
            Some(spinning)
        );
        assert!(validate_continuous_portal_target(&read.project, false).is_err());
        read.project.multiplayer.enabled = true;
        assert!(validate_continuous_portals(&read.project).is_err());
        for bad in [
            PortalMotion {
                period: 0.49,
                ..motion
            },
            PortalMotion {
                period: 120.01,
                ..motion
            },
            PortalMotion {
                period: f32::NAN,
                ..motion
            },
            PortalMotion {
                velocity: [12., 12., 0.],
                ..motion
            },
            PortalMotion {
                to_velocity: [f32::INFINITY, 0., 0.],
                ..motion
            },
            PortalMotion {
                velocity: [0., 0., f32::NAN],
                ..motion
            },
            PortalMotion {
                angular_velocity: [0., 180.01, 0.],
                ..motion
            },
            PortalMotion {
                to_angular_velocity: [128., 0., 128.],
                ..motion
            },
            PortalMotion {
                angular_velocity: [f32::INFINITY, 0., 0.],
                ..motion
            },
            PortalMotion {
                to_angular_velocity: [0., f32::NAN, 0.],
                ..motion
            },
        ] {
            let spec = link(&mut project, "Hall").continuous.as_mut().unwrap();
            spec.motion = Some(bad);
            assert!(validate_continuous_portals(&project).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_visual_graph_and_native_physics_require_both_readers() {
        use crate::project::{export_project, read_project, read_project_dir, save_project};
        use crate::simulation::{Graph, Preset};

        for cloth in [false, true] {
            let mut project = portal_project();
            if cloth {
                let mut curtain = Actor::blank("Canvas", Mode::ThreeD);
                curtain
                    .components
                    .insert(ActorComponent::DeformableSurface {
                        surface: Default::default(),
                    });
                project.add_actor(curtain);
            }
            let before = GamePack::new(project.clone());
            assert_eq!(
                before.pack,
                if cloth {
                    PACK_CLOTH
                } else {
                    PACK_CONTINUOUS_PORTALS
                }
            );
            project.simulation = Some(Graph::preset(Preset::Fireflies));
            let temp = tempfile::tempdir().unwrap();
            save_project(&project, temp.path()).unwrap();
            let saved = read_project_dir(temp.path()).unwrap();
            let file = temp.path().join("Mixed.blockloom");
            export_project(&saved, &file).unwrap();
            let loaded = read_project(&file).unwrap();
            assert_eq!(loaded.simulation, project.simulation);
            let pack = GamePack::new(loaded);
            let path = pack_path(temp.path());
            assert_eq!(pack.pack, PACK_SIMULATION_PHYSICS);
            pack.write(&path).unwrap();
            let mut read = GamePack::read(&path).unwrap();
            assert_eq!(read, pack);
            assert_eq!(
                link(&mut read.project, "Hall").continuous,
                link(&mut project, "Hall").continuous
            );
            for old in [PACK_CONTINUOUS_PORTALS, PACK_CLOTH, PACK_SIMULATION] {
                let mut invalid = pack.clone();
                invalid.pack = old;
                assert!(invalid.write(&path).is_err());
                let text = serde_json::to_string(&invalid).unwrap();
                assert!(GamePack::from_json(&text, "downgraded").is_err());
                assert_eq!(GamePack::read(&path).unwrap(), pack);
            }
            read.project.simulation = None;
            assert!(read.write(&path).is_err());
            assert_eq!(GamePack::new(read.project).pack, before.pack);
            let mut graph_only = Project::starter("Graph", Mode::ThreeD);
            graph_only.simulation = project.simulation;
            read = GamePack::new(graph_only);
            assert_eq!(read.pack, PACK_SIMULATION);
            read.pack = PACK_SIMULATION_PHYSICS;
            assert!(read.write(&path).is_err());
        }
    }

    #[test]
    fn continuous_portals_alone_raise_the_doorway_pack_version() {
        let mut project = portal_project();
        let spec = link(&mut project, "Hall").continuous.take();
        let legacy = GamePack::new(project.clone());
        assert_eq!(legacy.pack, PACK_BASE);
        assert!(
            !serde_json::to_string(&legacy)
                .unwrap()
                .contains("\"continuous\"")
        );
        assert!(validate_continuous_portal_target(&legacy.project, false).is_ok());

        link(&mut project, "Hall").continuous = spec;
        let mut pack = GamePack::new(project);
        assert_eq!(pack.pack, PACK_CONTINUOUS_PORTALS);
        let dir = tempfile::tempdir().unwrap();
        let path = pack_path(dir.path());
        pack.write(&path).unwrap();
        let mut read = GamePack::read(&path).unwrap();
        assert_eq!(link(&mut read.project, "Hall").continuous, spec);
        assert!(read.multiplayer_content.is_none());

        pack.pack = PACK_BASE;
        let downgraded = serde_json::to_string(&pack).unwrap();
        assert!(GamePack::from_json(&downgraded, "downgraded").is_err());
        assert!(pack.write(&path).is_err());
        assert_eq!(GamePack::read(&path).unwrap().pack, PACK_CONTINUOUS_PORTALS);
    }

    #[test]
    fn continuous_portals_validate_both_ends_before_normalization() {
        let mut project = portal_project();
        let original = link(&mut project, "Hall").clone();
        for invalid in [
            RoomDoorway3 {
                to: "missing".into(),
                ..original.clone()
            },
            RoomDoorway3 {
                size: [0., 1.],
                ..original.clone()
            },
            RoomDoorway3 {
                continuous: Some(ContinuousPortal {
                    version: 2,
                    ..Default::default()
                }),
                ..original.clone()
            },
        ] {
            *link(&mut project, "Hall") = invalid;
            let pack = GamePack::new(project.clone());
            let json = serde_json::to_string(&pack).unwrap();
            assert!(GamePack::from_json(&json, "invalid").is_err());
        }
        *link(&mut project, "Hall") = original.clone();
        link(&mut project, "Hall")
            .continuous
            .as_mut()
            .unwrap()
            .to_rotation[0] = f32::NAN;
        assert!(validate_continuous_portals(&project).is_err());

        *link(&mut project, "Hall") = original;
        let hall = continuous_room(project.active_scene())
            .unwrap()
            .0
            .id
            .clone();
        link(&mut project, "Shaft").to = hall;
        assert!(validate_continuous_portals(&project).is_err());
        link(&mut project, "Shaft").to.clear();
        project.active_scene_mut().world.mode = Mode::TwoD;
        assert!(validate_continuous_portals(&project).is_err());
    }

    #[test]
    fn continuous_portals_refuse_network_and_unsupported_targets_before_export() {
        let mut project = Project::starter("Menu", Mode::TwoD);
        project.scenes.push(portal_project().active_scene().clone());
        assert!(validate_continuous_portal_target(&project, true).is_ok());
        assert!(validate_continuous_portal_target(&project, false).is_err());
        let dir = tempfile::tempdir().unwrap();
        for triple in ["wasm32-unknown-unknown", "aarch64-linux-android"] {
            let err = crate::build::build(
                &project,
                dir.path(),
                crate::build::target(triple).unwrap(),
                &dir.path().join("unused"),
                dir.path(),
                Default::default(),
            )
            .unwrap_err();
            assert!(err.contains("desktop"), "{err}");
            assert_eq!(dir.path().read_dir().unwrap().count(), 0);
        }
        project.multiplayer.enabled = true;
        let mut pack = GamePack::new(project);
        let err = pack.bind_multiplayer(dir.path()).unwrap_err();
        assert!(err.contains("multiplayer"), "{err}");
        assert!(GamePack::from_json(&serde_json::to_string(&pack).unwrap(), "network").is_err());
    }

    #[test]
    fn living_world_packs_keep_their_version_and_support_native_physics() {
        let round_trip = |pack: &GamePack| {
            GamePack::from_json(&serde_json::to_string(pack).unwrap(), "living world")
        };
        let mut project = Project::starter("Valley", Mode::ThreeD);
        project.living.enabled = true;
        let mut pack = GamePack::new(project);
        assert_eq!(pack.pack, 6);
        assert_eq!(round_trip(&pack).unwrap(), pack);
        pack.project.multiplayer.enabled = true;
        assert!(round_trip(&pack).unwrap_err().contains("hash"));
        pack.multiplayer_content = Some("a".repeat(64));
        assert_eq!(
            round_trip(&pack)
                .unwrap()
                .project
                .multiplayer
                .packed_content,
            pack.multiplayer_content
        );

        // Creatures need a player that knows them, whatever else is there.
        for mut project in [Project::starter("Zoo", Mode::ThreeD), portal_project()] {
            project.living.enabled = true;
            project.living.creatures = Some(Box::default());
            let mut pack = GamePack::new(project);
            assert_eq!(pack.pack, 13);
            assert_eq!(round_trip(&pack).unwrap(), pack);
            pack.pack = PACK_LIVING;
            assert!(round_trip(&pack).unwrap_err().contains("Creatures"));
        }
        let mut other = GamePack::new(Project::starter("Checkpoint", Mode::ThreeD));
        other.pack = PACK_CHECKPOINT;
        assert!(
            round_trip(&other)
                .unwrap_err()
                .contains("Checkpoint settings")
        );
        let mut both = Project::starter("Both", Mode::ThreeD);
        both.living.enabled = true;
        both.living.creatures = Some(Box::default());
        both.checkpoint = Some(Default::default());
        assert!(
            round_trip(&GamePack::new(both))
                .unwrap_err()
                .contains("cannot hold creatures")
        );

        let mut project = portal_project();
        project.living.enabled = true;
        let mut pack = GamePack::new(project);
        assert_eq!(pack.pack, 7);
        assert_eq!(round_trip(&pack).unwrap(), pack);
        pack.pack = PACK_LIVING;
        assert!(round_trip(&pack).is_err());
    }

    #[test]
    fn multiplayer_packs_still_require_their_content_hash() {
        let mut pack = GamePack::new(Project::starter("LAN", Mode::ThreeD));
        pack.pack = PACK_MULTIPLAYER;
        pack.project.multiplayer.enabled = true;
        let json = serde_json::to_string(&pack).unwrap();
        assert!(
            GamePack::from_json(&json, "bad")
                .unwrap_err()
                .contains("hash")
        );
        pack.multiplayer_content = Some("a".repeat(64));
        let json = serde_json::to_string(&pack).unwrap();
        let restored = GamePack::from_json(&json, "network").unwrap();
        assert_eq!(
            restored.project.multiplayer.packed_content,
            pack.multiplayer_content
        );
    }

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

        // A future writer may use an entirely different payload.
        let version = PACK_VERSION + 1;
        std::fs::write(&path, format!(r#"{{"pack":{version}}}"#)).unwrap();

        let error = GamePack::read(&path).unwrap_err();
        assert!(
            error.contains(&format!("version {version} game pack")),
            "{error}"
        );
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

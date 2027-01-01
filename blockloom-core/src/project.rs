//! The saved document: a world, the actors in it, and one block canvas per
//! actor.
//!
//! Each actor owns a `BlockGraph`, so switching actors in the editor swaps the
//! canvas the way switching macros does in Blockwork. Variables come in two
//! scopes: an actor's own (on its graph, private to it) and the project's
//! ([`Project::globals`], shared by every actor - a score, a level number).
//!
//! On disk a project is a folder, not a file: `<name>/project.blockloom` next
//! to an `assets/` the project's own files live in. The app owns the folder
//! name and keeps it matched to the project's; where the folder sits is the
//! user's choice, so [`crate::library`] remembers the ones it has opened.

use crate::blocks::{ActorGraph, BlockKind, DictDef, InstructionKind, ListDef, VariableDef};
use crate::components::{ActorComponent, CameraAttach, CameraView, Components};
use crate::physics::DocumentGuard;
use crate::scene::{Mode, Physics, Placement, Visual, World};
use crate::value::Evaluated;
use blockloom_plugin_api::record::PluginRecord;
use blockloom_schema_derive::Schema;
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};

/// File extension of a saved project.
pub const PROJECT_EXTENSION: &str = "blockloom";

/// The document inside a project folder. A project is a folder so it has
/// somewhere to keep its assets; this is the part that holds the blocks.
pub const PROJECT_FILE: &str = "project.blockloom";

/// Where a project folder keeps its assets.
pub const ASSETS_DIR: &str = "assets";

/// Beside the assets: pictures and examples a creator works from. They may
/// be somebody else's or private, so they stay in this folder. No build and
/// no exported project carries them.
pub const REFERENCES_DIR: &str = "references";

/// File extension of a saved scene asset. Each scene lives as its own file
/// under [`SCENES_DIR`], Unity-style, so scenes can be shared, duplicated
/// and versioned like any other asset.
pub const SCENE_EXTENSION: &str = "blockscene";

/// Where a project folder keeps its scene assets, relative to the folder.
/// Under `assets/` so the asset tray lists them beside everything else.
pub const SCENES_DIR: &str = "assets/scenes";

/// The scene file shape [`SceneFile`] writes. Bumped when it changes.
pub const SCENE_FORMAT: u32 = 1;

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn default_visual() -> Visual {
    Visual::Rect {
        color: "#4C97FF".to_string(),
        size: [80.0, 80.0],
    }
}

/// What an actor created mid-run looks like until something says otherwise.
fn blank_visual(mode: Mode) -> Visual {
    if mode.is_3d() {
        Visual::Cuboid {
            color: "#4C97FF".to_string(),
            size: [1.0, 1.0, 1.0],
        }
    } else {
        Visual::Rect {
            color: "#4C97FF".to_string(),
            size: [60.0, 60.0],
        }
    }
}

/// One thing in the world, with its own canvas. What the actor *is* lives in
/// [`Actor::components`]; its `BlockGraph` is flattened into the same JSON
/// object, so an actor still reads as one record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(from = "ActorRepr")]
pub struct Actor {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub components: Components,
    #[serde(flatten)]
    pub graph: ActorGraph,
}

/// What an actor deserializes through, so pre-component documents - which
/// kept the same four properties as flat fields - still load. Each one that
/// is present and has no component yet becomes that component.
#[derive(Deserialize)]
struct ActorRepr {
    id: String,
    name: String,
    #[serde(default)]
    components: Components,
    #[serde(default)]
    visual: Option<Visual>,
    #[serde(default)]
    placement: Option<Placement>,
    #[serde(default)]
    physics: Option<Physics>,
    #[serde(default)]
    visible: Option<bool>,
    #[serde(flatten)]
    graph: ActorGraph,
}

impl From<ActorRepr> for Actor {
    fn from(repr: ActorRepr) -> Self {
        let ActorRepr {
            id,
            name,
            mut components,
            visual,
            placement,
            physics,
            visible,
            graph,
        } = repr;
        // An actor written before components had all four, so a document with
        // none of them at all is a component-era one that dropped them.
        let legacy =
            visual.is_some() || placement.is_some() || physics.is_some() || visible.is_some();
        if legacy {
            if !components.contains("Place") {
                components.0.push(ActorComponent::Place {
                    placement: placement.unwrap_or_default(),
                });
            }
            if !components.contains("Look") {
                components.0.push(ActorComponent::Look {
                    visual: visual.unwrap_or_else(default_visual),
                });
            }
            if !components.contains("Render") {
                components.0.push(ActorComponent::Render {
                    visible: visible.unwrap_or(true),
                    layer: 0,
                });
            }
            if !components.contains("Body")
                && let Some(physics) = physics
            {
                components.0.push(ActorComponent::Body { physics });
            }
        }
        Self {
            id,
            name,
            components,
            graph,
        }
    }
}

impl Deref for Actor {
    type Target = ActorGraph;

    fn deref(&self) -> &ActorGraph {
        &self.graph
    }
}

impl DerefMut for Actor {
    fn deref_mut(&mut self) -> &mut ActorGraph {
        &mut self.graph
    }
}

impl Actor {
    pub fn new(name: impl Into<String>, visual: Visual) -> Self {
        Self {
            id: new_id(),
            name: name.into(),
            components: Components::new(visual),
            graph: ActorGraph::new(),
        }
    }

    /// A brand-new actor made mid-run by a `create actor` block or a script:
    /// somewhere to stand, something plain to see, and no blocks at all. What
    /// it does next is whatever another actor's blocks do to it.
    pub fn blank(name: impl Into<String>, mode: Mode) -> Self {
        Self::new(name, blank_visual(mode))
    }

    /// What the actor looks like, or `None` when it has no `Look` component.
    pub fn visual(&self) -> Option<&Visual> {
        self.components.visual()
    }

    /// Assigns fresh persistent ids to any `EncounterZone` on this actor so a
    /// duplicate or prefab copy never shares identity with its source.
    pub fn refresh_zone_ids(&mut self) {
        for component in self.components.iter_mut() {
            if let ActorComponent::EncounterZone { zone_id, .. } = component {
                *zone_id = crate::encounter::new_zone_id();
            }
        }
    }

    /// Re-expresses everything here that is a length (where it stands, what
    /// it looks like, where it hangs off its parent, its joint) in `to`'s
    /// units, when `from` is the other dimension. A 2D z is only a draw
    /// order, so it does not survive the way a 3D one does.
    pub fn convert_units(&mut self, from: Mode, to: Mode) {
        if from == to {
            return;
        }
        let length = |value: f32| to.length_from(from, value);
        let flatten = |position: [f32; 3]| {
            [
                length(position[0]),
                length(position[1]),
                if to.is_3d() { length(position[2]) } else { 0.0 },
            ]
        };
        let placement = self.components.placement_mut();
        placement.position = flatten(placement.position);
        if let Some(visual) = self.components.visual() {
            let converted = visual_for_mode(visual, to);
            self.components.set_visual(converted);
        }
        if let Some(offset) = self.components.parent_offset() {
            self.components.set_parent_offset(Some(flatten(offset)));
        }
        if let Some(ActorComponent::Joint { joint }) = self.components.get_mut("Joint") {
            joint.anchor = joint.anchor.map(length);
            joint.length = length(joint.length);
        }
        for component in self.components.iter_mut() {
            if let ActorComponent::Constraint { constraint } = component {
                constraint.anchor = constraint.anchor.map(length);
                constraint.connected_anchor = constraint.connected_anchor.map(length);
                constraint.min_distance = length(constraint.min_distance);
                constraint.max_distance = length(constraint.max_distance);
                constraint.spring.rest_length = length(constraint.spring.rest_length);
                if matches!(
                    constraint.kind,
                    crate::physics::ConstraintKind::Slider | crate::physics::ConstraintKind::Wheel
                ) {
                    constraint.limit.min = length(constraint.limit.min);
                    constraint.limit.max = length(constraint.limit.max);
                }
            }
        }
    }

    /// The actor this one hangs off, by id.
    pub fn parent(&self) -> Option<&str> {
        self.components.parent()
    }

    /// Where this actor stands in its parent's frame, if it was authored
    /// that way rather than in world coordinates.
    pub fn parent_offset(&self) -> Option<[f32; 3]> {
        self.components.parent_offset()
    }

    pub fn placement(&self) -> Placement {
        self.components.placement()
    }

    pub fn physics(&self) -> Physics {
        self.components.physics()
    }

    pub fn visible(&self) -> bool {
        self.components.visible()
    }

    pub fn camera(&self) -> Option<&CameraAttach> {
        self.components.camera()
    }

    /// Whether this actor survives `switch scene to`: an opt-in `Persist`
    /// component, authored or attached mid-run.
    pub fn persists(&self) -> bool {
        self.components.persists()
    }
}

/// One scene: its own world settings and its own actors. A project holds a
/// list of these; the editor shows one at a time and the runtime loads one.
/// Each scene carries its own `World` (including `mode`), so v1 supports
/// mixed 2D/3D scenes - a scene switch across dimensions rebuilds the
/// dim2/dim3 pipeline the way a project dimension switch does today.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct Scene {
    #[serde(default = "new_id")]
    pub id: String,
    #[serde(default = "default_scene_name")]
    pub name: String,
    /// Project-relative asset path of this scene's `.blockscene` file, e.g.
    /// `assets/scenes/Level 1.blockscene`. Empty in memory means the legacy
    /// id-named file; [`Scene::asset_path`] falls back to that.
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub world: World,
    #[serde(default)]
    pub actors: Vec<Actor>,
}

fn default_scene_name() -> String {
    "Scene 1".to_string()
}

impl Scene {
    pub fn new(name: impl Into<String>, mode: Mode) -> Self {
        let mut world = World {
            mode,
            gravity: World::default_gravity(mode),
            ..World::default()
        };
        if mode.is_3d() {
            world.camera = crate::scene::Camera::default();
        }
        let name = {
            let name = name.into();
            let trimmed = name.trim();
            if trimmed.is_empty() {
                default_scene_name()
            } else {
                trimmed.to_string()
            }
        };
        let path = scene_path_for_name(&name);
        Self {
            id: new_id(),
            name,
            path,
            world,
            actors: Vec::new(),
        }
    }

    /// Converts the scene to the target dimension. Actors keep their color and
    /// approximate size, while positions move between pixels and metres.
    pub fn switch_mode(&mut self, mode: Mode) {
        let previous = self.world.mode;
        if previous == mode {
            return;
        }

        self.world.gravity = if self.world.gravity == World::default_gravity(previous) {
            World::default_gravity(mode)
        } else {
            self.world.gravity.map(|g| mode.length_from(previous, g))
        };
        for actor in &mut self.actors {
            actor.convert_units(previous, mode);
        }
        for cue in &mut self.world.soundscape.hearing {
            cue.radius = mode
                .length_from(previous, cue.radius)
                .min(crate::sound::max_audible_distance(mode.is_3d()));
        }
        self.world.mode = mode;
    }

    pub fn actor(&self, id: &str) -> Option<&Actor> {
        self.actors.iter().find(|actor| actor.id == id)
    }

    pub fn actor_mut(&mut self, id: &str) -> Option<&mut Actor> {
        self.actors.iter_mut().find(|actor| actor.id == id)
    }

    /// An unused actor name based on `base` - `"Player"`, then `"Player 2"`.
    pub fn unique_actor_name(&self, base: &str) -> String {
        let base = base.trim();
        let base = if base.is_empty() { "Actor" } else { base };
        if !self.actors.iter().any(|a| a.name == base) {
            return base.to_string();
        }
        (2..)
            .map(|n| format!("{base} {n}"))
            .find(|candidate| !self.actors.iter().any(|a| &a.name == candidate))
            .expect("an unused name always exists")
    }

    /// Adds `actor`, giving it a name that doesn't collide.
    pub fn add_actor(&mut self, mut actor: Actor) -> String {
        actor.name = self.unique_actor_name(&actor.name);
        let id = actor.id.clone();
        self.actors.push(actor);
        id
    }

    /// Resolve sound references against the scene before an actor edit.
    fn reconcile_actor_sounds(&mut self, id: &str, rename: Option<&str>) {
        let mut names = HashMap::<String, Vec<String>>::new();
        let mut ids = std::collections::HashSet::new();
        for actor in &self.actors {
            ids.insert(actor.id.clone());
            names
                .entry(actor.name.to_ascii_lowercase())
                .or_default()
                .push(actor.id.clone());
        }
        // An empty player disables gating. The deleted ID can itself be a reusable name.
        let missing = std::cell::OnceCell::new();
        let absent = || {
            missing
                .get_or_init(|| format!("missing-{}", new_id()))
                .clone()
        };
        let myself = |s: &str| s.eq_ignore_ascii_case("me") || s.eq_ignore_ascii_case("myself");
        let safe = |s: &str, emitter: bool| {
            if emitter {
                !myself(s)
            } else {
                s.len() <= 128 && !s.contains(',') && !s.chars().any(char::is_control)
            }
        };
        let retarget = |value: &str, emitter: bool| -> Option<String> {
            let key = value.trim();
            if key.is_empty() || (emitter && myself(key)) {
                return None;
            }
            if ids.contains(key) {
                return (rename.is_none() && key == id).then(absent);
            }
            let matches = names.get(&key.to_ascii_lowercase())?;
            // Hearing breaks ties by ID. An ambiguous block target has no such guarantee.
            if emitter && matches.len() != 1 {
                return None;
            }
            let owner = matches.iter().min()?;
            let target = if owner == id {
                let Some(name) = rename else {
                    return Some(absent());
                };
                let taken = ids.contains(name)
                    || names
                        .get(&name.to_ascii_lowercase())
                        .is_some_and(|others| others.iter().any(|other| other != id));
                if !taken && safe(name, emitter) {
                    return Some(name.to_string());
                }
                id
            } else if rename.is_some_and(|name| name.eq_ignore_ascii_case(key)) {
                // A case-only collision must not steal the other actor's existing cue.
                owner.as_str()
            } else {
                return None;
            };
            Some(if safe(target, emitter) {
                target.to_string()
            } else {
                absent()
            })
        };
        for cue in &mut self.world.soundscape.hearing {
            if let Some(target) = retarget(&cue.player, false) {
                cue.player = target;
            }
            cue.listeners.retain_mut(|listener| {
                if let Some(target) = retarget(listener, false) {
                    if rename.is_none() {
                        return false;
                    }
                    *listener = target;
                }
                true
            });
        }
        for actor in &mut self.actors {
            actor.graph.walk_instructions_mut(&mut |ins| {
                if let InstructionKind::PlaySoundAt { target, .. }
                | InstructionKind::StopEmitterSound { target, .. }
                | InstructionKind::RetuneEmitterSound { target, .. } = &mut ins.kind
                    && let crate::value::Value::Text { value } = target
                    && let Some(target) = retarget(value, true)
                {
                    *value = target;
                }
            });
        }
    }

    /// Removes an actor and every reference other actors make to it by name.
    /// Returns whether it was there.
    pub fn remove_actor(&mut self, id: &str) -> bool {
        let Some(index) = self.actors.iter().position(|actor| actor.id == id) else {
            return false;
        };
        self.reconcile_actor_sounds(id, None);
        let removed = self.actors.remove(index);
        // Its children are left where they are rather than going with it -
        // a parent is an attachment, not an owner.
        for actor in &mut self.actors {
            if actor.components.parent() == Some(id) {
                actor.components.remove("Parent");
            }
            if actor
                .components
                .joint()
                .is_some_and(|joint| joint.target == id)
            {
                actor.components.remove("Joint");
            }
            let dangling: Vec<_> = actor
                .components
                .constraints()
                .filter(|c| c.target == id)
                .map(|c| c.id.clone())
                .collect();
            for constraint in dangling {
                actor.components.remove_constraint(&constraint);
            }
            if let Some(ActorComponent::Brain { brain }) = actor.components.get_mut("Brain")
                && (brain.target == id || brain.target.eq_ignore_ascii_case(&removed.name))
            {
                brain.target.clear();
            }
        }
        true
    }

    /// Moves an actor within the list and optionally under another one, in
    /// one step: `parent` is the id it hangs off afterwards (empty for the
    /// top level) and `before` the level-mate it lands in front of (empty
    /// for the end of the level). Setting a parent keeps the authored offset,
    /// so the actor doesn't jump the moment its new parent places it.
    /// Returns whether anything changed - dropping an actor where it already
    /// is validates but leaves the document alone.
    pub fn move_actor(&mut self, id: &str, parent: &str, before: &str) -> Result<bool, String> {
        let Some(from) = self.actors.iter().position(|actor| actor.id == id) else {
            return Err("That actor isn't in this scene: pick one from the actor list".to_string());
        };
        if before == id {
            return Err("An actor can't move before itself".to_string());
        }
        if !parent.is_empty() {
            if parent == id {
                return Err("An actor can't hang off itself".to_string());
            }
            let Some(other) = self.actor(parent) else {
                return Err("No such actor to hang off".to_string());
            };
            let parents: HashMap<String, String> = self
                .actors
                .iter()
                .filter_map(|actor| Some((actor.id.clone(), actor.parent()?.to_string())))
                .collect();
            if reaches(&parents, parent, id) {
                return Err(format!(
                    "\"{}\" already hangs off this actor, so it can't be its parent",
                    other.name
                ));
            }
        }
        if !before.is_empty() {
            let Some(other) = self.actor(before) else {
                return Err("No such actor to move before".to_string());
            };
            if other.parent().unwrap_or_default() != parent {
                return Err(format!(
                    "\"{}\" isn't in that level of the list",
                    other.name
                ));
            }
        }
        // Dropping an actor where it already stands changes nothing: the
        // level-mate after it is already `before` (empty means last).
        let current = self
            .actor(id)
            .and_then(|actor| actor.parent())
            .unwrap_or_default();
        if current == parent {
            let level: Vec<&str> = self
                .actors
                .iter()
                .filter(|actor| actor.parent().unwrap_or_default() == parent)
                .map(|actor| actor.id.as_str())
                .collect();
            let next = level
                .iter()
                .position(|sibling| *sibling == id)
                .and_then(|i| level.get(i + 1).copied())
                .unwrap_or_default();
            if next == before {
                return Ok(false);
            }
        }
        self.actors[from].components.set_parent(parent);
        let actor = self.actors.remove(from);
        // Inserting right before `before` lands the actor before it within
        // the level whatever other levels interleave in the document; the
        // end of the document is the end of every level.
        let to = if before.is_empty() {
            self.actors.len()
        } else {
            self.actors
                .iter()
                .position(|actor| actor.id == before)
                .unwrap_or(self.actors.len())
        };
        self.actors.insert(to.min(self.actors.len()), actor);
        Ok(true)
    }

    /// Renames an actor, keeping names unique. Blocks refer to actors by
    /// name, so every `point towards`/`when I touch` mention follows along,
    /// as do the shots and volume keys of the scene's cutscenes.
    pub fn rename_actor(&mut self, id: &str, name: &str) -> Result<String, String> {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            return Err("An actor needs a name".to_string());
        }
        let old = self
            .actor(id)
            .ok_or_else(|| {
                "That actor isn't in this scene: pick one from the actor list".to_string()
            })?
            .name
            .clone();
        if trimmed == old {
            return Ok(trimmed);
        }
        if self.actors.iter().any(|a| a.id != id && a.name == trimmed) {
            return Err(format!("An actor named \"{trimmed}\" already exists"));
        }
        self.reconcile_actor_sounds(id, Some(&trimmed));
        for actor in &mut self.actors {
            if let Some(ActorComponent::Brain { brain }) = actor.components.get_mut("Brain")
                && brain.target.eq_ignore_ascii_case(&old)
            {
                brain.target.clone_from(&trimmed);
            }
            actor
                .graph
                .walk_instructions_mut(&mut |ins| match &mut ins.kind {
                    InstructionKind::PointTowards { target } if *target == old => {
                        *target = trimmed.clone()
                    }
                    InstructionKind::WhenCollision { with, .. } if *with == old => {
                        *with = trimmed.clone()
                    }
                    _ => {}
                });
        }
        crate::cinematic::rename_actor(&mut self.world.cutscenes, &old, &trimmed);
        self.actor_mut(id)
            .expect("looked up above")
            .name
            .clone_from(&trimmed);
        Ok(trimmed)
    }

    /// Adds a cutscene, or puts `reel` in place of the one called `name`.
    /// Under a new name, this scene's `play cutscene` blocks follow it.
    /// Answers the name it is kept under.
    pub fn set_cutscene(
        &mut self,
        name: Option<&str>,
        mut reel: crate::cinematic::Cutscene,
    ) -> Result<String, String> {
        reel.normalize();
        let kept = reel.name.clone();
        let at = match name {
            Some(name) => Some(self.cutscene_index(name)?),
            None => None,
        };
        let taken = self
            .world
            .cutscenes
            .iter()
            .enumerate()
            .any(|(i, c)| Some(i) != at && c.name.eq_ignore_ascii_case(&kept));
        if taken {
            return Err(format!(
                "A cutscene named \"{kept}\" already exists: pick another name"
            ));
        }
        let Some(at) = at else {
            if self.world.cutscenes.len() >= crate::cinematic::MAX_CUTSCENES {
                return Err(format!(
                    "A scene holds {} cutscenes: remove one first",
                    crate::cinematic::MAX_CUTSCENES
                ));
            }
            self.world.cutscenes.push(reel);
            return Ok(kept);
        };
        let old = std::mem::replace(&mut self.world.cutscenes[at], reel).name;
        if old != kept {
            for actor in &mut self.actors {
                actor.graph.walk_instructions_mut(&mut |ins| {
                    if let InstructionKind::PlayCutscene {
                        cutscene: crate::value::Value::Text { value },
                    } = &mut ins.kind
                        && value.trim().eq_ignore_ascii_case(&old)
                    {
                        value.clone_from(&kept);
                    }
                });
            }
        }
        Ok(kept)
    }

    /// Removes a cutscene. Blocks that play it say so when they run.
    pub fn remove_cutscene(&mut self, name: &str) -> Result<(), String> {
        let at = self.cutscene_index(name)?;
        self.world.cutscenes.remove(at);
        Ok(())
    }

    fn cutscene_index(&self, name: &str) -> Result<usize, String> {
        let wanted = name.trim();
        self.world
            .cutscenes
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(wanted))
            .ok_or_else(|| {
                format!(
                    "There's no cutscene called \"{wanted}\" in this scene: pick one from its list"
                )
            })
    }

    /// The actor the camera is attached to, if any.
    pub fn camera_actor(&self) -> Option<&Actor> {
        self.actors.iter().find(|actor| actor.camera().is_some())
    }

    /// Leaves `actor_id` the only actor with a camera component. There is one
    /// camera, so attaching it somewhere takes it off wherever it was.
    pub fn claim_camera(&mut self, actor_id: &str) {
        for actor in &mut self.actors {
            if actor.id != actor_id {
                actor.components.remove("Camera");
            }
        }
    }

    /// Puts the scene in the shape it is saved and loaded in.
    pub fn normalize(&mut self) {
        self.normalize_scene();
    }

    fn normalize_scene(&mut self) {
        self.migrate_camera_follow();
        self.prune_parents();
        let known: std::collections::HashSet<String> =
            self.actors.iter().map(|a| a.id.clone()).collect();
        for actor in &mut self.actors {
            if actor.components.joint().is_some_and(|joint| {
                joint.target == actor.id
                    || (!joint.target.is_empty() && !known.contains(&joint.target))
            }) {
                actor.components.remove("Joint");
            }
        }
        self.world.soundscape.normalize();
        for actor in &mut self.actors {
            if let Some(ActorComponent::Material { material, .. }) =
                actor.components.get_mut("Material")
            {
                material.normalize();
            }
            if let Some(ActorComponent::Terrain { terrain }) = actor.components.get_mut("Terrain") {
                terrain.normalize();
            }
            if let Some(ActorComponent::Corridor { corridor }) =
                actor.components.get_mut("Corridor")
            {
                corridor.normalize();
            }
            if let Some(ActorComponent::Worldgen { worldgen }) =
                actor.components.get_mut("Worldgen")
            {
                worldgen.normalize();
            }
            if let Some(machine) = actor.components.machine_mut() {
                machine.normalize();
            }
            if let Some(ActorComponent::Animation { animation }) =
                actor.components.get_mut("Animation")
            {
                animation.normalize();
            }
            if let Some(ActorComponent::Sprite { sprite }) = actor.components.get_mut("Sprite") {
                sprite.normalize();
            }
            if let Some(ActorComponent::Water { water }) = actor.components.get_mut("Water") {
                water.normalize();
            }
            if let Some(ActorComponent::Buoyancy { buoyancy }) =
                actor.components.get_mut("Buoyancy")
            {
                buoyancy.normalize();
            }
            if let Some(ActorComponent::JobSpot { job_spot }) = actor.components.get_mut("JobSpot")
            {
                job_spot.normalize();
            }
            if let Some(ActorComponent::Passage { passage }) = actor.components.get_mut("Passage") {
                passage.normalize();
            }
            if let Some(ActorComponent::Pathfinder { pathfinder }) =
                actor.components.get_mut("Pathfinder")
            {
                pathfinder.normalize();
            }
            if let Some(ActorComponent::Crossing { crossing }) =
                actor.components.get_mut("Crossing")
            {
                crossing.normalize();
            }
            if let Some(ActorComponent::MovingDeck { moving_deck }) =
                actor.components.get_mut("MovingDeck")
            {
                moving_deck.normalize();
            }
            if let Some(ActorComponent::DeckStop { deck_stop }) =
                actor.components.get_mut("DeckStop")
            {
                deck_stop.normalize();
            }
            if let Some(ActorComponent::Grabbable { grabbable }) =
                actor.components.get_mut("Grabbable")
            {
                grabbable.normalize();
            }
            if let Some(ActorComponent::VrPlayer { vr_player }) =
                actor.components.get_mut("VrPlayer")
            {
                vr_player.normalize();
            }
            if let Some(ActorComponent::VrSticks { vr_sticks }) =
                actor.components.get_mut("VrSticks")
            {
                vr_sticks.normalize();
            }
            if let Some(ActorComponent::VrWorn { vr_worn }) = actor.components.get_mut("VrWorn") {
                vr_worn.normalize();
            }
            if let Some(ActorComponent::Parallax { parallax }) =
                actor.components.get_mut("Parallax")
            {
                parallax.normalize();
            }
            if let Some(ActorComponent::Light2d { light2d }) = actor.components.get_mut("Light2D") {
                light2d.normalize();
            }
            if let Some(ActorComponent::Conveyor { conveyor }) =
                actor.components.get_mut("Conveyor")
            {
                conveyor.normalize();
            }
            if let Some(ActorComponent::Hazard { hazard }) = actor.components.get_mut("Hazard") {
                hazard.normalize();
            }
            if let Some(ActorComponent::SoundZone { zone }) = actor.components.get_mut("SoundZone")
            {
                zone.normalize();
            }
            if let Some(ActorComponent::EncounterZone {
                bounds,
                zone,
                zone_id,
            }) = actor.components.get_mut("EncounterZone")
            {
                bounds.normalize();
                zone.normalize();
                if zone_id.trim().is_empty() {
                    *zone_id = crate::encounter::new_zone_id();
                }
            }
            if let Some(ActorComponent::Room { room }) = actor.components.get_mut("Room") {
                room.normalize();
            }
            if let Some(ActorComponent::Look {
                visual: crate::scene::Visual::Tilemap { tilemap },
            }) = actor.components.get_mut("Look")
            {
                tilemap.normalize();
            }
            actor.graph.migrate_bool_slots();
            actor.graph.normalize_block_colors();
            actor.graph.prune_orphaned_comments();
        }
        // Repair duplicate EncounterZone ids within the scene.
        let mut seen_zones = std::collections::HashSet::new();
        for actor in &mut self.actors {
            for component in actor.components.iter_mut() {
                if let ActorComponent::EncounterZone { zone_id, .. } = component
                    && (zone_id.trim().is_empty() || !seen_zones.insert(zone_id.clone()))
                {
                    let fresh = crate::encounter::new_zone_id();
                    seen_zones.insert(fresh.clone());
                    *zone_id = fresh;
                }
            }
        }
    }

    /// Pre-component projects named the followed actor on the world camera.
    /// That is a camera component on the actor now, so move it there once.
    fn migrate_camera_follow(&mut self) {
        let Some(follow) = self.world.camera.legacy_follow.take() else {
            return;
        };
        if let Some(actor) = self.actor_mut(&follow) {
            actor.components.insert(ActorComponent::Camera {
                camera: CameraAttach {
                    view: CameraView::Follow,
                    ..CameraAttach::default()
                },
            });
        }
    }

    /// Drops a `Parent` naming an actor that isn't here any more, or one that
    /// would put an actor in a loop - a hand-edited document could say either,
    /// and both would leave `apply_parenting` with nowhere to start.
    fn prune_parents(&mut self) {
        let parents: HashMap<String, String> = self
            .actors
            .iter()
            .filter_map(|actor| Some((actor.id.clone(), actor.parent()?.to_string())))
            .collect();
        let known: std::collections::HashSet<&str> =
            self.actors.iter().map(|actor| actor.id.as_str()).collect();
        let drop: Vec<String> = parents
            .iter()
            .filter(|(id, parent)| {
                !known.contains(parent.as_str()) || reaches(&parents, parent, id)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in drop {
            if let Some(actor) = self.actor_mut(&id) {
                actor.components.remove("Parent");
            }
        }
    }
}

// ─── Scene assets ──────────────────────────────────────────────────────────
// A scene is a Unity-style asset: one `.blockscene` file per scene under
// `assets/scenes/`, carrying its settings as components on the scene itself.
// The project file is an index over those assets; the runtime, packs and
// exports still carry full scenes in memory.

/// One entry in the project file's scene index.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct SceneRef {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// Project-relative path to the scene asset, e.g.
    /// `assets/scenes/Level 1.blockscene`.
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub mode: Mode,
}

/// A map forces older readers to refuse required capabilities before saving.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum StoredSystems {
    Scripts(Vec<crate::systems::GameSystem>),
    WithSimulation {
        scripts: Vec<crate::systems::GameSystem>,
        simulation: crate::simulation::Graph,
    },
    WithCheckpoint {
        scripts: Vec<crate::systems::GameSystem>,
        checkpoint: crate::checkpoint_room::Spec,
    },
    /// Older readers know no such key here, and refuse the whole file.
    WithCelestial {
        scripts: Vec<crate::systems::GameSystem>,
        #[serde(skip_serializing_if = "Option::is_none")]
        simulation: Option<crate::simulation::Graph>,
        celestial: Box<crate::celestial::System>,
    },
}

// Dispatch by shape without buffering the whole graph before its node and port limits.
impl<'de> Deserialize<'de> for StoredSystems {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        use serde::de::{MapAccess, SeqAccess, Visitor, value};

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Guarded {
            scripts: Vec<crate::systems::GameSystem>,
            #[serde(default, deserialize_with = "present")]
            simulation: Option<crate::simulation::Graph>,
            #[serde(default, deserialize_with = "present")]
            checkpoint: Option<crate::checkpoint_room::Spec>,
            #[serde(default, deserialize_with = "present")]
            celestial: Option<crate::celestial::System>,
        }

        // Require a named object. Neither null nor a positional array may select permissions.
        fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
            de: D,
        ) -> Result<Option<T>, D::Error> {
            struct Object<T>(std::marker::PhantomData<T>);
            impl<'de, T: Deserialize<'de>> Visitor<'de> for Object<T> {
                type Value = T;

                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("a game system object")
                }

                fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
                    T::deserialize(value::MapAccessDeserializer::new(map))
                }
            }
            de.deserialize_map(Object(std::marker::PhantomData))
                .map(Some)
        }

        struct Systems;
        impl<'de> Visitor<'de> for Systems {
            type Value = StoredSystems;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a script list or scripts with a simulation graph or checkpoint room")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                Vec::deserialize(value::SeqAccessDeserializer::new(seq)).map(StoredSystems::Scripts)
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                let Guarded {
                    scripts,
                    simulation,
                    checkpoint,
                    celestial,
                } = Guarded::deserialize(value::MapAccessDeserializer::new(map))?;
                if let Some(celestial) = celestial {
                    if checkpoint.is_some() {
                        return Err(serde::de::Error::custom(
                            "Invalid systems: a checkpoint room can't hold a star system",
                        ));
                    }
                    celestial.known().map_err(serde::de::Error::custom)?;
                    return Ok(StoredSystems::WithCelestial {
                        scripts,
                        simulation,
                        celestial: Box::new(celestial),
                    });
                }
                match (simulation, checkpoint) {
                    (Some(simulation), None) => Ok(StoredSystems::WithSimulation {
                        scripts,
                        simulation,
                    }),
                    (None, Some(checkpoint)) => Ok(StoredSystems::WithCheckpoint {
                        scripts,
                        checkpoint,
                    }),
                    _ => Err(serde::de::Error::custom(
                        "Invalid systems: choose one simulation graph, checkpoint room or star system",
                    )),
                }
            }
        }
        de.deserialize_any(Systems)
    }
}

impl Default for StoredSystems {
    fn default() -> Self {
        Self::Scripts(Vec::new())
    }
}

type SavedParts = (
    Vec<crate::systems::GameSystem>,
    Option<crate::simulation::Graph>,
    Option<crate::checkpoint_room::Spec>,
    Option<crate::celestial::System>,
);

impl StoredSystems {
    fn for_project(project: &Project) -> Self {
        let scripts = project.systems.clone();
        if let Some(checkpoint) = &project.checkpoint {
            return Self::WithCheckpoint {
                scripts,
                checkpoint: checkpoint.clone(),
            };
        }
        if let Some(celestial) = &project.celestial {
            return Self::WithCelestial {
                scripts,
                simulation: project.simulation.clone(),
                celestial: Box::new(celestial.clone()),
            };
        }
        match &project.simulation {
            Some(graph) => Self::WithSimulation {
                scripts,
                simulation: graph.clone(),
            },
            None => Self::Scripts(scripts),
        }
    }

    fn is_empty(&self) -> bool {
        matches!(self, Self::Scripts(scripts) if scripts.is_empty())
    }

    fn split(self) -> Result<SavedParts, String> {
        match self {
            Self::Scripts(scripts) => Ok((scripts, None, None, None)),
            Self::WithCheckpoint {
                scripts,
                checkpoint,
            } => Ok((scripts, None, Some(checkpoint), None)),
            Self::WithCelestial {
                scripts,
                simulation,
                celestial,
            } => {
                if let Some(graph) = &simulation {
                    graph.validate()?;
                }
                Ok((scripts, simulation, None, Some(*celestial)))
            }
            Self::WithSimulation {
                scripts,
                simulation,
            } => {
                simulation.validate()?;
                Ok((scripts, Some(simulation), None, None))
            }
        }
    }
}

/// The project file on disk: an index over scene assets plus everything that
/// isn't per-scene. Scene files hold the actors and the world settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct ProjectFile {
    #[serde(default = "new_id")]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub android: crate::android::AndroidSettings,
    #[serde(default)]
    pub active_scene: String,
    /// Which scene a fresh open - and a built game - boots into. Empty in
    /// older files means the active scene.
    #[serde(default)]
    pub default_scene: String,
    #[serde(default)]
    pub scenes: Vec<SceneRef>,
    #[serde(default)]
    pub globals: Vec<VariableDef>,
    #[serde(default)]
    pub global_lists: Vec<ListDef>,
    #[serde(default)]
    pub global_dicts: Vec<DictDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugin_resources: Vec<PluginRecord>,
    #[serde(
        default,
        skip_serializing_if = "crate::physics::PhysicsSettings::is_default"
    )]
    pub physics: crate::physics::PhysicsSettings,
    #[serde(
        default,
        skip_serializing_if = "crate::multiplayer::MultiplayerSettings::is_default"
    )]
    pub multiplayer: crate::multiplayer::MultiplayerSettings,
    #[serde(
        default,
        skip_serializing_if = "crate::workbench::WorkbenchSettings::is_default"
    )]
    pub workbench: crate::workbench::WorkbenchSettings,
    #[serde(
        default,
        skip_serializing_if = "crate::locale::Localization::is_default"
    )]
    pub localization: crate::locale::Localization,
    /// Game systems in execution order. Absent means none.
    #[serde(default, skip_serializing_if = "StoredSystems::is_empty")]
    pub systems: StoredSystems,
    /// The world that goes on by itself. Absent means there is none.
    #[serde(default, skip_serializing_if = "crate::living::LivingSpec::is_default")]
    pub living: crate::living::LivingSpec,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub planets: Vec<crate::planet::Planet>,
    /// Absent in files written before these left the scenes; see
    /// [`Project::adopt_scene_settings`].
    #[serde(default)]
    pub settings: Option<crate::settings::GameSettings>,
}

/// A scene asset file: its settings as components plus its actors. Older
/// scene documents kept a fixed `world`; those still load - a file naming
/// `components` wins, otherwise `world` is used, otherwise the default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct SceneFile {
    #[serde(default = "new_id")]
    pub id: String,
    #[serde(default = "default_scene_name")]
    pub name: String,
    #[serde(default = "scene_format_default")]
    pub format: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub components: Option<crate::scene_components::SceneComponents>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world: Option<World>,
    #[serde(default)]
    pub actors: Vec<Actor>,
}

fn scene_format_default() -> u32 {
    SCENE_FORMAT
}

impl Scene {
    /// The project-relative asset path for this scene. New scenes are
    /// name-based (`assets/scenes/<name>.blockscene`) so the tray filename is
    /// the scene name; older id-named files keep working through the fallback.
    pub fn asset_path(&self) -> String {
        if self.path.is_empty() {
            scene_asset_path(&self.id)
        } else {
            self.path.clone()
        }
    }

    /// This scene as a file: its world as components plus its actors.
    pub fn to_file(&self) -> SceneFile {
        SceneFile {
            id: self.id.clone(),
            name: self.name.clone(),
            format: SCENE_FORMAT,
            components: Some(crate::scene_components::SceneComponents::from_world(
                &self.world,
            )),
            world: None,
            actors: self.actors.clone(),
        }
    }

    /// A file back into a scene. Prefers `components`; falls back to a fixed
    /// `world` for hand-written or older files.
    pub fn from_file(file: SceneFile) -> Self {
        let world = match file.components {
            Some(components) if !components.0.is_empty() => components.to_world(),
            _ => file.world.unwrap_or_default(),
        };
        Self {
            id: if file.id.is_empty() {
                new_id()
            } else {
                file.id
            },
            name: if file.name.trim().is_empty() {
                default_scene_name()
            } else {
                file.name
            },
            // The index sets the real file on load; elsewhere the caller
            // does (see `import_scene`).
            path: String::new(),
            world,
            actors: file.actors,
        }
    }
}

/// The project-relative asset path for the scene with `scene_id`. Legacy
/// shape; new scenes are name-based - see [`scene_path_for_name`].
pub fn scene_asset_path(scene_id: &str) -> String {
    format!("{SCENES_DIR}/{scene_id}.{SCENE_EXTENSION}")
}

/// The asset path a scene called `name` lives at: the scenes folder, the
/// scene name as the filename, so renaming the file renames the scene and
/// back. Characters no file can carry become `_`.
pub fn scene_path_for_name(name: &str) -> String {
    let mut stem: String = name
        .trim()
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .trim_matches('.')
        .trim()
        .to_string();
    if stem.is_empty() {
        stem = "Scene".to_string();
    }
    // Keep the `.blockscene` extension intact: a trailing dot would merge.
    if stem.ends_with('.') {
        stem.pop();
    }
    format!("{SCENES_DIR}/{stem}.{SCENE_EXTENSION}")
}

/// What a scene file at `relative` (project-relative) calls its scene: the
/// filename without its extension. Empty when the path has no stem.
pub fn scene_name_for_path(relative: &str) -> String {
    let normalized = relative.replace('\\', "/");
    let file = normalized.rsplit('/').next().unwrap_or(&normalized);
    let stem = file
        .strip_suffix(&format!(".{SCENE_EXTENSION}"))
        .or_else(|| file.strip_suffix(&format!(".{}", SCENE_EXTENSION.to_uppercase())))
        .unwrap_or(file);
    // A case-only mismatch still counts; compare lowercased at the call site.
    stem.trim().to_string()
}

/// The folder inside a project dir that holds scene assets.
pub fn scenes_dir(dir: &Path) -> PathBuf {
    dir.join(SCENES_DIR)
}

/// Whether `relative` (project-relative) is a scene asset file: anything
/// ending in `.blockscene`, wherever it lives. Scenes are normal tray files.
pub fn is_scene_asset(relative: &str) -> bool {
    let normalized = relative.replace('\\', "/");
    let lower = normalized.to_lowercase();
    lower.ends_with(&format!(".{SCENE_EXTENSION}"))
        && !lower.ends_with(&format!("/{SCENE_EXTENSION}"))
        && normalized
            .rsplit('/')
            .next()
            .is_some_and(|file| file.len() > SCENE_EXTENSION.len() + 1)
}

/// Reads one scene asset file.
pub fn read_scene_file(path: &Path) -> Result<Scene, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file: SceneFile = serde_json::from_str(&text).map_err(|e| {
        format!(
            "{}: {e}. The file was not changed: open the project with the Blockloom build that saved it, or restore a backup copy.",
            path.display()
        )
    })?;
    Ok(Scene::from_file(file))
}

/// Finds a scene asset by the scene id it carries, wherever the tray keeps
/// it. What lets an open follow a file renamed or moved outside the editor.
fn find_scene_file(dir: &Path, scene_id: &str) -> Option<String> {
    fn visit(dir: &Path, base: &Path, scene_id: &str, out: &mut Option<String>) {
        if out.is_some() {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            if out.is_some() {
                return;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            if path.is_dir() {
                visit(&path, base, scene_id, out);
            } else if name
                .to_lowercase()
                .ends_with(&format!(".{SCENE_EXTENSION}"))
            {
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let Ok(file): Result<SceneFile, _> = serde_json::from_str(&text) else {
                    continue;
                };
                if file.id == scene_id
                    && let Ok(relative) = path.strip_prefix(base)
                {
                    *out = Some(relative.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    let mut out = None;
    visit(dir, dir, scene_id, &mut out);
    out
}

// Guard the old index before an older editor could encounter new physics data.
// Keep its references until every scene in the new index is on disk.
fn guard_physics_index(dir: &Path, guard: DocumentGuard) -> Result<(), String> {
    let path = project_file(dir);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let mut index: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let invalid = || {
        format!(
            "{} has an invalid index: restore the project file",
            path.display()
        )
    };
    let physics = index
        .as_object_mut()
        .ok_or_else(invalid)?
        .entry("physics")
        .or_insert_with(|| serde_json::json!({}));
    let settings = crate::physics::PhysicsSettings::deserialize(&*physics)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    settings.check_version()?;
    if settings.schema_version >= guard as u32 {
        return Ok(());
    }
    let fields = physics.as_object_mut().ok_or_else(invalid)?;
    fields.insert("schema_version".into(), (guard as u32).into());
    let base = settings
        .portal_base_schema
        .unwrap_or(settings.schema_version);
    fields.insert("portal_base_schema".into(), base.into());
    let guarded = serde_json::to_vec_pretty(&index).map_err(|e| e.to_string())?;
    crate::files::write_atomic(&path, guarded)
}

/// Writes one scene asset file, making the scenes dir as needed. Answers its
/// project-relative path.
pub fn save_scene_file(dir: &Path, scene: &Scene) -> Result<String, String> {
    let relative = scene.asset_path();
    let full = dir.join(&relative);
    let json = serde_json::to_string_pretty(&scene.to_file()).map_err(|e| e.to_string())?;
    let guard = DocumentGuard::scene(&scene.actors);
    if guard != DocumentGuard::Ordinary {
        guard_physics_index(dir, guard)?;
    }
    crate::files::write_atomic(&full, json)?;
    Ok(relative)
}

/// A whole project: what the editor edits, what the runtime is handed, and
/// what a `.blockloom` file holds. The project holds the scene list; each
/// scene has its own actors and `World` settings, and one scene is active.
#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    pub id: String,
    pub name: String,
    /// An image asset used to brand packaged builds. Empty uses Blockloom's
    /// bundled icon.
    pub icon: String,
    /// applicationId, version and friends for Android builds. Old files
    /// carry none and read as the defaults.
    pub android: crate::android::AndroidSettings,
    pub scenes: Vec<Scene>,
    pub active_scene: String,
    /// Which scene a fresh open - and a built game - boots into. The editor
    /// keeps editing wherever it is; opening the project loads this one.
    pub default_scene: String,
    /// Variables every actor can read and write - see the module docs.
    pub globals: Vec<VariableDef>,
    /// Lists every actor can read and change - the shared half of the list
    /// model, parallel to [`Project::globals`]. An actor's own list of the
    /// same name shadows this one for that actor.
    pub global_lists: Vec<ListDef>,
    /// Dicts every actor can read and change - the shared half of the dict
    /// model, parallel to [`Project::global_lists`]. An actor's own dict of
    /// the same name shadows this one for that actor.
    pub global_dicts: Vec<DictDef>,
    /// Records plugins keep on the project itself rather than on an actor.
    /// Opaque to the document: see [`PluginRecord`].
    pub plugin_resources: Vec<PluginRecord>,
    /// Physics schema version, compatibility profile and stored materials. Absent
    /// (and written absent) for a project that has none of that.
    pub physics: crate::physics::PhysicsSettings,
    pub multiplayer: crate::multiplayer::MultiplayerSettings,
    /// Opt-in runtime Workbench policy and authoring budgets. Off by default.
    pub workbench: crate::workbench::WorkbenchSettings,
    /// Localized interface strings plus the language a fresh run speaks.
    /// Absent (and written absent) for a project with no translations.
    pub localization: crate::locale::Localization,
    /// Rust entry files run once per fixed tick with no actor, in this
    /// order. See [`crate::systems`].
    pub systems: Vec<crate::systems::GameSystem>,
    /// Regions, people and rules that go on by themselves, on screen or not.
    /// Off, and absent when written, until a project sets one up. See
    /// [`crate::living`].
    pub living: crate::living::LivingSpec,
    /// The planets any scene can stand on, each once. Absent when written
    /// for a project without.
    pub planets: Vec<crate::planet::Planet>,
    /// Has planets and stars move by their own gravity. None leaves planets
    /// to go as their own Motion says. See [`crate::celestial`].
    pub celestial: Option<crate::celestial::System>,
    pub simulation: Option<crate::simulation::Graph>,
    /// A native stopped room with isolated checkpoint copies.
    pub checkpoint: Option<crate::checkpoint_room::Spec>,
    /// Quality, input, sound and display: the same for every scene.
    pub settings: crate::settings::GameSettings,
}

// ─── Scene-backed project ────────────────────────────────────────────────

impl Deref for Project {
    type Target = Scene;
    fn deref(&self) -> &Scene {
        self.active_scene_ref()
    }
}

impl DerefMut for Project {
    fn deref_mut(&mut self) -> &mut Scene {
        self.active_scene_mut()
    }
}

impl Serialize for Project {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let stored = self
            .checkpoint
            .as_ref()
            .map(|_| StoredSystems::for_project(self));
        self.serialize_as(serializer, true, true, stored.as_ref())
    }
}

/// A project as the editor's window reads it: scenes listed without their
/// actors, and the active scene's actors included only when `actors`.
pub struct FrontendView<'a> {
    pub project: &'a Project,
    pub actors: bool,
}

impl Serialize for FrontendView<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.project
            .serialize_as(serializer, false, self.actors, None)
    }
}

/// A scene without its actors.
#[derive(Serialize)]
struct SceneSummary<'a> {
    id: &'a str,
    name: &'a str,
    path: &'a str,
    world: &'a World,
}

impl Project {
    fn check_systems(&self) -> Result<(), String> {
        if self.checkpoint.is_some() {
            if self.celestial.is_some() {
                return Err(
                    "Incompatible systems: a checkpoint room can't hold a star system".into(),
                );
            }
            if self.simulation.is_some() {
                return Err(
                    "Incompatible systems: choose a checkpoint room or a simulation graph".into(),
                );
            }
            check_room_ids(
                &self.id,
                Some(&self.active_scene),
                Some(&self.default_scene),
                self.scenes.iter().map(|scene| scene.id.as_str()),
            )?;
            check_room_path(&self.scenes[0].path)?;
        }
        Ok(())
    }

    fn serialize_as<S: Serializer>(
        &self,
        serializer: S,
        scene_actors: bool,
        active_actors: bool,
        stored: Option<&StoredSystems>,
    ) -> Result<S::Ok, S::Error> {
        if scene_actors {
            self.check_systems().map_err(serde::ser::Error::custom)?;
        }
        let active = self.active_scene_ref();
        let mut s = serializer.serialize_struct("Project", 18)?;
        s.serialize_field("id", &self.id)?;
        s.serialize_field("name", &self.name)?;
        s.serialize_field("icon", &self.icon)?;
        s.serialize_field("android", &self.android)?;
        if scene_actors {
            s.serialize_field("scenes", &self.scenes)?;
        } else {
            let scenes: Vec<SceneSummary> = self
                .scenes
                .iter()
                .map(|scene| SceneSummary {
                    id: &scene.id,
                    name: &scene.name,
                    path: &scene.path,
                    world: &scene.world,
                })
                .collect();
            s.serialize_field("scenes", &scenes)?;
        }
        s.serialize_field("active_scene", &self.active_scene)?;
        s.serialize_field("default_scene", &self.default_scene)?;
        // Compat: the active scene flattened, so older readers and the
        // existing clients (`project.world`, `project.actors`) keep working.
        s.serialize_field("world", &active.world)?;
        if active_actors {
            s.serialize_field("actors", &active.actors)?;
        }
        s.serialize_field("globals", &self.globals)?;
        s.serialize_field("global_lists", &self.global_lists)?;
        s.serialize_field("global_dicts", &self.global_dicts)?;
        if !self.plugin_resources.is_empty() {
            s.serialize_field("plugin_resources", &self.plugin_resources)?;
        }
        let guard = if scene_actors {
            DocumentGuard::saved(self)
        } else {
            DocumentGuard::Ordinary
        };
        let physics = self.physics.for_document(guard);
        if !physics.is_default() {
            s.serialize_field("physics", &physics)?;
        }
        if !self.multiplayer.is_default() {
            s.serialize_field("multiplayer", &self.multiplayer)?;
        }
        if !self.workbench.is_default() {
            s.serialize_field("workbench", &self.workbench)?;
        }
        if !self.localization.is_default() {
            s.serialize_field("localization", &self.localization)?;
        }
        if let Some(systems) = stored {
            s.serialize_field("systems", systems)?;
        } else if !self.systems.is_empty() {
            s.serialize_field("systems", &self.systems)?;
        }
        if !self.living.is_default() {
            s.serialize_field("living", &self.living)?;
        }
        if !self.planets.is_empty() {
            s.serialize_field("planets", &self.planets)?;
        }
        if stored.is_none()
            && let Some(system) = &self.celestial
        {
            s.serialize_field("celestial", system)?;
        }
        if stored.is_none()
            && let Some(graph) = &self.simulation
        {
            s.serialize_field("simulation", graph)?;
        }
        if !scene_actors && let Some(room) = &self.checkpoint {
            s.serialize_field("checkpoint", room)?;
        }
        s.serialize_field("settings", &self.settings)?;
        s.end()
    }
}

impl<'de> Deserialize<'de> for Project {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct ProjectDe {
            #[serde(default)]
            id: String,
            #[serde(default)]
            name: String,
            #[serde(default)]
            icon: String,
            #[serde(default)]
            android: crate::android::AndroidSettings,
            #[serde(default)]
            scenes: Option<Vec<Scene>>,
            #[serde(default)]
            active_scene: Option<String>,
            #[serde(default)]
            default_scene: Option<String>,
            #[serde(default)]
            world: Option<World>,
            #[serde(default)]
            actors: Option<Vec<Actor>>,
            #[serde(default)]
            globals: Vec<VariableDef>,
            #[serde(default)]
            global_lists: Vec<ListDef>,
            #[serde(default)]
            global_dicts: Vec<DictDef>,
            #[serde(default)]
            plugin_resources: Vec<PluginRecord>,
            #[serde(default)]
            physics: crate::physics::PhysicsSettings,
            #[serde(default)]
            multiplayer: crate::multiplayer::MultiplayerSettings,
            #[serde(default)]
            workbench: crate::workbench::WorkbenchSettings,
            #[serde(default)]
            localization: crate::locale::Localization,
            #[serde(default)]
            systems: StoredSystems,
            #[serde(default, rename = "checkpoint", deserialize_with = "unguarded")]
            _unguarded: (),
            #[serde(default)]
            living: crate::living::LivingSpec,
            #[serde(default)]
            planets: Vec<crate::planet::Planet>,
            #[serde(default)]
            celestial: Option<crate::celestial::System>,
            #[serde(default, deserialize_with = "crate::simulation::saved")]
            simulation: Option<crate::simulation::Graph>,
            #[serde(default)]
            settings: Option<crate::settings::GameSettings>,
            #[serde(flatten)]
            other: HashMap<String, serde::de::IgnoredAny>,
        }
        fn unguarded<'de, D: Deserializer<'de>>(_: D) -> Result<(), D::Error> {
            Err(serde::de::Error::custom(UNGUARDED_ROOM))
        }
        let de = ProjectDe::deserialize(deserializer)?;
        let (systems, saved_graph, checkpoint, saved_system) =
            de.systems.split().map_err(serde::de::Error::custom)?;
        if checkpoint.is_some() {
            check_room_ids(
                &de.id,
                de.active_scene.as_deref(),
                de.default_scene.as_deref(),
                de.scenes.iter().flatten().map(|scene| scene.id.as_str()),
            )
            .map_err(serde::de::Error::custom)?;
            let room = &de.scenes.as_ref().expect("checked room")[0];
            check_room_path(&room.path).map_err(serde::de::Error::custom)?;
            if !de.other.is_empty()
                || de.settings.is_none()
                || de.world.as_ref() != Some(&room.world)
                || de.actors.as_ref() != Some(&room.actors)
            {
                return Err(serde::de::Error::custom(UNKNOWN_ROOM));
            }
        }
        if checkpoint.is_some() && de.simulation.is_some() {
            return Err(serde::de::Error::custom(
                "Incompatible systems: choose a checkpoint room or a simulation graph",
            ));
        }
        if saved_graph.is_some() && de.simulation.is_some() {
            return Err(serde::de::Error::custom(
                "Duplicate simulation: keep one graph",
            ));
        }
        if saved_system.is_some() && de.celestial.is_some() {
            return Err(serde::de::Error::custom(
                "Duplicate star system: keep one of them",
            ));
        }
        if let Some(system) = &de.celestial {
            system.known().map_err(serde::de::Error::custom)?;
        }
        let physics = de
            .physics
            .into_project()
            .map_err(<D::Error as serde::de::Error>::custom)?;
        let mut scenes = de.scenes.unwrap_or_default();
        if scenes.is_empty() {
            // Old single-scene document: migrate as scene one.
            let name = default_scene_name();
            scenes.push(Scene {
                id: new_id(),
                path: scene_path_for_name(&name),
                name,
                world: de.world.unwrap_or_default(),
                actors: de.actors.unwrap_or_default(),
            });
        }
        let active_scene = de.active_scene.unwrap_or_default();
        let active_scene = if scenes.iter().any(|s| s.id == active_scene) {
            active_scene
        } else {
            scenes[0].id.clone()
        };
        let default_scene = de.default_scene.unwrap_or_default();
        let default_scene = if scenes.iter().any(|s| s.id == default_scene) {
            default_scene
        } else {
            active_scene.clone()
        };
        let mut project = Self {
            id: if de.id.is_empty() { new_id() } else { de.id },
            name: de.name,
            icon: de.icon,
            android: de.android,
            scenes,
            active_scene,
            default_scene,
            globals: de.globals,
            global_lists: de.global_lists,
            global_dicts: de.global_dicts,
            plugin_resources: de.plugin_resources,
            physics,
            multiplayer: de.multiplayer,
            workbench: de.workbench,
            localization: de.localization,
            systems,
            living: de.living,
            planets: de.planets,
            celestial: saved_system.or(de.celestial),
            simulation: saved_graph.or(de.simulation),
            checkpoint,
            settings: de.settings.clone().unwrap_or_default(),
        };
        if project.checkpoint.is_none() {
            project.ensure_scene_invariants();
            project.adopt_scene_settings(de.settings.is_some());
        }
        Ok(project)
    }
}

/// What shape of plugin block a canvas uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginBlockShape {
    Statement,
    Reporter,
    Hat,
}

/// One plugin block on a canvas, as [`Project::plugin_blocks`] reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginBlockUse {
    pub place: String,
    pub plugin: String,
    pub block: String,
    pub slots: usize,
    pub shape: PluginBlockShape,
}

/// Plugin reporters inside `value`: plugin, block id, slot count.
fn plugin_reads(value: &crate::value::Value, found: &mut Vec<(String, String, usize)>) {
    use crate::value::{Op, PLUGIN_READ, Value};
    if let Value::Op { op, args, .. } = value {
        if let Op::Ext(name) = op
            && &**name == PLUGIN_READ
        {
            let text = |i: usize| match args.get(i) {
                Some(Value::Text { value }) => value.clone(),
                _ => String::new(),
            };
            found.push((text(0), text(1), args.len().saturating_sub(2)));
        }
        for arg in args {
            plugin_reads(arg, found);
        }
    } else if let Value::Call { args, .. } = value {
        for arg in args {
            plugin_reads(arg, found);
        }
    }
}

impl Project {
    /// Every record a plugin owns in the whole document, each with where it
    /// lives (`actor Player`, `actor Player in scene Level 1`, `resource`).
    pub fn plugin_records(&self) -> Vec<(String, &PluginRecord)> {
        let several = self.scenes.len() > 1;
        let mut out = Vec::new();
        for scene in &self.scenes {
            for actor in &scene.actors {
                for record in actor.components.plugin_records() {
                    let place = if several {
                        format!("actor {} in scene {}", actor.name, scene.name)
                    } else {
                        format!("actor {}", actor.name)
                    };
                    out.push((place, record));
                }
            }
        }
        out.extend(
            self.plugin_resources
                .iter()
                .map(|record| ("resource".to_string(), record)),
        );
        out
    }

    /// Every plugin block placed on a canvas (statements, reporters and
    /// hats): where it sits, its plugin, its block id and how many slots the
    /// instruction carries.
    pub fn plugin_blocks(&self) -> Vec<PluginBlockUse> {
        use crate::blocks::InstructionKind as K;
        let several = self.scenes.len() > 1;
        let mut out = Vec::new();
        for scene in &self.scenes {
            for actor in &scene.actors {
                let place = if several {
                    format!("actor {} in scene {}", actor.name, scene.name)
                } else {
                    format!("actor {}", actor.name)
                };
                actor
                    .graph
                    .walk_instructions(&mut |instruction| match &instruction.kind {
                        K::PluginBlock {
                            plugin,
                            block,
                            args,
                        } => out.push(PluginBlockUse {
                            place: place.clone(),
                            plugin: plugin.clone(),
                            block: block.clone(),
                            slots: args.len(),
                            shape: PluginBlockShape::Statement,
                        }),
                        K::WhenPlugin {
                            plugin,
                            block,
                            args,
                            ..
                        } => out.push(PluginBlockUse {
                            place: place.clone(),
                            plugin: plugin.clone(),
                            block: block.clone(),
                            slots: args.len(),
                            shape: PluginBlockShape::Hat,
                        }),
                        _ => {}
                    });
                let mut reads = Vec::new();
                let mut graph = actor.graph.clone();
                graph.visit_values_mut(&mut |value, _| plugin_reads(value, &mut reads));
                out.extend(
                    reads
                        .into_iter()
                        .map(|(plugin, block, slots)| PluginBlockUse {
                            place: place.clone(),
                            plugin,
                            block,
                            slots,
                            shape: PluginBlockShape::Reporter,
                        }),
                );
            }
        }
        out
    }

    /// Ids of the plugins the document holds records for.
    pub fn plugin_ids(&self) -> std::collections::BTreeSet<String> {
        self.plugin_records()
            .into_iter()
            .map(|(_, record)| record.plugin.clone())
            .collect()
    }

    /// Sets a project resource, replacing the one of the same name.
    pub fn set_plugin_resource(&mut self, record: PluginRecord) {
        match self
            .plugin_resources
            .iter_mut()
            .find(|existing| existing.name() == record.name())
        {
            Some(slot) => *slot = record,
            None => self.plugin_resources.push(record),
        }
    }

    pub fn remove_plugin_resource(&mut self, name: &str) -> bool {
        let before = self.plugin_resources.len();
        self.plugin_resources.retain(|record| record.name() != name);
        self.plugin_resources.len() != before
    }

    /// Replaces every record named like one in `records` (components on any
    /// actor, and resources) with its new version, in place. Answers how
    /// many were replaced. This is how a migration is swapped in whole.
    pub fn replace_plugin_records(&mut self, records: &[PluginRecord]) -> usize {
        let mut replaced = 0;
        let mut swap = |slot: &mut PluginRecord| {
            if let Some(new) = records
                .iter()
                .find(|r| r.name() == slot.name() && r.schema_version != slot.schema_version)
            {
                *slot = new.clone();
                replaced += 1;
            }
        };
        for scene in &mut self.scenes {
            for actor in &mut scene.actors {
                for component in &mut actor.components.0 {
                    if let ActorComponent::Plugin { record } = component {
                        swap(record);
                    }
                }
            }
        }
        for record in &mut self.plugin_resources {
            swap(record);
        }
        replaced
    }
}

impl Project {
    /// A fresh project: one scene with one actor to move and one static
    /// floor to land on, so gravity means something the moment Play is pressed.
    pub fn starter(name: impl Into<String>, mode: crate::scene::Mode) -> Self {
        let mut world = World {
            mode,
            gravity: World::default_gravity(mode),
            ..World::default()
        };
        let (player, ground) = if mode.is_3d() {
            world.camera = crate::scene::Camera::default();
            (
                Visual::Sphere {
                    color: "#4C97FF".to_string(),
                    radius: 0.5,
                },
                Visual::Plane {
                    color: "#3E4A5B".to_string(),
                    size: [20.0, 20.0],
                },
            )
        } else {
            (
                Visual::Rect {
                    color: "#4C97FF".to_string(),
                    size: [60.0, 60.0],
                },
                Visual::Rect {
                    color: "#3E4A5B".to_string(),
                    size: [800.0, 40.0],
                },
            )
        };

        let mut player = Actor::new("Player", player);
        player.components.placement_mut().position = if mode.is_3d() {
            [0.0, 3.0, 0.0]
        } else {
            [0.0, 160.0, 0.0]
        };
        player.components.set_physics(Physics {
            body: crate::scene::BodyKind::Dynamic,
            lock_rotation: true,
            ..Physics::default()
        });

        let mut ground = Actor::new("Ground", ground);
        ground.components.placement_mut().position = if mode.is_3d() {
            [0.0, 0.0, 0.0]
        } else {
            [0.0, -220.0, 0.0]
        };
        ground.components.set_physics(Physics {
            body: crate::scene::BodyKind::Static,
            ..Physics::default()
        });

        let scene = Scene {
            id: new_id(),
            path: scene_path_for_name(&default_scene_name()),
            name: default_scene_name(),
            world,
            actors: vec![player, ground],
        };
        let active_scene = scene.id.clone();
        Self {
            id: new_id(),
            name: name.into(),
            icon: String::new(),
            android: crate::android::AndroidSettings::default(),
            scenes: vec![scene],
            active_scene: active_scene.clone(),
            default_scene: active_scene,
            globals: Vec::new(),
            global_lists: Vec::new(),
            global_dicts: Vec::new(),
            plugin_resources: Vec::new(),
            physics: crate::physics::PhysicsSettings::default(),
            multiplayer: Default::default(),
            workbench: Default::default(),
            localization: Default::default(),
            systems: Vec::new(),
            living: Default::default(),
            planets: Vec::new(),
            celestial: None,
            simulation: None,
            checkpoint: None,
            settings: crate::settings::GameSettings::starter(),
        }
    }

    fn active_scene_ref(&self) -> &Scene {
        if let Some(scene) = self.scenes.iter().find(|s| s.id == self.active_scene) {
            return scene;
        }
        &self.scenes[0]
    }

    /// The scene the editor shows and the runtime loads.
    pub fn active_scene(&self) -> &Scene {
        self.active_scene_ref()
    }

    pub fn active_scene_mut(&mut self) -> &mut Scene {
        self.ensure_scene_invariants();
        let active = self.active_scene.clone();
        if let Some(i) = self.scenes.iter().position(|s| s.id == active) {
            return &mut self.scenes[i];
        }
        &mut self.scenes[0]
    }

    /// The active scene beside the game settings, for edits that touch both
    /// (a player preset writes the actor and the input actions).
    pub fn active_scene_and_settings(
        &mut self,
    ) -> (&mut Scene, &mut crate::settings::GameSettings) {
        self.ensure_scene_invariants();
        let active = self.active_scene.clone();
        let i = self.scenes.iter().position(|s| s.id == active).unwrap_or(0);
        (&mut self.scenes[i], &mut self.settings)
    }

    pub fn scene(&self, id: &str) -> Option<&Scene> {
        self.scenes.iter().find(|s| s.id == id)
    }

    pub fn scene_mut(&mut self, id: &str) -> Option<&mut Scene> {
        self.scenes.iter_mut().find(|s| s.id == id)
    }

    /// The scene whose asset lives at `relative` (project-relative), if any.
    /// Scene files are normal tray files; this is how the tray maps one back
    /// to its scene.
    pub fn scene_for_asset(&self, relative: &str) -> Option<&Scene> {
        let normalized = relative.replace('\\', "/");
        self.scenes
            .iter()
            .find(|scene| scene.asset_path() == normalized)
    }

    /// The same, mutable.
    pub fn scene_for_asset_mut(&mut self, relative: &str) -> Option<&mut Scene> {
        let normalized = relative.replace('\\', "/");
        self.scenes
            .iter_mut()
            .find(|scene| scene.asset_path() == normalized)
    }

    /// The scene whose file stem names it, if any. How a double-click finds
    /// its scene when the file was renamed outside the editor.
    pub fn scene_for_stem(&self, stem: &str) -> Option<&Scene> {
        self.scenes.iter().find(|scene| {
            scene.name == stem
                || scene_name_for_path(&scene.asset_path()).to_lowercase() == stem.to_lowercase()
        })
    }

    /// Which scene a fresh open - and a built game - boots into: the default
    /// while it names a scene, else the active one.
    pub fn boot_scene_id(&self) -> String {
        if self.scenes.iter().any(|s| s.id == self.default_scene) {
            self.default_scene.clone()
        } else {
            self.active_scene.clone()
        }
    }

    /// Makes `id` the boot scene: what a fresh open and a built game load.
    pub fn set_default_scene(&mut self, id: &str) -> Result<(), String> {
        if !self.scenes.iter().any(|s| s.id == id) {
            return Err(
                "That scene isn't in this project: pick one from the scene list".to_string(),
            );
        }
        self.default_scene = id.to_string();
        Ok(())
    }

    fn ensure_scene_invariants(&mut self) {
        if self.scenes.is_empty() {
            self.scenes
                .push(Scene::new(default_scene_name(), Mode::TwoD));
        }
        if !self.scenes.iter().any(|s| s.id == self.active_scene) {
            self.active_scene = self.scenes[0].id.clone();
        }
        if !self.scenes.iter().any(|s| s.id == self.default_scene) {
            self.default_scene = self.active_scene.clone();
        }
        // Every scene knows its own file; legacy id-named ones keep working.
        for scene in &mut self.scenes {
            if scene.path.is_empty() {
                scene.path = scene_asset_path(&scene.id);
            }
        }
        // Scene names stay unique; a hand-edited file could repeat one.
        let mut seen = std::collections::HashSet::new();
        for scene in &mut self.scenes {
            let base = if scene.name.trim().is_empty() {
                default_scene_name()
            } else {
                scene.name.clone()
            };
            let mut candidate = base.clone();
            let mut n = 2;
            while !seen.insert(candidate.clone()) {
                candidate = format!("{base} {n}");
                n += 1;
            }
            scene.name = candidate;
        }
    }

    /// An unused scene name based on `base`.
    pub fn unique_scene_name(&self, base: &str) -> String {
        let base = base.trim();
        let base = if base.is_empty() { "Scene" } else { base };
        if !self.scenes.iter().any(|s| s.name == base) {
            return base.to_string();
        }
        (2..)
            .map(|n| format!("{base} {n}"))
            .find(|c| !self.scenes.iter().any(|s| &s.name == c))
            .expect("an unused scene name always exists")
    }

    /// Adds an empty scene of `mode` (active scene's mode when omitted) and
    /// makes it active. Answers its id. The file is name-based, so the tray
    /// filename is the scene name.
    pub fn add_scene(&mut self, name: &str, mode: Option<Mode>) -> String {
        let mode = mode.unwrap_or_else(|| self.active_scene_ref().world.mode);
        let mut scene = Scene::new(self.unique_scene_name(name), mode);
        scene.path = self.unused_scene_path(&scene.name);
        let id = scene.id.clone();
        self.scenes.push(scene);
        self.active_scene = id.clone();
        id
    }

    /// Adds an empty scene at `path` (project-relative), for the tray's New
    /// scene: the filename is the scene name. Answers the new scene's id.
    pub fn add_scene_at(&mut self, path: &str, mode: Option<Mode>) -> Result<String, String> {
        let normalized = path.replace('\\', "/");
        if !is_scene_asset(&normalized) {
            return Err("A scene file ends in .blockscene".to_string());
        }
        if self.scene_for_asset(&normalized).is_some() {
            return Err("That file is already a scene".to_string());
        }
        let stem = scene_name_for_path(&normalized);
        if stem.is_empty() {
            return Err("A scene needs a name".to_string());
        }
        let mode = mode.unwrap_or_else(|| self.active_scene_ref().world.mode);
        let mut scene = Scene::new(self.unique_scene_name(&stem), mode);
        // The tray dedupes the filename; the scene name follows the actual
        // file, with a numeric tail when the name was taken.
        scene.path = normalized.clone();
        // A duplicate scene name from another folder gets its tail here.
        if self.scenes.iter().any(|s| s.name == scene.name) {
            scene.name = self.unique_scene_name(&scene.name);
        }
        let id = scene.id.clone();
        self.scenes.push(scene);
        self.active_scene = id.clone();
        Ok(id)
    }

    /// A scene path nothing names yet, near `wanted`: name-based, with a
    /// numeric tail when the file is taken.
    pub fn unused_scene_path(&self, name: &str) -> String {
        let wanted = scene_path_for_name(name);
        if !self.scenes.iter().any(|s| s.asset_path() == wanted) {
            return wanted;
        }
        let stem = scene_name_for_path(&wanted);
        (2..)
            .map(|n| scene_path_for_name(&format!("{stem} {n}")))
            .find(|candidate| !self.scenes.iter().any(|s| s.asset_path() == *candidate))
            .expect("an unused scene path always exists")
    }

    /// Copies `id` under a fresh name and id, with its own actor ids so the
    /// two scenes never share one. The copy becomes active.
    pub fn duplicate_scene(&mut self, id: &str) -> Result<String, String> {
        let Some(from) = self.scene(id).cloned() else {
            return Err(
                "That scene isn't in this project: pick one from the scene list".to_string(),
            );
        };
        let mut copy = from;
        copy.id = new_id();
        copy.name = self.unique_scene_name(&format!("{} copy", copy.name));
        copy.path = self.unused_scene_path(&copy.name);
        // Actor ids only need to be unique within a run, but fresh ones keep
        // cross-scene references from leaking between the two.
        let mut remap = HashMap::new();
        for actor in &mut copy.actors {
            let next = new_id();
            remap.insert(actor.id.clone(), next.clone());
            actor.id = next;
        }
        for actor in &mut copy.actors {
            if let Some(parent) = actor.parent()
                && let Some(next) = remap.get(parent)
            {
                actor.components.set_parent(next);
            }
            if let Some(joint) = actor.components.joint()
                && let Some(next) = remap.get(&joint.target)
            {
                let mut joint = joint.clone();
                joint.target = next.clone();
                actor.components.insert(ActorComponent::Joint { joint });
            }
            for component in actor.components.iter_mut() {
                if let ActorComponent::Constraint { constraint } = component
                    && let Some(next) = remap.get(&constraint.target)
                {
                    constraint.target = next.clone();
                }
                if let ActorComponent::Machine { machine } = component {
                    machine.remap(&remap);
                }
                if let ActorComponent::DeformableSurface { surface } = component
                    && let Some(next) = remap.get(&surface.target)
                {
                    surface.target = next.clone();
                }
                if let ActorComponent::Prefab { prefab } = component
                    && !prefab.instance.is_empty()
                    && let Some(next) = remap.get(&prefab.instance)
                {
                    prefab.instance = next.clone();
                }
            }
            actor.refresh_zone_ids();
        }
        let new_id = copy.id.clone();
        self.scenes.push(copy);
        self.active_scene = new_id.clone();
        Ok(new_id)
    }

    pub fn rename_scene(&mut self, id: &str, name: &str) -> Result<String, String> {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            return Err("A scene needs a name".to_string());
        }
        if trimmed.contains('/') || trimmed.contains('\\') {
            return Err("A scene name can't contain a slash".to_string());
        }
        if self.scenes.iter().any(|s| s.id != id && s.name == trimmed) {
            return Err(format!("A scene named \"{trimmed}\" already exists"));
        }
        let current = self
            .scene(id)
            .map(|s| s.asset_path())
            .ok_or("That scene isn't in this project: pick one from the scene list".to_string())?;
        // The file follows the name, keeping its folder.
        let parent = current
            .rfind('/')
            .map(|cut| current[..cut].to_string())
            .unwrap_or_default();
        let stem: String = trimmed
            .chars()
            .map(|c| {
                if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
                    || c.is_control()
                {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        let wanted = if parent.is_empty() {
            format!("{stem}.{SCENE_EXTENSION}")
        } else {
            format!("{parent}/{stem}.{SCENE_EXTENSION}")
        };
        // Names stay unique project-wide, so paths only clash on
        // sanitization; a tail keeps the file intact then.
        let mut candidate = wanted.clone();
        let mut n = 2;
        while self
            .scenes
            .iter()
            .any(|s| s.id != id && s.asset_path() == candidate)
        {
            candidate = if parent.is_empty() {
                format!("{stem} {n}.{SCENE_EXTENSION}")
            } else {
                format!("{parent}/{stem} {n}.{SCENE_EXTENSION}")
            };
            n += 1;
        }
        let Some(scene) = self.scene_mut(id) else {
            return Err(
                "That scene isn't in this project: pick one from the scene list".to_string(),
            );
        };
        scene.name = trimmed.clone();
        if candidate != current {
            scene.path = candidate;
        }
        Ok(trimmed)
    }

    /// Renames a scene to its file's stem: what the tray's rename means.
    /// Answers the new name.
    pub fn rename_scene_to_stem(&mut self, id: &str, stem: &str) -> Result<String, String> {
        let trimmed = stem.trim().to_string();
        if trimmed.is_empty() {
            return Err("A scene needs a name".to_string());
        }
        let unique = if self.scenes.iter().any(|s| s.id != id && s.name == trimmed) {
            self.unique_scene_name(&trimmed)
        } else {
            trimmed
        };
        self.rename_scene(id, &unique)
    }

    /// Removes a scene. The last one stays; the active one falls back to the
    /// first remaining scene, as does the default.
    pub fn remove_scene(&mut self, id: &str) -> Result<(), String> {
        if self.scenes.len() <= 1 {
            return Err("A project needs at least one scene".to_string());
        }
        let Some(index) = self.scenes.iter().position(|s| s.id == id) else {
            return Err(
                "That scene isn't in this project: pick one from the scene list".to_string(),
            );
        };
        self.scenes.remove(index);
        if self.active_scene == id {
            self.active_scene = self.scenes[0].id.clone();
        }
        if self.default_scene == id {
            self.default_scene = self.active_scene.clone();
        }
        Ok(())
    }

    /// Makes `id` the edited scene. Actor selection is per scene in the
    /// editor, so switching scenes clears it there.
    pub fn set_active_scene(&mut self, id: &str) -> Result<(), String> {
        if !self.scenes.iter().any(|s| s.id == id) {
            return Err(
                "That scene isn't in this project: pick one from the scene list".to_string(),
            );
        }
        self.active_scene = id.to_string();
        Ok(())
    }

    /// Finds an actor in any scene, active first. The runtime only runs the
    /// active scene, but project-wide renames need every scene.
    pub fn find_actor(&self, id: &str) -> Option<&Actor> {
        if let Some(actor) = self.active_scene_ref().actor(id) {
            return Some(actor);
        }
        self.scenes.iter().filter_map(|s| s.actor(id)).next()
    }

    /// Declares a project-wide variable starting at `0`.
    pub fn create_global(&mut self, name: &str) -> Result<String, String> {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            return Err("Variable name can't be empty".to_string());
        }
        // `~` opens a runtime slot (`~t0` holds a reporter's value while it
        // suspends), so no project variable may start with one.
        if trimmed.starts_with('~') {
            return Err("Variable name can't start with \"~\"".to_string());
        }
        if self.globals.iter().any(|v| v.name == trimmed) {
            return Err(format!("A variable named \"{trimmed}\" already exists"));
        }
        self.globals.push(VariableDef {
            name: trimmed.clone(),
            value: Evaluated::Number(0.0),
        });
        Ok(trimmed)
    }

    /// Renames a project-wide variable and every read of it, in every actor.
    pub fn rename_global(&mut self, old: &str, new: &str) -> Result<String, String> {
        let trimmed = new.trim().to_string();
        if trimmed.is_empty() {
            return Err("Variable name can't be empty".to_string());
        }
        if trimmed.starts_with('~') {
            return Err("Variable name can't start with \"~\"".to_string());
        }
        if trimmed != old && self.globals.iter().any(|v| v.name == trimmed) {
            return Err(format!("A variable named \"{trimmed}\" already exists"));
        }
        let Some(variable) = self.globals.iter_mut().find(|v| v.name == old) else {
            return Err("No variable by that name: make it under Variables first".to_string());
        };
        if trimmed == old {
            return Ok(trimmed);
        }
        variable.name = trimmed.clone();
        for scene in &mut self.scenes {
            for actor in &mut scene.actors {
                // An actor with its own variable of that name shadows the global,
                // so its reads are about that one and must stay put.
                if actor.graph.variables.iter().any(|v| v.name == old) {
                    continue;
                }
                for strand in actor.graph.strands_mut() {
                    for instruction in &mut strand.instructions {
                        instruction.rename_var(old, &trimmed);
                    }
                }
                for floating in &mut actor.graph.floating_values {
                    floating.value.rename_var(old, &trimmed);
                }
            }
        }
        Ok(trimmed)
    }

    /// Drops a project-wide variable. Reads of it are left alone and default
    /// to `0`, the same as an actor's own removed variable.
    pub fn remove_global(&mut self, name: &str) {
        self.globals.retain(|v| v.name != name);
    }

    /// The starting variable environment for `actor`: the project's globals,
    /// then the actor's own, which shadow them on a name collision.
    pub fn env_for(&self, actor_id: &str) -> HashMap<String, Evaluated> {
        let mut env: HashMap<String, Evaluated> = self
            .globals
            .iter()
            .map(|v| (v.name.clone(), v.value.clone()))
            .collect();
        if let Some(actor) = self.find_actor(actor_id) {
            env.extend(actor.graph.variable_values());
        }
        env
    }

    /// True if `name` is a global rather than one of `actor_id`'s own - which
    /// list a `set`/`change` block writes back to.
    pub fn is_global(&self, actor_id: &str, name: &str) -> bool {
        let actor_owns = self
            .find_actor(actor_id)
            .is_some_and(|actor| actor.graph.variables.iter().any(|v| v.name == name));
        !actor_owns && self.globals.iter().any(|v| v.name == name)
    }

    /// Declares a project-wide list starting empty.
    pub fn create_global_list(&mut self, name: &str) -> Result<String, String> {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            return Err("List name can't be empty".to_string());
        }
        if self.global_lists.iter().any(|list| list.name == trimmed) {
            return Err(format!("A list named \"{trimmed}\" already exists"));
        }
        self.global_lists.push(ListDef {
            name: trimmed.clone(),
            items: Vec::new(),
            editor_visible: false,
            editor_x: 0,
            editor_y: 0,
        });
        Ok(trimmed)
    }

    /// Renames a project-wide list and every read of it, in every actor that
    /// doesn't shadow it with its own list of that name.
    pub fn rename_global_list(&mut self, old: &str, new: &str) -> Result<String, String> {
        let trimmed = new.trim().to_string();
        if trimmed.is_empty() {
            return Err("List name can't be empty".to_string());
        }
        if trimmed != old && self.global_lists.iter().any(|list| list.name == trimmed) {
            return Err(format!("A list named \"{trimmed}\" already exists"));
        }
        let Some(list) = self.global_lists.iter_mut().find(|list| list.name == old) else {
            return Err("No list by that name: make it under Variables first".to_string());
        };
        if trimmed == old {
            return Ok(trimmed);
        }
        list.name = trimmed.clone();
        for scene in &mut self.scenes {
            for actor in &mut scene.actors {
                // An actor with its own list of that name reads its own, so its
                // references must stay put.
                if actor.graph.lists.iter().any(|list| list.name == old) {
                    continue;
                }
                for strand in actor.graph.strands_mut() {
                    for instruction in &mut strand.instructions {
                        instruction.rename_list(old, &trimmed);
                    }
                }
                for floating in &mut actor.graph.floating_values {
                    blockstitch_core::graph::rename_list_in_value(
                        &mut floating.value,
                        old,
                        &trimmed,
                    );
                }
            }
        }
        Ok(trimmed)
    }

    /// Drops a project-wide list. Reads of it are left alone and default to
    /// empty, the same as an actor's own removed list.
    pub fn remove_global_list(&mut self, name: &str) {
        self.global_lists.retain(|list| list.name != name);
    }

    /// True if `name` is a shared list rather than one of `actor_id`'s own.
    pub fn is_global_list(&self, actor_id: &str, name: &str) -> bool {
        let actor_owns = self
            .find_actor(actor_id)
            .is_some_and(|actor| actor.graph.lists.iter().any(|list| list.name == name));
        !actor_owns && self.global_lists.iter().any(|list| list.name == name)
    }

    /// Declares a project-wide dict starting empty.
    pub fn create_global_dict(&mut self, name: &str) -> Result<String, String> {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            return Err("Dict name can't be empty".to_string());
        }
        if self.global_dicts.iter().any(|dict| dict.name == trimmed) {
            return Err(format!("A dict named \"{trimmed}\" already exists"));
        }
        self.global_dicts.push(DictDef {
            name: trimmed.clone(),
            entries: Vec::new(),
            editor_visible: false,
            editor_x: 0,
            editor_y: 0,
        });
        Ok(trimmed)
    }

    /// Renames a project-wide dict and every read of it, in every actor that
    /// doesn't shadow it with its own dict of that name.
    pub fn rename_global_dict(&mut self, old: &str, new: &str) -> Result<String, String> {
        let trimmed = new.trim().to_string();
        if trimmed.is_empty() {
            return Err("Dict name can't be empty".to_string());
        }
        if trimmed != old && self.global_dicts.iter().any(|dict| dict.name == trimmed) {
            return Err(format!("A dict named \"{trimmed}\" already exists"));
        }
        let Some(dict) = self.global_dicts.iter_mut().find(|dict| dict.name == old) else {
            return Err("No dictionary by that name: make it under Variables first".to_string());
        };
        if trimmed == old {
            return Ok(trimmed);
        }
        dict.name = trimmed.clone();
        for scene in &mut self.scenes {
            for actor in &mut scene.actors {
                // An actor with its own dict of that name reads its own, so its
                // references must stay put.
                if actor.graph.dicts.iter().any(|dict| dict.name == old) {
                    continue;
                }
                for strand in actor.graph.strands_mut() {
                    for instruction in &mut strand.instructions {
                        instruction.rename_dict(old, &trimmed);
                    }
                }
                for floating in &mut actor.graph.floating_values {
                    blockstitch_core::graph::rename_dict_in_value(
                        &mut floating.value,
                        old,
                        &trimmed,
                    );
                }
            }
        }
        Ok(trimmed)
    }

    /// Drops a project-wide dict. Reads of it are left alone and default to
    /// empty, the same as an actor's own removed dict.
    pub fn remove_global_dict(&mut self, name: &str) {
        self.global_dicts.retain(|dict| dict.name != name);
    }

    /// True if `name` is a shared dict rather than one of `actor_id`'s own.
    pub fn is_global_dict(&self, actor_id: &str, name: &str) -> bool {
        let actor_owns = self
            .find_actor(actor_id)
            .is_some_and(|actor| actor.graph.dicts.iter().any(|dict| dict.name == name));
        !actor_owns && self.global_dicts.iter().any(|dict| dict.name == name)
    }

    /// Moves quality, input, sound and display off old scenes. A file that
    /// had no project settings yet (`present` false) takes the default
    /// scene's, or the first scene that carried any, plus any input action
    /// only another scene had.
    pub fn adopt_scene_settings(&mut self, present: bool) {
        let mut taken: Vec<(String, crate::settings::LegacySettings)> = self
            .scenes
            .iter_mut()
            .map(|scene| (scene.id.clone(), scene.world.take_legacy()))
            .collect();
        if present {
            return;
        }
        let at = taken
            .iter()
            .position(|(id, legacy)| *id == self.default_scene && !legacy.is_empty())
            .or_else(|| taken.iter().position(|(_, legacy)| !legacy.is_empty()));
        if let Some(at) = at {
            let (_, legacy) = taken.remove(at);
            legacy.adopt_into(&mut self.settings);
        }
        // Another scene's actions join under their own names, so a block
        // naming one still finds it.
        for (_, legacy) in taken {
            for action in legacy.input.map(|i| i.actions).unwrap_or_default() {
                if self.settings.input.find(&action.name).is_none() {
                    self.settings.input.actions.push(action);
                }
            }
        }
    }

    /// Repairs and canonicalizes a just-loaded document, once. Runs per
    /// scene since each scene has its own world and actors.
    pub fn normalize(&mut self) {
        // Room validation must see unsupported links and components before legacy repair.
        if self.checkpoint.is_some() {
            return;
        }
        self.adopt_scene_settings(true);
        self.settings.normalize();
        self.ensure_scene_invariants();
        self.migrate_sky();
        for scene in &mut self.scenes {
            scene.normalize_scene();
            scene.normalize_physics_ids();
        }
    }

    /// An HDR sky used to be a path on the lighting. It is an HDRI sky now,
    /// at the same brightness. Runs per scene since each scene has its own
    /// world settings.
    fn migrate_sky(&mut self) {
        for scene in &mut self.scenes {
            let world = &mut scene.world;
            let path = std::mem::take(&mut world.lighting.sky);
            if !path.is_empty() {
                let brightness = world.lighting.sky_brightness;
                world.sky.kind = crate::sky::SkyKind::Hdri;
                world.sky.hdri.path = path;
                world.sky.hdri.brightness = brightness;
            }
            world.sky.normalize();
            world.fog.normalize();
            world.clouds.normalize();
            crate::cloud_layers::normalize(&mut world.cloud_layers);
            world.lightning.normalize();
            world.lighting2d.normalize();
            world.post2d.normalize();
            world.camera2d.normalize();
            world.wind.normalize();
            world.director.normalize();
            for cutscene in &mut world.cutscenes {
                cutscene.normalize();
            }
            world.cutscenes.truncate(crate::cinematic::MAX_CUTSCENES);
            world.surface.normalize();
            world.vfx.normalize();
        }
    }

    /// Declares a named input action with no bindings.
    pub fn create_input_action(&mut self, name: &str) -> Result<String, String> {
        self.settings.input.add_action(name)
    }

    /// Renames an input action and every block that names it: the
    /// `when action pressed` header, the `bind`/`clear` slots holding plain
    /// text, and the action reporter args, in every scene, plus the touch
    /// controls of each scene's own interface.
    pub fn rename_input_action(&mut self, old: &str, new: &str) -> Result<String, String> {
        let renamed = self.settings.input.rename_action(old, new)?;
        for scene in &mut self.scenes {
            scene.world.interface.rename_action(old, &renamed);
            for actor in &mut scene.actors {
                actor.graph.walk_instructions_mut(&mut |ins| {
                    match &mut ins.kind {
                        InstructionKind::WhenActionPressed { action }
                            if action.eq_ignore_ascii_case(old) =>
                        {
                            *action = renamed.clone();
                        }
                        InstructionKind::BindAction { action, .. } => {
                            if let crate::value::Value::Text { value: text } = action
                                && text.eq_ignore_ascii_case(old)
                            {
                                *text = renamed.clone();
                            }
                        }
                        InstructionKind::ClearActionBindings { action } => {
                            if let crate::value::Value::Text { value: text } = action
                                && text.eq_ignore_ascii_case(old)
                            {
                                *text = renamed.clone();
                            }
                        }
                        _ => {}
                    }
                    ins.kind.visit_values_mut(&mut |value, _| {
                        rename_action_in_value(value, old, &renamed);
                    });
                });
                for floating in &mut actor.graph.floating_values {
                    rename_action_in_value(&mut floating.value, old, &renamed);
                }
            }
        }
        Ok(renamed)
    }

    /// Drops an input action. Blocks naming it are left alone and read as
    /// unheld, the same as an unknown key.
    pub fn remove_input_action(&mut self, name: &str) -> bool {
        self.settings.input.remove_action(name)
    }

    /// Refreshes shared lighting while preserving inline fallback for missing assets.
    pub fn resolve_lighting_assets(&mut self, dir: &Path) {
        for scene in &mut self.scenes {
            let path = scene.world.lighting.asset.clone();
            if !path.is_empty()
                && let Ok(mut lighting) = crate::assets::read_lighting(dir, &path)
            {
                lighting.asset = path;
                scene.world.lighting = lighting;
            }
        }
    }

    /// Points every asset path that named `from` at `to` instead, so renaming
    /// a sprite in the asset tray doesn't leave the actor using it blank.
    /// `from` may be a folder, in which case everything under it follows.
    /// True if anything changed.
    pub fn repoint_asset(&mut self, from: &str, to: &str) -> bool {
        // Any string naming the file, wherever it sits: component fields,
        // world settings and block slots alike.
        fn walk(value: &mut serde_json::Value, from: &str, to: &str) -> bool {
            match value {
                serde_json::Value::String(text) => match moved_path(text, from, to) {
                    Some(next) => {
                        *text = next;
                        true
                    }
                    None => false,
                },
                serde_json::Value::Array(items) => items
                    .iter_mut()
                    .fold(false, |hit, item| walk(item, from, to) | hit),
                serde_json::Value::Object(map) => map
                    .values_mut()
                    .fold(false, |hit, item| walk(item, from, to) | hit),
                _ => false,
            }
        }
        fn repoint<T: Serialize + serde::de::DeserializeOwned>(
            target: &mut T,
            from: &str,
            to: &str,
        ) -> bool {
            let Ok(mut value) = serde_json::to_value(&*target) else {
                return false;
            };
            if !walk(&mut value, from, to) {
                return false;
            }
            match serde_json::from_value(value) {
                Ok(next) => {
                    *target = next;
                    true
                }
                Err(e) => {
                    tracing::warn!("couldn't follow {from} to {to}: {e}");
                    false
                }
            }
        }
        let mut changed = false;
        if let Some(next) = moved_path(&self.icon, from, to) {
            self.icon = next;
            changed = true;
        }
        changed |= repoint(&mut self.settings, from, to);
        for scene in &mut self.scenes {
            changed |= repoint(&mut scene.world, from, to);
            for actor in &mut scene.actors {
                changed |= repoint(actor, from, to);
            }
        }
        changed
    }
}

/// Renames an action where a value tree means one: the first arg of the
/// four action reporters. Anything else - a bare text slot, a `say` arg -
/// is left alone, so a binding that happens to share the spelling keeps it.
fn rename_action_in_value(value: &mut crate::value::Value, old: &str, new: &str) {
    match value {
        crate::value::Value::Op { op, args, saved } => {
            let is_action = matches!(
                op.name(),
                "ActionDown" | "ActionPressed" | "ActionReleased" | "ActionValue"
            );
            for (index, arg) in args.iter_mut().enumerate() {
                if is_action
                    && index == 0
                    && let crate::value::Value::Text { value: text } = arg
                    && text.eq_ignore_ascii_case(old)
                {
                    *text = new.to_string();
                } else {
                    rename_action_in_value(arg, old, new);
                }
            }
            rename_action_in_value(saved, old, new);
        }
        crate::value::Value::Call { args, saved, .. } => {
            for arg in args.iter_mut() {
                rename_action_in_value(arg, old, new);
            }
            rename_action_in_value(saved, old, new);
        }
        _ => {}
    }
}

/// Whether following `start`'s parents ever arrives at `target` - which is
/// what makes attaching `target` to `start` a loop. The visited set is what
/// ends the walk when the chain is already one.
pub fn reaches(
    parents: &HashMap<String, String, impl std::hash::BuildHasher>,
    start: &str,
    target: &str,
) -> bool {
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut at = start;
    loop {
        if at == target {
            return true;
        }
        if !seen.insert(at) {
            return false;
        }
        match parents.get(at) {
            Some(next) => at = next.as_str(),
            None => return false,
        }
    }
}

/// Where `path` ends up when `from` is renamed to `to` - the path itself, or
/// anything inside it when `from` is a folder. `None` when it isn't affected.
fn moved_path(path: &str, from: &str, to: &str) -> Option<String> {
    if path == from {
        return Some(to.to_string());
    }
    path.strip_prefix(&format!("{from}/"))
        .map(|rest| format!("{to}/{rest}"))
}

pub fn visual_for_mode(visual: &Visual, mode: Mode) -> Visual {
    use crate::scene::PIXELS_PER_METRE;

    if visual.is_3d() == mode.is_3d() {
        return visual.clone();
    }
    // A tilemap renders in both dimensions, so it never converts.
    if let Visual::Tilemap { .. } = visual {
        return visual.clone();
    }
    match visual {
        Visual::Rect { color, size } => Visual::Cuboid {
            color: color.clone(),
            size: [size[0] / PIXELS_PER_METRE, size[1] / PIXELS_PER_METRE, 1.0],
        },
        Visual::Circle { color, radius } => Visual::Sphere {
            color: color.clone(),
            radius: radius / PIXELS_PER_METRE,
        },
        Visual::Image { size, .. } => Visual::Cuboid {
            color: "#FFFFFF".to_string(),
            size: [size[0] / PIXELS_PER_METRE, size[1] / PIXELS_PER_METRE, 0.1],
        },
        Visual::Cuboid { color, size } => Visual::Rect {
            color: color.clone(),
            size: [size[0] * PIXELS_PER_METRE, size[1] * PIXELS_PER_METRE],
        },
        Visual::Sphere { color, radius } => Visual::Circle {
            color: color.clone(),
            radius: radius * PIXELS_PER_METRE,
        },
        Visual::Capsule {
            color,
            radius,
            height,
        } => Visual::Rect {
            color: color.clone(),
            size: [
                radius * 2.0 * PIXELS_PER_METRE,
                (height + radius * 2.0) * PIXELS_PER_METRE,
            ],
        },
        Visual::Plane { color, size } => Visual::Rect {
            color: color.clone(),
            size: [size[0] * PIXELS_PER_METRE, 40.0],
        },
        // A model in 2D reads as its footprint box; a 2D visual never
        // becomes a model on its own since there is no file to name.
        Visual::Model { tint, scale, .. } => Visual::Rect {
            color: tint.clone(),
            size: [scale[0] * PIXELS_PER_METRE, scale[1] * PIXELS_PER_METRE],
        },
        // Reached only when a hand-edited document disagrees with itself;
        // the early return above keeps every real tilemap as it is.
        Visual::Tilemap { tilemap } => Visual::Tilemap {
            tilemap: tilemap.clone(),
        },
    }
}

// ─── On-disk storage ───────────────────────────────────────────────────────

/// Blockloom's own data directory - the project registry lives here, not the
/// projects themselves.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("BLOCKLOOM_DATA_DIR")
        .map(PathBuf::from)
        .or_else(dirs::data_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("blockloom")
}

/// Where the New Project dialog points unless the user picks somewhere else:
/// `~/Blockloom/projects`, or under `BLOCKLOOM_DATA_DIR` when that is set, so
/// a test run never touches the real one.
pub fn default_projects_dir() -> PathBuf {
    if std::env::var_os("BLOCKLOOM_DATA_DIR").is_some() {
        return data_dir().join("projects");
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Blockloom")
        .join("projects")
}

/// Where the Export dialog points: `~/Blockloom/exports`, so a `.blockloom`
/// file doesn't land among the project folders.
pub fn default_exports_dir() -> PathBuf {
    sibling_dir("exports")
}

/// Where the Build dialog puts games: `~/Blockloom/builds`, for the same
/// reason - build output stays out of the project library.
pub fn default_builds_dir() -> PathBuf {
    sibling_dir("builds")
}

fn sibling_dir(name: &str) -> PathBuf {
    let projects = default_projects_dir();
    match projects.parent() {
        Some(parent) => parent.join(name),
        None => PathBuf::from(name),
    }
}

/// Where flat `<id>.blockloom` files used to live, before projects became
/// folders. Read once at startup and migrated.
pub fn legacy_projects_dir() -> PathBuf {
    data_dir().join("projects")
}

/// The document inside a project folder.
pub fn project_file(dir: &Path) -> PathBuf {
    dir.join(PROJECT_FILE)
}

/// A project folder's assets, made on creation so there is somewhere to put
/// them.
pub fn assets_dir(dir: &Path) -> PathBuf {
    dir.join(ASSETS_DIR)
}

/// Whether `dir` is a project folder.
pub fn is_project_dir(dir: &Path) -> bool {
    project_file(dir).is_file()
}

/// A folder name for a project called `name`. The app owns the folder name,
/// so anything a path can't hold becomes `-`.
pub fn folder_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    // Trailing dots and spaces are legal here but not on Windows, and a
    // leading dot would hide the folder.
    let trimmed = cleaned.trim().trim_end_matches('.').trim_start_matches('.');
    let trimmed = trimmed.trim();
    if trimmed.is_empty() {
        "Project".to_string()
    } else {
        trimmed.to_string()
    }
}

/// A folder under `parent` for a project called `name`, skipping past any
/// that is already taken - `Pong`, then `Pong 2`.
pub fn unused_project_dir(parent: &Path, name: &str) -> PathBuf {
    let base = folder_name(name);
    let first = parent.join(&base);
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| parent.join(format!("{base} {n}")))
        .find(|candidate| !candidate.exists())
        .expect("an unused folder always exists")
}

/// Makes a folder for `project` under `parent` and writes it there, returning
/// the folder. The project keeps its name; only the folder is deduplicated.
pub fn create_project(project: &Project, parent: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let dir = unused_project_dir(parent, &project.name);
    std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    save_project(project, &dir)?;
    Ok(dir)
}

/// Reads one project file: a full embedded document, as Export writes and
/// old project folders held. New project folders hold an index instead -
/// see [`read_project_dir`].
pub fn read_project(path: &Path) -> Result<Project, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut project: Project =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if project.checkpoint.is_some() {
        check_room_json(&text, &project)?;
    } else {
        project.normalize();
    }
    Ok(project)
}

const UNGUARDED_ROOM: &str = "Unguarded checkpoint room: store the room inside systems";

const UNKNOWN_ROOM: &str =
    "Unknown or incomplete checkpoint data: restore a matching project and scene file";

/// No migration for rooms. Do not let a permissive nested decoder erase future fields.
pub(crate) fn check_room_json(text: &str, decoded: &impl Serialize) -> Result<(), String> {
    let text = text.trim();
    let expected = if text.starts_with("{\n") {
        serde_json::to_string_pretty(decoded)
    } else {
        serde_json::to_string(decoded)
    }
    .map_err(|e| e.to_string())?;
    if text == expected {
        return Ok(());
    }
    #[cfg(not(target_arch = "wasm32"))]
    let input: serde_json::Value = crate::checkout::json::parse(text.as_bytes())?;
    #[cfg(target_arch = "wasm32")]
    let input: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    // serde_json::Value and text writers spell f32 values at different precision.
    if serde_json::from_str::<serde_json::Value>(&expected).map_err(|e| e.to_string())? != input
        && serde_json::to_value(decoded).map_err(|e| e.to_string())? != input
    {
        return Err(UNKNOWN_ROOM.into());
    }
    Ok(())
}

/// Never let legacy ID repair choose the game or scene that owns a checkpoint.
fn check_room_ids<'a>(
    id: &str,
    active: Option<&str>,
    boot: Option<&str>,
    mut scenes: impl Iterator<Item = &'a str>,
) -> Result<(), &'static str> {
    let scene = scenes.next();
    if !uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.simple().to_string() == id)
        || !scene.is_some_and(|id| !id.trim().is_empty())
        || scenes.next().is_some()
        || active != scene
        || boot != scene
    {
        return Err("Invalid checkpoint room identity: restore the project and scene IDs");
    }
    Ok(())
}

fn check_room_path(path: &str) -> Result<(), &'static str> {
    if !path.starts_with("assets/")
        || path.contains(['\\', ':'])
        || path.split('/').any(|p| matches!(p, "" | "." | ".."))
        || !is_scene_asset(path)
    {
        return Err("Invalid checkpoint scene path: use a .blockscene file inside assets");
    }
    Ok(())
}

/// A missing asset is an error on open. Never follow links or guess a replacement by ID.
fn room_asset(dir: &Path, path: &str) -> Result<PathBuf, String> {
    check_room_path(path)?;
    let mut asset = dir.to_path_buf();
    for part in path.split('/') {
        asset.push(part);
        match asset.symlink_metadata() {
            Ok(meta) if meta.is_dir() || meta.is_file() => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => {
                return Err(
                    "Cannot verify checkpoint scene: restore a regular asset without links".into(),
                );
            }
        }
    }
    Ok(asset)
}

fn read_room_scene(dir: &Path, entry: &SceneRef) -> Result<Scene, String> {
    let path = room_asset(dir, &entry.path)?;
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file: SceneFile =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if file.format != SCENE_FORMAT || file.id != entry.id || file.name != entry.name {
        return Err(UNKNOWN_ROOM.into());
    }
    let mut scene = Scene::from_file(file);
    if scene.world.mode != entry.mode {
        return Err(UNKNOWN_ROOM.into());
    }
    // The conversion must preserve each component, including its presence and multiplicity.
    check_room_json(&text, &scene.to_file())?;
    scene.path = entry.path.clone();
    Ok(scene)
}

/// Reads the project a folder holds: its index plus one scene asset per
/// entry. Folders written before scene assets carry embedded scenes instead
/// and still load - the next save rewrites them as assets.
pub fn read_project_dir(dir: &Path) -> Result<Project, String> {
    let path = project_file(dir);
    if !path.is_file() {
        return Err(format!(
            "{} isn't a Blockloom project folder",
            dir.display()
        ));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if value.get("checkpoint").is_some() {
        return Err(UNGUARDED_ROOM.into());
    }
    let guarded = value["systems"].get("checkpoint").is_some();
    if guarded && !path.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
        return Err("Invalid checkpoint index: restore a regular project file".into());
    }
    let is_index = value
        .get("scenes")
        .and_then(|scenes| scenes.as_array())
        .is_some_and(|scenes| scenes.is_empty() || scenes.iter().all(|s| s.get("path").is_some()));
    if !is_index || guarded && value.get("actors").is_some() {
        // Embedded scenes (or a legacy single scene). The next save splits them into assets.
        let mut project: Project = if value.get("systems").is_some() {
            serde_json::from_str(&text)
        } else {
            serde_json::from_value(value)
        }
        .map_err(|e| format!("{}: {e}", path.display()))?;
        if project.checkpoint.is_some() {
            check_room_json(&text, &project)?;
            // An embedded project must not shadow a different asset during import.
            let scene = &project.scenes[0];
            let path = room_asset(dir, &scene.path)?;
            if path.try_exists().map_err(|e| e.to_string())? {
                let asset = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                check_room_json(&asset, &scene.to_file())?;
            }
        } else {
            project.normalize();
            project.resolve_lighting_assets(dir);
        }
        return Ok(project);
    }
    // Parse systems directly so duplicate capability or permission keys cannot disappear.
    let file: ProjectFile = if value.get("systems").is_some() {
        let file: ProjectFile =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if guarded {
            if value.get("simulation").is_some() {
                return Err(
                    "Incompatible systems: choose a checkpoint room or a simulation graph".into(),
                );
            }
            if file.settings.is_none() {
                return Err(UNKNOWN_ROOM.into());
            }
            check_room_json(&text, &file)?;
            check_room_ids(
                value["id"].as_str().unwrap_or_default(),
                Some(&file.active_scene),
                Some(&file.default_scene),
                file.scenes.iter().map(|scene| scene.id.as_str()),
            )?;
        }
        file
    } else {
        serde_json::from_value(value).map_err(|e| format!("{}: {e}", path.display()))?
    };
    let physics = file
        .physics
        .into_project()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let (systems, simulation, checkpoint, celestial) = file
        .systems
        .split()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let mut scenes = Vec::with_capacity(file.scenes.len());
    for scene_ref in &file.scenes {
        if checkpoint.is_some() {
            scenes.push(read_room_scene(dir, scene_ref)?);
            continue;
        }
        let mut relative = if scene_ref.path.is_empty() {
            scene_asset_path(&scene_ref.id)
        } else {
            scene_ref.path.clone()
        };
        let mut full = dir.join(&relative);
        if !full.is_file() {
            // The file moved outside the editor - a tray rename in the OS
            // file manager, say. Follow the scene id to its new home rather
            // than failing the open.
            if let Some(found) = find_scene_file(dir, &scene_ref.id) {
                relative = found;
                full = dir.join(&relative);
            }
        }
        let mut scene = read_scene_file(&full)
            .map_err(|e| format!("scene \"{}\" ({}): {e}", scene_ref.name, full.display()))?;
        // The index wins on identity; the file wins on content. The tray
        // filename is the scene name, so a file renamed outside the editor
        // renames its scene - except legacy id-named files, whose stem is
        // the id rather than a title.
        scene.id = scene_ref.id.clone();
        scene.path = relative.clone();
        let stem = scene_name_for_path(&relative);
        if !stem.is_empty() && stem != scene_ref.id {
            if scene_ref.name.trim().is_empty() || stem != scene_ref.name {
                // Prefer the filename when it disagrees with the index: it
                // is what the tray shows. The index catches up on next save.
                scene.name = stem;
            } else {
                scene.name = scene_ref.name.clone();
            }
        } else if !scene_ref.name.trim().is_empty() {
            scene.name = scene_ref.name.clone();
        }
        scenes.push(scene);
    }
    let mut project = Project {
        id: if file.id.is_empty() {
            new_id()
        } else {
            file.id
        },
        name: file.name,
        icon: file.icon,
        android: file.android,
        scenes,
        active_scene: file.active_scene,
        default_scene: file.default_scene,
        globals: file.globals,
        global_lists: file.global_lists,
        global_dicts: file.global_dicts,
        plugin_resources: file.plugin_resources,
        physics,
        multiplayer: file.multiplayer,
        workbench: file.workbench,
        localization: file.localization,
        systems,
        living: file.living,
        planets: file.planets,
        celestial,
        simulation,
        checkpoint,
        settings: file.settings.clone().unwrap_or_default(),
    };
    if project.checkpoint.is_none() {
        project.adopt_scene_settings(file.settings.is_some());
        project.normalize();
        project.resolve_lighting_assets(dir);
    }
    Ok(project)
}

/// The index over `project`'s scene assets.
pub fn project_to_file(project: &Project) -> ProjectFile {
    ProjectFile {
        id: project.id.clone(),
        name: project.name.clone(),
        icon: project.icon.clone(),
        android: project.android.clone(),
        active_scene: project.active_scene.clone(),
        default_scene: project.default_scene.clone(),
        scenes: project
            .scenes
            .iter()
            .map(|scene| SceneRef {
                id: scene.id.clone(),
                name: scene.name.clone(),
                path: scene.asset_path(),
                mode: scene.world.mode,
            })
            .collect(),
        globals: project.globals.clone(),
        global_lists: project.global_lists.clone(),
        global_dicts: project.global_dicts.clone(),
        plugin_resources: project.plugin_resources.clone(),
        physics: project
            .physics
            .for_document(DocumentGuard::saved(project))
            .into_owned(),
        multiplayer: project.multiplayer.clone(),
        workbench: project.workbench.clone(),
        localization: project.localization.clone(),
        systems: StoredSystems::for_project(project),
        living: project.living.clone(),
        planets: project.planets.clone(),
        settings: Some(project.settings.clone()),
    }
}

/// Writes `project` into its folder as an index plus one scene asset per
/// scene, making the folders as needed. Answers the new revision: every save
/// bumps the folder's counter, so an idle backend can tell its in-memory
/// copy went stale. Export stays a single embedded file - see
/// [`export_project`].
///
/// Each file is replaced atomically (see [`crate::files::write_atomic`]), so
/// a crash leaves every file whole. New scene references go in the index
/// last, after all of the referenced files exist.
pub fn save_project(project: &Project, dir: &Path) -> Result<u64, String> {
    save_project_parts(project, dir, true, |_| true).map(|r| r.unwrap_or_default())
}

/// Opt the owner's saved 2D scene into checkpoint play without replacing any asset.
pub fn enable_checkpoint_scene(
    project: &Project,
    dir: &Path,
    revision: u64,
    check_owner: impl FnOnce() -> Result<(), String>,
) -> Result<(Project, u64), String> {
    use crate::checkpoint_room::{self, Scenario, Spec};

    if project.checkpoint.is_some() || !project.systems.is_empty() {
        return Err("Incompatible systems: choose an ordinary 2D project without scripts".into());
    }
    let mut next = project.clone();
    next.checkpoint = Some(Spec {
        scenario: Scenario::Scene,
        archive: true,
        import: true,
        export_archive: false,
        travel: false,
    });
    next.check_systems()?;
    checkpoint_room::validate(&next)?;

    // An ordinary load can normalize older files. Require lossless input before changing readers.
    let index = project_file(dir);
    let counter = crate::sync::revision_path(dir);
    if revision == 0
        || !dir.symlink_metadata().is_ok_and(|m| m.is_dir())
        || !dir
            .join(crate::sync::SYNC_DIR)
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir())
        || !counter.symlink_metadata().is_ok_and(|m| m.is_file())
        || !index.symlink_metadata().is_ok_and(|m| m.is_file())
    {
        return Err("Unverified project: restore a saved folder and revision without links".into());
    }
    let read =
        |path: &Path| std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()));
    check_room_json(&read(&counter)?, &serde_json::json!({"revision":revision}))?;
    check_room_json(&read(&index)?, &project_to_file(project))?;
    let scene = &project.scenes[0];
    check_room_json(&read(&room_asset(dir, &scene.path)?)?, &scene.to_file())?;
    let json = serde_json::to_vec_pretty(&project_to_file(&next)).map_err(|e| e.to_string())?;
    check_owner()?;
    // The index is the commit point. An interruption can leave a newer ordinary revision.
    let revision = crate::sync::advance_revision(dir, revision)?;
    crate::files::write_atomic(&index, json)?;
    Ok((next, revision))
}

/// Never replace an unreadable file or silently take over another room.
fn room_destination(project: &Project, dir: &Path) -> Result<u64, String> {
    let error = "Checkpoint project changed: restore its index and matching scene before saving";
    let path = room_asset(dir, &project.scenes[0].path)?;
    match dir.join(crate::sync::SYNC_DIR).symlink_metadata() {
        Ok(meta) if meta.is_dir() => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        _ => return Err("Invalid project metadata: restore the local .blockloom folder".into()),
    }
    let revision = crate::sync::read_revision(dir);
    match project_file(dir).symlink_metadata() {
        Ok(meta) if meta.is_file() => {
            let old = read_project_dir(dir)?;
            if old.id != project.id
                || old.active_scene != project.active_scene
                || old.checkpoint.map(|s| s.scenario)
                    != project.checkpoint.as_ref().map(|s| s.scenario)
                || old.scenes[0].path != project.scenes[0].path
            {
                return Err(error.into());
            }
        }
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                && path
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) => {}
        _ => return Err(error.into()),
    }
    let revision_path = crate::sync::revision_path(dir);
    match revision_path.symlink_metadata() {
        Ok(meta) if meta.is_file() && (1..u64::MAX).contains(&revision) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        _ => return Err("Invalid checkpoint revision: restore the project revision file".into()),
    }
    Ok(revision)
}

/// A stale ordinary editor must not undo another owner's opt-in, even on a scene-only save.
fn ordinary_destination(dir: &Path) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Capabilities {
        #[serde(default)]
        systems: StoredSystems,
        checkpoint: Option<serde::de::IgnoredAny>,
    }
    let path = project_file(dir);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(format!(
                "Cannot read {} ({e}): check the project folder",
                path.display()
            ));
        }
    };
    let saved = serde_json::from_slice::<Capabilities>(&bytes)
        .map_err(|e| format!("Cannot check project capabilities ({e}): restore the saved index"))?;
    if saved.checkpoint.is_some() || matches!(saved.systems, StoredSystems::WithCheckpoint { .. }) {
        return Err("Checkpoints enabled on disk: reopen the project before editing".into());
    }
    Ok(())
}

/// [`save_project`] for only the index (when `index`) and the scenes
/// `scene` picks: what an edit that touched one actor writes. Answers the
/// new revision, or `None` when there was nothing to write.
pub fn save_project_parts(
    project: &Project,
    dir: &Path,
    index: bool,
    scene: impl Fn(&Scene) -> bool,
) -> Result<Option<u64>, String> {
    project.check_systems()?;
    if let Some(graph) = &project.simulation {
        graph.validate()?;
    }
    let scenes: Vec<&Scene> = project.scenes.iter().filter(|s| scene(s)).collect();
    if !index && scenes.is_empty() {
        return Ok(None);
    }
    let room_revision = if project.checkpoint.is_some() {
        Some(room_destination(project, dir)?)
    } else {
        ordinary_destination(dir)?;
        None
    };
    std::fs::create_dir_all(assets_dir(dir)).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::create_dir_all(scenes_dir(dir)).map_err(|e| format!("{}: {e}", dir.display()))?;
    if room_revision.is_none() {
        crate::files::sweep_temp_files(dir);
        crate::files::sweep_temp_files(&scenes_dir(dir));
    }
    for scene in scenes {
        save_scene_file(dir, scene)?;
    }
    if index {
        // Renames move their file in commands::rename_scene. Leave staged imports alone.
        let path = project_file(dir);
        let json =
            serde_json::to_string_pretty(&project_to_file(project)).map_err(|e| e.to_string())?;
        crate::files::write_atomic(&path, json)?;
    }
    match room_revision {
        Some(revision) => crate::sync::advance_revision(dir, revision).map(Some),
        None => Ok(Some(crate::sync::bump_revision(dir))),
    }
}

/// Writes a project to an arbitrary path, for "Export".
pub fn export_project(project: &Project, path: &Path) -> Result<(), String> {
    struct Export<'a>(&'a Project);
    impl Serialize for Export<'_> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let stored = (self.0.simulation.is_some()
                || self.0.checkpoint.is_some()
                || self.0.celestial.is_some())
            .then(|| StoredSystems::for_project(self.0));
            self.0.serialize_as(serializer, true, true, stored.as_ref())
        }
    }
    if let Some(graph) = &project.simulation {
        graph.validate()?;
    }
    let json = serde_json::to_string_pretty(&Export(project)).map_err(|e| e.to_string())?;
    crate::files::write_atomic(path, json)
}

/// Moves a project folder so its name matches `name` again, returning where it
/// now is. A folder already named that - including this one - is left alone.
pub fn rename_project_dir(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let parent = dir.parent().ok_or("A project folder needs a parent")?;
    let wanted = folder_name(name);
    if dir
        .file_name()
        .is_some_and(|current| current == wanted.as_str())
    {
        return Ok(dir.to_path_buf());
    }
    let target = unused_project_dir(parent, &wanted);
    std::fs::rename(dir, &target)
        .map_err(|e| format!("{} -> {}: {e}", dir.display(), target.display()))?;
    Ok(target)
}

/// Deletes a project folder and everything in it. Refuses anything that isn't
/// one, so a mistyped path can't take a home directory with it.
pub fn delete_project_dir(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        return Ok(());
    }
    if !is_project_dir(dir) {
        return Err(format!(
            "{} isn't a Blockloom project folder, so it wasn't deleted",
            dir.display()
        ));
    }
    std::fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))
}

// ─── Import and export ─────────────────────────────────────────────────────

#[derive(Clone, Copy)]
struct ImportLimits {
    max_entries: usize,
    max_bytes: u64,
}

const DEFAULT_IMPORT_LIMITS: ImportLimits = ImportLimits {
    max_entries: 100_000,
    max_bytes: 16 * 1024 * 1024 * 1024,
};

/// Project paths that are machine-local or rebuildable, never copied on import
/// or into an export archive.
const IMPORT_EXCLUDED: [&str; 13] = [
    ".git",
    ".svn",
    ".blockloom/runtime",
    ".blockloom/build",
    ".blockloom/backups",
    ".blockloom/probes",
    ".blockloom/cooked",
    ".blockloom/ide",
    ".blockloom/lock.json",
    ".blockloom/revision.json",
    ".blockloom/hub.json",
    ".blockloom/focus.json",
    ".blockloom/layout.json",
];

fn is_import_excluded(relative: &str) -> bool {
    let relative = relative.trim_end_matches('/');
    if relative.is_empty() {
        return false;
    }
    let name = relative.rsplit('/').next().unwrap_or(relative);
    if name.ends_with(crate::files::TEMP_SUFFIX) || name.ends_with(".blockloom-bak") {
        return true;
    }
    IMPORT_EXCLUDED.iter().any(|excluded| {
        relative == *excluded
            || relative
                .strip_prefix(excluded)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

struct StagingGuard {
    path: PathBuf,
    keep: bool,
}

impl StagingGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, keep: false }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn disarm(&mut self) {
        self.keep = true;
    }
}

impl Drop for StagingGuard {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

fn import_staging_dir(parent: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let path = parent.join(format!(
        ".blockloom-import-{}{}",
        new_id(),
        crate::files::TEMP_SUFFIX
    ));
    std::fs::create_dir(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

fn unsupported_import_source(source: &Path) -> String {
    format!(
        "Can't import {}: choose a project folder, .zip archive, or .blockloom export",
        source.display()
    )
}

fn unsafe_zip_path(name: &str) -> String {
    format!(
        "Archive entry \"{name}\" points outside the project folder: zip the project folder again without absolute paths, .., or backslashes"
    )
}

fn zip_entry_parts(name: &str) -> Result<Vec<String>, String> {
    if name.is_empty()
        || name.contains('\0')
        || name.contains('\\')
        || name.starts_with('/')
        || name
            .as_bytes()
            .get(..2)
            .is_some_and(|head| head[0].is_ascii_alphabetic() && head[1] == b':')
    {
        return Err(unsafe_zip_path(name));
    }
    let trimmed = name.trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(unsafe_zip_path(name));
    }
    let mut parts = Vec::new();
    for part in trimmed.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(unsafe_zip_path(name));
        }
        parts.push(part.to_string());
    }
    Ok(parts)
}

fn is_mac_junk(parts: &[String]) -> bool {
    parts.first().is_some_and(|part| part == "__MACOSX")
        || parts.last().is_some_and(|part| part == ".DS_Store")
}

fn copy_project_tree(
    source: &Path,
    destination: &Path,
    limits: &ImportLimits,
) -> Result<(), String> {
    fn walk(
        root: &Path,
        dir: &Path,
        destination: &Path,
        relative: &str,
        limits: &ImportLimits,
        entries: &mut usize,
        bytes: &mut u64,
    ) -> Result<(), String> {
        let mut items: Vec<_> = std::fs::read_dir(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        items.sort_by_key(|entry| entry.file_name());
        for item in items {
            let parent_relative = relative;
            let file_name = item.file_name();
            let name = file_name.to_string_lossy().into_owned();
            let relative = if parent_relative.is_empty() {
                name
            } else {
                format!("{parent_relative}/{name}")
            };
            if is_import_excluded(&relative) {
                continue;
            }
            let path = item.path();
            let meta =
                std::fs::symlink_metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "{} contains a symbolic link ({relative}): remove it before importing",
                    root.display()
                ));
            }
            if !meta.is_file() && !meta.is_dir() {
                return Err(format!(
                    "{} contains a special file ({relative}): remove it before importing",
                    root.display()
                ));
            }
            *entries += 1;
            if *entries > limits.max_entries {
                return Err(format!(
                    "{} has too many files to import: remove build output or backups and try again",
                    root.display()
                ));
            }
            let target = if parent_relative.is_empty() {
                destination.join(&file_name)
            } else {
                destination.join(parent_relative).join(&file_name)
            };
            if meta.is_dir() {
                std::fs::create_dir_all(&target)
                    .map_err(|e| format!("{}: {e}", target.display()))?;
                walk(root, &path, destination, &relative, limits, entries, bytes)?;
            } else {
                *bytes = bytes.saturating_add(meta.len());
                if *bytes > limits.max_bytes {
                    return Err(format!(
                        "{} has too much data to import: remove large unrelated files and try again",
                        root.display()
                    ));
                }
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("{}: {e}", parent.display()))?;
                }
                std::fs::copy(&path, &target).map_err(|e| format!("{}: {e}", path.display()))?;
            }
        }
        Ok(())
    }
    let mut entries = 0;
    let mut bytes = 0;
    walk(
        source,
        source,
        destination,
        "",
        limits,
        &mut entries,
        &mut bytes,
    )
}

fn finalize_import(staging: &Path, parent: &Path) -> Result<(Project, PathBuf), String> {
    let mut project = read_project_dir(staging)?;
    // Fresh id so importing the same game twice keeps two separate projects.
    project.id = new_id();
    // Old folders kept scenes inside the project file; give them asset files
    // before the index starts pointing at them.
    for scene in &project.scenes {
        let path = staging.join(scene.asset_path());
        if !path.is_file() {
            save_scene_file(staging, scene)?;
        }
    }
    // Only the index changes; scene files, assets and plugin files stay as copied.
    let index = serde_json::to_string_pretty(&project_to_file(&project))
        .map_err(|e| format!("{}: {e}", project_file(staging).display()))?;
    crate::files::write_atomic(&project_file(staging), index)?;
    if project.checkpoint.is_some() {
        // The source's owner lock and revision never travel with a project.
        crate::sync::advance_revision(staging, 0)?;
    }
    let final_dir = unused_project_dir(parent, &project.name);
    std::fs::rename(staging, &final_dir)
        .map_err(|e| format!("{} -> {}: {e}", staging.display(), final_dir.display()))?;
    Ok((project, final_dir))
}

fn import_folder_project(
    source: &Path,
    parent: &Path,
    limits: &ImportLimits,
) -> Result<(Project, PathBuf), String> {
    if !is_project_dir(source) {
        let built =
            source.join("game.pack").is_file() || source.join("game").join("game.pack").is_file();
        return Err(if built {
            format!(
                "{} is a built game, not an editable Blockloom project: choose the project folder or its .zip export",
                source.display()
            )
        } else {
            format!(
                "{} isn't a Blockloom project folder: choose the folder that holds project.blockloom at its root",
                source.display()
            )
        });
    }
    // Check the folder really parses before copying it anywhere.
    read_project_dir(source)?;
    let staging = import_staging_dir(parent)?;
    let mut guard = StagingGuard::new(staging);
    copy_project_tree(source, guard.path(), limits)?;
    let result = finalize_import(guard.path(), parent);
    if result.is_ok() {
        guard.disarm();
    }
    result
}

struct ZipPlan {
    index: usize,
    parts: Vec<String>,
    dir: bool,
}

fn import_zip_project(
    source: &Path,
    parent: &Path,
    limits: &ImportLimits,
) -> Result<(Project, PathBuf), String> {
    let file = std::fs::File::open(source).map_err(|e| format!("{}: {e}", source.display()))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| {
        format!(
            "{} isn't a readable .zip archive ({e}): choose a project folder, .zip archive, or .blockloom export",
            source.display()
        )
    })?;
    if archive.len() > limits.max_entries {
        return Err(format!(
            "{} has too many files to import: zip the project folder without build output or backups",
            source.display()
        ));
    }
    let mut total_declared = 0u64;
    let mut plans = Vec::new();
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|e| format!("{}: {e}", source.display()))?;
        let name = entry
            .name()
            .map_err(|e| format!("Invalid archive path ({e}): zip the project folder again"))?;
        let parts = zip_entry_parts(&name)?;
        if entry.encrypted() {
            return Err(format!(
                "Archive entry \"{name}\" is encrypted: zip the project folder without a password"
            ));
        }
        if entry.is_symlink() {
            return Err(format!(
                "Archive entry \"{name}\" is a symlink: zip the project folder without links"
            ));
        }
        if let Some(mode) = entry.unix_mode() {
            let kind = mode & 0o170000;
            if kind != 0 && kind != 0o100000 && kind != 0o040000 {
                return Err(format!(
                    "Archive entry \"{name}\" isn't a regular file or folder: remove it and zip the project folder again"
                ));
            }
        }
        let dir = entry.is_dir() || name.ends_with('/');
        if !dir {
            total_declared = total_declared.saturating_add(entry.size());
            if total_declared > limits.max_bytes {
                return Err(format!(
                    "{} unpacks to too much data: zip the project folder without build output or large unrelated files",
                    source.display()
                ));
            }
        }
        if is_mac_junk(&parts) {
            continue;
        }
        plans.push(ZipPlan { index, parts, dir });
    }
    let strip = if plans
        .iter()
        .any(|plan| !plan.dir && plan.parts.len() == 1 && plan.parts[0] == PROJECT_FILE)
    {
        None
    } else {
        let mut candidates: Vec<String> = plans
            .iter()
            .filter(|plan| !plan.dir && plan.parts.len() == 2 && plan.parts[1] == PROJECT_FILE)
            .map(|plan| plan.parts[0].clone())
            .collect();
        candidates.sort();
        candidates.dedup();
        if candidates.len() > 1 {
            return Err(
                "That archive contains more than one Blockloom project: zip a single project folder so project.blockloom sits at its top."
                    .into(),
            );
        }
        match candidates.pop() {
            Some(folder) => {
                if plans.iter().any(|plan| plan.parts.first() != Some(&folder)) {
                    return Err(
                        "That .zip archive has files outside the project folder: zip the project folder itself so project.blockloom sits at its top."
                            .into(),
                    );
                }
                Some(folder)
            }
            None => {
                let built = plans.iter().any(|plan| {
                    !plan.dir && plan.parts.last().is_some_and(|part| part == "game.pack")
                });
                return Err(if built {
                    "That archive is a built game, not an editable Blockloom project: choose the project folder or its .zip export."
                        .into()
                } else {
                    "That archive doesn't contain a Blockloom project: zip the project folder that holds project.blockloom at its top, or export a .blockloom file."
                        .into()
                });
            }
        }
    };

    let staging = import_staging_dir(parent)?;
    let mut guard = StagingGuard::new(staging);
    let mut written_total = 0u64;
    for plan in plans {
        let relative_parts: &[String] = match &strip {
            Some(folder) => {
                if plan.parts.len() == 1 && plan.parts[0] == *folder {
                    continue;
                }
                &plan.parts[1..]
            }
            None => &plan.parts,
        };
        let relative = relative_parts.join("/");
        if is_import_excluded(&relative) {
            continue;
        }
        let mut entry = archive
            .by_index(plan.index)
            .map_err(|e| format!("{}: {e}", source.display()))?;
        let target = guard.path().join(&relative);
        if plan.dir {
            std::fs::create_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))?;
            continue;
        }
        if let Some(parent_dir) = target.parent() {
            std::fs::create_dir_all(parent_dir)
                .map_err(|e| format!("{}: {e}", parent_dir.display()))?;
        }
        let mut out =
            std::fs::File::create(&target).map_err(|e| format!("{}: {e}", target.display()))?;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = std::io::Read::read(&mut entry, &mut buffer)
                .map_err(|e| format!("{}: {e}", source.display()))?;
            if read == 0 {
                break;
            }
            written_total = written_total.saturating_add(read as u64);
            if written_total > limits.max_bytes {
                return Err(format!(
                    "{} unpacks to too much data: zip the project folder without build output or large unrelated files",
                    source.display()
                ));
            }
            std::io::Write::write_all(&mut out, &buffer[..read])
                .map_err(|e| format!("{}: {e}", target.display()))?;
        }
    }
    let result = finalize_import(guard.path(), parent);
    if result.is_ok() {
        guard.disarm();
    }
    result
}

/// Imports a game into a new folder under `parent`, leaving the source alone.
/// Accepts a project folder (one holding `project.blockloom`), a `.zip` of one,
/// or a `.blockloom` export. Folder and zip imports keep assets, scenes and
/// plugin files, skip transient runtime state, and get a fresh project id.
pub fn import_project_to(source: &Path, parent: &Path) -> Result<(Project, PathBuf), String> {
    let meta = std::fs::metadata(source).map_err(|e| {
        format!(
            "{}: {e}: choose a project folder, .zip archive, or .blockloom export",
            source.display()
        )
    })?;
    if meta.is_dir() {
        return import_folder_project(source, parent, &DEFAULT_IMPORT_LIMITS);
    }
    if !meta.is_file() {
        return Err(unsupported_import_source(source));
    }
    let extension = source
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if extension == PROJECT_EXTENSION {
        let mut project = read_project(source)?;
        project.id = new_id();
        let dir = create_project(&project, parent)?;
        return Ok((project, dir));
    }
    if extension == "zip" {
        return import_zip_project(source, parent, &DEFAULT_IMPORT_LIMITS);
    }
    Err(unsupported_import_source(source))
}

fn collect_export_files(
    root: &Path,
    dir: &Path,
    relative: &str,
    out: &mut Vec<String>,
) -> Result<(), String> {
    let mut items: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    items.sort_by_key(|entry| entry.file_name());
    for item in items {
        let name = item.file_name();
        let name = name.to_str().ok_or_else(|| {
            format!(
                "{} has a file name that isn't valid UTF-8: rename it before exporting",
                item.path().display()
            )
        })?;
        let relative = if relative.is_empty() {
            name.to_string()
        } else {
            format!("{relative}/{name}")
        };
        if is_import_excluded(&relative) || relative == REFERENCES_DIR {
            continue;
        }
        let path = item.path();
        let meta =
            std::fs::symlink_metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "{} contains a symbolic link ({relative}): remove it before exporting",
                root.display()
            ));
        }
        if meta.is_dir() {
            collect_export_files(root, &path, &relative, out)?;
        } else if meta.is_file() {
            out.push(relative);
        } else {
            return Err(format!(
                "{} contains a special file ({relative}): remove it before exporting",
                root.display()
            ));
        }
    }
    Ok(())
}

/// Packs a project folder into a `.zip` archive with `project.blockloom` at
/// its root, keeping assets, scenes and plugin files and skipping transient
/// runtime state and what is kept for reference.
pub fn export_project_zip(dir: &Path, destination: &Path) -> Result<(), String> {
    if !is_project_dir(dir) {
        return Err(format!(
            "{} isn't a Blockloom project folder: open a project before exporting",
            dir.display()
        ));
    }
    let mut files = Vec::new();
    collect_export_files(dir, dir, "", &mut files)?;
    if let Some(parent) = destination.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let file_name = destination
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export.zip".to_string());
    let temp = destination.with_file_name(format!(
        ".{file_name}.{}{}",
        new_id(),
        crate::files::TEMP_SUFFIX
    ));
    let write = || -> Result<(), String> {
        let file = std::fs::File::create(&temp).map_err(|e| format!("{}: {e}", temp.display()))?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for relative in &files {
            zip.start_file(relative.as_str(), options)
                .map_err(|e| format!("{}: {e}", destination.display()))?;
            let bytes = std::fs::read(dir.join(relative))
                .map_err(|e| format!("{}: {e}", dir.join(relative).display()))?;
            std::io::Write::write_all(&mut zip, &bytes)
                .map_err(|e| format!("{}: {e}", destination.display()))?;
        }
        zip.finish()
            .map_err(|e| format!("{}: {e}", destination.display()))?;
        if destination.exists() {
            std::fs::remove_file(destination)
                .map_err(|e| format!("{}: {e}", destination.display()))?;
        }
        std::fs::rename(&temp, destination)
            .map_err(|e| format!("{} -> {}: {e}", temp.display(), destination.display()))
    };
    let result = write();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::Instruction;

    /// An empty directory of its own, removed when the test ends.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("blockloom-{}", new_id()));
            std::fs::create_dir_all(&path).expect("a temp dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn checkpoint_room_survives_folder_export_and_wire() {
        use crate::checkpoint_room::{Scenario, Spec};

        // The previous map reader only understands a guarded simulation.
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct LegacyGraph {
            #[serde(rename = "scripts")]
            _scripts: Vec<crate::systems::GameSystem>,
            #[serde(rename = "simulation")]
            _simulation: crate::simulation::Graph,
        }

        let tmp = TempDir::new();
        let path = tmp.0.join("Supply.blockloom");
        let plain = serde_json::to_value(Project::starter("Ordinary", Mode::TwoD)).unwrap();
        assert!(plain.get("checkpoint").is_none() && plain.get("systems").is_none());
        let project = crate::checkpoint_room::create(
            "Supply",
            Spec {
                scenario: Scenario::Supply,
                archive: true,
                import: true,
                travel: false,
                export_archive: false,
            },
        )
        .unwrap();
        save_project(&project, &tmp.0).unwrap();
        export_project(&project, &path).unwrap();
        let wire = crate::wire::to_wire(&project).unwrap();
        let decoded = crate::wire::from_wire::<Project>(wire.clone()).unwrap();
        for value in [
            serde_json::from_slice(&std::fs::read(project_file(&tmp.0)).unwrap()).unwrap(),
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap(),
            wire,
        ] {
            let systems = &value["systems"];
            assert_eq!(systems["checkpoint"], serde_json::json!(project.checkpoint));
            assert!(value.get("checkpoint").is_none());
            assert!(
                serde_json::from_value::<Vec<crate::systems::GameSystem>>(systems.clone()).is_err()
            );
            assert!(serde_json::from_value::<LegacyGraph>(systems.clone()).is_err());
            assert!(systems.get("simulation").is_none());
        }
        let visible = crate::wire::to_wire(&FrontendView {
            project: &project,
            actors: false,
        })
        .unwrap();
        assert_eq!(visible["checkpoint"], serde_json::json!(project.checkpoint));
        let restored: Project =
            serde_json::from_value(serde_json::to_value(&project).unwrap()).unwrap();
        for opened in [
            decoded,
            restored,
            read_project_dir(&tmp.0).unwrap(),
            read_project(&path).unwrap(),
        ] {
            crate::checkpoint_room::validate(&opened).unwrap();
            assert_eq!(opened.checkpoint, project.checkpoint);
            assert_eq!(opened.id, project.id);
            assert_eq!(opened.active_scene, project.active_scene);
        }
    }

    #[test]
    fn checkpoint_scene_opt_in_requires_exact_ordinary_files_and_keeps_the_scene() {
        use crate::checkpoint_room::{Scenario, Spec};
        use crate::sync::{read_revision, revision_path};
        use std::fs;

        let tmp = TempDir::new();
        let mut ordinary = Project::starter("Harbour", Mode::TwoD);
        let dir = create_project(&ordinary, &tmp.0).unwrap();
        let initial = read_revision(&dir);
        assert!(enable_checkpoint_scene(&ordinary, &dir, initial, || Ok(())).is_err());
        assert_eq!(read_project_dir(&dir).unwrap(), ordinary);
        assert_eq!(read_revision(&dir), initial);

        ordinary.actors = vec![Actor::blank("Mast", Mode::TwoD)];
        let revision = save_project(&ordinary, &dir).unwrap();
        let index = project_file(&dir);
        let scene = dir.join(&ordinary.scenes[0].path);
        let counter = revision_path(&dir);
        let original_scene = fs::read(&scene).unwrap();
        let original_index = fs::read(&index).unwrap();
        let enable = || enable_checkpoint_scene(&ordinary, &dir, revision, || Ok(()));
        assert!(enable_checkpoint_scene(&ordinary, &dir, initial, || Ok(())).is_err());
        assert!(
            enable_checkpoint_scene(&ordinary, &dir, revision, || Err("lost lock".into())).is_err()
        );
        let mut stale = ordinary.clone();
        stale.actors[0].name = "Unsaved".into();
        assert!(enable_checkpoint_scene(&stale, &dir, revision, || Ok(())).is_err());
        assert_eq!(fs::read(&index).unwrap(), original_index);
        assert_eq!(fs::read(&scene).unwrap(), original_scene);
        assert_eq!(read_revision(&dir), revision);

        for path in [&index, &scene, &counter] {
            let original = fs::read_to_string(path).unwrap();
            for bad in [
                "{".into(),
                original.replacen('{', r#"{"unknown":true,"#, 1),
                original.replacen('{', r#"{"unknown":true,"unknown":false,"#, 1),
            ] {
                fs::write(path, &bad).unwrap();
                assert!(enable().is_err());
                assert_eq!(fs::read_to_string(path).unwrap(), bad);
                fs::write(path, &original).unwrap();
            }
            assert_eq!(read_revision(&dir), revision);
        }
        let duplicate = format!(r#"{{"revision":{revision},"revision":{revision}}}"#);
        let original = fs::read(&counter).unwrap();
        fs::write(&counter, &duplicate).unwrap();
        assert!(enable().is_err());
        assert_eq!(fs::read_to_string(&counter).unwrap(), duplicate);
        fs::write(&counter, original).unwrap();
        #[cfg(unix)]
        {
            let linked = tmp.0.join("linked.blockscene");
            fs::rename(&scene, &linked).unwrap();
            std::os::unix::fs::symlink(&linked, &scene).unwrap();
            assert!(enable().is_err());
            assert!(scene.is_symlink());
            fs::remove_file(&scene).unwrap();
            fs::rename(linked, &scene).unwrap();
        }
        let mut expected = ordinary.clone();
        expected.checkpoint = Some(Spec {
            scenario: Scenario::Scene,
            archive: true,
            import: true,
            ..Default::default()
        });
        assert!(save_project(&expected, &dir).is_err());
        // Simulate interruption after the revision write but before index replacement.
        let fenced = crate::sync::advance_revision(&dir, revision).unwrap();
        assert!(enable().is_err());
        let reopened = read_project_dir(&dir).unwrap();
        assert_eq!(reopened, ordinary);
        let (changed, current) =
            enable_checkpoint_scene(&reopened, &dir, fenced, || Ok(())).unwrap();
        assert_eq!(current, fenced + 1);
        assert_eq!(changed, expected);
        assert_eq!(read_project_dir(&dir).unwrap(), expected);
        assert_eq!(fs::read(&scene).unwrap(), original_scene);
        assert!(enable_checkpoint_scene(&ordinary, &dir, current, || Ok(())).is_err());
        assert!(save_project(&stale, &dir).is_err());
        assert!(save_project_parts(&stale, &dir, false, |_| true).is_err());
        assert_eq!(read_project_dir(&dir).unwrap(), expected);
        assert_eq!(read_revision(&dir), current);
    }

    #[test]
    fn checkpoint_room_key_edits_survive_save_and_source_import() {
        use crate::checkpoint_room::{bindings, create};
        let tmp = TempDir::new();
        let mut project = create("Controls", Default::default()).unwrap();
        let dir = create_project(&project, &tmp.0).unwrap();
        let revision = crate::sync::read_revision(&dir);
        assert_eq!(
            save_project_parts(&project, &dir, false, |_| false).unwrap(),
            None
        );
        assert_eq!(crate::sync::read_revision(&dir), revision);
        let strand = std::sync::Arc::make_mut(&mut project.actors[0].graph.strands[0]);
        strand.instructions.iter_mut().next().unwrap().kind =
            InstructionKind::WhenKeyPressed { key: "r".into() };
        save_project_parts(&project, &dir, false, |_| true).unwrap();
        let edited = read_project_dir(&dir).unwrap();
        assert_eq!(edited, project);
        assert_eq!(bindings(&edited).unwrap()["r"].command(), Some("save"));
        save_project(&edited, &dir).unwrap();
        let wire = crate::wire::to_wire(&edited).unwrap();
        assert_eq!(crate::wire::from_wire::<Project>(wire).unwrap(), edited);

        let archive = tmp.0.join("source.zip");
        export_project_zip(&dir, &archive).unwrap();
        let full = tmp.0.join("source.blockloom");
        export_project(&edited, &full).unwrap();
        for source in [dir, archive, full] {
            let (copy, imported) = import_project_to(&source, &tmp.0.join("imports")).unwrap();
            assert_ne!(copy.id, project.id);
            assert_eq!(crate::sync::read_revision(&imported), 1);
            assert_eq!(read_project_dir(&imported).unwrap(), copy);
            assert_eq!(bindings(&copy).unwrap(), bindings(&edited).unwrap());
        }
    }

    #[test]
    fn checkpoint_room_refuses_unknown_and_ambiguous_scenes_before_writes() {
        use serde_json::{Value, json};
        let tmp = TempDir::new();
        let project = crate::checkpoint_room::create("Bridge", Default::default()).unwrap();
        let dir = create_project(&project, &tmp.0).unwrap();
        let path = dir.join(project.scenes[0].asset_path());
        let index = project_file(&dir);
        let original = std::fs::read(&index).unwrap();
        let scene = std::fs::read(&path).unwrap();
        let revision = crate::sync::read_revision(&dir);
        let invalid = |target: &Path, bytes: &[u8]| {
            std::fs::write(target, bytes).unwrap();
            assert!(read_project_dir(&dir).is_err());
            assert!(save_project(&project, &dir).is_err());
            assert_eq!(std::fs::read(target).unwrap(), bytes);
            assert_eq!(crate::sync::read_revision(&dir), revision);
            std::fs::write(&index, &original).unwrap();
            std::fs::write(&path, &scene).unwrap();
        };
        let base: Value = serde_json::from_slice(&scene).unwrap();
        for key in ["format", "components", "actors"] {
            let mut bad = base.clone();
            bad.as_object_mut().unwrap().remove(key);
            invalid(&path, &serde_json::to_vec(&bad).unwrap());
        }
        for (key, value) in [
            ("format", json!(SCENE_FORMAT + 1)),
            ("future", json!({"pending":true})),
            ("world", json!(project.world)),
        ] {
            let mut bad = base.clone();
            bad[key] = value;
            invalid(&path, &serde_json::to_vec(&bad).unwrap());
        }
        let mut duplicate = base.clone();
        duplicate["components"]
            .as_array_mut()
            .unwrap()
            .push(base["components"][0].clone());
        invalid(&path, &serde_json::to_vec(&duplicate).unwrap());
        let mut bad = base;
        bad["actors"][0]["unknown_provider"] = json!(true);
        invalid(&path, &serde_json::to_vec(&bad).unwrap());
        for (key, value) in [
            ("mode", json!(Mode::ThreeD)),
            ("path", json!("assets/../unrelated.blockscene")),
            ("future", json!(true)),
        ] {
            let mut bad: Value = serde_json::from_slice(&original).unwrap();
            bad["scenes"][0][key] = value;
            invalid(&index, &serde_json::to_vec(&bad).unwrap());
        }
        let mut full = serde_json::to_value(&project).unwrap();
        full["scenes"][0]["actors"][0]["unknown_provider"] = json!(true);
        invalid(&index, &serde_json::to_vec(&full).unwrap());
        let mut other = project.clone();
        other.actors[0].graph.strands.clear();
        invalid(&index, &serde_json::to_vec(&other).unwrap());
        let mut stale = serde_json::to_value(&project).unwrap();
        stale["actors"] = json!([]);
        assert!(serde_json::from_value::<Project>(stale).is_err());
        assert_eq!(read_project_dir(&dir).unwrap(), project);
    }

    #[cfg(unix)]
    #[test]
    fn checkpoint_room_never_follows_a_linked_scene_or_replaces_a_broken_revision() {
        let tmp = TempDir::new();
        let project = crate::checkpoint_room::create("Bridge", Default::default()).unwrap();
        let dir = create_project(&project, &tmp.0).unwrap();
        let path = dir.join(project.scenes[0].asset_path());
        let other = tmp.0.join("other.blockscene");
        std::fs::rename(&path, &other).unwrap();
        std::os::unix::fs::symlink(&other, &path).unwrap();
        assert!(read_project_dir(&dir).is_err());
        assert!(save_project(&project, &dir).is_err());
        assert!(path.is_symlink());
        std::fs::remove_file(&path).unwrap();
        std::fs::rename(&other, &path).unwrap();
        let revision = crate::sync::revision_path(&dir);
        std::fs::write(&revision, b"broken").unwrap();
        assert!(save_project(&project, &dir).is_err());
        assert_eq!(std::fs::read(&revision).unwrap(), b"broken");
    }

    #[test]
    fn checkpoint_room_refuses_bad_guards_without_rewriting_files() {
        use serde_json::json;
        let tmp = TempDir::new();
        let mut project = crate::checkpoint_room::create("Bridge", Default::default()).unwrap();
        save_project(&project, &tmp.0).unwrap();
        let path = project_file(&tmp.0);
        let original = std::fs::read(&path).unwrap();
        let asset = tmp.0.join(project.scenes[0].asset_path());
        let mut scene = project.scenes[0].to_file();
        let scene_id = std::mem::replace(&mut scene.id, new_id());
        std::fs::write(&asset, serde_json::to_vec(&scene).unwrap()).unwrap();
        assert!(read_project_dir(&tmp.0).is_err());
        scene.id = scene_id;
        scene.actors[0].components.set_parent("missing");
        std::fs::write(&asset, serde_json::to_vec(&scene).unwrap()).unwrap();
        let invalid = read_project_dir(&tmp.0).unwrap();
        assert_eq!(invalid.actors[0].parent(), Some("missing"));
        assert!(crate::checkpoint_room::validate(&invalid).is_err());
        save_project(&project, &tmp.0).unwrap();
        project.simulation = Some(crate::simulation::Graph::preset(
            crate::simulation::Preset::Ink,
        ));
        assert!(save_project(&project, &tmp.0).is_err());
        assert!(serde_json::to_string(&project).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        project.simulation = None;
        for mut value in [
            serde_json::from_slice(&original).unwrap(),
            serde_json::to_value(&project).unwrap(),
        ] {
            let valid = value.clone();
            let mut unguarded = valid.clone();
            unguarded["checkpoint"] = valid["systems"]["checkpoint"].clone();
            unguarded["systems"] = json!([]);
            let text = valid.to_string();
            for invalid in [
                unguarded.to_string(),
                text.replacen(r#""archive":false"#, r#""archive":false,"archive":true"#, 1),
                format!(r#"{},"systems":[]}}"#, &text[..text.len() - 1]),
            ] {
                std::fs::write(&path, &invalid).unwrap();
                assert!(read_project_dir(&tmp.0).is_err());
                assert_eq!(std::fs::read_to_string(&path).unwrap(), invalid);
            }
            for (pointer, replacement) in [
                ("/systems/checkpoint", json!(null)),
                (
                    "/systems/checkpoint",
                    json!(["Bridge", true, true, true, true]),
                ),
                ("/systems/checkpoint/archive", json!("true")),
                ("/systems/checkpoint/scenario", json!("Unknown")),
                ("/active_scene", json!("stale")),
                ("/default_scene", json!("stale")),
                ("/id", json!("")),
            ] {
                *value.pointer_mut(pointer).unwrap() = replacement;
                let bytes = serde_json::to_vec(&value).unwrap();
                std::fs::write(&path, &bytes).unwrap();
                assert!(read_project_dir(&tmp.0).is_err(), "{pointer}");
                assert_eq!(std::fs::read(&path).unwrap(), bytes);
                value = valid.clone();
            }
            value["systems"]["checkpoint"]["future"] = json!(true);
            assert!(serde_json::from_value::<StoredSystems>(value["systems"].clone()).is_err());
            value = valid.clone();
            value["systems"]["simulation"] = json!(null);
            assert!(serde_json::from_value::<StoredSystems>(value["systems"].clone()).is_err());
            value = valid;
            value["systems"]["checkpoint"]
                .as_object_mut()
                .unwrap()
                .remove("travel");
            assert!(serde_json::from_value::<StoredSystems>(value["systems"].clone()).is_err());
        }
    }

    #[test]
    fn another_scenes_input_actions_join_the_defaults() {
        use crate::input::{InputAction, InputConfig};
        let action = |name: &str| -> InputAction {
            serde_json::from_value(serde_json::json!({ "name": name })).unwrap()
        };
        let mut project = Project::starter("Two", Mode::TwoD);
        let second = project.add_scene("Two", None);
        project.default_scene = project.scenes[0].id.clone();
        project.scenes[0].world.legacy_input = Some(InputConfig {
            actions: vec![action("Forward")],
            ..Default::default()
        });
        project.scene_mut(&second).unwrap().world.legacy_input = Some(InputConfig {
            actions: vec![action("Forward"), action("Jump")],
            ..Default::default()
        });
        project.adopt_scene_settings(false);
        let names: Vec<&str> = project
            .settings
            .input
            .actions
            .iter()
            .map(|a| a.name.as_str())
            .collect();
        assert_eq!(names, ["Forward", "Jump"]);
        assert!(
            project
                .scenes
                .iter()
                .all(|s| s.world.legacy_input.is_none())
        );
    }

    #[test]
    fn scene_held_game_settings_move_to_the_project() {
        let tmp = TempDir::new();
        let project = Project::starter("Old", Mode::TwoD);
        let dir = create_project(&project, &tmp.0).unwrap();
        // Rewrite it the way an older editor saved it.
        let index_path = project_file(&dir);
        let mut index: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&index_path).unwrap()).unwrap();
        index.as_object_mut().unwrap().remove("settings");
        std::fs::write(&index_path, index.to_string()).unwrap();
        let scene_path = dir.join(index["scenes"][0]["path"].as_str().unwrap());
        let mut scene: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&scene_path).unwrap()).unwrap();
        let components = scene["components"].as_array_mut().unwrap();
        components.push(serde_json::json!({"component": "Sound", "mixer": {"master_volume": 0.25, "music_volume": 1.0, "sfx_volume": 1.0}}));
        components.push(serde_json::json!({"component": "Input", "config": {"actions": [{"name": "Fire", "bindings": []}]}}));
        std::fs::write(&scene_path, scene.to_string()).unwrap();

        let loaded = read_project_dir(&dir).unwrap();
        assert_eq!(loaded.settings.sound.master_volume, 0.25);
        assert!(loaded.settings.input.find("Fire").is_some());
        save_project(&loaded, &dir).unwrap();
        let scene = std::fs::read_to_string(&scene_path).unwrap();
        assert!(
            !scene.contains("\"Sound\"") && !scene.contains("\"Fire\""),
            "{scene}"
        );
        let again = read_project_dir(&dir).unwrap();
        assert_eq!(again.settings, loaded.settings);
    }

    #[test]
    fn plugin_records_of_a_missing_plugin_survive_open_and_save() {
        let temp = TempDir::new();
        let mut project = Project::starter("Plugged", Mode::TwoD);
        let ball = Visual::Circle {
            color: "#ffffff".into(),
            radius: 10.0,
        };
        let id = project.add_actor(Actor::new("Ball", ball));
        let payload = serde_json::json!({"hp": 7, "future_field": [1, 2]});
        project
            .actor_mut(&id)
            .unwrap()
            .components
            .insert(ActorComponent::Plugin {
                record: PluginRecord::new("com.example.gone", "Health", 3, payload.clone()),
            });
        project.set_plugin_resource(PluginRecord::new(
            "com.example.gone",
            "Rules",
            1,
            serde_json::json!({"x": "y"}),
        ));
        let dir = create_project(&project, &temp.0).unwrap();
        let first = read_project_dir(&dir).unwrap();
        save_project(&first, &dir).unwrap();
        let second = read_project_dir(&dir).unwrap();
        let record = second
            .actor(&id)
            .unwrap()
            .components
            .plugin_record("com.example.gone/Health")
            .unwrap();
        assert_eq!((record.schema_version, &record.payload), (3, &payload));
        assert_eq!(second.plugin_resources.len(), 1);
        assert_eq!(second.plugin_ids().len(), 1);
    }

    #[test]
    fn a_folder_name_holds_nothing_a_path_cant() {
        assert_eq!(folder_name("Pong"), "Pong");
        assert_eq!(folder_name("  Pong 2  "), "Pong 2");
        assert_eq!(folder_name("a/b:c*d?"), "a-b-c-d-");
        assert_eq!(folder_name(".hidden."), "hidden");
        assert_eq!(folder_name("   "), "Project");
        // Slashes become dashes, which is already a usable folder name.
        assert_eq!(folder_name("///"), "---");
    }

    #[test]
    fn a_second_project_of_the_same_name_gets_a_folder_of_its_own() {
        let temp = TempDir::new();
        let project = Project::starter("Pong", Mode::TwoD);

        let first = create_project(&project, &temp.0).unwrap();
        let second = create_project(&project, &temp.0).unwrap();

        assert_eq!(first.file_name().unwrap(), "Pong");
        assert_eq!(second.file_name().unwrap(), "Pong 2");
        // Both are projects, and both have somewhere to put assets.
        assert!(is_project_dir(&first) && is_project_dir(&second));
        assert!(assets_dir(&first).is_dir());
        assert_eq!(read_project_dir(&second).unwrap().name, "Pong");
    }

    #[test]
    fn saving_and_reading_a_folder_round_trips() {
        let temp = TempDir::new();
        let mut project = Project::starter("Pong", Mode::ThreeD);
        let dir = create_project(&project, &temp.0).unwrap();

        project.create_global("score").unwrap();
        save_project(&project, &dir).unwrap();

        assert_eq!(read_project_dir(&dir).unwrap(), project);
    }

    #[test]
    fn continuous_portal_schema_follows_the_last_portal_on_autosave_and_export() {
        use crate::tilemap::{ContinuousPortal, RoomSpec};
        for base in [0, crate::physics::SCHEMA_VERSION] {
            let temp = TempDir::new();
            let mut project = Project::starter("Menu", Mode::TwoD);
            if base != 0 {
                project.physics.stamp();
                project.physics.profile = crate::physics::CompatibilityProfile::Unity;
            }
            let menu = project.active_scene.clone();
            let scene = project.add_scene("Hall", Some(Mode::ThreeD));
            let mut room = RoomSpec {
                size: [4.; 2],
                depth: 4.,
                ..Default::default()
            };
            let mut target = Actor::blank("Exit", Mode::ThreeD);
            target.components.placement_mut().position[0] = 10.;
            target
                .components
                .insert(ActorComponent::Room { room: room.clone() });
            room.doorway_3d.to = project.add_actor(target);
            let mut source = Actor::blank("Entry", Mode::ThreeD);
            source.components.insert(ActorComponent::Room { room });
            let source = project.add_actor(source);
            project.set_active_scene(&menu).unwrap();
            let dir = create_project(&project, &temp.0).unwrap();
            let original = std::fs::read(project_file(&dir)).unwrap();
            let embedded = serde_json::to_string(&project).unwrap();
            assert!(!embedded.contains("portal_base_schema"));

            let edit = |before: &Project, continuous: Option<ContinuousPortal>, index| {
                let mut after = before.clone();
                let actor = after.scene_mut(&scene).unwrap().actor_mut(&source).unwrap();
                let Some(ActorComponent::Room { room }) = actor.components.get_mut("Room") else {
                    panic!("missing entry room");
                };
                room.doorway_3d.continuous = continuous;
                let change = crate::change::diff(before, &after);
                assert_eq!(change.touches_index(), index);
                let touched = change.touched_scenes().unwrap();
                save_project_parts(&after, &dir, change.touches_index(), |s| {
                    touched.contains(&s.id)
                })
                .unwrap();
                let loaded = read_project_dir(&dir).unwrap();
                assert_eq!(loaded, after);
                loaded
            };
            let enabled = edit(&project, Some(ContinuousPortal::default()), true);
            let turned = edit(
                &enabled,
                Some(ContinuousPortal {
                    rotation: [12., 17., -4.],
                    ..Default::default()
                }),
                false,
            );
            let export = temp.0.join("export.blockloom");
            export_project(&turned, &export).unwrap();
            assert_eq!(read_project(&export).unwrap(), turned);
            for file in [project_file(&dir), export] {
                let json: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
                assert_eq!(json["physics"]["schema_version"], 2);
                assert_eq!(json["physics"]["portal_base_schema"], base);
            }
            let restored = edit(&turned, None, true);
            assert_eq!(restored, project);
            assert_eq!(std::fs::read(project_file(&dir)).unwrap(), original);
            assert_eq!(serde_json::to_string(&restored).unwrap(), embedded);
        }
    }

    #[test]
    fn interrupted_continuous_portal_save_guards_only_the_original_index() {
        for stamped in [false, true] {
            let temp = TempDir::new();
            let mut project =
                crate::physics::sample::build("doorways", "Hall", Mode::ThreeD).unwrap();
            project.physics = Default::default();
            if stamped {
                project.physics.stamp();
            }
            let dir = create_project(&project, &temp.0).unwrap();
            let path = project_file(&dir);
            let read_index = || {
                serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap()
            };
            let mut expected = read_index();
            expected["physics"]["schema_version"] = 2.into();
            expected["physics"]["portal_base_schema"] = project.physics.schema_version.into();

            let hall = project
                .actors
                .iter_mut()
                .find(|a| a.name == "Hall")
                .unwrap();
            let Some(ActorComponent::Room { room }) = hall.components.get_mut("Room") else {
                panic!("missing hall");
            };
            room.doorway_3d.continuous = Some(Default::default());
            // Fail after saving the first scene, before the new references can be published.
            project.add_scene("Unwritten", None);
            let blocked = dir.join(project.active_scene().asset_path());
            std::fs::create_dir_all(blocked.join("block rename")).unwrap();
            assert!(save_project(&project, &dir).is_err());
            assert_eq!(read_index(), expected);
            let recovered = read_project_dir(&dir).unwrap();
            assert_eq!(recovered.scenes.len(), 1);
            assert!(crate::pack::has_continuous_portals(&recovered));
            assert_eq!(recovered.physics, project.physics);

            // Retrying an interrupted save leaves an existing guard alone.
            let guarded = serde_json::to_vec(&expected).unwrap();
            std::fs::write(&path, &guarded).unwrap();
            assert!(save_project(&project, &dir).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), guarded);
            std::fs::remove_dir_all(blocked).unwrap();
            save_project(&project, &dir).unwrap();
            assert_eq!(read_project_dir(&dir).unwrap().scenes.len(), 2);
        }
    }

    #[test]
    fn android_settings_survive_a_save_and_old_files_default() {
        let temp = TempDir::new();
        let mut project = Project::starter("Pond Game", Mode::TwoD);
        project.android = crate::android::AndroidSettings {
            application_id: "com.example.pond".to_string(),
            version_code: 7,
            version_name: "2.1".to_string(),
            orientation: crate::android::Orientation::Landscape,
            keep_screen_on: true,
            allow_backup: false,
            keystore: "/keys/release.keystore".to_string(),
            key_alias: "upload".to_string(),
            headset: true,
            room_surfaces: true,
        };
        let dir = create_project(&project, &temp.0).unwrap();
        save_project(&project, &dir).unwrap();
        assert_eq!(read_project_dir(&dir).unwrap(), project);

        // A file from before the settings existed reads as the defaults.
        let text = std::fs::read_to_string(project_file(&dir)).unwrap();
        let mut index: serde_json::Value = serde_json::from_str(&text).unwrap();
        index.as_object_mut().unwrap().remove("android");
        std::fs::write(project_file(&dir), serde_json::to_string(&index).unwrap()).unwrap();
        let loaded = read_project_dir(&dir).unwrap();
        assert_eq!(loaded.android, crate::android::AndroidSettings::default());
        assert_eq!(
            loaded.android.application_id_for(&loaded.name).unwrap(),
            "com.blockloom.game.pond_game"
        );

        // A file from before release signing reads empty key rows.
        let mut index: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(project_file(&dir)).unwrap()).unwrap();
        index.as_object_mut().unwrap().insert(
            "android".to_string(),
            serde_json::json!({"application_id": "", "version_code": 1, "version_name": "1.0.0"}),
        );
        std::fs::write(project_file(&dir), serde_json::to_string(&index).unwrap()).unwrap();
        let loaded = read_project_dir(&dir).unwrap();
        assert_eq!(loaded.android.keystore, "");
        assert_eq!(loaded.android.key_alias, "");
    }

    #[test]
    fn scenes_save_as_one_asset_each_plus_an_index() {
        let temp = TempDir::new();
        let mut project = Project::starter("Scenes", Mode::TwoD);
        project.add_scene("Level 2", None);
        let dir = create_project(&project, &temp.0).unwrap();

        // One file per scene, under assets/scenes.
        for scene in &project.scenes {
            let full = dir.join(scene.asset_path());
            assert!(full.is_file(), "{}", full.display());
            let file: SceneFile =
                serde_json::from_str(&std::fs::read_to_string(&full).unwrap()).unwrap();
            assert_eq!(file.id, scene.id);
            assert!(file.components.is_some());
            assert!(file.world.is_none());
        }
        // The project file is an index, not embedded scenes.
        let index: ProjectFile =
            serde_json::from_str(&std::fs::read_to_string(project_file(&dir)).unwrap()).unwrap();
        assert_eq!(index.scenes.len(), 2);
        assert!(index.scenes.iter().all(|s| !s.path.is_empty()));
        assert_eq!(read_project_dir(&dir).unwrap(), project);
    }

    #[test]
    fn an_old_folder_with_embedded_scenes_still_loads() {
        let temp = TempDir::new();
        let project = Project::starter("Old", Mode::TwoD);
        let dir = create_project(&project, &temp.0).unwrap();
        // Rewrite the index as a full embedded document, the pre-asset shape.
        let json = serde_json::to_string_pretty(&project).unwrap();
        std::fs::write(project_file(&dir), json).unwrap();

        let loaded = read_project_dir(&dir).unwrap();
        assert_eq!(loaded.scenes.len(), 1);
        assert_eq!(loaded.actors.len(), 2);
        // The next save splits it into assets.
        save_project(&loaded, &dir).unwrap();
        let index: ProjectFile =
            serde_json::from_str(&std::fs::read_to_string(project_file(&dir)).unwrap()).unwrap();
        assert_eq!(index.scenes.len(), 1);
        assert!(dir.join(&index.scenes[0].path).is_file());
    }

    #[test]
    fn a_scene_file_is_named_for_its_scene_and_renames_with_it() {
        let mut project = Project::starter("Scenes", Mode::TwoD);
        assert_eq!(
            project.active_scene().asset_path(),
            "assets/scenes/Scene 1.blockscene"
        );
        let id = project.add_scene("Level 2", None);
        assert_eq!(
            project.scene(&id).unwrap().asset_path(),
            "assets/scenes/Level 2.blockscene"
        );
        // Renaming the scene moves its file, keeping the folder.
        project.rename_scene(&id, "Boss").unwrap();
        assert_eq!(
            project.scene(&id).unwrap().asset_path(),
            "assets/scenes/Boss.blockscene"
        );
        // A tray rename is the same thing by stem.
        project.rename_scene_to_stem(&id, "Final Boss").unwrap();
        assert_eq!(project.scene(&id).unwrap().name, "Final Boss");
        assert_eq!(
            project.scene(&id).unwrap().asset_path(),
            "assets/scenes/Final Boss.blockscene"
        );
        // Slashes never reach the file.
        assert!(project.rename_scene(&id, "a/b").is_err());
    }

    #[test]
    fn any_blockscene_file_reads_as_a_scene_asset() {
        assert!(is_scene_asset("assets/scenes/Level 1.blockscene"));
        assert!(is_scene_asset("stages/Boss.BLOCKSCENE"));
        assert!(!is_scene_asset("assets/sprites/player.png"));
        assert!(!is_scene_asset("assets/scenes"));
        assert_eq!(
            scene_name_for_path("assets/scenes/Level 1.blockscene"),
            "Level 1"
        );
        assert_eq!(
            scene_path_for_name("Level 1"),
            "assets/scenes/Level 1.blockscene"
        );
    }

    #[test]
    fn the_default_scene_round_trips_and_boots() {
        let temp = TempDir::new();
        let mut project = Project::starter("Scenes", Mode::TwoD);
        let second = project.add_scene("Level 2", None);
        project.set_default_scene(&second).unwrap();
        assert_eq!(project.boot_scene_id(), second);
        let dir = create_project(&project, &temp.0).unwrap();
        let loaded = read_project_dir(&dir).unwrap();
        assert_eq!(loaded.default_scene, second);
        // The file the scene lives at is the filename, not the id.
        let index: ProjectFile =
            serde_json::from_str(&std::fs::read_to_string(project_file(&dir)).unwrap()).unwrap();
        let entry = index.scenes.iter().find(|s| s.id == second).unwrap();
        assert_eq!(entry.path, "assets/scenes/Level 2.blockscene");
    }

    #[test]
    fn persist_marks_its_actor_as_a_scene_survivor() {
        let mut project = Project::starter("Scenes", Mode::TwoD);
        let id = project.actors[0].id.clone();
        assert!(!project.actors[0].persists());
        project.actors[0].components.insert(ActorComponent::Persist);
        assert!(project.actors[0].persists());
        // It round-trips through the scene file like any other component.
        let temp = TempDir::new();
        let dir = create_project(&project, &temp.0).unwrap();
        let loaded = read_project_dir(&dir).unwrap();
        assert!(
            loaded
                .scene(&loaded.active_scene)
                .unwrap()
                .actor(&id)
                .unwrap()
                .persists()
        );
        // And detaching drops it again.
        let mut project = loaded;
        let scene_id = project.active_scene.clone();
        project
            .scene_mut(&scene_id)
            .unwrap()
            .actor_mut(&id)
            .unwrap()
            .components
            .remove("Persist");
        assert!(!project.active_scene().actor(&id).unwrap().persists());
    }

    #[test]
    fn visuals_convert_across_dimensions_for_carried_survivors() {
        use crate::scene::Visual;
        // 2D square becomes a 3D cuboid; 3D sphere becomes a 2D ball.
        let square = Visual::Rect {
            color: "#FFFFFF".to_string(),
            size: [60.0, 60.0],
        };
        let cuboid = visual_for_mode(&square, Mode::ThreeD);
        assert!(cuboid.is_3d());
        let ball = Visual::Sphere {
            color: "#FFFFFF".to_string(),
            radius: 0.5,
        };
        let circle = visual_for_mode(&ball, Mode::TwoD);
        assert!(!circle.is_3d());
        // A tilemap renders in both, so it never converts.
        let map = Visual::Tilemap {
            tilemap: crate::material::Tilemap::default(),
        };
        assert_eq!(visual_for_mode(&map, Mode::ThreeD), map);
    }

    #[test]
    fn a_scene_file_moved_outside_the_editor_is_followed() {
        let temp = TempDir::new();
        let project = Project::starter("Scenes", Mode::TwoD);
        let dir = create_project(&project, &temp.0).unwrap();
        let id = project.scenes[0].id.clone();
        // Rename the file the way an OS file manager would.
        std::fs::rename(
            dir.join("assets/scenes/Scene 1.blockscene"),
            dir.join("assets/scenes/Opened.blockscene"),
        )
        .unwrap();
        let loaded = read_project_dir(&dir).unwrap();
        let scene = loaded.scene(&id).unwrap();
        assert_eq!(scene.name, "Opened");
        assert_eq!(scene.asset_path(), "assets/scenes/Opened.blockscene");
    }

    #[test]
    fn a_scene_with_a_fixed_world_loads_through_its_asset() {
        let mut scene = Scene::new("Legacy", Mode::TwoD);
        scene.world.background = "#102030".to_string();
        let file = SceneFile {
            id: scene.id.clone(),
            name: scene.name.clone(),
            format: SCENE_FORMAT,
            components: None,
            world: Some(scene.world.clone()),
            actors: scene.actors.clone(),
        };
        assert_eq!(Scene::from_file(file).world.background, "#102030");
    }

    #[test]
    fn renaming_a_project_moves_its_folder() {
        let temp = TempDir::new();
        let project = Project::starter("Pong", Mode::TwoD);
        let dir = create_project(&project, &temp.0).unwrap();

        let same = rename_project_dir(&dir, "Pong").unwrap();
        assert_eq!(same, dir);

        let moved = rename_project_dir(&dir, "Breakout: the sequel").unwrap();
        assert_eq!(moved.file_name().unwrap(), "Breakout- the sequel");
        assert!(!dir.exists());
        assert!(is_project_dir(&moved));
    }

    #[test]
    fn deleting_refuses_a_folder_that_isnt_a_project() {
        let temp = TempDir::new();
        let innocent = temp.0.join("not-a-project");
        std::fs::create_dir(&innocent).unwrap();

        assert!(delete_project_dir(&innocent).is_err());
        assert!(innocent.exists());

        let dir = create_project(&Project::starter("Pong", Mode::TwoD), &temp.0).unwrap();
        delete_project_dir(&dir).unwrap();
        assert!(!dir.exists());
        // Deleting what is already gone is not an error.
        delete_project_dir(&dir).unwrap();
    }

    #[test]
    fn a_starter_project_has_something_to_drop_and_something_to_land_on() {
        let project = Project::starter("Untitled", Mode::TwoD);
        assert_eq!(project.actors.len(), 2);
        assert_eq!(
            project.actors[0].physics().body,
            crate::scene::BodyKind::Dynamic
        );
        assert_eq!(
            project.actors[1].physics().body,
            crate::scene::BodyKind::Static
        );
    }

    #[test]
    fn switching_dimensions_converts_every_length_an_actor_carries() {
        let mut project = Project::starter("Untitled", Mode::TwoD);
        project.world.gravity = [0.0, -500.0, 0.0];
        let id = project.actors[0].id.clone();
        let other = project.actors[1].id.clone();
        let actor = &mut project.actors[0];
        actor.components.insert(ActorComponent::Parent {
            parent: other,
            offset: Some([200.0, 100.0, 5.0]),
        });
        actor.components.insert(ActorComponent::Joint {
            joint: crate::components::JointSpec {
                anchor: [50.0, 0.0, 0.0],
                length: 300.0,
                ..Default::default()
            },
        });

        project.switch_mode(Mode::ThreeD);
        assert!((project.world.gravity[1] + 5.0).abs() < 1e-4);
        let actor = project.actor(&id).unwrap();
        let [x, y, z] = actor.parent_offset().unwrap();
        assert!((x - 2.0).abs() < 1e-4 && (y - 1.0).abs() < 1e-4 && (z - 0.05).abs() < 1e-4);
        let joint = actor.components.joint().unwrap();
        assert!((joint.anchor[0] - 0.5).abs() < 1e-4);
        assert!((joint.length - 3.0).abs() < 1e-4);

        project.switch_mode(Mode::TwoD);
        let actor = project.actor(&id).unwrap();
        // A 2D z is only a draw order, so it doesn't come back.
        assert_eq!(actor.parent_offset().unwrap()[2], 0.0);
        assert!((actor.parent_offset().unwrap()[0] - 200.0).abs() < 1e-2);
        assert!((actor.components.joint().unwrap().length - 300.0).abs() < 1e-2);
        assert!((project.world.gravity[1] + 500.0).abs() < 1e-2);
    }

    #[test]
    fn a_length_converts_by_a_hundred_between_pixels_and_metres() {
        assert_eq!(Mode::ThreeD.length_from(Mode::TwoD, 250.0), 2.5);
        assert_eq!(Mode::TwoD.length_from(Mode::ThreeD, 2.5), 250.0);
        assert_eq!(Mode::TwoD.length_from(Mode::TwoD, 7.0), 7.0);
    }

    #[test]
    fn switching_dimensions_converts_actor_visuals_and_units() {
        let mut project = Project::starter("Untitled", Mode::TwoD);
        project.switch_mode(Mode::ThreeD);

        assert_eq!(project.world.mode, Mode::ThreeD);
        assert_eq!(project.world.gravity, World::default_gravity(Mode::ThreeD));
        assert!((project.actors[0].placement().position[1] - 1.6).abs() < 0.001);
        assert!(
            project
                .actors
                .iter()
                .all(|actor| actor.visual().is_some_and(Visual::is_3d))
        );

        project.switch_mode(Mode::TwoD);
        assert_eq!(project.world.mode, Mode::TwoD);
        assert!((project.actors[0].placement().position[1] - 160.0).abs() < 0.001);
        assert!(
            project
                .actors
                .iter()
                .all(|actor| actor.visual().is_some_and(|visual| !visual.is_3d()))
        );
    }

    #[test]
    fn a_pre_component_actor_loads_as_components() {
        let json = r##"{
            "id": "a1",
            "name": "Player",
            "visual": {"shape": "Circle", "color": "#FFAB19", "radius": 30.0},
            "placement": {"position": [1.0, 2.0, 0.0], "rotation": [0.0, 0.0, 0.0], "scale": 2.0},
            "physics": {"body": "Dynamic", "gravity_scale": 1.0, "lock_rotation": true,
                        "restitution": 0.0, "friction": 0.5},
            "visible": false,
            "strands": [], "floating_values": [], "comments": [],
            "variables": [], "block_defs": []
        }"##;
        let actor: Actor = serde_json::from_str(json).unwrap();

        assert_eq!(actor.placement().scale, 2.0);
        assert_eq!(actor.physics().body, crate::scene::BodyKind::Dynamic);
        assert!(!actor.visible());
        assert!(matches!(actor.visual(), Some(Visual::Circle { .. })));
        // Saving it again writes components, and nothing else.
        let json = serde_json::to_value(&actor).unwrap();
        assert!(json.get("visual").is_none());
        assert_eq!(json["components"][0]["component"], "Place");
    }

    #[test]
    fn a_component_era_actor_keeps_the_components_it_has_and_no_others() {
        let json = r#"{
            "id": "a1", "name": "Logic",
            "components": [{"component": "Place",
                            "placement": {"position": [0,0,0], "rotation": [0,0,0], "scale": 1.0}}],
            "strands": [], "floating_values": [], "comments": [],
            "variables": [], "block_defs": []
        }"#;
        let actor: Actor = serde_json::from_str(json).unwrap();

        // No `Look` means nothing to draw, not a default square.
        assert!(actor.visual().is_none());
        assert_eq!(actor.components.0.len(), 1);
    }

    #[test]
    fn a_followed_actor_gains_a_camera_component_on_load() {
        let mut project = Project::starter("p", Mode::ThreeD);
        let followed = project.actors[0].id.clone();
        project.world.camera.legacy_follow = Some(followed.clone());
        project.normalize();

        assert_eq!(project.world.camera.legacy_follow, None);
        assert_eq!(project.camera_actor().map(|a| a.id.clone()), Some(followed));
        assert_eq!(
            project.actors[0].camera().map(|c| c.view),
            Some(CameraView::Follow)
        );
    }

    #[test]
    fn actor_names_stay_unique() {
        let mut project = Project::starter("p", Mode::TwoD);
        let id = project.add_actor(Actor::new("Player", default_visual()));
        assert_eq!(project.actor(&id).unwrap().name, "Player 2");
        assert!(project.rename_actor(&id, "Ground").is_err());
        assert_eq!(project.rename_actor(&id, "Enemy"), Ok("Enemy".to_string()));
    }

    #[test]
    fn renaming_an_actor_follows_the_blocks_that_name_it() {
        let mut project = Project::starter("p", Mode::TwoD);
        let ground = project.actors[1].id.clone();
        project.actors[0]
            .graph
            .push_strand(crate::blocks::Strand::with_instructions(
                0,
                0,
                vec![Instruction::new(InstructionKind::PointTowards {
                    target: "Ground".to_string(),
                })],
            ));
        project.rename_actor(&ground, "Floor").unwrap();
        let InstructionKind::PointTowards { target } =
            &project.actors[0].graph.strands[0].instructions[0].kind
        else {
            panic!("expected a PointTowards");
        };
        assert_eq!(target, "Floor");
    }

    #[test]
    fn actor_references_in_brains_and_joints_follow_edits() {
        let mut project = Project::starter("p", Mode::TwoD);
        let target = project.actors[1].id.clone();
        project.actors[0].components.insert(ActorComponent::Brain {
            brain: crate::ai::BrainSpec {
                target: "Ground".to_string(),
                ..Default::default()
            },
        });
        project.actors[0].components.insert(ActorComponent::Joint {
            joint: crate::components::JointSpec {
                target: target.clone(),
                ..Default::default()
            },
        });
        project.rename_actor(&target, "Floor").unwrap();
        assert_eq!(
            project.actors[0].components.brain().unwrap().target,
            "Floor"
        );
        assert_eq!(project.actors[0].components.joint().unwrap().target, target);
        project.remove_actor(&target);
        assert!(project.actors[0].components.joint().is_none());
        assert_eq!(project.actors[0].components.brain().unwrap().target, "");
    }

    #[test]
    fn renaming_a_global_follows_reads_except_where_an_actor_shadows_it() {
        let mut project = Project::starter("p", Mode::TwoD);
        project.create_global("score").unwrap();
        let shadowing = project.actors[1].id.clone();
        project
            .actor_mut(&shadowing)
            .unwrap()
            .graph
            .create_variable("score")
            .unwrap();
        for actor in &mut project.actors[..2] {
            let read = crate::value::Value::Var {
                name: "score".to_string(),
            };
            actor
                .graph
                .push_strand(crate::blocks::Strand::with_instructions(
                    0,
                    0,
                    vec![Instruction::new(InstructionKind::Say { text: read })],
                ));
        }
        project.rename_global("score", "points").unwrap();

        let read_of = |actor: &Actor| match &actor.graph.strands[0].instructions[0].kind {
            InstructionKind::Say {
                text: crate::value::Value::Var { name },
            } => name.clone(),
            other => panic!("expected a variable read, got {other:?}"),
        };
        assert_eq!(read_of(&project.actors[0]), "points");
        assert_eq!(read_of(&project.actors[1]), "score");
    }

    #[test]
    fn an_actors_own_variable_shadows_a_global_of_the_same_name() {
        let mut project = Project::starter("p", Mode::TwoD);
        project.create_global("score").unwrap();
        let id = project.actors[0].id.clone();
        project
            .actor_mut(&id)
            .unwrap()
            .graph
            .create_variable("score")
            .unwrap();
        assert!(!project.is_global(&id, "score"));
        project.actor_mut(&id).unwrap().graph.variables[0].value = Evaluated::Number(7.0);
        assert_eq!(
            project.env_for(&id).get("score"),
            Some(&Evaluated::Number(7.0))
        );
        assert!(project.is_global(&project.actors[1].id, "score"));
    }

    #[test]
    fn a_renamed_asset_is_followed_through_the_document() {
        let mut project = Project::starter("p", Mode::TwoD);
        project.icon = "assets/sprites/player.png".to_string();
        let id = project.actors[0].id.clone();
        let actor = project.actor_mut(&id).unwrap();
        actor.components.insert(ActorComponent::Look {
            visual: Visual::Image {
                path: "assets/sprites/player.png".to_string(),
                size: [80.0, 80.0],
            },
        });
        actor.components.insert(ActorComponent::Script {
            path: "assets/scripts/player.rs".to_string(),
        });
        actor.components.insert(ActorComponent::Material {
            source: None,
            material: crate::material::SurfaceMaterial {
                albedo_texture: "assets/sprites/player.png".to_string(),
                normal_texture: "assets/sprites/normal.png".to_string(),
                roughness_texture: "assets/sprites/rough.png".to_string(),
                ..Default::default()
            },
        });

        // The file itself.
        assert!(project.repoint_asset("assets/sprites/player.png", "assets/sprites/hero.png"));
        // A folder takes everything under it with it.
        assert!(project.repoint_asset("assets/sprites", "art"));
        // Nothing that matches is nothing to save.
        assert!(!project.repoint_asset("assets/nothing.png", "assets/still-nothing.png"));

        let actor = project.actor(&id).unwrap();
        assert_eq!(project.icon, "art/hero.png");
        assert!(matches!(
            actor.visual(),
            Some(Visual::Image { path, .. }) if path == "art/hero.png"
        ));
        assert_eq!(actor.components.script(), Some("assets/scripts/player.rs"));
        let material = actor.components.material().unwrap();
        assert_eq!(material.albedo_texture, "art/hero.png");
        assert_eq!(material.normal_texture, "art/normal.png");
        assert_eq!(material.roughness_texture, "art/rough.png");
    }

    #[test]
    fn an_old_lighting_sky_becomes_an_hdri_sky() {
        let mut project = Project::starter("Sky", Mode::ThreeD);
        let mut json = serde_json::to_value(&project).unwrap();
        // New documents carry both `scenes` (canonical) and a compat `world`.
        // A legacy edit touches the scene copy; keep both in sync here.
        json["scenes"][0]["world"]["lighting"]["sky"] = "assets/sky.hdr".into();
        json["scenes"][0]["world"]["lighting"]["sky_brightness"] = 2500.0.into();
        json["world"]["lighting"]["sky"] = "assets/sky.hdr".into();
        json["world"]["lighting"]["sky_brightness"] = 2500.0.into();
        project = serde_json::from_value(json).unwrap();
        project.normalize();
        let sky = &project.world.sky;
        assert_eq!(sky.kind, crate::sky::SkyKind::Hdri);
        assert_eq!(sky.hdri.path, "assets/sky.hdr");
        assert_eq!(sky.hdri.brightness, 2500.0);
        assert!(project.world.lighting.sky.is_empty());
        // Written back, only the new place remains.
        let json = serde_json::to_value(&project).unwrap();
        assert!(json["world"]["lighting"].get("sky").is_none());
        assert_eq!(json["world"]["sky"]["hdri"]["path"], "assets/sky.hdr");
        // Old single-scene files without `scenes` still migrate as scene one.
        let mut old = serde_json::to_value(&project).unwrap();
        old.as_object_mut().unwrap().remove("scenes");
        old.as_object_mut().unwrap().remove("active_scene");
        let migrated: Project = serde_json::from_value(old).unwrap();
        assert_eq!(migrated.scenes.len(), 1);
        assert_eq!(migrated.scenes[0].name, "Scene 1");
    }

    #[test]
    fn scenes_hold_their_own_actors_world_and_mode() {
        let mut project = Project::starter("Scenes", Mode::TwoD);
        assert_eq!(project.scenes.len(), 1);
        assert_eq!(project.active_scene().name, "Scene 1");
        assert_eq!(project.world.mode, Mode::TwoD);
        assert_eq!(project.actors.len(), 2);

        // A new scene starts empty in the active scene's dimension.
        let second = project.add_scene("Level 2", None);
        assert_eq!(project.scenes.len(), 2);
        assert_eq!(project.active_scene, second);
        assert!(project.actors.is_empty());
        assert_eq!(project.world.mode, Mode::TwoD);

        // Mixed dimensions: the second scene converts on its own.
        project.switch_mode(Mode::ThreeD);
        assert_eq!(project.world.mode, Mode::ThreeD);
        project
            .set_active_scene(&project.scenes[0].id.clone())
            .unwrap();
        assert_eq!(project.world.mode, Mode::TwoD);

        // Rename refuses duplicates and blanks.
        let first = project.scenes[0].id.clone();
        assert!(project.rename_scene(&first, "Level 2").is_err());
        assert!(project.rename_scene(&first, "  ").is_err());
        assert_eq!(project.rename_scene(&first, "Menu").unwrap(), "Menu");

        // Duplicate copies actors with fresh ids and becomes active.
        let copy = project.duplicate_scene(&first).unwrap();
        assert_eq!(project.scenes.len(), 3);
        assert_eq!(project.active_scene, copy);
        assert_eq!(project.actors.len(), 2);
        assert_ne!(
            project.actors[0].id,
            project.scene(&first).unwrap().actors[0].id
        );

        // Removing the active scene falls back to the first one; the last stays.
        project.remove_scene(&copy).unwrap();
        assert_eq!(project.active_scene, project.scenes[0].id);
        let last = project
            .scenes
            .iter()
            .map(|s| s.id.clone())
            .collect::<Vec<_>>();
        for id in &last[1..] {
            project.remove_scene(id).unwrap();
        }
        assert_eq!(project.scenes.len(), 1);
        assert!(project.remove_scene(&project.scenes[0].id.clone()).is_err());
    }

    #[test]
    fn scene_actor_names_stay_within_their_scene() {
        let mut project = Project::starter("Names", Mode::TwoD);
        let second = project.add_scene("Second", None);
        // Both scenes can hold a "Player": uniqueness is per scene.
        let id = project.add_actor(Actor::new("Player", default_visual()));
        assert_eq!(
            project.scene(&second).unwrap().actor(&id).unwrap().name,
            "Player"
        );
        let dup = project.add_actor(Actor::new("Player", default_visual()));
        assert_eq!(
            project.scene(&second).unwrap().actor(&dup).unwrap().name,
            "Player 2"
        );
        project
            .set_active_scene(&project.scenes[0].id.clone())
            .unwrap();
        assert!(project.actor(&id).is_none());
        assert!(project.find_actor(&id).is_some());
    }

    #[test]
    fn switching_scenes_keeps_globals_but_not_actors() {
        let mut project = Project::starter("Globals", Mode::TwoD);
        project.create_global("score").unwrap();
        let first_actor = project.actors[0].id.clone();
        project.add_scene("Other", None);
        // Globals cross scenes; actor locals do not.
        assert!(project.globals.iter().any(|v| v.name == "score"));
        assert!(project.find_actor(&first_actor).is_some());
        assert!(project.actor(&first_actor).is_none());
        assert!(project.is_global("nobody", "score"));
    }

    #[test]
    fn a_dangling_or_looping_parent_is_dropped_when_the_document_loads() {
        let mut project = Project::starter("Parents", Mode::TwoD);
        let player = project.actors[0].id.clone();
        let ground = project.actors[1].id.clone();

        // A good one survives.
        project.actors[0].components.set_parent(&ground);
        project.normalize();
        assert_eq!(
            project.actor(&player).unwrap().parent(),
            Some(ground.as_str())
        );

        // One that names nobody doesn't.
        project.actors[0].components.set_parent("nobody");
        project.normalize();
        assert_eq!(project.actor(&player).unwrap().parent(), None);

        // Nor does a loop: one of the two ends up free rather than both
        // waiting on each other.
        project.actors[0].components.set_parent(&ground);
        project.actors[1].components.set_parent(&player);
        project.normalize();
        let still_hanging = project
            .actors
            .iter()
            .filter(|a| a.parent().is_some())
            .count();
        assert!(still_hanging <= 1);
    }

    #[test]
    fn removing_an_actor_lets_go_of_whatever_hung_off_it() {
        let mut project = Project::starter("Parents", Mode::TwoD);
        let player = project.actors[0].id.clone();
        let ground = project.actors[1].id.clone();
        project.actors[0].components.set_parent(&ground);

        assert!(project.remove_actor(&ground));
        // The child stays in the world; it just isn't hanging off anything.
        assert_eq!(project.actor(&player).unwrap().parent(), None);
    }

    #[test]
    fn moving_an_actor_reorders_it_and_optionally_reparents_it() {
        let mut project = Project::starter("Moves", Mode::TwoD);
        let player = project.actors[0].id.clone();
        let ground = project.actors[1].id.clone();
        let prop = project.add_actor(Actor::new(
            "Prop",
            crate::scene::Visual::Rect {
                color: "#FFAB19".to_string(),
                size: [10.0, 10.0],
            },
        ));
        fn order(project: &Project) -> Vec<String> {
            project
                .actors
                .iter()
                .map(|actor| actor.id.clone())
                .collect()
        }

        // Reordering the top level: Prop first.
        assert!(
            project
                .move_actor(&prop, "", &player)
                .is_ok_and(|moved| moved)
        );
        assert_eq!(
            order(&project),
            vec![prop.clone(), player.clone(), ground.clone()]
        );

        // Dropping it where it already is changes nothing.
        assert!(
            project
                .move_actor(&prop, "", &player)
                .is_ok_and(|moved| !moved)
        );
        assert_eq!(
            order(&project),
            vec![prop.clone(), player.clone(), ground.clone()]
        );

        // Hanging it off Ground puts it at the end of that level.
        assert!(
            project
                .move_actor(&prop, &ground, "")
                .is_ok_and(|moved| moved)
        );
        assert_eq!(
            project.actor(&prop).unwrap().parent(),
            Some(ground.as_str())
        );
        // Its level-mate order follows the document.
        assert!(
            project
                .move_actor(&player, &ground, &prop)
                .is_ok_and(|moved| moved)
        );
        let level: Vec<String> = project
            .actors
            .iter()
            .filter(|actor| actor.parent() == Some(ground.as_str()))
            .map(|actor| actor.id.clone())
            .collect();
        assert_eq!(level, vec![player.clone(), prop.clone()]);

        // Taking it back out leaves it where it stands.
        assert!(project.move_actor(&prop, "", "").is_ok_and(|moved| moved));
        assert_eq!(project.actor(&prop).unwrap().parent(), None);
        assert_eq!(order(&project).last(), Some(&prop));
    }

    #[test]
    fn moving_an_actor_refuses_loops_strangers_and_other_levels() {
        let mut project = Project::starter("Moves", Mode::TwoD);
        let player = project.actors[0].id.clone();
        let ground = project.actors[1].id.clone();
        project.actors[0].components.set_parent(&ground);

        // Under its own child is a loop.
        assert!(project.move_actor(&ground, &player, "").is_err());
        // Off itself is nonsense too.
        assert!(project.move_actor(&player, &player, "").is_err());
        // Nobody to hang off, nothing to land before, itself to pass.
        assert!(project.move_actor(&player, "nobody", "").is_err());
        assert!(project.move_actor(&player, "", "nobody").is_err());
        assert!(project.move_actor(&player, "", &player).is_err());
        assert!(project.move_actor("nobody", "", "").is_err());
        // `before` has to live in the level being moved to: Ground is a
        // root, not one of Player's (empty) level.
        assert!(project.move_actor(&player, &ground, &ground).is_err());
        // Nothing above failed halfway.
        assert_eq!(
            project.actor(&player).unwrap().parent(),
            Some(ground.as_str())
        );
    }

    #[test]
    fn an_actor_made_mid_run_has_somewhere_to_stand_and_something_to_see() {
        let flat = Actor::blank("Bullet", Mode::TwoD);
        assert!(matches!(flat.visual(), Some(Visual::Rect { .. })));
        assert!(flat.components.contains("Place"));
        assert!(flat.graph.strands.is_empty());

        let solid = Actor::blank("Bullet", Mode::ThreeD);
        assert!(matches!(solid.visual(), Some(Visual::Cuboid { .. })));
    }

    #[test]
    fn shared_lists_are_created_renamed_and_removed() {
        let mut project = Project::starter("p", Mode::TwoD);
        assert!(project.create_global_list("  ").is_err());
        project.create_global_list("queue").unwrap();
        assert!(project.create_global_list("queue").is_err());

        let id = project.actors[0].id.clone();
        assert!(project.is_global_list(&id, "queue"));
        project.rename_global_list("queue", "line").unwrap();
        assert!(project.is_global_list(&id, "line"));
        assert!(project.rename_global_list("line", "line").is_ok());
        project.remove_global_list("line");
        assert!(!project.is_global_list(&id, "line"));
    }

    #[test]
    fn renaming_a_shared_list_follows_reads_except_where_an_actor_shadows_it() {
        let mut project = Project::starter("p", Mode::TwoD);
        project.create_global_list("queue").unwrap();
        let shadowing = project.actors[1].id.clone();
        project
            .actor_mut(&shadowing)
            .unwrap()
            .graph
            .create_list("queue")
            .unwrap();
        for actor in &mut project.actors[..2] {
            let adds = Instruction::new(InstructionKind::AddToList {
                value: crate::value::Value::number(1.0),
                name: "queue".to_string(),
            });
            let reads = Instruction::new(InstructionKind::Say {
                text: crate::value::Value::Op {
                    op: crate::value::Op::from_name("ListItem"),
                    args: vec![
                        crate::value::Value::number(1.0),
                        crate::value::Value::text("queue"),
                    ],
                    saved: Box::new(crate::value::Value::number(0.0)),
                },
            });
            actor
                .graph
                .push_strand(crate::blocks::Strand::with_instructions(
                    0,
                    0,
                    vec![adds, reads],
                ));
        }
        project.rename_global_list("queue", "line").unwrap();

        let target_of = |actor: &Actor| match &actor.graph.strands[0].instructions[0].kind {
            InstructionKind::AddToList { name, .. } => name.clone(),
            other => panic!("expected an add, got {other:?}"),
        };
        let read_of = |actor: &Actor| match &actor.graph.strands[0].instructions[1].kind {
            InstructionKind::Say {
                text: crate::value::Value::Op { args, .. },
            } => match &args[1] {
                crate::value::Value::Text { value } => value.clone(),
                other => panic!("expected a list name, got {other:?}"),
            },
            other => panic!("expected a say, got {other:?}"),
        };
        assert_eq!(target_of(&project.actors[0]), "line");
        assert_eq!(read_of(&project.actors[0]), "line");
        assert_eq!(target_of(&project.actors[1]), "queue");
        assert_eq!(read_of(&project.actors[1]), "queue");
    }

    #[test]
    fn renaming_a_shared_variable_follows_nested_save_blocks_except_where_shadowed() {
        let mut project = Project::starter("p", Mode::TwoD);
        project.create_global("score").unwrap();
        project.create_global("lives").unwrap();
        let shadowing = project.actors[1].id.clone();
        project
            .actor_mut(&shadowing)
            .unwrap()
            .graph
            .create_variable("score")
            .unwrap();
        for actor in &mut project.actors[..2] {
            let body = ["score", "lives"]
                .into_iter()
                .flat_map(|name| {
                    [
                        InstructionKind::SaveVariable { name: name.into() },
                        InstructionKind::ClearSavedVariable { name: name.into() },
                    ]
                })
                .map(Instruction::new)
                .collect();
            let repeat = Instruction::new(InstructionKind::Repeat {
                count: crate::value::Value::number(2.0),
                body,
            });
            actor
                .graph
                .push_strand(crate::blocks::Strand::with_instructions(0, 0, vec![repeat]));
        }
        project.rename_global("score", "points").unwrap();

        let names_of = |actor: &Actor| {
            let mut out = Vec::new();
            actor.graph.strands[0].instructions[0]
                .walk_refs(&mut |_, name| out.push(name.to_string()));
            out
        };
        assert_eq!(
            names_of(&project.actors[0]),
            ["points", "points", "lives", "lives"]
        );
        assert_eq!(
            names_of(&project.actors[1]),
            ["score", "score", "lives", "lives"]
        );
    }

    #[test]
    fn shared_dicts_are_created_renamed_and_removed() {
        let mut project = Project::starter("p", Mode::TwoD);
        assert!(project.create_global_dict("  ").is_err());
        project.create_global_dict("save").unwrap();
        assert!(project.create_global_dict("save").is_err());

        let id = project.actors[0].id.clone();
        assert!(project.is_global_dict(&id, "save"));
        project.rename_global_dict("save", "slot").unwrap();
        assert!(project.is_global_dict(&id, "slot"));
        assert!(project.rename_global_dict("slot", "slot").is_ok());
        project.remove_global_dict("slot");
        assert!(!project.is_global_dict(&id, "slot"));
    }

    #[test]
    fn renaming_a_shared_dict_follows_reads_except_where_an_actor_shadows_it() {
        let mut project = Project::starter("p", Mode::TwoD);
        project.create_global_dict("save").unwrap();
        let shadowing = project.actors[1].id.clone();
        project
            .actor_mut(&shadowing)
            .unwrap()
            .graph
            .create_dict("save")
            .unwrap();
        for actor in &mut project.actors[..2] {
            let sets = Instruction::new(InstructionKind::SetDictValue {
                key: crate::value::Value::text("hp"),
                value: crate::value::Value::number(1.0),
                name: "save".to_string(),
            });
            let reads = Instruction::new(InstructionKind::Say {
                text: crate::value::Value::Op {
                    op: crate::value::Op::from_name("DictValue"),
                    args: vec![
                        crate::value::Value::text("hp"),
                        crate::value::Value::text("save"),
                    ],
                    saved: Box::new(crate::value::Value::number(0.0)),
                },
            });
            actor
                .graph
                .push_strand(crate::blocks::Strand::with_instructions(
                    0,
                    0,
                    vec![sets, reads],
                ));
        }
        project.rename_global_dict("save", "slot").unwrap();

        let target_of = |actor: &Actor| match &actor.graph.strands[0].instructions[0].kind {
            InstructionKind::SetDictValue { name, .. } => name.clone(),
            other => panic!("expected a set, got {other:?}"),
        };
        let read_of = |actor: &Actor| match &actor.graph.strands[0].instructions[1].kind {
            InstructionKind::Say {
                text: crate::value::Value::Op { args, .. },
            } => match &args[1] {
                crate::value::Value::Text { value } => value.clone(),
                other => panic!("expected a dict name, got {other:?}"),
            },
            other => panic!("expected a say, got {other:?}"),
        };
        assert_eq!(target_of(&project.actors[0]), "slot");
        assert_eq!(read_of(&project.actors[0]), "slot");
        assert_eq!(target_of(&project.actors[1]), "save");
        assert_eq!(read_of(&project.actors[1]), "save");
    }

    #[test]
    fn cutscenes_keep_their_names_apart_and_play_blocks_follow_a_rename() {
        let reel = |name: &str| crate::cinematic::Cutscene {
            name: name.to_string(),
            ..Default::default()
        };
        let mut project = Project::starter("p", Mode::TwoD);
        assert_eq!(
            project.set_cutscene(None, reel(" Opener ")).unwrap(),
            "Opener"
        );
        assert!(project.set_cutscene(None, reel("opener")).is_err());
        project.set_cutscene(None, reel("Finale")).unwrap();
        project.actors[0]
            .graph
            .push_strand(crate::blocks::Strand::with_instructions(
                0,
                0,
                vec![Instruction::new(InstructionKind::PlayCutscene {
                    cutscene: crate::value::Value::text("opener"),
                })],
            ));
        assert!(
            project
                .set_cutscene(Some("Opener"), reel("Finale"))
                .is_err()
        );
        project
            .set_cutscene(Some("opener"), reel("Prologue"))
            .unwrap();
        let InstructionKind::PlayCutscene { cutscene } =
            &project.actors[0].graph.strands[0].instructions[0].kind
        else {
            panic!("expected a PlayCutscene");
        };
        assert_eq!(*cutscene, crate::value::Value::text("Prologue"));
        project.remove_cutscene("finale").unwrap();
        assert!(project.remove_cutscene("Finale").is_err());
        assert_eq!(project.world.cutscenes.len(), 1);
    }

    #[test]
    fn renaming_an_input_action_follows_the_blocks_that_name_it() {
        let mut project = Project::starter("p", Mode::TwoD);
        project.create_input_action("Dash").unwrap();
        project.actors[0]
            .graph
            .push_strand(crate::blocks::Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(InstructionKind::WhenActionPressed {
                        action: "Dash".to_string(),
                    }),
                    Instruction::new(InstructionKind::Say {
                        text: crate::value::Value::Op {
                            op: crate::value::Op::from_name("ActionDown"),
                            args: vec![crate::value::Value::text("Dash")],
                            saved: Box::new(crate::value::Value::number(0.0)),
                        },
                    }),
                    Instruction::new(InstructionKind::BindAction {
                        action: crate::value::Value::text("Dash"),
                        binding: crate::value::Value::text("shift"),
                    }),
                ],
            ));
        project.rename_input_action("dash", "Sprint").unwrap();

        let strand = &project.actors[0].graph.strands[0].instructions;
        let InstructionKind::WhenActionPressed { action } = &strand[0].kind else {
            panic!("expected an action header");
        };
        assert_eq!(action, "Sprint");
        let InstructionKind::Say { text } = &strand[1].kind else {
            panic!("expected a say");
        };
        let crate::value::Value::Op { args, .. } = text else {
            panic!("expected a reporter");
        };
        assert!(matches!(
            &args[0],
            crate::value::Value::Text { value } if value == "Sprint"
        ));
        let InstructionKind::BindAction { action, binding } = &strand[2].kind else {
            panic!("expected a bind");
        };
        assert!(matches!(
            action,
            crate::value::Value::Text { value } if value == "Sprint"
        ));
        // The binding slot keeps its own spelling: it names a key, not the action.
        assert!(matches!(
            binding,
            crate::value::Value::Text { value } if value == "shift"
        ));
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in entries {
            zip.start_file(*name, options).unwrap();
            std::io::Write::write_all(&mut zip, bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    fn folder_entries(root: &Path, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) {
        let mut items: Vec<_> = std::fs::read_dir(root)
            .unwrap()
            .map(|entry| entry.unwrap())
            .collect();
        items.sort_by_key(|entry| entry.file_name());
        for item in items {
            let name = item.file_name().to_string_lossy().into_owned();
            let relative = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let path = item.path();
            if path.is_dir() {
                folder_entries(&path, &relative, out);
            } else {
                out.push((relative, std::fs::read(&path).unwrap()));
            }
        }
    }

    fn write_folder_zip(path: &Path, source: &Path, prefix: &str, junk: bool) {
        let mut entries = Vec::new();
        folder_entries(source, prefix, &mut entries);
        if junk {
            entries.push(("__MACOSX/._project.blockloom".into(), b"junk".to_vec()));
            let store = if prefix.is_empty() {
                ".DS_Store".to_string()
            } else {
                format!("{prefix}/.DS_Store")
            };
            entries.push((store, b"junk".to_vec()));
        }
        let refs: Vec<(&str, &[u8])> = entries
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        write_zip(path, &refs);
    }

    #[test]
    fn importing_a_project_folder_keeps_content_and_skips_transient_state() {
        let temp = TempDir::new();
        let source_parent = temp.0.join("source");
        let project = Project::starter("Pond", Mode::TwoD);
        let actor_id = project.actors[0].id.clone();
        let scene_id = project.active_scene.clone();
        let source = create_project(&project, &source_parent).unwrap();
        std::fs::create_dir_all(source.join("assets/sprites")).unwrap();
        std::fs::write(source.join("assets/sprites/hero.png"), b"png").unwrap();
        std::fs::write(source.join("plugins.json"), "{}").unwrap();
        std::fs::write(source.join("plugins.lock"), "{}").unwrap();
        std::fs::write(source.join("plugins.local.json"), "{}").unwrap();
        std::fs::create_dir_all(source.join(".blockloom/plugin-data/com.example.game")).unwrap();
        std::fs::write(
            source.join(".blockloom/plugin-data/com.example.game/state.bin"),
            b"plugin data",
        )
        .unwrap();
        std::fs::write(source.join(".blockloom/imports.json"), "{}").unwrap();
        for (relative, bytes) in [
            (".blockloom/runtime/bin/player", b"runtime".as_slice()),
            (".blockloom/build/player/run", b"build".as_slice()),
            (".blockloom/backups/old.blockloom", b"backup".as_slice()),
            (".blockloom/probes/probe.bin", b"probe".as_slice()),
            (".blockloom/cooked/collision/a.cook", b"cook".as_slice()),
            (".blockloom/ide/blockloom/Cargo.toml", b"ide".as_slice()),
            (".blockloom/lock.json", b"lock".as_slice()),
            (".blockloom/revision.json", b"revision".as_slice()),
            (".blockloom/hub.json", b"hub".as_slice()),
            (".blockloom/focus.json", b"focus".as_slice()),
            (".blockloom/layout.json", b"layout".as_slice()),
            (".project.blockloom.1-0.blockloom-tmp", b"tmp".as_slice()),
        ] {
            let path = source.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        let scene_path = source.join(project.scenes[0].asset_path());
        let scene_before = std::fs::read(&scene_path).unwrap();

        let dest = temp.0.join("dest");
        let (imported, dir) = import_project_to(&source, &dest).unwrap();
        assert_eq!(dir.file_name().unwrap(), "Pond");
        assert_ne!(imported.id, project.id);
        assert_eq!(imported.name, "Pond");
        assert_eq!(imported.active_scene, scene_id);
        assert!(imported.actor(&actor_id).is_some());
        assert_eq!(read_project_dir(&dir).unwrap().id, imported.id);
        assert_eq!(
            std::fs::read(dir.join(project.scenes[0].asset_path())).unwrap(),
            scene_before
        );
        assert_eq!(
            std::fs::read(dir.join("assets/sprites/hero.png")).unwrap(),
            b"png"
        );
        for kept in [
            "plugins.json",
            "plugins.lock",
            "plugins.local.json",
            ".blockloom/plugin-data/com.example.game/state.bin",
            ".blockloom/imports.json",
        ] {
            assert!(dir.join(kept).is_file(), "{kept}");
        }
        for skipped in [
            ".blockloom/runtime",
            ".blockloom/build",
            ".blockloom/backups",
            ".blockloom/probes",
            ".blockloom/cooked",
            ".blockloom/ide",
            ".blockloom/lock.json",
            ".blockloom/revision.json",
            ".blockloom/hub.json",
            ".blockloom/focus.json",
            ".blockloom/layout.json",
            ".project.blockloom.1-0.blockloom-tmp",
        ] {
            assert!(!dir.join(skipped).exists(), "{skipped}");
        }
        // The original folder is untouched.
        assert_eq!(read_project_dir(&source).unwrap().id, project.id);
        assert!(source.join(".blockloom/runtime/bin/player").is_file());
        assert!(source.join(".blockloom/backups/old.blockloom").is_file());
        assert_eq!(std::fs::read(&scene_path).unwrap(), scene_before);

        let (second, second_dir) = import_project_to(&source, &dest).unwrap();
        assert_eq!(second_dir.file_name().unwrap(), "Pond 2");
        assert_ne!(second.id, imported.id);
        assert_ne!(second.id, project.id);
    }

    #[test]
    fn importing_a_zip_accepts_root_and_single_folder_layouts() {
        let temp = TempDir::new();
        let source_parent = temp.0.join("source");
        let project = Project::starter("Pond", Mode::TwoD);
        let scene_id = project.active_scene.clone();
        let source = create_project(&project, &source_parent).unwrap();
        std::fs::create_dir_all(source.join("assets/sprites")).unwrap();
        std::fs::write(source.join("assets/sprites/hero.png"), b"png").unwrap();
        std::fs::write(source.join("plugins.json"), "{}").unwrap();
        std::fs::write(source.join("plugins.lock"), "{}").unwrap();

        let root_zip = temp.0.join("root.zip");
        write_folder_zip(&root_zip, &source, "", true);
        let dest = temp.0.join("dest");
        let (root_import, root_dir) = import_project_to(&root_zip, &dest).unwrap();
        assert_eq!(root_dir.file_name().unwrap(), "Pond");
        assert_eq!(root_import.name, "Pond");
        assert_ne!(root_import.id, project.id);
        assert_eq!(root_import.active_scene, scene_id);
        assert!(root_dir.join("assets/sprites/hero.png").is_file());
        assert!(root_dir.join("plugins.lock").is_file());
        assert!(!root_dir.join(".DS_Store").exists());
        assert!(!root_dir.join("__MACOSX").exists());

        let nested_zip = temp.0.join("nested.zip");
        write_folder_zip(&nested_zip, &source, "My Pond Export", true);
        let (nested_import, nested_dir) = import_project_to(&nested_zip, &dest).unwrap();
        assert_eq!(nested_dir.file_name().unwrap(), "Pond 2");
        assert_ne!(nested_import.id, root_import.id);
        assert_eq!(nested_import.name, "Pond");
        assert!(nested_dir.join("assets/sprites/hero.png").is_file());
        assert!(nested_dir.join("plugins.json").is_file());
        assert!(!nested_dir.join("My Pond Export").exists());
        assert!(!nested_dir.join(".DS_Store").exists());
        assert!(!nested_dir.join("__MACOSX").exists());
        assert!(std::fs::read_dir(&dest).unwrap().all(|entry| {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            !name.ends_with(".blockloom-tmp")
        }));
        // The source folder is still there, untouched.
        assert_eq!(read_project_dir(&source).unwrap().id, project.id);
    }

    #[test]
    fn importing_a_zip_rejects_unsafe_entries_bad_files_and_non_projects() {
        let temp = TempDir::new();
        let dest = temp.0.join("dest");
        type Case<'a> = (&'a str, Vec<(&'a str, &'a [u8])>, &'a str);
        let cases: Vec<Case> = vec![
            (
                "traversal.zip",
                vec![("../evil.txt", b"x".as_slice())],
                "points outside",
            ),
            (
                "absolute.zip",
                vec![("/tmp/evil.txt", b"x".as_slice())],
                "points outside",
            ),
            (
                "backslash.zip",
                vec![("Pond\\..\\evil.txt", b"x".as_slice())],
                "points outside",
            ),
            (
                "drive.zip",
                vec![("C:/evil.txt", b"x".as_slice())],
                "points outside",
            ),
            (
                "built.zip",
                vec![("Pond/game.pack", b"pack".as_slice())],
                "built game",
            ),
            (
                "missing.zip",
                vec![("readme.txt", b"hello".as_slice())],
                "doesn't contain a Blockloom project",
            ),
            (
                "two.zip",
                vec![
                    ("A/project.blockloom", b"{}".as_slice()),
                    ("B/project.blockloom", b"{}".as_slice()),
                ],
                "more than one Blockloom project",
            ),
            (
                "stray.zip",
                vec![
                    ("Pond/project.blockloom", b"{}".as_slice()),
                    ("notes.txt", b"stray".as_slice()),
                ],
                "files outside the project folder",
            ),
        ];
        for (name, entries, expected) in cases {
            let path = temp.0.join(name);
            write_zip(&path, &entries);
            let error = import_project_to(&path, &dest).unwrap_err();
            assert!(error.contains(expected), "{name}: {error}");
        }
        assert!(!temp.0.join("evil.txt").exists());

        let bad = temp.0.join("bad.zip");
        std::fs::write(&bad, b"not a zip archive").unwrap();
        let error = import_project_to(&bad, &dest).unwrap_err();
        assert!(error.contains("readable .zip archive"), "{error}");

        let other = temp.0.join("picture.png");
        std::fs::write(&other, b"x").unwrap();
        let error = import_project_to(&other, &dest).unwrap_err();
        assert!(
            error.contains("project folder, .zip archive, or .blockloom export"),
            "{error}"
        );

        let empty_folder = temp.0.join("Empty");
        std::fs::create_dir_all(&empty_folder).unwrap();
        let error = import_project_to(&empty_folder, &dest).unwrap_err();
        assert!(
            error.contains("isn't a Blockloom project folder"),
            "{error}"
        );

        let built_folder = temp.0.join("Built");
        std::fs::create_dir_all(built_folder.join("game")).unwrap();
        std::fs::write(built_folder.join("game/game.pack"), b"pack").unwrap();
        let error = import_project_to(&built_folder, &dest).unwrap_err();
        assert!(error.contains("built game"), "{error}");

        assert!(!dest.exists() || std::fs::read_dir(&dest).unwrap().next().is_none());
    }

    #[test]
    fn importing_a_zip_enforces_unpack_limits() {
        let temp = TempDir::new();
        let dest = temp.0.join("dest");
        let many = temp.0.join("many.zip");
        write_zip(
            &many,
            &[
                ("a.txt", b"a".as_slice()),
                ("b.txt", b"b".as_slice()),
                ("c.txt", b"c".as_slice()),
            ],
        );
        let limits = ImportLimits {
            max_entries: 2,
            max_bytes: 1024,
        };
        let error = import_zip_project(&many, &dest, &limits).unwrap_err();
        assert!(error.contains("too many files"), "{error}");

        let large = temp.0.join("large.zip");
        write_zip(&large, &[("big.bin", &[0u8; 64])]);
        let limits = ImportLimits {
            max_entries: 100,
            max_bytes: 16,
        };
        let error = import_zip_project(&large, &dest, &limits).unwrap_err();
        assert!(error.contains("too much data"), "{error}");
        assert!(!dest.exists() || std::fs::read_dir(&dest).unwrap().next().is_none());
    }

    #[test]
    fn importing_an_old_embedded_folder_writes_its_scene_assets() {
        let temp = TempDir::new();
        let project = Project::starter("Old Folder", Mode::TwoD);
        let source = create_project(&project, &temp.0.join("source")).unwrap();
        // Rewrite it as the pre-asset shape: embedded scenes, no scene files.
        let mut value = serde_json::to_value(&project).unwrap();
        for scene in value["scenes"].as_array_mut().unwrap() {
            scene.as_object_mut().unwrap().remove("path");
        }
        std::fs::write(
            project_file(&source),
            serde_json::to_string(&value).unwrap(),
        )
        .unwrap();
        std::fs::remove_file(source.join(project.scenes[0].asset_path())).unwrap();
        let dest = temp.0.join("dest");
        let (imported, dir) = import_project_to(&source, &dest).unwrap();
        assert_eq!(imported.name, "Old Folder");
        assert_ne!(imported.id, project.id);
        assert!(dir.join(imported.scenes[0].asset_path()).is_file());
        let loaded = read_project_dir(&dir).unwrap();
        assert_eq!(loaded.id, imported.id);
        assert_eq!(loaded.scenes.len(), 1);
        assert_eq!(loaded.actors, imported.actors);
    }

    #[test]
    fn importing_a_blockloom_export_still_creates_a_fresh_project() {
        let temp = TempDir::new();
        let source = Project::starter("Packed", Mode::ThreeD);
        let file = temp.0.join("Packed.blockloom");
        export_project(&source, &file).unwrap();
        let dest = temp.0.join("dest");
        let (imported, dir) = import_project_to(&file, &dest).unwrap();
        assert_ne!(imported.id, source.id);
        assert_eq!(imported.name, "Packed");
        assert!(is_project_dir(&dir));
        assert_eq!(dir.file_name().unwrap(), "Packed");
        assert_eq!(read_project_dir(&dir).unwrap().id, imported.id);
    }

    #[test]
    fn exporting_a_folder_to_zip_round_trips_assets_and_skips_transient_state() {
        let temp = TempDir::new();
        let source_parent = temp.0.join("source");
        let project = Project::starter("Pond", Mode::TwoD);
        let source = create_project(&project, &source_parent).unwrap();
        std::fs::create_dir_all(source.join("assets/sprites")).unwrap();
        std::fs::write(source.join("assets/sprites/hero.png"), b"png").unwrap();
        std::fs::write(source.join("plugins.json"), "{}").unwrap();
        std::fs::write(source.join("plugins.lock"), "{}").unwrap();
        std::fs::create_dir_all(source.join(".blockloom/runtime/bin")).unwrap();
        std::fs::write(source.join(".blockloom/runtime/bin/player"), b"runtime").unwrap();
        std::fs::create_dir_all(source.join(".blockloom/build")).unwrap();
        std::fs::write(source.join(".blockloom/build/cache"), b"build").unwrap();
        std::fs::write(source.join(".blockloom/lock.json"), b"lock").unwrap();
        std::fs::create_dir_all(source.join(".blockloom/plugin-data/com.example.game")).unwrap();
        std::fs::write(
            source.join(".blockloom/plugin-data/com.example.game/state.bin"),
            b"data",
        )
        .unwrap();

        std::fs::create_dir_all(source.join("references")).unwrap();
        std::fs::write(source.join("references/valley.png"), b"photo").unwrap();

        let zip_path = temp.0.join("out/Pond.zip");
        export_project_zip(&source, &zip_path).unwrap();
        let archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
        let names: Vec<String> = archive
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect();
        assert!(
            names.contains(&"project.blockloom".to_string()),
            "{names:?}"
        );
        assert!(names.contains(&"assets/sprites/hero.png".to_string()));
        assert!(names.contains(&"plugins.lock".to_string()));
        assert!(names.contains(&".blockloom/plugin-data/com.example.game/state.bin".to_string()));
        assert!(
            !names
                .iter()
                .any(|name| name.starts_with(".blockloom/runtime")
                    || name.starts_with(".blockloom/build")
                    || name.starts_with("references")
                    || name == ".blockloom/lock.json"),
            "{names:?}"
        );

        let dest = temp.0.join("dest");
        let (imported, dir) = import_project_to(&zip_path, &dest).unwrap();
        assert_ne!(imported.id, project.id);
        assert_eq!(imported.name, "Pond");
        assert_eq!(
            std::fs::read(dir.join("assets/sprites/hero.png")).unwrap(),
            b"png"
        );
        assert!(dir.join("plugins.json").is_file());
        assert!(
            dir.join(".blockloom/plugin-data/com.example.game/state.bin")
                .is_file()
        );
        assert!(!dir.join(".blockloom/runtime").exists());
        assert!(!dir.join(".blockloom/build").exists());
        assert!(!dir.join(".blockloom/lock.json").exists());
    }
}

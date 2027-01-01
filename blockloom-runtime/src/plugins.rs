//! Plugin code in the running world.
//!
//! The editor sends a [`Loadout`] before Play. When the run begins the world
//! opens each plugin's module, gives it its records, and from then on calls
//! its hooks once per stage and runs the plugin blocks whose commands are
//! module ops. A plugin answers with effects the world applies in order; it
//! never touches the world itself. The modules go when the run ends.
//!
//! A plugin reporter is answered on demand: while a run has modules open, the
//! world installs a reader on `sense` that calls the reporter's op, so a
//! value slot asks the module the moment the VM evaluates it. A plugin hat
//! starts on an `event` effect a module answers with.
//!
//! Without the `plugins` feature (the web and Android players) the loadout is
//! ignored and every call here does nothing; a project with plugin code is
//! refused for those targets at build time.

#[cfg(feature = "plugins")]
use crate::bridge;
use crate::engine::Engine;
use bevy::prelude::*;
#[cfg(feature = "plugins")]
use blockloom_core::sense;
#[cfg(feature = "plugins")]
use blockloom_core::value::{Evaluated, evaluated_from_json, json_of, typed_from_json};
#[cfg(feature = "plugins")]
use blockloom_core::vm::Event;
use blockloom_plugin_api::loadout::Loadout;
use blockloom_plugin_api::mesh::MeshSubmission;
use blockloom_plugin_api::rendering::InstanceData;
use blockloom_plugin_api::schema::Stage;
use blockloom_protocol::RuntimeMessage;
#[cfg(all(feature = "plugins", not(target_arch = "wasm32")))]
pub(crate) mod checkpoint;
use serde_json::Value;
#[cfg(feature = "plugins")]
use serde_json::json;

#[cfg(feature = "plugins")]
use blockloom_plugin_api::schema::FieldType;
#[cfg(feature = "plugins")]
use blockloom_plugin_host::world::{Effect, Outcome, WorldPlugins};
#[cfg(feature = "plugins")]
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[cfg(all(
    feature = "plugins",
    feature = "multiplayer",
    not(target_arch = "wasm32")
))]
pub(crate) mod replica;

/// Plugin-scoped tile descriptors shared with render extraction.
#[derive(Resource, Default)]
pub struct LodBridge(pub std::sync::Mutex<LodState>);
#[derive(Default)]
pub struct LodState {
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub clip: Option<Mat4>,
    pub sets: std::collections::BTreeMap<(String, String), blockloom_plugin_api::lod::TileSet>,
    pub feedback: std::collections::BTreeMap<String, Vec<blockloom_plugin_api::lod::Feedback>>,
}
impl LodBridge {
    pub fn submit(&self, plugin: String, set: blockloom_plugin_api::lod::TileSet) {
        let mut state = self.0.lock().unwrap();
        let key = (plugin.clone(), set.name.clone());
        if state.sets.get(&key) == Some(&set) {
            return;
        }
        state.feedback.clear();
        if set.tiles.is_empty() {
            state.sets.remove(&key);
        } else {
            // Bound aggregate descriptor storage across all loaded plugins.
            let count: usize = state
                .sets
                .iter()
                .filter(|(k, _)| **k != key)
                .map(|(_, s)| s.tiles.len())
                .sum();
            if count + set.tiles.len() <= 2048 {
                state.sets.insert(key, set);
            } else {
                state.sets.remove(&key);
            }
        }
    }
    pub fn clear(&self) {
        *self.0.lock().unwrap() = LodState::default();
    }
}

/// A change to the meshes plugins have drawn, waiting for
/// `plugin_meshes::sync` to carry it out.
#[cfg_attr(not(feature = "plugins"), allow(dead_code))]
#[allow(clippy::large_enum_variant)]
pub enum MeshOp {
    PreloadTiles(Vec<String>),
    BeforeSolve {
        plugin: String,
        names: Vec<String>,
    },
    Mass {
        plugin: String,
        mass: blockloom_plugin_api::mesh::MeshMass,
    },
    Handoff {
        plugin: String,
        change: blockloom_plugin_api::lod::MeshHandoff,
    },
    LodTiles {
        plugin: String,
        set: blockloom_plugin_api::lod::TileSet,
    },
    CullCells {
        plugin: String,
        set: blockloom_plugin_api::cull::CullCells,
    },
    Put {
        plugin: String,
        mesh: MeshSubmission,
    },
    Remove {
        plugin: String,
        name: String,
    },
    Visibility {
        plugin: String,
        name: String,
        visible: bool,
    },
    /// Replaces the texture coordinates of a mesh with one surface.
    Uvs {
        plugin: String,
        change: blockloom_plugin_api::mesh::MeshUvs,
    },
    /// Moves a kinematic mesh; a mesh that is not kinematic stays put.
    Pose {
        plugin: String,
        pose: blockloom_plugin_api::mesh::MeshPose,
    },
    /// Draws copies of a mesh the plugin already submitted.
    Instances {
        plugin: String,
        set: InstanceData,
    },
    RemoveInstances {
        plugin: String,
        name: String,
    },
    /// The run ended: every plugin's meshes go.
    Clear,
}

/// A native plugin-joint change waiting for the fixed solver boundary.
#[cfg_attr(not(feature = "plugins"), allow(dead_code))]
#[allow(clippy::large_enum_variant)]
pub enum JointOp {
    Set {
        plugin: String,
        joint: blockloom_plugin_api::mesh::MeshJoint,
    },
    Remove {
        plugin: String,
        name: String,
    },
    Clear,
}

/// A plugin pilot-seat change waiting for a fixed simulation boundary.
#[cfg_attr(not(feature = "plugins"), allow(dead_code))]
pub enum PilotOp {
    Apply {
        plugin: String,
        effect: blockloom_plugin_api::pilot::PilotEffect,
    },
    Clear,
}

/// The loadout the editor sent, and the modules a run has open.
#[derive(Default)]
pub struct PluginHost {
    pub loadout: Loadout,
    /// Local start failures also need to reach players who have no run log.
    pub(crate) start_error: Option<String>,
    pub meshes: Vec<MeshOp>,
    pub(crate) mass_pending: bool,
    pub(crate) terrain_pending: bool,
    pub joints: Vec<JointOp>,
    pub pilots: Vec<PilotOp>,
    /// How many times a preview module has been started, so what was cast
    /// against an older one can be told from what is in the scene now.
    pub previews: u64,
    /// A plugin changed the ground; the next navigation sync bakes again.
    pub nav_dirty: std::cell::Cell<bool>,
    /// Bumped when the plugins' shader modules change, so they are registered again.
    pub shaders_serial: u64,
    /// Bumped when the plugins' compute kernels change.
    #[cfg(feature = "plugins")]
    pub kernels_serial: u64,
    /// GPU commands plugins asked for, waiting for `plugin_compute::feed`.
    #[cfg(feature = "plugins")]
    pub gpu: Vec<(String, blockloom_plugin_api::compute::GpuCommand)>,
    /// The picture a plugin wants behind everything, when that just changed.
    #[cfg(feature = "plugins")]
    pub backdrop: Option<Option<(String, blockloom_plugin_api::backdrop::Backdrop)>>,
    /// Actors plugins moved, showed or hid, waiting for `place_actors`.
    #[cfg(feature = "plugins")]
    pub actors: Vec<blockloom_plugin_api::backdrop::ActorChange>,
    /// The run ended: the compute engine drops the plugins' buffers.
    #[cfg(feature = "plugins")]
    pub gpu_clear: bool,
    /// Replaced modules and kernels lose their GPU names before new work starts.
    #[cfg(feature = "plugins")]
    pub gpu_reset: std::collections::BTreeSet<String>,
    /// Status reports since the plugin diagnostics last went to the editor.
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    reports: u32,
    /// The diagnostics the editor last heard, so an unchanged set is not resent.
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    reported: String,
    /// What the open modules cost and report; kept across a preview and a run.
    #[cfg(feature = "plugins")]
    pub diagnostics: Arc<blockloom_plugin_host::diagnostics::Diagnostics>,
    #[cfg(feature = "plugins")]
    world: Option<Rc<RefCell<WorldPlugins>>>,
    /// A LAN guest can draw replicated meshes and stream the local camera's surroundings.
    #[cfg(feature = "plugins")]
    replica: bool,
    #[cfg(feature = "plugins")]
    ticks: u64,
    /// What the scene-view preview was started from, when the open modules
    /// are a preview and not a run.
    #[cfg(feature = "plugins")]
    previewing: Option<String>,
    /// The asset files the preview's modules read, so writing one starts it again.
    #[cfg(feature = "plugins")]
    preview_reads: Option<blockloom_plugin_host::services::AssetReads>,
}

impl PluginHost {
    pub(crate) fn previewing(&self) -> bool {
        #[cfg(feature = "plugins")]
        {
            self.previewing.is_some()
        }
        #[cfg(not(feature = "plugins"))]
        {
            false
        }
    }

    pub fn active(&self) -> bool {
        #[cfg(feature = "plugins")]
        {
            self.world.is_some()
        }
        #[cfg(not(feature = "plugins"))]
        {
            false
        }
    }
}

/// What the world needs from a plugin's outcome, minus the host crate's types.
#[cfg(feature = "plugins")]
#[allow(clippy::large_enum_variant)]
enum Applied {
    PreloadTiles(Vec<String>),
    MeshBeforeSolve {
        plugin: String,
        names: Vec<String>,
    },
    MeshMass {
        plugin: String,
        mass: blockloom_plugin_api::mesh::MeshMass,
    },
    Handoff {
        plugin: String,
        change: blockloom_plugin_api::lod::MeshHandoff,
    },
    Log(String),
    Error(String),
    Say(String),
    Broadcast(String),
    Event {
        plugin: String,
        name: String,
        actor: Option<String>,
        args: Vec<String>,
    },
    Mesh {
        plugin: String,
        mesh: MeshSubmission,
    },
    RemoveMesh {
        plugin: String,
        name: String,
    },
    MeshPose {
        plugin: String,
        pose: blockloom_plugin_api::mesh::MeshPose,
    },
    MeshJoint {
        plugin: String,
        joint: blockloom_plugin_api::mesh::MeshJoint,
    },
    RemoveMeshJoint {
        plugin: String,
        name: String,
    },
    Pilot {
        plugin: String,
        effect: blockloom_plugin_api::pilot::PilotEffect,
    },
    MeshUvs {
        plugin: String,
        change: blockloom_plugin_api::mesh::MeshUvs,
    },
    MeshVisibility {
        plugin: String,
        name: String,
        visible: bool,
    },
    LodTiles {
        plugin: String,
        set: blockloom_plugin_api::lod::TileSet,
    },
    CullCells {
        plugin: String,
        set: blockloom_plugin_api::cull::CullCells,
    },
    NavDirty,
    Instances {
        plugin: String,
        set: InstanceData,
    },
    RemoveInstances {
        plugin: String,
        name: String,
    },
    Actor(blockloom_plugin_api::backdrop::ActorChange),
    Backdrop(Option<(String, blockloom_plugin_api::backdrop::Backdrop)>),
    Gpu {
        plugin: String,
        command: blockloom_plugin_api::compute::GpuCommand,
    },
}

#[cfg(feature = "plugins")]
fn start_error(outcomes: &[Outcome]) -> Option<String> {
    outcomes.iter().enumerate().find_map(|(index, outcome)| {
        let Outcome::Error { plugin, message } = outcome else {
            return None;
        };
        let label = if plugin.is_empty() {
            "Plugin"
        } else {
            plugin.as_str()
        };
        // The SDK logs the explanation just before returning the ABI status.
        let detail = match outcomes[..index].last() {
            Some(Outcome::Log {
                plugin: owner,
                level,
                text,
            }) if owner == plugin
                && *level == blockloom_plugin_api::abi::LOG_ERROR
                && !text.trim().is_empty()
                && matches!(
                    message.as_str(),
                    "world.start: Error"
                        | "world.start: BadArgument"
                        | "world.start: Panicked"
                        | "world.start: VersionMismatch"
                ) =>
            {
                text
            }
            _ => message,
        };
        let line = format!("{label}\n{detail}");
        if line.chars().count() <= 480 {
            return Some(line);
        }
        // Keep the explanation at the front and the suggested fix at the end.
        let head = line.char_indices().nth(300)?.0;
        let tail = line.char_indices().rev().nth(175)?.0;
        Some(format!("{} … {}", &line[..head], &line[tail..]))
    })
}

#[cfg(feature = "plugins")]
fn applied(outcomes: Vec<Outcome>) -> Vec<Applied> {
    outcomes
        .into_iter()
        .map(|outcome| match outcome {
            Outcome::Log {
                plugin,
                level,
                text,
            } if level <= blockloom_plugin_api::abi::LOG_ERROR => {
                Applied::Error(format!("{plugin}: {text}"))
            }
            Outcome::Log { plugin, text, .. } => Applied::Log(format!("[{plugin}] {text}")),
            Outcome::Error { plugin, message } if plugin.is_empty() => Applied::Error(message),
            Outcome::Error { plugin, message } => Applied::Error(format!("{plugin}: {message}")),
            Outcome::Effect { plugin, effect } => match effect {
                Effect::Say { text } => Applied::Say(format!("[{plugin}] {text}")),
                Effect::Broadcast { message } => Applied::Broadcast(message),
                Effect::Error { message } => Applied::Error(format!("{plugin}: {message}")),
                Effect::Event { name, actor, args } => Applied::Event {
                    plugin,
                    name,
                    actor,
                    args: args.iter().map(event_arg).collect(),
                },
                Effect::Mesh(mesh) => Applied::Mesh { plugin, mesh },
                Effect::PreloadTiles { textures } => Applied::PreloadTiles(textures),
                Effect::MeshHandoff(change) => Applied::Handoff { plugin, change },
                Effect::RemoveMesh { name } => Applied::RemoveMesh { plugin, name },
                Effect::MeshUvs(change) => Applied::MeshUvs { plugin, change },
                Effect::MeshPose(pose) => Applied::MeshPose { plugin, pose },
                Effect::MeshMass(mass) => Applied::MeshMass { plugin, mass },
                Effect::MeshBeforeSolve { names } => Applied::MeshBeforeSolve { plugin, names },
                Effect::MeshJoint(joint) => Applied::MeshJoint { plugin, joint },
                Effect::RemoveMeshJoint { name } => Applied::RemoveMeshJoint { plugin, name },
                Effect::Pilot(effect) => Applied::Pilot { plugin, effect },
                Effect::Actor(change) => Applied::Actor(change),
                Effect::Backdrop(view) => Applied::Backdrop(Some((plugin, view))),
                Effect::RemoveBackdrop => Applied::Backdrop(None),
                Effect::MeshVisibility { name, visible } => Applied::MeshVisibility {
                    plugin,
                    name,
                    visible,
                },
                Effect::LodTiles(set) => Applied::LodTiles { plugin, set },
                Effect::CullCells(set) => Applied::CullCells { plugin, set },
                Effect::NavDirty { .. } => Applied::NavDirty,
                Effect::Instances(set) => Applied::Instances { plugin, set },
                Effect::RemoveInstances { name } => Applied::RemoveInstances { plugin, name },
                gpu => match gpu.gpu_command() {
                    Some(Ok(command)) => match command.check() {
                        Ok(()) => Applied::Gpu { plugin, command },
                        Err(e) => Applied::Error(format!("{plugin}: {e}")),
                    },
                    Some(Err(e)) => Applied::Error(format!("{plugin}: {e}")),
                    None => Applied::Error(format!("{plugin}: an effect the world cannot apply")),
                },
            },
        })
        .collect()
}

#[cfg(feature = "plugins")]
fn apply(engine: &mut Engine, outcomes: Vec<Applied>) {
    for mut outcome in outcomes {
        if engine.plugins.replica {
            match &mut outcome {
                Applied::Broadcast(_)
                | Applied::Event { .. }
                | Applied::MeshMass { .. }
                | Applied::MeshBeforeSolve { .. }
                | Applied::MeshJoint { .. }
                | Applied::RemoveMeshJoint { .. }
                | Applied::Pilot { .. }
                | Applied::Actor(_)
                | Applied::NavDirty => continue,
                Applied::Mesh { mesh, .. } => {
                    // The host solves dynamic bodies. Guests follow the resulting poses.
                    if let Some(body) = &mut mesh.data.body {
                        body.kinematic = true;
                    }
                }
                _ => {}
            }
        }
        match outcome {
            Applied::Log(text) | Applied::Say(text) => bridge::send(&RuntimeMessage::Say {
                actor: String::new(),
                text,
            }),
            Applied::Error(message) => bridge::send(&RuntimeMessage::Error {
                actor: String::new(),
                message,
            }),
            Applied::Broadcast(message) => engine.fire(Event::Message(message)),
            Applied::Event {
                plugin,
                name,
                actor,
                args,
            } => engine.fire(Event::Plugin {
                plugin,
                event: name,
                args,
                actor,
            }),
            Applied::Mesh { .. }
            | Applied::PreloadTiles(_)
            | Applied::MeshMass { .. }
            | Applied::MeshBeforeSolve { .. }
            | Applied::Handoff { .. }
            | Applied::MeshUvs { .. }
            | Applied::MeshVisibility { .. }
            | Applied::RemoveMesh { .. }
            | Applied::MeshPose { .. }
            | Applied::MeshJoint { .. }
            | Applied::RemoveMeshJoint { .. }
            | Applied::Pilot { .. }
            | Applied::Instances { .. }
            | Applied::RemoveInstances { .. }
                if !engine.project.active_scene().world.mode.is_3d() =>
            {
                bridge::send(&RuntimeMessage::Error {
                    actor: String::new(),
                    message: "a plugin drew a mesh, which only a 3D game can show".to_string(),
                });
            }
            Applied::PreloadTiles(paths) => engine.plugins.meshes.push(MeshOp::PreloadTiles(paths)),
            Applied::Mesh { plugin, mesh } => {
                engine.plugins.meshes.push(MeshOp::Put { plugin, mesh })
            }
            Applied::MeshBeforeSolve { plugin, names } => {
                engine.plugins.terrain_pending = true;
                engine
                    .plugins
                    .meshes
                    .push(MeshOp::BeforeSolve { plugin, names });
            }
            Applied::MeshMass { plugin, mass } => {
                engine.plugins.mass_pending = true;
                engine.plugins.meshes.push(MeshOp::Mass { plugin, mass });
            }
            Applied::Handoff { plugin, change } => engine
                .plugins
                .meshes
                .push(MeshOp::Handoff { plugin, change }),
            Applied::MeshVisibility {
                plugin,
                name,
                visible,
            } => engine.plugins.meshes.push(MeshOp::Visibility {
                plugin,
                name,
                visible,
            }),
            Applied::RemoveMesh { plugin, name } => {
                engine.plugins.meshes.push(MeshOp::Remove { plugin, name })
            }
            Applied::MeshUvs { plugin, change } => {
                engine.plugins.meshes.push(MeshOp::Uvs { plugin, change })
            }
            Applied::MeshPose { plugin, pose } => {
                engine.plugins.meshes.push(MeshOp::Pose { plugin, pose })
            }
            Applied::MeshJoint { plugin, joint } => {
                engine.plugins.joints.push(JointOp::Set { plugin, joint })
            }
            Applied::RemoveMeshJoint { plugin, name } => {
                engine.plugins.joints.push(JointOp::Remove { plugin, name })
            }
            Applied::Pilot { plugin, effect } => engine
                .plugins
                .pilots
                .push(PilotOp::Apply { plugin, effect }),
            Applied::Instances { plugin, set } => engine
                .plugins
                .meshes
                .push(MeshOp::Instances { plugin, set }),
            Applied::RemoveInstances { plugin, name } => engine
                .plugins
                .meshes
                .push(MeshOp::RemoveInstances { plugin, name }),
            Applied::LodTiles { plugin, set } => {
                engine.plugins.meshes.push(MeshOp::LodTiles { plugin, set })
            }
            Applied::CullCells { plugin, set } => engine
                .plugins
                .meshes
                .push(MeshOp::CullCells { plugin, set }),
            Applied::Actor(change) => engine.plugins.actors.push(change),
            Applied::Backdrop(view) => engine.plugins.backdrop = Some(view),
            Applied::NavDirty => engine.plugins.nav_dirty.set(true),
            Applied::Gpu { plugin, command } => engine.plugins.gpu.push((plugin, command)),
        }
    }
}

/// What a plugin's event carries for a hat's slot to match, as text.
#[cfg(feature = "plugins")]
fn event_arg(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A plugin's share of the project: its records on actors and its resources.
#[cfg(feature = "plugins")]
fn records_for(engine: &Engine, plugin: &str, preview: bool) -> Value {
    let mut records = records_of(&engine.project, plugin, preview);
    if !preview
        && engine.project.living.enabled
        && engine
            .project
            .living
            .materials
            .as_ref()
            .is_some_and(|f| f.checkpoint_plugin == plugin)
    {
        records["material_checkpoint"] = json!(1);
        let field = engine.project.living.materials.as_ref().unwrap();
        if let Some((_, c)) = field.carried() {
            records["carried"] = json!({
                "owner":c.id, "capacity":c.capacity, "grams_per_unit":field.grams_per_drop
            });
        }
    }
    if engine.lan.is_plugin_server() {
        records["dedicated"] = Value::Bool(true);
    }
    records
}

/// A plugin's part of `project`, as `world.start` takes it.
#[cfg(feature = "plugins")]
pub(crate) fn records_of(
    project: &blockloom_core::project::Project,
    plugin: &str,
    preview: bool,
) -> Value {
    let records: Vec<Value> = project
        .actors
        .iter()
        .flat_map(|actor| {
            actor
                .components
                .plugin_records()
                .filter(|r| r.plugin == plugin)
                .map(|r| {
                    json!({
                        "actor": actor.id,
                        "type_id": r.type_id,
                        "schema_version": r.schema_version,
                        "payload": r.payload,
                        "position": actor.placement().position,
                        "moved_by": actor.components.moved_by(),
                    })
                })
        })
        .collect();
    let resources: Vec<Value> = project
        .plugin_resources
        .iter()
        .filter(|r| r.plugin == plugin)
        .map(|r| {
            json!({
                "type_id": r.type_id,
                "schema_version": r.schema_version,
                "payload": r.payload,
            })
        })
        .collect();
    json!({"records": records, "resources": resources, "preview": preview, "mode":project.active_scene().world.mode})
}

/// What a built game's player hosts, from the plugins its pack records and
/// the files the build copied beside it. Fails with every problem found; a
/// player that cannot load a plugin's code must not run the game without it.
pub fn shipped_loadout(
    game: &std::path::Path,
    plugins: &[blockloom_core::pack::PackedPlugin],
) -> Result<Loadout, Vec<String>> {
    #[cfg(feature = "plugins")]
    {
        use blockloom_plugin_host::shipped::{Shipped, shipped_loadout};
        let dirs: Vec<std::path::PathBuf> = plugins.iter().map(|p| game.join(&p.dir)).collect();
        let shipped: Vec<Shipped> = plugins
            .iter()
            .zip(&dirs)
            .map(|(p, dir)| Shipped {
                id: &p.id,
                dir,
                hash: &p.hash,
                files: &p.files,
            })
            .collect();
        #[cfg(target_arch = "wasm32")]
        let target = "wasm32-unknown-unknown";
        #[cfg(all(target_os = "android", target_arch = "aarch64"))]
        let target = "aarch64-linux-android";
        #[cfg(all(target_os = "android", target_arch = "x86_64"))]
        let target = "x86_64-linux-android";
        #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
        let target = blockloom_core::build::host().map_or("unknown", |t| t.triple);
        shipped_loadout(&shipped, target)
    }
    #[cfg(not(feature = "plugins"))]
    {
        let _ = game;
        match plugins.iter().find(|p| p.tier != "declarative") {
            Some(p) => Err(vec![format!(
                "{} has code, and this player was built without plugin support",
                p.id
            )]),
            None => Ok(Loadout::default()),
        }
    }
}

/// Publishes the navigation mesh for plugin queries (`nav.*` services).
pub fn publish_nav(nav: &crate::world::NavMesh) {
    #[cfg(feature = "plugins")]
    crate::plugin_services::publish_nav(nav);
    #[cfg(not(feature = "plugins"))]
    let _ = nav;
}

/// The services every module of this world is opened with: its project's
/// data, the player's saves and the run's diagnostics.
#[cfg(feature = "plugins")]
fn host_services(engine: &Engine) -> blockloom_plugin_host::services::HostServices {
    services(engine, false)
}

#[cfg(feature = "plugins")]
fn services(engine: &Engine, read_only: bool) -> blockloom_plugin_host::services::HostServices {
    use blockloom_plugin_api::data::DATA_DIR;
    use blockloom_plugin_host::storage::{BlobStore, DiskStore, PackStore};
    let mut host = blockloom_plugin_host::services::HostServices::new(env!("CARGO_PKG_VERSION"))
        .with_diagnostics(engine.plugins.diagnostics.clone())
        .with_provider(Arc::new(crate::plugin_services::WorldQueries));
    if let Some(dir) = engine.project_dir.as_deref() {
        let data = dir.join(DATA_DIR);
        // A built game's folder carries a pack; its data is shipped and fixed.
        let store: Arc<dyn BlobStore> = if blockloom_core::pack::pack_path(dir).is_file() {
            Arc::new(PackStore::open(data))
        } else {
            Arc::new(DiskStore::new(data, read_only))
        };
        host = host
            .with_project_store(store)
            .with_assets(dir.to_path_buf());
    }
    if read_only {
        return host.with_save_store(Arc::new(
            blockloom_plugin_host::storage::MemoryStore::read_only(Default::default()),
        ));
    }
    // The browser keeps plugin saves in localStorage beside the variable saves.
    #[cfg(target_arch = "wasm32")]
    let saves: Arc<dyn BlobStore> = {
        let prefix =
            crate::web::plugin_save_prefix_in(&engine.project.id, engine.save_branch.as_deref())
                .unwrap_or_else(|_| {
                    crate::web::plugin_save_prefix_in(&engine.project.id, None).unwrap()
                });
        Arc::new(blockloom_plugin_host::storage::KvStore::new(
            crate::web::LocalKv,
            prefix,
        ))
    };
    #[cfg(not(target_arch = "wasm32"))]
    let saves: Arc<dyn BlobStore> =
        match save_dir_for(&engine.project.id, engine.save_branch.as_deref()) {
            Ok(dir) => Arc::new(DiskStore::new(dir, false)),
            Err(err) => {
                tracing::warn!("Refusing invalid plugin save branch: {err}");
                Arc::new(blockloom_plugin_host::storage::MemoryStore::default())
            }
        };
    host.with_save_store(saves)
}

/// Where a project's plugin saves live, beside its variable saves. Branch
/// runs (`branch = Some(...)`) get their own isolated directory.
#[cfg(all(feature = "plugins", not(target_arch = "wasm32")))]
fn save_dir_for(project_id: &str, branch: Option<&str>) -> Result<std::path::PathBuf, String> {
    #[cfg(target_os = "android")]
    {
        crate::android::plugin_save_dir_in(project_id, branch)
    }
    #[cfg(not(target_os = "android"))]
    {
        blockloom_core::save::plugin_save_dir_in(project_id, branch)
    }
}

/// Whether a run would open world modules: a loadout, in a build that
/// hosts plugins.
pub fn hosts_world(engine: &Engine) -> bool {
    cfg!(feature = "plugins") && !engine.plugins.loadout.plugins.is_empty()
}

/// The run begins: open the modules and tell each its records.
pub fn begin(engine: &mut Engine) {
    #[cfg(feature = "plugins")]
    {
        end(engine);
        if engine.plugins.loadout.is_empty() {
            return;
        }
        engine.plugins.diagnostics.reset();
        let world = WorldPlugins::load_with(&engine.plugins.loadout, &host_services(engine));
        install(engine, world);
    }
    #[cfg(not(feature = "plugins"))]
    let _ = engine;
}

/// Rebuild plugin-owned geometry and actor records when the scene changes.
pub fn scene_changed(engine: &mut Engine) {
    #[cfg(feature = "plugins")]
    if engine.plugins.replica {
        end(engine);
        return;
    }
    #[cfg(feature = "plugins")]
    if let Some(world) = engine.plugins.world.clone() {
        let recovering = engine
            .plugins
            .loadout
            .plugins
            .iter()
            .any(|p| !world.borrow().plugins().any(|id| id == p.id));
        if recovering {
            begin(engine);
            return;
        }
        // Stop hooks save the previous solver's committed state before the next epoch.
        let epoch = std::cell::OnceCell::new();
        let begin_epoch = || crate::mesh_installation::begin_scene(&engine.project);
        let outcomes = world.borrow_mut().restart_scene(&|plugin| {
            epoch.get_or_init(begin_epoch);
            records_for(engine, plugin, false)
        });
        epoch.get_or_init(begin_epoch);
        engine.plugins.start_error = start_error(&outcomes);
        engine.plugins.meshes.push(MeshOp::Clear);
        engine.plugins.joints.push(JointOp::Clear);
        engine.plugins.pilots.push(PilotOp::Clear);
        engine.plugins.gpu.clear();
        engine.plugins.actors.clear();
        engine.plugins.backdrop = Some(None);
        engine.plugins.gpu_clear = true;
        apply(engine, applied(outcomes));
    }
    #[cfg(not(feature = "plugins"))]
    let _ = engine;
}

/// Each hosted module's `sync.sections` answer for LAN guests, asked with
/// the `(generation, revision)` it last answered. A module without the op,
/// or one that fails, lands in `unsynced` and is not asked again this run.
#[cfg(all(feature = "plugins", feature = "multiplayer"))]
pub fn sync_sections(
    engine: &Engine,
    seen: &std::collections::BTreeMap<String, (u64, u64)>,
    unsynced: &mut std::collections::BTreeSet<String>,
) -> Vec<(String, Value)> {
    let Some(world) = &engine.plugins.world else {
        return Vec::new();
    };
    let mut world = world.borrow_mut();
    let plugins: Vec<String> = world.plugins().map(str::to_string).collect();
    let mut answers = Vec::new();
    for plugin in plugins {
        if unsynced.contains(&plugin) {
            continue;
        }
        let args = match seen.get(&plugin) {
            Some((generation, revision)) => json!({"generation":generation,"since":revision}),
            None => json!({}),
        };
        match world.query(&plugin, "sync.sections", &args) {
            Ok(answer) => answers.push((plugin, answer)),
            Err(e) => {
                if !e.contains("has no op") {
                    warn!("{plugin}: LAN sync stopped: {e}");
                }
                unsynced.insert(plugin);
            }
        }
    }
    answers
}

/// Asks a hosted module `op` directly, for tests that drive one.
#[cfg(all(test, feature = "plugins"))]
pub(crate) fn query_for_test(engine: &Engine, plugin: &str, op: &str, args: &Value) -> Value {
    let world = engine.plugins.world.as_ref().expect("plugins hosted");
    let answer = world.borrow_mut().query(plugin, op, args);
    answer.unwrap_or_else(|e| panic!("{op}: {e}"))
}

/// Acts through a hosted module and applies its effects, for tests that drive
/// one without a block canvas.
#[cfg(all(test, feature = "plugins"))]
pub(crate) fn act_for_test(
    engine: &mut Engine,
    plugin: &str,
    op: &str,
    args: Value,
) -> Vec<Outcome> {
    let world = engine.plugins.world.as_ref().expect("plugins hosted");
    let outcomes = world.borrow_mut().act(plugin, op, &args);
    apply(engine, applied(outcomes.clone()));
    outcomes
}

/// `act_for_test`, inside the authoritative physics query scope so a plugin
/// op that sweeps colliders sees the Rapier world.
#[cfg(all(test, feature = "plugins"))]
pub(crate) fn act_for_test_scoped(
    app: &mut App,
    plugin: &str,
    op: &str,
    args: Value,
) -> Vec<Outcome> {
    use bevy::ecs::system::RunSystemOnce;
    let input = (plugin.to_string(), op.to_string(), args);
    app.world_mut()
        .run_system_once_with(
            |In((plugin, op, args)): In<(String, String, Value)>,
             mut engine: NonSendMut<Engine>,
             queries: crate::queries::PhysicsAccess| {
                let world = engine.plugins.world.clone().expect("plugins hosted");
                let tick = engine.contact_ticks;
                let outcomes = queries.scope(tick, || world.borrow_mut().act(&plugin, &op, &args));
                apply(&mut engine, applied(outcomes.clone()));
                outcomes
            },
            input,
        )
        .expect("scoped plugin action system")
}

#[cfg(all(not(feature = "plugins"), feature = "multiplayer"))]
pub fn sync_sections(
    _: &Engine,
    _: &std::collections::BTreeMap<String, (u64, u64)>,
    _: &mut std::collections::BTreeSet<String>,
) -> Vec<(String, Value)> {
    Vec::new()
}

/// Invokes a Workbench cosmetic paint op (`paint_commit` / `paint_undo`) on a
/// hosted world plugin and routes its visual-only effects to the host.
#[cfg(any(feature = "workbench", all(test, feature = "plugins")))]
pub(crate) fn call_workbench_op(
    engine: &mut Engine,
    plugin: &str,
    op: &str,
    args: &Value,
) -> Result<Value, String> {
    #[cfg(feature = "plugins")]
    {
        if engine.plugins.replica {
            return Err("A guest cannot change a shared world: make the edit on its host".into());
        }
        let Some(world) = engine.plugins.world.clone() else {
            return Err(format!(
                "Plugin \"{plugin}\" is not loaded in this run: press Play with the plugin enabled"
            ));
        };
        let (answer, outcomes) = world.borrow_mut().act_with_answer(plugin, op, args)?;
        apply(engine, applied(outcomes));
        Ok(answer)
    }
    #[cfg(not(feature = "plugins"))]
    {
        let _ = (engine, plugin, op, args);
        Err("This runtime was built without plugin support: rebuild with plugins enabled".into())
    }
}

#[cfg(feature = "plugins")]
fn check_server(engine: &Engine, modules: &mut WorldPlugins) -> Result<(), String> {
    if let Some(why) = start_error(&modules.drain()) {
        return Err(format!(
            "{why}: install the matching server-capable package and rebuild"
        ));
    }
    for plugin in &engine.plugins.loadout.plugins {
        let id = &plugin.id;
        let caps = modules.query(id, "server.capabilities", &json!({}))
            .map_err(|why| format!("{id} cannot run on a dedicated host ({why}): install a server-capable package and rebuild"))?;
        if caps["version"] != 1 || caps["sections"] != "atomic" || caps["cpu"] != true {
            return Err(format!(
                "{id} lacks CPU simulation or atomic section sync: choose a server-compatible module"
            ));
        }
    }
    Ok(())
}

/// Pump authoritative streaming separately from camera and render hooks.
#[cfg(all(
    feature = "plugins",
    feature = "multiplayer",
    not(target_arch = "wasm32"),
    not(target_os = "android")
))]
pub(crate) fn server_step(engine: &mut Engine, dt: f64) -> Result<(), String> {
    let Some(world) = engine.plugins.world.clone() else {
        return Ok(());
    };
    world.borrow_mut().forget_reads();
    let input = json!({"tick":engine.plugins.ticks, "dt":dt});
    let ids: Vec<_> = world.borrow().plugins().map(str::to_string).collect();
    for plugin in ids {
        let (_, outcomes) = world
            .borrow_mut()
            .act_with_answer(&plugin, "server.step", &input)?;
        let effects = applied(outcomes);
        if let Some(why) = effect_error(&effects) {
            return Err(why.to_owned());
        }
        apply(engine, effects);
    }
    Ok(())
}

/// Starts the opened modules and hosts them for the run.
#[cfg(feature = "plugins")]
pub(crate) fn install(engine: &mut Engine, mut world: WorldPlugins) {
    crate::mesh_installation::begin_scene(&engine.project);
    if engine.lan.is_plugin_server()
        && let Err(why) = check_server(engine, &mut world)
    {
        engine.plugins.start_error = Some(why);
        return;
    }
    let started = world.start(&|plugin| records_for(engine, plugin, false));
    engine.plugins.start_error = start_error(&started);
    let world = Rc::new(RefCell::new(world));
    let reader = Rc::clone(&world);
    let guards_collision = engine.plugins.loadout.plugins.iter().any(|plugin| {
        plugin.id == "com.blockworked.voxel"
            && plugin
                .blocks
                .iter()
                .any(|block| block.type_id == "collision_ready")
    });
    sense::set_plugin_reader(Some(Box::new(move |plugin, block, args| {
        match read(&reader, plugin, block, args) {
            // A failed terrain module must keep its invokers held in place.
            Err(_)
                if guards_collision
                    && plugin == "com.blockworked.voxel"
                    && block == "collision_ready" =>
            {
                Ok(Evaluated::Bool(false))
            }
            answer => answer,
        }
    })));
    engine.plugins.world = Some(world);
    engine.plugins.ticks = 0;
    apply(engine, applied(started));
}

/// The editor sent a different loadout while a game runs: replace what
/// changed (see `WorldPlugins::reload`) and say what happened. `old` is the
/// loadout the run was started with, or last reloaded to.
pub fn reload(engine: &mut Engine, old: &Loadout) {
    #[cfg(feature = "plugins")]
    {
        use blockloom_plugin_api::compute::changed_kernel_owners;
        let host = &mut engine.plugins;
        let mut changed = changed_kernel_owners(&old.kernels, &host.loadout.kernels);
        for plugin in &old.plugins {
            if !host.loadout.plugins.contains(plugin) {
                changed.insert(plugin.id.clone());
            }
        }
        if !changed.is_empty() {
            host.gpu.retain(|(plugin, _)| !changed.contains(plugin));
            for op in &mut host.meshes {
                if let MeshOp::Put { plugin, mesh } = op
                    && changed.contains(plugin.as_str())
                {
                    mesh.data.gpu = None;
                }
            }
            host.gpu_reset.extend(changed);
        }
        let Some(world) = engine.plugins.world.clone() else {
            return;
        };
        if !engine.running
            || engine.plugins.replica
            || (old.plugins == engine.plugins.loadout.plugins
                && old.kernels == engine.plugins.loadout.kernels)
        {
            return;
        }
        let records = |plugin: &str| records_for(engine, plugin, false);
        let (outcomes, report) = {
            let Ok(mut world) = world.try_borrow_mut() else {
                return;
            };
            world.reload(old, &engine.plugins.loadout, &records)
        };
        engine.plugins.start_error = start_error(&outcomes);
        apply(engine, applied(outcomes));
        let mut lines = Vec::new();
        for id in &report.reloaded {
            let kept = if report.kept_state.contains(id) {
                ", keeping its state"
            } else {
                ""
            };
            lines.push(format!("[plugins] reloaded {id}{kept}"));
        }
        lines.extend(
            report
                .added
                .iter()
                .map(|id| format!("[plugins] started {id}")),
        );
        lines.extend(
            report
                .removed
                .iter()
                .map(|id| format!("[plugins] stopped {id}")),
        );
        for text in lines {
            bridge::send(&RuntimeMessage::Say {
                actor: String::new(),
                text,
            });
        }
        for (id, why) in report.restart_needed {
            bridge::send(&RuntimeMessage::Error {
                actor: String::new(),
                message: format!("{id} changed: {why}"),
            });
        }
    }
    #[cfg(not(feature = "plugins"))]
    let _ = (engine, old);
}

/// Hosts the plugins that draw a preview while nothing plays, so their meshes
/// show in the scene view. Called whenever the world is loaded, the loadout
/// changes or a run ends; the modules are kept while what they were started
/// from is unchanged. Hooks and blocks stay off: only the start is run.
pub fn preview(engine: &mut Engine) {
    #[cfg(feature = "plugins")]
    {
        if engine
            .plugins
            .preview_reads
            .as_ref()
            .is_some_and(|r| r.changed())
        {
            end(engine);
        }
        let host = host_services(engine);
        let started = engine.plugins.previews;
        preview_with(engine, |wanted| WorldPlugins::load_with(wanted, &host));
        if engine.plugins.previews != started {
            engine.plugins.preview_reads = Some(host.asset_reads());
        }
    }
    #[cfg(not(feature = "plugins"))]
    let _ = engine;
}

/// `preview`, with the way modules are opened handed in so a test can host
/// one without a package on disk.
#[cfg(feature = "plugins")]
fn preview_with(engine: &mut Engine, open: impl FnOnce(&Loadout) -> WorldPlugins) {
    {
        // A built game has no scene view: its run is all there is.
        if engine.running || engine.starting || engine.link.is_some() {
            return;
        }
        let plugins: Vec<_> = engine
            .plugins
            .loadout
            .plugins
            .iter()
            .filter(|p| p.preview)
            .cloned()
            .collect();
        let kernels = engine
            .plugins
            .loadout
            .kernels
            .iter()
            .filter(|k| plugins.iter().any(|p| p.id == k.plugin))
            .cloned()
            .collect();
        let wanted = Loadout {
            plugins,
            shaders: Vec::new(),
            kernels,
        };
        if wanted.is_empty() || !engine.project.active_scene().world.mode.is_3d() {
            if engine.plugins.previewing.is_some() {
                end(engine);
            }
            return;
        }
        let key = json!([
            &wanted,
            wanted
                .plugins
                .iter()
                .map(|p| records_for(engine, &p.id, true))
                .collect::<Vec<_>>()
        ])
        .to_string();
        if engine.plugins.previewing.as_deref() == Some(key.as_str()) {
            return;
        }
        end(engine);
        let mut world = open(&wanted);
        let started = world.start(&|plugin| records_for(engine, plugin, true));
        let ids: Vec<&str> = wanted.plugins.iter().map(|p| p.id.as_str()).collect();
        for message in choice_messages(&mut world, &ids) {
            bridge::send(&message);
        }
        engine.plugins.world = Some(Rc::new(RefCell::new(world)));
        engine.plugins.previewing = Some(key);
        engine.plugins.previews += 1;
        // A preview draws; what it says belongs to a run's log.
        let drawn = applied(started)
            .into_iter()
            .filter(|a| !matches!(a, Applied::Say(_) | Applied::Log(_) | Applied::Broadcast(_)))
            .collect();
        apply(engine, drawn);
    }
}

/// What each hosted plugin's `choices` op answers, as messages for the
/// editor. A module without one just offers none.
#[cfg(feature = "plugins")]
fn choice_messages(world: &mut WorldPlugins, plugins: &[&str]) -> Vec<RuntimeMessage> {
    plugins
        .iter()
        .filter_map(|id| {
            let choices = world.query(id, "choices", &json!({})).ok()?;
            choices.is_object().then(|| RuntimeMessage::PluginChoices {
                plugin: id.to_string(),
                choices,
            })
        })
        .collect()
}

/// A player closing its window can bypass the editor's Stop command.
#[cfg(feature = "plugins")]
pub(crate) fn end_on_exit(mut exit: MessageReader<AppExit>, mut engine: NonSendMut<Engine>) {
    if exit.read().next().is_some() {
        end(&mut engine);
    }
}

#[cfg(feature = "plugins")]
fn effect_error(effects: &[Applied]) -> Option<&str> {
    effects.iter().find_map(|effect| match effect {
        Applied::Error(message) => Some(message.as_str()),
        _ => None,
    })
}

/// The run ends: tell the modules, then unload them.
pub fn end(engine: &mut Engine) {
    engine.plugins.start_error = None;
    #[cfg(feature = "plugins")]
    if let Some(world) = engine.plugins.world.take() {
        // Reporters stop answering before the modules are told to stop.
        if !engine.plugins.replica {
            sense::set_plugin_reader(None);
        }
        let stopped = world.borrow_mut().stop();
        drop(world);
        engine.plugins.ticks = 0;
        engine.plugins.previewing = None;
        let stopped = applied(stopped);
        if engine.lan.is_plugin_server()
            && let Some(why) = effect_error(&stopped)
        {
            engine.lan.stop_error(why.to_owned());
        }
        apply(engine, stopped);
        engine.plugins.replica = false;
        engine.plugins.meshes.push(MeshOp::Clear);
        engine.plugins.joints.push(JointOp::Clear);
        engine.plugins.pilots.push(PilotOp::Clear);
        engine.plugins.gpu.clear();
        engine.plugins.actors.clear();
        engine.plugins.backdrop = Some(None);
        engine.plugins.gpu_clear = true;
    }
    #[cfg(not(feature = "plugins"))]
    let _ = engine;
}

/// Hands the compute engine's reports back: an error goes to the run log and
/// a finished read to the plugin that asked for it, as its `gpu.result` op.
#[cfg(feature = "plugins")]
pub fn gpu_reports(engine: &mut Engine, reports: Vec<blockloom_plugin_gpu::engine::Report>) {
    use blockloom_plugin_gpu::engine::Report;
    let Some(world) = engine.plugins.world.clone() else {
        return;
    };
    for report in reports {
        if engine.plugins.gpu_clear
            || !engine
                .plugins
                .world
                .as_ref()
                .is_some_and(|w| Rc::ptr_eq(w, &world))
        {
            break;
        }
        let outcomes = match report {
            Report::Error { plugin, message } => vec![Outcome::Error { plugin, message }],
            Report::Read {
                plugin,
                tag,
                buffer,
                offset,
                as_type,
                words,
            } => {
                if engine.plugins.gpu_reset.contains(&plugin)
                    || !world.borrow().gpu_allowed(&plugin)
                {
                    continue;
                }
                world
                    .borrow_mut()
                    .deliver_gpu(&plugin, &tag, &buffer, offset, as_type.json(&words))
            }
        };
        apply(engine, applied(outcomes));
    }
}

/// Answers a plugin reporter: slot values in as JSON, the module's `value`
/// out as the type the schema says it returns.
#[cfg(feature = "plugins")]
fn read(
    world: &Rc<RefCell<WorldPlugins>>,
    plugin: &str,
    block: &str,
    args: &[Evaluated],
) -> Result<Evaluated, String> {
    let mut world = world
        .try_borrow_mut()
        .map_err(|_| format!("{plugin}/{block} was asked while its plugin was busy"))?;
    let Some(slots) = world.block_slots(plugin, block) else {
        return Err(format!("{plugin}/{block} doesn't answer in this run"));
    };
    let json: Vec<Value> = slots
        .iter()
        .zip(args)
        .map(|(slot, value)| match (&slot.ty, value) {
            (FieldType::Actor, Evaluated::Text(name)) => {
                let id = sense::read(|s| {
                    if s.actors.contains_key(name) {
                        return Some(name.clone());
                    }
                    s.actors
                        .iter()
                        .filter(|(_, a)| a.name.eq_ignore_ascii_case(name))
                        .map(|(id, _)| id.clone())
                        .min()
                });
                Value::String(id.unwrap_or_else(|| name.clone()))
            }
            (_, value) => json_of(value),
        })
        .collect();
    let returns = world.returns(plugin, block).cloned();
    let actor = sense::current_actor().unwrap_or_default();
    let answer = world.read(plugin, block, &json, &actor)?;
    if let Some(
        schema @ (FieldType::List { .. } | FieldType::Struct { .. } | FieldType::Map { .. }),
    ) = &returns
    {
        let errors = schema.check_value(&answer);
        if !errors.is_empty() {
            return Err(format!(
                "{plugin}/{block} answered a value outside its reporter schema: {errors:?}"
            ));
        }
        return typed_from_json(&answer).map_err(|error| format!("{plugin}/{block} {error}"));
    }
    let value = evaluated_from_json(&answer).map_err(|e| format!("{plugin}/{block} {e}"))?;
    match (returns, &value) {
        (Some(FieldType::Bool), Evaluated::Bool(_)) => Ok(value),
        (Some(FieldType::Int { .. } | FieldType::Number { .. }), Evaluated::Number(_)) => Ok(value),
        (Some(FieldType::Bool | FieldType::Int { .. } | FieldType::Number { .. }), _) => Err(
            format!("{plugin}/{block} answered {answer}, which isn't what it reports"),
        ),
        (_, Evaluated::Number(n)) => Ok(Evaluated::Text(Evaluated::Number(*n).as_text())),
        _ => Ok(value),
    }
}

/// Where `actor` walks next on voxel ground toward `target`: the feet of
/// its next standing cell, or its current position while blocked.
/// `None` leaves navigation to the level.
pub fn voxel_walk_step(engine: &Engine, actor: &str, from: Vec3, target: [f32; 3]) -> Option<Vec3> {
    #[cfg(feature = "plugins")]
    {
        const VOXEL: &str = "com.blockworked.voxel";
        if !engine.plugins.loadout.plugins.iter().any(|p| p.id == VOXEL) {
            return None;
        }
        let world = engine.plugins.world.as_ref()?;
        let height = engine
            .actor(actor)
            .and_then(|a| a.components.character_controller())
            .map(|c| c.height);
        let input = serde_json::json!({
            "actor": actor,
            "x": from.x, "y": from.y, "z": from.z,
            "tx": target[0], "ty": target[1], "tz": target[2],
            "height": height,
        });
        let answer = world
            .try_borrow_mut()
            .ok()?
            .query(VOXEL, "walk_step", &input)
            .ok()?;
        if answer["blocked"] == true {
            return Some(from);
        }
        if answer["route"].as_bool() != Some(true) {
            return None;
        }
        let at = |k: &str| answer[k].as_f64().map(|v| v as f32);
        Some(Vec3::new(at("x")?, at("y")?, at("z")?))
    }
    #[cfg(not(feature = "plugins"))]
    {
        let _ = (engine, actor, from, target);
        None
    }
}

/// Whether the voxel world has yet to load the ground `actor` stands on or is
/// walking to.
pub fn voxel_unloaded(engine: &Engine, actor: &str, from: Vec3, target: Vec3) -> bool {
    #[cfg(feature = "plugins")]
    {
        const VOXEL: &str = "com.blockworked.voxel";
        if !engine.plugins.loadout.plugins.iter().any(|p| p.id == VOXEL) {
            return false;
        }
        let Some(world) = engine.plugins.world.as_ref() else {
            return false;
        };
        let input = serde_json::json!({
            "actor": actor,
            "x": from.x, "y": from.y + 0.5, "z": from.z,
            "tx": target.x, "ty": target.y, "tz": target.z,
        });
        world
            .try_borrow_mut()
            .ok()
            .and_then(|mut world| world.query(VOXEL, "walk_step", &input).ok())
            .is_some_and(|answer| answer["reason"] == "unloaded" || answer["reason"] == "collision")
    }
    #[cfg(not(feature = "plugins"))]
    {
        let _ = (engine, actor, from, target);
        false
    }
}

/// Casts the pointer's ray through a plugin tool's cast op in the hosted
/// module. A hit is the module's whole answer; a miss, or no module, is
/// nothing. `report` says whether a failing cast reaches the editor's log
/// (a click does, a hover every frame would flood it).
pub fn tool_cast(
    engine: &mut Engine,
    tool: &blockloom_protocol::PluginToolView,
    ray: Ray3d,
    report: bool,
) -> Option<Value> {
    #[cfg(feature = "plugins")]
    {
        if engine.running {
            return None;
        }
        let world = engine.plugins.world.clone()?;
        let origin = ray.origin;
        let dir = *ray.direction;
        let input = json!({
            "x": origin.x, "y": origin.y, "z": origin.z,
            "dx": dir.x, "dy": dir.y, "dz": dir.z,
            "reach": tool.reach,
        });
        let hit = world.borrow_mut().query(&tool.plugin, &tool.cast, &input);
        let hit = match hit {
            Ok(hit) => hit,
            Err(message) => {
                if report {
                    bridge::send(&RuntimeMessage::Error {
                        actor: String::new(),
                        message,
                    });
                }
                return None;
            }
        };
        (hit.get("hit").and_then(Value::as_bool) == Some(true)).then_some(hit)
    }
    #[cfg(not(feature = "plugins"))]
    {
        let _ = (engine, tool, ray, report);
        None
    }
}

/// What a plugin overlay draws right now: the hosted module's answer to
/// `overlay.<name>`, which only looks at the world. No module hosted is an
/// empty overlay.
pub fn overlay_shapes(
    engine: &mut Engine,
    view: &blockloom_protocol::PluginOverlayView,
    selected: Option<&str>,
    camera: [f32; 3],
) -> Result<Vec<blockloom_plugin_api::surfaces::Shape>, String> {
    #[cfg(feature = "plugins")]
    {
        let Some(world) = engine.plugins.world.clone() else {
            return Ok(Vec::new());
        };
        let input = json!({"selected": selected, "camera": camera});
        let op = format!("overlay.{}", view.overlay);
        let answer = world.borrow_mut().query(&view.plugin, &op, &input)?;
        blockloom_plugin_api::surfaces::parse_shapes(&answer)
            .map_err(|e| format!("{}/{}: {e}", view.plugin, view.overlay))
    }
    #[cfg(not(feature = "plugins"))]
    {
        let _ = (engine, view, selected, camera);
        Ok(Vec::new())
    }
}

/// Called with each status report: the plugins' own readings for the
/// profiler, and about once a second the whole diagnostics to the editor when
/// they changed.
pub fn report(engine: &mut Engine) -> Vec<(String, f64)> {
    #[cfg(feature = "plugins")]
    {
        if !engine.plugins.active() {
            return Vec::new();
        }
        engine.plugins.reports += 1;
        if engine.plugins.reports >= 5 {
            engine.plugins.reports = 0;
            let snapshot = engine.plugins.diagnostics.snapshot();
            let text = snapshot.to_string();
            if text != engine.plugins.reported {
                engine.plugins.reported = text;
                bridge::send(&RuntimeMessage::PluginDiagnostics { snapshot });
            }
        }
        engine.plugins.diagnostics.metrics()
    }
    #[cfg(not(feature = "plugins"))]
    {
        let _ = engine;
        Vec::new()
    }
}

/// A stroke of a plugin tool as the message the editor runs it from.
pub fn tool_stroke(
    tool: &blockloom_protocol::PluginToolView,
    hits: Vec<Value>,
) -> blockloom_protocol::RuntimeMessage {
    RuntimeMessage::PluginTool {
        plugin: tool.plugin.clone(),
        tool: tool.tool.clone(),
        hits,
        options: tool.options.clone(),
    }
}

/// The box a hit asks the editor to outline, in world units.
pub fn tool_outline(tool: &blockloom_protocol::PluginToolView, hit: &Value) -> Option<[f32; 6]> {
    blockloom_plugin_api::schema::box_at(hit, &tool.outline).map(|b| b.map(|n| n as f32))
}

/// Runs a plugin block here when its command is a module op; returns false
/// for the editor to run it (a block whose command edits the project).
pub fn run_block(
    engine: &mut Engine,
    actor: &str,
    plugin: &str,
    block: &str,
    args: &[Value],
) -> bool {
    #[cfg(feature = "plugins")]
    {
        if engine.plugins.previewing.is_some() || engine.plugins.replica {
            return false;
        }
        let Some(world) = engine.plugins.world.clone() else {
            return false;
        };
        let mut world = world.borrow_mut();
        if !world.has_block(plugin, block) {
            return false;
        }
        // An actor slot's text names an actor; the plugin gets its id.
        let slots = world.block_slots(plugin, block).unwrap_or_default();
        let args: Vec<Value> = slots
            .iter()
            .zip(args)
            .map(|(slot, value)| match (&slot.ty, value) {
                (blockloom_plugin_api::schema::FieldType::Actor, Value::String(name)) => {
                    let id = engine
                        .project
                        .actors
                        .iter()
                        .find(|a| a.id == *name)
                        .or_else(|| engine.project.actors.iter().find(|a| a.name == *name))
                        .map_or(name.clone(), |a| a.id.clone());
                    Value::String(id)
                }
                _ => value.clone(),
            })
            .chain(args.iter().skip(slots.len()).cloned())
            .collect();
        let outcomes = world.run_block(plugin, block, &args, actor);
        drop(world);
        apply(engine, applied(outcomes));
        true
    }
    #[cfg(not(feature = "plugins"))]
    {
        let _ = (engine, actor, plugin, block, args);
        false
    }
}

/// Hands the actors plugins moved to the tick's effects, where a script's own
/// moves go, so bodies and attached actors follow them the same way.
pub fn place_actors(
    mut engine: NonSendMut<Engine>,
    mut effects: ResMut<crate::engine::PendingEffects>,
) {
    #[cfg(feature = "plugins")]
    for change in std::mem::take(&mut engine.plugins.actors) {
        use blockloom_core::vm::Effect;
        if !engine.entities.contains_key(&change.actor) {
            bridge::send(&RuntimeMessage::Error {
                actor: String::new(),
                message: format!("a plugin moved {}, which is not in the scene", change.actor),
            });
            continue;
        }
        let actor = change.actor;
        if let Some(visible) = change.visible {
            effects.0.push(Effect::SetVisible {
                actor: actor.clone(),
                visible,
            });
        }
        if let Some(position) = change.position {
            effects.0.push(Effect::GoTo { actor, position });
        }
    }
    #[cfg(not(feature = "plugins"))]
    let _ = (&mut engine, &mut effects);
}

/// How long the fixed tick spends on plugin jobs, at most (one slice always runs).
#[cfg(feature = "plugins")]
const JOB_BUDGET_MS: f64 = 4.0;

#[cfg(feature = "plugins")]
fn perspective_view(
    pose: &GlobalTransform,
    projection: &PerspectiveProjection,
    size: Vec2,
) -> Value {
    json!({"position":pose.translation().to_array(),"forward":pose.forward().to_array(),
        "up":pose.up().to_array(),"viewport_width":size.x,"viewport_height":size.y,
        "fov_y":projection.fov.to_degrees()})
}

/// The system that runs one stage's hooks. Hooks wait while the game is
/// paused or not yet running, except the two stages that follow frames.
pub fn stage(
    stage: Stage,
) -> impl FnMut(
    NonSendMut<Engine>,
    Res<Time>,
    Option<Res<LodBridge>>,
    crate::queries::QueryAccess,
    Query<(&GlobalTransform, &Projection, &Camera), With<crate::world::WorldCamera>>,
    Option<Res<crate::xr::Headset>>,
) {
    move |mut engine: NonSendMut<Engine>,
          time: Res<Time>,
          lod: Option<Res<LodBridge>>,
          queries: crate::queries::QueryAccess,
          cameras: Query<
        (&GlobalTransform, &Projection, &Camera),
        With<crate::world::WorldCamera>,
    >,
          headset: Option<Res<crate::xr::Headset>>| {
        #[cfg(feature = "plugins")]
        {
            if engine.plugins.previewing.is_some() {
                if stage == Stage::Presentation
                    && let Some(world) = engine.plugins.world.clone()
                {
                    let outcomes = world
                        .borrow_mut()
                        .preview_frame(f64::from(time.delta_secs()));
                    apply(&mut engine, applied(outcomes));
                }
                return;
            }
            if !engine.plugins.active()
                || !engine.running
                || (engine.plugins.replica && stage != Stage::Presentation)
            {
                return;
            }
            let frame_stage = matches!(stage, Stage::RenderExtraction | Stage::Presentation);
            if engine.paused && !frame_stage {
                return;
            }
            if stage == Stage::FixedSimulation {
                engine.plugins.ticks += 1;
                engine.plugins.diagnostics.set_tick(engine.plugins.ticks);
            }
            let tick = engine.plugins.ticks;
            let dt = f64::from(time.delta_secs());
            let Some(world) = engine.plugins.world.clone() else {
                return;
            };
            let view = if stage == Stage::Presentation {
                cameras
                    .iter()
                    .find_map(|(pose, projection, camera)| {
                        let Projection::Perspective(projection) = projection else {
                            return None;
                        };
                        let size = camera.logical_viewport_size()?;
                        if !(camera.is_active || headset.is_some())
                            || size.x <= 0.0
                            || size.y <= 0.0
                        {
                            return None;
                        }
                        Some(perspective_view(pose, projection, size))
                    })
                    .unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            let outcomes = queries.scope(engine.contact_ticks, || {
                let mut world = world.borrow_mut();
                // What a reporter answered last step may have moved.
                if matches!(stage, Stage::Input | Stage::Presentation) {
                    world.forget_reads();
                }
                let feedback = lod
                    .as_ref()
                    .filter(|_| stage == Stage::Presentation)
                    .map(|lod| {
                        let mut active = cameras.iter().filter(|(_, _, c)| c.is_active);
                        let clip = active.next().map(|(pose, projection, _)| {
                            projection.get_clip_from_view() * pose.to_matrix().inverse()
                        });
                        let state = lod.0.lock().unwrap();
                        if active.next().is_none() && clip.is_some() && clip == state.clip {
                            state.feedback.clone()
                        } else {
                            Default::default()
                        }
                    })
                    .unwrap_or_default();
                let mut outcomes =
                    world.run_stage_with_lod_feedback(stage, tick, dt, view, &feedback);
                // Jobs get their slices once per fixed tick, after the hooks.
                if stage == Stage::FixedSimulation {
                    outcomes.extend(world.run_jobs(JOB_BUDGET_MS));
                }
                outcomes
            });
            apply(&mut engine, applied(outcomes));
        }
        #[cfg(not(feature = "plugins"))]
        let _ = (&mut engine, &time, &lod, &queries, &cameras, stage);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::InsertEngine;
    use blockloom_core::scene::Mode;
    #[test]
    #[cfg(feature = "plugins")]
    fn perspective_hooks_receive_world_pose_and_logical_viewport() {
        let pose = GlobalTransform::from(Transform::from_translation(Vec3::new(1.0, 2.0, 3.0)));
        let projection = PerspectiveProjection {
            fov: 60.0_f32.to_radians(),
            ..default()
        };
        let view = perspective_view(&pose, &projection, Vec2::new(1280.0, 720.0));
        assert_eq!(view["position"], json!([1.0, 2.0, 3.0]));
        assert_eq!(view["forward"], json!([0.0, 0.0, -1.0]));
        assert_eq!(view["up"], json!([0.0, 1.0, 0.0]));
        assert_eq!(view["viewport_width"], 1280.0);
        assert!((view["fov_y"].as_f64().unwrap() - 60.0).abs() < 0.001);
    }

    fn engine() -> Engine {
        let (_tx, rx) = std::sync::mpsc::channel();
        Engine::new(rx, Mode::TwoD)
    }

    #[test]
    fn a_run_with_no_plugin_code_does_nothing() {
        let mut engine = engine();
        begin(&mut engine);
        assert!(!engine.plugins.active());
        assert!(!run_block(&mut engine, "a", "p", "b", &[]));
        end(&mut engine);
    }

    #[test]
    fn stage_systems_run_without_modules() {
        let mut app = App::new();
        app.insert_non_send(engine())
            .init_resource::<Time>()
            .add_systems(
                Update,
                (stage(Stage::Input), stage(Stage::Presentation)).chain(),
            );
        app.update();
    }

    #[cfg(feature = "plugins")]
    #[test]
    fn gpu_effects_become_queued_commands_and_bad_ones_do_not() {
        use blockloom_plugin_api::compute::GpuCommand;
        let mut engine = engine();
        let effect = |effect| Outcome::Effect {
            plugin: "p".to_string(),
            effect,
        };
        let outcomes = vec![
            effect(Effect::GpuBuffer {
                name: "a".to_string(),
                words: 8,
            }),
            // Too many words for one buffer: refused before it is queued.
            effect(Effect::GpuBuffer {
                name: "b".to_string(),
                words: u32::MAX,
            }),
            effect(Effect::GpuFree {
                buffer: "a".to_string(),
            }),
        ];
        let applied = applied(outcomes);
        assert!(matches!(applied[1], Applied::Error(_)));
        apply(&mut engine, applied);
        assert_eq!(
            engine.plugins.gpu,
            vec![
                (
                    "p".to_string(),
                    GpuCommand::Buffer {
                        name: "a".to_string(),
                        words: 8
                    }
                ),
                (
                    "p".to_string(),
                    GpuCommand::Free {
                        buffer: "a".to_string()
                    }
                ),
            ]
        );
    }

    #[cfg(feature = "plugins")]
    #[test]
    fn a_moved_actor_joins_the_tick_s_effects_and_a_stranger_does_not() {
        use blockloom_core::vm::Effect as Act;
        use blockloom_plugin_api::backdrop::ActorChange;
        let mut host = engine();
        host.entities.insert("ship".into(), Entity::PLACEHOLDER);
        let change = |actor: &str| Outcome::Effect {
            plugin: "p".into(),
            effect: Effect::Actor(ActorChange {
                actor: actor.into(),
                position: Some([1.0, 2.0, 3.0]),
                visible: Some(false),
            }),
        };
        apply(&mut host, applied(vec![change("ship"), change("nobody")]));
        let mut app = App::new();
        app.insert_non_send(host)
            .init_resource::<crate::engine::PendingEffects>()
            .add_systems(Update, place_actors);
        app.update();
        let effects = &app.world().resource::<crate::engine::PendingEffects>().0;
        assert!(matches!(
            effects.as_slice(),
            [
                Act::SetVisible { visible: false, .. },
                Act::GoTo {
                    position: [1.0, 2.0, 3.0],
                    ..
                }
            ]
        ));
    }

    #[cfg(feature = "plugins")]
    #[test]
    fn a_world_without_a_renderer_takes_the_commands_and_says_so() {
        use blockloom_plugin_api::compute::GpuCommand;
        let mut app = App::new();
        let mut host = engine();
        host.plugins.gpu.push((
            "p".to_string(),
            GpuCommand::Free {
                buffer: "a".to_string(),
            },
        ));
        app.insert_non_send(host);
        crate::plugin_compute::register(&mut app);
        app.update();
        assert!(
            app.world_mut()
                .non_send_mut::<Engine>()
                .plugins
                .gpu
                .is_empty()
        );
        let link = app.world().resource::<crate::plugin_compute::ComputeLink>();
        assert_eq!(link.available(), Some(false));
    }

    /// An engine plugin's linked module loads from a loadout with no library
    /// or wasm on disk: what VOXEL is in a project runtime.
    #[cfg(feature = "plugins")]
    #[test]
    fn a_linked_module_hosts_from_the_loadout() {
        use blockloom_plugin_api::loadout::{CodeRuntime, LinkedModule, Loadout, LoadoutPlugin};
        use blockloom_plugin_api::record::PluginRecord;

        const ID: &str = "com.blockworked.voxel";
        let linked = |plugin: &str| LoadoutPlugin {
            id: plugin.to_string(),
            runtime: CodeRuntime::Linked(LinkedModule {
                plugin: plugin.to_string(),
                hash: "h".into(),
                capabilities: Default::default(),
            }),
            hooks: vec![],
            blocks: vec![],
            preview: false,
            nodes: vec![],
        };
        let loadout = Loadout {
            plugins: vec![linked(ID), linked("com.example.not-linked")],
            ..Loadout::default()
        };
        crate::api::link_plugin(ID, blockloom_voxel::blockloom_plugin_entry_v1);
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.project.plugin_resources.push(PluginRecord::new(
            ID,
            "world",
            1,
            json!({"preset": "flat", "size": [32, 16, 32]}),
        ));
        let world = WorldPlugins::load(&loadout, "0.0.1");
        // A plugin the runtime doesn't link says so instead of loading.
        assert_eq!(world.plugins().collect::<Vec<_>>(), vec![ID]);
        install(&mut engine, world);
        assert!(
            engine
                .plugins
                .start_error
                .as_deref()
                .unwrap()
                .contains("com.example.not-linked")
        );
        let ops = &engine.plugins.meshes;
        let puts = ops.iter().filter(|op| matches!(op, MeshOp::Put { .. }));
        assert_eq!(puts.count(), 4);
        // The cave masks for those tiles ride along.
        assert!(ops.iter().any(|op| matches!(op, MeshOp::CullCells { .. })));
        end(&mut engine);
        assert!(engine.plugins.start_error.is_none());

        let loadout = Loadout {
            plugins: vec![linked(ID)],
            ..Loadout::default()
        };
        engine.project.plugin_resources[0] = PluginRecord::new(
            ID,
            "world",
            1,
            json!({"preset":"flat","size":[32, 16, 32],"save_slot":"../bad"}),
        );
        install(&mut engine, WorldPlugins::load(&loadout, "0.0.1"));
        let error = engine.plugins.start_error.as_deref().unwrap();
        assert!(error.contains("slot"), "{error}");
        end(&mut engine);
    }

    #[cfg(feature = "plugins")]
    #[test]
    fn start_failure_reaches_the_local_view_without_an_editor_and_clears_on_retry() {
        let mut app = App::new();
        let (_, rx) = std::sync::mpsc::channel();
        app.insert_non_send(Engine::new(rx, Mode::ThreeD))
            .init_resource::<Assets<Font>>()
            .add_systems(Update, crate::overlay::update_status);
        let messages = |app: &mut App| {
            app.update();
            let w = app.world_mut();
            w.query_filtered::<&Text, With<crate::overlay::OverlayText>>()
                .iter(w)
                .map(|t| t.0.clone())
                .collect::<Vec<_>>()
        };
        assert!(messages(&mut app).is_empty());
        let log = Outcome::Log {
            plugin: "demo".into(),
            level: blockloom_plugin_api::abi::LOG_ERROR,
            text: "The plugin logged an error".into(),
        };
        assert!(start_error(std::slice::from_ref(&log)).is_none());
        for owner in ["demo", "other"] {
            let status = Outcome::Error {
                plugin: owner.into(),
                message: "world.start: Error".into(),
            };
            let outcomes = [
                Outcome::Log {
                    plugin: "demo".into(),
                    level: blockloom_plugin_api::abi::LOG_ERROR,
                    text: "Bad save: restore the old recipe".into(),
                },
                status,
            ];
            assert_eq!(
                start_error(&outcomes).unwrap(),
                if owner == "demo" {
                    "demo\nBad save: restore the old recipe"
                } else {
                    "other\nworld.start: Error"
                }
            );
        }
        let fail = |app: &mut App, message| {
            app.world_mut().non_send_mut::<Engine>().plugins.start_error =
                start_error(&[Outcome::Error {
                    plugin: "demo".into(),
                    message,
                }]);
        };
        fail(&mut app, "Save incompatible: choose another slot".into());
        assert_eq!(
            messages(&mut app),
            ["demo\nSave incompatible: choose another slot"]
        );
        fail(
            &mut app,
            format!("Bad preset {}: restore the preset", "ñ".repeat(800)),
        );
        let shown = messages(&mut app);
        assert_eq!(shown.len(), 1);
        assert!(shown[0].chars().count() <= 480);
        assert!(shown[0].starts_with("demo\nBad preset "));
        assert!(shown[0].ends_with(": restore the preset"));
        end(&mut app.world_mut().non_send_mut::<Engine>());
        assert!(messages(&mut app).is_empty());
    }

    /// A mob told to navigate on VOXEL ground walks round a wall the baked
    /// navmesh never saw, and one off that ground gets no voxel step.
    #[cfg(feature = "plugins")]
    #[test]
    fn a_mob_walks_a_voxel_route_round_a_wall() {
        use blockloom_plugin_api::loadout::{CodeRuntime, LinkedModule, Loadout, LoadoutPlugin};
        use blockloom_plugin_api::record::PluginRecord;

        const ID: &str = "com.blockworked.voxel";
        let loadout = Loadout {
            plugins: vec![LoadoutPlugin {
                id: ID.to_string(),
                runtime: CodeRuntime::Linked(LinkedModule {
                    plugin: ID.to_string(),
                    hash: "h".into(),
                    capabilities: Default::default(),
                }),
                hooks: vec![],
                blocks: vec![],
                preview: false,
                nodes: vec![],
            }],
            ..Loadout::default()
        };
        crate::api::link_plugin(ID, blockloom_voxel::blockloom_plugin_entry_v1);
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.project.plugin_resources.push(PluginRecord::new(
            ID,
            "world",
            1,
            json!({"preset": "flat", "size": [32, 16, 32]}),
        ));
        engine.plugins.loadout = loadout.clone();
        install(&mut engine, WorldPlugins::load(&loadout, "0.0.1"));
        let world = engine.plugins.world.clone().unwrap();
        let top = world
            .borrow_mut()
            .query(ID, "height", &json!({"x": 4, "z": 4}))
            .unwrap()["height"]
            .as_i64()
            .unwrap();
        // A wall across x = 16 with a gap at z 28 to 31.
        world.borrow_mut().act(
            ID,
            "fill",
            &json!({"x1": 16, "y1": top + 1, "z1": 0, "x2": 16, "y2": top + 3, "z2": 27,
                "material": "stone"}),
        );
        let feet = top as f32 + 1.0;
        let target = [24.5, feet, 4.5];
        let mut at = Vec3::new(4.5, feet + 0.9, 4.5);
        let mut through_gap = false;
        for _ in 0..200 {
            let spot = voxel_walk_step(&engine, "mob", at, target).expect("a voxel step");
            assert_eq!(spot.y, feet);
            if (at - Vec3::new(spot.x, at.y, spot.z)).length() < 1e-3 {
                break;
            }
            at = Vec3::new(spot.x, at.y, spot.z);
            assert!(at.x != 16.5 || at.z >= 28.0, "walked into the wall at {at}");
            through_gap |= at.x == 16.5;
        }
        assert!(through_gap);
        assert_eq!([at.x, at.z], [24.5, 4.5]);
        assert_eq!(
            voxel_walk_step(&engine, "mob", Vec3::new(4.5, 15.5, 4.5), target),
            None
        );
    }

    /// A real voxel module, through the effect path to meshes in the ECS.
    #[cfg(feature = "plugins")]
    #[test]
    fn a_voxel_world_becomes_solid_meshes() {
        use crate::plugin_meshes::{PluginMesh, PluginMeshes, sync};
        use bevy_rapier3d::prelude as rp;
        use blockloom_plugin_api::record::PluginRecord;
        use blockloom_plugin_host::module::CodeModule;
        use blockloom_plugin_host::native::NativeModule;
        use blockloom_plugin_host::world::Preloaded;

        const ID: &str = "com.blockworked.voxel";
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.project.plugin_resources.push(PluginRecord::new(
            ID,
            "world",
            1,
            json!({"preset": "flat", "size": [32, 16, 32]}),
        ));
        let module = unsafe {
            NativeModule::from_entry(
                blockloom_voxel::blockloom_plugin_entry_v1,
                Default::default(),
                blockloom_plugin_host::native::default_services("0.0.1".to_string()),
            )
        }
        .unwrap();
        let world = WorldPlugins::with_modules(vec![Preloaded {
            id: ID.to_string(),
            module: CodeModule::Native(module),
            hooks: vec![],
            blocks: vec![],
        }])
        .unwrap();
        install(&mut engine, world);
        assert!(engine.plugins.active());
        // A flat 32x16x32 world is four chunks with ground in each.
        let puts = engine.plugins.meshes.iter();
        assert_eq!(
            puts.filter(|op| matches!(op, MeshOp::Put { .. })).count(),
            4
        );

        let mut app = App::new();
        app.insert_engine(engine)
            .init_resource::<PluginMeshes>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(Update, sync);
        app.update();
        let drawn = app
            .world_mut()
            .query_filtered::<&Transform, (With<PluginMesh>, With<rp::Collider>)>()
            .iter(app.world())
            .count();
        assert_eq!(drawn, 4);

        // The run ending takes them all away again.
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        end(&mut engine);
        assert!(!engine.plugins.active());
        app.update();
        assert!(app.world().resource::<PluginMeshes>().is_empty());
    }

    /// A native VOXEL slab at a nonzero origin collides with the level's
    /// queries and holds a character capsule, unlike solid:false; an ordinary
    /// static floor is the positive control for the same orbit.
    #[cfg(feature = "plugins")]
    #[test]
    fn a_native_voxel_floor_hits_rays_and_holds_a_capsule() {
        use bevy::ecs::system::RunSystemOnce;
        use blockloom_core::physics::controller::CharacterControllerSpec;
        use blockloom_core::physics::motor::CharacterMotorSpec;
        use blockloom_core::physics::query::{QueryFilter, QueryRequest, QueryService};
        use blockloom_core::physics::{ColliderShape, ColliderSpec};
        use blockloom_core::project::{Actor, Project};
        use blockloom_core::scene::Visual;
        use blockloom_plugin_api::loadout::{CodeRuntime, LinkedModule, Loadout, LoadoutPlugin};
        use blockloom_plugin_api::record::PluginRecord;

        const ID: &str = "com.blockworked.voxel";
        const FLOOR_Y: f32 = 21.0;
        const LANDED_Y: f32 = 21.98;

        #[derive(Clone, Copy)]
        enum Floor {
            Voxel(bool),
            Static,
        }

        fn project(floor: Floor) -> Project {
            let mut project = Project::starter("voxel floor", Mode::ThreeD);
            project.active_scene_mut().actors.clear();
            let player = project.add_actor(Actor::new(
                "Player",
                Visual::Capsule {
                    color: "#ffffff".into(),
                    radius: 0.4,
                    height: 1.8,
                },
            ));
            let library = project.physics.materials.clone();
            let scene = project.active_scene_mut();
            let actor = scene.actors.iter_mut().find(|a| a.id == player).unwrap();
            actor.components.placement_mut().position = [108.0, 23.3, 208.0];
            let mut controller = CharacterControllerSpec::default();
            controller.radius = 0.4;
            controller.height = 1.8;
            scene
                .set_character_controller(&player, controller, &library)
                .unwrap();
            scene
                .set_character_motor(
                    &player,
                    CharacterMotorSpec::for_mode(Mode::ThreeD),
                    &library,
                )
                .unwrap();
            match floor {
                Floor::Voxel(solid) => project.plugin_resources.push(PluginRecord::new(
                    ID,
                    "world",
                    1,
                    json!({
                        "preset": "empty",
                        "size": [16, 8, 16],
                        "min_cell": [0, 0, 0],
                        "seed": 73491,
                        "voxel_size": 1.0,
                        "origin": [100.0, 20.0, 200.0],
                        "solid": solid,
                        "streamed": false,
                        "lighting": false,
                        "ticks": false,
                        "edits": ["fill 4 0 4 11 0 11 stone"],
                    }),
                )),
                Floor::Static => {
                    let floor = project.add_actor(Actor::new(
                        "Static floor",
                        Visual::Cuboid {
                            color: "#808080".into(),
                            size: [8.0, 1.0, 8.0],
                        },
                    ));
                    let library = project.physics.materials.clone();
                    let scene = project.active_scene_mut();
                    let actor = scene.actors.iter_mut().find(|a| a.id == floor).unwrap();
                    actor.components.placement_mut().position = [108.0, 20.5, 208.0];
                    scene
                        .add_collider(
                            &floor,
                            ColliderSpec::new(ColliderShape::Box {
                                size: [8.0, 1.0, 8.0],
                            }),
                            &library,
                        )
                        .unwrap();
                }
            }
            project
        }

        fn play(floor: Floor) -> (App, Entity) {
            let project = project(floor);
            let player = project
                .actors
                .iter()
                .find(|a| a.name == "Player")
                .unwrap()
                .id
                .clone();
            let (_tx, rx) = std::sync::mpsc::channel();
            let mut engine = Engine::new(rx, Mode::ThreeD);
            engine.project = project;
            if matches!(floor, Floor::Voxel(_)) {
                crate::api::link_plugin(ID, blockloom_voxel::blockloom_plugin_entry_v1);
                engine.plugins.loadout = Loadout {
                    plugins: vec![LoadoutPlugin {
                        id: ID.to_string(),
                        runtime: CodeRuntime::Linked(LinkedModule {
                            plugin: ID.to_string(),
                            hash: "test".into(),
                            capabilities: Default::default(),
                        }),
                        hooks: vec![],
                        blocks: vec![],
                        preview: false,
                        nodes: vec![],
                    }],
                    ..Loadout::default()
                };
            }
            let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
            app.init_resource::<crate::plugin_meshes::PluginMeshes>()
                .init_resource::<Assets<StandardMaterial>>()
                .add_systems(Update, crate::plugin_meshes::sync);
            for _ in 0..180 {
                app.update();
            }
            let entity = app.world().non_send::<Engine>().entities[&player];
            (app, entity)
        }

        fn ray(app: &mut App) -> blockloom_core::physics::query::QueryOutcome {
            let request = QueryRequest::Ray {
                from: [105.0, 25.0, 208.0],
                to: [105.0, 15.0, 208.0],
                all: false,
            };
            app.world_mut()
                .run_system_once(move |world: crate::queries::d3::World3| {
                    world.service().run(&request, &QueryFilter::default(), 8)
                })
                .unwrap()
        }

        let (mut app, entity) = play(Floor::Voxel(true));
        let hit = ray(&mut app);
        assert!(hit.error.is_none(), "{:?}", hit.error);
        assert_eq!(hit.hits.len(), 1, "{hit:?}");
        assert!((hit.hits[0].point[1] - FLOOR_Y).abs() < 1e-3, "{hit:?}");
        assert!(hit.hits[0].normal[1] > 0.99, "{hit:?}");
        let y = app.world().get::<Transform>(entity).unwrap().translation.y;
        assert!((y - LANDED_Y).abs() < 0.03, "capsule landed at {y}");
        for _ in 0..120 {
            app.update();
        }
        let stayed = app.world().get::<Transform>(entity).unwrap().translation.y;
        assert!((stayed - y).abs() < 0.02, "capsule drifted {y} -> {stayed}");

        let (mut control, control_entity) = play(Floor::Static);
        let hit = ray(&mut control);
        assert_eq!(hit.hits.len(), 1, "{hit:?}");
        assert!((hit.hits[0].point[1] - FLOOR_Y).abs() < 1e-3, "{hit:?}");
        let y = control
            .world()
            .get::<Transform>(control_entity)
            .unwrap()
            .translation
            .y;
        assert!((y - LANDED_Y).abs() < 0.03, "control landed at {y}");

        let (mut open, open_entity) = play(Floor::Voxel(false));
        let hit = ray(&mut open);
        assert!(hit.hits.is_empty(), "solid:false blocked a ray: {hit:?}");
        let y = open
            .world()
            .get::<Transform>(open_entity)
            .unwrap()
            .translation
            .y;
        assert!(y < 15.0, "solid:false held the capsule at {y}");
    }

    #[cfg(feature = "plugins")]
    #[test]
    fn a_menu_scene_switch_republishes_voxel_terrain() {
        use crate::plugin_meshes::{PluginMesh, PluginMeshes, sync};
        use bevy_rapier3d::prelude as rp;
        use blockloom_core::{project::Scene, scene::Mode};
        use blockloom_plugin_api::record::PluginRecord;
        use blockloom_plugin_host::{module::CodeModule, native::NativeModule, world::Preloaded};

        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::TwoD);
        engine.project.scenes[0].name = "Menu".into();
        engine.project.scenes.push(Scene::new("Game", Mode::ThreeD));
        engine.project.plugin_resources.push(PluginRecord::new(
            "com.blockworked.voxel",
            "world",
            1,
            json!({"preset":"flat", "size":[32,16,32]}),
        ));
        let module = unsafe {
            NativeModule::from_entry(
                blockloom_voxel::blockloom_plugin_entry_v1,
                Default::default(),
                blockloom_plugin_host::native::default_services("0.0.1".into()),
            )
        }
        .unwrap();
        let world = WorldPlugins::with_modules(vec![Preloaded {
            id: "com.blockworked.voxel".into(),
            module: CodeModule::Native(module),
            hooks: vec![],
            blocks: vec![],
        }])
        .unwrap();
        install(&mut engine, world);
        assert!(engine.plugins.meshes.is_empty());
        let mut app = App::new();
        app.insert_engine(engine)
            .init_resource::<PluginMeshes>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_systems(
                Update,
                (
                    |mut engine: NonSendMut<Engine>,
                     actors: Query<&Transform, With<crate::engine::ActorId>>| {
                        if engine.project.active_scene().name == "Menu" {
                            let _ = crate::world::perform_scene_switch(
                                &mut engine,
                                &actors,
                                "Game",
                                "none",
                                None,
                                0.0,
                            );
                        }
                    },
                    sync,
                )
                    .chain(),
            );
        app.update();
        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, (With<PluginMesh>, With<rp::Collider>)>()
                .iter(app.world())
                .count(),
            4
        );
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        end(&mut engine);
    }

    /// A voxel world whose `set_voxel` statement and a reporter that wrongly
    /// sets a cell both run its `set` op.
    #[cfg(feature = "plugins")]
    fn voxel_with_set_blocks() -> Engine {
        use blockloom_plugin_api::record::PluginRecord;
        use blockloom_plugin_host::{module::CodeModule, native::NativeModule, world::Preloaded};
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.project.plugin_resources.push(PluginRecord::new(
            "com.blockworked.voxel",
            "world",
            1,
            json!({"preset":"flat", "size":[32,16,32]}),
        ));
        let module = unsafe {
            NativeModule::from_entry(
                blockloom_voxel::blockloom_plugin_entry_v1,
                Default::default(),
                blockloom_plugin_host::native::default_services("0.0.1".into()),
            )
        }
        .unwrap();
        let slots = json!([
            {"name":"x","type":"int"}, {"name":"y","type":"int"},
            {"name":"z","type":"int"}, {"name":"material","type":"text"}
        ]);
        let blocks = vec![
            serde_json::from_value(json!({"type_id":"set_voxel","op":"set","slots":slots}))
                .unwrap(),
            serde_json::from_value(json!({
                "type_id":"set_and_tell","op":"set","slots":slots,"returns":{"type":"int"}
            }))
            .unwrap(),
        ];
        let world = WorldPlugins::with_modules(vec![Preloaded {
            id: "com.blockworked.voxel".into(),
            module: CodeModule::Native(module),
            hooks: vec![],
            blocks,
        }])
        .unwrap();
        install(&mut engine, world);
        engine.plugins.meshes.clear();
        engine
    }

    /// A script's `plugin_call` runs the block's op in the world, as the
    /// same block in the VM does, and what it changed is drawn again.
    #[cfg(feature = "plugins")]
    #[test]
    fn a_script_plugin_call_edits_the_world_and_redraws_it() {
        let mut engine = voxel_with_set_blocks();
        let get = |engine: &Engine| {
            query_for_test(
                engine,
                "com.blockworked.voxel",
                "get",
                &json!({"x":4,"y":2,"z":4}),
            )
        };
        let before = get(&engine);
        let mut asked = crate::script::Asked::default();
        asked.effects.push(blockloom_core::vm::Effect::PluginCall {
            actor: "a".into(),
            plugin: "com.blockworked.voxel".into(),
            block: "set_voxel".into(),
            args: vec![json!(4), json!(2), json!(4), json!("air")],
        });
        let mut out = Vec::new();
        crate::world::apply_script_asks(&mut engine, asked, &mut out);
        assert_ne!(get(&engine), before, "the cell never changed");
        assert!(
            engine
                .plugins
                .meshes
                .iter()
                .any(|op| matches!(op, MeshOp::Put { .. })),
            "the edited tile was never redrawn"
        );
    }

    /// A reporter that acts is an error, but its tiles still reach the world:
    /// the module has already cleared them as drawn.
    #[cfg(feature = "plugins")]
    #[test]
    fn a_reporter_that_acts_keeps_its_effects() {
        let engine = voxel_with_set_blocks();
        let world = engine.plugins.world.clone().unwrap();
        let mut world = world.borrow_mut();
        let args = [json!(4), json!(2), json!(4), json!("air")];
        let _ = world.read("com.blockworked.voxel", "set_and_tell", &args, "a");
        let pending = world.drain();
        assert!(
            pending.iter().any(|o| matches!(o, Outcome::Effect { .. })),
            "{pending:?}"
        );
        assert!(
            pending.iter().any(
                |o| matches!(o, Outcome::Error { message, .. } if message.contains("not act"))
            ),
            "{pending:?}"
        );
    }

    /// The scene view hosts a preview plugin while nothing plays, keeps it
    /// while nothing it was started from changes, and hands over to the run.
    #[cfg(feature = "plugins")]
    #[test]
    fn a_preview_plugin_draws_while_nothing_plays() {
        use blockloom_plugin_api::loadout::{CodeRuntime, LoadoutPlugin, NativeLibrary};
        use blockloom_plugin_api::record::PluginRecord;
        use blockloom_plugin_host::module::CodeModule;
        use blockloom_plugin_host::native::NativeModule;
        use blockloom_plugin_host::world::Preloaded;

        const ID: &str = "com.blockworked.voxel";
        let opened = std::cell::Cell::new(0);
        let open = |_: &Loadout| {
            opened.set(opened.get() + 1);
            let module = unsafe {
                NativeModule::from_entry(
                    blockloom_voxel::blockloom_plugin_entry_v1,
                    Default::default(),
                    blockloom_plugin_host::native::default_services("0.0.1".to_string()),
                )
            }
            .unwrap();
            WorldPlugins::with_modules(vec![Preloaded {
                id: ID.to_string(),
                module: CodeModule::Native(module),
                hooks: vec![],
                blocks: vec![],
            }])
            .unwrap()
        };
        let plugin = |preview| LoadoutPlugin {
            id: ID.to_string(),
            runtime: CodeRuntime::Native(NativeLibrary {
                path: "voxel".into(),
                hash: "h".into(),
                capabilities: Default::default(),
            }),
            hooks: vec![],
            blocks: vec![],
            preview,
            nodes: vec![],
        };
        let world = |size: u32| {
            PluginRecord::new(
                ID,
                "world",
                1,
                json!({"preset": "flat", "size": [size, 16, size]}),
            )
        };
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.project.plugin_resources.push(world(32));

        // A plugin that did not ask for a preview stays unloaded.
        engine.plugins.loadout.plugins = vec![plugin(false)];
        preview_with(&mut engine, open);
        assert!(!engine.plugins.active());
        assert!(!engine.plugins.previewing());
        assert_eq!(opened.get(), 0);

        // One that did draws its world, without saying anything.
        engine.plugins.loadout.plugins = vec![plugin(true)];
        preview_with(&mut engine, open);
        assert!(engine.plugins.active());
        let puts = engine.plugins.meshes.iter();
        assert_eq!(
            puts.filter(|op| matches!(op, MeshOp::Put { .. })).count(),
            4
        );
        assert_eq!(opened.get(), 1);
        // Hooks and blocks stay off: a preview is not a run.
        assert!(!run_block(&mut engine, "a", ID, "set_voxel", &[]));
        // Its block list reaches the editor's sourced choices.
        let world_plugins = engine.plugins.world.clone().unwrap();
        let messages = choice_messages(&mut world_plugins.borrow_mut(), &[ID]);
        let [RuntimeMessage::PluginChoices { plugin, choices }] = &messages[..] else {
            panic!("{messages:?}");
        };
        assert_eq!(plugin, ID);
        assert_eq!(choices["blocks"][0], "air");
        assert!(
            choices["blocks"]
                .as_array()
                .unwrap()
                .contains(&json!("stone"))
        );

        // A plugin tool's click casts through the hosted module.
        let tool = blockloom_protocol::PluginToolView {
            plugin: ID.to_string(),
            tool: "paint".to_string(),
            cast: "cast".to_string(),
            reach: 100.0,
            outline: "before_box".to_string(),
            drag: true,
            options: json!({"material": "wood"}),
        };
        let down = Ray3d::new(Vec3::new(5.5, 15.5, 5.5), Dir3::NEG_Y);
        let Some(hit) = tool_cast(&mut engine, &tool, down, true) else {
            panic!("a ray at the floor hits it");
        };
        assert!(hit["cell"].is_array() && hit["before"].is_array());
        // The empty cell above the floor is one cell wide.
        let outline = tool_outline(&tool, &hit).expect("the cast reports a box");
        assert!((outline[3] - outline[0] - 1.0).abs() < 1e-3);
        let RuntimeMessage::PluginTool { hits, options, .. } = tool_stroke(&tool, vec![hit]) else {
            panic!("a stroke is a plugin tool message");
        };
        assert_eq!(hits.len(), 1);
        assert_eq!(options["material"], "wood");
        let up = Ray3d::new(Vec3::new(5.5, 15.5, 5.5), Dir3::Y);
        assert!(tool_cast(&mut engine, &tool, up, true).is_none());

        // The same world again keeps the module.
        engine.plugins.meshes.clear();
        preview_with(&mut engine, open);
        assert_eq!(opened.get(), 1);
        assert!(engine.plugins.meshes.is_empty());

        // Editing the resource starts it over: the old meshes go, new ones come.
        engine.project.plugin_resources.clear();
        engine.project.plugin_resources.push(world(16));
        preview_with(&mut engine, open);
        assert_eq!(opened.get(), 2);
        assert!(engine.plugins.previewing());
        let clear = engine
            .plugins
            .meshes
            .iter()
            .position(|op| matches!(op, MeshOp::Clear))
            .unwrap();
        assert!(
            engine.plugins.meshes[..clear]
                .iter()
                .all(|op| matches!(op, MeshOp::Remove { .. }))
        );
        assert!(
            engine.plugins.meshes[clear + 1..]
                .iter()
                .all(|op| matches!(op, MeshOp::Put { .. } | MeshOp::CullCells { .. }))
        );
        assert_eq!(
            engine
                .plugins
                .meshes
                .iter()
                .filter(|op| matches!(op, MeshOp::Put { .. }))
                .count(),
            1
        );

        // A run in progress is left alone, and the plugin going takes it away.
        engine.running = true;
        engine.plugins.loadout.plugins.clear();
        preview_with(&mut engine, open);
        assert!(engine.plugins.active());
        engine.running = false;
        preview_with(&mut engine, open);
        assert!(!engine.plugins.active());
        assert!(!engine.plugins.previewing());
    }
}

#[cfg(all(test, feature = "plugins"))]
mod voxel_tests;

//! The plugins Loom's player links into itself, hosted as desktop Play hosts
//! them. A game carries only its plugins' records and the asset files they
//! read; the code is the player's own, so a pack can't bring code of its own.
//!
//! The world is opened when a scene starts, every module hook runs once per
//! tick in its stage, a plugin statement runs its op, a plugin reporter asks
//! its module through `sense`, and a module's effects come back as hats,
//! broadcasts, log lines and meshes the page draws.
use blockloom_core::{
    project::Project,
    sense,
    value::{Evaluated, evaluated_from_json, json_of, typed_from_json},
    vm::{Event, Vm},
};
use blockloom_plugin_api::{
    loadout::LoadoutBlock,
    mesh::{ColliderKind, MeshData},
    schema::{BlockKind, CommandAction, Contributions, FieldType, HookSchema, Stage},
};
use blockloom_plugin_host::{
    module::CodeModule,
    native::NativeModule,
    services::{HostServices, ServiceProvider},
    storage::MemoryStore,
    world::{Effect, Outcome, Preloaded, WorldPlugins},
};
use rapier3d::prelude::{
    Collider, ColliderBuilder, ColliderHandle, PhysicsWorld, TriMeshFlags, Vector,
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

pub(crate) const VOXEL: &str = "com.blockworked.voxel";
const LOOM: &str = "com.blockworked.loom";

/// The plugins this player links: id, entry and the schemas its package
/// declares, which say what its blocks and hooks are.
fn linked() -> [(
    &'static str,
    blockloom_plugin_api::abi::EntryFn,
    &'static str,
); 1] {
    [(
        VOXEL,
        blockloom_voxel::linked_entry,
        include_str!("../../../plugins/voxel/package/schemas/voxel.json"),
    )]
}

/// Ids of the plugins this player can host.
pub(crate) fn linked_ids() -> impl Iterator<Item = &'static str> {
    linked().into_iter().map(|(id, ..)| id)
}

thread_local! {
    /// Which world last installed the reporter reader, so an old preview
    /// closing after a new one opens leaves the new one's reader alone.
    static OWNER: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// The asset files the game carries, by path under `assets/`.
    static FILES: RefCell<BTreeMap<PathBuf, Vec<u8>>> = RefCell::default();
}

fn read_file(path: &Path) -> std::io::Result<Vec<u8>> {
    FILES
        .with(|files| files.borrow().get(path).cloned())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "not in the game"))
}

/// Hands the modules the files a game carries for them.
pub(crate) fn set_files(files: BTreeMap<String, Vec<u8>>) {
    blockloom_plugin_host::files::set_reader(read_file);
    FILES.with(|slot| *slot.borrow_mut() = files.into_iter().map(|(k, v)| (k.into(), v)).collect());
}

/// What a running world's queries answer for a module.
struct Queries;

impl ServiceProvider for Queries {
    fn call(&self, _plugin: &str, service: &str, input: &Value) -> Option<Result<Value, String>> {
        match service {
            "world.actor" => Some(Ok(sense::read(|s| {
                input["actor"]
                    .as_str()
                    .and_then(|id| s.actors.get(id))
                    .map_or(
                        json!({"found": false}),
                        |actor| json!({"found": true, "position": actor.position}),
                    )
            }))),
            "world.mesh_pose" => Some(Ok(Value::Null)),
            _ => None,
        }
    }
}

/// A module's blocks whose commands are module ops, and its hooks, from the
/// schemas its package declares (as the editor's loadout reads them).
fn contributions(schema: &str) -> (Vec<LoadoutBlock>, Vec<HookSchema>) {
    let Ok(contributions) = serde_json::from_str::<Contributions>(schema) else {
        return (vec![], vec![]);
    };
    let blocks = contributions
        .blocks
        .iter()
        .filter(|b| matches!(b.kind, BlockKind::Statement | BlockKind::Reporter))
        .filter_map(|b| {
            let command = contributions.command(b.command.as_deref()?)?;
            let CommandAction::Module { op } = &command.action else {
                return None;
            };
            Some(LoadoutBlock {
                type_id: b.type_id.clone(),
                op: op.clone(),
                slots: b.slots.clone(),
                wants_actor: command.args.iter().any(|a| a.name == "actor"),
                returns: b.returns.clone(),
            })
        })
        .collect();
    (blocks, contributions.hooks)
}

/// The plugins a project's records, resources and blocks name.
pub(crate) fn used(project: &Project) -> BTreeSet<String> {
    let mut ids = project.plugin_ids();
    ids.extend(project.plugin_resources.iter().map(|r| r.plugin.clone()));
    ids.extend(project.plugin_blocks().into_iter().map(|b| b.plugin));
    // Loom's own records are the page's: its library and meshes.
    ids.remove(LOOM);
    ids
}

/// An asset file's id, `asset-` and 32 hex digits, as the exporter names
/// each file a plugin record or block set refers to.
fn asset_id(s: &str) -> bool {
    s.strip_prefix("asset-")
        .is_some_and(|h| h.len() == 32 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

thread_local! {
    /// Files the page handed over before starting the player, by Library id.
    static GIVEN: std::cell::RefCell<BTreeMap<String, Vec<u8>>> =
        const { std::cell::RefCell::new(BTreeMap::new()) };
}

/// Hands the player one packed file's bytes before a `Preview` starts. The
/// page keeps a game's files beside its scene data, so they reach the player
/// this way rather than inside the project text; the next `Preview` takes
/// them, and only the ones its Library lists.
#[wasm_bindgen::prelude::wasm_bindgen(js_name = addFile)]
pub fn add_file(id: &str, bytes: &[u8]) -> Result<(), wasm_bindgen::JsValue> {
    GIVEN.with(|given| {
        let mut given = given.borrow_mut();
        if !asset_id(id) || bytes.len() > 16 << 20 || (given.len() >= 32 && !given.contains_key(id))
        {
            return Err("Invalid game file: export the game again".into());
        }
        given.insert(id.to_string(), bytes.to_vec());
        Ok(())
    })
}

/// The files a game carries for its plugins and scripts: Library items whose
/// id is an asset id, their bytes in hex chunks or handed over with
/// [`add_file`]. A module reads each one at `assets/<id>`, the path its
/// records and block sets were rewritten to.
pub(crate) fn files(project: &Project) -> BTreeMap<String, Vec<u8>> {
    let mut given = GIVEN.with(|given| std::mem::take(&mut *given.borrow_mut()));
    let mut files = BTreeMap::new();
    let Some(items) = project
        .plugin_resources
        .iter()
        .find(|r| r.plugin == LOOM && r.type_id == "Library")
        .and_then(|r| r.payload.as_object())
    else {
        return files;
    };
    for (id, item) in items.iter().filter(|(id, _)| asset_id(id)) {
        if let Some(bytes) = given.remove(id.as_str()) {
            files.insert(format!("assets/{id}"), bytes);
            continue;
        }
        let Some(chunks) = item["data"].as_array() else {
            continue;
        };
        let mut bytes = Vec::new();
        let whole = chunks.iter().all(|chunk| {
            chunk
                .as_str()
                .is_some_and(|hex| unhex(hex, &mut bytes).is_some())
        });
        if whole {
            files.insert(format!("assets/{id}"), bytes);
        }
    }
    files
}

fn unhex(hex: &str, out: &mut Vec<u8>) -> Option<()> {
    let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let hex = hex.as_bytes();
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    for pair in hex.chunks(2) {
        out.push(digit(pair[0])? << 4 | digit(pair[1])?);
    }
    Some(())
}

/// A resource payload with each asset id turned back into the path its
/// file is served at.
fn served(payload: &Value) -> Value {
    let mut payload = payload.clone();
    if let Some(fields) = payload.as_object_mut() {
        for value in fields.values_mut() {
            if let Some(id) = value.as_str().filter(|id| asset_id(id)) {
                *value = json!(format!("assets/{id}"));
            }
        }
    }
    payload
}

/// A mesh change for the page to draw.
#[derive(serde::Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(crate) enum MeshOp {
    Put {
        plugin: String,
        mesh: Box<MeshData>,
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
    Clear,
}

/// A plugin mesh's collider change, keyed by plugin and mesh name.
pub(crate) enum Solid {
    Put((String, String), Box<Collider>),
    Remove((String, String)),
    Clear,
}

/// The user data of plugin terrain: no actor's index, so every lookup of
/// its actor misses. It owns no actor, as on desktop.
const TERRAIN: u128 = u64::MAX as u128;

/// A solid mesh's fixed collider, as desktop builds it, or none.
fn solid(mesh: &MeshData) -> Option<Collider> {
    if !mesh.collider {
        return None;
    }
    let (points, _) = mesh.positions.as_chunks::<3>();
    let at = Vector::from(mesh.origin);
    let points: Vec<Vector> = points.iter().map(|p| Vector::from(*p) + at).collect();
    let triangles = mesh.indices.as_chunks::<3>().0.to_vec();
    if triangles.is_empty() {
        return None;
    }
    let shape = match mesh.collider_kind {
        ColliderKind::Trimesh => ColliderBuilder::trimesh(points, triangles).ok()?,
        // Smoothed seams, as desktop builds them (research study 087).
        ColliderKind::Terrain => ColliderBuilder::trimesh_with_flags(
            points,
            triangles,
            TriMeshFlags::FIX_INTERNAL_EDGES | TriMeshFlags::MERGE_DUPLICATE_VERTICES,
        )
        .ok()?,
        ColliderKind::ConvexHull => ColliderBuilder::convex_hull(&points)?,
        ColliderKind::Aabb => {
            let (lo, hi) = points.iter().fold(
                (Vector::splat(f32::MAX), Vector::splat(f32::MIN)),
                |(lo, hi), p| (lo.min(*p), hi.max(*p)),
            );
            let half = ((hi - lo) / 2.).max(Vector::splat(1e-4));
            ColliderBuilder::cuboid(half.x, half.y, half.z).translation((lo + hi) / 2.)
        }
        ColliderKind::Compound => {
            use rapier3d::prelude::{Pose, SharedShape};
            let parts: Vec<_> = mesh
                .collider_boxes
                .iter()
                .filter(|b| b.half_extents.iter().all(|h| *h > 0.0))
                .map(|b| {
                    (
                        Pose::translation(
                            at.x + b.center[0],
                            at.y + b.center[1],
                            at.z + b.center[2],
                        ),
                        SharedShape::cuboid(
                            b.half_extents[0],
                            b.half_extents[1],
                            b.half_extents[2],
                        ),
                    )
                })
                .collect();
            if parts.is_empty() {
                return None;
            }
            ColliderBuilder::compound(parts)
        }
    };
    Some(shape.user_data(TERRAIN).build())
}

/// Applies solid mesh changes to a world's fixed colliders.
pub(crate) fn place(
    world: &mut PhysicsWorld,
    placed: &mut BTreeMap<(String, String), ColliderHandle>,
    solids: Vec<Solid>,
) {
    for change in solids {
        match change {
            Solid::Put(key, collider) => {
                if let Some(old) = placed.insert(key, world.insert_collider(*collider, None)) {
                    world.remove_collider(old);
                }
            }
            Solid::Remove(key) => {
                if let Some(old) = placed.remove(&key) {
                    world.remove_collider(old);
                }
            }
            Solid::Clear => {
                for (_, old) in std::mem::take(placed) {
                    world.remove_collider(old);
                }
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Hosted {
    world: Option<Rc<RefCell<WorldPlugins>>>,
    tick: u64,
    /// Mesh changes since the page last took them.
    pub meshes: Vec<MeshOp>,
    /// Solid mesh changes since physics last took them.
    pub solids: Vec<Solid>,
    /// Run log lines since the page last took them.
    pub log: Vec<String>,
    /// Effects the player can't show, reported once each.
    told: BTreeSet<&'static str>,
    /// This world's turn as the reader's owner.
    owner: u64,
}

impl Hosted {
    /// Opens the linked modules the project uses and starts them with the
    /// active scene's records.
    pub fn open(project: &Project, vm: &mut Vm) -> Hosted {
        let mut hosted = Hosted::default();
        let wanted = used(project);
        if wanted.is_empty() {
            return hosted;
        }
        let host = HostServices::new(env!("CARGO_PKG_VERSION"))
            .with_assets(PathBuf::new())
            .with_save_store(Arc::new(MemoryStore::new()))
            .with_provider(Arc::new(Queries));
        let mut modules = Vec::new();
        for (id, entry, schema) in linked() {
            if !wanted.contains(id) {
                continue;
            }
            // Safety: the entry is the linked plugin's own `linked_plugin!`.
            match unsafe { NativeModule::from_entry(entry, BTreeSet::new(), host.for_plugin(id)) } {
                Ok(module) => {
                    let (blocks, hooks) = contributions(schema);
                    modules.push(Preloaded {
                        id: id.to_owned(),
                        module: CodeModule::Native(module),
                        hooks,
                        blocks,
                    });
                }
                Err(why) => hosted.log.push(format!("{id}: could not load: {why}")),
            }
        }
        for id in &wanted {
            if !linked_ids().any(|linked| linked == id) {
                hosted.log.push(format!("{id}: Loom can't run this plugin"));
            }
        }
        match WorldPlugins::with_modules(modules) {
            Ok(world) => {
                let world = Rc::new(RefCell::new(world));
                let reader = Rc::clone(&world);
                hosted.owner = OWNER.with(|owner| {
                    owner.set(owner.get() + 1);
                    owner.get()
                });
                sense::set_plugin_reader(Some(Box::new(move |plugin, block, args| {
                    read(&reader, plugin, block, args)
                })));
                let started = world.borrow_mut().start(&|plugin| records(project, plugin));
                hosted.world = Some(world);
                hosted.apply(started, project, vm);
            }
            Err(why) => hosted.log.push(format!("plugin hooks: {why}")),
        }
        hosted
    }

    /// The new scene's records, and its meshes from scratch.
    pub fn scene_changed(&mut self, project: &Project, vm: &mut Vm) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let outcomes = world
            .borrow_mut()
            .restart_scene(&|plugin| records(project, plugin));
        self.meshes.push(MeshOp::Clear);
        self.solids.push(Solid::Clear);
        self.apply(outcomes, project, vm);
    }

    /// Runs one stage's hooks. Only the frame stages run while paused.
    pub fn stage(&mut self, stage: Stage, dt: f64, paused: bool, project: &Project, vm: &mut Vm) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let frame = matches!(stage, Stage::RenderExtraction | Stage::Presentation);
        if paused && !frame {
            return;
        }
        if stage == Stage::FixedSimulation {
            self.tick += 1;
        }
        let outcomes = {
            let mut world = world.borrow_mut();
            if matches!(stage, Stage::Input | Stage::Presentation) {
                world.forget_reads();
            }
            let mut outcomes = world.run_stage(stage, self.tick, dt);
            if stage == Stage::FixedSimulation {
                outcomes.extend(world.run_jobs(4.0));
            }
            outcomes
        };
        self.apply(outcomes, project, vm);
    }

    /// Runs a plugin statement. Actor slots name actors; the module gets ids.
    pub fn run_block(
        &mut self,
        actor: &str,
        plugin: &str,
        block: &str,
        args: &[Value],
        project: &Project,
        vm: &mut Vm,
    ) {
        let Some(world) = self.world.clone() else {
            return;
        };
        let outcomes = {
            let mut world = world.borrow_mut();
            if !world.has_block(plugin, block) {
                drop(world);
                self.log
                    .push(format!("{plugin}/{block} doesn't run in Loom's player"));
                return;
            }
            let slots = world
                .block_slots(plugin, block)
                .unwrap_or_default()
                .to_vec();
            let args: Vec<Value> = slots
                .iter()
                .zip(args)
                .map(|(slot, value)| match (&slot.ty, value) {
                    (FieldType::Actor, Value::String(name)) => Value::String(
                        project
                            .actors
                            .iter()
                            .find(|a| a.id == *name)
                            .or_else(|| project.actors.iter().find(|a| a.name == *name))
                            .map_or(name.clone(), |a| a.id.clone()),
                    ),
                    _ => value.clone(),
                })
                .chain(args.iter().skip(slots.len()).cloned())
                .collect();
            world.run_block(plugin, block, &args, actor)
        };
        self.apply(outcomes, project, vm);
    }

    fn tell(&mut self, what: &'static str) {
        if self.told.insert(what) {
            self.log
                .push(format!("Loom's player can't show {what} yet"));
        }
    }

    fn apply(&mut self, outcomes: Vec<Outcome>, project: &Project, vm: &mut Vm) {
        let three = project.world.mode.is_3d();
        for outcome in outcomes {
            match outcome {
                Outcome::Log {
                    plugin,
                    level,
                    text,
                } if level <= blockloom_plugin_api::abi::LOG_ERROR => {
                    self.log.push(format!("{plugin}: {text}"))
                }
                Outcome::Log { plugin, text, .. } => self.log.push(format!("[{plugin}] {text}")),
                Outcome::Error { plugin, message } if plugin.is_empty() => self.log.push(message),
                Outcome::Error { plugin, message } => self.log.push(format!("{plugin}: {message}")),
                Outcome::Effect { plugin, effect } => match effect {
                    Effect::Say { text } => self.log.push(format!("[{plugin}] {text}")),
                    Effect::Error { message } => self.log.push(format!("{plugin}: {message}")),
                    Effect::Broadcast { message } => {
                        if vm.pending_events().len() < 128 {
                            vm.fire(Event::Message(message));
                        }
                    }
                    Effect::Event { name, actor, args } => {
                        if vm.pending_events().len() < 128 {
                            vm.fire(Event::Plugin {
                                plugin,
                                event: name,
                                args: args.iter().map(event_arg).collect(),
                                actor,
                            });
                        }
                    }
                    Effect::Mesh(_) | Effect::RemoveMesh { .. } | Effect::MeshVisibility { .. }
                        if !three =>
                    {
                        self.tell("plugin meshes in a 2D game");
                    }
                    Effect::Mesh(mesh) if mesh.gpu.is_some() || mesh.body.is_some() => {
                        self.tell("GPU-built or moving plugin meshes");
                    }
                    Effect::Mesh(mesh) => match mesh.check() {
                        Ok(()) => {
                            let key = (plugin.clone(), mesh.name.clone());
                            self.solids.push(match solid(&mesh) {
                                Some(collider) => Solid::Put(key, Box::new(collider)),
                                None => Solid::Remove(key),
                            });
                            self.meshes.push(MeshOp::Put {
                                plugin,
                                mesh: Box::new(mesh.data),
                            })
                        }
                        Err(why) => self.log.push(format!("{plugin}: {why}")),
                    },
                    Effect::RemoveMesh { name } => {
                        self.solids
                            .push(Solid::Remove((plugin.clone(), name.clone())));
                        self.meshes.push(MeshOp::Remove { plugin, name })
                    }
                    Effect::MeshVisibility { name, visible } => {
                        self.meshes.push(MeshOp::Visibility {
                            plugin,
                            name,
                            visible,
                        })
                    }
                    Effect::Instances(_) | Effect::RemoveInstances { .. } => {
                        self.tell("instanced plugin meshes")
                    }
                    Effect::LodTiles(_) => self.tell("far plugin terrain"),
                    // Navigation is baked on desktop only.
                    Effect::NavDirty { .. } => {}
                    _ => self.tell("plugin GPU work"),
                },
            }
        }
        if self.meshes.len() > 4096 {
            self.compact();
        }
    }

    /// Keeps only each mesh's last change since the last clear, so a page
    /// that falls behind still draws every mesh once.
    fn compact(&mut self) {
        let start = self
            .meshes
            .iter()
            .rposition(|op| matches!(op, MeshOp::Clear))
            .unwrap_or(0);
        let mut seen = BTreeSet::new();
        let mut kept: Vec<MeshOp> = Vec::new();
        for op in self.meshes.drain(start..).rev() {
            let key = match &op {
                MeshOp::Put { plugin, mesh } => Some((plugin.clone(), mesh.name.clone(), 0)),
                MeshOp::Remove { plugin, name } => Some((plugin.clone(), name.clone(), 0)),
                MeshOp::Visibility { plugin, name, .. } => Some((plugin.clone(), name.clone(), 1)),
                MeshOp::Clear => None,
            };
            if key.is_none_or(|key| seen.insert(key)) {
                kept.push(op);
            }
        }
        // Whatever came before the last clear is gone already.
        self.meshes.clear();
        self.meshes.extend(kept.into_iter().rev());
    }

    /// Stops the modules and the reporter reader.
    pub fn close(&mut self) {
        if let Some(world) = self.world.take() {
            let _ = world.borrow_mut().stop();
        }
        if OWNER.with(|owner| owner.get() == self.owner) {
            sense::set_plugin_reader(None);
        }
    }
}

impl Drop for Hosted {
    fn drop(&mut self) {
        if self.world.is_some() {
            self.close();
        }
    }
}

/// What a plugin's event carries for a hat's slot to match, as text.
fn event_arg(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A plugin's share of the project, as `world.start` takes it.
fn records(project: &Project, plugin: &str) -> Value {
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
                "payload": served(&r.payload),
            })
        })
        .collect();
    json!({"records": records, "resources": resources, "preview": false, "mode": project.world.mode})
}

/// A plugin reporter's answer, checked against what it reports.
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
        return Err(format!("{plugin}/{block} doesn't answer in Loom's player"));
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

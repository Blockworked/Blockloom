//! A whole project in one Loro document, and the merge between two of them.
//!
//! Root containers are named by stable ids (`scene:<id>`, `actor:<scene>:<id>`),
//! so two peers that touch the same scene or actor reach the same container
//! instead of racing to create one. What stays out: which scene each editor
//! has open, and voxel terrain, which would be millions of cells here and
//! keeps its own per-section sync.

use crate::Report;
use crate::graph::{self, Names};
use crate::keyed::{get_json, keys_with, read_order, set_json, set_str, strings, write_order};
use blockloom_core::change::Change;
use blockloom_core::components::{ActorComponent, Components};
use blockloom_core::project::{Actor, Project, Scene};
use loro::{ExportMode, Frontiers, ID, LoroDoc, VersionVector};
use std::collections::HashMap;

/// Components that never enter the document.
const LOCAL_COMPONENTS: &[&str] = &["Terrain"];

/// One editor's copy of a shared project.
pub struct Replica {
    doc: LoroDoc,
}

/// What a merge changed besides plain edits: things a person should see.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct MergeReport {
    /// Fields both sides changed to different values. The first value was
    /// kept; the second lost.
    pub conflicts: Vec<Conflict>,
    /// Problems reading the merged document.
    pub read: Report,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    /// Where it is: the container and key, e.g. `actor:s1:a1:tree block b1 steps`.
    pub place: String,
    pub kept: String,
    pub lost: String,
}

impl Replica {
    /// A fresh shared document holding `project`, edited as `peer`.
    pub fn new(project: &Project, peer: u64) -> Self {
        let doc = LoroDoc::new();
        doc.set_peer_id(peer).expect("peer id");
        let replica = Self { doc };
        replica.write(project, None);
        replica.doc.commit();
        replica
    }

    /// Another editor's copy of the same history, edited as `peer`.
    pub fn from_snapshot(bytes: &[u8], peer: u64) -> Result<Self, String> {
        let doc = LoroDoc::new();
        doc.import(bytes).map_err(|e| e.to_string())?;
        doc.set_peer_id(peer).map_err(|e| e.to_string())?;
        Ok(Self { doc })
    }

    pub fn snapshot(&self) -> Vec<u8> {
        self.doc.export(ExportMode::Snapshot).expect("snapshot")
    }

    /// Where this copy is: pass it to another replica's [`Replica::updates_since`].
    pub fn version(&self) -> VersionVector {
        self.doc.oplog_vv()
    }

    /// Everything this copy has that `version` doesn't.
    pub fn updates_since(&self, version: &VersionVector) -> Vec<u8> {
        self.doc
            .export(ExportMode::Updates {
                from: std::borrow::Cow::Borrowed(version),
            })
            .expect("updates")
    }

    /// Records `project` as this editor's next edit: only what differs from
    /// the document becomes ops.
    pub fn commit(&self, project: &Project) {
        self.write(project, None);
        self.doc.commit();
    }

    /// Takes in another copy's updates. The report says what the merge
    /// resolved on its own (both changed one field) and what it couldn't
    /// place (a block dropped into something that was deleted).
    pub fn merge(&self, bytes: &[u8]) -> Result<MergeReport, String> {
        self.doc.commit();
        let before = self.doc.state_frontiers();
        let before_vv = self.doc.oplog_vv();
        let meta = LoroDoc::decode_import_blob_meta(bytes, false).map_err(|e| e.to_string())?;
        self.doc.import(bytes).map_err(|e| e.to_string())?;
        // Their version: the last op of each peer in the blob, plus
        // everything those ops had seen.
        let last: Vec<ID> = meta
            .partial_end_vv
            .iter()
            .filter(|(peer, end)| **end > meta.partial_start_vv.get(peer).copied().unwrap_or(0))
            .map(|(peer, end)| ID::new(*peer, *end - 1))
            .collect();
        let theirs_frontiers = Frontiers::from(last);
        let theirs_vv = self
            .doc
            .frontiers_to_vv(&theirs_frontiers)
            .ok_or("their updates didn't all apply")?;
        let after_vv = self.doc.oplog_vv();
        let mut report = MergeReport::default();
        if after_vv != before_vv {
            let common = intersect(&before_vv, &theirs_vv);
            let base = self
                .doc
                .fork_at(&self.doc.vv_to_frontiers(&common))
                .map_err(|e| e.to_string())?;
            let mine = self.doc.fork_at(&before).map_err(|e| e.to_string())?;
            let theirs = self
                .doc
                .fork_at(&theirs_frontiers)
                .map_err(|e| e.to_string())?;
            report.conflicts = conflicts(&self.doc, &base, &mine, &theirs);
        }
        Ok(report)
    }

    /// The project as the document holds it. `local` supplies what isn't
    /// shared: the scene this editor has open, and terrain.
    pub fn project(&self, local: &Project) -> (Project, Report) {
        let mut report = Report::default();
        let doc = &self.doc;
        let header = doc.get_map("project");
        let mut project = local.clone();
        macro_rules! field {
            ($name:ident) => {
                if let Some(v) = get_json(&header, stringify!($name)) {
                    project.$name = v;
                }
            };
        }
        field!(id);
        field!(name);
        field!(icon);
        field!(android);
        field!(default_scene);
        field!(plugin_resources);
        field!(physics);
        field!(multiplayer);
        field!(localization);
        field!(settings);
        let (globals, mut tokens) = graph::read_defs(doc, "global", "var", &mut report);
        let (global_lists, l) = graph::read_defs(doc, "global", "list", &mut report);
        let (global_dicts, d) = graph::read_defs(doc, "global", "dict", &mut report);
        tokens.extend(l);
        tokens.extend(d);
        project.globals = globals;
        project.global_lists = global_lists;
        project.global_dicts = global_dicts;

        project.scenes = read_order(&doc.get_movable_list("scenes"))
            .into_iter()
            .map(|id| {
                let local_scene = local.scenes.iter().find(|s| s.id == id);
                read_scene(doc, &id, local_scene, &tokens, &mut report)
            })
            .collect();
        if !project.scenes.iter().any(|s| s.id == project.active_scene)
            && let Some(first) = project.scenes.first()
        {
            project.active_scene = first.id.clone();
        }
        for scene in &project.scenes {
            for actor in &scene.actors {
                let scope = actor_scope(&scene.id, &actor.id);
                report.orphaned.extend(graph::orphans(doc, &scope));
            }
        }
        (project, report)
    }

    /// The document's own bytes, for the size probes.
    pub fn doc(&self) -> &LoroDoc {
        &self.doc
    }

    /// Records an edit the editor already diffed: only what `change`
    /// touched is compared and written. Same result as [`Replica::commit`].
    pub fn commit_change(&self, project: &Project, change: &Change) {
        self.write(project, Some(change));
        self.doc.commit();
    }

    fn write(&self, project: &Project, change: Option<&Change>) {
        let copy;
        let project = if crate::has_repeated_ids(project) {
            let mut c = project.clone();
            crate::unique_ids(&mut c);
            copy = c;
            &copy
        } else {
            project
        };
        let change = change.filter(|c| c.whole.is_none());
        let doc = &self.doc;
        if change.is_none_or(|c| c.header.is_some()) {
            let header = doc.get_map("project");
            set_json(&header, "id", &project.id);
            set_json(&header, "name", &project.name);
            set_json(&header, "icon", &project.icon);
            set_json(&header, "android", &project.android);
            set_json(&header, "default_scene", &project.default_scene);
            set_json(&header, "plugin_resources", &project.plugin_resources);
            set_json(&header, "physics", &project.physics);
            set_json(&header, "multiplayer", &project.multiplayer);
            set_json(&header, "localization", &project.localization);
            set_json(&header, "settings", &project.settings);
        }
        // Always: blocks are written against the globals' keys.
        let globals = graph::write_globals(
            doc,
            &project.globals,
            &project.global_lists,
            &project.global_dicts,
        );
        for scene in &project.scenes {
            let Some(change) = change else {
                write_scene(doc, scene, &globals, None);
                continue;
            };
            let Some(sc) = change.scenes.iter().find(|c| c.id == scene.id) else {
                continue;
            };
            let added = matches!(&sc.settings, Some(swap) if swap.before.is_none());
            let only: Option<Vec<String>> = if added || sc.all_actors.is_some() {
                None
            } else {
                Some(sc.actors.iter().map(|a| a.id.clone()).collect())
            };
            write_scene(doc, scene, &globals, only.as_deref());
        }
        if change.is_none_or(|c| c.scene_order.is_some()) {
            let ids: Vec<String> = project.scenes.iter().map(|s| s.id.clone()).collect();
            write_order(&doc.get_movable_list("scenes"), &ids);
        }
    }
}

fn actor_scope(scene: &str, actor: &str) -> String {
    format!("actor:{scene}:{actor}")
}

/// Writes a scene's settings and order, and its actors: all of them, or
/// only those in `only`.
fn write_scene(doc: &LoroDoc, scene: &Scene, globals: &Names, only: Option<&[String]>) {
    let map = doc.get_map(format!("scene:{}", scene.id));
    set_json(&map, "name", &scene.name);
    set_json(&map, "path", &scene.path);
    // One register per world setting, so lighting and gravity edits merge.
    let world = doc.get_map(format!("scene:{}:world", scene.id));
    if let serde_json::Value::Object(fields) = serde_json::to_value(&scene.world).expect("world") {
        for (key, value) in &fields {
            set_str(&world, key, &value.to_string());
        }
        for key in keys_with(&world, "") {
            if !fields.contains_key(&key) {
                world.delete(&key).unwrap();
            }
        }
    }
    for actor in &scene.actors {
        if only.is_none_or(|ids| ids.contains(&actor.id)) {
            write_actor(doc, &actor_scope(&scene.id, &actor.id), actor, globals);
        }
    }
    let ids: Vec<String> = scene.actors.iter().map(|a| a.id.clone()).collect();
    write_order(
        &doc.get_movable_list(format!("scene:{}:actors", scene.id)),
        &ids,
    );
}

fn read_scene(
    doc: &LoroDoc,
    id: &str,
    local: Option<&Scene>,
    globals: &HashMap<String, String>,
    report: &mut Report,
) -> Scene {
    let map = doc.get_map(format!("scene:{id}"));
    let actors = read_order(&doc.get_movable_list(format!("scene:{id}:actors")))
        .into_iter()
        .map(|actor| {
            let local_actor = local.and_then(|s| s.actors.iter().find(|a| a.id == actor));
            read_actor(
                doc,
                &actor_scope(id, &actor),
                &actor,
                local_actor,
                globals,
                report,
            )
        })
        .collect();
    Scene {
        id: id.to_string(),
        name: get_json(&map, "name").unwrap_or_default(),
        path: get_json(&map, "path").unwrap_or_default(),
        world: read_world(doc, id),
        actors,
    }
}

fn read_world(doc: &LoroDoc, id: &str) -> blockloom_core::scene::World {
    let map = strings(&doc.get_map(format!("scene:{id}:world")));
    let mut object = serde_json::Map::new();
    for (key, raw) in map.with("") {
        if let Ok(value) = serde_json::from_str(raw) {
            object.insert(key.to_string(), value);
        }
    }
    serde_json::from_value(serde_json::Value::Object(object)).unwrap_or_default()
}

fn write_actor(doc: &LoroDoc, scope: &str, actor: &Actor, globals: &Names) {
    let map = doc.get_map(scope.to_string());
    set_json(&map, "name", &actor.name);
    let mut types = Vec::new();
    for component in &actor.components.0 {
        let name = component.name().to_string();
        if LOCAL_COMPONENTS.contains(&name.as_str()) || types.contains(&name) {
            continue;
        }
        let fields = doc.get_map(format!("{scope}:c:{name}"));
        let value = serde_json::to_value(component).expect("serializable component");
        let object = value.as_object().cloned().unwrap_or_default();
        for (key, v) in &object {
            set_str(&fields, key, &v.to_string());
        }
        for key in keys_with(&fields, "") {
            if !object.contains_key(&key) {
                fields.delete(&key).unwrap();
            }
        }
        types.push(name);
    }
    write_order(&doc.get_movable_list(format!("{scope}:components")), &types);
    graph::write_graph(doc, scope, &actor.graph, globals);
}

fn read_actor(
    doc: &LoroDoc,
    scope: &str,
    id: &str,
    local: Option<&Actor>,
    globals: &HashMap<String, String>,
    report: &mut Report,
) -> Actor {
    let map = doc.get_map(scope.to_string());
    let mut components = Vec::new();
    for name in read_order(&doc.get_movable_list(format!("{scope}:components"))) {
        let fields = strings(&doc.get_map(format!("{scope}:c:{name}")));
        let mut object = serde_json::Map::new();
        for (key, raw) in fields.with("") {
            if let Ok(v) = serde_json::from_str(raw) {
                object.insert(key.to_string(), v);
            }
        }
        match serde_json::from_value::<ActorComponent>(serde_json::Value::Object(object)) {
            Ok(c) => components.push(c),
            Err(e) => report
                .invalid
                .push(format!("{scope} component {name}: {e}")),
        }
    }
    // Terrain and friends come from this editor's own copy, where they were.
    if let Some(local) = local {
        for (i, c) in local.components.0.iter().enumerate() {
            if LOCAL_COMPONENTS.contains(&c.name()) {
                components.insert(i.min(components.len()), c.clone());
            }
        }
    }
    Actor {
        id: id.to_string(),
        name: get_json(&map, "name").unwrap_or_default(),
        components: Components(components),
        graph: graph::read_graph(doc, scope, globals, report),
    }
}

fn intersect(a: &VersionVector, b: &VersionVector) -> VersionVector {
    let mut out = VersionVector::new();
    for (peer, counter) in a.iter() {
        let other = b.get(peer).copied().unwrap_or(0);
        let c = (*counter).min(other);
        if c > 0 {
            out.insert(*peer, c);
        }
    }
    out
}

/// Every register in the document, flattened: container/key -> value.
fn registers(doc: &LoroDoc) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let loro::LoroValue::Map(roots) = doc.get_deep_value() else {
        return out;
    };
    for (name, value) in roots.iter() {
        match value {
            // A tree's node registers are read with the tree, by block id.
            loro::LoroValue::Map(_) if name.ends_with(":nodes") => {}
            loro::LoroValue::Map(map) => {
                for (k, v) in map.iter() {
                    if let loro::LoroValue::String(s) = v {
                        out.insert(format!("{name} {k}"), s.to_string());
                    }
                }
            }
            loro::LoroValue::List(nodes) if name.ends_with(":tree") => {
                let scope = name.trim_end_matches(":tree");
                let mut metas: HashMap<&str, HashMap<&str, &str>> = HashMap::new();
                if let Some(loro::LoroValue::Map(m)) = roots.get(&format!("{scope}:nodes")) {
                    for (k, v) in m.iter() {
                        if let (Some((node, key)), loro::LoroValue::String(s)) =
                            (k.split_once('.'), v)
                        {
                            metas.entry(node).or_default().insert(key, s.as_str());
                        }
                    }
                }
                collect_tree(name, nodes, "", &metas, &mut out);
            }
            _ => {}
        }
    }
    out
}

fn collect_tree(
    name: &str,
    nodes: &[loro::LoroValue],
    parent: &str,
    metas: &HashMap<&str, HashMap<&str, &str>>,
    out: &mut HashMap<String, String>,
) {
    let none = HashMap::new();
    for node in nodes {
        let loro::LoroValue::Map(node) = node else {
            continue;
        };
        let Some(loro::LoroValue::String(id)) = node.get("id") else {
            continue;
        };
        let meta = metas.get(id.as_str()).unwrap_or(&none);
        let text = |key: &str| meta.get(key).copied().unwrap_or_default().to_string();
        // Where a block sits is a register too, so two moves of one block show.
        let here = match text("k").as_str() {
            "s" => format!("strand {}", text("id")),
            "i" => {
                let id = text("id");
                out.insert(format!("{name} block {id} @"), parent.to_string());
                for (k, v) in meta {
                    if let Some(field) = k.strip_prefix("f:") {
                        out.insert(format!("{name} block {id} {field}"), v.to_string());
                    }
                }
                id
            }
            _ => format!("{parent}#{}", text("slot")),
        };
        if let Some(loro::LoroValue::List(children)) = node.get("children") {
            collect_tree(name, children, &here, metas, out);
        }
    }
}

/// Registers both sides moved off the base to different values.
fn conflicts(merged: &LoroDoc, base: &LoroDoc, mine: &LoroDoc, theirs: &LoroDoc) -> Vec<Conflict> {
    let merged = registers(merged);
    let base = registers(base);
    let mine = registers(mine);
    let theirs = registers(theirs);
    let mut out = Vec::new();
    for (place, m) in &mine {
        let Some(t) = theirs.get(place) else { continue };
        let b = base.get(place);
        if m != t && b != Some(m) && b != Some(t) {
            let kept = merged.get(place).cloned().unwrap_or_default();
            let lost = if &kept == m { t.clone() } else { m.clone() };
            out.push(Conflict {
                place: place.clone(),
                kept,
                lost,
            });
        }
    }
    out.sort_by(|a, b| a.place.cmp(&b.place));
    out
}

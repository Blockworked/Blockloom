//! Prefabs: an actor saved as a `.blockprefab` resource, placed any number
//! of times. An instance is a whole actor carrying a `Prefab` component
//! (its source and the property paths it overrides), so the runtime and
//! every other system treat it as any other actor. Editing the prefab
//! rebuilds each instance from the prefab plus that instance's overrides.
//!
//! A property path is one top-level field: `Look.visual`, `Body.physics`,
//! `Collider#1.collider`, or a graph key such as `strands`. Where the actor
//! stands (`Place`), what it hangs off (`Parent`) and its name always stay
//! the instance's own.

use crate::components::ActorComponent;
use crate::project::Actor;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;

pub const EXTENSION: &str = "blockprefab";
pub(crate) const FORMAT: u32 = 2;

/// What an instance knows about its prefab.
pub type PrefabLink = crate::linked::AssetLink;

#[derive(Serialize, Deserialize)]
pub(crate) struct PrefabFile {
    #[serde(default)]
    pub(crate) format: u32,
    #[serde(rename = "type", default)]
    kind: String,
    pub(crate) actor: Actor,
    /// Actors hanging off the root (by `Parent`, ids local to the file).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) children: Vec<Actor>,
}

/// Nested prefabs deeper than this are refused, which also stops a cycle.
const MAX_NESTING: usize = 16;

/// One actor of a prefab as read: its member id (empty for the root, and
/// `nested/child` for a child a nested prefab brought), the member it
/// hangs off and its state.
#[derive(Debug, Clone)]
pub struct Member {
    pub id: String,
    pub parent: Option<String>,
    pub actor: Actor,
}

pub fn is_prefab(path: &str) -> bool {
    path.to_lowercase().ends_with(&format!(".{EXTENSION}"))
}

fn read_file(dir: &Path, relative: &str) -> Result<PrefabFile, String> {
    let full = crate::assets::resolve(dir, relative)
        .ok_or_else(|| format!("\"{relative}\" isn't a path in this project"))?;
    let text = crate::vfs::read_to_string(&full).map_err(|e| format!("{relative}: {e}"))?;
    let file: PrefabFile = serde_json::from_str(&text).map_err(|e| format!("{relative}: {e}"))?;
    if file.format > FORMAT {
        return Err(format!(
            "{relative} was saved by a newer Blockloom (prefab format {})",
            file.format
        ));
    }
    Ok(file)
}

/// The prefab's root actor.
pub fn read(dir: &Path, relative: &str) -> Result<Actor, String> {
    Ok(read_members(dir, relative)?.swap_remove(0).actor)
}

/// Every actor of the prefab, root first, nested prefabs expanded.
pub fn read_members(dir: &Path, relative: &str) -> Result<Vec<Member>, String> {
    members_at(dir, relative, &mut Vec::new())
}

fn members_at(dir: &Path, relative: &str, open: &mut Vec<String>) -> Result<Vec<Member>, String> {
    if open.iter().any(|p| p == relative) {
        return Err(format!("{relative} contains itself"));
    }
    if open.len() >= MAX_NESTING {
        return Err(format!(
            "{relative}: prefabs nest more than {MAX_NESTING} deep"
        ));
    }
    open.push(relative.to_string());
    let file = read_file(dir, relative)?;
    let root_id = file.actor.id.clone();
    let rename = |id: &str| {
        if id == root_id {
            String::new()
        } else {
            id.to_string()
        }
    };
    let mut out = Vec::new();
    let mut root = file.actor;
    root.components.remove("Parent");
    out.push(Member {
        id: String::new(),
        parent: None,
        actor: root,
    });
    for child in file.children {
        let id = rename(&child.id);
        let parent = child.components.parent().map(rename);
        out.push(Member {
            id,
            parent,
            actor: child,
        });
    }
    // A member that is itself an instance brings its prefab's actors.
    let mut expanded = Vec::new();
    for member in out {
        let Some(nested) = link(&member.actor).filter(|l| l.member.is_empty()).cloned() else {
            expanded.push(member);
            continue;
        };
        let inner = members_at(dir, &nested.source.path, open)?;
        let mut head = rebuild(&member.actor, &inner[0].actor)?;
        // The nested root stands where this file put it.
        head.components.set_placement(member.actor.placement());
        let at = member.id.clone();
        expanded.push(Member {
            id: at.clone(),
            parent: member.parent,
            actor: head,
        });
        for child in inner.into_iter().skip(1) {
            let parent = child.parent.map(|parent| {
                if parent.is_empty() {
                    at.clone()
                } else {
                    format!("{at}/{parent}")
                }
            });
            expanded.push(Member {
                id: format!("{at}/{}", child.id),
                parent,
                actor: child.actor,
            });
        }
    }
    open.pop();
    Ok(expanded)
}

/// Writes `actor` as the prefab at `relative`, without its own link.
pub fn write(dir: &Path, relative: &str, actor: &Actor) -> Result<(), String> {
    write_members(dir, relative, actor, &[])
}

/// Writes a prefab of `root` and `children`. Children name their parents by
/// ids in the same file; a child keeps a link only when it nests a prefab.
pub fn write_members(
    dir: &Path,
    relative: &str,
    root: &Actor,
    children: &[Actor],
) -> Result<(), String> {
    let full = crate::assets::resolve(dir, relative)
        .ok_or_else(|| format!("\"{relative}\" isn't a path in this project"))?;
    crate::files::write_atomic(&full, encode_members(root, children)?)
}

/// Use the same prefab bytes for staged and direct writes.
pub(crate) fn encode_members(root: &Actor, children: &[Actor]) -> Result<String, String> {
    let mut actor = root.clone();
    actor
        .components
        .0
        .retain(|c| !matches!(c, ActorComponent::Prefab { .. }));
    actor.components.remove("Parent");
    let children: Vec<Actor> = children
        .iter()
        .map(|child| {
            let mut child = child.clone();
            child.components.0.retain(|c| match c {
                ActorComponent::Prefab { prefab } => {
                    prefab.member.is_empty() && prefab.instance.is_empty()
                }
                _ => true,
            });
            child
        })
        .collect();
    let file = PrefabFile {
        // Single-actor prefabs keep the first format, which older editors read.
        format: if children.is_empty() { 1 } else { FORMAT },
        kind: "prefab".into(),
        actor,
        children,
    };
    let mut text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    text.push('\n');
    Ok(text)
}

/// Members of a prefab as new scene actors: fresh ids, `Parent` mapped onto
/// them, and each linked to `source`. The root comes first.
pub fn instantiate(
    members: &[Member],
    source: &crate::resources::ResourceRef,
    mut new_id: impl FnMut() -> String,
) -> Vec<Actor> {
    let ids: BTreeMap<&str, String> = members.iter().map(|m| (m.id.as_str(), new_id())).collect();
    let root = ids[""].clone();
    members
        .iter()
        .map(|member| {
            let mut actor = member.actor.clone();
            actor
                .components
                .0
                .retain(|c| !matches!(c, ActorComponent::Prefab { .. }));
            actor.id = ids[member.id.as_str()].clone();
            actor.refresh_physics_ids();
            actor.refresh_zone_ids();
            match member.parent.as_deref().and_then(|p| ids.get(p)) {
                Some(id) if !member.id.is_empty() => actor.components.set_parent(id),
                _ => actor.components.set_parent(""),
            }
            actor.components.0.push(ActorComponent::Prefab {
                prefab: PrefabLink {
                    source: source.clone(),
                    member: member.id.clone(),
                    instance: if member.id.is_empty() {
                        String::new()
                    } else {
                        root.clone()
                    },
                    ..Default::default()
                },
            });
            actor
        })
        .collect()
}

/// The paths `actor` sets differently from `source`, as overrides.
pub fn differences(actor: &Actor, source: &Actor) -> Vec<String> {
    let (mine, _) = fields(actor);
    let (theirs, _) = fields(source);
    let keys: std::collections::BTreeSet<&String> = mine.keys().chain(theirs.keys()).collect();
    keys.into_iter()
        .filter(|key| !own(key) && mine.get(*key) != theirs.get(*key))
        .cloned()
        .collect()
}

/// An override entry recording that an instance deleted one of its members.
pub fn removed_entry(member: &str) -> String {
    format!("removed:{member}")
}

/// The member an override entry says was deleted, if that is what it says.
pub fn removed(entry: &str) -> Option<&str> {
    entry.strip_prefix("removed:")
}

/// The link on `actor`, if it is an instance.
pub fn link(actor: &Actor) -> Option<&PrefabLink> {
    actor.components.iter().find_map(|c| match c {
        ActorComponent::Prefab { prefab } => Some(prefab),
        _ => None,
    })
}

pub fn link_mut(actor: &mut Actor) -> Option<&mut PrefabLink> {
    actor.components.iter_mut().find_map(|c| match c {
        ActorComponent::Prefab { prefab } => Some(prefab),
        _ => None,
    })
}

/// Paths that are always the instance's own.
fn own(path: &str) -> bool {
    path == "name"
        || path == "EncounterZone.zone_id"
        || path
            .split('.')
            .next()
            .is_some_and(|base| base == "Place" || base == "Parent")
}

/// One component's slot: its path base, its JSON tag and the id it is
/// addressed by, if it has one.
struct Slot {
    base: String,
    tag: String,
    id: Option<String>,
}

/// Where a physics component keeps its id. No two in a scene share one, so it
/// is always the instance's own and never compared.
fn addressed(tag: &str) -> Option<&'static str> {
    match tag {
        "Collider" => Some("collider"),
        "Rigidbody" => Some("rigidbody"),
        "Constraint" => Some("constraint"),
        _ => None,
    }
}

/// An actor as property paths, plus its components' order.
fn fields(actor: &Actor) -> (BTreeMap<String, Value>, Vec<Slot>) {
    let mut out = BTreeMap::new();
    let mut slots = Vec::new();
    let Ok(Value::Object(object)) = serde_json::to_value(actor) else {
        return (out, slots);
    };
    for (key, value) in &object {
        if key != "id" && key != "components" {
            out.insert(key.clone(), value.clone());
        }
    }
    let components = object
        .get("components")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for (typed, value) in actor.components.iter().zip(components) {
        if matches!(typed, ActorComponent::Prefab { .. }) {
            continue;
        }
        let name = typed.name().to_string();
        let count = seen.entry(name.clone()).or_default();
        let base = if *count == 0 {
            name
        } else {
            format!("{name}#{count}")
        };
        *count += 1;
        let Value::Object(mut map) = value else {
            continue;
        };
        let tag = map
            .get("component")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let spec = addressed(&tag).and_then(|key| map.get_mut(key)?.as_object_mut());
        let id = spec.and_then(|spec| Some(spec.remove("id")?.as_str()?.to_string()));
        let mut any = false;
        for (key, value) in map {
            if key != "component" {
                out.insert(format!("{base}.{key}"), value);
                any = true;
            }
        }
        if !any {
            out.insert(base.clone(), Value::Bool(true));
        }
        slots.push(Slot { base, tag, id });
    }
    (out, slots)
}

/// Updates `overrides` after an edit took the instance from `before` to
/// `now`: a changed path that differs from the prefab is overridden, one
/// put back to the prefab's value is not.
pub fn mark(before: &Actor, now: &Actor, prefab: &Actor, overrides: &mut Vec<String>) {
    let (before, _) = fields(before);
    let (now, _) = fields(now);
    let (source, _) = fields(prefab);
    let keys: std::collections::BTreeSet<&String> = before.keys().chain(now.keys()).collect();
    for key in keys {
        if own(key) || before.get(key) == now.get(key) {
            continue;
        }
        let at = overrides.binary_search(key);
        let matches = now.get(key) == source.get(key);
        match (matches, at) {
            (true, Ok(i)) => {
                overrides.remove(i);
            }
            (false, Err(i)) => overrides.insert(i, key.clone()),
            _ => {}
        }
    }
}

/// The instance as `prefab` says now, keeping its own id, link, place and
/// every overridden path.
pub fn rebuild(instance: &Actor, prefab: &Actor) -> Result<Actor, String> {
    let overrides = link(instance)
        .map(|l| l.overrides.clone())
        .unwrap_or_default();
    let keep = |key: &str| own(key) || overrides.binary_search(&key.to_string()).is_ok();
    let (mine, my_slots) = fields(instance);
    let (theirs, their_slots) = fields(prefab);
    let mut merged: BTreeMap<String, Value> = BTreeMap::new();
    let their_bases: std::collections::HashSet<&str> =
        their_slots.iter().map(|s| s.base.as_str()).collect();
    for (key, value) in &theirs {
        if keep(key) {
            if let Some(own_val) = mine.get(key) {
                merged.insert(key.clone(), own_val.clone());
            }
        } else {
            merged.insert(key.clone(), value.clone());
        }
    }
    for (key, value) in &mine {
        if !theirs.contains_key(key) && keep(key) {
            merged.insert(key.clone(), value.clone());
        }
    }
    // EncounterZone integrity across all 4 add/delete/sync combinations:
    // - If `EncounterZone.zone` is absent (instance deleted it, or prefab dropped it),
    //   drop any orphaned `EncounterZone.*` keys (such as `zone_id` or `bounds`).
    // - If `EncounterZone.zone` is present (inherited or instance-added), ensure
    //   `EncounterZone.zone_id` is present and non-empty.
    let has_encounter_zone = merged.contains_key("EncounterZone.zone");
    if !has_encounter_zone {
        merged.retain(|k, _| !k.starts_with("EncounterZone."));
    } else if merged
        .get("EncounterZone.zone_id")
        .and_then(Value::as_str)
        .is_none_or(|id| id.trim().is_empty())
    {
        merged.insert(
            "EncounterZone.zone_id".to_string(),
            json!(crate::encounter::new_zone_id()),
        );
    }
    let mut object = Map::new();
    object.insert("id".into(), json!(instance.id));
    let mut slots: Vec<&Slot> = their_slots.iter().collect();
    for slot in &my_slots {
        if !slots.iter().any(|s| s.base == slot.base) {
            slots.push(slot);
        }
    }
    let mut components = Vec::new();
    for slot in slots {
        let mut component = Map::new();
        let mut any = merged.remove(&slot.base).is_some();
        let prefix = format!("{}.", slot.base);
        let keys: Vec<String> = merged
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect();
        for key in keys {
            if let Some(value) = merged.remove(&key) {
                component.insert(key[prefix.len()..].to_string(), value);
                any = true;
            }
        }
        if any {
            let spec = addressed(&slot.tag).and_then(|key| component.get_mut(key)?.as_object_mut());
            if let Some(spec) = spec {
                let mine = my_slots.iter().find(|s| s.base == slot.base);
                let id = mine.and_then(|s| s.id.clone());
                let id = id.unwrap_or_else(|| crate::physics::ids::ColliderId::generate().0);
                spec.insert("id".into(), json!(id));
            }
            component.insert("component".into(), json!(slot.tag));
            components.push(Value::Object(component));
        }
    }
    // Whatever is left is the actor's own keys: its name and graph.
    for (key, value) in merged {
        if !key.contains('.') {
            object.insert(key, value);
        }
    }
    object.insert("components".into(), Value::Array(components));
    let mut actor: Actor = serde_json::from_value(Value::Object(object)).map_err(|e| {
        format!(
            "couldn't rebuild \"{}\" from its prefab: {e}",
            instance.name
        )
    })?;
    if let Some(mut own_link) = link(instance).cloned() {
        // Prune stale EncounterZone overrides if neither prefab nor instance has one.
        if !has_encounter_zone && !their_bases.contains("EncounterZone") {
            own_link
                .overrides
                .retain(|o| !o.starts_with("EncounterZone."));
        }
        actor
            .components
            .0
            .push(ActorComponent::Prefab { prefab: own_link });
    }
    Ok(actor)
}

/// Gives a physics component of an instance an id of its own where another
/// actor of the scene has the same one, as scenes saved before instances kept
/// theirs do. Answers how many it changed.
pub fn part_ids(actors: &mut [Actor]) -> usize {
    fn id_of(component: &mut ActorComponent) -> Option<(&'static str, &mut String)> {
        match component {
            ActorComponent::Collider { collider } => Some(("Collider", &mut collider.id.0)),
            ActorComponent::Rigidbody { rigidbody } => Some(("Rigidbody", &mut rigidbody.id.0)),
            ActorComponent::Constraint { constraint } => Some(("Constraint", &mut constraint.id.0)),
            _ => None,
        }
    }
    let mut taken = std::collections::HashSet::new();
    let mut changed = 0;
    // Whoever isn't an instance keeps what it has.
    for instances in [false, true] {
        for actor in actors.iter_mut() {
            if link(actor).is_some() != instances {
                continue;
            }
            for (kind, id) in actor.components.iter_mut().filter_map(id_of) {
                if !taken.insert((kind, id.clone())) && instances {
                    *id = crate::physics::ids::ColliderId::generate().0;
                    taken.insert((kind, id.clone()));
                    changed += 1;
                }
            }
        }
    }
    changed
}

/// Infers the encounter slot kind for a prefab member from its components or
/// authored role tag (`Door`, `Light`, `AudioCue`, `RewardOwner`).
pub fn infer_slot_kind(actor: &Actor) -> crate::encounter::SlotKind {
    use crate::encounter::SlotKind;
    if actor.components.contains("Light") || actor.components.contains("Light2D") {
        return SlotKind::Light;
    }
    if actor.components.contains("SoundZone") {
        return SlotKind::AudioCue;
    }
    for (name, _) in actor.components.custom() {
        if name.eq_ignore_ascii_case("Door") {
            return SlotKind::Door;
        }
        if name.eq_ignore_ascii_case("Light") || name.eq_ignore_ascii_case("Lamp") {
            return SlotKind::Light;
        }
        if name.eq_ignore_ascii_case("AudioCue") || name.eq_ignore_ascii_case("Cue") {
            return SlotKind::AudioCue;
        }
        if name.eq_ignore_ascii_case("RewardOwner") {
            return SlotKind::RewardOwner;
        }
    }
    let lower = actor.name.to_ascii_lowercase();
    if lower.contains("light") || lower.contains("lamp") {
        SlotKind::Light
    } else if lower.contains("cue") || lower.contains("sound") || lower.contains("chime") {
        SlotKind::AudioCue
    } else {
        SlotKind::Door
    }
}

/// Builds a typed `PrefabInstanceSnapshot` for the instance rooted at
/// `instance_root` from `actors`. Refuses duplicate member paths.
pub fn instance_member_snapshot(
    world_scope: &str,
    actors: &[Actor],
    instance_root: &str,
) -> Result<crate::encounter::PrefabInstanceSnapshot, String> {
    use crate::encounter::{InstanceMember, PrefabInstanceSnapshot};
    let mut members = Vec::new();
    for actor in actors {
        let Some(prefab) = link(actor) else {
            continue;
        };
        let is_root = actor.id == instance_root
            && prefab.member.is_empty()
            && (prefab.instance.is_empty() || prefab.instance == instance_root);
        let is_child = prefab.instance == instance_root && !prefab.member.is_empty();
        if is_root || is_child {
            members.push(InstanceMember {
                scene_actor_id: actor.id.clone(),
                member_path: prefab.member.clone(),
                kind: infer_slot_kind(actor),
                display_name: actor.name.clone(),
            });
        }
    }
    PrefabInstanceSnapshot::from_members(world_scope, instance_root, members)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;
    use crate::scene::{Mode, Visual};

    fn look(actor: &mut Actor, color: &str) {
        for component in actor.components.iter_mut() {
            if let ActorComponent::Look { visual } = component {
                *visual = Visual::Rect {
                    color: color.into(),
                    size: [10.0, 10.0],
                };
            }
        }
    }

    fn color(actor: &Actor) -> String {
        actor
            .visual()
            .map(|v| match v {
                Visual::Rect { color, .. } => color.clone(),
                _ => String::new(),
            })
            .unwrap_or_default()
    }

    #[test]
    fn copies_keep_their_own_physics_ids_and_shared_ones_part() {
        use crate::physics::spec::{ColliderShape, ColliderSpec};
        let mut prefab = Project::starter("P", Mode::ThreeD).active_scene().actors[0].clone();
        let shape = |size: f32| ColliderShape::Box { size: [size; 3] };
        prefab.components.remove("Collider");
        prefab.components.insert(ActorComponent::Collider {
            collider: ColliderSpec::new(shape(1.0)),
        });
        let members = [Member {
            id: String::new(),
            parent: None,
            actor: prefab.clone(),
        }];
        let mut n = 0;
        let mut copy = || {
            let named = || {
                n += 1;
                format!("copy-{n}")
            };
            instantiate(&members, &Default::default(), named).remove(0)
        };
        let id = |actor: &Actor| {
            actor
                .components
                .iter()
                .find_map(|c| c.collider_id().cloned())
        };
        let (a, b) = (copy(), copy());
        assert!(differences(&a, &prefab).iter().all(|path| own(path)));
        assert_eq!(id(&rebuild(&a, &prefab).unwrap()), id(&a));

        // The file's collider changes: the shape follows, the ids don't.
        prefab.components.remove("Collider");
        prefab.components.insert(ActorComponent::Collider {
            collider: ColliderSpec::new(shape(2.0)),
        });
        let next = rebuild(&b, &prefab).unwrap();
        assert_eq!(id(&next), id(&b));
        assert!(serde_json::to_string(&next).unwrap().contains("2.0"));

        // A scene saved with the file's id on every copy is put right once.
        let mut scene = [prefab.clone(), a, next];
        for actor in &mut scene {
            for component in actor.components.iter_mut() {
                if let ActorComponent::Collider { collider } = component {
                    collider.id.0 = "shared".into();
                }
            }
        }
        assert_eq!(part_ids(&mut scene), 2);
        assert_eq!(id(&scene[0]).unwrap().0, "shared");
        assert_ne!(id(&scene[1]), id(&scene[2]));
        assert_eq!(part_ids(&mut scene), 0);
    }

    #[test]
    fn an_override_survives_a_prefab_edit_and_the_rest_follows() {
        let project = Project::starter("P", Mode::TwoD);
        let mut prefab = project.active_scene().actors[0].clone();
        look(&mut prefab, "#FF0000");
        let mut instance = prefab.clone();
        instance.id = "instance".into();
        instance.components.0.push(ActorComponent::Prefab {
            prefab: PrefabLink::default(),
        });

        // Recolor the instance: an override.
        let before = instance.clone();
        look(&mut instance, "#00FF00");
        let mut overrides = Vec::new();
        mark(&before, &instance, &prefab, &mut overrides);
        assert_eq!(overrides, ["Look.visual"]);
        link_mut(&mut instance).unwrap().overrides = overrides.clone();

        // The prefab changes its look and gains a component.
        let mut next = prefab.clone();
        look(&mut next, "#0000FF");
        next.components.0.push(ActorComponent::Persist);
        let rebuilt = rebuild(&instance, &next).unwrap();
        assert_eq!(rebuilt.id, "instance");
        assert_eq!(color(&rebuilt), "#00FF00", "the override stays");
        assert!(
            rebuilt
                .components
                .iter()
                .any(|c| matches!(c, ActorComponent::Persist))
        );
        assert_eq!(link(&rebuilt).unwrap().overrides, overrides);

        // Without the override the prefab's look comes through.
        let mut plain = instance.clone();
        link_mut(&mut plain).unwrap().overrides.clear();
        assert_eq!(color(&rebuild(&plain, &next).unwrap()), "#0000FF");

        // Setting it back to the prefab's value drops the override.
        let before = instance.clone();
        look(&mut instance, "#FF0000");
        mark(&before, &instance, &prefab, &mut overrides);
        assert!(overrides.is_empty());
    }

    #[test]
    fn encounter_zone_sync_keeps_distinct_zone_ids_and_inherits_rules_after_resize() {
        use crate::encounter::{EncounterBounds, EncounterZoneSpec};
        let project = Project::starter("Airlock", Mode::ThreeD);
        let mut prefab = project.active_scene().actors[0].clone();
        prefab.components.0.push(ActorComponent::EncounterZone {
            bounds: EncounterBounds::for_mode(true),
            zone: EncounterZoneSpec {
                label: "Airlock v1".into(),
                ..Default::default()
            },
            zone_id: "prefab-source-id".into(),
        });

        let members = vec![Member {
            id: String::new(),
            parent: None,
            actor: prefab.clone(),
        }];
        let mut seq = 0u32;
        let mut next_id = || {
            seq += 1;
            format!("inst-{seq}")
        };
        let src = crate::resources::ResourceRef {
            id: "p1".into(),
            path: "assets/airlock.blockprefab".into(),
        };
        let mut a = instantiate(&members, &src, &mut next_id).pop().unwrap();
        let b = instantiate(&members, &src, &mut next_id).pop().unwrap();
        let zid_a = a.components.encounter_zone().unwrap().2.to_string();
        let zid_b = b.components.encounter_zone().unwrap().2.to_string();
        assert_ne!(zid_a, "prefab-source-id");
        assert_ne!(zid_b, "prefab-source-id");
        assert_ne!(zid_a, zid_b);

        // Resize instance A only -> overrides `EncounterZone.bounds`, NOT `zone`.
        let before_a = a.clone();
        a.components.encounter_zone_mut().unwrap().0.half_extents = [5.0, 2.0, 5.0];
        let mut overrides = Vec::new();
        mark(&before_a, &a, &prefab, &mut overrides);
        assert_eq!(overrides, ["EncounterZone.bounds"]);
        link_mut(&mut a).unwrap().overrides = overrides;

        // Prefab edits its rule label -> both instances keep their own zone_id
        // AND resized instance A still receives the rule update!
        let mut updated = prefab.clone();
        updated.components.encounter_zone_mut().unwrap().1.label = "Airlock v2".into();
        let rebuilt_a = rebuild(&a, &updated).unwrap();
        let rebuilt_b = rebuild(&b, &updated).unwrap();
        assert_eq!(rebuilt_a.components.encounter_zone().unwrap().2, zid_a);
        assert_eq!(rebuilt_b.components.encounter_zone().unwrap().2, zid_b);
        assert_eq!(
            rebuilt_a
                .components
                .encounter_zone()
                .unwrap()
                .0
                .half_extents,
            [5.0, 2.0, 5.0]
        );
        assert_eq!(
            rebuilt_a.components.encounter_zone().unwrap().1.label,
            "Airlock v2"
        );

        // Prefab drops EncounterZone -> rebuild drops orphan zone_id cleanly.
        let mut dropped = updated.clone();
        dropped.components.remove("EncounterZone");
        let rebuilt_dropped = rebuild(&rebuilt_a, &dropped).unwrap();
        assert!(rebuilt_dropped.components.encounter_zone().is_none());

        // Prefab regains EncounterZone -> rebuild mints a fresh non-empty zone_id.
        let rebuilt_regained = rebuild(&rebuilt_dropped, &updated).unwrap();
        let zid_new = rebuilt_regained.components.encounter_zone().unwrap().2;
        assert!(!zid_new.is_empty());
        assert_ne!(zid_new, "prefab-source-id");
    }

    #[test]
    fn a_prefab_that_nests_itself_is_refused() {
        let dir = std::env::temp_dir().join(format!("blockloom-prefab-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        let project = Project::starter("P", Mode::TwoD);
        let root = project.active_scene().actors[0].clone();
        let mut child = root.clone();
        child.id = "child".into();
        child.components.set_parent(&root.id);
        child.components.0.push(ActorComponent::Prefab {
            prefab: PrefabLink {
                source: crate::resources::ResourceRef {
                    id: String::new(),
                    path: "assets/a.blockprefab".into(),
                },
                ..Default::default()
            },
        });
        write_members(&dir, "assets/a.blockprefab", &root, &[child]).unwrap();
        let error = read_members(&dir, "assets/a.blockprefab").unwrap_err();
        assert!(error.contains("contains itself"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn place_and_name_stay_the_instances() {
        let project = Project::starter("P", Mode::TwoD);
        let prefab = project.active_scene().actors[0].clone();
        let mut instance = prefab.clone();
        instance.id = "i".into();
        instance.name = "Mine".into();
        instance.components.0.push(ActorComponent::Prefab {
            prefab: PrefabLink::default(),
        });
        if let Some(ActorComponent::Place { placement }) = instance
            .components
            .iter_mut()
            .find(|c| matches!(c, ActorComponent::Place { .. }))
        {
            placement.position = [123.0, 0.0, 0.0];
        }
        let mut overrides = Vec::new();
        mark(&prefab, &instance, &prefab, &mut overrides);
        assert!(overrides.is_empty(), "{overrides:?}");
        let rebuilt = rebuild(&instance, &prefab).unwrap();
        assert_eq!(rebuilt.name, "Mine");
        assert_eq!(rebuilt.placement().position[0], 123.0);
        assert_eq!(rebuilt.components.0.len(), instance.components.0.len());
    }

    #[test]
    fn deleting_or_adding_encounter_zone_on_instance_keeps_syncing() {
        use crate::encounter::{EncounterBounds, EncounterZoneSpec};
        let make_zone = |label: &str, id: &str| ActorComponent::EncounterZone {
            bounds: EncounterBounds::for_mode(true),
            zone: EncounterZoneSpec {
                label: label.into(),
                ..Default::default()
            },
            zone_id: id.into(),
        };
        let make_inst = |prefab: &Actor| {
            let members = vec![Member {
                id: String::new(),
                parent: None,
                actor: prefab.clone(),
            }];
            let mut n = 0;
            let src = crate::resources::ResourceRef {
                id: "p".into(),
                path: "assets/p.blockprefab".into(),
            };
            instantiate(&members, &src, &mut || {
                n += 1;
                format!("i{n}")
            })
            .pop()
            .unwrap()
        };

        // deleting prefab's EncounterZone on an instance must keep syncing cleanly.
        let project = Project::starter("R", Mode::ThreeD);
        let mut prefab_with = project.active_scene().actors[0].clone();
        prefab_with.components.0.push(make_zone("z", "src"));
        let mut inst_del = make_inst(&prefab_with);
        let before = inst_del.clone();
        inst_del.components.remove("EncounterZone");
        let mut o = Vec::new();
        mark(&before, &inst_del, &prefab_with, &mut o);
        link_mut(&mut inst_del).unwrap().overrides = o;
        let rebuilt_del = rebuild(&inst_del, &prefab_with).expect("sync after instance delete");
        assert!(rebuilt_del.components.encounter_zone().is_none());

        // adding an EncounterZone to an instance whose prefab lacks one must survive sync.
        let prefab_plain = project.active_scene().actors[0].clone();
        let mut inst_add = make_inst(&prefab_plain);
        let before = inst_add.clone();
        inst_add.components.0.push(make_zone("mine", "local-id"));
        let mut o = Vec::new();
        mark(&before, &inst_add, &prefab_plain, &mut o);
        link_mut(&mut inst_add).unwrap().overrides = o;
        let rebuilt_add = rebuild(&inst_add, &prefab_plain).expect("sync after instance add");
        let (_, z, zid) = rebuilt_add
            .components
            .encounter_zone()
            .expect("instance-added zone must survive sync");
        assert_eq!(z.label, "mine");
        assert_eq!(zid, "local-id");
    }
}

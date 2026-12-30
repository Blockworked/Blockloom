//! Shape snapshots and small pose updates share the terrain's commit boundary.
use super::poses::Poses;
use crate::{
    NextIds, World,
    assembly::{self, Assembly, AssemblyJoint},
    decode_fragments,
    fracture::{self, Fragment},
    serde_json_from,
};
use blockloom_plugin_sdk::{Value, json};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Default, Copy, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stamps {
    members: u64,
    poses: u64,
}

#[derive(Default)]
pub(crate) struct Tracker {
    shape: Value,
    poses: Poses,
    stamps: Stamps,
}

fn signature(world: &World) -> Value {
    if world.next_assembly == 1 && world.next_fragment == 1 && world.next_joint == 1 {
        return Value::Null;
    }
    let members: Vec<_> = world
        .assemblies
        .values()
        .map(|a| {
            json!([
                a.id,
                a.incarnation,
                a.shape_revision,
                a.authority,
                a.pivot,
                a.label,
                a.sockets,
                a.seats
            ])
        })
        .collect();
    let fragments: Vec<_> = world
        .fragments
        .values()
        .map(|f| [f.id, f.shape_revision])
        .collect();
    json!([NextIds::live(world), members, fragments, world.joints])
}

fn layout(world: &World) -> Value {
    // Inventories and scheduled simulation work belong to the host.
    let members: Vec<_> = world
        .assemblies
        .values()
        .map(|a| {
            let mut view = json!(a);
            if let Some(fields) = view.as_object_mut() {
                fields.remove("entities");
                fields.remove("ticks");
                fields.remove("tank");
            }
            view
        })
        .collect();
    json!({"assemblies":members,"fragments":world.fragments.values().collect::<Vec<_>>(),
        "joints":world.joints.values().collect::<Vec<_>>(),"next_ids":NextIds::live(world)})
}

pub(super) fn sample(world: &mut World) -> bool {
    let key = signature(world);
    let poses = Poses::sample(world);
    let stamp = world.sync.revision + 1;
    let tracker = &mut world.sync.members;
    if tracker.shape != key {
        tracker.stamps.members = stamp;
        tracker.shape = key;
    } else if tracker.poses.same_motion(&poses) {
        return false;
    }
    tracker.stamps.poses = stamp;
    tracker.poses = poses;
    true
}

impl Tracker {
    pub(super) fn stamps(&self) -> Value {
        json!(self.stamps)
    }

    pub(super) fn append(&self, world: &World, since: u64, records: &mut Vec<Value>) {
        if self.stamps.members > since {
            records
                .push(json!({"key":"members","revision":self.stamps.members,"data":layout(world)}));
        }
        if self.stamps.poses > since {
            records.push(json!({"key":"poses","revision":self.stamps.poses,"data":self.poses}));
        }
    }
}

#[derive(Default)]
struct Layout {
    assemblies: BTreeMap<u64, Assembly>,
    fragments: BTreeMap<u64, Fragment>,
    joints: BTreeMap<u64, AssemblyJoint>,
}

fn invalid() -> String {
    "Invalid member snapshot: request the matching geometry and poses".to_owned()
}

impl Layout {
    fn decode(world: &World, data: &Value, reset: bool) -> Result<(Self, NextIds), String> {
        if ["assemblies", "fragments", "joints"]
            .iter()
            .any(|k| !data[*k].is_array())
        {
            return Err(invalid());
        }
        let assemblies = assembly::decode_members(world, data, false, &world.registry)
            .map_err(|e| e.to_string())?;
        let fragments = decode_fragments(world, data, false).map_err(|e| e.to_string())?;
        let (joints, _) = assembly::decode_joints(&assemblies, data).map_err(|e| e.to_string())?;
        let ids: NextIds = serde_json_from(data["next_ids"].clone()).map_err(|_| invalid())?;
        if !ids.valid(NextIds::minimum(&assemblies, &joints, &fragments))
            || assemblies
                .values()
                .any(|b| !b.entities.is_empty() || !b.ticks.is_empty() || b.tank.is_some())
        {
            return Err(invalid());
        }
        if !reset {
            // IDs retired in this generation cannot name a later replacement.
            if !ids.valid(NextIds::live(world))
                || joints.values().any(|j| match world.joints.get(&j.id) {
                    None => j.id < world.next_joint,
                    Some(prev) => {
                        j.a != prev.a
                            || j.b != prev.b
                            || j.socket_a != prev.socket_a
                            || j.socket_b != prev.socket_b
                            || j.name != prev.name
                            || j.kind != prev.kind
                    }
                })
                || assemblies
                    .values()
                    .any(|a| match world.assemblies.get(&a.id) {
                        None => a.id < world.next_assembly,
                        Some(prev) => {
                            a.incarnation < prev.incarnation
                                || a.shape_revision < prev.shape_revision
                                || (a.incarnation == prev.incarnation
                                    && a.authority != prev.authority)
                                || (a.shape_revision == prev.shape_revision
                                    && (a.sockets != prev.sockets
                                        || json!(a.grid) != json!(prev.grid)))
                        }
                    })
                || fragments
                    .values()
                    .any(|f| match world.fragments.get(&f.id) {
                        None => f.id < world.next_fragment,
                        Some(prev) => {
                            f.shape_revision < prev.shape_revision
                                || f.shape_revision == prev.shape_revision
                                    && json!(f.grid) != json!(prev.grid)
                        }
                    })
            {
                return Err(invalid());
            }
        }
        Ok((
            Self {
                assemblies,
                fragments,
                joints,
            },
            ids,
        ))
    }

    fn effects(&self, world: &World) -> Result<Vec<Value>, String> {
        let mut effects = Vec::new();
        for id in world
            .assemblies
            .keys()
            .filter(|id| !self.assemblies.contains_key(*id))
        {
            effects.push(json!({"effect":"remove_mesh","name":assembly::name(*id)}));
        }
        for id in world
            .fragments
            .keys()
            .filter(|id| !self.fragments.contains_key(*id))
        {
            effects.push(json!({"effect":"remove_mesh","name":fracture::name(*id)}));
        }
        for body in self.assemblies.values() {
            effects.push(body.mesh(world).map_err(|e| e.to_string())?);
        }
        for body in self.fragments.values() {
            effects.push(body.mesh(world).map_err(|e| e.to_string())?);
        }
        Ok(effects)
    }
}

#[derive(Default)]
pub(super) struct Update {
    layout: Option<(Layout, NextIds)>,
    poses: Option<Poses>,
    effects: Vec<Value>,
    stamps: Stamps,
}

impl Update {
    pub(super) fn prepare(
        world: &World,
        args: &Value,
        reset: bool,
        revision: u64,
    ) -> Result<Self, String> {
        let stamps: Stamps =
            serde_json_from(args["identity"]["members"].clone()).map_err(|_| invalid())?;
        let old = if reset {
            Stamps::default()
        } else {
            world.sync.members.stamps
        };
        if stamps.members > stamps.poses
            || stamps.poses > revision
            || (stamps.members == 0) != (stamps.poses == 0)
            || stamps.members < old.members
            || stamps.poses < old.poses
        {
            return Err(invalid());
        }
        let changed = |key: &str, before: u64, after: u64| -> Result<Option<&Value>, String> {
            let mut matching = args["sections"]
                .as_array()
                .ok_or_else(invalid)?
                .iter()
                .filter(|e| e["key"] == key);
            if let Some(entry) = matching.next() {
                if entry["revision"].as_u64() != Some(after)
                    || after == 0
                    || matching.next().is_some()
                {
                    return Err(invalid());
                }
                Ok((after > before).then_some(&entry["data"]))
            } else if after == before {
                Ok(None)
            } else {
                Err(invalid())
            }
        };
        let shape = changed("members", old.members, stamps.members)?;
        let mut poses = changed("poses", old.poses, stamps.poses)?
            .map(|v| serde_json_from::<Poses>(v.clone()).map_err(|_| invalid()))
            .transpose()?;
        let mut update = Self {
            stamps,
            ..Default::default()
        };
        if let Some(data) = shape {
            let (mut next, ids) = Layout::decode(world, data, reset)?;
            let movement = poses.take().ok_or_else(invalid)?;
            if !reset {
                for body in next.assemblies.values_mut() {
                    if let Some(prev) = world.assemblies.get(&body.id)
                        && body.incarnation == prev.incarnation
                    {
                        body.solver_tick = prev.solver_tick;
                    }
                }
            }
            movement.check(&next.assemblies, &next.fragments)?;
            movement.apply(&mut next.assemblies, &mut next.fragments, None);
            update.effects = next.effects(world)?;
            update.layout = Some((next, ids));
        } else if reset {
            let empty = Layout::default();
            let ids = NextIds::minimum(&empty.assemblies, &empty.joints, &empty.fragments);
            update.effects = empty.effects(world)?;
            update.layout = Some((empty, ids));
        } else if let Some(movement) = poses {
            movement.check(&world.assemblies, &world.fragments)?;
            update.poses = Some(movement);
        }
        Ok(update)
    }

    pub(super) fn install(mut self, world: &mut World) -> Vec<Value> {
        if let Some((layout, ids)) = self.layout {
            world.assemblies = layout.assemblies;
            world.fragments = layout.fragments;
            world.joints = layout.joints;
            world.pending_fragments.clear();
            world.joint_status.clear();
            world.pilot = None;
            ids.install(world);
        } else if let Some(poses) = self.poses {
            poses.apply(
                &mut world.assemblies,
                &mut world.fragments,
                Some(&mut self.effects),
            );
        }
        world.sync.members.stamps = self.stamps;
        self.effects
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sleeping_member_does_not_publish_its_solver_clock() {
        let mut host = World::new(&crate::Settings {
            preset: "empty".into(),
            size: [16.; 3],
            ..Default::default()
        })
        .unwrap();
        host.generate("empty", 42).unwrap();
        let cell = [2; 3];
        host.grid.set(cell, 1);
        assembly::assemble(&mut host, cell, cell, "lift", assembly::Authority::Dynamic).unwrap();
        let body = |w: &mut World, t| {
            w.assemblies.get_mut(&1).unwrap().solver_tick = t;
        };
        body(&mut host, 6);
        let first = host.sync_sections(0, None);
        let rev = first["revision"].as_u64().unwrap();
        let generation = first["generation"].as_u64();
        for i in 2..=100 {
            body(&mut host, i * 6);
            let quiet = host.sync_sections(rev, generation);
            assert_eq!(quiet["revision"], rev);
            assert_eq!(quiet["sections"], json!([]));
        }
        let mut late = World::new(&host.settings).unwrap();
        let full = host.sync_sections(0, None);
        assert_eq!(full, first);
        late.sync_apply(&full).unwrap();
        assert_eq!(late.assemblies[&1].solver_tick, 6);
        body(&mut host, 606);
        host.assemblies.get_mut(&1).unwrap().position[0] += 0.000001;
        let moved = host.sync_sections(rev, generation);
        assert_eq!(moved["revision"], rev + 1);
        assert_eq!(moved["sections"].as_array().unwrap().len(), 1);
        assert_eq!(moved["sections"][0]["key"], "poses");
        late.sync_apply(&moved).unwrap();
        assert_eq!(late.assemblies[&1].solver_tick, 606);
        assert_eq!(late.assemblies[&1].position, host.assemblies[&1].position);
        host.assemblies.get_mut(&1).unwrap().velocity[1] = -0.01;
        assert_eq!(host.sync_sections(rev + 1, generation)["revision"], rev + 2);
    }
}

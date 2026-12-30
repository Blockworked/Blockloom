//! Fixed-step collider receipts for versioned plugin meshes.

use crate::plugin_meshes::{
    ColliderOwner, MaterialLoad, MemberAuthority, PluginMemberTag, PluginMeshes,
};
use bevy::prelude::*;
use bevy_rapier3d::{prelude as rp, rapier::geometry::ColliderHandle};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::BTreeMap, sync::Arc};

type Key = (String, String);

struct Installed {
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    entity: Entity,
    tag: PluginMemberTag,
    handle: ColliderHandle,
}

#[derive(Default)]
struct Receipts {
    epoch: u64,
    session: [u8; 16],
    tick: u64,
    pending: BTreeMap<Key, bool>,
    installed: BTreeMap<Key, Installed>,
    moving: BTreeMap<Key, Option<([f32; 3], [f32; 4])>>,
    loads: BTreeMap<Key, (u64, f32)>,
    ordinary_frame: bool,
}

thread_local! {
    static RECEIPTS: RefCell<Receipts> = RefCell::default();
}

pub(crate) fn begin() {
    crate::plugin_services::publish_mesh_poses(default());
    crate::plugin_services::publish_mesh_joints(default());
    crate::plugin_meshes::handoff::probe::begin();
    RECEIPTS.with_borrow_mut(|r| {
        *r = Receipts {
            epoch: r.epoch.wrapping_add(1).max(1),
            session: blockloom_core::matter::installation_id(),
            ..default()
        };
    });
}

pub(crate) fn linked(room: &blockloom_core::tilemap::RoomSpec) -> bool {
    !room.doorway_3d.to.is_empty() || room.doorway_3d.continuous.is_some()
}

/// Before the first solve, a saved tank must already know if this scene admits it.
#[cfg(feature = "plugins")]
pub(crate) fn begin_scene(project: &blockloom_core::project::Project) {
    begin();
    let scene = project.active_scene();
    let ordinary = scene.world.mode.is_3d()
        && !scene
            .actors
            .iter()
            .any(|actor| actor.components.room().is_some_and(linked));
    RECEIPTS.with_borrow_mut(|r| r.ordinary_frame = ordinary);
}

pub(crate) fn counts() -> Value {
    RECEIPTS.with_borrow(|r| json!({"epoch":r.epoch,"tick":r.tick,"installed":r.installed.len(),"pending":r.pending.len()}))
}

/// Called on the simulation thread after accepting a mesh op.
pub(crate) fn changed(key: &Key, solid: bool) {
    RECEIPTS.with_borrow_mut(|r| {
        if solid || r.installed.contains_key(key) || r.pending.contains_key(key) {
            r.pending.insert(key.clone(), solid);
        }
    });
}

/// Include a named member and its slash-delimited children, never a sibling.
pub(crate) fn group<'a, T>(
    map: &'a BTreeMap<Key, T>,
    plugin: &'a str,
    name: &str,
) -> impl Iterator<Item = (&'a Key, &'a T)> {
    let key = (plugin.to_owned(), name.to_owned());
    let root = map.get_key_value(&key);
    let prefix = format!("{name}/");
    let start = (key.0, prefix.clone());
    root.into_iter().chain(
        map.range(start..)
            .take_while(move |((id, member), _)| id == plugin && member.starts_with(&prefix)),
    )
}

/// All colliders in the group must belong to the same publication.
pub(crate) fn query(plugin: &str, input: &Value) -> Result<Value, String> {
    RECEIPTS.with_borrow(|r| {
        if input["group"].is_null() {
            let mut answer = json!({"epoch":r.epoch,"tick":r.tick});
            if input["material"] == true
                && cfg!(not(any(target_arch = "wasm32", target_os = "android")))
            {
                answer["mesh_mass"] = json!(1);
                answer["mesh_before_solve"] = json!(1);
                answer["ordinary_frame"] = json!(r.ordinary_frame);
                answer["session"] = json!(r.session);
                answer["pending"] = json!(r.pending.keys().any(|(p, _)| p == plugin));
            }
            return Ok(answer);
        }
        let name = input["group"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("Invalid mesh group: use a member name or slash-delimited prefix")?;
        let count = input["count"]
            .as_u64()
            .ok_or("Missing collider count: supply the number of solid members")?;
        let revision = input["revision"]
            .as_u64()
            .ok_or("Missing shape revision: supply the submitted revision")?;
        let expected = match input.get("incarnation") {
            None => r.epoch,
            Some(n) => n
                .as_u64()
                .filter(|&v| v > 0)
                .ok_or("Invalid incarnation: supply a positive member ID")?,
        };
        let mut actual = 0;
        let ready = r.tick != 0
            && input["epoch"].as_u64() == Some(r.epoch)
            && group(&r.pending, plugin, name).next().is_none()
            && group(&r.installed, plugin, name).all(|(_, installed)| {
                actual += 1;
                installed.tag.incarnation == expected && installed.tag.shape_revision == revision
            })
            && actual == count;
        let mut answer =
            json!({"epoch":r.epoch, "tick":r.tick,"revision":revision,"group":name,"ready":ready});
        if let Some(display) = input.get("display")
            && input["epoch"].as_u64() == Some(r.epoch)
        {
            answer["display"] = crate::plugin_meshes::handoff::probe::query(
                plugin, name, expected, revision, display,
            )?;
        }
        if let Some(value) = input.get("incarnation") {
            answer["incarnation"] = value.clone();
            if ready
                && count == 1
                && let Some(pose) = r.moving.get(&(plugin.to_string(), name.to_string()))
            {
                if let Some((position, rotation)) = pose {
                    answer["position"] = json!(position);
                    answer["rotation"] = json!(rotation);
                    if input["material"] == true {
                        let key = (plugin.to_owned(), name.to_owned());
                        answer["material_revision"] = json!(r.loads.get(&key).map(|(rev, _)| rev));
                        answer["collider_generation"] =
                            json!(r.installed.get(&key).map(|m| m.tag.collider_generation));
                        answer["ordinary_frame"] = json!(r.ordinary_frame);
                    }
                } else {
                    answer["ready"] = json!(false);
                }
            }
        }
        Ok(answer)
    })
}

pub(crate) fn publish(
    meshes: &PluginMeshes,
    context: &rp::RapierContextColliders,
    shapes: &Query<(&rp::Collider, &rp::RapierColliderHandle, &PluginMemberTag)>,
) {
    RECEIPTS.with_borrow_mut(|r| {
        r.tick = meshes.tick;
        r.pending.retain(|key, solid| {
            let old = r.installed.get(key);
            if !*solid {
                if old.is_some_and(|old| context.colliders.contains(old.handle)) {
                    return true;
                }
                r.installed.remove(key);
                r.moving.remove(key);
                return false;
            }
            let Some(member) = meshes.members.get(key) else {
                return true;
            };
            let Ok((shape, handle, tag)) = shapes.get(member.entity) else {
                return true;
            };
            let Some(raw) = context.colliders.get(handle.0) else {
                return true;
            };
            // Reusing an entity or Rapier handle alone cannot prove a shape change.
            if tag.incarnation != member.incarnation
                || tag.shape_revision != member.shape_revision
                || !raw.is_enabled()
                || raw.is_sensor()
                || context.collider_entity(handle.0) != Some(member.entity)
                || !Arc::ptr_eq(&raw.shared_shape().0, &shape.raw.0)
                || old.is_some_and(|old| {
                    old.handle != handle.0 && context.colliders.contains(old.handle)
                })
            {
                return true;
            }
            if member.authority != MemberAuthority::Fixed {
                r.moving.insert(key.clone(), None);
            } else {
                r.moving.remove(key);
            }
            r.installed.insert(
                key.clone(),
                Installed {
                    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
                    entity: member.entity,
                    tag: *tag,
                    handle: handle.0,
                },
            );
            false
        });
        for (key, pose) in &mut r.moving {
            *pose = r
                .installed
                .get(key)
                .and_then(|info| context.colliders.get(info.handle))
                .filter(|c| c.is_enabled() && !c.is_sensor())
                .map(|c| {
                    (
                        c.position().translation.to_array(),
                        c.position().rotation.to_array(),
                    )
                });
        }
    });
}

/// Read the solver's combined mass, not just what was submitted on the collider.
pub(crate) fn publish_mass(
    context: &rp::RapierContextColliders,
    bodies: &rp::RapierRigidBodySet,
    loads: &Query<(&ColliderOwner, &MaterialLoad, &rp::RapierRigidBodyHandle)>,
    ordinary_frame: bool,
) {
    RECEIPTS.with_borrow_mut(|r| {
        // A linked frame invalidates this epoch even if the connection later disappears.
        r.ordinary_frame &= ordinary_frame;
        r.loads.clear();
        for (owner, load, handle) in loads {
            let Some(member) = r.installed.get(&owner.0) else {
                continue;
            };
            let Some(body) = bodies.bodies.get(handle.0) else {
                continue;
            };
            let requested = &load.0;
            if !body.is_dynamic()
                || !body.is_enabled()
                || member.tag.incarnation != requested.incarnation
                || member.tag.shape_revision != requested.shape_revision
                || context
                    .colliders
                    .get(member.handle)
                    .and_then(|c| c.parent())
                    != Some(handle.0)
            {
                continue;
            }
            let props = &body.mass_properties().local_mprops;
            let i = props.reconstruct_inertia_matrix();
            let actual = [
                i.x_axis.x, i.y_axis.y, i.z_axis.z, i.y_axis.x, i.z_axis.x, i.z_axis.y,
            ];
            let scale = requested
                .inertia
                .iter()
                .fold(0.0_f32, |v, x| v.max(x.abs()));
            if props.inv_mass == requested.mass.recip()
                && props.local_com.distance(requested.center.into()) <= 1e-5
                && actual
                    .into_iter()
                    .zip(requested.inertia)
                    .all(|(a, b)| (a - b).abs() <= scale * 1e-4)
            {
                r.loads.insert(
                    owner.0.clone(),
                    (requested.material_revision, props.inv_mass),
                );
            }
        }
    });
}

/// Kilograms recovered from the solver at one installed material revision.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn installed_mass(
    plugin: &str,
    mass: &blockloom_plugin_api::mesh::MeshMass,
    revision: u64,
) -> Option<(u64, f64)> {
    RECEIPTS.with_borrow(|r| {
        let key = (plugin.to_owned(), mass.name.clone());
        let tag = &r.installed.get(&key)?.tag;
        let &(rev, inv) = r.loads.get(&key)?;
        (rev == revision
            && !r.pending.contains_key(&key)
            && tag.incarnation == mass.incarnation
            && tag.shape_revision == mass.shape_revision
            && inv.is_finite()
            && inv > 0.)
            .then(|| (tag.collider_generation, f64::from(inv).recip()))
    })
}

/// Only moving members with an installed collider have a fixed-step pose here.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
pub(crate) fn acoustic_pose(
    meshes: &PluginMeshes,
    key: &Key,
    incarnation: u64,
    revision: u64,
) -> Option<(Entity, u64, Transform)> {
    RECEIPTS.with_borrow(|r| {
        let member = meshes.members.get(key)?;
        let installed = r.installed.get(key)?;
        if r.tick == 0
            || r.tick != meshes.tick
            || r.pending.contains_key(key)
            || installed.entity != member.entity
            || member.incarnation != incarnation
            || member.shape_revision != revision
            || installed.tag.incarnation != incarnation
            || installed.tag.shape_revision != revision
            || installed.tag.collider_generation != member.collider_generation
        {
            return None;
        }
        let (position, rotation) = (*r.moving.get(key)?)?;
        Some((
            member.entity,
            member.collider_generation,
            Transform::from_translation(position.into()).with_rotation(Quat::from_array(rotation)),
        ))
    })
}

//! Native joints between stable plugin member sockets.
//!
//! VOXEL and other plugins submit `mesh_joint` effects; this module turns
//! them into Rapier impulse joints at the fixed simulation boundary, keeps
//! shape-only edits on the same joint, and publishes the solver's measured
//! position, speed, load and linear drive contacts after writeback.

use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use blockloom_core::physics::doorway::Side;
use blockloom_core::physics::joints::{
    self, ConstraintKind, ConstraintPlan, ConstraintSpec, Frames, Limit, Motor, MotorMode,
};
use blockloom_core::scene::Mode;
use blockloom_plugin_api::mesh::{
    MeshJoint, MeshJointEnd, MeshJointKind, MeshJointMotorMode, MeshSocket,
};
use blockloom_protocol::RuntimeMessage;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::bridge;
use crate::engine::Engine;
use crate::plugin_meshes::{PluginMember, PluginMeshes};
use crate::plugins::{JointOp, MeshOp};

mod aperture;
pub(crate) use aperture::check_routes;

/// Marks a joint entity created from a plugin joint effect.
#[derive(Component, Clone, Debug)]
pub struct PluginJointLink;

struct Endpoint {
    body: String,
    entity: Entity,
    incarnation: u64,
    shape_revision: u64,
    socket: String,
}

struct Installed {
    entity: Entity,
    plugin: String,
    name: String,
    a: Endpoint,
    b: Endpoint,
    holder_side: Option<Side>,
    spec: ConstraintSpec,
    plan: ConstraintPlan,
    last_position: f32,
}

/// How many fixed steps a joint waits for its missing member meshes before
/// the pending job expires instead of binding an old target later.
const PENDING_JOINT_TICKS: u32 = 600;

struct PendingJoint {
    op: JointOp,
    waited: u32,
}

fn latest(pending: &mut Vec<PendingJoint>, queued: Vec<JointOp>) -> Vec<(JointOp, u32)> {
    let mut seen = HashSet::new();
    let mut work = Vec::new();
    let waiting = pending.drain(..).map(|item| (item.op, item.waited));
    for (op, waited) in waiting.chain(queued.into_iter().map(|op| (op, 0))).rev() {
        // Retain removals before a recreation but install just the final Set.
        match &op {
            JointOp::Set { plugin, joint } => {
                if !seen.insert((plugin.clone(), joint.name.clone())) {
                    continue;
                }
            }
            JointOp::Remove { plugin, name } => {
                seen.insert((plugin.clone(), name.clone()));
            }
            JointOp::Clear => {
                work.push((op, waited));
                break;
            }
        }
        work.push((op, waited));
    }
    work.reverse();
    work
}

/// Every installed plugin joint and effects waiting for their member meshes.
#[derive(Resource, Default)]
pub struct PluginJoints {
    items: HashMap<(String, String), Installed>,
    pending: Vec<PendingJoint>,
}

#[cfg(test)]
impl PluginJoints {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

enum Resolved {
    Installing,
    Ready(Endpoint, MeshSocket),
    Missing,
    Stale(String),
}

// The fixed step may see the joint before Update installs its matching meshes.
fn publishing(plugin: &str, end: &MeshJointEnd, ops: &[MeshOp]) -> bool {
    for op in ops.iter().rev() {
        match op {
            MeshOp::Clear => break,
            MeshOp::Remove {
                plugin: owner,
                name,
            } if owner == plugin && *name == end.body => break,
            MeshOp::Put {
                plugin: owner,
                mesh,
            } if owner == plugin && mesh.name == end.body => {
                return mesh.member.as_ref().is_some_and(|member| {
                    member.incarnation == end.incarnation
                        && member.shape_revision == end.shape_revision
                });
            }
            _ => {}
        }
    }
    false
}

fn resolve_endpoint(
    plugin: &str,
    end: &MeshJointEnd,
    members: &PluginMeshes,
    changes: &[MeshOp],
    resetting: bool,
) -> Resolved {
    let key = (plugin.to_string(), end.body.clone());
    let member = members.members.get(&key);
    let current = member.is_some_and(|m| {
        m.incarnation == end.incarnation && m.shape_revision == end.shape_revision
    });
    if (resetting || !current) && publishing(plugin, end, changes) {
        return Resolved::Installing;
    }
    let Some(member) = member else {
        return Resolved::Missing;
    };
    if !current {
        return Resolved::Stale(format!(
            "{plugin}: joint endpoint {} is at incarnation {} revision {}, not incarnation {} revision {}: use the current member or remove the stale joint",
            end.body,
            member.incarnation,
            member.shape_revision,
            end.incarnation,
            end.shape_revision
        ));
    }
    let Some(socket) = member.sockets.get(&end.socket) else {
        return Resolved::Stale(format!(
            "{plugin}: joint endpoint {} has no socket {}: define the socket before joining",
            end.body, end.socket
        ));
    };
    Resolved::Ready(
        Endpoint {
            body: end.body.clone(),
            entity: member.entity,
            incarnation: member.incarnation,
            shape_revision: member.shape_revision,
            socket: end.socket.clone(),
        },
        *socket,
    )
}

fn make_spec(joint: &MeshJoint) -> ConstraintSpec {
    let kind = match joint.kind {
        MeshJointKind::Fixed => ConstraintKind::Fixed,
        MeshJointKind::Hinge => ConstraintKind::Hinge,
        MeshJointKind::Slider => ConstraintKind::Slider,
    };
    let mut spec = ConstraintSpec::of(kind, Mode::ThreeD);
    spec.enabled = joint.enabled;
    spec.limit = Limit {
        enabled: joint.limit.enabled,
        min: joint.limit.min,
        max: joint.limit.max,
    };
    spec.motor = Motor {
        mode: match joint.motor.mode {
            MeshJointMotorMode::Off => MotorMode::Off,
            MeshJointMotorMode::Velocity => MotorMode::Velocity,
            MeshJointMotorMode::Position => MotorMode::Position,
        },
        target: joint.motor.target,
        max_force: joint.motor.max_force,
        stiffness: joint.motor.stiffness,
        damping: joint.motor.damping,
    };
    spec.break_force = joint.break_force;
    spec.break_torque = joint.break_torque;
    spec.enable_collision = joint.enable_collision;
    spec
}

fn make_plan(
    plugin: &str,
    joint: &MeshJoint,
    spec: &ConstraintSpec,
    a: &MeshSocket,
    b: &MeshSocket,
) -> ConstraintPlan {
    ConstraintPlan {
        actor: format!("plugin:{plugin}/{}", joint.a.body),
        target: Some(format!("plugin:{plugin}/{}", joint.b.body)),
        handle: joint.name.clone(),
        spec: spec.clone(),
        frames: Frames {
            position_a: a.anchor,
            rotation_a: a.rotation,
            position_b: b.anchor,
            rotation_b: b.rotation,
        },
    }
}

fn report_error(message: String) {
    bridge::send(&RuntimeMessage::Error {
        actor: String::new(),
        message,
    });
}

// Rapier can recycle touching pairs without consulting a new joint filter.
fn refilter_contacts(commands: &mut Commands, body: Entity) {
    commands.entity(body).queue(|mut entity: EntityWorldMut| {
        if let Some(mut shape) = entity.get_mut::<rp::Collider>() {
            shape.set_changed();
        }
    });
}

fn install(
    commands: &mut Commands,
    joint: &MeshJoint,
    plugin: &str,
    a: &MeshSocket,
    b: &MeshSocket,
    a_end: Endpoint,
    b_end: Endpoint,
    holder_side: Option<Side>,
) -> Installed {
    let spec = make_spec(joint);
    let plan = make_plan(plugin, joint, &spec, a, b);
    let data = crate::constraints::d3::build(&plan, &spec);
    if !spec.enable_collision {
        refilter_contacts(commands, a_end.entity);
    }
    let mut entity = commands.spawn((
        Name::new(format!("plugin joint {plugin}/{}", joint.name)),
        rp::ImpulseJoint::new(b_end.entity, data),
        PluginJointLink,
        ChildOf(a_end.entity),
    ));
    if !spec.enabled {
        entity.insert(rp::ImpulseJointDisabled);
    }
    Installed {
        entity: entity.id(),
        plugin: plugin.to_string(),
        name: joint.name.clone(),
        a: a_end,
        b: b_end,
        holder_side,
        spec,
        plan,
        last_position: 0.0,
    }
}

fn update_existing(
    commands: &mut Commands,
    item: &mut Installed,
    joint: &MeshJoint,
    plugin: &str,
    a: &MeshSocket,
    b: &MeshSocket,
    a_end: Endpoint,
    b_end: Endpoint,
) {
    let spec = make_spec(joint);
    let plan = make_plan(plugin, joint, &spec, a, b);
    if item.spec == spec && item.plan.frames == plan.frames {
        item.a = a_end;
        item.b = b_end;
        return;
    }
    let mut data = crate::constraints::d3::build(&plan, &spec);
    if spec.enable_collision != item.spec.enable_collision {
        refilter_contacts(commands, a_end.entity);
    }
    if spec.enabled {
        commands
            .entity(item.entity)
            .remove::<rp::ImpulseJointDisabled>();
    } else {
        commands
            .entity(item.entity)
            .insert(rp::ImpulseJointDisabled);
    }
    commands
        .entity(item.entity)
        .queue(move |mut entity: EntityWorldMut| {
            if let Some(mut installed) = entity.get_mut::<rp::ImpulseJoint>() {
                data.raw.second_to_first = installed.data.as_ref().raw.second_to_first;
                installed.data = data.into();
            }
        });
    item.a = a_end;
    item.b = b_end;
    item.spec = spec;
    item.plan = plan;
}

// Check both queues before either schedule can remove an occupied socket.
pub(crate) fn blocks_edit(
    doors: Option<&mut crate::doorways3::Doorways3>,
    engine: &Engine,
    joints: &PluginJoints,
) -> bool {
    let Some(doors) = doors.filter(|d| d.has_continuous_pair()) else {
        return false;
    };
    let changes = &engine.plugins;
    if changes.meshes.iter().any(|op| matches!(op, MeshOp::Clear)) {
        return false;
    }
    let same = |a: &Endpoint, b: &MeshJointEnd| {
        a.body == b.body
            && a.socket == b.socket
            && a.incarnation == b.incarnation
            && a.shape_revision == b.shape_revision
    };
    for item in joints.items.values().filter(|j| j.holder_side.is_some()) {
        let replaces = changes.meshes.iter().any(|op| {
            let (plugin, name) = match op {
                MeshOp::Put { plugin, mesh } => (plugin, &mesh.name),
                MeshOp::Remove { plugin, name } => (plugin, name),
                _ => return false,
            };
            *plugin == item.plugin && (*name == item.a.body || *name == item.b.body)
        });
        let detached = changes.joints.iter().any(|op| {
            matches!(op, JointOp::Remove { plugin, name } if *plugin == item.plugin && *name == item.name)
        });
        let rebinds = changes
            .joints
            .iter()
            .chain(joints.pending.iter().map(|p| &p.op))
            .any(|op| {
                matches!(op, JointOp::Set { plugin, joint }
                if *plugin == item.plugin && joint.name == item.name
                    && (detached || !same(&item.a, &joint.a) || !same(&item.b, &joint.b)
                        || make_spec(joint).kind != item.spec.kind))
            });
        if replaces || rebinds {
            doors.stopped.get_or_insert(
                "Plugin joint spans a portal: restart and detach before editing either member",
            );
            return true;
        }
    }
    false
}

/// Applies queued plugin joint effects before the fixed physics step.
pub fn apply_ops(
    mut commands: Commands,
    mut engine: NonSendMut<Engine>,
    mut joints: ResMut<PluginJoints>,
    meshes: Res<PluginMeshes>,
    mut doors: Option<ResMut<crate::doorways3::Doorways3>>,
    live: Query<Entity, With<PluginJointLink>>,
    poses: Query<(&Transform, &rp::Collider), With<rp::RigidBody>>,
) {
    if engine.plugins.joints.is_empty() && joints.pending.is_empty() {
        return;
    }
    if blocks_edit(doors.as_deref_mut(), &engine, &joints) {
        return;
    }
    let queued = std::mem::take(&mut engine.plugins.joints);
    let work = latest(&mut joints.pending, queued);
    let resetting = engine
        .plugins
        .meshes
        .iter()
        .any(|op| matches!(op, MeshOp::Clear));
    let mut pending = Vec::new();
    for (op, waited) in work {
        match op {
            JointOp::Clear => clear(&mut joints, &mut commands),
            JointOp::Remove { plugin, name } => {
                if let Some(item) = joints.items.remove(&(plugin.clone(), name.clone())) {
                    commands.entity(item.entity).despawn();
                }
            }
            JointOp::Set { plugin, joint } => {
                if let Err(message) = joint.check() {
                    report_error(format!("{plugin}: {message}"));
                    continue;
                }
                let resolve = |end: &MeshJointEnd| {
                    let changes = if waited == 0 {
                        engine.plugins.meshes.as_slice()
                    } else {
                        &[]
                    };
                    resolve_endpoint(&plugin, end, &meshes, changes, resetting)
                };
                let (a_end, a_socket, b_end, b_socket) = match (
                    resolve(&joint.a),
                    resolve(&joint.b),
                ) {
                    (Resolved::Stale(message), _) | (_, Resolved::Stale(message)) => {
                        report_error(message);
                        continue;
                    }
                    (Resolved::Installing, _) | (_, Resolved::Installing) => {
                        // Replacing members cancels old waits. Keep the new Set with its puts.
                        engine.plugins.joints.push(JointOp::Set { plugin, joint });
                        continue;
                    }
                    (Resolved::Missing, _) | (_, Resolved::Missing) => {
                        if waited >= PENDING_JOINT_TICKS {
                            report_error(format!(
                                "{plugin}: joint {} endpoints never appeared after {PENDING_JOINT_TICKS} ticks: check the member meshes",
                                joint.name
                            ));
                        } else {
                            pending.push(PendingJoint {
                                op: JointOp::Set { plugin, joint },
                                waited: waited + 1,
                            });
                        }
                        continue;
                    }
                    (Resolved::Ready(a, sa), Resolved::Ready(b, sb)) => (a, sa, b, sb),
                };
                let key = (plugin.clone(), joint.name.clone());
                if let Some(item) = joints.items.get_mut(&key)
                    && live.contains(item.entity)
                    && item.a.entity == a_end.entity
                    && item.b.entity == b_end.entity
                {
                    update_existing(
                        &mut commands,
                        item,
                        &joint,
                        &plugin,
                        &a_socket,
                        &b_socket,
                        a_end,
                        b_end,
                    );
                } else {
                    let side = if let Some(d) =
                        doors.as_deref_mut().filter(|d| d.has_continuous_pair())
                    {
                        match aperture::route(d, &poses, (&a_end, &a_socket), (&b_end, &b_socket)) {
                            Ok(side) => side,
                            Err(reason) => {
                                d.stopped.get_or_insert(reason);
                                continue;
                            }
                        }
                    } else {
                        None
                    };
                    if let Some(old) = joints.items.remove(&key)
                        && live.contains(old.entity)
                    {
                        commands.entity(old.entity).despawn();
                    }
                    let item = install(
                        &mut commands,
                        &joint,
                        &plugin,
                        &a_socket,
                        &b_socket,
                        a_end,
                        b_end,
                        side,
                    );
                    if side.is_some() {
                        // Use the authored joint route without creating another solver body.
                        commands
                            .entity(item.entity)
                            .insert(crate::constraints::ConstraintLink {
                                actor: item.plan.actor.clone(),
                                handle: item.plan.handle.clone(),
                            });
                    }
                    joints.items.insert(key, item);
                }
            }
        }
    }
    joints.pending = pending;
}

/// Removes every joint that names `body`, used when a member is replaced or
/// removed so an old body never receives a new joint target.
pub fn drop_for_body(joints: &mut PluginJoints, plugin: &str, body: &str, commands: &mut Commands) {
    let doomed: Vec<_> = joints
        .items
        .iter()
        .filter(|(_, item)| item.plugin == plugin && (item.a.body == body || item.b.body == body))
        .map(|(key, _)| key.clone())
        .collect();
    for key in doomed {
        if let Some(item) = joints.items.remove(&key) {
            commands.entity(item.entity).despawn();
        }
    }
    // A waiting job that named the removed or replaced body must not bind a
    // later member that happens to reuse its old socket identity.
    joints.pending.retain(|pending| match &pending.op {
        JointOp::Set { plugin: p, joint } => {
            !(p == plugin && (joint.a.body == body || joint.b.body == body))
        }
        _ => true,
    });
}

pub fn clear(joints: &mut PluginJoints, commands: &mut Commands) {
    for (_, item) in joints.items.drain() {
        commands.entity(item.entity).despawn();
    }
    joints.pending.clear();
}

fn endpoint_json(end: &Endpoint, member: &PluginMember) -> serde_json::Value {
    serde_json::json!({
        "body": end.body,
        "socket": end.socket,
        "incarnation": end.incarnation,
        "shape_revision": member.shape_revision,
        "collider_generation": member.collider_generation,
    })
}

// Return one load-bearing point per end. A speculative pair can't plant a foot.
#[cfg(feature = "plugins")]
fn support_at<'a>(
    entity: Entity,
    plugin: &str,
    pairs: impl Iterator<Item = rp::ContactPairView<'a>>,
    owners: &Query<&crate::plugin_meshes::ColliderOwner>,
    poses: &Query<(&Transform, Option<&rp::Velocity>)>,
    meshes: &PluginMeshes,
) -> Option<serde_json::Value> {
    let mut strongest = 0.0;
    let mut best = None;
    for pair in pairs {
        let first = pair.collider1() == Some(entity);
        let Some(other) = (if first {
            pair.collider2()
        } else {
            pair.collider1()
        }) else {
            continue;
        };
        let Ok(owner) = owners.get(other) else {
            continue;
        };
        let key = &owner.0;
        if key.0 != plugin {
            continue;
        }
        let Some(member) = meshes.members.get(key).filter(|m| m.entity == other) else {
            continue;
        };
        let Ok((pose, _)) = poses.get(other) else {
            continue;
        };
        // On compound terrain Rapier records impulses on clusters of triangle contacts.
        for manifold in pair.raw.solver_manifolds() {
            let normal = if first {
                -manifold.data.normal
            } else {
                manifold.data.normal
            };
            if normal.y <= 0. || !normal.is_finite() {
                continue;
            }
            for hit in &manifold.points {
                let impulse = hit.data.impulse;
                let up = normal.y * impulse;
                if !up.is_finite() || up <= strongest || !hit.dist.is_finite() || hit.dist > 0.005 {
                    continue;
                }
                let (part, point) = if first {
                    (manifold.subshape_pos2(), hit.local_p2)
                } else {
                    (manifold.subshape_pos1(), hit.local_p1)
                };
                let local = part.map_or(point, |p| p * point);
                let world = pose.transform_point(local);
                if world.is_finite() {
                    strongest = up;
                    best = Some((&key.1, member, world, local, normal, impulse));
                }
            }
        }
    }
    let (name, member, point, local, normal, impulse) = best?;
    Some(serde_json::json!({
        "body":name, "incarnation":member.incarnation,
        "shape_revision":member.shape_revision, "collider_generation":member.collider_generation,
        "point":point.to_array(), "local":local.to_array(),
        "normal":normal.to_array(), "impulse":impulse,
    }))
}

/// Measures every plugin joint after Rapier writeback and publishes the
/// solver's state for plugin reporters and readback.
#[cfg(feature = "plugins")]
pub fn publish_fixed_joints(
    _engine: NonSend<Engine>,
    mut joints: ResMut<PluginJoints>,
    meshes: Res<PluginMeshes>,
    doors: Res<crate::doorways3::Doorways3>,
    time: Res<Time<Fixed>>,
    impulses: Query<
        (
            &rp::ImpulseJoint,
            &rp::ImpulseJointImpulses,
            Has<rp::ImpulseJointDisabled>,
        ),
        With<PluginJointLink>,
    >,
    poses: Query<(&Transform, Option<&rp::Velocity>)>,
    owners: Query<&crate::plugin_meshes::ColliderOwner>,
    context: rp::ReadRapierContext,
) {
    let dt = time.timestep().as_secs_f32().max(1e-6);
    let tick = meshes.tick;
    let mut published = BTreeMap::new();
    let Some(physics) = context.single().ok().filter(|_| doors.stopped.is_none()) else {
        crate::plugin_services::publish_mesh_joints(published);
        return;
    };
    for item in joints.items.values_mut() {
        let (Ok((a_pose, _)), Ok((b_pose, _))) =
            (poses.get(item.a.entity), poses.get(item.b.entity))
        else {
            continue;
        };
        let Ok((joint, load, disabled)) = impulses.get(item.entity) else {
            continue;
        };
        if item.holder_side.is_some() && !doors.joint_impulses.contains_key(&item.entity) {
            continue;
        }
        if !physics
            .joints
            .entity2impulse_joint()
            .contains_key(&item.entity)
        {
            continue;
        }
        let member = |end: &Endpoint| {
            meshes
                .members
                .get(&(item.plugin.clone(), end.body.clone()))
                .filter(|m| m.entity == end.entity && m.incarnation == end.incarnation)
        };
        let (Some(a_member), Some(b_member)) = (member(&item.a), member(&item.b)) else {
            continue;
        };
        let enabled = !disabled;
        let holder = crate::constraints::d3::holder_in_target(
            joint.data.as_ref(),
            (a_pose.rotation.to_array(), a_pose.translation.to_array()),
        );
        let position = joints::measure(
            &item.spec,
            &item.plan.frames,
            holder,
            (b_pose.rotation.to_array(), b_pose.translation.to_array()),
        );
        let speed = crate::constraints::travel(item.spec.kind, position, item.last_position) / dt;
        item.last_position = position;
        let endpoint = |end: &Endpoint, member: &PluginMember| {
            let mut result = endpoint_json(end, member);
            if item.spec.kind == ConstraintKind::Slider
                && enabled
                && let Some(support) = support_at(
                    end.entity,
                    &item.plugin,
                    physics.contact_pairs_with(end.entity),
                    &owners,
                    &poses,
                    &meshes,
                )
            {
                result["support"] = support;
            }
            result
        };
        let mut status = serde_json::json!({
            "tick": tick,
            "enabled": enabled,
            "position": position,
            "speed": speed,
            "force": load.linear.length() / dt,
            "torque": load.angular.length() / dt,
            "a": endpoint(&item.a, a_member),
            "b": endpoint(&item.b, b_member),
        });
        if item.holder_side.is_some() {
            status["portal_revision"] = doors.revision().into();
            // Locked-axis reactions and motor impulses are different native rows.
            match item.spec.kind {
                ConstraintKind::Hinge => {
                    status["motor_torque"] =
                        (load.motors[rp::JointAxis::AngX as usize].abs() / dt).into()
                }
                ConstraintKind::Slider => {
                    status["motor_force"] =
                        (load.motors[rp::JointAxis::LinX as usize].abs() / dt).into()
                }
                _ => {}
            }
        }
        published.insert((item.plugin.clone(), item.name.clone()), status);
    }
    crate::plugin_services::publish_mesh_joints(published);
}

#[cfg(test)]
mod tests {
    mod portal;
    use super::*;
    use crate::plugin_meshes::{MemberAuthority, PluginMeshes};
    use crate::plugins::{JointOp, MeshOp};
    use bevy::math::Quat;
    use blockloom_core::project::Project;
    use blockloom_plugin_api::mesh::{
        ColliderBox, ColliderKind, MeshBlend, MeshBody, MeshData, MeshJointEnd, MeshJointKind,
        MeshJointLimit, MeshJointMotor, MeshJointMotorMode, MeshMember, MeshSocket,
    };
    use blockloom_plugin_host::services::ServiceProvider;
    use std::sync::mpsc;

    const PLUGIN: &str = "p";

    fn axis_frame(axis: [f32; 3]) -> [f32; 4] {
        Quat::from_rotation_arc(Vec3::X, Vec3::from(axis).normalize()).to_array()
    }

    fn mesh(
        name: &str,
        origin: [f32; 3],
        boxes: Vec<ColliderBox>,
        body: Option<MeshBody>,
        member: Option<MeshMember>,
    ) -> MeshData {
        let positions = vec![
            -0.5, 0.0, -0.5, 0.5, 0.0, -0.5, 0.5, 0.0, 0.5, -0.5, 0.0, 0.5,
        ];
        let data = MeshData {
            name: name.to_string(),
            positions,
            normals: [0.0, 1.0, 0.0].repeat(4).to_vec(),
            colors: [1.0, 1.0, 1.0, 1.0].repeat(4).to_vec(),
            indices: vec![0, 2, 1, 0, 3, 2],
            origin,
            emission: None,
            roughness: 0.9,
            transition_ms: 0,
            collider: true,
            collider_kind: ColliderKind::Compound,
            collider_boxes: boxes,
            member,
            blend: MeshBlend::Opaque,
            texture_layers: Vec::new(),
            layers: Vec::new(),
            gpu: None,
            uvs: Vec::new(),
            texture: None,
            cull_cell: None,
            body,
        };
        data.check().unwrap();
        data
    }

    fn member(incarnation: u64, revision: u64, sockets: &[(&str, [f32; 3])]) -> MeshMember {
        let mut map = BTreeMap::new();
        for (name, _) in sockets {
            map.insert(
                (*name).to_string(),
                MeshSocket {
                    anchor: [0.0, 0.0, 0.0],
                    rotation: axis_frame([0.0, 0.0, 1.0]),
                },
            );
        }
        MeshMember {
            incarnation,
            shape_revision: revision,
            grid_origin: [0.0; 3],
            sockets: map,
            center_of_mass: None,
        }
    }

    fn put(_name: &str, mesh: MeshData) -> MeshOp {
        MeshOp::Put {
            plugin: PLUGIN.to_string(),
            mesh: mesh.into(),
        }
    }

    fn hinge(target: f32, force: f32) -> JointOp {
        JointOp::Set {
            plugin: PLUGIN.to_string(),
            joint: MeshJoint {
                name: "lift".into(),
                a: MeshJointEnd {
                    body: "deck".into(),
                    socket: "bearing".into(),
                    incarnation: 1,
                    shape_revision: 1,
                },
                b: MeshJointEnd {
                    body: "chassis".into(),
                    socket: "base".into(),
                    incarnation: 1,
                    shape_revision: 1,
                },
                kind: MeshJointKind::Hinge,
                enabled: true,
                limit: MeshJointLimit::default(),
                motor: MeshJointMotor {
                    mode: MeshJointMotorMode::Velocity,
                    target,
                    max_force: force,
                    stiffness: 100.0,
                    damping: 500.0,
                },
                break_force: None,
                break_torque: None,
                enable_collision: false,
            },
        }
    }

    fn app() -> App {
        let mut project = Project::starter("hinge", Mode::ThreeD);
        project.active_scene_mut().actors.clear();
        let (_tx, rx) = mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.project = project;
        let mut app = crate::simulation::headless(engine, Mode::ThreeD, false);
        app.init_resource::<Assets<StandardMaterial>>();
        app.add_systems(Update, crate::plugin_meshes::sync);
        app
    }

    fn queue(app: &mut App, meshes: Vec<MeshOp>, joints: Vec<JointOp>) {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        engine.plugins.meshes.extend(meshes);
        engine.plugins.joints.extend(joints);
    }

    fn step(app: &mut App, n: usize) {
        for _ in 0..n {
            app.update();
        }
    }

    fn setup(app: &mut App, with_stop: bool, target: f32) {
        let chassis = mesh(
            "chassis",
            [0.0, 2.0, 0.0],
            vec![ColliderBox {
                center: [0.0, -0.5, 0.0],
                half_extents: [0.5, 0.5, 0.5],
            }],
            Some(MeshBody {
                mass: 0.0,
                velocity: [0.0; 3],
                angular_velocity: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                kinematic: true,
            }),
            Some(member(1, 1, &[("base", [0.0, 0.0, 0.0])])),
        );
        let deck = mesh(
            "deck",
            [0.0, 2.0, 0.0],
            vec![ColliderBox {
                center: [2.0, 0.0, 0.0],
                half_extents: [2.0, 0.2, 0.5],
            }],
            Some(MeshBody {
                mass: 10.0,
                velocity: [0.0; 3],
                angular_velocity: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                kinematic: false,
            }),
            Some(member(1, 1, &[("bearing", [0.0, 0.0, 0.0])])),
        );
        let mut meshes = vec![put("chassis", chassis), put("deck", deck)];
        if with_stop {
            let stop = mesh(
                "stop",
                [3.0, 3.0, 0.0],
                vec![ColliderBox {
                    center: [0.0, 0.0, 0.0],
                    half_extents: [0.8, 0.4, 0.8],
                }],
                None,
                None,
            );
            meshes.push(put("stop", stop));
        }
        queue(app, meshes, vec![hinge(target, 500.0)]);
        step(app, 4);
    }

    fn deck_entity(app: &mut App) -> Entity {
        app.world()
            .resource::<PluginMeshes>()
            .members
            .get(&(PLUGIN.to_string(), "deck".to_string()))
            .unwrap()
            .entity
    }

    fn angle_z(q: Quat) -> f32 {
        2.0 * q.z.atan2(q.w)
    }

    fn deck_angle(app: &mut App) -> f32 {
        let entity = deck_entity(app);
        let transform = app.world().get::<Transform>(entity).unwrap();
        angle_z(transform.rotation.normalize())
    }

    #[test]
    fn a_motorized_hinge_stalls_on_a_block_and_resumes_when_cleared() {
        let mut free = app();
        setup(&mut free, false, 60.0);
        step(&mut free, 90);
        let free_angle = deck_angle(&mut free);

        let mut blocked = app();
        setup(&mut blocked, true, 60.0);
        let before = deck_angle(&mut blocked);
        step(&mut blocked, 90);
        let blocked_angle = deck_angle(&mut blocked);
        assert!(
            free_angle > 1.0,
            "the free motor should turn the arm, got {free_angle}"
        );
        assert!(
            blocked_angle < before + 0.5,
            "the obstruction must stall the motor: {before} -> {blocked_angle}, free {free_angle}"
        );
        assert!(
            blocked_angle < free_angle * 0.6,
            "blocked arm {blocked_angle} vs free {free_angle}"
        );

        // The load is real: the joint reports nonzero torque while blocked.
        let status = crate::plugin_services::WorldQueries
            .call(
                PLUGIN,
                "world.mesh_joint",
                &serde_json::json!({"name":"lift"}),
            )
            .unwrap()
            .unwrap();
        assert!(status["torque"].as_f64().unwrap_or(-1.0) > 0.1, "{status}");

        // Remove the independent stop; the same motor and joint resume.
        queue(
            &mut blocked,
            vec![MeshOp::Remove {
                plugin: PLUGIN.into(),
                name: "stop".into(),
            }],
            vec![],
        );
        step(&mut blocked, 60);
        let resumed = deck_angle(&mut blocked);
        assert!(
            resumed > blocked_angle + 0.5,
            "clearing the stop should let the joint resume: {blocked_angle} -> {resumed}"
        );
    }

    #[test]
    fn a_shape_edit_keeps_the_body_and_joint_and_the_motor_can_reverse() {
        let mut app = app();
        setup(&mut app, false, 30.0);
        let entity = deck_entity(&mut app);
        let joint_entity = app
            .world()
            .resource::<PluginJoints>()
            .items
            .values()
            .next()
            .unwrap()
            .entity;
        step(&mut app, 45);
        let before = deck_angle(&mut app);

        let mut edited = mesh(
            "deck",
            [0.0, 2.0, 0.0],
            vec![ColliderBox {
                center: [2.0, 0.0, 0.0],
                half_extents: [1.8, 0.2, 0.5],
            }],
            Some(MeshBody {
                mass: 9.0,
                velocity: [0.0; 3],
                angular_velocity: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                kinematic: false,
            }),
            Some(member(1, 2, &[("bearing", [0.0, 0.0, 0.0])])),
        );
        // Mark the mesh as a solver-owned member update, not a teleport.
        edited.origin = [99.0, 99.0, 99.0];
        queue(&mut app, vec![put("deck", edited)], vec![]);
        step(&mut app, 2);

        assert_eq!(deck_entity(&mut app), entity, "same solver entity");
        let state = app.world().get::<rp::RigidBody>(entity).unwrap();
        assert_eq!(*state, rp::RigidBody::Dynamic);
        let member = app
            .world()
            .resource::<PluginMeshes>()
            .members
            .get(&(PLUGIN.to_string(), "deck".to_string()))
            .unwrap()
            .clone();
        assert_eq!(member.incarnation, 1);
        assert_eq!(member.shape_revision, 2);
        assert_eq!(member.collider_generation, 2);
        assert_eq!(member.authority, MemberAuthority::Dynamic);
        let tag = app
            .world()
            .get::<crate::plugin_meshes::PluginMemberTag>(entity)
            .unwrap();
        assert_eq!(tag.shape_revision, 2);
        assert_eq!(
            app.world()
                .resource::<PluginJoints>()
                .items
                .values()
                .next()
                .unwrap()
                .entity,
            joint_entity
        );
        let transform = app.world().get::<Transform>(entity).unwrap().translation;
        assert!(
            transform.x < 50.0,
            "solver pose was kept, not replaced: {transform:?}"
        );

        // Reverse the bounded motor; the arm turns back the other way.
        queue(
            &mut app,
            vec![],
            vec![JointOp::Set {
                plugin: PLUGIN.into(),
                joint: MeshJoint {
                    name: "lift".into(),
                    a: MeshJointEnd {
                        body: "deck".into(),
                        socket: "bearing".into(),
                        incarnation: 1,
                        shape_revision: 2,
                    },
                    b: MeshJointEnd {
                        body: "chassis".into(),
                        socket: "base".into(),
                        incarnation: 1,
                        shape_revision: 1,
                    },
                    kind: MeshJointKind::Hinge,
                    enabled: true,
                    limit: MeshJointLimit::default(),
                    motor: MeshJointMotor {
                        mode: MeshJointMotorMode::Velocity,
                        target: -30.0,
                        max_force: 500.0,
                        stiffness: 100.0,
                        damping: 500.0,
                    },
                    break_force: None,
                    break_torque: None,
                    enable_collision: false,
                },
            }],
        );
        step(&mut app, 45);
        let after = deck_angle(&mut app);
        assert!(
            after < before - 0.2,
            "reverse motor should turn back: {before} -> {after}"
        );
    }

    #[test]
    fn a_stale_revision_is_ignored_and_a_recreated_member_drops_old_joints() {
        let mut app = app();
        setup(&mut app, false, 30.0);
        let entity = deck_entity(&mut app);
        let joint_entity = app
            .world()
            .resource::<PluginJoints>()
            .items
            .values()
            .next()
            .unwrap()
            .entity;
        // Revision 0 is stale after revision 1 and must not replace the body.
        let stale = mesh(
            "deck",
            [0.0, 2.0, 0.0],
            vec![ColliderBox {
                center: [2.0, 0.0, 0.0],
                half_extents: [1.0, 0.2, 0.5],
            }],
            Some(MeshBody {
                mass: 5.0,
                velocity: [0.0; 3],
                angular_velocity: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                kinematic: false,
            }),
            Some(member(1, 0, &[("bearing", [0.0, 0.0, 0.0])])),
        );
        queue(&mut app, vec![put("deck", stale)], vec![]);
        step(&mut app, 2);
        assert_eq!(deck_entity(&mut app), entity);
        assert_eq!(
            app.world()
                .resource::<PluginJoints>()
                .items
                .values()
                .next()
                .unwrap()
                .entity,
            joint_entity
        );

        // Recreating the member bumps incarnation and drops the old joint.
        let replacement = mesh(
            "deck",
            [0.0, 2.0, 0.0],
            vec![ColliderBox {
                center: [2.0, 0.0, 0.0],
                half_extents: [2.0, 0.2, 0.5],
            }],
            Some(MeshBody {
                mass: 10.0,
                velocity: [0.0; 3],
                angular_velocity: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                kinematic: false,
            }),
            Some(member(2, 1, &[("bearing", [0.0, 0.0, 0.0])])),
        );
        queue(&mut app, vec![put("deck", replacement)], vec![]);
        step(&mut app, 2);
        assert_ne!(
            deck_entity(&mut app),
            entity,
            "new incarnation is a new body"
        );
        assert!(app.world().resource::<PluginJoints>().is_empty());
        // A joint naming the old incarnation is refused as stale, not attached.
        queue(&mut app, vec![], vec![hinge(30.0, 500.0)]);
        step(&mut app, 3);
        assert!(app.world().resource::<PluginJoints>().is_empty());
    }

    fn member_meshes() -> (MeshData, MeshData) {
        let chassis = mesh(
            "chassis",
            [0.0, 2.0, 0.0],
            vec![ColliderBox {
                center: [0.0, -0.5, 0.0],
                half_extents: [0.5, 0.5, 0.5],
            }],
            Some(MeshBody {
                mass: 0.0,
                velocity: [0.0; 3],
                angular_velocity: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                kinematic: true,
            }),
            Some(member(1, 1, &[("base", [0.0, 0.0, 0.0])])),
        );
        let deck = mesh(
            "deck",
            [0.0, 2.0, 0.0],
            vec![ColliderBox {
                center: [2.0, 0.0, 0.0],
                half_extents: [2.0, 0.2, 0.5],
            }],
            Some(MeshBody {
                mass: 10.0,
                velocity: [0.0; 3],
                angular_velocity: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                kinematic: false,
            }),
            Some(member(1, 1, &[("bearing", [0.0, 0.0, 0.0])])),
        );
        (chassis, deck)
    }

    #[test]
    fn a_joint_queued_with_promoted_members_uses_the_new_sockets_on_the_first_step() {
        let mut app = app();
        let (mut chassis, mut deck) = member_meshes();
        deck.body.as_mut().unwrap().kinematic = true;
        chassis.member.as_mut().unwrap().sockets.clear();
        deck.member.as_mut().unwrap().sockets.clear();
        queue(
            &mut app,
            vec![put("chassis", chassis), put("deck", deck)],
            vec![],
        );
        step(&mut app, 4);
        let old = deck_entity(&mut app);

        let (mut chassis, mut deck) = member_meshes();
        chassis.member.as_mut().unwrap().shape_revision = 2;
        let member = deck.member.as_mut().unwrap();
        member.incarnation = 2;
        member.shape_revision = 2;
        let mut join = hinge(30.0, 500.0);
        let JointOp::Set { joint, .. } = &mut join else {
            unreachable!()
        };
        joint.a.incarnation = 2;
        joint.a.shape_revision = 2;
        joint.b.shape_revision = 2;
        queue(
            &mut app,
            vec![put("chassis", chassis), put("deck", deck)],
            vec![join],
        );
        step(&mut app, 2);
        let deck = deck_entity(&mut app);
        assert_ne!(deck, old);
        let joints = app.world().resource::<PluginJoints>();
        let link = &joints.items[&(PLUGIN.into(), "lift".into())];
        assert_eq!(link.a.entity, deck);
        assert_eq!(link.b.shape_revision, 2);
        assert!(joints.pending.is_empty());
    }

    #[test]
    fn a_stale_endpoint_never_waits_for_the_other_missing_member() {
        let mut app = app();
        let (mut chassis, _) = member_meshes();
        chassis.member.as_mut().unwrap().shape_revision = 2;
        queue(&mut app, vec![put("chassis", chassis)], vec![]);
        step(&mut app, 2);
        queue(&mut app, vec![], vec![hinge(30.0, 500.0)]);
        step(&mut app, 1);
        let joints = app.world().resource::<PluginJoints>();
        assert!(joints.pending.is_empty() && joints.items.is_empty());
        assert!(app.world().non_send::<Engine>().plugins.joints.is_empty());
    }

    #[test]
    fn a_late_remove_cancels_the_batch_and_repeated_sets_create_one_solver_joint() {
        let mut app = app();
        let (chassis, deck) = member_meshes();
        let remove = || JointOp::Remove {
            plugin: PLUGIN.into(),
            name: "lift".into(),
        };
        queue(
            &mut app,
            vec![put("chassis", chassis), put("deck", deck)],
            vec![hinge(30.0, 500.0), remove()],
        );
        step(&mut app, 2);
        let joints = app.world().resource::<PluginJoints>();
        assert!(joints.pending.is_empty() && joints.items.is_empty());
        queue(
            &mut app,
            vec![],
            vec![
                hinge(10.0, 500.0),
                remove(),
                hinge(30.0, 500.0),
                hinge(-30.0, 500.0),
            ],
        );
        step(&mut app, 2);
        let joints = app.world().resource::<PluginJoints>();
        assert_eq!(
            joints.items[&(PLUGIN.into(), "lift".into())]
                .spec
                .motor
                .target,
            -30.0
        );
        let world = app.world_mut();
        assert_eq!(world.query::<&PluginJointLink>().iter(world).count(), 1);
    }

    #[test]
    fn a_pending_joint_waits_for_missing_members_then_reconnects() {
        let mut app = app();
        queue(&mut app, vec![], vec![hinge(30.0, 500.0)]);
        step(&mut app, 2);
        {
            let joints = app.world().resource::<PluginJoints>();
            assert_eq!(joints.pending.len(), 1, "missing members stay pending");
            assert!(joints.items.is_empty());
        }
        let (chassis, deck) = member_meshes();
        queue(&mut app, vec![put("chassis", chassis)], vec![]);
        step(&mut app, 2);
        assert!(app.world().resource::<PluginJoints>().items.is_empty());
        queue(&mut app, vec![put("deck", deck)], vec![]);
        step(&mut app, 3);
        let joints = app.world().resource::<PluginJoints>();
        assert!(joints.pending.is_empty());
        let item = joints.items.get(&(PLUGIN.into(), "lift".into())).unwrap();
        assert_eq!(item.a.body, "deck");
        assert_eq!(item.b.body, "chassis");
        assert_eq!(item.a.incarnation, 1);
        assert_eq!(item.a.shape_revision, 1);
        assert_eq!(item.spec.motor.target, 30.0);
    }

    #[test]
    fn a_newer_joint_set_supersedes_an_older_waiting_job() {
        let mut app = app();
        queue(&mut app, vec![], vec![hinge(30.0, 500.0)]);
        step(&mut app, 2);
        assert_eq!(app.world().resource::<PluginJoints>().pending.len(), 1);
        queue(&mut app, vec![], vec![hinge(-30.0, 500.0)]);
        step(&mut app, 1);
        {
            let joints = app.world().resource::<PluginJoints>();
            assert_eq!(joints.pending.len(), 1, "only the newest job waits");
        }
        let (chassis, deck) = member_meshes();
        queue(
            &mut app,
            vec![put("chassis", chassis), put("deck", deck)],
            vec![],
        );
        step(&mut app, 3);
        let joints = app.world().resource::<PluginJoints>();
        assert!(joints.pending.is_empty());
        assert_eq!(joints.items.len(), 1);
        assert_eq!(
            joints
                .items
                .get(&(PLUGIN.into(), "lift".into()))
                .unwrap()
                .spec
                .motor
                .target,
            -30.0
        );
    }

    #[test]
    fn removing_a_member_cancels_its_waiting_joint_so_a_reused_identity_cannot_bind() {
        let mut app = app();
        queue(&mut app, vec![], vec![hinge(30.0, 500.0)]);
        step(&mut app, 2);
        assert_eq!(app.world().resource::<PluginJoints>().pending.len(), 1);
        queue(
            &mut app,
            vec![MeshOp::Remove {
                plugin: PLUGIN.into(),
                name: "deck".into(),
            }],
            vec![],
        );
        step(&mut app, 1);
        assert!(app.world().resource::<PluginJoints>().pending.is_empty());
        let (chassis, deck) = member_meshes();
        queue(
            &mut app,
            vec![put("chassis", chassis), put("deck", deck)],
            vec![],
        );
        step(&mut app, 4);
        assert!(
            app.world().resource::<PluginJoints>().is_empty(),
            "a cancelled wait must not bind a later member with the same identity"
        );
    }

    #[test]
    fn a_waiting_joint_expires_instead_of_binding_late_members() {
        let mut app = app();
        queue(&mut app, vec![], vec![hinge(30.0, 500.0)]);
        step(&mut app, 2);
        assert_eq!(app.world().resource::<PluginJoints>().pending.len(), 1);
        step(&mut app, PENDING_JOINT_TICKS as usize + 2);
        let joints = app.world().resource::<PluginJoints>();
        assert!(joints.pending.is_empty(), "expired wait is cleared");
        assert!(joints.items.is_empty());
        let (chassis, deck) = member_meshes();
        queue(
            &mut app,
            vec![put("chassis", chassis), put("deck", deck)],
            vec![],
        );
        step(&mut app, 4);
        assert!(
            app.world().resource::<PluginJoints>().is_empty(),
            "late members cannot satisfy an expired job"
        );
    }
}

#[cfg(all(test, feature = "plugins"))]
mod voxel_integration_tests {
    mod creature;
    mod material;
    mod portal;
    mod split;
    mod stepper;

    use super::*;
    use crate::plugin_meshes::{PluginBody, PluginMeshes};
    use crate::plugins::{self, MeshOp};
    use blockloom_core::physics::controller::CharacterControllerSpec;
    use blockloom_core::physics::motor::{CharacterMotorSpec, MotorOwner, MoveSpace};
    use blockloom_core::project::{Actor, Project};
    use blockloom_core::scene::Visual;
    use blockloom_plugin_api::manifest::Capability;
    use blockloom_plugin_api::mesh::{ColliderBox, ColliderKind, MeshBlend, MeshData};
    use blockloom_plugin_api::record::PluginRecord;
    use blockloom_plugin_api::schema::{HookSchema, Stage};
    use blockloom_plugin_host::module::CodeModule;
    use blockloom_plugin_host::native::NativeModule;
    use blockloom_plugin_host::services::HostServices;
    use blockloom_plugin_host::world::{Preloaded, WorldPlugins};
    use serde_json::{Value, json};
    use std::collections::BTreeSet;
    use std::sync::Arc;
    use std::sync::mpsc;

    const VOXEL: &str = "com.blockworked.voxel";

    fn step(app: &mut App, n: usize) {
        for _ in 0..n {
            app.update();
        }
    }

    fn hook(name: &str, stage: Stage) -> HookSchema {
        HookSchema {
            name: name.into(),
            stage,
            before: Vec::new(),
            after: Vec::new(),
        }
    }

    fn voxel_app() -> App {
        voxel_app_with_rider(None).0
    }

    /// A VOXEL world with an optional project player actor dressed by the
    /// normal physics install, so the character controller and motor run.
    fn voxel_app_with_rider(rider: Option<[f32; 3]>) -> (App, Option<String>) {
        voxel_app_with_store(rider, None)
    }

    fn voxel_app_with_store(
        rider: Option<[f32; 3]>,
        store: Option<&std::path::Path>,
    ) -> (App, Option<String>) {
        let mut project = Project::starter("voxel lift", Mode::ThreeD);
        project.active_scene_mut().actors.clear();
        project.plugin_resources.push(PluginRecord::new(
            VOXEL,
            "world",
            1,
            json!({
                "preset":"empty",
                "size":[32,16,32],
                "min_cell":[0,0,0],
                "seed":73491,
                "persistent":store.is_some(),
                "voxel_size":1.0,
                "origin":[0.0,0.0,0.0],
                "solid":true,
                "streamed":false,
                "lighting":false,
                "ticks":false,
                "gpu_meshing":false
            }),
        ));
        let player = rider.map(|at| {
            let id = project.add_actor(Actor::new(
                "Player",
                Visual::Capsule {
                    color: "#ffffff".into(),
                    radius: 0.4,
                    height: 1.8,
                },
            ));
            let library = project.physics.materials.clone();
            let scene = project.active_scene_mut();
            let actor = scene.actors.iter_mut().find(|a| a.id == id).unwrap();
            actor.components.remove("Look");
            actor.components.placement_mut().position = at;
            let mut controller = CharacterControllerSpec::default();
            controller.radius = 0.4;
            controller.height = 1.8;
            scene
                .set_character_controller(&id, controller, &library)
                .unwrap();
            let mut spec = CharacterMotorSpec::for_mode(Mode::ThreeD);
            spec.owner = MotorOwner::Script;
            spec.space = MoveSpace::World;
            scene.set_character_motor(&id, spec, &library).unwrap();
            id
        });
        let (_tx, rx) = mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.project = project;
        let mut app = crate::simulation::headless(engine, Mode::ThreeD, false);
        app.init_resource::<Assets<StandardMaterial>>();
        app.add_systems(Update, crate::plugin_meshes::sync);
        let (project, entities) = {
            let engine = app.world().non_send::<Engine>();
            (engine.project.clone(), engine.entities.clone())
        };
        {
            let mut commands = app.world_mut().commands();
            crate::physics_install::install_with(
                &mut commands,
                &project,
                &entities,
                &blockloom_core::physics::cook::NoCollisionData,
            );
        }
        app.world_mut().flush();
        let mut services = HostServices::new(env!("CARGO_PKG_VERSION"))
            .with_provider(Arc::new(crate::plugin_services::WorldQueries));
        if let Some(dir) = store {
            services = services.with_save_store(Arc::new(
                blockloom_plugin_host::storage::DiskStore::new(dir, false),
            ));
        }
        let module = unsafe {
            NativeModule::from_entry(
                blockloom_voxel::blockloom_plugin_entry_v1,
                BTreeSet::from([Capability::ProjectStorage]),
                services.for_plugin(VOXEL),
            )
        }
        .unwrap();
        let world = WorldPlugins::with_modules(vec![Preloaded {
            id: VOXEL.into(),
            module: CodeModule::Native(module),
            hooks: vec![
                hook("tick", Stage::FixedSimulation),
                hook("poses", Stage::PostPhysics),
            ],
            blocks: Vec::new(),
        }])
        .unwrap();
        {
            let mut engine = app.world_mut().non_send_mut::<Engine>();
            plugins::install(&mut engine, world);
        }
        step(&mut app, 2);
        (app, player)
    }

    fn act(app: &mut App, op: &str, args: Value) {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        let outcomes = plugins::act_for_test(&mut engine, VOXEL, op, args);
        for outcome in &outcomes {
            assert!(
                !matches!(outcome, blockloom_plugin_host::world::Outcome::Error { .. }),
                "{outcome:?}"
            );
        }
    }

    fn query(app: &mut App, op: &str, args: &Value) -> Value {
        let engine = app.world().get_non_send::<Engine>().unwrap();
        plugins::query_for_test(engine, VOXEL, op, args)
    }

    fn box_mesh(name: &str, origin: [f32; 3], half: [f32; 3]) -> MeshData {
        let positions = vec![
            -0.5, 0.0, -0.5, 0.5, 0.0, -0.5, 0.5, 0.0, 0.5, -0.5, 0.0, 0.5,
        ];
        let data = MeshData {
            name: name.into(),
            positions,
            normals: [0.0, 1.0, 0.0].repeat(4).to_vec(),
            colors: [1.0, 0.4, 0.2, 1.0].repeat(4).to_vec(),
            indices: vec![0, 2, 1, 0, 3, 2],
            origin,
            emission: None,
            roughness: 0.9,
            transition_ms: 0,
            collider: true,
            collider_kind: ColliderKind::Compound,
            collider_boxes: vec![ColliderBox {
                center: [0.0; 3],
                half_extents: half,
            }],
            member: None,
            blend: MeshBlend::Opaque,
            texture_layers: Vec::new(),
            layers: Vec::new(),
            gpu: None,
            uvs: Vec::new(),
            texture: None,
            cull_cell: None,
            body: None,
        };
        data.check().unwrap();
        data
    }

    fn push_mesh(app: &mut App, mesh: MeshData) {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        engine.plugins.meshes.push(MeshOp::Put {
            plugin: VOXEL.into(),
            mesh: mesh.into(),
        });
    }

    fn push_stop(app: &mut App) {
        push_mesh(
            app,
            box_mesh("lift_stop", [14.5, 7.2, 10.0], [1.0, 0.4, 1.0]),
        );
    }

    fn setup_voxel_machine(app: &mut App, with_stop: bool, target: f32) {
        setup_voxel_machine_limited(app, with_stop, target, None);
    }

    fn setup_voxel_machine_limited(
        app: &mut App,
        with_stop: bool,
        target: f32,
        limit: Option<(f32, f32)>,
    ) {
        setup_deck(app, with_stop, target, limit, false);
    }

    fn setup_deck(
        app: &mut App,
        with_stop: bool,
        target: f32,
        limit: Option<(f32, f32)>,
        late_joint: bool,
    ) {
        for x in 0..4 {
            for z in 0..4 {
                act(app, "set", json!({"x":x,"y":1,"z":z,"material":"stone"}));
                act(app, "set", json!({"x":8 + x,"y":1,"z":z,"material":"wood"}));
            }
        }
        act(
            app,
            "assemble",
            json!({"x1":0,"y1":1,"z1":0,"x2":3,"y2":1,"z2":3,"label":"chassis"}),
        );
        act(
            app,
            "assemble",
            json!({"x1":8,"y1":1,"z1":0,"x2":11,"y2":1,"z2":3,"label":"deck"}),
        );
        let listed = query(app, "assemblies", &json!({}));
        let ids: Vec<u64> = listed["assemblies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_u64().unwrap())
            .collect();
        let (chassis, deck) = (ids[0], ids[1]);
        act(
            app,
            "assembly_place",
            json!({"id":chassis,"x":10.0,"y":5.0,"z":10.0,"yaw":0.0}),
        );
        act(
            app,
            "assembly_place",
            json!({"id":deck,"x":14.0,"y":5.0,"z":10.0,"yaw":0.0}),
        );
        act(
            app,
            "assembly_authority",
            json!({"id":deck,"authority":"dynamic"}),
        );
        act(
            app,
            "assembly_socket",
            json!({"id":chassis,"name":"base","x":3,"y":0,"z":2,"px":4.0,"py":0.5,"pz":2.5,"ax":0.0,"ay":0.0,"az":1.0}),
        );
        act(
            app,
            "assembly_socket",
            json!({"id":deck,"name":"bearing","x":0,"y":0,"z":2,"px":0.0,"py":0.5,"pz":2.5,"ax":0.0,"ay":0.0,"az":1.0}),
        );
        if late_joint {
            // Simulate contacts established before the creator attaches the hinge.
            step(app, 6);
        }
        let mut join = json!({"a":deck,"socket_a":"bearing","b":chassis,"socket_b":"base","name":"lift","kind":"hinge"});
        if let Some((min, max)) = limit {
            join["min"] = json!(min);
            join["max"] = json!(max);
        }
        act(app, "assembly_join", join);
        let joint = query(app, "assembly_joints", &json!({}))["joints"][0]["id"]
            .as_u64()
            .unwrap();
        act(
            app,
            "assembly_joint_motor",
            json!({"id":joint,"mode":"velocity","target":target,"max_force":2000000.0,"damping":1000000.0}),
        );
        if with_stop {
            push_stop(app);
        }
        step(app, 6);
    }

    fn setup_voxel_lift(app: &mut App, with_stop: bool) {
        setup_voxel_machine(app, with_stop, 120.0);
    }

    fn pilot_errors(outcomes: &[blockloom_plugin_host::world::Outcome]) -> Vec<String> {
        let mut errors = Vec::new();
        for outcome in outcomes {
            match outcome {
                blockloom_plugin_host::world::Outcome::Log { level, text, .. }
                    if *level <= blockloom_plugin_api::abi::LOG_ERROR =>
                {
                    errors.push(text.clone());
                }
                blockloom_plugin_host::world::Outcome::Error { message, .. }
                    if !errors.iter().any(|line| line == message) =>
                {
                    errors.push(message.clone());
                }
                _ => {}
            }
        }
        errors
    }

    fn try_act_scoped(app: &mut App, op: &str, args: Value) -> Result<(), String> {
        let outcomes = plugins::act_for_test_scoped(app, VOXEL, op, args);
        let errors = pilot_errors(&outcomes);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    fn act_scoped(app: &mut App, op: &str, args: Value) {
        if let Err(error) = try_act_scoped(app, op, args) {
            panic!("{op}: {error}");
        }
    }

    fn add_seat(app: &mut App, name: &str, cell: [i32; 3], exit: [f32; 3]) {
        let joint = lift_joint(app);
        act_scoped(
            app,
            "assembly_seat",
            json!({
                "id": 1,
                "name": name,
                "x": cell[0],
                "y": cell[1],
                "z": cell[2],
                "joint": joint,
                "speed": 40.0,
                "px": 0.5,
                "py": 2.0,
                "pz": 0.5,
                "ex": exit[0],
                "ey": exit[1],
                "ez": exit[2],
            }),
        );
    }

    fn mount_driver(app: &mut App, actor: &str) -> Value {
        act_scoped(
            app,
            "assembly_mount",
            json!({"id":1,"seat":"driver","actor":actor}),
        );
        step(app, 2);
        query(app, "pilot_status", &json!({}))
    }

    fn drive_pilot(
        app: &mut App,
        actor: &str,
        lease: u64,
        seq: u64,
        target: f32,
    ) -> Result<(), String> {
        try_act_scoped(
            app,
            "assembly_pilot_input",
            json!({
                "actor": actor,
                "lease": lease,
                "seq": seq,
                "mode": "velocity",
                "target": target,
            }),
        )
    }

    /// Repeats pilot input within the timeout window so a long stall test
    /// keeps the drive on; returns the next unused sequence number.
    fn drive_pilot_for(
        app: &mut App,
        player: &str,
        lease: u64,
        mut seq: u64,
        target: f32,
        mut ticks: usize,
    ) -> u64 {
        while ticks > 0 {
            drive_pilot(app, player, lease, seq, target).unwrap();
            seq += 1;
            let chunk = ticks.min(8);
            step(app, chunk);
            ticks -= chunk;
        }
        seq
    }

    fn player_controller_enabled(player: &str) -> bool {
        blockloom_core::physics::controller::spec_of(player)
            .expect("player controller")
            .enabled
    }

    fn insert_mesh_op(app: &mut App, op: MeshOp) {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        engine.plugins.meshes.push(op);
    }

    fn mesh_angle(app: &mut App) -> f32 {
        let entity = app
            .world()
            .resource::<PluginMeshes>()
            .members
            .get(&(VOXEL.to_string(), "assembly/2".to_string()))
            .unwrap()
            .entity;
        let transform = app.world().get::<Transform>(entity).unwrap();
        2.0 * transform.rotation.z.atan2(transform.rotation.w)
    }

    fn deck_entity(app: &App) -> Entity {
        app.world()
            .resource::<PluginMeshes>()
            .members
            .get(&(VOXEL.to_string(), "assembly/2".to_string()))
            .unwrap()
            .entity
    }

    fn lift_joint(app: &mut App) -> u64 {
        query(app, "assembly_joints", &json!({}))["joints"][0]["id"]
            .as_u64()
            .unwrap()
    }

    fn drive_lift(app: &mut App, joint: u64, target: f32) {
        act(
            app,
            "assembly_joint_motor",
            json!({"id":joint,"mode":"velocity","target":target,"max_force":2000000.0,"damping":1000000.0}),
        );
    }

    fn rider_entity(app: &App, player: &str) -> Entity {
        app.world().non_send::<Engine>().entities[player]
    }

    fn rider_local(app: &App, entity: Entity, deck: Entity) -> Vec3 {
        let deck = app.world().get::<Transform>(deck).unwrap();
        let rider = app.world().get::<Transform>(entity).unwrap().translation;
        deck.rotation.inverse() * (rider - deck.translation)
    }

    fn deck_support() -> String {
        PluginBody::new(VOXEL, "assembly/2").0
    }

    #[test]
    fn a_standing_rider_rides_a_real_voxel_dynamic_deck() {
        let (mut app, player) = voxel_app_with_rider(Some([15.0, 7.0, 10.5]));
        let player = player.unwrap();
        setup_voxel_lift(&mut app, false);
        let joint = lift_joint(&mut app);
        drive_lift(&mut app, joint, 25.0);
        step(&mut app, 40);
        assert_eq!(
            blockloom_core::physics::motor::support_of(&player).as_deref(),
            Some(deck_support().as_str()),
            "the stock player must see the named dynamic deck"
        );
        assert_eq!(
            blockloom_core::physics::motor::read_number(&player, "grounded"),
            1.0
        );
        let entity = rider_entity(&app, &player);
        let deck = deck_entity(&app);
        let before = rider_local(&app, entity, deck);
        let start_y = app.world().get::<Transform>(entity).unwrap().translation.y;
        let start_angle = mesh_angle(&mut app);
        let mut lowest = f32::MAX;
        for _ in 0..60 {
            step(&mut app, 1);
            lowest = lowest.min(rider_local(&app, entity, deck).y);
            assert_eq!(
                blockloom_core::physics::motor::support_of(&player).as_deref(),
                Some(deck_support().as_str())
            );
        }
        let after = rider_local(&app, entity, deck);
        let drift = Vec2::new(after.x - before.x, after.z - before.z).length();
        assert!(
            drift <= 0.05,
            "drifted {drift} m on the lift: {before:?} -> {after:?}"
        );
        assert!(
            lowest >= before.y - 0.03,
            "sank into the rising deck: {} -> {lowest}",
            before.y
        );
        let angle = mesh_angle(&mut app);
        assert!(
            angle > start_angle + 0.08,
            "lift did not rise: {start_angle} -> {angle}"
        );
        let end_y = app.world().get::<Transform>(entity).unwrap().translation.y;
        assert!(
            end_y > start_y + 0.2,
            "rider was not lifted: {start_y} -> {end_y}"
        );
    }

    #[test]
    fn jumping_off_a_real_voxel_dynamic_deck_keeps_world_velocity() {
        let (mut app, player) = voxel_app_with_rider(Some([15.0, 7.0, 10.5]));
        let player = player.unwrap();
        setup_voxel_lift(&mut app, false);
        let joint = lift_joint(&mut app);
        drive_lift(&mut app, joint, 25.0);
        step(&mut app, 40);
        assert_eq!(
            blockloom_core::physics::motor::support_of(&player).as_deref(),
            Some(deck_support().as_str())
        );
        drive_lift(&mut app, joint, 60.0);
        step(&mut app, 12);
        assert_eq!(
            blockloom_core::physics::motor::support_of(&player).as_deref(),
            Some(deck_support().as_str()),
            "still on the moving lift before jumping"
        );
        let entity = rider_entity(&app, &player);
        let deck = deck_entity(&app);
        let before = app.world().get::<Transform>(entity).unwrap().translation;
        let start_angle = mesh_angle(&mut app);
        blockloom_core::physics::motor::run_op(&player, "jump", [0.0; 3]).unwrap();
        step(&mut app, 1);
        assert!(
            blockloom_core::physics::motor::support_of(&player).is_none(),
            "left the deck"
        );
        let after = app.world().get::<Transform>(entity).unwrap().translation;
        let dx_jump = after.x - before.x;
        let dz_jump = after.z - before.z;
        assert!(
            dx_jump.hypot(dz_jump) > 0.01,
            "the deck was not moving enough to test inheritance: ({dx_jump}, {dz_jump})"
        );
        let deck_x = app.world().get::<Transform>(deck).unwrap().translation.x;
        drive_lift(&mut app, joint, -60.0);
        step(&mut app, 30);
        let later = app.world().get::<Transform>(entity).unwrap().translation;
        let dx = later.x - after.x;
        let dz = later.z - after.z;
        let want_x = dx_jump * 30.0;
        let want_z = dz_jump * 30.0;
        let error = (dx - want_x).hypot(dz - want_z);
        assert!(
            error <= 0.02,
            "jump kept ({dx}, {dz}) over 0.5 s, expected ({want_x}, {want_z})"
        );
        let end_angle = mesh_angle(&mut app);
        assert!(
            end_angle < start_angle - 0.2,
            "the deck braked and reversed: {start_angle} -> {end_angle}"
        );
        assert!(
            app.world().get::<Transform>(deck).unwrap().translation.x < deck_x - 0.05,
            "the deck did not reverse"
        );
    }

    #[test]
    fn walking_off_a_real_voxel_dynamic_deck_keeps_carrier_once() {
        let (mut app, player) = voxel_app_with_rider(Some([15.0, 7.0, 11.4]));
        let player = player.unwrap();
        setup_voxel_lift(&mut app, false);
        let joint = lift_joint(&mut app);
        drive_lift(&mut app, joint, 25.0);
        step(&mut app, 40);
        assert_eq!(
            blockloom_core::physics::motor::support_of(&player).as_deref(),
            Some(deck_support().as_str())
        );
        drive_lift(&mut app, joint, 60.0);
        blockloom_core::physics::motor::run_op(&player, "intent", [0.0, 0.0, 1.0]).unwrap();
        let entity = rider_entity(&app, &player);
        let deck = deck_entity(&app);
        let mut separated = None;
        for _ in 0..120 {
            let before = app.world().get::<Transform>(entity).unwrap().translation;
            let deck_before = *app.world().get::<Transform>(deck).unwrap();
            step(&mut app, 1);
            let airborne = blockloom_core::physics::motor::read_number(&player, "grounded") == 0.0;
            if blockloom_core::physics::motor::support_of(&player).is_none() && airborne {
                let after = app.world().get::<Transform>(entity).unwrap().translation;
                let deck_after = *app.world().get::<Transform>(deck).unwrap();
                separated = Some((before, after, deck_before, deck_after));
                break;
            }
        }
        let (before, after, deck_before, deck_after) =
            separated.expect("walked off the moving side edge");
        let turn = deck_after.rotation * deck_before.rotation.inverse();
        let carried = deck_after.translation + turn * (before - deck_before.translation) - before;
        let rider_delta = after - before;
        assert!(
            Vec2::new(carried.x, carried.z).length() > 0.015,
            "the deck was not moving enough to test separation carry: {carried}"
        );
        blockloom_core::physics::motor::run_op(&player, "intent", [0.0; 3]).unwrap();
        drive_lift(&mut app, joint, 0.0);
        step(&mut app, 1);
        let air = app.world().get::<Transform>(entity).unwrap().translation;
        let air_delta = air - after;
        let error = (air_delta.x - rider_delta.x).hypot(air_delta.z - rider_delta.z);
        assert!(
            error <= 0.006,
            "walk-off air step ({}, {}) did not match the last carried step ({}, {}); carrier {carried}",
            air_delta.x,
            air_delta.z,
            rider_delta.x,
            rider_delta.z
        );
        assert_eq!(
            blockloom_core::physics::motor::read_number(&player, "grounded"),
            0.0
        );
    }

    #[test]
    fn a_blocked_wall_stops_a_real_voxel_rider_without_tunneling() {
        let (mut app, player) = voxel_app_with_rider(Some([15.5, 7.0, 10.5]));
        let player = player.unwrap();
        setup_voxel_lift(&mut app, false);
        push_mesh(
            &mut app,
            box_mesh("rider_wall", [14.7, 9.0, 10.5], [0.3, 1.9, 2.0]),
        );
        let joint = lift_joint(&mut app);
        drive_lift(&mut app, joint, 25.0);
        let entity = rider_entity(&app, &player);
        let mut min_x = f32::MAX;
        let start_y = app.world().get::<Transform>(entity).unwrap().translation.y;
        for _ in 0..80 {
            step(&mut app, 1);
            let at = app.world().get::<Transform>(entity).unwrap().translation;
            min_x = min_x.min(at.x);
        }
        let end = app.world().get::<Transform>(entity).unwrap().translation;
        let wall_face = 15.0;
        let radius = 0.4;
        assert!(
            min_x >= wall_face + radius - 0.05,
            "the rider sweep was carried through the wall: min x {min_x}, wall face {wall_face}"
        );
        assert!(
            end.x >= wall_face + radius - 0.05,
            "the rider ended inside the wall: {}",
            end.x
        );
        assert!(
            end.y > start_y + 0.5,
            "the rising lift should still carry the blocked rider upward: {start_y} -> {}",
            end.y
        );
        assert_eq!(
            blockloom_core::physics::motor::support_of(&player).as_deref(),
            Some(deck_support().as_str())
        );
        assert!(mesh_angle(&mut app) > 0.2, "the lift did not move");
    }

    #[test]
    fn a_joint_added_after_contact_releases_the_existing_pair() {
        let mut app = voxel_app();
        setup_deck(&mut app, false, 0.0, Some((0.0, 45.0)), true);
        let joint = lift_joint(&mut app);
        step(&mut app, 300);
        drive_lift(&mut app, joint, 36.0);
        step(&mut app, 180);
        let raised = mesh_angle(&mut app);
        assert!((0.73..0.83).contains(&raised), "raised to {raised}");
    }

    #[test]
    fn a_resting_voxel_lift_starts_reverses_and_resumes_after_a_long_stop() {
        let mut app = voxel_app();
        setup_voxel_machine_limited(&mut app, false, 0.0, Some((0.0, 45.0)));
        let joint = lift_joint(&mut app);
        step(&mut app, 300);
        let parked = mesh_angle(&mut app);
        assert!(parked.abs() < 0.03, "parked at {parked}");
        drive_lift(&mut app, joint, 36.0);
        step(&mut app, 300);
        let raised = mesh_angle(&mut app);
        assert!((0.73..0.83).contains(&raised), "raised to {raised}");
        drive_lift(&mut app, joint, -36.0);
        step(&mut app, 300);
        let lowered = mesh_angle(&mut app);
        assert!(lowered.abs() < 0.03, "returned to {lowered}");
        push_stop(&mut app);
        drive_lift(&mut app, joint, 36.0);
        step(&mut app, 300);
        let blocked = mesh_angle(&mut app);
        assert!((0.02..0.4).contains(&blocked), "blocked at {blocked}");
        app.world_mut()
            .non_send_mut::<Engine>()
            .plugins
            .meshes
            .push(MeshOp::Remove {
                plugin: VOXEL.into(),
                name: "lift_stop".into(),
            });
        step(&mut app, 180);
        let resumed = mesh_angle(&mut app);
        assert!((0.73..0.83).contains(&resumed), "resumed to {resumed}");
    }

    #[test]
    fn a_loaded_voxel_lift_stalls_and_resumes_after_the_stop_is_removed() {
        let (mut app, player) = voxel_app_with_rider(Some([13.0, 7.0, 10.5]));
        let player = player.unwrap();
        setup_voxel_lift(&mut app, true);
        let joint = lift_joint(&mut app);
        drive_lift(&mut app, joint, 30.0);
        let before = mesh_angle(&mut app);
        step(&mut app, 120);
        let stalled = mesh_angle(&mut app);
        assert!(
            stalled < before + 0.3,
            "loaded voxel lift moved through its stop: {before} -> {stalled}"
        );
        assert_eq!(
            blockloom_core::physics::motor::support_of(&player).as_deref(),
            Some(deck_support().as_str()),
            "rider stays on the stalled lift"
        );
        let entity = rider_entity(&app, &player);
        let deck = deck_entity(&app);
        let held = rider_local(&app, entity, deck);
        {
            let mut engine = app.world_mut().non_send_mut::<Engine>();
            engine.plugins.meshes.push(MeshOp::Remove {
                plugin: VOXEL.into(),
                name: "lift_stop".into(),
            });
        }
        step(&mut app, 60);
        let resumed = mesh_angle(&mut app);
        let moved = rider_local(&app, entity, deck);
        assert!(
            resumed > stalled + 0.08,
            "cleared loaded voxel lift should resume: {stalled} -> {resumed}"
        );
        let drift = Vec2::new(moved.x - held.x, moved.z - held.z).length();
        assert!(
            drift <= 0.08,
            "rider slipped off the resumed lift: {held:?} -> {moved:?}"
        );
        assert_eq!(
            blockloom_core::physics::motor::support_of(&player).as_deref(),
            Some(deck_support().as_str())
        );
    }

    #[test]
    fn a_real_voxel_lift_stalls_resumes_and_survives_a_shape_edit() {
        let mut free = voxel_app();
        setup_voxel_lift(&mut free, false);
        step(&mut free, 60);
        let free_angle = mesh_angle(&mut free);
        assert!(free_angle > 0.4, "free lift should rise, got {free_angle}");

        let mut blocked = voxel_app();
        setup_voxel_lift(&mut blocked, true);
        let before = mesh_angle(&mut blocked);
        step(&mut blocked, 60);
        let stalled = mesh_angle(&mut blocked);
        assert!(
            stalled < before + 0.35,
            "voxel lift moved through its stop: {before} -> {stalled}, free {free_angle}"
        );
        assert!(
            stalled < free_angle * 0.7,
            "stalled {stalled} vs free {free_angle}"
        );

        // VOXEL reads the solver pose and fixed tick back through the host.
        let summary = query(&mut blocked, "assemblies", &json!({}));
        let deck = summary["assemblies"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == 2)
            .unwrap();
        assert!(
            deck["solver_tick"].as_u64().unwrap() > 0,
            "solver tick was not copied back: {deck}"
        );
        assert_eq!(deck["shape_revision"], 2, "socket attachment");
        let joint = query(&mut blocked, "assembly_joints", &json!({}));
        assert!(joint["joints"][0]["state"]["tick"].as_u64().is_some());

        // A non-bearing voxel edit updates the same solver body and joint.
        let deck_entity = blocked
            .world()
            .resource::<PluginMeshes>()
            .members
            .get(&(VOXEL.to_string(), "assembly/2".to_string()))
            .unwrap()
            .entity;
        let joint_entity = blocked
            .world()
            .resource::<PluginJoints>()
            .items
            .values()
            .next()
            .unwrap()
            .entity;
        act(
            &mut blocked,
            "assembly_set",
            json!({"id":2,"x":2,"y":0,"z":3,"material":"air"}),
        );
        step(&mut blocked, 3);
        assert_eq!(
            blocked
                .world()
                .resource::<PluginMeshes>()
                .members
                .get(&(VOXEL.to_string(), "assembly/2".to_string()))
                .unwrap()
                .entity,
            deck_entity
        );
        assert_eq!(
            blocked
                .world()
                .resource::<PluginJoints>()
                .items
                .values()
                .next()
                .unwrap()
                .entity,
            joint_entity
        );
        let listed = query(&mut blocked, "assemblies", &json!({}));
        let deck = listed["assemblies"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == 2)
            .unwrap();
        assert_eq!(deck["incarnation"], 2);
        assert_eq!(deck["shape_revision"], 3, "attached board edit");

        // Clear the independent stop; the same joint resumes rising.
        {
            let mut engine = blocked.world_mut().non_send_mut::<Engine>();
            engine.plugins.meshes.push(MeshOp::Remove {
                plugin: VOXEL.into(),
                name: "lift_stop".into(),
            });
        }
        step(&mut blocked, 45);
        let resumed = mesh_angle(&mut blocked);
        assert!(
            resumed > stalled + 0.35,
            "cleared voxel lift should resume: {stalled} -> {resumed}"
        );
    }

    #[test]
    fn splitting_a_dynamic_voxel_lift_replaces_both_bodies_and_removes_its_joint() {
        let mut app = voxel_app();
        setup_voxel_lift(&mut app, false);
        let joint = lift_joint(&mut app);
        drive_lift(&mut app, joint, 25.0);
        act(
            &mut app,
            "assembly_socket",
            json!({"id":2,"name":"tip","x":3,"y":0,"z":2,"px":3.5,"py":0.5,"pz":2.5}),
        );
        step(&mut app, 35);
        let old_low = deck_entity(&app);
        assert!(!app.world().resource::<PluginJoints>().is_empty());
        assert!(mesh_angle(&mut app) > 0.05, "the lift should be moving");

        act(
            &mut app,
            "assembly_split",
            json!({"id":2,"axis":"x","at":2,"label":"half"}),
        );
        step(&mut app, 3);
        assert!(
            app.world().resource::<PluginJoints>().is_empty(),
            "the old joint must be removed with the split endpoints"
        );
        let members = &app.world().resource::<PluginMeshes>().members;
        let low = members
            .get(&(VOXEL.to_string(), "assembly/2".to_string()))
            .unwrap();
        let high = members
            .get(&(VOXEL.to_string(), "assembly/3".to_string()))
            .unwrap();
        assert_ne!(low.entity, old_low, "low piece gets a fresh solver body");
        assert_ne!(low.entity, high.entity);
        assert_eq!(low.incarnation, 3);
        assert_eq!(high.incarnation, 1);
        assert!(high.sockets.contains_key("tip"));
        assert!(!low.sockets.contains_key("tip"));

        let listed = query(&mut app, "assemblies", &json!({}));
        let ids: BTreeSet<u64> = listed["assemblies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_u64().unwrap())
            .collect();
        assert_eq!(ids, BTreeSet::from([1, 2, 3]));

        // The moved socket reconnects explicitly under the new member name.
        act(
            &mut app,
            "assembly_join",
            json!({"a":3,"socket_a":"tip","b":1,"socket_b":"base","name":"reconnected","kind":"fixed"}),
        );
        step(&mut app, 3);
        let joints = app.world().resource::<PluginJoints>();
        let item = joints
            .items
            .get(&(VOXEL.to_string(), "reconnected".to_string()))
            .expect("the reconnected joint installs on the new member");
        assert_eq!(item.a.body, "assembly/3");
        assert_eq!(item.a.incarnation, 1);
    }
    #[test]
    fn a_seated_pilot_needs_a_lease_and_rejects_duplicate_or_stale_input() {
        let (mut app, player) = voxel_app_with_rider(Some([9.5, 7.0, 9.5]));
        let player = player.unwrap();
        setup_voxel_machine(&mut app, false, 0.0);
        // Keep the motor gain but start from rest.
        let joint = lift_joint(&mut app);
        drive_lift(&mut app, joint, 0.0);
        step(&mut app, 4);
        add_seat(&mut app, "driver", [1, 0, 1], [0.0, 0.0, -2.5]);
        let start_angle = mesh_angle(&mut app);

        let no_seat = try_act_scoped(
            &mut app,
            "assembly_pilot_input",
            json!({"actor":player,"lease":1,"seq":1,"mode":"velocity","target":30.0}),
        )
        .unwrap_err();
        assert!(no_seat.contains("No pilot is seated"), "{no_seat}");

        let status = mount_driver(&mut app, &player);
        assert_eq!(status["seated"], true, "{status}");
        assert_eq!(status["actor"], player);
        assert_eq!(status["state"], "seated");
        let lease = status["lease"].as_u64().unwrap();
        assert!(lease > 0);
        assert!(
            !player_controller_enabled(&player),
            "controller is suspended"
        );
        let entity = rider_entity(&app, &player);
        let seated_at = app.world().get::<Transform>(entity).unwrap().translation;
        assert!(
            (seated_at.x - 9.5).abs() < 0.1
                && (seated_at.y - 7.0).abs() < 0.1
                && (seated_at.z - 9.5).abs() < 0.1,
            "seat pose is wrong: {seated_at:?}"
        );
        let joint_now = query(&mut app, "assembly_joints", &json!({}));
        assert_eq!(joint_now["joints"][0]["motor"]["mode"], "off");
        assert_eq!(joint_now["joints"][0]["motor"]["target"], 0.0);

        let duplicate = try_act_scoped(
            &mut app,
            "assembly_mount",
            json!({"id":1,"seat":"driver","actor":player}),
        )
        .unwrap_err();
        assert!(duplicate.contains("already seated"), "{duplicate}");

        let wrong_actor = try_act_scoped(
            &mut app,
            "assembly_pilot_input",
            json!({"actor":"other","lease":lease,"seq":1,"mode":"velocity","target":30.0}),
        )
        .unwrap_err();
        assert!(wrong_actor.contains("does not hold"), "{wrong_actor}");

        let stale = drive_pilot(&mut app, &player, lease + 99, 1, 30.0).unwrap_err();
        assert!(stale.contains("Stale pilot lease"), "{stale}");

        let direct_motor = try_act_scoped(
            &mut app,
            "assembly_joint_motor",
            json!({"id":joint,"mode":"velocity","target":30.0}),
        )
        .unwrap_err();
        assert!(
            direct_motor.contains("Pilot is driving joint"),
            "{direct_motor}"
        );
        let direct_remove =
            try_act_scoped(&mut app, "assembly_joint_remove", json!({"id":joint})).unwrap_err();
        assert!(
            direct_remove.contains("Pilot is driving joint"),
            "{direct_remove}"
        );

        drive_pilot(&mut app, &player, lease, 1, 100.0).unwrap();
        let status = query(&mut app, "pilot_status", &json!({}));
        assert_eq!(status["state"], "driving");
        assert_eq!(status["target"], 40.0, "seat speed clamps the target");
        let duplicate_seq = drive_pilot(&mut app, &player, lease, 1, -30.0).unwrap_err();
        assert!(
            duplicate_seq.contains("Stale pilot input sequence"),
            "{duplicate_seq}"
        );
        drive_pilot_for(&mut app, &player, lease, 2, 100.0, 45);
        assert!(
            mesh_angle(&mut app) > start_angle + 0.1,
            "valid leased input should turn the hinge: {start_angle} -> {}",
            mesh_angle(&mut app)
        );
    }

    #[test]
    fn restoring_a_driven_lift_parks_the_motor_and_retires_the_lease() {
        let start = [9.5, 7.0, 9.5];
        let (mut app, player) = voxel_app_with_rider(Some(start));
        let player = player.unwrap();
        setup_voxel_machine_limited(&mut app, false, 0.0, Some((-5.0, 42.0)));
        add_seat(&mut app, "driver", [1, 0, 1], [0.0, 0.0, -2.5]);
        let parked = query(&mut app, "world.save", &json!({}));
        let lease = mount_driver(&mut app, &player)["lease"].as_u64().unwrap();
        drive_pilot_for(&mut app, &player, lease, 1, 40.0, 20);
        let saved = query(&mut app, "world.save", &json!({}));
        let state = &saved["state"];
        let motor = &state["joints"][0]["motor"];
        assert_eq!(motor["mode"], "off", "unattended motor {motor}");
        assert_eq!(motor["target"], 0.0);
        assert_eq!(state["next_lease"], lease + 1);
        let running = query(&mut app, "assembly_joints", &json!({}));
        assert_eq!(running["joints"][0]["motor"]["target"], 40.0);
        assert_eq!(
            motor["max_force"],
            running["joints"][0]["motor"]["max_force"]
        );
        assert_eq!(
            query(&mut app, "pilot_status", &json!({}))["state"],
            "driving"
        );
        let carry = &state["assemblies"][1]["angular_velocity"];
        assert!(carry[2].as_f64().unwrap().abs() > 0.1, "{carry}");

        // Loading an older slot must not rewind the host's pilot counter either.
        act(&mut app, "world.restore", parked);
        step(&mut app, 3);
        assert_eq!(query(&mut app, "pilot_status", &json!({}))["seated"], false);
        assert!(player_controller_enabled(&player));
        assert_eq!(mount_driver(&mut app, &player)["lease"], lease + 1);
        assert!(drive_pilot(&mut app, &player, lease, 105, 40.0).is_err());
        drop(app);

        let (mut reopened, player) = voxel_app_with_rider(Some(start));
        let player = player.unwrap();
        act(&mut reopened, "world.restore", saved.clone());
        assert_eq!(query(&mut reopened, "world.save", &json!({})), saved);
        step(&mut reopened, 4);
        let joint = query(&mut reopened, "assembly_joints", &json!({}));
        assert_eq!(joint["joints"][0]["motor"]["mode"], "off");
        assert!(joint["joints"][0]["state"]["enabled"].as_bool().unwrap());
        let new = mount_driver(&mut reopened, &player)["lease"]
            .as_u64()
            .unwrap();
        assert_eq!(new, lease + 1);
        let stale = drive_pilot(&mut reopened, &player, lease, 106, 40.0).unwrap_err();
        assert!(stale.contains("Stale pilot lease"), "{stale}");
        drive_pilot(&mut reopened, &player, new, 1, -40.0).unwrap();
        step(&mut reopened, 4);
        assert_eq!(
            query(&mut reopened, "pilot_status", &json!({}))["target"],
            -40.0
        );
    }

    #[test]
    fn a_held_pilot_control_reports_stall_and_rejects_invalid_counters() {
        let (mut app, player) = voxel_app_with_rider(Some([9.5, 7.0, 9.5]));
        let player = player.unwrap();
        setup_voxel_machine_limited(&mut app, true, 0.0, Some((-5.0, 80.0)));
        add_seat(&mut app, "driver", [1, 0, 1], [0.0, 0.0, -2.5]);
        let lease = mount_driver(&mut app, &player)["lease"].as_u64().unwrap();
        for seq in 1..=120 {
            drive_pilot(&mut app, &player, lease, seq, 40.0).unwrap();
            step(&mut app, 1);
        }
        let status = query(&mut app, "pilot_status", &json!({}));
        assert_eq!(status["state"], "blocked", "{status}");
        for (key, invalid) in [
            ("lease", json!(-1)),
            ("lease", json!(0)),
            ("lease", json!(1.5)),
            ("lease", json!("1")),
            ("mode", json!(true)),
            ("target", json!("10")),
            ("seq", json!(null)),
            ("seq", json!(-1)),
            ("seq", json!(1.1)),
            ("seq", json!(u64::MAX)),
        ] {
            let mut args =
                json!({"actor":player,"lease":lease,"seq":121,"mode":"velocity","target":-40.0});
            args[key] = invalid;
            assert!(
                try_act_scoped(&mut app, "assembly_pilot_input", args.clone()).is_err(),
                "{args}"
            );
            assert_eq!(query(&mut app, "pilot_status", &json!({})), status);
        }
        drive_pilot(&mut app, &player, lease, 121, -40.0).unwrap();
        assert_eq!(
            query(&mut app, "pilot_status", &json!({}))["state"],
            "driving"
        );
    }

    #[test]
    fn a_seated_pilot_times_out_to_motor_off_without_zeroing_coasting_velocity() {
        let (mut app, player) = voxel_app_with_rider(Some([9.5, 7.0, 9.5]));
        let player = player.unwrap();
        setup_voxel_machine(&mut app, false, 0.0);
        add_seat(&mut app, "driver", [1, 0, 1], [0.0, 0.0, -2.5]);
        let status = mount_driver(&mut app, &player);
        let lease = status["lease"].as_u64().unwrap();
        let start = mesh_angle(&mut app);
        drive_pilot(&mut app, &player, lease, 1, 40.0).unwrap();
        step(&mut app, 10);
        let driven = mesh_angle(&mut app);
        assert!(
            driven > start + 0.005,
            "the motor should drive: {start} -> {driven}"
        );
        let status = query(&mut app, "pilot_status", &json!({}));
        assert_eq!(status["state"], "driving", "{status}");
        assert_eq!(status["timed_out"], false);
        // Twelve fixed ticks after the last accepted input, the drive turns
        // off; the dynamic body keeps its solved angular velocity.
        step(&mut app, 2);
        let status = query(&mut app, "pilot_status", &json!({}));
        assert_eq!(status["seated"], true, "timeout keeps the pilot seated");
        assert_eq!(status["state"], "seated", "{status}");
        assert_eq!(status["mode"], "off");
        assert_eq!(status["target"], 0.0);
        assert_eq!(status["timed_out"], true);
        assert_eq!(status["blocked"], false);
        let joints = query(&mut app, "assembly_joints", &json!({}));
        assert_eq!(joints["joints"][0]["motor"]["mode"], "off");
        let speed = joints["joints"][0]["state"]["speed"].as_f64().unwrap();
        assert!(
            speed.abs() > 5.0,
            "timeout zeroed physical velocity instead of drive: speed {speed}"
        );
        let before = mesh_angle(&mut app);
        step(&mut app, 3);
        let after = mesh_angle(&mut app);
        assert!(
            (after - before).abs() > 0.003,
            "the deck stopped coasting with the drive off: {before} -> {after}"
        );
    }

    #[test]
    fn a_blocked_seated_pilot_reports_a_stall_and_reverses_when_cleared() {
        let (mut app, player) = voxel_app_with_rider(Some([9.5, 7.0, 9.5]));
        let player = player.unwrap();
        setup_voxel_machine(&mut app, true, 0.0);
        add_seat(&mut app, "driver", [1, 0, 1], [0.0, 0.0, -2.5]);
        let status = mount_driver(&mut app, &player);
        let lease = status["lease"].as_u64().unwrap();
        let start = mesh_angle(&mut app);
        let seq = drive_pilot_for(&mut app, &player, lease, 1, 40.0, 120);
        let stalled = mesh_angle(&mut app);
        assert!(
            stalled < start + 0.7,
            "the obstruction must stall the seated motor: {start} -> {stalled}"
        );
        let status = query(&mut app, "pilot_status", &json!({}));
        assert_eq!(status["state"], "blocked", "{status}");
        assert_eq!(status["blocked"], true);
        assert!(
            status["reason"].as_str().unwrap_or("").contains("stalled"),
            "{status}"
        );
        let blocked = query(&mut app, "pilot_blocked", &json!({"actor":player}));
        assert_eq!(blocked["value"], true, "{blocked}");
        let other = query(&mut app, "pilot_blocked", &json!({"actor":"other"}));
        assert_eq!(other["value"], false, "{other}");

        insert_mesh_op(
            &mut app,
            MeshOp::Remove {
                plugin: VOXEL.into(),
                name: "lift_stop".into(),
            },
        );
        step(&mut app, 2);
        drive_pilot_for(&mut app, &player, lease, seq, -40.0, 35);
        let reversed = mesh_angle(&mut app);
        assert!(
            reversed < stalled - 0.12,
            "reversing after clearing the stop must turn back: {stalled} -> {reversed}"
        );
        let status = query(&mut app, "pilot_status", &json!({}));
        assert_eq!(status["state"], "driving", "{status}");
        assert_eq!(status["blocked"], false);
    }

    #[test]
    fn a_seated_pilot_reports_blocked_at_the_hinge_limit_and_clears_when_reversing() {
        let (mut app, player) = voxel_app_with_rider(Some([9.5, 7.0, 9.5]));
        let player = player.unwrap();
        setup_voxel_machine_limited(&mut app, false, 0.0, Some((-5.0, 25.0)));
        add_seat(&mut app, "driver", [1, 0, 1], [0.0, 0.0, -2.5]);
        let status = mount_driver(&mut app, &player);
        let lease = status["lease"].as_u64().unwrap();
        let seq = drive_pilot_for(&mut app, &player, lease, 1, 40.0, 120);
        let joints = query(&mut app, "assembly_joints", &json!({}));
        let position = joints["joints"][0]["state"]["position"].as_f64().unwrap();
        assert!(
            (position - 25.0).abs() < 1.0,
            "the motor should reach the upper hinge limit: {position}"
        );
        let status = query(&mut app, "pilot_status", &json!({}));
        assert_eq!(status["state"], "blocked", "{status}");
        assert_eq!(status["blocked"], true);
        let blocked = query(&mut app, "pilot_blocked", &json!({"actor":player}));
        assert_eq!(blocked["value"], true, "{blocked}");

        drive_pilot_for(&mut app, &player, lease, seq, -40.0, 35);
        let status = query(&mut app, "pilot_status", &json!({}));
        assert_eq!(status["state"], "driving", "{status}");
        assert_eq!(status["blocked"], false);
    }

    #[test]
    fn a_blocked_exit_refuses_a_seated_dismount_and_remount_issues_a_fresh_lease() {
        let (mut app, player) = voxel_app_with_rider(Some([9.5, 7.0, 9.5]));
        let player = player.unwrap();
        setup_voxel_machine(&mut app, false, 0.0);
        add_seat(&mut app, "driver", [1, 0, 1], [0.0, 0.0, -2.5]);
        let status = mount_driver(&mut app, &player);
        let first_lease = status["lease"].as_u64().unwrap();
        let entity = rider_entity(&app, &player);
        let seat_pose = app.world().get::<Transform>(entity).unwrap().translation;

        push_mesh(
            &mut app,
            box_mesh("exit_wall", [9.5, 7.0, 6.5], [1.0, 1.2, 0.5]),
        );
        step(&mut app, 2);
        let blocked = try_act_scoped(
            &mut app,
            "assembly_dismount",
            json!({"actor":player,"lease":first_lease}),
        )
        .unwrap_err();
        assert!(blocked.contains("Pilot exit is blocked"), "{blocked}");
        let status = query(&mut app, "pilot_status", &json!({}));
        assert_eq!(status["seated"], true, "blocked dismount stays seated");
        assert_eq!(status["lease"], first_lease);
        assert!(!player_controller_enabled(&player));
        let still = app.world().get::<Transform>(entity).unwrap().translation;
        assert!(
            still.distance(seat_pose) < 0.02,
            "blocked dismount clipped the actor: {seat_pose:?} -> {still:?}"
        );

        let stale_dismount = {
            insert_mesh_op(
                &mut app,
                MeshOp::Remove {
                    plugin: VOXEL.into(),
                    name: "exit_wall".into(),
                },
            );
            step(&mut app, 2);
            try_act_scoped(
                &mut app,
                "assembly_dismount",
                json!({"actor":player,"lease":first_lease + 9}),
            )
        }
        .unwrap_err();
        assert!(
            stale_dismount.contains("Stale pilot lease"),
            "{stale_dismount}"
        );

        act_scoped(
            &mut app,
            "assembly_dismount",
            json!({"actor":player,"lease":first_lease}),
        );
        step(&mut app, 2);
        let status = query(&mut app, "pilot_status", &json!({}));
        assert_eq!(status["seated"], false, "{status}");
        assert!(!app.world().resource::<PluginJoints>().is_empty());
        assert!(player_controller_enabled(&player), "controller restored");
        let out = app.world().get::<Transform>(entity).unwrap().translation;
        assert!(
            (out.x - 9.5).abs() < 0.15 && (out.y - 7.0).abs() < 0.5 && (out.z - 7.0).abs() < 0.15,
            "dismount should stand at the swept exit: {out:?}"
        );

        let status = mount_driver(&mut app, &player);
        let second_lease = status["lease"].as_u64().unwrap();
        assert!(second_lease > first_lease, "remount gets a fresh lease");
        let stale = drive_pilot(&mut app, &player, first_lease, 1, 30.0).unwrap_err();
        assert!(stale.contains("Stale pilot lease"), "{stale}");
        drive_pilot(&mut app, &player, second_lease, 1, 30.0).unwrap();
        let status = query(&mut app, "pilot_status", &json!({}));
        assert_eq!(status["lease"], second_lease);
        assert_eq!(status["state"], "driving");
    }

    #[test]
    fn splitting_the_other_end_of_a_driven_hinge_releases_the_chassis_pilot() {
        let (mut app, player) = voxel_app_with_rider(Some([9.5, 7.0, 9.5]));
        let player = player.unwrap();
        setup_voxel_machine(&mut app, false, 0.0);
        add_seat(&mut app, "driver", [1, 0, 1], [0.0, 0.0, -2.5]);
        let lease = mount_driver(&mut app, &player)["lease"].as_u64().unwrap();
        drive_pilot(&mut app, &player, lease, 1, 40.0).unwrap();
        step(&mut app, 2);
        act(
            &mut app,
            "assembly_split",
            json!({"id":2,"axis":"x","at":2}),
        );
        assert_eq!(query(&mut app, "pilot_status", &json!({}))["seated"], false);
        let state = query(&mut app, "world.save", &json!({}));
        assert_eq!(state["state"]["assemblies"][0]["seats"][0]["joint"], 0);
        assert_eq!(state["state"]["joints"], json!([]));
        step(&mut app, 3);
        assert!(player_controller_enabled(&player));
        assert!(drive_pilot(&mut app, &player, lease, 2, 40.0).is_err());
        act(&mut app, "world.restore", state);
        step(&mut app, 2);
        assert_eq!(query(&mut app, "assemblies", &json!({}))["value"], 3);
    }

    #[test]
    fn splitting_a_seated_machine_ejects_the_pilot_and_carries_both_seats_unbound() {
        let (mut app, player) = voxel_app_with_rider(Some([9.5, 7.0, 9.5]));
        let player = player.unwrap();
        setup_voxel_machine(&mut app, false, 0.0);
        add_seat(&mut app, "driver", [1, 0, 1], [0.0, 0.0, -2.5]);
        add_seat(&mut app, "rear", [3, 0, 1], [0.0, 0.0, -2.5]);
        let protected = try_act_scoped(
            &mut app,
            "assembly_set",
            json!({"id":1,"x":1,"y":0,"z":1,"material":"air"}),
        )
        .unwrap_err();
        assert!(protected.contains("carries seat"), "{protected}");
        let status = mount_driver(&mut app, &player);
        let lease = status["lease"].as_u64().unwrap();
        drive_pilot(&mut app, &player, lease, 1, 20.0).unwrap();
        step(&mut app, 6);
        assert!(!player_controller_enabled(&player));

        act_scoped(
            &mut app,
            "assembly_split",
            json!({"id":1,"axis":"x","at":2,"label":"half"}),
        );
        step(&mut app, 3);
        let status = query(&mut app, "pilot_status", &json!({}));
        assert_eq!(status["seated"], false, "{status}");
        assert!(player_controller_enabled(&player), "split ejects the pilot");
        let entity = rider_entity(&app, &player);
        let out = app.world().get::<Transform>(entity).unwrap().translation;
        assert!(
            (out.z - 7.0).abs() < 0.5,
            "the ejected pilot left through the seat exit: {out:?}"
        );

        let state = query(&mut app, "world.save", &json!({}));
        let assemblies = state["state"]["assemblies"].as_array().unwrap();
        let low = assemblies.iter().find(|a| a["id"] == 1).unwrap();
        let high = assemblies.iter().find(|a| a["id"] == 3).unwrap();
        assert_eq!(low["seats"][0]["name"], "driver");
        assert_eq!(low["seats"][0]["joint"], 0);
        assert_eq!(high["seats"][0]["name"], "rear");
        assert_eq!(high["seats"][0]["joint"], 0);
    }
}

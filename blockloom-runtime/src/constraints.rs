//! The Rapier half of constraints: one joint entity per planned constraint,
//! a child of the actor that holds it, so an actor can carry several.
//!
//! Core decides the recipe (`blockloom_core::physics::joints::blueprint`); this
//! module maps it onto Rapier's generic joint, runs the commands blocks and
//! scripts queue, snaps joints that carry more than their break threshold and
//! publishes each joint's state for the reporters. A constraint with no target
//! hangs off a hidden fixed body at the world origin.

use std::collections::HashMap;

use bevy::prelude::*;
use blockloom_core::physics::joints::{
    self, ConstraintPlan, ConstraintSpec, JointStatus, JointVerb, MotorMode,
};
use blockloom_core::scene::Mode;

use crate::engine::Engine;

/// Marks a constraint's joint entity.
#[allow(dead_code)]
#[derive(Component, Debug, Clone)]
pub struct ConstraintLink {
    pub actor: String,
    pub handle: String,
}

type BodyPose = ([f32; 4], [f32; 3]);

pub(crate) fn travel(kind: joints::ConstraintKind, position: f32, last: f32) -> f32 {
    let delta = position - last;
    if kind == joints::ConstraintKind::Hinge {
        (delta + 180.).rem_euclid(360.) - 180.
    } else {
        delta
    }
}

/// One installed constraint.
struct Installed {
    entity: Entity,
    actor: String,
    target: Option<String>,
    handle: String,
    /// The spec as the run has changed it.
    spec: ConstraintSpec,
    plan: ConstraintPlan,
    broken: bool,
    enabled: bool,
    last_position: f32,
}

/// Every installed constraint of this world.
#[derive(Resource, Default)]
pub struct Constraints {
    items: Vec<Installed>,
}

/// What an installed joint should be, to hold against what physics has.
pub struct Held<'a> {
    pub entity: Entity,
    pub target: Option<&'a str>,
    pub spec: &'a ConstraintSpec,
    pub plan: &'a ConstraintPlan,
    pub broken: bool,
}

impl Constraints {
    pub fn held(&self, actor: &str, handle: &str) -> Option<Held<'_>> {
        let item = (self.items.iter()).find(|i| i.actor == actor && i.handle == handle)?;
        Some(Held {
            entity: item.entity,
            target: item.target.as_deref(),
            spec: &item.spec,
            plan: &item.plan,
            broken: item.broken,
        })
    }

    /// Lets go of the joints of actors that are leaving. Their entities go
    /// with the actors that hold them.
    pub(crate) fn forget(&mut self, actors: &[String]) {
        self.items.retain(|i| !actors.contains(&i.actor));
    }
}

#[cfg(test)]
impl Constraints {
    pub fn len(&self) -> usize {
        self.items.len()
    }
}

/// Forgets the registry: a world is being rebuilt or a run ended.
pub fn clear() {
    joints::reset();
}

fn quat(rotation: [f32; 4]) -> Quat {
    Quat::from_array(rotation).normalize()
}

/// Applies one tick's commands to a spec. Returns whether the joint must be
/// rebuilt.
fn apply_command(spec: &mut ConstraintSpec, verb: JointVerb, value: f32) -> bool {
    match verb {
        JointVerb::Enable | JointVerb::Disable | JointVerb::Break => false,
        JointVerb::MotorSpeed => {
            spec.motor.mode = MotorMode::Velocity;
            spec.motor.target = value;
            true
        }
        JointVerb::MotorTarget => {
            spec.motor.mode = MotorMode::Position;
            spec.motor.target = value;
            true
        }
        JointVerb::MotorForce => {
            spec.motor.max_force = value.max(0.0);
            true
        }
        JointVerb::MotorOff => {
            spec.motor.mode = MotorMode::Off;
            true
        }
        JointVerb::Stiffness => {
            spec.spring.stiffness = value.max(0.0);
            spec.motor.stiffness = value.max(0.0);
            true
        }
        JointVerb::Damping => {
            spec.spring.damping = value.max(0.0);
            spec.motor.damping = value.max(0.0);
            true
        }
    }
}

macro_rules! dimension {
    () => {
        /// Carry the constraint through the same crossings as its endpoints.
        pub fn map_joints(
            mut doors: ResMut<Doorways>,
            mut installed: Option<ResMut<Constraints>>,
            mut joints: Query<
                (Entity, &mut rp::ImpulseJoint, Option<&ChildOf>),
                Or<(With<ConstraintLink>, With<rp::RigidBody>)>,
            >,
            bodies: Query<&Transform, With<rp::RigidBody>>,
        ) {
            if !doors.active() && doors.crossed.is_empty() {
                return;
            }
            for (entity, mut joint, child) in &mut joints {
                if !joint.is_added() && doors.crossed.is_empty() {
                    continue;
                }
                let holder = if bodies.contains(entity) {
                    entity
                } else if let Some(parent) = child {
                    parent.parent()
                } else {
                    continue;
                };
                let target = joint.parent;
                let raw = &joint.data.as_ref().raw;
                let next = if joint.is_added() {
                    let (Ok(a), Ok(b)) = (bodies.get(holder), bodies.get(target)) else {
                        continue;
                    };
                    let Some(map) = doors.between(a.translation, b.translation) else {
                        continue;
                    };
                    if let Some(item) = installed
                        .as_mut()
                        .and_then(|items| items.items.iter_mut().find(|i| i.entity == entity))
                    {
                        // World anchors start in the holder's frame, even if the origin lies in a room.
                        if item.target.is_none() {
                            continue;
                        }
                        if item.spec.auto_configure {
                            let anchor =
                                body_pose(b).inverse() * map * body_pose(a) * raw.local_frame2;
                            let (position, rotation) = anchor_frame(anchor);
                            item.plan.frames.position_b = position;
                            item.plan.frames.rotation_b = rotation;
                            joint.data.as_mut().raw.local_frame1 = anchor;
                        }
                    }
                    Some(map)
                } else {
                    let a = doors.crossed.get(&holder);
                    let b = doors.crossed.get(&target);
                    if a.is_none() && b.is_none() {
                        continue;
                    }
                    let mut map = raw.second_to_first.unwrap_or_default();
                    if let Some(a) = a {
                        map *= a.inverse();
                    }
                    if let Some(b) = b {
                        map = *b * map;
                    }
                    (turned(map) || map.translation.length_squared() > 1e-6).then_some(map)
                };
                if joint.data.as_ref().raw.second_to_first != next {
                    joint.data.as_mut().raw.second_to_first = next;
                }
            }
            doors.crossed.clear();
        }

        /// The Rapier joint for `plan`'s recipe.
        pub fn build(plan: &ConstraintPlan, spec: &ConstraintSpec) -> rp::GenericJoint {
            let recipe = joints::blueprint(spec, MODE);
            let mut mask = rp::JointAxesMask::empty();
            for axis in &recipe.locked {
                mask |= rp::JointAxesMask::from(axis_of(*axis));
            }
            let f = &plan.frames;
            let mut joint = rp::GenericJointBuilder::new(mask)
                .contacts_enabled(recipe.contacts)
                // Rapier's first body is the target, the second the holder.
                .local_anchor1(vec_of(f.position_b))
                .local_basis1(rot_of(quat(f.rotation_b)))
                .local_anchor2(vec_of(f.position_a))
                .local_basis2(rot_of(quat(f.rotation_a)))
                .build();
            if recipe.coupled_linear {
                joint.set_coupled_axes(rp::JointAxesMask::LIN_AXES);
            }
            for limit in &recipe.limits {
                let (min, max) = if limit.axis.is_angular() {
                    (limit.min, limit.max)
                } else {
                    (len_of(limit.min), len_of(limit.max))
                };
                joint.set_limits(axis_of(limit.axis), [min, max]);
            }
            for motor in &recipe.motors {
                let axis = axis_of(motor.axis);
                let target = if motor.axis.is_angular() {
                    motor.target
                } else {
                    len_of(motor.target)
                };
                joint.set_motor_model(axis, rp::MotorModel::ForceBased);
                if motor.velocity {
                    joint.set_motor_velocity(axis, target, motor.damping);
                } else {
                    joint.set_motor_position(axis, target, motor.stiffness, motor.damping);
                }
                if let Some(force) = motor.max_force {
                    joint.set_motor_max_force(axis, force);
                }
            }
            joint
        }

        /// Spawns a joint entity for every planned constraint.
        pub fn install(
            commands: &mut Commands,
            planned: &[ConstraintPlan],
            entities: &HashMap<String, Entity, impl std::hash::BuildHasher>,
        ) {
            let items = spawn_items(commands, planned, entities);
            commands.insert_resource(Constraints { items });
        }

        /// Adds joints to a run in progress: a clone's constraints.
        pub fn install_more(
            commands: &mut Commands,
            planned: &[ConstraintPlan],
            entities: &HashMap<String, Entity, impl std::hash::BuildHasher>,
        ) {
            let items = spawn_items(commands, planned, entities);
            commands.queue(move |world: &mut World| {
                world
                    .get_resource_or_insert_with(Constraints::default)
                    .items
                    .extend(items);
            });
        }

        fn spawn_items(
            commands: &mut Commands,
            planned: &[ConstraintPlan],
            entities: &HashMap<String, Entity, impl std::hash::BuildHasher>,
        ) -> Vec<Installed> {
            let mut items = Vec::new();
            let mut world_anchor: Option<Entity> = None;
            for plan in planned {
                let Some(&holder) = entities.get(&plan.actor) else {
                    continue;
                };
                let other = match &plan.target {
                    Some(target) => match entities.get(target) {
                        Some(&e) => e,
                        None => continue,
                    },
                    None => *world_anchor.get_or_insert_with(|| {
                        commands
                            .spawn((
                                Name::new("constraint world anchor"),
                                rp::RigidBody::Fixed,
                                Transform::default(),
                            ))
                            .id()
                    }),
                };
                let joint = build(plan, &plan.spec);
                let entity = commands
                    .spawn((
                        Name::new(format!("constraint {}", plan.handle)),
                        rp::ImpulseJoint::new(other, joint),
                        ConstraintLink {
                            actor: plan.actor.clone(),
                            handle: plan.handle.clone(),
                        },
                        ChildOf(holder),
                    ))
                    .id();
                items.push(Installed {
                    entity,
                    actor: plan.actor.clone(),
                    target: plan.target.clone(),
                    handle: plan.handle.clone(),
                    spec: plan.spec.clone(),
                    plan: plan.clone(),
                    broken: false,
                    enabled: true,
                    last_position: 0.0,
                });
            }
            items
        }

        /// Runs the queued commands, snaps overloaded joints and publishes
        /// every joint's state. After the physics step has written impulses.
        pub fn drive(
            mut commands: Commands,
            mut engine: NonSendMut<Engine>,
            time: Res<Time<Fixed>>,
            installed: Option<ResMut<Constraints>>,
            mut joints_q: Query<(&mut rp::ImpulseJoint, &rp::ImpulseJointImpulses)>,
            poses: Query<(&GlobalTransform, &Transform, Has<ChildOf>)>,
        ) {
            let Some(mut installed) = installed else {
                return;
            };
            if installed.items.is_empty() {
                return;
            }
            let dt = time.timestep().as_secs_f32().max(1e-6);
            for command in joints::take_commands() {
                let Some(item) = installed
                    .items
                    .iter_mut()
                    .find(|i| i.actor == command.actor && i.handle == command.handle)
                else {
                    continue;
                };
                if item.broken {
                    continue;
                }
                match command.verb {
                    JointVerb::Enable | JointVerb::Disable => {
                        item.enabled = command.verb == JointVerb::Enable;
                        if item.enabled {
                            commands
                                .entity(item.entity)
                                .remove::<rp::ImpulseJointDisabled>();
                        } else {
                            commands
                                .entity(item.entity)
                                .insert(rp::ImpulseJointDisabled);
                        }
                    }
                    JointVerb::Break => snap(&mut commands, &mut engine, item),
                    verb => {
                        if apply_command(&mut item.spec, verb, command.value)
                            && let Ok((mut joint, _)) = joints_q.get_mut(item.entity)
                        {
                            let mut updated = build(&item.plan, &item.spec);
                            updated.raw.second_to_first = joint.data.as_ref().raw.second_to_first;
                            joint.data = updated.into();
                        }
                    }
                }
            }
            for item in &mut installed.items {
                if item.broken {
                    continue;
                }
                let Ok((joint, impulses)) = joints_q.get(item.entity) else {
                    continue;
                };
                let force = impulses_len(impulses.linear) / dt * force_scale();
                let torque = angular_len(impulses.angular) / dt;
                if joints::should_break(&item.spec, force, torque) {
                    snap(&mut commands, &mut engine, item);
                    continue;
                }
                let pose = |e: Entity| {
                    poses
                        .get(e)
                        .map(|(global, local, child)| {
                            // Rapier has written local poses. Global propagation runs later.
                            let (_, r, t) = if !child {
                                (local.scale, local.rotation, local.translation)
                            } else {
                                global.to_scale_rotation_translation()
                            };
                            (r.normalize().to_array(), pos_to_doc(t).to_array())
                        })
                        .unwrap_or(([0.0, 0.0, 0.0, 1.0], [0.0; 3]))
                };
                let a = engine.entities.get(&item.actor).copied().map(pose);
                let b = match &item.target {
                    Some(target) => engine.entities.get(target).copied().map(pose),
                    None => Some(([0.0, 0.0, 0.0, 1.0], [0.0; 3])),
                };
                let position = match (a, b) {
                    (Some(a), Some(b)) => measure(item, joint.data.as_ref(), a, b),
                    _ => item.last_position,
                };
                let speed = travel(item.spec.kind, position, item.last_position) / dt;
                item.last_position = position;
                joints::publish(
                    &item.actor,
                    &item.handle,
                    JointStatus {
                        measured: true,
                        broken: false,
                        enabled: item.enabled,
                        position,
                        speed,
                        force,
                        torque,
                    },
                );
            }
        }

        fn snap(commands: &mut Commands, engine: &mut Engine, item: &mut Installed) {
            item.broken = true;
            commands.entity(item.entity).despawn();
            joints::publish(
                &item.actor,
                &item.handle,
                JointStatus {
                    measured: true,
                    broken: true,
                    enabled: false,
                    ..Default::default()
                },
            );
            if !item.spec.break_message.trim().is_empty() {
                engine.fire(blockloom_core::vm::Event::Message(
                    item.spec.break_message.trim().to_string(),
                ));
            }
        }
    };
}

pub mod d3 {
    use super::*;
    use crate::doorways3::Doorways3 as Doorways;
    use bevy_rapier3d::prelude as rp;
    use bevy_rapier3d::rapier::math::Pose;
    use blockloom_core::physics::joints::JointAxis;

    const MODE: Mode = Mode::ThreeD;

    fn body_pose(t: &Transform) -> Pose {
        Pose::from_parts(t.translation, t.rotation)
    }

    fn anchor_frame(anchor: Pose) -> ([f32; 3], [f32; 4]) {
        (anchor.translation.to_array(), anchor.rotation.to_array())
    }

    fn turned(map: Pose) -> bool {
        map.rotation.w.abs() < 0.99999
    }

    // Bevy retains seeds across motor and stop edits. Inactive rows supplied no impulse.
    fn active_load(
        data: &bevy_rapier3d::rapier::dynamics::GenericJoint,
        mut load: rp::ImpulseJointImpulses,
    ) -> rp::ImpulseJointImpulses {
        for i in 0..load.limits.len() {
            let mask = 1 << i;
            if data.limit_axes.bits() & mask == 0 {
                load.limits[i] = 0.;
            }
            if data.motor_axes.bits() & mask == 0 {
                load.motors[i] = 0.;
            }
        }
        load
    }

    // All four impulse channels live in the material joint basis, even through a turn.
    pub(crate) fn accumulate(
        doors: &mut Doorways,
        joints: &rp::RapierContextJoints,
        bodies: &rp::RapierRigidBodySet,
    ) {
        for (&entity, &handle) in joints.entity2impulse_joint() {
            let Some(raw) = joints.impulse_joints.get(handle) else {
                continue;
            };
            let total = doors.joint_impulses.entry(entity).or_default();
            // Sleeping islands retain the last warm-start impulse but applied none this segment.
            if !raw.data.is_enabled()
                || ![raw.body1(), raw.body2()].into_iter().any(|id| {
                    bodies.bodies.get(id).is_some_and(|body| {
                        body.is_enabled() && body.is_dynamic() && !body.is_sleeping()
                    })
                })
            {
                continue;
            }
            let load = active_load(&raw.data, rp::ImpulseJointImpulses::from_rapier(raw));
            total.linear += load.linear;
            total.angular += load.angular;
            for i in 0..load.limits.len() {
                total.limits[i] += load.limits[i];
                total.motors[i] += load.motors[i];
            }
        }
    }

    /// Expose accepted maps and complete fixed-tick loads before either joint reporter runs.
    pub(crate) fn accept_routes(
        mut doors: ResMut<Doorways>,
        context: rp::ReadRapierContext,
        mut joints: Query<(Entity, &mut rp::ImpulseJoint, &mut rp::ImpulseJointImpulses)>,
    ) {
        if !doors.has_continuous_pair() {
            for (_, joint, mut load) in &mut joints {
                let current = active_load(&joint.data.as_ref().raw, *load);
                load.set_if_neq(current);
            }
            return;
        }
        let Ok(context) = context.single() else {
            return;
        };
        for (entity, mut joint, mut impulses) in &mut joints {
            if let Some(total) = doors.joint_impulses.get(&entity) {
                impulses.set_if_neq(*total);
            }
            if (!doors.crossed.is_empty() || doors.motion().is_some())
                && let Some(&handle) = context.joints.entity2impulse_joint().get(&entity)
                && let Some(raw) = context.joints.impulse_joints.get(handle)
            {
                // The solver already owns this route. Don't invalidate the joint next sync.
                let data = &mut joint.bypass_change_detection().data.as_mut().raw;
                data.second_to_first = raw.data.second_to_first;
                data.second_to_first_motion = raw.data.second_to_first_motion;
            }
        }
        doors.crossed.clear();
    }

    pub(crate) fn holder_in_target(joint: &rp::GenericJoint, mut a: BodyPose) -> BodyPose {
        if let Some(map) = joint.raw.second_to_first {
            a.0 = (map.rotation * Quat::from_array(a.0)).to_array();
            a.1 = (map * Vec3::from_array(a.1)).to_array();
        }
        a
    }

    fn measure(item: &Installed, joint: &rp::GenericJoint, a: BodyPose, b: BodyPose) -> f32 {
        joints::measure(&item.spec, &item.plan.frames, holder_in_target(joint, a), b)
    }

    fn axis_of(axis: JointAxis) -> rp::JointAxis {
        match axis {
            JointAxis::LinX => rp::JointAxis::LinX,
            JointAxis::LinY => rp::JointAxis::LinY,
            JointAxis::LinZ => rp::JointAxis::LinZ,
            JointAxis::AngX => rp::JointAxis::AngX,
            JointAxis::AngY => rp::JointAxis::AngY,
            JointAxis::AngZ => rp::JointAxis::AngZ,
        }
    }

    fn vec_of(v: [f32; 3]) -> Vec3 {
        Vec3::from(v)
    }

    fn rot_of(q: Quat) -> Quat {
        q
    }

    fn len_of(v: f32) -> f32 {
        v
    }

    fn pos_to_doc(t: Vec3) -> Vec3 {
        t
    }

    fn force_scale() -> f32 {
        1.0
    }

    fn impulses_len(v: Vec3) -> f32 {
        v.length()
    }

    fn angular_len(v: Vec3) -> f32 {
        v.length()
    }

    dimension!();
}

pub mod d2 {
    use super::*;
    use bevy_rapier2d::prelude as rp;
    use bevy_rapier2d::rapier::math::Pose;
    use blockloom_core::physics::joints::JointAxis;

    const MODE: Mode = Mode::TwoD;
    use crate::doorways::Doorways;

    fn body_pose(t: &Transform) -> Pose {
        Pose::new(
            t.translation.truncate(),
            t.rotation.to_euler(EulerRot::ZYX).0,
        )
    }

    fn anchor_frame(anchor: Pose) -> ([f32; 3], [f32; 4]) {
        (
            anchor.translation.extend(0.).to_array(),
            Quat::from_rotation_z(anchor.rotation.angle()).to_array(),
        )
    }

    fn turned(map: Pose) -> bool {
        map.rotation != Pose::IDENTITY.rotation
    }

    fn measure(item: &Installed, joint: &rp::GenericJoint, mut a: BodyPose, b: BodyPose) -> f32 {
        if let Some(map) = joint.raw.second_to_first {
            a.0 = (Quat::from_rotation_z(map.rotation.angle()) * Quat::from_array(a.0)).to_array();
            a.1 = (map * Vec3::from_array(a.1).truncate())
                .extend(0.)
                .to_array();
        }
        if item.spec.kind == joints::ConstraintKind::Hinge {
            // Rapier's single angular axis is the document's Z turn.
            let holder = rot_of(quat(a.0)) + joint.local_basis2();
            let target = rot_of(quat(b.0)) + joint.local_basis1();
            let delta = holder - target;
            return delta.sin().atan2(delta.cos()).to_degrees();
        }
        joints::measure(&item.spec, &item.plan.frames, a, b)
    }

    fn axis_of(axis: JointAxis) -> rp::JointAxis {
        match axis {
            JointAxis::LinX => rp::JointAxis::LinX,
            JointAxis::LinY => rp::JointAxis::LinY,
            // 2D has one turn, and the plan only ever asks for `AngX`.
            _ => rp::JointAxis::AngX,
        }
    }

    // bevy_rapier2d's pixels_per_meter only sets the length unit: joint
    // anchors and limits stay in document pixels, like positions.
    fn vec_of(v: [f32; 3]) -> Vec2 {
        Vec2::new(v[0], v[1])
    }

    fn rot_of(q: Quat) -> f32 {
        q.to_euler(EulerRot::XYZ).2
    }

    fn len_of(v: f32) -> f32 {
        v
    }

    /// Placement positions are document pixels.
    fn pos_to_doc(t: Vec3) -> Vec3 {
        t
    }

    /// Impulses come back in metres; reports are in document units too.
    fn force_scale() -> f32 {
        1.0
    }

    fn impulses_len(v: Vec2) -> f32 {
        v.length()
    }

    fn angular_len(v: f32) -> f32 {
        v.abs()
    }

    dimension!();
}

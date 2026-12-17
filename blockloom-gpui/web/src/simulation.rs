//! Fixed-step host for the same primitive shapes and units as the native runtime.
use super::super::{Actor, BodyKind, HashMap, Motion, Project, native, tilemap::Maps};
use super::{
    MODE, collider, rapier::prelude::*, rotation, spin, sync_rotation, vector, write_back, xyz,
};
use blockloom_core::{
    physics::{ContactKind, ContactPhase},
    scene::Physics,
    vm::{Event, Vm},
};
#[path = "controller.rs"]
mod controller;
#[path = "joints.rs"]
mod joints;
#[path = "planned.rs"]
mod planned;
#[path = "queries.rs"]
mod queries;

#[derive(Default)]
pub(crate) struct Simulation {
    pub(crate) joints: joints::Links,
    pub(crate) world: PhysicsWorld,
    hooks: native::Hooks,
    controllers: controller::Controllers,
    records: blockloom_core::physics::query::QueryState,
    bodies: HashMap<usize, (RigidBodyHandle, Physics, [f32; 3])>,
    contacts: std::collections::BTreeSet<(usize, usize, ContactKind)>,
}

impl Simulation {
    /// The first solid a particle meets from `from` to `to`, and its
    /// normal, past the emitting actor's own shapes and every trigger. The
    /// 2D host shares this file and has no emitters yet.
    #[allow(dead_code)]
    pub(crate) fn segment(
        &self,
        project: &Project,
        skip: &str,
        from: [f32; 3],
        to: [f32; 3],
    ) -> Option<([f32; 3], [f32; 3])> {
        let origin = vector(from);
        let delta = vector(to) - origin;
        let length = delta.length();
        if length <= 1e-6 {
            return None;
        }
        let allow = |_, c: &Collider| {
            c.is_enabled()
                && !c.is_sensor()
                && project
                    .actors
                    .get(c.user_data as usize)
                    .is_some_and(|a| a.id != skip)
        };
        let ray = Ray::new(origin, delta / length);
        let (_, hit) = self
            .world
            .query_pipeline_with_filter(QueryFilter::default().predicate(&allow))
            .cast_ray_and_get_normal(&ray, length, true)?;
        Some((xyz(ray.point_at(hit.time_of_impact)), xyz(hit.normal)))
    }

    /// The live height of the controller at `index`, after any crouch.
    pub(crate) fn controller_height(&self, index: usize) -> Option<f32> {
        self.controllers.spec(index).map(|spec| spec.height)
    }

    /// The actor at `index` was swapped mid-run, by a clone or a delete:
    /// its body, contacts, joints and controller start over from `actor`.
    pub(crate) fn replace(&mut self, index: usize, actor: &Actor) {
        self.invalidate(index);
        self.contacts.retain(|&(i, j, _)| i != index && j != index);
        self.joints.forget(index);
        self.controllers.replace(index, actor);
    }

    pub(crate) fn invalidate(&mut self, index: usize) {
        if let Some((handle, ..)) = self.bodies.remove(&index) {
            self.world.remove_body(handle);
        }
    }

    fn sync_bodies(
        &mut self,
        project: &mut Project,
        motion: &mut HashMap<String, Motion>,
        dt: f32,
        maps: Option<&Maps>,
    ) {
        let world = &mut self.world;
        world.gravity = vector(project.world.gravity);
        world.integration_parameters.length_unit = MODE.units_per_metre();
        world.integration_parameters.dt = dt;
        // The VM never changes the actor order during a run. Rebuild only when
        // an effect changes body type or scale, preserving other contacts.
        let Some(scene) = project
            .scenes
            .iter_mut()
            .find(|scene| scene.id == project.active_scene)
        else {
            return;
        };
        for (i, a) in scene.actors.iter_mut().enumerate() {
            let state = motion.get_mut(&a.id).unwrap();
            state.grounded = false;
            state.touching.clear();
            if state.limp {
                continue;
            }
            let mut props = native::properties(a);
            let mut kind = match a.components.terrain() {
                Some(spec) if spec.collision => BodyKind::Static,
                Some(_) => BodyKind::None,
                None => props.body,
            };
            let controller = self.controllers.spec(i);
            if let Some(spec) = controller {
                kind = BodyKind::Kinematic;
                props.collision_layer = spec.layer;
                props.collision_mask = 255;
                props.trigger = false;
                state.grounded =
                    blockloom_core::physics::controller::grounded(&a.id).unwrap_or(false);
            }
            let mut factor = 1.;
            if matches!(kind, BodyKind::Kinematic | BodyKind::Dynamic)
                && let Some(maps) = maps
            {
                let half = super::super::half_size(a);
                factor = maps.region(a.components.placement_mut(), half, state, dt);
            }
            state.tweens.step(a, dt);
            let p = a.components.placement_mut();
            if let Some(g) = &mut state.glide {
                g.elapsed += dt;
                let t = g.easing.apply(g.elapsed / g.duration);
                p.position = std::array::from_fn(|j| g.from[j] + (g.to[j] - g.from[j]) * t);
                if g.elapsed >= g.duration {
                    state.glide = None;
                }
                if kind != BodyKind::None {
                    kind = BodyKind::Kinematic;
                }
            }
            props.body = kind;
            if kind != BodyKind::Dynamic {
                state.forces.clear();
                state.mass = 0.;
                state.angular_velocity = [0.; 3];
            }
            let scale = p.scale3();
            let pos = vector(p.position);
            let rot = rotation(p.rotation);
            let rebuild = std::mem::take(&mut state.rebuild);
            if let Some(&(handle, old, size)) = self.bodies.get(&i)
                && (rebuild || old != props || size != scale)
            {
                world.remove_body(handle);
                self.bodies.remove(&i);
            }
            if kind == BodyKind::None {
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(entry) = self.bodies.entry(i) {
                let handle = if a.components.colliders().next().is_some() {
                    let Some(handle) =
                        planned::install(world, &mut self.hooks, i, a, kind, &project.physics)
                    else {
                        continue;
                    };
                    handle
                } else {
                    let voxel = || {
                        if kind != BodyKind::Static || !MODE.is_3d() {
                            return None;
                        }
                        let record = project.plugin_resources.first()?;
                        if record.plugin != "com.blockworked.loom" || record.type_id != "Meshes" {
                            return None;
                        }
                        super::voxel(a, scale, &record.payload)
                    };
                    let Some(shape) = controller
                        .map(controller::capsule)
                        .or_else(voxel)
                        .or_else(|| collider(a, scale))
                    else {
                        continue;
                    };
                    let mut body = match kind {
                        BodyKind::Dynamic => RigidBodyBuilder::dynamic().ccd_enabled(true),
                        BodyKind::Kinematic => RigidBodyBuilder::kinematic_position_based(),
                        _ => RigidBodyBuilder::fixed(),
                    }
                    .gravity_scale(props.gravity_scale);
                    if props.lock_rotation {
                        body = body.lock_rotations();
                    }
                    let shape = if let Some(mass) = props.mass {
                        shape.mass(mass)
                    } else {
                        shape.density(props.density)
                    };
                    let shape = if !MODE.is_3d() && props.one_way && kind == BodyKind::Static {
                        shape.active_hooks(ActiveHooks::MODIFY_SOLVER_CONTACTS)
                    } else {
                        shape
                    };
                    let (handle, _) = world.insert(
                        body,
                        shape
                            .user_data(i as u128)
                            .sensor(props.trigger)
                            .collision_groups(InteractionGroups::new(
                                Group::from_bits_truncate(
                                    1 << props.collision_layer.saturating_sub(1).min(7),
                                ),
                                Group::from_bits_truncate(props.collision_mask.into()),
                                Default::default(),
                            ))
                            .friction(props.friction)
                            .restitution(props.restitution),
                    );
                    handle
                };
                entry.insert((handle, props, scale));
            }
            let body = &mut world.bodies[self.bodies[&i].0];
            body.set_translation(pos, true);
            sync_rotation(body, rot);
            if kind == BodyKind::Dynamic {
                body.set_gravity_scale(props.gravity_scale * factor, true);
                for i in 0..world.gravity.to_array().len() {
                    let delta = state.walk[i].take();
                    if let Some(by) = delta {
                        state.velocity[i] = by / dt;
                    } else if state.driven[i] && world.gravity[i].abs() < 1e-5 {
                        state.velocity[i] = 0.;
                    }
                    state.driven[i] = delta.is_some();
                }
                body.set_linvel(vector(state.velocity), true);
                for (mode, torque, value) in state.forces.drain(..) {
                    if torque {
                        spin(body, mode, value, dt);
                    } else {
                        body.apply_impulse(
                            vector(mode.linear_impulse_array(value, body.mass(), dt)),
                            true,
                        );
                    }
                }
                if let Some(spec) = a.components.rigidbody() {
                    let mut v = body
                        .linvel()
                        .clamp_length_max(spec.max_linear_velocity * MODE.units_per_metre());
                    for i in 0..v.to_array().len() {
                        if spec.constraints.freeze_position[i] {
                            v[i] = 0.;
                        }
                    }
                    body.set_linvel(v, true);
                    super::clamp_spin(body, spec);
                }
            }
        }
    }

    pub(crate) fn step(
        &mut self,
        project: &mut Project,
        motion: &mut HashMap<String, Motion>,
        vm: &mut Vm,
        dt: f32,
        maps: &Maps,
    ) {
        self.apply_controllers(project, vm, dt, motion);
        self.sync_bodies(project, motion, dt, Some(maps));
        let world = &mut self.world;
        self.joints.sync(world, &self.bodies, vm);
        world.step_with_events(&self.hooks, &());
        self.joints.measure(world, vm, dt);
        for (&i, &(handle, props, _)) in &self.bodies {
            if props.body != BodyKind::Dynamic {
                continue;
            }
            let a = &mut project.actors[i];
            let body = &world.bodies[handle];
            let state = motion.get_mut(&a.id).unwrap();
            state.velocity = xyz(body.linvel());
            state.mass = body.mass();
            write_back(body, a.components.placement_mut(), state);
        }
        let mut previous = std::mem::take(&mut self.contacts);
        let mut notify = |i: usize, j: usize, phase, kind, impulse, speed| {
            // Bound event fan-out for dense user-authored scenes.
            if vm.pending_events().len() < 128 {
                vm.fire(Event::Collision {
                    actor: project.actors[i].id.clone(),
                    with: project.actors[j].id.clone(),
                    phase,
                    kind,
                    impulse,
                    speed,
                });
            }
        };
        let mut touch = |i: usize, j: usize, kind, grounded, impulse, speed| {
            // Plugin terrain owns no actor: it grounds what stands on it
            // and raises no hats, as on desktop.
            let Some(me) = project.actors.get(i) else {
                return;
            };
            let state = motion.get_mut(&me.id).unwrap();
            state.grounded |= grounded;
            let Some(other) = project.actors.get(j) else {
                return;
            };
            state.touching.insert(other.id.clone());
            if !self.contacts.insert((i, j, kind)) {
                return;
            }
            let phase = if previous.remove(&(i, j, kind)) {
                ContactPhase::Stay
            } else {
                ContactPhase::Enter
            };
            notify(i, j, phase, kind, impulse, speed);
        };
        for (&(i, j), &speed) in &self.controllers.contacts {
            touch(i, j, ContactKind::Collision, false, 0., speed);
        }
        for pair in world.contact_pairs().filter(|p| p.has_any_active_contact()) {
            let i = world.colliders[pair.collider1].user_data as usize;
            let j = world.colliders[pair.collider2].user_data as usize;
            if i == j {
                continue;
            }
            let velocity = |c: ColliderHandle| {
                world.colliders[c]
                    .parent()
                    .map_or(Vector::ZERO, |h| world.bodies[h].linvel())
            };
            let relative = velocity(pair.collider1) - velocity(pair.collider2);
            for (a, b, sign) in [(i, j, -1.), (j, i, 1.)] {
                if self.controllers.contacts.contains_key(&(a, b)) {
                    continue;
                }
                let grounded = pair
                    .manifolds()
                    .iter()
                    .any(|m| m.data.normal.y * sign > 0.5);
                touch(
                    a,
                    b,
                    ContactKind::Collision,
                    grounded,
                    pair.total_impulse_magnitude(),
                    relative.length(),
                );
            }
        }
        for (_, a, _, b, overlap) in world.intersection_pairs() {
            if overlap {
                let (i, j) = (a.user_data as usize, b.user_data as usize);
                touch(i, j, ContactKind::Trigger, false, 0., 0.);
                touch(j, i, ContactKind::Trigger, false, 0., 0.);
            }
        }
        for (i, j, kind) in previous {
            notify(i, j, ContactPhase::Exit, kind, 0., 0.);
        }
    }
}

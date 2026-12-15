//! Fixed-step host for the same primitive shapes and units as the native 3D runtime.
use super::{Actor, BodyKind, HashMap, Motion, Project, Visual};
use blockloom_core::{
    physics::{ContactKind, ContactPhase},
    scene::Physics,
    vm::{Event, Vm},
};
use rapier3d::{glamx::EulerRot, prelude::*};

#[path = "controller.rs"]
mod controller;
#[path = "joints.rs"]
mod joints;
#[path = "terrain.rs"]
mod terrain;

pub(super) fn rotation(degrees: [f32; 3]) -> Rotation {
    let [x, y, z] = degrees.map(f32::to_radians);
    Rotation::from_euler(EulerRot::XYZ, x, y, z)
}

#[derive(Default)]
pub(super) struct Simulation {
    pub(super) joints: joints::Links,
    world: PhysicsWorld,
    controllers: controller::Controllers,
    bodies: HashMap<usize, (RigidBodyHandle, Physics, [f32; 3])>,
    contacts: std::collections::BTreeMap<(usize, usize), ContactKind>,
}

fn collider(actor: &Actor, scale: [f32; 3]) -> Option<ColliderBuilder> {
    if let Some(spec) = actor.components.terrain() {
        return terrain::collider(spec, scale);
    }
    let [x, y, z] = scale;
    // Bound degenerate and extreme dimensions before passing them to the solver.
    let length = |v: f32| v.clamp(0.0001, 1e5);
    Some(match actor.visual()? {
        Visual::Sphere { radius, .. } => ColliderBuilder::ball(length(radius * x.max(y).max(z))),
        Visual::Cuboid { size, .. } => ColliderBuilder::cuboid(
            length(size[0] * x / 2.),
            length(size[1] * y / 2.),
            length(size[2] * z / 2.),
        ),
        Visual::Capsule { radius, height, .. } => {
            ColliderBuilder::capsule_y(length(height * y / 2.), length(radius * x.max(z)))
        }
        Visual::Model { scale: size, .. } => ColliderBuilder::cuboid(
            length(size[0].abs() * x / 2.),
            length(size[1].abs() * y / 2.),
            length(size[2].abs() * z / 2.),
        ),
        Visual::Plane { size, .. } => ColliderBuilder::cuboid(
            length(size[0] * x / 2.),
            length(0.1 * y),
            length(size[1] * z / 2.),
        ),
        _ => return None,
    })
}

impl Simulation {
    fn sync_bodies(
        &mut self,
        project: &mut Project,
        motion: &mut HashMap<String, Motion>,
        dt: f32,
    ) {
        let world = &mut self.world;
        world.gravity = project.world.gravity.into();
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
            let mut props = a.physics();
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
            let pos = Vector::from(p.position);
            let rot = rotation(p.rotation);
            if let Some(&(handle, old, size)) = self.bodies.get(&i)
                && (old != props || size != scale)
            {
                world.remove_body(handle);
                self.bodies.remove(&i);
            }
            if kind == BodyKind::None {
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(entry) = self.bodies.entry(i) {
                let voxel = || {
                    if kind != BodyKind::Static {
                        return None;
                    }
                    let record = project.plugin_resources.first()?;
                    if record.plugin != "com.blockworked.loom" || record.type_id != "Meshes" {
                        return None;
                    }
                    crate::backend::plugins::voxel_collider(a, scale, &record.payload)
                };
                let Some(shape) = controller
                    .map(controller::capsule)
                    .or_else(voxel)
                    .or_else(|| collider(a, scale.map(f32::abs)))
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
                entry.insert((handle, props, scale));
            }
            let body = &mut world.bodies[self.bodies[&i].0];
            body.set_translation(pos, true);
            if body.rotation().dot(rot).abs() < 0.9999999 {
                body.set_rotation(rot, true);
            }
            if kind == BodyKind::Dynamic {
                for i in 0..3 {
                    let delta = state.walk[i].take();
                    if let Some(by) = delta {
                        state.velocity[i] = by / dt;
                    } else if state.driven[i] && world.gravity[i].abs() < 1e-5 {
                        state.velocity[i] = 0.;
                    }
                    state.driven[i] = delta.is_some();
                }
                body.set_linvel(state.velocity.into(), true);
                for (mode, torque, vector) in state.forces.drain(..) {
                    if torque {
                        let inertia = &body.mass_properties().local_mprops;
                        let impulse = mode.torque_impulse_3d(
                            vector,
                            inertia.principal_inertia().to_array(),
                            inertia.principal_inertia_local_frame.to_array(),
                            body.rotation().to_array(),
                            dt,
                        );
                        body.apply_torque_impulse(impulse.into(), true);
                    } else {
                        body.apply_impulse(
                            mode.linear_impulse_array(vector, body.mass(), dt).into(),
                            true,
                        );
                    }
                }
            }
        }
    }

    pub(super) fn step(
        &mut self,
        project: &mut Project,
        motion: &mut HashMap<String, Motion>,
        vm: &mut Vm,
        dt: f32,
    ) {
        self.apply_controllers(project, vm, dt);
        self.sync_bodies(project, motion, dt);
        let world = &mut self.world;
        self.joints.sync(world, &self.bodies, vm);
        world.step();
        self.joints.measure(world, vm, dt);
        for (&i, &(handle, props, _)) in &self.bodies {
            if props.body != BodyKind::Dynamic {
                continue;
            }
            let a = &mut project.actors[i];
            let body = &world.bodies[handle];
            let state = motion.get_mut(&a.id).unwrap();
            state.velocity = body.linvel().to_array();
            state.angular_velocity = body.angvel().to_array();
            state.mass = body.mass();
            let p = a.components.placement_mut();
            p.position = body.translation().to_array();
            let (x, y, z) = body.rotation().to_euler(EulerRot::XYZ);
            p.rotation = [x, y, z].map(f32::to_degrees);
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
            let state = motion.get_mut(&project.actors[i].id).unwrap();
            state.touching.insert(project.actors[j].id.clone());
            state.grounded |= grounded;
            let phase = if previous.remove(&(i, j)) == Some(kind) {
                ContactPhase::Stay
            } else {
                ContactPhase::Enter
            };
            self.contacts.insert((i, j), kind);
            notify(i, j, phase, kind, impulse, speed);
        };
        for (&(i, j), &speed) in &self.controllers.contacts {
            touch(i, j, ContactKind::Collision, false, 0., speed);
        }
        for pair in world.contact_pairs().filter(|p| p.has_any_active_contact()) {
            let i = world.colliders[pair.collider1].user_data as usize;
            let j = world.colliders[pair.collider2].user_data as usize;
            let relative =
                world.bodies[self.bodies[&i].0].linvel() - world.bodies[self.bodies[&j].0].linvel();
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
        for ((i, j), kind) in previous {
            notify(i, j, ContactPhase::Exit, kind, 0., 0.);
        }
    }
}

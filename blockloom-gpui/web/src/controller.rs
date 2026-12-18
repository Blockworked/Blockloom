//! The browser VM uses the same controller commands, reporters and fixed-step
//! rules as desktop. Rapier sweeps read the previous step's collision world.
use super::super::rapier::{
    control::{CharacterAutostep, CharacterLength, KinematicCharacterController},
    parry::shape::Capsule,
    prelude::*,
};
use super::super::{MODE, turn_to, vector, xyz};
use super::{HashMap, Motion, Project, Simulation, rotation};
use blockloom_core::{
    physics::motor::{self, MotorOwner, MoveSpace},
    sense,
    vm::{Event, Vm},
};
use blockloom_core::{
    physics::{
        ColliderId,
        controller::{
            self as core, CharacterControllerSpec, ControllerService, RawHit, StepOutcome,
            StepRequest,
        },
    },
    scene::Mode,
};
use std::{cell::Cell, collections::BTreeMap};

#[derive(Default)]
pub(super) struct Controllers {
    safe: blockloom_core::movers::Invulnerable,
    tick: u64,
    motors: Vec<usize>,
    jump_held: HashMap<usize, bool>,
    supports: HashMap<usize, (String, Vector, u64, u64)>,
    specs: HashMap<usize, CharacterControllerSpec>,
    pub(super) contacts: BTreeMap<(usize, usize), f32>,
}

impl Controllers {
    pub(super) fn spec(&self, i: usize) -> Option<&CharacterControllerSpec> {
        self.specs.get(&i)
    }

    /// Picks up the character controller and motor `actor` carries, as the
    /// one at `i`.
    fn register(&mut self, i: usize, actor: &super::Actor) {
        if let Some(spec) = actor.components.character_controller()
            && spec.validate(MODE).is_empty()
        {
            core::register(&actor.id, spec.clone());
            self.specs.insert(i, spec.clone());
            if let Some(m) = actor.components.character_motor()
                && m.validate().is_empty()
            {
                motor::register(&actor.id, m.clone());
                self.motors.push(i);
            }
        }
    }

    /// The actor at `i` came or went mid-run. Before the first step there is
    /// nothing to redo: that step registers every actor.
    pub(super) fn replace(&mut self, i: usize, actor: &super::Actor) {
        self.specs.remove(&i);
        self.motors.retain(|&m| m != i);
        self.jump_held.remove(&i);
        self.supports.remove(&i);
        self.contacts.retain(|&(a, b), _| a != i && b != i);
        if self.tick > 0 {
            self.register(i, actor);
        }
    }
}

pub(super) fn capsule(spec: &CharacterControllerSpec) -> ColliderBuilder {
    let up = vector(spec.up_unit(MODE));
    ColliderBuilder::capsule_y(spec.half_segment(), spec.radius)
        .position(Pose::from_parts(vector(spec.center), turn_to(up)))
        .enabled(spec.enabled && spec.detect_collisions)
}

impl Simulation {
    pub(crate) fn with_services(
        &mut self,
        project: &mut Project,
        motion: &mut HashMap<String, Motion>,
        dt: f32,
        run: impl FnOnce(),
    ) {
        self.controllers.tick += 1;
        if self.controllers.tick == 1 {
            for (i, actor) in project.actors.iter().enumerate() {
                self.controllers.register(i, actor);
            }
            // When started can move a controller or cast a ray before integration.
            self.sync_bodies(project, motion, dt.max(1e-4), None);
            self.world.detect_collisions(&(), &());
        }
        let service = Service {
            world: &self.world,
            project,
            dt,
            remaining: Cell::new(256),
        };
        for &i in &self.controllers.motors {
            let actor = &project.actors[i];
            let spec = actor.components.character_motor().unwrap();
            if spec.owner != MotorOwner::Player {
                continue;
            }
            if motion[&actor.id].limp {
                motor::submit_input(&actor.id, [0.; 3], false, false, false, false);
                continue;
            }
            // The starter binds four direction actions. Guest seats supply arrow keys.
            sense::read(|s| {
                let key = |code| s.player_key_down(f64::from(spec.player) + 1., code);
                let held = |action, code| {
                    if spec.player == 0 {
                        s.actions.get(action).map_or_else(|| key(code), |a| a.held)
                    } else {
                        key(code)
                    }
                };
                let x =
                    i8::from(held("Right", "right arrow")) - i8::from(held("Left", "left arrow"));
                let z = i8::from(held("Down", "down arrow")) - i8::from(held("Up", "up arrow"));
                let jump = held("Jump", "space");
                let was = self.controllers.jump_held.insert(i, jump).unwrap_or(false);
                motor::submit_input(
                    &actor.id,
                    if MODE.is_3d() {
                        [x as f32, 0., z as f32]
                    } else {
                        [x as f32, -z as f32, 0.]
                    },
                    jump && !was,
                    jump,
                    held("Sprint", "shift"),
                    held("Crouch", "c"),
                );
            });
        }
        let queries = super::queries::Queries {
            world: &self.world,
            project,
            remaining: Cell::new(512),
        };
        let tick = self.controllers.tick;
        self.records.scope(|| {
            blockloom_core::physics::query::with_service(&queries, tick, || {
                core::with_service(&service, tick, run)
            })
        });
    }

    fn drive_motors(
        &mut self,
        project: &mut Project,
        vm: &mut Vm,
        dt: f32,
        motion: &std::collections::HashMap<String, super::Motion>,
    ) {
        let camera = &project.world.camera;
        let forward = rapier3d::math::Vector::from(camera.look_at)
            - rapier3d::math::Vector::from(camera.position);
        let camera_yaw = (-forward.x).atan2(-forward.z);
        for &i in &self.controllers.motors {
            let actor = &project.actors[i];
            let spec = actor.components.character_motor().unwrap();
            if motion[&actor.id].limp {
                self.controllers.contacts.retain(|&(a, _), _| a != i);
                continue;
            }
            let own_yaw = actor.placement().rotation[1].to_radians();
            let yaw = match spec.space {
                MoveSpace::World => 0.,
                MoveSpace::Actor => own_yaw,
                MoveSpace::Camera => camera_yaw,
            };
            let tick = self.controllers.tick;
            let mut carry = Vector::ZERO;
            let mut sample = None;
            if let Some(support) = motor::support_of(&actor.id).and_then(|id| project.actor(&id)) {
                let now = vector(support.placement().position);
                let previous = self.controllers.supports.get(&i).cloned();
                let same = previous.as_ref().is_some_and(|(id, _, was, _)| {
                    id == &support.id && was.wrapping_add(1) == tick
                });
                let mut episode = previous.as_ref().map_or(1, |(_, _, _, episode)| *episode);
                if same {
                    let (_, before, _, _) = previous.unwrap();
                    let step = now - before;
                    if step.length() > 5. * MODE.units_per_metre() {
                        episode = episode.wrapping_add(1).max(1);
                        sample = Some(blockloom_core::physics::motor::SupportSample {
                            episode,
                            tick,
                            velocity: [0.; 3],
                        });
                    } else {
                        carry = step;
                        sample = Some(blockloom_core::physics::motor::SupportSample {
                            episode,
                            tick,
                            velocity: xyz(step / dt.max(1e-4)),
                        });
                    }
                } else {
                    if previous.is_some() {
                        episode = episode.wrapping_add(1).max(1);
                    }
                    sample = Some(blockloom_core::physics::motor::SupportSample {
                        episode,
                        tick,
                        velocity: [0.; 3],
                    });
                }
                if !MODE.is_3d()
                    && let Some(belt) = support.components.conveyor()
                {
                    let [x, y] = belt.velocity(support.placement().rotation[2].to_radians());
                    carry += vector([x, y, 0.]) * dt;
                    if let Some(sample) = sample.as_mut() {
                        sample.velocity[0] += x;
                        sample.velocity[1] += y;
                    }
                }
                self.controllers
                    .supports
                    .insert(i, (support.id.clone(), now, tick, episode));
            } else {
                self.controllers.supports.remove(&i);
            }
            let service = Service {
                world: &self.world,
                project,
                dt,
                remaining: Cell::new(3),
            };
            let driven = core::with_service(&service, tick, || {
                motor::drive(&actor.id, yaw, xyz(carry), sample)
            });
            if let Ok(m) = driven
                && let Some(face) = m.face
                && m.turn_speed > 0.
            {
                use std::f32::consts::{PI, TAU};
                let delta = (face - own_yaw + PI).rem_euclid(TAU) - PI;
                let step = m.turn_speed.to_radians() * dt;
                project.actors[i].components.placement_mut().rotation =
                    [0., (own_yaw + delta.clamp(-step, step)).to_degrees(), 0.];
            }
        }
        if !MODE.is_3d() {
            self.controllers.strike_hazards(project, vm);
        }
        for (actor, event) in motor::take_events() {
            if vm.pending_events().len() < 128 {
                vm.fire(Event::Motor { actor, event });
            }
        }
    }

    pub(super) fn apply_controllers(
        &mut self,
        project: &mut Project,
        vm: &mut Vm,
        dt: f32,
        motion: &std::collections::HashMap<String, super::Motion>,
    ) {
        if !self.controllers.motors.is_empty() {
            self.drive_motors(project, vm, dt, motion);
        }
        if self.controllers.specs.is_empty() {
            return;
        }
        let index = |id: &str| project.actors.iter().position(|a| a.id == id);
        for (id, spec) in core::take_reshaped() {
            if let Some(i) = index(&id) {
                self.controllers.specs.insert(i, spec);
                if let Some((body, ..)) = self.bodies.remove(&i) {
                    self.world.remove_body(body);
                }
            }
        }
        for id in core::take_moved() {
            if let Some(i) = index(&id) {
                self.controllers
                    .contacts
                    .retain(|&(actor, _), _| actor != i);
            }
        }
        for (id, hit) in core::take_hits() {
            if let (Some(i), Some(j)) = (index(&id), index(&hit.actor)) {
                let speed = hit.move_length / self.world.integration_parameters.dt.max(1e-4);
                self.controllers.contacts.insert((i, j), speed);
            }
        }
        for (id, delta) in core::take_pending() {
            if let Some(a) = project.actor_mut(&id) {
                let p = a.components.placement_mut();
                for (value, by) in p.position.iter_mut().zip(vector(delta).to_array()) {
                    *value += by;
                }
            }
        }
    }
}

impl Controllers {
    fn strike_hazards(&mut self, project: &Project, vm: &mut Vm) {
        sense::read(|s| {
            for &i in &self.motors {
                let victim = &project.actors[i];
                let Some(state) = s.actors.get(&victim.id) else {
                    continue;
                };
                // As on desktop, simultaneous hits are ordered by actor ID.
                let Some((hazard, spec)) = state
                    .touching
                    .iter()
                    .filter_map(|id| {
                        let actor = project.actor(id)?;
                        let spec = actor.components.hazard()?;
                        spec.enabled.then_some((actor, spec))
                    })
                    .min_by(|(a, _), (b, _)| a.id.cmp(&b.id))
                else {
                    continue;
                };
                if !self.safe.strike(&victim.id, s.time, spec.invulnerability) {
                    continue;
                }
                let [hx, hy, _] = hazard.placement().position;
                let [x, y, _] = victim.placement().position;
                let [vx, vy] = spec.throw([hx, hy], [x, y]);
                let _ = motor::run_op(&victim.id, "push", [vx, vy, 0.]);
                if !spec.message.is_empty() && vm.pending_events().len() < 128 {
                    vm.fire(Event::Message(spec.message.clone()));
                }
            }
        });
    }
}

struct Service<'a> {
    world: &'a PhysicsWorld,
    project: &'a Project,
    dt: f32,
    remaining: Cell<u32>,
}

impl ControllerService for Service<'_> {
    fn mode(&self) -> Mode {
        MODE
    }
    fn gravity(&self) -> [f32; 3] {
        self.project.world.gravity
    }
    fn timestep(&self) -> f32 {
        self.dt.max(1e-4)
    }

    fn step(&self, r: &StepRequest) -> Result<StepOutcome, String> {
        let spec = r.spec;
        if self.remaining.get() == 0
            || r.displacement
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 1e6)
            || spec.height > 1e5
            || spec.radius < 0.0001
        {
            return Err(
                "Controller limit reached: reduce move distance, size or calls per frame".into(),
            );
        }
        self.remaining.set(self.remaining.get() - 1);
        let Some((i, actor)) = self
            .project
            .actors
            .iter()
            .enumerate()
            .find(|(_, a)| a.id == r.actor)
        else {
            return Err("Missing controller: choose an actor in this scene".into());
        };
        let p = actor.placement();
        let up = vector(spec.up_unit(MODE));
        let start =
            vector(p.position) + vector(r.pending) + rotation(p.rotation) * vector(spec.center);
        let tilt = turn_to(up);
        let shape = Capsule::new_y(spec.half_segment(), spec.radius);
        let controller = KinematicCharacterController {
            up,
            offset: CharacterLength::Absolute(spec.skin_width),
            slide: true,
            autostep: (spec.step_offset > 0.).then_some(CharacterAutostep {
                max_height: CharacterLength::Absolute(spec.step_offset),
                min_width: CharacterLength::Absolute(spec.radius * 0.5),
                include_dynamic_bodies: true,
            }),
            max_slope_climb_angle: spec.slope_limit.to_radians(),
            min_slope_slide_angle: std::f32::consts::FRAC_PI_2,
            snap_to_ground: None,
            normal_nudge_factor: 1e-4,
        };
        let membership = Group::from_bits_truncate(1 << spec.layer.saturating_sub(1).min(7));
        let groups = InteractionGroups::new(membership, Group::ALL, Default::default());
        let allow = |_, c: &Collider| c.is_enabled() && !c.is_sensor() && c.user_data as usize != i;
        let queries = self
            .world
            .query_pipeline_with_filter(QueryFilter::default().groups(groups).predicate(&allow));
        let mut outcome = StepOutcome::default();
        let delta = vector(r.displacement);
        let mut pose = Pose::from_parts(start, tilt);
        if spec.overlap_recovery || delta == Vector::ZERO {
            let probe = controller.move_shape(r.dt, &queries, &shape, &pose, Vector::ZERO, |_| {});
            outcome.grounded = probe.grounded;
            if spec.overlap_recovery {
                pose = Pose::from_parts(start + probe.translation, tilt);
                outcome.recovered = xyz(probe.translation);
            }
        }
        if delta != Vector::ZERO {
            let movement = controller.move_shape(r.dt, &queries, &shape, &pose, delta, |c| {
                let collider = &self.world.colliders[c.handle];
                // Plugin terrain owns no actor, as on desktop.
                let Some(hit) = self.project.actors.get(collider.user_data as usize) else {
                    outcome.hits.push(RawHit {
                        actor: String::new(),
                        body: None,
                        collider: ColliderId::from("#body"),
                        point: xyz(c.hit.witness1),
                        normal: xyz(c.hit.normal1),
                        applied: xyz(c.translation_applied),
                    });
                    return;
                };
                outcome.hits.push(RawHit {
                    actor: hit.id.clone(),
                    body: collider
                        .parent()
                        .filter(|&h| !self.world.bodies[h].is_fixed())
                        .map(|_| hit.id.clone()),
                    collider: super::native::shape(hit, collider.user_data)
                        .map_or_else(|| ColliderId::from(hit.id.as_str()), |spec| spec.id.clone()),
                    point: xyz(c.hit.witness1),
                    normal: xyz(c.hit.normal1),
                    applied: xyz(c.translation_applied),
                });
            });
            outcome.effective = xyz(movement.translation);
            outcome.grounded = movement.grounded;
        }
        Ok(outcome)
    }
}

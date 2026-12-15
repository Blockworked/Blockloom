//! Share the native constraint planner, recipes and block registry with the web VM.
use super::{Actor, BodyKind, Event, HashMap, Physics, Vm};
use blockloom_core::{
    components::{ActorComponent, JointKind, JointSpec},
    physics::{
        RigidbodySpec,
        joints::{self, ConstraintPlan, JointStatus, JointVerb, MotorMode},
    },
    scene::Mode,
};
use rapier3d::prelude::*;

type Bodies = HashMap<usize, (RigidBodyHandle, Physics, [f32; 3])>;

#[derive(Default)]
pub(crate) struct Links {
    initialized: bool,
    origin: Option<RigidBodyHandle>,
    items: Vec<Link>,
}

struct Link {
    actor: usize,
    target: Option<usize>,
    installed: Option<ImpulseJointHandle>,
    spec: Spec,
    state: JointStatus,
}

enum Spec {
    Legacy(JointSpec),
    Planned(Box<ConstraintPlan>),
}

fn axis(value: joints::JointAxis) -> JointAxis {
    use joints::JointAxis as A;
    match value {
        A::LinX => JointAxis::LinX,
        A::LinY => JointAxis::LinY,
        A::LinZ => JointAxis::LinZ,
        A::AngX => JointAxis::AngX,
        A::AngY => JointAxis::AngY,
        A::AngZ => JointAxis::AngZ,
    }
}

fn build(spec: &Spec) -> GenericJoint {
    let plan = match spec {
        Spec::Legacy(s) => {
            let anchor = Vector::from(s.anchor);
            return match s.kind {
                JointKind::Fixed => FixedJointBuilder::new().local_anchor2(anchor).into(),
                JointKind::Hinge => RevoluteJointBuilder::new(Vector::Z)
                    .local_anchor2(anchor)
                    .into(),
                JointKind::Rope => RopeJointBuilder::new(s.length.max(0.01))
                    .local_anchor2(anchor)
                    .into(),
            };
        }
        Spec::Planned(plan) => plan,
    };
    let recipe = joints::blueprint(&plan.spec, Mode::ThreeD);
    let mut mask = JointAxesMask::empty();
    for lock in recipe.locked {
        mask |= JointAxesMask::from(axis(lock));
    }
    let f = &plan.frames;
    let frame = |point: [f32; 3], rotation: [f32; 4]| {
        Pose::from_parts(point.into(), Rotation::from_array(rotation).normalize())
    };
    let mut joint = GenericJointBuilder::new(mask)
        .contacts_enabled(recipe.contacts)
        .local_frame1(frame(f.position_b, f.rotation_b))
        .local_frame2(frame(f.position_a, f.rotation_a))
        .build();
    if recipe.coupled_linear {
        joint.coupled_axes = JointAxesMask::LIN_AXES;
    }
    for limit in recipe.limits {
        joint.set_limits(axis(limit.axis), [limit.min, limit.max]);
    }
    for motor in recipe.motors {
        let a = axis(motor.axis);
        joint.set_motor_model(a, MotorModel::ForceBased);
        if motor.velocity {
            joint.set_motor_velocity(a, motor.target, motor.damping);
        } else {
            joint.set_motor_position(a, motor.target, motor.stiffness, motor.damping);
        }
        if let Some(max) = motor.max_force {
            joint.set_motor_max_force(a, max);
        }
    }
    joint
}

impl Link {
    fn detach(&mut self, world: &mut PhysicsWorld) {
        if let Some(handle) = self.installed.take() {
            world.remove_impulse_joint(handle);
        }
    }

    fn snap(&mut self, world: &mut PhysicsWorld, vm: &mut Vm) {
        self.detach(world);
        self.state = JointStatus {
            broken: true,
            ..Default::default()
        };
        if let Spec::Planned(plan) = &self.spec {
            let msg = plan.spec.break_message.trim();
            if !msg.is_empty() && vm.pending_events().len() < 128 {
                vm.fire(Event::Message(msg.to_owned()));
            }
        }
    }

    fn drive(&mut self, world: &mut PhysicsWorld, vm: &mut Vm, verb: JointVerb, value: f32) {
        let Spec::Planned(plan) = &mut self.spec else {
            return;
        };
        if self.state.broken {
            return;
        }
        let spec = &mut plan.spec;
        let v = value.clamp(-1e6, 1e6);
        match verb {
            JointVerb::Break => return self.snap(world, vm),
            JointVerb::Enable => self.state.enabled = true,
            JointVerb::Disable => self.state.enabled = false,
            JointVerb::MotorSpeed => {
                spec.motor.mode = MotorMode::Velocity;
                spec.motor.target = v;
            }
            JointVerb::MotorTarget => {
                spec.motor.mode = MotorMode::Position;
                spec.motor.target = v;
            }
            JointVerb::MotorOff => spec.motor.mode = MotorMode::Off,
            JointVerb::MotorForce => spec.motor.max_force = v.max(0.),
            JointVerb::Stiffness => {
                spec.spring.stiffness = v.max(0.);
                spec.motor.stiffness = v.max(0.);
            }
            JointVerb::Damping => {
                spec.spring.damping = v.max(0.);
                spec.motor.damping = v.max(0.);
            }
        }
        self.detach(world);
        if !self.state.enabled {
            self.state.force = 0.;
            self.state.torque = 0.;
            self.state.speed = 0.;
        }
    }
}

impl Links {
    fn plan(&mut self, actors: &[Actor]) {
        self.initialized = true;
        if !actors
            .iter()
            .any(|a| a.components.joint().is_some() || a.components.constraints().next().is_some())
        {
            return;
        }
        let ids: HashMap<_, _> = actors
            .iter()
            .enumerate()
            .map(|(i, a)| (a.id.as_str(), i))
            .collect();
        let mut add = |actor: usize, target: Option<usize>, spec: Spec| {
            self.items.push(Link {
                actor,
                target,
                spec,
                installed: None,
                state: JointStatus {
                    enabled: true,
                    ..Default::default()
                },
            });
        };
        // Legacy Body already has a Rapier handle. Mark its presence for
        // the planner without migrating the authoring document or scripts.
        let mut view = Vec::with_capacity(actors.len());
        for (i, a) in actors.iter().enumerate() {
            if let Some(j) = a.components.joint()
                && let Some(&target) = ids.get(j.target.as_str())
                && target != i
            {
                add(i, Some(target), Spec::Legacy(j.clone()));
            }
            let mut components = a.components.clone();
            if a.physics().body != BodyKind::None {
                components.insert(ActorComponent::Rigidbody {
                    rigidbody: RigidbodySpec::default(),
                });
            }
            view.push(Actor {
                id: a.id.clone(),
                name: a.name.clone(),
                components,
                graph: blockloom_core::blocks::ActorGraph::new(),
            });
        }
        for plan in joints::plan_constraints(&view, Mode::ThreeD, &mut Vec::new()) {
            let actor = ids[plan.actor.as_str()];
            let target = plan.target.as_deref().map(|id| ids[id]);
            add(actor, target, Spec::Planned(Box::new(plan)));
        }
    }

    // Multiple preview instances may share the Wasm thread. Restore only
    // this run's readings before any block, including When started.
    pub(crate) fn publish(&mut self, actors: &[Actor]) {
        if !self.initialized {
            self.plan(actors);
        }
        joints::reset();
        for link in &self.items {
            if let Spec::Planned(p) = &link.spec {
                joints::register_handles(&p.actor, &[&p.handle]);
                joints::publish(&p.actor, &p.handle, link.state);
            }
        }
    }

    pub(super) fn sync(&mut self, world: &mut PhysicsWorld, bodies: &Bodies, vm: &mut Vm) {
        for command in joints::take_commands() {
            if let Some(link) = self.items.iter_mut().find(|item| match &item.spec {
                Spec::Planned(plan) => plan.actor == command.actor && plan.handle == command.handle,
                Spec::Legacy(_) => false,
            }) {
                link.drive(world, vm, command.verb, command.value);
            }
        }
        for link in &mut self.items {
            if !link.state.enabled
                || link
                    .installed
                    .is_some_and(|h| world.impulse_joints.contains(h))
            {
                continue;
            }
            let Some(&(holder, ..)) = bodies.get(&link.actor) else {
                continue;
            };
            let parent = match link.target {
                Some(i) => {
                    let Some(&(other, ..)) = bodies.get(&i) else {
                        continue;
                    };
                    other
                }
                None => *self
                    .origin
                    .get_or_insert_with(|| world.insert_body(RigidBodyBuilder::fixed())),
            };
            link.installed = Some(world.insert_impulse_joint(parent, holder, build(&link.spec)));
        }
    }

    pub(super) fn measure(&mut self, world: &mut PhysicsWorld, vm: &mut Vm, dt: f32) {
        for item in &mut self.items {
            let Spec::Planned(plan) = &item.spec else {
                continue;
            };
            let Some(joint) = item.installed.and_then(|h| world.impulse_joints.get(h)) else {
                continue;
            };
            let [x, y, z, ax, ay, az] = joint.impulses;
            let force = Vector::new(x, y, z).length() / dt;
            let torque = Vector::new(ax, ay, az).length() / dt;
            if joints::should_break(&plan.spec, force, torque) {
                item.snap(world, vm);
                continue;
            }
            let pose = |h: RigidBodyHandle| {
                let body = &world.bodies[h];
                (body.rotation().to_array(), body.translation().to_array())
            };
            let position = joints::measure(
                &plan.spec,
                &plan.frames,
                pose(joint.body2()),
                pose(joint.body1()),
            );
            item.state = JointStatus {
                force,
                torque,
                position,
                speed: (position - item.state.position) / dt,
                enabled: true,
                broken: false,
            };
        }
    }
}

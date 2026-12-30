//! Turns grown parts into ordinary actors: the first part walks on the
//! game's own character motor, and every other is a body of its own, held to
//! the one it grew on by a joint whose muscle has a limit. Nothing about any
//! of them is special afterwards, so one can be kept as a plain prefab.

use super::plan::{Plan, Pose};
use super::recipe::{HoldKind, PartSpec, Recipe, Solid};
use crate::components::ActorComponent;
use crate::nav::agent::PathfinderSpec;
use crate::physics::controller::CharacterControllerSpec;
use crate::physics::joints::{ConstraintKind, ConstraintSpec, Limit, Motor, MotorMode};
use crate::physics::motor::{CharacterMotorSpec, MotorOwner, MoveSpace};
use crate::physics::spec::{
    Axis, BodyType, ColliderShape, ColliderSpec, CollisionDetection, MassSource, RigidbodySpec,
};
use crate::project::Actor;
use crate::scene::{Mode, Visual};
use glam::{EulerRot, Quat, Vec3};

/// What the joint of every part is called.
pub const JOINT: &str = "hold";
/// The slimmest and the widest a walker's capsule gets.
const SLIM: f32 = 0.08;
const WIDE: f32 = 1.5;
/// The trait that says how fast it walks.
pub const SPEED: &str = "speed";

/// How a body stands: from its first part's middle down to its soles, and up
/// to its top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stance {
    pub below: f32,
    pub above: f32,
    pub radius: f32,
}

/// Works out the capsule a body walks in, from the parts it has.
pub fn stance(plan: &Plan, has: &[usize]) -> Stance {
    let poses = plan.poses();
    let mut low = -plan.parts[0].half().y;
    let mut high = plan.parts[0].half().y;
    for at in has {
        let part = &plan.parts[*at];
        let (pose, half) = (poses[*at], part.half());
        let middle = pose.point(part.middle()).y;
        // The reach of a turned box, up and down.
        let reach = (pose.turn * Vec3::X).y.abs() * half.x
            + (pose.turn * Vec3::Y).y.abs() * half.y
            + (pose.turn * Vec3::Z).y.abs() * half.z;
        low = low.min(middle - reach);
        // What sticks up is no reason to bump its head.
        if *at == 0 {
            high = high.max(middle + reach);
        }
    }
    let trunk = plan.parts[0].half();
    let radius = trunk.x.min(trunk.z).clamp(SLIM, WIDE);
    let tall = (high - low).max(radius * 2.0);
    Stance {
        below: -low,
        above: tall + low,
        radius: radius.min(tall / 2.0),
    }
}

/// How fast a body walks, in metres a second. One that has nothing to walk
/// with doesn't.
pub fn speed(plan: &Plan, recipe: &Recipe, has: &[usize]) -> f32 {
    let sum = plan.traits(recipe, has.iter().copied());
    (sum.get(SPEED).copied().unwrap_or(0) as f32 / 1000.0).clamp(0.0, 20.0)
}

/// One part as an actor.
#[derive(Debug, Clone)]
pub struct Limb {
    /// Its place in the plan.
    pub at: usize,
    pub actor: Actor,
    /// What it hangs on, by place in the plan. None for the first.
    pub holder: Option<usize>,
}

/// Everything besides the plan that a body is made from.
pub struct Making<'a> {
    pub recipe: &'a Recipe,
    pub plan: &'a Plan,
    /// The family's id, which blocks and minds find it by.
    pub family: &'a str,
    pub name: &'a str,
    /// The look of an actor of the scene, for parts that wear one.
    pub looks: &'a dyn Fn(&str) -> Option<Visual>,
}

/// The middle of a part, in the world, where its actor stands.
pub fn middle(plan: &Plan, at: usize, joint: Pose) -> Pose {
    Pose {
        at: joint.point(plan.parts[at].middle()),
        turn: joint.turn,
    }
}

/// Where a part hangs when the actor it hangs on stands at `holder`.
pub fn hangs_at(plan: &Plan, at: usize, holder: Pose) -> Pose {
    let part = &plan.parts[at];
    let parent = part.parent.expect("only parts that hang are asked for");
    // From the holder's middle back to its joint, then along to this one's.
    let joint = Pose {
        at: holder.point(-plan.parts[parent].middle()),
        turn: holder.turn,
    };
    let [x, y, z] = part.turn.map(|n| (n as f32).to_radians());
    let own = Pose {
        at: joint.point(Vec3::from(part.at.map(|n| n as f32 / 1e6))),
        turn: (joint.turn * Quat::from_euler(EulerRot::YXZ, y, x, z)).normalize(),
    };
    middle(plan, at, own)
}

impl Making<'_> {
    fn dress(&self, part: &PartSpec, size: [i64; 3]) -> Visual {
        let size = size.map(|n| n as f32 / 1000.0);
        let color = part.color.clone();
        if !part.look.is_empty()
            && let Some(look) = (self.looks)(&part.look)
        {
            return look;
        }
        match part.solid {
            Solid::Box { .. } => Visual::Cuboid { color, size },
            Solid::Ball { .. } => Visual::Sphere {
                color,
                radius: size[0] / 2.0,
            },
            Solid::Capsule { .. } => Visual::Capsule {
                color,
                radius: size[0] / 2.0,
                height: size[1],
            },
        }
    }

    fn placed(&self, at: usize, pose: Pose) -> Actor {
        let part = &self.plan.parts[at];
        let spec = &self.recipe.parts[part.part];
        let name = if at == 0 {
            self.name.to_string()
        } else {
            format!("{} {}", self.name, spec.title())
        };
        let mut actor = Actor::new(name, self.dress(spec, part.size));
        stand(&mut actor, pose);
        actor
    }

    /// The first part, standing with its soles `below` under it.
    pub fn trunk(&self, has: &[usize], pose: Pose) -> Limb {
        let mut actor = self.placed(0, pose);
        let stance = stance(self.plan, has);
        let speed = speed(self.plan, self.recipe, has);
        let skin = 0.02;
        actor.components.insert(ActorComponent::Rigidbody {
            rigidbody: RigidbodySpec {
                body_type: BodyType::Kinematic,
                ..Default::default()
            },
        });
        let tall = stance.above + stance.below - skin;
        actor
            .components
            .insert(ActorComponent::CharacterController {
                controller: CharacterControllerSpec {
                    center: [0.0, (stance.above - stance.below + skin) / 2.0, 0.0],
                    radius: stance.radius.min(tall / 2.0),
                    height: tall,
                    skin_width: skin,
                    step_offset: (stance.below * 0.5).clamp(0.05, 0.4),
                    ..Default::default()
                },
            });
        actor.components.insert(ActorComponent::CharacterMotor {
            motor: CharacterMotorSpec {
                owner: MotorOwner::Ai,
                space: MoveSpace::World,
                walk_speed: speed.max(0.01),
                sprint_speed: speed.max(0.01),
                crouch_speed: speed.max(0.01),
                ground_acceleration: 8.0,
                ground_braking: 12.0,
                turn_speed: 240.0,
                jump_height: 0.0,
                ..CharacterMotorSpec::for_mode(Mode::ThreeD)
            },
        });
        actor.components.insert(ActorComponent::Pathfinder {
            pathfinder: PathfinderSpec::default(),
        });
        actor.components.insert(ActorComponent::Custom {
            name: self.family.to_string(),
            fields: Vec::new(),
        });
        Limb {
            at: 0,
            actor,
            holder: None,
        }
    }

    /// Any other part, hanging on an actor that stands at `holder`.
    pub fn limb(&self, at: usize, on: &str, holder: Pose) -> Limb {
        let pose = hangs_at(self.plan, at, holder);
        let mut actor = self.placed(at, pose);
        let part = &self.plan.parts[at];
        let spec = &self.recipe.parts[part.part];
        let half = part.half();
        let shape = match spec.solid {
            Solid::Box { .. } => ColliderShape::Box {
                size: (half * 2.0).to_array(),
            },
            Solid::Ball { .. } => ColliderShape::Sphere { radius: half.x },
            Solid::Capsule { .. } => ColliderShape::Capsule {
                radius: half.x,
                height: half.y * 2.0,
                axis: Axis::Y,
            },
        };
        let mass = self.kilograms(at);
        actor.components.insert(ActorComponent::Collider {
            collider: ColliderSpec::new(shape),
        });
        actor.components.insert(ActorComponent::Rigidbody {
            rigidbody: RigidbodySpec {
                body_type: BodyType::Dynamic,
                mass: MassSource::Explicit { mass },
                linear_damping: 0.1,
                angular_damping: 0.4,
                collision_detection: CollisionDetection::Discrete,
                solver_iterations: Some(4),
                ..Default::default()
            },
        });
        let anchor = [0.0, -half.y, 0.0];
        let constraint = match spec.hold.joint {
            HoldKind::Fixed => ConstraintSpec {
                name: JOINT.into(),
                target: on.into(),
                anchor,
                ..ConstraintSpec::of(ConstraintKind::Fixed, Mode::ThreeD)
            },
            HoldKind::Hinge => {
                let swing = spec.hold.swing as f32;
                let most = spec.hold.strength as f32;
                // Stiff enough to hold its own weight out, and damped so it
                // settles without swinging on.
                let turning = mass * (half.y * 2.0).powi(2) / 3.0;
                let stiffness = most / swing.to_radians().min(0.5) * 1.5;
                ConstraintSpec {
                    name: JOINT.into(),
                    target: on.into(),
                    anchor,
                    axis: [1.0, 0.0, 0.0],
                    limit: Limit {
                        enabled: true,
                        min: -swing - 5.0,
                        max: swing + 5.0,
                    },
                    motor: Motor {
                        mode: MotorMode::Position,
                        target: 0.0,
                        max_force: most,
                        stiffness,
                        damping: 2.0 * (stiffness * turning).sqrt(),
                    },
                    ..ConstraintSpec::of(ConstraintKind::Hinge, Mode::ThreeD)
                }
            }
        };
        actor
            .components
            .insert(ActorComponent::Constraint { constraint });
        Limb {
            at,
            actor,
            holder: part.parent,
        }
    }

    /// Kilograms of one part.
    pub fn kilograms(&self, at: usize) -> f32 {
        let one = Plan {
            parts: vec![self.plan.parts[at].clone()],
        };
        (one.grams(self.recipe) as f32 / 1000.0).max(0.02)
    }

    /// A whole body at rest with its soles at `feet`, facing `turn`.
    pub fn whole(&self, has: &[usize], feet: Vec3, turn: Quat) -> Vec<Limb> {
        let below = stance(self.plan, has).below;
        let mut out: Vec<Limb> = Vec::with_capacity(has.len());
        let mut stands: Vec<Option<(String, Pose)>> = vec![None; self.plan.parts.len()];
        let trunk = Pose {
            at: feet + Vec3::Y * below,
            turn,
        };
        for &at in has {
            let limb = if at == 0 {
                self.trunk(has, trunk)
            } else {
                let holder = self.plan.parts[at].parent.and_then(|p| stands[p].clone());
                let Some((on, pose)) = holder else { continue };
                self.limb(at, &on, pose)
            };
            stands[at] = Some((limb.actor.id.clone(), pose_of(&limb.actor)));
            out.push(limb);
        }
        out
    }
}

/// Where an actor stands in its document.
pub fn pose_of(actor: &Actor) -> Pose {
    let placement = actor.placement();
    let [x, y, z] = placement.rotation.map(f32::to_radians);
    Pose {
        at: Vec3::from(placement.position),
        turn: Quat::from_euler(EulerRot::XYZ, x, y, z),
    }
}

/// Puts an actor somewhere in its document.
pub fn stand(actor: &mut Actor, pose: Pose) {
    let (x, y, z) = pose.turn.to_euler(EulerRot::XYZ);
    let placement = actor.components.placement_mut();
    placement.position = pose.at.to_array();
    placement.rotation = [x.to_degrees(), y.to_degrees(), z.to_degrees()];
}

/// How far a hinge swings for its place in a walk, from -1 to 1, when the
/// body has walked `gone` metres. Neighbours step in turn.
pub fn gait(plan: &Plan, at: usize, gone: f32, stride: f32) -> f32 {
    // The limb nearest the trunk leads. What hangs on it follows a little.
    let mut lead = at;
    let mut hops = 0;
    while let Some(parent) = plan.parts[lead].parent {
        if plan.parts[parent].parent.is_none() || plan.parts[lead].side != super::plan::Side::One {
            break;
        }
        lead = parent;
        hops += 1;
    }
    let part = &plan.parts[lead];
    let other = part.side == super::plan::Side::Right;
    let row = part.nth + part.parent.map_or(0, |p| plan.parts[p].depth);
    let phase = f32::from(other as u8 ^ (row % 2) as u8) * std::f32::consts::PI;
    let along = gone / stride.max(0.05) * std::f32::consts::TAU;
    (along + phase - hops as f32 * 0.6).sin() / (1.0 + hops as f32 * 0.5)
}

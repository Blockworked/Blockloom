//! Turns grown parts into ordinary actors: the first part walks on the
//! game's own character motor, and every other is a body of its own, held to
//! the one it grew on by a joint whose muscle has a limit. Nothing about any
//! of them is special afterwards, so one can be kept as a plain prefab.

use super::plan::{Plan, Pose};
use super::recipe::{Family, HoldKind, KitRef, Recipe, Role, Solid};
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
use std::collections::BTreeSet;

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

// ─── Looks ──────────────────────────────────────────────────────────────────

/// One part that wants a look from its family's kit.
///
/// `family`, `version`, `who`, `revision`, `path` and `number` are for
/// messages. A body on trial has no owner yet and keeps its actors once it is
/// born, so no answer may turn on them.
#[derive(Debug, Clone)]
pub struct Occasion<'a> {
    pub kit: &'a KitRef,
    /// The living world's family, not the kit's.
    pub family: &'a str,
    /// The digest of the recipe it is made by.
    pub version: &'a str,
    /// Its living id. None on trial for a birth, and when nobody is meant.
    pub who: Option<&'a str>,
    pub revision: Option<u64>,
    /// Empty for the first part.
    pub path: &'a str,
    /// None for a part on trial. It is never `Some(0)`.
    pub number: Option<u64>,
    pub slot: &'a str,
    pub function: &'a str,
    pub role: Role,
    /// Its own frame is a mirror image, see [`Plan::reflected`].
    pub reflected: bool,
    /// Millimetres of its solid from side to side in its own frame. The look
    /// fits this or is refused. It never changes it.
    pub size: [i64; 3],
}

/// Where the looks of a kit come from.
///
/// It answers in the step it is asked, and only `kit`, `slot`, `function`,
/// `role`, `reflected` and `size` decide what. It hands out that very edition
/// or refuses, and never another one. A refusal is a sentence with its fix,
/// and costs that one picture: the part wears its plain solid.
pub trait Wardrobe {
    fn wear(&self, on: &Occasion) -> Result<Visual, String>;
}

/// One part as an actor.
#[derive(Debug, Clone)]
pub struct Limb {
    /// Its place in the plan.
    pub at: usize,
    pub actor: Actor,
    /// What it hangs on, by place in the plan. None for the first.
    pub holder: Option<usize>,
    /// The solid it is, whatever it looks like.
    pub solid: ColliderShape,
    /// Why it wears its plain solid when it should wear its kit.
    pub plain: Option<String>,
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
    pub wardrobe: &'a dyn Wardrobe,
    /// The recipe's digest.
    pub version: &'a str,
    /// Its living id and the revision of its body, once it is somebody's.
    pub who: Option<(&'a str, u64)>,
    /// The number of every part it has already, by place in the plan.
    pub numbers: &'a [(usize, u64)],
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
    /// The solid a part is. Its joint, its mass and what bumps into it go by
    /// this and never by what it wears.
    pub fn solid(&self, at: usize) -> ColliderShape {
        let part = &self.plan.parts[at];
        let half = part.half();
        match self.recipe.parts[part.part].solid {
            Solid::Box { .. } => ColliderShape::Box {
                size: (half * 2.0).to_array(),
            },
            Solid::Ball { .. } => ColliderShape::Sphere { radius: half.x },
            Solid::Capsule { .. } => ColliderShape::Capsule {
                radius: half.x,
                height: half.y * 2.0,
                axis: Axis::Y,
            },
        }
    }

    fn plain(&self, at: usize) -> Visual {
        let part = &self.plan.parts[at];
        let spec = &self.recipe.parts[part.part];
        let (half, size) = (part.half(), part.size.map(|n| n as f32 / 1000.0));
        let color = spec.color.clone();
        match spec.solid {
            Solid::Box { .. } => Visual::Cuboid { color, size },
            Solid::Ball { .. } => Visual::Sphere {
                color,
                radius: size[0] / 2.0,
            },
            Solid::Capsule { .. } => Visual::Capsule {
                color,
                radius: half.x,
                // A look counts between its caps, a collider from end to end.
                height: ((half.y - half.x) * 2.0).max(0.0),
            },
        }
    }

    /// What a part asks its kit for, if it wears one.
    fn occasion(&self, at: usize) -> Option<Occasion<'_>> {
        let part = &self.plan.parts[at];
        let spec = &self.recipe.parts[part.part];
        let wears = spec.wears.as_ref()?;
        let number = self.numbers.iter().find(|(place, _)| *place == at);
        Some(Occasion {
            kit: self.recipe.kit.as_ref()?,
            family: self.family,
            version: self.version,
            who: self.who.map(|(id, _)| id),
            revision: self.who.map(|(_, revision)| revision),
            path: &part.path,
            number: number.map(|(_, number)| *number).filter(|n| *n > 0),
            slot: &wears.slot,
            function: &wears.function,
            role: spec.role,
            reflected: self.plan.reflected(at),
            size: part.size,
        })
    }

    /// What a part looks like, and why it is plain when it shouldn't be.
    fn dress(&self, at: usize) -> (Visual, Option<String>) {
        if let Some(on) = self.occasion(at) {
            return match self.wardrobe.wear(&on) {
                Ok(look) => (look, None),
                Err(why) => (self.plain(at), Some(why)),
            };
        }
        let look = &self.recipe.parts[self.plan.parts[at].part].look;
        let worn = (!look.is_empty()).then(|| (self.looks)(look)).flatten();
        (worn.unwrap_or_else(|| self.plain(at)), None)
    }

    fn placed(&self, at: usize, pose: Pose) -> (Actor, Option<String>) {
        let part = &self.plan.parts[at];
        let spec = &self.recipe.parts[part.part];
        let name = if at == 0 {
            self.name.to_string()
        } else {
            format!("{} {}", self.name, spec.title())
        };
        let (look, plain) = self.dress(at);
        let mut actor = Actor::new(name, look);
        stand(&mut actor, pose);
        (actor, plain)
    }

    /// The first part, standing with its soles `below` under it.
    pub fn trunk(&self, has: &[usize], pose: Pose) -> Limb {
        let (mut actor, plain) = self.placed(0, pose);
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
            solid: self.solid(0),
            plain,
        }
    }

    /// Any other part, hanging on an actor that stands at `holder`.
    pub fn limb(&self, at: usize, on: &str, holder: Pose) -> Limb {
        let pose = hangs_at(self.plan, at, holder);
        let (mut actor, plain) = self.placed(at, pose);
        let part = &self.plan.parts[at];
        let spec = &self.recipe.parts[part.part];
        let half = part.half();
        let solid = self.solid(at);
        let mass = self.kilograms(at);
        actor.components.insert(ActorComponent::Collider {
            collider: ColliderSpec::new(solid.clone()),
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
            solid,
            plain,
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

/// Asks for every look a family may come to need, with nobody to wear it:
/// as its recipe is, and at both ends of its genes. Answers which parts would
/// be plain and why, each reason once.
pub fn fitting(family: &Family, wardrobe: &dyn Wardrobe) -> Vec<(String, String)> {
    let recipe = &family.recipe;
    if recipe.kit.is_none() || recipe.parts.iter().all(|p| p.wears.is_none()) {
        return Vec::new();
    }
    let own = recipe.genes();
    let ends = |end: &dyn Fn(&super::recipe::Gene) -> i64| -> Vec<i64> {
        let all = recipe.genes.iter();
        all.map(|g| if g.locked { g.value } else { end(g) })
            .collect()
    };
    let mut all = vec![own.clone(), ends(&|g| g.least), ends(&|g| g.most)];
    // A gene that picks a part shows only two of them at its ends.
    for slot in recipe.parts.iter().flat_map(|p| &p.slots) {
        let Some(at) = recipe
            .gene(&slot.pick)
            .filter(|at| !recipe.genes[*at].locked)
        else {
            continue;
        };
        let gene = &recipe.genes[at];
        for pick in (0..slot.grows.len() as i64).filter(|n| (gene.least..=gene.most).contains(n)) {
            let mut genes = own.clone();
            genes[at] = pick;
            all.push(genes);
        }
    }
    let version = recipe.digest();
    let (mut asked, mut out) = (BTreeSet::new(), Vec::new());
    for genes in all {
        // Some child may be refused whole. That is said elsewhere.
        let Ok(plan) = Plan::grown(recipe, &genes) else {
            continue;
        };
        let making = Making {
            recipe,
            plan: &plan,
            family: &family.id,
            name: "",
            looks: &|_| None,
            wardrobe,
            version: &version,
            who: None,
            numbers: &[],
        };
        for (at, part) in plan.parts.iter().enumerate() {
            let Some(on) = making.occasion(at) else {
                continue;
            };
            if !asked.insert((part.part, on.reflected, on.size)) {
                continue;
            }
            if let Err(why) = wardrobe.wear(&on) {
                let line = (recipe.parts[part.part].title().to_string(), why);
                if !out.contains(&line) {
                    out.push(line);
                }
            }
        }
    }
    out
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

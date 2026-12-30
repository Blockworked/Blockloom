//! Ready-made parts out of ordinary actors: a Look, a Collider, a Rigidbody
//! and, where physics is to carry it, a constraint with a motor. Nothing
//! about one is special afterwards, so any of it can be edited by hand.
//!
//! Every kit stands on the floor at a [`Spot`], and its own X runs across
//! whoever comes through.

use super::spec::*;
use crate::components::ActorComponent;
use crate::nav::agent::{DeckStopSpec, MovingDeckSpec};
use crate::physics::MaterialLibrary;
use crate::physics::joints::{ConstraintKind, ConstraintSpec, Limit, Motor, MotorMode};
use crate::physics::spec::{BodyType, ColliderSpec, MassSource, RigidbodySpec};
use crate::project::{Actor, Scene};
use crate::scene::Visual;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

/// The hinge or slider that a kit's motor works.
pub const DRIVE: &str = "drive";
/// How big a crate is.
pub const CRATE: f32 = 0.7;

/// Where a kit goes: the floor under it, and which way it faces in degrees.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Spot {
    pub at: [f32; 3],
    pub turn: f32,
}

impl Spot {
    pub fn new(at: Vec3, turn: f32) -> Self {
        Self {
            at: at.into(),
            turn,
        }
    }

    pub fn quat(&self) -> Quat {
        Quat::from_rotation_y(self.turn.to_radians())
    }

    /// A point given across, up and through, in the world.
    pub fn point(&self, across: f32, up: f32, through: f32) -> Vec3 {
        Vec3::from(self.at) + self.quat() * Vec3::new(across, up, through)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kit", rename_all = "snake_case")]
pub enum Kit {
    /// Swings on a hinge at its left. `open` is how far, in degrees.
    Door {
        wide: f32,
        high: f32,
        open: f32,
    },
    /// Slides across by `run` metres, right when that is more than 0.
    Gate {
        wide: f32,
        high: f32,
        run: f32,
    },
    /// A floor that goes up by `rise`.
    Lift {
        wide: f32,
        deep: f32,
        rise: f32,
    },
    /// A floor that goes through by `run`.
    Platform {
        wide: f32,
        deep: f32,
        run: f32,
    },
    /// A bridge that turns about its middle, across at 0 and away at `open`
    /// degrees.
    Turntable {
        long: f32,
        wide: f32,
        open: f32,
    },
    Lever,
    Button,
    Plate {
        wide: f32,
    },
    Crate,
    Lamp,
    /// A tank that shows where a store is.
    Tank,
}

impl Kit {
    /// Every kit at its usual size, for a list to pick from.
    pub const ALL: [Kit; 11] = [
        Kit::Door {
            wide: 1.4,
            high: 2.3,
            open: 88.0,
        },
        Kit::Gate {
            wide: 2.0,
            high: 2.4,
            run: 2.1,
        },
        Kit::Lift {
            wide: 2.4,
            deep: 2.4,
            rise: 3.0,
        },
        Kit::Platform {
            wide: 2.4,
            deep: 2.4,
            run: 5.0,
        },
        Kit::Turntable {
            long: 5.0,
            wide: 1.8,
            open: 90.0,
        },
        Kit::Lever,
        Kit::Button,
        Kit::Plate { wide: 1.2 },
        Kit::Crate,
        Kit::Lamp,
        Kit::Tank,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Kit::Door { .. } => "Door",
            Kit::Gate { .. } => "Gate",
            Kit::Lift { .. } => "Lift",
            Kit::Platform { .. } => "Platform",
            Kit::Turntable { .. } => "Turntable",
            Kit::Lever => "Lever",
            Kit::Button => "Button",
            Kit::Plate { .. } => "Plate",
            Kit::Crate => "Crate",
            Kit::Lamp => "Lamp",
            Kit::Tank => "Tank",
        }
    }

    /// The kit by a name, at its usual size.
    pub fn named(name: &str) -> Option<Kit> {
        Self::ALL
            .into_iter()
            .find(|k| k.name().eq_ignore_ascii_case(name.trim()))
    }

    fn check(&self) -> Result<(), String> {
        let sizes: Vec<f32> = match *self {
            Kit::Door { wide, high, open } => vec![wide, high, open.abs() / 10.0],
            Kit::Gate { wide, high, run } => vec![wide, high, run.abs()],
            Kit::Lift { wide, deep, rise } => vec![wide, deep, rise.abs()],
            Kit::Platform { wide, deep, run } => vec![wide, deep, run.abs()],
            Kit::Turntable { long, wide, open } => vec![long, wide, open.abs() / 10.0],
            Kit::Plate { wide } => vec![wide],
            _ => Vec::new(),
        };
        if sizes
            .iter()
            .all(|s| s.is_finite() && (0.3..=200.0).contains(s))
        {
            Ok(())
        } else {
            Err(format!(
                "A {} can't be that size: keep each side from 0.3 to 200 m",
                self.name().to_lowercase()
            ))
        }
    }
}

/// What a kit came to.
#[derive(Debug, Clone, PartialEq)]
pub struct Made {
    /// The actor that is the part.
    pub actor: String,
    /// What it does. `None` for things that aren't parts, such as a crate.
    pub does: Option<Does>,
    /// Actors that only belong to it, such as the posts of a lever.
    pub others: Vec<String>,
}

fn block(color: &str, size: Vec3) -> Visual {
    Visual::Cuboid {
        color: color.into(),
        size: size.into(),
    }
}

/// Puts one box in the scene, hung off `root`.
fn put(
    scene: &mut Scene,
    library: &MaterialLibrary,
    root: &str,
    (name, visual): (&str, Visual),
    (at, turn): (Vec3, f32),
    body: Option<RigidbodySpec>,
    trigger: bool,
) -> Result<String, String> {
    let mut actor = Actor::new(name, visual);
    let placement = actor.components.placement_mut();
    placement.position = at.into();
    placement.rotation = [0.0, turn, 0.0];
    if !root.is_empty() {
        actor.components.set_parent(root);
    }
    let id = scene.add_actor(actor);
    if let Some(body) = body {
        scene.set_rigidbody(&id, body, library)?;
    }
    let mut collider = ColliderSpec::from_look();
    collider.trigger = trigger;
    scene.add_collider(&id, collider, library)?;
    Ok(id)
}

fn dynamic(mass: f32) -> RigidbodySpec {
    RigidbodySpec {
        body_type: BodyType::Dynamic,
        mass: MassSource::Explicit { mass },
        ..RigidbodySpec::default()
    }
}

fn kinematic() -> RigidbodySpec {
    RigidbodySpec {
        body_type: BodyType::Kinematic,
        ..RigidbodySpec::default()
    }
}

fn stops(a: (&str, f32), b: (&str, f32)) -> Vec<Stop> {
    [a, b]
        .into_iter()
        .map(|(id, at)| Stop { id: id.into(), at })
        .collect()
}

fn mover(drive: Drive, stops: Vec<Stop>, speed: f32) -> Option<Does> {
    Some(Does::Mover(Box::new(Mover {
        start: stops[0].id.clone(),
        drive,
        stops,
        speed,
        ..Mover::default()
    })))
}

fn joint() -> Drive {
    Drive::Joint {
        constraint: DRIVE.into(),
    }
}

/// Makes `kit` under the actor `root`, called `name`.
pub fn add(
    scene: &mut Scene,
    library: &MaterialLibrary,
    root: &str,
    kit: Kit,
    name: &str,
    spot: Spot,
) -> Result<Made, String> {
    kit.check()?;
    if !spot.at.iter().chain([&spot.turn]).all(|v| v.is_finite()) {
        return Err("That is nowhere: give it a place in the scene".into());
    }
    let turn = spot.turn;
    let mut others = Vec::new();
    let box_ = |scene: &mut Scene, name: &str, color: &str, size: Vec3, at: Vec3, body, trigger| {
        put(
            scene,
            library,
            root,
            (name, block(color, size)),
            (at, turn),
            body,
            trigger,
        )
    };
    // A gap all round, so nothing rubs.
    const GAP: f32 = 0.04;
    let (actor, does) = match kit {
        Kit::Door { wide, high, open } => {
            // Room for its own thickness beside the frame once it stands open.
            let size = Vec3::new(wide - 0.12, high - 2.0 * GAP, 0.1);
            let at = spot.point(0.0, high / 2.0, 0.0);
            let mass = 25.0 * wide * high / 3.0;
            let id = box_(scene, name, "#9C6B3F", size, at, Some(dynamic(mass)), false)?;
            // Set to swing a quarter in well under a second against its
            // weight, and to give way to someone standing in it.
            let inertia = mass * wide * wide / 3.0;
            let constraint = ConstraintSpec {
                name: DRIVE.into(),
                kind: ConstraintKind::Hinge,
                anchor: [-size.x / 2.0, 0.0, 0.0],
                axis: [0.0, 1.0, 0.0],
                limit: Limit {
                    enabled: true,
                    min: open.min(0.0) - 4.0,
                    max: open.max(0.0) + 4.0,
                },
                motor: Motor {
                    mode: MotorMode::Position,
                    target: 0.0,
                    max_force: 160.0 * wide,
                    stiffness: inertia * 220.0,
                    damping: inertia * 30.0,
                },
                ..ConstraintSpec::default()
            };
            scene.add_constraint(&id, constraint, library)?;
            let mut does = mover(joint(), stops(("closed", 0.0), ("open", open)), 90.0);
            if let Some(Does::Mover(mover)) = &mut does {
                (mover.pickup, mover.within) = (240.0, 2.5);
            }
            (id, does)
        }
        Kit::Gate { wide, high, run } => {
            let size = Vec3::new(wide, high - 2.0 * GAP, 0.14);
            let at = spot.point(0.0, high / 2.0, 0.0);
            let mass = 30.0 * wide * high / 4.0;
            let id = box_(scene, name, "#7B8794", size, at, Some(dynamic(mass)), false)?;
            let constraint = ConstraintSpec {
                name: DRIVE.into(),
                kind: ConstraintKind::Slider,
                axis: [1.0, 0.0, 0.0],
                limit: Limit {
                    enabled: true,
                    min: run.min(0.0) - 0.06,
                    max: run.max(0.0) + 0.06,
                },
                motor: Motor {
                    mode: MotorMode::Position,
                    target: 0.0,
                    max_force: 500.0,
                    stiffness: mass * 220.0,
                    damping: mass * 30.0,
                },
                ..ConstraintSpec::default()
            };
            scene.add_constraint(&id, constraint, library)?;
            (
                id,
                mover(joint(), stops(("closed", 0.0), ("open", run)), 1.6),
            )
        }
        Kit::Lift { wide, deep, rise } => {
            let size = Vec3::new(wide, 0.2, deep);
            // Its top is a step above the floor it stands on.
            let at = spot.point(0.0, 0.1, 0.0);
            let id = box_(scene, name, "#D1495B", size, at, Some(kinematic()), false)?;
            deck(scene, &id);
            for (what, up, side) in [("lower", 0.0, -1.0), ("upper", 0.2 + rise, 1.0)] {
                let at = spot.point(0.0, up, side * (deep / 2.0 + 0.6));
                others.push(marker(scene, root, &format!("{name} {what} stop"), at, &id));
            }
            let drive = Drive::Slide {
                axis: [0.0, 1.0, 0.0],
            };
            (id, mover(drive, stops(("down", 0.0), ("up", rise)), 1.6))
        }
        Kit::Platform { wide, deep, run } => {
            let size = Vec3::new(wide, 0.2, deep);
            let at = spot.point(0.0, -0.1, 0.0);
            let id = box_(scene, name, "#3D8D7A", size, at, Some(kinematic()), false)?;
            deck(scene, &id);
            for (what, at) in [("near", -deep / 2.0 - 0.6), ("far", run + deep / 2.0 + 0.6)] {
                let at = spot.point(0.0, 0.0, at);
                others.push(marker(scene, root, &format!("{name} {what} stop"), at, &id));
            }
            let drive = Drive::Slide {
                axis: [0.0, 0.0, 1.0],
            };
            (id, mover(drive, stops(("near", 0.0), ("far", run)), 1.8))
        }
        Kit::Turntable { long, wide, open } => {
            let size = Vec3::new(wide, 0.2, long);
            let at = spot.point(0.0, -0.1, 0.0);
            let id = box_(scene, name, "#C98B3C", size, at, Some(kinematic()), false)?;
            let drive = Drive::Turn {
                axis: [0.0, 1.0, 0.0],
            };
            let mut does = mover(drive, stops(("away", open), ("across", 0.0)), 35.0);
            if let Some(Does::Mover(mover)) = &mut does {
                (mover.pickup, mover.within) = (60.0, 0.5);
            }
            // It stands as it begins: turned away.
            if let Some(actor) = scene.actor_mut(&id) {
                actor.components.placement_mut().rotation = [0.0, turn + open, 0.0];
            }
            (id, does)
        }
        Kit::Lever => {
            let base = Vec3::new(0.35, 0.9, 0.25);
            let at = spot.point(0.0, base.y / 2.0, 0.0);
            let id = box_(scene, name, "#4A5568", base, at, None, false)?;
            let top = spot.point(0.0, base.y + 0.18, 0.0);
            let arm = box_(
                scene,
                &format!("{name} handle"),
                "#E2574C",
                Vec3::new(0.07, 0.4, 0.07),
                top,
                None,
                false,
            )?;
            others.push(arm);
            (id, Some(Does::Control(Control::default())))
        }
        Kit::Button => {
            let base = Vec3::new(0.4, 1.0, 0.4);
            let at = spot.point(0.0, base.y / 2.0, 0.0);
            let id = box_(scene, name, "#4A5568", base, at, None, false)?;
            let top = spot.point(0.0, base.y + 0.04, 0.0);
            let cap = Vec3::new(0.22, 0.08, 0.22);
            others.push(box_(
                scene,
                &format!("{name} cap"),
                "#F2C14E",
                cap,
                top,
                None,
                false,
            )?);
            let control = Control {
                press: Press::Pulse,
                ..Control::default()
            };
            (id, Some(Does::Control(control)))
        }
        Kit::Plate { wide } => {
            let mark = Vec3::new(wide, 0.04, wide);
            let id = box_(
                scene,
                name,
                "#5DA9E9",
                mark,
                spot.point(0.0, 0.02, 0.0),
                None,
                true,
            )?;
            // It feels what stands on it, up to the knees.
            let sense = Vec3::new(wide * 0.9, 0.4, wide * 0.9);
            let actor = scene.actor_mut(&id).ok_or("the plate went missing")?;
            for component in actor.components.iter_mut() {
                if let ActorComponent::Collider { collider } = component {
                    collider.geometry = crate::physics::spec::ColliderGeometry::Shape {
                        shape: crate::physics::spec::ColliderShape::Box { size: sense.into() },
                    };
                    collider.center = [0.0, 0.2, 0.0];
                }
            }
            (id, Some(Does::Plate(Plate::default())))
        }
        Kit::Crate => {
            let at = spot.point(0.0, CRATE / 2.0 + 0.02, 0.0);
            let id = box_(
                scene,
                name,
                "#B08447",
                Vec3::splat(CRATE),
                at,
                Some(dynamic(18.0)),
                false,
            )?;
            (id, None)
        }
        Kit::Lamp => {
            let at = spot.point(0.0, 0.15, 0.0);
            let id = box_(scene, name, "#5B6470", Vec3::splat(0.3), at, None, false)?;
            (id, Some(Does::Light(Light::default())))
        }
        Kit::Tank => {
            let size = Vec3::new(0.8, 1.2, 0.8);
            let at = spot.point(0.0, 0.6, 0.0);
            let id = box_(scene, name, "#6C5CE7", size, at, None, false)?;
            (id, Some(Does::Store(Store::default())))
        }
    };
    Ok(Made {
        actor,
        does,
        others,
    })
}

/// Lets people who find their own way ride on it.
fn deck(scene: &mut Scene, id: &str) {
    if let Some(actor) = scene.actor_mut(id) {
        actor.components.insert(ActorComponent::MovingDeck {
            moving_deck: MovingDeckSpec::default(),
        });
    }
}

/// An empty actor that marks where people get on and off.
fn marker(scene: &mut Scene, root: &str, name: &str, at: Vec3, deck: &str) -> String {
    let deck = scene.actor(deck).map_or(String::new(), |a| a.name.clone());
    let mut actor = place_marker(name, at, root);
    actor.components.insert(ActorComponent::DeckStop {
        deck_stop: DeckStopSpec {
            deck,
            closed: false,
        },
    });
    scene.add_actor(actor)
}

/// A flat mark on the floor that only says where something is.
pub fn place_marker(name: &str, at: Vec3, root: &str) -> Actor {
    let mut actor = Actor::new(name, block("#F2C14E", Vec3::new(0.5, 0.02, 0.5)));
    actor.components.placement_mut().position = (at + Vec3::Y * 0.011).into();
    if !root.is_empty() {
        actor.components.set_parent(root);
    }
    actor
}

/// The empty actor a machine hangs off.
pub fn root(name: &str, at: Vec3, machine: MachineSpec) -> Actor {
    let mut actor = Actor::new(name, block("#8E9AAF", Vec3::splat(0.2)));
    actor.components.placement_mut().position = at.into();
    actor.components.remove("Look");
    actor.components.insert(ActorComponent::Machine {
        machine: Box::new(machine),
    });
    actor
}

/// Adds the part that `made` is to a machine and answers its id.
pub fn join(machine: &mut MachineSpec, label: &str, made: &Made) -> Option<String> {
    let id = machine.fresh_id(label);
    let does = made.does.clone()?;
    machine.parts.push(Part::new(&id, label, &made.actor, does));
    Some(id)
}

/// What an actor that is already in the scene can be: a mover when it hangs
/// on a hinge or a slider or is moved by hand, a plate when it is a trigger,
/// and something to work otherwise.
pub fn adopt(actor: &Actor) -> Does {
    let drawn = actor
        .components
        .constraints()
        .enumerate()
        .find(|(_, c)| matches!(c.kind, ConstraintKind::Hinge | ConstraintKind::Slider));
    if let Some((i, spec)) = drawn {
        let hinge = spec.kind == ConstraintKind::Hinge;
        // From where it stands to the far end of what its limits let it.
        let far = match spec.limit.enabled {
            true if spec.limit.max.abs() >= spec.limit.min.abs() => spec.limit.max,
            true => spec.limit.min,
            false if hinge => 90.0,
            false => 1.0,
        };
        let drive = Drive::Joint {
            constraint: spec.handle(i),
        };
        let speed = if hinge { 90.0 } else { 1.5 };
        let mut does = mover(drive, stops(("closed", 0.0), ("open", far)), speed);
        if hinge && let Some(Does::Mover(mover)) = &mut does {
            (mover.pickup, mover.within) = (240.0, 2.5);
        }
        return does.expect("a mover is a part");
    }
    let body = actor.components.rigidbody().map(|r| r.body_type);
    if body == Some(BodyType::Kinematic) {
        let drive = Drive::Slide {
            axis: [0.0, 1.0, 0.0],
        };
        return mover(drive, stops(("down", 0.0), ("up", 2.0)), 1.5).expect("a mover is a part");
    }
    if actor.components.colliders().any(|c| c.trigger) {
        return Does::Plate(Plate::default());
    }
    Does::Control(Control::default())
}

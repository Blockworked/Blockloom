//! What can't be in a scene whose whole space curves.

use super::{ActorComponent, BodyKind, Found, Geometry, Project, Visual};
use crate::curved::kernel::volume::{Core, FAR};
use crate::curved::space::{look_of, placed, solid_of};
use crate::physics::{BodyType, PhysicsPlan};
use crate::project::Actor;

/// Components that mean the same in curved space.
const KNOWN: &[&str] = &[
    "Place",
    "Look",
    "Render",
    "Collider",
    "Script",
    "Custom",
    "Material",
    "Parent",
    "Prefab",
    "Light",
    "Camera",
    "SpaceMover",
    "SpaceProp",
];

/// Lights that are worked out for each point of the picture.
pub const MOST_LIGHTS: usize = 16;

/// Movers and props outside a space of their own.
pub(super) fn strays(found: &mut Found, actor: &Actor) {
    let parts = &actor.components;
    for (there, name) in [
        (parts.space_mover().is_some(), "SpaceMover"),
        (parts.space_prop().is_some(), "SpaceProp"),
    ] {
        if there {
            found.no(
                Some(actor),
                format!("a {name} needs a scene whose whole space curves: set What curves to Space in its Geometry, or remove it"),
            );
        }
    }
}

pub(super) fn limits(found: &mut Found, geometry: &Geometry) {
    let space = geometry.volume();
    let (edge, radius) = (f64::from(geometry.edge), space.radius());
    if space.sign() < 0.0 && edge > FAR * radius {
        found.no(
            None,
            format!(
                "Hyperbolic space can only be told apart up to {FAR} times its radius from the middle: set Edge to {:.1} or less, or make the radius larger",
                (FAR * radius * 10.0).floor() / 10.0
            ),
        );
    }
    if space.sign() > 0.0 && edge < space.half_turn() && edge > 0.9 * space.half_turn() {
        found.mind(
            None,
            format!(
                "The edge leaves only a small hole at the far end of the sphere: set it to {:.1} or more to open all of it",
                (space.half_turn() * 10.0).ceil() / 10.0
            ),
        );
    }
}

pub(super) fn scene(found: &mut Found, project: &Project, geometry: &Geometry) {
    let scene = found.scene;
    let world = &scene.world;
    let space = geometry.volume();
    if world.fog.volumetric.enabled {
        found.mind(
            None,
            "Volumetric fog isn't drawn in curved space: the height fog's density dims things with distance instead",
        );
    }
    for (on, what) in [
        (!world.cloud_layers.is_empty(), "Cloud layers"),
        (world.lighting.ao_enabled, "Ambient occlusion"),
        (world.post.depth_of_field.enabled, "Depth of field"),
    ] {
        if on {
            found.mind(
                None,
                format!("{what} can't tell how far things are in curved space: turn it off"),
            );
        }
    }
    let cameras = scene
        .actors
        .iter()
        .filter(|a| a.components.contains("Camera"));
    for actor in cameras.filter(|a| a.components.space_mover().is_none()) {
        found.no(
            Some(actor),
            "the camera goes with a SpaceMover in curved space: remove its Camera and turn on Camera on the mover",
        );
    }
    let held: Vec<&Actor> = (scene.actors.iter())
        .filter(|a| a.components.space_mover().is_some_and(|m| m.camera))
        .collect();
    for actor in held.iter().skip(1) {
        found.no(
            Some(actor),
            format!(
                "{} holds the camera already: turn off Camera on one of them",
                held[0].name
            ),
        );
    }
    let lights = scene
        .actors
        .iter()
        .filter(|a| a.components.light().is_some());
    if lights.count() > MOST_LIGHTS {
        found.mind(
            None,
            format!("Only the {MOST_LIGHTS} lights that reach the camera most are drawn in curved space: use fewer"),
        );
    }
    for actor in &scene.actors {
        parts(found, actor);
        let pose = placed(&space, &actor.placement());
        let out = space.log(pose.at()).distance;
        if out > f64::from(geometry.edge) + 1e-3 {
            found.no(
                Some(actor),
                format!("it is {out:.1} m from the middle, past the edge at {} m: move it in or widen the edge", geometry.edge),
            );
        }
        if let Some(look) = look_of(actor.visual(), actor.placement().scale3())
            && let Some(why) = trouble(&space, &look)
        {
            found.no(Some(actor), format!("its look {why}: make it smaller"));
        }
    }
    let plan = PhysicsPlan::build(&scene.actors, world.mode, &project.physics);
    for planned in &plan.colliders {
        let Some(actor) = scene.actor(&planned.actor) else {
            continue;
        };
        match solid_of(&space, &planned.shape, planned.position, planned.rotation) {
            Err(why) => found.no(
                Some(actor),
                format!("\"{}\" can't be solid in curved space: {why}", planned.name),
            ),
            Ok((shape, _)) => {
                if let Some(why) = trouble(&space, &shape) {
                    found.no(
                        Some(actor),
                        format!("\"{}\" {why}: make it smaller", planned.name),
                    );
                }
            }
        }
    }
}

fn trouble(
    space: &crate::curved::kernel::volume::Volume,
    shape: &crate::curved::kernel::volume::Shape,
) -> Option<&'static str> {
    match shape.core {
        Core::Block(half) => space.trouble(half),
        _ if shape.reach(space) > 1.5 * space.radius() && space.sign() != 0.0 => {
            Some("is bigger than one and a half times the radius")
        }
        _ => None,
    }
}

fn parts(found: &mut Found, actor: &Actor) {
    for component in actor.components.iter() {
        let name = component.name();
        let why = match component {
            ActorComponent::Body { physics }
                if physics.body == BodyKind::None && !physics.trigger =>
            {
                continue;
            }
            ActorComponent::Body { .. } => {
                "the older Body component doesn't know curved space: give it a Collider instead"
                    .to_string()
            }
            ActorComponent::Rigidbody { rigidbody } if rigidbody.body_type != BodyType::Dynamic => {
                continue;
            }
            ActorComponent::Rigidbody { .. } => {
                "a Rigidbody tumbles by flat rules: replace it with a SpaceProp".to_string()
            }
            ActorComponent::CharacterController { .. }
            | ActorComponent::CharacterMotor { .. }
            | ActorComponent::PlayerCamera { .. } => {
                format!("{name} walks on level ground only: replace it with a SpaceMover")
            }
            ActorComponent::Needle { .. } => {
                "a Needle turns about up only: replace it with a SpaceProp".to_string()
            }
            _ if KNOWN.contains(&name) => continue,
            _ => format!(
                "{name} works in flat space only: remove it or set the scene's Geometry to Off"
            ),
        };
        found.no(Some(actor), why);
    }
    let c = &actor.components;
    let solids = c.colliders().filter(|c| !c.trigger).count();
    if c.space_mover().is_some() {
        if c.space_prop().is_some() {
            found.no(
                Some(actor),
                "it can't be a SpaceMover and a SpaceProp: remove one",
            );
        }
        if solids > 0 {
            found.no(
                Some(actor),
                "a SpaceMover has a size of its own: remove its Collider",
            );
        }
        if actor.parent().is_some_and(|p| !p.is_empty()) {
            found.no(
                Some(actor),
                "a SpaceMover goes by itself: detach it from its parent",
            );
        }
    }
    if c.space_prop().is_some() {
        if solids != 1 {
            found.no(
                Some(actor),
                "a SpaceProp needs exactly one Collider that isn't a trigger, for what it bumps with",
            );
        }
        if actor.parent().is_some_and(|p| !p.is_empty()) {
            found.no(
                Some(actor),
                "a SpaceProp goes by itself: detach it from its parent",
            );
        }
    }
    match actor.visual() {
        Some(
            Visual::Cuboid { .. }
            | Visual::Plane { .. }
            | Visual::Model { .. }
            | Visual::Capsule { .. }
            | Visual::Sphere { .. },
        )
        | None => {}
        Some(_) => found.no(
            Some(actor),
            "only boxes, planes, balls, capsules and models can be drawn in curved space: change its look",
        ),
    }
}

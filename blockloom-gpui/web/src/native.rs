//! Adapt the Body blocks and sensors to actors with separate physics components.
use super::{Actor, ActorComponent, BodyKind, Effect};
use blockloom_core::{
    physics::{BodyType, ColliderSpec, MassSource},
    scene::Physics,
};

pub(super) fn properties(actor: &Actor) -> Physics {
    let Some(shape) = actor.components.colliders().next() else {
        return actor.physics();
    };
    let mut props = Physics {
        body: BodyKind::Static,
        trigger: shape.trigger,
        one_way: shape.one_way,
        collision_layer: shape.layer,
        collision_mask: shape.legacy_mask.unwrap_or(255) as u8,
        ..Default::default()
    };
    if let Some(spec) = actor.components.rigidbody() {
        props.body = match spec.body_type {
            _ if !spec.simulated => BodyKind::None,
            BodyType::Static => BodyKind::Static,
            BodyType::Dynamic => BodyKind::Dynamic,
            BodyType::Kinematic => BodyKind::Kinematic,
        };
        props.gravity_scale = if spec.use_gravity {
            spec.gravity_scale
        } else {
            0.
        };
        match spec.mass {
            MassSource::Explicit { mass } => props.mass = Some(mass),
            MassSource::Density { density } => props.density = density,
        }
    }
    props
}

// The low word is the actor index for both legacy and planned colliders.
pub(super) fn shape(actor: &Actor, data: u128) -> Option<&ColliderSpec> {
    let slot = ((data >> 64) as usize).checked_sub(1)?;
    actor.components.colliders().nth(slot)
}

pub(super) fn apply(actor: &mut Actor, effect: &Effect) -> bool {
    use Effect::*;
    if !matches!(
        effect,
        SetMass { .. }
            | SetDensity { .. }
            | SetCollisionLayer { .. }
            | SetCollisionMask { .. }
            | SetTrigger { .. }
            | SetBody { .. }
    ) || actor.components.colliders().next().is_none()
    {
        return false;
    }
    for part in actor.components.iter_mut() {
        match part {
            ActorComponent::Collider { collider: c } => match *effect {
                SetCollisionLayer { layer, .. } => c.layer = layer.clamp(1, 8),
                SetCollisionMask { mask, .. } => c.legacy_mask = Some(mask.into()),
                SetTrigger { trigger, .. } => c.trigger = trigger,
                _ => {}
            },
            ActorComponent::Rigidbody { rigidbody: b } => match *effect {
                SetMass { mass, .. } => {
                    b.mass = MassSource::Explicit {
                        mass: mass.clamp(0.001, 1e6),
                    }
                }
                SetDensity { density, .. } => {
                    b.mass = MassSource::Density {
                        density: density.clamp(0.001, 1e6),
                    }
                }
                SetBody { body, .. } => {
                    b.simulated = body != BodyKind::None;
                    b.body_type = match body {
                        BodyKind::Dynamic => BodyType::Dynamic,
                        BodyKind::Kinematic => BodyType::Kinematic,
                        _ => BodyType::Static,
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    true
}

#[derive(Default)]
pub(crate) struct Hooks {
    pub(crate) surfaces: std::collections::HashMap<u128, blockloom_core::physics::PhysicsMaterial>,
}

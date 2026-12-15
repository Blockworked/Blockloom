//! Install desktop primitive plans, keeping each collider's independent identity.
use super::super::{MODE, locked, orientation, primitive, rapier::prelude::*, vector};
use super::{Actor, BodyKind};
use blockloom_core::physics::{
    CollisionDetection, CombineMode, ExtraMass, PhysicsPlan, PhysicsSettings, PlannedMaterial,
};

fn combine(mode: CombineMode) -> CoefficientCombineRule {
    match mode {
        CombineMode::Average => CoefficientCombineRule::Average,
        CombineMode::Minimum => CoefficientCombineRule::Min,
        CombineMode::Multiply => CoefficientCombineRule::Multiply,
        CombineMode::Maximum => CoefficientCombineRule::Max,
    }
}

pub(super) fn install(
    world: &mut PhysicsWorld,
    hooks: &mut super::native::Hooks,
    i: usize,
    actor: &Actor,
    kind: BodyKind,
    settings: &PhysicsSettings,
) -> Option<RigidBodyHandle> {
    // Web actors have no transform hierarchy. Replan only the actor being resized.
    let plan = PhysicsPlan::build(std::slice::from_ref(actor), MODE, settings);
    let mut body = match kind {
        BodyKind::Dynamic => RigidBodyBuilder::dynamic(),
        BodyKind::Kinematic => RigidBodyBuilder::kinematic_position_based(),
        _ => RigidBodyBuilder::fixed(),
    };
    if let Some(planned) = plan.bodies.first() {
        let spec = &planned.spec;
        body = body
            .linear_damping(spec.linear_damping)
            .angular_damping(spec.angular_damping)
            .locked_axes(locked(spec.constraints))
            .additional_solver_iterations(spec.solver_iterations.unwrap_or(0).min(16) as usize)
            .can_sleep(spec.sleep_threshold > 0.);
        body = match spec.collision_detection {
            CollisionDetection::ContinuousDynamic => body.ccd_enabled(true),
            CollisionDetection::ContinuousSpeculative => {
                body.soft_ccd_prediction(0.5 * MODE.units_per_metre())
            }
            _ => body,
        };
        if let Some(ExtraMass::Mass(mass)) = planned.extra_mass {
            body = body.additional_mass(mass);
        }
    }
    let mut shapes = Vec::with_capacity(plan.colliders.len());
    for (slot, c) in plan.colliders.iter().enumerate() {
        if !c.enabled {
            continue;
        }
        let data = i as u128 | (((slot + 1) as u128) << 64);
        let mut shape = primitive(&c.shape)?
            .position(Pose::from_parts(
                vector(c.position),
                orientation(c.rotation),
            ))
            .user_data(data)
            .density(c.density)
            .sensor(c.trigger)
            .collision_groups(InteractionGroups::new(
                Group::from_bits_retain(c.memberships),
                Group::from_bits_retain(c.accepts),
                Default::default(),
            ));
        if c.trigger {
            shape = shape.active_collision_types(
                ActiveCollisionTypes::all() - ActiveCollisionTypes::FIXED_FIXED,
            );
        }
        if let PlannedMaterial::Three(m) = c.material {
            hooks.surfaces.insert(data, m);
            if m.static_friction != m.dynamic_friction {
                shape = shape.active_hooks(ActiveHooks::MODIFY_SOLVER_CONTACTS);
            }
        }
        if c.one_way && !MODE.is_3d() {
            shape = shape.active_hooks(ActiveHooks::MODIFY_SOLVER_CONTACTS);
        }
        shapes.push(match c.material {
            PlannedMaterial::Three(m) => shape
                .friction(m.static_friction)
                .restitution(m.bounciness)
                .friction_combine_rule(combine(m.friction_combine))
                .restitution_combine_rule(combine(m.bounce_combine)),
            PlannedMaterial::Two(m) => shape
                .friction(m.friction)
                .restitution(m.bounciness)
                .friction_combine_rule(CoefficientCombineRule::GeometricMean)
                .restitution_combine_rule(CoefficientCombineRule::Max),
        });
    }
    if shapes.is_empty() {
        return None;
    }
    let handle = world.insert_body(body);
    for shape in shapes {
        world.insert_collider(shape, Some(handle));
    }
    Some(handle)
}

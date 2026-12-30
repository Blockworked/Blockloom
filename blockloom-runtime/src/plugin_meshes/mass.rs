//! One explicit set of material moments per dynamic collider.

use super::*;
use blockloom_plugin_api::mesh::MeshMass;

#[derive(Component)]
pub(crate) struct MaterialLoad(pub MeshMass);

fn properties(mass: &MeshMass) -> rp::ColliderMassProperties {
    let [xx, yy, zz, xy, xz, yz] = mass.inertia;
    let matrix = Mat3::from_cols_array(&[xx, xy, xz, xy, yy, yz, xz, yz, zz]);
    let raw = bevy_rapier3d::rapier::dynamics::MassProperties::with_inertia_matrix(
        mass.center.into(),
        mass.mass,
        matrix,
    );
    // Keep the accepted value through the principal-axis conversion.
    rp::ColliderMassProperties::MassProperties(rp::MassProperties {
        mass: mass.mass,
        ..rp::MassProperties::from_rapier(raw)
    })
}

pub(super) fn apply(
    commands: &mut Commands,
    state: &PluginMeshes,
    plugin: String,
    mass: MeshMass,
    fresh: Option<Entity>,
) {
    let Some(member) = state.members.get(&(plugin, mass.name.clone())) else {
        return;
    };
    if member.authority != MemberAuthority::Dynamic
        || member.incarnation != mass.incarnation
        || member.shape_revision != mass.shape_revision
        || (mass.after_tick == 0 && fresh != Some(member.entity))
        || (mass.after_tick != 0 && mass.after_tick != state.tick)
    {
        return;
    }
    commands
        .entity(member.entity)
        .queue(move |mut entity: EntityWorldMut| {
            // Room edits can reach the level between submission and the next solve.
            #[cfg(feature = "plugins")]
            if entity
                .world()
                .get_resource::<crate::tiles::Level>()
                .is_some_and(|level| level.rooms.values().any(crate::mesh_installation::linked))
            {
                return;
            }
            if mass.after_tick != 0
                && !entity.get::<MaterialLoad>().is_some_and(|load| {
                    load.0.incarnation == mass.incarnation
                        && load.0.shape_revision == mass.shape_revision
                        && load.0.material_revision + 1 == mass.material_revision
                })
            {
                return;
            }
            let velocity = rp::Velocity {
                linear: mass.velocity.into(),
                angular: mass.angular_velocity.into(),
            };
            // Rapier can recycle contact anchors across mass-only changes. A
            // shifted COM needs each anchor localized again before this solve.
            if mass.after_tick != 0
                && let Some(mut shape) = entity.get_mut::<rp::Collider>()
            {
                shape.set_changed();
            }
            entity.insert((properties(&mass), velocity, MaterialLoad(mass)));
            if let Some(mut sleep) = entity.get_mut::<rp::Sleeping>() {
                sleep.sleeping = false;
            } else {
                entity.insert(rp::Sleeping::default());
            }
        });
}

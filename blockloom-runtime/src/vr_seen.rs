//! The heads and hands of players in other headsets, as everybody else sees
//! them. A game dresses them with actors (`VrWorn`); until it does, they are
//! a plain visor and two plain controllers, so nobody is invisible.

use crate::engine::Engine;
use crate::grab::worn::worn;
use crate::vr_player::{OwnSeat, Seen};
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use blockloom_core::grab::VrPart;

/// Everybody in a headset, as the simulation last said.
#[derive(Resource, Default, Debug, PartialEq)]
pub struct Everybody(pub Vec<Seen>);

/// A plain part of the player in a seat.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
struct Shown {
    seat: u8,
    part: VrPart,
}

/// What a hand or a head looks like with nothing of the game's on it.
pub struct Plain {
    grip: Handle<Mesh>,
    knob: Handle<Mesh>,
    shell: Handle<Mesh>,
    glass: Handle<Mesh>,
    dark: Handle<StandardMaterial>,
    light: Handle<StandardMaterial>,
}

impl FromWorld for Plain {
    fn from_world(world: &mut World) -> Self {
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let grip = meshes.add(Capsule3d::new(0.016, 0.08));
        let knob = meshes.add(Sphere::new(0.024));
        let shell = meshes.add(Capsule3d::new(0.095, 0.05));
        let glass = meshes.add(Cuboid::new(0.17, 0.085, 0.06));
        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        let mut paint = |color| {
            materials.add(StandardMaterial {
                base_color: color,
                perceptual_roughness: 0.6,
                ..default()
            })
        };
        Self {
            grip,
            knob,
            shell,
            glass,
            dark: paint(Color::srgb(0.13, 0.14, 0.16)),
            light: paint(Color::srgb(0.78, 0.8, 0.84)),
        }
    }
}

impl Plain {
    /// A controller's grip: its -Z runs up through the closed hand.
    pub fn hand(&self, parent: &mut ChildSpawnerCommands, tag: impl Bundle + Clone) {
        let upright = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let pieces = [
            (&self.grip, Transform::from_rotation(upright)),
            (&self.knob, Transform::from_xyz(0.0, 0.0, -0.05)),
        ];
        for (mesh, at) in pieces {
            parent.spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(self.dark.clone()),
                at,
                NotShadowCaster,
                tag.clone(),
            ));
        }
    }

    /// A head in a headset, from between its eyes.
    fn head(&self, parent: &mut ChildSpawnerCommands) {
        let behind = Transform::from_xyz(0.0, 0.0, 0.09);
        let before = Transform::from_xyz(0.0, 0.0, -0.03);
        for (mesh, paint, at) in [
            (&self.shell, &self.light, behind),
            (&self.glass, &self.dark, before),
        ] {
            parent.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(paint.clone()), at));
        }
    }
}

pub fn register(app: &mut App) {
    app.init_resource::<Everybody>()
        .init_resource::<OwnSeat>()
        // A world with a server hears it with its ticks.
        .add_systems(
            FixedPostUpdate,
            (|mut everybody: ResMut<Everybody>| {
                everybody.set_if_neq(Everybody(crate::vr_player::everybody()));
            })
            .run_if(crate::simulation::is_authority),
        )
        .add_systems(Update, show.run_if(crate::is_3d));
}

/// How fast a part closes on where it should be, a second: smooth between
/// the simulation's ticks, and a tick or so behind them.
const EASE: f32 = 40.0;
/// Further off than this it is somewhere else now, and doesn't sweep there.
const LEAP: f32 = 1.0;

/// Where a part is drawn next, on its way from `from`.
fn towards(from: Transform, to: Transform, dt: f32) -> Transform {
    if from.translation.distance(to.translation) > LEAP {
        return to;
    }
    let t = 1.0 - (-EASE * dt).exp();
    Transform {
        translation: from.translation.lerp(to.translation, t),
        rotation: from.rotation.slerp(to.rotation, t),
        ..to
    }
}

fn show(
    mut commands: Commands,
    engine: NonSend<Engine>,
    everybody: Res<Everybody>,
    own: Res<OwnSeat>,
    time: Res<Time>,
    plain: Option<Res<PlainLook>>,
    mut parts: Query<(Entity, &Shown, &mut Transform, &mut Visibility)>,
) {
    let mut wanted: Vec<(Shown, Transform)> = Vec::new();
    if engine.running {
        for seen in everybody.0.iter().filter(|seen| seen.seat != own.0) {
            let dressed = |part| {
                worn(&engine).any(|worn| (worn.spec.player, worn.spec.part) == (seen.seat, part))
            };
            for (part, at) in VrPart::ALL.into_iter().zip(&seen.parts) {
                if let Some(at) = at.filter(|_| !dressed(part)) {
                    let seat = seen.seat;
                    wanted.push((Shown { seat, part }, place(&at)));
                }
            }
        }
    }
    if wanted.is_empty() && parts.is_empty() {
        return;
    }
    let Some(plain) = plain else {
        commands.init_resource::<PlainLook>();
        return;
    };
    for (entity, shown, mut at, mut visibility) in &mut parts {
        let found = wanted.iter().position(|(who, _)| who == shown);
        let Some(found) = found else {
            commands.entity(entity).despawn();
            continue;
        };
        let (_, to) = wanted.swap_remove(found);
        *at = towards(*at, to, time.delta_secs());
        visibility.set_if_neq(Visibility::Inherited);
    }
    for (shown, at) in wanted {
        let mut entity = commands.spawn((shown, at, Visibility::Inherited));
        entity.with_children(|parent| match shown.part {
            VrPart::Head => plain.0.head(parent),
            _ => plain.0.hand(parent, ()),
        });
    }
}

/// Made the first time somebody needs it.
#[derive(Resource)]
struct PlainLook(Plain);

impl FromWorld for PlainLook {
    fn from_world(world: &mut World) -> Self {
        Self(Plain::from_world(world))
    }
}

fn place([x, y, z, a, b, c, d]: &[f32; 7]) -> Transform {
    Transform::from_xyz(*x, *y, *z).with_rotation(Quat::from_xyzw(*a, *b, *c, *d).normalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_eases_over_a_step_and_jumps_a_teleport() {
        let from = Transform::from_xyz(0.0, 1.0, 0.0);
        let near = Transform::from_xyz(0.1, 1.0, 0.0);
        let step = towards(from, near, 1.0 / 60.0);
        assert!(step.translation.x > 0.03 && step.translation.x < 0.1);
        let far = Transform::from_xyz(5.0, 1.0, 0.0);
        assert_eq!(towards(from, far, 1.0 / 60.0), far);
    }
}

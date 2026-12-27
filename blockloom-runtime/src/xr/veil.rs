//! What is drawn over a headset player's view, and the curve a teleport is
//! aimed along.

use super::PlayerSpace;
use super::stand::Standing;
use crate::cinematic::CinePlayer;
use crate::engine::Engine;
use crate::panels::ON_TOP;
use crate::screenfx::ScreenFxState;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, CompareFunction, RenderPipelineDescriptor, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;
use bevy::transform::TransformSystems;

pub fn register(app: &mut App) {
    bevy::asset::embedded_asset!(app, "../shaders/xr_veil.wesl");
    app.add_plugins(MaterialPlugin::<VeilMaterial>::default())
        .add_systems(Startup, spawn)
        .add_systems(
            PostUpdate,
            (draw_veil, draw_arc)
                .after(super::Stood)
                .before(TransformSystems::Propagate),
        );
}

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug, PartialEq)]
struct VeilMaterial {
    /// rgb linear, a how much of the view it hides.
    #[uniform(0)]
    color: Vec4,
    /// xyz the way the head faces, w how much of the view the ring takes.
    #[uniform(1)]
    ring: Vec4,
}

impl Material for VeilMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(
            bevy::asset::AssetPath::from_path_buf(bevy::asset::embedded_path!(
                "../shaders/xr_veil.wesl"
            ))
            .with_source("embedded"),
        )
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    /// Over the world, under the panels.
    fn depth_bias(&self) -> f32 {
        ON_TOP * 0.5
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Seen from inside, and over what is nearer too: hands, a wall.
        descriptor.primitive.cull_mode = None;
        if let Some(depth) = &mut descriptor.depth_stencil {
            depth.depth_compare = Some(CompareFunction::Always);
            depth.depth_write_enabled = Some(false);
        }
        Ok(())
    }
}

#[derive(Component)]
struct Veil;

/// One dot of the teleport curve, from the hand on.
#[derive(Component)]
struct Dot(usize);

/// The ring where it lands.
#[derive(Component)]
struct Ring;

const DOTS: usize = 24;

#[derive(Resource)]
struct ArcLooks {
    lands: Handle<StandardMaterial>,
    lost: Handle<StandardMaterial>,
}

fn spawn(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut veils: ResMut<Assets<VeilMaterial>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        Veil,
        Mesh3d(meshes.add(Sphere::new(1.0).mesh().ico(2).expect("a small sphere"))),
        MeshMaterial3d(veils.add(VeilMaterial {
            color: Vec4::ZERO,
            ring: Vec4::ZERO,
        })),
        Visibility::Hidden,
        NoFrustumCulling,
        NotShadowCaster,
        NotShadowReceiver,
    ));
    let mut look = |color: Color| {
        materials.add(StandardMaterial {
            base_color: color,
            unlit: true,
            fog_enabled: false,
            ..default()
        })
    };
    let looks = ArcLooks {
        lands: look(Color::srgb(0.35, 0.8, 1.0)),
        lost: look(Color::srgb(0.9, 0.3, 0.25)),
    };
    let dot = meshes.add(Sphere::new(0.012));
    for index in 0..DOTS {
        commands.spawn((
            Dot(index),
            Mesh3d(dot.clone()),
            MeshMaterial3d(looks.lands.clone()),
            Visibility::Hidden,
            NotShadowCaster,
        ));
    }
    commands.spawn((
        Ring,
        Mesh3d(meshes.add(Torus::new(0.26, 0.3))),
        MeshMaterial3d(looks.lands.clone()),
        Visibility::Hidden,
        NotShadowCaster,
    ));
    commands.insert_resource(looks);
}

/// Colours laid over each other, the last on top: rgb linear, and how much
/// they hide together.
fn over(washes: impl IntoIterator<Item = Color>) -> Vec4 {
    let mut sum = Vec4::ZERO;
    for wash in washes {
        let [r, g, b, a] = wash.to_linear().to_f32_array();
        sum = Vec4::new(r * a, g * a, b * a, a) + sum * (1.0 - a);
    }
    (sum.xyz() / sum.w.max(1e-6)).extend(sum.w)
}

/// Everything that covers the view: the game's own cover and flash, a
/// cutscene's fade, a scene transition, and the player's head in a wall.
#[allow(clippy::too_many_arguments)]
fn draw_veil(
    engine: NonSend<Engine>,
    fx: Res<ScreenFxState>,
    cinema: Option<Res<CinePlayer>>,
    standing: Res<Standing>,
    player: Option<Res<PlayerSpace>>,
    mut veils: Query<
        (
            &mut Transform,
            &mut Visibility,
            &MeshMaterial3d<VeilMaterial>,
        ),
        With<Veil>,
    >,
    mut materials: ResMut<Assets<VeilMaterial>>,
) {
    let Ok((mut at, mut visibility, material)) = veils.single_mut() else {
        return;
    };
    let (cover, edge) = match standing.actor {
        Some(_) => (standing.cover, standing.edge),
        None => (0.0, 0.0),
    };
    let black = |cover: f32| Color::BLACK.with_alpha(cover);
    let color = over(
        fx.0.washes()
            .into_iter()
            .chain(cinema.and_then(|cinema| cinema.wash()))
            .chain([black(engine.veil.cover()), black(cover)]),
    );
    let shown = player.is_some() && (color.w > 0.002 || edge > 0.002);
    visibility.set_if_neq(if shown {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    });
    let Some(player) = player.filter(|_| shown) else {
        return;
    };
    let head = player.root * player.head;
    at.set_if_neq(Transform::from_translation(head.translation));
    let next = VeilMaterial {
        color,
        ring: head.forward().extend(edge),
    };
    if materials.get(&material.0) != Some(&next)
        && let Some(mut material) = materials.get_mut(&material.0)
    {
        *material = next;
    }
}

/// Where along `points` a fraction of the whole length is.
fn along(points: &[Vec3], fraction: f32) -> Option<Vec3> {
    let total: f32 = points.windows(2).map(|p| p[0].distance(p[1])).sum();
    let mut left = total * fraction;
    for pair in points.windows(2) {
        let length = pair[0].distance(pair[1]);
        if left <= length && length > 0.0 {
            return Some(pair[0].lerp(pair[1], left / length));
        }
        left -= length;
    }
    points.last().copied()
}

type Drawn<'a> = (
    &'a mut Transform,
    &'a mut Visibility,
    &'a mut MeshMaterial3d<StandardMaterial>,
);

fn draw_arc(
    standing: Res<Standing>,
    looks: Option<Res<ArcLooks>>,
    mut dots: Query<(&Dot, Drawn), Without<Ring>>,
    mut rings: Query<Drawn, With<Ring>>,
) {
    let Some(looks) = looks else {
        return;
    };
    let points: Vec<Vec3> = standing.arc.as_ref().map_or_else(Vec::new, |arc| {
        arc.points
            .iter()
            .map(|p| crate::grab::from_core(*p))
            .collect()
    });
    let landing = standing.arc.as_ref().and_then(|arc| arc.landing);
    let look = if landing.is_some() {
        &looks.lands
    } else {
        &looks.lost
    };
    let show = |(mut at, mut visibility, mut material): (
        Mut<Transform>,
        Mut<Visibility>,
        Mut<MeshMaterial3d<StandardMaterial>>,
    ),
                spot: Option<Vec3>| {
        visibility.set_if_neq(if spot.is_some() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        if let Some(spot) = spot {
            at.set_if_neq(Transform::from_translation(spot));
            if material.0 != *look {
                material.0 = look.clone();
            }
        }
    };
    for (dot, drawn) in &mut dots {
        let spot = (points.len() > 1)
            .then(|| along(&points, (dot.0 + 1) as f32 / (DOTS + 1) as f32))
            .flatten();
        show(drawn, spot);
    }
    for drawn in &mut rings {
        show(
            drawn,
            landing.map(|spot| crate::grab::from_core(spot) + Vec3::Y * 0.02),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn washes_lie_over_each_other() {
        let half = |color: Color| color.with_alpha(0.5);
        assert_eq!(over([]).w, 0.0);
        assert_eq!(over([Color::BLACK, Color::WHITE]), Vec4::ONE);
        let both = over([half(Color::BLACK), half(Color::WHITE)]);
        assert!((both.w - 0.75).abs() < 1e-6);
        // Half white over a quarter black.
        assert!((both.x - 2.0 / 3.0).abs() < 1e-6, "{both}");
    }

    #[test]
    fn dots_sit_evenly_along_the_curve() {
        let points = [Vec3::ZERO, Vec3::X, Vec3::new(1.0, 3.0, 0.0)];
        assert_eq!(along(&points, 0.125), Some(Vec3::new(0.5, 0.0, 0.0)));
        assert_eq!(along(&points, 0.5), Some(Vec3::new(1.0, 1.0, 0.0)));
        assert_eq!(along(&points, 1.0), Some(Vec3::new(1.0, 3.0, 0.0)));
        assert_eq!(along(&[], 0.5), None);
    }
}

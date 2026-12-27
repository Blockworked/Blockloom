//! One pass over the meshes for both eyes, where the GPU can draw two layers at
//! once. Everything a game's shaders draw stays the same, and so does the
//! picture. Without that, each eye goes over the meshes by itself.
//!
//! The drawing is in our patched Bevy (`patches/bevy-render`). Here is when the
//! eyes can share it, and what the two of them see together.

use bevy::camera::primitives::Frustum;
use bevy::camera::visibility::VisibilitySystems;
use bevy::core_pipeline::prepass::{DeferredPrepass, MotionVectorPrepass, NormalPrepass};
use bevy::math::{Isometry3d, Vec3A};
use bevy::prelude::*;
use bevy::render::occlusion_culling::OcclusionCulling;
use bevy::render::render_resource::WgpuFeatures;
use bevy::render::renderer::RenderDevice;
use bevy::render::view::{Eye, StereoEye};
use bevy::shape::{HalfSpace, ViewFrustum};
use bevy_mod_xr::camera::XrCamera;

use super::BothSee;

pub fn register(app: &mut App) {
    // For comparing the two.
    let apart =
        cfg!(target_os = "android") || std::env::var_os("BLOCKLOOM_XR_TWO_PASSES").is_some();
    register_views(app, apart);
}

pub(super) fn register_views(app: &mut App, apart: bool) {
    app.add_systems(
        PostUpdate,
        (pair.run_if(move || !apart), see_both)
            .chain()
            .after(VisibilitySystems::UpdateFrusta)
            .before(VisibilitySystems::CheckVisibility),
    );
}

/// What a pass for both eyes has no place for. None of it is on in VR.
type Alone = Or<(
    With<NormalPrepass>,
    With<MotionVectorPrepass>,
    With<DeferredPrepass>,
    With<OcclusionCulling>,
)>;

/// Has the left eye draw the meshes of both while it can.
fn pair(
    mut commands: Commands,
    device: Option<Res<RenderDevice>>,
    mut eyes: Query<(Entity, &XrCamera, &mut Camera, &Msaa, Option<&StereoEye>)>,
    alone: Query<(), (With<XrCamera>, Alone)>,
) {
    let eye = |index| eyes.iter().find(|(_, eye, ..)| eye.0 == index);
    let (Some(left), Some(right)) = (eye(0), eye(1)) else {
        return;
    };
    let size = left.2.physical_target_size();
    let together = device.is_some_and(|device| draws_two(device.features(), *left.3))
        && left.2.is_active
        && right.2.is_active
        && size.is_some()
        && size == right.2.physical_target_size()
        && left.3 == right.3
        && alone.is_empty();
    let (left, right) = (left.0, right.0);
    for (entity, eye, mut camera, _, paired) in &mut eyes {
        // The right eye's pictures build on what the left has drawn.
        let order = eye.0 as isize;
        if camera.order != order {
            camera.order = order;
        }
        let as_pair = together.then_some(match eye.0 {
            0 => StereoEye {
                eye: Eye::Left,
                other: right,
            },
            _ => StereoEye {
                eye: Eye::Right,
                other: left,
            },
        });
        if paired == as_pair.as_ref() {
            continue;
        }
        match as_pair {
            Some(pair) => commands.entity(entity).insert(pair),
            None => commands.entity(entity).remove::<StereoEye>(),
        };
    }
}

/// Whether the GPU can draw both eyes at once with this much antialiasing.
fn draws_two(features: WgpuFeatures, msaa: Msaa) -> bool {
    let layers = msaa == Msaa::Off || features.contains(WgpuFeatures::MULTISAMPLE_ARRAY);
    features.contains(WgpuFeatures::MULTIVIEW) && layers
}

/// Works out what both see. While the left eye draws for both, that is what it
/// keeps meshes by.
fn see_both(
    mut commands: Commands,
    mut eyes: Query<(
        Entity,
        &XrCamera,
        &GlobalTransform,
        &Projection,
        &mut Frustum,
        Has<StereoEye>,
        Option<&mut BothSee>,
    )>,
) {
    let of = |index| {
        eyes.iter().find(|(_, eye, ..)| eye.0 == index).map(
            |(_, _, at, projection, frustum, ..)| Sight {
                at: at.to_isometry(),
                // Where the corners of its picture are, a metre away.
                corners: projection
                    .get_frustum_corners(-1.0, -1.0)
                    .first_chunk()
                    .copied()
                    .unwrap_or_default(),
                far: frustum.half_spaces[ViewFrustum::FAR_PLANE_IDX],
            },
        )
    };
    let (Some(left), Some(right)) = (of(0), of(1)) else {
        return;
    };
    let both = BothSee {
        view: seen_by(&left, &right),
        parallel: left.at.rotation.angle_between(right.at.rotation) < 1e-3,
    };
    for (entity, eye, _, _, mut frustum, paired, see) in &mut eyes {
        if eye.0 != 0 {
            continue;
        }
        if paired {
            frustum.0 = both.view;
        }
        match see {
            Some(mut see) => *see = both,
            None => {
                commands.entity(entity).insert(both);
            }
        }
    }
}

struct Sight {
    at: Isometry3d,
    corners: [Vec3A; 4],
    far: HalfSpace,
}

/// The smallest frustum around both, facing halfway between them.
fn seen_by(left: &Sight, right: &Sight) -> ViewFrustum {
    let facing = left.at.rotation.slerp(right.at.rotation, 0.5);
    let to_facing = facing.inverse();
    let middle = left.at.translation.midpoint(right.at.translation);
    let eyes = [left, right].map(|eye| {
        (
            to_facing * (eye.at.translation - middle),
            eye.corners
                .map(|corner| to_facing * (eye.at.rotation * corner)),
        )
    });
    // A side leans out as far as the widest corner on it does, and stands
    // back until both eyes are inside. `out` points out through it.
    let side = |out: Vec3A| {
        let lean = eyes
            .iter()
            .flat_map(|(_, corners)| corners)
            .map(|corner| corner.dot(out) / -corner.z)
            .fold(f32::MIN, f32::max);
        let inwards = (Vec3A::NEG_Z * lean - out).normalize();
        let back = eyes
            .iter()
            .map(|(eye, _)| eye.dot(inwards))
            .fold(f32::MAX, f32::min);
        plane(facing, middle, inwards, back)
    };
    let nearest = eyes[0].0.z.max(eyes[1].0.z);
    ViewFrustum {
        half_spaces: [
            side(Vec3A::NEG_X),
            side(Vec3A::X),
            side(Vec3A::Y),
            side(Vec3A::NEG_Y),
            plane(facing, middle, Vec3A::NEG_Z, -nearest),
            left.far,
        ],
    }
}

/// The half space on the `inwards` side of a plane `back` along it, turned
/// from the space between the eyes into the world.
fn plane(facing: Quat, middle: Vec3A, inwards: Vec3A, back: f32) -> HalfSpace {
    let normal = facing * inwards;
    HalfSpace::new(normal.extend(-back - normal.dot(middle)))
}

#[cfg(test)]
mod tests {
    use super::super::pictures::{Stage, differ};
    use super::*;
    use bevy::camera::primitives::Sphere;
    use bevy::camera::{CameraProjection, PerspectiveProjection};
    use bevy::render::view::per_eye;

    #[test]
    fn everything_either_eye_sees_is_seen() {
        let projection = PerspectiveProjection {
            aspect_ratio: 0.9,
            fov: 1.7,
            ..default()
        };
        for cant in [0.0, 0.17] {
            let head = Transform::from_xyz(3.0, 1.7, -8.0).with_rotation(Quat::from_euler(
                EulerRot::YXZ,
                0.7,
                -0.4,
                0.2,
            ));
            let eyes = [(-0.032, cant), (0.032, -cant)].map(|(x, turn)| {
                GlobalTransform::from(
                    head * Transform::from_xyz(x, 0.0, 0.0)
                        .with_rotation(Quat::from_rotation_y(turn)),
                )
            });
            let frusta = eyes.map(|eye| projection.compute_frustum(&eye));
            let [left, right] = [0, 1].map(|eye| Sight {
                at: eyes[eye].to_isometry(),
                corners: *projection
                    .get_frustum_corners(-1.0, -1.0)
                    .first_chunk()
                    .unwrap(),
                far: frusta[eye].half_spaces[ViewFrustum::FAR_PLANE_IDX],
            });
            let both = Frustum(seen_by(&left, &right));
            let (mut seen, mut wasted) = (0, 0);
            for step in 0..20_000u32 {
                let part = |by: u32| (step.wrapping_mul(by) % 997) as f32 / 997.0 - 0.5;
                let ball = Sphere {
                    center: Vec3A::from(head.translation)
                        + Vec3A::new(part(31), part(577), part(83)) * 40.0,
                    radius: 0.1,
                };
                let either = frusta.iter().any(|eye| eye.intersects_sphere(&ball, false));
                let kept = both.intersects_sphere(&ball, false);
                assert!(kept || !either, "{ball:?} is lost");
                seen += u32::from(either);
                wasted += u32::from(kept && !either);
            }
            assert!(seen > 1000 && wasted * 12 < seen, "{wasted} of {seen}");
        }
    }

    /// What every mesh shader goes through before it draws both eyes.
    #[test]
    fn a_shader_for_both_eyes_reads_each_eyes_own() {
        let shader = "diagnostic(off, derivative_uniformity);
struct View { clip_from_world: mat4x4<f32>, view: f32 }
struct Out { @builtin(position) at: vec4<f32>, }
@group(0) @binding(40)
var<uniform> a_view: View;
@group(0) @binding(41) var<uniform> a_lights: vec4<f32>;
fn clip(at: vec3<f32>) -> vec4<f32> { return a_view.clip_from_world * vec4(at, 1.0); }
@vertex fn vertex(@location(0) at: vec3<f32>) -> Out { return Out(clip(at)); }
@fragment fn plain() -> @location(0) vec4<f32> {
    let a_view_x = a_view.view;
    return a_lights * a_view_x;
}
";
        let check = |source: &str| {
            let module = naga::front::wgsl::parse_str(source).unwrap();
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::MULTIVIEW,
            )
            .validate(&module)
            .unwrap();
        };
        let both = per_eye(shader.into());
        check(&both);
        for read in [
            "a_view: array<View, 2>;",
            "a_view[drawneye].clip_from_world",
            "let a_view_x = a_view[drawneye].view;",
            "a_lights[drawneye] * a_view_x",
        ] {
            assert!(both.contains(read), "{read} in {both}");
        }
        assert_eq!(both.matches("@builtin(view_index)").count(), 2);

        // The bindings name the eye themselves, for the light clusters.
        let named = per_eye(format!("{shader}var<private> bindings_drawneye: u32;"));
        check(&named);
        assert_eq!(named.matches("var<private>").count(), 1);

        let one = shader.replace("(40)", "(0)").replace("(41)", "(1)");
        assert_eq!(per_eye(one.clone()), one);
    }

    #[test]
    fn antialiased_layers_need_their_own_feature() {
        let (views, layers) = (WgpuFeatures::MULTIVIEW, WgpuFeatures::MULTISAMPLE_ARRAY);
        assert!(draws_two(views, Msaa::Off));
        assert!(draws_two(views | layers, Msaa::Sample4));
        assert!(!draws_two(views, Msaa::Sample4));
        assert!(!draws_two(layers, Msaa::Off));
    }

    /// The same pictures, whether the eyes are drawn together or one by one.
    #[test]
    #[ignore = "needs a GPU or lavapipe"]
    fn one_pass_draws_what_two_do() {
        for msaa in [Msaa::Off, Msaa::Sample4] {
            let mut stage = Stage::new(msaa);
            let together = stage.draw();
            assert!(stage.draws_together(), "{msaa:?}");
            // Something a pass for both can't draw sends each eye its own way.
            stage.on_both_eyes(MotionVectorPrepass);
            let apart = stage.draw();
            assert!(!stage.draws_together(), "{msaa:?}");
            for (eye, (one, two)) in together.iter().zip(&apart).enumerate() {
                let off = differ(one, two, 2);
                assert!(off < 40, "{msaa:?}, eye {eye}: {off} values differ");
            }
            // And they are two pictures, with something in them.
            let off = differ(&together[0], &together[1], 8);
            assert!(off > 5_000, "the eyes see the same: {off}");
        }
    }
}

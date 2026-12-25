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
    let apart = std::env::var_os("BLOCKLOOM_XR_TWO_PASSES").is_some();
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

    /// A headset's eye: 90 degrees, leaning towards its own side.
    fn eye(index: u32, target: Handle<Image>, msaa: Msaa) -> impl Bundle {
        let side = if index == 0 { -1.0 } else { 1.0 };
        let near = 0.1;
        let projection = bevy_mod_xr::camera::XrProjection {
            near,
            projection_matrix: Mat4::from_cols(
                Vec4::X,
                Vec4::Y,
                Vec4::new(side * 0.2, 0.0, 0.0, -1.0),
                Vec4::new(0.0, 0.0, near, 0.0),
            ),
        };
        (
            Camera3d::default(),
            bevy::camera::RenderTarget::from(target),
            Projection::custom(projection),
            XrCamera(index),
            bevy::camera::Hdr,
            bevy::core_pipeline::prepass::DepthPrepass,
            msaa,
            Transform::from_xyz(side * 0.032, 1.7, 3.0).looking_to(Vec3::NEG_Z, Vec3::Y),
        )
    }

    /// Opaque, cut-out and see-through things under a sun and coloured lamps.
    fn furnish(app: &mut App) {
        let mesh = |app: &mut App, mesh: Mesh| {
            let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
            meshes.add(mesh)
        };
        let ground = mesh(app, Plane3d::default().mesh().size(20.0, 20.0).build());
        let ball = mesh(app, bevy::shape::Sphere::new(0.4).mesh().build());
        let block = mesh(app, Cuboid::from_size(Vec3::splat(0.7)).mesh().build());
        let mut paint = |color: Color, alpha_mode: AlphaMode| {
            app.world_mut()
                .resource_mut::<Assets<StandardMaterial>>()
                .add(StandardMaterial {
                    base_color: color,
                    alpha_mode,
                    ..default()
                })
        };
        let gray = paint(Color::srgb(0.6, 0.6, 0.6), AlphaMode::Opaque);
        let red = paint(Color::srgb(0.9, 0.2, 0.1), AlphaMode::Opaque);
        let cut = paint(Color::srgb(0.1, 0.8, 0.3), AlphaMode::Mask(0.5));
        let glass = paint(Color::srgba(0.2, 0.4, 0.9, 0.4), AlphaMode::Blend);
        app.world_mut()
            .spawn((Mesh3d(ground), MeshMaterial3d(gray)));
        for (index, x) in (-4..=4).enumerate() {
            let (mesh, paint) = match index % 3 {
                0 => (&ball, &red),
                1 => (&block, &cut),
                _ => (&ball, &glass),
            };
            app.world_mut().spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(paint.clone()),
                Transform::from_xyz(x as f32 * 0.8, 0.8, (index % 4) as f32 * -0.9),
            ));
        }
        for (x, color) in [
            (-2.5, Color::srgb(1.0, 0.3, 1.0)),
            (2.0, Color::srgb(0.2, 1.0, 1.0)),
        ] {
            app.world_mut().spawn((
                PointLight {
                    color,
                    intensity: 400_000.0,
                    range: 3.0,
                    ..default()
                },
                Transform::from_xyz(x, 1.2, 0.4),
            ));
        }
        app.world_mut().spawn((
            DirectionalLight {
                shadow_maps_enabled: true,
                illuminance: 8_000.0,
                ..default()
            },
            Transform::from_xyz(3.0, 5.0, 2.0).looking_at(Vec3::ZERO, Vec3::Y),
        ));
    }

    /// The same pictures, whether the eyes are drawn together or one by one.
    #[test]
    #[ignore = "needs a GPU or lavapipe"]
    fn one_pass_draws_what_two_do() {
        use bevy::render::gpu_readback::{Readback, ReadbackComplete};
        use bevy::render::render_resource::{CachedPipelineState, PipelineCache};
        use bevy::render::render_resource::{TextureFormat, TextureUsages};
        use bevy::render::view::StereoTarget;
        use std::sync::{Arc, Mutex};

        const SIZE: u32 = 192;
        for msaa in [Msaa::Off, Msaa::Sample4] {
            let mut app = App::new();
            app.add_plugins(
                DefaultPlugins
                    .set(bevy::window::WindowPlugin {
                        primary_window: None,
                        ..default()
                    })
                    .set(bevy::render::RenderPlugin {
                        synchronous_pipeline_compilation: true,
                        ..default()
                    })
                    .disable::<bevy::winit::WinitPlugin>()
                    .disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>()
                    .disable::<bevy::log::LogPlugin>()
                    .disable::<bevy::audio::AudioPlugin>(),
            );
            register(&mut app);
            super::super::sun::register(&mut app);
            app.finish();
            app.cleanup();
            furnish(&mut app);
            let mut pictures = Vec::new();
            let mut eyes = Vec::new();
            for index in 0..2 {
                let mut image =
                    Image::new_target_texture(SIZE, SIZE, TextureFormat::Rgba8UnormSrgb, None);
                image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
                let image = app.world_mut().resource_mut::<Assets<Image>>().add(image);
                eyes.push(app.world_mut().spawn(eye(index, image.clone(), msaa)).id());
                let picture = Arc::new(Mutex::new(Vec::new()));
                pictures.push(picture.clone());
                app.world_mut().spawn(Readback::texture(image)).observe(
                    move |event: On<ReadbackComplete>| {
                        *picture.lock().unwrap() = event.data.clone();
                    },
                );
            }
            let draw = |app: &mut App, together: bool| {
                for _ in 0..12 {
                    app.update();
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                let render = app.sub_app_mut(bevy::render::RenderApp).world_mut();
                let paired = render.query::<&StereoTarget>().iter(render).count();
                assert_eq!(paired, usize::from(together), "{msaa:?}");
                for pipeline in render.resource::<PipelineCache>().pipelines() {
                    if let CachedPipelineState::Err(error) = &pipeline.state {
                        panic!("{error}");
                    }
                }
                pictures
                    .iter()
                    .map(|picture| picture.lock().unwrap().clone())
                    .collect::<Vec<_>>()
            };
            let together = draw(&mut app, true);
            // Something a pass for both can't draw sends each eye its own way.
            for eye in &eyes {
                app.world_mut().entity_mut(*eye).insert(MotionVectorPrepass);
            }
            let apart = draw(&mut app, false);
            for (eye, (one, two)) in together.iter().zip(&apart).enumerate() {
                assert_eq!(one.len(), (SIZE * SIZE * 4) as usize);
                let off = one
                    .iter()
                    .zip(two)
                    .filter(|(one, two)| one.abs_diff(**two) > 2)
                    .count();
                assert!(off < 40, "{msaa:?}, eye {eye}: {off} values differ");
            }
            // And they are two pictures, with something in them.
            let differ = together[0]
                .iter()
                .zip(&together[1])
                .filter(|(left, right)| left.abs_diff(**right) > 8)
                .count();
            assert!(differ > 5_000, "the eyes see the same: {differ}");
        }
    }
}

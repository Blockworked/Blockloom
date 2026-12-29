use super::*;
use crate::cloth::Frame;
use crate::engine::{ActorId, InsertEngine};
use bevy::camera::primitives::Aabb;
use bevy::mesh::{Indices, VertexAttributeValues};
use bevy::time::TimeUpdateStrategy;
use blockloom_core::physics::cloth::DeformableSurface;
use blockloom_core::scene::Mode;
use std::sync::Arc;
use std::time::Duration;

fn scene() -> App {
    let (_, rx) = std::sync::mpsc::channel();
    let mut engine = Engine::new(rx, Mode::ThreeD);
    engine.running = true;
    engine.paused = false;
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .init_asset::<Mesh>()
        .init_asset::<Image>()
        .init_asset::<StandardMaterial>()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
        .insert_resource(Time::<Fixed>::from_hz(60.))
        .insert_engine(engine)
        .add_systems(PostUpdate, draw);
    app
}

fn spawn(app: &mut App, name: &str, pose: Transform) -> Entity {
    app.world_mut()
        .spawn((
            ActorId(name.to_string()),
            Surface {
                spec: default(),
                start: pose,
                generation: Some(1),
                invalid: false,
                frame: None,
            },
            pose,
            Visibility::Visible,
            InheritedVisibility::VISIBLE,
        ))
        .id()
}

fn sheet(app: &App, actor: Entity) -> Entity {
    let parts = &app.world().get::<Drawings>(actor).unwrap().0;
    assert_eq!(parts.len(), 1);
    parts[0]
}

fn handle(app: &App, actor: Entity) -> AssetId<Mesh> {
    app.world().get::<Mesh3d>(sheet(app, actor)).unwrap().0.id()
}

fn mesh(app: &App, actor: Entity) -> &Mesh {
    app.world()
        .resource::<Assets<Mesh>>()
        .get(handle(app, actor))
        .unwrap()
}

fn frame(spec: &DeformableSurface) -> Frame {
    let previous: Vec<_> = (0..spec.grid[0] * spec.grid[1])
        .map(|i| Vec3::from(spec.rest(i)) + Vec3::new(6., 3., 4.))
        .collect();
    let mut current = previous.clone();
    for p in &mut current {
        p.z += (p.x - 6.).powi(2) + 0.4;
    }
    Frame {
        tick: 11,
        generation: 1,
        revision: spec.revision(),
        previous,
        current,
        side: None,
    }
}

#[test]
fn duplicate_curtains_keep_independent_meshes_and_interpolate_world_points_once() {
    let mut app = scene();
    let pose = Transform::from_xyz(-4., 2., 1.).with_rotation(Quat::from_rotation_y(1.));
    let first = spawn(&mut app, "first", pose);
    let second = spawn(&mut app, "second", Transform::from_xyz(3., 0., 0.));
    app.update();
    let a = handle(&app, first);
    let b = handle(&app, second);
    assert_ne!(a, b);
    let reference = mesh(&app, second).clone();
    let spec = DeformableSurface::default();
    let rest = mesh(&app, first);
    let points = rest
        .attribute(Mesh::ATTRIBUTE_POSITION)
        .unwrap()
        .as_float3()
        .unwrap();
    assert_eq!(points.len(), 100);
    for (i, point) in points.iter().enumerate() {
        assert!(
            Vec3::from(*point)
                .abs_diff_eq(pose.transform_point(spec.rest(i as u32).into()), 0.00001)
        );
    }
    let uv = rest.attribute(Mesh::ATTRIBUTE_UV_0).unwrap().clone();
    let data = Arc::new(frame(&spec));
    app.world_mut().get_mut::<Surface>(first).unwrap().frame = Some(data.clone());
    app.world_mut()
        .resource_mut::<Time<Fixed>>()
        .accumulate_overstep(Duration::from_secs_f64(0.25 / 60.));
    app.update();
    assert_eq!(handle(&app, first), a);
    let deformed = mesh(&app, first);
    let positions = deformed
        .attribute(Mesh::ATTRIBUTE_POSITION)
        .unwrap()
        .as_float3()
        .unwrap();
    let normals = deformed
        .attribute(Mesh::ATTRIBUTE_NORMAL)
        .unwrap()
        .as_float3()
        .unwrap();
    let Some(VertexAttributeValues::Float32x4(tangents)) =
        deformed.attribute(Mesh::ATTRIBUTE_TANGENT)
    else {
        panic!()
    };
    assert_eq!(deformed.attribute(Mesh::ATTRIBUTE_UV_0), Some(&uv));
    assert_eq!(
        deformed.indices(),
        Some(&Indices::U32(
            spec.triangles().into_iter().flatten().collect()
        ))
    );
    let bounds = app.world().get::<Aabb>(sheet(&app, first)).unwrap();
    assert!(bounds.min().z > 4.09 && bounds.max().z < 4.16);
    for (i, point) in positions.iter().enumerate() {
        let expected = data.previous[i].lerp(data.current[i], 0.25);
        assert!(Vec3::from(*point).abs_diff_eq(expected, 0.00001));
        let n = Vec3::from(normals[i]);
        let t = Vec4::from(tangents[i]);
        assert!(n.is_normalized() && n.z < -0.95);
        assert!(t.truncate().is_normalized() && t.w == 1.);
        assert!(n.dot(t.truncate()).abs() < 0.00001);
    }
    assert!(normals[0][0] < -0.1 && normals[99][0] > 0.1);
    assert_eq!(handle(&app, second), b);
    for attr in [
        Mesh::ATTRIBUTE_POSITION,
        Mesh::ATTRIBUTE_NORMAL,
        Mesh::ATTRIBUTE_TANGENT,
        Mesh::ATTRIBUTE_UV_0,
    ] {
        assert_eq!(
            mesh(&app, second).attribute(attr),
            reference.attribute(attr)
        );
    }
    let world = app.world();
    assert_eq!(world.resource::<Assets<Image>>().len(), 2);
    let draw = sheet(&app, first);
    assert!(world.get::<ActorId>(draw).is_none());
    assert!(
        world
            .get::<bevy_rapier3d::prelude::RigidBody>(draw)
            .is_none()
    );
    assert!(world.get::<bevy::light::NotShadowCaster>(draw).is_none());
    let mat = world.get::<MeshMaterial3d<StandardMaterial>>(draw).unwrap();
    let mat = world
        .resource::<Assets<StandardMaterial>>()
        .get(&mat.0)
        .unwrap();
    assert!(mat.double_sided && mat.cull_mode.is_none() && !mat.unlit);
    assert_eq!(mat.base_color, crate::world::parse_color(&spec.color));
    assert!(mat.base_color_texture.is_some() && mat.normal_map_texture.is_some());
    app.world_mut().non_send_mut::<Engine>().paused = true;
    app.update();
    assert_eq!(
        mesh(&app, first)
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap()[0],
        data.current[0].to_array()
    );
}

#[test]
fn coincident_material_points_retain_their_uv_coordinates_through_a_fold() {
    let mut app = scene();
    let actor = spawn(&mut app, "fold", Transform::IDENTITY);
    let mut data = frame(&default());
    data.current[0] = data.current[99];
    app.world_mut().non_send_mut::<Engine>().paused = true;
    app.world_mut().get_mut::<Surface>(actor).unwrap().frame = Some(Arc::new(data));
    app.update();
    let mesh = mesh(&app, actor);
    let p = mesh
        .attribute(Mesh::ATTRIBUTE_POSITION)
        .unwrap()
        .as_float3()
        .unwrap();
    let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else {
        panic!()
    };
    assert_eq!(p[0], p[99]);
    assert_eq!(uv[0], [0., 0.]);
    assert_eq!(uv[99], [1., 1.]);
    assert_eq!(uv[9], [0., 1.]);
    assert_eq!(uv[90], [1., 0.]);
}

#[test]
fn old_frames_and_invalid_geometry_never_replace_the_current_recipe() {
    let mut app = scene();
    let actor = spawn(&mut app, "sheet", Transform::IDENTITY);
    app.update();
    let original = sheet(&app, actor);
    let mut changed = DeformableSurface {
        grid: [6, 14],
        checker: false,
        ..default()
    };
    changed.pins = changed.top();
    let mut stale = frame(&changed);
    stale.revision = DeformableSurface::default().revision();
    app.world_mut().entity_mut(actor).insert(Surface {
        spec: changed.clone(),
        start: Transform::IDENTITY,
        generation: Some(1),
        invalid: false,
        frame: Some(Arc::new(stale)),
    });
    app.update();
    assert!(app.world().get_entity(original).is_err());
    assert!(app.world().get::<Drawings>(actor).is_none());
    for fault in [0, 1, 2, 3] {
        let mut data = frame(&changed);
        match fault {
            0 => data.current.clear(),
            1 => data.previous[2].x = f32::NAN,
            2 => data.current[7].z = f32::INFINITY,
            _ => data.generation += 1,
        }
        app.world_mut().get_mut::<Surface>(actor).unwrap().frame = Some(Arc::new(data));
        app.update();
        assert!(app.world().get::<Drawings>(actor).is_none());
    }
    app.world_mut().get_mut::<Surface>(actor).unwrap().frame = None;
    app.update();
    assert_ne!(sheet(&app, actor), original);
    assert_eq!(mesh(&app, actor).count_vertices(), 84);
    let piece = sheet(&app, actor);
    for visible in [InheritedVisibility::HIDDEN, InheritedVisibility::VISIBLE] {
        app.world_mut().entity_mut(actor).insert(visible);
        app.update();
        assert_eq!(sheet(&app, actor), piece);
        assert_eq!(
            app.world().get::<InheritedVisibility>(piece).unwrap().get(),
            visible.get()
        );
    }
}

#[test]
fn despawn_and_component_removal_retire_every_handle_over_fifty_restarts() {
    let mut app = scene();
    for i in 0..50 {
        let owner = spawn(&mut app, "same-id", Transform::IDENTITY);
        app.update();
        let draw = sheet(&app, owner);
        if i % 2 == 0 {
            app.world_mut().entity_mut(owner).remove::<Surface>();
            app.update();
        }
        app.world_mut().despawn(owner);
        assert!(app.world().get_entity(draw).is_err());
        // The image can be released one asset tracking cycle after the material.
        for _ in 0..3 {
            app.update();
        }
        let world = app.world();
        assert_eq!(world.resource::<Assets<Mesh>>().len(), 0);
        assert_eq!(world.resource::<Assets<StandardMaterial>>().len(), 0);
        assert_eq!(world.resource::<Assets<Image>>().len(), 0);
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod view;

#[test]
fn pinned_sheet_uses_the_same_display_time_as_the_rod() {
    let mut app = scene();
    let actor = spawn(&mut app, "sheet", Transform::IDENTITY);
    let rod = app.world_mut().spawn_empty().id();
    app.world_mut()
        .non_send_mut::<Engine>()
        .entities
        .insert("rod".to_owned(), rod);
    let mut surface = app.world_mut().get_mut::<Surface>(actor).unwrap();
    surface.spec.target = "rod".to_owned();
    let mut data = frame(&surface.spec);
    for p in &mut data.current {
        p.x += 1.;
    }
    let start = data.previous[0].x;
    surface.frame = Some(Arc::new(data));
    app.world_mut()
        .resource_mut::<Time<Fixed>>()
        .accumulate_overstep(Duration::from_secs_f64(0.25 / 60.));
    for (mode, t) in [
        (Interpolation::None, 1.),
        (Interpolation::Interpolate, 0.25),
        (Interpolation::Extrapolate, 1.25),
    ] {
        app.world_mut().entity_mut(rod).insert(PoseSmoothing(mode));
        app.update();
        let p = mesh(&app, actor)
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap()[0];
        assert!((p[0] - (start + t)).abs() < 0.00001);
    }
}

#[test]
fn late_samples_cannot_restore_a_retired_sheet_or_replace_a_newer_binding() {
    use crate::cloth::Update;
    let mut app = scene();
    let actor = spawn(&mut app, "cloth", Transform::default());
    let initial = Arc::new(frame(&DeformableSurface::default()));
    let revision = initial.revision;
    let retire = |id| Update::Retired {
        revision,
        generation: Some(id),
    };
    {
        let mut s = app.world_mut().get_mut::<Surface>(actor).unwrap();
        s.apply(Update::Solved(initial.clone()));
        s.apply(retire(2));
        s.apply(Update::Retired {
            revision: revision.wrapping_add(1),
            generation: Some(1),
        });
        assert!(!s.invalid);
    }
    app.update();
    let original = sheet(&app, actor);
    {
        let mut s = app.world_mut().get_mut::<Surface>(actor).unwrap();
        s.apply(retire(1));
        s.apply(Update::Solved(initial));
        assert!(s.invalid && s.frame.is_none());
    }
    app.update();
    assert!(app.world().get_entity(original).is_err());
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
mod moving;
mod portal;

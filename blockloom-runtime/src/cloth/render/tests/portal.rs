use super::*;
use crate::doorways3::{as_pose, camera::read_rooms, map_point};
use crate::engine::Dimension;
use crate::tiles::Level;
use bevy::ecs::system::RunSystemOnce;
use blockloom_core::physics::doorway::Side;
use blockloom_core::physics::doorway3::Doorway3;
use blockloom_core::tilemap::{ContinuousPortal, RoomDoorway3, RoomSpec};

pub(super) fn install(app: &mut App, from: [f32; 3], to: [f32; 3], height: f32) -> Doorway3 {
    let mut level = Level::default();
    for (id, x) in [("hall", -4.), ("studio", 24.)] {
        let mut room = RoomSpec {
            size: [8.; 2],
            depth: 8.,
            ..default()
        };
        if id == "hall" {
            room.doorway_3d = RoomDoorway3 {
                to: "studio".into(),
                size: [2., height],
                continuous: Some(ContinuousPortal {
                    rotation: from,
                    to_rotation: to,
                    ..default()
                }),
                ..default()
            };
        }
        level.rooms.insert(id.into(), room);
        let room = app.world_mut().spawn(Transform::from_xyz(x, 0., 0.)).id();
        app.world_mut()
            .non_send_mut::<Engine>()
            .entities
            .insert(id.into(), room);
    }
    app.init_resource::<RoomViews>()
        .insert_resource(Dimension(Mode::ThreeD))
        .insert_resource(level);
    app.world_mut().run_system_once(read_rooms).unwrap();
    app.world()
        .resource::<RoomViews>()
        .geometry
        .surface_door()
        .unwrap()
}

fn basis(door: Doorway3, side: Side) -> Transform {
    let opening = door.openings[side as usize];
    let x = Vec3::from_array(opening.normal.to_array());
    let y = Vec3::from_array(opening.up.to_array());
    Transform::from_translation(opening.centre.to_array().into())
        .with_rotation(Quat::from_mat3(&Mat3::from_cols(x, y, x.cross(y))).normalize())
}

pub(super) fn moving(door: Doorway3, side: Side, start: f32, end: f32) -> Frame {
    let spec = DeformableSurface::default();
    let mut data = frame(&spec);
    data.side = Some(side);
    let pose = basis(door, side);
    for (offset, points) in [(start, &mut data.previous), (end, &mut data.current)] {
        for (i, p) in points.iter_mut().enumerate() {
            let [x, y, _] = spec.rest(i as u32);
            *p = pose.transform_point(Vec3::new(x + offset, y + 0.475, 0.));
        }
    }
    data
}

pub(super) fn parts(app: &App, actor: Entity) -> [Entity; 2] {
    let primary = sheet(app, actor);
    let far = app.world().get::<Other>(primary).unwrap().entity();
    [primary, far]
}

pub(super) fn piece(app: &App, entity: Entity) -> &Mesh {
    let handle = &app.world().get::<Mesh3d>(entity).unwrap().0;
    app.world().resource::<Assets<Mesh>>().get(handle).unwrap()
}

fn area(mesh: &Mesh) -> f32 {
    let vertices = mesh
        .attribute(Mesh::ATTRIBUTE_POSITION)
        .unwrap()
        .as_float3()
        .unwrap();
    let indices = mesh.indices().unwrap().iter().collect::<Vec<_>>();
    indices
        .chunks_exact(3)
        .map(|face| {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(vertices[face[i]]));
            0.5 * (b - a).cross(c - a).length()
        })
        .sum()
}

// Reconstruct the full unfolded sheet from material coordinates, independent of cut indices.
fn inspect(
    app: &App,
    entity: Entity,
    door: Doorway3,
    side: Side,
    far: bool,
    offset: f32,
) -> (f32, Vec<[u32; 2]>) {
    let world = app.world();
    let pose = world.get::<Transform>(entity).unwrap();
    let surface = world
        .resource::<Assets<Mesh>>()
        .get(&world.get::<Mesh3d>(entity).unwrap().0)
        .unwrap();
    assert_eq!(world.get::<Aabb>(entity), surface.get_aabb().as_ref());
    assert!(world.get::<ActorId>(entity).is_none());
    assert!(
        world
            .get::<bevy_rapier3d::prelude::SoftBody>(entity)
            .is_none()
    );
    assert!(world.get::<bevy::light::NotShadowCaster>(entity).is_none());
    let points = surface
        .attribute(Mesh::ATTRIBUTE_POSITION)
        .unwrap()
        .as_float3()
        .unwrap();
    let normals = surface
        .attribute(Mesh::ATTRIBUTE_NORMAL)
        .unwrap()
        .as_float3()
        .unwrap();
    let Some(VertexAttributeValues::Float32x2(uv)) = surface.attribute(Mesh::ATTRIBUTE_UV_0) else {
        panic!()
    };
    let Some(VertexAttributeValues::Float32x4(tangents)) =
        surface.attribute(Mesh::ATTRIBUTE_TANGENT)
    else {
        panic!()
    };
    let source = basis(door, side);
    let turn = if far {
        as_pose(door.map(side)).rotation
    } else {
        Quat::IDENTITY
    };
    let normal = turn * source.rotation * Vec3::NEG_Z;
    let tangent = turn * source.rotation * Vec3::X;
    let mut seam = Vec::new();
    for (i, &[u, v]) in uv.iter().enumerate() {
        let x = (u - 0.5) * 0.95 + offset;
        let y = (0.5 - v) * 0.95;
        let mut expected = source.transform_point(Vec3::new(x, y, 0.));
        if far {
            expected = map_point(door.map(side), expected);
            assert!(x >= -0.00001);
            assert!(y.abs() <= door.openings[side as usize].half.y + 0.00001);
        }
        let actual = pose.transform_point(points[i].into());
        assert!(
            actual.abs_diff_eq(expected, 0.00001),
            "{actual} vs {expected}"
        );
        assert!((pose.rotation * Vec3::from(normals[i])).abs_diff_eq(normal, 0.00005));
        let t = Vec4::from(tangents[i]);
        assert!(t.w == 1. && (pose.rotation * t.truncate()).abs_diff_eq(tangent, 0.00005));
        if x.abs() < 0.00001 {
            seam.push([u.to_bits(), v.to_bits()]);
        }
    }
    let indices = surface.indices().unwrap().iter().collect::<Vec<_>>();
    let mut area = 0.;
    for face in indices.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|i| Vec3::from(points[face[i]]));
        let cross = pose.rotation * (b - a).cross(c - a);
        assert!(
            cross.dot(normal) > 0.,
            "reversed or collapsed triangle {face:?}"
        );
        area += 0.5 * cross.length();
    }
    seam.sort_unstable();
    seam.dedup();
    (area, seam)
}

#[test]
fn both_binding_charts_preserve_winding_normals_uvs_and_area_at_display_time() {
    for side in [Side::A, Side::B] {
        let mut app = scene();
        let door = install(&mut app, [12., -18., 31.], [-25., 7., 46.], 2.);
        let actor = spawn(&mut app, "canvas", Transform::from_xyz(-20., 50., 2.));
        let data = Arc::new(moving(door, side, -0.25, 0.35));
        app.world_mut().get_mut::<Surface>(actor).unwrap().frame = Some(data.clone());
        app.world_mut()
            .resource_mut::<Time<Fixed>>()
            .accumulate_overstep(Duration::from_secs_f64(0.25 / 60.));
        app.update();
        let [a, b] = parts(&app, actor);
        assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 2);
        assert_eq!(app.world().resource::<Assets<StandardMaterial>>().len(), 1);
        assert_ne!(app.world().get::<Mesh3d>(a), app.world().get::<Mesh3d>(b));
        for offset in [-0.1, 0.35] {
            let (left, near) = inspect(&app, a, door, side, false, offset);
            let (right, far) = inspect(&app, b, door, side, true, offset);
            assert!((left - (0.475 - offset) * 0.95).abs() < 0.00001);
            assert!((right - (0.475 + offset) * 0.95).abs() < 0.00001);
            assert!(near.len() >= 10);
            assert_eq!(near, far);
            app.world_mut().non_send_mut::<Engine>().paused = true;
            app.update();
            assert_eq!(parts(&app, actor), [a, b]);
        }
        assert_eq!(data.current.len(), 100);
        assert_eq!(data.previous.len(), 100);
        for v in [InheritedVisibility::HIDDEN, InheritedVisibility::VISIBLE] {
            app.world_mut().entity_mut(actor).insert(v);
            app.update();
            for piece in [a, b] {
                assert_eq!(
                    app.world().get::<InheritedVisibility>(piece).unwrap().get(),
                    v.get()
                );
            }
        }
        app.world_mut().despawn(actor);
        assert!(app.world().get_entity(a).is_err() && app.world().get_entity(b).is_err());
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 0);
        assert_eq!(app.world().resource::<Assets<StandardMaterial>>().len(), 0);
        assert_eq!(app.world().resource::<Assets<Image>>().len(), 0);
    }
}

#[test]
fn finite_mouth_keeps_overhang_at_home_and_assigns_flush_material_to_a() {
    for side in [Side::A, Side::B] {
        let mut app = scene();
        let door = install(&mut app, [0.; 3], [0.; 3], 0.4);
        let actor = spawn(&mut app, "canvas", Transform::IDENTITY);
        let data = moving(door, side, 0., 0.);
        app.world_mut().get_mut::<Surface>(actor).unwrap().frame = Some(Arc::new(data));
        app.update();
        let [a, b] = parts(&app, actor);
        let (left, _) = inspect(&app, a, door, side, false, 0.);
        let (right, _) = inspect(&app, b, door, side, true, 0.);
        assert!((right - 0.475 * 0.4).abs() < 0.00001);
        assert!((left + right - 0.95 * 0.95).abs() < 0.00001);
        let mut flush = moving(door, side, 0., 0.);
        let centre = basis(door, side).translation;
        for p in &mut flush.previous {
            let d = *p - centre;
            *p = centre + Vec3::new(0., d.y, d.x);
        }
        flush.current.clone_from(&flush.previous);
        app.world_mut().get_mut::<Surface>(actor).unwrap().frame = Some(Arc::new(flush));
        app.update();
        assert_eq!(sheet(&app, actor), a);
        assert_eq!(app.world().get::<Transform>(a).unwrap().translation, centre);
        if side == Side::A {
            assert!(app.world().get_entity(b).is_err());
            assert_eq!(mesh(&app, actor).count_vertices(), 100);
        } else {
            assert_eq!(parts(&app, actor), [a, b]);
            assert_eq!(
                app.world().get::<Transform>(b).unwrap().translation,
                Vec3::ZERO
            );
            let bounds = app.world().get::<Aabb>(b).unwrap();
            assert!(
                bounds
                    .half_extents
                    .abs_diff_eq([0., 0.2, 0.475].into(), 0.00001)
            );
            assert!((area(piece(&app, a)) - 0.95 * 0.55).abs() < 0.00001);
            assert!((area(piece(&app, b)) - 0.95 * 0.4).abs() < 0.00001);
        }
    }
}

#[test]
fn one_handle_survives_repeated_passes_and_removing_the_opening_restores_the_lattice() {
    let mut app = scene();
    let door = install(&mut app, [0.; 3], [12., -18., 31.], 2.);
    let actor = spawn(&mut app, "canvas", Transform::IDENTITY);
    app.update();
    let initial = handle(&app, actor);
    for offset in [-1., 0., 1., 0., -1., 0.] {
        let data = moving(door, Side::A, offset, offset);
        app.world_mut().get_mut::<Surface>(actor).unwrap().frame = Some(Arc::new(data));
        app.update();
        assert_eq!(handle(&app, actor), initial);
        let primary = sheet(&app, actor);
        assert_eq!(app.world().get::<Other>(primary).is_some(), offset == 0.);
        if offset != 0. {
            let (area, _) = inspect(&app, primary, door, Side::A, offset > 0., offset);
            assert!((area - 0.95 * 0.95).abs() < 0.00001);
            assert_eq!(mesh(&app, actor).count_vertices(), 100);
        }
    }
    let [a, b] = parts(&app, actor);
    app.world_mut().resource_mut::<Level>().rooms.clear();
    app.world_mut().run_system_once(read_rooms).unwrap();
    app.update();
    assert_eq!(sheet(&app, actor), a);
    assert!(app.world().get_entity(b).is_err());
    assert_eq!(mesh(&app, actor).count_vertices(), 100);
    assert_eq!(app.world().get::<Transform>(a), Some(&Transform::IDENTITY));
}

#[test]
fn folded_material_keeps_two_distinct_seams_and_reconstructs_a_lost_view() {
    let mut app = scene();
    let door = install(&mut app, [0.; 3], [22., -35., 14.], 2.);
    let actor = spawn(&mut app, "folded", Transform::IDENTITY);
    let mut data = moving(door, Side::A, 0., 0.);
    for p in &mut data.previous {
        let angle = p.x * 4.5;
        *p = Vec3::new(0.22 * angle.cos() - 0.08, p.y, 0.22 * angle.sin());
    }
    data.current.clone_from(&data.previous);
    data.side = None;
    app.world_mut().get_mut::<Surface>(actor).unwrap().frame = Some(Arc::new(data));
    app.update();
    let original_area = area(mesh(&app, actor));
    let mut surface = app.world_mut().get_mut::<Surface>(actor).unwrap();
    Arc::get_mut(surface.frame.as_mut().unwrap()).unwrap().side = Some(Side::A);
    app.update();
    let [a, b] = parts(&app, actor);
    assert!((area(piece(&app, a)) + area(piece(&app, b)) - original_area).abs() < 0.00001);
    let seams = [a, b].map(|id| {
        let mesh = piece(&app, id);
        let points = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap();
        let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)
        else {
            panic!()
        };
        let mut seam = points
            .iter()
            .zip(uv)
            .filter(|(p, _)| p[0].abs() < 0.00001)
            .map(|(_, uv)| uv.map(f32::to_bits))
            .collect::<Vec<_>>();
        seam.sort_unstable();
        seam.dedup();
        assert!(seam.iter().any(|s| f32::from_bits(s[0]) < 0.4));
        assert!(seam.iter().any(|s| f32::from_bits(s[0]) > 0.6));
        seam
    });
    assert_eq!(seams[0], seams[1]);
    app.world_mut().despawn(b);
    app.update();
    let [retained, replaced] = parts(&app, actor);
    assert_eq!(a, retained);
    assert_ne!(b, replaced);
    assert!((area(piece(&app, a)) + area(piece(&app, replaced)) - original_area).abs() < 0.00001);
}

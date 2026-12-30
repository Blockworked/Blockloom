use super::*;
use bevy::camera::{CameraProjection, Viewport};
use blockloom_core::tilemap::RoomFace::{self, *};

const SIZE: UVec2 = UVec2::new(1024, 768);

fn link(face: RoomFace, to_face: RoomFace) -> Link {
    let a = RoomBounds {
        min: [-5.; 3],
        max: [5.; 3],
    };
    let b = RoomBounds {
        min: [37., -3., 3.],
        max: [47., 7., 13.],
    };
    let door = Doorway3::new(
        a,
        b,
        &RoomDoorway3 {
            face,
            to_face,
            offset: [0.4, -0.2],
            to_offset: [0.1, -0.6],
            size: [2.5, 1.8],
            ..default()
        },
    )
    .unwrap();
    Link {
        rooms: [a, b],
        rest: door,
        motion: None,
        door,
        continuous: false,
    }
}

#[test]
fn a_return_link_on_another_wall_does_not_steal_the_crossing() {
    let forward = link(Right, Back);
    let other = link(Left, Top);
    let rooms = RoomLinks {
        links: vec![other, forward],
        ..default()
    };
    for link in [forward, other] {
        for side in [Side::A, Side::B] {
            let face = link.door.openings[side as usize];
            let at = Vec3::from_array(face.centre.to_array());
            let step = Vec3::from_array(face.normal.to_array()) * 0.1;
            let map = link.door.map(side);
            assert_eq!(
                rooms.transition(at - step, map_point(map, at + step)),
                Some(map)
            );
        }
    }
}

#[test]
fn rays_through_every_pair_of_faces_hit_the_same_texel_from_both_sides() {
    let faces = [Right, Left, Front, Back, Top, Bottom];
    let projection = PerspectiveProjection {
        aspect_ratio: 4. / 3.,
        ..default()
    };
    for a in faces {
        for b in faces {
            let door = link(a, b).door;
            for side in [Side::A, Side::B] {
                let face = door.openings[side as usize];
                let centre = Vec3::from_array(face.centre.to_array());
                let up = Vec3::from_array(face.up.to_array());
                let right = Vec3::from_array(face.right.to_array());
                let normal = Vec3::from_array(face.normal.to_array());
                let eye = centre - normal * 2.1 + right * 0.8 + up * 0.3;
                let pose = Transform::from_translation(eye).looking_at(centre + right * 0.6, up);
                let window = Window::new(door, side, pose, &projection, SIZE).unwrap();
                let clip = window.lens.get_clip_from_view();
                let from_world = window.eye.to_matrix().inverse();
                for uv in [Vec2::ZERO, Vec2::new(-0.4, 0.2), Vec2::new(0.35, -0.45)] {
                    let p = window.panel.transform_point(uv.extend(0.));
                    assert!(face.overlaps(p.to_array().into(), default()));
                    for t in [0.75, 1., 1.8] {
                        let world = map_point(door.map(side), eye.lerp(p, t));
                        let actual = clip.project_point3(from_world.transform_point3(world));
                        let expected = (uv * 2.).extend(1. / t);
                        assert!(
                            actual.abs_diff_eq(expected, 0.0001),
                            "{a:?} {b:?} {side:?}: {actual} vs {expected}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_quarter_roll_keeps_resolution_along_both_door_axes() {
    let door = link(Right, Back).door;
    let face = Vec3::from_array(door.openings[0].centre.to_array());
    let projection = PerspectiveProjection {
        aspect_ratio: 4. / 3.,
        ..default()
    };
    let view = |up| {
        let eye = Transform::from_translation(face - Vec3::X * 4.).looking_to(Vec3::X, up);
        Window::new(door, Side::A, eye, &projection, SIZE).unwrap()
    };
    let vertical = view(Vec3::Y);
    let rolled = view(Vec3::Z);
    assert!(vertical.size.x > vertical.size.y);
    assert_eq!(vertical.size, rolled.size);
}

#[test]
fn an_eye_on_a_distant_face_keeps_a_nonzero_view_in_both_directions() {
    let mut door = link(Right, Bottom).door;
    for face in &mut door.openings {
        face.centre.x += 65536.;
        face.centre.y -= 65536.;
        face.centre.z += 65536.;
    }
    for side in [Side::A, Side::B] {
        let face = door.openings[side as usize];
        let at = Vec3::from_array(face.centre.to_array());
        let view = Transform::from_translation(at).looking_to(
            Vec3::from_array(face.normal.to_array()),
            Vec3::from_array(face.up.to_array()),
        );
        let camera = PerspectiveProjection {
            aspect_ratio: 4. / 3.,
            ..default()
        };
        let window = Window::new(door, side, view, &camera, SIZE).unwrap();
        assert!(window.panel.translation.distance(at) > window.near);
        let depth = window.eye.translation.distance(window.exit);
        let near = window
            .lens
            .get_clip_from_view()
            .project_point3(Vec3::NEG_Z * depth);
        assert_eq!(near.z, 1.);
        assert_eq!(window.size, SIZE);
    }
}

#[test]
fn clipping_handles_eyes_on_the_plane_and_corners_behind_the_eye() {
    let door = link(Right, Bottom).door;
    let centre = Vec3::from_array(door.openings[0].centre.to_array());
    let view = |pos, dir| {
        Window::new(
            door,
            Side::A,
            Transform::from_translation(pos).looking_to(dir, Vec3::Y),
            &PerspectiveProjection {
                aspect_ratio: 4. / 3.,
                ..default()
            },
            SIZE,
        )
    };
    let on_face = view(centre, Vec3::X).unwrap();
    assert!(on_face.near > 0. && on_face.near < 0.001);
    assert!(on_face.lens.get_clip_from_view().is_finite());
    assert_eq!(on_face.size, SIZE);
    assert!(on_face.panel.scale.x < 0.01);
    let grazing = view(centre - Vec3::X * 0.25, Vec3::Z).unwrap();
    assert!(grazing.panel.scale.x < 1.25);
    assert!(grazing.eye.translation.is_finite());
    assert!(view(centre - Vec3::X, Vec3::NEG_X).is_none());
    assert!(view(centre - Vec3::X + Vec3::Y * 3., Vec3::X).is_none());
}

fn room_views(link: Link) -> RoomViews {
    RoomViews {
        geometry: RoomLinks {
            links: vec![link],
            ..default()
        },
        ..default()
    }
}

fn scene() -> (App, Entity) {
    let mut app = App::new();
    app.init_resource::<Assets<Image>>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .insert_resource(room_views(link(Right, Bottom)))
        .add_systems(Update, render_windows);
    let viewer = app
        .world_mut()
        .spawn((
            WorldCamera,
            Camera3d::default(),
            Camera {
                viewport: Some(Viewport {
                    physical_size: SIZE,
                    ..default()
                }),
                ..default()
            },
            Transform::from_xyz(3., 0., 0.).looking_to(Vec3::X, Vec3::Y),
            Projection::Perspective(PerspectiveProjection {
                near: 0.15,
                ..default()
            }),
            Exposure::default(),
            world_layers(),
        ))
        .id();
    app.update();
    (app, viewer)
}

#[test]
fn moving_resizing_and_closing_a_view_reuses_then_releases_its_pass() {
    let (mut app, viewer) = scene();
    let mut cameras = app.world_mut().query_filtered::<Entity, With<DoorCamera>>();
    let mut panels = app.world_mut().query_filtered::<Entity, With<DoorPanel>>();
    let camera = cameras.single(app.world()).unwrap();
    let panel = panels.single(app.world()).unwrap();
    let exit = link(Right, Bottom).door.openings[1].centre;
    assert_eq!(
        app.world().resource::<RoomViews>().exits,
        [Vec3::from_array(exit.to_array())]
    );
    let image = |world: &World| {
        let material = world
            .get::<MeshMaterial3d<StandardMaterial>>(panel)
            .unwrap();
        world
            .resource::<Assets<StandardMaterial>>()
            .get(&material.0)
            .unwrap()
            .base_color_texture
            .as_ref()
            .unwrap()
            .id()
    };
    let near = |world: &World| match world.get::<Projection>(viewer).unwrap() {
        Projection::Perspective(p) => p.near,
        _ => unreachable!(),
    };
    let layers = app.world().get::<RenderLayers>(panel).unwrap();
    assert!(world_layers().intersects(layers));
    assert!(!RenderLayers::default().intersects(layers));
    assert!(app.world().get::<WorldCamera>(camera).is_none());
    let initial = image(app.world());
    app.world_mut()
        .get_mut::<Transform>(viewer)
        .unwrap()
        .translation
        .z += 0.01;
    app.update();
    assert_eq!(image(app.world()), initial);
    app.world_mut()
        .get_mut::<Camera>(viewer)
        .unwrap()
        .viewport
        .as_mut()
        .unwrap()
        .physical_size *= 2;
    app.update();
    assert_ne!(image(app.world()), initial);
    app.world_mut()
        .get_mut::<Transform>(viewer)
        .unwrap()
        .translation
        .x = 4.99;
    app.update();
    assert!(near(app.world()) < 0.01);
    assert_eq!(cameras.single(app.world()).unwrap(), camera);
    assert_eq!(panels.single(app.world()).unwrap(), panel);
    app.world_mut()
        .resource_mut::<RoomViews>()
        .geometry
        .links
        .clear();
    app.update();
    assert_eq!(near(app.world()), 0.15);
    assert!(app.world().get_entity(camera).is_err());
    assert!(app.world().get_entity(panel).is_err());
    assert!(app.world().resource::<RoomViews>().exits.is_empty());
}

#[test]
fn equally_sized_textures_still_prioritise_the_largest_visible_openings() {
    let (mut app, _) = scene();
    let mut links = Vec::new();
    for i in 0..=MAX_VIEWS {
        let mut door = link(Right, Bottom);
        let [entry, exit] = &mut door.door.openings;
        entry.centre.z = i as f32 * 0.3 - 0.6;
        exit.centre.x = 40. + i as f32;
        entry.half.x = 0.06 + i as f32 * 0.01;
        entry.half.y = 0.1;
        exit.half = entry.half;
        links.push(door);
    }
    app.world_mut().resource_mut::<RoomViews>().geometry.links = links;
    app.update();
    let exits = &app.world().resource::<RoomViews>().exits;
    assert_eq!(exits.len(), MAX_VIEWS);
    assert!(exits.iter().all(|point| point.x > 40.));
}

#[test]
fn only_active_in_room_cameras_render_and_pass_count_is_bounded() {
    let (mut app, viewer) = scene();
    let mut cameras = app.world_mut().query_filtered::<(), With<DoorCamera>>();
    app.world_mut().resource_mut::<RoomViews>().geometry.links =
        vec![link(Right, Bottom); MAX_VIEWS + 2];
    app.update();
    assert_eq!(cameras.iter(app.world()).count(), MAX_VIEWS);
    app.world_mut()
        .get_mut::<Transform>(viewer)
        .unwrap()
        .translation
        .x = -5.1;
    app.update();
    assert_eq!(cameras.iter(app.world()).count(), 0);
    app.world_mut()
        .get_mut::<Transform>(viewer)
        .unwrap()
        .translation
        .x = 3.;
    app.world_mut().get_mut::<Camera>(viewer).unwrap().is_active = false;
    app.update();
    assert_eq!(cameras.iter(app.world()).count(), 0);
}

#[test]
fn boom_and_head_offsets_cross_only_inside_the_opening() {
    let link = link(Right, Bottom);
    let mut rooms = room_views(link);
    let face = Vec3::from_array(link.door.openings[0].centre.to_array());
    let source = face - Vec3::X;
    let eye = Transform::from_translation(face + Vec3::X * 0.4).looking_to(Vec3::X, Vec3::Y);
    let mapped = rooms.route_eye(source, eye);
    let exit = Vec3::from_array(link.door.openings[1].centre.to_array());
    assert!(mapped.translation.abs_diff_eq(exit + Vec3::Y * 0.4, 0.0001));
    assert!(mapped.forward().abs_diff_eq(Vec3::Y, 0.0001));
    let raised = Transform::from_translation(eye.translation + Vec3::Y * 1.5);
    assert_eq!(rooms.route_eye(source + Vec3::Y * 1.5, raised), raised);
    let short = Transform::from_translation(face - Vec3::X * 0.4);
    assert_eq!(rooms.route_eye(source, short), short);
}

#[test]
fn a_player_camera_keeps_the_same_heading_and_smooths_in_the_new_room() {
    use blockloom_core::components::CameraView;
    for view in [CameraView::FirstPerson, CameraView::ThirdPerson] {
        crossing_rig(view, link(Right, Front), true);
    }
    for view in [
        CameraView::FirstPerson,
        CameraView::ThirdPerson,
        CameraView::Follow,
    ] {
        for player in [true, false] {
            crossing_rig(view, oblique(), player);
        }
    }
}

fn crossing_rig(view: blockloom_core::components::CameraView, link: Link, player: bool) {
    use crate::engine::{ActorId, CameraRig, InsertEngine};
    use crate::player_camera::BodyFacing;
    use bevy::input::mouse::MouseWheel;
    use blockloom_core::components::{ActorComponent, CameraAttach, CameraView};
    use blockloom_core::player_camera::PlayerCameraSpec;
    use blockloom_core::project::Actor;
    use blockloom_core::scene::Mode;
    let map = link.door.map(Side::A);
    let face = Vec3::from_array(link.door.openings[0].centre.to_array());
    let start = Transform::from_translation(face - Vec3::X * 0.35).looking_to(Vec3::X, Vec3::Y);
    let mut app = App::new();
    let mut actor = Actor::blank("Player", Mode::ThreeD);
    if player {
        actor.components.insert(ActorComponent::PlayerCamera {
            player_camera: PlayerCameraSpec {
                smoothing: 0.5,
                turn_body: true,
                eye_follows_stance: false,
                collision: false,
                ..default()
            },
        });
    }
    let first = view == CameraView::FirstPerson;
    let rig = CameraRig(CameraAttach {
        view,
        offset: if first { [0., 0., -0.65] } else { [0.; 3] },
        distance: 2.,
        pitch: 0.,
        ..default()
    });
    let body = app
        .world_mut()
        .spawn((ActorId(actor.id.clone()), rig, start))
        .id();
    let viewer = app
        .world_mut()
        .spawn((WorldCamera, Transform::default()))
        .id();
    let (_sender, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, Mode::ThreeD);
    engine.running = true;
    engine.rebuild = false;
    engine.project.world.camera.position = [-2., 0., 0.];
    engine.project.world.camera.look_at = [0.; 3];
    engine.entities.insert(actor.id.clone(), body);
    engine.spawned.insert(actor.id.clone(), actor);
    app.insert_engine(engine);
    app.insert_resource(Dimension(Mode::ThreeD))
        .insert_resource(room_views(link))
        .init_resource::<Time>()
        .init_resource::<BodyFacing>()
        .add_message::<MouseWheel>()
        .add_systems(Update, crate::world::drive_camera);
    app.update();
    let pose = |app: &App| *app.world().get::<Transform>(viewer).unwrap();
    let initial = pose(&app);
    // The head crosses before the body. The trailing boom stays in the hall.
    let (eye, direction) = if first {
        (map_point(map, face + Vec3::X * 0.30), rotate(map, Vec3::X))
    } else {
        (start.translation - Vec3::X * 2., Vec3::X)
    };
    assert!(initial.translation.abs_diff_eq(eye, 0.0001));
    assert!(initial.forward().abs_diff_eq(direction, 0.0001));
    let next = Transform {
        translation: face + Vec3::X * 0.04,
        ..start
    };
    let end = mapped(next, map);
    if link.continuous {
        register_history(&mut app);
        let before = start.with_translation(face);
        let receipt = CrossingReceipt {
            transport_work: 0.,
            ordinal: 0,
            incoming: default(),
            outgoing: default(),
            tick: 9,
            revision: 1,
            side: Side::A,
            fraction: 0.9,
            map,
            before,
            after: mapped(before, map),
            linear_bias: Vec3::ZERO,
            angular_bias: Vec3::ZERO,
        };
        let mut doors = Doorways3::default();
        doors.receipts.insert(body, receipt);
        doors.samples.insert(body, vec![(0.2, start), (0.95, end)]);
        app.insert_resource(doors);
        app.world_mut().entity_mut(body).insert(PrevPose(start));
        app.world_mut().run_schedule(FixedPostUpdate);
    }
    // Look and smoothing stay continuous even as the sampled body changes rooms.
    for alpha in [0.2, 0.91, 0.98] {
        let at = if link.continuous {
            let mut rooms = app.world_mut().resource_mut::<RoomViews>();
            rooms.history.begin_frame();
            rooms
                .history
                .sample(
                    body,
                    blockloom_core::physics::Interpolation::Interpolate,
                    end,
                    alpha,
                )
                .unwrap()
        } else {
            end
        };
        *app.world_mut().get_mut::<Transform>(body).unwrap() = at;
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        app.update();
        let after = pose(&app);
        assert!(after.forward().abs_diff_eq(*initial.forward(), 0.0001));
        assert!(after.up().abs_diff_eq(*initial.up(), 0.0001));
        if player {
            assert!(
                after.translation.distance(initial.translation) < 0.1,
                "{initial:?} to {after:?}"
            );
        } else {
            let travel = 0.35 * ((alpha - 0.2) / 0.7).clamp(0., 1.)
                + 0.04 * ((alpha - 0.9) / 0.05).clamp(0., 1.);
            assert!(
                after
                    .translation
                    .abs_diff_eq(eye + direction * travel, 0.0001)
            );
        }
        if link.continuous {
            let facing = app.world().resource::<BodyFacing>();
            let heading = Quat::from_rotation_arc(Vec3::Y, end.rotation * Vec3::Y)
                * Quat::from_rotation_y(facing.1.unwrap());
            assert!((heading * Vec3::NEG_Z).abs_diff_eq(*end.forward(), 0.0001));
            if first && player {
                assert_eq!(facing.0.values().next().copied(), facing.1);
            }
        }
    }
}

#[test]
fn default_room_confinement_preserves_the_opening_and_never_blends_across_the_gap() {
    use crate::engine::{ActorId, CameraRig, InsertEngine};
    use blockloom_core::scene::Mode;
    let mut app = App::new();
    let link = link(Right, Bottom);
    let mut level = Level::default();
    for (i, room) in link.rooms.iter().enumerate() {
        let name = i.to_string();
        let centre = (Vec3::from(room.min) + Vec3::from(room.max)) * 0.5;
        app.world_mut()
            .spawn((ActorId(name.clone()), Transform::from_translation(centre)));
        level.rooms.insert(
            name,
            RoomSpec {
                size: [10.; 2],
                depth: 10.,
                ..default()
            },
        );
    }
    app.insert_resource(room_views(link));
    let (_, incoming) = std::sync::mpsc::channel();
    app.insert_engine(Engine::new(incoming, Mode::ThreeD));
    app.insert_resource(level)
        .init_resource::<Time<Real>>()
        .add_systems(Update, crate::tiles::confine_camera);
    let face = Vec3::from_array(link.door.openings[0].centre.to_array());
    let actor = face - Vec3::X;
    app.world_mut()
        .spawn((CameraRig(default()), Transform::from_translation(actor)));
    let viewer = app
        .world_mut()
        .spawn((
            WorldCamera,
            Transform::IDENTITY,
            Projection::Perspective(default()),
        ))
        .id();
    let mut update = |eye: Vec3| {
        let desired = app
            .world_mut()
            .resource_mut::<RoomViews>()
            .route_eye(actor, Transform::from_translation(eye));
        *app.world_mut().get_mut::<Transform>(viewer).unwrap() = desired;
        app.update();
        app.world_mut()
            .resource_mut::<Time<Real>>()
            .advance_by(std::time::Duration::from_millis(16));
        app.world().get::<Transform>(viewer).unwrap().translation
    };
    let at_rim = face - Vec3::X * 0.01;
    assert!(update(at_rim).abs_diff_eq(at_rim, 0.0001));
    let ahead = face + Vec3::X * 0.03;
    assert!(update(ahead).abs_diff_eq(map_point(link.door.map(Side::A), ahead), 0.0001));
    assert!(update(at_rim).abs_diff_eq(at_rim, 0.0001));
    assert_eq!(update(face + Vec3::Y * 2.).x, 4.7);
}

pub(super) fn oblique() -> Link {
    let mut link = link(Right, Back);
    link.continuous = true;
    link.door = Doorway3::new(
        link.rooms[0],
        link.rooms[1],
        &RoomDoorway3 {
            face: Right,
            to_face: Back,
            continuous: Some(blockloom_core::tilemap::ContinuousPortal {
                rotation: [0., 37., 23.],
                to_rotation: [-15., -8., 13.],
                ..default()
            }),
            ..default()
        },
    )
    .unwrap();
    link.rest = link.door;
    link
}

#[test]
fn a_tilted_lip_extends_room_confinement_only_inside_the_opening() {
    let pair = oblique();
    let mut views = room_views(pair);
    let opening = pair.door.openings[0];
    let centre = Vec3::from(opening.centre.to_array());
    let axes = window::basis(opening);
    let room = pair.rooms[0];
    let at = |offset| centre + axes * Vec3::new(offset, 0., 0.02);
    let eye = at(0.6);
    assert!(!room.contains(eye.to_array()));
    views.route_eye(eye, Transform::from_translation(eye));
    assert!(views.eye_room == Some(room));
    let bounds = views.eye_bounds(room, eye, 0.3);
    assert!(Vec3::from(bounds.confine(eye.to_array(), [0.3; 3])).abs_diff_eq(eye, 0.00001));
    let wide = at(opening.half.x + 0.2);
    views.route_eye(wide, Transform::from_translation(wide));
    assert!(views.eye_room.is_none());
    assert!(views.eye_bounds(room, wide, 0.3) == room);
}

#[test]
fn a_tilted_lip_crops_in_its_own_basis_and_clips_the_wrong_side() {
    let link = oblique();
    let lens = PerspectiveProjection {
        aspect_ratio: 4. / 3.,
        ..default()
    };
    for (side, _) in link.sides() {
        let a = link.door.openings[side as usize];
        let b = link.door.openings[side.other() as usize];
        let center = Vec3::from_array(a.centre.to_array());
        let axes = window::basis(a);
        let offset = Vec3::new(0.65, -0.43, 1.75);
        let spectator = Transform::from_translation(center + axes * offset)
            .looking_at(center + axes.x_axis, axes.y_axis);
        let mut window = Window::new(link.door, side, spectator, &lens, SIZE).unwrap();
        let optical = window.panel;
        window.show_flush_face(side, spectator.translation);
        let parent = lens.get_clip_from_view() * spectator.to_matrix().inverse();
        if side == Side::A {
            let front = axes
                .z_axis
                .dot(optical.translation - window.panel.translation);
            assert!(front > PLANE_EPSILON);
        }
        let destination = |p: Vec3| {
            Vec3::from_array((b.centre + b.right * p.x + b.up * p.y + b.normal * p.z).to_array())
        };
        let clip = window.lens.get_clip_from_view();
        let view = window.eye.to_matrix().inverse();
        for uv in [Vec2::ZERO, Vec2::new(0.3, -0.14), Vec2::new(-0.49, 0.47)] {
            let lip = optical.transform_point(uv.extend(0.));
            let fragment = window.panel.transform_point(uv.extend(0.));
            let drift = parent.project_point3(fragment).xy() - parent.project_point3(lip).xy();
            assert!(drift.length() * 512. < 0.05);
            let hit = axes.transpose() * (lip - center);
            if side == Side::B {
                let at = view.transform_point3(destination(hit));
                assert!(clip.project_point3(at).z < 1.);
            }
            for k in [0.82, 1.25, 2.3] {
                let marker = destination(offset.lerp(hit, k));
                let projected = clip.project_point3(view.transform_point3(marker));
                assert_eq!(projected.z > 1., k < 1.);
                let error = (projected.xy() - 2. * uv).length() * 512.;
                assert!(error < 0.05, "off by {error} px for {side:?}");
            }
        }
        let behind = spectator.with_translation(center - axes.z_axis * 0.05);
        assert!(Window::new(link.door, side, behind, &lens, SIZE).is_none());
    }
}

#[test]
fn continuous_views_release_incompatible_target_histories() {
    let (mut app, viewer) = scene();
    let mut cameras = app.world_mut().query_filtered::<Entity, With<DoorCamera>>();
    let initial = cameras.single(app.world()).unwrap();
    let pair = oblique();
    app.world_mut().resource_mut::<RoomViews>().geometry.links = vec![pair];
    let show = |app: &mut App, side: Side| {
        let face = pair.door.openings[side as usize];
        let centre = Vec3::from_array(face.centre.to_array());
        let basis = window::basis(face);
        *app.world_mut().get_mut::<Transform>(viewer).unwrap() =
            Transform::from_translation(centre + basis.z_axis * 2.)
                .looking_at(centre, basis.y_axis);
        app.update();
    };
    show(&mut app, Side::A);
    let first = cameras.single(app.world()).unwrap();
    assert_ne!(first, initial);
    show(&mut app, Side::A);
    assert_eq!(first, cameras.single(app.world()).unwrap());
    show(&mut app, Side::B);
    let reverse = cameras.single(app.world()).unwrap();
    assert_ne!(first, reverse);
    app.world_mut()
        .resource_mut::<RoomViews>()
        .geometry
        .revision += 1;
    show(&mut app, Side::B);
    assert_ne!(reverse, cameras.single(app.world()).unwrap());
}

#[test]
fn translating_panels_lenses_and_exit_markers_share_the_shuttle_turn() {
    let (mut app, viewer) = scene();
    let mut pair = oblique();
    let [v, w] = [Vec3::new(-0.12, 0.23, 0.1), Vec3::new(0.31, -0.24, 0.07)];
    pair.motion = Some(PortalMotion {
        velocity: v.to_array(),
        to_velocity: w.to_array(),
        ..default()
    });
    let [a, b] = pair.rest.openings;
    let from = Vec3::from_array(a.centre.to_array());
    let to = Vec3::from_array(b.centre.to_array());
    let axes = window::basis(a);
    let eye = from + 2.5 * axes.z_axis;
    *app.world_mut().get_mut::<Transform>(viewer).unwrap() =
        Transform::from_translation(eye).looking_at(from, axes.y_axis);
    app.world_mut().resource_mut::<RoomViews>().geometry.links = vec![pair];
    let mut cameras = app.world_mut().query_filtered::<Entity, With<DoorCamera>>();
    let mut panels = app.world_mut().query_filtered::<Entity, With<DoorPanel>>();
    let mut ids = None;
    for t in [1., 1.25, 1.5, 2., 2.5, 2.75, 3.] {
        let offset = t - 2_f64;
        let displacement = (1.5 - offset * offset * 0.5) as f32;
        let rate = -offset as f32;
        let source = from + v * displacement;
        let target = to + w * displacement;
        app.world_mut()
            .resource_mut::<RoomViews>()
            .geometry
            .sample(t);
        app.update();
        let world = app.world();
        let camera = cameras.single(world).unwrap();
        let panel = panels.single(world).unwrap();
        assert_eq!(*ids.get_or_insert([camera, panel]), [camera, panel]);
        let view = world.resource::<RoomViews>();
        assert_eq!(view.exits.len(), 1);
        assert!(view.exits[0].abs_diff_eq(target, 0.00001));
        let panel = world.get::<Transform>(panel).unwrap();
        let depth = axes.z_axis.dot(source - panel.translation);
        assert!((depth - 2. * PLANE_EPSILON).abs() < 0.00001);
        let mapped = world.get::<Transform>(camera).unwrap();
        let expected = target + rotate(pair.rest.map(Side::A), eye - source);
        assert!(mapped.translation.abs_diff_eq(expected, 0.00001));
        let sample = pair.rest.sample(pair.motion, t);
        assert_eq!(view.geometry.links[0].door, sample.door);
        let velocity = Vec3::from_array(sample.drift(Side::A).linear.to_array());
        assert!(velocity.abs_diff_eq(rate * (w - rotate(pair.rest.map(Side::A), v)), 0.00001));
    }
}

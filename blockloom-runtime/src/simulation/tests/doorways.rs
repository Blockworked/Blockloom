use super::*;
use crate::doorways::DoorProxy;
use crate::engine::{PhysicsPose, PrevPose};
use crate::queries::d2::World2;
use bevy::ecs::system::RunSystemOnce;
use bevy_rapier2d::prelude as rp;
use blockloom_core::components::ActorComponent;
use blockloom_core::physics::query::{
    QueryFilter, QueryOutcome, QueryRequest, QueryService, QueryShape,
};
use blockloom_core::physics::{ColliderShape, ColliderSpec, ContactPhase, RigidbodySpec};
use blockloom_core::scene::{BodyKind, Physics};
use blockloom_core::tilemap::{RoomDoorway, RoomEdge, RoomSpec};

fn rect(id: &str, xy: [f32; 2], size: [f32; 2], kind: BodyKind) -> Actor {
    let mut actor = Actor::new(
        id,
        Visual::Rect {
            size,
            color: "#ffffff".into(),
        },
    );
    actor.id = id.into();
    actor.components.placement_mut().position = [xy[0], xy[1], 0.];
    if kind != BodyKind::None {
        actor.components.set_physics(Physics {
            body: kind,
            friction: 0.,
            restitution: 0.,
            ..default()
        });
    }
    actor
}

// (0, 0) facing right meets (1000, 0) facing down.
fn rooms() -> Project {
    let mut project = Project::starter("Doorways", Mode::TwoD);
    project.world.gravity = [0.; 3];
    project.actors.clear();
    for (id, xy, to) in [("hall", [-200., 0.], "shaft"), ("shaft", [1000., 200.], "")] {
        let mut room = rect(id, xy, [1.; 2], BodyKind::None);
        room.components.insert(ActorComponent::Room {
            room: RoomSpec {
                size: [400.; 2],
                doorway: RoomDoorway {
                    to: to.into(),
                    to_edge: RoomEdge::Bottom,
                    width: 100.,
                    ..default()
                },
                ..default()
            },
        });
        crate::contacts::listen_for_stays(&mut room);
        project.add_actor(room);
    }
    project
}

fn run(project: Project) -> App {
    let mut app = headless_built(project, Mode::TwoD, None);
    app.update();
    app
}

fn entity(app: &App, id: &str) -> Entity {
    app.world().non_send::<Engine>().entities[id]
}

fn proxies(app: &mut App) -> Vec<Entity> {
    app.world_mut()
        .query_filtered::<Entity, With<DoorProxy>>()
        .iter(app.world())
        .collect()
}

fn velocity(app: &mut App, id: &str, v: Vec2) {
    let e = entity(app, id);
    app.world_mut().get_mut::<rp::Velocity>(e).unwrap().linear = v;
}

fn xy(app: &App, e: Entity) -> Vec2 {
    app.world()
        .get::<Transform>(e)
        .unwrap()
        .translation
        .truncate()
}

#[test]
fn kinematic_copy_follows_the_source_and_retires_when_disabled() {
    let mut p = rooms();
    p.add_actor(rect("push", [990., 30.], [8., 20.], BodyKind::Kinematic));
    p.add_actor(rect("far", [1000., 300.], [10.; 2], BodyKind::Static));
    p.add_actor(rect("crate", [-2., 0.], [10.; 2], BodyKind::Dynamic));
    let mut app = run(p);
    app.update();
    let copies = proxies(&mut app);
    assert_eq!(copies.len(), 1);
    let copy = copies[0];
    let source = entity(&app, "push");
    assert_eq!(app.world().get::<DoorProxy>(copy).unwrap().source, source);
    assert_eq!(
        app.world().get::<rp::RigidBody>(copy),
        Some(&rp::RigidBody::KinematicPositionBased)
    );
    assert!(xy(&app, copy).distance(Vec2::new(30., 10.)) < 0.001);
    let turn = app.world().get::<Transform>(copy).unwrap().rotation;
    assert!((turn * Vec3::Y).distance(Vec3::X) < 0.001);
    app.world_mut()
        .get_mut::<PhysicsPose>(source)
        .unwrap()
        .0
        .translation
        .y = 20.;
    app.update();
    assert!(xy(&app, copy).distance(Vec2::new(20., 10.)) < 0.001);
    app.world_mut()
        .entity_mut(source)
        .insert(rp::ColliderDisabled);
    app.update();
    assert!(proxies(&mut app).is_empty());
}

fn split_floor(turned: bool) -> Project {
    let mut p = rooms();
    p.world.gravity = [0., -600., 0.];
    p.add_actor(rect("crate", [-2., 0.], [20.; 2], BodyKind::Dynamic));
    p.add_actor(rect("local", [-40., -15.], [80., 10.], BodyKind::Static));
    p.add_actor(if turned {
        rect("remote", [1015., 40.], [10., 80.], BodyKind::Static)
    } else {
        rect("remote", [40., -15.], [80., 10.], BodyKind::Static)
    });
    if !turned {
        let hall = &mut p.actors[0];
        let mut room = hall.components.room().unwrap().clone();
        room.doorway = default();
        hall.components.insert(ActorComponent::Room { room });
    }
    p
}

#[test]
fn a_stationary_proxy_and_the_local_floor_share_the_load() {
    let mut app = run(split_floor(true));
    for _ in 0..12 {
        app.update();
    }
    let sim = app
        .world_mut()
        .query::<&bevy_rapier2d::plugin::context::RapierContextSimulation>()
        .single(app.world())
        .unwrap();
    let mut loads = Vec::new();
    for pair in sim
        .narrow_phase
        .contact_pairs()
        .filter(|p| p.has_any_active_contact())
    {
        let m = &pair.manifolds()[0];
        assert_eq!(m.data.solver_contacts.len(), 2);
        let loaded = m.points.iter().filter(|p| p.data.impulse > 0.).count();
        assert_eq!(loaded, 1, "{m:?}");
        loads.push(pair.total_impulse_magnitude());
    }
    assert_eq!(loads.len(), 2);
    assert!((loads[0] / loads[1] - 1.).abs() < 0.01, "{loads:?}");
    let engine = app.world().non_send::<Engine>();
    for floor in ["local", "remote"] {
        assert!(engine.contacts.is_touching("crate", floor));
    }
}

#[test]
fn a_planned_floor_keeps_one_contact_across_the_handover() {
    let mut p = rooms();
    p.add_actor(rect("crate", [-4., 0.], [20.; 2], BodyKind::None));
    p.add_actor(rect("floor", [1015., 40.], [10., 80.], BodyKind::None));
    let library = p.physics.materials.clone();
    let scene = p.active_scene_mut();
    scene
        .set_rigidbody("crate", RigidbodySpec::default(), &library)
        .unwrap();
    let shape = |size| ColliderSpec::new(ColliderShape::Rect { size });
    scene
        .add_collider("crate", shape([20.; 2]), &library)
        .unwrap();
    let floor = scene
        .add_collider("floor", shape([10., 80.]), &library)
        .unwrap();
    let mut app = run(p);
    velocity(&mut app, "crate", Vec2::new(120., 0.));
    let mut phases = Vec::new();
    for _ in 0..7 {
        app.update();
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        assert_eq!(engine.contacts.pairs_between("crate", "floor"), 1);
        for event in engine.contacts.deliver(u64::MAX) {
            assert!(event.a.collider == floor || event.b.collider == floor);
            assert!(!event.payload.unwrap().points.is_empty());
            phases.push(event.phase);
        }
    }
    assert!(xy(&app, entity(&app, "crate")).x > 990.);
    assert_eq!(phases[0], ContactPhase::Enter);
    assert!(
        phases[1..].iter().all(|phase| *phase == ContactPhase::Stay),
        "{phases:?}"
    );
}

#[test]
fn first_step_clips_scenery_behind_the_wall_but_keeps_the_remote_face() {
    let mut p = rooms();
    p.add_actor(rect("crate", [-4., 0.], [20.; 2], BodyKind::Dynamic));
    p.add_actor(rect("junk", [8., 0.], [8., 50.], BodyKind::Static));
    p.add_actor(rect("wall", [1000., 11.], [50., 10.], BodyKind::Static));
    p.add_actor(rect("outside", [9., 20.], [10.; 2], BodyKind::Dynamic));
    let mut app = run(p);
    app.update();
    let engine = app.world().non_send::<Engine>();
    assert!(!engine.contacts.is_touching("crate", "junk"));
    assert!(engine.contacts.is_touching("crate", "wall"));
    assert!(!engine.contacts.is_touching("outside", "wall"));
    assert!((xy(&app, entity(&app, "crate")).x + 4.).abs() < 0.01);
}

#[test]
fn centre_crosses_both_ways_with_overshoot_and_world_gravity() {
    let mut p = rooms();
    p.world.gravity = [0., -600., 0.];
    for (id, y) in [("crate", 0.), ("beside", 80.)] {
        p.add_actor(rect(id, [-3., y], [20.; 2], BodyKind::Dynamic));
    }
    let mut app = run(p);
    let body = entity(&app, "crate");
    velocity(&mut app, "crate", Vec2::new(120., 0.));
    velocity(&mut app, "beside", Vec2::new(360., 0.));
    app.update();
    assert!((xy(&app, body).x + 1.).abs() < 0.01);
    assert!((xy(&app, entity(&app, "beside")).x - 3.).abs() < 0.01);
    app.update();
    let pos = xy(&app, body);
    assert!((pos.y - 1.).abs() < 0.01 && pos.x > 1000., "{pos:?}");
    assert_eq!(
        app.world()
            .get::<PrevPose>(body)
            .unwrap()
            .0
            .translation
            .truncate(),
        pos
    );
    let at_exit = QueryRequest::Overlap {
        shape: QueryShape::Ball { radius: 1. },
        at: pos.extend(0.).to_array(),
    };
    assert_eq!(ask(&mut app, at_exit, default()).hits[0].actor, "crate");
    let v = |app: &App| app.world().get::<rp::Velocity>(body).unwrap().linear;
    assert!(
        v(&app).distance(Vec2::new(20., 120.)) < 0.01,
        "{:?}",
        v(&app)
    );
    app.update();
    assert!(v(&app).distance(Vec2::new(20., 110.)) < 0.01);
    velocity(&mut app, "crate", Vec2::new(0., -600.));
    app.update();
    assert!(xy(&app, body).x < 0. && v(&app).x < -600.);
}

fn ask(app: &mut App, request: QueryRequest, filter: QueryFilter) -> QueryOutcome {
    app.world_mut()
        .run_system_once(move |world: World2| world.service().run(&request, &filter, 8))
        .unwrap()
}

#[test]
fn queries_skip_copies_and_rays_continue_in_the_destination_frame() {
    let mut p = rooms();
    p.add_actor(rect("near", [-50., 0.], [10.; 2], BodyKind::Static));
    p.add_actor(rect("wall", [1000., 30.], [20., 10.], BodyKind::Static));
    p.add_actor(rect("junk", [10., 0.], [10.; 2], BodyKind::Static));
    let mut app = run(p);
    app.update();
    assert!(!proxies(&mut app).is_empty());
    for request in [
        QueryRequest::Overlap {
            shape: QueryShape::Ball { radius: 1. },
            at: [30., 0., 0.],
        },
        QueryRequest::Closest {
            point: [30., 0., 0.],
            max_distance: 2.,
        },
        QueryRequest::Cast {
            shape: QueryShape::Ball { radius: 1. },
            from: [20., 0., 0.],
            to: [40., 0., 0.],
        },
    ] {
        assert!(ask(&mut app, request, default()).hits.is_empty());
    }
    let ray = |all| QueryRequest::Ray {
        from: [-100., 0., 0.],
        to: [100., 0., 0.],
        all,
    };
    let hits = ask(&mut app, ray(true), default()).hits;
    assert_eq!(
        hits.iter().map(|h| h.actor.as_str()).collect::<Vec<_>>(),
        ["near", "wall"]
    );
    assert_eq!(ask(&mut app, ray(false), default()).hits[0].actor, "near");
    let wall = &ask(&mut app, ray(false), QueryFilter::as_actor("near")).hits[0];
    assert_eq!(wall.actor, "wall");
    assert!((wall.distance - 125.).abs() < 0.001 && (wall.fraction - 0.625).abs() < 0.001);
    assert!((wall.point[0] - 1000.).abs() < 0.001 && (wall.point[1] - 25.).abs() < 0.001);
    assert!(wall.normal[1] < -0.99 && !wall.started_inside);
}

#[test]
fn rays_from_either_side_hit_the_near_face_of_one_straddling_crate() {
    let mut p = rooms();
    p.add_actor(rect("crate", [-4., 0.], [20.; 2], BodyKind::Dynamic));
    let mut app = run(p);
    app.update();
    for (from, to, distance) in [
        ([-100., 0., 0.], [100., 0., 0.], 86.),
        ([1000., 100., 0.], [1000., -100., 0.], 94.),
        ([1000., 100., 0.], [1000., 2., 0.], 94.),
    ] {
        for all in [false, true] {
            let ray = QueryRequest::Ray { from, to, all };
            let hits = ask(&mut app, ray.clone(), default()).hits;
            assert_eq!(hits.len(), 1, "{hits:?}");
            assert_eq!(hits[0].actor, "crate");
            assert!((hits[0].distance - distance).abs() < 0.001, "{hits:?}");
            assert!(
                ask(&mut app, ray, QueryFilter::as_actor("crate"))
                    .hits
                    .is_empty()
            );
        }
    }
}

#[test]
fn a_kinematic_controller_crosses_without_sweeping_against_solver_copies() {
    let mut p = rooms();
    p.add_actor(rect("walker", [-30., 0.], [10.; 2], BodyKind::Kinematic));
    p.add_actor(rect("wall", [1000., 15.], [40., 10.], BodyKind::Static));
    let mut app = run(p);
    app.update();
    let walker = entity(&app, "walker");
    app.world_mut()
        .entity_mut(walker)
        .insert(rp::KinematicCharacterController {
            translation: Some(Vec2::new(60., 0.)),
            ..default()
        });
    app.update();
    let at = xy(&app, walker);
    assert!(at.distance(Vec2::new(1000., 30.)) < 0.01, "{at:?}");
    app.update();
    assert!(xy(&app, walker).distance(at) < 0.01);
}

#[test]
fn the_sample_paddles_send_the_same_crate_both_ways() {
    let p = blockloom_core::physics::sample::build("doorways", "Relay", Mode::TwoD).unwrap();
    let id = p
        .actors
        .iter()
        .find(|a| a.name == "Crate")
        .unwrap()
        .id
        .clone();
    let mut app = run(p);
    let crate_entity = entity(&app, &id);
    let press = |app: &mut App, key: &str| {
        app.world_mut()
            .non_send_mut::<Engine>()
            .fire(blockloom_core::vm::Event::Key(key.into()));
    };
    app.update();
    press(&mut app, "d");
    for _ in 0..110 {
        app.update();
    }
    let at = xy(&app, crate_entity);
    assert!(at.x > 190. && at.y > -130., "{at:?}");
    press(&mut app, "a");
    press(&mut app, "s");
    for _ in 0..120 {
        app.update();
    }
    let at = xy(&app, crate_entity);
    assert!(at.x < -66. && at.y.abs() < 10., "{at:?}");
}

#[test]
fn a_split_sprite_keeps_one_frame_and_retires_both_quads_on_exit() {
    use crate::sprites::{SpriteFxMaterial, SpriteFxQuad, sync_sprites};
    use bevy::camera::visibility::RenderLayers;
    use bevy::sprite_render::MeshMaterial2d;
    let mut p = rooms();
    p.add_actor(rect("crate", [-4., 0.], [20.; 2], BodyKind::Dynamic));
    let mut app = run(p);
    let actor = entity(&app, "crate");
    app.init_asset::<Image>().init_asset::<SpriteFxMaterial>();
    let image = app
        .world_mut()
        .resource_mut::<Assets<Image>>()
        .add(Image::default());
    app.world_mut().entity_mut(actor).insert(Sprite {
        image,
        custom_size: Some(Vec2::splat(20.)),
        flip_x: true,
        ..default()
    });
    let mut schedule = Schedule::default();
    schedule.add_systems(sync_sprites);
    schedule.run(app.world_mut());
    let mut pieces = app.world_mut().query_filtered::<(Entity, &Transform, &MeshMaterial2d<SpriteFxMaterial>), With<SpriteFxQuad>>();
    let quads: Vec<_> = pieces
        .iter(app.world())
        .map(|(e, t, m)| {
            let fx = app
                .world()
                .resource::<Assets<SpriteFxMaterial>>()
                .get(&m.0)
                .unwrap();
            assert_eq!(fx.shape.w, 1.);
            (e, t.translation.truncate(), fx.opening)
        })
        .collect();
    assert_eq!(quads.len(), 2);
    assert!(app.world().get::<RenderLayers>(actor).is_some());
    assert!(
        quads
            .iter()
            .any(|(_, p, o)| p.length() < 0.001 && o.w == 50.)
    );
    assert!(
        quads
            .iter()
            .any(|(_, p, o)| p.distance(Vec2::new(1004., -4.)) < 0.001 && o.w == -50.)
    );
    schedule.run(app.world_mut());
    assert!(
        quads
            .iter()
            .all(|(e, _, _)| pieces.get(app.world(), *e).is_ok())
    );
    app.world_mut()
        .get_mut::<Transform>(actor)
        .unwrap()
        .translation
        .x = -60.;
    schedule.run(app.world_mut());
    assert!(pieces.iter(app.world()).next().is_none());
    assert!(app.world().get::<RenderLayers>(actor).is_none());
}

#[test]
fn shape_queries_find_only_the_visible_side_of_a_straddling_crate() {
    let mut p = rooms();
    p.add_actor(rect("crate", [-4., 0.], [20.; 2], BodyKind::Dynamic));
    p.add_actor(rect("junk", [4., 0.], [2.; 2], BodyKind::Static));
    let mut app = run(p);
    app.update();
    let at = [1000., 4., 0.];
    let from = [1000., 24., 0.];
    let ball = QueryShape::Ball { radius: 1. };
    for shape in [
        ball.clone(),
        QueryShape::Box {
            half: [1.; 3],
            rotation: [0., 0., 0., 1.],
        },
        QueryShape::Capsule {
            radius: 0.5,
            half_height: 0.5,
            rotation: [0., 0., 0., 1.],
        },
    ] {
        for request in [
            QueryRequest::Overlap {
                shape: shape.clone(),
                at,
            },
            QueryRequest::Cast {
                shape: shape.clone(),
                from: at,
                to: at,
            },
            QueryRequest::Cast {
                shape,
                from,
                to: at,
            },
        ] {
            let hits = ask(&mut app, request.clone(), default()).hits;
            assert_eq!(hits.len(), 1, "{request:?} {hits:?}");
            let hit = &hits[0];
            assert_eq!(hit.actor, "crate");
            if matches!(request, QueryRequest::Cast { from: f, .. } if f == from) {
                assert!(
                    (hit.distance - 17.).abs() < 0.01 && (hit.fraction - 0.85).abs() < 0.001,
                    "{hit:?}"
                );
                assert!(
                    hit.normal[1] > 0.99 && (hit.point[1] - 6.).abs() < 0.01,
                    "{hit:?}"
                );
            } else {
                assert!(hit.started_inside);
            }
            assert!(
                ask(&mut app, request, QueryFilter::as_actor("crate"))
                    .hits
                    .is_empty()
            );
        }
    }
    let closest = QueryRequest::Closest {
        point: from,
        max_distance: 20.,
    };
    let hit = &ask(&mut app, closest.clone(), default()).hits[0];
    assert_eq!(hit.actor, "crate");
    assert!((hit.distance - 18.).abs() < 0.01 && hit.normal[1] > 0.99);
    assert!(
        ask(&mut app, closest, QueryFilter::as_actor("crate"))
            .hits
            .is_empty()
    );
    let behind = QueryRequest::Overlap {
        shape: ball,
        at: [4., 0., 0.],
    };
    let hits = ask(&mut app, behind, default()).hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].actor, "junk");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "needs a graphics adapter"]
fn a_1280_by_720_frame_has_one_crate_to_within_one_pixel() {
    use crate::engine::{Dimension, InsertEngine};
    use bevy::camera::RenderTarget;
    use bevy::render::view::window::screenshot::{Screenshot, ScreenshotCaptured};
    use bevy::window::ExitCondition;
    blockloom_core::init();
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(bevy::render::RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<bevy::winit::WinitPlugin>(),
    );
    crate::sprites::register(&mut app);
    app.init_asset::<crate::materials::GraphMaterial2d>();
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut engine = Engine::new(rx, Mode::TwoD);
    engine.project =
        blockloom_core::physics::sample::build("doorways", "Relay", Mode::TwoD).unwrap();
    app.insert_resource(crate::tiles::Level::seed(&engine.project));
    let mut commands = app.world_mut().commands();
    for a in &engine.project.actors {
        let e = crate::dim2::spawn_actor(&mut commands, a, false).unwrap();
        engine.entities.insert(a.id.clone(), e);
    }
    crate::physics_install::install(&mut commands, &engine.project, &engine.entities);
    app.world_mut().flush();
    app.insert_resource(ClearColor(crate::world::parse_color(
        &engine.project.world.background,
    )));
    app.insert_engine(engine);
    app.insert_resource(Dimension(Mode::TwoD));
    app.add_systems(
        Update,
        (crate::dim2::realize_looks, crate::sprites::sync_sprites).chain(),
    );
    let mut image = Image::new_target_texture(
        1280,
        720,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        None,
    );
    image.texture_descriptor.usage |= bevy::render::render_resource::TextureUsages::COPY_SRC;
    let target = app.world_mut().resource_mut::<Assets<Image>>().add(image);
    let camera = app
        .world_mut()
        .spawn((Camera2d, RenderTarget::from(target.clone())))
        .id();
    while app.plugins_state() == bevy::app::PluginsState::Adding {
        bevy::tasks::tick_global_task_pools_on_main_thread();
    }
    app.finish();
    app.cleanup();
    let capture = |app: &mut App| {
        for _ in 0..12 {
            app.update();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        app.world_mut()
            .spawn(Screenshot::image(target.clone()))
            .observe(move |shot: On<ScreenshotCaptured>| {
                tx.send(shot.image.clone()).unwrap();
            });
        for _ in 0..60 {
            app.update();
            if let Ok(image) = rx.try_recv() {
                return image.try_into_dynamic().unwrap().to_rgb8();
            }
        }
        panic!("the render target never read back");
    };
    let frame = capture(&mut app);
    if let Some(path) = std::env::var_os("BLOCKLOOM_DOORWAY_FRAME") {
        frame.save(path).unwrap();
    }
    let crate_at = |frame: &image::RgbImage, x, y| {
        let [r, g, b] = frame.get_pixel(x, y).0;
        r > 190 && g > 110 && b < 150
    };
    // The hall ends at column 604. The shaft starts above row 520.
    for d in -22..=22 {
        let row: Vec<_> = (550..640)
            .filter(|&x| crate_at(&frame, x, (360 + d) as u32))
            .collect();
        let col: Vec<_> = (455..550)
            .filter(|&y| crate_at(&frame, (836 + d) as u32, y))
            .collect();
        assert!(
            row.len().abs_diff(28) <= 1 && col.len().abs_diff(20) <= 1,
            "{d}: {row:?} {col:?}"
        );
        assert!(row.last().unwrap().abs_diff(603) <= 1 && col.last().unwrap().abs_diff(519) <= 1);
        assert!((row.len() + col.len()).abs_diff(48) <= 1);
    }
    // Cull the actor's room entirely. Its far quad must still reach the camera.
    app.world_mut()
        .get_mut::<Transform>(camera)
        .unwrap()
        .translation
        .x = 700.;
    let far = capture(&mut app);
    assert!(crate_at(&far, 136, 510));
    assert!(!crate_at(&far, 136, 522));
}

#[test]
fn a_follower_never_blends_across_the_space_between_rooms() {
    let mut p = rooms();
    p.add_actor(rect("crate", [-4., 0.], [20.; 2], BodyKind::Dynamic));
    let mut app = run(p);
    let actor = entity(&app, "crate");
    for (from, to, expected) in [
        ([-4., 0.], [-2., 0.], [-4., 0.]),
        ([-2., 0.], [1000., 2.], [1000., 2.]),
        ([1000., 2.], [-6., 0.], [-6., 0.]),
    ] {
        let pose = |[x, y]: [f32; 2]| Transform::from_xyz(x, y, 0.);
        app.world_mut()
            .entity_mut(actor)
            .insert((PrevPose(pose(from)), PhysicsPose(pose(to))));
        app.world_mut()
            .run_system_once(crate::doorways::follow_crossings)
            .unwrap();
        assert_eq!(
            app.world().get::<PrevPose>(actor).unwrap().0,
            pose(expected)
        );
    }
}

#[test]
fn a_nearer_local_hit_wins_and_the_far_part_stops_at_the_jamb() {
    let mut p = rooms();
    p.add_actor(rect("crate", [1000., 4.], [120., 20.], BodyKind::Dynamic));
    p.add_actor(rect("stop", [-15., 0.], [2.; 2], BodyKind::Static));
    let mut app = run(p);
    app.update();
    let from = [-24., 0., 0.];
    for request in [
        QueryRequest::Closest {
            point: from,
            max_distance: 30.,
        },
        QueryRequest::Cast {
            shape: QueryShape::Ball { radius: 1. },
            from,
            to: [-1., 0., 0.],
        },
    ] {
        let hits = ask(&mut app, request.clone(), default()).hits;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].actor, "stop");
        let hits = ask(&mut app, request, QueryFilter::as_actor("stop")).hits;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].actor, "crate");
        assert!(hits[0].normal[0] < -0.99);
    }
    for y in [40., 55.] {
        let at = [-3., y, 0.];
        for request in [
            QueryRequest::Ray {
                from: at,
                to: at,
                all: true,
            },
            QueryRequest::Overlap {
                shape: QueryShape::Ball { radius: 1. },
                at,
            },
        ] {
            let hits = ask(&mut app, request, default()).hits;
            assert_eq!(hits.len(), usize::from(y < 50.), "{hits:?}");
        }
    }
}

fn add_distant_tiles(project: &mut Project, count: usize) {
    for i in 0..count {
        let xy = [-200. - (i % 32) as f32 * 5., (i / 32) as f32 * 5.];
        project.add_actor(rect(&format!("tile{i}"), xy, [4.; 2], BodyKind::Static));
    }
}

#[test]
#[ignore = "timing probe, run alone with --ignored --nocapture"]
fn doorway_sync_cost() {
    use std::time::Instant;
    for count in [0, 128, 1024] {
        let mut project = rooms();
        project.add_actor(rect("crate", [-4., 0.], [20.; 2], BodyKind::Dynamic));
        project.add_actor(rect("floor", [1015., 40.], [10., 80.], BodyKind::Static));
        add_distant_tiles(&mut project, count);
        let mut app = run(project);
        app.update();
        let mut schedule = Schedule::default();
        schedule.add_systems(crate::doorways::sync);
        let world = app.world_mut();
        let mut samples = Vec::new();
        for _ in 0..25 {
            let start = Instant::now();
            for _ in 0..100 {
                schedule.run(world);
            }
            samples.push(start.elapsed().as_secs_f64() * 1e4);
        }
        samples.sort_by(f64::total_cmp);
        println!("{count} distant tiles: median sync {:.2} us", samples[12]);
        assert_eq!(proxies(&mut app).len(), 1);
    }
}

#[test]
#[ignore = "timing probe, run alone with --ignored --nocapture"]
fn doorway_backend_cost() {
    use rp::{PhysicsSet, RapierPhysicsPlugin};
    use std::time::Instant;
    let systems = RapierPhysicsPlugin::<crate::dim2::OneWayHooks>::get_systems;
    for count in [0, 1024] {
        let mut scenes = [false, true].map(|turned| {
            let mut p = split_floor(turned);
            // Keep numerical drift on the frictionless split floor out of the timing comparison.
            for actor in &mut p.actors[2..] {
                actor.components.set_physics(Physics {
                    friction: 0.5,
                    ..actor.physics()
                });
            }
            add_distant_tiles(&mut p, count);
            let mut app = run(p);
            let body = entity(&app, "crate");
            app.world_mut()
                .entity_mut(body)
                .insert(rp::Sleeping::disabled());
            app.update();
            let mut schedule = Schedule::default();
            schedule.set_executor(bevy::ecs::schedule::SingleThreadedExecutor::new());
            schedule.add_systems(
                (
                    crate::doorways::sync,
                    crate::constraints::d2::map_joints,
                    systems(PhysicsSet::SyncBackend),
                    crate::doorways::solve,
                    systems(PhysicsSet::StepSimulation),
                    systems(PhysicsSet::Writeback),
                    crate::doorways::cross,
                    crate::dim2::record_poses,
                )
                    .chain(),
            );
            for _ in 0..30 {
                schedule.run(app.world_mut());
            }
            assert_eq!(proxies(&mut app).len(), if turned { 2 } else { 0 });
            (app, schedule, body, Vec::new())
        });
        for _ in 0..21 {
            for (app, schedule, _, samples) in &mut scenes {
                let start = Instant::now();
                for _ in 0..25 {
                    schedule.run(app.world_mut());
                }
                samples.push(start.elapsed().as_secs_f64() * 40000.);
            }
        }
        let [shared, turned] = scenes.map(|(mut app, _, body, mut samples)| {
            let world = app.world_mut();
            let handle = world.get::<rp::RapierRigidBodyHandle>(body).unwrap().0;
            let bodies = world
                .query::<&rp::RapierRigidBodySet>()
                .single(world)
                .unwrap();
            let body = &bodies.bodies[handle];
            assert!(!body.is_sleeping());
            assert!(
                body.translation().distance(Vec2::new(-2., 0.)) < 0.5,
                "{:?}",
                body.translation()
            );
            let sim = world
                .query::<&rp::RapierContextSimulation>()
                .single(world)
                .unwrap();
            assert_eq!(
                sim.narrow_phase
                    .contact_pairs()
                    .filter(|p| p.has_any_active_contact())
                    .count(),
                2
            );
            samples.sort_by(f64::total_cmp);
            samples[10]
        });
        println!(
            "{count} distant tiles: median Bevy physics step shared {shared:.2} us, turned {turned:.2} us, {:.3}x",
            turned / shared
        );
    }
}

fn pair(a: [f32; 2], b: [f32; 2], masses: [f32; 2], bounce: f32) -> Project {
    let mut p = rooms();
    for (id, at, mass) in [("left", a, masses[0]), ("right", b, masses[1])] {
        let mut body = rect(id, at, [20.; 2], BodyKind::Dynamic);
        body.components.set_physics(Physics {
            mass: Some(mass),
            restitution: bounce,
            ..body.physics()
        });
        p.add_actor(body);
    }
    p
}

fn speed(app: &App, id: &str) -> Vec2 {
    app.world()
        .get::<rp::Velocity>(entity(app, id))
        .unwrap()
        .linear
}

#[test]
fn a_dynamic_impact_transfers_momentum_once_in_either_direction() {
    for (a, b) in [(120., 0.), (0., -120.), (60., -60.)] {
        let mut app = run(pair([-4., 0.], [1000., 16.], [1., 3.], 1.));
        velocity(&mut app, "left", a * Vec2::X);
        velocity(&mut app, "right", b * Vec2::Y);
        app.update();
        let va = speed(&app, "left");
        let vb = speed(&app, "right");
        let mean = (a + 3. * b) / 4.;
        assert!(va.distance((2. * mean - a) * Vec2::X) < 0.1, "{va:?}");
        assert!(vb.distance((2. * mean - b) * Vec2::Y) < 0.1, "{vb:?}");
        assert!(proxies(&mut app).is_empty());
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        let events = engine.contacts.deliver(u64::MAX);
        assert_eq!(events.len(), 1);
        let hit = events[0].seen_by("left").unwrap().payload.unwrap();
        assert!((hit.impulse - (a - b) * 1.5).abs() < 0.1, "{hit:?}");
        assert!(hit.normal[0] > 0.999);
        let other = events[0].seen_by("right").unwrap().payload.unwrap();
        assert!(other.normal[1] < -0.999);
        assert!((other.points[0].point[1] - 6.).abs() < 0.01);
    }
}

#[test]
fn dynamic_push_keeps_one_pair_when_the_trailing_body_crosses() {
    let mut app = run(pair([-4., 0.], [1000., 16.], [1.; 2], 0.));
    velocity(&mut app, "left", Vec2::X * 120.);
    let mut phases = Vec::new();
    for _ in 0..12 {
        app.update();
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        assert_eq!(engine.contacts.pairs_between("left", "right"), 1);
        let events = engine.contacts.deliver(u64::MAX);
        assert_eq!(events.len(), 1);
        phases.push(events[0].phase);
        if phases.len() == 2 {
            assert!(events[0].payload.as_ref().unwrap().impulse < 0.1);
        }
    }
    assert!(xy(&app, entity(&app, "left")).y > 6.);
    assert_eq!(phases[0], ContactPhase::Enter);
    assert!(phases[1..].iter().all(|phase| *phase == ContactPhase::Stay));
    velocity(&mut app, "right", Vec2::Y * 240.);
    for _ in 0..3 {
        app.update();
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        phases.extend(engine.contacts.deliver(u64::MAX).iter().map(|e| e.phase));
    }
    assert_eq!(
        phases.iter().filter(|p| **p == ContactPhase::Exit).count(),
        1
    );
}

#[test]
fn across_the_lip_a_sleeping_target_wakes_and_an_off_centre_hit_spins_it() {
    let mut app = run(pair([-4., 0.], [985., 16.], [1.; 2], 0.));
    let right = entity(&app, "right");
    app.world_mut().entity_mut(right).insert(rp::Sleeping {
        sleeping: true,
        ..default()
    });
    velocity(&mut app, "left", Vec2::X * 120.);
    app.update();
    let v = app.world().get::<rp::Velocity>(right).unwrap();
    assert!(v.linear.y > 10. && v.angular > 0.5, "{v:?}");
    assert!(!app.world().get::<rp::Sleeping>(right).unwrap().sleeping);
    assert!((speed(&app, "left").x + v.linear.y - 120.).abs() < 0.01);
}

#[test]
fn a_fast_crate_hits_before_crossing_and_keeps_the_travel_before_impact() {
    let mut app = run(pair([-13., 0.], [1000., 15.], [1.; 2], 1.));
    velocity(&mut app, "left", Vec2::X * 1200.);
    app.update();
    let left = xy(&app, entity(&app, "left"));
    let right = xy(&app, entity(&app, "right"));
    assert!(
        (left.x + 5.).abs() < 0.05 && (right.y - 27.).abs() < 0.05,
        "{left:?} {right:?}"
    );
    assert!(speed(&app, "right").distance(Vec2::Y * 1200.) < 0.1);
}

#[test]
fn the_jamb_filters_and_sensors_exclude_dynamic_impulses() {
    for case in 0..4 {
        let y = if case == 0 { 65. } else { 0. };
        let mut app = run(pair([-4., y], [1000. - y, 16.], [1.; 2], 0.));
        let right = entity(&app, "right");
        let mut target = app.world_mut().entity_mut(right);
        match case {
            1 => {
                target.insert(rp::CollisionGroups::new(rp::Group::ALL, rp::Group::NONE));
            }
            2 => {
                target.insert(rp::Sensor);
            }
            3 => {
                target.insert(rp::ColliderDisabled);
            }
            _ => {}
        }
        velocity(&mut app, "left", Vec2::X * 60.);
        app.update();
        assert!(
            !app.world()
                .non_send::<Engine>()
                .contacts
                .is_touching("left", "right")
        );
        assert_eq!(speed(&app, "right"), Vec2::ZERO);
        assert_eq!(speed(&app, "left"), Vec2::X * 60.);
    }
}

#[test]
fn a_planned_dynamic_pair_supports_weight_in_the_shafts_frame() {
    let mut p = rooms();
    p.world.gravity = [0., -600., 0.];
    let library = p.physics.materials.clone();
    let mut ids = Vec::new();
    for (id, at) in [("left", [-4., 0.]), ("right", [1000., 16.])] {
        p.add_actor(rect(id, at, [20.; 2], BodyKind::None));
        let scene = p.active_scene_mut();
        scene
            .set_rigidbody(id, RigidbodySpec::default(), &library)
            .unwrap();
        ids.push(
            scene
                .add_collider(
                    id,
                    ColliderSpec::new(ColliderShape::Rect { size: [20.; 2] }),
                    &library,
                )
                .unwrap(),
        );
    }
    let mut app = run(p);
    let left = entity(&app, "left");
    let right = entity(&app, "right");
    app.world_mut()
        .entity_mut(left)
        .insert(rp::LockedAxes::all());
    app.world_mut()
        .entity_mut(right)
        .insert(rp::LockedAxes::ROTATION_LOCKED);
    for tick in 0..180 {
        app.update();
        let y = xy(&app, right).y;
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        assert!((y - 16.).abs() < 0.4, "tick {tick}: {y}");
        assert!(engine.contacts.grounded("right"), "tick {tick}: {y}");
        assert!(!engine.contacts.grounded("left"));
        let events = engine.contacts.deliver(u64::MAX);
        for event in events {
            assert!(ids.contains(&event.a.collider) && ids.contains(&event.b.collider));
            assert_eq!(
                event.phase,
                if tick == 0 {
                    ContactPhase::Enter
                } else {
                    ContactPhase::Stay
                }
            );
        }
    }
}

#[test]
fn a_wide_manifold_is_cut_at_both_jambs() {
    let mut app = run(pair([-4., 0.], [1000., 16.], [1.; 2], 0.));
    for (id, size) in [("left", [10., 80.]), ("right", [80., 10.])] {
        let e = entity(&app, id);
        app.world_mut()
            .entity_mut(e)
            .insert(rp::Collider::cuboid(size[0], size[1]));
    }
    velocity(&mut app, "left", Vec2::X * 120.);
    app.update();
    let mut engine = app.world_mut().non_send_mut::<Engine>();
    let events = engine.contacts.deliver(u64::MAX);
    let hit = events[0].seen_by("left").unwrap().payload.unwrap();
    assert_eq!(hit.points.len(), 2);
    for point in hit.points {
        assert!((point.point[1].abs() - 50.).abs() < 0.01);
    }
}

#[test]
fn distant_scenery_rechecks_shape_scale_and_the_opening() {
    let mut p = rooms();
    p.add_actor(rect("wall", [1000., 120.], [10.; 2], BodyKind::Static));
    let mut app = run(p);
    let wall = entity(&app, "wall");
    let shaft = entity(&app, "shaft");
    app.update();
    assert!(proxies(&mut app).is_empty());

    // Exercise edits before Rapier updates its shape or its spatial index.
    let mut schedule = Schedule::default();
    schedule.add_systems(crate::doorways::sync);
    schedule.run(app.world_mut());
    let scale = rp::ColliderScale::Absolute(Vec2::new(1., 5.));
    app.world_mut().entity_mut(wall).insert(scale);
    schedule.run(app.world_mut());
    assert_eq!(proxies(&mut app).len(), 1);
    app.world_mut()
        .entity_mut(wall)
        .remove::<rp::ColliderScale>();
    schedule.run(app.world_mut());
    assert!(proxies(&mut app).is_empty());

    app.world_mut()
        .entity_mut(wall)
        .insert(rp::Collider::ball(25.));
    schedule.run(app.world_mut());
    assert_eq!(proxies(&mut app).len(), 1);
    app.world_mut()
        .entity_mut(wall)
        .insert(rp::Collider::ball(5.));
    schedule.run(app.world_mut());
    assert!(proxies(&mut app).is_empty());

    app.world_mut()
        .get_mut::<Transform>(shaft)
        .unwrap()
        .translation
        .y += 30.;
    schedule.run(app.world_mut());
    assert_eq!(proxies(&mut app).len(), 1);
}

#[test]
fn edited_links_deduplicate_and_retire_cached_proxies() {
    use crate::tiles::Level;
    let mut p = rooms();
    p.add_actor(rect("wall", [1000., 30.], [10.; 2], BodyKind::Static));
    let mut app = run(p);
    let mut schedule = Schedule::default();
    schedule.add_systems(crate::doorways::sync);
    let edit = |app: &mut App, id: &str, doorway| {
        app.world_mut()
            .resource_mut::<Level>()
            .rooms
            .get_mut(id)
            .unwrap()
            .doorway = doorway;
    };
    schedule.run(app.world_mut());
    let original = proxies(&mut app);
    assert_eq!(original.len(), 1);
    edit(
        &mut app,
        "shaft",
        RoomDoorway {
            to: "hall".into(),
            edge: RoomEdge::Bottom,
            to_edge: RoomEdge::Right,
            width: 100.,
            ..default()
        },
    );
    schedule.run(app.world_mut());
    assert_eq!(proxies(&mut app), original);
    edit(&mut app, "hall", RoomDoorway::default());
    schedule.run(app.world_mut());
    assert_eq!(proxies(&mut app).len(), 1);
    edit(&mut app, "shaft", RoomDoorway::default());
    schedule.run(app.world_mut());
    assert!(proxies(&mut app).is_empty());
}

#[test]
fn a_cached_child_follows_its_current_parent_and_survives_row_changes() {
    let mut app = run(rooms());
    let mut schedule = Schedule::default();
    schedule.add_systems(crate::doorways::sync);
    let far = app
        .world_mut()
        .spawn(Transform::from_xyz(1000., 300., 0.))
        .id();
    let near = app
        .world_mut()
        .spawn(Transform::from_xyz(1000., 30., 0.))
        .id();
    let child = |parent| {
        (
            ChildOf(parent),
            Transform::default(),
            rp::Collider::ball(5.),
        )
    };
    let first = app.world_mut().spawn(child(far)).id();
    let second = app.world_mut().spawn(child(near)).id();
    let sources = |app: &mut App| {
        proxies(app)
            .into_iter()
            .map(|e| app.world().get::<DoorProxy>(e).unwrap().source)
            .collect::<Vec<_>>()
    };
    schedule.run(app.world_mut());
    schedule.run(app.world_mut());
    assert_eq!(sources(&mut app), [second]);

    // Removing the first collider moves a different, unchanged collider into its row.
    app.world_mut().entity_mut(first).insert(rp::Sensor);
    schedule.run(app.world_mut());
    assert_eq!(sources(&mut app), [second]);
    app.world_mut().entity_mut(second).insert(ChildOf(far));
    schedule.run(app.world_mut());
    assert!(sources(&mut app).is_empty());
    app.world_mut().entity_mut(second).insert(ChildOf(near));
    schedule.run(app.world_mut());
    assert_eq!(sources(&mut app), [second]);

    app.world_mut()
        .get_mut::<Transform>(near)
        .unwrap()
        .translation
        .y = 300.;
    schedule.run(app.world_mut());
    assert!(sources(&mut app).is_empty());
    app.world_mut()
        .get_mut::<Transform>(near)
        .unwrap()
        .translation
        .y = 50.;
    schedule.run(app.world_mut());
    assert_eq!(sources(&mut app), [second]);
    app.world_mut()
        .entity_mut(near)
        .insert(rp::RigidBodyDisabled);
    schedule.run(app.world_mut());
    assert!(sources(&mut app).is_empty());
    app.world_mut()
        .entity_mut(near)
        .remove::<rp::RigidBodyDisabled>();
    schedule.run(app.world_mut());
    assert_eq!(sources(&mut app), [second]);
}

#[test]
fn a_cached_proxy_tracks_material_shape_and_room_changes() {
    let mut p = rooms();
    p.add_actor(rect("wall", [1000., 30.], [10.; 2], BodyKind::Static));
    let mut app = run(p);
    app.update();
    let proxy = proxies(&mut app)[0];
    let wall = entity(&app, "wall");
    let shaft = entity(&app, "shaft");
    app.world_mut()
        .entity_mut(wall)
        .insert((rp::Friction::coefficient(0.95), rp::Collider::ball(7.)));
    app.world_mut()
        .get_mut::<PhysicsPose>(shaft)
        .unwrap()
        .0
        .translation
        .x += 12.;
    app.update();
    assert_eq!(proxies(&mut app), [proxy]);
    assert!((xy(&app, proxy).y - 12.).abs() < 0.01);
    assert_eq!(
        app.world().get::<rp::Friction>(proxy).unwrap().coefficient,
        0.95
    );
    assert_eq!(
        app.world()
            .get::<rp::Collider>(proxy)
            .unwrap()
            .as_ball()
            .unwrap()
            .radius(),
        7.
    );
}

#[test]
fn disabling_a_straddler_releases_only_the_doorway_hook() {
    let mut p = rooms();
    p.add_actor(rect("crate", [-4., 0.], [20.; 2], BodyKind::Dynamic));
    let mut app = run(p);
    let id = entity(&app, "crate");
    let filter = rp::ActiveHooks::FILTER_CONTACT_PAIRS;
    app.world_mut().entity_mut(id).insert(filter);
    app.update();
    let clipped = filter | rp::ActiveHooks::MODIFY_SOLVER_CONTACTS;
    assert_eq!(app.world().get::<rp::ActiveHooks>(id), Some(&clipped));
    app.world_mut().entity_mut(id).insert(rp::ColliderDisabled);
    app.update();
    assert_eq!(app.world().get::<rp::ActiveHooks>(id), Some(&filter));
    app.world_mut()
        .entity_mut(id)
        .remove::<rp::ColliderDisabled>();
    app.update();
    assert_eq!(app.world().get::<rp::ActiveHooks>(id), Some(&clipped));
}

#[test]
fn a_body_leaving_the_lip_gives_rapier_its_contact_cache_back() {
    let mut p = rooms();
    p.add_actor(rect("crate", [-4., 0.], [20.; 2], BodyKind::Dynamic));
    let mut app = run(p);
    let id = entity(&app, "crate");
    let flags = rp::ActiveHooks::FILTER_CONTACT_PAIRS;
    app.world_mut().entity_mut(id).insert(flags);
    velocity(&mut app, "crate", -Vec2::X * 600.);
    app.update();
    assert_eq!(
        *app.world().get::<rp::ActiveHooks>(id).unwrap(),
        flags | rp::ActiveHooks::MODIFY_SOLVER_CONTACTS
    );
    app.update();
    assert_eq!(*app.world().get::<rp::ActiveHooks>(id).unwrap(), flags);
}

#[test]
fn sliding_impact_matches_a_shared_room_with_friction() {
    let mut outcomes = Vec::new();
    for turned in [false, true] {
        let (a, b) = if turned {
            ([-4., 0.], [1000., 16.])
        } else {
            ([-204., 0.], [-184., 0.])
        };
        let mut app = run(pair(a, b, [1.; 2], 0.));
        for name in ["left", "right"] {
            let e = entity(&app, name);
            app.world_mut().entity_mut(e).insert((
                rp::LockedAxes::ROTATION_LOCKED,
                rp::Friction::coefficient(0.5),
            ));
        }
        velocity(&mut app, "left", Vec2::new(120., 30.));
        app.update();
        let right = speed(&app, "right");
        outcomes.push([
            speed(&app, "left"),
            if turned {
                Vec2::new(right.y, -right.x)
            } else {
                right
            },
        ]);
    }
    for i in [0, 1] {
        assert!(outcomes[0][i].distance(outcomes[1][i]) < 1., "{outcomes:?}");
        assert!(outcomes[1][i].distance(Vec2::new(60., 15.)) < 0.01);
    }
}

fn stack(count: usize) -> App {
    let mut p = rooms();
    p.world.gravity = [0., -600., 0.];
    p.add_actor(rect("stop", [-24., 0.], [20., 80.], BodyKind::Static));
    p.add_actor(rect("base", [-4., 0.], [20.; 2], BodyKind::Dynamic));
    for i in 0..count {
        p.add_actor(rect(
            &format!("box{i}"),
            [1000., 16. + i as f32 * 20.],
            [20.; 2],
            BodyKind::Dynamic,
        ));
    }
    let mut app = run(p);
    let base = entity(&app, "base");
    app.world_mut()
        .entity_mut(base)
        .insert((rp::GravityScale(0.), rp::LockedAxes::ROTATION_LOCKED));
    app
}

#[test]
fn a_local_wall_supports_a_stack_through_a_turned_room() {
    let mut app = stack(5);
    let base = entity(&app, "base");
    let bottom = entity(&app, "box0");
    let top = entity(&app, "box4");
    for tick in 0..360 {
        app.update();
        let (x, y, height) = (xy(&app, base).x, xy(&app, bottom).y, xy(&app, top).y);
        assert!(
            (x + 4.).abs() < 0.5 && (y - 16.).abs() < 1. && (height - 96.).abs() < 2.,
            "tick {tick}: {x} {y} {height}"
        );
        assert!(
            app.world()
                .non_send::<Engine>()
                .contacts
                .is_touching("base", "box0"),
            "tick {tick}"
        );
    }
    assert!(speed(&app, "box4").length() < 1.);
}

fn linked_pair(
    a: [f32; 2],
    b: [f32; 2],
    spec: blockloom_core::physics::joints::ConstraintSpec,
) -> Project {
    let mut p = rooms();
    let library = p.physics.materials.clone();
    for (id, at) in [("left", a), ("right", b)] {
        p.add_actor(rect(id, at, [16.; 2], BodyKind::None));
        let scene = p.active_scene_mut();
        scene
            .set_rigidbody(id, RigidbodySpec::default(), &library)
            .unwrap();
        scene
            .add_collider(
                id,
                ColliderSpec::new(ColliderShape::Rect { size: [16.; 2] }),
                &library,
            )
            .unwrap();
    }
    p.active_scene_mut()
        .add_constraint(
            "left",
            blockloom_core::physics::joints::ConstraintSpec {
                name: "link".into(),
                target: "right".into(),
                ..spec
            },
            &library,
        )
        .unwrap();
    p
}

fn unfolded(xy: Vec2) -> Vec2 {
    if xy.x > 500. {
        Vec2::new(xy.y, 1000. - xy.x)
    } else {
        xy
    }
}

#[test]
fn a_fixed_joint_keeps_its_span_as_each_end_crosses() {
    for start_split in [false, true] {
        let mut app = run(linked_pair(
            if start_split { [-12., 0.] } else { [-32., 0.] },
            if start_split { [1000., 8.] } else { [-12., 0.] },
            default(),
        ));
        let left = entity(&app, "left");
        let right = entity(&app, "right");
        velocity(&mut app, "left", Vec2::X * 120.);
        velocity(
            &mut app,
            "right",
            if start_split { Vec2::Y } else { Vec2::X } * 120.,
        );
        for tick in 0..48 {
            if tick == 24 {
                for name in ["left", "right"] {
                    velocity(&mut app, name, Vec2::NEG_Y * 120.);
                }
            }
            app.update();
            let a = unfolded(xy(&app, left));
            let b = unfolded(xy(&app, right));
            assert!(
                (b - a).distance(Vec2::X * 20.) < 0.1,
                "tick {tick}: {a:?} {b:?}"
            );
            let report = blockloom_core::physics::joints::status("left", "link").unwrap();
            assert!(report.position.abs() < 0.1, "tick {tick}: {report:?}");
            if tick == 23 {
                assert!(a.x > 10.);
            }
        }
        assert!(xy(&app, left).x < 0.);
    }
}

#[test]
#[ignore = "timing probe, run alone with --ignored --nocapture"]
fn doorway_pair_cost() {
    use std::time::Instant;
    for count in [1, 32, 128] {
        let mut p = rooms();
        let size = 90. / count as f32;
        for i in 0..count {
            let offset = -45. + size * (i as f32 + 0.5);
            for (id, at) in [("a", [-4., offset]), ("b", [1000. - offset, 16.])] {
                let dims = if id == "a" {
                    [20., size * 0.8]
                } else {
                    [size * 0.8, 20.]
                };
                p.add_actor(rect(&format!("{id}{i}"), at, dims, BodyKind::Dynamic));
            }
        }
        let mut app = run(p);
        for i in 0..count {
            for prefix in ["a", "b"] {
                let id = entity(&app, &format!("{prefix}{i}"));
                app.world_mut()
                    .entity_mut(id)
                    .insert(rp::Sleeping::disabled());
            }
        }
        app.update();
        // Keep both sides at rest and awake to include all constraint passes in every sample.
        let mut schedule = Schedule::default();
        schedule.set_executor(bevy::ecs::schedule::SingleThreadedExecutor::new());
        schedule.add_systems(
            (
                crate::doorways::sync,
                crate::doorways::solve,
                rp::RapierPhysicsPlugin::<crate::dim2::OneWayHooks>::get_systems(
                    rp::PhysicsSet::StepSimulation,
                ),
                crate::doorways::cross,
            )
                .chain(),
        );
        let world = app.world_mut();
        let mut samples = Vec::new();
        for _ in 0..21 {
            let start = Instant::now();
            for _ in 0..50 {
                schedule.run(world);
            }
            samples.push(start.elapsed().as_secs_f64() * 20000.);
        }
        samples.sort_by(f64::total_cmp);
        assert_eq!(
            world
                .resource::<crate::doorways::Doorways>()
                .contacts
                .current
                .len(),
            count
        );
        let bodies = world
            .query::<&rp::RapierRigidBodySet>()
            .single(world)
            .unwrap();
        assert_eq!(
            bodies
                .bodies
                .iter()
                .filter(|(_, b)| b.is_dynamic() && !b.is_sleeping())
                .count(),
            2 * count
        );
        println!(
            "{count} pairs: median doorway systems plus Rapier step {:.2} us",
            samples[10]
        );
    }
}

#[test]
fn a_distance_limit_pulls_both_ends_and_reports_the_unfolded_span() {
    use blockloom_core::physics::joints::{self, ConstraintKind, ConstraintSpec};
    let mut app = run(linked_pair(
        [-10., 0.],
        [1000., 10.],
        ConstraintSpec {
            kind: ConstraintKind::Distance,
            auto_configure: false,
            max_distance: 20.,
            ..default()
        },
    ));
    velocity(&mut app, "left", Vec2::NEG_X * 60.);
    for tick in 0..8 {
        app.update();
        let report = joints::status("left", "link").unwrap();
        let a = xy(&app, entity(&app, "left"));
        let b = xy(&app, entity(&app, "right"));
        assert!(
            (unfolded(b).distance(a) - 20.).abs() < 0.3,
            "tick {tick}: {a:?} {b:?}"
        );
        assert!(
            (report.position - 20.).abs() < 0.3,
            "tick {tick}: {report:?}"
        );
        assert!((speed(&app, "left").x + speed(&app, "right").y + 60.).abs() < 0.05);
    }
    assert!(speed(&app, "right").y < -25.);
}

#[test]
fn a_jointed_stack_transmits_load_and_releases_on_break() {
    use blockloom_core::physics::joints;
    let mut p = linked_pair([-8., 0.], [1000., 8.], default());
    p.world.gravity = [0., -600., 0.];
    let mut app = run(p);
    let left = entity(&app, "left");
    let right = entity(&app, "right");
    app.world_mut()
        .entity_mut(left)
        .insert(rp::LockedAxes::all());
    for _ in 0..15 {
        app.update();
    }
    assert!((xy(&app, right).y - 8.).abs() < 0.1);
    let status = joints::status("left", "link").unwrap();
    assert!(status.force > 1. && status.position < 0.1, "{status:?}");
    assert!(
        !app.world()
            .non_send::<Engine>()
            .contacts
            .is_touching("left", "right")
    );
    joints::run_op("left", "break|link", 0.).unwrap();
    app.update();
    assert!(joints::status("left", "link").unwrap().broken);
    velocity(&mut app, "right", Vec2::Y * 180.);
    for _ in 0..5 {
        app.update();
    }
    assert!(xy(&app, right).y > 16.);
}

#[test]
fn a_slider_keeps_its_motor_and_limits_in_the_target_frame() {
    use blockloom_core::physics::joints::{self, ConstraintKind, ConstraintSpec, Limit};
    let mut app = run(linked_pair(
        [-16., 0.],
        [1000., 12.],
        ConstraintSpec {
            kind: ConstraintKind::Slider,
            limit: Limit {
                enabled: true,
                min: -5.,
                max: 5.,
            },
            ..default()
        },
    ));
    let right = entity(&app, "right");
    app.world_mut()
        .entity_mut(right)
        .insert(rp::LockedAxes::all());
    app.update();
    joints::run_op("left", "motor speed|link", 60.).unwrap();
    for _ in 0..50 {
        app.update();
    }
    let a = xy(&app, entity(&app, "left"));
    let status = joints::status("left", "link").unwrap();
    assert!(
        (a.x + 11.).abs() < 0.3 && a.y.abs() < 0.01,
        "{a:?} {status:?}"
    );
    assert!((status.position - 5.).abs() < 0.3, "{status:?}");
}

#[test]
fn a_removed_or_filtered_pair_leaves_no_solver_edge() {
    let mut app = run(pair([-4., 0.], [1000., 16.], [1.; 2], 0.));
    app.update();
    let right = entity(&app, "right");
    let count = |app: &mut App| {
        app.world_mut()
            .query::<&rp::RapierContextJoints>()
            .single(app.world())
            .unwrap()
            .impulse_joints
            .len()
    };
    assert_eq!(count(&mut app), 1);
    app.world_mut().entity_mut(right).insert(rp::Sensor);
    app.update();
    assert_eq!(count(&mut app), 0);
    app.world_mut().entity_mut(right).remove::<rp::Sensor>();
    app.update();
    assert_eq!(count(&mut app), 1);
    app.world_mut()
        .entity_mut(right)
        .insert(rp::RigidBodyDisabled);
    app.update();
    assert_eq!(count(&mut app), 0);
}

fn add_loft(p: &mut Project) {
    let shaft = p.actor_mut("shaft").unwrap();
    shaft.components.placement_mut().position[1] = 20.;
    shaft.components.insert(ActorComponent::Room {
        room: RoomSpec {
            size: [400., 40.],
            doorway: RoomDoorway {
                to: "loft".into(),
                edge: RoomEdge::Top,
                to_edge: RoomEdge::Bottom,
                width: 100.,
                ..default()
            },
            ..default()
        },
    });
    let mut loft = rect("loft", [2000., 200.], [1.; 2], BodyKind::None);
    loft.components.insert(ActorComponent::Room {
        room: RoomSpec {
            size: [400.; 2],
            ..default()
        },
    });
    p.add_actor(loft);
}

#[test]
fn a_three_room_stack_wakes_when_its_support_leaves() {
    let mut p = rooms();
    add_loft(&mut p);
    p.world.gravity = [0., -600., 0.];
    p.add_actor(rect("stop", [-24., 0.], [20., 80.], BodyKind::Static));
    for (id, at) in [
        ("base", [-4., 0.]),
        ("low", [1000., 16.]),
        ("high", [1000., 36.]),
        ("top", [2000., 16.]),
    ] {
        p.add_actor(rect(id, at, [20.; 2], BodyKind::Dynamic));
    }
    let mut app = run(p);
    let base = entity(&app, "base");
    let top = entity(&app, "top");
    app.world_mut()
        .entity_mut(base)
        .insert((rp::GravityScale(0.), rp::LockedAxes::ROTATION_LOCKED));
    for tick in 0..180 {
        app.update();
        let y = xy(&app, top).y;
        assert!((y - 16.).abs() < 1.5, "tick {tick}: {y}");
        let engine = app.world().non_send::<Engine>();
        for (a, b) in [("base", "low"), ("low", "high"), ("high", "top")] {
            assert!(engine.contacts.is_touching(a, b), "tick {tick}: {a} {b}");
        }
    }
    app.world_mut()
        .entity_mut(base)
        .insert(rp::RigidBodyDisabled);
    for _ in 0..10 {
        app.update();
    }
    assert!(speed(&app, "top").y < -40., "{:?}", speed(&app, "top"));
}

#[test]
fn unchanged_poses_still_pick_up_shape_and_surface_edits() {
    let mut app = run(pair([-4., 0.], [1000., 16.], [1.; 2], 0.));
    let right = entity(&app, "right");
    app.update();
    app.update();
    app.world_mut()
        .entity_mut(right)
        .insert(rp::Collider::ball(3.));
    app.update();
    assert!(
        !app.world()
            .non_send::<Engine>()
            .contacts
            .is_touching("left", "right")
    );
    app.world_mut().entity_mut(right).insert((
        rp::Collider::cuboid(10., 10.),
        rp::Restitution {
            coefficient: 1.,
            combine_rule: rp::CoefficientCombineRule::Max,
        },
    ));
    velocity(&mut app, "left", Vec2::X * 60.);
    app.update();
    assert!(speed(&app, "right").distance(Vec2::Y * 60.) < 0.1);
}

#[test]
fn a_turned_hinge_reports_rotation_without_counting_the_room_turn() {
    use blockloom_core::physics::joints::{self, ConstraintKind, ConstraintSpec};
    let mut app = run(linked_pair(
        [-10., 0.],
        [1000., 10.],
        ConstraintSpec::of(ConstraintKind::Hinge, Mode::TwoD),
    ));
    let left = entity(&app, "left");
    let right = entity(&app, "right");
    app.world_mut()
        .entity_mut(right)
        .insert(rp::LockedAxes::all());
    app.world_mut()
        .get_mut::<rp::Velocity>(left)
        .unwrap()
        .angular = 1.;
    for _ in 0..30 {
        app.update();
        let report = joints::status("left", "link").unwrap();
        let rotation = app.world().get::<PhysicsPose>(left).unwrap().0.rotation;
        let angle = rotation.to_euler(EulerRot::ZYX).0.to_degrees();
        let speed = app
            .world()
            .get::<rp::Velocity>(left)
            .unwrap()
            .angular
            .to_degrees();
        assert!(
            (report.position - angle).abs() < 0.01,
            "{report:?} angle {angle}"
        );
        assert!(
            (report.speed - speed).abs() < 0.1 && speed > 50.,
            "{report:?} speed {speed}"
        );
    }
    assert!(xy(&app, left).distance(Vec2::new(-10., 0.)) < 0.1);
}

#[test]
fn a_joint_can_start_two_openings_apart_and_reunite_in_the_loft() {
    let mut p = linked_pair([-10., 0.], [2000., 10.], default());
    add_loft(&mut p);
    let mut app = run(p);
    velocity(&mut app, "left", Vec2::X * 120.);
    velocity(&mut app, "right", Vec2::Y * 120.);
    for tick in 0..36 {
        app.update();
        let a = xy(&app, entity(&app, "left"));
        let b = xy(&app, entity(&app, "right"));
        let x = if a.x > 1500. {
            a.y + 40.
        } else {
            unfolded(a).x
        };
        assert!(
            (b.y + 40. - x - 60.).abs() < 0.1,
            "tick {tick}: {a:?} {b:?}"
        );
        if tick == 35 {
            assert!((a.x - 2000.).abs() < 0.1);
        }
    }
}

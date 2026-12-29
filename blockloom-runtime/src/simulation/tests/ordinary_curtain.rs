//! The shipped game VM, authored actors and the same fixed schedules as Play.
mod calibration;
mod cost;
mod loads;
mod ribbon_lab;
mod unfolded;
use super::*;
use crate::cloth::Surface;
use crate::doorways3::Doorways3;
use crate::engine::PhysicsPose;
use bevy_rapier3d::{
    prelude as rp,
    rapier::parry::{query::PointQuery, shape::Triangle},
};
use blockloom_core::{
    components::ActorComponent, pack::GamePack, physics::cloth::DeformableSurface,
};
use std::path::PathBuf;

fn play(p: Project) -> App {
    let mut app = headless_built(p, Mode::ThreeD, None);
    app.update();
    app
}

fn advance(app: &mut App) {
    app.update();
    let doors = app.world().resource::<Doorways3>();
    assert!(doors.stopped.is_none(), "{:?}", doors.stopped);
}

fn who(app: &App, id: &str) -> Entity {
    app.world().non_send::<Engine>().entities[id]
}

fn pose(app: &App, id: &str) -> Transform {
    app.world().get::<PhysicsPose>(who(app, id)).unwrap().0
}

fn surface<'a>(app: &'a App, id: &str) -> &'a Surface {
    app.world().get::<Surface>(who(app, id)).unwrap()
}

fn frame<'a>(app: &'a App, id: &str) -> &'a crate::cloth::Frame {
    surface(app, id)
        .frame
        .as_deref()
        .expect("surface must have completed a physics step")
}

fn curtain(spec: DeformableSurface) -> Actor {
    let mut a = Actor::blank("Cloth", Mode::ThreeD);
    a.id = "cloth".into();
    a.components
        .insert(ActorComponent::DeformableSurface { surface: spec });
    a
}

fn one(spec: DeformableSurface) -> Project {
    let mut p = Project::starter("Material", Mode::ThreeD);
    p.physics.stamp();
    p.actors.clear();
    p.add_actor(curtain(spec));
    p
}

fn strain(s: &DeformableSurface, points: &[Vec3]) -> f32 {
    let [u, v] = s.grid;
    let mut peak = 0_f32;
    for i in 0..u * v {
        for (enabled, j) in [
            (i % v + 1 < v, i + 1),
            (i / v + 1 < u, i + v),
            (i % v + 1 < v && i / v + 1 < u, i + v + 1),
            (i % v > 0 && i / v + 1 < u, i + v - 1),
        ] {
            if !enabled {
                continue;
            }
            let rest = Vec3::from_array(s.rest(i)).distance(s.rest(j).into());
            peak = peak.max((points[i as usize].distance(points[j as usize]) / rest - 1.).abs());
        }
    }
    peak
}

fn sphere_depth(faces: &[[u32; 3]], points: &[Vec3], center: Vec3, radius: f32) -> f32 {
    faces
        .iter()
        .map(|f| {
            let [a, b, c] = f.map(|i| points[i as usize]);
            radius - Triangle::new(a, b, c).distance_to_local_point(center, false)
        })
        .fold(0., f32::max)
}

#[test]
fn basic_curtain_has_one_owner_and_updates_free_particles() {
    let mut p = one(default());
    p.world.gravity = [0., -9.81, 0.];
    let mut app = play(p);
    for _ in 0..10 {
        advance(&mut app);
    }
    let actor = who(&app, "cloth");
    assert!(!app.world().entity(actor).contains::<rp::RigidBody>());
    assert!(!app.world().entity(actor).contains::<rp::Collider>());
    let f = frame(&app, "cloth");
    assert_eq!(f.tick, 10);
    assert!(f.current[9].y < -0.95);
    assert!(strain(&surface(&app, "cloth").spec, &f.current) < 0.05);
    assert!(f.current[0].distance(Vec3::new(-0.475, 0., 0.)) < 0.0001);
}

#[test]
#[ignore = "generate the cloth_lab example and set BLOCKLOOM_CLOTH_FIXTURES"]
fn canvas_test_plays_through_press_rail_and_withdrawal() {
    blockloom_core::init();
    let dir = PathBuf::from(std::env::var_os("BLOCKLOOM_CLOTH_FIXTURES").unwrap());
    let pack = GamePack::read(&dir.join("game.pack")).unwrap();
    let [sheet, other, probe, rail] = ["Canvas", "Reference", "Probe", "Rail"].map(|name| {
        pack.project
            .actors
            .iter()
            .find(|a| a.name == name)
            .unwrap()
            .id
            .clone()
    });
    let mut app = play(pack.project);
    let (mut peak, mut depth, mut error, mut most, mut moved) =
        (0_f32, 0_f32, 0_f32, 0_usize, 0_f32);
    let spec = surface(&app, &sheet).spec.clone();
    let faces = spec.triangles();
    let original = pose(&app, &sheet).translation;
    let rest = pose(&app, &rail).translation;
    let mut strains = Vec::new();
    let mut previous = None;
    let mut pushed = false;
    for t in 0..660 {
        let key = match t {
            60 => Some("p"),
            210 => Some("m"),
            464 => Some("w"),
            _ => None,
        };
        if let Some(key) = key {
            app.world_mut()
                .non_send_mut::<Engine>()
                .fire(blockloom_core::vm::Event::Key(key.into()));
        }
        advance(&mut app);
        let active = frame(&app, &sheet);
        let control = frame(&app, &other);
        let target = pose(&app, &rail).translation - rest;
        let center = pose(&app, &probe).translation;
        let now = &active.current;
        if let Some(last) = previous {
            assert_eq!(last, active.previous);
        }
        previous = Some(now.clone());
        moved = moved.max(target.length());
        let s = strain(&spec, now);
        peak = peak.max(s);
        strains.push(s);
        depth = depth.max(sphere_depth(&faces, now, center, 0.1));
        for &i in &spec.pins {
            let expected = original + Vec3::from_array(spec.rest(i)) + target;
            error = error.max(now[i as usize].distance(expected));
        }
        let pairs = app
            .world()
            .non_send::<Engine>()
            .contacts
            .active_pairs()
            .filter(|(a, b, _)| {
                [&a.actor, &b.actor].contains(&&sheet) && [&a.actor, &b.actor].contains(&&probe)
            })
            .count();
        most = most.max(pairs);
        if (190..230).contains(&t) {
            assert!(center.z < -0.055, "{center:?}");
            pushed |= now[56].z + 0.1 < control.current[56].z;
        }
    }
    strains.sort_by(f32::total_cmp);
    eprintln!(
        "660 steps, abs strain p50/p95/p99/max {:?}, penetration {depth} m, pin error {error} m, {most} pairs, rail {moved} m",
        [330, 627, 653, 659].map(|i| strains[i])
    );
    assert!(peak < 0.05 && depth < 0.01 && error < 0.001);
    assert!(pushed && moved > 0.079 && pose(&app, &probe).translation.z > 0.29);
    assert_eq!(most, 1);
    assert!(
        !app.world()
            .non_send::<Engine>()
            .contacts
            .touching(&sheet)
            .any(|id| id == probe)
    );
}

fn counts(app: &mut App) -> [usize; 3] {
    let mut ctx = app
        .world_mut()
        .query::<(&rp::RapierRigidBodySet, &rp::RapierContextColliders)>();
    let (set, shapes) = ctx.single(app.world()).unwrap();
    [
        set.soft_bodies.len(),
        set.bodies.len(),
        shapes.colliders.len(),
    ]
}

#[test]
fn fifty_reset_and_delete_cycles_leave_no_hidden_body_or_authored_motion() {
    let mut app = play(one(default()));
    let original = serde_json::to_vec(&app.world().non_send::<Engine>().project).unwrap();
    let mut last = None;
    for round in 0..50 {
        if round != 0 {
            app.world_mut().non_send_mut::<Engine>().rebuild = true;
            app.update();
        }
        advance(&mut app);
        let actor = who(&app, "cloth");
        assert_ne!(last, Some(actor));
        last = Some(actor);
        assert_eq!(counts(&mut app), [1, 1, 1]);
        assert_eq!(frame(&app, "cloth").tick, 1);
        assert!(app.world_mut().despawn(actor));
        app.world_mut()
            .non_send_mut::<Engine>()
            .entities
            .remove("cloth");
        for _ in 0..2 {
            app.update();
        }
        assert_eq!(counts(&mut app), [0, 0, 0]);
        assert_eq!(
            serde_json::to_vec(&app.world().non_send::<Engine>().project).unwrap(),
            original
        );
    }
}

#[test]
fn a_reused_pin_actor_id_cannot_rebind_a_dead_socket() {
    let mut p = one(DeformableSurface {
        target: "rail".into(),
        ..default()
    });
    let mut rail = Actor::blank("Rail", Mode::ThreeD);
    rail.id = "rail".into();
    p.add_actor(rail.clone());
    let mut app = play(p);
    advance(&mut app);
    let original = who(&app, "rail");
    app.world_mut().despawn(original);
    let next = app
        .world_mut()
        .spawn(crate::world::actor_bundle(&rail))
        .id();
    assert_ne!(original, next);
    app.world_mut()
        .non_send_mut::<Engine>()
        .entities
        .insert("rail".into(), next);
    for _ in 0..3 {
        advance(&mut app);
    }
    assert_eq!(counts(&mut app), [0, 0, 0]);
    assert!(surface(&app, "cloth").frame.is_none());
}

#[test]
fn ray_hits_one_live_material_surface_and_cannot_hit_its_own_actor() {
    use crate::queries::d3::World3;
    use bevy::ecs::system::RunSystemOnce;
    use blockloom_core::physics::query::{QueryFilter, QueryRequest, QueryService};
    let mut app = play(one(default()));
    for _ in 0..4 {
        advance(&mut app);
    }
    let mut ask = |filter: QueryFilter| {
        app.world_mut()
            .run_system_once(move |ctx: World3| {
                ctx.service().run(
                    &QueryRequest::Ray {
                        from: [0.01, -0.3, 1.],
                        to: [0.01, -0.3, -1.],
                        all: true,
                    },
                    &filter,
                    8,
                )
            })
            .unwrap()
    };
    let result = ask(default());
    assert_eq!(result.hits.len(), 1, "{result:?}");
    let hit = &result.hits[0];
    assert_eq!(hit.actor, "cloth");
    assert!(hit.point[2].abs() < 1e-5);
    assert!(ask(QueryFilter::as_actor("cloth")).hits.is_empty());
}

fn measurement(app: &App) -> crate::cloth::Measurement {
    *app.world()
        .get::<crate::cloth::Measurement>(who(app, "cloth"))
        .unwrap()
}

#[test]
fn a_thin_sphere_hits_the_triangle_interior_at_the_skin_before_reaction() {
    let spec = DeformableSurface::default();
    let [a, b, c] = [44, 54, 55].map(|id| Vec3::from(spec.rest(id)));
    let aim = (a + b + c) / 3.;
    let radius = 0.016;
    assert!(
        [a, b, c]
            .iter()
            .all(|&p| aim.distance(p) > radius + spec.margin)
    );
    let mut cases = 0;
    let mut worst = 0_f32;
    for hz in [30., 60., 120.] {
        for speed in [1_f32, 2., 4., -1., -2., -4.] {
            let mut p = one(spec.clone());
            p.world.gravity = [0.; 3];
            p.world.fixed_rate = hz;
            let mut app = play(p);
            let path = |s: f32| {
                Transform::from_translation(aim + Vec3::Z * ((s - 0.055) * speed.signum()))
            };
            let sphere = app
                .world_mut()
                .spawn((
                    rp::Collider::ball(radius),
                    rp::RigidBody::KinematicPositionBased,
                    path(0.),
                ))
                .id();
            advance(&mut app);
            let mut first = None;
            let mut total = 0.;
            let mut peak = 0_f32;
            let mut travel = 0_f32;
            while travel < 0.1 {
                let distance = (speed.abs() / hz).min(0.1 - travel);
                *app.world_mut().get_mut::<Transform>(sphere).unwrap() = path(travel + distance);
                advance(&mut app);
                let report = measurement(&app);
                total += report.normal_impulse;
                if let Some(t) = report.first_contact {
                    first.get_or_insert(travel + distance * t * hz);
                }
                peak = peak.max(report.peak_strain);
                travel += distance;
            }
            let error = (first.unwrap_or(0.) - (0.055 - radius - spec.margin)).abs();
            worst = worst.max(error);
            assert!(
                error < 0.0001 && total > 0.01 && peak < 0.05,
                "{hz} Hz, {speed} m/s: {first:?} m, {total} N s, strain {peak}"
            );
            cases += 1;
        }
    }
    eprintln!(
        "{cases} triangle entries, worst event error {} mm",
        worst * 1000.
    );
}

#[test]
fn integrated_player_draws_authoritative_frames_without_a_second_sheet() {
    let spec = DeformableSurface {
        wind: [0., 0., 2.],
        ..default()
    };
    let mut project = one(spec);
    project.world.gravity = [0., -9.81, 0.];
    let server = crate::server::IntegratedServer::start(project.clone(), Mode::ThreeD);
    let mut client = headless_built(project, Mode::ThreeD, None);
    crate::server::follow(&mut client, server);
    let limit = std::time::Instant::now() + Duration::from_secs(15);
    let mut last = 0;
    loop {
        client.update();
        assert_eq!(counts(&mut client), [0; 3]);
        if let Some(f) = surface(&client, "cloth").frame.as_deref() {
            assert!(f.tick >= last);
            last = f.tick;
            if f.tick >= 15 {
                assert!(f.current[9].z > 0.01);
                assert!(f.previous[9].z != f.current[9].z);
                return;
            }
        }
        assert!(std::time::Instant::now() < limit, "stale frame {last}");
        std::thread::sleep(Duration::from_millis(3));
    }
}

fn ball(name: &str, place: Vec3, radius: f32, mass: f32) -> Actor {
    use blockloom_core::scene::{BodyKind, Physics};
    let mut a = Actor::new(
        name,
        Visual::Sphere {
            radius,
            color: "#FFB762".into(),
        },
    );
    a.id = name.into();
    a.components.placement_mut().position = place.to_array();
    a.components.set_physics(Physics {
        body: BodyKind::Dynamic,
        friction: 0.,
        restitution: 0.,
        mass: Some(mass),
        ..default()
    });
    a
}

fn launch(app: &mut App, name: &str, v: Vec3) {
    let entity = who(app, name);
    app.world_mut()
        .get_mut::<rp::Velocity>(entity)
        .unwrap()
        .linear = v;
}

fn physical(app: &mut App) -> &rp::RapierRigidBodySet {
    let mut q = app.world_mut().query::<&rp::RapierRigidBodySet>();
    q.single(app.world()).unwrap()
}

fn free_sheet() -> DeformableSurface {
    DeformableSurface {
        damping: 0.,
        pins: Vec::new(),
        ..default()
    }
}

fn dynamics<'a>(
    app: &'a mut App,
    name: &str,
) -> (
    &'a bevy_rapier3d::rapier::dynamics::SoftBody,
    &'a bevy_rapier3d::rapier::dynamics::RigidBody,
) {
    let entity = who(app, name);
    let set = physical(app);
    assert_eq!(set.soft_bodies.len(), 1);
    let s = set.soft_bodies.iter().next().unwrap().1;
    (s, &set.bodies[set.entity2body()[&entity]])
}

fn momentum(s: &bevy_rapier3d::rapier::dynamics::SoftBody) -> Vec3 {
    s.particles().iter().map(|p| p.velocity() * p.mass()).sum()
}

#[test]
fn finite_mass_probe_exchanges_momentum_with_one_sheet() {
    let spec = free_sheet();
    let mut p = one(spec.clone());
    p.world.gravity = [0.; 3];
    let aim = Vec3::new(0.017, -0.457, -0.16);
    p.add_actor(ball("ball", aim, 0.092, 0.18));
    let mut app = play(p);
    let v = Vec3::Z * 1.5;
    launch(&mut app, "ball", v);
    let mut worst = 0_f32;
    let mut received = 0_f32;
    let mut impulse = 0.;
    for _ in 0..25 {
        advance(&mut app);
        impulse += measurement(&app).normal_impulse;
        let (s, body) = dynamics(&mut app, "ball");
        let transferred = momentum(s);
        received = received.max(transferred.z);
        worst = worst.max((transferred + body.linvel() * body.mass()).distance(v * 0.18));
    }
    eprintln!("finite ball transferred {received} N s, rows {impulse} N s, loss {worst} N s");
    assert!(received > 0.01 && worst < 1e-4 && impulse > 0.01);
}

#[test]
fn offset_pin_loads_the_real_spinning_anchor_once() {
    let spec = DeformableSurface {
        target: "ball".into(),
        pins: vec![0],
        ..free_sheet()
    };
    let mut p = one(spec.clone());
    p.world.gravity = [0.; 3];
    let at = Vec3::from_array(spec.rest(0)) - Vec3::X * 0.12;
    let mut anchor = ball("ball", at, 0.06, 0.22);
    anchor.components.placement_mut().rotation[1] = 35.;
    p.add_actor(anchor);
    let mut app = play(p);
    let v = Vec3::Z * 0.3;
    launch(&mut app, "ball", v);
    let (mut error, mut balance, mut load, mut spin) = (0_f32, 0_f32, 0_f32, 0_f32);
    for _ in 0..30 {
        advance(&mut app);
        load = load.max(measurement(&app).anchor_impulse.length());
        let (s, body) = dynamics(&mut app, "ball");
        assert_eq!(s.particle_attachments().len(), 1);
        let pin = &s.particle_attachments()[0];
        let socket = *body.position() * pin.local_anchor;
        error = error.max(s.particle_position(0).distance(socket));
        spin = spin.max(body.angvel().length());
        balance = balance.max((momentum(s) + body.linvel() * body.mass()).distance(v * 0.22));
    }
    eprintln!("anchor error {error} m, balance {balance} N s, load {load} N s, spin {spin} rad/s");
    assert!(error < 0.001 && balance < 1e-4 && load > 1e-6 && spin > 0.001);
}

#[test]
fn a_sheet_starts_clear_or_reports_the_initial_overlap_without_applying_a_kick() {
    for mask in [0, u32::MAX] {
        let mut app = play(one(DeformableSurface { mask, ..default() }));
        app.world_mut()
            .spawn((rp::Collider::ball(0.08), Transform::from_xyz(0., -0.4, 0.)));
        app.update();
        let stopped = app.world().resource::<Doorways3>().stopped;
        if mask == 0 {
            assert!(stopped.is_none());
        } else {
            assert!(stopped.unwrap().contains("starts inside"));
            assert_eq!(frame(&app, "cloth").current, frame(&app, "cloth").previous);
            assert_eq!(measurement(&app).segments, 0);
        }
    }
}

#[test]
fn prescribed_pin_is_never_dragged_through_a_wall() {
    let mut p = one(DeformableSurface {
        target: "rail".into(),
        ..default()
    });
    let mut rail = Actor::blank("Rail", Mode::ThreeD);
    rail.id = "rail".into();
    p.add_actor(rail);
    let mut app = play(p);
    app.world_mut().spawn((
        rp::Collider::cuboid(0.65, 0.03, 0.01),
        Transform::from_xyz(0., 0., 0.05),
    ));
    advance(&mut app);
    let rail = who(&app, "rail");
    for i in 1..=10 {
        app.world_mut()
            .get_mut::<PhysicsPose>(rail)
            .unwrap()
            .0
            .translation
            .z = 0.01 * i as f32;
        app.update();
        if app.world().resource::<Doorways3>().stopped.is_some() {
            break;
        }
        assert!((frame(&app, "cloth").current[0].z - 0.01 * i as f32).abs() < 1e-5);
    }
    let reason = app
        .world()
        .resource::<Doorways3>()
        .stopped
        .expect("impossible hard pin must stop");
    assert!(reason.contains("trapped"), "{reason}");
    assert!(frame(&app, "cloth").current[0].z < 0.04);
}

#[test]
fn unsupported_contact_shape_refuses_the_trial_without_mutating_state() {
    let mut app = play(one(default()));
    app.world_mut().spawn((
        rp::Collider::cone(0.2, 0.2),
        Transform::from_xyz(0., -0.5, 0.),
    ));
    app.update();
    assert!(
        app.world()
            .resource::<Doorways3>()
            .stopped
            .is_some_and(|s| s.contains("Unsupported cloth contact"))
    );
    let f = frame(&app, "cloth");
    assert_eq!(f.current, f.previous);
    assert_eq!(measurement(&app).segments, 0);
}

#[test]
fn narrow_probe_cannot_pass_through_prescribed_edges_or_faces() {
    for pins in [vec![44, 54, 55], vec![44, 55], vec![54, 55]] {
        let spec = DeformableSurface {
            pins: pins.clone(),
            ..default()
        };
        let aim = pins.iter().map(|&i| Vec3::from(spec.rest(i))).sum::<Vec3>() / pins.len() as f32;
        let radius = 0.016;
        for &i in &pins {
            assert!(aim.distance(spec.rest(i).into()) > radius + spec.margin);
        }
        for sign in [-1_f32, 1.] {
            let mut p = one(spec.clone());
            p.world.gravity = [0.; 3];
            let mut app = play(p);
            let pose = |z: f32| Transform::from_translation(aim + Vec3::Z * (sign * z));
            let sphere = app
                .world_mut()
                .spawn((
                    rp::Collider::ball(radius),
                    rp::RigidBody::KinematicPositionBased,
                    pose(-0.04),
                ))
                .id();
            advance(&mut app);
            *app.world_mut().get_mut::<Transform>(sphere).unwrap() = pose(0.04);
            app.update();
            let reason = app.world().resource::<Doorways3>().stopped;
            let set = physical(&mut app);
            let at = set.bodies[set.entity2body()[&sphere]].translation();
            assert!(
                reason.is_some_and(|r| r.contains("trapped")),
                "pins {pins:?}, sphere {at:?}, {reason:?}"
            );
            assert!(-sign * at.z >= radius, "probe crossed the sheet at {at:?}");
            assert_eq!(measurement(&app).normal_impulse, 0.);
        }
    }
}

#[test]
fn dynamic_socket_identity_is_independent_of_brush_order() {
    let run = |pins: Vec<u32>| {
        let spec = DeformableSurface {
            target: "ball".into(),
            pins: pins.clone(),
            ..free_sheet()
        };
        let mut p = one(spec);
        p.world.gravity = [0.; 3];
        p.add_actor(ball("ball", Vec3::Y * 0.12, 0.06, 0.22));
        let mut app = play(p);
        let v = Vec3::Z * 0.3;
        launch(&mut app, "ball", v);
        for _ in 0..30 {
            advance(&mut app);
            assert_eq!(surface(&app, "cloth").spec.pins, pins);
            let (s, body) = dynamics(&mut app, "ball");
            assert_eq!(s.particle_attachments().len(), 2);
            for pin in s.particle_attachments() {
                let socket = *body.position() * pin.local_anchor;
                assert!(s.particle_position(pin.particle as usize).distance(socket) < 0.001);
            }
            assert!((momentum(s) + body.linvel() * body.mass()).distance(v * 0.22) < 1e-4);
        }
        frame(&app, "cloth").current.clone()
    };
    let forward = run(vec![0, 90]);
    let reverse = run(vec![90, 0]);
    for (a, b) in forward.iter().zip(reverse.iter()) {
        assert!(a.distance(*b) < 1e-5);
    }
}

#[test]
fn two_prescribed_hems_cannot_be_forced_through_each_other() {
    let mut p = one(default());
    p.world.gravity = [0.; 3];
    let mut rail = Actor::blank("Rail", Mode::ThreeD);
    rail.id = "rail".into();
    p.add_actor(rail);
    let mut other = curtain(DeformableSurface {
        target: "rail".into(),
        ..default()
    });
    other.id = "lining".into();
    other.name = "Lining".into();
    other.components.placement_mut().position[2] = 0.025;
    p.add_actor(other);
    let mut app = play(p);
    advance(&mut app);
    let rail = who(&app, "rail");
    app.world_mut()
        .get_mut::<PhysicsPose>(rail)
        .unwrap()
        .0
        .translation
        .z = -0.04;
    app.update();
    let reason = app.world().resource::<Doorways3>().stopped;
    assert!(reason.is_some_and(|r| r.contains("trapped")), "{reason:?}");
    let z = frame(&app, "lining").current[0].z;
    assert!(z >= 0.009, "prescribed gap {z}");
}

#[test]
fn a_revolving_pin_checks_the_arc_between_samples() {
    use blockloom_core::scene::{BodyKind, Physics};
    let pivot = Vec3::new(-0.525, 0., 0.);
    let turn = 16_f32.to_radians();
    let radius = 0.0015;
    let radial = |t: f32| Quat::from_rotation_y(turn * t) * Vec3::X;
    for (kinematic, prewritten) in [(false, false), (false, true), (true, false)] {
        for clearance in [0.009, 0.003] {
            let spec = DeformableSurface {
                target: "rail".into(),
                ..default()
            };
            let gap = radius + spec.margin;
            let centre = pivot + (1. + clearance) * radial(0.5);
            let chord = pivot + (radial(0.) + radial(1.)) * 0.5;
            assert!(chord.distance(centre) > gap);
            let tip = *spec.pins.last().unwrap() as usize;
            let mut p = one(spec);
            p.world.gravity = [0.; 3];
            p.world.fixed_rate = 120.;
            let mut rail = Actor::blank("Rail", Mode::ThreeD);
            rail.id = "rail".into();
            rail.components.placement_mut().position = pivot.to_array();
            if kinematic {
                rail = ball("rail", pivot, 0.01, 1.);
                rail.components.set_physics(Physics {
                    body: BodyKind::Kinematic,
                    mass: None,
                    ..rail.physics()
                });
            }
            p.add_actor(rail);
            let mut app = play(p);
            app.world_mut().spawn((
                rp::Collider::ball(radius),
                Transform::from_translation(centre),
            ));
            advance(&mut app);
            let rail = who(&app, "rail");
            assert!(frame(&app, "cloth").current[tip].distance(pivot + radial(0.)) < 2e-6);
            if prewritten {
                // A script can replace the pose before the simulation schedule.
                app.world_mut()
                    .get_mut::<PhysicsPose>(rail)
                    .unwrap()
                    .0
                    .rotation = Quat::from_rotation_y(turn);
            }
            app.add_systems(
                FixedUpdate,
                (move |mut poses: Query<&mut Transform>| {
                    poses.get_mut(rail).unwrap().rotation = Quat::from_rotation_y(turn);
                })
                .after(SimStep::Animation)
                .before(SimStep::ClearEffects),
            );
            app.update();
            let reason = app.world().resource::<Doorways3>().stopped;
            let at = frame(&app, "cloth").current[tip];
            let report = measurement(&app);
            eprintln!(
                "kinematic {kinematic}, prewritten {prewritten}, radial gap {clearance}, tip {at:?}, segments {}, {reason:?}",
                report.segments
            );
            if clearance > gap {
                assert!(reason.is_none());
                assert!(at.distance(pivot + radial(1.)) < 2e-6);
            } else {
                assert!(reason.is_some_and(|r| r.contains("trapped")));
                assert!(at.z > centre.z && at.distance(centre) >= 0.9 * gap);
                assert!((at.distance(pivot) - 1.).abs() < 2e-6);
                assert_eq!(report.normal_impulse, 0.);
            }
        }
    }
}

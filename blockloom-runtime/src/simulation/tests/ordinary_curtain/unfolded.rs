//! A single lifted sheet. Compare every material point to a separate doorless run.
use super::*;
use bevy_rapier3d::rapier::{dynamics::SoftBodyHandle, geometry::ColliderHandle};
use blockloom_core::{
    physics::doorway::Side,
    scene::{BodyKind, Physics},
    tilemap::{ContinuousPortal, RoomDoorway3, RoomFace, RoomSpec},
};
use std::sync::Arc;

const ORIGIN: Vec3 = Vec3::new(-0.12, 0., 0.);
const VAULT: Vec3 = Vec3::new(5., 0., 0.);
const START: Vec3 = Vec3::new(0.198, -0.437, -0.13);
const RADIUS: f32 = 0.07;
const MASS: f32 = 0.18;
const SPEED: f32 = 1.25;
const PRESS: f32 = 0.59;

#[derive(Resource)]
struct Target(Vec3);

fn move_ball(target: Res<Target>, engine: NonSend<Engine>, mut poses: Query<&mut Transform>) {
    poses.get_mut(engine.entities["ball"]).unwrap().translation = target.0;
}

mod lining;
mod moving;
mod pins;
mod press;
mod zones;

fn rooms(
    recipe: &DeformableSurface,
    hz: u32,
    gravity: f32,
    yaw: Option<f32>,
) -> (Project, Transform) {
    let mut project = one(recipe.clone());
    project.world.fixed_rate = hz as f32;
    project.world.gravity = [0., gravity, 0.];
    project
        .actor_mut("cloth")
        .unwrap()
        .components
        .placement_mut()
        .position = ORIGIN.to_array();
    for (id, position) in [("hall", -4. * Vec3::X), ("vault", VAULT + 4. * Vec3::Z)] {
        let mut room = Actor::blank(id, Mode::ThreeD);
        room.id = id.into();
        room.components.placement_mut().position = position.to_array();
        let mut spec = RoomSpec {
            size: [8.; 2],
            depth: 8.,
            ..default()
        };
        if id == "hall"
            && let Some(angle) = yaw
        {
            spec.doorway_3d = RoomDoorway3 {
                to: "vault".into(),
                face: RoomFace::Right,
                to_face: RoomFace::Back,
                size: [2., 3.],
                continuous: Some(ContinuousPortal {
                    to_rotation: [0., angle, 0.],
                    ..default()
                }),
                ..default()
            };
        }
        room.components.insert(ActorComponent::Room { room: spec });
        project.add_actor(room);
    }
    // Hall +X enters the vault along +Z before the authored yaw. Gravity stays vertical.
    let map = yaw.map_or(Transform::IDENTITY, |angle| {
        Transform::from_translation(VAULT)
            .with_rotation(Quat::from_rotation_y((angle - 90.).to_radians()))
    });
    (project, map)
}

fn scene(
    recipe: &DeformableSurface,
    hz: u32,
    gravity: f32,
    yaw: Option<f32>,
    start: Vec3,
) -> (App, Transform) {
    scene_with_motion(recipe, hz, gravity, yaw, start, None)
}

fn scene_with_motion(
    recipe: &DeformableSurface,
    hz: u32,
    gravity: f32,
    yaw: Option<f32>,
    start: Vec3,
    motion: Option<blockloom_core::tilemap::PortalMotion>,
) -> (App, Transform) {
    let (mut project, map) = rooms(recipe, hz, gravity, yaw);
    if let Some(path) = motion {
        moving::moving(&mut project, path);
    }
    let initial = map.transform_point(start);
    let mut probe = ball("ball", initial, RADIUS, MASS);
    let free = recipe.pins.is_empty();
    if !free {
        probe.components.set_physics(Physics {
            body: BodyKind::Kinematic,
            mass: None,
            ..probe.physics()
        });
    }
    crate::contacts::listen_for_stays(&mut probe);
    project.add_actor(probe);
    let mut app = play(project);
    if free {
        launch(&mut app, "ball", map.rotation * (SPEED * Vec3::Z));
    } else {
        app.insert_resource(Target(initial)).add_systems(
            FixedUpdate,
            move_ball
                .after(SimStep::Animation)
                .before(SimStep::ClearEffects),
        );
    }
    (app, map)
}

#[derive(Default)]
struct Trace {
    identity: Option<(SoftBodyHandle, ColliderHandle, u32)>,
    last: Option<Arc<crate::cloth::Frame>>,
    first: Option<f32>,
    impulse: f32,
    force: Vec3,
    support: Vec3,
    peak: f32,
    penetration: f32,
    responded: bool,
    touching: bool,
    center: Vec3,
    received: Vec3,
    energy: f32,
}

impl Trace {
    fn record(&mut self, app: &mut App, map: Transform, recipe: &DeformableSurface, hz: f32) {
        let active = surface(app, "cloth").frame.clone().unwrap();
        let doors = app.world().resource::<Doorways3>();
        let linked = map.translation == VAULT;
        assert_eq!(doors.has_continuous_pair(), linked);
        assert_eq!(active.side, linked.then_some(Side::A));
        assert!(doors.receipts.is_empty());
        assert_eq!(doors.contact_work, 0.);
        assert_eq!(active.revision, recipe.revision());
        if let Some(last) = &self.last {
            assert_eq!(last.tick + 1, active.tick);
            assert_eq!(last.current, active.previous);
        } else {
            assert_eq!(active.tick, 1);
            for (i, &p) in active.previous.iter().enumerate() {
                assert!(p.distance(ORIGIN + Vec3::from(recipe.rest(i as u32))) < 1e-6);
            }
        }
        let points = &active.current;
        assert!(points.iter().any(|p| p.x < -0.1) && points.iter().any(|p| p.x > 0.1));
        let report = measurement(app);
        if let Some(t) = report.first_contact {
            self.first.get_or_insert((active.tick - 1) as f32 / hz + t);
        }
        self.impulse += report.normal_impulse;
        self.support += report.anchor_impulse;
        self.force = hz * report.anchor_impulse;
        assert!(report.pin_work.abs() < 1e-6);
        self.peak = self
            .peak
            .max(report.peak_strain)
            .max(strain(recipe, points));
        {
            let engine = app.world().non_send::<Engine>();
            let mut pairs = engine.contacts.active_pairs();
            self.touching = if let Some((a, b, _)) = pairs.next() {
                let ids = [a.actor.as_str(), b.actor.as_str()];
                assert!(ids.contains(&"cloth") && ids.contains(&"ball"));
                assert!(pairs.next().is_none(), "duplicate cloth contact");
                self.responded = true;
                true
            } else {
                false
            };
        }
        let probe = who(app, "ball");
        let set = physical(app);
        assert_eq!(set.soft_bodies.len(), 1);
        assert_eq!(
            set.bodies.iter().filter(|(_, b)| b.is_soft_frame()).count(),
            1
        );
        let (handle, sheet) = set.soft_bodies.iter().next().unwrap();
        assert_eq!(sheet.meshes().count(), if linked { 2 } else { 1 });
        if linked {
            let mesh = sheet.meshes().nth(1).unwrap();
            assert_eq!(mesh.indices(), sheet.boundary());
            for (i, &p) in points.iter().enumerate() {
                assert!(mesh.vertex(sheet, i).distance(map.transform_point(p)) < 1e-5);
                let (ids, weights) = mesh.vertex_anchors(sheet, i);
                assert_eq!(ids[0] as usize, i);
                assert_eq!(weights[0], 1.);
            }
        }
        let key = (
            handle,
            sheet.meshes().next().unwrap().collider(),
            sheet.topology_version(),
        );
        assert_eq!(*self.identity.get_or_insert(key), key);
        assert_eq!(sheet.boundary(), recipe.triangles());
        assert!(sheet.particle_positions().eq(points.iter().copied()));
        let [cols, rows] = recipe.grid;
        assert_eq!(sheet.num_particles(), (cols * rows) as usize);
        let mass = recipe.density * recipe.size[0] * recipe.size[1] / (cols * rows) as f32;
        for (i, p) in sheet.particles().iter().enumerate() {
            assert!((p.mass() - mass).abs() < 1e-7);
            assert_eq!(p.is_pinned(), recipe.pins.contains(&(i as u32)));
            if p.is_pinned() {
                assert!(
                    p.position()
                        .distance(ORIGIN + Vec3::from(recipe.rest(i as u32)))
                        < 1e-5
                );
            }
        }
        let body = &set.bodies[set.entity2body()[&probe]];
        let inverse = map.rotation.inverse();
        self.center = inverse * (body.translation() - map.translation);
        assert!(self.center.x > RADIUS, "probe left its room");
        self.penetration =
            self.penetration
                .max(sphere_depth(sheet.boundary(), points, self.center, RADIUS));
        if recipe.pins.is_empty() {
            assert!((body.mass() - MASS).abs() < 1e-6);
            self.received = momentum(sheet);
            let total = self.received + inverse * body.linvel() * body.mass();
            assert!(
                total.distance(Vec3::Z * (MASS * SPEED)) < 1e-4,
                "momentum {total:?}"
            );
            self.energy = body.kinetic_energy()
                + sheet
                    .particles()
                    .iter()
                    .map(|p| 0.5 * p.mass() * p.velocity().length_squared())
                    .sum::<f32>();
            assert!(self.energy <= 1.02 * (0.5 * MASS * SPEED * SPEED));
        }
        self.last = Some(active);
    }
}

#[derive(Default, Debug)]
struct Error {
    particle: f32,
    strain: f32,
    probe: f32,
    force: f32,
    reference_force: f32,
    energy: f32,
}

impl Error {
    fn include(&mut self, expected: &Trace, actual: &Trace, spec: &DeformableSurface) {
        let a = &expected.last.as_ref().unwrap().current;
        let b = &actual.last.as_ref().unwrap().current;
        for (p, q) in a.iter().zip(b) {
            self.particle = self.particle.max(p.distance(*q));
        }
        // Compare corresponding material stretches, including both shear diagonals.
        let [cols, rows] = spec.grid;
        for i in 0..cols * rows {
            for (ok, j) in [
                (i % rows + 1 < rows, i + 1),
                (i / rows + 1 < cols, i + rows),
                (i / rows + 1 < cols && i % rows + 1 < rows, i + rows + 1),
                (i / rows + 1 < cols && i % rows != 0, i + rows - 1),
            ] {
                if !ok {
                    continue;
                }
                let rest = Vec3::from(spec.rest(i)).distance(spec.rest(j).into());
                let length = |points: &[Vec3]| points[i as usize].distance(points[j as usize]);
                self.strain = self.strain.max((length(a) - length(b)).abs() / rest);
            }
        }
        self.probe = self.probe.max(expected.center.distance(actual.center));
        self.force = self.force.max(expected.force.distance(actual.force));
        self.reference_force = self.reference_force.max(expected.force.length());
        self.energy = self.energy.max((expected.energy - actual.energy).abs());
    }
}

fn compare(spec: &DeformableSurface, hz: u32, gravity: f32, yaw: f32) {
    // Also press from the other face when the two rooms have parallel coordinates.
    let start = if yaw == 90. {
        START.with_z(-START.z)
    } else {
        START
    };
    let (mut local, identity) = scene(spec, hz, gravity, None, start);
    let (mut linked, map) = scene(spec, hz, gravity, Some(yaw), start);
    let (mut reference, mut mapped) = (Trace::default(), Trace::default());
    let mut error = Error::default();
    let free = spec.pins.is_empty();
    let ticks = if free { hz / 5 } else { 16 * hz / 30 };
    let hz = hz as f32;
    for i in 0..=ticks {
        // One stationary initialization tick, then press, hold and withdraw.
        let t = i as f32 / hz;
        let travel = PRESS * t.min(14. / 30. - t).clamp(0., 0.2);
        let center = start - Vec3::Z * (start.z.signum() * travel);
        if !free {
            local.world_mut().resource_mut::<Target>().0 = center;
            linked.world_mut().resource_mut::<Target>().0 = map.transform_point(center);
        }
        advance(&mut local);
        advance(&mut linked);
        reference.record(&mut local, identity, spec, hz);
        mapped.record(&mut linked, map, spec, hz);
        if !free {
            for run in [&reference, &mapped] {
                assert!(
                    run.center.distance(center) < 1e-5,
                    "ball missed target {center:?}"
                );
            }
        }
        error.include(&reference, &mapped, spec);
    }
    let travel = |run: &Trace| {
        let t = run.first.expect("missing contact");
        if free {
            SPEED * t
        } else {
            PRESS * (t - 1. / hz)
        }
    };
    let context = format!(
        "{}x{}, {hz} Hz, g={gravity}, yaw={yaw}, free={free}",
        spec.grid[0], spec.grid[1]
    );
    eprintln!(
        "{context}, {error:?}, impulse {} vs {} N s, first {} vs {} m, strain {} vs {}",
        mapped.impulse,
        reference.impulse,
        travel(&mapped),
        travel(&reference),
        mapped.peak,
        reference.peak
    );
    for run in [&reference, &mapped] {
        assert!(
            (travel(run) - (START.z.abs() - spec.margin - RADIUS)).abs() < 0.0001,
            "{context}"
        );
        assert!(run.responded && run.impulse > 0.005, "{context}");
        assert!(run.penetration < 0.001 && run.peak < 0.05, "{context}");
        if free {
            assert!(
                run.received.z > 0.01 && run.support == Vec3::ZERO,
                "{context}"
            );
        } else {
            assert!(!run.touching, "{context}");
            if gravity < 0. {
                assert!(run.support.y > 0.5, "support {:?}, {context}", run.support);
            }
        }
    }
    let limit = 0.001_f32.min(0.005 * spec.size[0].min(spec.size[1]));
    assert!(
        error.particle < limit && error.probe < limit && error.strain < 0.01,
        "{context} {error:?}"
    );
    let impulse_budget = 0.02 * reference.impulse;
    assert!(
        (mapped.impulse - reference.impulse).abs() < impulse_budget,
        "{context}"
    );
    if free {
        assert!(
            mapped.received.distance(reference.received) < impulse_budget,
            "{context}"
        );
        assert!(
            error.energy < 0.02 * (0.5 * MASS * SPEED * SPEED),
            "{context} {error:?}"
        );
    } else {
        assert!(
            error.reference_force > 1e-4 && error.force < 0.02 * error.reference_force,
            "{context} {error:?}"
        );
    }
}

#[test]
fn a_far_side_press_and_withdrawal_match_the_same_pinned_sheet_in_one_room() {
    for gravity in [0., -9.81] {
        for n in [6, 10, 14] {
            let mut spec = DeformableSurface {
                grid: [n; 2],
                ..default()
            };
            spec.pins = spec.top();
            for hz in [30, 60, 120] {
                compare(&spec, hz, gravity, 37.);
            }
        }
    }
}

#[test]
fn identity_and_right_angle_mouths_keep_the_same_material_and_pin_load() {
    for yaw in [90., 0.] {
        compare(&DeformableSurface::default(), 60, -9.81, yaw);
    }
}

#[test]
fn a_finite_ball_in_the_vault_and_a_free_sheet_conserve_unfolded_momentum() {
    for n in [6, 10, 14] {
        let spec = DeformableSurface {
            grid: [n; 2],
            ..free_sheet()
        };
        for hz in [30, 60, 120] {
            compare(&spec, hz, 0., 37.);
        }
    }
}

fn picked(
    app: &mut App,
    request: blockloom_core::physics::query::QueryRequest,
) -> blockloom_core::physics::query::QueryOutcome {
    use crate::queries::d3::World3;
    use bevy::ecs::system::RunSystemOnce;
    use blockloom_core::physics::query::QueryService;
    app.world_mut()
        .run_system_once(move |ctx: World3| ctx.service().run(&request, &default(), 8))
        .unwrap()
}

#[test]
fn each_half_has_one_visible_query_surface_and_one_material_id() {
    use blockloom_core::physics::query::{QueryRequest as Q, QueryShape};
    let (mut app, map) = scene(&default(), 60, 0., Some(0.), START);
    for _ in 0..3 {
        advance(&mut app);
    }
    let mut id = None;
    let shape = QueryShape::Ball { radius: 0.025 };
    for (pose, x, visible) in [
        (Transform::IDENTITY, -0.19, true),
        (map, 0.19, true),
        (Transform::IDENTITY, 0.19, false),
        (map, -0.19, false),
    ] {
        let place = |z| pose.transform_point(Vec3::new(x, -0.25, z)).to_array();
        let (from, to) = (place(0.3), place(-0.3));
        for request in [
            Q::Ray {
                from,
                to,
                all: true,
            },
            Q::Ray {
                from,
                to,
                all: false,
            },
            Q::Overlap {
                at: place(0.),
                shape: shape.clone(),
            },
            Q::Cast {
                from,
                to,
                shape: shape.clone(),
            },
            Q::Closest {
                point: place(0.08),
                max_distance: 0.12,
            },
        ] {
            let result = picked(&mut app, request.clone());
            assert_eq!(
                result.hits.len(),
                visible as usize,
                "{request:?} {result:?}"
            );
            for hit in result.hits {
                assert_eq!(hit.actor, "cloth");
                assert_eq!(*id.get_or_insert(hit.collider.clone()), hit.collider);
            }
        }
    }
    // A ray crosses the opening before reaching the sheet.
    let hit = picked(
        &mut app,
        Q::Ray {
            from: [-0.2, -0.25, 0.4],
            to: [0.4, -0.25, -0.2],
            all: true,
        },
    );
    assert_eq!(hit.hits.len(), 1, "{hit:?}");
    assert_eq!(hit.hits[0].actor, "cloth");
    assert!((hit.hits[0].distance - 0.4 * 2_f32.sqrt()).abs() < 1e-4);
}

#[test]
fn a_straddled_surface_retires_both_bindings_and_the_one_material() {
    let (mut app, _) = scene(&default(), 60, 0., Some(37.), START);
    advance(&mut app);
    let meshes: Vec<_> = physical(&mut app)
        .soft_bodies
        .iter()
        .next()
        .unwrap()
        .1
        .meshes()
        .map(|m| m.collider())
        .collect();
    assert_eq!(meshes.len(), 2);
    let actor = who(&app, "cloth");
    assert!(app.world_mut().despawn(actor));
    app.world_mut()
        .non_send_mut::<Engine>()
        .entities
        .remove("cloth");
    for _ in 0..2 {
        advance(&mut app);
    }
    assert!(physical(&mut app).soft_bodies.is_empty());
    let mut q = app.world_mut().query::<&rp::RapierContextColliders>();
    let shapes = q.single(app.world()).unwrap();
    for h in meshes {
        assert!(shapes.colliders.get(h).is_none());
    }
}

#[test]
fn an_occupied_portal_cannot_be_replaced_mid_step() {
    let (mut app, _) = scene(&default(), 60, 0., Some(37.), START);
    advance(&mut app);
    let original = surface(&app, "cloth").frame.clone().unwrap();
    let vault = who(&app, "vault");
    app.world_mut()
        .get_mut::<PhysicsPose>(vault)
        .unwrap()
        .0
        .translation
        .y += 0.1;
    app.update();
    let doors = app.world().resource::<Doorways3>();
    assert!(
        doors
            .stopped
            .is_some_and(|s| s.contains("attachment changed"))
    );
    assert!(Arc::ptr_eq(
        &original,
        surface(&app, "cloth").frame.as_ref().unwrap()
    ));
    assert_eq!(physical(&mut app).soft_bodies.len(), 1);
}

#[test]
fn material_missing_the_finite_opening_never_receives_a_rim_impulse() {
    let (test, _) = scene(&default(), 60, 0., Some(37.), START);
    let mut p = test.world().non_send::<Engine>().project.clone();
    p.actor_mut("cloth")
        .unwrap()
        .components
        .placement_mut()
        .position[1] = -0.65;
    let mut app = play(p);
    app.update();
    assert!(
        app.world()
            .resource::<Doorways3>()
            .stopped
            .is_some_and(|s| s.contains("rim"))
    );
    let m = measurement(&app);
    assert_eq!(m.segments, 0);
    assert_eq!(m.normal_impulse, 0.);
    let f = frame(&app, "cloth");
    assert_eq!(f.current, f.previous);
}

// A sphere can overhang a wall beside a finite portal without entering the other room.
#[test]
fn material_contact_across_the_plane_needs_an_open_aperture() {
    for (height, inside) in [(0.475, true), (2.475, false)] {
        let (mut p, map) = rooms(&free_sheet(), 60, 0., Some(0.));
        let placement = p.actor_mut("cloth").unwrap().components.placement_mut();
        placement.position = [-0.04, height, 0.];
        placement.rotation = [0., 90., 0.];
        let origin = map.transform_point(Vec3::new(0.065, height - 0.475, 0.));
        p.add_actor(ball("ball", origin, RADIUS, MASS));
        let mut app = play(p);
        let velocity = -Vec3::Z * SPEED;
        launch(&mut app, "ball", velocity);
        let mut impulse = 0.;
        for _ in 0..3 {
            advance(&mut app);
            impulse += measurement(&app).normal_impulse;
        }
        let center = pose(&app, "ball").translation;
        assert!(center.z > 0.);
        if inside {
            assert!(impulse > 1e-4, "missing material contact {center:?}");
        } else {
            assert_eq!(impulse, 0., "phantom material load {center:?}");
            assert!(center.distance(origin + velocity * (3. / 60.)) < 1e-5);
        }
    }
}

// The same mesh can be struck inside the opening and overlap a hidden image above it.
#[test]
fn a_loaded_sheet_can_overlap_a_hidden_probe_above_the_jamb() {
    let (mut p, map) = rooms(&free_sheet(), 60, 0., Some(0.));
    let placement = p.actor_mut("cloth").unwrap().components.placement_mut();
    placement.position = [-0.04, 2., 0.];
    placement.rotation[1] = 90.;
    // The lower hidden sphere projects inside the opening, but its chord there misses.
    for (name, y, z) in [
        ("ball", 1.23, 0.065),
        ("hidden", 1.8, 0.012),
        ("corner", 1.559, 0.012),
    ] {
        let mut actor = ball(name, map.transform_point(Vec3::new(z, y, 0.)), RADIUS, MASS);
        crate::contacts::listen_for_stays(&mut actor);
        p.add_actor(actor);
    }
    let mut app = play(p);
    launch(&mut app, "ball", -Vec3::Z * SPEED);
    let mut impulse = 0.;
    for _ in 0..3 {
        advance(&mut app);
        impulse += measurement(&app).normal_impulse;
        assert!(
            !app.world()
                .non_send::<Engine>()
                .contacts
                .active_pairs()
                .any(|(a, b, _)| matches!(a.actor.as_str(), "hidden" | "corner")
                    || matches!(b.actor.as_str(), "hidden" | "corner"))
        );
        for name in ["hidden", "corner"] {
            let (_, body) = dynamics(&mut app, name);
            assert!(body.linvel().length() < 1e-6);
        }
    }
    assert!(impulse > 1e-4);
}

// One plate spans both the opening and the solid area above it.
fn wide_plate(body: BodyKind) -> App {
    let mut spec = free_sheet();
    if body == BodyKind::Static {
        spec.wind = [15., 0., 0.];
    }
    let (mut p, map) = rooms(&spec, 60, 0., Some(0.));
    let placement = p.actor_mut("cloth").unwrap().components.placement_mut();
    placement.position = [-0.04, 2., 0.];
    placement.rotation[1] = 90.;
    let mut plate = ball(
        "plate",
        map.transform_point(Vec3::new(0.065, 1.5, 0.)),
        0.095,
        MASS,
    );
    plate.components.set_visual(Visual::Cuboid {
        size: [0.5, 0.60, 0.19],
        color: "#df8434".into(),
    });
    plate.components.set_physics(Physics {
        body,
        ..plate.physics()
    });
    p.add_actor(plate);
    play(p)
}

#[test]
fn one_pair_clips_only_the_hidden_rows_of_a_loaded_plate() {
    let mut app = wide_plate(BodyKind::Static);
    let mut inside = 0.;
    for _ in 0..3 {
        advance(&mut app);
        let mut q = app.world_mut().query::<&rp::RapierContextSimulation>();
        let pipeline = q.single(app.world()).unwrap();
        for pair in pipeline.narrow_phase.contact_pairs() {
            for row in pair.soft_contact_impulses() {
                assert!(row.point.y <= 1.5002, "hidden contact at {:?}", row.point);
                inside += row.normal_impulse;
            }
        }
    }
    assert!(inside > 1e-5, "no exposed contact reached the solver");
}

#[test]
fn a_moving_plate_that_straddles_the_jamb_stops_before_loading_the_sheet() {
    let mut app = wide_plate(BodyKind::Dynamic);
    launch(&mut app, "plate", -Vec3::Z * 0.8);
    app.update();
    let doors = app.world().resource::<Doorways3>();
    assert!(
        doors.stopped.is_some_and(|why| why.contains("rim")),
        "{:?}",
        doors.stopped
    );
    assert!(doors.receipts.is_empty());
    assert_eq!(measurement(&app).normal_impulse, 0.);
}

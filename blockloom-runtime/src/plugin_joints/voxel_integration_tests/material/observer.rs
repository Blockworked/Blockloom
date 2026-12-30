//! Distinguish the fixed-time transfer from observer motion and subsequent solver impulses.

use super::*;
use bevy::math::{DMat3, DVec3};

fn nodes(port: Vec3, stored: i64) -> Vec<(Vec3, f32)> {
    let mut points = cuboid(
        Vec3::Y,
        Vec3::new(2., 1., 1.),
        16_000.,
        stored as f32 / 1000.,
    );
    points.last_mut().unwrap().0 = port;
    points
}

struct Fit {
    center: Vec3,
    velocity: Vec3,
    spin: Vec3,
    loss: f64,
}

// Fit the combined velocity samples in world space. A drain removes signed
// weight at the rotating port. The dry shell uses eight equal Gauss weights.
fn fit(old: &RigidBody, port: Vec3, stock: i64, dm: f32, u: Vec3) -> Fit {
    let mut samples = Vec::new();
    for (local, mass) in nodes(port, stock) {
        let x = *old.position() * local;
        samples.push((
            x.as_dvec3(),
            f64::from(mass),
            old.velocity_at_point(x).as_dvec3(),
        ));
    }
    samples.push((
        (*old.position() * port).as_dvec3(),
        f64::from(dm),
        u.as_dvec3(),
    ));
    let mass: f64 = samples.iter().map(|&(_, m, _)| m).sum();
    let center = samples.iter().map(|&(x, m, _)| x * m).sum::<DVec3>() / mass;
    let v = samples.iter().map(|&(_, m, u)| u * m).sum::<DVec3>() / mass;
    let mut tensor = DMat3::ZERO;
    let mut h = DVec3::ZERO;
    let mut energy = 0.;
    for (x, m, u) in samples {
        let r = x - center;
        for (i, axis) in [DVec3::X, DVec3::Y, DVec3::Z].into_iter().enumerate() {
            *tensor.col_mut(i) += m * r.cross(axis.cross(r));
        }
        h += r.cross((u - v) * m);
        energy += 0.5 * m * u.length_squared();
    }
    let w = tensor.inverse() * h;
    Fit {
        center: center.as_vec3(),
        velocity: v.as_vec3(),
        spin: w.as_vec3(),
        loss: energy - 0.5 * (mass * v.length_squared() + w.dot(h)),
    }
}

struct Event {
    receipt: Value,
    linear: Vec3,
    spin: Vec3,
    dm: f32,
}

fn exchange(app: &mut App, port: Vec3, amount: i64, inlet: Option<Vec3>) -> Event {
    let member = row(app, 1);
    let tick = member["solver_tick"].as_u64().unwrap();
    let stock = member["tank"]["stored"].as_i64().unwrap();
    let (entity, old) = read(app, 1);
    let point = *old.position() * port;
    let u = inlet.unwrap_or_else(|| old.velocity_at_point(point));
    let dm = amount as f32 / 1000.;
    let expected = fit(&old, port, stock, dm, u);
    let mut command = request(&member, amount);
    if let Some(velocity) = inlet {
        command["velocity"] = json!(velocity.to_array());
    }
    act(app, "assembly_transfer", command);
    assert_eq!(row(app, 1)["tank"]["stored"], stock);
    app.world_mut().resource_mut::<BeforeStep>().0 = None;
    step(app, 1);
    let (linear, spin) = app.world().resource::<BeforeStep>().0.unwrap();
    let (same, next) = read(app, 1);
    assert_eq!(entity, same);
    let current = row(app, 1);
    let tank = &current["tank"];
    assert_eq!(tank["installed"], true);
    assert_eq!(tank["stored"], stock + amount);
    assert_eq!(tank["remaining"], 5_000_000 - stock - amount);
    let r = &tank["receipt"];
    assert_eq!(r["tick"], tick);
    assert_eq!(r["accepted_tick"], tick + 1);
    assert_eq!(r["command"]["sequence"], member["tank"]["revision"]);
    assert!(vec3(&r["point"]).distance(point) < 1e-5);
    assert!(vec3(&r["velocity"]).distance(u) < 1e-5);
    assert!(vec3(&r["impulse"]).distance(dm * u) < dm.abs() * 1e-5);
    let work = 0.5 * f64::from(dm) * u.as_dvec3().length_squared();
    let loss = r["dissipated_j"].as_f64().unwrap();
    assert!((r["work_j"].as_f64().unwrap() - work).abs() < 0.2);
    assert!(
        (loss - expected.loss).abs() < 0.2,
        "{loss} vs {}",
        expected.loss
    );
    if dm < 0. {
        assert_eq!(loss, 0.);
        assert!(u.distance(old.linvel()) > 0.1, "outlet must see spin");
    }
    assert!((next.mass() - old.mass() - dm).abs() < 0.01);
    let points = nodes(port, stock + amount);
    verify_inertia(&next, &points);
    let center = *old.position() * next.mass_properties().local_mprops.local_com;
    assert!(center.distance(expected.center) < 1e-5);
    assert!(linear.distance(expected.velocity) < 1e-5);
    assert!(spin.distance(expected.spin) < 1e-5);
    let mut before = Balance::default();
    before.add_solver(&old);
    before.add(dm, point, u);
    let mut after = Balance::default();
    for (local, kg) in points {
        let x = *old.position() * local;
        let v = linear + spin.cross(x - center);
        let reference = expected.velocity + expected.spin.cross(x - expected.center);
        assert!(v.distance(reference) < 1e-5);
        after.add(kg, x, v);
    }
    before.check("port", &after, loss as f32);
    Event {
        receipt: r.clone(),
        linear,
        spin,
        dm,
    }
}

const BASE: Vec3 = Vec3::new(10., 8., 10.);

struct Frame {
    rotation: Quat,
    offset: Vec3,
    boost: Vec3,
}

impl Frame {
    fn point(&self, x: Vec3, t: f32) -> Vec3 {
        BASE + self.rotation * (x - BASE) + self.offset + self.boost * t
    }

    fn velocity(&self, v: Vec3) -> Vec3 {
        self.rotation * v + self.boost
    }

    fn run(&self, cell: [i32; 3]) -> Vec<(f32, Event)> {
        let mut app = weightless(cell);
        let port = Vec3::from_array(cell.map(|c| c as f32)) - Vec3::new(1.5, -0.5, 0.5);
        let tick = row(&mut app, 1)["solver_tick"].as_u64().unwrap();
        let mut state = query(&mut app, "world.save", &json!({}));
        let body = &mut state["state"]["assemblies"][0];
        let q = Quat::from_axis_angle(Vec3::new(2., -1., 4.).normalize(), 37_f32.to_radians());
        body["position"] = json!(self.point(BASE, 0.).to_array());
        body["rotation"] = json!((self.rotation * q).to_array());
        body["velocity"] = json!(self.velocity(Vec3::new(1.25, -2.5, 0.75)).to_array());
        body["angular_velocity"] = json!((self.rotation * Vec3::new(-0.33, 1.17, 0.94)).to_array());
        act(&mut app, "world.restore", state);
        step(&mut app, 2);
        observe_twist(&mut app);
        let dt = app
            .world()
            .resource::<Time<Fixed>>()
            .timestep()
            .as_secs_f32();
        let mut events = Vec::new();
        let (mut net_work, mut total_loss) = (0., 0.);
        for amount in [4_000_000, -1_250_000, 750_000, -3_500_000] {
            let (_, raw) = read(&mut app, 1);
            let incoming = match amount {
                4_000_000 => Some(self.velocity(Vec3::new(3., -2., 5.))),
                750_000 => Some(raw.velocity_at_point(*raw.position() * port)),
                _ => None,
            };
            let event = exchange(&mut app, port, amount, incoming);
            let r = &event.receipt;
            let work = r["work_j"].as_f64().unwrap();
            let loss = r["dissipated_j"].as_f64().unwrap();
            net_work += work;
            total_loss += loss;
            assert_eq!(r["net_work_j"].as_f64(), Some(net_work));
            assert_eq!(r["total_dissipated_j"].as_f64(), Some(total_loss));
            if amount == 750_000 {
                assert!(work > 1. && loss < 1e-6, "co-moving parcel {r}");
            }
            let t = (r["tick"].as_u64().unwrap() - tick) as f32 * dt;
            events.push((t, event));
        }
        assert!(total_loss > 1_000.);
        events
    }
}

#[test]
fn material_rotating_ports_boost_the_boundary_work_but_preserve_projection_loss() {
    let lab = Frame {
        rotation: Quat::IDENTITY,
        offset: Vec3::ZERO,
        boost: Vec3::ZERO,
    };
    let moving = Frame {
        rotation: Quat::from_axis_angle(Vec3::new(-1., 3., -2.).normalize(), -31_f32.to_radians()),
        offset: Vec3::new(1., 1., -1.),
        boost: Vec3::new(2.25, -3., 1.75),
    };
    for cell in [[3, 1, 1], [0, 0, 1]] {
        let baseline = lab.run(cell);
        let alternate = moving.run(cell);
        for ((t, a), (time, b)) in baseline.into_iter().zip(alternate) {
            assert_eq!(t, time);
            let (r, s) = (&a.receipt, &b.receipt);
            assert_eq!(r["accepted_tick"], s["accepted_tick"]);
            let point_error = moving
                .point(vec3(&r["point"]), t)
                .distance(vec3(&s["point"]));
            assert!(point_error < 3e-5, "t {t}, port error {point_error}");
            assert!(
                moving
                    .velocity(vec3(&r["velocity"]))
                    .distance(vec3(&s["velocity"]))
                    < 1e-5
            );
            assert!(moving.velocity(a.linear).distance(b.linear) < 1e-5);
            assert!((moving.rotation * a.spin).distance(b.spin) < 1e-5);
            let impulse = moving.rotation * vec3(&r["impulse"]);
            assert!(
                (impulse + a.dm * moving.boost).distance(vec3(&s["impulse"])) < a.dm.abs() * 1e-5
            );
            let shift = moving.boost.dot(impulse) + 0.5 * a.dm * moving.boost.length_squared();
            let work = s["work_j"].as_f64().unwrap() - r["work_j"].as_f64().unwrap();
            let loss = s["dissipated_j"].as_f64().unwrap() - r["dissipated_j"].as_f64().unwrap();
            eprintln!(
                "port {cell:?} t {t:.6}, position error {point_error} m, work shift {work} vs {shift} J, loss difference {loss} J"
            );
            assert!((work - f64::from(shift)).abs() < 0.25);
            assert!(loss.abs() < 0.2);
        }
    }
}

#[test]
fn material_floor_impulse_follows_intake_and_stays_out_of_the_transfer_receipt() {
    let run = |ground: bool| {
        let mut app = weightless([3, 1, 1]);
        if ground {
            act(
                &mut app,
                "fill",
                json!({"x1":6,"x2":13,"y1":7,"y2":7,"z1":7,"z2":12,"material":"stone"}),
            );
        }
        step(&mut app, 3);
        observe_twist(&mut app);
        let event = exchange(&mut app, PORT, 4_000_000, Some(Vec3::NEG_Y * 6.));
        let (entity, raw) = read(&mut app, 1);
        let world = app.world_mut();
        let shape = world.get::<rp::RapierColliderHandle>(entity).unwrap().0;
        let sim = world
            .query::<&rp::RapierContextSimulation>()
            .single(world)
            .unwrap();
        let support: f32 = sim
            .narrow_phase
            .contact_pairs_with(shape)
            .map(|pair| pair.total_impulse_magnitude())
            .sum();
        let delta = (raw.linvel().y - event.linear.y) * raw.mass();
        eprintln!("floor {ground}, normal impulse {support} vs momentum change {delta} N s");
        assert!((delta - support).abs() < raw.mass() * 2e-5);
        if ground {
            assert!(support > 10_000.);
        } else {
            assert_eq!(support, 0.);
        }
        event
    };
    let free = run(false);
    let grounded = run(true);
    assert_eq!(grounded.receipt["work_j"], 72_000.);
    assert_eq!(grounded.receipt["impulse"], json!([0., -24_000., 0.]));
    assert_eq!(
        grounded.receipt["dissipated_j"],
        free.receipt["dissipated_j"]
    );
    assert_eq!(grounded.linear, free.linear);
    assert_eq!(grounded.spin, free.spin);
}

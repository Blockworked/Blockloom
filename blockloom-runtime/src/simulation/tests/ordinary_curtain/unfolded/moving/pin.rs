//! Launch a whole lattice and its massive socket through the same moving cut.
use super::*;

const PIN: u32 = 50;
const BALL: &str = "socket";
const WEIGHT: f32 = 0.42;
const RADIUS: f32 = 0.05;
const INERTIA: f32 = 0.4 * WEIGHT * RADIUS * RADIUS;
const T: f32 = 0.2;

fn add_mount(p: &mut Project, spec: &DeformableSurface, origin: Vec3, turn: Quat) -> Vec3 {
    let axis = turn * Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let euler = |q: Quat| {
        let (x, y, z) = q.to_euler(EulerRot::XYZ);
        [x, y, z].map(f32::to_degrees)
    };
    let panel = p.actor_mut("cloth").unwrap().components.placement_mut();
    panel.position = origin.to_array();
    panel.rotation = euler(axis);
    let point = origin + axis * (Vec3::from(spec.rest(PIN)) + Vec3::Y * 0.12);
    let mut socket = ball(BALL, point, RADIUS, WEIGHT);
    socket.components.placement_mut().rotation = euler(turn);
    p.add_actor(socket);
    point
}

fn seed_control(
    flat: &mut App,
    velocity: impl Fn(Vec3) -> Vec3,
    spin: Vec3,
    pole: Vec3,
) -> (Vec3, Vec3, f32) {
    advance(flat);
    let centre = pose(flat, BALL).translation;
    let body = who(flat, BALL);
    let v = velocity(centre);
    let mut rate = flat.world_mut().get_mut::<rp::Velocity>(body).unwrap();
    rate.linear = v;
    rate.angular = spin;
    let mut momentum = WEIGHT * v;
    let mut angular = (centre - pole).cross(momentum) + INERTIA * spin;
    let mut work =
        0.5 * WEIGHT * (v.length_squared() + 0.4 * RADIUS.powi(2) * spin.length_squared());
    let mut query = flat.world_mut().query::<&mut rp::RapierRigidBodySet>();
    let mut set = query.single_mut(flat.world_mut()).unwrap();
    let (_, sb) = set.soft_bodies.iter_mut().next().unwrap();
    for i in 0..sb.num_particles() {
        let p = &sb.particles()[i];
        let u = velocity(p.position());
        momentum += u * p.mass();
        angular += (p.position() - pole).cross(u * p.mass());
        work += 0.5 * p.mass() * u.length_squared();
        sb.set_particle_velocity(i, u);
    }
    (momentum, angular, work)
}

#[test]
fn a_spinning_exit_releases_the_socket_and_every_attached_particle_together() {
    for hz in [30, 60, 120] {
        launch_pin(hz, Vec3::new(-32., 25., 65.));
    }
    for hz in [30, 60, 120] {
        launch_pin(hz, Vec3::new(8., -12., 16.));
    }
}

fn launch_pin(hz: u32, b: Vec3) {
    let spec = DeformableSurface {
        target: BALL.into(),
        pins: vec![PIN],
        ..free_sheet()
    };
    let va = Vec3::new(-0.6, 0.12, -0.16);
    let vb = Vec3::new(0.24, -0.25, 0.32);
    let a = Vec3::new(17., 0., 0.);
    let wa = a * 1_f32.to_radians();
    let wb = b * 1_f32.to_radians();
    let (mut p, map) = rooms(&spec, hz, 0., Some(37.));
    add_mount(&mut p, &spec, ORIGIN, Quat::IDENTITY);
    moving(
        &mut p,
        PortalMotion {
            velocity: va.to_array(),
            to_velocity: vb.to_array(),
            angular_velocity: a.to_array(),
            to_angular_velocity: b.to_array(),
            period: 6.,
        },
    );
    let mut linked = play(p);
    let mut work = 0.;
    let mut crossings = 0;
    let mut turns = 0;
    let mut identity = None;
    for _ in 0..hz / 5 {
        advance(&mut linked);
        let m = measurement(&linked);
        crossings += m.crossings;
        work += m.transport_work;
        let body = who(&linked, BALL);
        if let Some(event) = linked.world().resource::<Doorways3>().receipts.get(&body) {
            work += event.transport_work;
            turns += 1;
        }
        let set = physical(&mut linked);
        let (handle, s) = set.soft_bodies.iter().next().unwrap();
        let pin = &s.particle_attachments()[0];
        let id = (handle, pin.particle, pin.local_anchor);
        assert_eq!(*identity.get_or_insert(id), id);
    }
    assert_eq!((turns, crossings), (1, 100));

    // At T the inlet contains the entire sheet and the centre of the sphere.
    let turn = Quat::from_scaled_axis(wb * T) * map.rotation * Quat::from_scaled_axis(-wa * T);
    let centre = VAULT + vb * T;
    let origin = centre + turn * (ORIGIN - va * T);
    let spin = wb - turn * wa;
    let velocity = |x: Vec3| vb - turn * va + spin.cross(x - centre);
    let control = |at: Vec3| {
        let mut q = one(spec.clone());
        q.world.gravity = [0.; 3];
        q.world.fixed_rate = hz as f32;
        let mount = add_mount(&mut q, &spec, origin + at, turn) - at;
        let mut app = play(q);
        let (momentum, angular, work) =
            seed_control(&mut app, |p| velocity(p - at), spin, centre + at);
        (app, mount, momentum, angular, work)
    };
    let (mut flat, mount, expected, initial_angular, energy) = control(Vec3::ZERO);
    // Repeat the same ordinary scene a room away to measure f32 sensitivity.
    let (mut shifted, ..) = control(VAULT);
    let (mut nearby, ..) = control(-VAULT);
    let (_, ball) = dynamics(&mut linked, BALL);
    assert!(ball.translation().distance(mount) < 0.0001);
    assert!(ball.linvel().distance(velocity(mount)) < 0.0001);
    assert!(ball.angvel().distance(spin) < 0.0001);
    let mut peak = 0_f32;
    let mut speed = 0_f32;
    let mut stretch = 0_f32;
    let mut socket = 0_f32;
    let mut residual = 0_f32;
    let mut angular_error = 0_f32;
    let mut flat_error = 0_f32;
    let mut torque_error = 0_f32;
    let mut nearby_load = 0_f32;
    let mut reaction = 0_f32;
    let mut control_reaction = 0_f32;
    let mut control_load = 0_f32;
    let mut load = 0.;
    let mut against = 0.;
    let mut spin_error = 0_f32;
    for _ in 0..hz / 3 {
        advance(&mut flat);
        advance(&mut shifted);
        advance(&mut nearby);
        nearby_load += measurement(&nearby).anchor_impulse.length();
        control_load += measurement(&shifted).anchor_impulse.length();
        advance(&mut linked);
        let m = measurement(&linked);
        assert_eq!(m.crossings, 0);
        load += m.anchor_impulse.length();
        against += measurement(&flat).anchor_impulse.length();
        let (px, vx) = check_image(&mut linked);
        let entity = who(&linked, BALL);
        let set = physical(&mut linked);
        let rb = &set.bodies[set.entity2body()[&entity]];
        let (handle, s) = set.soft_bodies.iter().next().unwrap();
        assert_eq!(s.particle_attachments().len(), 1);
        let pin = &s.particle_attachments()[0];
        assert_eq!(identity, Some((handle, PIN, pin.local_anchor)));
        socket = socket.max(px[PIN as usize].distance(*rb.position() * pin.local_anchor));
        let (panel, rigid) = dynamics(&mut flat, BALL);
        let (_, twin) = dynamics(&mut shifted, BALL);
        control_reaction = control_reaction.max(WEIGHT * twin.linvel().distance(rigid.linvel()));
        peak = peak.max(rb.translation().distance(rigid.translation()));
        speed = speed.max(rb.linvel().distance(rigid.linvel()));
        // The sphere has no other load. Its momentum change gives the
        // time integral of the socket impulse in one common frame.
        reaction = reaction.max(WEIGHT * rb.linvel().distance(rigid.linvel()));
        spin_error = spin_error.max(rb.angvel().distance(rigid.angvel()));
        let mut momentum = rb.linvel() * rb.mass();
        let about = |x: Vec3, v: Vec3, w: Vec3| (x - centre).cross(v * WEIGHT) + INERTIA * w;
        let mut angular = about(rb.translation(), rb.linvel(), rb.angvel());
        let mut ordinary = about(rigid.translation(), rigid.linvel(), rigid.angvel());
        for (i, p) in panel.particles().iter().enumerate() {
            peak = peak.max(p.position().distance(px[i]));
            speed = speed.max(p.velocity().distance(vx[i]));
            momentum += vx[i] * p.mass();
            angular += (px[i] - centre).cross(vx[i] * p.mass());
            ordinary += (p.position() - centre).cross(p.velocity() * p.mass());
        }
        residual = residual.max(momentum.distance(expected));
        angular_error = angular_error.max(angular.distance(initial_angular));
        flat_error = flat_error.max(ordinary.distance(initial_angular));
        torque_error = torque_error.max(angular.distance(ordinary));
        let q = panel.particle_positions().collect::<Vec<_>>();
        stretch = stretch.max((strain(&spec, &px) - strain(&spec, &q)).abs());
    }
    eprintln!(
        "turned socket {hz} Hz, position {peak} m, speed {speed} m/s, spin {spin_error} rad/s, pin {socket} m, load {load} vs {against} N s, strain {stretch}, residual {residual} N s, reaction {reaction} N s, shifted load {control_load} N s, shifted reaction error {control_reaction} N s, nearby load {nearby_load} N s, work {work} vs {energy} J, angular error {angular_error} vs {flat_error}, difference {torque_error} N m s"
    );
    assert!(peak < 0.001 && socket < 0.001 && stretch < 0.01);
    assert!(speed < 0.01 && spin_error < 0.01);
    // The socket's running vector impulse is independent of substep grouping.
    assert!(torque_error < 1e-5 && angular_error < 1e-4 && flat_error < 1e-4);
    assert!(reaction < 1e-5 && control_reaction < 1e-5);
    if b.length() > 50. {
        assert!(against > 0.04);
        for actual in [load, control_load, nearby_load] {
            assert!((actual - against).abs() < against * 0.02);
        }
    } else {
        // Translating the ordinary scene by 5 m changes the sum of the
        // tick magnitudes by up to 18.3 micro-N s at 120 Hz.
        assert!(against > 1e-5 && against < 0.0001);
        for actual in [load, control_load, nearby_load] {
            assert!((actual - against).abs() < 2e-5);
        }
    }
    assert!(residual < 0.0001 && (work - energy).abs() < 0.0001);
}

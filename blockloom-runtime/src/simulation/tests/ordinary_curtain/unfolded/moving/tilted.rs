//! Fold a freely falling cloth through two independently oriented moving frames.
use super::*;

#[test]
fn spinning_inlet_and_tilted_outlet_release_all_material_points_once() {
    const G: f32 = -2.;
    const T: f32 = 0.2;
    let va = Vec3::new(-0.6, 0.12, -0.16);
    let vb = Vec3::new(0.24, -0.25, 0.32);
    let a = Vec3::new(17., 0., 0.);
    let b = Vec3::new(8., -12., 16.);
    let wa = a * 1_f32.to_radians();
    let wb = b * 1_f32.to_radians();
    let yaw = 37_f32;
    let turn = Quat::from_scaled_axis(T * wb)
        * Quat::from_rotation_y((yaw - 90.).to_radians())
        * Quat::from_scaled_axis(-T * wa);
    let sheet = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    for hz in [30, 60, 120] {
        let spec = free_sheet();
        let (mut p, _) = rooms(&spec, hz, G, Some(yaw));
        p.actor_mut("cloth")
            .unwrap()
            .components
            .placement_mut()
            .rotation[1] = 90.;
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
        for _ in 0..hz / 5 {
            advance(&mut linked);
            let m = measurement(&linked);
            crossings += m.crossings;
            work += m.transport_work;
        }
        assert_eq!(crossings, 100);

        let mut control = one(spec.clone());
        control.world.fixed_rate = hz as f32;
        control.world.gravity = [0., G, 0.];
        let mut flat = play(control);
        advance(&mut flat);
        // The inlet turns in its own plane and reaches x = -0.12 at 0.2 s.
        // Start the ordinary simulation there after 24 semi-implicit gravity steps.
        let v = Vec3::Y * (G * T);
        let origin = ORIGIN + v * (T + 1. / 120.) * 0.5;
        let mut delta_k = 0.;
        let mut expected_momentum = Vec3::ZERO;
        let mut mass = 0.;
        {
            let mut query = flat.world_mut().query::<&mut rp::RapierRigidBodySet>();
            let mut set = query.single_mut(flat.world_mut()).unwrap();
            let (_, sb) = set.soft_bodies.iter_mut().next().unwrap();
            for i in 0..sb.num_particles() {
                let r = origin + sheet * Vec3::from(spec.rest(i as u32)) - T * va;
                let x = VAULT + T * vb + turn * r;
                let u = vb + wb.cross(turn * r) + turn * (v - va - wa.cross(r));
                sb.set_particle_position(i, x);
                sb.set_particle_velocity(i, u);
                let m = sb.particles()[i].mass();
                delta_k += 0.5 * m * (u.length_squared() - v.length_squared());
                expected_momentum += u * m;
                mass += m;
            }
        }
        let mut peak = 0_f32;
        let mut velocity = 0_f32;
        let mut stretch = 0_f32;
        let mut residual = 0_f32;
        for tick in 0..=hz / 3 {
            if tick > 0 {
                advance(&mut linked);
                advance(&mut flat);
                assert_eq!(measurement(&linked).crossings, 0);
            }
            let (px, vx) = check_image(&mut linked);
            let reference = physical(&mut flat).soft_bodies.iter().next().unwrap().1;
            let mut momentum = Vec3::ZERO;
            for (i, p) in reference.particles().iter().enumerate() {
                peak = peak.max(p.position().distance(px[i]));
                velocity = velocity.max(p.velocity().distance(vx[i]));
                momentum += vx[i] * p.mass();
            }
            let grav = Vec3::Y * (G * mass * tick as f32 / hz as f32);
            residual = residual.max(momentum.distance(expected_momentum + grav));
            let q = reference.particle_positions().collect::<Vec<_>>();
            stretch = stretch.max((strain(&spec, &px) - strain(&spec, &q)).abs());
        }
        eprintln!(
            "tilted fabric {hz} Hz, peak {peak} m, velocity {velocity} m/s, momentum {residual} N s, strain {stretch}, work {work} vs {delta_k} J"
        );
        assert!((work - delta_k).abs() < 1e-4 && residual < 0.0001);
        assert!(peak < 0.001 && velocity < 0.01 && stretch < 0.01);
    }
}

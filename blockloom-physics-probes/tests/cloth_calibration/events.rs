//! A distant crossing must not re-excite a loaded sheet.
use super::*;
use blockloom_core::physics::cloth::DeformableSurface;

fn pieces(tick: usize, cut: Option<f32>) -> [f32; 4] {
    let f = cut.unwrap_or_else(|| {
        // Deterministic intervals on both sides of the tick, down to one part in two million.
        let a = (tick as u64 + 1).wrapping_mul(0x9e3779b97f4a7c15);
        let b = (a ^ (a >> 21)).wrapping_mul(0x57934afa93568e1f);
        let s = 0.5 * 10_f32.powf(-6. * ((b >> 32) as f32 / u32::MAX as f32));
        if b & 1 == 0 { s } else { 1. - s }
    });
    match tick % 4 {
        0 => [f, 1. - f, 0., 0.],
        1 => [1., 0., 0., 0.],
        2 => [1. - f, 0.25 * f, 0.75 * f, 0.],
        _ => [0.8 * f, 0.05 * f, 0.15 * f, 1. - f],
    }
}

fn trial(grid: [u32; 2], span: f32, cut: Option<f32>) -> [f32; 3] {
    let mut spec = DeformableSurface {
        grid,
        size: [span; 2],
        ..Default::default()
    };
    spec.pins = spec.top();
    spec.validate().unwrap();
    let dt = spec.interval_limit(1. / 60.).unwrap();
    let hz = dt.recip().round() as usize;
    let mut w = world(hz, 1);
    let p = &mut w.integration_parameters;
    p.num_internal_pgs_iterations = 32;
    p.num_internal_stabilization_iterations = 0;
    p.warmstart_coefficient = 1.;
    p.contact_recycling = false;
    w.soft_bodies.set_preload_elements(true);
    w.gravity = -Vector::Y * G;
    let [dx, dy] = spec.spacing();
    let frequency = spec.edge_frequency();
    let [cols, rows] = grid.map(|n| n as usize);
    let mass = spec.density * span * span;
    let weight = mass * G * (rows - 1) as f32 / rows as f32;
    let id = w.insert_soft_body(
        SoftBodyBuilder::cloth(
            spec.rest(0).into(),
            Vector::X * dx,
            -Vector::Y * dy,
            cols,
            rows,
        )
        .mass(mass)
        .particle_radius(spec.margin)
        .linear_damping(spec.damping)
        .can_sleep(false)
        .self_contacts(false)
        .material(SoftBodyMaterial {
            edge_softness: SpringCoefficients::new(frequency, 1.),
            bend_softness: SpringCoefficients::new(frequency * 0.25, 1.),
            ..Default::default()
        })
        .pinned_particles(spec.pins),
    );
    for _ in 0..2 * hz {
        w.step();
    }
    let rest = w.soft_bodies[id].particle_positions().collect::<Vec<_>>();
    let (mut drift, mut speed, mut impulse) = (0_f32, 0_f32, 0_f64);
    for tick in 2 * hz..4 * hz {
        for fraction in pieces(tick, cut) {
            if fraction == 0. {
                continue;
            }
            w.integration_parameters.dt = dt * fraction;
            w.step();
            let body = &w.soft_bodies[id];
            check_state(body);
            for (particle, &initial) in body.particles().iter().zip(&rest) {
                drift = drift.max(particle.position().distance(initial));
                speed = speed.max(particle.velocity().length());
            }
            if tick >= 3 * hz {
                impulse += f64::from(sheet::support(body, 1.));
            }
        }
    }
    let error = (impulse as f32 / weight - 1.).abs();
    assert!(
        drift < 1e-5 && speed < 0.001 && error < 0.005,
        "{grid:?}, {span} m, cut {cut:?}, drift {drift} m, speed {speed} m/s, relative load error {error}"
    );
    [drift, speed, error]
}

#[test]
fn consecutive_short_events_leave_the_sheet_at_rest() {
    trial([14, 6], 0.95, Some(0.0001));
}

#[test]
#[ignore = "160 native loading histories, run in release"]
fn repeated_unequal_intervals_preserve_weight_and_position() {
    let mut peak = [0_f32; 3];
    for grid in [[14, 14], [10, 10], [14, 6], [6, 14], [6, 6]] {
        for span in [0.95, 0.775, 0.41, 1.1] {
            let fixed = [0.00001, 0.0001, 0.005, 0.03, 0.25, 0.5, 0.9999];
            for cut in std::iter::once(None).chain(fixed.map(Some)) {
                let values = trial(grid, span, cut);
                for (max, value) in peak.iter_mut().zip(values) {
                    *max = max.max(value);
                }
            }
        }
    }
    let [d, v, e] = peak;
    eprintln!("160 schedules, peak drift {d} m, speed {v} m/s, relative load error {e}");
}

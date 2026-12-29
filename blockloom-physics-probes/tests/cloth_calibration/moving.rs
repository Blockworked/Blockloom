use super::sheet::{Fixture, ORIGIN, SIDE, sheet};
use super::*;
use std::time::Instant;

// Match the fixed-resolution stiff canvas used by the independent contact probes.
fn candidate() -> SoftBodyBuilder {
    let pitch = SIDE / 9.;
    SoftBodyBuilder::cloth(ORIGIN, Vector::X * pitch, -Vector::Y * pitch, 10, 10)
        .mass(SIDE * SIDE * 0.35)
        .particle_radius(0.005)
        .linear_damping(2.)
        .can_sleep(false)
        .pinned_particles((0..10).map(|i| i * 10))
        .material(SoftBodyMaterial {
            edge_softness: SpringCoefficients::new(120., 1.),
            bend_softness: SpringCoefficients::new(30., 1.),
            ..Default::default()
        })
}

struct Trace {
    hem: Vec<Vector>,
    peak: f32,
    bend: f32,
    p95: f32,
    pin_error: f32,
    travel: f32,
    solve_us: [f32; 2],
}

fn run(builder: SoftBodyBuilder, hz: usize, steps: usize, pgs: usize) -> Trace {
    let mut w = world(hz, steps);
    let params = &mut w.integration_parameters;
    params.num_internal_pgs_iterations = pgs;
    if pgs == 32 {
        params.num_internal_stabilization_iterations = 0;
        params.contact_recycling = false;
        params.contact_softness.natural_frequency = 1e6;
        params.static_contact_softness.natural_frequency = 1e6;
    }
    let id = w.insert_soft_body(builder);
    let rest = w.soft_bodies[id].particle_positions().collect::<Vec<_>>();
    let mut hem = Vec::new();
    let mut strain = Vec::new();
    let mut times = Vec::new();
    let mut bend = 0_f32;
    let mut pin_error = 0_f32;
    let mut travel = 0_f32;
    for tick in 1..=4 * hz {
        let time = tick as f32 / hz as f32;
        let offset = Vector::Z * (0.1 * (2. * time).sin());
        let wind = Vector::Z * (-7. + 4. * (3. * time).sin());
        let body = &mut w.soft_bodies[id];
        body.reset_forces(false);
        for (i, x) in rest.iter().enumerate() {
            if i % 10 == 0 {
                body.set_particle_kinematic_target(i, *x + offset);
            } else {
                body.add_particle_force(i, body.particles()[i].mass() * wind, false);
            }
        }
        let start = Instant::now();
        w.step();
        times.push(start.elapsed().as_secs_f32() * 1e6);
        let body = &w.soft_bodies[id];
        check_state(body);
        for i in (0..100).step_by(10) {
            pin_error = pin_error.max(body.particle_position(i).distance(rest[i] + offset));
        }
        travel = travel.max(body.particle_position(49).distance(rest[49]));
        for edge in body.edges() {
            let [a, b] = edge.vertices.map(|i| body.particle_position(i as usize));
            let e = (a.distance(b) / edge.rest_length - 1.).abs();
            if edge.kind == SoftBodyEdgeKind::Structural {
                strain.push(e);
            } else {
                bend = bend.max(e);
            }
        }
        // Compare the same 120 instants at every outer rate.
        if tick % (hz / 30) == 0 {
            hem.push((body.particle_position(49) + body.particle_position(59)) * 0.5);
        }
    }
    assert!(pin_error < 0.001 && travel > 0.1);
    assert_eq!(hem.len(), 120);
    strain.sort_unstable_by(f32::total_cmp);
    times.sort_unstable_by(f32::total_cmp);
    Trace {
        hem,
        peak: *strain.last().unwrap(),
        p95: strain[(strain.len() - 1) * 95 / 100],
        bend,
        pin_error,
        travel,
        solve_us: [50, 95].map(|p| times[(times.len() - 1) * p / 100]),
    }
}

#[test]
fn ten_by_ten_canvas_follows_the_moving_top_without_excess_strain() {
    let t = run(sheet(9, Fixture::Canvas), 60, 4, 1);
    println!(
        "canvas 10x10 hz=60 steps=4 pin_error_m={} bottom_travel_m={} peak_abs_strain={} bend={}",
        t.pin_error, t.travel, t.peak, t.bend
    );
    assert!(t.peak.max(t.bend) < 0.05);
}

#[test]
fn stiff_canvas_compares_stock_and_portal_substeps_against_the_refined_hem() {
    let reference = run(candidate(), 120, 8, 32);
    assert!(reference.peak < 0.05);
    for hz in RATES {
        for steps in SUBSTEPS {
            for pgs in [1, 32] {
                let cloth = candidate();
                let total = pgs + cloth.particle_settings.additional_pgs_iterations;
                let t = run(cloth, hz, steps, pgs);
                let mean_square = t
                    .hem
                    .iter()
                    .zip(&reference.hem)
                    .map(|(a, b)| a.distance_squared(*b))
                    .sum::<f32>()
                    / t.hem.len() as f32;
                let rms_mm = mean_square.sqrt() * 1000.;
                println!(
                    "stiff 10x10 hz={hz} steps={steps} base_pgs={pgs} total_pgs={total} pin_mm={:.4} hem_rms_mm={rms_mm:.3} p95_strain={:.5} peak_strain={:.5} bend={:.5} step_us_p50_p95={:.1?}",
                    t.pin_error * 1000.,
                    t.p95,
                    t.peak,
                    t.bend,
                    t.solve_us
                );
                if (hz, steps, pgs) == (60, 4, 1) {
                    assert!(t.peak < 0.05);
                }
            }
        }
    }
}

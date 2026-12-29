//! Study 451. Native Rapier soft-body calibration without rigid obstacles.
//! Rates count world steps. Peaks are sampled on writeback, after all solver substeps.
use rapier3d::prelude::*;
use std::f32::consts::TAU;

const RATES: [usize; 3] = [30, 60, 120];
const SUBSTEPS: [usize; 4] = [1, 2, 4, 8];
const G: f32 = 9.81;
const SWEEPS: usize = 16;

fn world(hz: usize, substeps: usize) -> PhysicsWorld {
    let mut w = PhysicsWorld::default();
    let p = &mut w.integration_parameters;
    p.dt = 1. / hz as f32;
    p.num_solver_iterations = substeps;
    p.soft_bodies.max_extra_substeps = 0;
    w
}

fn check_state(body: &SoftBody) {
    assert!(body.is_enabled(), "quarantined soft body");
    assert!(
        body.particles()
            .iter()
            .all(|p| p.position().is_finite() && p.velocity().is_finite())
    );
}

fn momentum(body: &SoftBody) -> Vector {
    body.particles()
        .iter()
        .map(|p| p.mass() * p.velocity())
        .sum()
}

fn kinetic(body: &SoftBody) -> f32 {
    body.particles()
        .iter()
        .map(|p| 0.5 * p.mass() * p.velocity().length_squared())
        .sum()
}

// Rapier normalizes frequency by the edge's effective mass, including any fixed endpoint.
fn edge_spring(k: f32, inv_mass: f32, damping: f32) -> SpringCoefficients<f32> {
    SpringCoefficients::new((k * inv_mass).sqrt() / TAU, damping)
}

#[test]
fn free_spring_preserves_momentum_and_converges_to_one_hertz() {
    // One undamped 1 Hz mode, with a translation perpendicular to the spring.
    let reduced_mass = 0.75;
    let k = reduced_mass * TAU * TAU;
    let speed = 0.5;
    let initial = 0.5 * reduced_mass * speed * speed;
    for hz in RATES {
        let mut previous_loss = 1.0;
        for steps in SUBSTEPS {
            let mut w = world(hz, steps);
            w.gravity = Vector::ZERO;
            let id = w.insert_soft_body(
                SoftBodyBuilder::new(vec![Vector::ZERO, Vector::X])
                    .edges(vec![[0, 1]])
                    .masses(vec![1., 3.])
                    .softness(edge_spring(k, 1. / reduced_mass, 0.))
                    .additional_pgs_iterations(0)
                    .no_surface_collider()
                    .can_sleep(false),
            );
            let body = &mut w.soft_bodies[id];
            body.apply_impulse(0.25 * Vector::Y, true);
            body.apply_particle_impulse(0, -reduced_mass * speed * Vector::X, true);
            body.apply_particle_impulse(1, reduced_mass * speed * Vector::X, true);
            let h = 1. / (hz * steps) as f32;
            let mut loss = 0.;
            let mut max_error = 0_f32;
            let mut momentum_error = 0_f32;
            for tick in 1..=hz {
                w.step();
                let body = &w.soft_bodies[id];
                check_state(body);
                momentum_error = momentum_error.max(momentum(body).distance(Vector::Y));
                let extension = (body.particle_position(1) - body.particle_position(0)).x - 1.;
                let velocity = (body.particle_velocity(1) - body.particle_velocity(0)).x;
                let energy = 0.5 * (reduced_mass * velocity.powi(2) + k * extension.powi(2));
                loss = 1. - energy / initial;
                // Backward Euler has a known phase and amplitude for a single linear spring.
                let n = (tick * steps) as f32;
                let phase = n * (TAU * h).atan();
                let decay = (1. + (TAU * h).powi(2)).powf(-0.5 * n);
                assert!((velocity / speed - phase.cos() * decay).abs() < 0.001);
                assert!((extension * TAU / speed - phase.sin() * decay).abs() < 0.001);
                let exact = speed / TAU * (TAU * tick as f32 / hz as f32).sin();
                max_error = max_error.max((extension - exact).abs());
            }
            println!(
                "spring hz={hz} steps={steps} energy_loss={loss:.6} peak_error_m={max_error:.6} momentum_error={momentum_error:.8}"
            );
            assert!(momentum_error < 1e-5 && (0.0..previous_loss).contains(&loss));
            previous_loss = loss;
            if (hz, steps) == (120, 8) {
                assert!(loss < 0.05 && max_error < 0.002);
            }
        }
    }
}

#[test]
fn warm_elements_balance_the_chain_in_both_particle_orders() {
    // Equal natural frequencies give the pinned spring twice the free stiffness.
    let n = 13;
    let frequency = 120. * n as f32 / 9.;
    let length = 0.95;
    let expected = G * (n as f32 / (TAU * frequency)).powi(2);
    for reverse in [false, true] {
        let mut w = world(120, 1);
        assert!(!w.soft_bodies.set_preload_elements(true));
        w.integration_parameters.num_internal_pgs_iterations = 32;
        w.integration_parameters
            .num_internal_stabilization_iterations = 0;
        let (pin, end) = if reverse { (n, 0) } else { (0, n) };
        let bottom = -Vector::Y * length;
        let (a, b) = if reverse {
            (bottom, Vector::ZERO)
        } else {
            (Vector::ZERO, bottom)
        };
        let id = w.insert_soft_body(
            SoftBodyBuilder::rope(a, b, n + 1)
                .bend_edges(Vec::new())
                .no_surface_collider()
                .particle_mass(1. / n as f32)
                .pinned_particles([pin as u32])
                .softness(SpringCoefficients::new(frequency, 1.))
                .linear_damping(2.)
                .can_sleep(false),
        );
        let mut worst = 0_f32;
        for step in 0..360 {
            w.step();
            let chain = &w.soft_bodies[id];
            check_state(chain);
            if step >= 240 {
                let stretch =
                    chain.particle_position(pin).y - chain.particle_position(end).y - length;
                worst = worst.max((stretch / expected - 1.).abs());
            }
        }
        // An unrelated collision can split a later tick at any fraction.
        let dt = w.integration_parameters.dt;
        let mut speed = 0_f32;
        for cut in [0.5, 0.25, 0.01, 0.0001, 0.9999] {
            for _ in 0..120 {
                for part in [cut, 1. - cut] {
                    w.integration_parameters.dt = part * dt;
                    w.step();
                    let chain = &w.soft_bodies[id];
                    check_state(chain);
                    let stretch =
                        chain.particle_position(pin).y - chain.particle_position(end).y - length;
                    worst = worst.max((stretch / expected - 1.).abs());
                    for p in chain.particles() {
                        speed = speed.max(p.velocity().length());
                    }
                }
            }
        }
        assert!(speed < 0.001, "chain pin={pin} speed={speed} m/s");
        println!("chain pin={pin} extension_m={expected} worst_rel_error={worst}");
        assert!(worst < 0.005);
        assert!(w.soft_bodies.set_preload_elements(false));
        assert!(!w.soft_bodies.set_preload_elements(false));
    }
}

#[test]
fn axial_load_converges_to_the_distributed_weight_solution() {
    // Two metres, 1 kg on N free nodes, axial rigidity EA = 1000 N.
    let mut qualified = 0;
    for n in [8, 32, 64] {
        let count = n as f32;
        let k = 1000. * count / 2.;
        let target = G * (count + 1.) / (1000. * count);
        for hz in RATES {
            for steps in SUBSTEPS {
                let mut w = world(hz, steps);
                let mut rod = SoftBodyBuilder::rope(Vector::ZERO, -2. * Vector::Y, n + 1)
                    .bend_edges(Vec::new())
                    .no_surface_collider()
                    .particle_mass(count.recip())
                    .pinned_particles([0])
                    .softness(edge_spring(k, 2. * count, 0.))
                    .additional_pgs_iterations(SWEEPS - 1)
                    .linear_damping(2.)
                    .can_sleep(false);
                rod.edge_softness.push((0, edge_spring(k, count, 0.)));
                let id = w.insert_soft_body(rod);
                let mut worst = 0_f32;
                let mut tension = 0.;
                let mut peak = 0_f32;
                for tick in 1..=6 * hz {
                    w.step();
                    let body = &w.soft_bodies[id];
                    check_state(body);
                    assert_eq!(body.particle_position(0), Vector::ZERO);
                    let extension = -body.particle_position(n).y - 2.;
                    assert!(
                        extension.abs() < 100.,
                        "divergent rod n={n} hz={hz} steps={steps}"
                    );
                    for edge in body.edges() {
                        let [a, b] = edge.vertices.map(|i| body.particle_position(i as usize));
                        peak = peak.max((a.distance(b) / edge.rest_length - 1.).abs());
                    }
                    if tick > 5 * hz {
                        worst = worst.max((extension / target - 1.).abs());
                        tension += body.edges()[0].impulse() * steps as f32;
                    }
                }
                println!(
                    "rod n={n} hz={hz} steps={steps} target_m={target:.6} tail_rel_error={worst:.6} peak_strain={peak:.6} mean_support_N={tension:.5}"
                );
                if worst < 0.05 {
                    qualified += 1;
                }
                // The full sweep exposes inadequate budgets. Gate the refined solve at each N.
                if (hz, steps) == (120, 8) {
                    assert!(
                        worst < 0.05 && (tension / G - 1.).abs() < 0.05,
                        "n={n}, error={worst}, support={tension}"
                    );
                }
            }
        }
    }
    println!(
        "rod schedules within 5% of the static oracle = {qualified}/36, sweeps per substep = {SWEEPS}"
    );
}

#[path = "cloth_calibration/events.rs"]
mod events;
#[path = "cloth_calibration/moving.rs"]
mod moving;
#[path = "cloth_calibration/sheet.rs"]
mod sheet;

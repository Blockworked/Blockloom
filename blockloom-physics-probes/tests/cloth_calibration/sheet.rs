use super::*;

pub(super) const SIDE: f32 = 0.95;
const DENSITY: f32 = 0.32; // kg/m^2
const STIFFNESS: f32 = 400.; // N/m of in-plane extension per square
pub(super) const ORIGIN: Vector = Vector::new(0., 1.6, 0.45);

#[derive(Clone, Copy)]
pub(super) enum Fixture {
    Axial,
    Canvas,
    Free,
}

// Corner and boundary particles own quarter and half cells. Only the top row is pinned.
pub(super) fn sheet(n: usize, fixture: Fixture) -> SoftBodyBuilder {
    let pitch = SIDE / n as f32;
    let side = n + 1;
    let weight = |i| if i == 0 || i == n { 0.5 } else { 1. };
    let free = matches!(fixture, Fixture::Free);
    let mut cloth =
        SoftBodyBuilder::cloth(ORIGIN, pitch * Vector::X, -pitch * Vector::Y, side, side)
            .particle_radius(0.005)
            .linear_damping(if free { 0. } else { 2. })
            .can_sleep(free)
            .additional_pgs_iterations(SWEEPS - 1);
    let pinned = |i: usize| !free && i.is_multiple_of(side);
    for i in 0..side * side {
        cloth
            .masses
            .push(DENSITY * pitch * pitch * weight(i / side) * weight(i % side));
        if pinned(i) {
            cloth.pinned.push(i as u32);
        }
    }
    if matches!(fixture, Fixture::Axial) {
        // No diagonals or second neighbors in the analytical tensile coupon.
        cloth
            .edges
            .retain(|[a, b]| a.abs_diff(*b) == 1 || a.abs_diff(*b) as usize == side);
        cloth.bend_edges.clear();
    }
    for (i, vertices) in cloth.edges.iter().chain(&cloth.bend_edges).enumerate() {
        let [a, b] = vertices.map(|j| j as usize);
        let inv = |j: usize| {
            if pinned(j) {
                0.
            } else {
                cloth.masses[j].recip()
            }
        };
        let inverse_mass = inv(a) + inv(b);
        if inverse_mass == 0. {
            continue;
        }
        // A boundary thread carries half a strip. Shear and second-neighbor springs are softer.
        let width = if a / side == b / side {
            weight(a / side)
        } else if a % side == b % side {
            weight(a % side)
        } else {
            0.1
        };
        let factor = if i < cloth.edges.len() { 1. } else { 0.01 };
        let spring = edge_spring(STIFFNESS * width * factor, inverse_mass, 0.15);
        cloth.edge_softness.push((i as u32, spring));
    }
    cloth
}

fn elastic_energy(body: &SoftBody) -> f32 {
    body.edges()
        .iter()
        .filter_map(|edge| {
            let spring = edge.softness?;
            let [a, b] = edge.vertices.map(|j| &body.particles()[j as usize]);
            let extension = a.position().distance(b.position()) - edge.rest_length;
            let k = spring.angular_frequency().powi(2) / (a.inv_mass() + b.inv_mass());
            Some(0.5 * k * extension.powi(2))
        })
        .sum()
}

// The edge impulse is the last solver substep's impulse. Sum only edges crossing the pin cut.
pub(super) fn support(body: &SoftBody, inv_h: f32) -> f32 {
    body.edges()
        .iter()
        .map(|edge| {
            let [a, b] = edge.vertices.map(|j| &body.particles()[j as usize]);
            let force = edge.impulse() * inv_h;
            match (a.is_pinned(), b.is_pinned()) {
                (true, false) => (a.position() - b.position()).normalize().y * force,
                (false, true) => (b.position() - a.position()).normalize().y * force,
                _ => 0.,
            }
        })
        .sum()
}

fn sample_strain(body: &SoftBody, maxima: &mut [f32]) {
    for (edge, max) in body.edges().iter().zip(maxima) {
        let [a, b] = edge.vertices.map(|j| body.particle_position(j as usize));
        *max = max.max((a.distance(b) / edge.rest_length - 1.).abs());
    }
}

fn static_sheet(n: usize, fixture: Fixture, hz: usize, steps: usize) -> f32 {
    let mut w = world(hz, steps);
    let id = w.insert_soft_body(sheet(n, fixture));
    let side = n + 1;
    let body = &w.soft_bodies[id];
    assert_eq!(body.num_particles(), side * side);
    assert_eq!(body.boundary().len(), 2 * n * n);
    assert!((body.mass() - DENSITY * SIDE * SIDE).abs() < 1e-5);
    let weight = body
        .particles()
        .iter()
        .filter(|p| !p.is_pinned())
        .map(|p| G * p.mass())
        .sum::<f32>();
    let rest = body.particle_positions().collect::<Vec<_>>();
    let mut maxima = vec![0.; body.edges().len()];
    let mut sag = 0.;
    let mut reaction = 0.;
    let mut peak_excess = 0_f32;
    for tick in 1..=3 * hz {
        w.step();
        let body = &w.soft_bodies[id];
        check_state(body);
        sample_strain(body, &mut maxima);
        for i in (0..side * side).step_by(side) {
            assert!(rest[i].distance(body.particle_position(i)) < 0.001);
        }
        let potential = body
            .particles()
            .iter()
            .zip(&rest)
            .map(|(p, r)| G * p.mass() * (p.position().y - r.y))
            .sum::<f32>();
        peak_excess = peak_excess.max(kinetic(body) + elastic_energy(body) + potential);
        if tick > 2 * hz {
            let mean = (n..side * side)
                .step_by(side)
                .map(|i| rest[i].y - body.particle_position(i).y)
                .sum::<f32>()
                / side as f32;
            sag += mean / hz as f32;
            reaction += support(body, (hz * steps) as f32) / hz as f32;
        }
    }
    maxima.sort_unstable_by(f32::total_cmp);
    let peak = maxima[maxima.len() - 1];
    let p95 = maxima[95 * (maxima.len() - 1) / 100];
    let support_error = (reaction / weight - 1.).abs();
    println!(
        "sheet n={n} hz={hz} steps={steps} mean_sag_m={sag:.7} p95_edge_peak={p95:.6} peak_strain={peak:.6} support_error={support_error:.6} excess_J={peak_excess:.7}"
    );
    if (hz, steps) == (120, 8) {
        assert!(
            support_error < 0.05 && peak < 0.05,
            "n={n}, support error {support_error}, strain {peak}"
        );
        assert!(
            peak_excess < 0.01 * weight * sag,
            "n={n}, excess {peak_excess} J"
        );
    }
    sag
}

#[test]
fn sheet_refinement_holds_density_and_terminal_extension() {
    // Integrate the self-weight tension over the height. Half mass on the bottom edge
    // makes this exact for the discrete coupon too.
    let target = DENSITY * G * SIDE * SIDE / (2. * STIFFNESS);
    let measured = static_sheet(9, Fixture::Axial, 120, 8);
    assert!(
        (measured / target - 1.).abs() < 0.05,
        "axial coupon {measured} vs {target}"
    );
    let mut refined = [0.; 3];
    for (i, n) in [4, 8, 16].into_iter().enumerate() {
        for hz in RATES {
            for steps in SUBSTEPS {
                let sag = static_sheet(n, Fixture::Canvas, hz, steps);
                if (hz, steps) == (120, 8) {
                    refined[i] = sag;
                }
            }
        }
    }
    for sag in refined {
        assert!(
            (sag / refined[2] - 1.).abs() < 0.05,
            "refined sag {refined:?}"
        );
    }
}

#[test]
fn resting_canvas_wakes_then_sleeps_after_the_quiet_interval() {
    let mut w = world(60, 4);
    w.gravity = Vector::ZERO;
    let id = w.insert_soft_body(sheet(9, Fixture::Free));
    for _ in 0..240 {
        w.step();
    }
    let body = &mut w.soft_bodies[id];
    assert!(body.is_sleeping());
    let start = body.particle_position(21);
    let impulse = body.particles()[21].mass() * Vector::X;
    body.apply_particle_impulse(21, impulse, true);
    let mut moved = 0_f32;
    for tick in 1..=240 {
        w.step();
        let body = &w.soft_bodies[id];
        check_state(body);
        let time = tick as f32 * w.integration_parameters.dt;
        if body.is_sleeping() {
            // Sleeping explicitly zeroes residual velocities. Account for that transition separately.
            assert!(time >= RigidBodyActivation::default_time_until_sleep());
            assert!(moved > 0.001);
            assert!(body.particle_velocities().all(|v| v == Vector::ZERO));
            println!("canvas slept again at {time} s, peak particle travel {moved} m");
            return;
        }
        moved = moved.max(body.particle_position(21).distance(start));
    }
    panic!("canvas did not return to sleep");
}

#[test]
fn free_canvas_preserves_linear_and_angular_impulse_while_awake() {
    let mut w = world(60, 4);
    w.gravity = Vector::ZERO;
    let id = w.insert_soft_body(sheet(9, Fixture::Free).can_sleep(false));
    let body = &mut w.soft_bodies[id];
    let point = body.particle_position(21);
    let impulse = body.particles()[21].mass() * Vector::X;
    let spin = (point - ORIGIN).cross(impulse);
    body.apply_particle_impulse(21, impulse, true);
    let initial = kinetic(body);
    let mut max_p = 0_f32;
    let mut max_l = 0_f32;
    for _ in 0..30 {
        w.step();
        let body = &w.soft_bodies[id];
        check_state(body);
        assert!(!body.is_sleeping());
        let angular: Vector = body
            .particles()
            .iter()
            .map(|p| (p.position() - ORIGIN).cross(p.mass() * p.velocity()))
            .sum();
        max_p = max_p.max(momentum(body).distance(impulse));
        max_l = max_l.max(angular.distance(spin));
        assert!(kinetic(body) + elastic_energy(body) < initial * 1.01);
    }
    let body = &w.soft_bodies[id];
    let retained = (kinetic(body) + elastic_energy(body)) / initial;
    println!(
        "free canvas momentum_error={max_p:.8} angular_momentum_error={max_l:.8} energy_retained={retained:.5}"
    );
    assert!(max_p < 0.001 * impulse.length() && max_l < 0.01 * spin.length());
    assert!(retained > 0. && retained < 1.);
}

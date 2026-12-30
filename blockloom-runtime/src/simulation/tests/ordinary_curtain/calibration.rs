//! Compare the authored canvas with gravity and its effective spring stiffness.
use super::*;
use bevy_rapier3d::rapier::dynamics::{SoftBody, SoftBodyEdgeKind};

// A cut just below the pins carries the weight of the free particles.
// The pinned end has zero mobility, so the reduced mass is the free end's mass.
fn support_from_extension(sheet: &SoftBody, frequency: f64) -> f64 {
    let mut total = 0.;
    for edge in sheet.edges() {
        let [a, b] = edge.vertices.map(|i| &sheet.particles()[i as usize]);
        let (pin, free) = match (a.is_pinned(), b.is_pinned()) {
            (true, false) => (a, b),
            (false, true) => (b, a),
            _ => continue,
        };
        let ratio = if edge.kind == SoftBodyEdgeKind::Bend {
            0.25
        } else {
            1.
        };
        let delta = pin.position().as_dvec3() - free.position().as_dvec3();
        let k = f64::from(free.mass()) * (std::f64::consts::TAU * frequency * ratio).powi(2);
        total += k * (delta.length() - f64::from(edge.rest_length)) * delta.normalize().y;
    }
    total
}

#[test]
fn hanging_weight_matches_pin_rows_and_settled_extension_at_authored_resolutions() {
    let mut worst = 0f64;
    for [cols, rows] in [[6, 6], [10, 10], [14, 14], [6, 14], [14, 6]] {
        let mut spec = DeformableSurface {
            grid: [cols, rows],
            ..default()
        };
        spec.pins = spec.top();
        let [w, h] = spec.size.map(f64::from);
        let pitch = (w / f64::from(cols - 1)).min(h / f64::from(rows - 1));
        let hz = 120. * (0.95 / 9.) / pitch;
        let mass = f64::from(spec.density) * w * h;
        let weight = 9.81 * mass * f64::from(rows - 1) / f64::from(rows);
        let mut rest = None;
        for rate in [30, 60, 120] {
            let mut p = one(spec.clone());
            p.world.gravity = [0., -9.81, 0.];
            p.world.fixed_rate = rate as f32;
            let mut app = play(p);
            let mut load = 0.;
            let mut tension = 0.;
            let mut peak = 0_f32;
            let mut max_v = 0_f32;
            let mut max_error = 0_f32;
            for j in 0..rate * 3 {
                advance(&mut app);
                let report = measurement(&app);
                assert_eq!(report.segments, 120 / rate);
                peak = peak.max(report.peak_strain);
                if j < rate * 2 {
                    continue;
                }
                load += f64::from(report.anchor_impulse.y);
                let s = physical(&mut app).soft_bodies.iter().next().unwrap().1;
                let mut total = 0.;
                for (i, p) in s.particles().iter().enumerate() {
                    total += f64::from(p.mass());
                    assert_eq!(p.is_pinned(), (i as u32).is_multiple_of(rows));
                    if p.is_pinned() {
                        max_error =
                            max_error.max(p.position().distance(spec.rest(i as u32).into()));
                    }
                    max_v = max_v.max(p.velocity().length());
                }
                assert!((total - mass).abs() < 1e-6);
                tension += support_from_extension(s, hz) / f64::from(rate);
            }
            let points = &frame(&app, "cloth").current;
            let drift = points
                .iter()
                .zip(rest.get_or_insert_with(|| points.clone()).iter())
                .map(|(a, b)| a.distance(*b))
                .fold(0_f32, f32::max);
            eprintln!(
                "{cols}x{rows} at {rate} Hz, weight {weight:.5} N, rows {load:.5} N, extension {tension:.5} N, peak strain {peak:.6}, max speed {max_v:.7} m/s, pin {max_error} m, drift {drift} m"
            );
            assert!((load / weight - 1.).abs() < 0.01);
            worst = worst.max((tension / weight - 1.).abs());
            assert!(peak < 0.05 && max_error < 0.0001 && max_v < 0.001 && drift < 0.0001);
        }
    }
    assert!(worst < 0.005, "worst error {worst}");
}

#[test]
fn short_grid_spacing_subdivides_the_shared_clock_without_changing_the_fabric() {
    for (size, rate, expected) in [
        (0.35, 60., 6),
        (0.091, 30., 44),
        (0.091, 120., 11),
        (0.077, 30., 48),
        (0.03, 120., 31),
    ] {
        let mut spec = DeformableSurface {
            size: [size; 2],
            grid: [14; 2],
            ..default()
        };
        spec.pins = spec.top();
        let mut project = one(spec.clone());
        project.world.fixed_rate = rate;
        project.world.gravity = [0., -9.81, 0.];
        let mut app = play(project);
        let mut peak = 0_f32;
        let mut impulse = 0_f32;
        for i in 0..rate as usize {
            advance(&mut app);
            let report = measurement(&app);
            assert_eq!(report.segments, expected);
            peak = peak.max(report.peak_strain);
            let intervals = &app.world().resource::<Doorways3>().accepted_intervals;
            assert!((intervals.iter().sum::<f32>() - rate.recip()).abs() < 1e-7);
            if i >= rate as usize / 2 {
                impulse += report.anchor_impulse.y;
            }
        }
        let weight = size * size * spec.density * 9.81 * 13. / 14.;
        eprintln!(
            "{size} m at {rate} Hz, {expected} intervals, peak {peak}, load {} N vs {weight}",
            impulse * 2.
        );
        assert!(peak < 0.01);
        assert!((2. * impulse / weight - 1.).abs() < 0.005);
        assert_eq!(counts(&mut app), [1, 1, 1]);
    }
}

#[test]
fn impossible_grid_step_refuses_before_any_partial_motion() {
    let mut spec = DeformableSurface {
        size: [0.07; 2],
        grid: [14; 2],
        ..default()
    };
    spec.pins = spec.top();
    let mut project = one(spec);
    project.world.fixed_rate = 30.;
    let mut app = play(project);
    app.update();
    let doors = app.world().resource::<Doorways3>();
    assert!(doors.stopped.is_some_and(|s| s.contains("Cloth springs")));
    assert!(doors.accepted_intervals.is_empty());
    assert!(surface(&app, "cloth").frame.is_none());
}

#[test]
fn unrelated_subtick_bends_cannot_pump_a_resting_sheet() {
    use crate::controller::KinematicPath;
    use blockloom_core::scene::{BodyKind, Physics};

    #[derive(Resource)]
    struct Cuts(&'static [f32]);
    const AT: Vec3 = Vec3::new(3., 0., 0.);
    fn bend(mut commands: Commands, engine: NonSend<Engine>, cuts: Res<Cuts>) {
        let points = cuts
            .0
            .iter()
            .map(|&f| (f, AT + Vec3::Y * (0.01 * f * (1. - f))))
            .collect();
        commands
            .entity(engine.entities["arm"])
            .insert(KinematicPath(points));
    }

    let mut spec = DeformableSurface {
        grid: [14; 2],
        ..default()
    };
    spec.pins = spec.top();
    let weight = f64::from(0.95 * 0.95 * spec.density * 9.81 * 13. / 14.);
    let mut project = one(spec);
    project.world.fixed_rate = 120.;
    project.world.gravity = [0., -9.81, 0.];
    let mut arm = ball("arm", AT, 0.1, 1.);
    arm.components.set_physics(Physics {
        body: BodyKind::Kinematic,
        mass: None,
        ..arm.physics()
    });
    project.add_actor(arm);
    let mut app = play(project);
    for _ in 0..240 {
        advance(&mut app);
    }
    let settled = frame(&app, "cloth").current.clone();
    app.add_systems(
        FixedUpdate,
        bend.after(crate::world::SimulationSet)
            .before(crate::doorways3::sync),
    );
    let mut stable = true;
    const PATTERNS: &[&[f32]] = &[
        &[0.5],
        &[0.25],
        &[0.01],
        &[0.0001],
        &[0.9999],
        &[0.000065, 0.0001],
        &[0.25, 0.2501, 0.25011, 0.75],
    ];
    for &cuts in PATTERNS {
        app.insert_resource(Cuts(cuts));
        let (mut speed, mut shift, mut load) = (0_f32, 0_f32, 0_f64);
        let mut error = 0_f64;
        for _ in 0..120 {
            advance(&mut app);
            let times = &app.world().resource::<Doorways3>().accepted_intervals;
            assert_eq!(times.len(), cuts.len() + 1);
            let mut t = 0.;
            for (&dt, &fraction) in times.iter().zip(cuts) {
                t += dt;
                assert!((t * 120. - fraction).abs() < 1e-6);
            }
            load += f64::from(measurement(&app).anchor_impulse.y);
            let s = physical(&mut app).soft_bodies.iter().next().unwrap().1;
            for (p, base) in s.particles().iter().zip(&settled) {
                speed = speed.max(p.velocity().length());
                shift = shift.max(p.position().distance(*base));
            }
            let force = support_from_extension(s, 120. * 13. / 9.);
            error = error.max((force / weight - 1.).abs());
        }
        eprintln!(
            "event fractions {cuts:?}, shift {shift} m, speed {speed} m/s, force error {error}, load {load} N vs {weight}"
        );
        stable &=
            error < 0.005 && (load / weight - 1.).abs() < 0.005 && speed < 0.001 && shift < 0.0001;
    }
    assert!(stable);
}

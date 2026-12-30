use super::*;
use bevy::math::Quat;
use bevy_rapier3d::rapier::parry::shape::{Ball, Capsule, Cuboid, Cylinder};

const FACE: [[u32; 3]; 1] = [[0, 1, 2]];
const PLANE: [Vec3; 3] = [
    Vec3::new(-2., -2., 0.),
    Vec3::new(2., -2., 0.),
    Vec3::new(0., 2., 0.),
];
const EDGE: [Vec3; 3] = [
    Vec3::new(-1., 0., 0.),
    Vec3::new(1., 0., 0.),
    Vec3::new(0., 1., 0.),
];

fn at(point: Vec3) -> Pose {
    Pose::from_parts(point, Quat::IDENTITY)
}

#[track_caller]
fn hit(outcome: Outcome, expected: f32) {
    let Outcome::Hit(t) = outcome else {
        panic!("expected hit at {expected}, got {outcome:?}");
    };
    assert!(
        t > 0. && t <= 1. && (t - expected).abs() < 2e-5,
        "{t} vs {expected}"
    );
}

#[test]
fn a_narrow_probe_meets_the_skin_between_particles_at_all_three_rates() {
    let surface = blockloom_core::physics::cloth::DeformableSurface::default();
    let pitch = 0.95_f32 / 9.;
    let origin = Vec3::new(0., 1.6, 0.45);
    let nodes: [Vec3; 100] = std::array::from_fn(|i| {
        origin + Vec3::from_array(surface.rest(i as u32)) + 0.475 * Vec3::X
    });
    let faces = surface.triangles();
    let aim = origin + Vec3::new(4. + 2. / 3., -4. - 1. / 3., 0.) * pitch;
    assert!(nodes.iter().all(|p| p.distance(aim) > 0.021));
    let sphere = Ball::new(0.016);
    let mut others = faces.clone();
    others.retain(|&f| f != [44, 54, 55]);
    assert_eq!(others.len() + 1, faces.len());
    assert_eq!(
        inspect(
            &nodes,
            &nodes,
            &others,
            0.005,
            &sphere,
            at(aim - 0.055 * Vec3::Z),
            at(aim + 0.055 * Vec3::Z)
        ),
        Outcome::Clear
    );
    for rate in [30_f32, 60., 120.] {
        for speed in [1_f32, 2., 4.] {
            for sign in [1_f32, -1.] {
                let pose = |travel: f32| at(aim + sign * (travel - 0.055) * Vec3::Z);
                let distance = speed / rate;
                let mut start = 0.;
                loop {
                    let end = (start + distance).min(0.1_f32);
                    let result = inspect(
                        &nodes,
                        &nodes,
                        &faces,
                        0.005,
                        &sphere,
                        pose(start),
                        pose(end),
                    );
                    if end < 0.034 {
                        assert_eq!(result, Outcome::Clear);
                    } else {
                        let Outcome::Hit(t) = result else {
                            panic!("{result:?}");
                        };
                        let travel = start + t * (end - start);
                        assert!(
                            (travel - 0.034).abs() < 1e-6,
                            "{rate} Hz, {speed} m/s, {result:?}"
                        );
                        assert_eq!(
                            inspect(
                                &nodes,
                                &nodes,
                                &faces,
                                0.005,
                                &sphere,
                                pose(travel),
                                pose(end)
                            ),
                            Outcome::Touching
                        );
                        break;
                    }
                    start = end;
                }
            }
        }
    }
}

#[test]
fn a_deforming_face_hits_without_a_single_vertex_crossing_the_ball() {
    // In the moving sphere frame z = -0.25 + t (0.5 + 0.35 x).
    let start = PLANE.map(|p| p - 0.25 * Vec3::Z);
    let shift = Vec3::new(0.17, -0.24, 0.1);
    let end = PLANE.map(|p| p + (0.25 + 0.35 * p.x) * Vec3::Z + shift);
    let ball = Ball::new(0.09);
    // Square the signed plane distance equation and choose the earlier root.
    let a = 0.5_f32.powi(2) - (0.1_f32 * 0.35).powi(2);
    let c = 0.25_f32.powi(2) - 0.1_f32.powi(2);
    let t = (0.25 - (0.25_f32.powi(2) - 4. * a * c).sqrt()) / (2. * a);
    for face in [FACE, [[2, 1, 0]]] {
        hit(
            inspect(&start, &end, &face, 0.01, &ball, Pose::IDENTITY, at(shift)),
            t,
        );
    }
}

#[test]
fn an_edge_can_hit_and_withdraw_between_two_clear_poses() {
    let shape = Ball::new(0.1);
    let path = |y: f32| {
        let face = |z| EDGE.map(|p| p + Vec3::new(0., y, z));
        inspect(
            &face(-0.3),
            &face(0.3),
            &FACE,
            0.,
            &shape,
            Pose::IDENTITY,
            Pose::IDENTITY,
        )
    };
    hit(path(0.06), (0.3 - 0.08) / 0.6);
    assert_eq!(path(0.1001), Outcome::Clear);
}

#[test]
fn a_capsule_spine_can_hit_an_edge_without_its_tips_touching() {
    let capsule = Capsule::new_y(1.5, 0.02);
    let start = at(-0.25 * Vec3::Z);
    let end = at(0.25 * Vec3::Z);
    hit(
        inspect(&EDGE, &EDGE, &FACE, 0.005, &capsule, start, end),
        0.45,
    );
}

#[test]
fn a_box_edge_meets_the_euclidean_margin_at_a_diagonal() {
    let cuboid = Cuboid::new(Vec3::new(0.2, 0.2, 0.05));
    let pose = |z| at(Vec3::new(0., -0.23, z));
    // At touch, the nearest edges differ by 3 cm across and 4 cm vertically.
    hit(
        inspect(&EDGE, &EDGE, &FACE, 0.05, &cuboid, pose(-0.3), pose(0.3)),
        0.35,
    );
}

#[test]
fn a_rotation_can_strike_and_clear_the_middle_of_a_face() {
    let bar = Cuboid::new(Vec3::new(0.7, 0.03, 0.02));
    let capsule = Capsule::new_x(0.7, 0.02);
    let sweep = |shape: &dyn Shape, depth: f32| {
        let angle = |degrees: f32| {
            Pose::from_parts(depth * Vec3::Z, Quat::from_rotation_y(degrees.to_radians()))
        };
        inspect(&PLANE, &PLANE, &FACE, 0.005, shape, angle(35.), angle(145.))
    };
    let bar_hit = (0.645 / 0.7_f32.hypot(0.02)).asin() - 0.02_f32.atan2(0.7);
    let capsule_hit = (0.625_f32 / 0.7).asin();
    hit(sweep(&bar, 0.65), (bar_hit.to_degrees() - 35.) / 110.);
    hit(
        sweep(&capsule, 0.65),
        (capsule_hit.to_degrees() - 35.) / 110.,
    );
    assert_eq!(sweep(&bar, 0.706), Outcome::Clear);
    assert_eq!(sweep(&capsule, 0.726), Outcome::Clear);
}

#[test]
fn a_short_rotation_hit_can_miss_both_endpoints_and_the_midpoint() {
    let capsule = Capsule::new_x(0.7, 0.02);
    let pose = |degrees: f32| {
        Pose::from_parts(0.724 * Vec3::Z, Quat::from_rotation_y(degrees.to_radians()))
    };
    let sweep = |a, b| inspect(&PLANE, &PLANE, &FACE, 0.005, &capsule, pose(a), pose(b));
    for angle in [20., 96., 172.] {
        assert_eq!(sweep(angle, angle), Outcome::Clear);
    }
    let angle = (0.699_f32 / 0.7).asin().to_degrees();
    hit(sweep(20., 172.), (angle - 20.) / 152.);
}

#[test]
fn a_fold_through_zero_area_keeps_the_edge_witness() {
    let a = EDGE.map(|p| p - 0.125 * Vec3::Z);
    let b = EDGE.map(|p| Vec3::new(p.x, -p.y, 0.125));
    let sphere = Ball::new(0.0625);
    hit(
        inspect(&a, &b, &FACE, 0., &sphere, Pose::IDENTITY, Pose::IDENTITY),
        0.25,
    );
    let line = EDGE.map(|p| p.with_y(0.));
    assert_eq!(
        inspect(
            &line,
            &line,
            &FACE,
            0.,
            &sphere,
            Pose::IDENTITY,
            Pose::IDENTITY
        ),
        Outcome::Touching
    );
}

#[test]
fn withdrawal_does_not_turn_a_positive_gap_into_a_hit() {
    let sphere = Ball::new(0.125);
    let path = |a, b| inspect(&PLANE, &PLANE, &FACE, 0., &sphere, at(a), at(b));
    assert_eq!(path(0.125 * Vec3::Z, Vec3::Z), Outcome::Touching);
    assert_eq!(path(0.12503 * Vec3::Z, Vec3::Z), Outcome::Touching);
    assert_eq!(path(0.1251 * Vec3::Z, Vec3::Z), Outcome::Clear);
    assert_eq!(
        path(0.1251 * Vec3::Z, 0.1251 * Vec3::Z + 10. * Vec3::X),
        Outcome::Clear
    );
    hit(path(Vec3::Z, 0.125 * Vec3::Z), 1.);
}

#[test]
fn the_first_face_wins_independently_of_winding_and_iteration_order() {
    let mut points = PLANE.to_vec();
    points.extend(PLANE.map(|p| p + 0.25 * Vec3::Z));
    let sphere = Ball::new(0.125);
    for faces in [[[0, 1, 2], [3, 4, 5]], [[5, 4, 3], [2, 1, 0]]] {
        hit(
            inspect(
                &points,
                &points,
                &faces,
                0.,
                &sphere,
                at(Vec3::Z),
                at(-Vec3::Z),
            ),
            0.3125,
        );
        assert_eq!(
            inspect(
                &points,
                &points,
                &faces,
                0.,
                &sphere,
                at(0.35 * Vec3::Z),
                at(-Vec3::Z)
            ),
            Outcome::Touching
        );
    }
}

#[test]
fn invalid_input_and_exhaustion_cannot_certify_a_miss() {
    let start = at(-Vec3::Z);
    let end = at(Vec3::Z);
    let ball = Ball::new(0.1);
    let run = |faces: &[[u32; 3]], shape: &dyn Shape, margin| {
        inspect(&PLANE, &PLANE, faces, margin, shape, start, end)
    };
    assert_eq!(run(&[[0, 1, 3]], &ball, 0.), Outcome::Unsupported);
    assert_eq!(run(&FACE, &ball, f32::NAN), Outcome::Unsupported);
    assert_eq!(
        run(&FACE, &Cylinder::new(0.1, 0.1), 0.),
        Outcome::Unsupported
    );
    let bar = Cuboid::new(Vec3::new(0.7, 0.03, 0.02));
    let obstacle = Obstacle::new(
        &bar,
        start,
        Pose::from_parts(Vec3::Z, Quat::from_rotation_x(1.)),
        0.,
    )
    .unwrap();
    let path = Sweep {
        obstacle: &obstacle,
        start: PLANE.map(|p| (p + Vec3::Z).as_dvec3()),
        end: PLANE.map(|p| (p - Vec3::Z).as_dvec3()),
    };
    assert!(matches!(path.first(1.,0), Outcome::Refine(t) if t > 0. && t < 1.));
}

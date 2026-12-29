use super::*;
use bevy::math::Quat;
use blockloom_core::physics::doorway3::Opening3;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_8, PI};

const TRIANGLE: [[u32; 3]; 1] = [[0, 1, 2]];

fn door() -> Doorway3 {
    let turn = Quat::from_scaled_axis(Vec3::new(0.2, -0.7, 0.9));
    Doorway3 {
        openings: [
            Opening3 {
                centre: [0.; 3].into(),
                right: [1., 0., 0.].into(),
                up: [0., 1., 0.].into(),
                normal: [0., 0., 1.].into(),
                half: [1.; 2].into(),
            },
            Opening3 {
                centre: [4., -2., 6.].into(),
                right: (turn * Vec3::X).to_array().into(),
                up: (turn * Vec3::Y).to_array().into(),
                normal: (turn * Vec3::Z).to_array().into(),
                half: [1.; 2].into(),
            },
        ],
    }
}

fn flat(x: f32, z: f32) -> [Vec3; 3] {
    [
        Vec3::new(x, 0., z),
        Vec3::new(0., -0.4, z),
        Vec3::new(0., 0.4, z),
    ]
}

fn straddling(x: f32) -> [Vec3; 3] {
    [
        Vec3::new(x, -0.4, -0.3),
        Vec3::new(x, 0.4, 0.3),
        Vec3::new(0., 0., 0.4),
    ]
}

fn fixed(a: [Vec3; 3], b: [Vec3; 3], margin: f32) -> Outcome {
    inspect(
        &a,
        &b,
        &TRIANGLE,
        margin,
        door(),
        None,
        Side::A,
        0.,
        1.,
        true,
        |_| false,
    )
}

fn moving(a: [Vec3; 3], motion: PortalMotion, time: f64, dt: f32, margin: f32) -> Outcome {
    inspect(
        &a,
        &a,
        &TRIANGLE,
        margin,
        door(),
        Some(motion),
        Side::A,
        time,
        dt,
        true,
        |_| false,
    )
}

fn crossed(outcome: Outcome, expected: f32) {
    let Outcome::Cross(t, _) = outcome else {
        panic!("{outcome:?}")
    };
    assert!((t - expected).abs() < 2e-6, "{t} vs {expected}");
}

fn blocked(outcome: Outcome, expected: f32) {
    let Outcome::Blocked(t) = outcome else {
        panic!("{outcome:?}")
    };
    assert!((t - expected).abs() < 4e-6, "{t} vs {expected}");
}

#[test]
fn either_direction_and_winding_in_either_material_lift() {
    for side in [Side::A, Side::B] {
        let lip = door().openings[side as usize];
        let world = |x: Vec3| {
            Vec3::from_array(
                (lip.centre + lip.right * x.x + lip.up * x.y + lip.normal * x.z).to_array(),
            )
        };
        for sign in [-1., 1.] {
            for face in [[0, 1, 2], [2, 1, 0]] {
                let sweep = |x| {
                    inspect(
                        &flat(x, -0.2 * sign).map(world),
                        &flat(x, 0.6 * sign).map(world),
                        &[face],
                        0.05,
                        door(),
                        None,
                        side,
                        0.,
                        1.,
                        true,
                        |_| false,
                    )
                };
                crossed(sweep(0.7), 0.25);
                blocked(sweep(1.1), 0.1875);
            }
        }
    }
}

#[test]
fn split_first_particle_once_even_at_an_exact_seam() {
    let mut a = flat(0.5, -0.5);
    let mut b = flat(0.5, 0.5);
    b[1].z = 1.5;
    crossed(fixed(a, b, 0.), 0.25);
    a[1].z = 0.;
    crossed(fixed(a, b, 0.), 0.5);
    let seam = flat(0.5, 0.);
    crossed(fixed(a, seam, 0.), 1.);
    assert_eq!(fixed(seam, seam, 0.1), Outcome::Clear);
    assert_eq!(fixed(seam, b, 0.1), Outcome::Clear);
    assert_eq!(
        fixed(flat(0.5, -PLANE_EPSILON * 0.5), b, 0.1),
        Outcome::Clear
    );
}

#[test]
fn a_near_endpoint_particle_cannot_hide_a_later_jamb_hit() {
    let a = flat(1.2, -0.125);
    let mut b = flat(1.2, 1.2e-7);
    b[0].z = 0.;
    // The two central nodes change chart just before the outside node hits.
    blocked(fixed(a, b, 0.), 1.);
    let inside = flat(0.5, -0.125);
    let last = flat(0.5, 1.2e-7);
    assert_eq!(fixed(inside, last, 0.), Outcome::Cross(1., 0));
    // A fast motion can still have measurable travel within one f32 time ulp.
    let Outcome::Cross(t, _) = fixed(flat(0.5, -40.), flat(0.5, 1e-6), 0.) else {
        panic!()
    };
    assert!(t < 1. && f64::from(t) <= 40. / (40. + 1e-6));
}

#[test]
fn outside_crossing_is_closed_even_for_a_zero_thickness_fold() {
    let point = |z| [Vec3::new(-3., 0., z); 3];
    blocked(fixed(point(0.7), point(-0.3), 0.), 0.7);
    blocked(fixed(point(0.7), point(-0.3), 0.1), 0.6);
    assert_eq!(fixed(point(0.7), point(0.2), 0.1), Outcome::Clear);
}

#[test]
fn near_tangent_and_spherical_tip_use_true_distance_to_the_rim() {
    let sweep = |x| fixed(flat(x, -0.3), flat(x, 0.3), 0.05);
    crossed(sweep(0.94999), 0.5);
    // 3 cm lateral clearance leaves 4 cm of normal reach.
    blocked(sweep(0.97), (0.3 - 0.04) / 0.6);
    assert_eq!(
        fixed(flat(0.97, -0.3), flat(0.97, -0.04001), 0.05),
        Outcome::Clear
    );
    blocked(fixed(flat(0.875, 0.), flat(0.875, 0.), 0.125), 0.);
}

#[test]
fn entire_material_edge_hits_while_every_node_stays_far_from_plane() {
    let a = straddling(0.7);
    let b = straddling(1.3);
    for turn in [0., FRAC_PI_2, PI, -FRAC_PI_2] {
        let rotate = |x: Vec3| Quat::from_rotation_z(turn) * x;
        blocked(fixed(a.map(rotate), b.map(rotate), 0.05), 0.25 / 0.6);
    }
    blocked(fixed(b, b, 0.), 0.);
    // This face extends beyond both sides of the aperture.
    let wide = [
        Vec3::new(-2., 0., 0.4),
        Vec3::new(2., 0., 0.4),
        Vec3::new(0., 0., -2.),
    ];
    blocked(fixed(wide, wide, 0.), 0.);
}

#[test]
fn deformation_pushes_material_through_the_rim_and_back_before_midpoint() {
    let face = |t: f32| {
        [
            Vec3::new(0.8 + 0.2 * t, -0.4, -0.125 - 0.5 * t),
            Vec3::new(2. - 2. * t, 0.4, 0.875 - 0.5 * t),
            Vec3::new(0., 0., 0.4),
        ]
    };
    for t in [0., 0.5, 1.] {
        assert_eq!(fixed(face(t), face(t), 0.), Outcome::Clear);
    }
    // The straddling edge meets the plane at x = 0.95 + 0.525t - 1.1t^2.
    let t = (0.525 - (0.525_f32.powi(2) - 4. * 1.1 * 0.05).sqrt()) / 2.2;
    blocked(fixed(face(0.), face(1.), 0.), t);
}

#[test]
fn translating_plane_clips_a_stationary_sloping_face_between_its_nodes() {
    let motion = PortalMotion {
        period: 4.,
        velocity: [0., 0., 0.6],
        ..Default::default()
    };
    let a = [
        Vec3::new(0.35, -0.4, -0.4),
        Vec3::new(1.15, 0.4, 0.4),
        Vec3::new(0., 0., 0.4),
    ];
    // The edge has x - z = 0.75. Its distance to the lip shrinks at v/sqrt(2).
    let t = (0.25 - 0.025 * 2_f32.sqrt()) / 0.3;
    blocked(moving(a, motion, 0., 0.5, 0.025), t);
}

#[test]
fn reversing_mouth_clips_stationary_material_between_identical_endpoints() {
    let motion = PortalMotion {
        period: 4.,
        velocity: [-1., 0., 0.],
        ..Default::default()
    };
    // Between 0.75 and 1.25 s the lip moves out and back by 1/16 m.
    let a = straddling(0.921875).map(|p| p - Vec3::X * 0.6875);
    blocked(moving(a, motion, 0.75, 0.5, 0.03125), 0.25);
    assert_eq!(moving(a, motion, 0.75, 0., 0.03125), Outcome::Clear);
    assert_eq!(moving(a, motion, 1.25, 0., 0.03125), Outcome::Clear);
}

#[test]
fn rotating_rim_clips_a_face_missed_at_both_endpoints_and_midpoint() {
    let motion = PortalMotion {
        period: 4.,
        angular_velocity: [0., 0., 180.],
        ..Default::default()
    };
    let r = Vec3::new(FRAC_PI_8.cos(), FRAC_PI_8.sin(), 0.) * 0.98;
    let a = [r - 0.3 * Vec3::Z, r + 0.3 * Vec3::Z, 0.4 * Vec3::Z];
    for time in [0., 0.25, 0.5] {
        assert_eq!(moving(a, motion, time, 0., 0.03), Outcome::Clear);
    }
    let t = 0.25 - (0.97_f32 / 0.98).acos() / FRAC_PI_2;
    blocked(moving(a, motion, 0., 0.5, 0.03), t);
}

#[test]
fn stationary_nodes_split_on_reversal_but_not_on_plane_tangency() {
    let motion = PortalMotion {
        period: 4.,
        velocity: [0., 0., -1.],
        ..Default::default()
    };
    let run = |z, dt| moving(flat(0.4, z), motion, 0.75, dt, 0.02);
    crossed(run(-0.734375, 0.5), 0.25);
    assert_eq!(run(-0.75, 0.5), Outcome::Clear);
    crossed(run(-0.6875, 0.75), 2. / 3.);
}

#[test]
fn turning_plane_splits_stationary_material_before_rotating_back() {
    let motion = PortalMotion {
        period: 4.,
        angular_velocity: [0., 180., 0.],
        ..Default::default()
    };
    let start = Quat::from_rotation_y(PI * 0.6875);
    let a = flat(0.25, -0.25 * (PI * 0.046875).tan()).map(|x| start * x);
    crossed(moving(a, motion, 0.75, 0.5, 0.02), 0.25);
}

#[test]
fn malformed_material_cannot_be_admitted() {
    let a = flat(0.4, -0.3);
    let mut broken = a;
    broken[1].z = f32::NAN;
    blocked(fixed(a, broken, 0.), 0.);
    blocked(fixed(a, a, -0.1), 0.);
    blocked(
        inspect(
            &a,
            &a,
            &[[0, 1, 99]],
            0.,
            door(),
            None,
            Side::A,
            0.,
            1.,
            true,
            |_| false,
        ),
        0.,
    );
}

// Both endpoints in the binding room are identical. Only the far vertices
// follow inertial chords in the exit, bending the edge in the binding room.
#[test]
fn reversing_exit_catches_a_mixed_edge_before_its_endpoints_return() {
    let rest = door();
    let run = |points: [Vec3; 3], velocity: [f32; 3], moving: bool| {
        let motion = PortalMotion {
            period: 4.,
            to_velocity: velocity,
            ..Default::default()
        };
        inspect(
            &points,
            &points,
            &TRIANGLE,
            0.,
            rest,
            Some(motion),
            Side::A,
            0.75,
            0.5,
            true,
            |i| moving && points[i].z > 0.,
        )
    };
    let velocity = rest.openings[1].right.to_array();
    let face = straddling(0.9765625);
    assert_eq!(run(face, velocity, false), Outcome::Clear);
    blocked(run(face, velocity, true), 0.25);
    let velocity = (-rest.openings[1].normal).to_array();
    let sheet = flat(0.42, 0.046875);
    assert_eq!(run(sheet, velocity, false), Outcome::Clear);
    crossed(run(sheet, velocity, true), 0.25);
}

#[test]
fn a_particle_in_the_turning_exit_traces_the_same_arc_in_either_chart() {
    let rest = door();
    let motion = PortalMotion {
        period: 4.,
        to_angular_velocity: (rest.openings[1].up * 180.).to_array(),
        ..Default::default()
    };
    let angle = PI * 0.046875;
    let a = flat(0.25, 0.25 * angle.tan());
    // A line at rest in B sweeps to negative source depth as B turns away.
    let result = inspect(
        &a,
        &a,
        &TRIANGLE,
        0.,
        rest,
        Some(PortalMotion {
            to_angular_velocity: motion.to_angular_velocity.map(|v| -v),
            ..motion
        }),
        Side::A,
        0.75,
        0.5,
        true,
        |_| true,
    );
    crossed(result, 0.25);
}

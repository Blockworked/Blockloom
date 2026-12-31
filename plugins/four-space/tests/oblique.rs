//! Independent feasibility oracle in the two boxes' local coordinates and time.
use blockloom_four_space::{
    contact::{Sweep, sweep},
    space::{Pose, Shape, Solid, Turn},
};
use glam::{DMat4, DVec4 as V};

// A nonempty bounded section of [-1,1]^9 by four independent equations
// has a vertex with five fixed coordinates. Enumerate those, without SAT.
fn feasible(a: Solid, da: V, b: Solid, db: V, padding: f64) -> bool {
    let (Shape::Box { half: ha }, Shape::Box { half: hb }) = (a.shape, b.shape) else {
        unreachable!()
    };
    let rate = (da - db) * 0.5;
    let rhs = b.pose.at - a.pose.at - rate;
    let columns: [V; 9] = std::array::from_fn(|i| match i {
        0..4 => a.pose.basis.col(i) * (ha[i] + padding),
        4..8 => -b.pose.basis.col(i - 4) * (hb[i - 4] + padding),
        _ => rate,
    });
    for mask in 0_u32..512 {
        if mask.count_ones() != 4 {
            continue;
        }
        let mut basis = DMat4::ZERO;
        let mut fixed = [V::ZERO; 5];
        let (mut free, mut pinned) = (0, 0);
        for (i, col) in columns.into_iter().enumerate() {
            if mask & (1 << i) == 0 {
                fixed[pinned] = col;
                pinned += 1;
            } else {
                *basis.col_mut(free) = col;
                free += 1;
            }
        }
        if basis.determinant().abs() < 1e-9 {
            continue;
        }
        let solve = basis.inverse();
        for signs in 0..32 {
            let mut target = rhs;
            for (i, v) in fixed.iter().enumerate() {
                target += if signs & (1 << i) == 0 { *v } else { -*v };
            }
            let point = solve * target;
            if point.abs().max_element() <= 1. + 1e-9 && (basis * point).abs_diff_eq(target, 1e-8) {
                return true;
            }
        }
    }
    false
}

#[test]
fn simultaneous_oblique_sweeps_match_original_feature_witnesses() {
    let mut seed = 1024_u32;
    let mut signed = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        f64::from(seed) / f64::from(u32::MAX) * 2. - 1.
    };
    let mut make = || {
        let basis = Turn::new("XW", signed() * 180., "YZ", signed() * 180.)
            .unwrap()
            .at(1.)
            * Turn::new("YW", signed() * 180., "XZ", signed() * 180.)
                .unwrap()
                .at(1.)
            * Turn::new("ZW", signed() * 180., "XY", signed() * 180.)
                .unwrap()
                .at(1.);
        let mut v = || V::from_array(std::array::from_fn(|_| signed()));
        (
            Solid {
                pose: Pose {
                    at: v() * 10.,
                    basis,
                },
                shape: Shape::Box {
                    half: v().abs() * 7. + V::ONE,
                },
            },
            v() * 15.,
        )
    };
    let (mut hits, mut misses) = (0, 0);
    for i in 0..1200 {
        let (a, da) = make();
        let (mut b, db) = make();
        if i % 4 == 0 {
            b.pose.basis = a.pose.basis * Turn::new("XW", 0.0001, "YZ", 0.).unwrap().at(1.);
        }
        let expected = if feasible(a, da, b, db, -1e-4) {
            hits += 1;
            Sweep::Interior
        } else if !feasible(a, da, b, db, 1e-4) {
            misses += 1;
            Sweep::Clear
        } else {
            continue;
        };
        assert_eq!(sweep(a, da, b, db), expected, "random case {i}");
        assert_eq!(sweep(b, db, a, da), expected, "reversed case {i}");
    }
    assert!(hits > 100 && misses > 100 && hits + misses >= 1199);
}

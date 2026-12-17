//! The study's oracle, sparse first, then the 0.25-unit grid baseline.

use blockloom_materials_probe::contacts::ContactRules;
use blockloom_materials_probe::scene::{DEADLINE, Outcome, Scene, Variant, run_grid, run_sparse};
use blockloom_materials_probe::sparse::Flow;

const BALANCE: f64 = 1e-4;
const ANGLES: [f32; 4] = [0.0, 15.0, 45.0, 75.0];

fn sparse(v: Variant) -> Outcome {
    run_sparse(v, ContactRules::default(), DEADLINE)
}

#[test]
fn strip_sprouts_seed_in_time() {
    for rotate in ANGLES {
        let out = sparse(Variant {
            rotate,
            ..Default::default()
        });
        println!(
            "sparse {rotate:>2} deg: sprout tick {:?}, edges {}, max imbalance {:.2e}",
            out.sprout_tick, out.edges, out.max_imbalance
        );
        assert!(
            out.sprout_tick.is_some(),
            "{rotate} deg: no sprout by tick {DEADLINE}"
        );
        assert!(out.front_monotonic, "{rotate} deg: wetting front went back");
        assert!(
            out.max_imbalance < BALANCE,
            "{rotate} deg: {:e}",
            out.max_imbalance
        );
    }
}

#[test]
fn hydrophobic_cloth_stays_dry() {
    for rotate in ANGLES {
        let out = sparse(Variant {
            rotate,
            hydrophobic: true,
            ..Default::default()
        });
        assert_eq!(out.sprout_tick, None, "{rotate} deg");
        assert_eq!(out.seed_trace.last(), Some(&0.0));
    }
}

#[test]
fn quarter_unit_gap_forms_no_edge() {
    for rotate in ANGLES {
        let out = sparse(Variant {
            rotate,
            split: 0.25,
            ..Default::default()
        });
        assert_eq!(out.sprout_tick, None, "{rotate} deg");
        assert_eq!(out.seed_trace.last(), Some(&0.0), "{rotate} deg");
        // basin-cloth0, cloth0..3 chain, cloth4..7 chain, cloth7-soil,
        // cloth7-seed, soil-seed: 10 edges, none across the gap.
        assert_eq!(out.edges, 10, "{rotate} deg");
    }
}

#[test]
fn bounds_only_contacts_bridge_turned_gaps() {
    // Why the exact box test matters: under world bounds a turned strip
    // touches across the gap.
    let rules = ContactRules {
        bounds_only: true,
        ..Default::default()
    };
    let bridged = ANGLES
        .iter()
        .filter(|&&rotate| {
            run_sparse(
                Variant {
                    rotate,
                    split: 0.25,
                    ..Default::default()
                },
                rules,
                DEADLINE,
            )
            .sprout_tick
            .is_some()
        })
        .count();
    println!("bounds-only contacts sprout through the gap at {bridged} of 4 angles");
    assert!(bridged > 0);
}

#[test]
fn lifting_the_strip_stops_and_recedes() {
    for rotate in ANGLES {
        let held = sparse(Variant {
            rotate,
            lift_at: Some(600),
            ..Default::default()
        });
        assert_eq!(held.sprout_tick, None, "{rotate} deg");
        let after: Vec<_> = held.seed_trace[6..].to_vec();
        assert!(
            after.windows(2).all(|w| (w[1] - w[0]).abs() < 1e-12),
            "{rotate} deg: still rising"
        );
        assert!(held.max_imbalance < BALANCE);

        let dried = sparse(Variant {
            rotate,
            lift_at: Some(600),
            evaporation: 0.02,
            ..Default::default()
        });
        assert_eq!(dried.sprout_tick, None);
        let after = &dried.seed_trace[6..];
        assert!(
            after.windows(2).all(|w| w[1] < w[0] || w[0] == 0.0),
            "{rotate} deg: did not recede"
        );
        assert!(dried.max_imbalance < BALANCE);
    }
}

#[test]
fn order_does_not_change_results() {
    let scene = Scene::puzzle(Variant::default());
    let run = |order: &[usize]| {
        let shapes: Vec<_> = order.iter().map(|&i| scene.bodies[i].shape).collect();
        let ids: Vec<_> = order.iter().map(|&i| scene.bodies[i].id).collect();
        let mut flow = Flow::new(order.iter().map(|&i| scene.bodies[i].material));
        let mut contacts = blockloom_materials_probe::contacts::Contacts::default();
        let wicks = vec![true; shapes.len()];
        for _ in 0..600 {
            contacts.update(&shapes, &ids, &wicks, ContactRules::default());
            flow.step(contacts.edges(), 1.0 / 60.0);
        }
        let mut by_id: Vec<_> = ids
            .iter()
            .zip(&flow.nodes)
            .map(|(id, n)| (*id, n.moisture))
            .collect();
        by_id.sort_by_key(|p| p.0);
        by_id
    };
    let forward: Vec<usize> = (0..scene.bodies.len()).collect();
    let mut shuffled = forward.clone();
    shuffled.reverse();
    shuffled.swap(2, 7);
    assert_eq!(run(&forward), run(&shuffled));
}

#[test]
fn grid_baseline() {
    for rotate in ANGLES {
        let base = Variant {
            rotate,
            ..Default::default()
        };
        let (wet, cells) = run_grid(base, 0.25, DEADLINE);
        let (dry, _) = run_grid(
            Variant {
                hydrophobic: true,
                ..base
            },
            0.25,
            DEADLINE,
        );
        let (gap, _) = run_grid(
            Variant {
                split: 0.25,
                ..base
            },
            0.25,
            DEADLINE,
        );
        let (lift, _) = run_grid(
            Variant {
                lift_at: Some(600),
                ..base
            },
            0.25,
            DEADLINE,
        );
        println!(
            "grid {rotate:>2} deg, {cells} cells: sprout {:?}, hydrophobic {:?}, gap {:?}, lift {:?}, imbalance {:.1e}",
            wet.sprout_tick,
            dry.sprout_tick,
            gap.sprout_tick,
            lift.sprout_tick,
            wet.max_imbalance
                .max(gap.max_imbalance)
                .max(lift.max_imbalance)
        );
        assert_eq!(dry.sprout_tick, None);
        assert!(wet.max_imbalance < BALANCE);
    }
}

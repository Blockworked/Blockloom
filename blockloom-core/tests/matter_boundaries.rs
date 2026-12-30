use blockloom_core::{
    matter::{CellSpec, Field, FieldSpec, Link, Response, Stepper},
    pack::{GamePack, validate_native_physics_target},
    physics::sample,
    scene::Mode,
};
use std::cell::Cell;

#[test]
fn checked_material_intervals_fit_the_host_clock_after_rounding() {
    use blockloom_core::living::spec::Clock;
    let mut project = blockloom_core::project::Project::starter("Pass", Mode::ThreeD);
    let mut field = FieldSpec::demo();
    field.bindings.push(Default::default());
    let mut clock = Clock::default();
    for (rate, minimum) in [(3.0031, 334), (60., 17), (62.5, 16), (125., 8)] {
        project.active_scene_mut().world.fixed_rate = rate;
        clock.tick_millis = minimum - 1;
        assert!(
            field
                .validate_clock(&project, &clock)
                .unwrap_err()
                .contains(&format!("{minimum} ms"))
        );
        clock.tick_millis = minimum;
        field.validate_clock(&project, &clock).unwrap();
        assert!(Clock::fixed_millihertz(rate) * u64::from(minimum) >= 1_000_000);
    }
    project.active_scene_mut().world.fixed_rate = 0.;
    assert!(field.validate_clock(&project, &clock).is_err());
    field.bindings.clear();
    field.validate_clock(&project, &clock).unwrap();
}

#[test]
fn supported_load_opens_a_path_only_after_the_wet_interval() {
    let mut s = FieldSpec::demo();
    s.cells[0].rests_on = "bank".into();
    s.cells[1].rests_on = "bank".into();
    s.cells[2].strength = 15000;
    s.cells.push(CellSpec {
        id: "outlet".into(),
        capacity: 10,
        ..Default::default()
    });
    s.links.push(Link {
        from: 2,
        to: 3,
        watch: "bank".into(),
        when: Response::Failed,
        pump: true,
        rate: 10,
        ..Default::default()
    });
    let mut f = Field::new(&s).unwrap();
    let mut k = Stepper::new(&s).unwrap();
    assert_eq!(f.read(&s, "bank", "stress"), Some(10200));
    while f.read(&s, "bank", "wet") == Some(0) {
        k.step(&mut f, |_, v| i64::from(matches!(v, "valve" | "dig")))
            .unwrap();
        assert!(f.tick < 100);
        assert_eq!(f.read(&s, "outlet", "water"), Some(0));
        assert_eq!(f.read(&s, "bank", "stress"), Some(10200));
    }
    assert_eq!(f.read(&s, "bank", "failed"), Some(1));
    assert_eq!(f.topology, 1);
    k.step(&mut f, |_, v| i64::from(matches!(v, "valve" | "dig")))
        .unwrap();
    assert_eq!(f.read(&s, "outlet", "water"), Some(10));
    assert_eq!(f.read(&s, "bank", "stress"), Some(10190));
    assert_eq!(f.topology, 2);
    f.validate(&s).unwrap();
    s.cells[2].rests_on = "right".into();
    assert!(s.validate().is_err());
    s.cells[2].rests_on = "unknown".into();
    assert!(s.validate().is_err());
}

#[test]
fn controls_are_sampled_once_and_a_different_graph_cannot_spend_the_cut() {
    let mut spec = FieldSpec::demo();
    let mut f = Field::new(&spec).unwrap();
    let reads = Cell::new(0);
    f.step(&spec, |_, name| {
        if name == "return" {
            reads.set(reads.get() + 1);
        }
        1
    })
    .unwrap();
    assert_eq!(reads.get(), 1);
    let before = f.clone();
    spec.links.swap(0, 1);
    assert!(f.step(&spec, |_, _| 0).is_err());
    assert_eq!(before, f);
    spec.cells.swap(0, 1);
    assert_eq!(f.read(&spec, "left", "water"), None);
    let mut forged = before;
    forged.supplied += 50;
    forged.removed += 50;
    assert!(forged.validate(&FieldSpec::demo()).is_err());
}

#[test]
fn closed_faces_cannot_swap_both_stores_forever() {
    let mut spec = FieldSpec::demo();
    spec.cells.truncate(2);
    spec.links.truncate(1);
    spec.links[0].valve.clear();
    spec.links[0].rate = 10_000;
    spec.links[0].diffuse = 1000;
    spec.cells[0].heat = 2000;
    for cell in &mut spec.cells {
        cell.wet_at = 5000;
    }
    assert!(Field::new(&spec).is_err());
    spec.links[0].diffuse = 500;
    spec.links[0].conduct = 1000;
    assert!(Field::new(&spec).is_err());
    spec.links[0].conduct = 500;
    spec.links.push(spec.links[0].clone());
    assert!(Field::new(&spec).is_err());
    spec.links.pop();
    let mut f = Field::new(&spec).unwrap();
    let mut k = Stepper::new(&spec).unwrap();
    for tick in 1..=64 {
        k.step(&mut f, |_, _| unreachable!()).unwrap();
        for (i, s) in f.inventories().iter().enumerate() {
            assert_eq!((s.water, s.heat), (5000, 1000));
            // The donor remains wet and hot at both inclusive thresholds.
            assert_eq!(s.changed, if i == 0 { 0 } else { 1 });
        }
        if tick == 1 {
            let [event] = f.transitions() else {
                panic!("one new wet receiver")
            };
            assert_eq!((event.cell, event.before, event.after), (1, 0, 3));
        }
        assert_eq!(f.transitions().is_empty(), tick > 1);
    }
    spec.cells[0].heat = 0;
    spec.links[0].conduct = 0;
    spec.links[0].diffuse = 1000;
    spec.substeps = 2;
    let mut f = Field::new(&spec).unwrap();
    f.step(&spec, |_, _| unreachable!()).unwrap();
    assert!(f.inventories().iter().all(|s| s.water == 5000));
}

#[test]
fn material_pack_requires_the_native_player_and_preserves_dormant_assets() {
    blockloom_core::init();
    let game = sample::build("sluice-yard", "Sluice", Mode::ThreeD).unwrap();
    let mut pack = GamePack::new(game);
    assert_eq!(pack.pack, 11);
    assert!(validate_native_physics_target(&pack.project, false).is_err());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.pack");
    pack.write(&path).unwrap();
    let mut file = serde_json::to_value(&pack).unwrap();
    assert_eq!(file["project"]["physics"]["schema_version"], 4);
    file["pack"] = 6.into();
    std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
    assert!(GamePack::read(&path).is_err());
    pack.project.living.clock.away = true;
    assert!(pack.write(&path).is_err());
    pack.project.living.clock.away = false;
    pack.project.living.clock.tick_millis = 1;
    assert!(pack.write(&path).is_err());
    pack.project.living.enabled = false;
    let inactive = GamePack::new(pack.project.clone());
    inactive.write(&path).unwrap();
    assert_eq!(
        GamePack::read(&path).unwrap().project.living,
        pack.project.living
    );
}

#[test]
fn compact_water_and_full_coupling_are_identical_through_reversal() {
    let mut spec = FieldSpec::demo();
    spec.links.truncate(2);
    for l in &mut spec.links {
        l.valve.clear();
        l.rate = 1000;
    }
    for c in &mut spec.cells {
        c.heater.clear();
        c.capacity = 10000;
    }
    spec.cells[1].water = 9000;
    spec.cells[1].wet_at = 8700;
    let mut x = Field::new(&spec).unwrap();
    let mut y = x.clone();
    let mut compact = Stepper::new(&spec).unwrap();
    let mut full = Stepper::full(&spec).unwrap();
    for _ in 0..300 {
        compact.step(&mut x, |_, _| 0).unwrap();
        full.step(&mut y, |_, _| 0).unwrap();
        assert_eq!(x, y);
        x.validate(&spec).unwrap();
    }
}

#[test]
fn compact_thermal_path_matches_each_reservation_and_transition() {
    // Alternate tiny stores and near-limit profiles, with and without a latent plateau.
    let mut state = 46_821u64;
    let mut sample = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 32) as u32
    };
    for case in 0..96 {
        let capacity = [1u32, 13, 10_000, 1_000_000_000][case % 4];
        let mut spec = FieldSpec {
            region: "basin".into(),
            ..Default::default()
        };
        for i in 0..15 {
            spec.cells.push(CellSpec {
                id: format!("p{i}"),
                capacity,
                water: sample() % (capacity + 1),
                heat: if case % 3 == 0 {
                    sample()
                } else {
                    sample() % 3000
                },
                wet_at: 1 + sample() % capacity,
                latent: sample() % 1200,
                load: sample() % 220,
                strength: 1 + sample() % capacity,
                ..Default::default()
            });
            for offset in [1, 3] {
                let mut l = Link {
                    from: i,
                    to: (i + offset) % 15,
                    rate: sample() % (capacity + 1),
                    diffuse: sample() % 126,
                    conduct: sample() % 126,
                    ..Default::default()
                };
                if i % 5 == 0 {
                    l.rate = 0;
                }
                if case % 2 == 0 {
                    std::mem::swap(&mut l.from, &mut l.to);
                }
                spec.links.push(l);
            }
        }
        let mut actual = Field::new(&spec).unwrap();
        let mut expected = actual.clone();
        let mut fast = Stepper::new(&spec).unwrap();
        let mut full = Stepper::full(&spec).unwrap();
        for t in 1..=64 {
            fast.step(&mut actual, |_, _| unreachable!()).unwrap();
            full.step(&mut expected, |_, _| unreachable!()).unwrap();
            assert_eq!(actual, expected, "case {case} at {t}");
            assert_eq!(fast.read(&actual, "p13", "tick"), Some(t));
            assert_eq!(
                fast.read(&actual, "p13", "water"),
                Some(actual.inventories()[13].water as i64)
            );
            if matches!(t, 1 | 7 | 27 | 64) {
                actual.validate(&spec).unwrap();
                actual = serde_json::from_slice(&serde_json::to_vec(&actual).unwrap()).unwrap();
            }
        }
        spec.cells[0].latent += 1;
        assert_eq!(fast.read(&Field::new(&spec).unwrap(), "p13", "tick"), None);
        spec.substeps = 2;
        assert!(spec.validate().is_err());
    }
}

#[test]
fn contiguous_spans_and_irregular_links_publish_the_same_per_cell_cuts() {
    for thermal in [false, true] {
        let mut spec = FieldSpec {
            region: "test".into(),
            ..Default::default()
        };
        for i in 0u32..1024 {
            spec.cells.push(CellSpec {
                id: format!("store{i}"),
                capacity: 1_000_000_000,
                water: i.wrapping_mul(79_223_233) % 1_000_000_001,
                heat: if thermal { u32::MAX / (1 + i % 5) } else { 0 },
                wet_at: 375_000_000,
                latent: 1_500_000_000,
                strength: 700_000_000,
                ..Default::default()
            });
            for offset in [1, 32] {
                if (i / offset) % 32 > 0 {
                    let (from, to) = if i % 2 == 0 {
                        (i - offset, i)
                    } else {
                        (i, i - offset)
                    };
                    spec.links.push(Link {
                        from,
                        to,
                        rate: 87_654_321,
                        diffuse: 75,
                        conduct: 90,
                        ..Default::default()
                    });
                }
            }
        }
        spec.links.reverse();
        for layout in 0..4 {
            if layout == 1 {
                for (i, link) in spec.links.iter_mut().enumerate() {
                    link.rate = 1 + (i % 73) as u32;
                }
            }
            if layout >= 2 {
                for (i, link) in spec.links.iter_mut().enumerate() {
                    if i % 7 == 0 || layout == 3 {
                        link.valve = format!("gate{}", i % 9);
                        link.rate = if i % 5 == 0 { 0 } else { 125_000_000 };
                    }
                }
            }
            let mut a = Field::new(&spec).unwrap();
            let mut b = a.clone();
            let mut grouped = Stepper::new(&spec).unwrap();
            let mut general = Stepper::full(&spec).unwrap();
            for tick in 0..64 {
                let read = |_: &str, valve: &str| i64::from((valve.as_bytes()[4] + tick) % 5 < 2);
                let calls = Cell::new(0);
                grouped
                    .step(&mut a, |r, k| {
                        calls.set(calls.get() + 1);
                        read(r, k)
                    })
                    .unwrap();
                assert_eq!(calls.get(), if layout >= 2 { 9 } else { 0 });
                general.step(&mut b, read).unwrap();
                assert_eq!(a, b);
                if tick == 31 {
                    a.validate(&spec).unwrap();
                    a = serde_json::from_slice(&serde_json::to_vec(&a).unwrap()).unwrap();
                }
            }
            a.validate(&spec).unwrap();
        }
    }
}

#[test]
fn impossible_masks_and_history_are_refused_even_when_totals_match() {
    let mut recipe = FieldSpec::demo();
    recipe.links[1].watch = "bank".into();
    recipe.links[1].when = Response::Dry;
    let mut f = Field::new(&recipe).unwrap();
    let mut plan = Stepper::new(&recipe).unwrap();
    for _ in 0..32 {
        plan.step(&mut f, |_, k| i64::from(k != "return")).unwrap();
    }
    f.validate(&recipe).unwrap();
    let rejects = |sample: &Field, edit: fn(&mut serde_json::Value)| {
        let mut data = serde_json::to_value(sample).unwrap();
        edit(&mut data);
        let wrong: Field = serde_json::from_value(data).unwrap();
        assert!(wrong.validate(&recipe).is_err());
    };
    rejects(&f, |s| s["topology"] = 0.into());
    rejects(&f, |s| s["events"][0]["before"] = 3.into());
    rejects(&f, |s| s["gates"][2] = true.into());
    plan.step(&mut f, |_, k| i64::from(k != "return")).unwrap();
    f.validate(&recipe).unwrap();
    rejects(&f, |s| {
        s["gates"][1] = true.into();
        s["cells"][2]["open"] = true.into();
    });
    rejects(&f, |s| s["cells"][2]["first_wet"] = 33.into());
    rejects(&f, |s| {
        s["removed"] = 1.into();
        s["cells"][2]["heat"] = 1649.into();
    });
}

#[test]
fn a_controlled_bank_can_watch_a_closed_network_without_changing_observation_order() {
    let mut spec = FieldSpec::demo();
    spec.links[1].watch = "p1".into();
    for i in 0..384 {
        let j = spec.cells.len() as u32;
        spec.cells.push(CellSpec {
            id: format!("p{i}"),
            capacity: 1_000_000,
            water: if i % 3 == 0 { 900_000 } else { 0 },
            heat: if i % 3 == 0 { 5_000 } else { 0 },
            wet_at: 100_000,
            strength: 500_000,
            ..Default::default()
        });
        if i % 3 > 0 {
            spec.links.push(Link {
                from: j - 1,
                to: j,
                rate: 200_000,
                diffuse: 125,
                conduct: 125,
                ..Default::default()
            });
        }
    }
    spec.cells[10].rests_on = "bank".into();
    spec.cells[24].heater = "heat".into();
    spec.cells[39].capacity = 1_200_000;
    spec.links[55].valve = "dig".into();
    spec.links[43].pump = true;
    spec.links[31].watch = "bank".into();
    spec.links.rotate_left(91);
    let mut mixed = Stepper::new(&spec).unwrap();
    let mut full = Stepper::full(&spec).unwrap();
    let mut a = Field::new(&spec).unwrap();
    let mut b = a.clone();
    for i in 0..128 {
        let sample = |_: &str, k: &str| {
            i64::from(match k {
                "return" => i % 29 >= 23,
                "heat" => i % 73 < 40,
                _ => i % 13 != 7,
            })
        };
        mixed.step(&mut a, sample).unwrap();
        full.step(&mut b, sample).unwrap();
        if i == 0 {
            assert!(a.transitions().len() > 120);
        }
        assert_eq!(a, b);
        if i == 52 {
            a.validate(&spec).unwrap();
            a = serde_json::from_slice(&serde_json::to_vec(&a).unwrap()).unwrap();
        }
    }
    a.validate(&spec).unwrap();
    let mut data = serde_json::to_value(&a).unwrap();
    data["cells"][3]["heat"] = 0.into();
    let mut invalid: Field = serde_json::from_value(data).unwrap();
    let prior = invalid.clone();
    assert!(mixed.step(&mut invalid, |_, _| 1).is_err());
    assert_eq!(invalid, prior);
    mixed.step(&mut a, |_, _| 1).unwrap();
    full.step(&mut b, |_, _| 1).unwrap();
    assert_eq!(a, b);
}

#[test]
fn reopening_rejects_stock_crossing_a_sealed_boundary_even_with_matching_totals() {
    let mut s = FieldSpec::demo();
    for id in ["sealed1", "sealed2"] {
        s.cells.push(CellSpec {
            id: id.into(),
            capacity: 50,
            water: 25,
            heat: 150,
            ..Default::default()
        });
    }
    s.links.push(Link {
        from: 3,
        to: 4,
        conduct: 100,
        rate: 0,
        ..Default::default()
    });
    let mut f = Field::new(&s).unwrap();
    f.step(&s, |_, _| 0).unwrap();
    f.validate(&s).unwrap();
    for (prop, target, value, previous) in [("water", 4, 25, 25), ("heat", 2, 150, 0)] {
        let mut data = serde_json::to_value(&f).unwrap();
        data["cells"][3][prop] = (value - 1).into();
        data["cells"][target][prop] = (previous + 1).into();
        let wrong: Field = serde_json::from_value(data).unwrap();
        assert!(wrong.validate(&s).is_err());
    }
}

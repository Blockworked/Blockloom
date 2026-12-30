use super::*;

fn plain() -> Actor {
    solid("floor", [-20.0, -1.0, -20.0], [20.0, 0.0, 20.0])
}

#[test]
fn it_walks_round_a_wall_and_arrives_once() {
    let mut app = world(vec![
        plain(),
        solid("wall", [-1.0, 0.0, -6.0], [1.0, 3.0, 6.0]),
        finder("cat", [-5.0, 0.0, 0.0], PathfinderSpec::default()),
    ]);
    send(&mut app, "cat", [5.0, 0.5, 0.0]);
    let mut widest: f32 = 0.0;
    let took = until(&mut app, 900, |app| {
        widest = widest.max(feet(app, "cat").z.abs());
        state("cat") == Progress::Arrived
    });
    assert!(
        took.is_some(),
        "{} at {}",
        state("cat").name(),
        feet(&app, "cat")
    );
    assert!((6.4..7.6).contains(&widest), "went {widest} round");
    let first = arrival("cat");
    assert!(first > 0);
    for _ in 0..120 {
        app.update();
    }
    assert!(feet(&app, "cat").distance(Vec3::new(5.0, 0.0, 0.0)) < 0.1);
    assert_eq!(arrival("cat"), first, "the same arrival");
    // Sent on and back, it arrives twice more.
    send(&mut app, "cat", [5.0, 0.5, 5.0]);
    app.update();
    arrives(&mut app, "cat", 300);
    assert_eq!(arrival("cat"), first + 1);
}

#[test]
fn a_cut_bridge_is_no_way_until_it_is_put_back() {
    let bridge = || solid("bridge", [-3.0, -1.0, -1.5], [3.0, 0.0, 1.5]);
    let mut app = world(vec![
        solid("west", [-12.0, -1.0, -6.0], [-3.0, 0.0, 6.0]),
        solid("east", [3.0, -1.0, -6.0], [12.0, 0.0, 6.0]),
        bridge(),
        finder("cat", [-8.0, 0.0, 3.0], PathfinderSpec::default()),
    ]);
    send(&mut app, "cat", [8.0, 0.5, -3.0]);
    until(&mut app, 200, |app| feet(app, "cat").x > -5.0).expect("set out");
    assert_eq!(state("cat"), Progress::Walking);
    // Out of the way sideways, as a drawn bridge goes.
    put(&mut app, "bridge", [0.0, -0.5, 60.0]);
    for _ in 0..240 {
        app.update();
        let feet = feet(&app, "cat");
        assert!(feet.y > -0.2 && feet.x < -2.9, "over the gap at {feet}");
    }
    assert_eq!(state("cat"), Progress::NoWay);
    assert_eq!(arrival("cat"), 0);
    put(&mut app, "bridge", [0.0, -0.5, 0.0]);
    arrives(&mut app, "cat", 900);
}

#[test]
fn a_wide_one_and_a_tall_one_take_the_way_that_fits_them() {
    // A narrow gap, a low arch and an open way round to the north.
    let mut app = world(vec![
        plain(),
        solid("a", [-0.5, 0.0, -20.0], [0.5, 4.0, -4.6]),
        solid("b", [-0.5, 0.0, -3.4], [0.5, 4.0, 2.0]),
        solid("arch", [-0.5, 1.4, 2.0], [0.5, 4.0, 5.0]),
        solid("c", [-0.5, 0.0, 5.0], [0.5, 4.0, 12.0]),
        finder("man", [-5.0, 0.0, -4.0], PathfinderSpec::default()),
        sized(
            "ogre",
            [-5.0, 0.0, -2.0],
            [0.9, 2.6],
            PathfinderSpec::default(),
        ),
        sized(
            "dwarf",
            [-5.0, 0.0, 3.5],
            [0.4, 1.2],
            PathfinderSpec::default(),
        ),
    ]);
    for (id, z) in [("man", -4.0), ("ogre", -2.0), ("dwarf", 3.5)] {
        send(&mut app, id, [5.0, 0.5, z]);
    }
    let mut crossed: BTreeMap<&str, f32> = BTreeMap::new();
    until(&mut app, 1500, |app| {
        let mut all = true;
        for id in ["man", "ogre", "dwarf"] {
            let feet = feet(app, id);
            if feet.x.abs() < 0.4 {
                crossed.insert(id, feet.z);
            }
            all &= state(id) == Progress::Arrived;
        }
        all
    })
    .unwrap_or_else(|| panic!("{crossed:?}"));
    assert!((crossed["man"] + 4.0).abs() < 0.4, "{crossed:?}");
    assert!(crossed["ogre"] > 12.8, "{crossed:?}");
    assert!((2.4..4.6).contains(&crossed["dwarf"]), "{crossed:?}");
}

#[test]
fn it_climbs_stairs_to_the_floor_above_and_not_the_one_below_it() {
    let mut actors = vec![
        plain(),
        solid("loft", [2.0, 2.7, -5.0], [10.0, 3.0, 5.0]),
        finder("cat", [6.0, 0.0, 0.0], PathfinderSpec::default()),
    ];
    for i in 0..12 {
        let x = 2.0 - 0.4 * (12 - i) as f32;
        let top = 3.0 * (i + 1) as f32 / 12.0;
        actors.push(solid(
            &format!("step{i}"),
            [x, 0.0, -5.0],
            [x + 0.4, top, -3.0],
        ));
    }
    let mut app = world(actors);
    send(&mut app, "cat", [6.0, 3.5, 0.0]);
    arrives(&mut app, "cat", 1800);
    assert!(
        (feet(&app, "cat").y - 3.0).abs() < 0.1,
        "{}",
        feet(&app, "cat")
    );
}

#[test]
fn it_waits_for_a_door_and_goes_when_it_has_opened() {
    let mut app = world(vec![
        plain(),
        solid("a", [-0.5, 0.0, -20.0], [0.5, 4.0, -1.0]),
        solid("b", [-0.5, 0.0, 1.0], [0.5, 4.0, 20.0]),
        block(
            "door",
            [0.0, 1.5, 0.0],
            [0.4, 3.0, 2.0],
            BodyKind::Kinematic,
        ),
        finder("cat", [-5.0, 0.0, 0.0], PathfinderSpec::default()),
    ]);
    send(&mut app, "cat", [5.0, 0.5, 0.0]);
    for _ in 0..200 {
        app.update();
    }
    assert_eq!(state("cat"), Progress::NoWay);
    assert!(feet(&app, "cat").x < -0.5);
    // Up it goes, half a second to clear a head.
    for i in 1..60 {
        put(&mut app, "door", [0.0, 1.5 + 0.05 * i as f32, 0.0]);
        app.update();
        assert!(
            i < 3 || state("cat") != Progress::NoWay,
            "it is moving at {i}"
        );
    }
    arrives(&mut app, "cat", 600);
}

#[test]
fn nobody_without_a_pathfinder_is_touched() {
    let mut plain_cat = finder("cat", [-5.0, 0.0, 0.0], PathfinderSpec::default());
    plain_cat.components.remove("Pathfinder");
    let mut app = world(vec![
        plain(),
        solid("wall", [-1.0, 0.0, -6.0], [1.0, 3.0, 6.0]),
        plain_cat,
    ]);
    send(&mut app, "cat", [5.0, 0.5, 0.0]);
    for _ in 0..60 {
        app.update();
    }
    let journeys = app.world().resource::<Journeys>();
    assert!(journeys.all.is_empty() && journeys.floors.is_empty());
    assert_eq!(state("cat"), Progress::Resting);
    assert!(feet(&app, "cat").x > -4.0, "it walks as it always did");
}

fn approach(who: &str, target: &str, within: f64) -> Effect {
    Effect::Verb {
        actor: who.into(),
        verb: "approach".into(),
        args: vec![target.into(), 3.0.into(), within.into(), 20.0.into()],
    }
}

fn walked(id: &str) -> &'static str {
    sense::read(|s| s.npcs.approaches.get(id).map_or("", |a| a.state.name()))
}

#[test]
fn an_approach_knows_a_loft_from_the_floor_and_a_wall_from_a_way() {
    let mut app = world(vec![
        plain(),
        solid("table", [4.0, 0.0, -0.5], [5.0, 0.9, 0.5]),
        // Right over the table, with no way up.
        solid("loft", [2.0, 3.0, -3.0], [7.0, 3.3, 3.0]),
        block("lamp", [4.5, 3.6, 0.0], [0.3, 0.6, 0.3], BodyKind::Static),
        finder("cat", [-5.0, 0.0, 0.0], PathfinderSpec::default()),
    ]);
    let once = |app: &mut App, effect| app.world_mut().resource_mut::<Once>().0.push(effect);
    once(&mut app, approach("cat", "table", 1.2));
    until(&mut app, 600, |_| walked("cat") == "arrived").expect("at the table");
    assert!(feet(&app, "cat").distance(Vec3::new(4.5, 0.0, 0.0)) <= 1.2);
    once(&mut app, approach("cat", "lamp", 1.2));
    for _ in 0..3 {
        app.update();
    }
    until(&mut app, 600, |_| walked("cat") != "walking").unwrap();
    assert_eq!(walked("cat"), "no route");
}

#[test]
fn it_keeps_up_with_someone_who_never_stands_still() {
    let mut app = world(vec![
        solid("floor", [-40.0, -1.0, -40.0], [40.0, 0.0, 40.0]),
        solid("wall", [-1.0, 0.0, -6.0], [1.0, 3.0, 6.0]),
        finder("cat", [-15.0, 0.0, 0.0], PathfinderSpec::default()),
    ]);
    let mut worst: f32 = 0.0;
    for i in 0..1500 {
        let turn = i as f32 / 60.0 * 0.2;
        let mouse = [12.0 * turn.cos(), 0.5, 12.0 * turn.sin()];
        send(&mut app, "cat", mouse);
        app.update();
        if i > 900 {
            worst = worst.max(feet(&app, "cat").distance(Vec3::from(mouse).with_y(0.0)));
        }
    }
    assert!(worst < 1.0, "fell {worst} behind");
}

#[test]
fn two_who_meet_head_on_get_past_each_other() {
    let mut app = world(vec![
        plain(),
        finder("cat", [-5.0, 0.0, 0.0], PathfinderSpec::default()),
        finder("dog", [5.0, 0.0, 0.0], PathfinderSpec::default()),
    ]);
    send(&mut app, "cat", [5.0, 0.5, 0.0]);
    send(&mut app, "dog", [-5.0, 0.5, 0.0]);
    until(&mut app, 1200, |_| {
        state("cat") == Progress::Arrived && state("dog") == Progress::Arrived
    })
    .unwrap_or_else(|| panic!("{} and {}", feet(&app, "cat"), feet(&app, "dog")));
}

/// Someone stands right where the way ends. There is room beside them, still
/// within reach.
#[test]
fn it_goes_round_whoever_stands_where_it_would() {
    let mut app = world(vec![
        solid("floor", [-10.0, -1.0, -10.0], [10.0, 0.0, 10.0]),
        solid("stall", [-2.0, 0.0, 2.0], [2.0, 3.0, 6.0]),
        finder("a", [0.0, 0.0, -6.0], PathfinderSpec::default()),
        finder("b", [0.0, 0.0, 1.4], PathfinderSpec::default()),
    ]);
    // Only a strip along the stall is near enough.
    app.world_mut()
        .resource_mut::<Once>()
        .0
        .push(approach("a", "stall", 2.7));
    let done = until(&mut app, 60 * 15, |_| walked("a") == "arrived");
    assert!(
        done.is_some(),
        "{} at {}",
        state("a").name(),
        feet(&app, "a")
    );
    assert!(feet(&app, "b").distance(Vec3::new(0.0, 0.0, 1.4)) < 0.1);
}

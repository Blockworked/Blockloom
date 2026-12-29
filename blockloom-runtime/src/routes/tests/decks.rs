use super::*;

/// Runs a deck between its stops: it goes where it is wanted, once nobody is
/// getting on or off.
#[derive(Resource)]
struct Liftman {
    deck: String,
    stops: Vec<(String, [f32; 3])>,
    at: usize,
    going: Option<usize>,
    dwell: u32,
    speed: f32,
}

fn work_lift(
    mut man: ResMut<Liftman>,
    engine: NonSend<Engine>,
    mut places: Query<(&mut Transform, &mut crate::engine::PhysicsPose)>,
) {
    if !engine.running {
        return;
    }
    let Some(&deck) = engine.entities.get(&man.deck) else {
        return;
    };
    let (mut place, mut pose) = places.get_mut(deck).unwrap();
    if let Some(to) = man.going {
        let target = Vec3::from(man.stops[to].1);
        let step = man.speed / 60.0;
        let way = target - place.translation;
        if way.length() <= step {
            place.translation = target;
            (man.at, man.going, man.dwell) = (to, None, 0);
        } else {
            place.translation += way.normalize() * step;
        }
        pose.0 = *place;
        return;
    }
    man.dwell += 1;
    let sense = sense::read(|s| s.npcs.decks.get(&man.deck).cloned().unwrap_or_default());
    if man.dwell < 20 || sense.busy {
        return;
    }
    let here = man.stops[man.at].0.clone();
    if sense.wanted.contains(&here) && sense.riders.is_empty() {
        return;
    }
    man.going = man
        .stops
        .iter()
        .position(|(stop, _)| *stop != here && sense.wanted.contains(stop));
}

fn deck(id: &str, at: [f32; 3], size: [f32; 3], riders: u32) -> Actor {
    with(
        block(id, at, size, BodyKind::Kinematic),
        ActorComponent::MovingDeck {
            moving_deck: MovingDeckSpec {
                riders,
                seconds: 6.0,
            },
        },
    )
}

fn stop(id: &str, at: [f32; 3], deck: &str) -> Actor {
    with(
        mark(id, at),
        ActorComponent::DeckStop {
            deck_stop: DeckStopSpec {
                deck: deck.into(),
                closed: false,
            },
        },
    )
}

/// Two floors with only a lift between them.
fn tower(cats: &[(&str, [f32; 3])], riders: u32) -> App {
    let mut actors = vec![
        solid("ground", [-10.0, -1.0, -6.0], [10.0, 0.0, 6.0]),
        solid("upper", [2.0, 3.7, -6.0], [10.0, 4.0, 6.0]),
        deck("lift", [0.5, 0.1, 0.0], [2.8, 0.2, 2.8], riders),
        stop("low", [-1.8, 0.1, 0.0], "lift"),
        stop("high", [2.7, 4.1, 0.0], "lift"),
    ];
    for (id, feet) in cats {
        actors.push(finder(id, *feet, PathfinderSpec::default()));
    }
    let mut app = world(actors);
    app.insert_resource(Liftman {
        deck: "lift".into(),
        stops: vec![
            ("low".into(), [0.5, 0.1, 0.0]),
            ("high".into(), [0.5, 3.9, 0.0]),
        ],
        at: 0,
        going: None,
        dwell: 0,
        speed: 1.5,
    });
    app.add_systems(FixedUpdate, work_lift.before(SimStep::Sample));
    app
}

#[test]
fn one_rides_the_lift_up_and_down() {
    let mut app = tower(&[("cat", [-6.0, 0.0, 2.0])], 2);
    send(&mut app, "cat", [7.0, 4.5, 2.0]);
    let mut seen = Vec::new();
    let took = until(&mut app, 2400, |_| {
        let now = state("cat");
        if seen.last() != Some(&now) {
            seen.push(now);
        }
        now == Progress::Arrived
    });
    assert!(took.is_some(), "{seen:?} at {}", feet(&app, "cat"));
    for part in [
        Progress::Boarding,
        Progress::Riding,
        Progress::Leaving,
        Progress::Walking,
    ] {
        assert!(seen.contains(&part), "{seen:?}");
    }
    assert!((feet(&app, "cat").y - 4.0).abs() < 0.1);
    send(&mut app, "cat", [-7.0, 0.5, -3.0]);
    app.update();
    arrives(&mut app, "cat", 2400);
    assert!(feet(&app, "cat").y.abs() < 0.1);
}

#[test]
fn a_full_lift_makes_two_trips_and_nobody_is_left_or_crushed() {
    let cats: Vec<(String, [f32; 3])> = (0..5)
        .map(|i| (format!("cat{i}"), [-5.0 - i as f32, 0.0, i as f32 - 2.0]))
        .collect();
    let all: Vec<(&str, [f32; 3])> = cats.iter().map(|(id, at)| (id.as_str(), *at)).collect();
    let mut app = tower(&all, 2);
    for (i, (id, _)) in cats.iter().enumerate() {
        send(&mut app, id, [5.0 + i as f32, 4.5, 2.0 * i as f32 - 4.0]);
    }
    let mut most = 0;
    let done = until(&mut app, 6000, |app| {
        let riders = sense::read(|s| s.npcs.decks.get("lift").map_or(0, |d| d.riders.len()));
        most = most.max(riders);
        for (id, _) in &cats {
            let feet = feet(app, id);
            assert!(feet.y > -0.3, "{id} fell to {feet}");
        }
        cats.iter().all(|(id, _)| state(id) == Progress::Arrived)
    });
    let where_now: Vec<_> = cats
        .iter()
        .map(|(id, _)| (id, state(id).name(), feet(&app, id)))
        .collect();
    assert!(done.is_some(), "{where_now:?}");
    assert_eq!(most, 2, "no more than fit");
    let mut numbers: Vec<u64> = cats.iter().map(|(id, _)| arrival(id)).collect();
    numbers.sort_unstable();
    numbers.dedup();
    assert_eq!(numbers.len(), 5, "each arrival has its own number");
}

#[test]
fn nobody_walks_under_a_lift_that_is_up() {
    let mut app = tower(&[("cat", [-1.8, 0.0, -4.0])], 2);
    {
        let mut man = app.world_mut().resource_mut::<Liftman>();
        man.going = Some(1);
    }
    until(&mut app, 400, |app| at(app, "lift").y > 3.8).unwrap();
    send(&mut app, "cat", [3.5, 0.5, 4.0]);
    until(&mut app, 900, |app| {
        let feet = feet(app, "cat");
        let under = (feet.x - 0.5).abs() < 1.4 && feet.z.abs() < 1.4;
        assert!(!under, "under the lift at {feet}");
        state("cat") == Progress::Arrived
    })
    .expect("it goes round");
}

/// Two banks and a ferry that crosses between them aslant.
fn river(cats: Vec<Actor>) -> App {
    let mut actors = vec![
        solid("west", [-20.0, -1.0, -10.0], [-6.0, 0.0, 10.0]),
        solid("east", [6.0, -1.0, -10.0], [20.0, 0.0, 10.0]),
        deck("ferry", [-4.4, -0.1, -4.0], [3.0, 0.2, 3.0], 3),
        stop("westbank", [-6.8, 0.1, -4.0], "ferry"),
        stop("eastbank", [6.8, 0.1, 4.0], "ferry"),
    ];
    actors.extend(cats);
    let mut app = world(actors);
    app.insert_resource(Liftman {
        deck: "ferry".into(),
        stops: vec![
            ("westbank".into(), [-4.4, -0.1, -4.0]),
            ("eastbank".into(), [4.4, -0.1, 4.0]),
        ],
        at: 0,
        going: None,
        dwell: 0,
        speed: 2.5,
    });
    app.add_systems(FixedUpdate, work_lift.before(SimStep::Sample));
    app
}

#[test]
fn a_ferry_carries_two_over_and_does_not_take_them_along_when_it_leaves() {
    let mut app = river(vec![
        finder("cat", [-12.0, 0.0, 3.0], PathfinderSpec::default()),
        finder("dog", [-11.0, 0.0, -6.0], PathfinderSpec::default()),
    ]);
    // The dog stays right where it gets off.
    send(&mut app, "cat", [12.0, 0.5, -3.0]);
    send(&mut app, "dog", [6.8, 0.5, 4.0]);
    until(&mut app, 3000, |app| {
        for id in ["cat", "dog"] {
            assert!(
                feet(app, id).y > -0.4,
                "{id} in the water at {}",
                feet(app, id)
            );
        }
        state("cat") == Progress::Arrived && state("dog") == Progress::Arrived
    })
    .unwrap_or_else(|| {
        panic!(
            "{} at {}, {} at {}, {:?}",
            state("cat").name(),
            feet(&app, "cat"),
            state("dog").name(),
            feet(&app, "dog"),
            sense::read(|s| s.npcs.decks.clone())
        )
    });
    assert!(sense::read(|s| s.npcs.decks.is_empty()), "nobody rides now");
    let dog = feet(&app, "dog");
    app.world_mut().resource_mut::<Orders>().0.clear();
    app.world_mut().resource_mut::<Liftman>().going = Some(0);
    until(&mut app, 600, |app| at(app, "ferry").x < -4.0).unwrap();
    assert!(
        feet(&app, "dog").distance(dog) < 0.05,
        "{dog} to {}",
        feet(&app, "dog")
    );
}

#[test]
fn a_rider_that_changes_its_mind_rides_back() {
    let mut app = river(vec![finder(
        "cat",
        [-9.0, 0.0, -4.0],
        PathfinderSpec::default(),
    )]);
    send(&mut app, "cat", [12.0, 0.5, 0.0]);
    until(&mut app, 1500, |app| {
        state("cat") == Progress::Riding && at(app, "ferry").x > -2.0
    })
    .expect("aboard");
    send(&mut app, "cat", [-12.0, 0.5, 5.0]);
    until(&mut app, 3000, |app| {
        assert!(feet(app, "cat").y > -0.4, "{}", feet(app, "cat"));
        state("cat") == Progress::Arrived
    })
    .unwrap_or_else(|| panic!("{} at {}", state("cat").name(), feet(&app, "cat")));
}

#[test]
fn a_ferry_that_never_comes_is_waited_for_until_there_is_another_way() {
    let impatient = PathfinderSpec {
        patience: 1.0,
        ..Default::default()
    };
    let mut app = river(vec![
        finder("cat", [-9.0, 0.0, -4.0], impatient),
        // A footbridge, drawn up out of reach.
        solid("bridge", [-7.0, -0.95, 7.0], [7.0, 0.05, 9.0]),
    ]);
    put(&mut app, "bridge", [0.0, 30.0, 8.0]);
    // Off to the far side, where it breaks down.
    app.world_mut().resource_mut::<Liftman>().going = Some(1);
    until(&mut app, 600, |app| at(app, "ferry").x > 4.3).unwrap();
    app.world_mut().remove_resource::<Liftman>();
    app.insert_resource(Liftman {
        deck: "nothing".into(),
        stops: Vec::new(),
        at: 0,
        going: None,
        dwell: 0,
        speed: 0.0,
    });
    send(&mut app, "cat", [12.0, 0.5, 4.0]);
    until(&mut app, 900, |_| state("cat") == Progress::Waiting).expect("it goes to the stop");
    for _ in 0..300 {
        app.update();
        assert!(feet(&app, "cat").x < -5.8);
        assert_eq!(
            state("cat"),
            Progress::Waiting,
            "with no other way it waits"
        );
    }
    put(&mut app, "bridge", [0.0, -0.45, 8.0]);
    arrives(&mut app, "cat", 1500);
}

#[test]
fn someone_who_only_stands_there_takes_up_a_place() {
    let mut player = finder("player", [0.5, 0.2, 0.0], PathfinderSpec::default());
    player.components.remove("Pathfinder");
    let mut actors = vec![
        solid("ground", [-10.0, -1.0, -6.0], [10.0, 0.0, 6.0]),
        solid("upper", [2.0, 3.7, -6.0], [10.0, 4.0, 6.0]),
        deck("lift", [0.5, 0.1, 0.0], [2.8, 0.2, 2.8], 1),
        stop("low", [-1.8, 0.1, 0.0], "lift"),
        stop("high", [2.7, 4.1, 0.0], "lift"),
        player,
    ];
    actors.push(finder("cat", [-6.0, 0.0, 2.0], PathfinderSpec::default()));
    let mut app = world(actors);
    send(&mut app, "cat", [7.0, 4.5, 2.0]);
    for _ in 0..500 {
        app.update();
        assert_ne!(state("cat"), Progress::Boarding);
    }
    assert_eq!(state("cat"), Progress::Waiting);
    put(&mut app, "player", [-5.0, 1.0, -4.0]);
    until(&mut app, 200, |_| state("cat") == Progress::Riding).unwrap_or_else(|| {
        panic!(
            "{} at {}, {:?}, {:?}",
            state("cat").name(),
            feet(&app, "cat"),
            motor::support_of("player"),
            sense::read(|s| s.npcs.decks.clone())
        )
    });
}

fn crossing(id: &str, at: [f32; 3], to: &str, spec: CrossingSpec) -> Actor {
    with(
        mark(id, at),
        ActorComponent::Crossing {
            crossing: CrossingSpec {
                to: to.into(),
                ..spec
            },
        },
    )
}

/// Two islands five metres apart.
fn islands(spec: CrossingSpec, cat: PathfinderSpec) -> App {
    world(vec![
        solid("west", [-10.0, -1.0, -4.0], [-1.0, 0.0, 4.0]),
        solid("east", [1.0, -1.0, -4.0], [10.0, 0.0, 4.0]),
        crossing("edge", [-1.5, 0.2, 0.0], "far", spec),
        mark("far", [1.8, 0.2, 0.0]),
        finder("cat", [-6.0, 0.0, 2.0], cat),
    ])
}

#[test]
fn a_teleport_is_taken_one_way_only_and_by_those_who_can() {
    let gate = CrossingSpec {
        kind: CrossingKind::Teleport,
        needs: "magic".into(),
        ..Default::default()
    };
    let mut app = islands(gate.clone(), PathfinderSpec::default());
    send(&mut app, "cat", [6.0, 0.5, 0.0]);
    until(&mut app, 300, |_| state("cat") == Progress::NoWay).expect("it has no magic");
    let witch = PathfinderSpec {
        abilities: "magic".into(),
        ..Default::default()
    };
    let mut app = islands(gate, witch);
    send(&mut app, "cat", [6.0, 0.5, 0.0]);
    arrives(&mut app, "cat", 900);
    send(&mut app, "cat", [-6.0, 0.5, 0.0]);
    app.update();
    until(&mut app, 300, |_| state("cat") == Progress::NoWay).expect("it goes one way");
    assert!(feet(&app, "cat").x > 1.0);
}

#[test]
fn a_jump_lands_on_the_far_side_or_is_not_said_to() {
    let mut app = islands(
        CrossingSpec {
            kind: CrossingKind::Jump,
            both_ways: true,
            ..Default::default()
        },
        PathfinderSpec::default(),
    );
    app.world_mut()
        .resource_mut::<Orders>()
        .0
        .insert("cat".into(), ([6.0, 0.5, 0.0], 5.0));
    let done = until(&mut app, 900, |app| {
        assert!(feet(app, "cat").y > -0.5, "fell in at {}", feet(app, "cat"));
        state("cat") == Progress::Arrived
    });
    assert!(
        done.is_some(),
        "{} at {}",
        state("cat").name(),
        feet(&app, "cat")
    );
}

#[test]
fn an_action_is_across_when_the_game_says_so_and_not_before() {
    let mut app = islands(
        CrossingSpec {
            kind: CrossingKind::Action,
            message: "climb".into(),
            ..Default::default()
        },
        PathfinderSpec::default(),
    );
    send(&mut app, "cat", [6.0, 0.5, 0.0]);
    until(&mut app, 600, |_| state("cat") == Progress::Crossing).expect("set out");
    let on = sense::read(|s| s.npcs.crossings.get("edge").cloned().unwrap_or_default());
    assert_eq!(on, ["cat"]);
    for _ in 0..60 {
        app.update();
    }
    assert_eq!(state("cat"), Progress::Crossing);
    // The game carries it over, then says so.
    let up = at(&app, "cat").y;
    app.world_mut().resource_mut::<Once>().0.push(Effect::GoTo {
        actor: "cat".into(),
        position: [1.8, up + 0.05, 0.0],
    });
    for _ in 0..10 {
        app.update();
    }
    app.world_mut().resource_mut::<Once>().0.push(Effect::Verb {
        actor: "cat".into(),
        verb: "finish_crossing".into(),
        args: vec!["cat".into()],
    });
    arrives(&mut app, "cat", 600);
}

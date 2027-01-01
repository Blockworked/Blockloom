use super::*;
use blockloom_core::save;
use std::fs;

pub(super) fn scratch() -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("bridge-{}", blockloom_core::sync::new_session()));
    fs::create_dir(&path).unwrap();
    path
}

#[test]
fn pending_effect_and_duplicate_player_refuse_the_cut() {
    let dir = scratch();
    let session = Session::create(&dir.join("test"), "Origin", Room::start()).unwrap();
    let start = session.ticket();
    let mut app = App::new();
    install(&mut app, session);
    app.update();
    let world = app.world_mut();
    world.resource_mut::<Game>().command = Some(Change::Save);
    world
        .resource_mut::<PendingEffects>()
        .0
        .push(blockloom_core::vm::Effect::Move {
            actor: "cart".into(),
            steps: 10.,
        });
    app.update();
    let world = app.world_mut();
    assert!(
        world
            .resource::<Game>()
            .error
            .as_ref()
            .unwrap()
            .contains("not settled")
    );
    assert_eq!(world.resource::<Game>().session.ticket(), start);
    world.resource_mut::<PendingEffects>().0.clear();
    let duplicate = world.spawn(ActorId("player".into())).id();
    world.resource_mut::<Game>().command = Some(Change::Save);
    app.update();
    let world = app.world_mut();
    assert_eq!(world.resource::<Game>().session.ticket(), start);
    world.despawn(duplicate);
    world.resource_mut::<Game>().error = None;
    app.update();
    let world = app.world_mut();
    world.resource_mut::<Game>().command = Some(Change::Save);
    app.update();
    assert_ne!(app.world().resource::<Game>().session.ticket(), start);
    drop(app);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn crossing_again_and_inheriting_a_delivery_do_not_pay_again() {
    let dir = scratch();
    let mut game = Game::new(Session::create(&dir.join("test"), "Origin", Room::start()).unwrap());
    for _ in 0..4 {
        game.act(Change::Play(Action::Right)).unwrap();
    }
    let receipt = game.session.head().state.route;
    let Route::Delivered(event) = receipt else {
        panic!("expected a completed delivery")
    };
    assert_eq!(event.id.sequence, 4);
    assert_eq!(
        event.point,
        Point {
            branch: game.session.active().id,
            turn: 4
        }
    );
    assert!(game.act(Change::Play(Action::Break)).is_err());
    game.act(Change::Save).unwrap();
    game.act(game.fork("Copy".into()).unwrap()).unwrap();
    for _ in 0..4 {
        game.act(Change::Play(Action::Left)).unwrap();
        game.act(Change::Play(Action::Right)).unwrap();
        assert_eq!(game.session.head().state.coins, 3);
        assert_eq!(game.session.head().state.route, receipt);
    }
    drop(game);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "local filesystem measurement"]
fn copy_cost() {
    use std::time::Instant;
    let dir = scratch();
    let mut pending = LivingRoom::new().unwrap();
    pending.advance().unwrap();
    pending.advance().unwrap();
    for (scenario, stock) in [("Bridge", None), ("Supply", Some(pending))] {
        let dir = dir.join(scenario);
        fs::create_dir(&dir).unwrap();
        let initial = || Room {
            supply: stock.clone(),
            project: "453d95c0e824401a86957bd78cdf6a12".into(),
            ..Room::start()
        };
        let mut ordinary = save::SaveData::default();
        ordinary.globals.insert(
            "room".into(),
            blockloom_core::value::typed_from_json(&serde_json::to_value(initial()).unwrap())
                .unwrap(),
        );
        let mut times = [const { Vec::new() }; 5];
        let mut bytes = [0u64; 5];
        let mut peaks = [0u64; 5];
        for run in 0..31 {
            let slot = dir.join(format!("slot{run}.json"));
            let now = Instant::now();
            save::write(&slot, &ordinary).unwrap();
            times[0].push(now.elapsed().as_micros());
            assert_eq!(save::read(&slot).unwrap(), ordinary);
            bytes[0] = slot.metadata().unwrap().len();
            peaks[0] = bytes[0];
            let path = dir.join(format!("family{run}"));
            let mut start = initial();
            let ticks = stock.as_ref().map_or(0, LivingRoom::tick);
            if stock.is_some() {
                start.supply = Some(LivingRoom::new().unwrap());
            }
            let mut session = Session::create(&path, "Origin", start).unwrap();
            for _ in 0..ticks {
                session
                    .commit(&session.ticket(), Change::Play(Action::Advance))
                    .unwrap();
            }
            let root = Point {
                branch: session.active().id,
                turn: u64::from(ticks),
            };
            let size = || path.join("heads").metadata().unwrap().len();
            for (i, change) in [
                Change::Save,
                Change::Fork {
                    from: root,
                    name: "A".into(),
                },
                Change::Fork {
                    from: root,
                    name: "B".into(),
                },
            ]
            .into_iter()
            .enumerate()
            {
                let old = size();
                let ticket = session.ticket();
                let now = Instant::now();
                session.commit(&ticket, change).unwrap();
                times[i + 1].push(now.elapsed().as_micros());
                assert_eq!(session.head().state, initial());
                bytes[i + 1] =
                    bytes[i + 1].max(size() + path.join("family").metadata().unwrap().len());
                peaks[i + 1] = peaks[i + 1].max(size() + old + 36);
            }
            drop(session);
            let now = Instant::now();
            let reopened = Session::<Room>::open(&path).unwrap();
            times[4].push(now.elapsed().as_micros());
            assert_eq!(reopened.branches().len(), 3);
            for branch in reopened.branches() {
                assert_eq!(branch.head().unwrap().state, initial());
            }
            bytes[4] = bytes[3];
            peaks[4] = bytes[4];
        }
        for (i, label) in ["ordinary", "saved root", "fork A", "fork B", "reopen B"]
            .iter()
            .enumerate()
        {
            times[i].sort_unstable();
            println!(
                "{scenario} {label}: median {} us, p95 {} us, {} retained bytes, {} peak bytes",
                times[i][15], times[i][29], bytes[i], peaks[i]
            );
        }
    }
    let mut cuts = vec![LivingRoom::new().unwrap()];
    for _ in 0..6 {
        let mut next = cuts.last().unwrap().clone();
        next.advance().unwrap();
        cuts.push(next);
    }
    let mut copy = Vec::new();
    let mut replay = Vec::new();
    for _ in 0..31 {
        let now = Instant::now();
        let encoded = serde_json::to_vec(&cuts).unwrap();
        let restored = serde_json::from_slice::<Vec<LivingRoom>>(&encoded).unwrap();
        copy.push(now.elapsed().as_micros());
        assert_eq!(restored, cuts);
        let now = Instant::now();
        for cut in &restored {
            cut.validate().unwrap();
        }
        replay.push(now.elapsed().as_micros());
    }
    for (label, mut series) in [("codec copy", copy), ("replay audit", replay)] {
        series.sort_unstable();
        println!(
            "7 supply cuts {label}: median {} us, p95 {} us, {} bytes",
            series[15],
            series[29],
            serde_json::to_vec(&cuts).unwrap().len()
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

fn step(app: &mut App, cmd: &str) {
    let mut game = app.world_mut().resource_mut::<Game>();
    game.error = None;
    game.queue(cmd);
    app.update();
    let game = app.world().resource::<Game>();
    assert!(game.error.is_none(), "{cmd}: {:?}", game.error);
}

fn check_presentation(world: &mut World, grants: usize, ghosts: usize) {
    assert_eq!(world.query::<&ActorId>().iter(world).count(), 3);
    assert_eq!(
        world
            .query::<&Control>()
            .iter(world)
            .filter(|c| c.0.is_some())
            .count(),
        grants
    );
    assert_eq!(
        world
            .query::<(&art::Ghost, &Visibility)>()
            .iter(world)
            .filter(|(_, v)| **v != Visibility::Hidden)
            .count(),
        ghosts
    );
    assert_eq!(
        world
            .query::<&AudioPlayer<AudioSource>>()
            .iter(world)
            .count(),
        0
    );
    assert!(world.resource::<PendingEffects>().0.is_empty());
}

#[test]
fn read_only_projection_import_and_revocation_before_render() {
    use blockloom_core::{
        checkpoint_room::{self, Spec},
        pack,
    };
    let root = tempfile::tempdir().unwrap();
    let saved = root.path().join("family");
    let path = root.path().join("game.pack");
    let mut project = checkpoint_room::create(
        "Lookout",
        Spec {
            scenario: checkpoint_room::Scenario::Supply,
            archive: true,
            import: true,
            export_archive: true,
            ..Default::default()
        },
    )
    .unwrap();
    pack::GamePack::new(project.clone()).write(&path).unwrap();
    let source = launch::Source::Export {
        receipt: pack::checkpoint_receipt(&path).unwrap(),
        path: path.clone(),
    };
    let room = Room {
        project: project.id.clone(),
        supply: Some(LivingRoom::new().unwrap()),
        ..Room::start()
    };
    let mut session = Session::create(&saved, "Post", room).unwrap();
    session.set_access(Access::Import);
    let mut app = App::new();
    app.init_resource::<Assets<Image>>().insert_resource(source);
    install(&mut app, session);
    let camera = app.world_mut().spawn(Camera::default()).id();
    let text = app.world_mut().spawn(Text2d::new("Live")).id();
    app.update();
    let visible_stock = |world: &mut World| {
        world
            .query_filtered::<&Visibility, With<art::Cargo>>()
            .iter(world)
            .filter(|v| **v != Visibility::Hidden)
            .count()
    };
    for key in [
        "advance", "advance", "advance", "save", "fork", "cut", "advance", "advance", "advance",
    ] {
        step(&mut app, key);
    }
    assert_eq!(visible_stock(app.world_mut()), 5);
    let before = fs::read(saved.join("heads")).unwrap();
    step(&mut app, "archive");
    assert_eq!(visible_stock(app.world_mut()), 2);
    check_presentation(app.world_mut(), 0, 3);
    assert!(!app.world().resource::<Game>().display().broken);
    for cmd in ["save", "cut", "left", "fork", "switch", "spend"] {
        app.world_mut().resource_mut::<Game>().queue(cmd);
        app.update();
        let game = app.world().resource::<Game>();
        assert!(
            game.error.as_ref().unwrap().contains("Read-only"),
            "{cmd}: {:?}",
            game.error
        );
        assert!(game.session.head().state.broken);
        assert_eq!(fs::read(saved.join("heads")).unwrap(), before);
    }
    step(&mut app, "import");
    assert_eq!(visible_stock(app.world_mut()), 5);
    check_presentation(app.world_mut(), 1, 0);
    let game = app.world().resource::<Game>();
    let source = game.session.observation().unwrap().source;
    assert!(!game.session.inspect(source).unwrap().broken);
    assert!(game.session.head().state.broken);
    assert_eq!(game.session.head().state.coins, 1);
    let imported = fs::read(saved.join("heads")).unwrap();
    step(&mut app, "archive");
    // Revoke between projection and the final controllable render submission.
    project.checkpoint.as_mut().unwrap().export_archive = false;
    app.add_systems(PostUpdate, move || {
        pack::GamePack::new(project.clone()).write(&path).unwrap();
    });
    app.update();
    let world = app.world_mut();
    check_presentation(world, 0, 0);
    assert_eq!(visible_stock(world), 0);
    let game = world.resource::<Game>();
    assert!(game.archive.is_none() && game.session.observation().is_none());
    assert!(game.session.inspect(source).is_err());
    assert!(!world.get::<Camera>(camera).unwrap().is_active);
    assert!(world.get::<Text2d>(text).unwrap().0.is_empty());
    assert_eq!(fs::read(saved.join("heads")).unwrap(), imported);
}

#[test]
fn activation_checks_the_actual_staged_player_and_baseline_again() {
    let root = tempfile::tempdir().unwrap();
    let mut session = Session::create(&root.path().join("travel"), "Post", Room::start()).unwrap();
    session.enable_travel(true);
    let mut app = App::new();
    install(&mut app, session);
    app.update();
    for cmd in ["save", "fork", "cut", "bind", "depart", "ready"] {
        step(&mut app, cmd);
    }
    check_presentation(app.world_mut(), 0, 0);
    let world = app.world_mut();
    let ticket = world.resource::<Game>().session.ticket();
    let player = world.resource::<art::Installation>().0[2];
    let parent = world.spawn(Transform::from_xyz(100., 0., 0.)).id();
    world.entity_mut(player).insert(ChildOf(parent));
    world.resource_mut::<Game>().queue("activate");
    app.update();
    let world = app.world_mut();
    assert_eq!(world.resource::<Game>().session.ticket(), ticket);
    assert!(
        world
            .resource::<Game>()
            .error
            .as_ref()
            .unwrap()
            .contains("settled")
    );
    world.entity_mut(player).remove::<ChildOf>();
    let mut query = world.query_filtered::<&mut Transform, With<Control>>();
    query.single_mut(world).unwrap().translation.x += 80.;
    world.resource_mut::<Game>().queue("activate");
    app.update();
    let game = app.world().resource::<Game>();
    assert!(game.error.as_ref().unwrap().contains("Stale actor"));
    assert_eq!(game.session.ticket(), ticket);
    assert_eq!(game.session.custody().holder(), None);
    step(&mut app, "activate");
    check_presentation(app.world_mut(), 0, 0);
    let world = app.world_mut();
    let extra = world.spawn(Control::default()).id();
    world.resource_mut::<Game>().queue("acknowledge");
    app.update();
    assert!(!app.world().resource::<Game>().session.controlled());
    app.world_mut().despawn(extra);
    step(&mut app, "acknowledge");
    check_presentation(app.world_mut(), 1, 0);
    step(&mut app, "spend");
    for cmd in ["depart", "ready", "activate", "acknowledge"] {
        step(&mut app, cmd);
    }
    let game = app.world().resource::<Game>();
    assert!(game.session.head().state.broken);
    assert!(!game.session.spendable());
    assert_eq!(
        game.session
            .custody()
            .spent_at()
            .unwrap()
            .point
            .branch
            .number(),
        1
    );
}

#[test]
fn replacing_the_staged_player_with_an_identical_lookalike_refuses_activation() {
    let root = tempfile::tempdir().unwrap();
    let mut session = Session::create(&root.path().join("travel"), "Post", Room::start()).unwrap();
    session.enable_travel(true);
    let mut app = App::new();
    install(&mut app, session);
    app.update();
    for cmd in ["save", "fork", "cut", "bind", "depart", "ready"] {
        step(&mut app, cmd);
    }
    let world = app.world_mut();
    let ticket = world.resource::<Game>().session.ticket();
    let player = world.resource::<art::Installation>().0[2];
    let pose = *world.get::<Transform>(player).unwrap();
    world.despawn(player);
    world.spawn((
        ActorId("player".into()),
        pose,
        Control::default(),
        Visibility::Hidden,
    ));
    world.resource_mut::<Game>().queue("activate");
    app.update();
    let game = app.world().resource::<Game>();
    assert_eq!(game.session.ticket(), ticket);
    assert!(game.error.as_ref().unwrap().contains("settled"));
    assert_eq!(game.session.custody().holder(), None);
    check_presentation(app.world_mut(), 0, 0);
    drop(app);

    let mut session = Session::<Room>::open(&root.path().join("travel")).unwrap();
    session.enable_travel(true);
    let mut app = App::new();
    install(&mut app, session);
    app.update();
    check_presentation(app.world_mut(), 0, 0);
    step(&mut app, "cancel");
    check_presentation(app.world_mut(), 0, 0);
    step(&mut app, "acknowledge");
    check_presentation(app.world_mut(), 1, 0);
    let game = app.world().resource::<Game>();
    assert_eq!(game.session.active().id.number(), 2);
    assert!(game.session.head().state.broken);
    assert!(game.session.spendable());
}

#[test]
fn a_dispatch_must_be_possible_at_its_claimed_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let mut game =
        Game::new(Session::create(&tmp.path().join("post"), "Post", Room::start()).unwrap());
    for action in [Action::Left, Action::Right, Action::Break] {
        game.act(Change::Play(action)).unwrap();
    }
    let state = &game.session.head().state;
    state.follows(None, 0, 3, None).unwrap();
    let mut impossible = state.effect().unwrap();
    impossible.point.turn = 2;
    impossible.id.sequence = 2;
    let bad = Room {
        route: Route::Diverted(impossible),
        broken: true,
        cart: -5,
        coins: 1,
        ..Room::start()
    };
    assert!(bad.follows(None, 0, 3, None).is_err());
}

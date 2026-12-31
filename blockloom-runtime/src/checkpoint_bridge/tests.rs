use super::*;
use blockloom_core::save;
use std::fs;

fn scratch() -> std::path::PathBuf {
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
    assert_eq!(
        receipt,
        Route::Delivered(Point {
            branch: game.session.active().id,
            turn: 4
        })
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
    let mut ordinary = save::SaveData::default();
    ordinary.globals.insert(
        "room".into(),
        blockloom_core::value::typed_from_json(&serde_json::to_value(Room::start()).unwrap())
            .unwrap(),
    );
    let mut times = [const { Vec::new() }; 4];
    let mut bytes = [0u64; 4];
    let mut peaks = [0u64; 4];
    for run in 0..31 {
        let slot = dir.join(format!("slot{run}.json"));
        let now = Instant::now();
        save::write(&slot, &ordinary).unwrap();
        times[0].push(now.elapsed().as_micros());
        assert_eq!(save::read(&slot).unwrap(), ordinary);
        bytes[0] = slot.metadata().unwrap().len();
        peaks[0] = bytes[0];
        let path = dir.join(format!("family{run}"));
        let mut session = Session::create(&path, "Origin", Room::start()).unwrap();
        let root = Point {
            branch: session.active().id,
            turn: 0,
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
            assert_eq!(session.head().state, Room::start());
            bytes[i + 1] = size() + path.join("family").metadata().unwrap().len();
            peaks[i + 1] = bytes[i + 1] + old;
        }
    }
    for (i, label) in ["ordinary", "saved root", "fork A", "fork B"]
        .iter()
        .enumerate()
    {
        times[i].sort_unstable();
        println!(
            "{label}: median {} us, p95 {} us, {} retained bytes, {} peak bytes",
            times[i][15], times[i][29], bytes[i], peaks[i]
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

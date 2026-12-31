use super::*;
use blockloom_core::{
    blocks::{Instruction, InstructionKind as K, Strand},
    checkpoint_room::{self, Scenario, Spec},
    pack,
    project::Actor,
    scene::Mode,
    value::Value,
};

fn gate() -> Project {
    let mut p = Project::starter("Garden", Mode::TwoD);
    p.checkpoint = Some(Spec {
        scenario: Scenario::Scene,
        archive: true,
        import: true,
        ..Default::default()
    });
    let mut plant = Actor::blank("Bud", Mode::TwoD);
    for (key, instruction) in [
        ("g", K::SetVisible { visible: false }),
        (
            "b",
            K::SetColor {
                color: Value::text("#DDEEFF"),
            },
        ),
        (
            "q",
            K::Say {
                text: Value::text("Is it growing?"),
            },
        ),
        (
            "r",
            K::Verb {
                verb: "checkpoint_reply".into(),
                args: ["hidden", "Report a frost", "Cover the garden"]
                    .map(Value::text)
                    .into(),
            },
        ),
    ] {
        plant.push_strand(Strand::with_instructions(
            20,
            20,
            vec![
                Instruction::new(K::WhenKeyPressed { key: key.into() }),
                Instruction::new(instruction),
            ],
        ));
    }
    p.actors = vec![plant];
    p
}

fn mount(session: Session<State>, p: &Project) -> App {
    let mut app = App::new();
    install(&mut app, session, p);
    app.world_mut().resource_mut::<Game<State>>().bindings = checkpoint_room::bindings(p).unwrap();
    app.update();
    app
}

fn state(app: &App) -> &Game<State> {
    app.world().resource::<Game<State>>()
}

fn step(app: &mut App, name: &str) -> Result<(), String> {
    let mut game = app.world_mut().resource_mut::<Game<State>>();
    game.error = None;
    game.command = match game.bindings.get(name).cloned() {
        Some(input) => game.bound(name, input)?,
        None => game.intent(name)?,
    };
    app.update();
    state(app).error.clone().map_or(Ok(()), Err)
}

#[test]
fn witness_not_current_appearance_controls_the_reply_through_reopen_and_revocation() {
    let dir = super::super::tests::scratch();
    let family = dir.join("test");
    let p = gate();
    let initial = State::start(&p, &checkpoint_room::scene::version(&p).unwrap()).unwrap();
    let mut session = Session::create(&family, "Garden", initial.clone()).unwrap();
    session.set_access(Access::Import);
    let mut game = mount(session, &p);
    for command in ["save", "fork", "g", "save", "switch", "fork", "b", "q"] {
        step(&mut game, command).unwrap();
    }
    let recipient = state(&game).display().clone();
    assert_eq!(recipient.dialogue(state(&game)), Some("Is it growing?"));
    assert_eq!(step(&mut game, "r").unwrap_err(), LOCKED);
    step(&mut game, "archive").unwrap();
    let ticket = state(&game).session.ticket();
    for action in ["g", "b", "r", "q", "save", "switch", "fork"] {
        assert!(step(&mut game, action).is_err());
        assert_eq!(state(&game).session.ticket(), ticket);
        assert!(state(&game).display().dialogue(state(&game)).is_none());
    }
    step(&mut game, "archive").unwrap();
    let id = &p.actors[0].id;
    assert!(!state(&game).display().looks[id].visible);
    step(&mut game, "import").unwrap();
    assert_eq!(state(&game).display(), &recipient);
    assert_eq!(choices(state(&game))["r"], "Report a frost");
    step(&mut game, "r").unwrap();
    assert_eq!(state(&game).display().looks, recipient.looks);
    let accepted = state(&game).session.ticket();
    drop(game);
    for access in [Access::Read, Access::Closed, Access::Import] {
        let mut session = Session::open(&family).unwrap();
        session.set_access(access);
        let mut game = mount(session, &p);
        let snapshot = state(&game);
        let json = snapshot.display().report(snapshot).to_string();
        assert_eq!(snapshot.display().looks, recipient.looks);
        assert_eq!(json.contains("Cover the garden"), access == Access::Import);
        assert_eq!(json.contains("Report a frost"), access == Access::Import);
        if access != Access::Import {
            assert_eq!(step(&mut game, "r").unwrap_err(), LOCKED);
            assert!(step(&mut game, "evidence").is_err());
        }
        assert_eq!(state(&game).session.ticket(), accepted);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_revoked_pack_cannot_accept_a_queued_reply_or_leave_the_choice_visible() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("game.pack");
    let family = dir.path().join("family");
    let mut p = gate();
    p.checkpoint.as_mut().unwrap().export_archive = true;
    pack::GamePack::new(p.clone()).write(&path).unwrap();
    let initial = State::start(&p, &checkpoint_room::scene::version(&p).unwrap()).unwrap();
    let mut session = Session::create(&family, "Garden", initial).unwrap();
    session.set_access(Access::Import);
    let mut app = mount(session, &p);
    app.insert_resource(launch::Source::Export {
        receipt: pack::checkpoint_receipt(&path).unwrap(),
        path: path.clone(),
    });
    for cmd in [
        "save", "fork", "g", "save", "switch", "archive", "archive", "import",
    ] {
        step(&mut app, cmd).unwrap();
    }
    let game = state(&app);
    assert_eq!(choices(game)["r"], "Report a frost");
    let mut game = app.world_mut().resource_mut::<Game<State>>();
    let reply = game.bindings["r"].clone();
    game.command = game.bound("r", reply).unwrap();
    assert!(game.command.is_some());
    let text = app.world_mut().spawn(Text2d::new("Report a frost")).id();
    let camera = app.world_mut().spawn(Camera::default()).id();
    let before = std::fs::read(family.join("heads")).unwrap();
    p.checkpoint.as_mut().unwrap().export_archive = false;
    pack::GamePack::new(p).write(&path).unwrap();
    app.update();
    let game = state(&app);
    assert!(game.revoked && game.command.is_none());
    assert!(game.session.observation().is_none() && choices(game).is_empty());
    assert_eq!(std::fs::read(family.join("heads")).unwrap(), before);
    let world = app.world_mut();
    assert!(!world.get::<Camera>(camera).unwrap().is_active);
    assert!(world.get::<Text2d>(text).unwrap().0.is_empty());
    assert!(world.query::<&Control>().iter(world).all(|v| v.0.is_none()));
    assert!(
        world
            .query_filtered::<&Visibility, With<Layer>>()
            .iter(world)
            .all(|v| *v == Visibility::Hidden)
    );
}

#[test]
fn missing_projection_pending_work_and_stale_placement_refuse_publication() {
    let dir = super::super::tests::scratch();
    let p = gate();
    let initial = State::start(&p, &checkpoint_room::scene::version(&p).unwrap()).unwrap();
    let session = Session::create(&dir.join("test"), "Garden", initial).unwrap();
    let ticket = session.ticket();
    let mut game = mount(session, &p);
    let world = game.world_mut();
    let entity = world
        .query_filtered::<Entity, With<ActorId>>()
        .single(world)
        .unwrap();
    world
        .resource_mut::<PendingEffects>()
        .0
        .push(blockloom_core::vm::Effect::Move {
            actor: p.actors[0].id.clone(),
            steps: 8.,
        });
    assert!(step(&mut game, "save").unwrap_err().contains("not settled"));
    let world = game.world_mut();
    world.resource_mut::<PendingEffects>().0.clear();
    world
        .entity_mut(entity)
        .get_mut::<Transform>()
        .unwrap()
        .translation
        .x += 2.;
    assert!(step(&mut game, "g").unwrap_err().contains("not settled"));
    game.world_mut().despawn(entity);
    assert!(step(&mut game, "save").unwrap_err().contains("not settled"));
    assert_eq!(state(&game).session.ticket(), ticket);
    drop(game);
    std::fs::remove_dir_all(dir).unwrap();
}

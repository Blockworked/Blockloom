//! The LAN seat can ask the sample to open a valve. Only the host owns the field.
use super::super::{RemoteServer, decode_hash, target_for, tests::open_host_with};
use super::{deliver, sample};
use crate::{
    engine::Engine,
    living::{Living, lock, watch::LivingReport},
    server::{Following, roster::LiveColor},
};
use bevy::prelude::*;
use blockloom_core::{
    blocks::{Instruction, InstructionKind as K, Strand},
    input::ActionSense,
    living::state::Outcome,
    matter::{Field, Stepper},
    multiplayer::players,
    physics::sample::build,
    project::Project,
    scene::Mode,
    sense::{self, Sensors},
};
use blockloom_net::game::{Invite, LanClient};
use blockloom_protocol::EditorMessage;
use std::time::{Duration, Instant};

fn yard() -> Project {
    blockloom_core::init();
    let mut game = build("sluice-yard", "LAN lift", Mode::ThreeD).unwrap();
    game.multiplayer.enabled = true;
    game.multiplayer.announce = false;
    game.settings.input.add_player_actions();
    players::add_actions(&mut game).unwrap();
    let keeper = game
        .actors
        .iter_mut()
        .find(|a| a.name == "Sluice controls")
        .unwrap();
    // The second player's action hats reuse the sample's own toggle blocks.
    for (button, messages) in [
        ("Jump P2", &["valve", "dig", "heat"][..]),
        ("Move P2", &["return"][..]),
    ] {
        let mut blocks = vec![Instruction::new(K::WhenActionPressed {
            action: button.into(),
        })];
        blocks.extend(
            messages
                .iter()
                .map(|&s| Instruction::new(K::Broadcast { name: s.into() })),
        );
        keeper.push_strand(Strand::with_instructions(0, 0, blocks));
    }
    game
}

fn observe(host: &App, field: &mut Field, plan: &mut Stepper) -> u64 {
    let living = host.world().resource::<Living>();
    let world = lock(living.world().expect("authority has an open world"));
    world.audit().unwrap();
    let commands = world.state().commands;
    assert!(matches!(commands, 0 | 6 | 10), "{commands} commands");
    let receipts = world.state().senders.get("game").map(|s| &s.receipts);
    assert_eq!(receipts.map_or(0, |r| r.len()), commands as usize);
    let accepted = |n: u64| match receipts.unwrap()[&n].outcome {
        Outcome::Done { tick } => tick as u64,
        ref outcome => panic!("missing material command {n}: {outcome:?}"),
    };
    for n in 1..=commands {
        assert_eq!(accepted(n), accepted(if n <= 6 { 1 } else { 7 }));
    }
    // Compare the complete path, anchored to the actual command receipts.
    while field.tick < world.tick() as u64 {
        let open = commands > 0 && field.tick >= accepted(1);
        let returning = commands == 10 && field.tick >= accepted(7);
        plan.step(field, |_, key| {
            i64::from(if key == "return" {
                returning
            } else {
                open && !returning
            })
        })
        .unwrap();
    }
    assert_eq!(world.materials(), Some(&*field));
    if commands > 0 && field.tick == accepted(1) + 1 {
        // The new water cannot leave the second vessel on the same tick.
        let [left, right, bank] = field.inventories() else {
            unreachable!()
        };
        assert_eq!(
            (left.water, right.water, bank.water, bank.heat),
            (9880, 120, 0, 50)
        );
    }
    commands
}

fn height(app: &App, id: &str) -> f32 {
    let w = app.world();
    w.get::<Transform>(w.non_send::<Engine>().entities[id])
        .unwrap()
        .translation
        .y
}

fn tint(app: &App, id: &str) -> Option<LiveColor> {
    let w = app.world();
    w.get::<LiveColor>(w.non_send::<Engine>().entities[id])
        .copied()
}

fn support_roots(app: &mut App) -> Vec<Entity> {
    let mut query = app
        .world_mut()
        .query_filtered::<&ChildOf, With<crate::terrain::TerrainCollider>>();
    query.iter(app.world()).map(ChildOf::parent).collect()
}

#[test]
fn guest_retries_and_rejoin_only_move_the_authoritative_material_once() {
    let project = yard();
    let id = |name: &str| {
        project
            .actors
            .iter()
            .find(|a| a.name == name)
            .unwrap()
            .id
            .clone()
    };
    let lift = id("Lift");
    let clay = id("Clay");
    let parcel = id("Parcel");
    let plot = id("Survey plot");
    let weight = id("Survey weight");
    let spec = project.living.materials.as_ref().unwrap();
    let mut field = Field::new(spec).unwrap();
    let mut plan = Stepper::new(spec).unwrap();
    let (mut host, editor, target) = open_host_with(&project, Default::default());
    {
        target_for(&project, target.invite.clone(), Some(&target.trusted)).unwrap();
        let mut mismatch = project.clone();
        mismatch.living.materials.as_mut().unwrap().links[1].rate += 1;
        assert!(target_for(&mismatch, target.invite.clone(), Some(&target.trusted)).is_err());
    }
    let mut guest = LanClient::connect(
        Invite::decode(&target.invite).unwrap(),
        decode_hash(&target.trusted).unwrap(),
        Default::default(),
    )
    .unwrap();
    let end = Instant::now() + Duration::from_secs(30);
    while !guest.state().is_some_and(|s| s.seats.contains_key(&1)) {
        host.update();
        guest.poll().unwrap();
        std::thread::sleep(Duration::from_millis(1));
        assert!(Instant::now() < end, "guest not admitted");
    }
    let dry_y = height(&host, &clay);
    let low_y = height(&host, &lift);
    assert!(height(&host, &parcel) < 1.);
    host.update();
    deliver(&mut host, &mut guest, &[(1, false, false)]);
    host.update();
    assert_eq!(observe(&host, &mut field, &mut plan), 0);
    deliver(
        &mut host,
        &mut guest,
        &[(2, true, false), (3, false, false)],
    );
    for _ in 0..6 {
        host.update();
        observe(&host, &mut field, &mut plan);
    }
    assert_eq!(observe(&host, &mut field, &mut plan), 6);
    assert!(field.inventories()[1].water > 0);

    // Old copies and conflicting controls for consumed inputs must not pump.
    deliver(
        &mut host,
        &mut guest,
        &[
            (2, true, false),
            (1, false, true),
            (3, false, true),
            (4, false, false),
        ],
    );
    for frame in 0..300 {
        host.update();
        if frame % 10 == 0 {
            guest.poll().unwrap();
            drop(guest.take_effects());
        }
        assert_eq!(observe(&host, &mut field, &mut plan), 6);
    }
    // A held control after a lost window needs a release before it can fire.
    deliver(&mut host, &mut guest, &[(135, false, true)]);
    for _ in 0..4 {
        host.update();
        assert_eq!(observe(&host, &mut field, &mut plan), 6);
    }
    deliver(&mut host, &mut guest, &[(136, false, false)]);
    host.update();
    assert_eq!(observe(&host, &mut field, &mut plan), 6);
    assert_eq!(field.read(spec, "bank", "failed"), Some(1));
    assert_eq!(field.read(spec, "bank", "open"), Some(0));
    assert_eq!(field.read(spec, "bank", "hot"), Some(1));
    let wet = tint(&host, &clay).expect("a wet bank has a live tint");
    assert!(height(&host, &clay) < dry_y - 0.3);
    assert!(height(&host, &lift) > low_y + 1.);
    assert!(height(&host, &parcel) > 1.8);
    assert_eq!(
        support_roots(&mut host),
        [host.world().non_send::<Engine>().entities[&plot]]
    );
    assert!((height(&host, &weight) - 0.29).abs() < 0.04);
    let snapshot = guest.state().unwrap();
    assert_eq!(snapshot.seats[&1].input_tick, 135);
    assert!(snapshot.regions.is_empty());
    for actor in [&lift, &clay] {
        assert!((snapshot.actors[actor].pose[1] - height(&host, actor)).abs() < 0.001);
    }
    eprintln!(
        "LAN input 135, six receipts, field tick {}, water {:?}, parcel y {:.3}",
        field.tick,
        field
            .inventories()
            .iter()
            .map(|s| s.water)
            .collect::<Vec<_>>(),
        height(&host, &parcel)
    );

    let peer = crate::lan::status(host.world().non_send::<Engine>()).guests[0];
    editor.send(EditorMessage::KickGuest { id: peer }).unwrap();
    while !crate::lan::status(host.world().non_send::<Engine>())
        .guests
        .is_empty()
    {
        host.update();
        assert_eq!(observe(&host, &mut field, &mut plan), 6);
        assert!(Instant::now() < end, "seat was never revoked");
    }
    // The old client hasn't heard of the kick yet. Its next input is obsolete.
    guest.send_input(137, sample(false, true)).unwrap();
    while guest.poll().is_ok() {
        host.update();
        assert_eq!(observe(&host, &mut field, &mut plan), 6);
        assert!(Instant::now() < end, "old client still connected");
        std::thread::sleep(Duration::from_millis(1));
    }
    drop(guest);

    // Rejoin as a normal playable client with the seat's sequence back at one.
    let remote = RemoteServer::connect(&target).unwrap();
    let (_sender, incoming) = std::sync::mpsc::channel();
    let mut engine = Engine::new(incoming, Mode::ThreeD);
    engine.project = project.clone();
    let mut client = crate::simulation::headless(engine, Mode::ThreeD, true);
    crate::server::follow(&mut client, remote);
    let mut joined = false;
    let mut complete = false;
    for _ in 0..700 {
        let mut input = Sensors::default();
        if joined {
            input.actions.insert(
                "Move".into(),
                ActionSense {
                    held: true,
                    value: 1.,
                    vector: [1., 0.],
                    ..Default::default()
                },
            );
        }
        sense::publish(input);
        client.update();
        sense::publish(Sensors::default());
        host.update();
        std::thread::sleep(Duration::from_millis(2));
        let w = client.world();
        assert!(!w.non_send::<Engine>().authority);
        assert!(w.resource::<Living>().world().is_none());
        assert!(w.resource::<LivingReport>().report.is_none());
        let following = w.resource::<Following>();
        let commands = observe(&host, &mut field, &mut plan);
        if !joined {
            assert_eq!(commands, 6);
            joined = following.seat() == 1
                && following.poses.get(&lift).is_some()
                && tint(&client, &clay) == Some(wet)
                && height(&client, &parcel) > 1.8
                && (height(&client, &lift) - height(&host, &lift)).abs() < 0.001
                && (height(&client, &clay) - height(&host, &clay)).abs() < 0.001;
        } else {
            assert!(matches!(commands, 6 | 10));
            if field.inventories()[0].water == 10000
                && (height(&host, &clay) - dry_y).abs() < 0.001
                && (height(&host, &lift) - low_y).abs() < 0.001
                && tint(&host, &clay).is_some_and(|dry| dry != wet)
                && tint(&client, &clay) == tint(&host, &clay)
                && height(&host, &parcel) < 1.
                && height(&client, &parcel) < 1.
                && (height(&client, &lift) - height(&host, &lift)).abs() < 0.001
                && (height(&client, &clay) - height(&host, &clay)).abs() < 0.001
            {
                complete = true;
                break;
            }
        }
    }
    assert!(
        joined && complete,
        "rejoin={joined}, pump complete={complete}"
    );
    assert_eq!(observe(&host, &mut field, &mut plan), 10);
    assert!(support_roots(&mut client).is_empty());
    assert!((height(&client, &weight) - height(&host, &weight)).abs() < 0.001);
    // Both gates open together, failed clay seals the cut, then the pump starts.
    assert_eq!(field.topology, 3);
    eprintln!(
        "Rejoined seat 1, ten receipts, field tick {}, left {}, parcel y {:.3}",
        field.tick,
        field.inventories()[0].water,
        height(&client, &parcel)
    );
}

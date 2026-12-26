//! A native host and two playable guest worlds, each with a local copy of VOXEL.
use super::*;
use crate::lan::remote::{JoinTarget, RemoteServer};
use crate::plugin_meshes::{PluginBody, PluginMemberTag};
use bevy_rapier3d::prelude as rp;
use blockloom_core::physics::controller::ControllerState;
use blockloom_plugin_host::world::{Effect, Outcome};
use std::time::{Duration, Instant};

struct Guest {
    app: App,
    motors: ControllerState,
    _editor: std::sync::mpsc::Sender<blockloom_protocol::EditorMessage>,
}

impl Guest {
    fn join(host: &App) -> Self {
        let source = host.world().non_send::<Engine>();
        let target = JoinTarget {
            invite: crate::lan::status(source).invite.unwrap(),
            trusted: crate::lan::own_build(source),
        };
        let remote = RemoteServer::connect(&target).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.project = source.project.clone();
        engine.plugins.loadout = source.plugins.loadout.clone();
        engine.authority = false;
        let mut motors = ControllerState::default();
        let mut app = motors.scope(|| crate::simulation::headless(engine, Mode::ThreeD, true));
        crate::server::follow(&mut app, remote);
        app.init_resource::<Assets<StandardMaterial>>()
            .add_systems(
                Update,
                crate::world::pump_editor.before(crate::world::RebuildSet),
            )
            .add_systems(Update, crate::plugin_meshes::sync)
            .add_systems(
                Last,
                crate::plugins::stage(crate::plugins::Stage::Presentation),
            );
        Self {
            app,
            motors,
            _editor: tx,
        }
    }

    fn update(&mut self) {
        self.motors.scope(|| self.app.update());
        assert!(
            !self.app.world().non_send::<Engine>().authority,
            "dropped the host"
        );
    }

    fn ready(&self) -> bool {
        self.app.world().non_send::<Engine>().plugins.replica
    }

    fn member(&mut self, name: &str) -> Option<(Entity, u64, Vec3)> {
        let key = PluginBody::new(ID, name);
        let world = self.app.world_mut();
        let mut q = world.query::<(
            Entity,
            &PluginBody,
            &PluginMemberTag,
            &Transform,
            &rp::RigidBody,
        )>();
        let mut matches = q.iter(world).filter(|(_, body, ..)| **body == key);
        let (e, _, tag, t, b) = matches.next()?;
        assert_eq!(*b, rp::RigidBody::KinematicPositionBased);
        assert!(matches.next().is_none(), "duplicate member {name}");
        Some((e, tag.shape_revision, t.translation))
    }
}

fn wait_for(host: &mut App, clients: &mut [Guest], mut ready: impl FnMut(&mut [Guest]) -> bool) {
    let end = Instant::now() + Duration::from_secs(12);
    loop {
        host.update();
        for g in clients.iter_mut() {
            g.update();
        }
        if ready(clients) {
            return;
        }
        assert!(Instant::now() < end, "guest never caught up");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn edit(host: &mut App, op: &str, value: Value) {
    for outcome in act_for_test_scoped(host, ID, op, value) {
        assert!(
            !matches!(
                outcome,
                Outcome::Error { .. }
                    | Outcome::Effect {
                        effect: Effect::Error { .. },
                        ..
                    }
            ),
            "{op}: {outcome:?}"
        );
    }
}

fn open(host: &mut App) {
    {
        let mut e = host.world_mut().non_send_mut::<Engine>();
        e.project.multiplayer.enabled = true;
        e.project.multiplayer.max_guests = 2;
        crate::lan::begin(&mut e);
        crate::lan::open(&mut e, "127.0.0.1:0", 2);
    }
    host.update();
    let status = crate::lan::status(host.world().non_send::<Engine>());
    assert!(status.open, "{:?}", status.error);
}

#[test]
fn playable_guests_join_mid_trip_see_signed_edits_and_rejoin_after_docking() {
    let (mut host, _, _) = play(
        [-0.5, 1.98, 6.5],
        json!({
            "preset":"empty","min_cell":[-32,0,0],"size":[64,32,32],"stream_radius":2,
            "streamed":true,"solid":true,"pages_per_tick":8,"lighting":false,"ticks":false,
            "blocks":[include_str!("../../../../plugins/voxel/samples/signed-dock/assets/blocks/corner.blockdef"),
                include_str!("../../../../plugins/voxel/samples/signed-dock/assets/blocks/wedge.blockdef")],
            "edits":["fill -4 0 0 4 0 9 stone","set -1 1 2 corner[facing=south]","set 0 1 2 roof[facing=south]"]
        }),
        60.,
    );
    open(&mut host);
    let mut guests = vec![Guest::join(&host)];
    let corner = json!({"x":-1,"y":1,"z":2});
    let original = query(&host, "get", corner.clone());
    wait_for(&mut host, &mut guests, |g| {
        g[0].ready() && query(&g[0].app, "get", corner.clone()) == original
    });
    let first = crate::lan::status(host.world().non_send::<Engine>()).guests[0];
    edit(
        &mut host,
        "assemble",
        json!({"x1":-1,"y1":1,"z1":2,"x2":0,"y2":1,"z2":2,"label":"workshop"}),
    );
    wait_for(&mut host, &mut guests, |g| {
        g[0].member("assembly/1").is_some()
    });
    let (entity, rev, home) = guests[0].member("assembly/1").unwrap();
    assert_eq!(query(&guests[0].app, "get", corner.clone())["material"], 0);
    edit(
        &mut host,
        "assembly_trip",
        json!({"id":1,"dx":0,"dy":0,"dz":2,"turn":36,"seconds":2,"return_home":true}),
    );
    wait_for(&mut host, &mut guests, |g| {
        g[0].member("assembly/1").unwrap().2.z > home.z + 0.2
    });
    guests.push(Guest::join(&host));
    wait_for(&mut host, &mut guests, |g| {
        g[1].member("assembly/1")
            .is_some_and(|(_, _, at)| at.z > home.z + 0.2)
    });
    let (same, new_rev, _) = guests[0].member("assembly/1").unwrap();
    assert_eq!((same, new_rev), (entity, rev));
    let cell = json!({"x":-1,"y":2,"z":3});
    edit(
        &mut host,
        "set",
        json!({"x":-1,"y":2,"z":3,"material":"glow"}),
    );
    let expected = query(&host, "get", cell.clone());
    wait_for(&mut host, &mut guests, |gs| {
        gs.iter()
            .all(|g| query(&g.app, "get", cell.clone()) == expected)
    });
    for g in &mut guests {
        let attempt = crate::plugins::act_for_test(
            &mut g.app.world_mut().non_send_mut::<Engine>(),
            ID,
            "set",
            json!({"x":-1,"y":2,"z":3,"material":"air"}),
        );
        assert!(attempt.iter().any(|o| matches!(o, Outcome::Error { .. })));
        assert_eq!(query(&g.app, "get", cell.clone()), expected);
    }
    wait_for(&mut host, &mut guests, |gs| {
        gs.iter_mut()
            .all(|g| g.member("assembly/1").unwrap().2 == home)
    });
    assert_eq!(query(&host, "get", cell), expected);
    edit(&mut host, "dock", json!({"id":1}));
    let after = query(&host, "get", corner.clone());
    assert_eq!(after["material"], original["material"]);
    wait_for(&mut host, &mut guests, |gs| {
        gs.iter_mut().all(|g| {
            g.member("assembly/1").is_none() && query(&g.app, "get", corner.clone()) == after
        })
    });
    crate::lan::kick(&mut host.world_mut().non_send_mut::<Engine>(), first);
    guests.remove(0);
    guests.push(Guest::join(&host));
    wait_for(&mut host, &mut guests, |gs| {
        gs[1].ready() && query(&gs[1].app, "get", corner.clone()) == after
    });
    let saved = query(&host, "world.save", json!({}));
    for g in &guests {
        let local = query(&g.app, "world.save", json!({}));
        for field in ["grid", "assemblies", "next_ids"] {
            assert_eq!(saved["state"][field], local["state"][field], "{field}");
        }
    }
    crate::lan::close(&mut host.world_mut().non_send_mut::<Engine>());
    // Even a guest launched directly into a session must regain its own world.
    let g = &mut guests[0];
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        g.motors.scope(|| g.app.update());
        let local = g.app.world().non_send::<Engine>();
        if local.authority && !local.plugins.replica && local.plugins.active() && local.running {
            break;
        }
        assert!(Instant::now() < deadline, "no local world after disconnect");
        std::thread::sleep(Duration::from_millis(2));
    }
    let own = query(&g.app, "get", json!({"x":-1,"y":2,"z":3}));
    assert_eq!(own["material"], 0);
    assert_eq!(query(&g.app, "get", corner), original);
}

#[test]
fn two_playable_seats_contend_for_one_cell_through_host_blocks() {
    use blockloom_core::blocks::{Instruction, InstructionKind as K, Strand};
    use blockloom_core::input::{ActionSense, InputAction};
    use blockloom_core::sense::{Sensors, publish};
    use blockloom_core::value::Value as Slot;
    blockloom_core::value::register_blockloom_operators();
    let mut project = Project::starter("Shared slot", Mode::ThreeD);
    project.active_scene_mut().actors.clear();
    project.set_plugin_resource(PluginRecord::new(ID,"world",1,json!({
        "preset":"empty","min_cell":[-32,0,0],"size":[64,8,16],
        "solid":true,"ticks":false,"lighting":false,
        "blocks":[include_str!("../../../../plugins/voxel/samples/signed-dock/assets/blocks/corner.blockdef"),
            include_str!("../../../../plugins/voxel/samples/signed-dock/assets/blocks/wedge.blockdef")]
    })));
    let mut actor = Actor::new(
        "Host",
        Visual::Capsule {
            radius: 0.35,
            height: 1.8,
            color: "#ffffff".into(),
        },
    );
    let input = &mut project.settings.input;
    input.actions = vec![InputAction::new("Interact", vec![])];
    for (seat, shape, side) in [(1, "corner[facing=west]", -1), (2, "roof[facing=east]", 1)] {
        let copy = input.player_copy("Interact", seat).unwrap();
        let action = copy.name.clone();
        input.actions.push(copy);
        let ops = json!([
            {"op":"place","cell":[0,1,1],"material":shape},
            {"op":"place","cell":[side,1,1],"material":"glow"}
        ]);
        actor
            .graph
            .strands
            .push(std::sync::Arc::new(Strand::with_instructions(
                0,
                0,
                vec![
                    Instruction::new(K::WhenActionPressed { action }),
                    Instruction::new(K::PluginBlock {
                        plugin: ID.into(),
                        block: "voxel_stroke".into(),
                        args: vec![Slot::text(&ops.to_string())],
                    }),
                ],
            )));
    }
    project.add_actor(actor);
    let mut host = linked_world(project);
    host.update();
    open(&mut host);
    let mut guests = [Guest::join(&host), Guest::join(&host)];
    wait_for(&mut host, &mut guests, |gs| gs.iter().all(Guest::ready));
    let row = |app: &App| {
        [-1, 0, 1].map(|x| {
            query(app, "get", json!({"x":x,"y":1,"z":1}))["material"]
                .as_u64()
                .unwrap()
        })
    };
    assert_eq!(row(&host), [0, 0, 0]);
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        for g in &mut guests {
            let mut pad = Sensors::default();
            pad.actions.insert(
                "Interact".into(),
                ActionSense {
                    held: true,
                    value: 1.,
                    ..Default::default()
                },
            );
            publish(pad);
            g.update();
        }
        publish(Sensors::default());
        host.update();
        let receipt = query(&host, "last_edit", json!({}));
        if receipt["receipt"]["status"] == "occupied" {
            assert_eq!(receipt["receipt"]["undo"], 1);
            assert_eq!(receipt["receipt"]["changed"], 0);
            break;
        }
        assert!(
            Instant::now() < end,
            "missing conflict: {receipt} {:?}",
            row(&host)
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let result = row(&host);
    assert!(matches!(result, [7, 41, 0] | [0, 47, 7]), "{result:?}");
    wait_for(&mut host, &mut guests, |gs| {
        gs.iter().all(|g| row(&g.app) == result)
    });
    edit(&mut host, "edit_history", json!({"direction":"undo"}));
    assert_eq!(row(&host), [0, 0, 0]);
    wait_for(&mut host, &mut guests, |gs| {
        gs.iter().all(|g| row(&g.app) == [0, 0, 0])
    });
    crate::lan::close(&mut host.world_mut().non_send_mut::<Engine>());
}

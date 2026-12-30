//! A native host and two playable guest worlds, each with a local copy of VOXEL.
use super::*;
use crate::lan::remote::{JoinTarget, RemoteServer};
use crate::plugin_meshes::{PluginBody, PluginMemberTag};
use bevy_rapier3d::prelude as rp;
use blockloom_core::physics::controller::ControllerState;
use blockloom_plugin_host::world::{Effect, Outcome};
use std::time::{Duration, Instant};

mod controller;

pub(super) struct Guest {
    pub(super) app: App,
    motors: ControllerState,
    _editor: std::sync::mpsc::Sender<blockloom_protocol::EditorMessage>,
}

impl Guest {
    fn join(host: &App) -> Self {
        Self::connection(host)()
    }

    pub(super) fn connection(host: &App) -> impl FnOnce() -> Self + Send + 'static {
        let source = host.world().non_send::<Engine>();
        let target = JoinTarget {
            invite: crate::lan::status(source).invite.unwrap(),
            trusted: crate::lan::own_build(source),
        };
        let project = source.project.clone();
        let directory = source.project_dir.clone();
        let loadout = source.plugins.loadout.clone();
        move || Self::connect(target, project, directory, loadout)
    }

    fn connect(
        target: JoinTarget,
        project: Project,
        directory: Option<std::path::PathBuf>,
        loadout: blockloom_plugin_api::loadout::Loadout,
    ) -> Self {
        let remote = RemoteServer::connect(&target).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.project = project;
        engine.project_dir = directory;
        engine.plugins.loadout = loadout;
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

    pub(super) fn update(&mut self) {
        self.motors.scope(|| self.app.update());
        assert!(
            !self.app.world().non_send::<Engine>().authority,
            "dropped the host"
        );
    }

    pub(super) fn ready(&self) -> bool {
        self.app.world().non_send::<Engine>().plugins.replica
    }

    pub(super) fn member(&mut self, name: &str) -> Option<(Entity, u64, Vec3)> {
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

pub(super) fn open(host: &mut App) {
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
    contend(false);
}

#[test]
fn dedicated_server_resolves_two_guests_and_replicates_the_undo() {
    contend(true);
}

fn contend(dedicated: bool) {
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
                        args: vec![Slot::text(ops.to_string())],
                    }),
                ],
            )));
    }
    project.add_actor(actor);
    let mut host = if dedicated {
        dedicated_host(project)
    } else {
        linked_world(project)
    };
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

fn dedicated_host(project: Project) -> App {
    dedicated_with(project, linked_voxel())
}

fn dedicated_with(mut project: Project, module: LoadoutPlugin) -> App {
    use blockloom_protocol::EditorMessage;
    let (tx, rx) = std::sync::mpsc::channel();
    let mut engine = Engine::new(rx, Mode::ThreeD);
    let mut loadout = blockloom_plugin_api::loadout::Loadout::default();
    loadout.plugins.push(module);
    project.multiplayer.enabled = true;
    project.multiplayer.max_guests = 2;
    tx.send(EditorMessage::Load {
        project: Box::new(project),
        dir: None,
    })
    .unwrap();
    tx.send(EditorMessage::Plugins { loadout }).unwrap();
    tx.send(EditorMessage::Start).unwrap();
    engine.link = Some(tx);
    crate::lan::plugin_server::host(engine, Mode::ThreeD, 60.)
}

#[test]
fn dedicated_loads_the_queued_engine_module_without_building_its_view() {
    const LINK: &str = "com.example.queued";
    struct Queued;
    impl crate::module::BlockloomModule for Queued {
        fn name(&self) -> &'static str {
            LINK
        }
        fn build(&self, _: &mut App) {}
        fn link(&self) {
            crate::api::link_plugin(LINK, blockloom_voxel::blockloom_plugin_entry_v1);
        }
    }
    crate::api::add_engine_module(Queued);
    let mut module = linked_voxel();
    let CodeRuntime::Linked(runtime) = &mut module.runtime else {
        unreachable!()
    };
    runtime.plugin = LINK.into();
    let mut app = dedicated_with(Project::starter("Queued", Mode::ThreeD), module);
    app.update();
    let e = app.world().non_send::<Engine>();
    assert_eq!(e.plugins.start_error, None);
    assert!(e.plugins.world.is_some());
    assert!(
        !app.world()
            .resource::<crate::module::Modules>()
            .0
            .contains(&LINK)
    );
}

#[test]
fn dedicated_host_rejects_an_unavailable_plugin_before_listening() {
    let mut missing = linked_voxel();
    missing.id = "com.example.missing".into();
    let CodeRuntime::Linked(code) = &mut missing.runtime else {
        unreachable!()
    };
    code.plugin = missing.id.clone();
    let mut app = dedicated_with(Project::starter("Unavailable", Mode::ThreeD), missing);
    app.update();
    let e = app.world().non_send::<Engine>();
    let why = e.plugins.start_error.as_deref().unwrap();
    assert!(
        why.contains("com.example.missing")
            && why.contains("could not load")
            && why.contains("server-capable"),
        "{why}"
    );
    assert!(!crate::lan::status(e).open);
    assert!(e.plugins.world.is_none());
}

#[test]
fn dedicated_streams_collision_and_keeps_gpu_and_display_receipts_separate() {
    let mut project = Project::starter("Host stream", Mode::ThreeD);
    project.active_scene_mut().actors.clear();
    let mut actor = Actor::new(
        "Walker",
        Visual::Capsule {
            radius: 0.35,
            height: 1.8,
            color: "#ffffff".into(),
        },
    );
    actor.components.placement_mut().position = [-0.5, 2., 2.5];
    actor.components.insert(ActorComponent::Plugin {
        record: PluginRecord::new(ID, "viewer", 1, json!({})),
    });
    let id = project.add_actor(actor);
    let library = project.physics.materials.clone();
    project
        .active_scene_mut()
        .set_character_controller(
            &id,
            CharacterControllerSpec {
                radius: 0.35,
                height: 1.8,
                ..Default::default()
            },
            &library,
        )
        .unwrap();
    let mut settings = json!({
        "preset":"empty","min_cell":[-64,0,-64],"size":[128,32,128],"streamed":true,
        "stream_radius":1,"vertical_radius":0,"pages_per_tick":1,"solid":true,
        "lighting":false,"ticks":false,"distant_chunks":6,"visual_lod":true,
        "blocks":[include_str!("../../../../plugins/voxel/samples/signed-dock/assets/blocks/corner.blockdef")],
        "edits":["fill -4 0 -4 4 0 8 stone", "set -1 1 1 corner[facing=south]"]
    });
    project.set_plugin_resource(PluginRecord::new(ID, "world", 1, settings.clone()));
    let mut app = dedicated_host(project.clone());
    for _ in 0..60 {
        app.update();
    }
    let e = app.world().non_send::<Engine>();
    assert!(
        e.plugins.start_error.is_none(),
        "{:?}",
        e.plugins.start_error
    );
    assert!(e.plugins.gpu.is_empty());
    let cast = json!({"x":-0.1,"y":3.5,"z":1.5,"dx":0,"dy":-1,"dz":0,"reach":5,"collision":true});
    let pick = query(&app, "surface_pick", cast.clone());
    assert_eq!(pick["hit"], true, "{pick}");
    assert_eq!(pick["cell"], json!([-1, 1, 1]), "{pick}");
    assert_eq!(pick["collision_ready"], true, "{pick}");
    let mut display = cast.clone();
    display["display"] = json!(true);
    assert_eq!(query(&app, "surface_pick", display)["status"], "not_ready");
    let version = pick["version"].clone();
    edit(
        &mut app,
        "surface_edit",
        json!({"pick":pick["value"],"action":"remove"}),
    );
    let receipt = query(&app, "last_edit", json!({}));
    assert_eq!(receipt["receipt"]["status"], "accepted", "{receipt}");
    let pending = query(&app, "surface_pick", cast.clone());
    assert_eq!(pending["status"], "not_ready", "{pending} after {receipt}");
    assert_eq!(pending["collision"]["queued"], true, "{pending}");
    for _ in 0..12 {
        app.update();
    }
    let next = query(&app, "surface_pick", cast);
    assert_eq!(next["hit"], true, "{next}");
    assert_ne!(next["version"], version);
    assert_eq!(next["cell"], json!([-1, 0, 1]));
    drop(app);
    settings["gpu_meshing"] = json!(true);
    project.set_plugin_resource(PluginRecord::new(ID, "world", 1, settings));
    let mut rejected = dedicated_host(project);
    rejected.update();
    let e = rejected.world().non_send::<Engine>();
    assert!(
        e.plugins
            .start_error
            .as_deref()
            .is_some_and(|s| s.contains("GPU meshing")),
        "{:?}",
        e.plugins.start_error
    );
    assert!(!crate::lan::status(e).open);
}

#[test]
fn dedicated_seat_reuse_retires_the_pilot_and_stops_the_hinge() {
    let mut project = Project::starter("Crew", Mode::ThreeD);
    project.active_scene_mut().actors.clear();
    project.set_plugin_resource(PluginRecord::new(ID, "world", 1, json!({
        "preset":"empty", "min_cell":[-32,0,-32], "size":[64,16,64],
        "solid":true, "ticks":false, "lighting":false,
        "edits":["fill -6 0 -6 6 0 6 stone","fill -4 2 -4 -1 2 -1 stone","fill 0 2 -4 3 2 -1 wood"]
    })));
    let mut actor = Actor::new(
        "Crew",
        Visual::Capsule {
            radius: 0.35,
            height: 1.8,
            color: "#ffffff".into(),
        },
    );
    actor.components.placement_mut().position = [1.5, 2.08, 2.5];
    let id = project.add_actor(actor);
    let library = project.physics.materials.clone();
    let scene = project.active_scene_mut();
    scene
        .set_character_controller(
            &id,
            CharacterControllerSpec {
                radius: 0.35,
                height: 1.8,
                ..Default::default()
            },
            &library,
        )
        .unwrap();
    let mut motor = CharacterMotorSpec::for_mode(Mode::ThreeD);
    motor.owner = MotorOwner::Player;
    motor.player = 1;
    scene.set_character_motor(&id, motor, &library).unwrap();
    let mut host = dedicated_host(project);
    host.update();
    let err = &host.world().non_send::<Engine>().plugins.start_error;
    assert!(err.is_none(), "{err:?}");
    open(&mut host);
    for _ in 0..6 {
        host.update();
    }
    for (x, label) in [(-4, "base"), (0, "deck")] {
        edit(
            &mut host,
            "assemble",
            json!({"x1":x,"y1":2,"z1":-4,"x2":x+3,"y2":2,"z2":-1,"label":label}),
        );
    }
    edit(
        &mut host,
        "assembly_authority",
        json!({"id":2,"authority":"dynamic"}),
    );
    for (member, x, px) in [(1, 3, 4.), (2, 0, 0.)] {
        edit(
            &mut host,
            "assembly_socket",
            json!({"id":member,"name":"pin","x":x,"y":0,"z":2,"px":px,"py":0.5,"pz":2.5,"ax":0.0,"ay":0.0,"az":1.0}),
        );
    }
    edit(
        &mut host,
        "assembly_join",
        json!({"a":2,"socket_a":"pin","b":1,"socket_b":"pin","name":"lift","kind":"hinge","min":0,"max":45}),
    );
    edit(
        &mut host,
        "assembly_joint_motor",
        json!({"id":1,"mode":"velocity","target":0,"max_force":2000000,"damping":1000000}),
    );
    edit(
        &mut host,
        "assembly_seat",
        json!({"id":2,"name":"driver","x":1,"y":0,"z":3,"joint":1,"speed":36,"px":0.5,"py":2.0,"pz":0.5,"ex":0.0,"ey":0.1,"ez":2.5}),
    );
    for _ in 0..6 {
        host.update();
    }
    let mount = json!({"id":2,"seat":"driver","actor":id});
    let seated = |host: &App| query(host, "pilot_status", json!({}));
    let denied = |host: &mut App, op: &str, args: Value| {
        let outcomes = act_for_test_scoped(host, ID, op, args);
        assert!(
            outcomes.iter().any(|o| matches!(
                o,
                Outcome::Error { .. }
                    | Outcome::Effect {
                        effect: Effect::Error { .. },
                        ..
                    }
            )),
            "unexpected {op} success: {outcomes:?}"
        );
    };
    denied(&mut host, "assembly_mount", mount.clone());
    let mut guests = vec![Guest::join(&host)];
    wait_for(&mut host, &mut guests, |gs| gs[0].ready());
    let first = crate::lan::status(host.world().non_send::<Engine>()).guests[0];
    guests.push(Guest::join(&host));
    wait_for(&mut host, &mut guests, |gs| gs.iter().all(Guest::ready));
    host.update();
    let epoch = crate::lan::guest_epoch(1).unwrap();
    assert_ne!(epoch, 0);
    edit(&mut host, "assembly_mount", mount.clone());
    host.update();
    host.update();
    let status = seated(&host);
    assert_eq!(status["seated"], true, "{status}");
    let old = status["lease"].as_u64().unwrap();
    let input =
        |lease, seq| json!({"actor":id,"lease":lease,"seq":seq,"mode":"velocity","target":36});
    edit(&mut host, "assembly_pilot_input", input(old, 1));
    host.update();
    let motor = |host: &App| {
        query(host, "assembly_joints", json!({}))["joints"][0]["motor"]["mode"].clone()
    };
    assert_eq!(motor(&host), "velocity");
    // The game's leave handler disables the player before the queued ejection.
    let enabled = |value| {
        blockloom_core::physics::controller::set_property(
            &id,
            blockloom_core::physics::controller::ControllerProperty::Enabled,
            value,
            Mode::ThreeD,
        )
        .unwrap()
    };
    let active = || {
        blockloom_core::physics::controller::spec_of(&id)
            .unwrap()
            .enabled
    };
    enabled(1.);
    assert!(!active());
    enabled(0.);
    crate::lan::kick(&mut host.world_mut().non_send_mut::<Engine>(), first);
    guests.remove(0);
    for _ in 0..4 {
        host.update();
    }
    assert_eq!(crate::lan::guest_epoch(1), Some(0));
    assert!(!active());
    assert_eq!(seated(&host)["seated"], false);
    assert_eq!(motor(&host), "off");
    assert!(
        host.world()
            .resource::<crate::pilot::PluginPilots>()
            .active_actor()
            .is_none()
    );
    denied(&mut host, "assembly_mount", mount.clone());
    guests.push(Guest::join(&host));
    wait_for(&mut host, &mut guests, |gs| gs.iter().all(Guest::ready));
    host.update();
    assert!(crate::lan::guest_epoch(1).unwrap() > epoch);
    enabled(1.);
    assert!(active());
    edit(&mut host, "assembly_mount", mount);
    host.update();
    let new = seated(&host)["lease"].as_u64().unwrap();
    assert_ne!(old, new);
    denied(&mut host, "assembly_pilot_input", input(old, 2));
    denied(
        &mut host,
        "assembly_dismount",
        json!({"actor":id,"lease":old}),
    );
    assert_eq!(motor(&host), "off");
    edit(&mut host, "assembly_pilot_input", input(new, 1));
    assert_eq!(motor(&host), "velocity");
    crate::lan::close(&mut host.world_mut().non_send_mut::<Engine>());
    for _ in 0..4 {
        host.update();
    }
    assert_eq!(motor(&host), "off");
    assert_eq!(seated(&host)["seated"], false);
    assert!(active());
}

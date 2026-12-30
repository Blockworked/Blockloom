//! Fixed input tapes for the four-room garden, independent of the suggested route.

use super::*;
use crate::ui::UiManager;
use blockloom_core::input::{self, ActionSense, LiveInput};
use blockloom_core::layout::{self, Record, Spec};
use blockloom_core::pack::GamePack;
use blockloom_core::physics::controller;
use blockloom_core::project::{Actor, read_project_dir};
use blockloom_core::scene::{BodyKind, Physics, Visual};
use blockloom_core::{nav, sync};
use blockloom_ui::accesskit::Role;
use std::path::{Path, PathBuf};
mod district;
mod navigation;

const ENTRY: Vec2 = Vec2::ZERO;
const NORTH: Vec2 = Vec2::new(0., 320.);
const BELL: Vec2 = Vec2::new(320., 0.);
const WEST: Vec2 = Vec2::new(-320., 0.);

fn garden() -> layout::Candidate {
    bake(&Spec::default())
}

fn bake(spec: &Spec) -> layout::Candidate {
    let mut project = Project::starter("Garden", Mode::TwoD);
    project.actors.clear();
    let dir = std::env::temp_dir().join(format!("loom-layout-{}", sync::new_session()));
    std::fs::create_dir(&dir).unwrap();
    let preview = layout::preview(&project, &dir, spec, None);
    std::fs::remove_dir(dir).expect("preview should not write files");
    preview.unwrap()
}

struct Replay<'a> {
    server: SteppedServer,
    _editor: Sender<EditorMessage>,
    to: Sender<ToServer>,
    from: Receiver<ServerTick>,
    record: &'a Record,
    tick: u64,
    position: Vec2,
    expected_pickup: Vec2,
    pickup_role: &'static str,
    flowers: f64,
    finished: f64,
    gate_contacts: usize,
}

impl<'a> Replay<'a> {
    fn start(project: &Project, record: &'a Record, game: Option<&Path>) -> Self {
        assert_eq!(project.world.mode, Mode::TwoD);
        assert_eq!(project.world.fixed_rate, 60.);
        let (editor, incoming) = channel();
        let (to, inbox) = channel();
        let (outbox, from) = channel();
        let mut server = SteppedServer::new(Mode::TwoD, 60., incoming, inbox, outbox, |_| {});
        editor
            .send(EditorMessage::Load {
                project: Box::new(project.clone()),
                dir: game.map(|dir| dir.to_str().unwrap().to_owned()),
            })
            .unwrap();
        editor.send(EditorMessage::Start).unwrap();
        // The first Update loads the scene. Only FixedPostUpdate emits a tick.
        assert!(server.step());
        assert!(from.try_recv().is_err());
        let engine = server.app.world().non_send::<Engine>();
        let compiled = game.is_some_and(crate::logic::LoadedLogic::is_built);
        assert_eq!(engine.logic.is_some(), compiled, "native logic fallback");
        eprintln!(
            "garden-v1 run={} project={} scene={} spec={} revision={} seed={} native={}-{} engine={} compiled={compiled}",
            sync::new_session(),
            project.id,
            project.active_scene,
            record.spec.id,
            record.spec.revision,
            record.spec.seed,
            std::env::consts::OS,
            std::env::consts::ARCH,
            env!("CARGO_PKG_VERSION")
        );
        Self {
            server,
            _editor: editor,
            to,
            from,
            record,
            tick: 0,
            position: ENTRY,
            expected_pickup: NORTH,
            pickup_role: "pickup/orchard",
            flowers: 0.,
            finished: 0.,
            gate_contacts: 0,
        }
    }

    fn engine(&self) -> &Engine {
        self.server.app.world().non_send::<Engine>()
    }

    // Send real action bindings to the integrated server, never steering the motor directly.
    fn press(&mut self, key: &str, held_ticks: u64) {
        let action = self
            .engine()
            .project
            .settings
            .input
            .find("Move")
            .unwrap()
            .clone();
        assert_eq!(action.player, 0);
        assert!(input::map_enabled(&action.map));
        for step in 0..held_ticks + 10 {
            let mut live = LiveInput::default();
            if step < held_ticks {
                live.keys.insert(key.into());
            }
            let mut command = ClientInput::default();
            let held = live.action_held(&action);
            assert_eq!(held, step < held_ticks, "unbound {key}");
            let pressed = held && step == 0;
            if pressed {
                command.events.push(Event::Key(key.into()));
                command.events.push(Event::Action("move".into()));
            }
            command.sensors.actions.insert(
                action.name.clone(),
                ActionSense {
                    held,
                    pressed,
                    released: step == held_ticks && step != 0,
                    value: live.action_value(&action),
                    vector: live.action_vector(&action),
                },
            );
            command.sensors.keys = live.keys;
            self.step(command);
        }
        eprintln!(
            "tick={} key={key:?} held={held_ticks} released=10 xy={:?} contacts={} flowers={} finished={}",
            self.tick, self.position, self.gate_contacts, self.flowers, self.finished
        );
    }

    fn step(&mut self, command: ClientInput) {
        let ids = &self.record.ids;
        let player = &ids["player"];
        let gate = &ids["gate/bell/entry"];
        self.tick += 1;
        self.to
            .send(ToServer::Input(Box::new(command), self.tick))
            .unwrap();
        assert!(self.server.step(), "server stopped at {}", self.tick);
        let frame = self
            .from
            .try_recv()
            .expect("missing post-physics observation");
        assert_eq!(frame.tick, self.tick);
        let ack = frame.seat.expect("no input receipt");
        assert_eq!(ack.input_tick, self.tick);
        assert_eq!(ack.actor, *player);
        assert!(!ack.motor.is_empty());
        for effect in &frame.effects {
            match effect {
                Effect::Error { .. } | Effect::Stopped | Effect::GoTo { .. } => {
                    panic!("unexpected effect at {}: {effect:?}", self.tick)
                }
                Effect::Verb { verb, .. }
                    if matches!(verb.as_str(), "pass_test" | "fail_test" | "expect") =>
                {
                    panic!(
                        "the ordinary game emitted a test verdict at {}: {effect:?}",
                        self.tick
                    )
                }
                _ => {}
            }
        }
        let world = self.server.app.world();
        let engine = world.non_send::<Engine>();
        assert!(engine.running && !engine.paused);
        let pose = world.get::<PhysicsPose>(engine.entities[player]).unwrap();
        let next = pose.0.translation.truncate();
        assert!(
            self.position.distance(next) <= 4.1,
            "discontinuous motion at {}: {:?} to {next:?}",
            self.tick,
            self.position
        );
        let movement = controller::last_move(player).expect("no controller sample");
        assert!(
            !movement.overflow && movement.error.is_none(),
            "{movement:?}"
        );
        self.gate_contacts += movement
            .hits
            .iter()
            .filter(|hit| hit.actor == *gate)
            .count();
        let read = |name| engine.variables.read("", name).as_number().unwrap();
        let flowers = read("flowers");
        let finished = read("finished");
        if flowers != self.flowers {
            assert_eq!((self.flowers, flowers), (0., 1.));
            assert!(
                next.distance(self.expected_pickup) <= 35.,
                "pickup at {next:?}"
            );
        }
        if finished != self.finished {
            assert_eq!((self.finished, finished, flowers), (0., 1., 1.));
            assert!(next.distance(BELL) <= 40., "win at {next:?}");
        }
        assert_eq!(
            engine.entities.contains_key(&ids[self.pickup_role]),
            flowers == 0.
        );
        if flowers == 0. {
            assert!(engine.entities.contains_key(gate));
        }
        self.position = next;
        self.flowers = flowers;
        self.finished = finished;
    }

    fn directions(&mut self, expected: &str, alignment: &str) {
        let read = |play: &Self| {
            let ui = play.server.app.world().resource::<UiManager>();
            let node = crate::ui_access::spoken(ui, "hint", None);
            assert_eq!(node.role(), Role::Status);
            let text = crate::ui::text_of(ui.get("hint").unwrap());
            assert_eq!(node.label(), Some(text.as_str()));
            text
        };
        assert_eq!(read(self), "Press H for exits");
        for held in [true, false] {
            let mut command = ClientInput::default();
            if held {
                command.events.push(Event::Key("h".into()));
                command.sensors.keys.insert("h".into());
            }
            self.tick += 1;
            self.to
                .send(ToServer::Input(Box::new(command), self.tick))
                .unwrap();
            assert!(self.server.step());
            let frame = self.from.try_recv().unwrap();
            assert_eq!(frame.seat.unwrap().input_tick, self.tick);
            for effect in frame.effects {
                assert!(
                    !matches!(
                        effect,
                        Effect::Error { .. } | Effect::Stopped | Effect::GoTo { .. }
                    ),
                    "{effect:?}"
                );
            }
            let player = self.engine().entities[&self.record.ids["player"]];
            let at = self.server.app.world().get::<PhysicsPose>(player).unwrap();
            assert!(at.0.translation.truncate().distance(self.position) < 0.1);
        }
        let actual = read(self);
        assert_eq!(actual, format!("{expected}\n{alignment}"));
        eprintln!("H tick={} {actual:?}", self.tick);
    }

    fn check_gate(&self, role: &str, closed: bool) {
        let entities = &self.engine().entities;
        let ids = &self.record.ids;
        assert_eq!(entities.contains_key(&ids[role]), closed, "{role}");
        for name in ["shackle", "inset", "lock", "keyhole", "stem"] {
            let part = format!("art/{role}/{name}");
            assert_eq!(entities.contains_key(&ids[&part]), closed, "{part}");
        }
    }

    fn check(&self, target: Vec2, flowers: f64, finished: f64) {
        assert!(
            target.distance(self.position) < 8.,
            "tick {}: expected {target:?}, got {:?}",
            self.tick,
            self.position
        );
        assert_eq!((self.flowers, self.finished), (flowers, finished));
        self.check_gate("gate/bell/entry", flowers == 0.);
        let ui = self.server.app.world().resource::<UiManager>();
        let label = |id: &str, role: Role| {
            let node = crate::ui_access::spoken(ui, id, None);
            assert!(!node.is_hidden(), "missing {id}");
            assert_eq!(node.role(), role);
            let text = crate::ui::text_of(ui.get(id).unwrap());
            assert_eq!(node.label(), Some(text.as_str()));
            if role == Role::Label {
                assert_eq!(node.value(), Some(text.as_str()));
            }
            text
        };
        let controls = label("controls", Role::Label);
        assert!(controls.contains("WASD") && controls.contains("arrow"));
        assert_eq!(
            label("progress", Role::Status),
            format!("Flowers {flowers} of 1")
        );
        let goal = label("goal", Role::Status);
        if finished == 1. {
            assert!(goal.contains("rang the bell"), "{goal}");
        } else if flowers == 1. {
            assert!(
                goal.contains("Gate open") && goal.contains("bell"),
                "{goal}"
            );
        } else {
            assert!(goal.contains("flower") && goal.contains("gate"), "{goal}");
        }
    }

    fn nav(&self, open: bool) -> u64 {
        let nav = self.server.app.world().resource::<crate::world::NavMesh>();
        let mesh = nav.mesh.as_ref().expect("no baked mesh");
        for (goal, accessible) in [(NORTH, true), (WEST, true), (BELL, open)] {
            for (start, end) in [(ENTRY, goal), (goal, ENTRY)] {
                assert!(nav::contains_point(mesh, start.to_array()));
                assert!(nav::contains_point(mesh, end.to_array()));
                let route =
                    nav::find_route(mesh, start.to_array(), end.to_array(), &nav.settings, 1);
                assert_eq!(route.is_some(), accessible, "{start:?} to {end:?}");
            }
        }
        nav.bakes
    }
}

#[test]
fn three_room_corner_works_in_both_middle_styles_without_creator_intent() {
    let mut spec: Spec =
        serde_json::from_str(include_str!("../../../tests/layout/clinic.json")).unwrap();
    assert!(spec.intent.is_none());
    for style in [layout::Style::Garden, layout::Style::Stone] {
        spec.rooms[1].style = style;
        let candidate = bake(&spec);
        let mut play = Replay::start(&candidate.project, &candidate.record, None);
        play.position = NORTH;
        play.expected_pickup = ENTRY;
        play.pickup_role = "pickup/entry";
        play.press("", 0);
        play.check(NORTH, 0., 0.);
        play.press("s", 80);
        play.check(ENTRY, 1., 0.);
        play.press("d", 80);
        play.check(BELL, 1., 1.);
        play.press("a", 80);
        play.check(ENTRY, 1., 1.);
        play.press("w", 80);
        play.check(NORTH, 1., 1.);
    }
}

fn exercise(project: &Project, record: &Record, game: Option<&Path>) {
    exercise_orchard(project, record, game, NORTH);
}

fn exercise_orchard(project: &Project, record: &Record, game: Option<&Path>, flower: Vec2) {
    for (detour, [left, right, up, down]) in [
        (false, ["a", "d", "w", "s"]),
        (
            true,
            ["left arrow", "right arrow", "up arrow", "down arrow"],
        ),
    ] {
        let mut play = Replay::start(project, record, game);
        play.expected_pickup = flower;
        let (pick, back, visit, leave, gallery) = if flower == NORTH {
            (up, down, left, right, WEST)
        } else {
            (left, right, up, down, NORTH)
        };
        play.press("", 0);
        play.check(ENTRY, 0., 0.);
        let start = "Room 2. Exits up, left. Gate right.";
        let center = "Near the center.";
        play.directions(start, center);
        let before = play.nav(false);
        // 160 px to the seam minus 12 px wall, 16 px radius and 2 px skin.
        play.press(right, 60);
        play.check(Vec2::new(130., 0.), 0., 0.);
        play.directions(start, "To center go 130 px left.");
        assert!(play.gate_contacts > 0, "no physical gate hit");
        play.press(left, 33);
        play.check(ENTRY, 0., 0.);
        if detour {
            play.press(visit, 80);
            play.check(gallery, 0., 0.);
            play.press(leave, 80);
            play.check(ENTRY, 0., 0.);
            // Cross the room and circle the flower without touching its trigger.
            play.press(pick, 60);
            play.press(visit, 18);
            play.press(pick, 40);
            play.check(flower * 1.25 + gallery * 0.225, 0., 0.);
            play.press(leave, 36);
            play.press(back, 40);
            play.press(visit, 18);
            play.press(back, 60);
            play.check(ENTRY, 0., 0.);
            assert_eq!(play.nav(false), before);
        }
        play.press(pick, 80);
        play.check(flower, 1., 0.);
        play.directions(
            if flower == NORTH {
                "Room 4. Flower site. Exits down."
            } else {
                "Room 4. Flower site. Exits right."
            },
            center,
        );
        assert!(
            play.nav(true) > before,
            "gate removal did not rebake navigation"
        );
        play.press(back, 80);
        play.check(ENTRY, 1., 0.);
        if detour {
            play.press(pick, 80);
            play.check(flower, 1., 0.);
            play.press(back, 80);
            play.check(ENTRY, 1., 0.);
        }
        play.press(right, 80);
        play.check(BELL, 1., 1.);
        play.directions("Room 1. Bell. Gate left.", center);
        play.press(left, 80);
        play.check(ENTRY, 1., 1.);
        play.press(down, 60);
        play.check(Vec2::new(0., -130.), 1., 1.);
        play.directions(start, "To center go 130 px up.");
    }
}

#[test]
fn both_keyboard_routes_collect_once_and_cross_every_opening_both_ways() {
    let candidate = garden();
    exercise(&candidate.project, &candidate.record, None);
}

#[test]
fn the_orchard_west_of_the_start_is_also_skippable_and_collectible() {
    let mut spec = Spec::default();
    for room in &mut spec.rooms {
        match room.id.as_str() {
            "orchard" => room.cell = [-1, 0],
            "gallery" => room.cell = [0, 1],
            _ => {}
        }
    }
    let candidate = bake(&spec);
    exercise_orchard(&candidate.project, &candidate.record, None, WEST);
}

#[test]
fn changing_the_gate_blocks_can_strand_the_player_after_a_real_pickup() {
    use blockloom_core::blocks::InstructionKind;
    use blockloom_core::value::{Op, Value};

    let mut candidate = garden();
    let gate_id = &candidate.record.ids["gate/bell/entry"];
    let gate = candidate.project.actor_mut(gate_id).unwrap();
    let name = gate.name.clone();
    gate.graph.strands_mut().next().unwrap().instructions[1].kind = InstructionKind::WaitUntil {
        condition: Value::op(
            Op::Gte,
            vec![
                Value::Var {
                    name: "flowers".into(),
                },
                Value::number(2.),
            ],
        ),
    };
    let dir = std::env::temp_dir().join(sync::new_session());
    let issue = layout::verify(&candidate.project, &dir, &candidate.record).unwrap_err();
    assert_eq!(issue.status, layout::Status::Unknown);
    assert_eq!(issue.subject, name);
    assert!(!dir.exists());

    let mut play = Replay::start(&candidate.project, &candidate.record, None);
    play.press("w", 80);
    play.press("s", 80);
    play.press("d", 80);
    assert_eq!((play.flowers, play.finished), (1., 0.));
    assert!(play.engine().entities.contains_key(gate_id));
    assert!(play.gate_contacts > 0 && (play.position.x - 130.).abs() < 1.);
    play.nav(false);
}

#[test]
fn changing_only_the_collision_geometry_breaks_the_route() {
    let mut candidate = garden();
    let mut bypass = candidate.project.clone();
    bypass
        .actor_mut(&candidate.record.ids["gate/bell/entry"])
        .unwrap()
        .components
        .placement_mut()
        .position[1] = 250.;
    let mut play = Replay::start(&bypass, &candidate.record, None);
    play.press("d", 55);
    assert!(play.position.x > 190. && play.gate_contacts == 0);
    assert_eq!(play.flowers, 0.);
    drop(play);

    let mut wall = Actor::new(
        "Blocked doorway",
        Visual::Rect {
            color: "#404040".into(),
            size: [120., 24.],
        },
    );
    wall.components.placement_mut().position = [0., 160., 0.];
    wall.components.set_physics(Physics {
        body: BodyKind::Static,
        ..Default::default()
    });
    candidate.project.add_actor(wall);
    let mut play = Replay::start(&candidate.project, &candidate.record, None);
    play.press("w", 80);
    play.check(Vec2::new(0., 130.), 0., 0.);
}

fn match_files(root: &Path, inventory: &serde_json::Value) {
    use sha2::{Digest, Sha256};
    let files = inventory.as_object().unwrap();
    assert!(!files.is_empty());
    for (name, expected) in files {
        assert!(
            Path::new(name)
                .components()
                .all(|p| matches!(p, std::path::Component::Normal(_)))
        );
        let mut file = std::fs::File::open(root.join(name)).unwrap();
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash).unwrap();
        assert_eq!(
            expected.as_str().unwrap(),
            format!("{:x}", hash.finalize()),
            "stale {name}"
        );
    }
}

/// Exercise a freshly saved demo and its trusted native build, including shipped logic.
#[test]
#[ignore = "requires BLOCKLOOM_LAYOUT_PROJECT, BLOCKLOOM_LAYOUT_BUILD and isolated BLOCKLOOM_DATA_DIR"]
fn reopened_garden_matches_the_built_game() {
    let folder = |key| PathBuf::from(std::env::var_os(key).expect(key));
    let source = folder("BLOCKLOOM_LAYOUT_PROJECT");
    let build = folder("BLOCKLOOM_LAYOUT_BUILD");
    let _data = folder("BLOCKLOOM_DATA_DIR");
    let project = read_project_dir(&source).unwrap();
    let sidecar = source.join(".blockloom/layout.json");
    let bytes = std::fs::read(&sidecar).unwrap();
    let envelope: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(envelope["version"], 1);
    assert_eq!(envelope["project"], project.id);
    let record: Record = serde_json::from_value(envelope["record"].clone()).unwrap();
    let revision = sync::read_revision(&source);
    let report = layout::verify(&project, &source, &record).unwrap();
    let receipt: serde_json::Value = serde_json::from_slice(
        &std::fs::read(source.parent().unwrap().join("receipt.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        receipt["analysis"]["digest"], report.digest,
        "source snapshot changed"
    );
    assert_eq!(receipt["analysis"], serde_json::to_value(&report).unwrap());
    match_files(&source, &receipt["files"]);
    match_files(&build, &receipt["shipped"]);
    let path = crate::player::locate_pack(&build).unwrap();
    let game = path.parent().unwrap();
    assert_eq!(path, build.join("game/game.pack"));
    assert_eq!(
        receipt["build"]["compiled"],
        crate::logic::LoadedLogic::is_built(game)
    );
    let pack = GamePack::read(&path).unwrap();
    assert!(pack.plugins.is_empty());
    assert_eq!(pack.engine, env!("CARGO_PKG_VERSION"));
    assert_eq!(pack.project.boot_scene_id(), project.active_scene);
    assert!(
        serde_json::to_value(&pack.project).unwrap() == serde_json::to_value(&project).unwrap(),
        "stale build: rebuild this revision"
    );
    assert!(!game.join(".blockloom/layout.json").exists());
    eprintln!(
        "source revision={revision} digest={} pack={}",
        report.digest,
        path.display()
    );
    let replay = if record.spec.id == "district" {
        district::circuit
    } else {
        exercise
    };
    replay(&project, &record, None);
    replay(&pack.project, &record, Some(game));
    if let Some(revised) = std::env::var_os("BLOCKLOOM_LAYOUT_REVISED") {
        let dir = PathBuf::from(revised);
        let copy = read_project_dir(&dir).unwrap();
        let recipe = dir.join(".blockloom/layout.json");
        let before = std::fs::read(&recipe).unwrap();
        let data: serde_json::Value = serde_json::from_slice(&before).unwrap();
        let easier: Record = serde_json::from_value(data["record"].clone()).unwrap();
        assert_eq!(data["project"], copy.id);
        assert_ne!(copy.id, project.id);
        assert_eq!(easier.scene, record.scene);
        assert_eq!(easier.ids, record.ids);
        assert_eq!(easier.spec.revision, record.spec.revision + 1);
        assert_eq!((record.spec.required, easier.spec.required), (2, 1));
        let report = layout::verify(&copy, &dir, &easier).unwrap();
        assert_eq!(receipt["revised"]["review"]["digest"], report.digest);
        match_files(&dir, &receipt["revised"]["files"]);
        eprintln!("revised digest={}", report.digest);
        district::early(&copy, &easier);
        assert_eq!(copy, read_project_dir(&dir).unwrap());
        assert_eq!(before, std::fs::read(recipe).unwrap());
    }
    if let Some(west) = std::env::var_os("BLOCKLOOM_LAYOUT_MOVED") {
        let west = PathBuf::from(west);
        let copy = read_project_dir(&west).unwrap();
        let sidecar = west.join(".blockloom/layout.json");
        let before = std::fs::read(&sidecar).unwrap();
        let data: serde_json::Value = serde_json::from_slice(&before).unwrap();
        let moved: Record = serde_json::from_value(data["record"].clone()).unwrap();
        assert_eq!(data["project"], copy.id);
        assert_ne!(copy.id, project.id);
        assert_eq!(moved.spec.revision, record.spec.revision + 1);
        assert_eq!(moved.scene, record.scene);
        for role in [
            "player",
            "pickup/orchard",
            "gate/bell/entry",
            "room/orchard/floor",
        ] {
            assert_eq!(moved.ids[role], record.ids[role]);
        }
        let report = layout::verify(&copy, &west, &moved).unwrap();
        assert_eq!(receipt["rearrangement"]["review"]["digest"], report.digest);
        match_files(&west, &receipt["rearrangement"]["files"]);
        eprintln!("west digest={}", report.digest);
        exercise_orchard(&copy, &moved, None, WEST);
        assert!(copy == read_project_dir(&west).unwrap());
        assert_eq!(before, std::fs::read(sidecar).unwrap());
    }
    assert!(project == read_project_dir(&source).unwrap());
    assert_eq!(revision, sync::read_revision(&source));
    assert!(bytes == std::fs::read(&sidecar).unwrap());
    assert!(pack == GamePack::read(&path).unwrap());
    match_files(&source, &receipt["files"]);
    match_files(&build, &receipt["shipped"]);
}

//! A fixed circuit with two approaches to a protected district. No solver route.
use super::*;
use std::collections::BTreeSet;

const ROOMS: [(&str, [i32; 2]); 12] = [
    ("cove", [-2, 1]),
    ("pier", [-1, 1]),
    ("court", [0, 1]),
    ("tower", [1, 1]),
    ("mint", [2, 1]),
    ("lime", [-2, 0]),
    ("rose", [-1, 0]),
    ("entry", [0, 0]),
    ("hall", [1, 0]),
    ("bell", [2, 0]),
    ("patio", [0, -1]),
    ("glade", [1, -1]),
];

const PORTS: [(&str, &str); 14] = [
    ("entry", "rose"),
    ("rose", "lime"),
    ("lime", "cove"),
    ("cove", "pier"),
    ("pier", "court"),
    ("court", "entry"),
    ("entry", "patio"),
    ("patio", "glade"),
    ("entry", "hall"),
    ("glade", "hall"),
    ("hall", "tower"),
    ("tower", "mint"),
    ("mint", "bell"),
    ("bell", "hall"),
];
const GATES: [&str; 2] = ["gate/entry/hall", "gate/glade/hall"];
const FLOWERS: [(&str, &str); 3] = [
    ("rose", "pickup/rose"),
    ("lime", "pickup/lime"),
    ("mint", "pickup/mint"),
];

fn center(id: &str) -> Vec2 {
    let (_, [x, y]) = ROOMS.into_iter().find(|(name, _)| *name == id).unwrap();
    Vec2::new(x as f32, y as f32) * 320.
}

fn district() -> layout::Candidate {
    let spec = Spec::district();
    assert_eq!(spec.rooms.len(), ROOMS.len());
    for (id, cell) in ROOMS {
        assert!(
            spec.rooms
                .iter()
                .any(|room| room.id == id && room.cell == cell)
        );
    }
    assert_eq!(spec.links.len(), PORTS.len());
    assert!(spec.intent.is_none());
    let mut project = Project::starter("District", Mode::TwoD);
    project.actors.clear();
    let dir = std::env::temp_dir().join(format!("district-{}", sync::new_session()));
    std::fs::create_dir(&dir).unwrap();
    let result = layout::preview(&project, &dir, &spec, None);
    std::fs::remove_dir(dir).unwrap();
    result.unwrap()
}

impl Replay<'_> {
    // Only the integrated server writes the body. Observe every acknowledged input.
    fn walk(&mut self, key: &str, ticks: u64) -> BTreeSet<String> {
        self.walk_with_locks(key, ticks, 2)
    }

    fn walk_with_locks(&mut self, key: &str, ticks: u64, required: u8) -> BTreeSet<String> {
        let action = self
            .engine()
            .project
            .settings
            .input
            .find("Move")
            .unwrap()
            .clone();
        assert!(input::map_enabled(&action.map) && action.player == 0);
        let ids = &self.record.ids;
        let player = &ids["player"];
        let mut hits = BTreeSet::new();
        for i in 0..ticks + 10 {
            let mut live = LiveInput::default();
            let mut command = ClientInput::default();
            if i < ticks {
                live.keys.insert(key.into());
            }
            let held = live.action_held(&action);
            assert_eq!(held, i < ticks);
            if held && i == 0 {
                command.events = vec![Event::Key(key.into()), Event::Action("move".into())];
            }
            command.sensors.actions.insert(
                action.name.clone(),
                ActionSense {
                    held,
                    pressed: held && i == 0,
                    released: i == ticks,
                    value: live.action_value(&action),
                    vector: live.action_vector(&action),
                },
            );
            command.sensors.keys = live.keys;
            self.tick += 1;
            self.to
                .send(ToServer::Input(Box::new(command), self.tick))
                .unwrap();
            assert!(self.server.step());
            let frame = self.from.try_recv().unwrap();
            let ack = frame.seat.unwrap();
            assert_eq!((frame.tick, ack.input_tick), (self.tick, self.tick));
            assert_eq!(&ack.actor, player);
            assert!(!ack.motor.is_empty());
            for effect in frame.effects {
                assert!(
                    !matches!(
                        effect,
                        Effect::Error { .. } | Effect::Stopped | Effect::GoTo { .. }
                    ),
                    "{effect:?}"
                );
            }
            let motion = controller::last_move(player).unwrap();
            assert!(!motion.overflow && motion.error.is_none());
            hits.extend(motion.hits.iter().map(|hit| hit.actor.clone()));
            let engine = self.engine();
            assert!(engine.running && !engine.paused);
            let pose = self
                .server
                .app
                .world()
                .get::<PhysicsPose>(engine.entities[player])
                .unwrap();
            let next = pose.0.translation.truncate();
            assert!(
                next.distance(self.position) <= 4.1,
                "jump at tick {}",
                self.tick
            );
            let read = |name| engine.variables.read("", name).as_number().unwrap();
            let flowers = read("flowers");
            let finished = read("finished");
            if flowers != self.flowers {
                assert_eq!(flowers, self.flowers + 1.);
                assert!(next.distance(center(FLOWERS[self.flowers as usize].0)) < 35.);
            }
            for (n, (_, id)) in FLOWERS.iter().enumerate() {
                assert_eq!(engine.entities.contains_key(&ids[*id]), n as f64 >= flowers);
            }
            if flowers < f64::from(required) {
                assert!(
                    GATES
                        .iter()
                        .all(|gate| engine.entities.contains_key(&ids[*gate]))
                );
            }
            if finished != self.finished {
                assert_eq!((self.finished, finished), (0., 1.));
                assert!(flowers >= f64::from(required) && next.distance(center("bell")) < 40.);
            }
            self.position = next;
            self.flowers = flowers;
            self.finished = finished;
        }
        hits
    }

    fn visit(&mut self, room: &str, flowers: u8, finished: bool) {
        self.visit_with_locks(room, flowers, finished, 2);
    }

    fn visit_with_locks(&mut self, room: &str, flowers: u8, finished: bool, required: u8) {
        let target = center(room);
        let delta = target - self.position;
        let (key, distance) = if delta.x.abs() > delta.y.abs() {
            (if delta.x < 0. { "a" } else { "d" }, delta.x.abs())
        } else {
            (if delta.y < 0. { "s" } else { "w" }, delta.y.abs())
        };
        assert!((distance - 320.).abs() < 8.);
        self.walk_with_locks(key, (distance / 4.).round() as u64, required);
        assert!(
            self.position.distance(target) < 8.,
            "{room}: {:?}",
            self.position
        );
        assert_eq!(
            (self.flowers, self.finished == 1.),
            (flowers as f64, finished)
        );
        for gate in GATES {
            self.check_gate(gate, flowers < required);
        }
        let ui = self.server.app.world().resource::<UiManager>();
        assert_eq!(
            crate::ui::text_of(ui.get("progress").unwrap()),
            format!("Flowers {flowers} of 3")
        );
        eprintln!(
            "district tick={} room={room} flowers={flowers} finished={finished}",
            self.tick
        );
        let sign = match room {
            "bell" => "Room 1. Bell. Exits up, left.",
            "court" => "Room 2. Exits down, left.",
            "cove" => "Room 3. Exits right, down.",
            "entry" => "Room 4. Exits up, down, left. Gate right.",
            "glade" => "Room 5. Exits left. Gate up.",
            "hall" => "Room 6. Exits up, right. Gates down, left.",
            "lime" => "Room 7. Flower site. Exits up, right.",
            "mint" => "Room 8. Flower site. Exits down, left.",
            "patio" => "Room 9. Exits up, right.",
            "pier" => "Room 10. Exits right, left.",
            "rose" => "Room 11. Flower site. Exits right, left.",
            "tower" => "Room 12. Exits right, down.",
            _ => panic!("Unknown district room {room}"),
        };
        self.directions(sign, "Near the center.");
    }
}

#[test]
fn opens_both_gates_collects_again_and_wins_without_the_optional_branch() {
    let game = district();
    circuit(&game.project, &game.record, None);
}

pub(super) fn circuit(project: &Project, record: &Record, game: Option<&Path>) {
    let mut play = Replay::start(project, record, game);
    let mut traversed = BTreeSet::new();
    let mut here = "entry";
    // Revisit spent flowers. Visit the glade and patio only after winning.
    for (flowers, won, rooms) in [
        (1, false, "rose"),
        (
            2,
            false,
            "lime cove pier court entry court pier cove lime rose entry hall tower",
        ),
        (3, false, "mint"),
        (
            3,
            true,
            "bell mint tower hall bell hall glade patio entry patio glade hall entry",
        ),
    ] {
        for next in rooms.split_whitespace() {
            play.visit(next, flowers, won);
            traversed.insert((here, next));
            here = next;
        }
    }
    let expected = PORTS
        .into_iter()
        .flat_map(|(a, b)| [(a, b), (b, a)])
        .collect::<BTreeSet<_>>();
    assert_eq!(traversed, expected);
}

#[test]
fn a_lower_flower_requirement_changes_both_doors_and_the_bell() {
    let original = district();
    let dir = std::env::temp_dir().join(format!("district-{}", sync::new_session()));
    let mut index = blockloom_core::resources::ResourceIndex::default();
    for (path, source) in &original.record.sources {
        index.entry(path).id.clone_from(&source.id);
    }
    std::fs::create_dir(&dir).unwrap();
    for (path, bytes) in &original.files {
        blockloom_core::files::write_atomic(&dir.join(path), bytes).unwrap();
    }
    index.save(&dir).unwrap();
    let mut request = original.record.spec.clone();
    request.revision += 1;
    request.required = 1;
    let revised =
        layout::preview(&original.project, &dir, &request, Some(&original.record)).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(revised.record.ids, original.record.ids);
    early(&revised.project, &revised.record);
}

pub(super) fn early(project: &Project, record: &Record) {
    let mut play = Replay::start(project, record, None);
    assert!(
        play.walk_with_locks("d", 55, 1)
            .contains(&record.ids[GATES[0]])
    );
    let goal = |p: &Replay<'_>| {
        let ui = p.server.app.world().resource::<UiManager>();
        crate::ui::text_of(ui.get("goal").unwrap()).to_owned()
    };
    assert_eq!(goal(&play), "Pick 1 flower to open the gates.");
    play.walk_with_locks("a", 33, 1);
    for room in ["rose", "entry", "patio", "glade", "hall", "entry", "hall"] {
        play.visit_with_locks(room, 1, false, 1);
        assert_eq!(goal(&play), "Gates open. Reach the bell.");
    }
    play.visit_with_locks("bell", 1, true, 1);
    assert_eq!(goal(&play), "You rang the bell!");
}

#[test]
fn both_closed_approaches_collide_and_geometry_mutants_change_play() {
    let mut game = district();
    let ids = &game.record.ids;
    let mut play = Replay::start(&game.project, &game.record, None);
    assert!(play.walk("d", 55).contains(&ids[GATES[0]]));
    assert!(play.position.distance(Vec2::new(130., 0.)) < 8.);
    play.walk("a", 33);
    for next in ["rose", "entry", "patio", "glade"] {
        play.visit(next, 1, false);
    }
    assert!(play.walk("w", 55).contains(&ids[GATES[1]]));
    assert!(play.position.distance(Vec2::new(320., -190.)) < 8.);
    drop(play);

    let mut bypass = game.project.clone();
    bypass
        .actor_mut(&ids[GATES[0]])
        .unwrap()
        .components
        .placement_mut()
        .position[1] = 200.;
    let mut play = Replay::start(&bypass, &game.record, None);
    play.visit("hall", 0, false);
    play.visit("bell", 0, false);
    drop(play);

    // Isolate the second flower from both approaches, leaving its trigger intact.
    let mut wall = Actor::new(
        "Blocked lime",
        Visual::Rect {
            color: "#404040".into(),
            size: [100., 100.],
        },
    );
    wall.components.placement_mut().position = [-640., 0., 0.];
    wall.components.set_physics(Physics {
        body: BodyKind::Static,
        ..Default::default()
    });
    let obstacle = game.project.add_actor(wall);
    let mut play = Replay::start(&game.project, &game.record, None);
    play.visit("rose", 1, false);
    assert!(play.walk("a", 80).contains(&obstacle));
    assert!(play.position.distance(Vec2::new(-572., 0.)) < 8.);
    play.walk("d", 64);
    for next in ["entry", "court", "pier", "cove"] {
        play.visit(next, 1, false);
    }
    assert!(play.walk("s", 80).contains(&obstacle));
    assert!(play.position.distance(Vec2::new(-640., 68.)) < 8.);
    assert_eq!((play.flowers, play.finished), (1., 0.));
}

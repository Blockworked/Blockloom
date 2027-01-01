//! The Long Orchard played by the game itself: its motor, its contacts, its
//! blocks and its save, with no picture.

use super::*;
use blockloom_core::physics::motor::{self, MoveSpace};
use blockloom_core::physics::sample;
use blockloom_core::physics::sample::long_orchard::{BEAM, SCENES};
use blockloom_core::scene::Mode;
use blockloom_core::vm::Event;

const WELL: [f32; 2] = [-13.0, -10.0];
const GATE: [f32; 2] = [-16.0, 5.0];
const HIVES: [f32; 2] = [-7.0, 16.0];
const OAK: [f32; 2] = [9.0, 15.0];

/// One garden being played. Landmarks are walked past at arm's length, since
/// something stands on each.
struct Play {
    app: App,
}

fn orchard(scene: &str) -> Project {
    blockloom_core::init();
    let mut project = sample::build("long-orchard", "Long Orchard", Mode::ThreeD).unwrap();
    let id = project
        .scenes
        .iter()
        .find(|s| s.name == scene)
        .unwrap()
        .id
        .clone();
    project.set_active_scene(&id).unwrap();
    for scene in &mut project.scenes {
        for actor in &mut scene.actors {
            if let Some(blockloom_core::components::ActorComponent::CharacterMotor { motor }) =
                actor.components.get_mut("CharacterMotor")
            {
                // The test holds the stick.
                (motor.space, motor.owner) = (MoveSpace::World, motor::MotorOwner::Script);
            }
        }
    }
    project
}

impl Play {
    fn new(project: Project, save: Option<blockloom_core::save::SaveData>) -> Self {
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.vm.load(&project);
        // Nothing here touches the player's own saves.
        engine.save_path = std::env::temp_dir().join(format!(
            "curved-{}-{:?}.json",
            std::process::id(),
            std::thread::current().id()
        ));
        engine.project = project;
        let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
        if let Some(save) = save {
            app.world_mut().non_send_mut::<Engine>().save_data = save;
        }
        for _ in 0..20 {
            app.update();
        }
        Self { app }
    }

    fn of(scene: &str) -> Self {
        Self::new(orchard(scene), None)
    }

    fn id(&self, name: &str) -> String {
        let engine = self.app.world().non_send::<Engine>();
        let actor = engine.project.actors.iter().find(|a| a.name == name);
        actor.unwrap().id.clone()
    }

    fn pose(&self, name: &str) -> Transform {
        let id = self.id(name);
        let entity = self.app.world().non_send::<Engine>().entities[&id];
        *self.app.world().get::<Transform>(entity).unwrap()
    }

    fn ground(&self) -> &Ground {
        self.app.world().resource::<CurvedGround>().get().unwrap()
    }

    fn needle(&self) -> Needle {
        let id = self.id(BEAM);
        self.app
            .world()
            .resource::<Needles>()
            .get(&id)
            .unwrap()
            .clone()
    }

    fn var(&self, name: &str) -> String {
        let engine = self.app.world().non_send::<Engine>();
        engine.variables.read("", name).as_text()
    }

    fn step(&mut self, ahead: [f32; 2]) {
        let player = self.id("Player");
        motor::submit_input(
            &player,
            [ahead[0], 0.0, ahead[1]],
            false,
            false,
            true,
            false,
        );
        self.app.update();
    }

    fn wait(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.step([0.0; 2]);
        }
    }

    fn press(&mut self, key: &str) {
        self.app
            .world_mut()
            .non_send_mut::<Engine>()
            .fire(Event::Key(key.into()));
        self.wait(20);
    }

    /// Goes straight for a spot and says how near it got.
    fn go(&mut self, to: [f32; 2], within: f64) -> f64 {
        let curved = self.app.world().resource::<CurvedGround>().get().is_some();
        let mut best = f64::MAX;
        let mut stuck = 0;
        let mut dodges = 0;
        while stuck < 40 || dodges < 6 {
            if stuck >= 40 {
                // Something stands in the way: a few steps to one side.
                let at = self.pose("Player").translation;
                let over = Vec2::new(to[0] - at.x, to[1] - at.z).normalize_or_zero();
                let side = if dodges % 2 == 0 {
                    over.perp()
                } else {
                    -over.perp()
                };
                for _ in 0..12 + dodges * 8 {
                    self.step(side.to_array());
                }
                (stuck, best) = (0, f64::MAX);
                dodges += 1;
            }
            let at = self.pose("Player").translation;
            let (ahead, far) = if curved {
                let way = self.ground().way(at.to_array(), [to[0], at.y, to[1]]);
                way.expect("one way there")
            } else {
                let over = [f64::from(to[0] - at.x), f64::from(to[1] - at.z)];
                (over, over[0].hypot(over[1]))
            };
            if far < within {
                return far;
            }
            stuck = if far < best - 0.01 { 0 } else { stuck + 1 };
            best = best.min(far);
            let slow = (far / 0.4).clamp(0.15, 1.0);
            self.step([
                (ahead[0] / far * slow) as f32,
                (ahead[1] / far * slow) as f32,
            ]);
        }
        best
    }

    /// From the start, up the steps, and the beam taken up.
    fn take_beam(&mut self) {
        assert!(
            self.go([0.0, 0.0], 0.2) < 0.2,
            "{:?}",
            self.pose("Player").translation
        );
        self.press("e");
    }

    /// Past landmarks and back up to the middle of the mound.
    fn round(&mut self, stops: &[[f32; 2]]) {
        for stop in stops {
            let near = self.go(*stop, 2.2);
            assert!(
                near < 2.2,
                "{stop:?}: {near} at {:?}",
                self.pose("Player").translation
            );
        }
        // Back by the steps.
        let side = self.pose("Step 1").translation.x.signum();
        assert!(self.go([side * 5.0, 0.0], 0.3) < 0.3);
        assert!(
            self.go([0.0, 0.0], 0.1) < 0.1,
            "{:?}",
            self.pose("Player").translation
        );
    }

    /// Lays the beam down and walks out over it to a ledge.
    fn cross(&mut self, ledge: &str) -> bool {
        let to = self.pose(&format!("{ledge} ledge")).translation;
        self.go([to.x, to.z], 0.3) < 0.3 && self.pose("Player").translation.y > 1.9
    }
}

fn degrees(a: f64) -> f64 {
    (a.to_degrees() + 180.0).rem_euclid(360.0) - 180.0
}

#[test]
fn a_walk_turns_the_beam_by_what_it_goes_round_and_the_beam_is_the_bridge() {
    let mut play = Play::of(SCENES[0]);
    play.take_beam();
    assert_eq!(play.needle().holder, play.id("Player"));
    play.round(&[WELL, GATE]);
    let turned = degrees(play.needle().yaw);
    // The written walk gives about -36. This one passes the landmarks at arm's
    // length and comes home by the steps.
    assert!((-42.0..-26.0).contains(&turned), "{turned}");
    assert!(play.pose("Beam").translation.y > 4.0, "over the head");
    play.press("e");
    assert_eq!(play.needle().holder, "");
    assert_eq!(play.var("reached"), "Red");
    assert!(play.cross("Red"), "{:?}", play.pose("Player").translation);
    play.wait(10);
    let id = play.id("Player");
    let on: Vec<_> = (play.ground().of(&id).iter())
        .flat_map(|&i| play.ground().touching(i))
        .map(|i| play.ground().things()[i].actor.clone())
        .collect();
    assert_eq!(play.var("red pear"), "1", "{on:?} {}", play.id("Red pear"));
    // No bridge, no gold: the gap is too wide and the ledge too high.
    assert_eq!(play.var("gold pear"), "0");
}

/// Walks a round trip from the clearing and answers how the beam comes home.
fn brought_home(scene: &str, stops: &[[f32; 2]]) -> f64 {
    let mut play = Play::of(scene);
    play.take_beam();
    play.round(stops);
    degrees(play.needle().yaw)
}

#[test]
fn the_same_walk_backwards_turns_it_back_and_flat_ground_never_does() {
    let there = brought_home(SCENES[0], &[WELL, GATE]);
    let back = brought_home(SCENES[0], &[GATE, WELL]);
    assert!((there + back).abs() < 4.0, "{there} {back}");
    assert!(there < -25.0 && back > 25.0);
    let flat = brought_home(SCENES[1], &[WELL, GATE, HIVES, OAK]);
    assert!(flat.abs() < 1e-3, "{flat}");
}

#[test]
fn a_way_nobody_wrote_down_reaches_the_gold_ledge() {
    // Home across the orchard from the hives, leaving the long walk half way.
    let mut play = Play::of(SCENES[0]);
    play.take_beam();
    play.press("4");
    play.round(&[WELL, GATE, HIVES, [1.5, 10.0]]);
    play.press("e");
    assert_eq!(
        play.var("reached"),
        "Gold",
        "{}",
        degrees(play.needle().yaw)
    );
    assert_eq!(play.var("guess"), "Gold");
    assert!(play.cross("Gold"));
    let far = |[x, z]: [f32; 2]| [x * 1.25, z * 1.25];
    // The short walk twice, kept wide, is another way to the same place.
    let twice = brought_home(
        SCENES[0],
        &[far(WELL), far(GATE), [-5.0, 0.0], far(WELL), far(GATE)],
    );
    assert!((-78.0..-56.0).contains(&twice), "{twice}");
}

#[test]
fn on_flat_ground_only_the_ledge_it_began_at_can_be_reached() {
    let mut play = Play::of(SCENES[1]);
    play.take_beam();
    play.round(&[WELL, GATE]);
    play.press("e");
    assert_eq!(play.var("reached"), "White");
    assert!(play.cross("White"));
    let mut play = Play::of(SCENES[1]);
    play.take_beam();
    play.round(&[WELL, GATE]);
    play.press("e");
    assert!(!play.cross("Red"), "there is no bridge to it");
}

#[test]
fn a_ball_turns_it_the_other_way() {
    let small = |[x, z]: [f32; 2]| [x * 0.62, z * 0.62];
    let turned = brought_home(SCENES[2], &[WELL, GATE].map(small));
    assert!((20.0..40.0).contains(&turned), "{turned}");
}

#[test]
fn a_game_closed_half_way_round_goes_on_where_it_was() {
    let whole = brought_home(SCENES[0], &[WELL, [-15.0, -2.0], GATE]);
    let project = orchard(SCENES[0]);
    let mut first = Play::new(project.clone(), None);
    first.take_beam();
    first.go(WELL, 2.2);
    // Somewhere on the way to the gate, off every landmark.
    first.go([-15.0, -2.0], 2.2);
    first.wait(WRITE_EVERY as usize + 5);
    let (at, needle) = (first.pose("Player").translation, first.needle());
    let path = first.app.world().non_send::<Engine>().save_path.clone();
    drop(first);
    let save = blockloom_core::save::read(&path).expect("it was written");
    std::fs::remove_file(&path).ok();
    let mut second = Play::new(project.clone(), Some(save.clone()));
    assert!(second.pose("Player").translation.distance(at) < 0.05);
    let now = second.needle();
    assert_eq!(now.holder, second.id("Player"));
    assert!((now.yaw - needle.yaw).abs() < 1e-3, "{now:?} {needle:?}");
    second.round(&[GATE]);
    let turned = degrees(second.needle().yaw);
    assert!((turned - whole).abs() < 4.0, "{turned} {whole}");

    // The same places mean nothing on other ground.
    let mut other = project;
    other.world.geometry.radius = 13.0;
    let third = Play::new(other, Some(save));
    assert!(third.pose("Player").translation.distance(at) > 5.0);
}

#[test]
fn trunks_and_hedges_keep_their_distance() {
    let mut play = Play::of(SCENES[0]);
    let start = play.pose("Player").translation;
    let trunk = (1..40)
        .map(|n| play.pose(&format!("Trunk {n}")).translation)
        .min_by(|a, b| a.distance(start).total_cmp(&b.distance(start)))
        .unwrap();
    let mut least = f64::MAX;
    for _ in 0..240 {
        let at = play.pose("Player").translation;
        let (way, far) = play.ground().way(at.to_array(), trunk.to_array()).unwrap();
        play.step(way.map(|v| (v / far) as f32));
        let (ground, feet) = (play.ground(), f64::from(at.y) - 0.9);
        let here = ground.place(at.to_array(), 0.0).at;
        let gap = (ground.things().iter().zip(ground.solids()))
            .filter(|(t, s)| t.body.is_none() && s.high > feet + 0.31 && s.low < feet + 1.8)
            .map(|(_, s)| s.gap(ground.space(), here).distance)
            .fold(f64::MAX, f64::min);
        least = least.min(gap);
    }
    assert!((0.345..0.45).contains(&least), "{least}");
}

#[test]
fn what_only_works_flat_says_so_and_does_nothing() {
    use blockloom_core::value::Value;
    let mut play = Play::of(SCENES[0]);
    let id = play.id("Player");
    let before = play.pose("Player").translation;
    let _ = Value::number(0.0);
    play.app
        .world_mut()
        .resource_mut::<PendingEffects>()
        .0
        .push(Effect::ApplyImpulse {
            actor: id.clone(),
            impulse: [0.0, 50.0, 0.0],
        });
    play.wait(10);
    assert!(play.pose("Player").translation.distance(before) < 1e-3);
    let said = &play.app.world().resource::<Needles>().said;
    assert!(said.iter().any(|s| s.contains("pushed about")), "{said:?}");
}

#[test]
fn going_on_to_an_ordinary_scene_gives_ordinary_physics_back() {
    let mut play = Play::of(SCENES[2]);
    assert!(play.app.world().resource::<CurvedGround>().get().is_some());
    play.press("n");
    play.wait(60);
    let engine = play.app.world().non_send::<Engine>();
    assert_eq!(engine.project.active_scene().name, SCENES[3]);
    assert!(play.app.world().resource::<CurvedGround>().get().is_none());
    // The typed garden gives the walks it knows the same ledges.
    play.take_beam();
    assert_eq!(play.var("held"), "1");
    play.round(&[WELL, GATE]);
    play.press("e");
    assert_eq!(play.var("reached"), "Red", "{}", play.var("beam aim"));
}

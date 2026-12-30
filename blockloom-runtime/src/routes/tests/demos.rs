//! The samples that show the way round, played by nobody: everyone in them
//! has to keep getting where they are going.

use super::*;

struct Demo {
    app: App,
    /// Everyone who finds their own way, and how often each has arrived.
    seen: BTreeMap<String, (u64, usize)>,
    ids: BTreeMap<String, String>,
}

impl Demo {
    fn new(sample: &str) -> Self {
        blockloom_core::init();
        let project = blockloom_core::physics::sample::build(sample, "Ways", Mode::ThreeD).unwrap();
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.vm.load(&project);
        let ids = |engine: &Engine| {
            engine
                .project
                .active_scene()
                .actors
                .iter()
                .map(|a| (a.name.clone(), a.id.clone()))
                .collect()
        };
        engine.project = project;
        let ids: BTreeMap<String, String> = ids(&engine);
        let seen = engine
            .project
            .active_scene()
            .actors
            .iter()
            .filter(|a| a.components.pathfinder().is_some())
            .map(|a| (a.name.clone(), (0, 0)))
            .collect();
        let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
        app.update();
        Self { app, seen, ids }
    }

    fn run(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.app.update();
            for (name, (last, times)) in &mut self.seen {
                let now = arrival(&self.ids[name]);
                if now > *last {
                    (*last, *times) = (now, *times + 1);
                }
                let y = feet(&self.app, &self.ids[name]).y;
                assert!(
                    y > -1.5,
                    "{name} fell to {y}, {}",
                    state(&self.ids[name]).name()
                );
            }
        }
    }

    fn press(&mut self, key: &str) {
        self.app
            .world_mut()
            .non_send_mut::<Engine>()
            .fire(Event::Key(key.into()));
    }

    fn times(&mut self) -> BTreeMap<String, usize> {
        self.seen
            .iter_mut()
            .map(|(name, (_, times))| (name.clone(), std::mem::take(times)))
            .collect()
    }

    /// Who stands east of the middle.
    fn east(&self) -> Vec<bool> {
        let x = |name| feet(&self.app, &self.ids[name]).x;
        self.seen.keys().map(|name| x(name) > 0.0).collect()
    }
}

#[test]
fn everyone_in_the_lift_tower_gets_to_every_floor() {
    let mut demo = Demo::new("lift-tower");
    demo.run(60 * 100);
    let times = demo.times();
    assert!(times.values().all(|n| *n >= 3), "{times:?}");
}

#[test]
fn the_ferry_and_the_stones_carry_everyone_over() {
    let mut demo = Demo::new("ferry-crossing");
    demo.run(60 * 100);
    let times = demo.times();
    assert!(times.values().all(|n| *n >= 2), "{times:?}");
    assert!(times["Goat"] > times["Miller"], "{times:?}");
}

#[test]
fn on_shifting_ground_they_go_round_wait_and_go_on() {
    let mut demo = Demo::new("shifting-ground");
    demo.run(60 * 40);
    let open = demo.times();
    assert!(open.values().all(|n| *n >= 2), "{open:?}");
    // With the bridge up they take the shelf.
    demo.press("b");
    demo.run(60 * 60);
    let round = demo.times();
    assert!(round.values().all(|n| *n >= 1), "{round:?}");
    // With that buried too nobody crosses, and they say why.
    demo.press("r");
    demo.run(60 * 20);
    let (sides, mut told) = (demo.east(), BTreeSet::new());
    for _ in 0..60 * 10 {
        demo.run(1);
        let stuck = |name: &&String| state(&demo.ids[*name]) == Progress::NoWay;
        told.extend(demo.seen.keys().filter(stuck).cloned());
        assert_eq!(demo.east(), sides);
    }
    let where_ = |name: &String| {
        (
            feet(&demo.app, &demo.ids[name]),
            state(&demo.ids[name]).name(),
        )
    };
    let stand: Vec<_> = demo.seen.keys().map(where_).collect();
    assert_eq!(told.len(), sides.len(), "{told:?} of {stand:?}");
    demo.press("b");
    demo.run(60 * 25);
    let again = demo.times();
    assert!(again.values().all(|n| *n >= 1), "{again:?}");
}

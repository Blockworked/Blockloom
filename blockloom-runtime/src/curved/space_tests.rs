//! Space that curves all ways, played by the game itself: keys and pointer go
//! in where a person's do, and the instrument shows what came of it.

use super::space::{CurvedSpace, pose_of};
use super::*;
use bevy::input::mouse::MouseMotion;
use blockloom_core::curved::free::{MoverSpec, Moves, PropSpec};
use blockloom_core::curved::kernel::volume::{
    Pose, Ray, Shape, V3, V4, Volume, about, angle, chain,
};
use blockloom_core::curved::space::{SpaceWorld, place_for};
use blockloom_core::curved::{Curve, Fills, Geometry};
use blockloom_core::physics::sample;
use blockloom_core::physics::sample::drowned_observatory::{
    INSTRUMENT, RECEIVERS, SCENES, Stop, carried, stop,
};
use blockloom_core::project::Actor;
use blockloom_core::scene::{Mode, Placement, Visual};

const PLAYER: &str = "Player";

/// A game with somebody at its keyboard and pointer.
struct Swim {
    app: App,
    held: Vec<KeyCode>,
}

impl Swim {
    fn new(project: Project, save: Option<blockloom_core::save::SaveData>) -> Self {
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.vm.load(&project);
        engine.window_focused = true;
        engine.save_path = std::env::temp_dir().join(format!(
            "space-{}-{:?}.json",
            std::process::id(),
            std::thread::current().id()
        ));
        engine.project = project;
        let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<bevy::input::touch::Touches>()
            .add_message::<MouseMotion>()
            .add_message::<bevy::window::WindowFocused>()
            .insert_resource(crate::engine::Dimension(Mode::ThreeD));
        app.world_mut()
            .spawn((Window::default(), bevy::window::PrimaryWindow));
        app.add_systems(First, crate::world::publish_sensors);
        if let Some(save) = save {
            app.world_mut().non_send_mut::<Engine>().save_data = save;
        }
        let mut swim = Self {
            app,
            held: Vec::new(),
        };
        swim.wait(20);
        swim
    }

    fn scene(scene: &str) -> Self {
        Self::new(observatory(scene), None)
    }

    fn id(&self, name: &str) -> String {
        let engine = self.app.world().non_send::<Engine>();
        let actor = engine.project.actors.iter().find(|a| a.name == name);
        actor.unwrap_or_else(|| panic!("no {name}")).id.clone()
    }

    fn world(&self) -> &SpaceWorld {
        self.app.world().resource::<CurvedSpace>().get().unwrap()
    }

    fn space(&self) -> Volume {
        *self.world().space()
    }

    fn pose(&self, name: &str) -> Pose {
        let id = self.id(name);
        *self.world().pose(&id).unwrap()
    }

    fn var(&self, name: &str) -> String {
        let engine = self.app.world().non_send::<Engine>();
        engine.variables.read("", name).as_text()
    }

    /// One tick with these keys down and the pointer moved so far.
    fn tick(&mut self, keys: &[KeyCode], pointer: [f64; 2]) {
        let world = self.app.world_mut();
        let mut all = world.resource_mut::<ButtonInput<KeyCode>>();
        all.clear();
        for key in &self.held {
            if !keys.contains(key) {
                all.release(*key);
            }
        }
        for key in keys {
            all.press(*key);
        }
        self.held = keys.to_vec();
        if pointer != [0.0; 2] {
            world.write_message(MouseMotion {
                delta: Vec2::new(pointer[0] as f32, pointer[1] as f32),
            });
        }
        self.app.update();
    }

    fn wait(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.tick(&[], [0.0; 2]);
        }
    }

    fn press(&mut self, key: KeyCode) {
        self.tick(&[key], [0.0; 2]);
        self.wait(15);
    }

    fn speed(&self) -> f64 {
        let v = self.world().movers()[&self.id(PLAYER)].velocity;
        v.iter().map(|v| v * v).sum::<f64>().sqrt()
    }

    fn grip(&self) -> f64 {
        self.world().movers()[&self.id(PLAYER)].spec.grip.into()
    }

    /// Pointer travel that turns the view toward a spot.
    fn aim(&self, to: V4) -> ([f64; 2], f64, f64) {
        let id = self.id(PLAYER);
        let me = &self.world().movers()[&id];
        let eye = self.world().view(&id).unwrap();
        let way = self.space().way(&eye, to);
        let [x, y, z] = way.along;
        let per = f64::from(me.spec.look).to_radians() / 100.0;
        let side = x.atan2(-z);
        let high = y.atan2(x.hypot(z));
        let off = (-z / way.distance.max(1e-12)).clamp(-1.0, 1.0).acos();
        let clip = |v: f64| (v / per).clamp(-90.0, 90.0);
        // With its head past the top of a turn, up and down come first.
        let side = if off > 2.6 {
            side.signum() * 0.5
        } else {
            side * high.cos()
        };
        ([clip(side), -clip(high)], off, way.distance)
    }

    /// Swims straight for a spot. Returns how near it got.
    fn go(&mut self, to: V4, within: f64, fast: bool) -> f64 {
        let (mut best, mut stuck) = (f64::MAX, 0);
        while stuck < 90 {
            let (pointer, off, far) = self.aim(to);
            if far < within {
                return far;
            }
            stuck = if far < best - 0.005 { 0 } else { stuck + 1 };
            best = best.min(far);
            // It drifts on for a while once nothing is pressed.
            let coasts = self.speed() / self.grip();
            let keys: &[KeyCode] = match (off < 0.12, fast && far > 4.0) {
                (true, true) => &[KeyCode::KeyW, KeyCode::ShiftLeft],
                (true, false) if far > coasts + within * 0.5 => &[KeyCode::KeyW],
                _ => &[],
            };
            self.tick(keys, pointer);
        }
        best
    }

    /// Turns to look at a spot.
    fn face(&mut self, to: V4) {
        for _ in 0..240 {
            let (pointer, off, _) = self.aim(to);
            if off < 0.004 {
                break;
            }
            self.tick(&[], pointer);
        }
        self.wait(30);
    }

    fn holding(&self) -> bool {
        let id = self.id(PLAYER);
        self.world().movers()[&id].holding.is_some()
    }

    /// Swims up to the instrument and takes it.
    fn take(&mut self, name: &str) {
        let at = self.pose(name).at();
        self.go(at, 1.8, false);
        self.face(at);
        self.press(KeyCode::KeyE);
        assert!(self.holding(), "{name} wasn't picked up");
    }

    /// Goes past stops in turn.
    fn round(&mut self, way: &[Stop]) {
        for at in way {
            let to = stop(&self.space(), *at).at();
            let near = self.go(to, 0.25, true);
            assert!(
                near < 0.25,
                "{at:?}: {near:.2} m short, {:?}",
                self.pose(PLAYER).0
            );
        }
    }

    /// Brings what is held to where a receiver is and lets go of it there.
    fn bring(&mut self, to: V4) {
        // It is held ahead, so stop short by as much.
        let space = self.space();
        self.go(to, 2.2, false);
        for _ in 0..600 {
            let held = self.pose(INSTRUMENT).at();
            let (pointer, off, far) = self.aim(to);
            if space.distance(held, to) < 0.12 {
                break;
            }
            let key = if far > 1.72 {
                KeyCode::KeyW
            } else {
                KeyCode::KeyS
            };
            let go = off < 0.1 && (far - 1.7).abs() > 0.05;
            self.tick(if go { std::slice::from_ref(&key) } else { &[] }, pointer);
        }
        self.wait(40);
    }
}

fn observatory(scene: &str) -> Project {
    blockloom_core::init();
    let mut project = sample::build("drowned-observatory", "Swim", Mode::ThreeD).unwrap();
    let id = project
        .scenes
        .iter()
        .find(|s| s.name == scene)
        .unwrap()
        .id
        .clone();
    project.set_active_scene(&id).unwrap();
    project
}

fn degrees(space: &Volume, a: &Pose, b: &Pose) -> f64 {
    angle(space.turn_between(a, b).unwrap()).to_degrees()
}

#[test]
fn keys_and_pointer_swim_any_way_and_up_is_no_different_from_sideways() {
    for scene in SCENES {
        let mut swim = Swim::scene(scene);
        let space = swim.space();
        for at in [[0, 1, 0], [0, 0, 0], [-1, 0, 0], [0, 0, 0], [0, 0, 1]] {
            let to = stop(&space, at).at();
            // The middle has the instrument in it.
            let near = if at == [0; 3] { 1.0 } else { 0.25 };
            let got = swim.go(to, near, true);
            assert!(got < near, "{scene} {at:?}: {got}");
        }
        // The same again by the keys alone, without turning.
        let before = swim.pose(PLAYER);
        for (key, axis, sign) in [
            (KeyCode::Space, 1usize, 1.0),
            (KeyCode::KeyC, 1, -1.0),
            (KeyCode::KeyD, 0, 1.0),
            (KeyCode::KeyA, 0, -1.0),
            (KeyCode::KeyS, 2, 1.0),
        ] {
            swim.wait(120);
            let from = swim.pose(PLAYER);
            for _ in 0..20 {
                swim.tick(&[key], [0.0; 2]);
            }
            let way = space.way(&from, swim.pose(PLAYER).at()).along;
            assert!(way[axis] * sign > 0.3, "{scene} {key:?}: {way:?}");
            let aside: f64 = (0..3).filter(|i| *i != axis).map(|i| way[i].abs()).sum();
            assert!(aside < 0.02, "{scene} {key:?}: {way:?}");
        }
        assert!(degrees(&space, &before, &swim.pose(PLAYER)) < 1.0);
    }
}

#[test]
fn the_way_swum_lines_the_instrument_up_and_the_other_order_does_not() {
    for (i, scene) in SCENES.into_iter().enumerate() {
        for (amber, other) in [(&RECEIVERS[1], false), (&RECEIVERS[1], true)] {
            let mut swim = Swim::scene(scene);
            let space = swim.space();
            let home = swim.pose(INSTRUMENT);
            swim.take(INSTRUMENT);
            let way = if other { RECEIVERS[2].way } else { amber.way };
            swim.round(way);
            let to = swim.pose(&format!("{} receiver", amber.name));
            swim.bring(to.at());
            let off = degrees(&space, &swim.pose(INSTRUMENT), &to);
            // What the plan alone says this way comes to.
            let want = degrees(&space, &carried(&space, way, &to), &to);
            println!(
                "{scene}, {}: {off:.2} degrees off, {want:.2} foretold",
                if other { "other order" } else { "its order" }
            );
            assert!((off - want).abs() < 4.0, "{scene}: {off} for {want}");
            let lit = swim.var("amber") == "1";
            assert_eq!(lit, !other || i == 2, "{scene}: {off}");
            let turned = degrees(&space, &swim.pose(INSTRUMENT), &home);
            assert_eq!(turned < 1.0, i == 2, "{scene}: {turned}");
        }
    }
}

/// A scene with nothing in it but a swimmer, something to carry and maybe
/// more.
fn open_water(curve: Curve, remembers: bool, more: Vec<Actor>) -> Project {
    blockloom_core::init();
    let mut project = Project::starter("Open water", Mode::ThreeD);
    let id = project.active_scene().id.clone();
    project
        .active_scene_mut()
        .actors
        .retain(|a| a.name == PLAYER);
    let geometry = Geometry {
        curve,
        fills: Fills::Space,
        radius: 12.0,
        edge: if curve == Curve::Spherical {
            40.0
        } else {
            36.0
        },
        sight: 60.0,
        remembers,
    };
    project.open_space(&id, geometry, Moves::Fly).unwrap();
    let library = project.physics.materials.clone();
    let space = geometry.volume();
    let scene = project.active_scene_mut();
    let mut ball = Actor::new(
        INSTRUMENT,
        Visual::Cuboid {
            color: "#FFFFFF".into(),
            size: [0.3; 3],
        },
    );
    ball.components.remove("Body");
    *ball.components.placement_mut() =
        place_for(&space, &space.go([0.0, 0.0, -1.7]), &Placement::default());
    ball.components
        .insert(blockloom_core::components::ActorComponent::SpaceProp {
            prop: PropSpec {
                hold: 1.7,
                ..PropSpec::default()
            },
        });
    let id = scene.add_actor(ball);
    scene
        .add_collider(
            &id,
            blockloom_core::physics::ColliderSpec::from_look(),
            &library,
        )
        .unwrap();
    for actor in more {
        let id = scene.add_actor(actor);
        scene
            .add_collider(
                &id,
                blockloom_core::physics::ColliderSpec::from_look(),
                &library,
            )
            .unwrap();
    }
    for actor in &mut scene.actors {
        if let Some(blockloom_core::components::ActorComponent::SpaceMover { mover }) =
            actor.components.get_mut("SpaceMover")
        {
            *mover = MoverSpec {
                speed: 4.0,
                grip: 8.0,
                ..MoverSpec::default()
            };
            actor.components.placement_mut().position = [0.0; 3];
            let take = blockloom_core::blocks::InstructionKind::Verb {
                verb: "space_grab".into(),
                args: vec![],
            };
            let key = blockloom_core::blocks::InstructionKind::WhenKeyPressed { key: "e".into() };
            actor.graph.strands = vec![std::sync::Arc::new(
                blockloom_core::blocks::Strand::with_instructions(
                    0,
                    0,
                    vec![key, take]
                        .into_iter()
                        .map(blockloom_core::blocks::Instruction::new)
                        .collect::<Vec<_>>(),
                ),
            )];
        }
    }
    project
}

/// The turn a straight-sided triangle gives, from its sides alone.
fn defect(space: &Volume, [a, b, c]: [f64; 3]) -> f64 {
    let (r, k) = (space.radius(), space.sign());
    if k == 0.0 {
        return 0.0;
    }
    let (sn, cs): (fn(f64) -> f64, fn(f64) -> f64) = if k < 0.0 {
        (f64::sinh, f64::cosh)
    } else {
        (f64::sin, f64::cos)
    };
    // The corner across from `x`.
    let corner = |x: f64, y: f64, z: f64| {
        let (x, y, z) = (x / r, y / r, z / r);
        (k * (cs(x) - cs(y) * cs(z)) / (sn(y) * sn(z)))
            .clamp(-1.0, 1.0)
            .acos()
    };
    corner(a, b, c) + corner(b, c, a) + corner(c, a, b) - std::f64::consts::PI
}

/// A plane's two directions and the one it goes round.
fn planes() -> Vec<(&'static str, [V3; 3])> {
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let tilt = chain(about([0.48, 0.6, 0.64], 1.1), about([0.0, 0.8, -0.6], 0.7));
    let turn = Pose::turned(tilt);
    let t = |v: V3| {
        let p = turn.along(v);
        [p[0], p[1], p[2]]
    };
    vec![
        ("XY", [x, y, z]),
        ("XZ", [z, x, y]),
        ("YZ", [y, z, x]),
        ("tilted", [t(x), t(y), t(z)]),
    ]
}

#[test]
fn triangles_swum_in_any_plane_turn_what_is_carried_by_their_angles() {
    for curve in [Curve::Hyperbolic, Curve::Spherical, Curve::Flat] {
        for (name, [u, v, n]) in planes() {
            for back in [false, true] {
                let mut swim = Swim::new(open_water(curve, false, vec![]), None);
                let space = swim.space();
                let home = swim.pose(INSTRUMENT);
                swim.press(KeyCode::KeyE);
                assert!(swim.holding());
                let spot =
                    |a: f64, b: f64| space.go(std::array::from_fn(|i| u[i] * a + v[i] * b)).at();
                let (one, two) = (spot(8.0, 0.0), spot(3.0, 7.0));
                let stops = if back { [two, one] } else { [one, two] };
                // The corners are where it came to a stop and turned.
                let mut corners = vec![swim.pose(PLAYER).at()];
                for to in stops {
                    assert!(swim.go(to, 0.1, false) < 0.1, "{curve:?} {name}");
                    swim.wait(60);
                    corners.push(swim.pose(PLAYER).at());
                }
                assert!(swim.go(Pose::MIDDLE.at(), 0.1, false) < 0.1);
                // Looking as at first, so that its hand is where it was too.
                swim.face(home.at());
                let side = |a: usize, b: usize| space.distance(corners[a], corners[b]);
                let want = defect(&space, [side(1, 2), side(2, 0), side(0, 1)]);
                // Brought straight back to where it was, against how it was.
                let q = space.turn_between(&swim.pose(INSTRUMENT), &home).unwrap();
                let q = if q[3] < 0.0 { q.map(|v| -v) } else { q };
                let got = -2.0 * (q[0] * n[0] + q[1] * n[1] + q[2] * n[2]).atan2(q[3]);
                let want = if back { -want } else { want };
                let (got, want) = (got.to_degrees(), want.to_degrees());
                println!(
                    "{curve:?} {name} {}: {got:.2} for {want:.2}",
                    if back { "back" } else { "on" }
                );
                assert!(
                    (got - want).abs() < 0.25,
                    "{curve:?} {name}: {got} for {want}"
                );
                // And about that plane's own line, not another.
                let all = angle(q).to_degrees();
                assert!(
                    all < got.abs() + 0.25,
                    "{curve:?} {name}: {all} in all, {got} about it"
                );
                if curve == Curve::Flat {
                    assert!(all < 0.01);
                } else {
                    assert!(want.abs() > 8.0);
                }
            }
        }
    }
}

#[test]
fn straight_on_round_a_sphere_comes_home() {
    let mut swim = Swim::new(open_water(Curve::Spherical, false, vec![]), None);
    let space = swim.space();
    // Up and over, at a slant, across the far end where no chart reaches.
    let aim = space.go([3.0, 5.0, -4.0]).at();
    swim.face(aim);
    let start = swim.pose(PLAYER);
    let mut farthest: f64 = 0.0;
    let round = 2.0 * std::f64::consts::PI * space.radius();
    let id = swim.id(PLAYER);
    let gone = swim.world().movers()[&id].gone;
    while swim.world().movers()[&id].gone - gone < round {
        swim.tick(&[KeyCode::KeyW, KeyCode::ShiftLeft], [0.0; 2]);
        let pose = swim.pose(PLAYER);
        farthest = farthest.max(space.distance(start.at(), pose.at()));
        assert!(space.drift(&pose) < 1e-9);
    }
    swim.wait(1);
    let end = swim.pose(PLAYER);
    assert!(farthest > 0.995 * space.half_turn(), "{farthest}");
    assert!(
        space.distance(start.at(), end.at()) < 0.4,
        "{}",
        space.distance(start.at(), end.at())
    );
    assert!(degrees(&space, &start, &end) < 0.01);
}

#[test]
fn a_save_halfway_round_goes_on_as_if_nothing_had_happened() {
    let way = RECEIVERS[1].way;
    for scene in &SCENES[..2] {
        let project = observatory(scene);
        let mut swim = Swim::new(project.clone(), None);
        let space = swim.space();
        swim.take(INSTRUMENT);
        swim.round(&way[..7]);
        // Still moving, with the instrument in hand.
        for _ in 0..12 {
            swim.tick(&[KeyCode::KeyW], [0.0; 2]);
        }
        let id = swim.id(PLAYER);
        let (me, it) = (swim.world().movers()[&id].clone(), swim.pose(INSTRUMENT));
        let speed: f64 = me.velocity.iter().map(|v| v * v).sum::<f64>().sqrt();
        assert!(speed > 0.3, "{speed}");
        let saved = swim.app.world().non_send::<Engine>().save_data.clone();
        // Through a file, as a save goes.
        let text = serde_json::to_string(&saved).unwrap();
        let saved: blockloom_core::save::SaveData = serde_json::from_str(&text).unwrap();
        let mut again = Swim::new(project, Some(saved));
        assert!(again.holding(), "{scene}: it was in hand");
        let now = again.world().movers()[&again.id(PLAYER)].clone();
        let drift = space.distance(now.pose.at(), me.pose.at());
        assert!(drift < 1.2, "{scene}: {drift}");
        assert!(degrees(&space, &again.pose(INSTRUMENT), &it) < 2.0);
        again.round(&way[7..]);
        let to = again.pose("Amber receiver");
        again.bring(to.at());
        assert_eq!(again.var("amber"), "1", "{scene}");
    }
}

#[test]
fn what_shows_is_what_is_picked_and_what_is_in_the_way() {
    use super::picture::pointed;
    for (scene, reloaded) in SCENES.into_iter().flat_map(|s| [(s, false), (s, true)]) {
        let project = observatory(scene);
        let mut swim = Swim::new(project.clone(), None);
        if reloaded {
            // The instrument elsewhere, in hand, and all of it from a file.
            swim.take(INSTRUMENT);
            swim.round(&RECEIVERS[1].way[..2]);
            let saved = swim.app.world().non_send::<Engine>().save_data.clone();
            let text = serde_json::to_string(&saved).unwrap();
            swim = Swim::new(project, Some(serde_json::from_str(&text).unwrap()));
            assert!(swim.holding(), "{scene}");
        }
        let space = swim.space();
        swim.wait(5);
        let world = swim.world().clone();
        let engine = swim.app.world().non_send::<Engine>();
        let shown: Vec<(String, Transform)> = (engine.project.actors.iter())
            .filter_map(|a| {
                let at = swim
                    .app
                    .world()
                    .get::<Transform>(*engine.entities.get(&a.id)?)?;
                Some((a.id.clone(), *at))
            })
            .collect();
        let (mut same, mut edges, mut nothing) = (0, 0, 0);
        for (n, eye) in [[0, 0, 1], [0, 1, 0], [1, 0, 0]].into_iter().enumerate() {
            let eye = stop(&space, eye);
            for i in 0..400 {
                let y = 1.0 - 2.0 * (f64::from(i) + 0.5) / 400.0;
                let a = f64::from(i) * 2.399_963 + n as f64;
                let s = (1.0 - y * y).sqrt();
                let ahead = [s * a.cos(), y, s * a.sin()];
                let pick = pointed(
                    engine,
                    &world,
                    &eye,
                    Vec3::from_array(ahead.map(|v| v as f32)),
                    shown.iter().map(|(id, at)| (id.as_str(), at)),
                );
                // What is solid there, by sight.
                let ray = Ray::of(&eye, ahead);
                let seen = world.sight(&ray, 48.0, &|i| !world.things()[i].actor.is_empty());
                let solid =
                    (seen.first()).map(|(i, m)| (world.things()[*i].actor.clone(), m.distance));
                // And by sweeping something small along it.
                let Some((id, far)) = pick else {
                    assert!(solid.is_none(), "{scene}: {solid:?} can't be seen");
                    nothing += 1;
                    continue;
                };
                let Some((other, near)) = solid else {
                    // A mark or the instrument's pointers have no solid part.
                    continue;
                };
                if other != id {
                    // Something in front that isn't solid, or the seam of two.
                    assert!(
                        far < near + 0.02,
                        "{scene}: {id} at {far}, {other} at {near}"
                    );
                    edges += 1;
                    continue;
                }
                assert!((far - near).abs() < 1e-4, "{scene}: {far} and {near}");
                same += 1;
            }
        }
        println!(
            "{scene}, reloaded {reloaded}: {same} the same, {edges} at seams or soft, {nothing} empty"
        );
        assert!(same > 700, "{scene}: {same}");
        assert!(edges < 120, "{scene}: {edges}");
        // A swept ball stops where sight says the wall is.
        for (name, to) in [
            ("east", [1.0, 0.8, 0.05]),
            ("up", [0.8, 1.0, 0.1]),
            ("down", [0.1, -1.0, 0.8]),
        ] {
            let eye = stop(&space, [0, 0, 1]);
            let n: f64 = to.iter().map(|v| v * v).sum::<f64>().sqrt();
            let ahead: V3 = to.map(|v| v / n);
            let ray = Ray::of(&eye, ahead);
            let player = swim.id(PLAYER);
            let seen = world.sight(&ray, 10.0, &|i| world.things()[i].actor != player);
            let far = seen[0].1.distance;
            let shape = Shape::ball(0.01);
            let (share, met) =
                world
                    .solids()
                    .meets(&shape, &eye, ahead.map(|v| v * (far + 1.0)), &|i| {
                        world.things()[i].actor == player
                    });
            let swept = share * (far + 1.0);
            assert!(met.is_some(), "{scene} {name}");
            assert!(
                (swept - far).abs() < 0.03,
                "{scene} {name}: {swept} for {far}"
            );
        }
    }
}

#[test]
fn the_picture_is_told_the_same_places_the_step_has() {
    let mut swim = Swim::scene(SCENES[0]);
    swim.take(INSTRUMENT);
    swim.round(&RECEIVERS[1].way[..2]);
    let world = swim.world();
    let engine = swim.app.world().non_send::<Engine>();
    for name in [PLAYER, INSTRUMENT, "Instrument barrel", "Instrument mast"] {
        let id = swim.id(name);
        let at = swim
            .app
            .world()
            .get::<Transform>(engine.entities[&id])
            .unwrap();
        let drawn = pose_of(world, at);
        let is = world.pose(&id).unwrap();
        assert!(world.space().distance(drawn.at(), is.at()) < 1e-4, "{name}");
        assert!(degrees(world.space(), &drawn, is) < 0.01, "{name}");
    }
    // The pointers go with it, each where it is on it.
    let space = world.space();
    let way = space.way(&swim.pose(INSTRUMENT), swim.pose("Instrument barrel").at());
    assert!((way.along[2] + 0.45).abs() < 1e-6, "{:?}", way.along);
}

/// The same hands on foot.
impl Swim {
    fn height(&self, name: &str) -> f64 {
        self.space().height(self.pose(name).at())
    }

    /// Walks toward a spot, going by where it is over the ground alone.
    fn walk(&mut self, to: V4, within: f64) -> f64 {
        let (mut best, mut stuck) = (f64::MAX, 0);
        let mut far = f64::MAX;
        while stuck < 150 {
            let way = self.space().way(&self.pose(PLAYER), to).along;
            far = way[0].hypot(way[2]);
            if far < within {
                break;
            }
            stuck = if far < best - 0.01 { 0 } else { stuck + 1 };
            best = best.min(far);
            let (pointer, ..) = self.aim(to);
            let side = way[0].atan2(-way[2]);
            let keys: &[KeyCode] = if side.abs() < 0.2 {
                &[KeyCode::KeyW]
            } else {
                &[]
            };
            self.tick(keys, [pointer[0], 0.0]);
        }
        far
    }

    fn until(&mut self, what: impl Fn(&Self) -> bool) {
        for _ in 0..1500 {
            if what(self) {
                return;
            }
            self.wait(1);
        }
        panic!("it never came to that");
    }
}

#[test]
fn a_crate_goes_up_by_the_lift_and_its_keeper_on_over_the_shuttle_and_the_stairs() {
    use blockloom_core::physics::sample::freight_well::{CRATES, level};
    blockloom_core::init();
    let project = sample::build("freight-well", "Well", Mode::ThreeD).unwrap();
    let mut keeper = Swim::new(project, None);
    let space = keeper.space();
    let spot = |x: f64, y: f64, z: f64| level(&space, [x, y, z]).at();
    let it = CRATES[0].0;
    // It rests where it was put, and nobody sinks in.
    keeper.wait(60);
    let low = keeper.height(it);
    assert!((low - 0.3).abs() < 0.03, "{low}");
    assert!(
        (keeper.height(PLAYER) - 0.85).abs() < 0.03,
        "{}",
        keeper.height(PLAYER)
    );
    let at = keeper.pose(it).at();
    assert!(keeper.walk(at, 1.7) < 1.7);
    keeper.face(at);
    keeper.press(KeyCode::KeyE);
    let held = |k: &Swim| {
        let me = &k.world().movers()[&k.id(PLAYER)];
        me.holding.as_ref().is_some_and(|h| h.prop == k.id(it))
    };
    assert!(held(&keeper), "the one it looked at");
    // Wait by the lift until it is down, and get on.
    assert!(keeper.walk(spot(-2.6, 0.85, 1.9), 0.4) < 0.4);
    keeper.until(|k| k.height("Lift") > 3.0);
    keeper.until(|k| k.height("Lift") < 0.13);
    assert!(held(&keeper), "kept while waiting");
    let near = keeper.walk(spot(-3.6, 0.9, -1.2), 0.3);
    assert!(near < 0.3, "{near}");
    assert!(held(&keeper), "onto the lift with it");
    // Turned about, or the crate would catch under the ledge.
    keeper.face(spot(-3.6, 1.4, 4.0));
    assert!(
        held(&keeper),
        "and about with it: {}",
        keeper.height(PLAYER)
    );
    keeper.until(|k| k.height("Lift") > 4.89 || !held(k));
    assert!(held(&keeper), "up with it");
    keeper.wait(5);
    let high = keeper.height(PLAYER);
    assert!(high > 5.7, "carried up: {high}");
    assert!(
        keeper.height(it) > 4.2,
        "with the crate: {}",
        keeper.height(it)
    );
    // Off onto the ledge and along it to the plate.
    assert!(
        keeper.walk(spot(-3.4, 5.9, -4.3), 0.4) < 0.4,
        "{}",
        keeper.height(PLAYER)
    );
    let plate = keeper.pose("Middle plate").at();
    keeper.walk(plate, 1.35);
    keeper.face(plate);
    keeper.press(KeyCode::KeyE);
    assert!(!keeper.holding());
    keeper.wait(90);
    assert_eq!(
        keeper.var("middle plate"),
        "1",
        "{}",
        space.distance(keeper.pose(it).at(), plate)
    );
    // Over by the shuttle.
    assert!(keeper.walk(spot(3.6, 5.8, -3.6), 0.4) < 0.4);
    let across = move |k: &Swim| space.log(k.pose("Shuttle").at()).along[2];
    keeper.until(|k| across(k) > 1.0);
    keeper.until(|k| across(k) < -1.6);
    assert!(keeper.walk(spot(3.6, 5.8, -1.7), 0.3) < 0.3);
    keeper.until(|k| across(k) > 2.0);
    assert!(
        keeper.walk(spot(3.6, 5.8, 4.5), 0.4) < 0.4,
        "{}",
        keeper.height(PLAYER)
    );
    // And up the stairs to the balcony.
    assert!(
        keeper.walk(spot(-3.6, 7.8, 4.6), 0.4) < 0.4,
        "{}",
        keeper.height(PLAYER)
    );
    assert!(keeper.height(PLAYER) > 7.6, "{}", keeper.height(PLAYER));
}

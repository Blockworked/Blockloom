//! Whole characters in a headless world: physics, sight lines, routes and
//! blocks as a game runs them.

use super::*;
use blockloom_core::ai::jobs::JobSpotSpec;
use blockloom_core::blocks::{Instruction, InstructionKind as K, Strand};
use blockloom_core::components::ActorComponent;
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::{BodyKind, Physics, Visual};
use blockloom_core::value::{Evaluated, Value};

pub(super) const RATE: f32 = 60.0;

pub(super) fn dot(name: &str, at: [f32; 2]) -> Actor {
    let mut actor = Actor::new(
        name,
        Visual::Circle {
            color: "#FFFFFF".into(),
            radius: 0.3,
        },
    );
    actor.id = name.to_lowercase();
    actor.components.placement_mut().position = [at[0], at[1], 0.0];
    actor
}

pub(super) fn body(mut actor: Actor, body: BodyKind) -> Actor {
    actor.components.set_physics(Physics {
        body,
        gravity_scale: 0.0,
        ..Physics::default()
    });
    actor
}

pub(super) fn wall(name: &str, at: [f32; 2], size: [f32; 2]) -> Actor {
    let mut actor = Actor::new(
        name,
        Visual::Rect {
            color: "#888888".into(),
            size,
        },
    );
    actor.id = name.to_lowercase();
    actor.components.placement_mut().position = [at[0], at[1], 0.0];
    body(actor, BodyKind::Static)
}

pub(super) fn with(mut actor: Actor, component: ActorComponent) -> Actor {
    actor.components.insert(component);
    actor
}

pub(super) fn brain(actor: Actor, brain: BrainSpec) -> Actor {
    with(actor, ActorComponent::Brain { brain })
}

fn tagged(actor: Actor, name: &str) -> Actor {
    with(
        actor,
        ActorComponent::Custom {
            name: name.into(),
            fields: Vec::new(),
        },
    )
}

fn spot(actor: Actor, job: &str) -> Actor {
    with(
        actor,
        ActorComponent::JobSpot {
            job_spot: JobSpotSpec {
                job: job.into(),
                finished: "job done".into(),
                ..Default::default()
            },
        },
    )
}

pub(super) fn verb(name: &str, args: Vec<Value>) -> K {
    K::Verb {
        verb: name.into(),
        args,
    }
}

pub(super) fn read(name: &str, args: Vec<Value>) -> Value {
    let mut all = vec![Value::text(name)];
    all.extend(args);
    Value::op(
        blockloom_core::value::Op::from_name(blockloom_core::verbs::OPERATOR),
        all,
    )
}

pub(super) fn set(name: &str, value: Value) -> K {
    K::SetVariable {
        name: name.into(),
        value,
    }
}

/// `actor` running `body` when the world starts.
pub(super) fn runs(mut actor: Actor, body: Vec<K>) -> Actor {
    let mut kinds = vec![K::WhenStarted];
    kinds.extend(body);
    actor.graph.push_strand(Strand::with_instructions(
        0,
        0,
        kinds.into_iter().map(Instruction::new).collect::<Vec<_>>(),
    ));
    actor
}

pub(super) fn play(mode: Mode, actors: Vec<Actor>) -> App {
    play_in(mode, actors, [240.0, 240.0], 0.4)
}

/// The same on a floor of `size`, in 2D, with routes that keep `radius` off walls.
pub(super) fn play_in(mode: Mode, actors: Vec<Actor>, size: [f32; 2], radius: f32) -> App {
    blockloom_core::init();
    let mut project = Project::starter("Characters", mode);
    if mode == Mode::TwoD {
        project.world.gravity = [0.0; 3];
    }
    project.world.fixed_rate = RATE;
    project.world.navigation.agent_radius = radius;
    project.actors = actors;
    if mode == Mode::TwoD {
        // The biggest static rectangle is what routes run on.
        let mut floor = wall("Floor", [0.0, 0.0], size);
        floor.components.set_physics(Physics {
            body: BodyKind::Static,
            trigger: true,
            ..Physics::default()
        });
        project.actors.push(floor);
    }
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut engine = Engine::new(rx, mode);
    engine.vm.load(&project);
    engine.project = project;
    let mut app = crate::simulation::headless(engine, mode, true);
    app.update();
    app
}

pub(super) fn ticks(app: &mut App, count: usize) {
    for _ in 0..count {
        app.update();
    }
}

pub(super) fn entity(app: &App, id: &str) -> Entity {
    app.world().non_send::<Engine>().entities[id]
}

pub(super) fn at(app: &App, id: &str) -> Vec3 {
    app.world()
        .get::<Transform>(entity(app, id))
        .unwrap()
        .translation
}

pub(super) fn put(app: &mut App, id: &str, to: [f32; 3]) {
    let entity = entity(app, id);
    let mut entity = app.world_mut().entity_mut(entity);
    let mut pose = *entity.get::<Transform>().unwrap();
    pose.translation = to.into();
    entity.insert((pose, crate::engine::PhysicsPose(pose)));
}

pub(super) fn var(app: &App, actor: &str, name: &str) -> String {
    app.world()
        .non_send::<Engine>()
        .variables
        .read(actor, name)
        .as_text()
}

fn mind(id: &str) -> blockloom_core::ai::MindSense {
    sense::read(|s| s.npcs.minds.get(id).cloned().unwrap_or_default())
}

/// Chases what it sees, then looks where it last saw it.
fn searching(target: &str, memory: f32) -> BrainSpec {
    BrainSpec {
        target: target.into(),
        memory,
        separation: 0.0,
        tree: BehaviorNode::Selector {
            children: vec![
                BehaviorNode::Sequence {
                    children: vec![BehaviorNode::CanSeeTarget, BehaviorNode::NavigateToTarget],
                },
                BehaviorNode::GoToLastSeen,
                BehaviorNode::Idle,
            ],
        },
        ..Default::default()
    }
}

/// A guard at the origin, a hero in the open and a wall to hide behind.
fn hideout(brain_spec: BrainSpec) -> App {
    play(
        Mode::TwoD,
        vec![
            brain(dot("Guard", [0.0, 0.0]), brain_spec),
            body(dot("Hero", [5.0, 0.0]), BodyKind::Kinematic),
            wall("Wall", [7.0, 0.0], [1.0, 8.0]),
        ],
    )
}

#[test]
fn a_hidden_targets_real_place_never_changes_the_search() {
    // The same sighting, then two different hiding places behind the wall.
    let tape = |hidden: [f32; 3]| {
        let mut app = hideout(searching("Hero", 2.0));
        ticks(&mut app, 10);
        assert!(mind("guard").sees, "in the open");
        put(&mut app, "hero", hidden);
        let mut path = Vec::new();
        for _ in 0..200 {
            app.update();
            path.push(at(&app, "guard").to_array());
        }
        (path, mind("guard"))
    };
    let (a, mind_a) = tape([10.0, 3.0, 0.0]);
    let (b, mind_b) = tape([12.0, -2.0, 0.0]);
    assert_eq!(a, b);
    // It went to where the hero was, and forgot in the end.
    let last = a.last().unwrap();
    assert!(
        (last[0] - 5.0).abs() < 0.2 && last[1].abs() < 0.2,
        "{last:?}"
    );
    assert!(!mind_a.sees && mind_a.seen.is_none());
    assert_eq!(mind_a, mind_b);
}

#[test]
fn memory_runs_out_on_time_and_not_while_paused() {
    let mut app = hideout(searching("Hero", 0.5));
    ticks(&mut app, 5);
    put(&mut app, "hero", [10.0, 0.0, 0.0]);
    ticks(&mut app, 2);
    let ago = |app: &mut App| {
        app.update();
        mind("guard").seen.map(|seen| seen.ago)
    };
    let before = ago(&mut app).expect("still remembered");
    app.world_mut().non_send_mut::<Engine>().paused = true;
    ticks(&mut app, 120);
    app.world_mut().non_send_mut::<Engine>().paused = false;
    let after = ago(&mut app).expect("a pause is not time");
    assert!((after - before) * RATE <= 2.5, "{before} then {after}");
    // Half a second at 60 ticks is 30: gone within that, whatever it reached.
    ticks(&mut app, 30);
    assert!(mind("guard").seen.is_none());
    let stood = at(&app, "guard");
    ticks(&mut app, 30);
    assert_eq!(at(&app, "guard"), stood, "nothing left to search for");
}

#[test]
fn a_gone_target_is_searched_for_and_a_new_run_starts_blank() {
    let mut app = hideout(searching("Hero", 5.0));
    ticks(&mut app, 5);
    let hero = entity(&app, "hero");
    app.world_mut().despawn(hero);
    app.world_mut()
        .non_send_mut::<Engine>()
        .entities
        .remove("hero");
    ticks(&mut app, 100);
    let guard = at(&app, "guard");
    assert!((guard.x - 5.0).abs() < 0.2, "{guard}");
    assert!(mind("guard").seen.is_some());
    // Playing again remembers nothing of it.
    {
        let mut engine = app.world_mut().non_send_mut::<Engine>();
        let mut project = engine.project.clone();
        let hero = project.actor_mut("hero").unwrap();
        hero.components.placement_mut().position = [12.0, 0.0, 0.0];
        engine.project = project;
        engine.rebuild = true;
    }
    ticks(&mut app, 5);
    assert!(!mind("guard").sees && mind("guard").seen.is_none());
}

#[test]
fn old_trees_keep_their_ways() {
    // Without a step for it, nothing goes to the last place.
    let mut app = hideout(BrainSpec {
        target: "Hero".into(),
        ..Default::default()
    });
    ticks(&mut app, 5);
    put(&mut app, "hero", [10.0, 0.0, 0.0]);
    ticks(&mut app, 2);
    let stood = at(&app, "guard");
    ticks(&mut app, 60);
    assert_eq!(at(&app, "guard"), stood);
    // A tree that just navigates always knows where its target is.
    let mut app = hideout(BrainSpec {
        target: "Hero".into(),
        tree: BehaviorNode::NavigateToTarget,
        ..Default::default()
    });
    put(&mut app, "hero", [10.0, 0.0, 0.0]);
    ticks(&mut app, 300);
    assert!(at(&app, "guard").distance(Vec3::X * 10.0) < 0.3);
}

#[test]
fn forgetting_is_a_block_too() {
    let mut app = play(
        Mode::TwoD,
        vec![
            runs(
                brain(dot("Guard", [0.0, 0.0]), searching("Hero", 60.0)),
                vec![
                    K::Wait {
                        duration: Value::number(0.5),
                    },
                    set("x", read("last_seen", vec![Value::text("x")])),
                    verb("forget_last_seen", vec![Value::text("myself")]),
                    K::Wait {
                        duration: Value::number(0.1),
                    },
                    set("seconds", read("last_seen", vec![])),
                ],
            ),
            body(dot("Hero", [5.0, 0.0]), BodyKind::Kinematic),
            wall("Wall", [7.0, 0.0], [1.0, 8.0]),
        ],
    );
    ticks(&mut app, 5);
    put(&mut app, "hero", [10.0, 3.0, 0.0]);
    ticks(&mut app, 60);
    assert_eq!(var(&app, "guard", "x"), "5");
    assert_eq!(var(&app, "guard", "seconds"), "-1");
}

/// A hunter that picks from everyone called or tagged Prey.
fn hunter() -> Actor {
    brain(
        dot("Hunter", [0.0, 0.0]),
        BrainSpec {
            pick: TargetPick::NearestVisible,
            fov: 360.0,
            sight: 20.0,
            ..searching("Prey", 10.0)
        },
    )
}

#[test]
fn the_nearest_one_in_sight_is_picked_not_the_nearest() {
    let prey = |name, at| body(tagged(dot(name, at), "Prey"), BodyKind::Kinematic);
    let mut veil = wall("Veil", [0.0, 4.0], [4.0, 0.5]);
    veil.components.set_physics(Physics {
        body: BodyKind::Static,
        trigger: true,
        ..Physics::default()
    });
    let mut app = play(
        Mode::TwoD,
        vec![
            hunter(),
            prey("Near", [3.0, 0.0]),
            prey("Far", [0.0, 6.0]),
            prey("Farther", [0.0, -9.0]),
            wall("Wall", [2.0, 0.0], [0.5, 3.0]),
            veil,
        ],
    );
    ticks(&mut app, 3);
    // The wall hides the nearest; a trigger hides nothing.
    assert_eq!(mind("hunter").target, "far");
    assert!(mind("hunter").sees);
    put(&mut app, "far", [100.0, 0.0, 0.0]);
    put(&mut app, "farther", [100.0, 5.0, 0.0]);
    ticks(&mut app, 3);
    let blind = mind("hunter");
    assert_eq!((blind.target.as_str(), blind.sees), ("", false));
    assert!(blind.seen.is_some(), "it still knows where it saw one");
}

/// Where a walker ends up when it approaches the Desk through `walls`, and
/// what its blocks say of it.
fn approach(walls: Vec<Actor>, desk: [f32; 2], within: f64, seconds: f64) -> (App, String) {
    let walker = runs(
        dot("Walker", [-4.0, 0.0]),
        vec![
            verb(
                "approach",
                vec![
                    Value::text("Desk"),
                    Value::number(4.0),
                    Value::number(within),
                    Value::number(seconds),
                ],
            ),
            set("result", read("approach_result", vec![])),
            set("there", read("arrived_at", vec![Value::text("Desk")])),
        ],
    );
    let mut actors = vec![walker, dot("Desk", desk)];
    actors.extend(walls);
    let mut app = play(Mode::TwoD, actors);
    for _ in 0..600 {
        app.update();
        if !var(&app, "walker", "there").is_empty() && var(&app, "walker", "result") != "0" {
            break;
        }
    }
    let result = var(&app, "walker", "result");
    assert_eq!(
        var(&app, "walker", "there"),
        (result == "arrived").to_string()
    );
    (app, result)
}

#[test]
fn an_approach_arrives_round_a_wall() {
    let wall = wall("Wall", [0.0, 0.0], [0.5, 6.0]);
    let (app, result) = approach(vec![wall], [4.0, 0.0], 1.0, 10.0);
    assert_eq!(result, "arrived");
    let gap = at(&app, "walker").distance(at(&app, "desk"));
    assert!((0.5..=1.0).contains(&gap), "{gap}");
}

#[test]
fn an_approach_stands_beside_a_solid_desk() {
    // The desk's middle is inside its own footprint, so it stops beside it.
    let (app, result) = approach(
        vec![wall("Slab", [4.0, 0.0], [2.0, 2.0])],
        [4.0, 0.0],
        2.0,
        10.0,
    );
    assert_eq!(result, "arrived");
    assert!(at(&app, "walker").x < 3.0);
    // Closer than it can ever stand is no route, at once.
    let (app, result) = approach(
        vec![wall("Slab", [4.0, 0.0], [2.0, 2.0])],
        [4.0, 0.0],
        0.5,
        10.0,
    );
    assert_eq!(result, "no route");
    assert!(at(&app, "walker").x < -3.5);
}

#[test]
fn an_approach_that_cannot_make_it_says_why() {
    let sealed = [
        wall("Top", [6.0, 3.0], [6.0, 0.5]),
        wall("Bottom", [6.0, -3.0], [6.0, 0.5]),
        wall("Left", [3.0, 0.0], [0.5, 6.0]),
        wall("Right", [9.0, 0.0], [0.5, 6.0]),
    ];
    assert_eq!(approach(sealed.into(), [6.0, 0.0], 1.0, 10.0).1, "no route");
    let (app, result) = approach(vec![], [100.0, 0.0], 1.0, 0.5);
    assert_eq!(result, "timed out");
    let x = at(&app, "walker").x;
    assert!((x + 2.0).abs() < 0.2, "half a second at speed 4: {x}");
}

#[test]
fn already_being_there_still_takes_a_step_of_its_own() {
    let (app, result) = approach(vec![], [-3.5, 0.0], 1.0, 5.0);
    assert_eq!(result, "arrived");
    assert_eq!(at(&app, "walker").x, -4.0);
}

fn walker(speed: f64) -> Actor {
    runs(
        dot("Walker", [0.0, 0.0]),
        vec![
            verb("approach", vec![Value::text("Desk"), Value::number(speed)]),
            set("result", read("approach_result", vec![])),
        ],
    )
}

#[test]
fn losing_the_target_or_being_told_to_stop_ends_it() {
    let mut app = play(Mode::TwoD, vec![walker(1.0), dot("Desk", [5.0, 0.0])]);
    ticks(&mut app, 10);
    let desk = entity(&app, "desk");
    app.world_mut().despawn(desk);
    app.world_mut()
        .non_send_mut::<Engine>()
        .entities
        .remove("desk");
    ticks(&mut app, 5);
    assert_eq!(var(&app, "walker", "result"), "target gone");

    let stopper = runs(
        walker(1.0),
        vec![
            K::Wait {
                duration: Value::number(0.2),
            },
            verb("stop_approach", vec![]),
        ],
    );
    let mut app = play(Mode::TwoD, vec![stopper, dot("Desk", [5.0, 0.0])]);
    ticks(&mut app, 20);
    assert_eq!(var(&app, "walker", "result"), "stopped");
    let x = at(&app, "walker").x;
    ticks(&mut app, 20);
    assert_eq!(at(&app, "walker").x, x);
}

#[test]
fn being_carried_there_is_not_arriving() {
    // Something else drags the walker onto the desk every tick.
    let dragged = runs(
        walker(0.0),
        vec![K::Forever {
            body: vec![Instruction::new(K::GoTo {
                x: Value::number(5.0),
                y: Value::number(0.0),
                z: Value::number(0.0),
            })]
            .into(),
        }],
    );
    let mut app = play(Mode::TwoD, vec![dragged, dot("Desk", [5.0, 0.0])]);
    ticks(&mut app, 60);
    let state = sense::read(|s| s.npcs.approaches["walker"].state);
    assert_eq!(state.name(), "walking");
}

pub(super) fn cuboid(name: &str, at: [f32; 3], size: [f32; 3]) -> Actor {
    let mut actor = Actor::new(
        name,
        Visual::Cuboid {
            color: "#888888".into(),
            size,
        },
    );
    actor.id = name.to_lowercase();
    actor.components.placement_mut().position = at;
    actor
}

#[test]
fn under_the_balcony_is_not_on_it() {
    let mut floor = cuboid("Floor", [0.0; 3], [1.0; 3]);
    floor.components.set_visual(Visual::Plane {
        color: "#888888".into(),
        size: [30.0, 30.0],
    });
    let floor = body(floor, BodyKind::Static);
    let mut man = walker(4.0);
    man.components.set_visual(Visual::Cuboid {
        color: "#FFFFFF".into(),
        size: [0.6, 1.8, 0.6],
    });
    man.components.placement_mut().position = [-4.0, 0.9, 0.0];
    let mut app = play(
        Mode::ThreeD,
        vec![man, cuboid("Desk", [4.0, 4.0, 0.0], [1.0, 1.0, 1.0]), floor],
    );
    ticks(&mut app, 240);
    let state = sense::read(|s| s.npcs.approaches["walker"].state);
    assert_eq!(state.name(), "walking", "right below it, a floor down");
    // The same desk on its floor.
    put(&mut app, "desk", [4.0, 0.5, 0.0]);
    ticks(&mut app, 5);
    assert_eq!(var(&app, "walker", "result"), "arrived");
}

#[test]
fn a_brain_can_rank_the_errand_below_the_chase() {
    // Chases the hero it sees, and otherwise gets on with the approach.
    let mut spec = searching("Hero", 0.0);
    spec.tree = BehaviorNode::Selector {
        children: vec![
            BehaviorNode::Sequence {
                children: vec![BehaviorNode::CanSeeTarget, BehaviorNode::NavigateToTarget],
            },
            BehaviorNode::Approach,
            BehaviorNode::Idle,
        ],
    };
    let guard = |spec: BrainSpec| {
        runs(
            brain(dot("Guard", [0.0, 0.0]), spec),
            vec![
                verb(
                    "approach",
                    vec![
                        Value::text("Desk"),
                        Value::number(4.0),
                        Value::number(1.0),
                        Value::number(60.0),
                    ],
                ),
                set("result", read("approach_result", vec![])),
            ],
        )
    };
    let scene = |spec| {
        play(
            Mode::TwoD,
            vec![
                guard(spec),
                body(dot("Hero", [5.0, 0.0]), BodyKind::Kinematic),
                dot("Desk", [0.0, 6.0]),
                wall("Wall", [7.0, 0.0], [1.0, 8.0]),
            ],
        )
    };
    let mut app = scene(spec);
    ticks(&mut app, 30);
    let guard = at(&app, "guard");
    assert!(guard.x > 1.0 && guard.y.abs() < 0.2, "chasing: {guard}");
    put(&mut app, "hero", [12.0, 0.0, 0.0]);
    ticks(&mut app, 150);
    assert_eq!(var(&app, "guard", "result"), "arrived");
    // Without the step, an approach comes before everything the Brain does.
    let mut app = scene(searching("Hero", 0.0));
    ticks(&mut app, 30);
    let guard = at(&app, "guard");
    assert!(guard.y > 1.0 && guard.x.abs() < 0.2, "on its way: {guard}");
}

#[test]
fn one_loom_serves_its_workers_in_turn() {
    // Both ask on the same tick; the second works when the first is done.
    let worker = |name: &str, at: [f32; 2], priority: f64| {
        runs(
            dot(name, at),
            vec![
                verb(
                    "claim_job",
                    vec![
                        Value::text("Weaving"),
                        Value::number(priority),
                        Value::number(20.0),
                    ],
                ),
                set("claim", read("my_claim", vec![])),
                set("spot", read("job_spot", vec![Value::text("myself")])),
                verb(
                    "approach",
                    vec![read("job_spot", vec![Value::text("myself")])],
                ),
                set("went", read("approach_result", vec![])),
                verb(
                    "finish_job",
                    vec![Value::Var {
                        name: "claim".into(),
                    }],
                ),
                set("paid", read("job_finished", vec![])),
                // The same claim again is an old one now.
                verb(
                    "finish_job",
                    vec![Value::Var {
                        name: "claim".into(),
                    }],
                ),
                set("twice", read("job_finished", vec![])),
            ],
        )
    };
    let mut loom = spot(dot("Loom", [0.0, 0.0]), "weaving");
    let mut tally = Strand::with_instructions(
        0,
        0,
        vec![
            Instruction::new(K::WhenMessage {
                name: "job done".into(),
            }),
            Instruction::new(K::ChangeVariable {
                name: "cloth".into(),
                value: Value::number(1.0),
            }),
        ],
    );
    tally.x = 1;
    loom.graph.push_strand(tally);
    let mut app = play(
        Mode::TwoD,
        vec![
            worker("Ada", [-4.0, 0.0], 0.0),
            worker("Bo", [4.0, 0.0], 5.0),
            loom,
        ],
    );
    ticks(&mut app, 10);
    assert_eq!(
        sense::read(|s| s.npcs.jobs.workers["bo"].spot.clone()),
        "loom"
    );
    assert_eq!(var(&app, "ada", "claim"), Evaluated::Number(0.0).as_text());
    ticks(&mut app, 400);
    for who in ["ada", "bo"] {
        let told = |name| var(&app, who, name);
        assert_eq!(told("spot"), "loom", "{who}");
        assert_eq!(told("went"), "arrived", "{who}");
        assert_eq!(
            (told("paid"), told("twice")),
            ("true".into(), "false".into())
        );
    }
    assert_ne!(var(&app, "ada", "claim"), var(&app, "bo", "claim"));
    assert_eq!(var(&app, "loom", "cloth"), "2");
}

#[test]
fn a_character_controller_walks_its_route_against_the_world() {
    // A door shut across the only way, which the baked floor doesn't know of.
    use blockloom_core::physics::controller::CharacterControllerSpec;
    use blockloom_core::physics::motor::{CharacterMotorSpec, MotorOwner};
    let scene = |motor: bool, shut: bool| {
        let mut ground = cuboid("Ground", [0.0; 3], [1.0; 3]);
        ground.components.set_visual(Visual::Plane {
            color: "#888888".into(),
            size: [30.0, 30.0],
        });
        let mut controller = CharacterControllerSpec::for_mode(Mode::ThreeD);
        controller.center = [0.0; 3];
        let half = controller.height * 0.5;
        let mut man = with(
            walker(4.0),
            ActorComponent::CharacterController { controller },
        );
        man.components.set_visual(Visual::Capsule {
            color: "#FFFFFF".into(),
            radius: 0.3,
            height: 1.2,
        });
        man.components.placement_mut().position = [-4.0, half + 0.05, 0.0];
        if motor {
            let mut motor = CharacterMotorSpec::for_mode(Mode::ThreeD);
            motor.owner = MotorOwner::Script;
            man = with(man, ActorComponent::CharacterMotor { motor });
        }
        let mut actors = vec![
            man,
            cuboid("Desk", [4.0, 0.5, 0.0], [1.0, 1.0, 1.0]),
            body(ground, BodyKind::Static),
        ];
        if shut {
            actors.push(body(
                cuboid("Door", [0.0, 1.5, 0.0], [0.4, 3.0, 28.0]),
                BodyKind::Kinematic,
            ));
        }
        let mut app = play(Mode::ThreeD, actors);
        ticks(&mut app, 240);
        let state = sense::read(|s| s.npcs.approaches["walker"].state);
        (at(&app, "walker"), state.name())
    };
    for motor in [true, false] {
        let (stood, state) = scene(motor, false);
        assert_eq!(state, "arrived", "motor {motor}: {stood}");
        let (stood, state) = scene(motor, true);
        assert_eq!(state, "walking", "motor {motor}: {stood}");
        assert!(stood.x < -0.4, "it met the door: {stood}");
        assert!(stood.y > 0.8, "and stands on the ground: {stood}");
    }
}

#[test]
fn the_editor_is_told_what_a_character_knows_and_no_more() {
    let mut app = play(
        Mode::TwoD,
        vec![
            brain(dot("Guard", [0.0, 0.0]), searching("Hero", 10.0)),
            body(dot("Hero", [5.0, 0.0]), BodyKind::Kinematic),
            wall("Wall", [7.0, 0.0], [1.0, 8.0]),
            spot(dot("Loom", [0.0, 5.0]), "weaving"),
        ],
    );
    ticks(&mut app, 24);
    let told = |app: &App, id: &str| {
        let watch = app.world().resource::<watch::NpcWatch>();
        let one = watch.characters.iter().find(|c| c.actor == id).unwrap();
        let lines: Vec<String> = one
            .lines
            .iter()
            .map(|line| format!("{}: {}", line.label, line.text))
            .collect();
        (lines, one.last_seen)
    };
    assert_eq!(told(&app, "guard").0[0], "Target: Hero, in sight");
    assert_eq!(told(&app, "loom").0, ["Worker: Nobody"]);
    put(&mut app, "hero", [10.0, 3.0, 0.0]);
    ticks(&mut app, 24);
    let (lines, last) = told(&app, "guard");
    assert_eq!(lines[0], "Target: Hero, not in sight");
    assert!(
        lines[1].starts_with("Last seen: Hero at 5.0, 0.0, 0.0"),
        "{lines:?}"
    );
    assert_eq!(last, Some([5.0, 0.0, 0.0]));
}

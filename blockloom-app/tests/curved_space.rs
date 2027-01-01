//! A creator makes a curved world with nothing but the editor's own commands:
//! a new project, hyperbolic space, a room with ways through above and below,
//! halls up and down from it, and somebody who flies through them.

use blockloom_app::{AppHandle, Backend};
use blockloom_core::curved::kernel::volume::{Pose, Ray, V3};
use blockloom_core::curved::space::SpaceWorld;
use blockloom_core::curved::{check, motion::Steer};
use blockloom_core::physics::PhysicsPlan;
use blockloom_core::project::{self, Project};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;

struct Editor {
    backend: Backend,
    dir: PathBuf,
}

impl Editor {
    fn new(name: &str) -> Self {
        let home = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&home).ok();
        std::fs::create_dir_all(&home).unwrap();
        unsafe {
            std::env::set_var("BLOCKLOOM_DATA_DIR", home.join("data"));
        }
        let backend = Backend::start(AppHandle::new(|_| {}));
        backend
            .dispatch(
                "create_project",
                json!({"name": "Rooms", "location": home, "mode": "ThreeD"}),
            )
            .unwrap();
        Self {
            backend,
            dir: home.join("Rooms"),
        }
    }

    fn run(&self, command: &str, args: Value) -> Value {
        self.backend
            .dispatch(command, args.clone())
            .unwrap_or_else(|e| panic!("{command} {args}: {e}"))
    }

    fn refuse(&self, command: &str, args: Value) -> String {
        match self.backend.dispatch(command, args.clone()) {
            Err(why) => why,
            Ok(got) => panic!("{command} {args} went through: {got}"),
        }
    }

    fn project(&self) -> Project {
        serde_json::from_value(self.run("get_state", json!({}))["project"].clone()).unwrap()
    }
}

fn played(project: &Project) -> SpaceWorld {
    let scene = project.active_scene();
    let plan = PhysicsPlan::build(&scene.actors, scene.world.mode, &project.physics);
    SpaceWorld::new(
        &scene.world.geometry,
        &scene.actors,
        &plan,
        &project.physics.layers,
    )
}

/// How far somebody sees each way, and by which actor.
fn seen(world: &SpaceWorld, from: &Pose, along: V3) -> Option<f64> {
    let own = |i: usize| world.movers().contains_key(&world.things()[i].actor);
    let met = world.sight(&Ray::of(from, along), 30.0, &|i| !own(i));
    met.first().map(|(_, m)| m.distance)
}

#[test]
fn a_new_world_becomes_hyperbolic_rooms_over_and_under_each_other() {
    let editor = Editor::new("curved-space-rooms");
    let flat = editor.project();
    // A room needs a space first, and says how to get one.
    let why = editor.refuse("add_room", json!({"size": [4.0, 4.0, 4.0]}));
    assert!(why.contains("open-space"), "{why}");
    let why = editor.refuse("open_space", json!({"curve": "Off"}));
    assert!(why.contains("Hyperbolic"), "{why}");

    let said = editor.run(
        "open_space",
        json!({"curve": "Hyperbolic", "radius": 10.0, "edge": 24.0}),
    );
    assert!(
        said["changed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l.as_str().unwrap().contains("SpaceMover")),
        "{said}"
    );
    // The starter's floor is in the way of a room round the middle.
    let ground = editor
        .project()
        .active_scene()
        .actors
        .iter()
        .find(|a| a.name == "Ground")
        .unwrap()
        .id
        .clone();
    editor.run("remove_actor", json!({"actorId": ground}));

    let way = json!({"is": "opening", "size": [2.0, 2.0]});
    let made = editor.run(
        "add_room",
        json!({"name": "Middle", "size": [4.0, 4.0, 4.0],
            "walls": {"ceiling": way, "floor": way, "front": way}}),
    );
    assert_eq!(made["actors"].as_array().unwrap().len(), 3 + 3 * 4);
    for (name, up) in [("Upper", 9.0), ("Lower", -9.0)] {
        let side = if up > 0.0 { "floor" } else { "ceiling" };
        editor.run(
            "add_room",
            json!({"name": name, "size": [4.0, 4.0, 4.0], "at": {"offset": [0.0, up, 0.0]}, "walls": {side: way}}),
        );
        editor.run(
            "add_hall",
            json!({"name": format!("{name} shaft"), "from": {}, "to": {"offset": [0.0, up, 0.0]},
                "inside": [2.2, 2.2], "trim": [2.2, 2.2]}),
        );
    }
    // One undo takes a whole hall away, and redo brings it back.
    let count = || editor.project().active_scene().actors.len();
    let many = count();
    editor.run("undo", json!({}));
    assert_eq!(count(), many - 4);
    editor.run("redo", json!({}));
    assert_eq!(count(), many);
    let why = editor.refuse("add_room", json!({"size": [30.0, 30.0, 30.0]}));
    assert!(why.contains("make it smaller"), "{why}");
    let why = editor.refuse(
        "add_room",
        json!({"size": [4.0, 4.0, 4.0], "at": {"offset": [23.0, 0.0, 0.0]}}),
    );
    assert!(why.contains("edge"), "{why}");

    // Put the player in the middle, by its Place like any actor's.
    let project = editor.project();
    let player = project
        .active_scene()
        .actors
        .iter()
        .find(|a| a.components.space_mover().is_some())
        .unwrap()
        .id
        .clone();
    editor.run(
        "set_property",
        json!({"target": format!("actor:{player}/Place"), "path": "placement.position", "value": [0.0, 0.0, 0.0]}),
    );
    let project = editor.project();
    let wrong: Vec<_> = check::problems(&project)
        .into_iter()
        .filter(|p| !p.warning)
        .map(|p| p.message)
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");

    // Looking up shows just what looking down and ahead would: the same room,
    // the same shafts, as deep.
    let world = played(&project);
    let middle = Pose::MIDDLE;
    let (up, down) = (
        seen(&world, &middle, [0.0, 1.0, 0.0]),
        seen(&world, &middle, [0.0, -1.0, 0.0]),
    );
    assert!((up.unwrap() - 11.0).abs() < 1e-6, "{up:?}");
    assert!((down.unwrap() - 11.0).abs() < 1e-6, "{down:?}");
    assert!(
        seen(&world, &middle, [0.0, 0.0, -1.0]).is_none(),
        "out by the front"
    );
    assert!((seen(&world, &middle, [1.0, 0.0, 0.0]).unwrap() - 2.0).abs() < 1e-6);

    // And flying up the shaft by the controls gets to the upper room.
    let mut world = world;
    let rise = BTreeMap::from([(
        player.clone(),
        Steer {
            wish: [0.0, 1.0, 0.0],
            ..Steer::default()
        },
    )]);
    for _ in 0..240 {
        world.glide();
        world.step(&rise);
    }
    let height = world.space().height(world.pose(&player).unwrap().at());
    assert!(
        (height - (11.0 - 0.35)).abs() < 0.02,
        "against the upper ceiling: {height}"
    );

    // Ways are measured, and nothing changes for it.
    let names = |n: &str| {
        let project = editor.project();
        project
            .active_scene()
            .actors
            .iter()
            .find(|a| a.name.starts_with(n))
            .unwrap()
            .name
            .clone()
    };
    let (a, b) = (names("Upper ceiling"), names("Lower floor"));
    let told = editor.run("measure_space", json!({"stops": [a, b]}));
    assert!(
        (told["metres"].as_f64().unwrap() - 22.2).abs() < 1e-3,
        "{told}"
    );

    // All of it comes back from disk.
    let before = editor.project();
    editor.run("save_project", json!({}));
    let back = project::read_project_dir(&editor.dir).unwrap();
    assert_eq!(
        back.active_scene().world.geometry,
        before.active_scene().world.geometry
    );
    assert_eq!(back.active_scene().actors, before.active_scene().actors);
    // An ordinary project says nothing of any of it.
    let text = serde_json::to_string(&flat).unwrap();
    assert!(!text.contains("geometry") && !text.contains("SpaceMover"));
    std::fs::remove_dir_all(editor.dir.parent().unwrap()).ok();
}

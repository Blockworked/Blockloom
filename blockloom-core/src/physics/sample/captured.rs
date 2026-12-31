//! What two captured places are played with: a workshop whose doorway is
//! shut until its own crate stands on a plate, and an outcrop with stakes to
//! find along its path. The places themselves aren't in here. The editor
//! draws the photos, works them out and adopts what they come to when it
//! makes one of these.

use super::super::genres::{actor_at, cuboid, finish, global, num, op, start, strand, var};
use super::super::presets::PlayerPreset;
use super::gatehouse::{Works, carried};
use super::living::{join, label, read, write};
use super::ways::{courier, forever, scripts, solid, wait, when};
use crate::blocks::InstructionKind as K;
use crate::components::{ActorComponent, LightSpec};
use crate::machine::MachineSpec;
use crate::machine::kits::{self, Kit};
use crate::machine::spec::{Does, Term, Want};
use crate::nav::agent::PathfinderSpec;
use crate::project::{Project, Scene};
use crate::scene::{Mode, Visual};
use crate::sky::SkyKind;
use crate::ui::UiAnchor;
use crate::value::{Op, Value};
use glam::Vec3;
use std::sync::Arc;

/// The machine's actor.
pub const MACHINE: &str = "Shutter works";
/// The piece that has to hold the plate down.
pub const CRATE: &str = "Crate";
/// Pieces of the workshop that F picks up and puts down.
const CARRIED: [&str; 3] = [CRATE, "Carton", "Toolbox"];

fn place(name: &str, mode: Mode, at: [f32; 3], turn: f32) -> Made {
    if !mode.is_3d() {
        return Err("Captured places are 3D only".into());
    }
    let (mut project, library, player) = start(name, mode, PlayerPreset::FirstPerson3d, |scene| {
        scene.actors.retain(|a| a.name != "Ground");
        if let Some(player) = scene.actors.iter_mut().find(|a| a.name == "Player") {
            let placement = player.components.placement_mut();
            (placement.position, placement.rotation) = (at, [0.0, turn, 0.0]);
        }
    })?;
    // Real doorways are a tight fit for the stock body.
    if let Some(player) = project.active_scene_mut().actor_mut(&player)
        && let Some(mut controller) = player.components.character_controller().cloned()
    {
        (controller.radius, controller.height) = (0.28, 1.75);
        let body = ActorComponent::CharacterController { controller };
        player.components.insert(body);
    }
    Ok((project, library))
}

type Made = Result<(Project, super::super::MaterialLibrary), String>;

/// A case on the ceiling, and the light a hand under it, clear of its shadow.
fn lamp(scene: &mut Scene, name: &str, at: [f32; 3], lumens: f32) {
    let mut case = actor_at(name, cuboid("#FFF3D6", [0.7, 0.05, 0.16]), at);
    case.components.remove("Body");
    scene.add_actor(case);
    let under = [at[0], at[1] - 0.12, at[2]];
    let bare = cuboid("#FFF3D6", [0.1, 0.1, 0.1]);
    let mut light = actor_at(&format!("{name} light"), bare, under);
    for part in ["Look", "Render", "Body"] {
        light.components.remove(part);
    }
    light.components.insert(ActorComponent::Light {
        light: LightSpec {
            color: "#FFF1DC".into(),
            intensity: lumens,
            range: 12.0,
            shadows: true,
            ..LightSpec::default()
        },
    });
    scene.add_actor(light);
}

/// Tells the player what to do, and writes `board` ten times a second.
fn told(scene: &mut Scene, lines: &str, board: Vec<K>) {
    let Some(player) = scene.actors.iter_mut().find(|a| a.name == "Player") else {
        return;
    };
    let mut told = vec![K::WhenStarted];
    told.extend(label("hint", UiAnchor::TopLeft, 16.0, 16.0, 420.0, 96.0));
    told.extend(label("board", UiAnchor::TopRight, -16.0, 16.0, 300.0, 72.0));
    told.push(write("hint", Value::text(lines)));
    let mut round = board;
    round.push(wait(0.1));
    told.push(forever(round));
    player.graph.strands.push(Arc::new(strand(0, told)));
}

pub(super) fn workshop(name: &str, mode: Mode) -> Result<Project, String> {
    let (mut project, library) = place(name, mode, [-1.6, 0.95, 0.2], -90.0)?;
    global(&mut project, "errands", 0.0);
    global(&mut project, "held", 0.0);
    // Lit by its own lamps, with the sun shut out.
    project.world.lighting.illuminance = 60.0;
    project.world.lighting.ambient_brightness = 8.0;
    project.world.post.exposure_ev = 5.0;
    if let Some(held) = project.globals.iter_mut().find(|v| v.name == "held") {
        held.value = crate::value::Evaluated::Text(String::new());
    }
    let scene = project.active_scene_mut();
    let library = &library;
    lamp(scene, "Lamp", [-0.4, 2.5, 0.0], 7000.0);
    lamp(scene, "Passage lamp", [4.0, 2.5, 0.0], 3000.0);
    let root = scene.add_actor(kits::root(
        MACHINE,
        Vec3::new(1.8, 0.0, 1.9),
        MachineSpec::default(),
    ));
    let mut works = Works {
        scene,
        library,
        root: root.clone(),
        machine: MachineSpec::default(),
    };
    let w = &mut works;
    let room = w.place("Workshop floor", [0.4, 0.0, 0.4]);
    let beyond = w.place("Passage", [4.1, 0.0, -1.5]);
    let plate = w.kit(Kit::Plate { wide: 0.9 }, "Plate", [2.2, 0.0, -1.4], 0.0)?;
    if let Some(Does::Plate(spec)) = w.does(&plate) {
        spec.place.clone_from(&room);
    }
    // Behind the wall it slides along, in the passage.
    let shutter = Kit::Gate {
        wide: 1.35,
        high: 2.2,
        run: 1.4,
    };
    let shutter = w.kit(shutter, "Shutter", [3.36, 0.0, 0.7], 90.0)?;
    w.machine.wire((&plate, "on"), (&shutter, "drive"));
    w.lamp("Shutter lamp", [2.9, 2.35, 0.7], &shutter, "at:open")?;
    w.way(&room, &beyond, &[(&shutter, "open")]);
    let machine = &mut w.machine;
    machine.start = room;
    machine.goal = vec![Term::new(&beyond, "here")];
    machine.wants = vec![Want::NeverStuck, Want::Needs { part: plate }];
    machine.normalize();
    let Works { scene, machine, .. } = works;
    if let Some(slot) = (scene.actor_mut(&root)).and_then(|a| a.components.machine_mut()) {
        *slot = machine;
    }
    let state = |part: &str| read("part_state", &[part, MACHINE]);
    told(
        scene,
        "Captured workshop\nSet the crate on the plate to open the shutter, and go through.\nF picks things up and sets them down.",
        vec![write(
            "board",
            join(vec![
                Value::text("Plate: "),
                state("Plate"),
                Value::text("\nShutter: "),
                state("Shutter"),
            ]),
        )],
    );
    for (name, at) in [
        ("By the bench", [0.2, 0.02, -1.0]),
        ("By the door", [2.2, 0.02, 1.7]),
    ] {
        spot(scene, name, at);
    }
    courier(
        scene,
        library,
        ("Mechanic", "#4C97FF"),
        [1.0, 0.0, 1.7],
        &["By the bench", "By the door"],
        0.6,
        PathfinderSpec::default(),
    )?;
    Ok(finish(project, library.clone()))
}

/// Somewhere to walk to.
fn spot(scene: &mut Scene, name: &str, at: [f32; 3]) {
    let mut spot = actor_at(name, cuboid("#F2C14E", [0.3, 0.02, 0.3]), at);
    spot.components.remove("Body");
    scene.add_actor(spot);
}

const FENCE: &str = "fence";

/// Stakes to find, and the height of the ground under each in the photos.
const STAKES: [(&str, [f32; 3]); 3] = [
    ("Stake by the path", [5.6, 0.0, 3.2]),
    ("Stake at the ledge", [2.6, 0.0, -3.6]),
    ("Stake on the hill", [-4.2, 0.0, -4.0]),
];

pub(super) fn outcrop(name: &str, mode: Mode) -> Result<Project, String> {
    let (mut project, library) = place(name, mode, [-2.2, 1.6, 4.2], -60.0)?;
    global(&mut project, "errands", 0.0);
    global(&mut project, "stakes", 0.0);
    let scene = project.active_scene_mut();
    let library = &library;
    scene.world.sky.kind = SkyKind::Gradient;
    // The photos are brighter than paint, so the sun is softer.
    scene.world.lighting.illuminance = 5500.0;
    // Nobody took photos past these, so nobody gets there.
    let (edge, wide) = (7.3, 14.6 / 8.0);
    for n in 0..8 {
        let along = (n as f32 + 0.5) * wide - edge;
        for (side, at, size) in [
            ("North", [along, -edge], [wide, 0.08]),
            ("South", [along, edge], [wide, 0.08]),
            ("West", [-edge, along], [0.08, wide]),
            ("East", [edge, along], [0.08, wide]),
        ] {
            let half = [size[0] / 2.0, size[1] / 2.0];
            // Down into the ground, which slopes along it.
            let lo = [at[0] - half[0], -0.9, at[1] - half[1]];
            let hi = [at[0] + half[0], 1.5, at[1] + half[1]];
            solid(
                scene,
                library,
                &format!("{side} {FENCE} {n}"),
                "#8A6F52",
                lo,
                hi,
            )?;
        }
    }
    for (name, at) in STAKES {
        let look = Visual::Cuboid {
            color: "#E2574C".into(),
            size: [0.08, 1.2, 0.08],
        };
        let mut stake = actor_at(name, look, [at[0], at[1] + 0.6, at[2]]);
        let near = op(
            Op::Lt,
            vec![
                op(Op::from_name("DistanceTo"), vec![Value::text("Player")]),
                num(1.5),
            ],
        );
        let found = vec![
            K::ChangeVariable {
                name: "stakes".into(),
                value: num(1.0),
            },
            K::DeleteActor {
                target: Value::text(""),
            },
        ];
        scripts(
            &mut stake,
            vec![strand(
                0,
                vec![K::WhenStarted, forever(vec![when(near, found), wait(0.1)])],
            )],
        );
        scene.add_actor(stake);
    }
    let count = join(vec![
        Value::text("Stakes found: "),
        var("stakes"),
        Value::text(format!(" of {}", STAKES.len())),
    ]);
    told(
        scene,
        "Captured outcrop\nFind the three red stakes round the ledge.\nThe small boulder can be pushed.",
        vec![write("board", count)],
    );
    for (name, at) in [
        ("West end", [-5.6, 0.0, 2.6]),
        ("East end", [5.2, 0.0, 4.2]),
    ] {
        spot(scene, name, at);
    }
    courier(
        scene,
        library,
        ("Surveyor", "#EDAE49"),
        [-4.8, 0.0, 3.2],
        &["East end", "West end"],
        0.8,
        PathfinderSpec::default(),
    )?;
    Ok(finish(project, library.clone()))
}

/// Gives adopted pieces what they do in the game, once they are there.
pub fn at_work(scene: &mut Scene, sample: &str) {
    if sample != "captured-workshop" {
        return;
    }
    for name in CARRIED {
        if let Some(actor) = scene.actors.iter_mut().find(|a| a.name == name) {
            actor.graph.strands = carried(name);
        }
    }
}

/// Stands every loose actor of a captured place on the ground that `under`
/// knows, by where it stands.
pub fn on_ground(scene: &mut Scene, under: impl Fn(f32, f32) -> f32) {
    let named: Vec<&str> = (STAKES.iter().map(|s| s.0))
        .chain(["West end", "East end", "Surveyor", "Player"])
        .collect();
    for actor in &mut scene.actors {
        if named.contains(&actor.name.as_str()) || actor.name.contains(FENCE) {
            let at = &mut actor.components.placement_mut().position;
            at[1] += under(at[0], at[2]);
        }
    }
}

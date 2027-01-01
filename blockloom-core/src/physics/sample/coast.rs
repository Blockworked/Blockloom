//! A weathered coast, made dense on purpose: a cliff, arches, a railing, a
//! boardwalk and a boat with more triangles between them than the game lets
//! the graphics card hold at once. Each streams from its detail pack, and
//! collides with a simple copy of itself.

pub mod shapes;

use super::super::genres::{actor_at, cuboid, finish, num, start, strand};
use super::super::presets::PlayerPreset;
use super::super::spec::{BodyType, ColliderShape, ColliderSpec, RigidbodySpec};
use super::living::{key, label, write};
use super::ways::{forever, scripts, wait};
use crate::animation::TweenEasing;
use crate::blocks::InstructionKind as K;
use crate::components::ActorComponent;
use crate::dense::DenseSpec;
use crate::project::{Actor, Project};
use crate::resources::{INDEX_FILE, ResourceEntry, ResourceIndex};
use crate::scene::{Axis, Mode, Visual};
use crate::sky::SkyKind;
use crate::ui::UiAnchor;
use crate::value::Value;
use crate::water::{WaterKind, WaterSpec};
use shapes::{Skin, Stuff};

const DIR: &str = "assets/coast";

/// What each model is called, its file, and whether it has a simple copy.
pub const MODELS: [(&str, &str); 5] = [
    ("Cliff", "cliff"),
    ("Arches", "arches"),
    ("Railing", "railing"),
    ("Boardwalk", "boardwalk"),
    ("Boat", "boat"),
];

pub fn path(file: &str) -> String {
    format!("{DIR}/{file}.glb")
}

fn simple(file: &str) -> String {
    format!("{DIR}/{file} collision.glb")
}

/// The view from each of the number keys: where the player's feet go.
pub const PLACES: [(&str, [f32; 3]); 4] = [
    ("the boardwalk", [-20.0, 18.9, -9.5]),
    ("the arches", [9.9, 18.9, -8.2]),
    ("the railing", [0.5, 18.9, -3.4]),
    ("the overlook", [33.0, 19.5, -27.0]),
];

fn model(name: &str, file: &str, at: [f32; 3]) -> Actor {
    let visual = Visual::Model {
        path: path(file),
        tint: "#FFFFFF".into(),
        scale: [1.0; 3],
        animation: String::new(),
    };
    actor_at(name, visual, at)
}

pub(super) fn build(name: &str, mode: Mode) -> Result<Project, String> {
    if !mode.is_3d() {
        return Err("The weathered coast is 3D only".into());
    }
    let (mut project, library, _) = start(name, mode, PlayerPreset::FirstPerson3d, |scene| {
        scene.actors.retain(|a| a.name != "Ground");
        if let Some(player) = scene.actors.iter_mut().find(|a| a.name == "Player") {
            let [x, y, z] = PLACES[0].1;
            let placement = player.components.placement_mut();
            // Along the boardwalk, toward the arches.
            (placement.position, placement.rotation) = ([x, y + 1.0, z], [0.0, -90.0, 0.0]);
        }
    })?;
    // Less than half of what there is, so that it has to choose.
    project.settings.detail.gpu_mb = 48;
    project.settings.detail.cpu_mb = 32;
    let scene = project.active_scene_mut();
    scene.world.sky.kind = SkyKind::Physical;
    scene.world.lighting.light_direction = [-9.0, 11.0, 14.0];

    let mut sea = actor_at("Sea", cuboid("#FFFFFF", [1.0; 3]), [0.0; 3]);
    sea.components.remove("Look");
    let mut water = WaterSpec {
        kind: WaterKind::Ocean,
        depth: 12.0,
        ..WaterSpec::default()
    };
    water.waves.amplitude = 0.22;
    water.waves.wavelength = 14.0;
    sea.components.insert(ActorComponent::Water { water });
    scene.add_actor(sea);

    for (name, file) in MODELS {
        let boat = file == "boat";
        let at = if boat { [26.0, 0.1, 24.0] } else { [0.0; 3] };
        let mut actor = model(name, file, at);
        if boat {
            sail(&mut actor);
        }
        let id = scene.add_actor(actor);
        if boat {
            let body = RigidbodySpec {
                body_type: BodyType::Kinematic,
                ..RigidbodySpec::default()
            };
            scene.set_rigidbody(&id, body, &library)?;
        }
        let mut collider = ColliderSpec::new(ColliderShape::TriangleMesh { mesh: simple(file) });
        // A model's look is turned half about, and its collider isn't.
        collider.rotation = [0.0, 180.0, 0.0];
        scene.add_collider(&id, collider, &library)?;
    }

    let mut guide = actor_at("Guide", cuboid("#FFFFFF", [1.0; 3]), [0.0; 3]);
    guide.components.remove("Look");
    let mut words = vec![K::WhenStarted];
    words.extend(label("hint", UiAnchor::TopLeft, 16.0, 16.0, 420.0, 112.0));
    words.push(write(
        "hint",
        Value::text(
            "Weathered coast\n1 to 4 go to the boardwalk, the arches, the railing and the overlook.\nWalk up to anything: it gets finer as you come close.",
        ),
    ));
    scripts(&mut guide, vec![strand(0, words)]);
    scene.add_actor(guide);
    if let Some(player) = scene.actors.iter_mut().find(|a| a.name == "Player") {
        for (n, (_, at)) in PLACES.into_iter().enumerate() {
            let go = K::GoTo {
                x: num(at[0].into()),
                y: num(f64::from(at[1]) + 1.0),
                z: num(at[2].into()),
            };
            let strand = key(n as i32 * 240, &(n + 1).to_string(), vec![go]);
            player.graph.strands.push(std::sync::Arc::new(strand));
        }
    }
    Ok(finish(project, library))
}

/// Round and round the bay.
fn sail(boat: &mut Actor) {
    let ends = [
        ([-26.0, 0.1, 24.0], 180.0),
        ([-30.0, 0.1, 42.0], 90.0),
        ([26.0, 0.1, 42.0], 0.0),
        ([30.0, 0.1, 24.0], -90.0),
    ];
    let mut round = Vec::new();
    for (at, turn) in ends {
        let long = if f64::abs(turn) == 90.0 { 9.0 } else { 26.0 };
        round.push(K::TweenRotation {
            axis: Axis::Y,
            degrees: num(turn),
            seconds: num(4.0),
            easing: TweenEasing::default(),
        });
        round.push(K::Glide {
            seconds: num(long),
            x: num(at[0]),
            y: num(at[1]),
            z: num(at[2]),
            easing: TweenEasing::default(),
        });
        round.push(wait(0.5));
    }
    scripts(boat, vec![strand(0, vec![K::WhenStarted, forever(round)])]);
}

/// The model called `file`, as fine as `k` of the real one.
pub fn make(file: &str, k: f64) -> Vec<(Stuff, Skin)> {
    let n = |v: usize| ((v as f64 * k) as usize).max(1);
    match file {
        "cliff" => shapes::cliff_skins((n(1300), n(640)), true),
        "arches" => shapes::arches(n(11)),
        "railing" => shapes::railing((n(2400), n(12).max(6))),
        "boardwalk" => shapes::timber([n(6), n(2), n(70)]),
        _ => shapes::boat((n(420), n(150))),
    }
}

/// What the player and everything else touches instead.
fn touch(file: &str) -> Vec<(Stuff, Skin)> {
    match file {
        "cliff" => shapes::cliff_skins((230, 120), false),
        "arches" => shapes::arches(1),
        "railing" => shapes::railing((90, 4)),
        "boardwalk" => shapes::timber([1, 1, 1]),
        _ => shapes::boat((28, 18)),
    }
}

pub(super) fn files() -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = std::thread::scope(|threads| {
        let jobs: Vec<_> = (MODELS.iter())
            .map(|&(name, file)| {
                threads.spawn(move || {
                    [
                        (path(file), shapes::glb(name, &make(file, 1.0), true)),
                        (simple(file), shapes::glb(name, &touch(file), false)),
                    ]
                })
            })
            .collect();
        (jobs.into_iter())
            .flat_map(|job| job.join().expect("made of numbers alone"))
            .collect()
    });
    let mut index = ResourceIndex::default();
    for (_, file) in MODELS {
        let dense = DenseSpec {
            on: true,
            companions: vec![simple(file)],
            ..DenseSpec::default()
        };
        let entry = ResourceEntry {
            id: format!("coast-{file}"),
            role: None,
            exposure_bias: 0.0,
            dense: Some(dense),
        };
        index.resources.insert(path(file), entry);
    }
    if let Ok(text) = serde_json::to_vec_pretty(&index) {
        out.push((INDEX_FILE.to_owned(), text));
    }
    out
}

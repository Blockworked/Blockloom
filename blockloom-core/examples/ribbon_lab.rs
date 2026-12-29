//! cargo run --locked -p blockloom-core --example ribbon_lab -- /tmp/ribbon
//! Append --moving after the output directory for a turning outlet.
//! target/debug/blockloom-runtime --play /tmp/ribbon/game.pack
//!
//! F feeds one sheet through the doorway. P presses its far half, W withdraws
//! and B returns the sheet. R also resets the camera. Keys 1 to 6 change view.

#[path = "ribbon_lab/controls.rs"]
mod controls;
#[path = "common/shuttle.rs"]
mod shuttle;
#[path = "ribbon_lab/studio.rs"]
mod studio;

use blockloom_core::{
    blocks::{Instruction, InstructionKind as K, Strand},
    components::ActorComponent,
    pack::{GamePack, validate_native_physics_target},
    physics::{
        BodyType, ColliderSpec, Interpolation, RigidbodySpec, cloth::DeformableSurface,
        doorway::Side, doorway3::Doorway3,
    },
    project::{self, Actor, Project, Scene},
    scene::{Mode, Visual},
    tilemap::{ContinuousPortal, PortalMotion, RoomDoorway3, RoomFace, RoomSpec},
    value::{Op, Value},
};
use glam::Vec3;
use std::path::PathBuf;

const TOP: f32 = 1.58;
const MID: f32 = TOP - 0.475;
const START: f32 = -0.55;
const TRAVEL: f32 = 0.87;
const OFFSET: f32 = 0.60;
const EXIT: f32 = 1.35;
const OPENING: [f32; 2] = [1.30, 1.32];
const RADIUS: f32 = 0.10;
const SWIVEL: &str = "Swivel";
const SLIDE: f32 = 0.029;
const TURN: f32 = 3.5;

fn main() -> Result<(), String> {
    let out = std::env::args_os()
        .nth(1)
        .or_else(|| std::env::var_os("BLOCKLOOM_RIBBON_FIXTURES"))
        .map(PathBuf::from)
        .ok_or("Missing destination: give a new directory for the ribbon demo")?;
    blockloom_core::init();
    let moving = std::env::args_os().nth(2).is_some_and(|s| s == "--moving");
    let project = ribbon(moving)?;
    validate_native_physics_target(&project, true)?;
    let plan = project.active_scene().physics_plan(&project.physics);
    if let Some(issue) = plan.errors().next() {
        return Err(issue.message.clone());
    }
    std::fs::create_dir(&out)
        .map_err(|e| format!("Cannot create {} ({e}): choose a new folder", out.display()))?;
    let dir = project::create_project(&project, &out)?;
    let source = project::read_project_dir(&dir)?;
    let path = out.join("game.pack");
    GamePack::new(project).write(&path)?;
    let game = GamePack::read(&path)?.project;
    if game.id != source.id
        || game.default_scene != source.default_scene
        || game.active_scene != source.active_scene
        || game.scenes != source.scenes
        || game.physics != source.physics
        || game.settings != source.settings
    {
        return Err(
            "Ribbon project and pack disagree: check their saved scenes and settings".into(),
        );
    }
    println!("{}  {}", game.name, path.display());
    println!("GPUI  {}", project::project_file(&dir).display());
    println!("F feed, B return, P press, W withdraw, R home, 1-6 views");
    Ok(())
}

fn at(mut actor: Actor, position: [f32; 3]) -> Actor {
    actor.components.placement_mut().position = position;
    actor
}

fn bare(name: &str, position: [f32; 3]) -> Actor {
    let mut actor = Actor::blank(name, Mode::ThreeD);
    actor.components.remove("Look");
    at(actor, position)
}

fn script(actor: &mut Actor, steps: Vec<K>) {
    actor.graph.push_strand(Strand::with_instructions(
        actor.graph.strands.len() as i32 * 440,
        0,
        steps.into_iter().map(Instruction::new).collect::<Vec<_>>(),
    ));
}

fn key(key: &str) -> K {
    K::WhenKeyPressed { key: key.into() }
}

fn n(v: f32) -> Value {
    Value::number(f64::from(v))
}

fn rooms(scene: &mut Scene, moving: bool) -> Result<Doorway3, String> {
    let mut add = |name, pos, depth, doorway_3d| {
        let mut room = bare(name, pos);
        let spec = RoomSpec {
            size: [2.5, 2.5],
            depth,
            camera: false,
            doorway_3d,
            ..Default::default()
        };
        let bounds = spec.bounds(pos, [1.; 3], false);
        room.components.insert(ActorComponent::Room { room: spec });
        (scene.add_actor(room), bounds)
    };
    let (to, b) = add("B", [EXIT, MID, 1.25], 2.5, RoomDoorway3::default());
    let link = RoomDoorway3 {
        to,
        face: RoomFace::Right,
        to_face: RoomFace::Back,
        size: OPENING,
        continuous: Some(ContinuousPortal {
            motion: moving.then_some(PortalMotion {
                period: 8.,
                to_velocity: [SLIDE, 0., 0.],
                to_angular_velocity: [0., TURN, 0.],
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    let (_, a) = add("A", [-1.25, MID, 0.], 4., link.clone());
    Doorway3::new(a, b, &link).ok_or("Invalid doorway: check the room frames".into())
}

fn ribbon(moving: bool) -> Result<Project, String> {
    let mut project = Project::starter(
        if moving {
            "Ribbon shuttle"
        } else {
            "Ribbon test"
        },
        Mode::ThreeD,
    );
    project.physics.stamp();
    let library = project.physics.materials.clone();
    let scene = project.active_scene_mut();
    scene.actors.clear();
    scene.world.gravity = [0., -9.81, 0.];
    scene.world.fixed_rate = 60.;
    let door = rooms(scene, moving)?;
    let mut rail = bare("Rail", [START - OFFSET, 1.641, 0.]);
    controls::rail(&mut rail);
    let surface = DeformableSurface {
        target: scene.add_actor(rail),
        color: "#359FDC".into(),
        ..Default::default()
    };
    surface.validate()?;
    let origin = Vec3::new(START, TOP, 0.);
    // Aim at the centroid of a lower triangle after the full feed.
    let face = [46, 56, 57];
    if !surface.triangles().contains(&face) {
        return Err("Unexpected ribbon topology: check the probe's target face".into());
    }
    let [a, b, c] = face.map(|i| Vec3::from(surface.rest(i)));
    let end = origin + Vec3::X * TRAVEL;
    let aim = door.map(Side::A).point(end + (a + b + c) / 3.);
    let [entry, exit] = door.openings;
    let half = surface.size[0] * 0.5;
    if entry.depth(origin + Vec3::X * half) >= -surface.margin
        || entry.depth(end - Vec3::X * half) >= -surface.margin
        || entry.depth(end + Vec3::X * half) <= surface.margin
        || exit.depth(aim) >= -RADIUS
        || (aim.x - EXIT).abs() > 1e-5
        || entry.half.y <= surface.size[1] * 0.5 + surface.margin
    {
        return Err("Insufficient clearance: check both ends of the rail and probe stroke".into());
    }
    studio::stage(scene, &surface, moving);
    let mut ribbon = bare("Ribbon", origin.to_array());
    ribbon
        .components
        .insert(ActorComponent::DeformableSurface { surface });
    scene.add_actor(ribbon);

    let home = [aim.x - 0.30, aim.y, aim.z];
    let mut probe = at(
        Actor::new(
            "Probe",
            Visual::Sphere {
                color: "#FF9C32".into(),
                radius: RADIUS,
            },
        ),
        home,
    );
    let travel = if moving { 0.02 } else { 0.06 };
    controls::probe(&mut probe, home, [aim.x + travel, aim.y, aim.z]);
    let id = scene.add_actor(probe);
    scene.set_rigidbody(
        &id,
        RigidbodySpec {
            body_type: BodyType::Kinematic,
            interpolation: Interpolation::Interpolate,
            ..Default::default()
        },
        &library,
    )?;
    scene.add_collider(&id, ColliderSpec::from_look(), &library)?;
    Ok(project)
}

//! cargo run --locked -p blockloom-core --example cloth_lab -- /tmp/canvas
//! target/debug/blockloom-runtime --play /tmp/canvas/game.pack
//!
//! P presses the probe, W withdraws it, M cycles the left rail and R returns
//! the controls home. Keys 1 to 4 change view. N and D switch the lighting.

#[path = "cloth_lab/loads.rs"]
mod loads;
#[path = "cloth_lab/studio.rs"]
mod studio;

use blockloom_core::{
    animation::TweenEasing,
    blocks::{Body, Instruction, InstructionKind as K, Strand, VariableDef},
    components::ActorComponent,
    pack::GamePack,
    physics::{BodyType, ColliderSpec, Interpolation, RigidbodySpec, cloth::DeformableSurface},
    project::{self, Actor, Project, Scene},
    scene::{Mode, Visual},
    value::{Evaluated, Op, Value},
};
use glam::Vec3;
use std::path::PathBuf;

const LEFT: f32 = -0.66;
const TOP: f32 = 1.58;
const RAIL: f32 = 1.641;
const PROBE: f32 = 0.10;
const AMBER: &str = "#FF9B35";
const MINT: &str = "#67E3D1";

fn main() -> Result<(), String> {
    let out = std::env::args_os()
        .nth(1)
        .or_else(|| std::env::var_os("BLOCKLOOM_CLOTH_FIXTURES"))
        .map(PathBuf::from)
        .ok_or("Missing destination: give a new directory for the canvas demo")?;
    blockloom_core::init();
    if std::env::args_os().nth(2).is_some_and(|a| a == "--loads") {
        return loads::build(&out);
    }
    let project = canvas()?;
    let plan = project.active_scene().physics_plan(&project.physics);
    if let Some(issue) = plan.errors().next() {
        return Err(issue.message.clone());
    }
    validate_clearance(project.active_scene())?;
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
            "Canvas project and pack disagree: check their saved scenes and settings".into(),
        );
    }
    println!("{}  {}", game.name, path.display());
    println!("GPUI  {}", project::project_file(&dir).display());
    println!("P press, W withdraw, M cycle rail, R home, 1-4 views, N night, D day");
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

fn block(name: &str, color: &str, size: [f32; 3], position: [f32; 3]) -> Actor {
    at(
        Actor::new(
            name,
            Visual::Cuboid {
                color: color.into(),
                size,
            },
        ),
        position,
    )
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

fn number(n: f32) -> Value {
    Value::number(f64::from(n))
}

fn flag(name: &str, on: bool) -> K {
    K::SetVariable {
        name: name.into(),
        value: Value::op(if on { Op::True } else { Op::False }, vec![]),
    }
}

fn wait(name: &str, on: bool) -> K {
    K::WaitUntil {
        condition: Value::op(
            Op::Eq,
            vec![
                Value::Var { name: name.into() },
                Value::op(if on { Op::True } else { Op::False }, vec![]),
            ],
        ),
    }
}

fn glide(to: [f32; 3]) -> K {
    let [x, y, z] = to.map(number);
    K::Glide {
        seconds: number(2.),
        x,
        y,
        z,
        easing: TweenEasing::EaseInOut,
    }
}

// One motion strand owns each stroke, so a repeated or reversed input cannot jump the actuator.
fn controls(actor: &mut Actor, name: &str, keys: &[(&str, bool)], motion: Vec<K>) {
    actor.graph.variables.push(VariableDef {
        name: name.into(),
        value: Evaluated::Bool(false),
    });
    for &(button, on) in keys {
        script(actor, vec![key(button), flag(name, on)]);
    }
    let body: Body = motion.into_iter().map(Instruction::new).collect();
    script(actor, vec![K::WhenStarted, K::Forever { body }]);
}

fn curtain(scene: &mut Scene, x: f32, active: bool) -> Result<Vec3, String> {
    let trim = if active { AMBER } else { MINT };
    let rail_at = [x, RAIL, 0.];
    let mut rail = block(
        if active { "Rail" } else { "Reference rail" },
        trim,
        [1.17, 0.032, 0.05],
        rail_at,
    );
    if active {
        controls(
            &mut rail,
            "Move rail",
            &[("m", true), ("r", false)],
            vec![
                wait("Move rail", true),
                glide([x, RAIL, -0.08]),
                glide(rail_at),
                flag("Move rail", false),
            ],
        );
    }
    let target = scene.add_actor(rail);
    let mut surface = DeformableSurface {
        target,
        grid: [10, 10],
        size: [0.95, 0.95],
        wind: [0., 0., 0.55],
        checker: true,
        color: "#2699D5".into(),
        ..Default::default()
    };
    surface.pins = surface.top();
    surface.validate()?;
    studio::frame(scene, x, trim, &surface);

    // Aim through the centroid of a real lower face, between its three particles.
    let face = [46, 56, 57];
    if !surface.triangles().contains(&face) {
        return Err("Unexpected curtain topology: check the probe's target face".into());
    }
    let origin = Vec3::new(x, TOP, 0.);
    let [a, b, c] = face.map(|i| Vec3::from(surface.rest(i)));
    let mut canvas = bare(
        if active { "Canvas" } else { "Reference" },
        origin.to_array(),
    );
    canvas
        .components
        .insert(ActorComponent::DeformableSurface { surface });
    scene.add_actor(canvas);
    Ok(origin + (a + b + c) / 3.)
}

fn canvas() -> Result<Project, String> {
    let mut project = Project::starter("Canvas test", Mode::ThreeD);
    project.physics.stamp();
    let library = project.physics.materials.clone();
    let scene = project.active_scene_mut();
    scene.actors.clear();
    scene.world.gravity = [0., -9.81, 0.];
    scene.world.fixed_rate = 60.;
    let aim = curtain(scene, LEFT, true)?;
    curtain(scene, -LEFT, false)?;
    let home = [aim.x, aim.y, 0.30];
    let mut probe = at(
        Actor::new(
            "Probe",
            Visual::Sphere {
                color: AMBER.into(),
                radius: PROBE,
            },
        ),
        home,
    );
    controls(
        &mut probe,
        "Press",
        &[("p", true), ("w", false), ("r", false)],
        vec![
            wait("Press", true),
            glide([aim.x, aim.y, -0.06]),
            wait("Press", false),
            glide(home),
        ],
    );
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
    studio::stage(scene, &id, home);
    Ok(project)
}

// This fixture has only axis-aligned props. Check its visual clearance as well as the sphere.
fn validate_clearance(scene: &Scene) -> Result<(), String> {
    let mut bounds: Vec<(&str, Vec3, Vec3)> = Vec::new();
    for actor in &scene.actors {
        let mut center = Vec3::from(actor.placement().position);
        let half = if let Some(s) = actor.components.deformable_surface() {
            center.y -= s.size[1] * 0.5;
            Vec3::new(s.size[0] * 0.5, s.size[1] * 0.5, 0.) + Vec3::splat(s.margin)
        } else {
            match actor.visual() {
                Some(Visual::Cuboid { size, .. }) => Vec3::from(*size) * 0.5,
                Some(Visual::Sphere { radius, .. }) => Vec3::splat(*radius),
                _ => continue,
            }
        };
        for (name, at, extents) in &bounds {
            if (center - *at).abs().cmplt(half + *extents).all() {
                return Err(format!(
                    "{} overlaps {name}: separate their initial positions",
                    actor.name
                ));
            }
        }
        bounds.push((&actor.name, center, half));
    }
    Ok(())
}

//! What can't be in a curved world, said before anyone plays it.
//!
//! The rest of the engine measures flat: anything of it that would act on
//! curved ground without knowing would be wrong without a word. So this names
//! what is known to work and turns down everything else.

pub mod space;

use super::ground::{is_round_floor, shape_of};
use super::{Geometry, kernel};
use crate::components::ActorComponent;
use crate::physics::BodyType;
use crate::physics::{PhysicsPlan, PhysicsSettings};
use crate::project::{Actor, Project, Scene};
use crate::quality::Upscaler;
use crate::scene::{BodyKind, Visual};
use kernel::Outline;

/// Something about a curved scene its maker should know.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub scene: String,
    pub actor: Option<String>,
    pub message: String,
    /// Warnings don't stop Play or Build.
    pub warning: bool,
}

/// Components that mean the same on curved ground.
const KNOWN: &[&str] = &[
    "Place",
    "Look",
    "Render",
    "Rigidbody",
    "Collider",
    "CharacterController",
    "CharacterMotor",
    "PlayerCamera",
    "Camera",
    "Script",
    "Custom",
    "Material",
    "Needle",
    "Prefab",
];

struct Found<'a> {
    scene: &'a Scene,
    out: Vec<Problem>,
}

impl Found<'_> {
    fn say(&mut self, actor: Option<&Actor>, warning: bool, message: String) {
        self.out.push(Problem {
            scene: self.scene.name.clone(),
            actor: actor.map(|a| a.id.clone()),
            message: match actor {
                Some(actor) => format!("{}: {message}", actor.name),
                None => message,
            },
            warning,
        });
    }

    fn no(&mut self, actor: Option<&Actor>, message: impl Into<String>) {
        self.say(actor, false, message.into());
    }

    fn mind(&mut self, actor: Option<&Actor>, message: impl Into<String>) {
        self.say(actor, true, message.into());
    }
}

/// Everything wrong with the curved scenes of a project.
pub fn problems(project: &Project) -> Vec<Problem> {
    let mut out = Vec::new();
    for scene in &project.scenes {
        out.extend(scene_problems(project, scene));
    }
    out
}

/// The first thing that stops a project with curved scenes from running, if
/// anything does.
pub fn validate(project: &Project, native_desktop: bool) -> Result<(), String> {
    let Some(scene) = curved_scene(project) else {
        return Ok(());
    };
    if !native_desktop {
        return Err(format!(
            "{} is a curved world, which only the desktop player runs: choose a desktop target and turn off VR, or set its Geometry to Off",
            scene.name
        ));
    }
    if crate::pack::has_native_physics(project) {
        return Err("Curved worlds can't share a game with continuous portals or cloth: move them into a project of their own".into());
    }
    match problems(project).into_iter().find(|p| !p.warning) {
        Some(problem) => Err(format!("{}: {}", problem.scene, problem.message)),
        None => Ok(()),
    }
}

/// The first scene whose ground isn't the ordinary engine's.
pub fn curved_scene(project: &Project) -> Option<&Scene> {
    project.scenes.iter().find(|s| s.world.geometry.is_on())
}

/// What is wrong with one scene, if it is curved.
pub fn scene_problems(project: &Project, scene: &Scene) -> Vec<Problem> {
    let geometry = scene.world.geometry;
    let mut found = Found {
        scene,
        out: Vec::new(),
    };
    if !geometry.is_on() {
        for actor in &scene.actors {
            if actor.components.needle().is_some() {
                found.no(
                    Some(actor),
                    "a Needle only keeps its direction on a curved world's ground: set the scene's Geometry to Flat, Spherical or Hyperbolic",
                );
            }
            space::strays(&mut found, actor);
        }
        return found.out;
    }
    world(&mut found, project, &geometry);
    if geometry.is_space() {
        space::scene(&mut found, project, &geometry);
        return found.out;
    }
    for actor in &scene.actors {
        components(&mut found, actor);
        place(&mut found, actor, &geometry);
    }
    solids(&mut found, &project.physics, &geometry);
    found.out
}

fn world(found: &mut Found, project: &Project, geometry: &Geometry) {
    let world = &found.scene.world;
    if !world.mode.is_3d() {
        found.no(
            None,
            "Geometry curves 3D scenes only: switch the scene to 3D or set Geometry to Off",
        );
    }
    let space = geometry.space();
    if geometry.is_space() {
        space::limits(found, geometry);
    } else if f64::from(geometry.edge) > space.limit() {
        found.no(
            None,
            format!(
                "The ground can't go {} m from the middle at this radius: set Edge to {:.1} or less",
                geometry.edge,
                space.limit() - 0.05
            ),
        );
    }
    if space.is_sphere() && f64::from(geometry.sight) > 2.0 * space.half_turn() {
        found.no(
            None,
            format!(
                "Sight goes round this ball more than once: set it to {:.1} or less",
                2.0 * space.half_turn() - 0.05
            ),
        );
    }
    if project.multiplayer.enabled {
        found.no(
            None,
            "Curved worlds are for one player: turn off multiplayer in Project settings",
        );
    }
    if project.living.enabled {
        found.no(
            None,
            "The living world plans its routes on flat ground: turn it off to use Geometry",
        );
    }
    if world.gravity[0] != 0.0 || world.gravity[2] != 0.0 {
        found.no(
            None,
            "Things only fall straight down in a curved world: set gravity's X and Z to 0",
        );
    }
    if world.lighting.ray_tracing.enabled {
        found.no(
            None,
            "Ray tracing looks along flat rays: turn it off for a curved world",
        );
    }
    if project.settings.quality.upscaler != Upscaler::Spatial {
        found.mind(None, "Temporal upscaling can smear here, since the picture is bent anew each frame: use the Spatial upscaler");
    }
    if world.post.motion_blur.enabled {
        found.mind(
            None,
            "Motion blur can't tell how things move here: turn it off",
        );
    }
    let [x, _, z] = world.lighting.light_direction;
    if !geometry.is_space() && (x != 0.0 || z != 0.0) {
        found.mind(None, "The sun casts shadows only from straight overhead (0, 1, 0): a slanted one only tints faces");
    }
}

fn components(found: &mut Found, actor: &Actor) {
    for component in actor.components.iter() {
        let name = component.name();
        let why = match component {
            ActorComponent::Body { physics }
                if physics.body == BodyKind::None && !physics.trigger =>
            {
                continue;
            }
            ActorComponent::Body { .. } => {
                "the older Body component doesn't know curved ground: give it a Collider instead"
            }
            // Every player preset brings one, and the controller moves it.
            ActorComponent::Rigidbody { rigidbody }
                if rigidbody.body_type == BodyType::Kinematic
                    && actor.components.character_controller().is_some() =>
            {
                continue;
            }
            ActorComponent::Rigidbody { .. } => {
                "nothing tumbles or rides on curved ground yet: remove its Rigidbody and keep the Collider"
            }
            ActorComponent::Parent { parent, .. } if parent.is_empty() => continue,
            ActorComponent::Parent { .. } => {
                "nothing can hang off another actor on curved ground: detach it from its parent"
            }
            _ if KNOWN.contains(&name) => continue,
            ActorComponent::SpaceMover { .. } | ActorComponent::SpaceProp { .. } => {
                space::strays(found, actor);
                continue;
            }
            _ => {
                found.no(
                    Some(actor),
                    format!("{name} works on flat ground only: remove it or set the scene's Geometry to Off"),
                );
                continue;
            }
        };
        found.no(Some(actor), why);
    }
    let parts = &actor.components;
    if parts.needle().is_some() {
        if parts.character_controller().is_some() {
            found.no(
                Some(actor),
                "a walker can't be a Needle too: put the Needle on what it carries",
            );
        }
        if parts.colliders().count() != 1 {
            found.no(
                Some(actor),
                "a Needle needs exactly one Box collider, so it can be laid down",
            );
        }
    }
    if let Some(spec) = parts.character_controller() {
        if spec.center[0] != 0.0 || spec.center[2] != 0.0 {
            found.no(
                Some(actor),
                "center its CharacterController over the actor: only the height may be offset",
            );
        }
        if spec.up != [0.0, 1.0, 0.0] {
            found.no(
                Some(actor),
                "up is always up in a curved world: set the controller's Up to 0, 1, 0",
            );
        }
    }
    match actor.visual() {
        Some(
            Visual::Cuboid { .. }
            | Visual::Plane { .. }
            | Visual::Model { .. }
            | Visual::Capsule { .. }
            | Visual::Sphere { .. },
        )
        | None => {}
        Some(_) => found.no(
            Some(actor),
            "only boxes, planes, models, capsules and balls can be drawn on curved ground: change its look",
        ),
    }
}

fn place(found: &mut Found, actor: &Actor, geometry: &Geometry) {
    let pose = actor.placement();
    if pose.rotation[0].abs() > 1e-3 || pose.rotation[2].abs() > 1e-3 {
        found.no(
            Some(actor),
            "things stand upright on curved ground: turn it about Y only",
        );
    }
    let [x, _, z] = pose.position;
    let out = x.hypot(z);
    if out > geometry.edge {
        found.no(
            Some(actor),
            format!("it is {out:.1} m from the middle, past the edge at {} m: move it in or widen the edge", geometry.edge),
        );
    }
    if is_round_floor(actor)
        && let Some(Visual::Plane { size, .. }) = actor.visual()
        && (size[0] - size[1]).abs() > 1e-3
    {
        found.mind(
            Some(actor),
            "a Plane is a round floor here, as wide as its longer side",
        );
    }
}

fn solids(found: &mut Found, settings: &PhysicsSettings, geometry: &Geometry) {
    let scene = found.scene;
    let space = geometry.space();
    let plan = PhysicsPlan::build(&scene.actors, scene.world.mode, settings);
    for planned in &plan.colliders {
        let Some(actor) = scene.actor(&planned.actor) else {
            continue;
        };
        let round = is_round_floor(actor);
        match shape_of(&planned.shape, planned.position, planned.rotation, round) {
            Err(why) => found.no(
                Some(actor),
                format!("\"{}\" can't stand on curved ground: {why}", planned.name),
            ),
            Ok((outline, _)) => {
                // A floor of its own may reach over the far side of a ball.
                let fits = match outline {
                    Outline::Disc { radius } if round => radius <= space.half_turn(),
                    _ => true,
                };
                if let Some(why) = outline.trouble(&space)
                    && !(round && fits)
                {
                    found.no(
                        Some(actor),
                        format!("it {why}: make it smaller or the radius bigger"),
                    );
                }
            }
        }
    }
}

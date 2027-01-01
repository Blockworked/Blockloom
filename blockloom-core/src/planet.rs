//! Planets in a project: a list of them the whole project shares, and the
//! `Planet` component that stands one in a scene. What a planet is, and all
//! its maths, is `blockloom-planet`.

pub mod sense;

use crate::components::ActorComponent;
use crate::project::{Actor, Project, Scene};
use crate::scene::Mode;
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub use blockloom_planet as kernel;
pub use blockloom_planet::doc::Planet;
pub use blockloom_planet::edit::{Change, Edit, Edits, lay};

/// Most planets in one scene.
pub const MOST_IN_SCENE: usize = 4;

/// How a planet is in a scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, Schema)]
pub enum Stands {
    /// Its middle is where its actor is. It can be walked on and dug, and it
    /// pulls.
    #[default]
    Here,
    /// Where its motion puts it round the scene's first planet, only to look
    /// at.
    Sky,
}

/// One planet of the project, standing in a scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct PlanetSpec {
    /// The planet's body id, from the project's list of planets.
    pub body: String,
    pub stands: Stands,
    /// Keeps what was dug and raised while playing for the next time.
    pub saves: bool,
}

impl Default for PlanetSpec {
    fn default() -> Self {
        Self {
            body: String::new(),
            stands: Stands::default(),
            saves: true,
        }
    }
}

/// A body id nothing else has.
pub fn new_body() -> String {
    format!("body-{}", uuid::Uuid::new_v4().simple())
}

pub fn find<'a>(project: &'a Project, body: &str) -> Option<&'a Planet> {
    project.planets.iter().find(|p| p.body == body)
}

/// The actors of a scene that are planets, in scene order.
pub fn in_scene(scene: &Scene) -> impl Iterator<Item = (&Actor, &PlanetSpec)> {
    of_actors(&scene.actors)
}

pub fn of_actors(actors: &[Actor]) -> impl Iterator<Item = (&Actor, &PlanetSpec)> {
    (actors.iter()).filter_map(|a| a.components.planet().map(|p| (a, p)))
}

/// Whether any scene has a planet, so an older player has to refuse.
pub fn used(project: &Project) -> bool {
    project.scenes.iter().any(|s| in_scene(s).next().is_some())
}

/// Everything that keeps the project's planets from being played, as Play
/// and Build see it.
pub fn troubles(project: &Project) -> Vec<String> {
    let mut all = Vec::new();
    let mut bodies = BTreeSet::new();
    for planet in &project.planets {
        if !bodies.insert(&planet.body) {
            all.push(format!(
                "Two planets have the body id of {}: remove one of them",
                planet.name
            ));
        }
        if let Some(why) = kernel::check::stops(planet) {
            all.push(format!("{}: {why}", planet.name));
        }
    }
    for scene in &project.scenes {
        scene_troubles(project, scene, &mut all);
    }
    all
}

fn scene_troubles(project: &Project, scene: &Scene, all: &mut Vec<String>) {
    let here: Vec<_> = in_scene(scene).collect();
    if here.is_empty() {
        return;
    }
    let mut say = |actor: &Actor, what: &str| {
        all.push(format!("{} in {}: {what}", actor.name, scene.name));
    };
    if scene.world.mode != Mode::ThreeD {
        say(here[0].0, "planets are 3D: use a 3D scene");
        return;
    }
    if here.iter().all(|(_, p)| p.stands == Stands::Sky) {
        say(
            here[0].0,
            "a planet in the sky needs one to stand on: set one of them to Here",
        );
    }
    if here.len() > MOST_IN_SCENE {
        say(
            here[MOST_IN_SCENE].0,
            "a scene holds up to 4 planets: take one out of it",
        );
    }
    let mut placed: Vec<(&Actor, glam::DVec3, f64)> = Vec::new();
    let mut seen = BTreeSet::new();
    for (actor, spec) in here {
        let Some(planet) = find(project, &spec.body) else {
            say(
                actor,
                "its planet isn't in the project: pick one in Planets",
            );
            continue;
        };
        if !seen.insert(&spec.body) {
            say(
                actor,
                "this planet is in the scene twice: copy the planet first",
            );
        }
        let pose = actor.placement();
        if actor.parent().is_some() || pose.scale != 1.0 || pose.stretch != [1.0; 3] {
            say(
                actor,
                "a planet stands on its own: take it off its parent and set its scale and stretch to 1",
            );
        }
        if spec.stands == Stands::Here {
            let at = glam::Vec3::from(pose.position).as_dvec3();
            for (other, there, radius) in &placed {
                if at.distance(*there) < radius + planet.radius {
                    say(
                        actor,
                        &format!("it runs into {}: move one of them", other.name),
                    );
                }
            }
            placed.push((actor, at, planet.radius));
        }
    }
    // A star system moves them by itself, and says what it lacks.
    let goes = !crate::celestial::used(project);
    for (actor, spec) in in_scene(scene).filter(|_| goes) {
        let mut body = spec.body.as_str();
        let mut chain = vec![body];
        while let Some(planet) = find(project, body)
            && !planet.motion.around.is_empty()
        {
            body = &planet.motion.around;
            if !in_scene(scene).any(|(_, p)| p.body == body) {
                say(
                    actor,
                    "what it goes round isn't in the scene: add that planet too",
                );
                break;
            }
            if chain.contains(&body) {
                say(
                    actor,
                    "it goes round itself: change what one of them goes round",
                );
                break;
            }
            chain.push(body);
        }
    }
    for actor in &scene.actors {
        let portal = actor
            .components
            .room()
            .is_some_and(|r| r.doorway_3d.continuous.is_some());
        if portal || actor.components.deformable_surface().is_some() {
            say(
                actor,
                "continuous portals and cloth need one gravity everywhere: keep them in a scene without planets",
            );
        }
    }
}

/// What a project may hold but not play yet, such as a planet half made.
pub fn validate(project: &Project) -> Result<(), String> {
    if !used(project) {
        return Ok(());
    }
    if project.checkpoint.is_some() {
        return Err("Checkpoint rooms cannot hold planets: take the Planet off its actor".into());
    }
    match troubles(project).into_iter().next() {
        Some(why) => Err(why),
        None => Ok(()),
    }
}

/// An actor standing a planet in a scene, with its north pole at the origin
/// of the scene so the ground is where things already are.
pub fn actor_for(planet: &Planet) -> Actor {
    let mut actor = Actor::blank(&planet.name, Mode::ThreeD);
    actor.components.placement_mut().position = [0.0, -(planet.radius as f32), 0.0];
    actor.components.insert(ActorComponent::Planet {
        planet: PlanetSpec {
            body: planet.body.clone(),
            ..PlanetSpec::default()
        },
    });
    actor
}

/// An actor standing a planet so that the ground at a latitude and
/// longitude is at the scene's origin, with north towards -Z.
pub fn actor_standing(planet: &Planet, at: [f64; 2], ground: &kernel::Ground) -> Actor {
    let up = kernel::sphere::from_lat_lon(at);
    let (east, north) = kernel::sphere::ground_axes(up);
    // Takes the planet's own axes to the scene's.
    let back =
        glam::DMat3::from_cols_array_2d(&[east.to_array(), up.to_array(), (-north).to_array()]);
    let turn = glam::DQuat::from_mat3(&back.transpose()).normalize();
    let mut actor = actor_for(planet);
    let high = planet.radius + ground.height(up);
    actor.components.placement_mut().position = [0.0, -(high as f32), 0.0];
    actor.components.placement_mut().rotation = degrees(turn.as_quat());
    actor
}

fn degrees(turn: glam::Quat) -> [f32; 3] {
    let (x, y, z) = turn.to_euler(glam::EulerRot::XYZ);
    [x, y, z].map(f32::to_degrees)
}

/// Puts an actor on a planet's ground: metres north and east of the scene's
/// origin along it, `up` metres over it and upright there.
pub fn on_ground(
    actor: &mut Actor,
    planet: &Actor,
    ground: &kernel::Ground,
    [north, east, up]: [f64; 3],
) {
    let stands = planet.placement();
    let middle = glam::Vec3::from(stands.position).as_dvec3();
    let [x, y, z] = stands.rotation.map(|d| f64::from(d).to_radians());
    let turn = glam::DQuat::from_euler(glam::EulerRot::XYZ, x, y, z);
    let over = -middle;
    let far = over.length();
    // Along the ground, not straight on.
    let flat = glam::DVec3::new(east, 0.0, -north);
    let angle = flat.length() / far;
    let side = flat.normalize_or_zero();
    let way = (over / far) * angle.cos() + side * angle.sin();
    let local = turn.inverse() * way;
    let high = ground.radius() + ground.height(local.to_array().into()) + up;
    let lean = glam::DQuat::from_rotation_arc(over / far, way).normalize();
    let place = actor.components.placement_mut();
    place.position = (middle + way * high).as_vec3().to_array();
    place.rotation = degrees(lean.as_quat());
}

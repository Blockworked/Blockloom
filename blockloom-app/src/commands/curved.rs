//! Commands for scenes whose ground or whole space curves.

use super::lock;
use super::physics::edit;
use crate::AppHandle;
use crate::state::SharedState;
use blockloom_core::curved::free::{MoverSpec, Moves};
use blockloom_core::curved::kernel::Way;
use blockloom_core::curved::kernel::volume::{Pose, angle};
use blockloom_core::curved::rooms::{Room, SIDES, Wall, hall};
use blockloom_core::curved::setup::{Finish, stands};
use blockloom_core::curved::space::placed;
use blockloom_core::curved::{Curve, Geometry, check, route};
use blockloom_core::project::{Actor, Project, Scene};
use blockloom_core::scene::Placement;
use serde_json::{Value, json};

const NO_PROJECT: &str = "No project is open: open or create one on the Dashboard";

/// What is wrong with the curved scenes of a project, for the Problems list.
pub(super) fn troubles(project: &Project) -> Vec<(&'static str, String)> {
    let mut found = check::problems(project);
    found.sort_by_key(|p| p.warning);
    found
        .into_iter()
        .map(|p| {
            let severity = if p.warning { "warning" } else { "error" };
            (severity, format!("{}: {}", p.scene, p.message))
        })
        .collect()
}

/// A stop of a walk: an actor by id or name, or `[x, z]` on the map.
fn stop(scene: &Scene, value: &Value) -> Result<[f64; 2], String> {
    if let Some(name) = value.as_str() {
        let actor = (scene.actors.iter())
            .find(|a| a.id == name)
            .or_else(|| scene.actors.iter().find(|a| a.name == name));
        let actor = actor.ok_or_else(|| {
            format!(
                "There is no actor called \"{name}\" here: name one of this scene's, or give [x, z]"
            )
        })?;
        let [x, _, z] = actor.placement().position;
        return Ok([x, z].map(f64::from));
    }
    match value.as_array().map(Vec::as_slice) {
        Some([x, z]) => x.as_f64().zip(z.as_f64()).map(|(x, z)| [x, z]),
        _ => None,
    }
    .ok_or_else(|| "A stop is an actor's name or [x, z]: check the list".to_string())
}

/// `measure-walk`: how long a walk over curved ground is, and how far it
/// turns whatever is carried along. Changes nothing.
pub(crate) fn measure_walk(
    state: &SharedState,
    stops: Vec<Value>,
    start: Option<f64>,
) -> Result<Value, String> {
    let s = lock(state)?;
    let scene = s.project().ok_or(NO_PROJECT)?.active_scene();
    let at = (stops.iter())
        .map(|one| stop(scene, one))
        .collect::<Result<Vec<_>, _>>()?;
    // A needle at the first stop says where the walk starts pointing.
    let needle = (scene.actors.iter())
        .filter(|a| a.components.needle().is_some())
        .find(|a| {
            let [x, _, z] = a.placement().position;
            at.first()
                .is_some_and(|p| (f64::from(x) - p[0]).hypot(f64::from(z) - p[1]) < 0.5)
        })
        .map(|a| f64::from(a.placement().rotation[1]));
    let found = route::forecast(&scene.world.geometry, &at, start.or(needle).unwrap_or(0.0))?;
    let mut out = json!(found);
    out["says"] = json!(format!(
        "{:.1} m. Anything carried along turns {:.1} degrees to the {} and ends at bearing {:.1}.",
        found.length,
        found.turned.abs(),
        if found.turned < 0.0 { "right" } else { "left" },
        found.bearing,
    ));
    Ok(out)
}

/// Where something new goes: typed numbers, or beside an actor.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub(crate) struct Spot {
    /// As a Place has it.
    position: [f32; 3],
    /// Degrees, as a Place has them.
    rotation: [f32; 3],
    /// An actor to start from, by name or id, in place of the two above.
    from: String,
    /// Metres right, up and ahead of there.
    offset: [f64; 3],
}

impl Spot {
    fn pose(&self, scene: &Scene) -> Result<Pose, String> {
        let space = scene.world.geometry.volume();
        let at = if self.from.is_empty() {
            placed(
                &space,
                &Placement {
                    position: self.position,
                    rotation: self.rotation,
                    ..Placement::default()
                },
            )
        } else {
            stands(scene, named(scene, &self.from)?)
        };
        let [right, up, ahead] = self.offset;
        Ok(space.travel(&at, [right, up, -ahead]))
    }
}

fn named<'a>(scene: &'a Scene, name: &str) -> Result<&'a Actor, String> {
    (scene.actors.iter())
        .find(|a| a.id == name)
        .or_else(|| scene.actors.iter().find(|a| a.name == name))
        .ok_or_else(|| {
            format!("There is no actor called \"{name}\" here: name one of this scene's")
        })
}

fn curved_space(scene: &Scene) -> Result<(), String> {
    if scene.world.geometry.is_space() {
        Ok(())
    } else {
        Err("This scene is ordinary flat 3D: run open-space on it first".into())
    }
}

/// `open-space`: makes the open scene fill hyperbolic, spherical or flat
/// space, with somebody in it who can go any way. One undo puts it back.
pub(crate) fn open_space(
    state: &SharedState,
    app: &AppHandle,
    curve: Curve,
    radius: Option<f32>,
    edge: Option<f32>,
    sight: Option<f32>,
    walks: bool,
) -> Result<Value, String> {
    if curve == Curve::Off {
        return Err(
            "Choose Hyperbolic, Spherical or Flat: Off is what the scene is without this".into(),
        );
    }
    let changed = edit(state, app, None, |project| {
        let id = project.active_scene().id.clone();
        let stock = Geometry::default();
        let radius = radius.unwrap_or(stock.radius);
        let geometry = Geometry {
            curve,
            radius,
            edge: edge.unwrap_or(radius * 2.0),
            sight: sight.unwrap_or(radius * 4.0),
            ..stock
        };
        project.open_space(&id, geometry, if walks { Moves::Walk } else { Moves::Fly })
    })?;
    Ok(json!({ "changed": changed }))
}

/// What `add-room` and `add-hall` dress their walls in.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub(crate) struct Dress {
    color: String,
    material: Option<blockloom_core::material::SurfaceMaterial>,
    lamp: f32,
}

fn build(
    state: &SharedState,
    app: &AppHandle,
    name: &str,
    dress: Dress,
    room: impl FnOnce(&Scene) -> Result<Room, String>,
) -> Result<Value, String> {
    let name = name.trim();
    let made = edit(state, app, None, |project| {
        let library = project.physics.materials.clone();
        let scene = project.active_scene_mut();
        curved_space(scene)?;
        let room = room(scene)?;
        let finish = Finish {
            color: dress.color,
            material: dress.material,
            lamp: dress.lamp,
        };
        scene.add_room(
            if name.is_empty() { "Room" } else { name },
            &room,
            &finish,
            &library,
        )
    })?;
    Ok(json!({ "actors": made }))
}

/// `add-room`: six walls that fit in this space, with ways through them.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_room(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    at: Spot,
    size: [f64; 3],
    thick: Option<f64>,
    walls: std::collections::BTreeMap<String, Wall>,
    dress: Dress,
) -> Result<Value, String> {
    build(state, app, &name, dress, |scene| {
        let mut room = Room::new(at.pose(scene)?, size, thick.unwrap_or(0.2));
        for (side, wall) in walls {
            let i = (SIDES.iter().position(|s| *s == side)).ok_or_else(|| {
                format!(
                    "A room has no side called \"{side}\": use {}",
                    SIDES.join(", ")
                )
            })?;
            room.walls[i] = wall;
        }
        Ok(room)
    })
}

/// `add-hall`: a straight hall between two actors or spots.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_hall(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    from: Spot,
    to: Spot,
    inside: [f64; 2],
    trim: [f64; 2],
    thick: Option<f64>,
    dress: Dress,
) -> Result<Value, String> {
    build(state, app, &name, dress, |scene| {
        let space = scene.world.geometry.volume();
        let (from, to) = (from.pose(scene)?, to.pose(scene)?);
        hall(
            &space,
            &from,
            to.at(),
            [0.0, 1.0, 0.0],
            inside,
            trim,
            thick.unwrap_or(0.2),
        )
    })
}

/// `add-traveller`: a player or something scripted that goes through this
/// space, and the input actions it needs.
pub(crate) fn add_traveller(
    state: &SharedState,
    app: &AppHandle,
    name: String,
    at: Spot,
    mover: MoverSpec,
) -> Result<Value, String> {
    let id = edit(state, app, None, |project| {
        let mut mover = mover;
        mover.normalize();
        let scene = project.active_scene_mut();
        curved_space(scene)?;
        let at = at.pose(scene)?;
        let name = if name.trim().is_empty() {
            "Traveller"
        } else {
            name.trim()
        };
        let id = scene.add_traveller(name, mover, &at);
        project.settings.input.add_player_actions();
        project.settings.input.add_roll_action();
        Ok(id)
    })?;
    Ok(json!({ "actor": id }))
}

/// `measure-space`: the straight way from one actor to the next, and how
/// something carried along all of them ends up turned. Changes nothing.
pub(crate) fn measure_space(state: &SharedState, stops: Vec<String>) -> Result<Value, String> {
    let s = lock(state)?;
    let scene = s.project().ok_or(NO_PROJECT)?.active_scene();
    curved_space(scene)?;
    if stops.len() < 2 {
        return Err("Name two actors or more, in the order they are passed".into());
    }
    let space = scene.world.geometry.volume();
    let all = (stops.iter())
        .map(|name| Ok(stands(scene, named(scene, name)?)))
        .collect::<Result<Vec<_>, String>>()?;
    let start = all[0];
    let mut carried = start;
    let mut legs = Vec::new();
    let mut length = 0.0;
    for (i, to) in all.iter().enumerate().skip(1) {
        let way = space.way(&carried, to.at());
        if way.way == Way::Every {
            return Err(format!(
                "{} and {} are at opposite ends of the sphere, so no way between them is the straight one: put a stop between them",
                stops[i - 1],
                stops[i]
            ));
        }
        // As whoever stands at the leg's start has it.
        let own = space.way(&all[i - 1], to.at()).along;
        legs.push(json!({
            "from": stops[i - 1],
            "to": stops[i],
            "metres": way.distance,
            "right": own[0],
            "up": own[1],
            "ahead": -own[2],
        }));
        length += way.distance;
        carried = space.travel(&carried, way.along);
    }
    let last = all[all.len() - 1];
    let degrees = |a: &Pose, b: &Pose| space.turn_between(a, b).map(|q| angle(q).to_degrees());
    let turned = degrees(&carried, &start);
    let against = degrees(&carried, &last);
    let mut says = format!("{length:.2} m.");
    if let Some(turned) = turned {
        says += &format!(
            " Something carried along is {turned:.1} degrees turned against how it set out"
        );
        if let Some(against) = against {
            says += &format!(
                ", and {against:.1} degrees against {}",
                stops[stops.len() - 1]
            );
        }
        says += ".";
    }
    Ok(json!({
        "legs": legs,
        "metres": length,
        "turned": turned,
        "turnedAgainstLast": against,
        "says": says,
    }))
}

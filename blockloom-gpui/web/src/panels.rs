//! Apply the native actor tree and inspector commands to the active browser scene.
use blockloom_core::{
    components::ActorComponent,
    physics::{ComponentId, ConstraintId},
    project::{Actor, Project},
    scene::Visual,
    wire::from_wire,
};
use document_core::graph::new_id;
use serde_json::Value;

const MISSING: &str = "Actor missing: select an actor in this scene";
const UNSUPPORTED: &str = "Unsupported property: choose a transform or render setting";
const RANGE: &str = "Value outside the web editor range: enter a smaller number";

pub(super) fn edit(
    project: &mut Project,
    selected: &mut String,
    (name, args): (&str, Value),
) -> Result<(), String> {
    let text = |key: &str| {
        args[key]
            .as_str()
            .ok_or_else(|| format!("Missing {key}: retry the actor edit"))
    };
    if matches!(name, "add_actor" | "duplicate_actor") && project.actors.len() >= 128 {
        return Err("Scene full: remove an actor before adding another".into());
    }
    let three_d = project.world.mode.is_3d();
    match name {
        "add_actor" => {
            let mut actor = match text("shape")? {
                "Cuboid" if three_d => Actor::new(
                    "Box",
                    Visual::Cuboid {
                        color: "#4C97FF".into(),
                        size: [1.; 3],
                    },
                ),
                "Sphere" if three_d => Actor::new(
                    "Sphere",
                    Visual::Sphere {
                        color: "#FFAB19".into(),
                        radius: 0.5,
                    },
                ),
                "Capsule" if three_d => Actor::new(
                    "Capsule",
                    Visual::Capsule {
                        color: "#59C059".into(),
                        radius: 0.4,
                        height: 1.,
                    },
                ),
                "Plane" if three_d => Actor::new(
                    "Plane",
                    Visual::Plane {
                        color: "#687C94".into(),
                        size: [4., 4.],
                    },
                ),
                "Rect" if !three_d => Actor::new(
                    "Square",
                    Visual::Rect {
                        color: "#4C97FF".into(),
                        size: [60., 60.],
                    },
                ),
                "Circle" if !three_d => Actor::new(
                    "Ball",
                    Visual::Circle {
                        color: "#FFAB19".into(),
                        radius: 30.,
                    },
                ),
                _ => return Err("Unsupported actor: choose a shape from this scene".into()),
            };
            if three_d {
                actor.components.placement_mut().position[1] = 1.;
            }
            *selected = project.add_actor(actor);
        }
        "duplicate_actor" => {
            let mut copy = project.actor(text("actorId")?).ok_or(MISSING)?.clone();
            copy.id = new_id();
            for part in copy.components.iter_mut() {
                match part {
                    ActorComponent::Constraint { constraint } => {
                        constraint.id = ConstraintId::generate();
                    }
                    ActorComponent::CharacterController { controller } => {
                        controller.id = ComponentId::generate();
                    }
                    ActorComponent::CharacterMotor { motor } => {
                        motor.id = ComponentId::generate();
                    }
                    _ => {}
                }
            }
            // Leave room for the numeric suffix added by the scene.
            while copy.name.encode_utf16().count() > 146 {
                copy.name.pop();
            }
            let mut ids = blockloom_core::blocks::IdMap::new();
            for strand in &mut copy.graph.strands {
                strand.id = new_id();
            }
            copy.graph.walk_instructions_mut(&mut |ins| {
                let fresh = new_id();
                ids.insert(std::mem::replace(&mut ins.id, fresh.clone()), fresh);
            });
            for value in &mut copy.graph.floating_values {
                value.id = new_id();
            }
            for note in &mut copy.graph.comments {
                note.id = new_id();
                note.attached_to = note
                    .attached_to
                    .as_ref()
                    .and_then(|id| ids.get(id).cloned());
            }
            *selected = project.add_actor(copy);
        }
        "select_actor" => {
            selected.clone_from(&project.actor(text("actorId")?).ok_or(MISSING)?.id);
        }
        "rename_actor" => {
            let label = text("name")?.trim();
            if label.encode_utf16().count() > 150 || label.chars().any(|c| c.is_ascii_control()) {
                return Err("Invalid actor name: use up to 150 printable characters".into());
            }
            project.rename_actor(text("actorId")?, label)?;
        }
        "remove_actor" => {
            let id = text("actorId")?;
            if project.actors.len() <= 1 {
                return Err("Last actor: add another before deleting this one".into());
            }
            if !project.remove_actor(id) {
                return Err(MISSING.into());
            }
            if selected == id {
                selected.clone_from(&project.actors[0].id);
            }
        }
        "move_actor" if text("parent")?.is_empty() => {
            project.move_actor(text("actorId")?, "", text("before")?)?;
        }
        "add_component" if text("type")? == "Render" => {
            let actor = project.actor_mut(text("actorId")?).ok_or(MISSING)?;
            if !actor.components.contains("Render") {
                actor.components.set_visible(true);
            }
        }
        "set_property" => {
            let (id, kind) = text("target")?
                .strip_prefix("actor:")
                .and_then(|s| s.split_once('/'))
                .ok_or(UNSUPPORTED)?;
            let actor = project.actor_mut(id).ok_or(MISSING)?;
            let value = &args["value"];
            let number = |max: f32| -> Result<f32, String> {
                let n = from_wire::<f32>(value.clone())?;
                if n.abs() <= max {
                    Ok(n)
                } else {
                    Err(RANGE.into())
                }
            };
            let components = &mut actor.components;
            match (kind, text("path")?) {
                ("Place", "placement.position.0") => {
                    components.placement_mut().position[0] = number(1e6)?
                }
                ("Place", "placement.position.1") => {
                    components.placement_mut().position[1] = number(1e6)?
                }
                ("Place", "placement.position.2") if three_d => {
                    components.placement_mut().position[2] = number(1e6)?
                }
                ("Place", "placement.rotation.0") if three_d => {
                    components.placement_mut().rotation[0] = number(1e6)?
                }
                ("Place", "placement.rotation.1") if three_d => {
                    components.placement_mut().rotation[1] = number(1e6)?
                }
                ("Place", "placement.rotation.2") => {
                    components.placement_mut().rotation[2] = number(1e6)?
                }
                ("Place", "placement.scale") => components.placement_mut().scale = number(1000.)?,
                ("Place", "placement.stretch") => {
                    let stretch = from_wire::<[f32; 3]>(value.clone())?;
                    if !stretch.iter().all(|n| n.abs() <= 1000.) {
                        return Err(RANGE.into());
                    }
                    components.placement_mut().stretch = stretch;
                }
                ("Render", "layer") => {
                    let layer = from_wire::<i32>(value.clone())?;
                    if !(-32767..=32767).contains(&layer) {
                        return Err(RANGE.into());
                    }
                    components.set_layer(layer);
                }
                ("Render", "visible") => components.set_visible(from_wire(value.clone())?),
                _ => return Err(UNSUPPORTED.into()),
            }
        }
        _ => return Err("Unsupported actor edit: choose a scene command".into()),
    }
    Ok(())
}

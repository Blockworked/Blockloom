//! Which ordinary settings of an actor a match reads and writes, and no
//! others. Everything goes through the same checks as a change by hand.

use blockloom_core::motions::{current, same};
use blockloom_core::physics::joints::{ConstraintKind, ConstraintSpec, Motor, MotorMode};
use blockloom_core::physics::material::{MaterialBody, MaterialRef};
use blockloom_core::physics::plan::PlannedMaterial;
use blockloom_core::physics::{BodyType, ColliderSpec, MassSource, PhysicsPlan, RigidbodySpec};
use blockloom_core::project::{Actor, Project};
use blockloom_core::scene::Mode;
use blockloom_motion::direct::{Ground, Mix};
use blockloom_motion::example::{Follows, Prop, Put};
use blockloom_motion::{Quantity, Recipe};
use serde_json::Value;

const GONE: &str =
    "The prop of this example isn't in the project any more: pick another in its settings";

pub(super) fn actor<'a>(project: &'a Project, prop: &Prop) -> Result<&'a Actor, String> {
    let scene = project.scene(&prop.scene).ok_or(GONE)?;
    let own = scene.actors.iter().find(|a| a.id == prop.actor);
    own.ok_or_else(|| GONE.into())
}

fn hinge(actor: &Actor) -> Option<&ConstraintSpec> {
    let mut all = actor.components.constraints();
    all.find(|c| c.enabled && c.kind == ConstraintKind::Hinge)
}

fn solid(actor: &Actor) -> Vec<&ColliderSpec> {
    let all = actor.components.colliders();
    all.filter(|c| c.enabled && !c.trigger).collect()
}

/// Whether a match can play this prop at all, and if not what it needs.
pub(super) fn fits(project: &Project, prop: &Prop, follows: Follows) -> Result<(), String> {
    let own = actor(project, prop)?;
    let name = &own.name;
    let body = own
        .components
        .rigidbody()
        .filter(|b| b.body_type == BodyType::Dynamic)
        .ok_or_else(|| format!("{name} isn't moved by physics: give it a Dynamic Rigidbody"))?;
    if own.parent().is_some() {
        return Err(format!("{name} hangs off another actor: take it off first"));
    }
    if !body.use_gravity {
        return Err(format!("Gravity is off for {name}: switch it on first"));
    }
    if follows == Follows::Height {
        if solid(own).is_empty() {
            return Err(format!("{name} has nothing to land on: give it a Collider"));
        }
        return Ok(());
    }
    let hinge = hinge(own).ok_or_else(|| {
        format!("{name} has no hinge to turn about: add a Constraint of the kind Hinge")
    })?;
    let scene = project.scene(&prop.scene).ok_or(GONE)?;
    let other = scene.actors.iter().find(|a| a.id == hinge.target);
    let moves = other.and_then(|a| a.components.rigidbody());
    if moves.is_some_and(|b| b.body_type == BodyType::Dynamic) {
        return Err(format!(
            "What {name} hangs on moves as well, and only one thing at a time can be matched: hang it on something that stays"
        ));
    }
    if hinge.motor.mode == MotorMode::Velocity {
        return Err(format!(
            "The hinge of {name} is driven at a speed: set its motor to Off or Position first"
        ));
    }
    Ok(())
}

/// What the prop has now.
pub(super) fn now(project: &Project, prop: &Prop, follows: Follows) -> Result<Recipe, String> {
    let own = actor(project, prop)?;
    let body = own.components.rigidbody().cloned().unwrap_or_default();
    let mut out = Recipe::new();
    match follows {
        Follows::Height => {
            let bounce = match planned(project, prop, &prop.actor) {
                Some(PlannedMaterial::Three(m)) => m.bounciness,
                Some(PlannedMaterial::Two(m)) => m.bounciness,
                None => 0.0,
            };
            out.insert(Quantity::Bounce, f64::from(bounce));
            out.insert(Quantity::Drag, f64::from(body.linear_damping));
            out.insert(Quantity::Gravity, f64::from(body.gravity_scale));
        }
        Follows::Turn => {
            let motor = hinge(own).map(|h| h.motor).unwrap_or_default();
            let on = motor.mode == MotorMode::Position;
            let pull = |v: f32| if on { f64::from(v) } else { 0.0 };
            out.insert(Quantity::Stiffness, pull(motor.stiffness));
            out.insert(Quantity::Damping, pull(motor.damping));
            out.insert(Quantity::Rest, pull(motor.target));
            out.insert(Quantity::SpinDrag, f64::from(body.angular_damping));
            if let MassSource::Explicit { mass } = body.mass {
                out.insert(Quantity::Mass, f64::from(mass));
            }
        }
    }
    Ok(out)
}

/// The surface of an actor's first solid collider, as the game gets it.
fn planned(project: &Project, prop: &Prop, actor: &str) -> Option<PlannedMaterial> {
    let scene = project.scene(&prop.scene)?;
    let plan = PhysicsPlan::build(&scene.actors, project.world.mode, &project.physics);
    let mut all = plan.colliders.iter();
    all.find(|c| c.actor == actor && c.enabled && !c.trigger)
        .map(|c| c.material)
}

/// What a prop lands on, and how the two bouncinesses make one.
pub(super) fn ground(project: &Project, prop: &Prop, on: &str) -> Ground {
    use blockloom_core::physics::material::CombineMode;
    match (
        planned(project, prop, &prop.actor),
        planned(project, prop, on),
    ) {
        (Some(PlannedMaterial::Three(own)), Some(PlannedMaterial::Three(other))) => Ground {
            bounce: f64::from(other.bounciness),
            mix: match own.bounce_combine.resolve(other.bounce_combine) {
                CombineMode::Average => Mix::Average,
                CombineMode::Minimum => Mix::Lower,
                CombineMode::Multiply => Mix::Times,
                CombineMode::Maximum => Mix::Higher,
            },
        },
        (_, Some(PlannedMaterial::Two(other))) => Ground {
            bounce: f64::from(other.bounciness),
            mix: Mix::Higher,
        },
        _ => Ground::default(),
    }
}

/// Every setting that differs between two versions of one thing.
fn differs(before: &Value, after: &Value, at: String, out: &mut Vec<(String, Value, Value)>) {
    // Which kind of mass it is and how much go together.
    if at == "mass" {
        if before != after {
            out.push((at, before.clone(), after.clone()));
        }
    } else if let (Value::Object(a), Value::Object(b)) = (before, after) {
        let keys = a.keys().chain(b.keys().filter(|k| !a.contains_key(*k)));
        for key in keys {
            let at = if at.is_empty() {
                key.clone()
            } else {
                format!("{at}.{key}")
            };
            let of = |v: &serde_json::Map<String, Value>| v.get(key).cloned().unwrap_or_default();
            differs(&of(a), &of(b), at, out);
        }
    } else if !(before.is_null() && after.is_object()) {
        if !same(before, after) {
            out.push((at, before.clone(), after.clone()));
        }
    } else {
        differs(&Value::Object(Default::default()), after, at, out);
    }
}

/// Puts a recipe on the prop and says which fields that changed.
pub(super) fn put(
    project: &mut Project,
    prop: &Prop,
    follows: Follows,
    recipe: &Recipe,
) -> Result<Vec<Put>, String> {
    let own = actor(project, prop)?.clone();
    let mode = project.world.mode;
    let mut body = own.components.rigidbody().cloned().unwrap_or_default();
    let mut puts = Vec::new();
    let mut note = |component: &str, id: &str, before: Value, after: Value| {
        let mut all = Vec::new();
        differs(&before, &after, String::new(), &mut all);
        puts.extend(all.into_iter().map(|(field, before, after)| Put {
            component: component.into(),
            id: id.into(),
            field,
            before,
            after,
        }));
    };
    let json = |v: serde_json::Result<Value>| v.map_err(|e| e.to_string());
    let get = |q: Quantity| recipe.get(&q).map(|v| *v as f32);

    let was: RigidbodySpec = body.clone();
    for (q, field) in [
        (Quantity::Drag, &mut body.linear_damping),
        (Quantity::Gravity, &mut body.gravity_scale),
        (Quantity::SpinDrag, &mut body.angular_damping),
    ] {
        *field = get(q).unwrap_or(*field);
    }
    if let Some(mass) = get(Quantity::Mass) {
        body.mass = MassSource::Explicit { mass };
    }
    let library = project.physics.materials.clone();
    let scene = project.scene_mut(&prop.scene).ok_or(GONE)?;
    if body != was {
        scene.set_rigidbody(&own.id, body, &library)?;
        let after = scene.actors.iter().find(|a| a.id == own.id);
        let after = after.and_then(|a| a.components.rigidbody()).ok_or(GONE)?;
        let both = [&was, after].map(serde_json::to_value);
        let [before, after] = both;
        note("Rigidbody", "", json(before)?, json(after)?);
    }

    let turns = [Quantity::Stiffness, Quantity::Damping, Quantity::Rest];
    if follows == Follows::Turn && turns.iter().any(|q| recipe.contains_key(q)) {
        let was = hinge(&own).ok_or("It has no hinge any more: add one first")?;
        let mut next = was.clone();
        if was.motor.mode != MotorMode::Position {
            // One that was off pulled and held back with nothing.
            next.motor = Motor {
                mode: MotorMode::Position,
                target: 0.0,
                stiffness: 0.0,
                damping: 0.0,
                max_force: 0.0,
            };
        }
        for (q, field) in [
            (Quantity::Stiffness, &mut next.motor.stiffness),
            (Quantity::Damping, &mut next.motor.damping),
            (Quantity::Rest, &mut next.motor.target),
        ] {
            *field = get(q).unwrap_or(*field);
        }
        scene.set_constraint(next, &library)?;
        let after = scene.actors.iter().find(|a| a.id == own.id);
        let after = after.and_then(hinge).ok_or(GONE)?;
        let [before, after] = [was, after].map(serde_json::to_value);
        note("Constraint", &was.id.0, json(before)?, json(after)?);
    }

    if let Some(bounce) = get(Quantity::Bounce) {
        match mode {
            Mode::ThreeD => {
                for was in solid(&own) {
                    let mut next = was.clone();
                    next.material_overrides.bounciness = Some(bounce);
                    scene.set_collider(next.clone(), &library)?;
                    let [before, after] = [was, &next].map(serde_json::to_value);
                    note("Collider", &was.id.0, json(before)?, json(after)?);
                }
            }
            Mode::TwoD => {
                for id in materials(&own, project)? {
                    let all = &mut project.physics.materials.materials;
                    let Some(def) = all.iter_mut().find(|m| m.id == id) else {
                        continue;
                    };
                    let before = serde_json::to_value(&*def);
                    if let MaterialBody::Two { material } = &mut def.body {
                        material.bounciness = bounce;
                    }
                    def.body.validate()?;
                    let after = serde_json::to_value(&*def);
                    note("Material", &id, json(before)?, json(after)?);
                }
            }
        }
    }
    Ok(puts)
}

/// The materials a flat prop has to itself. In 2D bounciness is theirs.
fn materials(own: &Actor, project: &Project) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for collider in solid(own) {
        let shared = |id: &str| {
            let all = project.scenes.iter().flat_map(|s| &s.actors);
            all.filter(|a| a.id != own.id)
                .flat_map(|a| a.components.colliders())
                .any(|c| matches!(&c.material, MaterialRef::Asset { id: other } if other == id))
        };
        match &collider.material {
            MaterialRef::Asset { id } if !shared(id) => out.push(id.clone()),
            _ => {
                return Err(format!(
                    "In 2D how bouncy something is belongs to its physics material, and {} has none to itself: make one in the Physics settings and give it to its Collider",
                    own.name
                ));
            }
        }
    }
    Ok(out)
}

/// Takes back what was put, wherever it still stands. Says which fields it
/// left because somebody changed them since.
pub(super) fn take_back(
    project: &mut Project,
    prop: &Prop,
    puts: &[Put],
) -> Result<Vec<String>, String> {
    let mut left = Vec::new();
    let of = |project: &Project, put: &Put| {
        let (s, a) = (&prop.scene, &prop.actor);
        current(project, s, a, &put.component, &put.id, &put.field)
    };
    let (still, other): (Vec<&Put>, Vec<&Put>) = puts
        .iter()
        .partition(|put| of(project, put).is_some_and(|now| same(&now, &put.after)));
    left.extend(other.iter().map(|put| put.field.clone()));
    let mut whole: Vec<(&str, &str)> = still
        .iter()
        .map(|p| (p.component.as_str(), p.id.as_str()))
        .collect();
    whole.dedup();
    let library = project.physics.materials.clone();
    for (component, id) in whole {
        let all = still
            .iter()
            .filter(|p| p.component == component && p.id == id);
        let mut spec = current(project, &prop.scene, &prop.actor, component, id, "").ok_or(GONE)?;
        for put in all {
            set(&mut spec, &put.field, put.before.clone());
        }
        let bad = |e: serde_json::Error| e.to_string();
        let scene = project.scene_mut(&prop.scene).ok_or(GONE)?;
        match component {
            "Rigidbody" => {
                let spec = serde_json::from_value(spec).map_err(bad)?;
                scene.set_rigidbody(&prop.actor, spec, &library)?;
            }
            "Constraint" => {
                scene.set_constraint(serde_json::from_value(spec).map_err(bad)?, &library)?;
            }
            "Collider" => {
                scene.set_collider(serde_json::from_value(spec).map_err(bad)?, &library)?;
            }
            _ => {
                let def: blockloom_core::physics::MaterialDef =
                    serde_json::from_value(spec).map_err(bad)?;
                let all = &mut project.physics.materials.materials;
                if let Some(own) = all.iter_mut().find(|m| m.id == id) {
                    *own = def;
                }
            }
        }
    }
    Ok(left)
}

fn set(spec: &mut Value, field: &str, to: Value) {
    let (path, last) = field.rsplit_once('.').unwrap_or(("", field));
    let mut at = spec;
    for key in path.split('.').filter(|k| !k.is_empty()) {
        if at[key].is_null() {
            at[key] = Value::Object(Default::default());
        }
        at = &mut at[key];
    }
    if let Value::Object(at) = at {
        if to.is_null() {
            at.remove(last);
        } else {
            at.insert(last.into(), to);
        }
    }
}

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

/// The joint that holds a prop of this kind, if any does.
fn joint(actor: &Actor, follows: Follows) -> Option<&ConstraintSpec> {
    let kinds: &[ConstraintKind] = match follows {
        Follows::Turn => &[ConstraintKind::Hinge],
        Follows::Spring => &[ConstraintKind::Slider, ConstraintKind::Spring],
        Follows::Height | Follows::Slide => &[],
    };
    let mut all = actor.components.constraints();
    all.find(|c| c.enabled && kinds.contains(&c.kind))
}

/// What a prop shows if nobody says otherwise: what holds it says it.
pub(super) fn usual(project: &Project, prop: &Prop) -> Follows {
    [Follows::Turn, Follows::Spring]
        .into_iter()
        .find(|f| fits(project, prop, *f).is_ok())
        .unwrap_or_default()
}

fn stretch(project: &Project, prop: &Prop, spec: &ConstraintSpec) -> f64 {
    let scene = project.scene(&prop.scene);
    scene.map_or(0.0, |s| {
        blockloom_core::physics::watch::stretch(&s.actors, &prop.actor, spec).into()
    })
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
    if !body.use_gravity && follows != Follows::Spring {
        return Err(format!("Gravity is off for {name}: switch it on first"));
    }
    if matches!(follows, Follows::Height | Follows::Slide) {
        if solid(own).is_empty() {
            return Err(format!("{name} has nothing to land on: give it a Collider"));
        }
        return Ok(());
    }
    let joint = joint(own, follows).ok_or_else(|| match follows {
        Follows::Spring => {
            format!("{name} isn't on a spring: add a Constraint of the kind Slider or Spring")
        }
        _ => format!("{name} has no hinge to turn about: add a Constraint of the kind Hinge"),
    })?;
    let scene = project.scene(&prop.scene).ok_or(GONE)?;
    let other = scene.actors.iter().find(|a| a.id == joint.target);
    let moves = other.and_then(|a| a.components.rigidbody());
    if moves.is_some_and(|b| b.body_type == BodyType::Dynamic) {
        return Err(format!(
            "What {name} hangs on moves as well, and only one thing at a time can be matched: hang it on something that stays"
        ));
    }
    if joint.motor.mode == MotorMode::Velocity {
        return Err(format!(
            "The joint of {name} is driven at a speed: set its motor to Off or Position first"
        ));
    }
    Ok(())
}

/// What the prop has now.
pub(super) fn now(project: &Project, prop: &Prop, follows: Follows) -> Result<Recipe, String> {
    let own = actor(project, prop)?;
    let body = own.components.rigidbody().cloned().unwrap_or_default();
    let mut out = Recipe::new();
    let (bounce, friction) = match planned(project, prop, &prop.actor) {
        Some(PlannedMaterial::Three(m)) => (m.bounciness, m.dynamic_friction),
        Some(PlannedMaterial::Two(m)) => (m.bounciness, m.friction),
        None => (0.0, 0.0),
    };
    for (q, v) in [
        (Quantity::Bounce, bounce),
        (Quantity::Friction, friction),
        (Quantity::Drag, body.linear_damping),
        (Quantity::Gravity, body.gravity_scale),
        (Quantity::SpinDrag, body.angular_damping),
    ] {
        if follows.quantities().iter().any(|(own, _)| *own == q) {
            out.insert(q, f64::from(v));
        }
    }
    if !follows.held() {
        return Ok(out);
    }
    if let MassSource::Explicit { mass } = body.mass {
        out.insert(Quantity::Mass, f64::from(mass));
    }
    let Some(joint) = joint(own, follows) else {
        return Ok(out);
    };
    let (stiffness, damping, rest) = if joint.kind == ConstraintKind::Spring {
        let spring = joint.spring;
        let rest = f64::from(spring.rest_length) - stretch(project, prop, joint);
        (spring.stiffness, spring.damping, rest)
    } else {
        let motor = joint.motor;
        let on = motor.mode == MotorMode::Position;
        let pull = |v: f32| if on { v } else { 0.0 };
        (
            pull(motor.stiffness),
            pull(motor.damping),
            pull(motor.target).into(),
        )
    };
    out.insert(Quantity::Stiffness, stiffness.into());
    out.insert(Quantity::Damping, damping.into());
    out.insert(Quantity::Rest, rest);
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

/// What a prop lands on or slides over, and how two surfaces make one.
pub(super) fn ground(project: &Project, prop: &Prop, on: &str) -> Ground {
    use blockloom_core::physics::material::CombineMode;
    let mix = |mode| match mode {
        CombineMode::Average => Mix::Average,
        CombineMode::Minimum => Mix::Lower,
        CombineMode::Multiply => Mix::Times,
        CombineMode::Maximum => Mix::Higher,
    };
    match (
        planned(project, prop, &prop.actor),
        planned(project, prop, on),
    ) {
        (Some(PlannedMaterial::Three(own)), Some(PlannedMaterial::Three(other))) => Ground {
            bounce: f64::from(other.bounciness),
            mix: mix(own.bounce_combine.resolve(other.bounce_combine)),
            friction: f64::from(other.dynamic_friction),
            friction_mix: mix(own.friction_combine.resolve(other.friction_combine)),
        },
        (_, Some(PlannedMaterial::Two(other))) => Ground {
            bounce: f64::from(other.bounciness),
            mix: Mix::Higher,
            friction: f64::from(other.friction),
            friction_mix: Mix::Root,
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
    let stood = joint(&own, follows).map_or(0.0, |j| stretch(project, prop, j) as f32);
    let surface = planned(project, prop, &prop.actor);
    let scene = project.scene_mut(&prop.scene).ok_or(GONE)?;
    if body != was {
        scene.set_rigidbody(&own.id, body, &library)?;
        let after = scene.actors.iter().find(|a| a.id == own.id);
        let after = after.and_then(|a| a.components.rigidbody()).ok_or(GONE)?;
        let both = [&was, after].map(serde_json::to_value);
        let [before, after] = both;
        note("Rigidbody", "", json(before)?, json(after)?);
    }

    let pulls = [Quantity::Stiffness, Quantity::Damping, Quantity::Rest];
    if follows.held() && pulls.iter().any(|q| recipe.contains_key(q)) {
        let was = joint(&own, follows).ok_or("Nothing holds it any more: add a joint first")?;
        let mut next = was.clone();
        let spring = was.kind == ConstraintKind::Spring;
        if !spring && was.motor.mode != MotorMode::Position {
            // One that was off pulled and held back with nothing.
            next.motor = Motor {
                mode: MotorMode::Position,
                target: 0.0,
                stiffness: 0.0,
                damping: 0.0,
                max_force: 0.0,
            };
        }
        let fields = if spring {
            let own = &mut next.spring;
            [&mut own.stiffness, &mut own.damping, &mut own.rest_length]
        } else {
            let own = &mut next.motor;
            [&mut own.stiffness, &mut own.damping, &mut own.target]
        };
        for (q, field) in pulls.into_iter().zip(fields) {
            if let Some(v) = get(q) {
                let from = if spring && q == Quantity::Rest {
                    stood
                } else {
                    0.0
                };
                *field = v + from;
            }
        }
        scene.set_constraint(next, &library)?;
        let after = scene.actors.iter().find(|a| a.id == own.id);
        let after = after.and_then(|a| joint(a, follows)).ok_or(GONE)?;
        let [before, after] = [was, after].map(serde_json::to_value);
        note("Constraint", &was.id.0, json(before)?, json(after)?);
    }

    let (bounce, friction) = (get(Quantity::Bounce), get(Quantity::Friction));
    // One that lets go as easily as it slides goes on doing that.
    let even = match surface {
        Some(PlannedMaterial::Three(m)) => m.static_friction == m.dynamic_friction,
        _ => false,
    };
    if bounce.is_some() || friction.is_some() {
        match mode {
            Mode::ThreeD => {
                for was in solid(&own) {
                    let mut next = was.clone();
                    let over = &mut next.material_overrides;
                    over.bounciness = bounce.or(over.bounciness);
                    over.dynamic_friction = friction.or(over.dynamic_friction);
                    if even {
                        over.static_friction = friction.or(over.static_friction);
                    }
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
                        material.bounciness = bounce.unwrap_or(material.bounciness);
                        material.friction = friction.unwrap_or(material.friction);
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

/// The materials a flat prop has to itself. In 2D its surface is theirs.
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
                    "In 2D how bouncy and how rough something is belongs to its physics material, and {} has none to itself: make one in the Physics settings and give it to its Collider",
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

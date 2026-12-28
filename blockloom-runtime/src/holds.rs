//! What a model's own hands hold: a prop one carries, or a thing in the world
//! it keeps a hand on. Blocks set it on the tick in every world. The
//! authority reads where the hand is from the model file's bones and the
//! animator's clock, so a carried prop is somewhere real with nothing drawn;
//! `ik3d::solve_ik` then draws the prop exactly in the drawn hand, and bends
//! the arm to whatever the hand is kept on.

use crate::engine::{ActorId, AnimationPlayer, Engine, PendingEffects};
use crate::grab::{HeldNow, from_core, pose_of_transform, quat_from_core, to_core};
use bevy::prelude::*;
use bevy_rapier3d::prelude::{RigidBody, Sleeping, Velocity};
use blockloom_core::animation::AnimationSpec;
use blockloom_core::grab::{self as g, GrabbableSpec, Hand, HandPath, Pose, throw_velocity};
use blockloom_core::limb::{self, Hold, InHand};
use blockloom_core::scene::Visual;
use blockloom_core::skeleton::{Arm, LayerClip, Skeleton};
use blockloom_core::vm::Effect;
use blockloom_protocol::RuntimeMessage;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

/// What one hand has.
#[derive(Debug, Clone, PartialEq)]
pub struct BodyHold {
    /// The actor's id.
    pub target: String,
    /// It goes where the hand goes, rather than the hand to it.
    pub carried: bool,
}

/// On an actor whose model's hands have something: left, then right.
#[derive(Component, Debug, Clone, Default, PartialEq)]
pub struct BodyHolds(pub [Option<BodyHold>; 2]);

fn report(actor: &str, message: String) {
    crate::bridge::send(&RuntimeMessage::Error {
        actor: actor.to_string(),
        message,
    });
}

fn grabbable<'a>(engine: &'a Engine, actor: &str) -> Option<&'a GrabbableSpec> {
    engine
        .actor(actor)?
        .components
        .grabbable()
        .filter(|spec| spec.snap && engine.has_component(actor, "Grabbable"))
}

/// Where a carried actor sits in the fist: held at its Grabbable's grip point
/// when it has one, else by its middle.
pub fn sits(engine: &Engine, prop: &str) -> Pose {
    grabbable(engine, prop).map_or(Pose::IDENTITY, GrabbableSpec::grip)
}

/// How a hand takes hold of an actor.
pub struct Shape<'a> {
    grabbable: Option<&'a GrabbableSpec>,
    visual: Option<&'a Visual>,
}

impl Shape<'_> {
    /// The point the palm goes to, and which way the fist faces when that is
    /// fixed. `at` is where the actor is and `near` where the hand would rest.
    pub fn taken(&self, at: &Transform, near: Vec3) -> (Vec3, Option<Quat>) {
        let pose = pose_of_transform(at.translation, at.rotation);
        let local = pose
            .inverse()
            .then(&Pose::new(to_core(near), g::Quat::IDENTITY));
        match limb::hold_on(
            self.grabbable,
            self.visual,
            to_core(at.scale),
            local.position,
        ) {
            Hold::Grip(grip) => {
                let grip = pose.then(&grip);
                (
                    from_core(grip.position),
                    Some(quat_from_core(grip.rotation)),
                )
            }
            Hold::Touch(point) => {
                let point = pose.then(&Pose::new(point, g::Quat::IDENTITY));
                (from_core(point.position), None)
            }
        }
    }
}

/// Where actor `target` is, asked of `global`, and how to take hold of it.
pub fn place<'a>(
    engine: &'a Engine,
    target: &str,
    global: impl Fn(Entity) -> Transform,
) -> Option<(Transform, Shape<'a>)> {
    let entity = *engine.entities.get(target)?;
    let shape = Shape {
        grabbable: grabbable(engine, target),
        visual: engine.actor(target)?.visual(),
    };
    Some((global(entity), shape))
}

/// `put in my hand`, `hold onto` and `let go`, on the tick. Going limp lets
/// go too, and so does a VR hand taking a carried prop.
pub fn apply_hold_verbs(
    mut commands: Commands,
    effects: Res<PendingEffects>,
    engine: NonSend<Engine>,
    in_vr: Option<Res<HeldNow>>,
    holding: Query<(Entity, &BodyHolds)>,
) {
    if !engine.running || engine.paused {
        return;
    }
    let lost = |hold: &BodyHold| {
        let gone = !engine.entities.contains_key(&hold.target);
        let in_vr = in_vr
            .as_ref()
            .is_some_and(|held| hold.carried && held.actors().any(|actor| actor == hold.target));
        gone || in_vr
    };
    let mut now: HashMap<Entity, BodyHolds> = HashMap::new();
    for (entity, holds) in &holding {
        if holds.0.iter().flatten().any(lost) {
            let kept = holds.0.clone().map(|hold| hold.filter(|hold| !lost(hold)));
            now.insert(entity, BodyHolds(kept));
        }
    }
    let current = |now: &HashMap<Entity, BodyHolds>, entity| {
        let set = now.get(&entity).cloned();
        set.or_else(|| holding.get(entity).ok().map(|(_, holds)| holds.clone()))
            .unwrap_or_default()
    };
    // In the order the blocks ran, so the last one stands.
    for effect in &effects.0 {
        let Effect::Verb { actor, verb, args } = effect else {
            continue;
        };
        let carried = match verb.as_str() {
            "put_in_hand" => true,
            "hold_onto" => false,
            "let_go" | "go_limp" => {
                if let Some(&entity) = engine.entities.get(actor) {
                    let mut holds = current(&now, entity);
                    let word = args
                        .first()
                        .and_then(|a| a.as_str())
                        .unwrap_or("both hands");
                    for hand in Hand::BOTH {
                        if verb == "go_limp" || word == "both hands" || Hand::parse(word) == hand {
                            holds.0[hand.index()] = None;
                        }
                    }
                    now.insert(entity, holds);
                }
                continue;
            }
            _ => continue,
        };
        let word = |i: usize| args.get(i).and_then(|a| a.as_str()).unwrap_or_default();
        let (target, hand) = (word(0), Hand::parse(word(1)));
        let (Some(&entity), true) = (
            engine.entities.get(actor),
            engine.entities.contains_key(target),
        ) else {
            continue;
        };
        let named = engine
            .actor(actor)
            .and_then(|a| a.components.animation())
            .filter(|_| engine.has_component(actor, "Animation"))
            .and_then(|spec| spec.ik.as_ref())
            .is_some_and(|ik| !ik.hand(hand).is_empty());
        if !named {
            report(
                actor,
                format!(
                    "my model has no {hand}: name its bone under Body in the Animation inspector",
                    hand = hand.name()
                ),
            );
            continue;
        }
        if target == actor.as_str() {
            report(
                actor,
                "I can't hold myself: choose another actor to hold".to_string(),
            );
            continue;
        }
        // One hand carries a prop at a time, whoever's it is.
        if carried {
            for (other, _) in &holding {
                let mut holds = current(&now, other);
                let mut taken = false;
                for hold in &mut holds.0 {
                    if hold
                        .as_ref()
                        .is_some_and(|h| h.carried && h.target == target)
                    {
                        *hold = None;
                        taken = true;
                    }
                }
                if taken {
                    now.insert(other, holds);
                }
            }
        }
        let mut holds = current(&now, entity);
        holds.0[hand.index()] = Some(BodyHold {
            target: target.to_string(),
            carried,
        });
        now.insert(entity, holds);
    }
    for (entity, holds) in now {
        let mut entity = commands.entity(entity);
        if holds == BodyHolds::default() {
            entity.remove::<BodyHolds>();
        } else {
            entity.insert(holds);
        }
    }
}

type Loaded = (Option<std::time::SystemTime>, Option<Arc<Skeleton>>);

/// The bones of every model file a hand was asked of.
#[derive(Resource, Default)]
pub struct Skeletons(HashMap<PathBuf, Loaded>);

impl Skeletons {
    fn load(&mut self, engine: &Engine, actor: &str, source: &str) -> Option<Arc<Skeleton>> {
        let file = crate::world::asset_path(engine.project_dir.as_deref(), source);
        let modified = std::fs::metadata(&file)
            .and_then(|meta| meta.modified())
            .ok();
        if let Some((seen, model)) = self.0.get(&file)
            && *seen == modified
        {
            return model.clone();
        }
        let read = blockloom_core::vfs::read(&file)
            .map_err(|e| e.to_string())
            .and_then(|bytes| Skeleton::read(&bytes));
        let model = match read {
            Ok(model) => {
                if let Some(why) = model.clips.iter().find_map(|clip| clip.broken.as_ref()) {
                    report(
                        actor,
                        format!("what my hands carry can't follow every clip of {source}: {why}"),
                    );
                }
                Some(Arc::new(model))
            }
            Err(why) => {
                report(actor, format!("can't read the bones of {source}: {why}"));
                None
            }
        };
        self.0.insert(file, (modified, model.clone()));
        model
    }
}

/// Where the animator has an arm, from the model file.
fn arm_now(
    model: &Skeleton,
    spec: &AnimationSpec,
    hand: Hand,
    scale: [f32; 3],
    animator: Option<&AnimationPlayer>,
    layers: Option<&crate::anim_layers::AnimationLayers>,
) -> Option<Arm> {
    let base = animator.map(|animator| crate::model::showing(spec, animator, 0.0));
    let layers: Vec<LayerClip> = layers
        .iter()
        .flat_map(|layers| &layers.0)
        .filter_map(|play| {
            let clip = spec.find_clip(&play.clip)?;
            Some(LayerClip {
                layer: &play.layer,
                clip: clip.rig_name(),
                time: clip.local_time(play.elapsed),
                weight: play.weight,
            })
        })
        .collect();
    model.arm(spec, hand, scale, &base.unwrap_or_default(), &layers)
}

/// A prop being carried, on the authority.
struct Carried {
    holder: String,
    entity: Entity,
    /// The body type it had before the hand took it.
    was: Option<RigidBody>,
    path: HandPath,
}

/// Every carried prop, by its id.
#[derive(Resource, Default)]
pub struct Carrying(BTreeMap<String, Carried>);

impl Carrying {
    /// Who carries what: neither can push the other.
    pub fn pairs(&self) -> impl Iterator<Item = (&str, &str)> {
        let props = self.0.iter();
        props.map(|(prop, carried)| (carried.holder.as_str(), prop.as_str()))
    }
}

pub(crate) fn register_simulation(app: &mut App) {
    app.init_resource::<Carrying>()
        .init_resource::<Skeletons>()
        .add_systems(
            FixedPostUpdate,
            carry
                .run_if(crate::is_3d)
                .run_if(crate::simulation::is_authority)
                // Once the body is where physics left it, and before what
                // hangs off the prop follows.
                .after(bevy_rapier3d::prelude::PhysicsSet::Writeback)
                .before(crate::world::apply_parenting),
        );
}

type Holders<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static ActorId,
        &'static BodyHolds,
        Option<&'static AnimationPlayer>,
        Option<&'static crate::anim_layers::AnimationLayers>,
    ),
>;

type Props<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Transform,
        Option<&'static mut RigidBody>,
        Option<&'static mut Velocity>,
        Option<&'static mut Sleeping>,
    ),
    With<ActorId>,
>;

/// Moves carried props with their hands, drops what was let go, and says how
/// far each hand falls short of what it holds onto.
fn carry(
    mut engine: NonSendMut<Engine>,
    time: Res<Time<Fixed>>,
    mut carrying: ResMut<Carrying>,
    mut skeletons: ResMut<Skeletons>,
    holders: Holders,
    mut props: Props,
) {
    if !engine.running || engine.paused {
        return;
    }
    let clock = time.elapsed_secs_f64();
    let mut in_hands = Vec::new();
    let mut kept: BTreeMap<String, Carried> = BTreeMap::new();
    let mut holders: Vec<_> = holders.iter().collect();
    holders.sort_by(|a, b| a.1.0.cmp(&b.1.0));
    for (entity, id, holds, animator, layers) in holders {
        let Ok(body) = props.get(entity).map(|(at, ..)| *at) else {
            continue;
        };
        let model = engine
            .actor(&id.0)
            .and_then(|a| Some((a.visual().cloned()?, a.components.animation().cloned()?)));
        for hand in Hand::BOTH {
            let Some(hold) = &holds.0[hand.index()] else {
                continue;
            };
            let arm = match &model {
                Some((Visual::Model { path, scale, .. }, spec)) => skeletons
                    .load(&engine, &id.0, path)
                    .and_then(|bones| arm_now(&bones, spec, hand, *scale, animator, layers)),
                _ => None,
            };
            let world = |at: Vec3| body.translation + body.rotation * (at * body.scale);
            let mut gap = 0.0;
            if hold.carried {
                // With no bones to read it rides beside the body.
                let palm = arm.map_or_else(
                    || {
                        let side = if hand == Hand::Left { -0.3 } else { 0.3 };
                        pose_of_transform(Vec3::new(side, 0.0, -0.3), Quat::IDENTITY)
                    },
                    |arm| arm.palm,
                );
                let grip = pose_of_transform(
                    world(from_core(palm.position)),
                    body.rotation * quat_from_core(palm.rotation),
                );
                let at = grip.then(&sits(&engine, &hold.target));
                let before = carrying.0.remove(&hold.target);
                let carried = take(&engine, &id.0, &hold.target, before, &mut props);
                if let Some(mut carried) = carried {
                    carried.path.push(clock, grip);
                    if let Ok((mut transform, ..)) = props.get_mut(carried.entity) {
                        transform.translation = from_core(at.position);
                        transform.rotation = quat_from_core(at.rotation);
                    }
                    kept.insert(hold.target.clone(), carried);
                }
            } else if let Some(arm) = arm {
                let global = |entity| {
                    let at = props.get(entity).map(|(at, ..)| *at);
                    at.unwrap_or_default()
                };
                if let Some((at, shape)) = place(&engine, &hold.target, global) {
                    let (point, _) = shape.taken(&at, world(from_core(arm.rests)));
                    gap = limb::out_of_reach(
                        to_core(world(from_core(arm.shoulder))),
                        to_core(world(from_core(arm.elbow))),
                        to_core(world(from_core(arm.palm.position))),
                        to_core(point),
                    );
                }
            }
            in_hands.push(InHand {
                actor: id.0.clone(),
                hand,
                target: hold.target.clone(),
                gap,
            });
        }
    }
    for (prop, carried) in std::mem::replace(&mut carrying.0, kept) {
        let grabbed = engine
            .actor(&prop)
            .and_then(|a| a.components.grabbable())
            .filter(|_| engine.has_component(&prop, "Grabbable"));
        drop_prop(carried, grabbed.map_or(1.0, |spec| spec.throw), &mut props);
    }
    // Whatever it hung off, it hangs off the hand now.
    for prop in carrying.0.keys() {
        if engine.parents.contains_key(prop) {
            engine.parents.remove(prop);
        }
    }
    limb::publish(in_hands);
}

/// Takes a prop in hand, or keeps the one it had.
fn take(
    engine: &Engine,
    holder: &str,
    prop: &str,
    before: Option<Carried>,
    props: &mut Props,
) -> Option<Carried> {
    let entity = *engine.entities.get(prop)?;
    if let Some(before) = before.filter(|before| before.entity == entity) {
        return Some(Carried {
            holder: holder.to_string(),
            ..before
        });
    }
    let (_, body, _, _) = props.get_mut(entity).ok()?;
    let was = body.and_then(|mut body| {
        (*body == RigidBody::Dynamic)
            .then(|| std::mem::replace(&mut *body, RigidBody::KinematicPositionBased))
    });
    Some(Carried {
        holder: holder.to_string(),
        entity,
        was,
        path: HandPath::default(),
    })
}

/// Lets a prop fall, moving as the hand did times `throw`.
fn drop_prop(carried: Carried, throw: f32, props: &mut Props) {
    let Ok((at, body, velocity, sleeping)) = props.get_mut(carried.entity) else {
        return;
    };
    let (Some(was), Some(mut body)) = (carried.was, body) else {
        return;
    };
    *body = was;
    if let Some(mut sleeping) = sleeping {
        sleeping.sleeping = false;
    }
    if let (Some(mut velocity), Some(hand)) = (velocity, carried.path.last()) {
        let (linear, angular) = carried.path.velocity();
        let (linear, angular) =
            throw_velocity(&hand, to_core(at.translation), linear, angular, throw);
        velocity.linear = from_core(linear);
        velocity.angular = from_core(angular);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::blocks::{Instruction, InstructionKind as K, Strand};
    use blockloom_core::components::ActorComponent;
    use blockloom_core::project::{Actor, Project};
    use blockloom_core::scene::Mode;
    use blockloom_core::value::{Op, Value};

    fn verb(name: &str, args: &[&str]) -> K {
        K::Verb {
            verb: name.to_string(),
            args: args.iter().map(|arg| Value::text(*arg)).collect(),
        }
    }

    fn asks(name: &str, hand: &str) -> Value {
        Value::op(
            Op::from_name(blockloom_core::verbs::OPERATOR),
            vec![Value::text(name), Value::text(hand)],
        )
    }

    fn cube(name: &str, at: [f32; 3], size: f32, body: Option<&str>) -> Actor {
        let mut actor = Actor::new(
            name,
            Visual::Cuboid {
                color: "#FFFFFF".to_string(),
                size: [size; 3],
            },
        );
        actor.components.placement_mut().position = at;
        for component in body.into_iter().chain([]) {
            let made = blockloom_core::registry::default_component(component, Mode::ThreeD);
            actor.components.insert(made.unwrap());
        }
        actor
    }

    /// The third-person sample with its hands named and `blocks` on its
    /// player, the model file on disk: its headless world and the player.
    fn world(tag: &str, props: Vec<Actor>, blocks: Vec<K>) -> (App, String, PathBuf) {
        let mut project: Project =
            blockloom_core::physics::sample::build("third-person", "T", Mode::ThreeD).unwrap();
        let root =
            std::env::temp_dir().join(format!("blockloom-holds-{tag}-{}", std::process::id()));
        for (path, bytes) in blockloom_core::physics::sample::files("third-person") {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, bytes).unwrap();
        }
        let player = project.actors.iter_mut().find(|a| a.name == "Player");
        let player = player.unwrap();
        let mut animation = player.components.animation().cloned().unwrap();
        let ik = animation.ik.as_mut().unwrap();
        (ik.left_hand, ik.right_hand) = ("LeftHand".into(), "RightHand".into());
        player
            .components
            .insert(ActorComponent::Animation { animation });
        let mut motor = player.components.character_motor().cloned().unwrap();
        motor.owner = blockloom_core::physics::motor::MotorOwner::Script;
        motor.space = blockloom_core::physics::motor::MoveSpace::World;
        player
            .components
            .insert(ActorComponent::CharacterMotor { motor });
        let blocks = std::iter::once(K::WhenStarted).chain(blocks);
        player.graph.push_strand(Strand::with_instructions(
            960,
            0,
            blocks.map(Instruction::new).collect::<Vec<_>>(),
        ));
        let id = player.id.clone();
        // Its boulder would knock the player limp.
        project.actors.retain(|a| a.name != "Boulder");
        project.actors.extend(props);
        blockloom_core::value::register_blockloom_operators();
        let (_sender, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, Mode::ThreeD);
        engine.project_dir = Some(root.clone());
        engine.vm.load(&project);
        engine.project = project;
        let app = crate::simulation::headless(engine, Mode::ThreeD, true);
        (app, id, root)
    }

    fn at(app: &App, actor: &str) -> Transform {
        let engine = app.world().non_send::<Engine>();
        let id = engine.project.actors.iter().find(|a| a.name == actor);
        let entity = engine.entities[&id.unwrap().id];
        *app.world().get::<Transform>(entity).unwrap()
    }

    fn body(app: &App, actor: &str) -> RigidBody {
        let engine = app.world().non_send::<Engine>();
        let id = engine.project.actors.iter().find(|a| a.name == actor);
        let entity = engine.entities[&id.unwrap().id];
        *app.world().get::<RigidBody>(entity).unwrap()
    }

    fn read(app: &App, me: &str, name: &str) -> blockloom_core::value::Evaluated {
        app.world().non_send::<Engine>().variables.read(me, name)
    }

    #[test]
    fn a_carried_prop_stays_in_a_walking_hand_and_flies_on_when_let_go() {
        use blockloom_core::physics::motor::MotorAction;
        let walk = K::MotorAct {
            action: MotorAction::Intent,
            x: Value::number(0.0),
            y: Value::number(0.0),
            z: Value::number(-1.0),
        };
        let note = |name: &str| K::SetVariable {
            name: name.into(),
            value: asks("in_hand", "right hand"),
        };
        let (mut app, player, root) = world(
            "carry",
            vec![cube("Cup", [3.0, 5.0, 0.0], 0.1, Some("Rigidbody"))],
            vec![
                walk,
                verb("put_in_hand", &["Cup", "right hand"]),
                K::Wait {
                    duration: Value::number(2.5),
                },
                note("carried"),
                verb("let_go", &["right hand"]),
                K::Wait {
                    duration: Value::number(0.2),
                },
                note("after"),
            ],
        );
        let mut swings = Vec::new();
        let mut thrown = None;
        for tick in 0..200 {
            app.update();
            let (me, cup) = (at(&app, "Player"), at(&app, "Cup"));
            let from = me.rotation.inverse() * (cup.translation - me.translation);
            // It starts in the air, and walks once it has landed.
            if (70..140).contains(&tick) {
                assert_eq!(body(&app, "Cup"), RigidBody::KinematicPositionBased);
                assert!(from.x > 0.05 && from.length() < 0.9, "{tick}: {from}");
                swings.push(from.z);
            }
            if thrown.is_none() && tick > 20 && body(&app, "Cup") == RigidBody::Dynamic {
                let engine = app.world().non_send::<Engine>();
                let cup = engine.project.actors.iter().find(|a| a.name == "Cup");
                let cup = engine.entities[&cup.unwrap().id];
                thrown = app.world().get::<Velocity>(cup).map(|v| v.linear);
            }
        }
        let (low, high) = swings
            .iter()
            .fold((f32::MAX, f32::MIN), |(l, h), z| (l.min(*z), h.max(*z)));
        assert!(high - low > 0.1, "it swings with the arm: {low}..{high}");
        let thrown = thrown.expect("it was let go");
        assert!(thrown.z < -0.3, "it leaves as the hand moved: {thrown}");
        let engine = app.world().non_send::<Engine>();
        let cup = engine.project.actors.iter().find(|a| a.name == "Cup");
        let cup = cup.unwrap().id.clone();
        assert_eq!(read(&app, &player, "carried").as_text(), cup);
        assert_eq!(read(&app, &player, "after").as_text(), "");
        assert!(at(&app, "Cup").translation.y < at(&app, "Player").translation.y);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_hand_says_how_far_it_falls_short_and_a_bodys_two_hands_are_apart() {
        let near = [-0.2, 1.3, -0.36];
        let far = [0.2, 1.15, -3.0];
        let gap = |name: &str, hand: &str| K::SetVariable {
            name: name.into(),
            value: asks("hand_gap", hand),
        };
        let (mut app, player, root) = world(
            "gap",
            vec![cube("Near", near, 0.05, None), cube("Far", far, 0.05, None)],
            vec![
                // It starts in the air.
                K::Wait {
                    duration: Value::number(1.5),
                },
                verb("hold_onto", &["Near", "left hand"]),
                verb("hold_onto", &["Far", "right hand"]),
                K::Wait {
                    duration: Value::number(0.3),
                },
                gap("near", "left hand"),
                gap("far", "right hand"),
                verb("let_go", &["both hands"]),
                K::Wait {
                    duration: Value::number(0.1),
                },
                gap("later", "right hand"),
            ],
        );
        for _ in 0..150 {
            app.update();
        }
        let number = |name: &str| read(&app, &player, name).as_number().unwrap();
        assert!(number("near") < 1e-3, "in reach: {}", number("near"));
        assert!(
            (1.8..3.0).contains(&number("far")),
            "out of reach: {}",
            number("far")
        );
        assert_eq!(number("later"), 0.0);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_prop_changes_hands_and_going_limp_drops_it() {
        let wait = |seconds: f64| K::Wait {
            duration: Value::number(seconds),
        };
        let (mut app, _, root) = world(
            "swap",
            vec![cube("Cup", [3.0, 5.0, 0.0], 0.1, Some("Rigidbody"))],
            vec![
                verb("put_in_hand", &["Cup", "right hand"]),
                wait(0.2),
                verb("put_in_hand", &["Cup", "left hand"]),
                wait(0.2),
                verb("go_limp", &[]),
            ],
        );
        let side = |app: &App| {
            let (me, cup) = (at(app, "Player"), at(app, "Cup"));
            (me.rotation.inverse() * (cup.translation - me.translation)).x
        };
        for _ in 0..10 {
            app.update();
        }
        assert!(side(&app) > 0.05, "right: {}", side(&app));
        for _ in 0..12 {
            app.update();
        }
        assert!(side(&app) < -0.05, "left: {}", side(&app));
        assert_eq!(app.world().resource::<Carrying>().pairs().count(), 1);
        for _ in 0..20 {
            app.update();
        }
        assert_eq!(app.world().resource::<Carrying>().pairs().count(), 0);
        assert_eq!(body(&app, "Cup"), RigidBody::Dynamic);
        let _ = std::fs::remove_dir_all(root);
    }
}

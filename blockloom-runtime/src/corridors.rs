//! Corridors in a running world. The picture and the distance table of each
//! come off the project's shelf under the same key its collider does (see
//! `blockloom_core::corridor`), so the three are always one bake. A new
//! picture is only shown once it is whole; until then the last one stays.

mod live;

use crate::engine::{ActorId, Engine, PendingEffects};
use bevy::gltf::GltfAssetLabel;
use bevy::prelude::*;
use bevy::world_serialization::{WorldAsset, WorldAssetRoot, WorldInstanceReady};
use blockloom_core::corridor::kernel::Standing;
use blockloom_core::corridor::measure::{self, CorridorSense};
use blockloom_core::corridor::{Corridor, Join, Track, shelf};
use blockloom_core::sense;
use blockloom_core::vm::Effect;
use blockloom_protocol::RuntimeMessage;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// The bake an actor's corridor has in this world.
struct Laid {
    key: String,
    /// Its scale and joins, which routes are measured with.
    scale: f32,
    joins: Vec<Join>,
    track: Option<Arc<Track>>,
}

#[derive(Resource, Default)]
pub struct Corridors {
    laid: HashMap<String, Laid>,
    /// The last whole picture of each, kept across rebuilds.
    shown: HashMap<String, (String, Handle<WorldAsset>)>,
    /// What blocks were told is wrong, so a cart says it once and not every
    /// tick.
    told: HashSet<(String, String)>,
    /// What was put on which corridor, and in which tick.
    riding: HashMap<String, (String, u64)>,
}

impl Corridors {
    pub fn track(&self, actor: &str) -> Option<&Arc<Track>> {
        self.laid.get(actor)?.track.as_ref()
    }

    /// A corridor stood where its actor is.
    pub fn standing(&self, actor: &str, at: &Transform) -> Option<Standing<'_>> {
        Some(standing(self.track(actor)?, at))
    }
}

pub fn standing<'a>(track: &'a Track, at: &Transform) -> Standing<'a> {
    Standing::new(
        track,
        at.translation.to_array().map(f64::from),
        at.rotation.to_array().map(f64::from),
        f64::from(at.scale.abs().max_element()),
    )
}

/// On an actor whose corridor is drawn.
#[derive(Component)]
pub struct Drawn {
    key: String,
    /// The picture asked for, and the one it takes over from.
    child: Entity,
    was: Option<Entity>,
    failed: bool,
}

/// A corridor's picture, under its actor.
#[derive(Component)]
pub struct CorridorPicture {
    actor: Entity,
}

fn from() -> shelf::From {
    if crate::bridge::attached() {
        shelf::From::Cook
    } else {
        shelf::From::Shipped
    }
}

fn report(actor: &str, message: String) {
    crate::bridge::send(&RuntimeMessage::Error {
        actor: actor.to_owned(),
        message,
    });
}

fn wanted<'a>(engine: &'a Engine, id: &str) -> Option<&'a Corridor> {
    if !engine.project.world.mode.is_3d() || !engine.has_component(id, "Corridor") {
        return None;
    }
    engine.actor(id)?.components.corridor()
}

/// Fetches the distance table of every corridor that is new or changed, and
/// tells the blocks.
pub fn lay(engine: NonSend<Engine>, mut corridors: ResMut<Corridors>) {
    let Some(dir) = engine.project_dir.as_deref() else {
        return;
    };
    let carriers: Vec<&String> = engine.attached.carriers("Corridor").collect();
    let mut changed = false;
    let gone = |id: &String| wanted(&engine, id).is_none();
    if corridors.laid.keys().any(gone) {
        corridors.laid.retain(|id, _| !gone(id));
        changed = true;
    }
    for id in carriers {
        let Some(corridor) = wanted(&engine, id) else {
            continue;
        };
        let scale = engine
            .actor(id)
            .map_or(1.0, |actor| actor.placement().scale);
        let key = corridor.baked.as_ref().map_or("", |b| b.key.as_str());
        if let Some(laid) = corridors.laid.get_mut(id) {
            if laid.key == key && laid.scale == scale && laid.joins == corridor.joins {
                continue;
            }
            if laid.key == key {
                laid.scale = scale;
                laid.joins.clone_from(&corridor.joins);
                changed = true;
                continue;
            }
        }
        changed = true;
        let track = match shelf::track(dir, corridor, from()) {
            Ok(track) => Some(track),
            Err(why) => {
                // Said once, as the entry stays.
                report(id, format!("This corridor can't be used. {why}"));
                None
            }
        };
        corridors.laid.insert(
            id.clone(),
            Laid {
                key: key.to_owned(),
                scale,
                joins: corridor.joins.clone(),
                track,
            },
        );
    }
    if changed {
        corridors.told.clear();
        let all = corridors.laid.iter().filter_map(|(id, laid)| {
            let scale = f64::from(laid.scale.abs()).max(1e-6);
            Some((id.clone(), laid.track.clone()?, laid.joins.clone(), scale))
        });
        sense::publish_corridors(Arc::new(CorridorSense::new(all)));
    }
}

/// Draws each corridor's picture, swapping a new one in only when it has
/// arrived whole.
pub fn draw(
    mut commands: Commands,
    engine: NonSend<Engine>,
    assets: Res<AssetServer>,
    mut corridors: ResMut<Corridors>,
    mut actors: Query<(Entity, &ActorId, Option<&mut Drawn>)>,
) {
    let Some(dir) = engine.project_dir.as_deref() else {
        return;
    };
    let any = engine.attached.any("Corridor");
    for (entity, id, drawn) in &mut actors {
        if !any && drawn.is_none() {
            continue;
        }
        let Some(corridor) = wanted(&engine, &id.0) else {
            if let Some(drawn) = drawn {
                take_down(&mut commands, entity, &drawn);
                corridors.shown.remove(&id.0);
            }
            continue;
        };
        let Some(key) = corridor.baked.as_ref().map(|b| b.key.clone()) else {
            continue;
        };
        if let Some(mut drawn) = drawn {
            if drawn.key == key {
                check(&mut drawn, &id.0, &key, &corridors, &assets);
                continue;
            }
            // An edit in place: what shows now stays until this has loaded.
            let Some(handle) = open(dir, corridor, &id.0, &assets) else {
                drawn.key = key;
                continue;
            };
            let child = spawn(&mut commands, entity, handle.clone());
            if let Some(older) = drawn.was.take() {
                // Never finished, so the one before it is still showing.
                commands.entity(drawn.child).despawn();
                drawn.was = Some(older);
            } else {
                drawn.was = Some(drawn.child);
            }
            drawn.child = child;
            drawn.key = key.clone();
            drawn.failed = false;
            corridors.shown.insert(id.0.clone(), (key, handle));
            continue;
        }
        // A fresh actor, after a rebuild or at the start.
        let last = corridors.shown.get(&id.0).cloned();
        let handle = match &last {
            Some((shown, handle)) if *shown == key => Some(handle.clone()),
            _ => open(dir, corridor, &id.0, &assets),
        };
        let was = last
            .filter(|(shown, handle)| *shown != key && assets.is_loaded_with_dependencies(handle))
            .map(|(_, handle)| spawn(&mut commands, entity, handle));
        let Some(handle) = handle else {
            continue;
        };
        let child = spawn(&mut commands, entity, handle.clone());
        corridors.shown.insert(id.0.clone(), (key.clone(), handle));
        commands.entity(entity).insert(Drawn {
            key,
            child,
            was,
            failed: false,
        });
    }
}

fn open(
    dir: &std::path::Path,
    corridor: &Corridor,
    id: &str,
    assets: &AssetServer,
) -> Option<Handle<WorldAsset>> {
    match shelf::picture(dir, corridor, from()) {
        Ok(path) => {
            let file = crate::world::asset_path(Some(dir), &path);
            let file = crate::worldgen::asset_path(file);
            Some(assets.load(GltfAssetLabel::Scene(0).from_asset(file)))
        }
        Err(why) => {
            report(id, format!("This corridor can't be drawn. {why}"));
            None
        }
    }
}

fn spawn(commands: &mut Commands, actor: Entity, handle: Handle<WorldAsset>) -> Entity {
    let child = commands
        .spawn((
            WorldAssetRoot(handle),
            Transform::IDENTITY,
            CorridorPicture { actor },
        ))
        .observe(swap)
        .id();
    commands.entity(actor).add_child(child);
    child
}

/// The new picture is in the world: the one before it goes.
fn swap(
    ready: On<WorldInstanceReady>,
    mut commands: Commands,
    pictures: Query<&CorridorPicture>,
    mut drawn: Query<&mut Drawn>,
) {
    let Ok(picture) = pictures.get(ready.entity) else {
        return;
    };
    let Ok(mut drawn) = drawn.get_mut(picture.actor) else {
        return;
    };
    if drawn.child == ready.entity
        && let Some(was) = drawn.was.take()
    {
        commands.entity(was).despawn();
    }
}

fn check(drawn: &mut Drawn, id: &str, key: &str, corridors: &Corridors, assets: &AssetServer) {
    if drawn.failed {
        return;
    }
    let Some((shown, handle)) = corridors.shown.get(id) else {
        return;
    };
    if shown == key
        && let bevy::asset::LoadState::Failed(error) = assets.load_state(handle)
    {
        drawn.failed = true;
        report(id, format!("This corridor's picture didn't load: {error}"));
    }
}

fn take_down(commands: &mut Commands, entity: Entity, drawn: &Drawn) {
    for child in std::iter::once(drawn.child).chain(drawn.was) {
        commands.entity(child).try_despawn();
    }
    commands.entity(entity).remove::<Drawn>();
}

pub(crate) fn register_simulation(app: &mut App) {
    app.init_resource::<Corridors>()
        .add_systems(Update, lay.after(crate::world::rebuild_world))
        .add_systems(
            FixedUpdate,
            ride.in_set(crate::simulation::SimStep::Verbs)
                .in_set(crate::world::SimulationSet)
                .run_if(crate::is_3d),
        );
}

pub(crate) fn register_presentation(app: &mut App) {
    app.init_resource::<live::Live>().add_systems(
        Update,
        (
            draw.after(lay),
            live::follow
                .after(draw)
                .run_if(resource_exists::<crate::edit::SceneEditor>),
        ),
    );
}

/// Further than this in a tick is a jump and not a ride, in metres.
const JUMP: f32 = 5.0;

/// `place_on_corridor`: the first time is a jump, the way `go to` is one. From
/// then on, tick after tick, it is a ride, which takes along whoever stands
/// on it.
pub fn ride(
    engine: NonSend<Engine>,
    mut corridors: ResMut<Corridors>,
    mut effects: ResMut<PendingEffects>,
    mut transforms: Query<&mut Transform, With<ActorId>>,
) {
    let mut moves = Vec::new();
    for (by, args) in crate::verbs::calls(&effects, "place_on_corridor") {
        let text = |i: usize| args.get(i).and_then(|v| v.as_str()).unwrap_or_default();
        let number = |i: usize| args.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0);
        moves.push((
            by.to_owned(),
            text(0).to_owned(),
            text(1).to_owned(),
            measure::at(text(1), text(3), number(2), number(4)),
        ));
    }
    let tick = engine.contact_ticks;
    corridors
        .riding
        .retain(|_, (_, last)| tick.abs_diff(*last) <= 1);
    for (by, actor, corridor, pose) in moves {
        let pose = match pose {
            Ok(pose) => pose,
            Err(why) => {
                if corridors.told.insert((by.clone(), why.clone())) {
                    report(&by, why);
                }
                continue;
            }
        };
        let Some(&entity) = engine.entities.get(&actor) else {
            continue;
        };
        let Ok(mut at) = transforms.get_mut(entity) else {
            continue;
        };
        let to = Vec3::from_array(pose.place.to_array().map(|v| v as f32));
        let was = corridors
            .riding
            .insert(actor.clone(), (corridor.clone(), tick));
        at.rotation = Quat::from_array(pose.turn().map(|v| v as f32));
        let rides = was.is_some_and(|(last, _)| last == corridor)
            && at.translation.distance(to) < JUMP
            && engine
                .actor(&actor)
                .is_some_and(|a| a.components.character_controller().is_none());
        if rides {
            at.translation = to;
        } else {
            effects.0.push(Effect::GoTo {
                actor,
                position: to.to_array(),
            });
        }
    }
}

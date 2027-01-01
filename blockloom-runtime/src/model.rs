//! Model looks. A `Visual::Model` actor draws its glTF file's first scene as
//! a child entity, scaled by the look's `scale` and turned to the actor's
//! facing (see `scene_transform`), and loops one of the file's
//! animations on the rig. While the file loads, or when it won't, the actor's
//! own plain collider is drawn instead, or else the authored box.

use crate::engine::Engine;
use crate::materials::GraphMaterial3d;
use bevy::asset::AssetPath;
use bevy::gltf::{Gltf, GltfAssetLabel};
use bevy::prelude::*;
use bevy::world_serialization::{WorldAsset, WorldAssetRoot, WorldInstanceReady};
use blockloom_core::scene::Visual;
use blockloom_protocol::RuntimeMessage;
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// The child entity a model's scene spawns under, and what it came from.
#[derive(Component)]
pub struct ModelScene {
    actor: Entity,
    id: String,
    source: String,
    gltf: Handle<Gltf>,
    animation: String,
    reported: bool,
}

impl ModelScene {
    /// The model file, as the actor's look names it.
    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn gltf(&self) -> &Handle<Gltf> {
        &self.gltf
    }
}

/// On a loaded model scene: every animation in its file as one graph, once
/// per region (the base, then each animation layer's bones), and the
/// players it drives.
#[derive(Component)]
pub struct ModelRig {
    players: Vec<Entity>,
    /// Lowercased animation name (`animationN` by index too) to its node in
    /// each region, the base first.
    nodes: HashMap<String, Vec<AnimationNodeIndex>>,
    /// The lowercased layer each region after the base belongs to.
    layers: Vec<String>,
    masks: Masks,
    missing: Option<String>,
}

/// What decides which bones each animation layer owns.
#[derive(Clone, Debug, Default, PartialEq)]
struct Masks {
    layers: Vec<(String, Vec<String>)>,
    ik: Option<blockloom_core::animation::ModelIk>,
}

impl Masks {
    fn of(engine: &Engine, actor: &str) -> Self {
        let Some(spec) = engine
            .actor(actor)
            .and_then(|a| a.components.animation())
            .filter(|spec| !spec.layers.is_empty())
        else {
            return Self::default();
        };
        Self {
            layers: spec
                .layers
                .iter()
                .map(|layer| (layer.name.to_lowercase(), layer.bones.clone()))
                .collect(),
            // Only the names: a new look limit moves no bone to another layer.
            ik: spec
                .ik
                .as_ref()
                .map(|ik| blockloom_core::animation::ModelIk {
                    hips: ik.hips.clone(),
                    head: ik.head.clone(),
                    left_hand: ik.left_hand.clone(),
                    right_hand: ik.right_hand.clone(),
                    ..Default::default()
                }),
        }
    }
}

/// The bone called `name` under `scene`, or else the one the body part `name`
/// starts at (see `ModelIk::part`).
pub fn find_part(
    scene: Entity,
    ik: Option<&blockloom_core::animation::ModelIk>,
    name: &str,
    children: &Query<&Children>,
    names: &Query<&Name>,
    parents: &Query<&ChildOf>,
) -> Option<Entity> {
    let find = |wanted: &str| {
        children.iter_descendants(scene).find(|&bone| {
            names
                .get(bone)
                .is_ok_and(|name| name.as_str().eq_ignore_ascii_case(wanted))
        })
    };
    find(name).or_else(|| {
        let (bone, up) = ik?.part(name)?;
        let mut at = find(bone)?;
        for _ in 0..up {
            at = parents.get(at).ok()?.parent();
        }
        Some(at)
    })
}

impl ModelRig {
    /// A rig with nothing in it, for tests of what reads a loaded model.
    #[cfg(test)]
    pub fn empty() -> Self {
        Self {
            players: Vec::new(),
            nodes: HashMap::new(),
            layers: Vec::new(),
            masks: Masks::default(),
            missing: None,
        }
    }

    fn node_in(&self, name: &str, region: usize) -> Option<AnimationNodeIndex> {
        self.nodes
            .get(&name.trim().to_lowercase())
            .and_then(|nodes| nodes.get(region))
            .copied()
    }

    fn region_of(&self, layer: &str) -> Option<usize> {
        let layer = layer.to_lowercase();
        self.layers.iter().position(|l| *l == layer).map(|i| i + 1)
    }
}

/// On a loaded model scene: each bone's own transform as the file stands it,
/// before any animation touched it.
#[derive(Component, Default)]
pub struct RestPose(pub HashMap<Entity, Transform>);

/// Mask groups for a rig with `regions` regions (the base plus its layers):
/// every target sits in exactly one group, and a region's nodes mask out
/// every group but their own.
fn region_mask(region: usize, regions: usize) -> bevy::animation::graph::AnimationMask {
    if regions <= 1 {
        return 0;
    }
    let all: bevy::animation::graph::AnimationMask = (1u64 << regions) - 1;
    all & !(1u64 << region)
}

/// On the actor: the child its model scene hangs off.
#[derive(Component)]
pub struct ModelChild(pub Entity);

/// Keeps every model the world has drawn loaded, so the rebuild after each
/// edit reuses the file instead of reading it again with a box in between.
/// A file whose modified time moved is reloaded.
#[derive(Resource, Default)]
pub struct ModelCache(HashMap<AssetPath<'static>, (SystemTime, Handle<Gltf>, Handle<WorldAsset>)>);

/// Whether the runtime can draw `path` as a scene. OBJ and FBX have no Bevy
/// loader, so they keep the box.
/// Where a blend's cycle stands `ahead` seconds on. A zero cycle steps
/// nowhere, as when only an idle shows.
fn cycle_phase(phase: f32, ahead: f32, cycle: f32) -> f32 {
    if cycle > 1e-4 {
        phase + ahead / cycle
    } else {
        phase
    }
}

/// A blend clip's own cycle position, warped onto the footfall schedule.
fn synced(sync: &Option<blockloom_core::animation::BlendSync>, clip: &str, phase: f32) -> f32 {
    sync.as_ref()
        .and_then(|sync| sync.local(clip, phase))
        .unwrap_or(phase)
}

pub fn is_gltf(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with(".gltf") || lower.ends_with(".glb")
}

/// Where a model's scene sits under its actor. glTF puts a model's front at
/// +Z and an actor faces -Z, so the scene turns half a turn about up.
pub fn scene_transform(scale: [f32; 3]) -> Transform {
    Transform::from_scale(Vec3::from(scale))
        .with_rotation(Quat::from_rotation_y(std::f32::consts::PI))
}

/// Start drawing `visual`'s file under `entity`. Answers whether the scene is
/// already loaded, in which case the box never needs to show.
pub fn attach(
    commands: &mut Commands,
    entity: Entity,
    actor: &str,
    visual: &Visual,
    dir: Option<&Path>,
    assets: &AssetServer,
) -> bool {
    let Visual::Model {
        path,
        scale,
        animation,
        ..
    } = visual
    else {
        return false;
    };
    let source = path.trim();
    if source.is_empty() {
        return false;
    }
    if !is_gltf(source) {
        tracing::warn!("{source}: only glTF and GLB models draw in the game; it shows as its box");
        return false;
    }
    if crate::dense::attach(commands, entity, actor, source, *scale, dir) {
        return false;
    }
    attach_scene(
        commands, entity, actor, source, *scale, animation, dir, assets,
    )
}

/// Draws `source` whole, the way Bevy loads it.
#[allow(clippy::too_many_arguments)]
pub fn attach_scene(
    commands: &mut Commands,
    entity: Entity,
    actor: &str,
    source: &str,
    scale: [f32; 3],
    animation: &str,
    dir: Option<&Path>,
    assets: &AssetServer,
) -> bool {
    let file = crate::worldgen::asset_path(crate::world::asset_path(dir, source));
    let gltf: Handle<Gltf> = assets.load(file.clone());
    let scene: Handle<WorldAsset> = assets.load(GltfAssetLabel::Scene(0).from_asset(file.clone()));
    let loaded = assets.is_loaded_with_dependencies(&scene);
    keep_loaded(commands, file, gltf.clone(), scene.clone());
    let child = commands
        .spawn((
            WorldAssetRoot(scene),
            scene_transform(scale),
            ModelScene {
                actor: entity,
                id: actor.to_string(),
                source: source.to_string(),
                gltf,
                animation: animation.trim().to_string(),
                reported: false,
            },
        ))
        .observe(on_ready)
        .id();
    commands
        .entity(entity)
        .add_child(child)
        .insert(ModelChild(child));
    if loaded {
        commands.entity(entity).remove::<Mesh3d>();
    }
    loaded
}

/// Take the model off an actor whose look is going away.
pub fn detach(commands: &mut Commands, entity: Entity, children: &Query<&ModelChild>) {
    if let Ok(child) = children.get(entity) {
        commands.entity(child.0).despawn();
        commands.entity(entity).remove::<ModelChild>();
    }
}

fn keep_loaded(
    commands: &mut Commands,
    file: AssetPath<'static>,
    gltf: Handle<Gltf>,
    scene: Handle<WorldAsset>,
) {
    commands.queue(move |world: &mut World| {
        let modified = std::fs::metadata(file.path())
            .and_then(|meta| meta.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let Some(server) = world.get_resource::<AssetServer>().cloned() else {
            return;
        };
        let Some(mut cache) = world.get_resource_mut::<ModelCache>() else {
            return;
        };
        let stale = cache
            .0
            .get(&file)
            .is_some_and(|(seen, ..)| *seen != modified);
        cache.0.insert(file.clone(), (modified, gltf, scene));
        if stale {
            server.reload(file);
        }
    });
}

/// Takes away the box that stood in for a model.
pub fn drop_stand_in(commands: &mut Commands, actor: Entity) {
    if let Ok(mut actor) = commands.get_entity(actor) {
        actor.remove::<(
            Mesh3d,
            MeshMaterial3d<StandardMaterial>,
            MeshMaterial3d<GraphMaterial3d>,
            MeshMaterial3d<crate::materials::BoxMaterial>,
            MeshMaterial3d<crate::batching::InstancedMaterial>,
            bevy::mesh::MeshTag,
            crate::batching::InstanceSlot,
        )>();
    }
}

/// The scene is in the world: drop the stand-in box, drop any camera the
/// file brought (the world has one), and start the rig.
#[allow(clippy::too_many_arguments)]
fn on_ready(
    ready: On<WorldInstanceReady>,
    mut commands: Commands,
    scenes: Query<&ModelScene>,
    children: Query<&Children>,
    cameras: Query<(), With<Camera>>,
    mut players: Query<&mut AnimationPlayer>,
    names: Query<&Name>,
    document: Option<Res<crate::engine::SceneDocument>>,
    slots: Query<(
        Option<&bevy::gltf::GltfMaterialName>,
        &MeshMaterial3d<StandardMaterial>,
    )>,
    parents: Query<&ChildOf>,
    targets: Query<&bevy::animation::AnimationTargetId>,
    transforms: Query<&Transform>,
    gltfs: Res<Assets<Gltf>>,
    mut graphs: ResMut<Assets<AnimationGraph>>,
    engine: NonSend<Engine>,
) {
    let Ok(scene) = scenes.get(ready.entity) else {
        return;
    };
    drop_stand_in(&mut commands, scene.actor);
    let surface = engine
        .actor(&scene.id)
        .and_then(|a| a.components.material())
        .filter(|m| !m.finishes.is_empty() && document.as_ref().is_some_and(|d| d.allow_finishes));
    let mut unique = HashMap::new();
    if let Some(material) = surface {
        for e in children.iter_descendants(ready.entity) {
            if let Ok((Some(name), h)) = slots.get(e) {
                let first = unique.entry(name.0.as_str()).or_insert(Some(h.0.id()));
                if *first != Some(h.0.id()) {
                    *first = None;
                }
            }
        }
        for finish in &material.finishes {
            if finish.slot.is_empty() || finish.strength <= 0. {
                continue;
            }
            let reason = match unique.get(finish.slot.as_str()) {
                Some(Some(_)) => continue,
                Some(None) => "ambiguous",
                None => "missing",
            };
            let message = format!(
                "Finish slot {:?} is {reason} in {}: choose a unique material name in Material.",
                finish.slot, scene.source
            );
            warn!("{message}");
            report(&scene.id, message);
        }
    }
    for entity in children.iter_descendants(ready.entity) {
        if let Some(m) = surface
            && let Ok((slot, _)) = slots.get(entity)
            && let Some(f) = m.finish_for(slot.map_or("", |s| s.0.as_str())).cloned()
        {
            if !f.slot.is_empty() && !unique.get(f.slot.as_str()).is_some_and(Option::is_some) {
                continue;
            }
            commands.queue(move |world: &mut World| crate::finish::model_slot(world, entity, f));
        }
        if cameras.contains(entity) {
            commands.entity(entity).despawn();
        }
    }
    let rest = children
        .iter_descendants(ready.entity)
        .filter_map(|bone| Some((bone, *transforms.get(bone).ok()?)))
        .collect();
    commands.entity(ready.entity).insert(RestPose(rest));
    let Some(gltf) = gltfs.get(&scene.gltf) else {
        return;
    };
    let masks = Masks::of(&engine, &scene.id);
    let owner = layer_owners(ready.entity, &masks, &children, &names, &parents);
    build_rig(
        &mut commands,
        ready.entity,
        scene,
        gltf,
        masks,
        &owner,
        &children,
        &targets,
        &mut graphs,
        &mut players,
    );
}

/// Which region past the base owns each bone: the last layer that names it or
/// anything above it.
fn layer_owners(
    scene: Entity,
    masks: &Masks,
    children: &Query<&Children>,
    names: &Query<&Name>,
    parents: &Query<&ChildOf>,
) -> HashMap<Entity, usize> {
    let mut owner = HashMap::new();
    for (i, (_, bones)) in masks.layers.iter().enumerate() {
        for bone in bones {
            let ik = masks.ik.as_ref();
            if let Some(bone) = find_part(scene, ik, bone, children, names, parents) {
                owner.insert(bone, i + 1);
                for below in children.iter_descendants(bone) {
                    owner.insert(below, i + 1);
                }
            }
        }
    }
    owner
}

/// Changed layers take their bones at once, not when the model next loads.
#[allow(clippy::too_many_arguments)]
pub fn remask(
    mut commands: Commands,
    engine: NonSend<Engine>,
    rigs: Query<(Entity, &ModelScene, &ModelRig)>,
    children: Query<&Children>,
    names: Query<&Name>,
    parents: Query<&ChildOf>,
    targets: Query<&bevy::animation::AnimationTargetId>,
    gltfs: Res<Assets<Gltf>>,
    mut graphs: ResMut<Assets<AnimationGraph>>,
    mut players: Query<&mut AnimationPlayer>,
) {
    for (entity, scene, rig) in &rigs {
        let masks = Masks::of(&engine, &scene.id);
        if masks == rig.masks {
            continue;
        }
        let Some(gltf) = gltfs.get(&scene.gltf) else {
            continue;
        };
        for &player in &rig.players {
            if let Ok(mut player) = players.get_mut(player) {
                player.stop_all();
            }
        }
        let owner = layer_owners(entity, &masks, &children, &names, &parents);
        build_rig(
            &mut commands,
            entity,
            scene,
            gltf,
            masks,
            &owner,
            &children,
            &targets,
            &mut graphs,
            &mut players,
        );
    }
}

/// Puts every animation of a loaded model in one graph and starts it.
#[allow(clippy::too_many_arguments)]
fn build_rig(
    commands: &mut Commands,
    entity: Entity,
    scene: &ModelScene,
    gltf: &Gltf,
    masks: Masks,
    owner: &HashMap<Entity, usize>,
    children: &Query<&Children>,
    targets: &Query<&bevy::animation::AnimationTargetId>,
    graphs: &mut Assets<AnimationGraph>,
    players: &mut Query<&mut AnimationPlayer>,
) {
    // Every animation goes in one graph, so the animator can crossfade
    // between them; the look's own animation loops until it takes over.
    let mut graph = AnimationGraph::new();
    let regions = masks.layers.len() + 1;
    if regions > 1 {
        for bone in std::iter::once(entity).chain(children.iter_descendants(entity)) {
            if let Ok(target) = targets.get(bone) {
                let region = owner.get(&bone).copied().unwrap_or(0);
                graph.add_target_to_mask_group(*target, region as u32);
            }
        }
    }
    let mut nodes: HashMap<String, Vec<AnimationNodeIndex>> = HashMap::new();
    let named: HashMap<&Handle<AnimationClip>, &str> = gltf
        .named_animations
        .iter()
        .map(|(name, clip)| (clip, &**name))
        .collect();
    let mut order = Vec::new();
    for (index, clip) in gltf.animations.iter().enumerate() {
        let per_region: Vec<AnimationNodeIndex> = (0..regions)
            .map(|region| {
                graph.add_clip_with_mask(
                    clip.clone(),
                    region_mask(region, regions),
                    1.0,
                    graph.root,
                )
            })
            .collect();
        order.push(per_region[0]);
        if let Some(name) = named.get(clip) {
            nodes.insert(name.to_lowercase(), per_region.clone());
        }
        nodes.insert(format!("animation{index}"), per_region);
    }
    let start = if scene.animation.is_empty() {
        order.first().copied()
    } else {
        let found = nodes
            .get(&scene.animation.to_lowercase())
            .map(|per_region| per_region[0]);
        if found.is_none() {
            let mut names: Vec<&str> = gltf.named_animations.keys().map(|name| &**name).collect();
            names.sort_unstable();
            report(
                &scene.id,
                format!(
                    "{} has no animation called \"{}\" (it has: {})",
                    scene.source,
                    scene.animation,
                    if names.is_empty() {
                        "none".to_string()
                    } else {
                        names.join(", ")
                    }
                ),
            );
        }
        found
    };
    let graph = graphs.add(graph);
    let mut rigged = Vec::new();
    for bone in children.iter_descendants(entity) {
        if let Ok(mut player) = players.get_mut(bone) {
            let mut transitions = AnimationTransitions::new();
            if let Some(node) = start {
                transitions.play(&mut player, node, Duration::ZERO).repeat();
            }
            commands
                .entity(bone)
                .insert((AnimationGraphHandle(graph.clone()), transitions));
            rigged.push(bone);
        }
    }
    commands.entity(entity).insert(ModelRig {
        players: rigged,
        nodes,
        layers: masks.layers.iter().map(|(name, _)| name.clone()).collect(),
        masks,
        missing: None,
    });
}

/// Every model clip an animator shows `overstep` seconds past its tick, with
/// its weight and its own time.
pub fn showing(
    spec: &blockloom_core::animation::AnimationSpec,
    logical: &crate::engine::AnimationPlayer,
    overstep: f32,
) -> Vec<(String, f32, f32)> {
    // Between ticks the rig carries on at the animator's speed.
    let ahead = |speed: f32| {
        if logical.playing {
            overstep * speed.max(0.0)
        } else {
            0.0
        }
    };
    let fade_in = logical
        .fade
        .as_ref()
        .filter(|fade| fade.total > 0.0)
        .map_or(1.0, |fade| (1.0 - fade.left / fade.total).clamp(0.0, 1.0));
    let mut wanted: Vec<(String, f32, f32)> = Vec::new();
    let mut put = |clip_name: &str, weight: f32, elapsed: f32, phase: Option<f32>| {
        let Some(clip) = spec.find_clip(clip_name) else {
            return;
        };
        let at = match phase {
            Some(phase) => clip.local_time(phase * clip.duration()),
            None => clip.local_time(elapsed),
        };
        wanted.push((clip.rig_name().to_string(), weight, at));
    };
    let now = ahead(logical.speed);
    if logical.blend.is_empty() {
        put(&logical.clip, fade_in, logical.elapsed + now, None);
    } else {
        let phase = cycle_phase(logical.phase, now, logical.cycle);
        for (name, w) in &logical.blend {
            if logical.free.contains(name) {
                put(name, w * fade_in, logical.elapsed + now, None);
            } else {
                put(
                    name,
                    w * fade_in,
                    0.0,
                    Some(synced(&logical.sync, name, phase)),
                );
            }
        }
    }
    if let Some(fade) = &logical.fade {
        let out = 1.0 - fade_in;
        let then = ahead(fade.speed);
        if fade.blend.is_empty() {
            put(&fade.clip, out, fade.elapsed + then, None);
        } else {
            let phase = cycle_phase(fade.phase, then, fade.cycle);
            for (name, w) in &fade.blend {
                if fade.free.contains(name) {
                    put(name, w * out, fade.elapsed + then, None);
                } else {
                    put(name, w * out, 0.0, Some(synced(&fade.sync, name, phase)));
                }
            }
        }
    }
    wanted
}

/// The drawing half of the 3D animator: puts the clips each actor's animator
/// plays (`anim2d::step_animations` keeps its clock, blend shares, markers and
/// states on the tick) on its model, each at its weight and held to the
/// animator's time, so the rig shows exactly where the simulation stands.
/// The weights are set here, not by Bevy's transitions, so a crossfade out of
/// a blend fades every clip of it.
pub fn drive_animations(
    mut commands: Commands,
    engine: NonSend<Engine>,
    fixed: Res<Time<Fixed>>,
    actors: Query<(
        &crate::engine::ActorId,
        &crate::engine::AnimationPlayer,
        &ModelChild,
        Option<&crate::anim_layers::AnimationLayers>,
    )>,
    mut rigs: Query<&mut ModelRig>,
    mut players: Query<(&mut AnimationPlayer, Has<AnimationTransitions>)>,
) {
    for (id, logical, child, layered) in &actors {
        let Ok(mut rig) = rigs.get_mut(child.0) else {
            continue;
        };
        let Some(spec) = engine.actor(&id.0).and_then(|a| a.components.animation()) else {
            continue;
        };
        if spec.find_clip(&logical.clip).is_none() {
            continue;
        }
        let overstep = fixed.overstep().as_secs_f32();
        let wanted = showing(spec, logical, overstep);
        // A layer's bones take its weight of the layer's clip, and keep the
        // rest of the base.
        let mut layer_clips: Vec<(usize, f32, String, f32)> = Vec::new();
        for play in layered.map_or(&[][..], |layers| &layers.0[..]) {
            let (Some(region), Some(clip)) =
                (rig.region_of(&play.layer), spec.find_clip(&play.clip))
            else {
                continue;
            };
            let moving = !play.ended && logical.playing;
            let at = clip.local_time(play.elapsed + if moving { overstep } else { 0.0 });
            layer_clips.push((
                region,
                play.weight.clamp(0.0, 1.0),
                clip.rig_name().to_string(),
                at,
            ));
        }
        let regions = rig.layers.len() + 1;
        let mut weights: HashMap<AnimationNodeIndex, (f32, f32)> = HashMap::new();
        let mut add =
            |rig: &mut ModelRig, name: &str, region: usize, weight: f32, at: f32| match rig
                .node_in(name, region)
            {
                Some(node) => {
                    let entry = weights.entry(node).or_insert((0.0, at));
                    entry.0 += weight;
                }
                None if rig.missing.as_deref() != Some(name) => {
                    rig.missing = Some(name.to_string());
                    report(
                        &id.0,
                        format!("the model has no animation called \"{name}\" for its animator"),
                    );
                }
                None => {}
            };
        for region in 0..regions {
            let layer = layer_clips.iter().find(|(r, ..)| *r == region);
            let keep = 1.0 - layer.map_or(0.0, |(_, w, ..)| *w);
            for (name, weight, at) in &wanted {
                add(&mut rig, name, region, weight * keep, *at);
            }
            if let Some((_, w, name, at)) = layer {
                add(&mut rig, name, region, *w, *at);
            }
        }
        for &entity in &rig.players {
            let Ok((mut player, transitions)) = players.get_mut(entity) else {
                continue;
            };
            if transitions {
                // The animator takes over from the look's own looping clip.
                commands.entity(entity).remove::<AnimationTransitions>();
            }
            let stale: Vec<AnimationNodeIndex> = player
                .playing_animations()
                .map(|(node, _)| *node)
                .filter(|node| !weights.contains_key(node))
                .collect();
            for node in stale {
                player.stop(node);
            }
            for (&node, &(weight, at)) in &weights {
                if player.animation(node).is_none() {
                    player.play(node);
                }
                if let Some(active) = player.animation_mut(node) {
                    active.set_speed(0.0).set_weight(weight).seek_to(at);
                }
            }
        }
    }
}

/// On an actor whose Material names a texture: what its model is drawn with
/// in place of the file's own materials.
#[derive(Component)]
pub struct Dress(pub Handle<StandardMaterial>);

/// On a part of a dressed model: the material its file gave it.
#[derive(Component)]
pub struct Undressed(Handle<StandardMaterial>);

/// Draws a model with its actor's Material once both are there, and with its
/// own again when that goes.
#[allow(clippy::type_complexity)]
pub fn dress(
    mut commands: Commands,
    changed: Query<Entity, Changed<Dress>>,
    ready: Query<&ModelScene, Added<RestPose>>,
    mut undressed: RemovedComponents<Dress>,
    actors: Query<(&ModelChild, Option<&Dress>)>,
    children: Query<&Children>,
    parts: Query<
        (&MeshMaterial3d<StandardMaterial>, Option<&Undressed>),
        Without<crate::dense::DensePiece>,
    >,
) {
    let again: std::collections::HashSet<Entity> = changed
        .iter()
        .chain(ready.iter().map(|scene| scene.actor))
        .chain(undressed.read())
        .collect();
    for (child, wanted) in again.iter().filter_map(|actor| actors.get(*actor).ok()) {
        for part in children.iter_descendants(child.0) {
            let Ok((now, own)) = parts.get(part) else {
                continue;
            };
            match (wanted, own) {
                (Some(Dress(wanted)), own) => {
                    if own.is_none() {
                        commands.entity(part).insert(Undressed(now.0.clone()));
                    }
                    commands.entity(part).insert(MeshMaterial3d(wanted.clone()));
                }
                (None, Some(Undressed(own))) => {
                    commands
                        .entity(part)
                        .insert(MeshMaterial3d(own.clone()))
                        .remove::<Undressed>();
                }
                (None, None) => {}
            }
        }
    }
}

/// Say so once when a model file won't load; the box keeps standing in.
pub fn watch_models(
    mut scenes: Query<&mut ModelScene>,
    assets: Res<AssetServer>,
    engine: NonSend<Engine>,
    mut cache: ResMut<ModelCache>,
    time: Res<Time<Real>>,
    mut next: Local<Duration>,
) {
    let poll =
        !engine.running && !engine.starting && crate::bridge::attached() && time.elapsed() >= *next;
    if poll {
        *next = time.elapsed() + Duration::from_millis(500);
    }
    for mut scene in &mut scenes {
        // In Studio a source may be replaced without a document edit.
        if poll
            && engine
                .actor(&scene.id)
                .and_then(|a| a.components.material())
                .is_some_and(|m| !m.finishes.is_empty())
            && let Some(path) = scene.gltf.path()
            && let Some((seen, ..)) = cache.0.get_mut(path)
            && let Ok(modified) = std::fs::metadata(path.path()).and_then(|m| m.modified())
            && *seen != modified
        {
            *seen = modified;
            assets.reload(path.clone());
            scene.reported = false;
        }
        if scene.reported {
            continue;
        }
        if let bevy::asset::LoadState::Failed(error) = assets.load_state(&scene.gltf) {
            scene.reported = true;
            report(
                &scene.id,
                format!("couldn't load the model {}: {error}", scene.source),
            );
        }
    }
}

/// Rigs hold still while the game is paused and move otherwise, including in
/// the scene view, so an idle loop shows while editing.
pub fn pause_rigs(engine: NonSend<Engine>, mut players: Query<&mut AnimationPlayer>) {
    let paused = engine.running && engine.paused;
    for mut player in &mut players {
        if paused && !player.all_paused() {
            player.pause_all();
        } else if !paused && player.all_paused() {
            player.resume_all();
        }
    }
}

/// On a model scene whose size its actor's [`crate::culling::LodGroup`] knows.
#[derive(Component)]
pub struct Sized;

/// A model is hidden when it is too small to see, which takes knowing how big
/// its file really is and not only the scale it is drawn at.
#[allow(clippy::type_complexity)]
pub fn size_models(
    mut commands: Commands,
    scenes: Query<(Entity, &ModelScene), (With<RestPose>, Without<Sized>)>,
    children: Query<&Children>,
    parts: Query<
        (
            Option<&bevy::camera::primitives::Aabb>,
            &GlobalTransform,
            Has<bevy::mesh::skinning::SkinnedMesh>,
        ),
        With<Mesh3d>,
    >,
    mut actors: Query<(&GlobalTransform, &mut crate::culling::LodGroup)>,
) {
    for (entity, scene) in &scenes {
        let Ok((at, mut group)) = actors.get_mut(scene.actor) else {
            continue;
        };
        let mut reach = 0.0f32;
        let mut known = true;
        for part in children.iter_descendants(entity) {
            let Ok((bounds, place, skinned)) = parts.get(part) else {
                continue;
            };
            // Its bones place it, and not its node.
            if skinned {
                reach = 0.0;
                break;
            }
            let Some(bounds) = bounds else {
                known = false;
                break;
            };
            let middle = place.transform_point(bounds.center.into());
            reach = reach.max(
                (middle - at.translation()).length() + place.radius_vec3a(bounds.half_extents),
            );
        }
        if known {
            let scale = at.to_scale_rotation_translation().0.abs().max_element();
            if reach > 0.0 && scale > 0.0 {
                group.set_radius(reach / scale);
            }
            commands.entity(entity).insert(Sized);
        }
    }
}

/// A LOD-culled placeholder hides nothing by itself: the loaded glTF scene
/// hangs off `ModelChild` as its own entities with their own visibility.
/// Visible models keep their authored meshes; distance culling hides the scene.
pub fn sync_model_lod(
    actors: Query<(&crate::culling::LodGroup, &ModelChild)>,
    mut visibility: Query<&mut Visibility>,
) {
    for (group, child) in &actors {
        let Ok(mut shown) = visibility.get_mut(child.0) else {
            continue;
        };
        let hidden = group.is_culled();
        let want = if hidden {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
        if *shown != want {
            *shown = want;
        }
    }
}

fn report(actor: &str, message: String) {
    crate::bridge::send(&RuntimeMessage::Error {
        actor: actor.to_string(),
        message,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::{Indices, PrimitiveTopology};

    fn perspective_camera(app: &mut App) {
        app.world_mut().spawn((
            crate::world::WorldCamera,
            Camera::default(),
            GlobalTransform::default(),
            Projection::Perspective(PerspectiveProjection {
                fov: std::f32::consts::FRAC_PI_2,
                ..default()
            }),
        ));
    }

    #[test]
    fn a_model_wears_its_actors_material_and_gets_its_own_back() {
        let mut app = App::new();
        app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default()))
            .init_asset::<StandardMaterial>()
            .add_systems(Update, dress);
        let mut materials = app.world_mut().resource_mut::<Assets<StandardMaterial>>();
        let [own, wanted] = [0, 1].map(|_| materials.add(StandardMaterial::default()));
        let world = app.world_mut();
        let part = world.spawn(MeshMaterial3d(own.clone())).id();
        let actor = world.spawn_empty().id();
        let scene = world
            .spawn(ModelScene {
                actor,
                id: "a".into(),
                source: "a.glb".into(),
                gltf: Handle::default(),
                animation: String::new(),
                reported: false,
            })
            .add_child(part)
            .id();
        world
            .entity_mut(actor)
            .insert((ModelChild(scene), Dress(wanted.clone())));
        let worn = |app: &App| {
            app.world()
                .get::<MeshMaterial3d<StandardMaterial>>(part)
                .unwrap()
                .0
                .clone()
        };
        app.update();
        assert_eq!(worn(&app), wanted);
        // Its file is read again, so its parts come with their own.
        app.world_mut()
            .entity_mut(part)
            .remove::<Undressed>()
            .insert(MeshMaterial3d(own.clone()));
        app.world_mut()
            .entity_mut(scene)
            .insert(RestPose(HashMap::new()));
        app.update();
        assert_eq!(worn(&app), wanted);
        app.world_mut().entity_mut(actor).remove::<Dress>();
        app.update();
        assert_eq!(worn(&app), own);
    }

    /// The drawing half follows the animator: the clip it plays goes on the
    /// rig held at the animator's time, and a state change crossfades.
    #[test]
    fn the_rig_follows_the_animators_clip_time_and_crossfade() {
        use crate::engine::InsertEngine;
        use blockloom_core::animation::{AnimationClip as Clip, AnimationSpec, LoopMode};
        use blockloom_core::components::ActorComponent;
        let mut app = App::new();
        app.add_plugins((TaskPoolPlugin::default(), bevy::time::TimePlugin));
        app.init_resource::<Assets<AnimationClip>>()
            .init_resource::<Assets<AnimationGraph>>();
        let (_sender, incoming) = std::sync::mpsc::channel();
        let mut engine = Engine::new(incoming, blockloom_core::scene::Mode::ThreeD);
        let mut actor = blockloom_core::project::Actor::new(
            "Hero",
            Visual::Cuboid {
                color: "#FFFFFF".to_string(),
                size: [1.0, 1.0, 1.0],
            },
        );
        let spec = AnimationSpec {
            clips: vec![
                Clip::timed("Walk", 0.8, LoopMode::Loop),
                Clip {
                    rig_animation: "jump_up".to_string(),
                    ..Clip::timed("Jump", 0.5, LoopMode::Once)
                },
            ],
            ..serde_json::from_str("{}").unwrap()
        };
        actor
            .components
            .insert(ActorComponent::Animation { animation: spec });
        let id = actor.id.clone();
        engine.project.actors.push(actor);
        app.insert_engine(engine);

        let mut graph = AnimationGraph::new();
        let mut clips = app.world_mut().resource_mut::<Assets<AnimationClip>>();
        let walk_clip = clips.add(AnimationClip::default());
        let jump_clip = clips.add(AnimationClip::default());
        let walk = graph.add_clip(walk_clip.clone(), 1.0, graph.root);
        let jump = graph.add_clip(jump_clip.clone(), 1.0, graph.root);
        let walk_upper = graph.add_clip(walk_clip, 1.0, graph.root);
        let jump_upper = graph.add_clip(jump_clip, 1.0, graph.root);
        let graph = app
            .world_mut()
            .resource_mut::<Assets<AnimationGraph>>()
            .add(graph);
        let mut player = AnimationPlayer::default();
        let mut transitions = AnimationTransitions::new();
        transitions.play(&mut player, walk, Duration::ZERO);
        let rigged = app
            .world_mut()
            .spawn((player, transitions, AnimationGraphHandle(graph)))
            .id();
        let scene = app
            .world_mut()
            .spawn(ModelRig {
                players: vec![rigged],
                nodes: [
                    ("walk".to_string(), vec![walk, walk_upper]),
                    ("jump_up".to_string(), vec![jump, jump_upper]),
                ]
                .into_iter()
                .collect(),
                layers: vec!["upper body".to_string()],
                masks: Masks::default(),
                missing: None,
            })
            .id();
        let actor = app
            .world_mut()
            .spawn((
                crate::engine::ActorId(id),
                ModelChild(scene),
                crate::engine::AnimationPlayer {
                    clip: "Walk".to_string(),
                    elapsed: 1.0,
                    speed: 1.0,
                    ..Default::default()
                },
            ))
            .id();
        app.add_systems(Update, drive_animations);
        app.update();
        let at = |app: &App, node| {
            app.world()
                .get::<AnimationPlayer>(rigged)
                .unwrap()
                .animation(node)
                .map(|active| active.seek_time())
        };
        let weight = |app: &App, node| {
            app.world()
                .get::<AnimationPlayer>(rigged)
                .unwrap()
                .animation(node)
                .map_or(0.0, |active| active.weight())
        };
        // 1 s into a 0.8 s loop is 0.2 s in.
        assert!((at(&app, walk).unwrap() - 0.2).abs() < 1e-4);

        let mut logical = app
            .world_mut()
            .get_mut::<crate::engine::AnimationPlayer>(actor)
            .unwrap();
        logical.clip = "Jump".to_string();
        logical.elapsed = 0.1;
        logical.fade = Some(crate::engine::AnimationFade {
            clip: "Walk".to_string(),
            elapsed: 1.1,
            speed: 1.0,
            left: 0.05,
            total: 0.2,
            ..Default::default()
        });
        app.update();
        assert!((at(&app, jump).unwrap() - 0.1).abs() < 1e-4);
        // Walk fades out from where it was, still held to the animator.
        assert!((at(&app, walk).unwrap() - 0.3).abs() < 1e-4);
        assert!((weight(&app, jump) - 0.75).abs() < 1e-4);
        assert!((weight(&app, walk) - 0.25).abs() < 1e-4);
        assert!(app.world().get::<AnimationTransitions>(rigged).is_none());

        // A blend plays every clip at its share, in step through one cycle.
        let mut logical = app
            .world_mut()
            .get_mut::<crate::engine::AnimationPlayer>(actor)
            .unwrap();
        logical.fade = None;
        logical.clip = "Walk".to_string();
        logical.blend = vec![("Walk".to_string(), 0.75), ("Jump".to_string(), 0.25)];
        logical.phase = 2.5;
        logical.cycle = 0.725;
        app.update();
        assert!((at(&app, walk).unwrap() - 0.4).abs() < 1e-4);
        assert!(
            (at(&app, jump).unwrap() - 0.5).abs() < 1e-4,
            "a Once clip holds its end"
        );
        assert!((weight(&app, walk) - 0.75).abs() < 1e-4);
        assert!((weight(&app, jump) - 0.25).abs() < 1e-4);
        assert!(app.world().get::<ModelRig>(scene).is_some());

        // A layer at half weight shares its bones with the base clip.
        let mut logical = app
            .world_mut()
            .get_mut::<crate::engine::AnimationPlayer>(actor)
            .unwrap();
        logical.blend.clear();
        logical.elapsed = 0.1;
        app.world_mut()
            .entity_mut(actor)
            .insert(crate::anim_layers::AnimationLayers(vec![
                crate::anim_layers::LayerPlay {
                    layer: "Upper Body".to_string(),
                    clip: "Jump".to_string(),
                    elapsed: 0.2,
                    weight: 0.5,
                    target: 0.5,
                    ..Default::default()
                },
            ]));
        app.update();
        assert!(
            (weight(&app, walk) - 1.0).abs() < 1e-4,
            "the base keeps its bones"
        );
        assert_eq!(weight(&app, jump), 0.0);
        assert!((weight(&app, walk_upper) - 0.5).abs() < 1e-4);
        assert!((weight(&app, jump_upper) - 0.5).abs() < 1e-4);
        assert!((at(&app, jump_upper).unwrap() - 0.2).abs() < 1e-4);
        assert!((at(&app, walk_upper).unwrap() - 0.1).abs() < 1e-4);
    }

    /// Each node's world transform with every channel of `clip` at its first
    /// key, read straight from the file.
    fn posed(glb: &[u8], clip: &str) -> HashMap<String, bevy::math::Affine3A> {
        use bevy::gltf::gltf::animation::util::ReadOutputs;
        let gltf = bevy::gltf::gltf::Gltf::from_slice(glb).expect("a valid glb");
        let blob = gltf.blob.as_deref().expect("a binary chunk");
        let mut local: Vec<Transform> = gltf
            .nodes()
            .map(|node| {
                let (t, r, s) = node.transform().decomposed();
                Transform {
                    translation: Vec3::from(t),
                    rotation: Quat::from_array(r),
                    scale: Vec3::from(s),
                }
            })
            .collect();
        let animation = gltf
            .animations()
            .find(|a| a.name() == Some(clip))
            .expect("the clip");
        for channel in animation.channels() {
            let node = channel.target().node().index();
            match channel.reader(|_| Some(blob)).read_outputs() {
                Some(ReadOutputs::Translations(mut keys)) => {
                    local[node].translation = Vec3::from(keys.next().unwrap());
                }
                Some(ReadOutputs::Rotations(keys)) => {
                    local[node].rotation = Quat::from_array(keys.into_f32().next().unwrap());
                }
                Some(ReadOutputs::Scales(mut keys)) => {
                    local[node].scale = Vec3::from(keys.next().unwrap());
                }
                _ => {}
            }
        }
        let mut parent = HashMap::new();
        for node in gltf.nodes() {
            for child in node.children() {
                parent.insert(child.index(), node.index());
            }
        }
        gltf.nodes()
            .map(|node| {
                let mut at = node.index();
                let mut world = local[at].compute_affine();
                while let Some(&up) = parent.get(&at) {
                    world = local[up].compute_affine() * world;
                    at = up;
                }
                (node.name().unwrap_or_default().to_string(), world)
            })
            .collect()
    }

    /// Where the human's toes point, flat, in its file's own frame: heel to
    /// toe tip of both feet in the first frame of its walk.
    fn human_toes() -> Vec3 {
        let pose = posed(blockloom_core::human::GLB, "Walk");
        let toes = ["Left", "Right"]
            .iter()
            .map(|side| {
                pose[&format!("{side}Toe_End")].translation
                    - pose[&format!("{side}Foot")].translation
            })
            .sum::<bevy::math::Vec3A>();
        Vec3::new(toes.x, 0.0, toes.z).normalize()
    }

    #[test]
    fn a_gltf_model_faces_the_way_its_actor_does() {
        // glTF's front is +Z, and the sample's human follows it.
        assert!(human_toes().dot(Vec3::Z) > 0.95, "{}", human_toes());
        // Under an unturned actor, which faces -Z, the toes point -Z too.
        let drawn = scene_transform([1.0; 3]).rotation * human_toes();
        assert!(drawn.dot(Vec3::NEG_Z) > 0.95, "{drawn}");
        // The scene's scale stays the look's.
        assert_eq!(
            scene_transform([2.0, 3.0, 4.0]).scale,
            Vec3::new(2.0, 3.0, 4.0)
        );
    }

    #[test]
    fn the_figure_bends_its_knees_back_from_its_front() {
        // The figure faces +Z too: a bent knee leaves the ankle toward -Z.
        let pose = posed(&blockloom_core::figure::glb(), "Run");
        let knee = pose["ShinL"].translation;
        let ankle = pose["FootL"].translation;
        assert!(ankle.z < knee.z - 0.05, "knee {knee}, ankle {ankle}");
    }

    #[test]
    fn a_walking_actor_shows_its_model_walking_forward() {
        // The motor faces an actor at atan2(-x, -z) of its velocity.
        for heading in [
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Z,
            Vec3::new(1.0, 0.0, -1.0).normalize(),
        ] {
            let yaw = (-heading.x).atan2(-heading.z);
            let actor = Quat::from_rotation_y(yaw);
            let toes = actor * scene_transform([1.0; 3]).rotation * human_toes();
            assert!(
                toes.dot(heading) > 0.95,
                "walking {heading}, toes point {toes}"
            );
        }
    }

    #[test]
    fn the_generated_figure_is_a_valid_gltf_for_the_loader() {
        let bytes = blockloom_core::figure::glb();
        let gltf = bevy::gltf::gltf::Gltf::from_slice(&bytes).expect("a valid glb");
        let skin = gltf.skins().next().expect("a skin");
        assert_eq!(skin.joints().count(), 17);
        let names: Vec<_> = gltf
            .animations()
            .filter_map(|a| a.name().map(str::to_string))
            .collect();
        assert_eq!(names, ["Idle", "Walk", "Run", "Jump"]);
        let blob = gltf.blob.as_deref().expect("a binary chunk");
        for animation in gltf.animations() {
            for channel in animation.channels() {
                let reader = channel.reader(|_| Some(blob));
                assert!(reader.read_inputs().is_some_and(|times| times.count() >= 2));
            }
        }
    }

    #[test]
    fn the_third_person_human_loads_with_its_clips() {
        let gltf =
            bevy::gltf::gltf::Gltf::from_slice(blockloom_core::human::GLB).expect("a valid glb");
        assert!(gltf.skins().next().is_some_and(|s| s.joints().count() > 20));
        assert!(gltf.images().count() == 1);
        let names: Vec<_> = gltf
            .animations()
            .filter_map(|a| a.name().map(str::to_string))
            .collect();
        assert_eq!(names, ["Idle", "Walk", "Run", "Jump", "Punch", "Death"]);
    }

    /// The simulation reads a hand from the file itself, so it has to put
    /// every bone where the drawn model has it.
    #[test]
    fn the_simulations_bones_stand_where_the_loaded_models_do() {
        use blockloom_core::skeleton::Skeleton;
        let figure = blockloom_core::figure::glb();
        for glb in [figure.as_slice(), blockloom_core::human::GLB] {
            let model = Skeleton::read(glb).unwrap();
            for clip in ["Walk", "Jump"] {
                let drawn = posed(glb, clip);
                let keys = model.find_clip(clip).unwrap();
                for (i, bone) in model.bones.iter().enumerate() {
                    let ours = model.world(i, |_| vec![(keys, 0.0, 1.0)]);
                    let theirs = Mat4::from(drawn[&bone.name]);
                    let ours = Mat4::from_cols_array(&ours.to_cols_array());
                    assert!(theirs.abs_diff_eq(ours, 1e-4), "{clip}: {}", bone.name);
                }
            }
        }
    }

    /// A layer on "right arm" owns the arm that the named hand hangs from,
    /// and a bone that really has a layer's word for a name comes first.
    #[test]
    fn a_layer_owns_the_body_part_it_names() {
        use bevy::ecs::system::RunSystemOnce;
        use blockloom_core::animation::ModelIk;
        let mut world = World::new();
        let mut bone = |name: &str, parent: Option<Entity>| {
            let bone = world.spawn(Name::new(name.to_string())).id();
            if let Some(parent) = parent {
                world.entity_mut(parent).add_child(bone);
            }
            bone
        };
        let scene = bone("Scene", None);
        let chest = bone("Chest", Some(scene));
        let upper = bone("upperarm_r", Some(chest));
        let lower = bone("lowerarm_r", Some(upper));
        let hand = bone("Paw", Some(lower));
        let head = bone("Skull", Some(chest));
        let odd = bone("head", Some(scene));
        let owners = move |masks: Masks| {
            move |children: Query<&Children>, names: Query<&Name>, parents: Query<&ChildOf>| {
                layer_owners(scene, &masks, &children, &names, &parents)
            }
        };
        let masks = |hand: &str| Masks {
            layers: vec![
                ("wave".to_string(), vec!["right arm".to_string()]),
                ("nod".to_string(), vec!["head".to_string()]),
            ],
            ik: Some(ModelIk {
                right_hand: hand.to_string(),
                head: "Skull".to_string(),
                ..Default::default()
            }),
        };
        let owned = world.run_system_once(owners(masks("Paw")));
        let owned = owned.unwrap();
        assert_eq!(
            owned,
            [(upper, 1), (lower, 1), (hand, 1), (odd, 2)]
                .into_iter()
                .collect()
        );
        assert!(!owned.contains_key(&head) && !owned.contains_key(&chest));
        // Another bone named for the hand moves the layer.
        assert_ne!(masks("Paw"), masks("lowerarm_r"));
    }

    #[test]
    fn region_masks_leave_each_region_only_its_own_group() {
        assert_eq!(region_mask(0, 1), 0);
        assert_eq!(region_mask(0, 3), 0b110);
        assert_eq!(region_mask(2, 3), 0b011);
    }

    #[test]
    fn culled_placeholders_hide_the_loaded_scene() {
        let mut app = App::new();
        app.init_resource::<crate::culling::LodPolicy>()
            .init_resource::<crate::culling::Culling>()
            .init_resource::<crate::quality::Scaling>()
            .init_resource::<Assets<Mesh>>()
            .add_systems(Update, (crate::culling::select_lod, sync_model_lod).chain());
        perspective_camera(&mut app);
        let child = app.world_mut().spawn(Visibility::Inherited).id();
        // A 2 m box bounds a 1.73 m sphere: visible at 5 m, gone at 200 m.
        let group = crate::culling::LodGroup::new(1.732).level(0.01, None);
        let actor = app
            .world_mut()
            .spawn((
                GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -5.0)),
                group,
                ModelChild(child),
            ))
            .id();
        app.update();
        assert_eq!(
            *app.world().get::<Visibility>(child).unwrap(),
            Visibility::Inherited
        );
        *app.world_mut().get_mut::<GlobalTransform>(actor).unwrap() =
            GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -200.0));
        app.update();
        assert!(
            app.world()
                .get::<crate::culling::LodGroup>(actor)
                .unwrap()
                .is_culled()
        );
        assert_eq!(
            *app.world().get::<Visibility>(child).unwrap(),
            Visibility::Hidden
        );
        *app.world_mut().get_mut::<GlobalTransform>(actor).unwrap() =
            GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -5.0));
        app.update();
        assert_eq!(
            *app.world().get::<Visibility>(child).unwrap(),
            Visibility::Inherited
        );
    }

    /// A `quads x quads` grid on the XZ plane, with normals and UVs.
    fn grid_mesh(quads: u32) -> Mesh {
        let n = quads + 1;
        let mut positions = Vec::new();
        let mut normals = Vec::new();
        let mut uvs = Vec::new();
        for z in 0..n {
            for x in 0..n {
                positions.push([x as f32, 0.0, z as f32]);
                normals.push([0.0, 1.0, 0.0]);
                uvs.push([x as f32 / quads as f32, z as f32 / quads as f32]);
            }
        }
        let mut indices = Vec::new();
        for z in 0..quads {
            for x in 0..quads {
                let a = z * n + x;
                indices.extend([a, a + 1, a + n, a + 1, a + n + 1, a + n]);
            }
        }
        Mesh::new(
            PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
        .with_inserted_indices(Indices::U32(indices))
    }

    #[test]
    fn model_meshes_stay_intact_until_culled_and_return_up_close() {
        let mut app = App::new();
        app.init_resource::<crate::culling::LodPolicy>()
            .init_resource::<crate::culling::Culling>()
            .init_resource::<crate::quality::Scaling>()
            .init_resource::<Assets<Mesh>>()
            .add_systems(Update, (crate::culling::select_lod, sync_model_lod).chain());
        perspective_camera(&mut app);
        let original = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(grid_mesh(8));
        let part = app
            .world_mut()
            .spawn((Mesh3d(original.clone()), Visibility::Inherited))
            .id();
        let mut scene = app.world_mut().spawn(Visibility::Inherited);
        scene.add_child(part);
        let child = scene.id();
        let group = crate::performance::RenderCache::default()
            .lod(
                &Visual::Model {
                    path: "test.glb".into(),
                    tint: "#fff".into(),
                    scale: [2.0; 3],
                    animation: String::new(),
                },
                &original,
                &mut app.world_mut().resource_mut::<Assets<Mesh>>(),
            )
            .unwrap();
        let actor = app
            .world_mut()
            .spawn((
                GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -5.0)),
                group,
                ModelChild(child),
            ))
            .id();
        app.update();
        assert_eq!(
            app.world()
                .get::<crate::culling::LodGroup>(actor)
                .unwrap()
                .current(),
            Some(0)
        );
        assert_eq!(app.world().get::<Mesh3d>(part).unwrap().0, original);
        *app.world_mut().get_mut::<GlobalTransform>(actor).unwrap() =
            GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -100.0));
        app.update();
        assert_eq!(
            app.world()
                .get::<crate::culling::LodGroup>(actor)
                .unwrap()
                .current(),
            Some(0)
        );
        assert_eq!(app.world().get::<Mesh3d>(part).unwrap().0, original);
        let meshes = app.world().resource::<Assets<Mesh>>();
        assert_eq!(meshes.len(), 1);
        assert_eq!(meshes.get(&original).unwrap().indices().unwrap().len(), 384);
        assert_eq!(
            *app.world().get::<Visibility>(child).unwrap(),
            Visibility::Inherited
        );
        *app.world_mut().get_mut::<GlobalTransform>(actor).unwrap() =
            GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -5.0));
        app.update();
        assert_eq!(
            app.world()
                .get::<crate::culling::LodGroup>(actor)
                .unwrap()
                .current(),
            Some(0)
        );
        assert_eq!(app.world().get::<Mesh3d>(part).unwrap().0, original);
        // Budget pressure changes culling distance without punching mesh holes.
        app.world_mut()
            .resource_mut::<crate::quality::Scaling>()
            .geometry
            .factors[2] = 0.5;
        *app.world_mut().get_mut::<GlobalTransform>(actor).unwrap() =
            GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -50.0));
        app.update();
        assert_eq!(
            *app.world().get::<Visibility>(child).unwrap(),
            Visibility::Inherited
        );
        assert_eq!(app.world().get::<Mesh3d>(part).unwrap().0, original);
        *app.world_mut().get_mut::<GlobalTransform>(actor).unwrap() =
            GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -200.0));
        app.update();
        assert!(
            app.world()
                .get::<crate::culling::LodGroup>(actor)
                .unwrap()
                .is_culled()
        );
        assert_eq!(
            *app.world().get::<Visibility>(child).unwrap(),
            Visibility::Hidden
        );
        assert_eq!(app.world().get::<Mesh3d>(part).unwrap().0, original);
        *app.world_mut().get_mut::<GlobalTransform>(actor).unwrap() =
            GlobalTransform::from_translation(Vec3::new(0.0, 0.0, -5.0));
        app.update();
        assert_eq!(
            *app.world().get::<Visibility>(child).unwrap(),
            Visibility::Inherited
        );
        assert_eq!(app.world().get::<Mesh3d>(part).unwrap().0, original);
    }
}

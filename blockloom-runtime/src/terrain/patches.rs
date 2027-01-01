//! What a terrain's ecology rules grew, drawn patch by patch.
//!
//! Patches come and go with the eye, so a long coast costs what stands near
//! it. Each instance is a [`LodGroup`] holding only the level on show. An
//! edit draws again only the patches whose sum it moved, each in place of its
//! older self. What collides is there whole from the start, one body a patch.

#[cfg(test)]
use super::vegetation::Part;
use super::vegetation::{Look, ModelPart, ScatterInstance, solid_at};
use super::{Built, Terrained};
use crate::batching::{InstanceRecord, attach_shared};
use crate::culling::{LodChanged, LodGroup, LodPolicy};
use crate::streaming::Warmup;
use crate::world::WorldCamera;
use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use blockloom_core::terrain::TerrainSpec;
use blockloom_core::terrain::ecology::stands::{PATCH, Patch, Stands, patch_rect};
use blockloom_core::terrain::scatter::Instance;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// Instances set out in one frame of play, past the patch that reaches it.
const PER_FRAME: usize = 192;
/// How much further off than it came a patch goes.
const LINGER: f32 = 1.15;

/// Scatter layer, then the patch's place in the layer's list.
pub type PatchKey = (u32, u32);

/// The patches of one terrain on show, and every patch's solids.
#[derive(Default)]
pub struct Patches {
    looks: Vec<Arc<Look>>,
    drawn: HashMap<PatchKey, Drawn>,
    solids: HashMap<PatchKey, (u64, Entity)>,
}

struct Drawn {
    sum: u64,
    /// Which set of looks it wears.
    look: Arc<Look>,
    entity: Entity,
    instances: usize,
}

impl Patches {
    pub fn standing(&self) -> usize {
        self.drawn.values().map(|patch| patch.instances).sum()
    }

    pub fn drawn(&self) -> usize {
        self.drawn.len()
    }

    /// Which patches are on show, with the sum each was drawn from.
    #[cfg(test)]
    pub fn on_show(&self) -> std::collections::BTreeMap<PatchKey, (u64, Entity)> {
        let drawn = self.drawn.iter();
        drawn.map(|(k, d)| (*k, (d.sum, d.entity))).collect()
    }

    pub fn take_down(&self, commands: &mut Commands) {
        let drawn = self.drawn.values().map(|patch| patch.entity);
        for entity in drawn.chain(self.solids.values().map(|(_, entity)| *entity)) {
            commands.entity(entity).try_despawn();
        }
    }
}

/// An instance, and what it shows.
#[derive(Component)]
pub struct Grown {
    look: Arc<Look>,
    tint: f32,
    level: Option<usize>,
    parts: Vec<Entity>,
}

/// An instance whose model is still loading.
#[derive(Component)]
pub struct Waiting;

/// Gives a terrain its layers' looks and its patches' solids.
pub fn prepare(
    world: &mut World,
    root: Entity,
    spec: &TerrainSpec,
    built: &Arc<Built>,
    dir: Option<&Path>,
) {
    let Some(stands) = &built.stands else {
        return;
    };
    let Some(mut terrained) = world.get_mut::<Terrained>(root) else {
        return;
    };
    let mut patches = std::mem::take(&mut terrained.patches);
    patches.looks = spec
        .scatter
        .iter()
        .enumerate()
        .map(|(k, layer)| {
            // Its own first: another layer's twin would draw all of it again.
            let own = patches.looks.get(k).into_iter();
            let same = own.chain(&patches.looks).find(|look| look.fits(layer));
            same.cloned()
                .unwrap_or_else(|| Arc::new(Look::of(world, layer, dir)))
        })
        .collect();
    let wanted = bodies(spec, stands);
    let sums: HashMap<PatchKey, u64> = wanted.iter().map(|(key, sum, _)| (*key, *sum)).collect();
    patches.solids.retain(|key, (sum, entity)| {
        let stays = sums.get(key) == Some(sum);
        if !stays {
            world.despawn(*entity);
        }
        stays
    });
    for (key, sum, (layer, patch)) in wanted {
        if patches.solids.contains_key(&key) {
            continue;
        }
        let entity = world.spawn((body(spec, layer, patch), ChildOf(root))).id();
        patches.solids.insert(key, (sum, entity));
    }
    if let Some(mut terrained) = world.get_mut::<Terrained>(root) {
        terrained.patches = patches;
    }
}

/// Every patch that holds something solid, with the sum its body goes by.
fn bodies<'a>(spec: &TerrainSpec, stands: &'a Stands) -> Vec<(PatchKey, u64, (usize, &'a Patch))> {
    let mut out = Vec::new();
    for (k, layer) in spec.scatter.iter().enumerate() {
        if !layer.collide {
            continue;
        }
        // A new radius is a new body round the same instances.
        let shape = [layer.radius, layer.length, layer.shape as u8 as f32];
        let shape = shape
            .iter()
            .fold(u64::from(layer.model.is_empty()), |h, v| {
                h.rotate_left(17) ^ u64::from(v.to_bits())
            });
        for (index, patch) in stands.scatter.get(k).into_iter().flatten().enumerate() {
            if !patch.instances.is_empty() {
                let key = (k as u32, index as u32);
                out.push((key, patch.sum ^ shape, (k, patch)));
            }
        }
    }
    out
}

fn body(spec: &TerrainSpec, layer: usize, patch: &Patch) -> impl Bundle + use<> {
    let layer = &spec.scatter[layer];
    let shapes = patch.instances.iter().map(|i| solid_at(layer, i)).collect();
    (
        rp::RigidBody::Fixed,
        rp::Collider::compound(shapes),
        Transform::default(),
    )
}

/// The solids of every patch, for a world that draws none of them.
pub fn solids(spec: &TerrainSpec, stands: &Stands) -> Vec<(PatchKey, impl Bundle + use<>)> {
    bodies(spec, stands)
        .into_iter()
        .map(|(key, _, (layer, patch))| (key, body(spec, layer, patch)))
        .collect()
}

/// Draws the patches within their layer's cull distance of the eye, nearest
/// first, and takes down the ones well past it.
#[allow(clippy::too_many_arguments)]
pub fn stream_patches(
    mut commands: Commands,
    scaling: Option<Res<crate::quality::Scaling>>,
    policy: Option<Res<LodPolicy>>,
    warmup: Option<Res<Warmup>>,
    camera: Query<(&GlobalTransform, &Projection), With<WorldCamera>>,
    mut roots: Query<(Entity, &Transform, &mut Terrained)>,
) {
    let Ok((camera, projection)) = camera.single() else {
        return;
    };
    let mut worth = scaling.as_ref().map_or(1.0, |s| s.geometry.factors[1])
        * policy.as_ref().map_or(1.0, |p| p.bias);
    if let Projection::Perspective(lens) = projection {
        worth *= (super::vegetation::REFERENCE_FOV * 0.5).tan() / (lens.fov * 0.5).tan();
    }
    let warming = warmup.is_some_and(|w| w.active());
    for (root, transform, mut terrained) in &mut roots {
        let Some(built) = terrained.built.clone() else {
            continue;
        };
        let Some(stands) = &built.stands else {
            continue;
        };
        let eye = transform
            .compute_affine()
            .inverse()
            .transform_point3(camera.translation());
        let shape = built.geometry.shape;
        let reach: Vec<f32> = terrained
            .spec
            .scatter
            .iter()
            .map(|layer| layer.cull_distance * layer.scale[1].max(1.0) * worth)
            .collect();
        let far = |(_, index): PatchKey| {
            let along = index as i32 % stands.count[0];
            let (lo, _) = patch_rect(&shape, [along, index as i32 / stands.count[0]]);
            let dx = eye.x - eye.x.clamp(lo[0], lo[0] + PATCH);
            let dz = eye.z - eye.z.clamp(lo[1], lo[1] + PATCH);
            Vec2::new(dx, dz).length()
        };
        let patches = &terrained.patches;
        let mut gone = Vec::new();
        let mut wanted = Vec::new();
        for (&key, drawn) in &patches.drawn {
            let stays = reach.get(key.0 as usize).is_some_and(|reach| {
                let held = stands.scatter.get(key.0 as usize);
                let patch = held.and_then(|held| held.get(key.1 as usize));
                patch.is_some_and(|p| !p.instances.is_empty()) && far(key) <= reach * LINGER
            });
            if !stays {
                gone.push((key, drawn.entity));
            }
        }
        for (k, held) in stands.scatter.iter().enumerate() {
            let Some(look) = patches.looks.get(k) else {
                continue;
            };
            for (index, patch) in held.iter().enumerate() {
                let key = (k as u32, index as u32);
                if patch.instances.is_empty() {
                    continue;
                }
                let same = patches
                    .drawn
                    .get(&key)
                    .is_some_and(|d| d.sum == patch.sum && Arc::ptr_eq(&d.look, look));
                let distance = far(key);
                if !same && distance <= reach[k] {
                    wanted.push((distance, key, patch));
                }
            }
        }
        if gone.is_empty() && wanted.is_empty() {
            continue;
        }
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let patches = &mut terrained.patches;
        for (key, entity) in gone {
            patches.drawn.remove(&key);
            commands.entity(entity).try_despawn();
        }
        let mut set = 0;
        for (_, key, patch) in wanted {
            if !warming && set >= PER_FRAME {
                break;
            }
            let look = patches.looks[key.0 as usize].clone();
            let entity = commands
                .spawn((Transform::default(), Visibility::default(), ChildOf(root)))
                .id();
            commands.spawn_batch(stand(&look, &patch.instances, entity));
            set += patch.instances.len();
            let drawn = Drawn {
                sum: patch.sum,
                look,
                entity,
                instances: patch.instances.len(),
            };
            if let Some(old) = patches.drawn.insert(key, drawn) {
                commands.entity(old.entity).try_despawn();
            }
        }
    }
}

type Standing = (
    Transform,
    Visibility,
    LodGroup,
    ScatterInstance,
    Grown,
    ChildOf,
);

/// A patch's instances, each showing nothing until its level is picked.
fn stand(
    look: &Arc<Look>,
    instances: &Arc<Vec<Instance>>,
    patch: Entity,
) -> impl Iterator<Item = Standing> + use<> {
    let (look, instances) = (look.clone(), instances.clone());
    (0..instances.len()).map(move |index| {
        let instance = &instances[index];
        (
            Transform::from_translation(Vec3::from(instance.position))
                .with_rotation(Quat::from_array(instance.rotation))
                .with_scale(Vec3::splat(instance.scale)),
            Visibility::default(),
            look.group.clone().unseen(),
            ScatterInstance::default(),
            Grown {
                look: look.clone(),
                tint: instance.tint,
                level: None,
                parts: Vec::new(),
            },
            ChildOf(patch),
        )
    })
}

/// Shows an instance at the level it moved to.
pub fn swap_level(event: On<LodChanged>, mut grown: Query<&mut Grown>, mut commands: Commands) {
    let Ok(mut instance) = grown.get_mut(event.entity) else {
        return;
    };
    let worn = |level: Option<usize>| level.and_then(|k| instance.look.order.get(k)).copied();
    let (old, new) = (worn(instance.level), worn(event.level));
    instance.level = event.level;
    if old == new && old.is_some() {
        return;
    }
    let entity = event.entity;
    commands.queue(move |world: &mut World| show(world, entity));
}

/// Shows the instances whose models have loaded since.
pub fn show_waiting(mut commands: Commands, waiting: Query<Entity, With<Waiting>>) {
    for entity in &waiting {
        commands.queue(move |world: &mut World| show(world, entity));
    }
}

/// Puts an instance's level on it in place of what it wore.
fn show(world: &mut World, entity: Entity) {
    let Some(grown) = world.get::<Grown>(entity) else {
        return;
    };
    let (look, tint) = (grown.look.clone(), grown.tint);
    let part = grown.level.and_then(|k| look.order.get(k)).copied();
    let parts = match part {
        Some(part) => match look.parts(world, part) {
            Some(parts) => parts,
            None => {
                world.entity_mut(entity).insert(Waiting);
                return;
            }
        },
        None => Arc::default(),
    };
    let at = world.get::<GlobalTransform>(entity).copied();
    let at = at.unwrap_or_default();
    // A few dozen shades for all of it: thousands come and go on a walk, and
    // a slot each would send the whole table to the GPU every frame.
    let tint = (tint * 64.0).round() / 64.0;
    let record = InstanceRecord {
        tint: Vec4::new(tint, tint, tint, 1.0),
        ..InstanceRecord::IDENTITY
    };
    let worn = parts
        .iter()
        .map(|part: &ModelPart| {
            // Levels are picked after places and visibility have passed down
            // the tree, so a part comes with its own of both.
            let child = world
                .spawn((
                    Mesh3d(part.mesh.clone()),
                    part.transform,
                    at * part.transform,
                    Visibility::Inherited,
                    InheritedVisibility::VISIBLE,
                    ChildOf(entity),
                ))
                .id();
            attach_shared(
                world,
                child,
                part.key.clone(),
                Some(part.base.clone()),
                record,
            );
            child
        })
        .collect();
    let mut holder = world.entity_mut(entity);
    holder.remove::<Waiting>();
    let Some(mut grown) = holder.get_mut::<Grown>() else {
        return;
    };
    for old in std::mem::replace(&mut grown.parts, worn) {
        world.despawn(old);
    }
}

/// The instances on show whose level is `part`, for tests and tallies.
#[cfg(test)]
pub fn wearing(world: &mut World, part: Part) -> usize {
    world
        .query::<&Grown>()
        .iter(world)
        .filter(|g| g.level.and_then(|k| g.look.order.get(k)) == Some(&part))
        .count()
}

#[cfg(test)]
mod tests {
    use super::super::{Geometry, Maps, Nearby, paint_from};
    use super::*;
    use blockloom_core::terrain::ecology::{Around, EcologyRule, RulePreset, RuleSource};
    use blockloom_core::terrain::{Heightfield, ScatterLayer};
    use std::collections::BTreeMap;

    fn spec() -> TerrainSpec {
        let layer = |name: &str, seed| ScatterLayer {
            name: name.into(),
            density: 6.0,
            spacing: 2.0,
            clumping: 0.0,
            slope: [0.0, 90.0],
            scale: [1.0, 1.0],
            lod1_distance: 10.0,
            cull_distance: 40.0,
            radius: 0.3,
            seed,
            ..ScatterLayer::default()
        };
        let mut rocks = layer("Rocks", 3);
        rocks.density = 1.0;
        rocks.spacing = 6.0;
        rocks.avoid_actors = false;
        let mut ferns = layer("Ferns", 4);
        ferns.collide = false;
        ferns.rules = vec![EcologyRule {
            source: RuleSource::Actor,
            ..EcologyRule::preset(RulePreset::KeepOff, "Boulder")
        }];
        TerrainSpec {
            size: [256.0, 256.0],
            resolution: 129,
            scatter: vec![rocks, ferns],
            ..TerrainSpec::default()
        }
    }

    fn round(x: f32) -> Arc<Around> {
        use blockloom_core::terrain::ecology::survey::{Part, Thing};
        Arc::new(Around {
            things: vec![Thing {
                actor: "b".into(),
                name: "Boulder".into(),
                corridor: false,
                parts: vec![Part {
                    a: [x, -100.0],
                    b: [x, -100.0],
                    radius: 3.0,
                }],
            }],
            wind: [1.0, 0.0],
            ..Around::default()
        })
    }

    fn built(spec: &TerrainSpec, x: f32, before: Option<Arc<Built>>) -> Arc<Built> {
        let field = Heightfield::flat(129, 0.5);
        let geometry = match &before {
            Some(before) => before.geometry.clone(),
            None => Arc::new(Geometry::from_parts(field, None, spec)),
        };
        let maps = Maps {
            splat: None,
            grass: vec![],
            scatter: vec![None, None],
            masks: vec![],
            spots: vec![None, None],
        };
        let around = round(x);
        Arc::new(paint_from(
            spec,
            geometry,
            maps,
            Nearby::Rules { around, before },
        ))
    }

    struct Walk {
        app: App,
        root: Entity,
        eye: Entity,
    }

    impl Walk {
        fn new(x: f32) -> Walk {
            let mut app = App::new();
            app.add_plugins((MinimalPlugins, TransformPlugin, AssetPlugin::default()));
            app.init_asset::<Mesh>()
                .init_resource::<LodPolicy>()
                .init_resource::<crate::culling::Culling>()
                .add_systems(Update, (stream_patches, show_waiting))
                .add_systems(
                    PostUpdate,
                    crate::culling::select_lod.after(bevy::transform::TransformSystems::Propagate),
                )
                .add_observer(swap_level);
            let eye = app
                .world_mut()
                .spawn((
                    Camera::default(),
                    Projection::default(),
                    WorldCamera,
                    Transform::default(),
                ))
                .id();
            let spec = spec();
            let mut terrained = Terrained::fresh(spec.clone(), 1);
            let made = built(&spec, x, None);
            terrained.built = Some(made.clone());
            let root = app
                .world_mut()
                .spawn((Transform::default(), Visibility::default(), terrained))
                .id();
            prepare(app.world_mut(), root, &spec, &made, None);
            Walk { app, root, eye }
        }

        fn go(&mut self, x: f32, z: f32) {
            let mut eye = self.app.world_mut().get_mut::<Transform>(self.eye).unwrap();
            eye.translation = Vec3::new(x, 22.0, z);
            // Enough frames for all of it to be set out.
            for _ in 0..40 {
                self.app.update();
            }
        }

        fn patches(&self) -> &Patches {
            &self
                .app
                .world()
                .get::<Terrained>(self.root)
                .unwrap()
                .patches
        }

        /// Where everything on show stands, as it stands there.
        fn standing(&mut self) -> BTreeMap<[u32; 3], [u32; 4]> {
            let world = self.app.world_mut();
            let mut all = world.query::<(&Grown, &Transform)>();
            let all: Vec<_> = all
                .iter(world)
                .map(|(_, t)| {
                    let at = t.translation.to_array().map(f32::to_bits);
                    (at, t.rotation.to_array().map(f32::to_bits))
                })
                .collect();
            let count = all.len();
            let all: BTreeMap<_, _> = all.into_iter().collect();
            assert_eq!(all.len(), count, "something stands twice");
            assert_eq!(self.patches().standing(), count);
            all
        }
    }

    #[test]
    fn patches_come_and_go_and_come_back_the_same() {
        let mut there = Walk::new(0.0);
        there.go(-90.0, -90.0);
        let first = there.standing();
        let drawn = there.patches().drawn();
        assert!(!first.is_empty() && drawn < 2 * 64 / 3, "{drawn} patches");
        there.go(90.0, 90.0);
        let second = there.standing();
        assert!(
            first.keys().all(|at| !second.contains_key(at)),
            "left behind"
        );
        there.go(-90.0, -90.0);
        assert_eq!(there.standing(), first);

        // Arriving from the other end finds the same ground.
        let mut back = Walk::new(0.0);
        back.go(90.0, 90.0);
        assert_eq!(back.standing(), second);
        back.go(-90.0, -90.0);
        assert_eq!(back.standing(), first);
    }

    #[test]
    fn only_near_things_wear_their_full_shape() {
        let mut walk = Walk::new(0.0);
        walk.go(0.0, 0.0);
        let world = walk.app.world_mut();
        let (near, far) = (wearing(world, Part::Near), wearing(world, Part::Far));
        assert!(near > 0 && far > near, "{near} near, {far} far");
        let parts = world.query::<&Mesh3d>().iter(world).count();
        assert_eq!(parts, near + far, "one level each");
        walk.go(8.0, 0.0);
        let world = walk.app.world_mut();
        let (near, far) = (wearing(world, Part::Near), wearing(world, Part::Far));
        let parts = world.query::<&Mesh3d>().iter(world).count();
        assert_eq!(parts, near + far, "the old level stayed on");
    }

    #[test]
    fn an_edit_draws_again_only_what_it_moved() {
        let mut walk = Walk::new(0.0);
        walk.go(0.0, -100.0);
        let before = walk.patches().on_show();
        let solid = walk.patches().solids.clone();
        let spec = spec();
        let old = walk.app.world().get::<Terrained>(walk.root).unwrap();
        let moved = built(&spec, 4.0, old.built.clone());
        let stands = moved.stands.as_ref().unwrap();
        assert!(stands.placed < 8 && stands.kept > 100, "{}", stands.placed);
        let world = walk.app.world_mut();
        world.get_mut::<Terrained>(walk.root).unwrap().built = Some(moved.clone());
        prepare(world, walk.root, &spec, &moved, None);
        walk.go(0.0, -100.0);
        let after = walk.patches().on_show();
        assert!(before.keys().eq(after.keys()));
        let changed = before.iter().filter(|(key, was)| after[key] != **was);
        let changed = changed.count();
        assert!((1..8).contains(&changed), "{changed} drawn again");
        // Ferns aren't solid, so nothing of that changed.
        assert_eq!(walk.patches().solids, solid);
        walk.standing();
    }
}

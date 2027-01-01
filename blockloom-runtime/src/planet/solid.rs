//! What is stood on: the ground's finest tiles, near whatever can touch
//! them. They are the same wherever a camera is and however coarse the
//! picture, and a body never gets to one that isn't there: what is needed
//! for this step is made in this step.

use super::{Live, Planets};
use crate::engine::{ActorId, Engine};
use crate::physics_install::PlannedCollider;
use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, futures_lite::future};
use bevy_rapier3d::prelude as rp;
use blockloom_core::physics::ids::ColliderId;
use blockloom_core::physics::{ColliderFilter, controller};
use blockloom_core::planet::kernel::Ground;
use blockloom_core::planet::kernel::mesh::{Opening, Patch, grid};
use blockloom_core::planet::kernel::sphere::{Tile, between};
use blockloom_core::scene::Mode;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, Weak};

/// What ground meets: everything that meets the default layer.
pub(crate) fn filter() -> ColliderFilter {
    ColliderFilter {
        layer: 1,
        overrides: Default::default(),
        legacy_mask: None,
    }
}
/// Ground this close is made before it is needed, metres.
const SOON: f64 = 48.0;
/// And kept until it is this far off.
const KEEP: f64 = 110.0;
/// Room round a body, over its own size and how far it gets in a step.
const ROOM: f64 = 3.0;

/// A piece of ground or a whole dig site.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Piece {
    Tile(Tile),
    Site(String),
}

struct Laid {
    entity: Entity,
    digest: u64,
    /// The ground it was made of, so a neighbour needn't work it out again.
    _of: Vec<Arc<Patch>>,
}

/// A tile as it is stood on, see [`Patch::solid`].
struct Ready {
    origin: DVec3,
    points: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    of: Vec<Arc<Patch>>,
}

impl Ready {
    fn new(ground: &Ground, tile: Tile, turn: DQuat) -> Self {
        let mut of = vec![patch(ground, tile, turn)];
        of.extend(tile.around().into_iter().map(|t| patch(ground, t, turn)));
        let next: Vec<&Patch> = of[1..].iter().map(|p| &**p).collect();
        let (points, triangles) = of[0].solid(&next, grid(ground.radius()));
        Self {
            origin: of[0].origin,
            points,
            triangles,
            of,
        }
    }
}

/// Names all that shapes what is stood on in a tile.
fn digest(ground: &Ground, tile: &Tile) -> u64 {
    (tile.around().iter()).fold(ground.digest_of(tile), |all, next| {
        (all.rotate_left(7) ^ ground.digest_of(next)).wrapping_mul(0x9E37_79B9_7F4A_7C15)
    })
}

#[derive(Resource, Default)]
pub struct Solid {
    laid: HashMap<(String, Piece), Laid>,
    coming: HashMap<(String, Tile), (u64, Task<Ready>)>,
    /// As worked out since the ground last changed.
    digests: HashMap<(usize, Tile), u64>,
    /// How many were made on the spot, and how many were there in time.
    pub stats: Stats,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize)]
pub struct Stats {
    pub laid: usize,
    pub late: usize,
    pub early: usize,
}

impl Solid {
    /// The tiles of a planet that can be stood on right now.
    pub fn tiles<'a>(&'a self, body: &'a str) -> impl Iterator<Item = Tile> + 'a {
        (self.laid.keys()).filter_map(move |(of, piece)| match piece {
            Piece::Tile(tile) if of == body => Some(*tile),
            _ => None,
        })
    }

    /// Whether the ground there is stood on right now.
    pub fn has(&self, live: &Live, tile: &Tile) -> bool {
        (self.laid.get(&(live.body.clone(), Piece::Tile(*tile))))
            .is_some_and(|l| l.digest == digest(&live.ground, tile))
    }
}

/// On each piece's collider.
#[derive(Component)]
pub struct GroundPiece;

pub(super) fn register(app: &mut App) {
    use crate::simulation::SimStep;
    app.add_systems(
        FixedUpdate,
        (super::turn, lay)
            .chain()
            .after(SimStep::Lifetimes)
            .before(SimStep::Common)
            .in_set(crate::world::SimulationSet),
    );
}

type Made = HashMap<(u64, Tile, [u64; 4]), Weak<Patch>>;
static MADE: Mutex<Option<Made>> = Mutex::new(None);

/// A tile as worked out, or as the other world of this process has it: a
/// game's server and its picture want the same ground.
pub fn patch(ground: &Ground, tile: Tile, turn: DQuat) -> Arc<Patch> {
    let key = (
        ground.digest_of(&tile),
        tile,
        turn.to_array().map(f64::to_bits),
    );
    let kept = MADE.lock().expect("made ground");
    if let Some(patch) = kept.as_ref().and_then(|m| m.get(&key)?.upgrade()) {
        return patch;
    }
    drop(kept);
    let patch = Arc::new(Patch::new(ground, tile, turn));
    let mut kept = MADE.lock().expect("made ground");
    let made = kept.get_or_insert_default();
    if made.len() > 4096 {
        made.retain(|_, p| p.strong_count() > 0);
    }
    made.insert(key, Arc::downgrade(&patch));
    patch
}

/// The finest tiles within `reach` metres along the ground.
pub fn round(ground: &Ground, dir: DVec3, reach: f64) -> Vec<Tile> {
    let angle = reach / ground.radius();
    let first = Tile::at(dir, ground.finest);
    let mut all = vec![first];
    let mut seen = HashSet::from([first]);
    let mut at = 0;
    while at < all.len() {
        for next in all[at].around() {
            if seen.insert(next) && between(next.middle(), dir) <= next.angle() + angle {
                all.push(next);
            }
        }
        at += 1;
    }
    all
}

/// A body that slides over the edge between two triangles of a `smooth`
/// shape sees the ground and not the edge. That only holds where both are in
/// it: the rim of a dig site has nobody on its other side, so there every
/// edge counts.
fn shape(points: Vec<Vec3>, triangles: Vec<[u32; 3]>, smooth: bool) -> Option<rp::Collider> {
    if triangles.is_empty() {
        return None;
    }
    let flags = if smooth {
        rp::TriMeshFlags::FIX_INTERNAL_EDGES
    } else {
        rp::TriMeshFlags::empty()
    };
    rp::Collider::trimesh_with_flags(points, triangles, flags).ok()
}

/// Who can touch ground: everything with a controller, and every body that
/// physics moves.
type Movers<'w, 's> = Query<
    'w,
    's,
    (
        &'static ActorId,
        &'static GlobalTransform,
        Option<&'static rp::RigidBody>,
        Option<&'static rp::Velocity>,
        Option<&'static rp::Sleeping>,
    ),
>;

#[allow(clippy::too_many_arguments)]
fn lay(
    mut commands: Commands,
    engine: NonSend<Engine>,
    planets: Res<Planets>,
    mut solid: ResMut<Solid>,
    layers: Option<Res<crate::physics_install::PhysicsLayers>>,
    movers: Movers,
    time: Res<Time<Fixed>>,
    mut made: Local<u64>,
) {
    let solid = &mut *solid;
    if !engine.running || planets.all.is_empty() {
        for (_, laid) in solid.laid.drain() {
            commands.entity(laid.entity).try_despawn();
        }
        solid.coming.clear();
        solid.digests.clear();
        solid.stats = default();
        return;
    }
    let dt = f64::from(time.timestep().as_secs_f32());
    let filter = filter();
    let groups = layers.as_ref().map(|l| {
        let bits = filter.groups(&l.settings, Mode::ThreeD, false);
        rp::CollisionGroups::new(
            rp::Group::from_bits_retain(bits.memberships),
            rp::Group::from_bits_retain(bits.filter),
        )
    });
    let edited = std::mem::replace(&mut *made, planets.revision) != planets.revision;
    if edited || solid.digests.len() > 20_000 {
        solid.digests.clear();
    }
    let digests = &mut solid.digests;
    let mut digest_of = |k: usize, tile: &Tile| {
        *(digests.entry((k, *tile))).or_insert_with(|| digest(&planets.all[k].ground, tile))
    };
    // The ground each body needs in this step, and soon.
    let mut now: HashSet<(usize, Tile)> = HashSet::new();
    let mut soon: HashSet<(usize, Tile)> = HashSet::new();
    let mut keep: Vec<(usize, DVec3)> = Vec::new();
    for (id, at, body, velocity, sleeping) in &movers {
        let walks = controller::has(&id.0);
        let loose = body.is_some_and(|b| *b == rp::RigidBody::Dynamic);
        if !walks && (!loose || sleeping.is_some_and(|s| s.sleeping)) {
            // What sleeps still lies on something.
            if loose {
                for (k, live) in planets.all.iter().enumerate() {
                    keep.push((k, live.local(at.translation())));
                }
            }
            continue;
        }
        let speed = velocity.map_or(0.0, |v| f64::from(v.linear.length()));
        let speed = if walks { speed.max(30.0) } else { speed };
        let size = f64::from(at.to_scale_rotation_translation().0.max_element()).max(1.0);
        for (k, live) in planets.all.iter().enumerate() {
            if live.stands != super::Stands::Here {
                continue;
            }
            let local = live.local(at.translation());
            let far = local.length();
            let high = live.ground.radius() + live.ground.highest() + SOON;
            if far > high || far < 1e-3 {
                continue;
            }
            let dir = local / far;
            keep.push((k, local));
            let over = live.over(local).abs();
            let need = ROOM + size * 2.0 + speed * dt * 3.0;
            if over < need + 8.0 {
                now.extend(round(&live.ground, dir, need).into_iter().map(|t| (k, t)));
            }
            if over < SOON * 2.0 {
                soon.extend(round(&live.ground, dir, SOON).into_iter().map(|t| (k, t)));
            }
        }
    }
    // Taken up where nobody is any more.
    let all = &planets.all;
    let near = |live: &str, dir: DVec3, wide: f64| {
        (keep.iter()).any(|(k, p)| {
            all[*k].body == live
                && between(p.normalize_or(DVec3::Y), dir) * all[*k].ground.radius() < KEEP + wide
        })
    };
    solid.laid.retain(|(body, piece), laid| {
        let stays = match all.iter().find(|p| p.body == *body) {
            None => false,
            Some(live) => match piece {
                Piece::Tile(t) => near(body, t.middle(), t.angle() * live.ground.radius()),
                Piece::Site(id) => (live.ground.dug().find(|v| v.id == *id))
                    .is_some_and(|v| near(body, v.middle(), v.angle() * live.ground.radius())),
            },
        };
        if !stays {
            commands.entity(laid.entity).try_despawn();
        }
        stays
    });
    solid
        .coming
        .retain(|(body, t), _| near(body, t.middle(), KEEP));

    let put = |commands: &mut Commands, live: &Live, name: &str, at: DVec3, shape| {
        let place = Transform::from_translation((live.frame.at + at).as_vec3());
        let mut piece = commands.spawn((
            GroundPiece,
            place,
            GlobalTransform::from(place),
            shape,
            rp::Friction::coefficient(0.9),
            PlannedCollider {
                id: ColliderId::from(format!("{}#{name}", live.actor).as_str()),
                actor: live.actor.clone(),
                body: None,
                filter,
                trigger: false,
                queryable: true,
            },
            rp::ActiveEvents::COLLISION_EVENTS,
        ));
        if let Some(groups) = groups {
            piece.insert(groups);
        }
        piece.id()
    };
    // Changed ground under what is laid is as urgent as new ground.
    let stale: Vec<(usize, Tile)> = if edited {
        (solid.laid.iter())
            .filter_map(|((body, piece), laid)| {
                let k = all.iter().position(|p| p.body == *body)?;
                let Piece::Tile(tile) = piece else {
                    return None;
                };
                (laid.digest != digest_of(k, tile)).then_some((k, *tile))
            })
            .collect()
    } else {
        Vec::new()
    };
    now.extend(stale);
    let mut wanted: Vec<(usize, Tile, bool)> = (now.iter().map(|(k, t)| (*k, *t, true)))
        .chain(soon.difference(&now).map(|(k, t)| (*k, *t, false)))
        .collect();
    wanted.sort_by_key(|w| (!w.2, w.0, w.1));
    for (k, tile, must) in wanted {
        let live = &all[k];
        let digest = digest_of(k, &tile);
        let key = (live.body.clone(), Piece::Tile(tile));
        if solid.laid.get(&key).is_some_and(|l| l.digest == digest) {
            continue;
        }
        let waiting = (live.body.clone(), tile);
        let ready = match solid.coming.get_mut(&waiting) {
            Some((of, task)) if *of == digest => match future::block_on(future::poll_once(task)) {
                Some(made) => {
                    solid.coming.remove(&waiting);
                    solid.stats.early += 1;
                    Some(made)
                }
                None if must => {
                    // Started in time, but this step can't wait for a turn.
                    let (_, task) = solid.coming.remove(&waiting).expect("just found");
                    solid.stats.late += 1;
                    Some(future::block_on(task))
                }
                None => continue,
            },
            _ if must => {
                solid.stats.late += 1;
                Some(Ready::new(&live.ground, tile, live.frame.turn))
            }
            _ => {
                let (ground, turn) = (live.ground.clone(), live.frame.turn);
                let task = AsyncComputeTaskPool::get()
                    .spawn(async move { Ready::new(&ground, tile, turn) });
                solid.coming.insert(waiting, (digest, task));
                continue;
            }
        };
        let Some(made) = ready else {
            continue;
        };
        if let Some(old) = solid.laid.remove(&key) {
            commands.entity(old.entity).try_despawn();
        }
        // A tile a dig site covers whole has nothing of its own.
        let entity = match shape(made.points, made.triangles, true) {
            Some(shape) => {
                let name = format!("{}/{}/{}/{}", tile.face, tile.level, tile.x, tile.y);
                put(&mut commands, live, &name, made.origin, shape)
            }
            None => commands.spawn_empty().id(),
        };
        let laid = Laid {
            entity,
            digest,
            _of: made.of,
        };
        solid.laid.insert(key, laid);
    }
    // A dig site's ground comes with the first tile it has a part in.
    for live in all {
        for volume in live.ground.dug() {
            let key = (live.body.clone(), Piece::Site(volume.id.clone()));
            let digest = volume.digest();
            if solid.laid.get(&key).is_some_and(|l| l.digest == digest) {
                continue;
            }
            let wide = volume.angle() * live.ground.radius();
            if !near(&live.body, volume.middle(), wide) {
                continue;
            }
            let open = Opening::new(&live.ground, volume, live.frame.turn);
            if let Some(old) = solid.laid.remove(&key) {
                commands.entity(old.entity).try_despawn();
            }
            let triangles = open.triangles[..open.ground].to_vec();
            let entity = match shape(open.points, triangles, false) {
                Some(shape) => put(&mut commands, live, &volume.id, open.origin, shape),
                None => commands.spawn_empty().id(),
            };
            let laid = Laid {
                entity,
                digest,
                _of: Vec::new(),
            };
            solid.laid.insert(key, laid);
        }
    }
    solid.stats.laid = solid.laid.len();
}

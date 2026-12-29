//! The actor owns the recipe. Rapier owns the particles and the collision mesh.
mod aperture;
mod portal;
pub(crate) mod render;
mod step;
mod sweep;
use crate::engine::{ActorId, Engine};
use crate::physics_install::PlannedCollider;
use bevy::prelude::*;
use bevy_rapier3d::prelude as rp;
use bevy_rapier3d::rapier::dynamics::{SoftBodyMaterial, SpringCoefficients};
use blockloom_core::physics::ColliderId;
use blockloom_core::physics::cloth::DeformableSurface;
use blockloom_core::physics::doorway::Side;
use blockloom_core::project::Actor;
pub(crate) use portal::Chart;
use std::sync::Arc;
pub(crate) use step::{Admission, Slice, Tick, Witnesses};

#[derive(Component)]
pub(crate) struct Surface {
    pub spec: DeformableSurface,
    pub frame: Option<Arc<Frame>>,
    start: Transform,
    generation: Option<u64>,
    invalid: bool,
}

#[derive(Debug)]
pub(crate) struct Frame {
    pub tick: u64,
    pub revision: u64,
    pub previous: Vec<Vec3>,
    pub current: Vec<Vec3>,
    pub side: Option<Side>,
    generation: u64,
}

pub(crate) type Frames = Vec<(String, Update)>;

#[derive(Clone, Debug)]
pub(crate) enum Update {
    Solved(Arc<Frame>),
    Retired {
        revision: u64,
        generation: Option<u64>,
    },
}

impl Surface {
    pub(crate) fn update(&self) -> Option<Update> {
        if self.invalid {
            Some(Update::Retired {
                revision: self.spec.revision(),
                generation: self.generation,
            })
        } else {
            self.frame.clone().map(Update::Solved)
        }
    }

    fn apply(&mut self, update: Update) {
        let (revision, generation) = match &update {
            Update::Solved(f) => (f.revision, Some(f.generation)),
            Update::Retired {
                revision,
                generation,
            } => (*revision, *generation),
        };
        if self.invalid
            || self.spec.revision() != revision
            || (self.generation.is_some() && self.generation != generation)
        {
            return;
        }
        match update {
            Update::Solved(frame) => {
                if self.frame.as_ref().is_none_or(|old| frame.tick > old.tick) {
                    self.generation = generation;
                    self.frame = Some(frame);
                }
            }
            Update::Retired { .. } => {
                self.frame = None;
                self.invalid = true;
            }
        }
    }
}

// The aggregate frame follows the particles, independent of the actor's transform.
#[derive(Component)]
#[relationship(relationship_target = SolvedBy)]
pub(crate) struct SheetOf(Entity);

#[derive(Component)]
#[relationship_target(relationship = SheetOf, linked_spawn)]
pub(crate) struct SolvedBy(Vec<Entity>);

#[derive(Component)]
pub(crate) struct Body {
    portal: Option<portal::Binding>,
    owner: Entity,
    target: Option<Entity>,
    target_side: Option<Side>,
    accepted_target: Transform,
    anchors: Vec<(u32, Vec3)>,
    dynamic: bool,
    revision: u64,
    faces: Arc<[[u32; 3]]>,
    prescribed: Arc<[[u32; 3]]>,
}

// A face has zero mobility on the convex hull of its prescribed vertices.
// Repeat an index to cast a point or edge with the same swept triangle query.
fn prescribed_features(faces: &[[u32; 3]], anchors: &[(u32, Vec3)]) -> Arc<[[u32; 3]]> {
    let mut features = Vec::new();
    for face in faces {
        let mut pinned = face
            .iter()
            .copied()
            .filter(|i| anchors.binary_search_by_key(i, |a| a.0).is_ok());
        if let Some(a) = pinned.next() {
            let b = pinned.next().unwrap_or(a);
            let c = pinned.next().unwrap_or(b);
            features.push([a, b, c]);
        }
    }
    features.sort_unstable();
    features.dedup();
    features.into()
}

pub(crate) fn spawn(commands: &mut Commands, actor: &Actor) -> Option<Entity> {
    let spec = actor.components.deformable_surface()?.clone();
    let start = crate::world::transform_for(actor);
    Some(
        commands
            .spawn((
                crate::world::actor_bundle(actor),
                Surface {
                    spec,
                    start,
                    frame: None,
                    generation: None,
                    invalid: false,
                },
            ))
            .id(),
    )
}

fn build(spec: &DeformableSurface, dynamic: bool) -> rp::SoftBody {
    let [columns, rows] = spec.grid;
    let [w, h] = spec.size;
    let dx = w / (columns - 1) as f32;
    let dy = h / (rows - 1) as f32;
    let pitch = (0.95 / 9.) / dx.min(dy);
    let material = SoftBodyMaterial {
        edge_softness: SpringCoefficients::new(120. * pitch, 1.),
        bend_softness: SpringCoefficients::new(30. * pitch, 1.),
        ..default()
    };
    rp::SoftBody::cloth(
        spec.rest(0).into(),
        Vec3::X * dx,
        -Vec3::Y * dy,
        columns as usize,
        rows as usize,
    )
    .map(|builder| {
        let builder = builder
            .mass(w * h * spec.density)
            .particle_radius(spec.margin)
            .can_sleep(false)
            .self_contacts(false)
            .material(material)
            .linear_damping(spec.damping);
        if dynamic {
            builder
        } else {
            builder.pinned_particles(spec.pins.iter().copied())
        }
    })
}

fn invalidate(actor: &str, surface: &mut Surface, reason: &str) {
    surface.frame = None;
    surface.invalid = true;
    error!("{}: {reason}", actor);
    crate::bridge::send(&blockloom_protocol::RuntimeMessage::Error {
        actor: actor.into(),
        message: reason.to_string(),
    });
}

pub(crate) fn bind(
    mut commands: Commands,
    engine: NonSend<Engine>,
    doors: Res<crate::doorways3::Doorways3>,
    mut surfaces: Query<(Entity, &ActorId, &mut Surface, Option<&SolvedBy>)>,
    bodies: Query<&Body>,
    targets: Query<(&Transform, Option<&rp::RigidBody>)>,
) {
    if !engine.running || engine.paused {
        return;
    }
    for (owner, id, mut surface, solved) in &mut surfaces {
        if surface.invalid {
            continue;
        }
        let spec = &surface.spec;
        let target = engine.entities.get(&spec.target).copied();
        let present = target.and_then(|t| targets.get(t).ok());
        let dynamic = present.is_some_and(|(_, b)| b == Some(&rp::RigidBody::Dynamic));
        if let Some(existing) = solved.and_then(|s| s.0.first().copied()) {
            if bodies.get(existing).is_ok_and(|b| {
                b.target == target
                    && b.dynamic == dynamic
                    && b.revision == spec.revision()
                    && (target.is_none() || present.is_some_and(|(p, _)| p.scale == Vec3::ONE))
            }) {
                continue;
            }
            commands.entity(existing).try_despawn();
            invalidate(
                &id.0,
                &mut surface,
                "Cloth or pin owner changed: reset and rebind the surface",
            );
            continue;
        }
        if surface.generation.is_some() {
            invalidate(
                &id.0,
                &mut surface,
                "Cloth lost its physical surface: reset and rebind it",
            );
            continue;
        }
        if let Err(reason) = spec.validate() {
            invalidate(&id.0, &mut surface, &reason);
            continue;
        }
        if !spec.target.is_empty() && present.is_none_or(|(p, _)| p.scale != Vec3::ONE) {
            invalidate(
                &id.0,
                &mut surface,
                "Pin target missing or scaled: choose an unscaled actor in this scene",
            );
            continue;
        }
        let start = doors.continuous(surface.start.translation);
        let socket = engine.actor(&spec.target).map(crate::world::transform_for);
        let target_side =
            socket.and_then(|t| doors.continuous(t.translation).map(|(_, side)| side));
        let map = start
            .and_then(|(door, side)| (target_side == Some(side.other())).then(|| door.map(side)));
        let local = socket.map(|t| t.compute_affine().inverse());
        let mut anchors: Vec<_> = spec
            .pins
            .iter()
            .map(|&i| {
                let p = surface.start.transform_point(spec.rest(i).into());
                let p = map.map_or(p, |m| crate::doorways3::map_point(m, p));
                (i, local.map_or(p, |m| m.transform_point3(p)))
            })
            .collect();
        // Bevy Rapier attaches particles in ID order. Keep the author's brush order in the recipe.
        anchors.sort_unstable_by_key(|a| a.0);
        let faces = spec.triangles();
        let prescribed = if dynamic || anchors.is_empty() {
            Arc::default()
        } else {
            prescribed_features(&faces, &anchors)
        };
        let mut hooks =
            rp::ActiveHooks::FILTER_CONTACT_PAIRS | rp::ActiveHooks::FILTER_INTERSECTION_PAIR;
        if start.is_some() {
            hooks |= rp::ActiveHooks::MODIFY_SOLVER_CONTACTS;
        }
        let collider = || {
            (
                rp::ActiveEvents::COLLISION_EVENTS | rp::ActiveEvents::CONTACT_FORCE_EVENTS,
                hooks,
                rp::CollisionGroups::new(
                    rp::Group::from_bits_retain(1 << spec.layer),
                    rp::Group::from_bits_retain(spec.mask),
                ),
                PlannedCollider {
                    id: ColliderId::from(format!("{}#cloth", id.0).as_str()),
                    actor: id.0.clone(),
                    body: Some(id.0.clone()),
                    filter: spec.filter(),
                    trigger: false,
                    queryable: true,
                },
            )
        };
        let root = commands
            .spawn((
                SheetOf(owner),
                surface.start,
                build(spec, dynamic),
                collider(),
            ))
            .id();
        let portal = start.map(|(door, side)| {
            let binding = portal::Binding::new(&mut commands, &doors, root, &surface, side, door);
            commands.entity(binding.image).insert(collider());
            binding
        });
        let mut entity = commands.entity(root);
        entity.insert(Body {
            owner,
            target,
            target_side,
            accepted_target: socket.unwrap_or_default(),
            anchors,
            dynamic,
            portal,
            revision: spec.revision(),
            faces: faces.into(),
            prescribed,
        });
        if dynamic && let Some(body) = target {
            entity.insert(rp::SoftBodyAttachments(
                spec.pins
                    .iter()
                    .map(|&particle| rp::SoftBodyAttachment { particle, body })
                    .collect(),
            ));
        }
        surface.generation = Some(entity.id().to_bits());
    }
}

// Integrated players consume only complete ticks from the local authority.
pub(crate) fn receive(engine: &Engine, surfaces: &mut Query<&mut Surface>, frames: Frames) {
    for (actor, frame) in frames {
        let Some(&entity) = engine.entities.get(&actor) else {
            continue;
        };
        let Ok(mut surface) = surfaces.get_mut(entity) else {
            continue;
        };
        surface.apply(frame);
    }
}

#[derive(Debug, Clone, Copy, Default, Component)]
pub(crate) struct Measurement {
    pub first_contact: Option<f32>,
    pub normal_impulse: f32,
    pub peak_strain: f32,
    pub anchor_impulse: Vec3,
    pub surface_impulse: Vec3,
    pub pin_work: f32,
    pub gravity_work: f32,
    pub wind_work: f32,
    pub contact_work: f32,
    pub frame_work: f32,
    pub transport_work: f32,
    pub crossings: u32,
    pub segments: u32,
}

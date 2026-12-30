//! Rapier KCC casts near a finite portal, in the rider's chart.
pub(super) mod gravity;
mod moving;

use super::*;
use crate::doorways3::{Doorways3, as_pose, map_point, rotate, sweep};
use bevy_rapier3d::rapier::{
    control::CharacterCollision,
    dynamics::IntegrationParameters,
    geometry::{BroadPhaseBvh, ColliderBuilder, ColliderHandle, ColliderSet, SharedShape},
    parry::{bounding_volume::Aabb, query::contact},
    pipeline::QueryPipeline,
};
use blockloom_core::{
    physics::{
        controller,
        doorway::{PLANE_EPSILON, Side},
        doorway3::{DoorSample3, Doorway3, Frame3, Opening3},
    },
    tilemap::PortalMotion,
};

#[derive(Clone, Copy)]
pub(super) struct Transit<'a> {
    doors: &'a Doorways3,
    side: Side,
    lip: Opening3,
    map: Frame3,
    reach: f32,
    pub(super) motion: Option<(Doorway3, PortalMotion)>,
    dt: f32,
}

impl<'a> Transit<'a> {
    pub(super) fn near(
        world: &'a Access3,
        owner: Vec3,
        start: Vec3,
        delta: Vec3,
        spec: &CharacterControllerSpec,
    ) -> Option<Self> {
        let doors = world.doors.as_deref()?;
        let (door, side) = doors.continuous(owner)?;
        let lip = door.openings[side as usize];
        let motion = doors.motion();
        let dt = world
            .time
            .as_ref()
            .map_or(1. / 60., |t| t.timestep().as_secs_f32());
        let travel = motion.map_or(0., |(_, m)| {
            let point = Vec3::from_array(lip.centre.to_array());
            let radius = start.distance(point) + spec.height * 0.5 + delta.length();
            let angular = m.angular(side).length() + m.angular(side.other()).length();
            dt * (m.linear(side).length() + m.linear(side.other()).length() + radius * angular)
        });
        // Allow space for a stair, recovery and any slide in the requested distance.
        let reach =
            spec.height * 0.5 + spec.skin_width + spec.step_offset + delta.length() + travel + 0.1;
        let point = start.to_array().into();
        let up = Vec3::from(spec.up_unit(Mode::ThreeD));
        let extent = up.abs() * (spec.half_segment() + spec.step_offset)
            + Vec3::splat(spec.radius + spec.skin_width + delta.length() + travel + 0.002);
        (lip.depth(point) >= -reach && lip.overlaps(point, extent.to_array().into())).then_some(
            Self {
                doors,
                side,
                lip,
                map: door.map(side),
                reach,
                motion,
                dt,
            },
        )
    }

    fn sample(self, f: f32) -> Option<DoorSample3> {
        let (rest, m) = self.motion?;
        Some(rest.sample(Some(m), self.doors.elapsed + f64::from(f * self.dt)))
    }

    pub(super) fn at(self, f: f32) -> Self {
        let Some(s) = self.sample(f) else { return self };
        Self {
            lip: s.door.openings[self.side as usize],
            map: s.door.map(self.side),
            ..self
        }
    }

    /// Nearby rooms may lie inside the same broad-phase search box.
    fn owns(self, point: Vec3, remote: bool) -> bool {
        self.doors
            .continuous(point)
            .is_none_or(|(_, side)| (side != self.side) == remote)
    }

    pub(super) fn ready(
        self,
        actor: &str,
        start: Vec3,
        delta: Vec3,
        spec: &CharacterControllerSpec,
    ) -> bool {
        let mut remote = spec.clone();
        remote.up = rotate(self.map, Vec3::from(spec.up_unit(Mode::ThreeD))).to_array();
        let target = self.at(1.);
        let end = map_point(target.map, start + delta);
        streamed_collision_ready(
            actor,
            map_point(self.map, start),
            if self.motion.is_some() {
                end - map_point(self.map, start)
            } else {
                rotate(self.map, delta)
            },
            &remote,
        )
    }

    /// Validate actual slides before a rim can shorten the path. Contact
    /// fractions split only the translation still available at that hit.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn trace(
        self,
        pose: Pose,
        centre: Vec3,
        shape: &Capsule,
        gravity: Vec3,
        hits: &mut Vec<CharacterCollision>,
        times: &[f32],
        result: &mut StepOutcome,
    ) -> Result<bool, String> {
        let recovered = Vec3::from(result.recovered);
        let limit = |from, delta, interval| {
            self.limit(from, delta, centre, shape, pose.rotation, gravity, interval)
        };
        if limit(pose.translation - recovered, recovered, [0., 0.])? != recovered {
            return Err("Capsule recovery meets the portal rim: move clear of the edge".into());
        }
        let mut from = pose.translation;
        let mut time = 0.;
        let mut clipped = false;
        for i in 0..=hits.len() {
            let (to, until) = if let Some(hit) = hits.get(i) {
                let travel = hit.hit.time_of_impact;
                let distance = travel + hit.translation_remaining.length();
                let part = if distance > 0. { travel / distance } else { 0. };
                (
                    hit.character_pos.translation,
                    times.get(i).copied().unwrap_or(time + (1. - time) * part),
                )
            } else {
                (pose.translation + Vec3::from(result.effective), 1.)
            };
            let delta = to - from;
            let allowed = limit(from, delta, [time, until])?;
            let blocked = allowed != delta;
            let next = if blocked {
                time + (until - time) * (allowed.length() / delta.length())
            } else {
                until
            };
            let point = from + allowed;
            if next > time + 1e-5 && next < 1. - 1e-5 {
                result.waypoints.push((next, (point - centre).to_array()));
            }
            if blocked {
                result.effective = (point - pose.translation).to_array();
                hits.truncate(i);
                result.surface_velocities.truncate(i);
                clipped = true;
                break;
            }
            from = to;
            time = next;
        }
        if result.effective != [0.; 3] || !result.waypoints.is_empty() {
            let end = pose.translation - centre + Vec3::from(result.effective);
            result.waypoints.push((1., end.to_array()));
        }
        Ok(clipped)
    }

    /// Use the same pivot and child offset as the eventual Rapier transfer.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn limit(
        self,
        from: Vec3,
        delta: Vec3,
        centre: Vec3,
        capsule: &Capsule,
        tilt: Quat,
        gravity: Vec3,
        [start, end]: [f32; 2],
    ) -> Result<Vec3, String> {
        if delta == Vec3::ZERO && (self.motion.is_none() || end <= start) {
            return Ok(delta);
        }
        let at = self.at(start);
        let from = Pose::from_translation(from - centre);
        let to = Pose::from_translation(from.translation + delta);
        let local = Pose::from_parts(centre, tilt);
        let outcome = if let Some((_, motion)) = self.motion
            && end > start
        {
            sweep::crossing_moving(
                at.lip,
                motion,
                self.side,
                self.doors.elapsed + f64::from(start * self.dt),
                (end - start) * self.dt,
                from,
                to,
                capsule,
                local,
                Vec3::ZERO,
            )
        } else {
            sweep::crossing_local(at.lip, from, to, capsule, local)
        };
        match outcome {
            sweep::Outcome::Clear => Ok(delta),
            sweep::Outcome::Cross(f)
                if gravity.distance(rotate(self.at(start + (end - start) * f).map, gravity))
                    <= 1e-4 =>
            {
                Ok(delta)
            }
            sweep::Outcome::Cross(_) => Err(
                "Portal turns gravity: align the openings' up axes or set gravity to zero".into(),
            ),
            sweep::Outcome::Blocked(_) if delta == Vec3::ZERO => Err(
                "Moving portal rim meets this capsule: move the opening away or widen it".into(),
            ),
            sweep::Outcome::Blocked(f) => {
                let guard = 0.0001 / delta.length();
                Ok(delta * (f - guard).max(0.))
            }
            sweep::Outcome::Unknown => {
                Err("Unresolved capsule sweep: widen the portal or reduce the step".into())
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Source {
    handle: ColliderHandle,
    remote: bool,
    moving: bool,
}

pub(super) fn original(index: Option<&Unfolded>, handle: ColliderHandle) -> ColliderHandle {
    index.map_or(handle, |u| u.sources[&handle].handle)
}

/// Read-only shape references for one query. No bodies, contacts or solver state.
pub(super) struct Unfolded {
    lip: Opening3,
    broad: BroadPhaseBvh,
    shapes: ColliderSet,
    sources: HashMap<ColliderHandle, Source>,
}

impl Unfolded {
    pub(super) fn new(t: Transit<'_>, start: Vec3, real: &QueryPipeline) -> Self {
        let mut index = Self {
            lip: t.lip,
            broad: BroadPhaseBvh::new(),
            shapes: ColliderSet::new(),
            sources: HashMap::new(),
        };
        let params = IntegrationParameters::default();
        let reach = Vec3::splat(t.reach);
        let normal = Vec3::from_array(t.lip.normal.to_array());
        let mut seen = HashSet::new();
        for remote in [None, Some(t.map)] {
            let centre = remote.map_or(start, |map| map_point(map, start));
            let area = Aabb::from_half_extents(centre, reach);
            let shift = remote.map(|map| as_pose(map.inverse()));
            for (handle, raw) in real.intersect_aabb_conservative(area) {
                let body = raw.parent().and_then(|h| real.bodies.get(h));
                let owner = body.map_or(raw.translation(), |body| body.translation());
                if !t.owns(owner, remote.is_some()) {
                    continue;
                }
                let at = shift.map_or(*raw.position(), |pose| pose * *raw.position());
                let bounds = raw.shape().compute_aabb(&at);
                let centre = bounds.center().to_array().into();
                let half = bounds.half_extents();
                if t.motion.is_none()
                    && remote.is_some()
                    && !t.lip.overlaps(centre, half.to_array().into())
                {
                    continue;
                }
                let moving = body.is_some_and(|body| body.is_dynamic_or_kinematic());
                let sign = if remote.is_some() { -1. } else { 1. };
                // A moving deck may reach through the opening before its pivot.
                if t.motion.is_none()
                    && !moving
                    && t.lip.depth(centre) * sign > normal.abs().dot(half) + PLANE_EPSILON
                {
                    continue;
                }
                if !seen.insert(handle) {
                    continue;
                }
                let shape = ColliderBuilder::new(raw.shared_shape().clone())
                    .density(0.)
                    .position(at)
                    .build();
                let key = index.shapes.insert(shape);
                index.broad.set_aabb(&params, key, bounds);
                index.sources.insert(
                    key,
                    Source {
                        handle,
                        remote: remote.is_some(),
                        moving,
                    },
                );
            }
        }
        index
    }

    /// A projected box bound can include an off-aperture collision.
    pub(super) fn visible(&self, handle: ColliderHandle, point: Vec3, pivot: Vec3) -> bool {
        self.visible_at(self.lip, handle, point, pivot)
    }

    fn visible_at(&self, lip: Opening3, handle: ColliderHandle, point: Vec3, pivot: Vec3) -> bool {
        let source = self.sources[&handle];
        let point = point.to_array().into();
        if lip.overlaps(point, default()) {
            source.moving || lip.keep_anchor(source.remote, point)
        } else {
            let pivot = pivot.to_array().into();
            let beyond = lip.depth(pivot) > PLANE_EPSILON && lip.overlaps(pivot, default());
            source.remote == beyond
        }
    }

    pub(super) fn view<'a>(&'a self, real: QueryPipeline<'a>) -> QueryPipeline<'a> {
        self.broad.as_query_pipeline(
            real.dispatcher,
            real.bodies,
            &self.shapes,
            Default::default(),
        )
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Anchor {
    pub(crate) local: Vec3,
    pub(crate) side: Side,
    entity: Entity,
    handle: ColliderHandle,
    child: Option<Pose>,
    shape: SharedShape,
    revision: u64,
}

/// Accepted foot and its initial tangent on a prescribed or solver-owned body.
pub(crate) struct SupportStart {
    pub(crate) point: Vec3,
    pub(crate) velocity: Vec3,
    pub(crate) dynamic: bool,
    pub(crate) prescribed: Option<Pose>,
}

pub(crate) struct Foot {
    pub(crate) actor: String,
    pub(crate) normal: Vec3,
    pub(crate) up: Vec3,
    pub(crate) velocity: Vec3,
    pub(crate) anchor: Anchor,
}

impl ControllerAccess<'_, '_> {
    pub(crate) fn doors(&self) -> Option<&Doorways3> {
        self.three.doors.as_deref()
    }

    pub(crate) fn exterior_up(&self, at: Vec3) -> Option<Vec3> {
        let config = self.three.config.single().ok()?;
        gravity::up(self.doors()?, at, config.gravity)
    }

    pub(crate) fn valid_anchor(&self, anchor: &Anchor) -> bool {
        let Ok(context) = self.three.context.single() else {
            return false;
        };
        self.doors()
            .is_some_and(|doors| doors.revision() == anchor.revision && doors.stopped.is_none())
            && self
                .three
                .solids
                .get(anchor.entity)
                .is_ok_and(|shape| std::sync::Arc::ptr_eq(&shape.raw.0, &anchor.shape.0))
            && context.colliders.collider_entity(anchor.handle) == Some(anchor.entity)
            && context
                .colliders
                .colliders
                .get(anchor.handle)
                .is_some_and(|shape| {
                    controller_solid(shape, context.rigidbody_set)
                        && shape.position_wrt_parent().copied() == anchor.child
                        && std::sync::Arc::ptr_eq(&shape.shared_shape().0, &anchor.shape.0)
                })
    }

    pub(crate) fn support_start(&self, anchor: &Anchor) -> Option<SupportStart> {
        let context = self.three.context.single().ok()?;
        let Some(parent) = context.colliders.colliders.get(anchor.handle)?.parent() else {
            return Some(SupportStart {
                point: anchor.local,
                velocity: Vec3::ZERO,
                dynamic: false,
                prescribed: None,
            });
        };
        let body = context.rigidbody_set.bodies.get(parent)?;
        let point = *body.position() * anchor.local;
        let prescribed = body.is_kinematic().then(|| *body.position());
        Some(SupportStart {
            point,
            velocity: body.velocity_at_point(point),
            dynamic: body.is_dynamic(),
            prescribed,
        })
    }

    /// The final contact witness, including the far half of a straddling capsule.
    pub(crate) fn portal_foot(
        &self,
        actor: &str,
        at: &Transform,
        previous: Option<&str>,
    ) -> Option<Foot> {
        let world = &self.three;
        let doors = self.doors()?;
        let (_, side) = doors.continuous(at.translation)?;
        let spec = controller::spec_of(actor)?;
        if !spec.enabled || !spec.detect_collisions {
            return None;
        }
        let context = world.context.single().ok()?;
        let axis = Vec3::from(spec.up_unit(Mode::ThreeD));
        let up = self.exterior_up(at.translation).unwrap_or(axis);
        let tilt = Quat::from_rotation_arc(Vec3::Y, axis);
        let shape = Capsule::new_y(spec.half_segment(), spec.radius);
        let end = at.translation
            + Vec3::from(controller::pending_of(actor)?)
            + at.rotation * Vec3::from(spec.center);
        let transit =
            Transit::near(world, at.translation, end, Vec3::ZERO, &spec).map(|t| t.at(1.));
        let pose = Pose::from_parts(end, tilt);
        let tolerance = spec.skin_width + 0.002;
        let area = Vec3::splat(0.5 * spec.height + tolerance);
        let mut filter = sweep_filter(actor);
        if let Some(held) = &world.held {
            filter.exclude_actors.extend(held.items(actor).cloned());
        }
        let admits = |entity, raw: &bevy_rapier3d::rapier::geometry::Collider| {
            controller_solid(raw, context.rigidbody_set)
                && !world.lookups.proxies.contains(entity)
                && world
                    .solids
                    .get(entity)
                    .is_ok_and(|shape| std::sync::Arc::ptr_eq(&shape.raw.0, &raw.shared_shape().0))
                && world.lookups.admits(
                    &world.lookups.ident(entity, false, raw.parent().is_some()),
                    true,
                    &filter,
                )
        };
        context.with_query_pipeline(rp::QueryFilter::default().predicate(&admits), |pipeline| {
            let real = pipeline.query_pipeline;
            let mut best = None;
            let mut nearest = f32::INFINITY;
            for remote in std::iter::once(None).chain(transit.map(|t| Some(t.map))) {
                let centre = remote.map_or(end, |map| map_point(map, end));
                let bounds = Aabb::from_half_extents(centre, area);
                for (handle, raw) in real.intersect_aabb_conservative(bounds) {
                    let body = raw.parent().and_then(|h| real.bodies.get(h));
                    let owner = body.map_or(raw.translation(), |body| body.translation());
                    if transit.is_some_and(|t| !t.owns(owner, remote.is_some())) {
                        continue;
                    }
                    // A prescribed lift can have a new target before backend synchronization.
                    let target = raw.parent().and_then(|h| {
                        if !real.bodies.get(h)?.is_kinematic() {
                            return None;
                        }
                        let owner = context.rigidbody_set.rigid_body_entity(h)?;
                        let transform = world.poses.get(owner).ok()?;
                        Some(Pose::from_parts(transform.translation, transform.rotation))
                    });
                    let child = raw.position_wrt_parent().copied();
                    let mut floor = target
                        .zip(child)
                        .map_or(*raw.position(), |(body, local)| body * local);
                    if let Some(map) = remote {
                        floor = as_pose(map.inverse()) * floor;
                    }
                    let Ok(Some(hit)) = contact(&floor, raw.shape(), &pose, &shape, tolerance)
                    else {
                        continue;
                    };
                    if !hit.dist.is_finite()
                        || hit.dist > tolerance
                        || hit.normal1.dot(up) < spec.slope_limit.to_radians().cos()
                    {
                        continue;
                    }
                    if let Some(t) = transit {
                        let point = hit.point1.to_array().into();
                        if body.is_some_and(|b| b.is_dynamic_or_kinematic()) {
                            if remote.is_some() && !t.lip.overlaps(point, default()) {
                                continue;
                            }
                        } else if !t.lip.keep_anchor(remote.is_some(), point) {
                            continue;
                        }
                    }
                    let Some(entity) = context.colliders.collider_entity(handle) else {
                        continue;
                    };
                    let ident = world.lookups.ident(entity, false, raw.parent().is_some());
                    // On a coplanar joint keep the existing floor until its witness expires.
                    let score = hit.dist
                        - if previous == Some(&ident.actor) {
                            0.0001
                        } else {
                            0.
                        };
                    if score >= nearest {
                        continue;
                    }
                    nearest = score;
                    let point = remote.map_or(hit.point1, |map| map_point(map, hit.point1));
                    let velocity = body.map_or(Vec3::ZERO, |body| {
                        if let Some(target) = target
                            && (target != *body.position()
                                || transit.is_some_and(|t| t.motion.is_some()))
                        {
                            let dt = world
                                .time
                                .as_ref()
                                .map_or(1. / 60., |t| t.timestep().as_secs_f32());
                            let (spin, angle) = crate::motor::turn_twist(
                                target.rotation * body.rotation().inverse(),
                                dt,
                            );
                            if angle >= std::f32::consts::PI - 1e-4
                                || target.translation.distance(body.translation()) > 5.
                            {
                                return Vec3::ZERO;
                            }
                            crate::motor::support_velocity(
                                body.translation(),
                                target.translation,
                                point,
                                spin,
                                dt,
                            )
                        } else {
                            body.velocity_at_point(point)
                        }
                    });
                    let origin = target
                        .or_else(|| body.map(|b| *b.position()))
                        .unwrap_or_default();
                    best = Some(Foot {
                        actor: ident.actor,
                        normal: hit.normal1,
                        up,
                        velocity: remote.map_or(velocity, |map| {
                            let drift =
                                transit.and_then(|t| t.sample(1.)).map_or(Vec3::ZERO, |s| {
                                    Vec3::from_array(
                                        s.drift(side.other())
                                            .at(hit.point1.to_array().into())
                                            .to_array(),
                                    )
                                });
                            rotate(map.inverse(), velocity) + drift
                        }),
                        anchor: Anchor {
                            local: origin.inverse_transform_point(point),
                            side: if remote.is_some() { side.other() } else { side },
                            entity,
                            handle,
                            child,
                            shape: raw.shared_shape().clone(),
                            revision: doors.revision(),
                        },
                    });
                }
            }
            best
        })
    }
}

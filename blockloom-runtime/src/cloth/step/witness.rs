//! Gameplay reads a material point on an accepted interval, including its point velocity.
use super::*;
use bevy::platform::collections::HashMap;
use bevy_rapier3d::rapier::{
    dynamics::{SoftBody, SoftMeshFrame},
    geometry::ContactPair,
};
use blockloom_core::physics::{ContactPayload, ContactPoint, doorway3::Frame3};

#[derive(Default)]
pub(crate) struct Witnesses(HashMap<(Entity, Entity), ContactPayload>);

impl Witnesses {
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    pub(crate) fn get(&self, a: Entity, b: Entity) -> Option<ContactPayload> {
        if self.0.is_empty() {
            return None;
        }
        if let Some(event) = self.0.get(&(a, b)) {
            return Some(event.clone());
        }
        let mut event = self.0.get(&(b, a))?.clone();
        event.reverse();
        Some(event)
    }
}

struct Material<'a> {
    body: &'a SoftBody,
    solved: &'a SoftBody,
    collider: ColliderHandle,
    margin: f32,
    frame: Option<SoftMeshFrame>,
    home: Option<Frame3>,
}

#[derive(Clone, Copy)]
struct Point {
    at: Vec3,
    velocity: Vec3,
}

impl Material<'_> {
    fn point(&self, ids: &[u32], weights: &[f32]) -> Point {
        let (mut at, mut velocity) = (Vec3::ZERO, Vec3::ZERO);
        for (&id, &weight) in ids.iter().zip(weights) {
            if weight == 0. {
                continue;
            }
            let p = &self.body.particles()[id as usize];
            at += weight * p.position();
            velocity += weight
                * if p.is_pinned() {
                    self.solved.particle_velocity(id as usize)
                } else {
                    p.velocity()
                };
        }
        if let Some(f) = self.frame {
            at = f.pose * at;
            velocity = f.pose.rotation * velocity + f.motion.velocity_at(at);
        }
        Point { at, velocity }
    }

    fn edge(&self, id: u32, weights: [f32; 2]) -> Point {
        let ids = self.body.mesh_of(self.collider).unwrap().edge_vertices(id);
        self.point(&ids, &weights)
    }

    fn face(&self, id: u32, weights: [f32; 3]) -> Point {
        let ids = self
            .body
            .mesh_of(self.collider)
            .unwrap()
            .element(id as usize);
        self.point(ids, &weights)
    }
}

fn between(a: &Material, b: &Material, pair: &ContactPair) -> Option<ContactPayload> {
    let soft = pair.soft()?;
    let mut strongest: Option<(f32, Vec3, f32, Point, Point)> = None;
    let mut offer = |impulse: f32, normal: Vec3, gap: f32, x: Point, y: Point| {
        if strongest
            .as_ref()
            .is_none_or(|&(prior, ..)| impulse > prior)
        {
            strongest = Some((impulse, normal, gap, x, y));
        }
    };
    for pass in &soft.vertex_passes {
        for hit in &pass.hits {
            for c in pass.candidates_of(hit).iter().filter(|c| c.enabled) {
                if pass.surface == a.collider {
                    offer(
                        c.impulse,
                        -c.dir,
                        c.dist,
                        a.face(c.element, c.weights),
                        b.point(&[hit.vertex], &[1.]),
                    );
                } else {
                    offer(
                        c.impulse,
                        c.dir,
                        c.dist,
                        a.point(&[hit.vertex], &[1.]),
                        b.face(c.element, c.weights),
                    );
                }
            }
        }
    }
    if let Some(pass) = &soft.edges {
        for c in pass.candidates.iter().filter(|c| c.enabled) {
            if pass.own == a.collider {
                offer(
                    c.impulse,
                    -c.dir,
                    c.dist,
                    a.edge(c.edge, c.bcoords),
                    b.edge(c.other_edge, c.other_bcoords),
                );
            } else {
                offer(
                    c.impulse,
                    c.dir,
                    c.dist,
                    a.edge(c.other_edge, c.other_bcoords),
                    b.edge(c.edge, c.bcoords),
                );
            }
        }
    }
    let (_, normal, gap, x, y) = strongest?;
    let point = x.at + (a.margin + 0.5 * gap) * normal;
    Some(payload(normal, gap, point, y.velocity - x.velocity))
}

fn payload(normal: Vec3, separation: f32, at: Vec3, v: Vec3) -> ContactPayload {
    ContactPayload {
        normal: normal.to_array(),
        points: vec![ContactPoint {
            point: at.to_array(),
            separation,
        }],
        relative_velocity: v.to_array(),
        ..default()
    }
}

impl Tick {
    pub(super) fn capture(
        &mut self,
        time: f64,
        start: &Bodies,
        end: &Bodies,
        shapes: &Shapes,
        simulation: &rp::RapierContextSimulation,
    ) {
        let material = |h: ColliderHandle| {
            let sheet = self
                .sheets
                .iter()
                .find(|s| s.collider == h || s.route.is_some_and(|r| r.image == h))?;
            let map = sheet.route.filter(|r| r.image == h);
            Some(Material {
                body: &start.soft_bodies[sheet.handle],
                solved: &end.soft_bodies[sheet.handle],
                collider: h,
                margin: sheet.margin,
                frame: map.map(|r| r.frame(time)),
                home: map.map(|r| {
                    let b = r.binding;
                    b.rest.sample(b.motion, time).door.map(b.side.other())
                }),
            })
        };
        for sheet in &self.sheets {
            for mesh in end.soft_bodies[sheet.handle].meshes() {
                for pair in simulation.narrow_phase.contact_pairs_with(mesh.collider()) {
                    if !pair.has_any_active_contact() {
                        continue;
                    }
                    let left = mesh.collider();
                    let right = if left == pair.collider1 {
                        pair.collider2
                    } else {
                        if pair.soft().is_some() {
                            continue;
                        }
                        pair.collider1
                    };
                    let (Some(x), Some(y)) =
                        (shapes.collider_entity(left), shapes.collider_entity(right))
                    else {
                        continue;
                    };
                    if self.witnesses.0.contains_key(&(x, y)) {
                        continue;
                    }
                    let Some(a) = material(left) else {
                        continue;
                    };
                    let mut event = if let Some(b) = material(right) {
                        let Some(mut hit) = between(&a, &b, pair) else {
                            continue;
                        };
                        hit.other_frame_3d = b.home.map(Box::new);
                        hit
                    } else {
                        let Some(row) = pair
                            .soft_contact_impulses()
                            .iter()
                            .max_by(|a, b| a.normal_impulse.total_cmp(&b.normal_impulse))
                        else {
                            continue;
                        };
                        let n = -row.normal;
                        let p = row.point + n * (a.margin + 0.5 * row.separation);
                        let v = shapes.colliders[right].parent().map_or(Vec3::ZERO, |h| {
                            let body = &start.bodies[h];
                            if body.is_kinematic() {
                                end.bodies[h].linvel()
                                    + end.bodies[h].angvel().cross(p - body.center_of_mass())
                            } else {
                                body.velocity_at_point(p)
                            }
                        });
                        let point = a.point(&row.particles, &row.weights);
                        payload(n, row.separation, p, v - point.velocity)
                    };
                    if let Some(home) = a.home {
                        event.reverse();
                        event.other_frame_3d = Some(Box::new(home));
                        event.reverse();
                    }
                    self.witnesses.0.insert((x, y), event);
                }
            }
        }
    }
}

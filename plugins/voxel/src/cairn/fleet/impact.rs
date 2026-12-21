//! Use the incoming velocity at the contact, including the motion of a turning bow.
//! Collect during CCD and change topology only after the whole step has finished.
use super::*;
use rapier3d::{
    geometry::NEW_CONTACT_BIT,
    prelude::{
        ColliderSet, CollisionEvent, ContactPair, EventHandler, PhysicsWorld, RigidBodyHandle,
        RigidBodySet, SoftBodySet, SoftBodyTearEvent,
    },
};
use std::sync::Mutex;

type Cell = [i32; 3];

#[derive(Default, Clone, Copy)]
struct Incoming {
    linear: V,
    angular: V,
    rotation: Q,
}

impl Incoming {
    fn at(self, anchor: V) -> V {
        self.linear + self.angular.cross(self.rotation * anchor)
    }
}

#[derive(Clone, Copy)]
struct Hit {
    local: V,
    terrain: Option<V>,
    strength: f32,
}

#[derive(Default)]
pub(super) struct Impacts {
    incoming: Vec<Incoming>,
    hits: Mutex<BTreeMap<u64, Hit>>,
}

impl Impacts {
    pub(super) fn step(&mut self, sim: &mut PhysicsWorld) {
        for (h, b) in sim.bodies.iter() {
            let index = h.into_raw_parts().0 as usize;
            if index >= self.incoming.len() {
                self.incoming.resize(index + 1, Incoming::default());
            }
            self.incoming[index] = Incoming {
                linear: b.linvel(),
                angular: b.angvel(),
                rotation: *b.rotation(),
            };
        }
        sim.step_with_events(&(), self);
    }

    fn motion(&self, h: Option<RigidBodyHandle>) -> Incoming {
        h.map(|h| self.incoming[h.into_raw_parts().0 as usize])
            .unwrap_or_default()
    }
}

impl EventHandler for Impacts {
    fn handle_collision_event(
        &self,
        _: &RigidBodySet,
        _: &ColliderSet,
        _: CollisionEvent,
        _: Option<&ContactPair>,
    ) {
    }
    fn handle_soft_body_tear_event(&self, _: &SoftBodySet, _: &SoftBodyTearEvent) {}

    fn handle_contact_force_event(
        &self,
        _: f32,
        bodies: &RigidBodySet,
        _: &ColliderSet,
        pair: &ContactPair,
        _: f32,
    ) {
        for m in pair.solver_manifolds() {
            let d = &m.data;
            let a = self.motion(d.rigid_body1);
            let b = self.motion(d.rigid_body2);
            for c in &d.solver_contacts {
                let speed = (a.at(c.anchor1) - b.at(c.anchor2)).dot(d.normal);
                if speed < 10. {
                    continue;
                }
                let point = &m.points[(c.contact_id[0] & !NEW_CONTACT_BIT) as usize];
                let impulse = point.data.impulse;
                if impulse < 0.5 {
                    continue;
                }
                // Limit damage from light projectiles and from mass alone at low speed.
                let strength = (speed * impulse * 2.).sqrt().min(speed);
                if strength < 10. {
                    continue;
                }
                let mut hits = self.hits.lock().unwrap();
                for (body, anchor, n, other, opposite) in [
                    (d.rigid_body1, c.anchor1, d.normal, d.rigid_body2, c.anchor2),
                    (
                        d.rigid_body2,
                        c.anchor2,
                        -d.normal,
                        d.rigid_body1,
                        c.anchor1,
                    ),
                ] {
                    let Some(h) = body else { continue };
                    let rb = &bodies[h];
                    let id = rb.user_data as u64;
                    if hits.get(&id).is_some_and(|old| old.strength >= strength) {
                        continue;
                    }
                    // Solver anchors are relative to the local centre of mass.
                    let local = V::from(PIVOT) + rb.local_center_of_mass() + anchor
                        - rb.rotation().inverse() * n * 0.2;
                    hits.insert(
                        id,
                        Hit {
                            local,
                            terrain: other.is_none().then_some(opposite + n * 0.2),
                            strength,
                        },
                    );
                }
            }
        }
    }
}

// Minimum normal impact speed, in blocks per second.
fn resistance(id: u16) -> f32 {
    match id {
        6 | 7 | 10 | 14 | 16 | 17 | 23..=25 | 27 => 10.,
        11 | 13 | 26 => 28.,
        1 | 8 | 18 | 21 | 22 => 19.,
        _ => 14.,
    }
}

fn center(p: Cell) -> V {
    V::from(p.map(|v| v as f32 + 0.5))
}

// A solver point can lie exactly on a corner shared by up to eight voxels.
fn nearest(point: V, occupied: impl Fn(Cell) -> bool) -> Option<Cell> {
    let base = point.floor().as_ivec3().to_array();
    if occupied(base) {
        return Some(base);
    }
    (-1..=1)
        .flat_map(|x| {
            (-1..=1)
                .flat_map(move |y| (-1..=1).map(move |z| [base[0] + x, base[1] + y, base[2] + z]))
        })
        .filter(|&p| (point - center(p)).abs().max_element() <= 0.72 && occupied(p))
        .min_by(|&a, &b| {
            point
                .distance_squared(center(a))
                .total_cmp(&point.distance_squared(center(b)))
        })
}

impl Hit {
    fn fracture(self, s: &Ship, named: bool) -> Vec<Cell> {
        let Some(start) = nearest(self.local, |p| s.block_at(p) != 0) else {
            return vec![];
        };
        let mut budget = self.strength.powi(2).min(4800.);
        let mut broken = vec![];
        let mut front = vec![start];
        while !front.is_empty() && broken.len() < 24 {
            let index = (0..front.len())
                .min_by(|&a, &b| {
                    let distance = |i: usize| center(front[i]).distance_squared(self.local);
                    distance(a).total_cmp(&distance(b))
                })
                .unwrap();
            let p = front.swap_remove(index);
            if named && p == [7, 6, 22] {
                continue;
            }
            let cost = resistance(s.block_at(p)).powi(2);
            if cost > budget {
                continue;
            }
            budget -= cost;
            broken.push(p);
            for q in pieces::neighbours(p) {
                if s.block_at(q) != 0 && !broken.contains(&q) && !front.contains(&q) {
                    front.push(q);
                }
            }
        }
        broken
    }
}

impl Fleet {
    pub(super) fn apply_impacts(&mut self, w: &mut World, player: [f32; 3]) {
        let hits = std::mem::take(self.solver.impacts.hits.get_mut().unwrap());
        for (id, hit) in hits {
            let Some(i) = self.ships.iter().position(|s| s.id == id) else {
                continue;
            };
            let s = &self.ships[i];
            let near = V::from(s.pose.world(hit.local.to_array()))
                .distance_squared(V::from(player))
                < 48. * 48.;
            let cells = hit.fracture(s, i < NAMES.len());
            let mut lost = 0;
            if !cells.is_empty() && self.break_cells(w, i, &cells).is_ok() {
                lost = cells.len();
            }
            // Only break a direct hit on a player build. Terrain and landmarks stay anchored.
            if let Some(point) = hit.terrain
                && let Some(p) = nearest(point, |p| contact::solid(w.grid.get(world_cell(w, p))))
            {
                let cell = world_cell(w, p);
                if let Some(block) = w.grid.edited_block(cell)
                    && self.landmarks.get(&cell) != Some(&block)
                    && !w.entities.contains_key(&cell)
                    && hit.strength >= resistance(block) * 1.5
                    && self.dig(w, cell) == Ok(true)
                {
                    lost += 1;
                }
            }
            if near {
                self.broken += lost;
            }
        }
    }
}

fn world_cell(w: &World, p: Cell) -> Cell {
    [0, 1, 2].map(|k| p[k] + w.shift[k] - w.origin[k] as i32)
}

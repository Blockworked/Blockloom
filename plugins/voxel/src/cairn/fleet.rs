//! Three packet ships on separate circuits. Pose and deck collision share
//! the same rigid transform, even while the player walks across a deck.
use super::{Error, World, motion};
use crate::{
    Grid, Value,
    assembly::{Assembly, Authority},
    worldgen::{seed32, sky},
};
use std::collections::BTreeMap;

mod build;
mod contact;
mod flight;
mod impact;
mod pieces;
use rapier3d::math::{Rotation as Q, Vector as V};
mod rider;
mod shared;
pub(super) use build::Target;
pub(super) use shared::Shapes;
pub(super) fn solid(id: u16) -> bool {
    contact::solid(id)
}

fn offset(a: &Assembly) -> [i32; 3] {
    [0, 1, 2].map(|k| (a.pivot[k] - PIVOT[k]).round() as i32)
}

const NAMES: [&str; 3] = ["Kestrel", "Dawn courier", "North star"];
const PIVOT: [f32; 3] = [7.5, 5., 15.5];

fn vessel(trim: u16) -> Grid {
    let mut g = Grid::new([15, 26, 31]);
    for z in -15i32..=15 {
        let b = z.abs();
        for x in -7i32..=7 {
            let a = x.abs();
            let mut put = |y, id| {
                g.set([x + 7, y, z + 15], id);
            };
            // Planked hull, raised prow and brass gunwales.
            let width = 4 - (b - 7).max(0) * 2 / 3;
            if a <= width && b <= 13 {
                let keel = (a + (b - 7).max(0) / 2).min(4);
                for y in keel..=4 {
                    put(
                        y,
                        if y == 4 {
                            9
                        } else if y == 2 {
                            26
                        } else {
                            20
                        },
                    );
                }
                if a == width && (b > 1 || x > 0) {
                    put(5, 11);
                    if b >= 10 {
                        put(6, trim);
                    }
                }
            }
            if a == 4 && b == 6 {
                for y in 5..=15 {
                    put(y, if y == 7 || y == 11 { 11 } else { 5 });
                }
            }
            if (4..=9).contains(&z) && a <= 2 {
                put(5, 20);
                if z >= 6 {
                    put(6, if a == 2 || z == 9 { 26 } else { 9 });
                }
            }
            if z == 11 && a == 2 {
                put(6, 7);
            }
            if a == 0 && z == -11 {
                put(6, 11);
                put(7, 7);
            }
            if z == -12 && a <= 1 {
                for y in 5..=16 {
                    put(y, if y % 4 == 0 { 11 } else { 20 });
                }
            }
            if z <= -10 && a == 0 && (13..=15).contains(&b) {
                for y in 13..=16 {
                    put(y, trim);
                }
            }
            // A hollow, ribbed envelope. Leave both viewing galleries open.
            for y in 10i32..=24 {
                let r = 4 * (x * x + (y - 17).pow(2)) + z * z;
                if (132..=196).contains(&r) {
                    let id = if matches!(b, 5 | 11) {
                        11
                    } else if (y - 17).abs() <= 1 || b > 11 || b % 6 < 3 {
                        trim
                    } else {
                        10
                    };
                    put(y, id);
                }
            }
        }
    }
    g
}

#[derive(Clone, Copy)]
struct Pose {
    position: [f32; 3],
    q: Q,
}
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(super) struct Mooring {
    position: [f64; 3],
    yaw: f32,
    #[serde(default)]
    rotation: Option<[f32; 4]>,
}
impl Mooring {
    fn pose(self, shift: [i32; 3]) -> Pose {
        Pose {
            position: [0, 1, 2].map(|k| (self.position[k] - shift[k] as f64) as f32),
            q: self
                .rotation
                .map(Q::from_array)
                .filter(|q| q.is_finite() && q.length_squared() > 0.01)
                .map(Q::normalize)
                .unwrap_or_else(|| Q::from_rotation_y(self.yaw)),
        }
    }
}
fn orbit(slot: &super::Slot, index: usize, shift: [i32; 3]) -> Pose {
    let [x, y, z] = sky::hub(seed32(slot.seed));
    let seconds = slot.orbit_seconds - slot.orbit_delay[index];

    let a = (seconds * std::f64::consts::TAU / [150., 190., 215.][index]
        + [1.02, 3.49, 5.26][index]) as f32;
    let (s, c) = a.sin_cos();
    let r = [163., 176., 158.][index];
    Pose {
        position: [
            (x - shift[0]) as f32 + r * c,
            y as f32 + [4., 50., -36.][index] + 3. * (a * 2.).sin(),
            (z - shift[2]) as f32 + r * s,
        ],
        q: Q::from_rotation_y(-a),
    }
}
fn location(slot: &super::Slot, index: usize) -> Pose {
    slot.moorings[index].map_or_else(|| orbit(slot, index, slot.shift), |m| m.pose(slot.shift))
}
impl Pose {
    fn mooring(self, shift: [i32; 3]) -> Mooring {
        Mooring {
            position: [0, 1, 2].map(|k| self.position[k] as f64 + shift[k] as f64),
            yaw: self.yaw(),
            rotation: Some(self.q.to_array()),
        }
    }
    fn yaw(self) -> f32 {
        let z = self.q * V::Z;
        z.x.atan2(z.z)
    }
    fn world(self, p: [f32; 3]) -> [f32; 3] {
        (self.q * (V::from(p) - V::from(PIVOT)) + V::from(self.position)).to_array()
    }
    fn local(self, p: [f32; 3]) -> [f32; 3] {
        (self.q.inverse() * (V::from(p) - V::from(self.position)) + V::from(PIVOT)).to_array()
    }
}
struct Ship {
    id: u64,
    grid: Grid,
    offset: [i32; 3],
    drive: flight::Drive,
    lift: bool,
    blocks: Vec<[f32; 3]>,
    radius: f32,
    low: f32,
    high: f32,
    previous: Pose,
    pose: Pose,
}
#[derive(Default)]
pub(super) struct Fleet {
    ships: Vec<Ship>,
    solver: flight::Solver,
    landmarks: BTreeMap<[i32; 3], u16>,
    shift: [i32; 3],
    pub pilot: Option<usize>,
    remote: [Option<(usize, [f32; 3], bool)>; 3],
    pub broken: usize,
    pub effects: Vec<Value>,
}

impl Fleet {
    pub fn load(
        &mut self,
        w: &mut World,
        mut saved: BTreeMap<u64, Assembly>,
        slot: &super::Slot,
    ) -> Result<(), Error> {
        let restoring = !saved.is_empty();
        let mut ships = Vec::new();
        for (i, label) in NAMES.into_iter().enumerate() {
            let mut pose = location(slot, i);
            let id = if let Some(a) = saved.values().find(|a| a.label == label) {
                a.id
            } else {
                let id = saved.keys().next_back().copied().unwrap_or(0) + 1;
                let grid = vessel([12, 13, 23][i]);
                saved.insert(
                    id,
                    Assembly {
                        id,
                        label: label.into(),
                        grid: grid.snapshot(),
                        position: pose.position,
                        rotation: pose.q.to_array(),
                        velocity: [0.; 3],
                        angular_velocity: [0.; 3],
                        pivot: PIVOT,
                        entities: vec![],
                        ticks: vec![],
                        authority: Authority::Kinematic,
                        incarnation: 1,
                        shape_revision: 1,
                        sockets: vec![],
                        seats: vec![],
                        moved: false,
                        solver_tick: 0,
                    },
                );
                id
            };
            let a = saved.get_mut(&id).unwrap();
            if slot.moorings[i].is_none() {
                pose = Pose {
                    position: a.position,
                    q: Q::from_array(a.rotation),
                };
            }
            a.position = pose.position;
            a.rotation = pose.q.to_array();
            ships.push(Ship::restore(w, a)?);
        }
        for a in saved.values().filter(|a| a.label == pieces::LABEL) {
            ships.push(Ship::restore(w, a)?);
        }
        pieces::split_legacy(w, &mut ships, &mut saved)?;
        self.shift = slot.shift;
        self.solver = Default::default();
        self.effects.extend(w.replace_assemblies(saved)?);
        self.remote = [None; 3];
        self.pilot = None;
        self.ships = ships;
        self.broken = 0;
        self.landmarks = pieces::landmarks(w);
        if restoring {
            self.settle_saved(w);
        }
        Ok(())
    }
    pub fn broadcast(&self) -> super::room::Ships {
        self.ships
            .iter()
            .map(|s| {
                let p = s.pose;
                let [x, y, z] = p.mooring(self.shift).position;
                let [a, b, c, d] = p.q.to_array().map(f64::from);
                (s.id, [x, y, z, a, b, c, d])
            })
            .collect()
    }
    pub fn follow(
        &mut self,
        w: &mut World,
        slot: &mut super::Slot,
        targets: &super::room::Ships,
        dt: f32,
    ) {
        for (i, s) in self.ships.iter_mut().enumerate() {
            let Some((_, t)) = targets.iter().find(|(id, _)| *id == s.id) else {
                continue;
            };
            let at = V::from([0, 1, 2].map(|k| (t[k] - slot.shift[k] as f64) as f32));
            let q = Q::from_array([3, 4, 5, 6].map(|k| t[k] as f32)).normalize();
            let old = V::from(s.pose.position);
            s.previous = s.pose;
            if old.distance_squared(at) > 400. {
                s.pose = Pose {
                    position: at.to_array(),
                    q,
                };
                s.previous = s.pose;
            } else {
                let a = 1. - (-dt * 16.).exp();
                s.pose = Pose {
                    position: old.lerp(at, a).to_array(),
                    q: s.pose.q.slerp(q, a),
                };
            }
            if i < 3 {
                slot.moorings[i] = Some(s.pose.mooring(slot.shift));
            }
            s.sync(w);
        }
    }
    pub fn clear(&mut self, w: &mut World) -> Result<(), Error> {
        self.effects.extend(w.replace_assemblies(BTreeMap::new())?);
        self.pilot = None;
        self.ships.clear();
        self.landmarks.clear();
        self.solver = Default::default();
        Ok(())
    }
    pub fn aboard(&self, pos: [f32; 3]) -> Option<usize> {
        self.ships.iter().take(NAMES.len()).position(|s| {
            let [x, y, z] = s.previous.local(pos);
            (1.0..14.).contains(&x)
                && (5.0..9.).contains(&y)
                && (1.0..30.).contains(&z)
                && (0..y.floor() as i32)
                    .any(|h| s.block_at([x.floor() as i32, h, z.floor() as i32]) != 0)
        })
    }
    pub fn framing(&self) -> Option<super::view::ShipView> {
        let s = &self.ships[self.pilot?];
        // The chase target sits between deck and balloon. Enclose additions below the keel too.
        let center = [PIVOT[0], PIVOT[1] + 7.5, PIVOT[2]];
        Some(super::view::ShipView {
            previous: s.previous.world(center).into(),
            current: s.pose.world(center).into(),
            previous_yaw: s.previous.yaw() + std::f32::consts::PI,
            radius: s.radius + 7.5,
        })
    }
    pub fn helm_yaw(&self) -> Option<f32> {
        // The raised helm faces local +Z. The camera and player model face -Z.
        self.pilot
            .map(|i| self.ships[i].pose.yaw() + std::f32::consts::PI)
    }
    pub fn captain(&self) -> Option<&'static str> {
        self.pilot.map(|i| NAMES[i])
    }
    pub fn velocity(&self, dt: f32) -> [f32; 3] {
        let Some(i) = self.pilot else { return [0.; 3] };
        let s = &self.ships[i];
        [0, 1, 2].map(|k| (s.pose.position[k] - s.previous.position[k]) / dt.max(0.001))
    }
    pub fn helm(&mut self, slot: &mut super::Slot) -> Option<String> {
        if let Some(i) = self.pilot.take() {
            return Some(format!("{}  Brakes engaged", NAMES[i]));
        }
        let i = self.aboard(slot.position)?;
        if self.occupied(i) {
            return Some("Another player is piloting this ship.".into());
        }
        if self.ships[i].block_at([7, 7, 22]) != 0 || self.ships[i].block_at([7, 8, 22]) != 0 {
            return Some("Helm blocked. Clear the space above it.".into());
        }
        if !self.ships[i].lift {
            return Some("Lift lost. Reconnect the balloon before flying.".into());
        }
        self.pilot = Some(i);
        slot.flying = false;
        slot.moorings[i] = Some(self.ships[i].pose.mooring(slot.shift));
        slot.position = self.ships[i].pose.world(HELM);
        Some(format!(
            "Piloting {}   Forward and reverse thrust, left and right to turn",
            NAMES[i]
        ))
    }
    pub fn boarding(&self, slot: &super::Slot, index: usize) -> Option<[f64; 3]> {
        if index >= NAMES.len() {
            return None;
        }
        let local = self.ships.get(index)?.landing()?;
        let (pose, frame) = if let Some(m) = slot.moorings[index] {
            let [x, _, z] = m.position.map(|a| a.round() as i32);
            let frame = [x, 0, z];
            (m.pose(frame), frame)
        } else {
            (self.ships[index].pose, self.shift)
        };
        let p = pose.world(local);
        Some([0, 1, 2].map(|k| p[k] as f64 + frame[k] as f64))
    }
}

const HELM: [f32; 3] = [7.5, 7.91, 22.5];
impl Ship {
    fn sync(&self, w: &mut World) {
        if let Some(a) = w.assemblies.get_mut(&self.id) {
            a.velocity = self.drive.velocity;
            a.angular_velocity = self.drive.spin;
            let q = self.pose.q.to_array();
            if a.position != self.pose.position || a.rotation != q {
                a.position = self.pose.position;
                a.rotation = q;
                a.moved = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cairn::Slot;
    #[test]
    fn flight_checks_edits_even_in_empty_air() {
        let mut w = World::new(&crate::Settings {
            size: [16384., 3072., 16384.],
            packed_terrain: true,
            noise: vec!["noise foothills scale 112 octaves 3 amplitude 44 seed 11".into()],
            palette_colors: vec!["#336699".into(); 32],
            streamed: true,
            preset: "infinite".into(),
            ..Default::default()
        })
        .unwrap();
        w.shift = [-36864, 0, 24576];
        let pose = Pose {
            position: [12., 820., -6.],
            q: Q::IDENTITY,
        };
        let mut f = Fleet::default();
        f.load(&mut w, Default::default(), &Slot::default())
            .unwrap();
        let obstructed = |w: &World, p| f.ships[0].blocked(w, p, &f.ships);
        assert!(!obstructed(&w, pose));
        let cell = [12 + w.shift[0], 819, -6 + w.shift[2]];
        assert!(w.grid.set(cell, 1));
        assert!(obstructed(&w, pose));
        assert!(w.grid.set(cell, 0));
        assert!(!obstructed(&w, pose));
    }
    #[test]
    fn take_the_helm_park_and_resume() {
        let mut w = World::new(&crate::Settings {
            palette_colors: vec!["#336699".into(); 32],
            ..Default::default()
        })
        .unwrap();
        let mut f = Fleet::default();
        let mut slot = Slot::default();
        f.load(&mut w, Default::default(), &slot).unwrap();
        assert!(f.helm(&mut slot).is_none());
        slot.position = f.boarding(&slot, 1).unwrap().map(|x| x as f32);
        assert!(f.helm(&mut slot).is_some());
        assert_eq!(f.pilot, Some(1));
        let start = slot.position;
        for _ in 0..10 {
            f.advance(&mut w, &mut slot, 0.1);
            assert!(!f.drive(&mut w, &mut slot, 0.1, [0., 1., 0.], false));
        }
        slot.position = f.pilot_position().unwrap();
        assert!((5.0..17.0).contains(&(slot.position[1] - start[1])));
        assert!(f.helm(&mut slot).is_some());
        assert_eq!(f.pilot, None);
        let mut motor = motion::Motion::default();
        for _ in 0..12 {
            f.advance(&mut w, &mut slot, 0.1);
            f.step(
                &w,
                &mut motor,
                &mut slot.position,
                motion::Input {
                    dt: 0.1,
                    ..Default::default()
                },
            );
        }
        let pos = f.ships[1].pose.position;
        assert_eq!(pos, w.assemblies[&f.ships[1].id].position);
        let old = f.ships[0].pose.position;

        f.advance(&mut w, &mut slot, 0.1);
        assert_ne!(old, f.ships[0].pose.position);
        let slot: Slot = crate::serde_json_from(crate::json!(slot)).unwrap();
        assert_eq!(location(&slot, 1).position, pos);
        assert_eq!(f.aboard(slot.position), Some(1));
        assert_eq!(f.ships[1].grid.get([7, 6, 22]), 9);
    }

    fn rig() -> (World, Fleet, Slot) {
        let mut w = World::new(&crate::Settings {
            size: [16384., 3072., 16384.],
            streamed: true,
            preset: "infinite".into(),
            palette_colors: vec!["#336699".into(); 32],
            ..Default::default()
        })
        .unwrap();
        let mut f = Fleet::default();
        let mut slot = Slot::default();
        f.load(&mut w, Default::default(), &slot).unwrap();
        slot.position = f.boarding(&slot, 0).unwrap().map(|x| x as f32);
        (w, f, slot)
    }
    #[test]
    fn the_sky_limit_only_works_near_it_and_still_stops_a_ship() {
        let (mut w, mut f, mut slot) = rig();
        assert!(f.helm(&mut slot).is_some());
        let mut climb = |f: &mut Fleet| {
            f.advance(&mut w, &mut slot, 1. / 60.);
            f.drive(&mut w, &mut slot, 1. / 60., [0., 1., 0.], true);
        };
        climb(&mut f);
        assert_eq!(f.solver.limits_on(), [false; 2]);
        f.solver = Default::default();
        f.ships[0].pose.position[1] = 2900.;
        for _ in 0..600 {
            climb(&mut f);
        }
        let s = &f.ships[0];
        assert_eq!(f.solver.limits_on(), [false, true]);
        let top = s.pose.position[1] + s.high;
        assert!((2980.0..3005.0).contains(&top), "{top}");
    }
    #[test]
    fn a_guest_can_steer_but_not_take_an_occupied_helm() {
        let (mut w, mut f, mut slot) = rig();
        let [x, y, z] = slot.absolute();
        let p = [x, y, z, 0., 0., 1.8, 0.];
        assert!(f.steer(&mut slot, 1, 1, p, [0., 0., 1.], false));
        assert!(!f.steer(&mut slot, 2, 1, p, [0.; 3], false));
        f.helm(&mut slot);
        assert!(f.pilot.is_none());
        let start = f.ships[0].pose;
        for _ in 0..60 {
            f.advance(&mut w, &mut slot, 1. / 60.);
        }
        assert!(start.local(f.ships[0].pose.position)[2] > PIVOT[2] + 2.);
        f.release(1);
        assert!(!f.occupied(0));
        let mut distant = p;
        distant[1] += 100.;
        assert!(!f.steer(&mut slot, 2, 1, distant, [0.; 3], false));
        let [x, y, z] = f.boarding(&slot, 0).unwrap();
        assert!(f.steer(&mut slot, 2, 1, [x, y, z, 0., 0., 1.8, 0.], [0.; 3], false));
    }

    #[test]
    fn a_guest_replays_a_cut_wing_in_the_same_local_frame() {
        use crate::cairn::room::History;
        let (mut w, mut f, _) = rig();
        let (mut replica, mut guest, _) = rig();
        let mut shapes = Shapes::default();
        let mut history = History::default();
        let mut cursor = 0;
        for x in 12..=16 {
            assert!(f.edit(&mut w, 0, [x, 5, 10], 1).unwrap());
        }
        for n in 0..2 {
            if n == 1 {
                assert!(f.edit(&mut w, 0, [12, 5, 10], 0).unwrap());
            }
            f.changes(&w, &mut shapes, &mut history);
            let (to, delta) = history.read(cursor);
            let mut patch = BTreeMap::<u64, BTreeMap<[i32; 3], u16>>::new();
            for [id, x, y, z, b] in delta {
                patch
                    .entry(id as u64)
                    .or_default()
                    .insert([x, y, z], b as u16);
            }
            guest.patch(&mut replica, &f.broadcast(), patch);
            cursor = to;
            assert_eq!(guest.ships.len(), 3 + n);
            for (a, b) in f.ships.iter().zip(&guest.ships) {
                assert_eq!(a.id, b.id);
                assert_eq!(a.blocks.len(), b.blocks.len());
                for p in &a.blocks {
                    let cell = p.map(|v| v.floor() as i32);
                    assert_eq!(a.block_at(cell), b.block_at(cell));
                }
            }
        }
    }
    #[test]
    fn ship_lighting_follows_the_texture_grid_through_edits() {
        let (mut w, mut fleet, _) = rig();
        let defs: Vec<_> = (1..=28)
            .map(|id| {
                crate::json!({"id":id, "name":format!("tile{id}"), "textures":{"all":"block.png"}})
                    .to_string()
            })
            .collect();
        w.registry = crate::registry::Registry::parse(&defs).unwrap();
        w.settings.texture_arrays = true;
        w.settings.lighting_texels = 16;
        let id = fleet.ships[0].id;
        let draw = w.assemblies[&id].mesh(&w).unwrap();
        assert_eq!(draw["lighting_texels"], 16);
        assert!(!crate::unpack(&draw).layers.is_empty());
        fleet.effects.clear();
        assert!(fleet.edit(&mut w, 0, [12, 5, 10], 1).unwrap());
        assert_eq!(fleet.effects.last().unwrap()["lighting_texels"], 16);
        w.settings.lighting_texels = 0;
        assert!(
            w.assemblies[&id]
                .mesh(&w)
                .unwrap()
                .get("lighting_texels")
                .is_none()
        );
    }

    #[test]
    fn off_center_jump_inherits_turn_once_and_lands() {
        let (mut w, mut f, mut slot) = rig();
        let mut motor = motion::Motion::default();
        let local = [9.5, 5.9, 12.5];
        let mut pos = f.ships[0].pose.world(local);
        let dt = 1. / 60.;
        for tick in 0..600 {
            f.advance(&mut w, &mut slot, dt);
            f.step(
                &w,
                &mut motor,
                &mut pos,
                motion::Input {
                    dt,
                    jump: tick == 420,
                    held: true,
                    ..Default::default()
                },
            );
            let p = f.ships[0].pose.local(pos);
            if tick < 420 {
                assert!(
                    (0..3).all(|k| (p[k] - local[k]).abs() < 0.015),
                    "{tick} {p:?}"
                );
            }
            if tick == 440 {
                assert!(p[1] > 6.8);
            }
            assert!(
                (p[0] - local[0]).hypot(p[2] - local[2]) < 0.4,
                "{tick} {p:?}"
            );
        }
        assert!(motor.grounded());
    }
    #[test]
    fn ray_place_mine_grow_reload_while_turning() {
        let (mut w, mut f, mut slot) = rig();
        f.advance(&mut w, &mut slot, 0.016);
        let pose = f.ships[0].previous;
        let eye = pose.world([9.5, 6.5, 14.5]);
        let target = f.pick(eye, [0., -1., 0.], 6., None).unwrap();
        assert_eq!(target.ship, Some(0));
        assert_eq!(target.block, 9);
        let cell = target.hit.before();
        assert_eq!(cell, [9, 5, 14]);
        assert!(f.fit(&w, 0, cell, slot.position, 1.8).is_some());
        assert!(f.fit(&w, 0, [7, 5, 15], slot.position, 1.8).is_none());
        assert!(f.edit(&mut w, 0, cell, 7).unwrap());
        assert_eq!(f.pick(eye, [0., -1., 0.], 6., None).unwrap().block, 7);
        assert!(f.edit(&mut w, 0, cell, 0).unwrap());
        assert_eq!(f.pick(eye, [0., -1., 0.], 6., None).unwrap().block, 9);
        let outside = pose.world([-3.5, 17.5, 15.5]);
        let dir = (pose.q * V::X).to_array();
        let wing = f.pick(outside, dir, 6., None).unwrap().hit.before();
        assert_eq!(wing, [-1, 17, 15]);
        assert!(f.edit(&mut w, 0, wing, 11).unwrap());
        let id = f.ships[0].id;
        assert_eq!(w.assemblies[&id].shape_revision, 4);
        assert_eq!(w.assemblies[&id].position, f.ships[0].pose.position);
        let saved = crate::assembly::decode(&w, &w.checkpoint()).unwrap();
        f.load(&mut w, saved, &slot).unwrap();
        assert_eq!(f.ships[0].block_at(wing), 11);
        assert_eq!(f.ships[0].block_at([7, 6, 22]), 9);
        assert_eq!(f.ships[0].id, id);
    }
    #[test]
    fn boost_hits_a_single_block_and_deflects_before_restarting() {
        let (mut w, mut f, mut slot) = rig();
        let pose = Pose {
            position: [65.5, 820., 100.5],
            q: Q::from_rotation_y(std::f32::consts::PI),
        };
        slot.moorings[0] = Some(pose.mooring(slot.shift));
        f.reset_poses(&mut w, &slot);
        f.pilot = Some(0);
        let stone = [65, 819, 30];
        assert!(w.grid.set(stone, 1));
        f.landmarks.insert(stone, 1);
        let mut blocked = false;
        for t in 0..45 {
            f.advance(&mut w, &mut slot, 0.1);
            blocked |= f.drive(&mut w, &mut slot, 0.1, [0., 0., 1.], true);
            if t == 0 {
                assert!(f.velocity(0.1)[2].abs() < 4.);
            }
            if blocked {
                break;
            }
            assert!(f.pilot_position().unwrap()[2] > 31.);
        }
        assert!(blocked);
        assert!((43.0..46.).contains(&f.ships[0].pose.position[2]));
        assert!(f.ships[0].drive.velocity[2] > -10.);
        assert!(f.ships[0].drive.spin[0].abs() > 0.1);
        assert!(w.assemblies[&f.ships[0].id].shape_revision > 1);
        assert_eq!(f.ships[0].block_at([7, 6, 22]), 9);
        assert!(w.grid.set(stone, 0));
        for _ in 0..15 {
            f.drive(&mut w, &mut slot, 0.1, [0., 0., 1.], true);
        }
        assert!(f.ships[0].pose.position[2] < 30.);
    }
    #[test]
    fn jumping_while_braking_keeps_launch_velocity() {
        let (mut w, mut f, mut slot) = rig();
        let pose = Pose {
            position: [70., 820., 80.],
            q: Q::IDENTITY,
        };
        slot.moorings[0] = Some(pose.mooring(slot.shift));
        f.reset_poses(&mut w, &slot);
        slot.position = pose.world([7.5, 5.9, 15.5]);
        f.ships[0].drive.velocity = [0., 0., -12.];
        let mut motor = motion::Motion::default();
        let dt = 1. / 60.;
        let mut launch = 0.;
        for tick in 0..22 {
            f.advance(&mut w, &mut slot, dt);
            f.step(
                &w,
                &mut motor,
                &mut slot.position,
                motion::Input {
                    dt,
                    jump: tick == 2,
                    held: true,
                    ..Default::default()
                },
            );
            if tick == 2 {
                launch = motor.velocity()[2];
                assert!(launch < -8.);
            }
            if tick > 2 {
                assert!((motor.velocity()[2] - launch).abs() < 0.002);
            }
        }
        assert!(f.ships[0].drive.velocity[2].abs() < 0.01);
        assert!(slot.position[2] < f.ships[0].pose.position[2] - 1.);
    }
    #[test]
    fn nearby_hull_does_not_disable_ground_collision() {
        let (mut w, mut f, mut slot) = rig();
        let pose = Pose {
            position: [65., 820., 80.],
            q: Q::IDENTITY,
        };
        slot.moorings[0] = Some(pose.mooring(slot.shift));
        f.reset_poses(&mut w, &slot);
        w.grid.set([75, 819, 80], 1);
        let mut pos = [75.5, 823., 80.5];
        let mut motor = motion::Motion::default();
        for _ in 0..80 {
            f.step(
                &w,
                &mut motor,
                &mut pos,
                motion::Input {
                    dt: 1. / 60.,
                    ..Default::default()
                },
            );
        }
        assert!(motor.grounded());
        assert!((pos[1] - 820.9).abs() < 0.001);
    }

    #[test]
    fn cut_a_turning_wing_and_reload_mid_fall() {
        let (mut w, mut f, mut slot) = rig();
        assert_eq!(f.ships.len(), 3);
        for _ in 0..60 {
            f.advance(&mut w, &mut slot, 1. / 60.);
        }
        let root = f.ships[0].id;
        for x in 12..=16 {
            assert!(f.edit(&mut w, 0, [x, 5, 10], 1).unwrap());
        }
        assert_eq!(f.ships.len(), 3);
        let original = f.ships[0].pose.world([14.5, 5.5, 10.5]);
        assert!(f.edit(&mut w, 0, [12, 5, 10], 0).unwrap());
        assert_eq!(f.ships.len(), 4);
        assert_eq!(f.ships[0].id, root);
        assert_eq!(f.ships[0].block_at([13, 5, 10]), 0);
        let section = &f.ships[3];
        assert_eq!(section.blocks.len(), 4);
        assert!(
            section
                .blocks
                .iter()
                .any(|&p| V::from(section.pose.world(p)).distance(V::from(original)) < 0.001)
        );
        let expected = V::from(f.ships[0].drive.velocity)
            + V::from(f.ships[0].drive.spin)
                .cross(V::from(section.pose.position) - V::from(f.ships[0].pose.position));
        assert!(expected.distance(V::from(section.drive.velocity)) < 0.001);
        let id = section.id;
        for _ in 0..50 {
            f.advance(&mut w, &mut slot, 1. / 60.);
        }
        assert!(f.ships[3].pose.position[1] < original[1] - 2.);
        let saved = crate::assembly::decode(&w, &w.checkpoint()).unwrap();
        let pre = f.ships[3].drive.velocity;
        f.load(&mut w, saved, &slot).unwrap();
        assert_eq!(f.ships[3].id, id);
        assert_eq!(pre, f.ships[3].drive.velocity);
        f.advance(&mut w, &mut slot, 1. / 60.);
        assert!(f.ships[3].drive.velocity[1] < pre[1]);
    }

    #[test]
    fn unsupported_world_blocks_fall_land_and_can_be_mined() {
        let (mut w, mut f, mut slot) = rig();
        for p in [
            [20, 810, 20],
            [20, 820, 20],
            [20, 821, 20],
            [21, 820, 20],
            [22, 820, 20],
        ] {
            assert!(w.grid.set(p, 1));
        }
        assert!(f.dig(&mut w, [20, 820, 20]).unwrap());
        assert_eq!(f.ships.len(), 5);
        assert_eq!(w.grid.get([20, 821, 20]), 0);
        assert_eq!(w.grid.get([22, 820, 20]), 0);
        assert_eq!(f.ships[3].blocks.len() + f.ships[4].blocks.len(), 3);
        let one = if f.ships[3].blocks.len() == 1 { 3 } else { 4 };
        let top = |s: &Ship| s.pose.world(s.blocks[0])[1] + 0.5;
        for _ in 0..240 {
            f.advance(&mut w, &mut slot, 1. / 60.);
        }
        assert!(
            (top(&f.ships[one]) - 812.).abs() < 0.02,
            "{}",
            top(&f.ships[one])
        );
        let hit = f.pick([20.5, 814., 20.5], [0., -1., 0.], 6., None).unwrap();
        assert_eq!(hit.ship, Some(one));
        let id = f.ships[one].id;
        f.edit(&mut w, one, hit.hit.cell, 0).unwrap();
        assert!(!w.assemblies.contains_key(&id));
        assert_eq!(f.ships.len(), 4);
    }

    #[test]
    fn an_off_center_impact_tumbles_a_connected_section() {
        let (mut w, mut f, mut slot) = rig();
        for x in 20..25 {
            w.grid.set([x, 820, 20], 1);
        }
        w.grid.set([20, 819, 20], 1);
        w.grid.set([20, 812, 20], 1);
        f.dig(&mut w, [20, 819, 20]).unwrap();
        let mut tumble = false;
        for _ in 0..110 {
            f.advance(&mut w, &mut slot, 1. / 60.);
            tumble |= f.ships[3].drive.spin[2].abs() > 0.25;
        }
        assert!(tumble);
        assert_eq!(f.ships[3].blocks.len(), 5);
        assert!((f.ships[3].pose.q * V::Y).y < 0.97);
    }

    #[test]
    fn a_loop_stays_together_and_old_floating_blocks_survive_rebasing() {
        let (mut w, mut f, mut slot) = rig();
        let x = 31;
        for p in [
            [x, 820, 21],
            [x, 820, 20],
            [x + 1, 820, 20],
            [x + 2, 820, 20],
            [x + 2, 820, 21],
            [x + 1, 820, 21],
        ] {
            w.grid.set(p, 1);
        }
        w.grid.set([x, 820, 22], 1);
        assert!(f.dig(&mut w, [x + 1, 820, 21]).unwrap());
        assert_eq!(f.ships.len(), 4);
        assert_eq!(f.ships[3].blocks.len(), 6);
        let p = [36, 821, 20];
        w.grid.set(p, 1);
        let saved = crate::assembly::decode(&w, &w.checkpoint()).unwrap();
        f.load(&mut w, saved, &slot).unwrap();
        assert_eq!(w.grid.get(p), 0);
        assert_eq!(f.ships.len(), 5);
        let old = f.ships[4].pose.position;
        slot.shift[0] = 4096;
        w.shift = slot.shift;
        f.reset_poses(&mut w, &slot);
        assert_eq!(f.ships[4].pose.position[0], old[0] - 4096.);
        f.advance(&mut w, &mut slot, 0.1);
        assert!(f.ships[4].pose.position[1] < old[1]);
    }

    #[test]
    fn a_second_anchor_holds_until_the_last_cut() {
        let (mut w, mut f, mut slot) = rig();
        for x in 30..35 {
            w.grid.set([x, 820, 20], 1);
        }
        f.landmarks.insert([30, 820, 20], 1);
        f.landmarks.insert([34, 820, 20], 1);
        f.dig(&mut w, [31, 820, 20]).unwrap();
        assert_eq!(f.ships.len(), 3);
        assert_eq!(w.grid.get([32, 820, 20]), 1);
        f.dig(&mut w, [33, 820, 20]).unwrap();
        assert_eq!(f.ships.len(), 4);
        assert_eq!(w.grid.get([32, 820, 20]), 0);
        assert_eq!(w.grid.get([34, 820, 20]), 1);
        let s = &mut f.ships[3];
        s.pose.q = Q::from_rotation_z(std::f32::consts::FRAC_PI_2);
        s.previous = s.pose;
        let block = V::from(s.pose.world(s.blocks[0]));
        let mut p = (block + V::Y * 2.).to_array();
        let mut motor = motion::Motion::default();
        for _ in 0..60 {
            f.step(
                &w,
                &mut motor,
                &mut p,
                motion::Input {
                    dt: 1. / 60.,
                    ..Default::default()
                },
            );
        }
        assert!(motor.grounded());
        assert!((p[1] - block.y - 1.4).abs() < 0.002);
        f.advance(&mut w, &mut slot, 0.05);
        assert!(f.ships[3].drive.velocity[1] < 0.);
    }

    #[test]
    fn a_second_cut_splits_a_loose_section_without_an_extra_helm() {
        let (mut w, mut f, _) = rig();
        w.grid.set([30, 819, 20], 1);
        for x in 30..35 {
            w.grid.set([x, 820, 20], 1);
        }
        f.dig(&mut w, [30, 819, 20]).unwrap();
        assert_eq!(f.ships.len(), 4);
        let p = f.ships[3].pose.world([7.5, 5.5, 15.5]);
        let hit = f
            .pick([p[0], p[1] + 2., p[2]], [0., -1., 0.], 4., None)
            .unwrap();
        f.edit(&mut w, 3, hit.hit.cell, 0).unwrap();
        assert_eq!(f.ships.len(), 5);
        assert_eq!(f.ships[3].blocks.len(), 2);
        assert_eq!(f.ships[4].blocks.len(), 2);
        assert_eq!(f.aboard(p), None);
    }
    #[test]
    fn thrust_tracks_the_bow_even_after_a_turn_and_in_reverse() {
        let (mut w, mut f, mut slot) = rig();
        let start = f.ships[0].pose;
        let toward_helm = |pose: Pose| {
            let mut delta = V::from(pose.world(HELM)) - V::from(pose.position);
            delta.y = 0.;
            delta.normalize()
        };
        let bow = toward_helm(start);
        let mut future = slot.clone();
        future.orbit_seconds += 0.1;
        let orbit_delta = V::from(orbit(&future, 0, slot.shift).position) - V::from(start.position);
        assert!(orbit_delta.dot(bow) > 0.6);
        f.helm(&mut slot).unwrap();
        let look = Q::from_rotation_y(f.helm_yaw().unwrap()) * V::NEG_Z;
        assert!(look.dot(bow) > 0.999);
        let mut run = |f: &mut Fleet, rudder: f32, forward: f32, steps| {
            for _ in 0..steps {
                f.advance(&mut w, &mut slot, 1. / 60.);
                f.drive(&mut w, &mut slot, 1. / 60., [rudder, 0., forward], false);
            }
        };
        run(&mut f, 0., 1., 120);
        assert!(V::from(f.ships[0].drive.velocity).dot(bow) > 22.);
        run(&mut f, 0., -1., 180);
        assert!(V::from(f.ships[0].drive.velocity).dot(bow) < -22.);
        assert!(toward_helm(f.ships[0].pose).dot(bow) > 0.99);
        run(&mut f, 1., 0., 90);
        run(&mut f, 0., 1., 120);
        assert!(V::from(f.ships[0].drive.velocity).dot(bow.cross(V::Y)) > 21.);
    }

    #[test]
    fn landing_on_a_weak_joint_splits_the_beam_and_saves_both_ends() {
        let (mut w, mut f, mut slot) = rig();
        for x in 18..=22 {
            w.grid.set([x, 820, 20], if x == 20 { 10 } else { 1 });
        }
        w.grid.set([20, 819, 20], 1);
        w.grid.set([20, 805, 20], 1);
        f.dig(&mut w, [20, 819, 20]).unwrap();
        slot.position = [20., 810., 20.];
        assert_eq!(f.ships[3].blocks.len(), 5);
        for _ in 0..150 {
            f.advance(&mut w, &mut slot, 1. / 60.);
            if f.broken > 0 {
                break;
            }
        }
        assert_eq!(f.broken, 1);
        assert_eq!(f.ships.len(), 5);
        assert_eq!(w.grid.get([20, 805, 20]), 1);
        for s in &f.ships[3..] {
            assert_eq!(s.blocks.len(), 2);
            assert!(
                s.blocks
                    .iter()
                    .all(|p| s.block_at(p.map(|x| x.floor() as i32)) == 1)
            );
        }
        w.grid.set([20, 805, 20], 0);
        let saved = w.assemblies.clone();
        f.load(&mut w, saved, &slot).unwrap();
        assert_eq!(f.ships.len(), 5);
        for _ in 0..45 {
            f.advance(&mut w, &mut slot, 1. / 60.);
        }
        assert!(f.ships[3..].iter().all(|s| s.drive.velocity[1] < -4.));
    }

    #[test]
    fn a_hard_fall_crushes_a_loose_block_and_breaks_a_built_support() {
        let (mut w, mut f, mut slot) = rig();
        for cell in [[40, 880, 40], [40, 879, 40], [40, 820, 40], [41, 820, 40]] {
            w.grid.set(cell, 9);
        }
        f.dig(&mut w, [40, 879, 40]).unwrap();
        let id = f.ships[3].id;
        slot.position = [40., 821., 40.];
        for _ in 0..250 {
            f.advance(&mut w, &mut slot, 1. / 60.);
            if f.broken > 0 {
                break;
            }
        }
        assert!(!w.assemblies.contains_key(&id));
        assert_eq!(w.grid.get([40, 820, 40]), 0);
        assert_eq!(w.grid.get([41, 820, 40]), 0);
        assert_eq!(f.ships.len(), 4);
        assert_ne!(f.ships[3].id, id);
        assert_eq!(f.broken, 2);
    }

    #[test]
    fn head_on_sections_both_break_but_a_fast_glance_does_not() {
        for head_on in [false, true] {
            let (mut w, mut f, mut slot) = rig();
            for x in [30, 34] {
                w.grid.set([x, 840, 30], 10);
                w.grid.set([x, 839, 30], 1);
                f.dig(&mut w, [x, 839, 30]).unwrap();
            }
            assert_eq!(f.ships.len(), 5);
            if head_on {
                f.ships[3].drive.velocity = [35., 0., 0.];
                f.ships[4].drive.velocity = [-35., 0., 0.];
            } else {
                f.ships[3].pose.position[0] += 2.9;
                f.ships[3].drive.velocity = [4., 0., 50.];
                f.ships[4].drive.velocity = [0., 0., 40.];
            }
            for _ in 0..10 {
                f.advance(&mut w, &mut slot, 1. / 60.);
            }
            assert_eq!(f.ships.len(), if head_on { 3 } else { 5 });
            assert_eq!(f.ships.len(), w.assemblies.len());
        }
    }
}

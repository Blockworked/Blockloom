//! Carry a grounded player at the contact point. On release, retain its velocity once.
use super::*;

// Rotate the motor's grid in quarter turns so a section resting on its
// side or upside down still exposes a walkable face.
struct Deck<'a> {
    ship: &'a Ship,
    axes: Q,
}
impl<'a> Deck<'a> {
    fn new(ship: &'a Ship) -> Self {
        use std::f32::consts::{FRAC_PI_2, PI};
        let up = ship.previous.q.inverse() * V::Y;
        let axes = if up.x.abs() > up.y.abs().max(up.z.abs()) {
            Q::from_rotation_z(-FRAC_PI_2 * up.x.signum())
        } else if up.z.abs() > up.y.abs() {
            Q::from_rotation_x(FRAC_PI_2 * up.z.signum())
        } else if up.y < 0. {
            Q::from_rotation_x(PI)
        } else {
            Q::IDENTITY
        };
        Self { ship, axes }
    }
    fn local(&self, pose: Pose, p: [f32; 3]) -> [f32; 3] {
        (self.axes.inverse() * V::from(pose.local(p))).to_array()
    }
    fn world(&self, p: [f32; 3]) -> [f32; 3] {
        self.ship.pose.world((self.axes * V::from(p)).to_array())
    }
    fn solid(&self, x: i32, y: i32, z: i32) -> bool {
        let center = V::new(x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5);
        self.ship
            .block_at((self.axes * center).floor().as_ivec3().to_array())
            != 0
    }
    fn supported(&self, local: [f32; 3], height: f32) -> bool {
        let foot = local[1] - height * 0.5;
        if (foot - foot.round()).abs() > 0.015 {
            return false;
        }
        let y = foot.round() as i32 - 1;
        [-0.358, 0.358].into_iter().any(|dx| {
            [-0.358, 0.358].into_iter().any(|dz| {
                self.solid(
                    (local[0] + dx).floor() as i32,
                    y,
                    (local[2] + dz).floor() as i32,
                )
            })
        })
    }
}
impl Ship {
    pub(super) fn landing(&self) -> Option<[f32; 3]> {
        for r in 0i32..=8 {
            for z in -r..=r {
                for x in -r..=r {
                    if x.abs().max(z.abs()) != r {
                        continue;
                    }
                    for y in 5..=7 {
                        if self.block_at([7 + x, y - 1, 15 + z]) != 0
                            && self.block_at([7 + x, y, 15 + z]) == 0
                            && self.block_at([7 + x, y + 1, 15 + z]) == 0
                        {
                            return Some([7.5 + x as f32, y as f32 + 0.9, 15.5 + z as f32]);
                        }
                    }
                }
            }
        }
        None
    }
}

impl Fleet {
    pub fn step(
        &self,
        w: &World,
        motor: &mut motion::Motion,
        pos: &mut [f32; 3],
        input: motion::Input,
    ) {
        let terrain = |x, y, z| contact::world_solid(w, [x, y, z]);
        if input.noclip {
            motor.step(pos, input, terrain);
            return;
        }
        let start = *pos;
        let reach = input.dt.clamp(0., 0.1)
            * (motor.velocity()[0]
                .hypot(motor.velocity()[2])
                .max(motor.velocity()[1].abs())
                + 80.)
            + 2.;
        let near = |s: &Ship| {
            let [x, y, z] = s.previous.position;

            (x - start[0]).hypot(z - start[2]) <= s.radius + reach
                && (s.low - reach..=s.high + reach).contains(&(start[1] - y))
        };
        let carrier = self
            .ships
            .iter()
            .filter(|s| near(s))
            .map(Deck::new)
            .find(|deck| {
                let s = deck.ship;
                !input.flying
                    && (motor.grounded() || motor.velocity()[1] <= 0.)
                    && deck.supported(deck.local(s.previous, start), motor.height())
            });
        if let Some(deck) = &carrier {
            let s = deck.ship;
            let mut p = deck.local(s.previous, start);
            let carried = deck.world(p);
            motor.in_frame(
                (s.pose.q * deck.axes).to_array(),
                &mut p,
                input,
                |x, y, z| deck.solid(x, y, z),
            );
            *pos = deck.world(p);
            let released = !motor.grounded() || !deck.supported(p, motor.height());
            if released {
                motor.release([0, 1, 2].map(|k| (carried[k] - start[k]) / input.dt.max(0.001)));
            }
            // Keep terrain collision live even within the ship's footprint.
            motor.clip(start, pos, &terrain);
        } else {
            motor.step(pos, input, terrain);
        }
        for s in self
            .ships
            .iter()
            .filter(|s| near(s) && !carrier.as_ref().is_some_and(|c| c.ship.id == s.id))
        {
            let deck = Deck::new(s);
            let from = deck.local(s.previous, start);
            let mut target = deck.local(s.pose, *pos);
            if motor.clip_rotated(
                from,
                &mut target,
                (s.pose.q * deck.axes).to_array(),
                |x, y, z| deck.solid(x, y, z),
            ) {
                *pos = deck.world(target);
                motor.clip(start, pos, &terrain);
            }
        }
    }
}

//! A kinematic trip keeps its clock in the same save as the assembly pose.

use super::{Assembly, Authority, Error, Value, World, get, json, mul, normalized, yaw_rotation};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Trip {
    start: [f32; 3],
    rotation: [f32; 4],
    offset: [f32; 3],
    turn: f32,
    seconds: f64,
    elapsed: f64,
    return_home: bool,
}

impl Trip {
    fn end(&self) -> f64 {
        self.seconds * if self.return_home { 2. } else { 1. }
    }

    fn valid(&self) -> bool {
        let length = self.rotation.iter().map(|n| n * n).sum::<f32>();
        (0.05..=3600.).contains(&self.seconds)
            && (0.0..self.end()).contains(&self.elapsed)
            && (length - 1.).abs() < 1e-4
            && self.start.iter().all(|n| n.is_finite())
            && self
                .offset
                .iter()
                .all(|&n| f64::from(n.abs()) <= 200. * self.seconds)
            && f64::from(self.turn.abs()) <= 720. * self.seconds
    }

    fn sample(&self) -> ([f32; 3], [f32; 4], f32) {
        let phase = (self.elapsed / self.seconds).min(2.);
        let returning = self.return_home && phase >= 1.;
        let fraction = if returning { 2. - phase } else { phase.min(1.) } as f32;
        let position = [0, 1, 2].map(|a| self.start[a] + self.offset[a] * fraction);
        let rotation = if fraction == 0. {
            self.rotation
        } else {
            normalized(mul(
                yaw_rotation((self.turn * fraction).to_radians()),
                self.rotation,
            ))
        };
        let speed = if self.elapsed >= self.end() {
            0.
        } else if returning {
            -1.
        } else {
            1.
        };
        (position, rotation, speed / self.seconds as f32)
    }

    fn install(&self, body: &mut Assembly) {
        let (position, rotation, speed) = self.sample();
        body.position = position;
        body.rotation = rotation;
        body.velocity = self.offset.map(|v| v * speed);
        body.angular_velocity = [0., (self.turn * speed).to_radians(), 0.];
        body.moved = true;
        body.trip = (self.elapsed < self.end()).then_some(*self);
    }

    pub(super) fn advance(mut self, body: &mut Assembly, dt: f32) {
        self.elapsed += f64::from(dt);
        if self.end() - self.elapsed <= 1e-6 {
            self.elapsed = self.end();
        }
        self.install(body);
    }

    pub(super) fn check(&self, body: &Assembly) -> Result<(), Error> {
        self.check_pose(
            body.authority,
            body.position,
            body.rotation,
            body.velocity,
            body.angular_velocity,
        )
    }

    pub(crate) fn check_pose(
        &self,
        authority: Authority,
        at: [f32; 3],
        orientation: [f32; 4],
        velocity: [f32; 3],
        spin: [f32; 3],
    ) -> Result<(), Error> {
        let fail = || {
            Error::new(
                "Invalid assembly trip: restore a checkpoint with its original pose and clock",
            )
        };
        if authority != Authority::Kinematic || !self.valid() {
            return Err(fail());
        }
        let (position, rotation, speed) = self.sample();
        let close = |a: f32, b: f32| (a - b).abs() <= 1.0e-4;
        if (0..3).any(|a| !close(position[a], at[a]) || !close(self.offset[a] * speed, velocity[a]))
            || (0..4).any(|a| !close(rotation[a], orientation[a]))
            || spin[0] != 0.
            || spin[2] != 0.
            || !close((self.turn * speed).to_radians(), spin[1])
        {
            return Err(fail());
        }
        Ok(())
    }
}

pub(crate) fn begin(world: &mut World, id: u64, args: &Value) -> Result<Value, Error> {
    let body = get(world, id)?;
    if body.authority != Authority::Kinematic || body.trip.is_some() {
        return Err(Error::bad_argument(
            "Assembly cannot start a trip: use a kinematic assembly and stop any active trip first",
        ));
    }
    let trip = Trip {
        start: body.position,
        rotation: body.rotation,
        offset: crate::triple(args, ["dx", "dy", "dz"])?.map(|v| v as f32),
        turn: crate::number(args, "turn")? as f32,
        seconds: crate::number(args, "seconds")?,
        elapsed: 0.,
        return_home: args["return_home"]
            .as_bool()
            .ok_or_else(|| Error::bad_argument("Missing return option: choose true or false"))?,
    };
    if !trip.valid() {
        return Err(Error::bad_argument(
            "Invalid trip: use 0.05 to 3600 seconds, up to 200 m/s per axis and 720 degrees/s",
        ));
    }
    trip.install(world.assemblies.get_mut(&id).unwrap());
    Ok(json!({"effects":[],"id":id,"duration":trip.end()}))
}

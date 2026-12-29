//! A finite change of coordinates for a mass integrated in the binding room.
use super::{Doorway3, Side};
use crate::tilemap::PortalMotion;
use glam::{DQuat, DVec3, Vec3};

#[derive(Debug, Clone, Copy)]
struct Sample {
    from: DVec3,
    to: DVec3,
    turn: DQuat,
    linear: DVec3,
    omega: DVec3,
}

impl Sample {
    fn at(rest: Doorway3, motion: PortalMotion, side: Side, clock: f64) -> Self {
        let leg = motion.segment(clock);
        let mouth = |s: Side| {
            let lip = rest.openings[s as usize];
            let v = motion.linear(s).as_dvec3();
            let w = motion.angular(s).as_dvec3();
            (
                lip.centre.as_dvec3() + v * leg.displacement,
                DQuat::from_scaled_axis(w * leg.displacement),
                v * leg.rate,
                w * leg.rate,
            )
        };
        let (from, a, va, wa) = mouth(side);
        let (to, b, vb, wb) = mouth(side.other());
        let basis = DQuat::from_mat3(&rest.map(side).rotation.as_dmat3()).normalize();
        let turn = b * basis * a.inverse();
        Self {
            from,
            to,
            turn,
            linear: vb - turn * va,
            omega: wb - turn * wa,
        }
    }

    fn drift(self, offset: DVec3) -> DVec3 {
        self.linear + self.omega.cross(offset)
    }
}

/// Two samples of one authored proper map, shared by all the masses in a solve.
#[derive(Debug, Clone, Copy)]
pub struct FrameStep3 {
    start: Sample,
    end: Sample,
    h: f64,
}

/// The force per unit mass and the change of velocity coordinates for a solver row.
#[derive(Debug, Clone, Copy)]
pub struct FrameLoad3 {
    pub acceleration: Vec3,
    offset: DVec3,
}

impl FrameStep3 {
    pub fn new(rest: Doorway3, motion: PortalMotion, side: Side, time: f64, dt: f32) -> Self {
        let h = f64::from(dt);
        debug_assert!(h.is_finite() && h > 0.);
        Self {
            start: Sample::at(rest, motion, side, time),
            end: Sample::at(rest, motion, side, time + h),
            h,
        }
    }

    /// Express the room's semi-implicit drift in the lift, including both moving origins.
    /// Take the difference in f64 before converting back to the backend precision.
    pub fn load(self, p: Vec3, v: Vec3, external: Vec3, damping: f32) -> FrameLoad3 {
        let (a, b, h) = (self.start, self.end, self.h);
        let r = a.turn * (p.as_dvec3() - a.from);
        let moving = a.turn * v.as_dvec3() + a.drift(r) + h * external.as_dvec3();
        let chord = (b.from - a.from + b.turn.inverse() * (a.to - b.to + r + h * moving)
            - (p.as_dvec3() - a.from))
            / h;
        FrameLoad3 {
            acceleration: ((chord - v.as_dvec3()) / h).as_vec3(),
            offset: (moving - a.turn * chord) / (1. + h * f64::from(damping)),
        }
    }

    /// Convert a solved secant to instantaneous velocity at its actual end witness.
    /// Keep all impulses Rapier applied in the start basis, including damping.
    pub fn velocity(self, load: FrameLoad3, point: Vec3, solved: Vec3) -> Vec3 {
        let b = self.end;
        let r = b.turn * (point.as_dvec3() - b.from);
        let v = self.start.turn * solved.as_dvec3() + load.offset;
        (b.turn.inverse() * (v - b.drift(r))).as_vec3()
    }
}

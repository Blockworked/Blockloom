//! A finite change of coordinates for a mass integrated in the binding room.
use super::{Doorway3, Side};
use crate::tilemap::PortalMotion;
use glam::{DQuat, DVec3, Quat, Vec3};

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

/// The physical force per unit mass and the map for a solved displacement.
#[derive(Debug, Clone, Copy)]
pub struct FrameLoad3 {
    pub acceleration: Vec3,
    pub destination: Vec3,
    pub rotation: Quat,
    pub linear: Vec3,
    pub angular: Vec3,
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

    /// Solve at the starting pose. Map the entire displacement, including every
    /// impulse, to the new basis before the solver refits its collision meshes.
    pub fn load(self, p: Vec3, external: Vec3, damping: f32) -> FrameLoad3 {
        let (a, b, h) = (self.start, self.end, self.h);
        let offset = a.turn * (p.as_dvec3() - a.from);
        let drift = a.drift(offset);
        let end_offset = a.to - b.to + offset + h * drift;
        let into = b.turn.inverse();
        let moving = drift / (1. + h * f64::from(damping));
        FrameLoad3 {
            acceleration: (a.turn.inverse() * external.as_dvec3()).as_vec3(),
            destination: (b.from + into * end_offset).as_vec3(),
            rotation: (into * a.turn).as_quat(),
            linear: (into * (moving - b.drift(end_offset))).as_vec3(),
            angular: (into * (-b.omega)).as_vec3(),
        }
    }
}

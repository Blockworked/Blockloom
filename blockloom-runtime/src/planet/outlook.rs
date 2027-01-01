//! Pulls the view from a walker out to the whole planet and back, in one
//! unbroken move. Only the camera goes: who it came from stays where they
//! are, and goes on living there. Flying there is a matter for physics.

use super::{Live, Planets};
use bevy::math::DVec3;
use bevy::prelude::*;

/// How far out the view is, as blocks asked, and how far it has got.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct Outlook {
    /// 0 is at the walker, 1 has the whole planet in the picture.
    pub to: f32,
    pub at: f32,
    /// Seconds for all of the way.
    pub seconds: f32,
    /// Holds the player's own camera at this turn, degrees.
    pub yaw: Option<f32>,
}

impl Default for Outlook {
    fn default() -> Self {
        Self {
            to: 0.0,
            at: 0.0,
            seconds: 8.0,
            yaw: None,
        }
    }
}

impl Outlook {
    pub fn step(&mut self, dt: f32) {
        let most = dt / self.seconds.max(0.01);
        self.at += (self.to - self.at).clamp(-most, most);
    }

    /// Where the camera is instead of `near`.
    pub fn pose(&self, planets: &Planets, near: Transform, fov: f32) -> Transform {
        if self.at <= 0.0 {
            return near;
        }
        let Some((live, _)) = planets.nearest(near.translation) else {
            return near;
        };
        pose(live, near, ease(self.at), fov)
    }
}

/// Slow away from both ends.
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// The distance from its middle that has a planet fill most of the picture.
pub fn whole(live: &Live, fov: f32) -> f64 {
    let half = f64::from(fov.clamp(0.2, 2.6)) * 0.5;
    let radius = live.ground.radius() + live.ground.highest();
    // A little air round it.
    radius / (half * 0.8).sin()
}

fn pose(live: &Live, near: Transform, t: f32, fov: f32) -> Transform {
    let middle = live.frame.at;
    let way = near.translation.as_dvec3() - middle;
    let from = way.length();
    let Some(up) = way.try_normalize() else {
        return near;
    };
    let radius = live.ground.radius();
    // As many times further out each second, so that the start is as calm
    // as the end.
    let low = (from - radius).max(2.0);
    let high = (whole(live, fov) - radius).max(low);
    let over = low * (high / low).powf(f64::from(t));
    let out = if from - radius < 2.0 {
        from + (over - low)
    } else {
        radius + over
    };
    let eye = middle + up * out;
    // It looks down early, while the ground still fills the picture.
    let down = ease(t * 1.8);
    let ahead = near.rotation * Vec3::NEG_Z;
    let level = (ahead.as_dvec3() - up * ahead.as_dvec3().dot(up))
        .try_normalize()
        .unwrap_or_else(|| (near.rotation * Vec3::Y).as_dvec3());
    let look = Transform::default()
        .looking_to(-up.as_vec3(), level.as_vec3())
        .rotation;
    Transform {
        translation: eye.as_vec3(),
        rotation: near.rotation.slerp(look, down),
        scale: near.scale,
    }
}

/// Where a tool puts its camera to see all of a planet, from over the
/// place it is near now.
pub fn over_all(live: &Live, near: Vec3, fov: f32) -> Transform {
    let up = live.local(near).try_normalize().unwrap_or(DVec3::Y);
    let at = live.scene(up * whole(live, fov));
    let middle = live.frame.at.as_vec3();
    let north = (live.frame.turn * DVec3::Y).as_vec3();
    let side = (at - middle).normalize_or(Vec3::Y);
    let north = if north.dot(side).abs() > 0.99 {
        side.any_orthonormal_vector()
    } else {
        north
    };
    Transform::from_translation(at).looking_at(middle, north)
}

/// Round the planet and not through it.
pub fn glide(live: &Live, a: &Transform, b: &Transform, t: f32) -> Transform {
    let middle = live.frame.at.as_vec3();
    let (p, q) = (a.translation - middle, b.translation - middle);
    let way = Quat::IDENTITY.slerp(Quat::from_rotation_arc(p.normalize(), q.normalize()), t);
    let ground = live.ground.radius() as f32;
    let (low, high) = (
        (p.length() - ground).max(1.0),
        (q.length() - ground).max(1.0),
    );
    let far = ground + low * (high / low).powf(t);
    Transform {
        translation: middle + way * p.normalize() * far,
        rotation: a.rotation.slerp(b.rotation, t),
        scale: Vec3::ONE,
    }
}

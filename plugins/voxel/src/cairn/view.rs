//! Keep look input on the game's camera. Add the helm heading and the boom
//! after the runtime has placed the eye, before transforms propagate.
use super::*;
use blockloom_engine::bevy::prelude::{EulerRot, Projection, Quat, Transform, Vec3};

#[derive(Default)]
pub(super) struct Modes {
    pub walking: bool,
    pub piloting: bool,
}

#[derive(Clone, Copy, Default)]
struct Frame {
    active: bool,
    heading: Option<f32>,
    outside: bool,
    ship: Option<ShipView>,
    clearance: f32,
    height: f32,
    airborne: bool,
}

#[derive(Clone, Copy)]
pub(super) struct ShipView {
    pub previous: Vec3,
    pub current: Vec3,
    pub previous_yaw: f32,
    pub radius: f32,
}

thread_local! {
    static FRAME: Cell<Frame> = Cell::new(Frame::default());
}

#[derive(Default)]
pub(super) struct CameraRig {
    yaw_offset: f32,
    heading: Option<f32>,
}
pub(super) struct Body {
    pub feet: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub crouch: f32,
    pub airborne: bool,
}
const SHOULDER: Vec3 = Vec3::new(0.78, 0.23, 0.);
const BOOM: Vec3 = Vec3::new(SHOULDER.x, SHOULDER.y, 4.1);

fn clearance(game: &Game, w: &World, dir: Vec3) -> f32 {
    let mut eye = Vec3::from(game.motion.camera_anchor(game.slot.position));
    eye.y += 0.68;
    let right = dir.cross(Vec3::Y).normalize_or_zero();
    let up = right.cross(dir);
    let back = right * BOOM.x + up * BOOM.y - dir * BOOM.z;
    let ray = back.normalize_or_zero().to_array();
    let mut distance = back.length();
    for margin in [Vec3::ZERO, right, -right, up, -up] {
        let start = eye + margin * 0.16;
        let origin = (start - Vec3::from(w.origin)).to_array();
        if let Some(hit) = crate::ray::cast_shifted(game.slot.shift, &w.grid, origin, ray, distance)
        {
            distance = hit.distance;
        }
        if let Some(t) = game.fleet.pick(start.to_array(), ray, distance, None) {
            distance = t.hit.distance;
        }
    }
    if distance < 1.3 {
        0.
    } else {
        ((distance - 0.22) / BOOM.length()).clamp(0., 1.)
    }
}

impl Game {
    pub(super) fn update_view(&self, s: &Sensors, w: &World) {
        let heading = self.fleet.helm_yaw();
        let active = self.active.is_some();
        let outside = active
            && if heading.is_some() {
                self.views.piloting
            } else {
                self.views.walking
            };
        let mut ship = self.fleet.framing();
        if self.screen != Screen::Game
            && let Some(s) = &mut ship
        {
            s.previous = s.current;
            s.previous_yaw = heading.unwrap_or_default();
        }
        let clearance = if outside && ship.is_none() {
            clearance(self, w, s.camera.forward.into())
        } else {
            0.
        };
        FRAME.set(Frame {
            active,
            heading,
            outside,
            ship,
            clearance,
            height: self.motion.height(),
            airborne: heading.is_none() && (self.slot.flying || !self.motion.grounded()),
        });
    }
}

pub(super) fn shoulder(dir: [f32; 3]) -> [f32; 3] {
    let dir = Vec3::from(dir);
    let right = dir.cross(Vec3::Y).normalize_or_zero();
    ((right * SHOULDER.x + right.cross(dir) * SHOULDER.y) * FRAME.get().clearance).to_array()
}

impl CameraRig {
    pub(super) fn place(
        &mut self,
        eye: &mut Transform,
        projection: &Projection,
        alpha: f32,
    ) -> Option<Body> {
        let frame = FRAME.get();
        if !frame.active {
            *self = Self::default();
            return None;
        }
        let (raw, pitch, _) = eye.rotation.to_euler(EulerRot::YXZ);
        // Follow the same two fixed poses as the mesh, except across teleports.
        let blend = frame
            .ship
            .filter(|s| s.previous.distance_squared(s.current) <= 25.);
        let heading = frame.heading.map(|yaw| {
            let Some(ship) = blend else { return yaw };
            let delta = yaw - ship.previous_yaw;
            yaw - delta.sin().atan2(delta.cos()) * (1. - alpha)
        });
        if let Some(yaw) = heading {
            self.yaw_offset = match self.heading {
                Some(old) => self.yaw_offset + yaw - old,
                None => yaw - raw,
            };
            self.yaw_offset = self.yaw_offset.rem_euclid(std::f32::consts::TAU);
        }
        self.heading = heading;
        eye.rotation = Quat::from_rotation_y(self.yaw_offset) * eye.rotation;
        if !frame.outside {
            return None;
        }
        let body = Body {
            feet: eye.translation - Vec3::Y * (frame.height - 0.22),
            yaw: heading.unwrap_or(raw + self.yaw_offset),
            pitch,
            crouch: ((1.8 - frame.height) / 0.6).clamp(0., 1.),
            airborne: frame.airborne,
        };
        if let Some(ship) = frame.ship {
            let center = blend.map_or(ship.current, |s| s.previous.lerp(s.current, alpha));
            let radius = ship.radius;
            let half = match projection {
                Projection::Perspective(p) => {
                    let v = p.fov * 0.5;
                    v.min((v.tan() * p.aspect_ratio).atan())
                }
                _ => 0.55,
            };
            let distance = (radius * 1.12 / half.sin().max(0.1)).max(52.);
            eye.translation = center - eye.forward().as_vec3() * distance;
        } else if frame.clearance > 0. {
            eye.translation += eye.rotation * BOOM * frame.clearance;
        } else {
            return None;
        }
        Some(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_engine::bevy::prelude::PerspectiveProjection;

    #[test]
    fn wide_view_fits_the_hull_and_keeps_mouse_look_through_turns() {
        let mut rig = CameraRig::default();
        let radius = 24.;
        let center = Vec3::new(8., 1500., -20.);
        let half = 0.5f32;
        let lens = Projection::Perspective(PerspectiveProjection {
            fov: half * 2.,
            aspect_ratio: 0.7,
            ..Default::default()
        });
        let view = |angle: f32| Transform::from_rotation(Quat::from_rotation_y(angle));
        let mut first = view(-1.);
        let mut frame = Frame {
            active: true,
            heading: Some(2.),
            ship: Some(ShipView {
                current: center,
                previous: center,
                radius,
                previous_yaw: 2.,
            }),
            outside: true,
            height: 1.8,
            ..Default::default()
        };
        FRAME.set(frame);
        rig.place(&mut first, &lens, 1.).unwrap();
        let diff = center - first.translation;
        assert!(
            diff.normalize()
                .dot(Quat::from_rotation_y(2.) * Vec3::NEG_Z)
                > 0.999
        );
        assert!(diff.length() * (half.tan() * 0.7).atan().sin() > radius);
        frame.heading = Some(2.5);
        FRAME.set(frame);
        let mut second = view(-0.7);
        rig.place(&mut second, &lens, 1.).unwrap();
        assert!(second.rotation.angle_between(Quat::from_rotation_y(2.8)) < 0.001);
        frame.outside = false;
        FRAME.set(frame);
        let mut close = view(-0.7);
        assert!(rig.place(&mut close, &lens, 1.).is_none());
        assert_eq!(close.translation, Vec3::ZERO);
        assert!(second.rotation.angle_between(close.rotation) < 0.001);
    }

    #[test]
    fn chase_tracks_rendered_motion_and_crosses_the_yaw_wrap_once() {
        let mut rig = CameraRig::default();
        let lens = Projection::Perspective(PerspectiveProjection::default());
        let mut ship = ShipView {
            previous: Vec3::ZERO,
            current: Vec3::X * 2.,
            previous_yaw: std::f32::consts::TAU - 0.1,
            radius: 8.,
        };
        let mut render = |ship, alpha| {
            FRAME.set(Frame {
                active: true,
                heading: Some(0.1),
                ship: Some(ship),
                outside: true,
                ..Default::default()
            });
            let mut eye = Transform::IDENTITY;
            rig.place(&mut eye, &lens, alpha).unwrap();
            (eye.translation + eye.forward() * 52., eye.rotation)
        };
        for fraction in [0.25, 0.5, 0.5, 0.9] {
            let (center, turn) = render(ship, fraction);
            assert!(center.distance(Vec3::X * 2. * fraction) < 0.001);
            let expected = Quat::from_rotation_y(0.2 * fraction - 0.1);
            assert!((turn * Vec3::Z).distance(expected * Vec3::Z) < 0.001);
        }
        ship.current = Vec3::X * 500.;
        assert!(render(ship, 0.).0.distance(ship.current) < 0.001);
    }

    #[test]
    fn shoulder_aim_stays_on_screen_and_a_wall_pulls_the_view_in() {
        let mut game = Game::default();
        game.slot.position = [10.5, 820., 10.5];
        let mut w = World::new(&crate::Settings {
            size: [32., 1024., 32.],
            streamed: true,
            ..Default::default()
        })
        .unwrap();
        let dir = Vec3::NEG_Z;
        let open = clearance(&game, &w, dir);
        assert!(open > 0.9);
        w.grid.set([10, 820, 12], 1);
        assert!(clearance(&game, &w, dir) < 0.4);
        FRAME.set(Frame {
            active: true,
            outside: true,
            clearance: open,
            height: 1.8,
            ..Default::default()
        });
        let mut eye = Transform::IDENTITY;
        let mut rig = CameraRig::default();
        rig.place(&mut eye, &Projection::Perspective(Default::default()), 1.)
            .unwrap();
        let hit = Vec3::from(shoulder(dir.to_array())) + dir * 5.;
        assert!(eye.forward().dot((hit - eye.translation).normalize()) > 0.99999);
    }
}

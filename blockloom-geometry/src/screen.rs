//! How far an error can show on a screen, at most.
//!
//! A distance alone isn't enough: a model scaled more one way than another,
//! a wide lens and a surface close to the eye all make an error bigger than
//! "error over distance" says. What is answered here is a bound, and close to
//! the eye, where there is none, it says so.

use glam::{Affine3A, DVec3, Mat3A, Vec3};

/// A camera, in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub eye: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub forward: Vec3,
    pub lens: Lens,
    pub near: f32,
    pub far: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lens {
    /// The slopes of the sides of the picture, and its height in pixels.
    Perspective { right: f32, up: f32, pixels: f32 },
    /// Half the size of the picture in the world, and its height in pixels.
    Flat { right: f32, up: f32, pixels: f32 },
}

/// A ball in the world, and how big lengths inside it can get.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ball {
    pub centre: Vec3,
    pub radius: f32,
}

/// The most any length grows under `m`: its largest singular value, from the
/// largest eigenvalue of `mᵀm`, or a safe bound over it.
pub fn stretch(m: Mat3A) -> f32 {
    let square = m.transpose() * m;
    // Both bound the largest eigenvalue from above.
    let rows = (0..3)
        .map(|i| square.row(i).abs().element_sum())
        .fold(0.0, f32::max);
    let all = square.x_axis.x + square.y_axis.y + square.z_axis.z;
    rows.min(all).sqrt() * 1.000_001
}

/// A model where it stands.
#[derive(Clone, Copy, Debug)]
pub struct Stand {
    pub to_world: Affine3A,
    pub stretch: f32,
}

impl Stand {
    pub fn new(to_world: Affine3A) -> Self {
        Self {
            to_world,
            stretch: stretch(to_world.matrix3),
        }
    }

    pub fn ball(&self, centre: DVec3, radius: f64) -> Ball {
        Ball {
            centre: self.to_world.transform_point3(centre.as_vec3()),
            radius: radius as f32 * self.stretch * 1.000_01,
        }
    }
}

impl View {
    /// Whether any of `ball` can be in the picture.
    pub fn sees(&self, ball: &Ball) -> bool {
        let at = ball.centre - self.eye;
        let (x, y, z) = (
            at.dot(self.right).abs(),
            at.dot(self.up).abs(),
            at.dot(self.forward),
        );
        let r = ball.radius;
        if z + r < self.near || z - r > self.far {
            return false;
        }
        match self.lens {
            Lens::Perspective { right, up, .. } => {
                let inside =
                    |side: f32, slope: f32| side - z * slope <= r * (1.0 + slope * slope).sqrt();
                inside(x, right) && inside(y, up)
            }
            Lens::Flat { right, up, .. } => x - r <= right && y - r <= up,
        }
    }

    /// Whether the shadow of `ball` can be in the picture, with the light going
    /// along `way` and nothing past its end counting.
    pub fn sees_shadow(&self, ball: &Ball, way: Vec3) -> bool {
        // Everything the ball passes through is between its two ends, so what
        // one side of the picture keeps both of them out of, it is out of.
        let ends = [ball.centre, ball.centre + way].map(|p| {
            let at = p - self.eye;
            [self.right, self.up, self.forward].map(|axis| at.dot(axis))
        });
        let r = ball.radius;
        let any = |inside: &dyn Fn([f32; 3]) -> bool| ends.iter().any(|end| inside(*end));
        if !any(&|[_, _, z]| z + r >= self.near) || !any(&|[_, _, z]| z - r <= self.far) {
            return false;
        }
        let (right, up, slant) = match self.lens {
            Lens::Perspective { right, up, .. } => (right, up, true),
            Lens::Flat { right, up, .. } => (right, up, false),
        };
        [(0, right), (1, up)].into_iter().all(|(axis, side)| {
            [1.0, -1.0].into_iter().all(|sign| {
                any(&|end| {
                    let off = end[axis] * sign;
                    match slant {
                        true => off - end[2] * side <= r * (1.0 + side * side).sqrt(),
                        false => off - r <= side,
                    }
                })
            })
        })
    }

    /// The most pixels anything inside `ball` and in the picture moves when it
    /// is moved by `error` in the world. Infinite when the ball is so close
    /// that there is no such bound.
    pub fn pixels(&self, ball: &Ball, error: f32) -> f32 {
        match self.lens {
            Lens::Perspective { right, up, pixels } => {
                let focal = pixels * 0.5 / up;
                let depth = (ball.centre - self.eye).dot(self.forward) - ball.radius;
                // The path from a point to where it moved stays in front.
                let closest = depth - error;
                if !(closest > self.near * 0.5 && closest > 0.0) {
                    return f32::INFINITY;
                }
                let slope = (right * right + up * up).sqrt();
                let side = {
                    let at = ball.centre - self.eye;
                    let off = (at.dot(self.right).powi(2) + at.dot(self.up).powi(2)).sqrt();
                    ((off + ball.radius + error) / closest).min((slope * depth + error) / closest)
                };
                focal * error * (1.0 + side * side).sqrt() / closest
            }
            Lens::Flat { up, pixels, .. } => error * pixels * 0.5 / up,
        }
    }

    /// The same were the camera turned to look straight at it: for what is
    /// behind the camera and may not be for long.
    pub fn pixels_if_faced(&self, ball: &Ball, error: f32) -> f32 {
        match self.lens {
            Lens::Perspective { up, pixels, .. } => {
                let gap = (ball.centre - self.eye).length() - ball.radius - error;
                if gap <= self.near.max(1e-6) {
                    return f32::INFINITY;
                }
                pixels * 0.5 / up * error / gap
            }
            Lens::Flat { .. } => self.pixels(ball, error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dice(u64);

    impl Dice {
        fn next(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            ((self.0 >> 40) as f32) / (1u64 << 24) as f32
        }

        fn way(&mut self) -> Vec3 {
            loop {
                let v = Vec3::new(self.next(), self.next(), self.next()) * 2.0 - 1.0;
                if v.length() <= 1.0 {
                    return v;
                }
            }
        }
    }

    fn view(dice: &mut Dice, flat: bool) -> View {
        let forward = (dice.way() + Vec3::splat(1e-4)).normalize();
        let right = forward.cross(Vec3::new(0.3, 1.0, 0.1)).normalize();
        let up = right.cross(forward);
        let lens = match flat {
            false => Lens::Perspective {
                right: 1.2,
                up: 0.7,
                pixels: 1080.0,
            },
            true => Lens::Flat {
                right: 8.0,
                up: 5.0,
                pixels: 1080.0,
            },
        };
        View {
            eye: dice.way() * 5.0,
            right,
            up,
            forward,
            lens,
            near: 0.05,
            far: 1e5,
        }
    }

    fn project(view: &View, p: Vec3) -> Option<(f32, f32)> {
        let at = p - view.eye;
        let z = at.dot(view.forward);
        let (x, y) = (at.dot(view.right), at.dot(view.up));
        match view.lens {
            Lens::Perspective { up, pixels, .. } => {
                (z > view.near).then(|| (x / z * pixels * 0.5 / up, y / z * pixels * 0.5 / up))
            }
            Lens::Flat { up, pixels, .. } => Some((x * pixels * 0.5 / up, y * pixels * 0.5 / up)),
        }
    }

    #[test]
    fn nothing_in_the_picture_moves_more_than_the_bound() {
        let mut dice = Dice(7);
        let (mut tried, mut tight, mut naive_wrong) = (0, 0.0f32, 0);
        for round in 0..4000 {
            let view = view(&mut dice, round % 5 == 0);
            let shape = Mat3A::from_cols(
                (dice.way() * 3.0).into(),
                (dice.way() * 0.5).into(),
                (dice.way() * 2.0).into(),
            );
            let stand = Stand::new(Affine3A {
                matrix3: shape,
                translation: (dice.way() * 30.0).into(),
            });
            let (centre, radius) = (dice.way().as_dvec3(), 0.1 + dice.next() as f64);
            let ball = stand.ball(centre, radius);
            let error = dice.next() * 0.2;
            let bound = view.pixels(&ball, error * stand.stretch);
            for _ in 0..40 {
                let p = centre.as_vec3() + dice.way() * radius as f32;
                let q = p + dice.way().normalize_or(Vec3::X) * error;
                let (p, q) = (
                    stand.to_world.transform_point3(p),
                    stand.to_world.transform_point3(q),
                );
                let one = Ball {
                    centre: p,
                    radius: 0.0,
                };
                if !view.sees(&one) {
                    continue;
                }
                assert!(view.sees(&ball), "a ball holds what is in it");
                let Some((a, b)) = project(&view, p).zip(project(&view, q)) else {
                    assert!(bound.is_infinite());
                    continue;
                };
                let moved = ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
                assert!(moved <= bound * 1.001 + 0.01, "{moved} over {bound}");
                tried += 1;
                tight = tight.max(moved / bound);
                // What "error over distance", without the scale, would say.
                let plain = 1080.0 * 0.5 / 0.7 * error / (ball.centre - view.eye).length();
                naive_wrong += (moved > plain * 1.01) as usize;
            }
        }
        assert!(tried > 5000, "{tried}");
        assert!(tight > 0.5, "the bound isn't wildly loose: {tight}");
        assert!(
            naive_wrong > 100,
            "the plain estimate falls short: {naive_wrong}"
        );
    }

    #[test]
    fn a_shadow_in_the_picture_is_never_missed() {
        let mut dice = Dice(11);
        let (mut seen, mut passed) = (0, 0);
        for round in 0..20_000 {
            let view = view(&mut dice, round % 5 == 0);
            let ball = Ball {
                centre: dice.way() * 60.0,
                radius: 0.1 + dice.next() * 2.0,
            };
            let way = dice.way() * 80.0;
            let told = view.sees_shadow(&ball, way);
            passed += !told as usize;
            let falls = (0..=20).any(|i| {
                let on = ball.centre + way * (i as f32 / 20.0);
                view.sees(&Ball { centre: on, ..ball })
            });
            seen += falls as usize;
            assert!(told || !falls);
        }
        assert!(seen > 1000 && passed > 5000, "{seen} {passed}");
    }

    #[test]
    fn close_up_there_is_no_bound() {
        let mut dice = Dice(3);
        let view = view(&mut dice, false);
        let ball = Ball {
            centre: view.eye + view.forward,
            radius: 1.5,
        };
        assert!(view.pixels(&ball, 1e-6).is_infinite());
    }
}

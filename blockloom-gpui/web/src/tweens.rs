//! The scale, rotation and color tweens, stepped as the desktop steps them:
//! eased from where the actor stands when the block runs to the target, and
//! a color tween eases out of whatever color is showing.

use blockloom_core::animation::TweenEasing;
use blockloom_core::project::Actor;
use blockloom_core::scene::Axis;

struct Tween {
    from: f32,
    to: f32,
    elapsed: f32,
    duration: f32,
    easing: TweenEasing,
}

impl Tween {
    /// Steps by `dt` and answers the eased value and whether it arrived.
    fn step(&mut self, dt: f32) -> (f32, bool) {
        self.elapsed += dt;
        let linear = (self.elapsed / self.duration.max(1e-6)).clamp(0., 1.);
        (
            self.from + (self.to - self.from) * self.easing.apply(linear),
            linear >= 1.,
        )
    }
}

struct ColorTween {
    /// Filled on the first step from the color showing then.
    from: Option<[f32; 4]>,
    to: [f32; 4],
    elapsed: f32,
    duration: f32,
    easing: TweenEasing,
}

#[derive(Default)]
pub struct Tweens {
    scale: Option<Tween>,
    rotation: Option<(Axis, Tween)>,
    color: Option<ColorTween>,
}

impl Tweens {
    pub fn active(&self) -> bool {
        self.scale.is_some() || self.rotation.is_some() || self.color.is_some()
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    pub fn scale(&mut self, a: &mut Actor, factor: f32, seconds: f32, easing: TweenEasing) {
        let to = factor.max(0.);
        let p = a.components.placement_mut();
        self.scale = if seconds <= 0. {
            p.scale = to;
            None
        } else {
            Some(Tween {
                from: p.scale,
                to,
                elapsed: 0.,
                duration: seconds,
                easing,
            })
        };
    }

    pub fn rotation(
        &mut self,
        a: &mut Actor,
        axis: Axis,
        degrees: f32,
        seconds: f32,
        easing: TweenEasing,
    ) {
        let p = a.components.placement_mut();
        self.rotation = if seconds <= 0. {
            p.rotation[axis.index()] = degrees;
            None
        } else {
            let from = p.rotation[axis.index()];
            Some((
                axis,
                Tween {
                    from,
                    to: degrees,
                    elapsed: 0.,
                    duration: seconds,
                    easing,
                },
            ))
        };
    }

    pub fn color(&mut self, color: &str, seconds: f32, easing: TweenEasing) {
        // An instant tween still paints once, from the stepper, as desktop.
        let instant = seconds <= 0.;
        self.color = Some(ColorTween {
            from: None,
            to: rgba(color),
            elapsed: if instant { 1. } else { 0. },
            duration: if instant { 1. } else { seconds },
            easing,
        });
    }

    /// Advances every tween by `dt`, writing the actor's scale, rotation and
    /// color, and drops the ones that arrived.
    pub fn step(&mut self, a: &mut Actor, dt: f32) {
        let p = a.components.placement_mut();
        if let Some(tween) = &mut self.scale {
            let (value, done) = tween.step(dt);
            p.scale = value.max(0.);
            if done {
                self.scale = None;
            }
        }
        if let Some((axis, tween)) = &mut self.rotation {
            let (value, done) = tween.step(dt);
            p.rotation[axis.index()] = value;
            if done {
                self.rotation = None;
            }
        }
        if let Some(tween) = &mut self.color {
            let Some(mut visual) = a.visual().cloned() else {
                self.color = None;
                return;
            };
            let from = *tween
                .from
                .get_or_insert_with(|| visual.color().map_or([1.; 4], rgba));
            tween.elapsed += dt;
            let linear = (tween.elapsed / tween.duration.max(1e-6)).clamp(0., 1.);
            let t = tween.easing.apply(linear);
            let mixed: [f32; 4] = std::array::from_fn(|i| from[i] + (tween.to[i] - from[i]) * t);
            visual.set_color(hex(mixed));
            a.components.set_visual(visual);
            if linear >= 1. {
                self.color = None;
            }
        }
    }
}

/// `#RGB`, `#RGBA`, `#RRGGBB` or `#RRGGBBAA`, as the desktop reads a color;
/// anything else reads as magenta, as it does there.
fn rgba(text: &str) -> [f32; 4] {
    let digits = text.strip_prefix('#').unwrap_or(text);
    let nibbles: Option<Vec<u8>> = digits
        .chars()
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect();
    let bytes: Option<Vec<u8>> = nibbles.and_then(|n| match n.len() {
        3 | 4 => Some(n.iter().map(|d| d * 17).collect()),
        6 | 8 => Some(n.chunks(2).map(|p| p[0] * 16 + p[1]).collect()),
        _ => None,
    });
    match bytes {
        Some(b) => std::array::from_fn(|i| b.get(i).map_or(1., |v| f32::from(*v) / 255.)),
        None => [1., 0., 1., 1.],
    }
}

fn hex(c: [f32; 4]) -> String {
    let [r, g, b, a] = c.map(|v| (v.clamp(0., 1.) * 255.).round() as u8);
    if a == 255 {
        format!("#{r:02X}{g:02X}{b:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    }
}

//! Motion: the document's keyed animations, which write properties through
//! the same `set` blocks use, and a widget's `transition`, which eases its
//! fill and grows or shrinks it in and out of view. Animations live on the
//! screen model; transitions are a pass over the draw list, since they only
//! change how a frame looks, not where anything is laid out.

use crate::frame::{Draw, DrawList};
use crate::layout::Part;
use crate::paint::Rgba;
use crate::tree::Screen;
use blockloom_core::ui::{UiAnimation, UiKeyValue, UiProp};
use blockloom_core::value::Evaluated;
use std::collections::HashMap;

/// Where `time` falls in an animation, and whether it is still running:
/// wrapped when it loops, held at the end otherwise.
pub fn position_in(animation: &UiAnimation, time: f32) -> (f32, bool) {
    if animation.looping {
        (time % animation.duration, true)
    } else if time >= animation.duration {
        (animation.duration, false)
    } else {
        (time, true)
    }
}

/// What each of an animation's tracks holds at `at`.
pub fn sample(animation: &UiAnimation, at: f32) -> Vec<(String, UiProp, Evaluated)> {
    animation
        .tracks
        .iter()
        .filter_map(|track| {
            let value = match track.sample(at)? {
                UiKeyValue::Number(n) => Evaluated::Number(n),
                UiKeyValue::Color(c) => Evaluated::Text(c),
            };
            Some((track.widget.clone(), track.property, value))
        })
        .collect()
}

impl Screen {
    /// Starts a document animation over, or ignores a name nothing has.
    pub fn play_animation(&mut self, name: &str) {
        if !self.document().animations.contains_key(name) {
            return;
        }
        self.playing.retain(|(n, _)| n != name);
        self.playing.push((name.to_string(), 0.));
    }

    /// Stops one where it stands; what it set stays set.
    pub fn stop_animation(&mut self, name: &str) {
        self.playing.retain(|(n, _)| n != name);
    }

    pub fn animating(&self) -> bool {
        !self.playing.is_empty()
    }

    /// Writes what an animation holds at `time`, for the designer's scrubber.
    pub fn sample_animation(&mut self, name: &str, time: f32) {
        let Some(animation) = self.document().animations.get(name) else {
            return;
        };
        let writes = sample(animation, position_in(animation, time).0);
        for (id, prop, value) in writes {
            self.set(&id, prop, &value);
        }
    }

    /// Advances every running animation by `dt` seconds and writes what its
    /// tracks sample to. Runs on the wall clock, so a paused world still
    /// animates its menus.
    pub fn step_animations(&mut self, dt: f32) {
        let mut writes = Vec::new();
        let mut playing = std::mem::take(&mut self.playing);
        let animations = &self.document().animations;
        playing.retain_mut(|(name, time)| {
            let Some(animation) = animations.get(name) else {
                return false;
            };
            *time += dt.max(0.);
            let (at, running) = position_in(animation, *time);
            writes.extend(sample(animation, at));
            running
        });
        self.playing = playing;
        for (id, prop, value) in writes {
            self.set(&id, prop, &value);
        }
    }
}

/// The player's transition curve.
fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

#[derive(Debug, Clone)]
struct Tween {
    from: Rgba,
    to: Rgba,
    elapsed: f32,
    duration: f32,
    /// Growing in, shrinking out, or neither.
    grow: Option<bool>,
}

impl Tween {
    fn t(&self) -> f32 {
        ease(self.elapsed / self.duration.max(0.001))
    }
}

/// The transitions running on one screen's draw lists, frame to frame. The
/// host keeps one beside its `Screen` and runs each fresh list through
/// [`Motion::apply`].
#[derive(Debug, Default)]
pub struct Motion {
    tweens: HashMap<String, Tween>,
    /// The fill each transitioning widget showed last frame.
    shown: HashMap<String, Rgba>,
    /// The last draws of each transitioning widget, kept so one that just
    /// went out of view can shrink away.
    last: HashMap<String, (Vec<Draw>, [f32; 2])>,
    /// Transitioning widgets seen out of view, which grow when they return.
    gone: std::collections::HashSet<String>,
}

impl Motion {
    pub fn running(&self) -> bool {
        !self.tweens.is_empty()
    }

    /// Eases this frame's list `dt` seconds on from the last one.
    pub fn apply(&mut self, screen: &Screen, list: &mut DrawList, dt: f32) {
        let mut leaving: Vec<Draw> = Vec::new();
        for id in screen.ids() {
            let Some(node) = screen.get(id) else {
                continue;
            };
            if node.transition <= 0. {
                self.tweens.remove(id);
                self.shown.remove(id);
                self.last.remove(id);
                self.gone.remove(id);
                continue;
            }
            let span = list.spans.get(id).cloned();
            let was = self.last.contains_key(id);
            match (&span, was) {
                (Some(span), _) => {
                    let target = span.own.and_then(|i| match &list.items[i] {
                        Draw::Rect { color, .. } => Some(*color),
                        _ => None,
                    });
                    let current = self.tweens.get(id).map(|t| mix(t.from, t.to, t.t()));
                    let before = current.or_else(|| self.shown.get(id).copied());
                    let came_in = !was && self.gone.remove(id);
                    if let Some(target) = target {
                        let retarget = self.tweens.get(id).is_none_or(|t| t.to != target);
                        if came_in || (retarget && before.is_some_and(|b| b != target)) {
                            self.tweens.insert(
                                id.clone(),
                                Tween {
                                    from: before.unwrap_or(target),
                                    to: target,
                                    elapsed: 0.,
                                    duration: node.transition,
                                    grow: came_in.then_some(true),
                                },
                            );
                        }
                    }
                }
                (None, true) => {
                    if self.tweens.get(id).is_none_or(|t| t.grow != Some(false)) {
                        let colour = self.shown.get(id).copied().unwrap_or([0.; 4]);
                        self.tweens.insert(
                            id.clone(),
                            Tween {
                                from: colour,
                                to: colour,
                                elapsed: 0.,
                                duration: node.transition,
                                grow: Some(false),
                            },
                        );
                    }
                }
                (None, false) => {
                    self.gone.insert(id.clone());
                }
            }
            let Some(tween) = self.tweens.get_mut(id) else {
                if let Some(span) = &span {
                    self.remember(id, list, span);
                }
                continue;
            };
            tween.elapsed += dt.max(0.);
            let t = tween.t();
            let done = tween.elapsed >= tween.duration;
            let colour = mix(tween.from, tween.to, t);
            let grow = tween.grow;
            match &span {
                Some(span) => {
                    if let Some(Draw::Rect { color, .. }) = span.own.map(|i| &mut list.items[i]) {
                        *color = colour;
                    }
                    if grow == Some(true) {
                        scale(
                            &mut list.items[span.range.clone()],
                            span.centre,
                            t.max(0.001),
                        );
                    }
                    self.remember(id, list, span);
                }
                None => {
                    if !done && let Some((draws, centre)) = self.last.get(id) {
                        let mut draws = draws.clone();
                        scale(&mut draws, *centre, (1. - t).max(0.001));
                        leaving.extend(draws);
                    }
                    if done {
                        self.last.remove(id);
                        self.shown.remove(id);
                        self.gone.insert(id.clone());
                    }
                }
            }
            if done {
                self.tweens.remove(id);
            }
        }
        list.items.extend(leaving);
    }

    fn remember(&mut self, id: &str, list: &DrawList, span: &crate::frame::Span) {
        self.last.insert(
            id.to_string(),
            (list.items[span.range.clone()].to_vec(), span.centre),
        );
        let fill = match span.own.map(|i| &list.items[i]) {
            Some(Draw::Rect { color, .. }) => *color,
            _ => [0.; 4],
        };
        self.shown.insert(id.to_string(), fill);
    }
}

/// Scales draws about a point on screen, as the player scales a node's
/// transform about its centre.
fn scale(draws: &mut [Draw], [cx, cy]: [f32; 2], s: f32) {
    let about = |part: &mut Part| {
        let m = &mut part.transform;
        for v in m.iter_mut().take(4) {
            *v *= s;
        }
        m[4] = cx + (m[4] - cx) * s;
        m[5] = cy + (m[5] - cy) * s;
    };
    for draw in draws {
        match draw {
            Draw::Rect { at, .. } | Draw::Image { at, .. } | Draw::Text { at, .. } => about(at),
            Draw::Clip { rect, .. } => {
                let [x, y, w, h] = *rect;
                *rect = [cx + (x - cx) * s, cy + (y - cy) * s, w * s, h * s];
            }
            Draw::Unclip => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curve_is_the_players_smoothstep() {
        assert_eq!(ease(0.), 0.);
        assert_eq!(ease(0.5), 0.5);
        assert_eq!(ease(2.), 1.);
    }

    #[test]
    fn scaling_keeps_the_centre_where_it_is() {
        let mut draws = vec![Draw::Clip {
            rect: [90., 40., 20., 20.],
            x: false,
            y: true,
        }];
        scale(&mut draws, [100., 50.], 0.5);
        assert_eq!(
            draws[0],
            Draw::Clip {
                rect: [95., 45., 10., 10.],
                x: false,
                y: true
            }
        );
    }
}

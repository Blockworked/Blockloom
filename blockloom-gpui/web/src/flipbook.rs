//! Fixed-tick playback of the desktop Animation component.
use super::skeleton::{Pose, Rigs, Skeleton};
use blockloom_core::{
    animation::{AnimationClip, AnimationSpec, AnimationState, LoopMode, TransitionInputs},
    physics::motor,
    project::Actor,
    vm::{Event, Vm},
};
use std::rc::Rc;

// The host validates the project too. Bound the work of a direct Preview call.
pub(super) fn within_limits(spec: &AnimationSpec) -> bool {
    spec.clips.len() <= 16
        && spec.states.len() <= 16
        && spec.states.iter().all(|s| {
            s.transitions.len() <= 16 && s.blend.as_ref().is_none_or(|b| b.points.len() <= 16)
        })
        && spec.clips.iter().all(|c| {
            ((c.is_timed() && (0.001..=60.).contains(&c.seconds))
                || c.sheet.as_ref().is_some_and(|s| {
                    (1..=256).contains(&s.columns)
                        && (1..=256).contains(&s.rows)
                        && (1..=128).contains(&s.count)
                        && !s.is_empty()
                }))
                && c.markers.len() <= 128
                && (0.1..=60.).contains(&c.fps)
                && c.durations
                    .iter()
                    .all(|&d| d == 0. || (0.016..=60.).contains(&d))
        })
}

// Timed model tracks already carry their exact length. Summing thousands of
// virtual frames for each blend point both costs time and drifts at the seam.
fn duration(c: &AnimationClip) -> f32 {
    if c.is_timed() {
        c.seconds
    } else {
        c.duration()
    }
}

#[derive(Default)]
struct Mix {
    phase: f32,
    cycle: f32,
    weights: Vec<(usize, f32)>,
}

impl Mix {
    fn time(&self, spec: &AnimationSpec, index: usize, elapsed: f32) -> f32 {
        if self.weights.is_empty() {
            elapsed
        } else {
            self.phase * duration(&spec.clips[index])
        }
    }

    fn append<'a>(
        &self,
        out: &mut Vec<(&'a str, f32, f32)>,
        spec: &'a AnimationSpec,
        index: usize,
        elapsed: f32,
        opacity: f32,
    ) {
        let mut add = |i: usize, w: f32| {
            let clip = &spec.clips[i];
            let time = self.time(spec, i, elapsed);
            out.push((clip.rig_name(), clip.local_time(time), w * opacity));
        };
        if self.weights.is_empty() {
            add(index, 1.)
        } else {
            for &(i, w) in &self.weights {
                add(i, w);
            }
        }
    }
}

struct Fade {
    mix: Mix,
    index: usize,
    elapsed: f32,
    speed: f32,
    left: f32,
    total: f32,
}

#[derive(Default)]
pub(super) struct Player {
    pub index: Option<usize>,
    pub frame: usize,
    pub playing: bool,
    state: String,
    speed: f32,
    elapsed: f32,
    last: Option<u64>,
    ended: bool,
    root_motion: bool,
    triggers: Vec<String>,
    fade: Option<Fade>,
    mix: Mix,
    rig: Option<Rc<Skeleton>>,
}

impl Player {
    pub fn boot(actor: &Actor, rigs: &Rigs) -> Self {
        let mut player = Self::default();
        if let Some(spec) = actor.components.animation() {
            player.rig = rigs.get(&spec.rig).cloned();
            if !spec.initial.is_empty() {
                player.play(spec, &spec.initial, 1.);
            } else if spec.states.is_empty()
                && let Some(first) = spec.clips.first()
            {
                // Legacy web sheets autoplay without a state machine.
                player.play(spec, &first.name, 1.);
            }
        }
        player
    }

    pub fn play(&mut self, spec: &AnimationSpec, name: &str, speed: f32) {
        let state = spec.state_for(name);
        self.start(spec, state, name, speed, spec.crossfade);
    }

    fn start(
        &mut self,
        spec: &AnimationSpec,
        state: Option<&AnimationState>,
        name: &str,
        speed: f32,
        blend: f32,
    ) {
        let clip = state.map_or(name, |s| &s.clip).trim();
        let Some(index) = spec
            .clips
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(clip))
        else {
            return;
        };
        let mix = std::mem::take(&mut self.mix);
        self.fade = self.index.filter(|_| blend > 0.).map(|index| Fade {
            mix,
            index,
            elapsed: self.elapsed,
            speed: self.speed,
            left: blend,
            total: blend,
        });
        self.index = Some(index);
        self.state = state.map(|s| s.name.clone()).unwrap_or_default();
        self.root_motion = state.is_some_and(|s| s.root_motion);
        self.speed = (speed * state.map_or(1., |s| s.speed)).clamp(0., 8.);
        self.playing = true;
        self.ended = false;
        self.elapsed = 0.;
        self.frame = 0;
        self.last = None;
    }

    pub fn set_speed(&mut self, speed: f32) {
        self.speed = speed.clamp(0., 8.);
        if self.index.is_some() && self.speed > 0. {
            self.playing = true;
            self.ended = false;
        }
    }

    pub fn trigger(&mut self, name: &str) {
        if self.index.is_some() && self.triggers.len() < 128 {
            self.triggers.push(name.to_owned());
        }
    }

    fn samples<'a>(&self, spec: &'a AnimationSpec) -> Vec<(&'a str, f32, f32)> {
        let mut out = Vec::new();
        if let Some(index) = self.index {
            let mut remaining = 1.;
            if let Some(f) = &self.fade {
                let w = f.left / f.total;
                f.mix.append(&mut out, spec, f.index, f.elapsed, w);
                remaining -= w;
            }
            self.mix
                .append(&mut out, spec, index, self.elapsed, remaining);
        }
        out
    }

    pub fn model_pose<'a>(&self, actor: &'a Actor) -> Option<Vec<(&'a str, f32, f32)>> {
        let spec = actor.components.animation()?;
        spec.clips.first()?.is_timed().then(|| self.samples(spec))
    }

    pub fn rig_pose(&self, actor: &Actor) -> Option<Pose> {
        let rig = self.rig.as_ref()?;
        let spec = actor.components.animation()?;
        Some(rig.mix(&spec.skin, &self.samples(spec), self.root_motion))
    }

    pub fn fading(&self, actor: &Actor) -> Option<(usize, usize, f32)> {
        let spec = actor.components.animation()?;
        if self.rig.is_some() || spec.clips.first()?.is_timed() {
            return None;
        }
        if let Some(fade) = self.fade.as_ref() {
            return Some((
                fade.index,
                spec.clips[fade.index]
                    .cursor(fade.mix.time(spec, fade.index, fade.elapsed))
                    .frame,
                fade.left / fade.total,
            ));
        }
        // A sprite samples the two strongest neighbours in the space.
        let index = self.index?;
        let (i, w) = self
            .mix
            .weights
            .iter()
            .copied()
            .filter(|(i, _)| *i != index)
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        let own = self.mix.weights.iter().find(|(i, _)| *i == index)?.1;
        Some((
            i,
            spec.clips[i]
                .cursor(self.mix.time(spec, i, self.elapsed))
                .frame,
            w / (w + own),
        ))
    }

    pub fn advance(&mut self, actor: &mut Actor, vm: &mut Vm, dt: f32, hold: bool) {
        let (Some(mut index), Some(spec)) = (self.index, actor.components.animation()) else {
            return;
        };
        let before = self.mix.time(spec, index, self.elapsed);
        let delta = if self.playing { dt * self.speed } else { 0. };
        let mut blended_motion = [0.; 2];
        if let Some(space) = spec.find_state(&self.state).and_then(|s| s.blend.as_ref()) {
            let input = |name: &str| {
                let n = if name.is_empty() {
                    0.
                } else if motor::has_reading(&actor.id, name) {
                    motor::read_number(&actor.id, name) as f32
                } else {
                    vm.variable_store()
                        .read(&actor.id, name)
                        .as_number()
                        .unwrap_or(0.) as f32
                };
                if n.is_finite() {
                    n.clamp(-1e6, 1e6)
                } else {
                    0.
                }
            };
            self.mix.weights = space
                .weights(input(&space.x), input(&space.y))
                .into_iter()
                .filter_map(|(i, w)| {
                    let clip = spec
                        .clips
                        .iter()
                        .position(|c| c.name == space.points[i].clip)?;
                    Some((clip, w))
                })
                .collect();
            self.mix.cycle = self
                .mix
                .weights
                .iter()
                .map(|&(i, w)| duration(&spec.clips[i]) * w)
                .sum();
            let moved = delta / self.mix.cycle.max(0.0001);
            self.mix.phase += moved;
            for &(i, w) in &self.mix.weights {
                let motion = spec.clips[i].motion;
                blended_motion[0] += motion[0] * w * moved;
                blended_motion[1] += motion[1] * w * moved;
            }
            if let Some(&(i, _)) = self.mix.weights.iter().max_by(|a, b| a.1.total_cmp(&b.1))
                && i != index
            {
                self.index = Some(i);
                index = i;
                self.last = None;
            }
        }
        let clip = &spec.clips[index];
        if self.playing {
            self.elapsed += dt * self.speed;
        }
        if let Some(fade) = &mut self.fade {
            fade.elapsed += dt * fade.speed;
            if fade.mix.cycle > 0. {
                fade.mix.phase += dt * fade.speed / fade.mix.cycle;
            }
            fade.left -= dt;
            if fade.left <= 0. {
                self.fade = None;
            }
        }
        let elapsed = self.mix.time(spec, index, self.elapsed);
        let cursor = clip.cursor(elapsed);
        self.frame = cursor.frame;
        let mut markers: Vec<_> = clip
            .markers_reached(self.last, cursor)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let rig_anim = self
            .rig
            .as_ref()
            .and_then(|rig| rig.animation(clip.rig_name()));
        if let Some(anim) = rig_anim {
            let from = if self.last.is_some() { before } else { -1. };
            markers.extend(
                anim.events_between(from, elapsed, clip.loop_mode != LoopMode::Once)
                    .into_iter()
                    .take(128)
                    .map(str::to_owned),
            );
            self.frame = (clip.local_time(elapsed) * clip.fps) as usize;
        }
        self.last = Some(cursor.step);
        for marker in markers
            .iter()
            .take(128usize.saturating_sub(vm.pending_events().len()))
        {
            vm.fire(Event::AnimationMarker {
                actor: actor.id.clone(),
                marker: marker.clone(),
            });
        }
        let ended = cursor.done && !self.ended;
        if ended {
            self.ended = true;
            self.playing = false;
            if vm.pending_events().len() < 128 {
                vm.fire(Event::AnimationEnded {
                    actor: actor.id.clone(),
                    clip: clip.name.clone(),
                });
            }
        }

        // Account for the outgoing state's travel before taking its transition.
        let travel = if self.root_motion && !self.mix.weights.is_empty() {
            blended_motion
        } else if self.root_motion
            && let Some(anim) = rig_anim
        {
            anim.root_travel(before, elapsed, clip.loop_mode != LoopMode::Once)
        } else if self.root_motion && self.elapsed > before {
            let length = duration(clip);
            let distance = if clip.loop_mode == LoopMode::Once {
                self.elapsed.min(length) - before.min(length)
            } else {
                self.elapsed - before
            };
            clip.motion.map(|v| v * (distance / length))
        } else {
            [0.; 2]
        };
        let inputs = TransitionInputs {
            ended,
            markers: &markers,
            triggers: &self.triggers,
        };
        let read = |name: &str| {
            Some(if motor::has_reading(&actor.id, name) {
                motor::read_number(&actor.id, name).to_string()
            } else {
                vm.variable_store().read(&actor.id, name).as_text()
            })
        };
        if !hold && let Some(taken) = spec.transition_from(&self.state, &inputs, &read) {
            self.start(spec, Some(taken.state), &taken.state.clip, 1., taken.blend);
        }
        self.triggers.clear();

        if travel != [0.; 2] {
            let p = actor.components.placement_mut();
            let (sin, cos) = p.rotation[2].to_radians().sin_cos();
            let [sx, sy, _] = p.scale3();
            let [x, y] = [travel[0] * sx, travel[1] * sy];
            p.position[0] += cos * x - sin * y;
            p.position[1] += sin * x + cos * y;
        }
    }
}

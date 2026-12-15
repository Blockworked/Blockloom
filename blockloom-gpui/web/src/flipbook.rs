//! Fixed-tick playback of the desktop Animation component's sprite sheets.
use blockloom_core::{
    animation::{AnimationSpec, AnimationState, LoopMode, TransitionInputs},
    physics::motor,
    project::Actor,
    vm::{Event, Vm},
};

// The host validates the project too. Bound the work of a direct Preview call.
pub(super) fn within_limits(spec: &AnimationSpec) -> bool {
    spec.clips.len() <= 16
        && spec.states.len() <= 16
        && spec.states.iter().all(|s| s.transitions.len() <= 16)
        && spec.clips.iter().all(|c| {
            c.sheet.as_ref().is_some_and(|s| {
                (1..=256).contains(&s.columns)
                    && (1..=256).contains(&s.rows)
                    && (1..=128).contains(&s.count)
                    && !s.is_empty()
            }) && c.markers.len() <= 128
                && (0.1..=60.).contains(&c.fps)
                && c.durations
                    .iter()
                    .all(|&d| d == 0. || (0.016..=60.).contains(&d))
        })
}

struct Fade {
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
}

impl Player {
    pub fn boot(actor: &Actor) -> Self {
        let mut player = Self::default();
        if let Some(spec) = actor.components.animation() {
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
        self.fade = self.index.filter(|_| blend > 0.).map(|index| Fade {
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

    pub fn fading(&self, actor: &Actor) -> Option<(usize, usize, f32)> {
        let fade = self.fade.as_ref()?;
        let clip = actor.components.animation()?.clips.get(fade.index)?;
        Some((
            fade.index,
            clip.cursor(fade.elapsed).frame,
            fade.left / fade.total,
        ))
    }

    pub fn advance(&mut self, actor: &mut Actor, vm: &mut Vm, dt: f32) {
        let (Some(index), Some(spec)) = (self.index, actor.components.animation()) else {
            return;
        };
        let clip = &spec.clips[index];
        let before = self.elapsed;
        if self.playing {
            self.elapsed += dt * self.speed;
        }
        if let Some(fade) = &mut self.fade {
            fade.elapsed += dt * fade.speed;
            fade.left -= dt;
            if fade.left <= 0. {
                self.fade = None;
            }
        }
        let cursor = clip.cursor(self.elapsed);
        self.frame = cursor.frame;
        let markers: Vec<_> = clip
            .markers_reached(self.last, cursor)
            .into_iter()
            .map(str::to_owned)
            .collect();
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
        let travel = if self.root_motion && self.elapsed > before {
            let length = clip.duration();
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
        if let Some(taken) = spec.transition_from(&self.state, &inputs, &read) {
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

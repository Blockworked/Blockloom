//! A local 2D host for the block VM. No plugins, scripts, network or persistent saves.
use std::collections::{HashMap, HashSet};

use blockloom_core::{
    animation::TweenEasing,
    components::Components,
    input::{ActionSense, LiveInput, normalize_action},
    project::{Actor, Project},
    scene::{BodyKind, Visual},
    sense::{self, ActorSense, Sensors},
    vm::{Effect, Event, Vm},
};
use serde::Serialize;
use wasm_bindgen::prelude::*;

const DT: f64 = 1. / 60.;
const TOO_BUSY: &str = "Preview limit reached: reduce simultaneous scripts and messages";

#[derive(Default)]
struct Motion {
    velocity: [f32; 3],
    grounded: bool,
    glide: Option<ActiveGlide>,
    say: String,
}

struct ActiveGlide {
    from: [f32; 3],
    to: [f32; 3],
    duration: f32,
    elapsed: f32,
    easing: TweenEasing,
}

#[derive(Serialize)]
struct FrameActor<'a> {
    id: &'a str,
    name: &'a str,
    components: &'a Components,
    say: &'a str,
}

#[wasm_bindgen]
pub struct Preview {
    project: Project,
    vm: Vm,
    motion: HashMap<String, Motion>,
    input: LiveInput,
    time: f64,
    wall: f64,
    remainder: f64,
    speed: f64,
}

#[wasm_bindgen]
impl Preview {
    #[wasm_bindgen(constructor)]
    pub fn new(project: &str) -> Result<Preview, JsValue> {
        if project.len() > 2 * 1024 * 1024 {
            return Err(TOO_BUSY.into());
        }
        let project: Project = serde_json::from_str(project)
            .map_err(|_| JsValue::from_str("Invalid preview project: reopen the draft"))?;
        if project.scenes.len() != 1 || project.world.mode.is_3d() {
            return Err("Preview requires a single 2D scene: select a 2D project".into());
        }
        if project.actors.len() > 128
            || project
                .actors
                .iter()
                .map(|a| a.strands.len())
                .sum::<usize>()
                > 256
        {
            return Err(TOO_BUSY.into());
        }
        let mut vm = Vm::new();
        vm.load(&project);
        vm.fire(Event::Started);
        vm.fire(Event::SceneStarted);
        let motion = project
            .actors
            .iter()
            .map(|a| (a.id.clone(), Motion::default()))
            .collect();
        Ok(Self {
            project,
            vm,
            motion,
            input: LiveInput::default(),
            time: 0.,
            wall: 0.,
            remainder: 0.,
            speed: 1.,
        })
    }

    pub fn step(&mut self, seconds: f64, keys: &str) -> Result<String, JsValue> {
        if !seconds.is_finite() || keys.len() > 4096 {
            return Err("Invalid preview input: restart the preview".into());
        }
        let codes: Vec<String> = serde_json::from_str(keys)
            .map_err(|_| JsValue::from_str("Invalid keys: restart the preview"))?;
        let keys: HashSet<_> = codes.iter().take(64).map(|s| key_name(s)).collect();
        // Never simulate a hidden tab's entire backlog on the next frame.
        self.remainder = (self.remainder + seconds.max(0.)).min(4. * DT);
        while self.remainder >= DT {
            self.remainder -= DT;
            self.tick(&keys)?;
        }
        let frame: Vec<_> = self
            .project
            .actors
            .iter()
            .map(|a| FrameActor {
                id: &a.id,
                name: &a.name,
                components: &a.components,
                say: &self.motion[&a.id].say,
            })
            .collect();
        serde_json::to_string(&frame)
            .map_err(|_| "Unable to draw the scene: restart the preview".into())
    }
}

fn key_name(code: &str) -> String {
    match code {
        "ArrowUp" => "up arrow",
        "ArrowDown" => "down arrow",
        "ArrowLeft" => "left arrow",
        "ArrowRight" => "right arrow",
        "ControlLeft" | "ControlRight" => "control",
        "ShiftLeft" | "ShiftRight" => "shift",
        "AltLeft" | "AltRight" => "alt",
        other => other
            .strip_prefix("Key")
            .or_else(|| other.strip_prefix("Digit"))
            .unwrap_or(other),
    }
    .to_lowercase()
}

impl Preview {
    fn tick(&mut self, keys: &HashSet<String>) -> Result<(), JsValue> {
        self.wall += DT;
        let dt = if self.vm.is_paused() {
            0.
        } else {
            DT * self.speed
        };
        self.time += dt;
        let mut sensors = Sensors {
            time: self.time,
            wall_time: self.wall,
            paused: self.vm.is_paused(),
            keys: keys.clone(),
            current_scene: self.project.scenes[0].name.clone(),
            scene_names: vec![self.project.scenes[0].name.clone()],
            ..Default::default()
        };
        let input = LiveInput {
            keys: keys.clone(),
            ..Default::default()
        };
        for key in keys.difference(&self.input.keys) {
            self.vm.fire(Event::Key(key.clone()));
        }
        for action in &self.project.settings.input.actions {
            let name = normalize_action(&action.name);
            let held = input.action_held(action);
            let was = self.input.action_held(action);
            if held && !was {
                self.vm.fire(Event::Action(name.clone()));
            }
            sensors.actions.insert(
                name,
                ActionSense {
                    held,
                    pressed: held && !was,
                    released: !held && was,
                    value: input.action_value(action),
                    vector: input.action_vector(action),
                },
            );
        }
        self.input = input;
        for a in &self.project.actors {
            let p = a.placement();
            let state = &self.motion[&a.id];
            sensors.actors.insert(
                a.id.clone(),
                ActorSense {
                    name: a.name.clone(),
                    position: p.position,
                    local_position: p.position,
                    rotation: p.rotation,
                    scale: p.scale,
                    velocity: state.velocity,
                    visible: a.visible(),
                    grounded: state.grounded,
                    tweening: state.glide.is_some(),
                    has_body: a.physics().body != BodyKind::None,
                    ..Default::default()
                },
            );
        }
        sense::publish(sensors);
        let mut effects = Vec::new();
        // The VM also enforces its own STEP_BUDGET per strand.
        self.vm.tick_at(self.time, self.wall, &mut effects);
        if effects.len() > 4096 || self.vm.pending_events().len() > 128 {
            self.vm.stop_all();
            return Err(TOO_BUSY.into());
        }
        for effect in effects {
            self.apply(effect);
        }
        if dt > 0. && !self.vm.is_paused() {
            self.advance(dt as f32);
        }
        Ok(())
    }

    fn apply(&mut self, effect: Effect) {
        use Effect::*;
        let id = match &effect {
            Move { actor, .. }
            | GoTo { actor, .. }
            | ChangePosition { actor, .. }
            | Turn { actor, .. }
            | SetRotation { actor, .. }
            | SetScale { actor, .. }
            | SetColor { actor, .. }
            | SetVisible { actor, .. }
            | Say { actor, .. }
            | SetBody { actor, .. }
            | SetVelocity { actor, .. }
            | ApplyImpulse { actor, .. }
            | Glide { actor, .. }
            | StopTweens { actor } => actor,
            SetGravity { gravity } => {
                self.project.world.gravity = *gravity;
                return;
            }
            SetTimeScale { scale } => {
                self.speed = f64::from(scale.clamp(0., 4.));
                return;
            }
            _ => return,
        };
        let Some(a) = self.project.actor_mut(id) else {
            return;
        };
        let Some(state) = self.motion.get_mut(id) else {
            return;
        };
        let p = a.components.placement_mut();
        match effect {
            Move { steps, .. } => {
                let (sin, cos) = p.rotation[2].to_radians().sin_cos();
                p.position[0] += cos * steps;
                p.position[1] += sin * steps;
            }
            GoTo { position, .. } => {
                p.position = position;
                state.glide = None;
            }
            ChangePosition { axis, by, .. } => p.position[axis.index()] += by,
            Turn { axis, degrees, .. } => p.rotation[axis.index()] += degrees,
            SetRotation { axis, degrees, .. } => p.rotation[axis.index()] = degrees,
            SetScale { factor, .. } => p.scale = factor,
            SetVisible { visible, .. } => a.components.set_visible(visible),
            SetColor { color, .. } => {
                if let Some(mut v) = a.visual().cloned() {
                    v.set_color(color);
                    a.components.set_visual(v);
                }
            }
            Say { text, .. } => state.say = text.chars().take(512).collect(),
            SetBody { body, .. } => {
                let mut physics = a.physics();
                physics.body = body;
                a.components.set_physics(physics);
            }
            SetVelocity { velocity, .. } => state.velocity = velocity,
            ApplyImpulse { impulse, .. } => {
                for (speed, delta) in state.velocity.iter_mut().zip(impulse) {
                    *speed += delta;
                }
            }
            Glide {
                seconds,
                target,
                easing,
                ..
            } => {
                state.glide = Some(ActiveGlide {
                    from: p.position,
                    to: target,
                    duration: seconds.max(0.001),
                    elapsed: 0.,
                    easing,
                })
            }
            StopTweens { .. } => state.glide = None,
            _ => {}
        }
    }

    // Simple axis-aligned platforms for the browser starter, in world units.
    fn advance(&mut self, dt: f32) {
        let floors: Vec<_> = self
            .project
            .actors
            .iter()
            .filter(|a| a.physics().body == BodyKind::Static && !a.physics().trigger)
            .map(|a| (a.placement().position, half_size(a)))
            .collect();
        let gravity = self.project.world.gravity;
        for a in &mut self.project.actors {
            let state = self.motion.get_mut(&a.id).unwrap();
            let physics = a.physics();
            let half = half_size(a);
            let p = a.components.placement_mut();
            state.grounded = false;
            if let Some(g) = &mut state.glide {
                g.elapsed += dt;
                let t = g.easing.apply(g.elapsed / g.duration);
                p.position = std::array::from_fn(|i| g.from[i] + (g.to[i] - g.from[i]) * t);
                if g.elapsed >= g.duration {
                    state.glide = None;
                }
                continue;
            }
            if physics.body != BodyKind::Dynamic {
                continue;
            }
            let bottom = p.position[1] - half[1];
            for (i, accel) in gravity.into_iter().take(2).enumerate() {
                state.velocity[i] += dt * accel * physics.gravity_scale;
                p.position[i] += dt * state.velocity[i];
            }
            if physics.trigger {
                continue;
            }
            for (center, size) in &floors {
                let top = center[1] + size[1];
                if (p.position[0] - center[0]).abs() < half[0] + size[0]
                    && bottom >= top - 0.001
                    && p.position[1] - half[1] <= top
                    && state.velocity[1] <= 0.
                {
                    p.position[1] = top + half[1];
                    state.velocity[1] = 0.;
                    state.grounded = true;
                }
            }
        }
    }
}

fn half_size(actor: &Actor) -> [f32; 2] {
    let k = actor.placement().scale.abs();
    match actor.visual() {
        Some(Visual::Rect { size, .. }) => size.map(|v| v * k / 2.),
        Some(Visual::Circle { radius, .. }) => [*radius * k; 2],
        _ => [0.; 2],
    }
}

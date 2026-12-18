//! Emitters on the same CPU pool the native runtime runs where the GPU sim
//! can't, so a browser burst spawns, moves and fires its hats like a native
//! one on a CPU-only target.
use std::collections::HashMap;

use blockloom_core::{
    blocks::EmitterDial,
    material::{ParticleSpec, hex_to_linear},
    project::Project,
    vfx::{
        self, CPU_MAX, GPU_MAX, Hit, Mat4, ParticleBlend, ParticleEvent, ParticleFacing,
        ParticleSense, Pool, StepInput, UpdateModule, Vec3,
    },
    vm::{Event, Vm},
};
use serde::Serialize;

/// Live particles the browser keeps across every emitter, under the
/// project's own budget.
const BUDGET: u32 = 16_384;
/// Particles one `burst` block can queue, as natively.
const BURST: u32 = 512;

struct Emitter {
    /// The authored emitter with this run's dials laid on, once a block
    /// has turned one.
    spec: Option<ParticleSpec>,
    burst: u32,
    playing: bool,
    acc: f32,
    /// The emitter's own clock, which bursts are timed on.
    clock: f64,
    pool: Option<Pool>,
    sense: ParticleSense,
}

impl Emitter {
    fn fresh() -> Self {
        Self {
            spec: None,
            burst: 0,
            playing: true,
            acc: 0.0,
            // Just before zero, so a burst at 0 fires on the first frame.
            clock: -1e-4,
            pool: None,
            sense: ParticleSense::default(),
        }
    }
}

/// What the renderer draws for one emitter: `stride` numbers a particle,
/// position, full size, linear RGBA with the intensity in, rotation in
/// degrees, then velocity when the sprites face along it.
#[derive(Serialize)]
pub(crate) struct Draw {
    blend: ParticleBlend,
    facing: ParticleFacing,
    stretch: f32,
    stride: u8,
    data: Vec<f32>,
}

#[derive(Default)]
pub(crate) struct Emitters {
    states: HashMap<String, Emitter>,
    /// Live particles after the last step, which the next step's room
    /// is counted from.
    alive: u32,
}

/// What the step reads from the world around the emitters.
pub(crate) struct World<'a> {
    pub dt: f32,
    pub time: f32,
    pub gravity: [f32; 3],
    pub wind: &'a dyn Fn(Vec3) -> Vec3,
    /// The first solid an emitter's particle meets between two points,
    /// skipping the emitter's own actor.
    pub collide: &'a dyn Fn(&str, Vec3, Vec3) -> Option<Hit>,
}

impl Emitters {
    pub(crate) fn new(project: &Project) -> Self {
        let mut emitters = Self::default();
        emitters.attach(project);
        emitters
    }

    /// Emission state for every actor carrying an emitter, and none for
    /// the rest, so a mid-run attach and an authored component agree.
    pub(crate) fn attach(&mut self, project: &Project) {
        self.states.retain(|id, _| {
            project
                .actor(id)
                .is_some_and(|a| a.components.emitter().is_some())
        });
        for actor in &project.actors {
            if actor.components.emitter().is_some() {
                self.states
                    .entry(actor.id.clone())
                    .or_insert_with(Emitter::fresh);
            }
        }
    }

    pub(crate) fn sense(&self, actor: &str) -> ParticleSense {
        self.states
            .get(actor)
            .map(|state| state.sense)
            .unwrap_or_default()
    }

    pub(crate) fn burst(&mut self, actor: &str, count: u32) {
        if let Some(state) = self.states.get_mut(actor) {
            state.burst = state.burst.saturating_add(count).min(BURST);
        }
    }

    pub(crate) fn dial(&mut self, project: &Project, actor: &str, dial: EmitterDial, value: f32) {
        if !value.is_finite() {
            return;
        }
        let Some(base) = project.actor(actor).and_then(|a| a.components.emitter()) else {
            return;
        };
        let Some(state) = self.states.get_mut(actor) else {
            return;
        };
        let spec = state.spec.get_or_insert_with(|| base.clone());
        match dial {
            EmitterDial::Rate => spec.rate = value,
            EmitterDial::Lifetime => spec.lifetime = value,
            EmitterDial::Speed => spec.speed = value,
            EmitterDial::Spread => spec.spread = value,
            EmitterDial::Gravity => spec.gravity_scale = value,
            EmitterDial::SizeStart => spec.size_start = value,
            EmitterDial::SizeEnd => spec.size_end = value,
            EmitterDial::Max => spec.max = (value as i64).clamp(1, GPU_MAX as i64) as u32,
        }
        spec.normalize();
    }

    /// Starting again restarts the burst clock.
    pub(crate) fn set_playing(&mut self, actor: &str, playing: bool) {
        if let Some(state) = self.states.get_mut(actor) {
            if playing && !state.playing {
                state.clock = -1e-4;
                state.acc = 0.0;
            }
            state.playing = playing;
        }
    }

    fn spec(&self, project: &Project, actor: &str) -> Option<ParticleSpec> {
        let state = self.states.get(actor)?;
        let mut spec = state
            .spec
            .clone()
            .or_else(|| project.actor(actor)?.components.emitter().cloned())?;
        spec.normalize();
        Some(spec)
    }

    pub(crate) fn step(&mut self, project: &Project, world: &World, vm: &mut Vm) {
        self.attach(project);
        let budget = project.world.vfx.budget.clamp(1, BUDGET);
        let mut room = budget.saturating_sub(self.alive);
        let mut allocation = budget;
        let mut alive = 0;
        let gravity = Vec3::from_array(world.gravity);
        for actor in &project.actors {
            let id = actor.id.as_str();
            let Some(spec) = self.spec(project, id) else {
                continue;
            };
            let state = self.states.get_mut(id).unwrap();
            let capacity = spec.max.clamp(1, CPU_MAX).min(allocation);
            allocation -= capacity;
            if capacity == 0 {
                state.pool = None;
                state.sense.record(0, &Default::default());
                continue;
            }
            let pool = match &mut state.pool {
                Some(pool) if pool.capacity() == capacity => pool,
                slot => slot.insert(Pool::new(capacity, 2, seed(id))),
            };
            let mut spawn = if state.playing {
                vfx::due(&spec, &mut state.acc, state.clock, world.dt)
            } else {
                0
            };
            spawn = spawn.saturating_add(std::mem::take(&mut state.burst));
            state.clock += world.dt as f64;
            spawn = spawn.min(room);
            room -= spawn;
            let p = actor.placement();
            let [x, y, z] = p.rotation.map(f32::to_radians);
            // XYZ Euler, as the renderer and the native transform turn it.
            let emitter = Mat4::from_translation(Vec3::from_array(p.position))
                * Mat4::from_rotation_x(x)
                * Mat4::from_rotation_y(y)
                * Mat4::from_rotation_z(z);
            let targets: Vec<Option<Vec3>> = spec
                .modules
                .iter()
                .map(|module| match module {
                    UpdateModule::Attractor { target, .. } if !target.is_empty() => project
                        .actor(target)
                        .or_else(|| project.actors.iter().find(|a| a.name == *target))
                        .map(|a| Vec3::from_array(a.placement().position)),
                    _ => None,
                })
                .collect();
            let collide = |from: Vec3, to: Vec3| (world.collide)(id, from, to);
            let input = StepInput {
                dt: world.dt,
                time: world.time,
                emitter,
                gravity,
                flat: false,
                spawn,
                targets: &targets,
                surface: None,
                wind: world.wind,
                collide: &collide,
            };
            let events = pool.step(&spec, &input);
            let count = pool.alive();
            alive += count;
            state.sense.record(count, &events);
            for event in ParticleEvent::ALL {
                if events.count(event) > 0 {
                    vm.fire(Event::Particles {
                        actor: id.to_owned(),
                        event,
                    });
                }
            }
        }
        self.alive = alive;
    }

    /// The emitter's live particles as the renderer draws them, with the
    /// same color, size and fade over life as `vfx_particles.wesl`.
    pub(crate) fn draw(&self, project: &Project, actor: &str) -> Option<Draw> {
        let pool = self.states.get(actor)?.pool.as_ref()?;
        let spec = self.spec(project, actor)?;
        let render = &spec.render;
        let velocity = render.facing == ParticleFacing::Velocity;
        let stride = if velocity { 12 } else { 9 };
        let start = hex_to_linear(&spec.color_start);
        let end = hex_to_linear(&spec.color_end);
        let size = render.size.bake();
        let mut data = Vec::with_capacity(pool.alive() as usize * stride);
        for p in pool
            .particles
            .iter()
            .filter(|p| p.alive() && p.flags & vfx::FLAG_PINNED == 0)
        {
            let t = (p.age / p.life.max(1e-4)).clamp(0.0, 1.0);
            let over = render.color.sample(t);
            let mut color: [f32; 4] =
                std::array::from_fn(|i| (start[i] + (end[i] - start[i]) * t) * over[i]);
            color[3] *= render.alpha.sample(t);
            for channel in &mut color[..3] {
                *channel *= render.intensity;
            }
            data.extend(p.position.map(round));
            data.push(round(vfx::particle_size(&spec, &size, t) * p.size));
            data.extend(color.map(round));
            data.push(round(p.rotation + render.rotation.sample(t)));
            if velocity {
                data.extend(p.velocity.map(round));
            }
        }
        Some(Draw {
            blend: render.blend,
            facing: render.facing,
            stretch: render.stretch,
            stride: stride as u8,
            data,
        })
    }
}

/// Thousandths keep a frame's numbers short without a visible step.
fn round(v: f32) -> f32 {
    (v * 1000.0).round() / 1000.0
}

/// A stable number per actor, so two emitters don't spray in step.
fn seed(id: &str) -> u32 {
    id.bytes().fold(0x811C_9DC5u32, |h, b| {
        (h ^ b as u32).wrapping_mul(0x0100_0193)
    })
}

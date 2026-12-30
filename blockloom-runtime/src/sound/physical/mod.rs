//! One plan per admitted local voice. All geometry and file work stays on the producer.
use super::{
    Voice, VoiceTag, apparent,
    propagation::{Control, Cue, PLAYERS, Path, Plan},
};
use crate::engine::Engine;
use bevy::{audio::AudioSource, prelude::*};
use blockloom_core::{
    acoustics::{self, Mode, Snapshot},
    sound::{SoundBus, distance_gain},
    soundscape::cutoff_for,
};
mod scene;
use scene::Scene;

#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Environment<'w, 's> {
    pub listeners: Query<'w, 's, (Entity, &'static bevy::audio::SpatialListener)>,
    pub cues: Option<ResMut<'w, Assets<Cue>>>,
    level: Option<Res<'w, crate::tiles::Level>>,
    #[cfg(feature = "plugins")]
    meshes: Option<Res<'w, crate::plugin_meshes::PluginMeshes>>,
}

#[derive(Default)]
pub(super) struct Profile {
    loaded: bool,
    scene: Option<Scene>,
    starts: usize,
}

#[derive(Debug)]
pub(super) struct Binding {
    control: Control,
    source: Vec3,
    listener: Vec3,
    listener_id: Entity,
    epoch: u64,
    fallback: bool,
    retired: bool,
}

impl Binding {
    pub(super) fn finished(&self) -> bool {
        self.control.input_finished()
    }

    pub(super) fn silence(&mut self) {
        self.control.publish(Plan::default());
        self.fallback = true;
    }
}

impl Profile {
    pub(super) fn enabled(&self) -> bool {
        self.scene.is_some()
    }
    pub(super) fn refresh(
        &mut self,
        engine: &Engine,
        env: &Environment,
        transforms: &Query<&Transform, Without<VoiceTag>>,
    ) {
        if !self.loaded && engine.running && env.cues.is_some() {
            self.loaded = true;
            self.scene = Scene::load(engine);
        }
        self.starts = 0;
        if let Some(scene) = &mut self.scene {
            scene.refresh(engine, transforms, env);
        }
    }

    // A voice can enter only while waiting for its first player. Unsupported
    // changes after admission use one dry path on the same sample cursor.
    pub(super) fn update(
        &mut self,
        voice: &mut Voice,
        source: Vec3,
        listener_id: Entity,
        ear: &Transform,
        room: &blockloom_core::soundscape::Acoustics,
        underwater: f32,
        file: Option<&AudioSource>,
    ) -> Option<Cue> {
        if voice.bus != SoundBus::Sfx || voice.at.is_none() {
            return None;
        }
        let scene = self.scene.as_ref()?;
        let mode = scene.mode(&voice.asset)?;
        let compatible = voice.pitch == 1. && room.reverb.is_off() && room.impulse.is_empty();
        if voice.binding.is_none() {
            if file.is_none() || !compatible || self.starts >= PLAYERS {
                return None;
            }
            self.starts += 1;
        }
        let ambient = (1. - underwater) * (1. - room.muffle);
        let straight = source.distance(ear.translation);
        let turned = apparent(source, ear.translation, voice.bend_dir, voice.bend, true);
        let right = *ear.right();
        let fallback = dry(
            2,
            turned - ear.translation,
            right,
            voice.path.gain * distance_gain(straight, true),
        );
        let mut plan = Plan {
            fallback,
            fallback_cutoff_hz: cutoff_for(1. - ambient * (1. - voice.path.muffle)).max(400.),
            cutoff_hz: cutoff_for(1. - ambient).max(400.),
            ..default()
        };
        let eligible = compatible && !voice.binding.as_ref().is_some_and(|b| b.retired);
        let paths = eligible
            .then(|| {
                acoustics::solve(
                    scene.snapshot(),
                    source.to_array().into(),
                    ear.translation.to_array().into(),
                    mode,
                )
                .inspect_err(|reason| tracing::trace!(target: "blockloom::acoustics", ?reason, "using the dry route"))
                .ok()
            })
            .flatten()
            .filter(|p| mode != Mode::Pilot || p.direct.is_some());
        let degraded = paths.is_none();
        if let Some(paths) = paths {
            render(&mut plan, &paths, right);
            tracing::trace!(target: "blockloom::acoustics",
                revision=paths.revision, rays=paths.rays,
                reflections=paths.reflected.len(), direct=paths.direct.is_some(), "paths"
            );
        } else {
            plan.paths[0] = fallback;
            plan.cutoff_hz = plan.fallback_cutoff_hz;
        }
        if let Some(binding) = &mut voice.binding {
            binding.retired |= !compatible;
            if binding.listener_id != listener_id {
                binding.control.revoke();
                return None;
            }
            if binding.fallback != degraded
                || binding.source.distance_squared(source) > 1.
                || binding.listener.distance_squared(ear.translation) > 1.
            {
                binding.epoch = binding.epoch.wrapping_add(1);
            }
            binding.source = source;
            binding.listener = ear.translation;
            binding.fallback = degraded;
            plan.epoch = scene.epoch.wrapping_add(binding.epoch);
            binding.control.publish(plan);
            return None;
        }
        if degraded {
            return None;
        }
        plan.epoch = scene.epoch;
        let Some((cue, control)) = Cue::prepare(file?, voice.looped, plan) else {
            tracing::debug!(target: "blockloom::acoustics", "Using ordinary playback: check mono WAV limits and free propagation slots");
            return None;
        };
        voice.binding = Some(Binding {
            control,
            source,
            listener: ear.translation,
            listener_id,
            epoch: 0,
            fallback: false,
            retired: false,
        });
        tracing::debug!(target: "blockloom::acoustics", ?mode, "admitted local acoustic cue");
        Some(cue)
    }
}

// Match Rodio's patched Spatial gains for the default four-unit listener.
// Encode the two gains as equal-power pan and magnitude, with no second pan.
pub(super) fn dry(key: u64, delta: Vec3, right: Vec3, gain: f32) -> Path {
    let [l, r] = [delta + right * 2., delta - right * 2.].map(|v| v.length_squared());
    let pan = ((l.sqrt() - r.sqrt()) / 4.).clamp(-1., 1.);
    let left = (0.75 - 0.25 * pan) / l.max(1.);
    let right = (0.75 + 0.25 * pan) / r.max(1.);
    let power = left * left + right * right;
    Path {
        key,
        delay_seconds: 0.,
        pan: (right * right - left * left) / power.max(f32::MIN_POSITIVE),
        gain: [gain * power.sqrt(); 3],
    }
}

fn render(plan: &mut Plan, paths: &acoustics::Paths, right: Vec3) {
    let span = Vec3::from_array((paths.source - paths.listener).to_array());
    let reference = dry(1, span, right, 1.);
    if let Some(direct) = paths.direct {
        plan.paths[0] = Path {
            delay_seconds: direct.delay_seconds,
            gain: [reference.gain[0] * direct.gain(); 3],
            ..reference
        };
    } else {
        // A stalled producer must never open the last known closed route.
        plan.fallback = Path::default();
    }
    // Keep early energy below the unoccluded reference even on coherent ties.
    let weight = paths
        .reflected
        .iter()
        .map(|a| a.gain() * a.response.into_iter().fold(0., f32::max))
        .sum::<f32>();
    let wet = reference.gain[0] * 0.6 / weight.max(1.);
    for (slot, arrival) in plan.paths[1..].iter_mut().zip(&paths.reflected) {
        *slot = Path {
            key: arrival.key(),
            delay_seconds: arrival.delay_seconds,
            pan: right
                .dot(Vec3::from_array(arrival.direction.to_array()))
                .clamp(-1., 1.),
            gain: arrival.response.map(|v| v * wet * arrival.gain()),
        };
    }
}

#[cfg(test)]
mod device;

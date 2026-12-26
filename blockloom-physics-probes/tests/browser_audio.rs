//! Exercise the Studio mixer on the native test host with real Rapier rays.
#[path = "../../blockloom-gpui/web/src/audio.rs"]
mod audio;

use audio::Mixer;
use blockloom_core::{
    physics::query::{self, QueryFilter, QueryHit, QueryOutcome, QueryRequest, QueryService},
    project::Project,
    scene::Mode,
    sense::{self, ActorSense, Sensors},
    sound::SoundBus,
    vm::Effect,
};
use blockloom_physics_probes::{sync, world3};
use rapier3d::prelude::{ColliderBuilder, PhysicsWorld, Ray, Vector};
use serde_json::{Value, json};
use std::{cell::Cell, collections::HashSet};

struct Workshop {
    world: PhysicsWorld,
    rays: Cell<usize>,
    budget: usize,
}

impl Workshop {
    fn new() -> Self {
        let mut world = world3();
        world
            .colliders
            .insert(ColliderBuilder::cuboid(10., 10., 0.05));
        sync(&mut world);
        Self {
            world,
            rays: Cell::new(0),
            budget: 512,
        }
    }

    fn step(&self, mixer: &mut Mixer, project: &Project) -> usize {
        self.rays.set(0);
        if let Some(mut asks) = mixer.asks(project) {
            query::with_service(self, 1, || asks.answer());
            mixer.heard(&asks);
        }
        // Obstruction is off in this fixture, so each request costs one ray.
        assert!(self.rays.get() <= 16);
        self.rays.get()
    }
}

impl QueryService for Workshop {
    fn run(&self, request: &QueryRequest, _: &QueryFilter, limit: usize) -> QueryOutcome {
        self.rays.set(self.rays.get() + 1);
        if self.rays.get() > self.budget {
            return QueryOutcome::failed("No queries left: try next tick");
        }
        let QueryRequest::Ray {
            from,
            to,
            all: true,
        } = *request
        else {
            panic!("expected a ray")
        };
        let origin = Vector::from(from);
        let delta = Vector::from(to) - origin;
        let ray = Ray::new(origin, delta.normalize());
        let hits = self
            .world
            .query_pipeline()
            .intersect_ray(ray, delta.length(), true)
            .map(|(_, _, hit)| QueryHit {
                actor: "wall".into(),
                body: None,
                collider: "wall".into(),
                subshape: 0,
                point: ray.point_at(hit.time_of_impact).to_array(),
                normal: hit.normal.to_array(),
                distance: hit.time_of_impact,
                fraction: hit.time_of_impact / delta.length(),
                started_inside: false,
                trigger: false,
            })
            .collect();
        QueryOutcome::finish(hits, limit)
    }
}

fn workshop(count: usize) -> (Project, Mixer) {
    let mut project = Project::starter("Workshop", Mode::ThreeD);
    project.world.camera.position = [0., 0., 6.];
    project.actors[0].components.placement_mut().position = [0., 0., 2.];
    let occlusion = &mut project.world.soundscape.occlusion;
    occlusion.enabled = true;
    occlusion.wall_gain = 0.25;
    occlusion.obstruction = 0.;
    let mut clips = json!({});
    for i in 0..4 {
        clips[format!("audio-{i}")] =
            json!({"name": format!("tool{i}"), "audio":["media1",44,176400]});
    }
    project.plugin_resources.push(serde_json::from_value(json!({
        "plugin":"com.blockworked.loom", "type_id":"Library", "schema_version":1, "payload":clips
    })).unwrap());
    let mut mixer = Mixer::new(&project);
    for i in 0..count {
        play(&mut mixer, &project, &format!("tool{}", i / 8), Some(0));
    }
    (project, mixer)
}

fn play(mixer: &mut Mixer, project: &Project, name: &str, index: Option<usize>) {
    let effect = Effect::PlaySound {
        actor: project.actors[0].id.clone(),
        sound: name.into(),
        volume: 1.,
        pitch: 1.,
        loop_: true,
        bus: SoundBus::Sfx,
        at: index.map(|i| project.actors[i].id.clone()),
    };
    assert!(
        mixer
            .apply(&effect, project, &HashSet::new(), None)
            .is_none()
    );
}

fn rows(mixer: &mut Mixer, project: &Project) -> Vec<Value> {
    serde_json::from_str(&mixer.snapshot(project, false).unwrap()).unwrap()
}

#[test]
fn spare_probes_cover_a_short_attack_without_displacing_due_voices() {
    for (busy, available) in [(0, true), (15, true), (16, false)] {
        let room = Workshop::new();
        let (mut project, mut mixer) = workshop(busy);
        let id = project.actors[1].id.clone();
        let position = [0., 0., -2.];
        project.actors[1].components.placement_mut().position = position;
        let mut sensors = Sensors::default();
        sensors.actors.insert(
            id.clone(),
            ActorSense {
                position,
                ..Default::default()
            },
        );
        sense::publish(sensors);
        let cue = Effect::PlaySound {
            actor: id.clone(),
            sound: "tool2".into(),
            volume: 1.,
            pitch: 1.,
            loop_: false,
            bus: SoundBus::Sfx,
            at: Some(id),
        };
        let mut asks = mixer.asks(&project).unwrap();
        asks.include_starts(&mixer, &[cue.clone(), cue.clone()], |_| false);
        query::with_service(&room, 1, || asks.answer());
        mixer.heard(&asks);
        assert_eq!(room.rays.get(), (busy + 1).min(16));
        mixer.apply(&cue, &project, &HashSet::new(), Some(&asks));
        let first = rows(&mut mixer, &project);
        let direct = 1. - 8. / 45.;
        let gain = first[busy][2].as_f64().unwrap();
        assert!((gain / direct - if available { 0.25 } else { 1. }).abs() < 1e-5);
        assert_eq!(room.step(&mut mixer, &project), usize::from(!available));
        assert!(rows(&mut mixer, &project)[busy][2].as_f64().unwrap() < 0.3);
    }
}

#[test]
fn every_loop_reacts_to_the_wall_without_restarting() {
    let room = Workshop::new();
    for count in [1, 8, 16, 17, 24, 31, 32] {
        for phase in 0..6 {
            let (mut project, mut mixer) = workshop(count);
            for _ in 0..12 + phase {
                room.step(&mut mixer, &project);
            }
            let clear = rows(&mut mixer, &project);
            assert_eq!(clear.len(), count);
            for (z, factor) in [(-2., 0.25), (6., 1.)] {
                project.world.camera.position[2] = z;
                for _ in 0..7 {
                    room.step(&mut mixer, &project);
                }
                let current = rows(&mut mixer, &project);
                assert_eq!(current.len(), count);
                for (initial, current) in clear.iter().zip(&current) {
                    assert_eq!(initial[0], current[0]);
                    assert_eq!(initial[1], current[1]);
                    let actual = current[2].as_f64().unwrap() / initial[2].as_f64().unwrap();
                    assert!((actual - factor).abs() < 1e-5);
                }
            }
        }
    }
}

#[test]
fn denial_preserves_last_path_and_retries_behind_overdue_voices() {
    let mut room = Workshop::new();
    let (mut project, mut mixer) = workshop(32);
    project.world.camera.position[2] = -2.;
    for _ in 0..6 {
        room.step(&mut mixer, &project);
    }
    let blocked = rows(&mut mixer, &project);
    assert!(blocked.iter().all(|v| v[2].as_f64().unwrap() < 0.3));
    project.world.camera.position[2] = 6.;
    room.budget = 0;
    assert_eq!(room.step(&mut mixer, &project), 16);
    assert_eq!(rows(&mut mixer, &project), blocked);
    room.budget = 512;
    for _ in 0..2 {
        assert_eq!(room.step(&mut mixer, &project), 16);
    }
    assert!(
        rows(&mut mixer, &project)
            .iter()
            .all(|v| v[2].as_f64().unwrap() > 0.9)
    );
}

#[test]
fn deadline_survives_a_stream_of_newer_sounds() {
    let room = Workshop::new();
    let (mut project, mut mixer) = workshop(8);
    room.step(&mut mixer, &project);
    project.world.camera.position[2] = -2.;
    for _ in 0..7 {
        for _ in 0..8 {
            play(&mut mixer, &project, "tool1", Some(0));
            play(&mut mixer, &project, "tool2", Some(0));
        }
        room.step(&mut mixer, &project);
    }
    let steady = rows(&mut mixer, &project);
    for (i, voice) in steady[..8].iter().enumerate() {
        assert_eq!(voice[0], i + 1);
        assert!(voice[2].as_f64().unwrap() < 0.3);
    }
}

#[test]
fn stopped_and_ineligible_voices_cannot_recover_stale_paths() {
    let room = Workshop::new();
    let (mut project, mut mixer) = workshop(1);
    project.world.camera.position[2] = -2.;
    let mut old = mixer.asks(&project).unwrap();
    query::with_service(&room, 1, || old.answer());
    mixer.apply(&Effect::Stopped, &project, &HashSet::new(), None);
    play(&mut mixer, &project, "tool0", Some(0));
    mixer.heard(&old);
    let clear = rows(&mut mixer, &project);
    assert_eq!(clear[0][0], 2);
    assert!(clear[0][2].as_f64().unwrap() > 0.9);
    assert_eq!(room.step(&mut mixer, &project), 1);
    assert_ne!(rows(&mut mixer, &project), clear);
    project.world.soundscape.occlusion.enabled = false;
    assert_eq!(room.step(&mut mixer, &project), 0);
    assert_eq!(rows(&mut mixer, &project), clear);
    project.world.soundscape.occlusion.enabled = true;
    project.world.mode = Mode::TwoD;
    assert_eq!(room.step(&mut mixer, &project), 0);
    mixer.thunder(0.5);
    mixer.reset(&project);
    let after = rows(&mut mixer, &project);
    assert_eq!(after.len(), 1);
    assert_eq!(after[0][1], "");
}

#[test]
fn retuning_one_emitter_advances_its_own_source_time() {
    let (project, mut mixer) = workshop(1);
    play(&mut mixer, &project, "tool0", Some(1));
    play(&mut mixer, &project, "tool0", None);
    mixer.tick(0.75, &mut Sensors::default());
    let actor = project.actors[0].id.clone();
    mixer.apply(
        &Effect::RetuneEmitterSound {
            actor: actor.clone(),
            sound: String::new(),
            volume: 0.3,
            pitch: 2.,
        },
        &project,
        &HashSet::new(),
        None,
    );
    mixer.tick(0.5, &mut Sensors::default());
    let legacy = rows(&mut mixer, &project);
    let state: Value = serde_json::from_str(&mixer.snapshot(&project, true).unwrap()).unwrap();
    assert_eq!(state[0], 2);
    for (i, row) in legacy.iter().enumerate() {
        let values = state[1][i].as_array().unwrap();
        assert_eq!(&values[..6], row.as_array().unwrap());
        assert_eq!(values[6], if i == 0 { 1.75 } else { 1.25 });
    }
    mixer.apply(
        &Effect::StopEmitterSound {
            actor,
            sound: "tool0".into(),
        },
        &project,
        &HashSet::new(),
        None,
    );
    assert_eq!(rows(&mut mixer, &project), legacy[1..]);
}

#[test]
fn a_missing_or_dying_emitter_cannot_evict_another_voice_in_strict_mode() {
    let (mut project, mut mixer) = workshop(8);
    project.world.soundscape.strict_emitters = true;
    let playing = rows(&mut mixer, &project);
    let actor = project.actors[1].id.clone();
    let mut cue = Effect::PlaySound {
        actor: actor.clone(),
        sound: "tool0".into(),
        volume: 1.,
        pitch: 1.,
        loop_: true,
        bus: SoundBus::Sfx,
        at: Some(actor.clone()),
    };
    let deleting = HashSet::from([actor]);
    assert!(mixer.apply(&cue, &project, &deleting, None).is_some());
    if let Effect::PlaySound { at, .. } = &mut cue {
        *at = Some("gone".into());
    }
    assert!(mixer.apply(&cue, &project, &HashSet::new(), None).is_none());
    play(&mut mixer, &project, "not-in-library", None);
    assert_eq!(rows(&mut mixer, &project), playing);
    mixer.apply(
        &Effect::DeleteActor {
            actor: project.actors[0].id.clone(),
        },
        &project,
        &HashSet::new(),
        None,
    );
    assert!(rows(&mut mixer, &project).is_empty());
    project.world.soundscape.strict_emitters = false;
    mixer.apply(&cue, &project, &HashSet::new(), None);
    let legacy = rows(&mut mixer, &project);
    assert_eq!(legacy[0][2], 1.);
}

#[test]
fn master_gain_is_applied_once_per_output_route() {
    let (mut project, mut mixer) = workshop(0);
    project.settings.sound.master_volume = 0.5;
    project.settings.sound.music_volume = 0.25;
    mixer.reset(&project);
    for &bus in SoundBus::ALL {
        mixer.apply(
            &Effect::PlaySound {
                actor: project.actors[0].id.clone(),
                sound: "tool0".into(),
                volume: 1.,
                pitch: 1.,
                loop_: true,
                bus,
                at: None,
            },
            &project,
            &HashSet::new(),
            None,
        );
    }
    let output = rows(&mut mixer, &project);
    assert_eq!(output[0][2], 0.5);
    assert_eq!(output[1][2], 0.125);
    assert_eq!(output[2][2], 0.5);
}

#[test]
fn chirper_routes_the_existing_effects_voice_to_the_cave_and_keeps_music_dry() {
    for buses in [vec![], vec![SoundBus::Sfx]] {
        let (mut project, mut mixer) = workshop(1);
        project.world.mode = Mode::TwoD;
        project.world.soundscape.reverb_buses = buses;
        let music = Effect::PlaySound {
            actor: project.actors[0].id.clone(),
            sound: "tool0".into(),
            volume: 1.,
            pitch: 1.,
            loop_: true,
            bus: SoundBus::Music,
            at: None,
        };
        let empty = HashSet::new();
        mixer.apply(&music, &project, &empty, None);
        let legacy = rows(&mut mixer, &project);
        mixer.tick(0.1, &mut Sensors::default());
        assert!(mixer.room_snapshot(&project).is_none());
        let cave = Effect::SetReverb {
            preset: "Cave".into(),
        };
        mixer.apply(&cave, &project, &empty, None);
        let room = |m: &mut Mixer| -> Value {
            serde_json::from_str(&m.room_snapshot(&project).unwrap()).unwrap()
        };
        assert_eq!(
            room(&mut mixer),
            json!([1, 0, [0.5, 0.8, 3.5, 0.3, 0.35], [[1, 0.5], [2, 0.0]]])
        );
        assert_eq!(rows(&mut mixer, &project), legacy);
        mixer.apply(&cave, &project, &empty, None);
        assert!(mixer.room_snapshot(&project).is_none());
        mixer.reset(&project);
        assert_eq!(room(&mut mixer), json!([1, 1, null, []]));
        assert!(mixer.room_snapshot(&project).is_none());
    }
}

#[test]
fn room_generation_tracks_scene_and_stop_even_if_the_preset_matches() {
    let (mut project, mut mixer) = workshop(1);
    let scape = &mut project.world.soundscape;
    scape.reverb = blockloom_core::soundscape::ReverbSpec::preset("Hall").unwrap();
    scape.reverb_buses.clear();
    assert!(mixer.room_snapshot(&project).is_none());
    project.world.soundscape.reverb_buses = vec![SoundBus::Master];
    let room = |m: &mut Mixer| -> Value {
        serde_json::from_str(&m.room_snapshot(&project).unwrap()).unwrap()
    };
    assert_eq!(room(&mut mixer)[3], json!([[1, 0.35]]));
    mixer.reset(&project);
    mixer.thunder(0.3);
    let fresh = room(&mut mixer);
    assert_eq!(fresh[1], 1);
    assert_eq!(fresh[3], json!([[2, 0.35]]));
    mixer.apply(&Effect::Stopped, &project, &HashSet::new(), None);
    let stopped = room(&mut mixer);
    assert_eq!(stopped[1], 2);
    assert_eq!(stopped[3], json!([]));
}

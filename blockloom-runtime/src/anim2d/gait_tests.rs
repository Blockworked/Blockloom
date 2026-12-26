//! Exercise model animation at exact eighth-cycle boundaries, without a renderer.
use super::tests::{player, player_app_in};
use super::*;
use crate::sound::VoiceTag;
use bevy::audio::AudioSource;
use bevy::time::TimeUpdateStrategy;
use blockloom_core::animation::GaitSound;
use blockloom_core::physics::motor;
use blockloom_core::{scene::Mode, value::Evaluated};

fn walking() -> AnimationSpec {
    let mut spec: AnimationSpec = serde_json::from_str(
        r#"{
            "initial":"Move",
            "clips":[
                {"name":"Idle","seconds":4,"fps":8,"loop_mode":"Loop"},
                {"name":"Walk","seconds":1,"fps":8,"loop_mode":"Loop",
                 "markers":[{"frame":0,"name":"step"},{"frame":4,"name":"step"}]},
                {"name":"Run","seconds":0.5,"fps":8,"loop_mode":"Loop",
                 "markers":[{"frame":0,"name":"step"},{"frame":2,"name":"step"}]}
            ],
            "states":[
                {"name":"Move","blend":{"x":"pace","points":[
                    {"clip":"Idle","x":0},
                    {"clip":"Walk","x":2,"stride":2,"contacts":[[0,0.375],[0.5,0.875]]},
                    {"clip":"Run","x":4,"stride":4,"contacts":[[0,0.375],[0.5,0.875]]}
                ]},"transitions":[{"to":"Rest","when":{"kind":"Trigger","name":"rest"}}]},
                {"name":"Rest","clip":"Idle"}
            ]
        }"#,
    )
    .unwrap();
    spec.normalize();
    spec
}

const BOOT: &str = "assets/boot.wav";

fn with_boots() -> AnimationSpec {
    let mut spec = walking();
    let space = spec.states[0].blend.as_mut().unwrap();
    for (id, phase) in [("left", 0.), ("right", 0.5)] {
        space.gait_sounds.push(GaitSound {
            id: id.into(),
            phase,
            sound: BOOT.into(),
        });
    }
    spec
}

fn start_walk(spec: AnimationSpec) -> (App, Entity) {
    let (mut app, entity) = player_app_in(spec, Mode::ThreeD);
    app.insert_resource(Time::<Fixed>::from_hz(8.0))
        .insert_resource(TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_millis(125),
        ));
    app.init_asset::<AudioSource>()
        .init_resource::<SoundState>();
    app.update();
    app.update();
    assert_eq!(player(&app, entity).phase, 0.);
    (app, entity)
}

fn step(app: &mut App, entity: Entity, pace: f64) {
    let actor = &app.world().get::<ActorId>(entity).unwrap().0;
    app.world()
        .non_send::<Engine>()
        .variables
        .write(actor, "pace", Evaluated::Number(pace));
    app.update();
}

fn add_marker_sound(app: &mut App) {
    use blockloom_core::blocks::{Instruction, InstructionKind, Strand};
    use blockloom_core::sound::SoundBus;
    use blockloom_core::value::Value;
    let mut engine = app.world_mut().non_send_mut::<Engine>();
    let Engine { project, vm, .. } = &mut *engine;
    let strand = Strand::with_instructions(
        0,
        0,
        vec![
            Instruction::new(InstructionKind::WhenAnimationMarker {
                marker: "step".into(),
            }),
            Instruction::new(InstructionKind::PlaySoundAt {
                sound: Value::text(BOOT),
                volume: Value::number(100.),
                pitch: Value::number(1.),
                loop_: false,
                bus: SoundBus::Sfx,
                target: Value::text(""),
            }),
        ],
    );
    project.actors[0].graph.strands.push(strand.into());
    vm.load(project);
}

// Drain the actual marker strand without submitting its result to the mixer.
fn marker_plays(app: &mut App, tick: usize) -> usize {
    let mut engine = app.world_mut().non_send_mut::<Engine>();
    let actor = &engine.project.actors[0].id;
    let markers = engine.vm.pending_events().iter().filter(|event| {
        matches!(event, Event::AnimationMarker { actor: id, marker } if id == actor && marker == "step")
    }).count();
    let mut effects = vec![];
    engine.vm.tick(tick as f64 / 8., &mut effects);
    let played = effects.iter().filter(|effect| {
        matches!(effect, Effect::PlaySound { sound, actor, at: Some(id), .. } if sound == BOOT && actor == id)
    }).count();
    assert_eq!(played, markers);
    played
}

// No hardware or voice maintenance here. Count submitted voice entities.
fn voices(app: &mut App) -> usize {
    let world = app.world_mut();
    world.query::<&VoiceTag>().iter(world).count()
}

#[test]
fn gait_markers_reseed_when_the_heaviest_clip_changes_at_a_plant() {
    for (from, to) in [(2.5, 3.5), (3.5, 2.5)] {
        for switch in [3, 4, 5, 7, 8, 9] {
            let (mut app, entity) = start_walk(walking());
            let (mut boots, hero) = start_walk(with_boots());
            let origin = Vec3::new(2., 1., -3.);
            boots
                .world_mut()
                .get_mut::<Transform>(hero)
                .unwrap()
                .translation = origin;
            add_marker_sound(&mut app);
            add_marker_sound(&mut boots);
            for tick in 1..=9 {
                let pace = if tick < switch { from } else { to };
                step(&mut app, entity, pace);
                step(&mut boots, hero, pace);
                let playing = player(&app, entity);
                assert_eq!(playing.clip, if pace > 3. { "Run" } else { "Walk" });
                assert_eq!(playing.phase, tick as f32 / 8.);
                let expected = usize::from(tick % 4 == 0 && tick != switch);
                assert_eq!(voices(&mut app), 0);
                assert_eq!(marker_plays(&mut boots, tick), expected);
                assert_eq!(
                    voices(&mut boots),
                    tick / 4,
                    "from {from}, switch {switch}, tick {tick}"
                );
                if tick == 4 {
                    assert!(
                        boots
                            .world()
                            .resource::<SoundState>()
                            .playing()
                            .contains(BOOT)
                    );
                    let world = boots.world_mut();
                    let voice = world
                        .query_filtered::<&Transform, With<VoiceTag>>()
                        .single(world)
                        .unwrap();
                    assert_eq!(voice.translation, origin);
                }
                assert_eq!(
                    marker_plays(&mut app, tick),
                    expected,
                    "from {from}, switch {switch}, tick {tick}"
                );
            }
        }
    }
}

#[test]
fn gait_pauses_idles_and_catches_up_without_replaying_abandoned_steps() {
    let (mut app, hero) = start_walk(with_boots());
    let actor = app.world().get::<ActorId>(hero).unwrap().0.clone();
    for _ in 0..3 {
        step(&mut app, hero, 2.);
    }
    app.world_mut().non_send_mut::<Engine>().paused = true;
    step(&mut app, hero, 4.);
    app.world_mut().non_send_mut::<Engine>().paused = false;
    app.world_mut().resource_mut::<PendingEffects>().0 = vec![Effect::StopAnimation {
        actor: actor.clone(),
    }];
    step(&mut app, hero, 4.);
    assert!(!player(&app, hero).playing);
    assert_eq!(player(&app, hero).phase, 0.375);
    app.world_mut().resource_mut::<PendingEffects>().0 = vec![Effect::SetAnimationSpeed {
        actor: actor.clone(),
        speed: 1.,
    }];
    step(&mut app, hero, 0.);
    app.world_mut().resource_mut::<PendingEffects>().0.clear();
    assert_eq!(player(&app, hero).clip, "Idle");
    assert_eq!(player(&app, hero).phase, 0.375);
    assert_eq!(voices(&mut app), 0);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(
        std::time::Duration::from_millis(250),
    ));
    step(&mut app, hero, 4.);
    assert_eq!(player(&app, hero).phase, 0.625);
    assert_eq!(voices(&mut app), 1);
    step(&mut app, hero, 4.);
    assert_eq!(player(&app, hero).phase, 0.875);
    app.world_mut()
        .resource_mut::<PendingEffects>()
        .0
        .push(Effect::FireAnimationTrigger {
            actor: actor.clone(),
            name: "rest".into(),
        });
    step(&mut app, hero, 4.);
    assert_eq!(player(&app, hero).state, "Rest");
    assert_eq!(voices(&mut app), 1);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(
        std::time::Duration::from_millis(125),
    ));
    app.world_mut().resource_mut::<PendingEffects>().0 = vec![Effect::PlayAnimation {
        actor,
        clip: "Move".into(),
        speed: 1.,
    }];
    step(&mut app, hero, 2.);
    assert_eq!(player(&app, hero).phase, 0.125);
    assert_eq!(voices(&mut app), 1);
    let (mut fresh, hero) = start_walk(with_boots());
    step(&mut fresh, hero, 2.);
    assert_eq!(voices(&mut fresh), 0);
}

#[test]
fn gait_does_not_load_audio_on_a_headless_server() {
    let (mut app, hero) = player_app_in(with_boots(), Mode::ThreeD);
    app.init_resource::<SoundState>();
    app.update();
    app.update();
    for _ in 0..40 {
        step(&mut app, hero, 2.);
    }
    assert!(player(&app, hero).phase > 0.5);
    assert_eq!(voices(&mut app), 0);
    assert!(app.world().resource::<SoundState>().playing().is_empty());
}

#[test]
fn gait_skips_airborne_plants_and_resumes_on_the_next_grounded_crossing() {
    let (mut app, hero) = start_walk(with_boots());
    let actor = app.world().get::<ActorId>(hero).unwrap().0.clone();
    motor::register(&actor, Default::default());
    for _ in 0..4 {
        step(&mut app, hero, 2.);
    }
    assert_eq!(voices(&mut app), 0);
    let mut bytes = vec![];
    motor::MotorState {
        grounded: true,
        ..Default::default()
    }
    .encode(None, &mut bytes);
    motor::restore_state(&actor, &bytes, Mode::ThreeD).unwrap();
    for _ in 0..3 {
        step(&mut app, hero, 4.);
    }
    assert_eq!(voices(&mut app), 0);
    step(&mut app, hero, 4.);
    assert_eq!(voices(&mut app), 1);
    motor::reset();
}

#[test]
fn gait_follows_stride_changes_when_a_fixed_metre_would_add_a_step() {
    let (mut app, hero) = start_walk(with_boots());
    let mut metres = 0.;
    for tick in 1..=8 {
        let pace = if tick <= 4 { 2. } else { 4. };
        step(&mut app, hero, pace);
        metres += pace / 8.;
        assert_eq!(voices(&mut app), tick / 4);
    }
    assert_eq!(metres, 3.);
    assert_eq!(voices(&mut app), 2);
}

#[test]
fn gait_drops_an_oversized_stride_advance() {
    let mut spec = with_boots();
    spec.states[0].blend.as_mut().unwrap().points[1].stride = 0.01;
    let (mut app, hero) = start_walk(spec);
    step(&mut app, hero, 2.);
    assert!(player(&app, hero).phase > 4.);
    assert_eq!(voices(&mut app), 0);
}

#[test]
fn gait_defaults_follow_the_sample_models_measured_plants_within_one_tick() {
    let project =
        blockloom_core::physics::sample::build("third-person", "Runner", Mode::ThreeD).unwrap();
    let mut spec = project
        .actors
        .iter()
        .find_map(|a| a.components.animation())
        .unwrap()
        .clone();
    let state = &mut spec.states[0];
    let space = state.blend.as_mut().unwrap();
    space.x = "pace".into();
    state.transitions.clear();
    for id in ["left", "right"] {
        space.gait_sounds.push(GaitSound {
            id: id.into(),
            phase: space.suggested_gait_phase(),
            sound: BOOT.into(),
        });
    }
    for point in space.points.clone().into_iter().filter(|p| p.stride > 0.) {
        let plant = (point.contacts[1][0] - point.contacts[0][0]).rem_euclid(1.);
        let (mut app, hero) = player_app_in(spec.clone(), Mode::ThreeD);
        app.init_asset::<AudioSource>()
            .init_resource::<SoundState>();
        app.update();
        app.update();
        let mut before = 0.;
        let mut planted = vec![];
        let mut played = vec![];
        for tick in 1i32..=120 {
            step(&mut app, hero, point.x.into());
            let after = player(&app, hero).phase;
            let cycle = after.floor();
            if (before < cycle && cycle <= after)
                || (before < cycle + plant && cycle + plant <= after)
            {
                planted.push(tick);
            }
            if voices(&mut app) > played.len() {
                played.push(tick);
            }
            assert_eq!(voices(&mut app), played.len());
            before = after;
        }
        assert!(planted.len() >= 3);
        assert_eq!(played.len(), planted.len());
        assert!(
            played
                .iter()
                .zip(&planted)
                .all(|(a, b)| a.abs_diff(*b) <= 1),
            "{}: plants {planted:?}, requests {played:?}",
            point.clip
        );
    }
}

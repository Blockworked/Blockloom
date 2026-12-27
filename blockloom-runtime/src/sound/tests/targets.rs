//! A trap that plays, dies and gets replaced by a namesake in one VM tick.
use super::*;
use crate::server::IntegratedServer;
use crate::simulation::SimStep;
use blockloom_core::{
    blocks::{Instruction, InstructionKind as K, Strand},
    project::{Actor, Project},
    value::Value,
    vm::Event,
};
use std::time::{Duration, Instant};

const CLICK: &str = "assets/ui.wav";
const RING: &str = "assets/trap.wav";
const HUM: &str = "assets/live.wav";

fn scene(strict: bool) -> Project {
    let mut project = Project::starter("Trap", Mode::ThreeD);
    project.world.soundscape.strict_emitters = strict;
    let mut switch = Actor::blank("Switch", Mode::ThreeD);
    let play = |path: &str| K::PlaySoundAt {
        sound: Value::text(path),
        target: Value::text("Trap"),
        volume: Value::number(100.),
        pitch: Value::number(1.),
        loop_: true,
        bus: SoundBus::Sfx,
    };
    let steps = [
        K::WhenKeyPressed {
            key: "space".into(),
        },
        K::StopSound {
            sound: Value::text(CLICK),
        },
        K::StopSound {
            sound: Value::text(RING),
        },
        K::PlaySound {
            sound: Value::text(CLICK),
            volume: Value::number(100.),
            pitch: Value::number(1.),
            loop_: false,
            bus: SoundBus::Sfx,
        },
        play(RING),
        K::DeleteActor {
            target: Value::text("Trap"),
        },
        K::CreateActor {
            name: Value::text("Trap"),
            x: Value::number(6.),
            y: Value::number(0.),
            z: Value::number(0.),
        },
        play(HUM),
    ];
    switch.push_strand(Strand::with_instructions(
        0,
        0,
        steps.into_iter().map(Instruction::new).collect::<Vec<_>>(),
    ));
    project.actors = vec![switch, Actor::blank("Trap", Mode::ThreeD)];
    project
}

#[test]
fn the_dying_trap_cannot_follow_its_replacement_or_become_a_global_sound() {
    for integrated in [false, true] {
        for strict in [false, true] {
            let mode = Mode::ThreeD;
            let project = scene(strict);
            let (_editor, incoming) = std::sync::mpsc::channel();
            let mut engine = Engine::new(incoming, mode);
            engine.project = project.clone();
            if !integrated {
                engine.vm.load(&project);
            }
            let mut app = crate::simulation::headless(engine, mode, true);
            if integrated {
                crate::server::follow(&mut app, IntegratedServer::start(project, mode));
            }
            app.init_asset::<AudioSource>()
                .init_asset::<FxSource>()
                .add_systems(
                    FixedUpdate,
                    apply_sound_effects
                        .after(SimStep::Joints)
                        .before(SimStep::Animation)
                        .in_set(crate::world::SimulationSet),
                )
                .add_systems(Update, maintain_voices.after(crate::world::RebuildSet));
            app.update();
            app.world_mut().spawn((Transform::default(), WorldCamera));
            for path in [CLICK, HUM, RING] {
                pressure::warm(&mut app, path);
            }
            let mut previous = None;
            for i in 0..30 {
                let before = app.world().resource::<SoundState>().next;
                app.world_mut()
                    .non_send_mut::<Engine>()
                    .fire(Event::Key("space".into()));
                let end = Instant::now() + Duration::from_secs(5);
                loop {
                    app.update();
                    if app.world().resource::<SoundState>().next > before {
                        break;
                    }
                    assert!(
                        Instant::now() < end,
                        "no effects in trial {i}, integrated={integrated}"
                    );
                    if integrated {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                }
                let sound = app.world().resource::<SoundState>();
                let count = if strict { 2 } else { 3 };
                assert_eq!(
                    sound.next - before,
                    count,
                    "trial {i}, integrated={integrated}, strict={strict}"
                );
                assert_eq!(sound.voices.len() as u64, count);
                assert_eq!(sound.warned_missing, strict);
                assert!(sound.waiting.is_empty());
                for v in sound.voices.values() {
                    assert!(v.pending.is_none());
                    let settings = app.world().get::<PlaybackSettings>(v.entity).unwrap();
                    assert_eq!(settings.spatial, v.asset == HUM);
                    if v.asset == HUM {
                        let (id, entity) = v.at.as_ref().unwrap();
                        assert_ne!(previous, Some(*entity));
                        assert_eq!(
                            app.world().non_send::<Engine>().entities.get(id),
                            Some(entity)
                        );
                        previous = Some(*entity);
                    } else {
                        assert!(v.asset == CLICK || (!strict && v.asset == RING));
                        assert!(v.at.is_none());
                    }
                }
            }
        }
    }
}

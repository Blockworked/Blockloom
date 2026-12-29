use super::*;
use crate::engine::InsertEngine;
use crate::server::{JsonServer, ServerTick};
use bevy::input_focus::InputFocus;
use blockloom_core::{
    blocks::{Instruction, InstructionKind as K, Strand},
    hearing::HearingCue,
    physics::{ColliderShape, ColliderSpec},
    project::{Actor, Project},
    scene::{BodyKind, Mode, Physics, Visual},
    sound::SoundBus,
    value::Value,
};
use blockloom_protocol::EditorMessage;

fn actor(name: &str, x: f32, mode: Mode, instructions: Vec<K>) -> Actor {
    let mut actor = Actor::new(
        name,
        if mode.is_3d() {
            Visual::Cuboid {
                size: [0.2; 3],
                color: "#ffffff".into(),
            }
        } else {
            Visual::Rect {
                size: [2.0; 2],
                color: "#ffffff".into(),
            }
        },
    );
    actor.components.placement_mut().position = [x, 2.0, 0.0];
    if !instructions.is_empty() {
        actor.graph.strands = vec![
            Strand::with_instructions(
                0,
                0,
                instructions
                    .into_iter()
                    .map(Instruction::new)
                    .collect::<Vec<_>>(),
            )
            .into(),
        ];
    }
    actor
}

fn room(mode: Mode, sealed: bool) -> (Project, String) {
    let mut p = Project::starter("Bell", mode);
    p.active_scene_mut().actors.clear();
    p.settings.sound.master_volume = 0.0;
    p.world.soundscape.hearing = vec![HearingCue {
        sound: "bell.wav".into(),
        player: "Player".into(),
        listeners: vec!["Guard".into()],
        message: "ring".into(),
        caption: "Bell".into(),
        directional: true,
        ..default()
    }];
    let x = if mode.is_3d() { 3.0 } else { 60.0 };
    p.add_actor(actor(
        "Ringer",
        x,
        mode,
        vec![
            K::WhenStarted,
            K::PlaySoundAt {
                sound: Value::text("bell.wav"),
                target: Value::text(""),
                volume: Value::number(100.0),
                pitch: Value::number(1.0),
                bus: SoundBus::Sfx,
                loop_: false,
            },
        ],
    ));
    let hat = vec![
        K::WhenMessage {
            name: "ring".into(),
        },
        K::Say {
            text: Value::text("Investigate"),
        },
    ];
    let guard = p.add_actor(actor("Guard", -x, mode, hat.clone()));
    p.add_actor(actor("Player", -x, mode, hat));
    if sealed {
        let wall = p.add_actor(actor("Wall", 0., mode, vec![]));
        let shape = if mode.is_3d() {
            ColliderShape::Box {
                size: [0.5, 80.0, 80.0],
            }
        } else {
            ColliderShape::Rect {
                size: [10.0, 1600.0],
            }
        };
        let library = p.physics.materials.clone();
        p.active_scene_mut()
            .add_collider(&wall, ColliderSpec::new(shape), &library)
            .unwrap();
    }
    (p, guard)
}

#[test]
fn startup_uses_real_walls_and_only_the_guard_can_receive_the_heard_message() {
    for mode in [Mode::TwoD, Mode::ThreeD] {
        for (body, trigger, sealed) in [
            (BodyKind::None, false, true),
            (BodyKind::None, false, false),
            (BodyKind::Static, false, true),
            (BodyKind::Static, true, false),
            (BodyKind::Dynamic, false, false),
            (BodyKind::Kinematic, false, false),
        ] {
            let (mut project, guard) = room(mode, sealed && body == BodyKind::None);
            if body != BodyKind::None {
                let mut wall = actor("Body", 0., mode, vec![]);
                let color = "#ffffff".to_owned();
                wall.components.set_visual(if mode.is_3d() {
                    Visual::Cuboid {
                        size: [0.5, 80., 80.],
                        color,
                    }
                } else {
                    Visual::Rect {
                        size: [10., 1600.],
                        color,
                    }
                });
                wall.components.set_physics(Physics {
                    body,
                    trigger,
                    ..default()
                });
                project.add_actor(wall);
            }
            let mut server = JsonServer::new(mode, project.world.fixed_rate, |_| {});
            for command in [
                EditorMessage::Load {
                    project: Box::new(project),
                    dir: None,
                },
                EditorMessage::Start,
            ] {
                server
                    .editor(&blockloom_protocol::encode(&command))
                    .unwrap();
            }
            let mut played = 0;
            let mut alerted = Vec::new();
            let mut captions = Vec::new();
            for _ in 0..10 {
                for row in server.step().unwrap() {
                    let tick: ServerTick = serde_json::from_str(&row).unwrap();
                    for effect in tick.effects {
                        match effect {
                            Effect::PlaySound { .. } => played += 1,
                            Effect::Say { actor, text } if text == "Investigate" => {
                                alerted.push(actor)
                            }
                            _ => {}
                        }
                    }
                    captions.extend(tick.captions.into_iter().map(|c| c.text));
                }
            }
            assert_eq!(
                played,
                usize::from(!sealed),
                "{mode:?} {body:?} trigger={trigger} sealed={sealed}"
            );
            if sealed {
                assert!(captions.is_empty() && alerted.is_empty());
            } else {
                assert_eq!(captions, ["Bell [Right]"]);
                assert_eq!(alerted, [guard]);
            }
        }
    }
}

#[test]
fn held_starts_obey_later_controls_without_replaying_them() {
    let (mut project, _) = room(Mode::ThreeD, false);
    project.world.soundscape.hearing.push(HearingCue {
        sound: "alarm.wav".into(),
        player: "Player".into(),
        priority: 255,
        ..default()
    });
    let plan = HearingPlan::new(&project.world.soundscape, true);
    let start = |id: &str| Effect::PlaySound {
        actor: "script".into(),
        sound: "bell.wav".into(),
        at: Some(id.to_string()),
        volume: 1.0,
        pitch: 1.0,
        bus: SoundBus::Sfx,
        loop_: false,
    };
    let mut opening = vec![];
    let mut effects = vec![
        start("a"),
        start("b"),
        Effect::StopEmitterSound {
            actor: "a".into(),
            sound: String::new(),
        },
        Effect::RetuneEmitterSound {
            actor: "b".into(),
            sound: String::new(),
            pitch: 1.5,
            volume: 0.25,
        },
    ];
    defer_opening(&plan, &mut opening, &mut effects);
    assert_eq!(effects.len(), 2);
    assert!(
        matches!(opening.as_slice(), [Effect::PlaySound { at: Some(who), pitch: 1.5, volume: 0.25, .. }] if who == "b")
    );
    opening.clear();
    let mut burst = vec![start("a"); MAX_OCCURRENCES];
    let mut alarm = start("b");
    if let Effect::PlaySound { sound, .. } = &mut alarm {
        *sound = "alarm.wav".into();
    }
    burst.push(alarm.clone());
    defer_opening(&plan, &mut opening, &mut burst);
    assert_eq!(opening.len(), MAX_OCCURRENCES);
    assert_eq!(opening.last(), Some(&alarm));
    assert!(burst.is_empty());
}

#[test]
fn an_incoming_cue_can_arrive_in_the_same_batch_as_a_scene_change() {
    let mut engine = Engine::new(std::sync::mpsc::channel().1, Mode::ThreeD);
    engine.running = true;
    engine.authority = false;
    let mut hearing = Hearing::default();
    let gate = |id| Caption {
        id,
        text: "Gate".into(),
        priority: 4,
        group: None,
    };
    hearing.receive(vec![gate(1)]);
    hearing.switching();
    hearing.receive(vec![gate(1), gate(2)]);
    hearing.reset(&engine);
    let lines = hearing.board.take_update().unwrap();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].id, 2);
    hearing.reset(&engine);
    assert!(hearing.board.take_update().unwrap().is_empty());
}

#[test]
fn each_caption_gets_one_polite_status_without_taking_focus() {
    let mut app = App::new();
    let mut engine = Engine::new(std::sync::mpsc::channel().1, Mode::TwoD);
    engine.running = true;
    engine.rebuild = false;
    app.insert_engine(engine)
        .init_resource::<crate::ui::UiManager>()
        .init_resource::<Time>()
        .init_resource::<Assets<Font>>()
        .init_resource::<InputFocus>()
        .init_resource::<Hearing>()
        .insert_resource(CaptionsEnabled(true))
        .add_systems(Update, display);
    for id in [1, 1, 2] {
        app.world_mut()
            .resource_mut::<Hearing>()
            .receive(vec![Caption {
                id,
                text: "Ring".into(),
                priority: 1,
                group: None,
            }]);
        app.update();
        let mut labels = app
            .world_mut()
            .query::<(&CaptionRow, &Text, &AccessibilityNode)>();
        assert_eq!(labels.iter(app.world()).count(), id as usize);
        for (_, text, node) in labels.iter(app.world()) {
            assert_eq!(text.0, "Ring");
            assert_eq!(node.role(), Role::Status);
            assert_eq!(node.label(), Some("Ring"));
            assert_eq!(node.live(), Some(Live::Polite));
            assert!(node.is_live_atomic());
        }
        let mut picking = app
            .world_mut()
            .query_filtered::<&bevy::picking::Pickable, With<Node>>();
        assert_eq!(picking.iter(app.world()).count(), 2 * id as usize + 1);
        let mut rows = app
            .world_mut()
            .query_filtered::<&ChildOf, With<CaptionRow>>();
        for child in rows.iter(app.world()) {
            let row = app.world().entity(child.parent());
            assert!(row.contains::<BackgroundColor>());
            assert!(!row.contains::<Text>());
            assert_eq!(row.get::<Node>().unwrap().padding.left, Val::Px(10.0));
        }
        assert!(
            picking
                .iter(app.world())
                .all(|p| *p == bevy::picking::Pickable::IGNORE)
        );
        assert_eq!(app.world().resource::<InputFocus>().get(), None);
    }
    app.world_mut()
        .resource_mut::<crate::ui::UiManager>()
        .set_text_scale(1.5);
    app.update();
    let mut labels = app
        .world_mut()
        .query_filtered::<&TextFont, With<CaptionRow>>();
    for font in labels.iter(app.world()) {
        assert!(matches!(font.font_size, FontSize::Px(27.0)));
    }
    app.world_mut().resource_mut::<CaptionsEnabled>().0 = false;
    app.update();
    let mut labels = app.world_mut().query::<&CaptionRow>();
    assert_eq!(labels.iter(app.world()).count(), 0);
    let mut rows = app.world_mut().query_filtered::<Entity, With<Node>>();
    assert_eq!(rows.iter(app.world()).count(), 0);
}

#[test]
fn the_background_contains_the_label_at_both_text_sizes_and_after_wrapping() {
    let mut engine = Engine::new(std::sync::mpsc::channel().1, Mode::TwoD);
    engine.running = true;
    engine.rebuild = false;
    let mut app = App::new();
    app.add_plugins((
        bevy::asset::AssetPlugin::default(),
        bevy::time::TimePlugin,
        bevy::text::TextPlugin,
        bevy::ui::UiPlugin,
    ))
    .init_resource::<bevy::picking::hover::HoverMap>()
    .init_resource::<bevy::picking::events::PointerState>()
    .init_resource::<ButtonInput<MouseButton>>()
    .init_resource::<bevy::input::touch::Touches>()
    .add_message::<bevy::picking::pointer::PointerInput>()
    .add_message::<bevy::picking::backend::PointerHits>()
    .init_asset::<Image>()
    .init_asset::<TextureAtlasLayout>()
    .insert_engine(engine)
    .init_resource::<crate::ui::UiManager>()
    .init_resource::<Hearing>()
    .insert_resource(CaptionsEnabled(true))
    .add_systems(Update, display);
    let mut camera = Camera::default();
    camera.computed.target_info = Some(bevy::camera::RenderTargetInfo {
        physical_size: UVec2::new(400, 320),
        scale_factor: 1.,
    });
    app.world_mut().spawn((Camera2d, camera));
    app.world_mut()
        .spawn((Window::default(), bevy::window::PrimaryWindow));
    app.world_mut().resource_mut::<Hearing>().receive(vec![
        Caption {
            id: 1,
            text: "Bell".into(),
            priority: 1,
            group: None,
        },
        Caption {
            id: 2,
            text: "Another bell rings at the far end of the station platform [Right]".into(),
            priority: 1,
            group: None,
        },
        Caption {
            id: 3,
            text: "LongPlatformAnnouncementWithNoSpacesBetweenWords".into(),
            priority: 2,
            group: None,
        },
    ]);
    for scale in [1., 1.5] {
        app.world_mut()
            .resource_mut::<crate::ui::UiManager>()
            .set_text_scale(scale);
        for _ in 0..4 {
            app.update();
        }
        let mut labels = app
            .world_mut()
            .query::<(&CaptionRow, &ChildOf, &ComputedNode)>();
        assert_eq!(labels.iter(app.world()).count(), 3);
        for (caption, child, label) in labels.iter(app.world()) {
            let row = app.world().entity(child.parent());
            let size = row.get::<ComputedNode>().unwrap().size();
            let center = row.get::<UiGlobalTransform>().unwrap().translation;
            assert!((center.x - 200.).abs() <= 1., "row center {center}");
            if caption.0 == 3 {
                assert!(center.y >= size.y / 2. && center.y + size.y / 2. <= 320.);
            }
            assert!(size.x <= 340. && size.x >= label.size().x + 19., "{size:?}");
            assert!(size.y >= label.size().y + 7.);
            assert!(label.size().x > 20.);
            if caption.0 != 1 {
                assert!(label.size().y > 32. * scale);
            }
        }
    }
}

#[test]
#[ignore = "native fixed-step Rapier hearing timing"]
fn hearing_cost() {
    use bevy::ecs::system::RunSystemOnce;
    use blockloom_core::hearing::{HearingPath, MAX_RAYS};

    for sealed in [false, true] {
        let mode = Mode::ThreeD;
        let (mut p, _) = room(mode, sealed);
        let names: Vec<_> = (0..500)
            .map(|i| {
                let name = format!("Listener {i}");
                p.add_actor(actor(&name, -3.0 - i as f32 * 0.01, mode, vec![]));
                name
            })
            .collect();
        let starts: Vec<_> = (0..32)
            .map(|i| {
                let id = p.add_actor(actor(
                    &format!("Source {i}"),
                    3.0 + i as f32 * 0.01,
                    mode,
                    vec![],
                ));
                Effect::PlaySound {
                    actor: id.clone(),
                    sound: "bell.wav".into(),
                    at: Some(id),
                    volume: 1.0,
                    pitch: 1.0,
                    loop_: false,
                    bus: SoundBus::Sfx,
                }
            })
            .collect();
        let mut engine = Engine::new(std::sync::mpsc::channel().1, mode);
        engine.project = p;
        engine.vm.load(&engine.project);
        let mut app = crate::simulation::headless(engine, mode, true);
        for _ in 0..5 {
            app.update();
        }
        app.world_mut()
            .run_system_once(
                move |engine: NonSend<Engine>,
                      transforms: Query<&Transform, With<ActorId>>,
                      queries: crate::queries::PhysicsAccess| {
                    let mut space = engine.project.world.soundscape.clone();
                    for count in [100, 500] {
                        let rule = &mut space.hearing[0];
                        rule.listeners = names[..count].to_vec();
                        rule.path = HearingPath::Direct;
                        let plan = HearingPlan::new(&space, true);
                        for events in [1, 8, 32] {
                            let mut frame = HearingFrame::default();
                            let mut samples = Vec::new();
                            for i in 0..110 {
                                let start = std::time::Instant::now();
                                queries.scope(engine.contact_ticks, || {
                                    frame.listen(
                                        &plan,
                                        &starts[..events],
                                        true,
                                        |name| locate(&engine, &transforms, name),
                                        str::to_string,
                                        |_, _, _, _| {},
                                    );
                                });
                                let us = start.elapsed().as_micros();
                                if i >= 10 {
                                    samples.push(us);
                                }
                                assert!(frame.stats.rays_reserved <= MAX_RAYS);
                                assert_eq!(frame.messages.is_empty(), sealed);
                                assert_eq!(frame.rejected(0), sealed);
                            }
                            samples.sort_unstable();
                            eprintln!(
                                "sealed={sealed}, {events} events x {count} listeners, p50={} p95={} p99={} us, {:?}",
                                samples[49], samples[94], samples[98], frame.stats
                            );
                        }
                    }
                },
            )
            .unwrap();
    }
}

#[test]
fn shortened_opening_drives_the_authoritative_radius_once() {
    // The shortened route is 4.143 m. The probe beyond the obstacle was 4.181 m.
    for (radius, accepted) in [(4.13, false), (4.16, true)] {
        let mode = Mode::ThreeD;
        let (mut p, guard) = room(mode, false);
        p.world.soundscape.hearing[0].radius = radius;
        for actor in &mut p.active_scene_mut().actors {
            actor.components.placement_mut().position[0] =
                if actor.name == "Ringer" { 4. } else { 0. };
        }
        for (name, x, z, width, depth) in [
            ("Wall", 2.02, 0.26, 0.04, 1.48),
            ("Post", 2.24, -0.60, 0.16, 0.10),
        ] {
            let mut wall = actor(name, x, mode, vec![]);
            wall.components.placement_mut().position[2] = z;
            let id = p.add_actor(wall);
            let library = p.physics.materials.clone();
            p.active_scene_mut()
                .add_collider(
                    &id,
                    ColliderSpec::new(ColliderShape::Box {
                        size: [width, 3., depth],
                    }),
                    &library,
                )
                .unwrap();
        }
        let mut server = JsonServer::new(mode, p.world.fixed_rate, |_| {});
        for command in [
            EditorMessage::Load {
                project: Box::new(p),
                dir: None,
            },
            EditorMessage::Start,
        ] {
            server
                .editor(&blockloom_protocol::encode(&command))
                .unwrap();
        }
        let mut counts = [0; 3];
        for _ in 0..10 {
            for row in server.step().unwrap() {
                let tick: ServerTick = serde_json::from_str(&row).unwrap();
                counts[0] += tick.captions.len();
                for effect in tick.effects {
                    match effect {
                        Effect::PlaySound { .. } => counts[1] += 1,
                        Effect::Say { actor, text } if text == "Investigate" => {
                            assert_eq!(actor, guard);
                            counts[2] += 1;
                        }
                        _ => {}
                    }
                }
            }
        }
        assert_eq!(counts, [usize::from(accepted); 3], "radius {radius}");
    }
}
